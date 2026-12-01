// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reading the layers' `terms_vectors.parquet`
//! ([`ros_madair_format::term_vectors`]): the stored vector of each string a
//! head carries, composed across layers.
//!
//! # The layer rule
//!
//! Rows are keyed by `(channel, key of the string)`, so composing layers is a
//! UNION of string → vector, the topmost layer that has a string supplying its
//! vector (the same string in the same space has the same vector anyway). A
//! layer with no file adds and hides nothing.
//!
//! **Vectors of different models are never compared.** One space is in use
//! per load: the one the caller asks for (the model it will embed queries
//! with), or else the space of the lowest layer that carries a readable file.
//! A layer whose file is in another space — another model, vector length,
//! normalisation or query instruction — or whose footer cannot be read, is
//! IGNORED, whole, and reported with the reason
//! ([`LayerVectorStatus::Ignored`]). Its strings are then matched lexically
//! only, as if it had shipped no vectors.
//!
//! The files are read after the open's verify gate like every other store: a
//! vector file altered after the head was sealed, or dropped into a sealed
//! head unlisted, refuses the open. Only local layers are read; a reader
//! opened over HTTP reports no vector files.

use std::collections::HashMap;
use std::path::Path;

use duckdb::arrow::array::{Array, Int8Array, ListArray, StringArray};
use ros_madair_format::term_vectors::{term_key, TermVectorSpace, CHANNEL_LABEL, CHANNEL_NOTE};
use ros_madair_format::TERM_VECTORS_FILE;

use ros_madair_compile::sql_lit;

use crate::{DuckError, DuckReader};

/// A layer directory's vector file, if it has one.
pub(crate) fn in_dir(dir: &Path) -> Option<String> {
    let path = dir.join(TERM_VECTORS_FILE);
    path.is_file().then(|| path.to_string_lossy().into_owned())
}

/// The composed vectors of a reader's layers, all in one space.
pub struct TermVectors {
    pub space: TermVectorSpace,
    /// key → row, per channel.
    label: HashMap<String, u32>,
    note: HashMap<String, u32>,
    /// `rows × dim` int8 values.
    data: Vec<i8>,
}

impl TermVectors {
    fn row(&self, at: u32) -> &[i8] {
        let d = self.space.dim;
        &self.data[at as usize * d..(at as usize + 1) * d]
    }

    /// The stored vector of a LABEL string (a name), looked up by the exact text.
    pub fn label(&self, text: &str) -> Option<&[i8]> {
        self.label.get(&term_key(text)).map(|at| self.row(*at))
    }

    /// The stored vector of a NOTE string (a scope note, a description).
    pub fn note(&self, text: &str) -> Option<&[i8]> {
        self.note.get(&term_key(text)).map(|at| self.row(*at))
    }

    /// Distinct label strings with a vector.
    pub fn labels(&self) -> usize {
        self.label.len()
    }

    /// Distinct note strings with a vector.
    pub fn notes(&self) -> usize {
        self.note.len()
    }
}

/// What became of one layer's vector file.
#[derive(Debug, Clone, PartialEq)]
pub enum LayerVectorStatus {
    /// The layer has no `terms_vectors.parquet`.
    Absent,
    /// Its rows are in the composed set.
    Used { labels: usize, notes: usize },
    /// It has a file and none of it was used; `reason` says why, in words fit
    /// for a response ("embedded with model 'x', not 'y'").
    Ignored { reason: String },
}

/// One layer of the stack, in stack order.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerVectors {
    pub layer: usize,
    /// The space its footer names, when it could be read.
    pub space: Option<TermVectorSpace>,
    pub status: LayerVectorStatus,
}

/// [`DuckReader::term_vectors`]'s answer.
pub struct TermVectorLoad {
    /// `None` when no layer contributed a row.
    pub vectors: Option<TermVectors>,
    /// One entry per layer of the stack.
    pub layers: Vec<LayerVectors>,
}

impl DuckReader {
    /// Whether any layer carries a `terms_vectors.parquet`.
    pub fn has_term_vectors(&self) -> bool {
        self.term_vector_files.iter().any(Option::is_some)
    }

    fn vector_space(&self, file: &str) -> Result<TermVectorSpace, String> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT decode(key), decode(value) FROM parquet_kv_metadata('{}')",
                sql_lit(file)
            ))
            .map_err(|e| format!("its footer cannot be read ({e})"))?;
        let pairs: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .and_then(|rows| rows.collect())
            .map_err(|e| format!("its footer cannot be read ({e})"))?;
        TermVectorSpace::from_metadata(pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())))
    }

    /// Load and compose the layers' term vectors (module docs for the rule).
    /// `expect` is the space the caller's model embeds queries in; with `None`
    /// the lowest layer that carries a readable file decides.
    pub fn term_vectors(
        &self,
        expect: Option<&TermVectorSpace>,
    ) -> Result<TermVectorLoad, DuckError> {
        let mut reference: Option<TermVectorSpace> = expect.cloned();
        let mut out: Option<TermVectors> = None;
        let mut layers = Vec::with_capacity(self.term_vector_files.len());
        for (i, file) in self.term_vector_files.iter().enumerate() {
            let Some(file) = file else {
                layers.push(LayerVectors {
                    layer: i,
                    space: None,
                    status: LayerVectorStatus::Absent,
                });
                continue;
            };
            let space = match self.vector_space(file) {
                Ok(s) => s,
                Err(reason) => {
                    layers.push(LayerVectors {
                        layer: i,
                        space: None,
                        status: LayerVectorStatus::Ignored { reason },
                    });
                    continue;
                }
            };
            let wanted = reference.get_or_insert_with(|| space.clone());
            if let Err(reason) = wanted.same_space(&space) {
                layers.push(LayerVectors {
                    layer: i,
                    space: Some(space),
                    status: LayerVectorStatus::Ignored { reason },
                });
                continue;
            }
            let dim = space.dim;
            let set = out.get_or_insert_with(|| TermVectors {
                space: wanted.clone(),
                label: HashMap::new(),
                note: HashMap::new(),
                data: Vec::new(),
            });
            // Read this layer into a scratch first: a malformed row ignores the
            // whole layer, never half of it.
            let mut rows: Vec<(bool, String)> = Vec::new();
            let mut data: Vec<i8> = Vec::new();
            let mut bad: Option<String> = None;
            {
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT channel, key, vec FROM read_parquet('{}')",
                    sql_lit(file)
                ))?;
                for batch in stmt.query_arrow([])? {
                    let (Some(channel), Some(key), Some(vec)) = (
                        batch.column(0).as_any().downcast_ref::<StringArray>(),
                        batch.column(1).as_any().downcast_ref::<StringArray>(),
                        batch.column(2).as_any().downcast_ref::<ListArray>(),
                    ) else {
                        bad = Some(
                            "its columns are not (channel VARCHAR, key VARCHAR, vec TINYINT[])"
                                .into(),
                        );
                        break;
                    };
                    let Some(values) = vec.values().as_any().downcast_ref::<Int8Array>() else {
                        bad = Some("its `vec` column is not a list of TINYINT".into());
                        break;
                    };
                    for r in 0..batch.num_rows() {
                        let is_label = match channel.value(r) {
                            CHANNEL_LABEL => true,
                            CHANNEL_NOTE => false,
                            // A channel this reader does not know: not ours to use.
                            _ => continue,
                        };
                        let (lo, hi) = (
                            vec.value_offsets()[r] as usize,
                            vec.value_offsets()[r + 1] as usize,
                        );
                        if vec.is_null(r) || hi - lo != dim || values.null_count() > 0 {
                            bad = Some(format!(
                                "a vector of length {}, where its footer says {dim}",
                                hi - lo
                            ));
                            break;
                        }
                        data.extend_from_slice(&values.values()[lo..hi]);
                        rows.push((is_label, key.value(r).to_string()));
                    }
                    if bad.is_some() {
                        break;
                    }
                }
            }
            if let Some(reason) = bad {
                layers.push(LayerVectors {
                    layer: i,
                    space: Some(space),
                    status: LayerVectorStatus::Ignored { reason },
                });
                continue;
            }
            let base = (set.data.len() / dim) as u32;
            set.data.extend_from_slice(&data);
            let (mut labels, mut notes) = (0, 0);
            for (r, (is_label, key)) in rows.into_iter().enumerate() {
                // Topmost wins: a later layer's row replaces the entry.
                if is_label {
                    labels += 1;
                    set.label.insert(key, base + r as u32);
                } else {
                    notes += 1;
                    set.note.insert(key, base + r as u32);
                }
            }
            layers.push(LayerVectors {
                layer: i,
                space: Some(space),
                status: LayerVectorStatus::Used { labels, notes },
            });
        }
        let vectors = out.filter(|v| !v.label.is_empty() || !v.note.is_empty());
        Ok(TermVectorLoad { vectors, layers })
    }
}
