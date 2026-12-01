// SPDX-License-Identifier: AGPL-3.0-or-later
//! `terms_vectors.parquet`: one embedding vector per distinct STRING a head
//! carries (labels, scope notes, schema names and descriptions), so a guessed
//! name or a description can be matched by meaning as well as by spelling.
//!
//! ADDITIVE and opt-in, like `concept_labels.parquet`: written only when the
//! emitter is given an embedding model, listed in the manifest and covered by
//! the `snapshot_id` like any artifact, and NOT a `FORMAT_VERSION` bump — no
//! store glob matches the name, so a reader that does not know the file never
//! opens it and answers exactly as before.
//!
//! # The file
//!
//! One row per (channel, distinct string), sorted by `channel`, `key`:
//!
//! | column | type | meaning |
//! |---|---|---|
//! | `channel` | VARCHAR | one of [`CHANNELS`]: `label` (names) or `note` (definitions) |
//! | `key` | VARCHAR | [`term_key`] of the string: the first 32 hex digits of its SHA-256 |
//! | `vec` | LIST(TINYINT), always `dim` long | the vector, quantised (below) |
//!
//! The STRING ITSELF IS NOT STORED. A reader looks a string it already holds up
//! by its key; the file therefore discloses no text the reader did not have.
//! It does disclose that a string with that hash was present, and the vector
//! is a lossy function of the string, so a tiered head must carry rows only
//! for strings it still carries (the emitter derives them from the head's own
//! `concept_labels.parquet` and the tier's remaining fields).
//!
//! The two channels are never compared with each other and never blended into
//! one score: `label` holds names (preferred, alternative and hidden labels,
//! collection names, model and field names, aliases, ontology labels), `note`
//! holds definitions (scope notes, field descriptions). A string that is both a
//! label and a note has a row in each.
//!
//! # Footer metadata
//!
//! The Parquet key-value metadata says which vector space the rows are in
//! ([`TermVectorSpace`]); the keys are the `META_*` constants. A reader MUST
//! NOT compare vectors of different spaces: a layer whose space differs from
//! the one in use is ignored, with the reason reported
//! ([`TermVectorSpace::same_space`]).
//!
//! # Quantisation
//!
//! Vectors are L2-normalised float32 at the supplier, stored as
//! `round(x · scale)` clamped to `[−127, 127]` (`scale` = 127). Cosine against
//! a float query is `dot(q, v) / (|q| · |v|)` over the stored integers; the
//! term-resolution spike measured a maximum cosine error of 0.015 and no
//! change in any result group. Two identical strings have the identical row,
//! so the exact-tie ambiguity rule survives.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The file name, beside `concept_labels.parquet` in a head or overlay.
pub const TERM_VECTORS_FILE: &str = "terms_vectors.parquet";

/// The `channel` values.
pub const CHANNEL_LABEL: &str = "label";
pub const CHANNEL_NOTE: &str = "note";
pub const CHANNELS: [&str; 2] = [CHANNEL_LABEL, CHANNEL_NOTE];

/// Footer key: layout version of the file (`"1"`).
pub const META_VERSION: &str = "rm.term_vectors.version";
/// Footer key: the model id (e.g. `BAAI/bge-small-en-v1.5`).
pub const META_MODEL: &str = "rm.term_vectors.model";
/// Footer key: the vector length.
pub const META_DIM: &str = "rm.term_vectors.dim";
/// Footer key: how vectors were normalised before quantising (`l2`).
pub const META_NORMALISATION: &str = "rm.term_vectors.normalisation";
/// Footer key: the quantisation scale (`127`).
pub const META_SCALE: &str = "rm.term_vectors.scale";
/// Footer key: what a QUERY against the `label` channel is prefixed with.
pub const META_QUERY_PREFIX_LABEL: &str = "rm.term_vectors.query_prefix.label";
/// Footer key: what a QUERY against the `note` channel is prefixed with (the
/// model's retrieval instruction, when it has one).
pub const META_QUERY_PREFIX_NOTE: &str = "rm.term_vectors.query_prefix.note";
/// Footer key: SHA-256 of the model weights file, when the supplier knows it.
/// Informational: two exports of one model (float32, int8) differ here and are
/// still one space.
pub const META_MODEL_SHA256: &str = "rm.term_vectors.model_sha256";

/// The layout version this code writes and reads.
pub const VERSION: &str = "1";
/// The quantisation scale this code writes.
pub const SCALE: f32 = 127.0;
/// The only normalisation this code writes or accepts.
pub const NORMALISATION_L2: &str = "l2";

/// The vector space a file's rows (or a supplier's output) are in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TermVectorSpace {
    /// Model id. Compared as written.
    pub model: String,
    pub dim: usize,
    pub normalisation: String,
    pub scale: f32,
    #[serde(default)]
    pub query_prefix_label: String,
    #[serde(default)]
    pub query_prefix_note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_sha256: Option<String>,
}

impl TermVectorSpace {
    /// A space with this code's normalisation and scale.
    pub fn new(model: impl Into<String>, dim: usize) -> Self {
        TermVectorSpace {
            model: model.into(),
            dim,
            normalisation: NORMALISATION_L2.to_string(),
            scale: SCALE,
            query_prefix_label: String::new(),
            query_prefix_note: String::new(),
            model_sha256: None,
        }
    }

    /// Whether vectors of `other` may be compared with vectors of `self`:
    /// the same model id, length, normalisation and query prefixes. `Err` is
    /// the reason, worded for a response. The weights hash is not compared.
    pub fn same_space(&self, other: &TermVectorSpace) -> Result<(), String> {
        if self.model != other.model {
            return Err(format!(
                "embedded with model '{}', not '{}'",
                other.model, self.model
            ));
        }
        if self.dim != other.dim {
            return Err(format!("vectors of length {}, not {}", other.dim, self.dim));
        }
        if self.normalisation != other.normalisation {
            return Err(format!(
                "normalisation '{}', not '{}'",
                other.normalisation, self.normalisation
            ));
        }
        if self.query_prefix_label != other.query_prefix_label
            || self.query_prefix_note != other.query_prefix_note
        {
            return Err("a different query instruction".to_string());
        }
        Ok(())
    }

    /// The footer key-value pairs, in a fixed order.
    pub fn to_metadata(&self) -> Vec<(String, String)> {
        let mut out = vec![
            (META_VERSION.to_string(), VERSION.to_string()),
            (META_MODEL.to_string(), self.model.clone()),
            (META_DIM.to_string(), self.dim.to_string()),
            (META_NORMALISATION.to_string(), self.normalisation.clone()),
            (META_SCALE.to_string(), format!("{}", self.scale)),
            (
                META_QUERY_PREFIX_LABEL.to_string(),
                self.query_prefix_label.clone(),
            ),
            (
                META_QUERY_PREFIX_NOTE.to_string(),
                self.query_prefix_note.clone(),
            ),
        ];
        if let Some(h) = &self.model_sha256 {
            out.push((META_MODEL_SHA256.to_string(), h.clone()));
        }
        out
    }

    /// Read a footer back. `Err` says what is missing or unreadable; a file
    /// whose metadata cannot be read is never used.
    pub fn from_metadata<'a>(
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, String> {
        let mut version = None;
        let mut model = None;
        let mut dim = None;
        let mut normalisation = None;
        let mut scale = None;
        let mut prefix_label = String::new();
        let mut prefix_note = String::new();
        let mut sha = None;
        for (k, v) in pairs {
            match k {
                META_VERSION => version = Some(v.to_string()),
                META_MODEL => model = Some(v.to_string()),
                META_DIM => dim = v.parse::<usize>().ok(),
                META_NORMALISATION => normalisation = Some(v.to_string()),
                META_SCALE => scale = v.parse::<f32>().ok(),
                META_QUERY_PREFIX_LABEL => prefix_label = v.to_string(),
                META_QUERY_PREFIX_NOTE => prefix_note = v.to_string(),
                META_MODEL_SHA256 => sha = Some(v.to_string()),
                _ => {}
            }
        }
        match version.as_deref() {
            Some(VERSION) => {}
            Some(other) => return Err(format!("term-vector layout version '{other}' is not supported (this reader implements '{VERSION}')")),
            None => return Err("no term-vector metadata in the file footer".to_string()),
        }
        let model = model
            .filter(|m| !m.is_empty())
            .ok_or("no model id in the file footer")?;
        let dim = dim
            .filter(|d| *d > 0)
            .ok_or("no vector length in the file footer")?;
        let normalisation = normalisation.ok_or("no normalisation in the file footer")?;
        if normalisation != NORMALISATION_L2 {
            return Err(format!("normalisation '{normalisation}' is not supported"));
        }
        let scale = scale
            .filter(|s| *s > 0.0)
            .ok_or("no quantisation scale in the file footer")?;
        Ok(TermVectorSpace {
            model,
            dim,
            normalisation,
            scale,
            query_prefix_label: prefix_label,
            query_prefix_note: prefix_note,
            model_sha256: sha,
        })
    }
}

/// The key a string is stored under: the first 32 hex digits of the SHA-256 of
/// its UTF-8 bytes, exactly as written (no trimming, no case folding). In
/// DuckDB: `substr(sha256(text), 1, 32)`.
pub fn term_key(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    crate::hex(&digest[..16])
}

/// Quantise one L2-normalised vector: `round(x · scale)` clamped to ±127.
pub fn quantize(v: &[f32], scale: f32) -> Vec<i8> {
    v.iter()
        .map(|x| (x * scale).round().clamp(-127.0, 127.0) as i8)
        .collect()
}

/// Something that turns strings into vectors of one declared space: the
/// embedding SUPPLIER. The emitter calls it for a head's strings; a resolver's
/// caller calls it for a guess. Implementations live outside the format (the
/// ONNX one is `ros-madair-embed`); nothing in a reader depends on one.
pub trait Embedder {
    fn space(&self) -> &TermVectorSpace;
    /// One L2-normalised vector of `space().dim` per text, in order. The texts
    /// are embedded AS GIVEN: a caller that wants a query prefix adds it.
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String>;
    /// How the supplier's tokenizer reads `text`: per word, the pieces it was
    /// cut into, as they are written in the text (`perspex` → `[["per", "sp",
    /// "ex"]]`). A word in ONE piece is a word the model has an entry for; a
    /// word in several is spelt out to it, and its vector is then partly a
    /// function of its letters. `None` (the default) when the supplier cannot
    /// say; a resolver then makes no such distinction.
    fn pieces(&self, _text: &str) -> Option<Vec<Vec<String>>> {
        None
    }
    /// The least cosine at which this model's similarity to a label, and to a
    /// note, is worth offering as a match by meaning, when the supplier's
    /// configuration says (`(label, note)`). `None` (the default) leaves it to
    /// the resolver, which knows the models it was measured with.
    fn floors(&self) -> Option<(f32, f32)> {
        None
    }
}

/// A deterministic, model-free [`Embedder`]: a hashed bag of the text's
/// lowercased words and character trigrams. NOT semantic. It exists so the
/// file, the layer rule and the tier cut can be tested (and a pipeline
/// exercised) without a model; strings sharing words get nearby vectors and
/// identical strings identical ones, which is all those tests need.
#[derive(Debug, Clone)]
pub struct HashingEmbedder {
    space: TermVectorSpace,
}

impl HashingEmbedder {
    pub fn new(model: impl Into<String>, dim: usize) -> Self {
        HashingEmbedder {
            space: TermVectorSpace::new(model, dim.max(1)),
        }
    }
}

impl Embedder for HashingEmbedder {
    fn space(&self) -> &TermVectorSpace {
        &self.space
    }

    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        let dim = self.space.dim;
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = vec![0f32; dim];
                let lower = t.to_lowercase();
                let mut bump = |feature: &[u8], weight: f32| {
                    let mut h = Sha256::new();
                    h.update(self.space.model.as_bytes());
                    h.update([0u8]);
                    h.update(feature);
                    let d = h.finalize();
                    let at = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as usize % dim;
                    let sign = if d[4] & 1 == 0 { 1.0 } else { -1.0 };
                    v[at] += sign * weight;
                };
                for word in lower
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| !w.is_empty())
                {
                    bump(word.as_bytes(), 2.0);
                    let chars: Vec<char> = word.chars().collect();
                    for w in chars.windows(3) {
                        let g: String = w.iter().collect();
                        bump(g.as_bytes(), 1.0);
                    }
                }
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm > 0.0 {
                    for x in &mut v {
                        *x /= norm;
                    }
                } else {
                    v[0] = 1.0;
                }
                v
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_the_truncated_sha256_of_the_exact_text() {
        let k = term_key("gold");
        assert_eq!(k, "24d7f03d8dc3c3666969e6fa5bb1fac4");
        assert!(k
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(k, term_key("gold"));
        assert_ne!(k, term_key("Gold"));
        assert_ne!(k, term_key("gold "));
        // sha256("") is the well-known e3b0c442…
        assert_eq!(term_key(""), "e3b0c44298fc1c149afbf4c8996fb924");
    }

    #[test]
    fn quantise_rounds_and_clamps() {
        assert_eq!(
            quantize(&[0.0, 1.0, -1.0, 0.5, 2.0, -2.0], SCALE),
            vec![0, 127, -127, 64, 127, -127]
        );
    }

    #[test]
    fn metadata_round_trips_and_names_what_is_missing() {
        let mut space = TermVectorSpace::new("BAAI/bge-small-en-v1.5", 384);
        space.query_prefix_note =
            "Represent this sentence for searching relevant passages: ".into();
        space.model_sha256 = Some("ab".into());
        let meta = space.to_metadata();
        let back =
            TermVectorSpace::from_metadata(meta.iter().map(|(k, v)| (k.as_str(), v.as_str())))
                .unwrap();
        assert_eq!(back, space);
        let none: Vec<(&str, &str)> = vec![("other", "x")];
        assert!(TermVectorSpace::from_metadata(none)
            .unwrap_err()
            .contains("no term-vector metadata"));
        let partial = vec![(META_VERSION, VERSION), (META_MODEL, "m")];
        assert!(TermVectorSpace::from_metadata(partial)
            .unwrap_err()
            .contains("vector length"));
        let future = vec![(META_VERSION, "9")];
        assert!(TermVectorSpace::from_metadata(future)
            .unwrap_err()
            .contains("not supported"));
    }

    #[test]
    fn spaces_differ_by_model_length_or_instruction_not_by_weights_hash() {
        let a = TermVectorSpace::new("m", 8);
        let mut same = a.clone();
        same.model_sha256 = Some("ff".into());
        assert!(a.same_space(&same).is_ok());
        assert!(a
            .same_space(&TermVectorSpace::new("n", 8))
            .unwrap_err()
            .contains("model 'n'"));
        assert!(a
            .same_space(&TermVectorSpace::new("m", 16))
            .unwrap_err()
            .contains("length 16"));
        let mut prefixed = a.clone();
        prefixed.query_prefix_note = "query: ".into();
        assert!(a.same_space(&prefixed).is_err());
    }

    #[test]
    fn the_hashing_embedder_is_deterministic_normalised_and_model_keyed() {
        let e = HashingEmbedder::new("toy-a", 32);
        let v = e
            .embed(&["gold alloy", "gold alloy", "obsidian", ""])
            .unwrap();
        assert_eq!(v[0], v[1]);
        assert_ne!(v[0], v[2]);
        for x in &v {
            let n: f32 = x.iter().map(|a| a * a).sum::<f32>().sqrt();
            assert!((n - 1.0).abs() < 1e-5);
        }
        let other = HashingEmbedder::new("toy-b", 32)
            .embed(&["gold alloy"])
            .unwrap();
        assert_ne!(v[0], other[0]);
    }
}
