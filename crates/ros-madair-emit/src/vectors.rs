// SPDX-License-Identifier: AGPL-3.0-or-later
//! `terms_vectors.parquet` — one embedding vector per distinct string the head
//! carries, so a reader can match a guess by meaning. Layout, footer metadata
//! and the quantisation: [`ros_madair_format::term_vectors`].
//!
//! Opt-in. The file is written only when an [`Embedder`] is given: by
//! [`add_term_vectors`] (any supplier, on an emitted head), or during an emit
//! when `ROS_MADAIR_EMIT_VECTORS_MODEL` (CLI `--vectors-model <dir>`) names a
//! model directory and the crate was built with the `vectors` feature (the
//! ONNX supplier, `ros-madair-embed`). Without either the head is exactly what
//! it was.
//!
//! # Which strings
//!
//! The strings are READ BACK FROM THE HEAD, not from the emitter's inputs:
//!
//! - **`label` channel**: every distinct non-empty `text` of the head's own
//!   `concept_labels.parquet` with kind `collection`, `pref`, `alt` or
//!   `hidden`; and, from the model graphs, each remaining model's name, its
//!   slug as words and its class labels, and each remaining field's name, its
//!   alias as words and its class and property labels.
//! - **`note` channel**: every distinct non-empty `note` text of that labels
//!   file, and each remaining field's description.
//!
//! "Remaining" is the tier's own rule ([`crate::tiervocab`]): a model the tier
//! does not exclude, a node whose nodegroup the tier does not exclude. Since
//! the labels file of a tiered head is already cut to the vocabulary its
//! remaining fields use, a tiered head has vectors for exactly the strings it
//! still carries and for no other: the vector of a string is a lossy function
//! of it, so this is the same disclosure rule as for the labels themselves.
//! Ancestors are NOT blended in: one vector per string, the same vector
//! wherever the string occurs.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

use alizarin_core::graph::StaticGraph;
use arrow::array::{Int8Array, ListArray, StringArray};
use arrow::buffer::OffsetBuffer;
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::metadata::KeyValue;
use parquet::file::properties::WriterProperties;
use ros_madair_format::term_vectors::{
    quantize, term_key, Embedder, TermVectorSpace, CHANNEL_LABEL, CHANNEL_NOTE,
};
use ros_madair_format::{Manifest, TERM_VECTORS_FILE};
use ros_madair_handlers::ontology;
use ros_madair_resolve::onto::label_forms;

use crate::EmitError;

/// Rows per row group: a vector is `dim` bytes, so a group is about 1.5 MB at
/// 384 dimensions.
const ROW_GROUP_SIZE: usize = 4096;

/// The environment variable (CLI `--vectors-model`) naming the model directory.
pub const MODEL_ENV: &str = "ROS_MADAIR_EMIT_VECTORS_MODEL";
/// Intra-op threads for the ONNX supplier (default: the runtime's choice).
pub const THREADS_ENV: &str = "ROS_MADAIR_EMIT_VECTORS_THREADS";

/// The distinct strings of a head, per channel, sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TermStrings {
    pub labels: BTreeSet<String>,
    pub notes: BTreeSet<String>,
}

impl TermStrings {
    fn label(&mut self, s: &str) {
        if !s.trim().is_empty() {
            self.labels.insert(s.to_string());
        }
    }
    fn note(&mut self, s: &str) {
        if !s.trim().is_empty() {
            self.notes.insert(s.to_string());
        }
    }
}

/// What [`write_term_vectors`] wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct TermVectorStats {
    pub labels: usize,
    pub notes: usize,
    pub bytes: u64,
    /// Seconds spent in the embedder.
    pub embed_seconds: f64,
    pub space: TermVectorSpace,
}

fn slug_words(name: &str) -> String {
    let mut s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    while s.contains("  ") {
        s = s.replace("  ", " ");
    }
    s.trim().to_string()
}

/// The schema strings of one model graph that remain under the tier's field
/// cut: the forms a resolver matches a model or field guess against.
pub fn schema_term_strings(
    graph: &StaticGraph,
    exclude_nodegroups: &HashSet<String>,
    out: &mut TermStrings,
) {
    // English, else the lowest language tag (the manifest slug's rule), not
    // `display_name()`, whose choice among several languages is not stable.
    let name = {
        let t = &graph.name.translations;
        let mut all: Vec<(&String, &String)> = t.iter().collect();
        all.sort();
        t.get("en")
            .cloned()
            .or_else(|| all.first().map(|(_, v)| (*v).clone()))
            .unwrap_or_default()
    };
    out.label(&name);
    out.label(&slug_words(&name));
    for class in ontology::model_classes(graph) {
        for form in label_forms(&class) {
            out.label(&form);
        }
    }
    for node in graph.nodes_slice() {
        if node
            .nodegroup_id
            .as_deref()
            .is_some_and(|ng| exclude_nodegroups.contains(ng))
        {
            continue;
        }
        out.label(&node.name);
        if let Some(alias) = node.alias.as_deref() {
            out.label(&alias.replace('_', " "));
        }
        let mut terms = ontology::node_classes(node);
        terms.extend(ontology::link_properties(graph, node));
        terms.extend(ontology::property_into(graph, node));
        for term in terms {
            for form in label_forms(&term) {
                out.label(&form);
            }
        }
        if let Some(d) = node.description.as_ref().map(|d| d.to_string_default()) {
            out.note(&d);
        }
    }
}

/// The vocabulary strings a head carries, from its own `concept_labels.parquet`
/// (nothing when it has none).
pub fn vocabulary_term_strings(head_dir: &Path, out: &mut TermStrings) -> Result<(), EmitError> {
    let path = head_dir.join(ros_madair_format::CONCEPT_LABELS_FILE);
    if !path.is_file() {
        return Ok(());
    }
    let conn = duckdb::Connection::open_in_memory()?;
    let mut stmt = conn.prepare(&format!(
        "SELECT DISTINCT kind, text FROM read_parquet('{}') WHERE text <> ''",
        path.to_string_lossy().replace('\'', "''")
    ))?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (kind, text) = row?;
        if kind == "note" {
            out.note(&text);
        } else {
            out.label(&text);
        }
    }
    Ok(())
}

/// Embed `strings` and write `path`. The rows are sorted by `(channel, key)`
/// and the footer names the embedder's space, so the file's bytes depend only
/// on the strings and on the vectors the supplier returns.
pub fn write_term_vectors(
    path: &Path,
    strings: &TermStrings,
    embedder: &dyn Embedder,
) -> Result<TermVectorStats, EmitError> {
    let space = embedder.space().clone();
    let dim = space.dim;
    let started = std::time::Instant::now();
    // (channel, key, vector), one per distinct string per channel.
    let mut rows: Vec<(&'static str, String, Vec<i8>)> =
        Vec::with_capacity(strings.labels.len() + strings.notes.len());
    for (channel, set) in [
        (CHANNEL_LABEL, &strings.labels),
        (CHANNEL_NOTE, &strings.notes),
    ] {
        let texts: Vec<&str> = set.iter().map(String::as_str).collect();
        for chunk in texts.chunks(256) {
            let vectors = embedder
                .embed(chunk)
                .map_err(|e| format!("term vectors: {e}"))?;
            if vectors.len() != chunk.len() {
                return Err(format!(
                    "term vectors: the embedder returned {} vectors for {} strings",
                    vectors.len(),
                    chunk.len()
                )
                .into());
            }
            for (text, v) in chunk.iter().zip(vectors) {
                if v.len() != dim {
                    return Err(format!(
                        "term vectors: the embedder returned a vector of length {}, not {dim}",
                        v.len()
                    )
                    .into());
                }
                rows.push((channel, term_key(text), quantize(&v, space.scale)));
            }
        }
    }
    let embed_seconds = started.elapsed().as_secs_f64();
    rows.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(&b.1)));
    // Two strings with one key (a 128-bit collision) would be one row; keep the first.
    rows.dedup_by(|b, a| a.0 == b.0 && a.1 == b.1);

    let schema = Arc::new(Schema::new(vec![
        Field::new("channel", DataType::Utf8, false),
        Field::new("key", DataType::Utf8, false),
        Field::new(
            "vec",
            DataType::List(Arc::new(Field::new("item", DataType::Int8, false))),
            false,
        ),
    ]));
    let metadata: Vec<KeyValue> = space
        .to_metadata()
        .into_iter()
        .map(|(k, v)| KeyValue::new(k, v))
        .collect();
    // zstd at a fixed level for stable bytes. int8 vectors are close to
    // incompressible; the keys are hashes.
    let props = WriterProperties::builder()
        .set_max_row_group_row_count(Some(ROW_GROUP_SIZE))
        .set_compression(Compression::ZSTD(ZstdLevel::try_new(3)?))
        .set_key_value_metadata(Some(metadata))
        .build();
    let file = fs::File::create(path)?;
    let mut writer = ArrowWriter::try_new(file, schema.clone(), Some(props))?;
    for chunk in rows.chunks(ROW_GROUP_SIZE) {
        let mut flat: Vec<i8> = Vec::with_capacity(chunk.len() * dim);
        for r in chunk {
            flat.extend_from_slice(&r.2);
        }
        let vec = ListArray::try_new(
            Arc::new(Field::new("item", DataType::Int8, false)),
            OffsetBuffer::from_lengths(std::iter::repeat_n(dim, chunk.len())),
            Arc::new(Int8Array::from(flat)),
            None,
        )?;
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(StringArray::from_iter_values(chunk.iter().map(|r| r.0))),
                Arc::new(StringArray::from_iter_values(
                    chunk.iter().map(|r| r.1.as_str()),
                )),
                Arc::new(vec),
            ],
        )?;
        writer.write(&batch)?;
    }
    writer.close()?;
    Ok(TermVectorStats {
        labels: rows.iter().filter(|r| r.0 == CHANNEL_LABEL).count(),
        notes: rows.iter().filter(|r| r.0 == CHANNEL_NOTE).count(),
        bytes: fs::metadata(path)?.len(),
        embed_seconds,
        space,
    })
}

/// The strings of the head in `head_dir`: its vocabulary, and the schema
/// strings of `graphs` that remain under the given exclusions.
pub fn head_term_strings(
    head_dir: &Path,
    graphs: &[&StaticGraph],
    exclude_models: &HashSet<String>,
    exclude_nodegroups: &HashSet<String>,
) -> Result<TermStrings, EmitError> {
    let mut strings = TermStrings::default();
    vocabulary_term_strings(head_dir, &mut strings)?;
    for g in graphs {
        if exclude_models.contains(g.graph_id()) {
            continue;
        }
        schema_term_strings(g, exclude_nodegroups, &mut strings);
    }
    Ok(strings)
}

/// Write `terms_vectors.parquet` into `head_dir` (replacing one already
/// there). `Ok(None)`, and no file, when the head has no string to embed.
pub fn write_head_term_vectors(
    head_dir: &Path,
    graphs: &[&StaticGraph],
    exclude_models: &HashSet<String>,
    exclude_nodegroups: &HashSet<String>,
    embedder: &dyn Embedder,
) -> Result<Option<TermVectorStats>, EmitError> {
    let path = head_dir.join(TERM_VECTORS_FILE);
    let _ = fs::remove_file(&path);
    let strings = head_term_strings(head_dir, graphs, exclude_models, exclude_nodegroups)?;
    if strings.labels.is_empty() && strings.notes.is_empty() {
        return Ok(None);
    }
    let stats = write_term_vectors(&path, &strings, embedder)?;
    if std::env::var_os("ROS_MADAIR_EMIT_TIMINGS").is_some() {
        eprintln!(
            "ros-madair-emit: {TERM_VECTORS_FILE}: {} label + {} note vectors ({}, {} d), {} bytes, embedding {:.3}s",
            stats.labels, stats.notes, stats.space.model, stats.space.dim, stats.bytes, stats.embed_seconds
        );
    }
    Ok(Some(stats))
}

/// Add (or replace) the term vectors of an ALREADY EMITTED head, then rebuild
/// its manifest so the file is listed and the `snapshot_id` covers it.
///
/// The tier exclusions are read from the head's own manifest, so a tiered head
/// gets vectors only for what it still carries. `data_dir` is the emit input
/// directory (its `graphs/`), for the schema strings; `None` embeds the
/// vocabulary only.
///
/// The snapshot id CHANGES (a file was added), so an `attestations.json`
/// written for the old id no longer verifies: the head must be signed again.
/// Returns the stats and whether a now-stale signature was left in place.
pub fn add_term_vectors(
    head_dir: &Path,
    data_dir: Option<&Path>,
    embedder: &dyn Embedder,
) -> Result<(Option<TermVectorStats>, bool), EmitError> {
    let manifest_path = head_dir.join("manifest.json");
    let mut manifest: Manifest = serde_json::from_slice(&fs::read(&manifest_path)?)?;
    let (exclude_models, exclude_nodegroups): (HashSet<String>, HashSet<String>) =
        match &manifest.tier {
            Some(t) => (
                t.exclude_models.iter().cloned().collect(),
                t.exclude_nodegroups.iter().cloned().collect(),
            ),
            None => Default::default(),
        };
    let models = match data_dir {
        Some(d) => crate::input::load_graphs(d)?,
        None => Vec::new(),
    };
    let graphs: Vec<&StaticGraph> = models.iter().map(|m| &m.graph).collect();
    let stats = write_head_term_vectors(
        head_dir,
        &graphs,
        &exclude_models,
        &exclude_nodegroups,
        embedder,
    )?;
    manifest.snapshot_id = String::new();
    manifest.artifacts = crate::manifest::hash_parquet_artifacts(head_dir)?;
    manifest.snapshot_id = ros_madair_format::snapshot_id(
        &manifest.artifacts,
        &ros_madair_format::manifest_digest_bytes(&manifest)?,
    );
    fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;
    Ok((stats, head_dir.join("attestations.json").is_file()))
}

/// The ONNX supplier named by [`MODEL_ENV`], when the crate was built with it.
#[cfg(feature = "vectors")]
pub fn embedder_from_env() -> Result<Option<Box<dyn Embedder>>, EmitError> {
    let Some(dir) = std::env::var_os(MODEL_ENV).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let threads = std::env::var(THREADS_ENV)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let e = ros_madair_embed::OnnxEmbedder::open(Path::new(&dir), threads)?;
    Ok(Some(Box::new(e)))
}

/// Without the `vectors` feature there is no supplier: asking for one is an
/// error, never a silent no-op.
#[cfg(not(feature = "vectors"))]
pub fn embedder_from_env() -> Result<Option<Box<dyn Embedder>>, EmitError> {
    if std::env::var_os(MODEL_ENV).is_some_and(|v| !v.is_empty()) {
        return Err(format!(
            "{MODEL_ENV} is set, but this ros-madair-emit was built without the `vectors` feature (no embedding supplier). Rebuild with `--features vectors`."
        )
        .into());
    }
    Ok(None)
}

/// The emit's own step, run after the vocabulary files and before the
/// manifest: remove a vector file an earlier emit left in `out` (it may name
/// strings this head no longer carries), then write a new one if a model is
/// configured.
pub(crate) fn emit_step(
    out: &Path,
    models: &[crate::input::LoadedModel],
    tier: Option<&crate::TierFilter>,
) -> Result<(), EmitError> {
    let _ = fs::remove_file(out.join(TERM_VECTORS_FILE));
    let Some(embedder) = embedder_from_env()? else {
        return Ok(());
    };
    let empty = HashSet::new();
    let graphs: Vec<&StaticGraph> = models.iter().map(|m| &m.graph).collect();
    write_head_term_vectors(
        out,
        &graphs,
        tier.map(|t| &t.exclude_models).unwrap_or(&empty),
        tier.map(|t| &t.exclude_nodegroups).unwrap_or(&empty),
        embedder.as_ref(),
    )?;
    Ok(())
}
