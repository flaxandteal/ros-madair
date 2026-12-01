// SPDX-License-Identifier: AGPL-3.0-or-later
//! The optional native full-text index: `text_<graphid>.parquet`, an inverted
//! index (one posting per term × resource × field) sorted by term. Schema,
//! tokeniser and footer metadata are the shared contract in
//! [`ros_madair_format::text`]; this module is the writer.
//!
//! **Opt-in.** Nothing here runs unless a model's [`ClusterConfig::text`] is
//! `Some` (CLI `--text-index` / `--text-fields` / `--text-all-strings`). With it
//! off the emitter writes exactly the files it wrote before, byte for byte.
//!
//! **Built after the tier cut.** Postings are collected from the same resource
//! stream the other stores are, AFTER the row cut (a resource or model the tier
//! excludes never reaches [`append_resource_postings`]) and with the same field
//! cut (a tile of an excluded nodegroup contributes no token). So the file holds
//! no token of anything the tier withholds — absence, not filtering. What it
//! DOES hold from a tiered head is what that head's other files already carry:
//! the kept tiles' strings, and the descriptor `name`/`description` exactly as
//! the `resources_*` entry table has them.
//!
//! [`ClusterConfig::text`]: crate::ClusterConfig

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use alizarin_core::graph::{StaticGraph, StaticResource};
use duckdb::{params, Connection};
use ros_madair_format::text::{
    is_text_datatype, tokenize, FieldStats, TextStats, DESCRIPTOR_NODEGROUP, FIELD_DESCRIPTION,
    FIELD_NAME, KV_FIELDS, KV_STATS, KV_TOKENIZER, TOKENIZER_ID,
};

use crate::parquet::StageAppenders;
use crate::EmitError;

/// What one model's text index covers. `None` on [`crate::ClusterConfig::text`]
/// (the default) = no index, no file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextIndexConfig {
    /// Index the resource descriptors `name` and `description` (the values the
    /// `resources_*` entry table carries). Default `true`.
    pub descriptors: bool,
    /// Node ALIASES whose string values are indexed — the analogue of
    /// `render_fields`. An alias a graph does not have is skipped (one config can
    /// serve several models); an alias that names a non-string node is an error.
    pub fields: Vec<String>,
    /// Index EVERY `string` / `non-localized-string` node of the model (then
    /// `fields` adds nothing).
    pub all_string_nodes: bool,
    /// Rows per Parquet row group of the text store; `None` =
    /// [`ros_madair_format::text::DEFAULT_TEXT_ROW_GROUP_SIZE`]. Independent of
    /// the model's `ClusterConfig::row_group_size` (see that constant for why).
    pub row_group_size: Option<usize>,
}

impl Default for TextIndexConfig {
    fn default() -> Self {
        Self {
            descriptors: true,
            fields: Vec::new(),
            all_string_nodes: false,
            row_group_size: None,
        }
    }
}

impl TextIndexConfig {
    /// The index the CLI asked for, from the environment its flags set:
    /// `ROS_MADAIR_EMIT_TEXT_INDEX` (truthy = on, descriptors only),
    /// `ROS_MADAIR_EMIT_TEXT_FIELDS` (comma-separated node aliases, or `*` for
    /// every string node; implies on). `None` when neither asks for an index.
    pub fn from_env() -> Option<Self> {
        let truthy = |name: &str| {
            matches!(
                std::env::var(name)
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase()
                    .as_str(),
                "1" | "true" | "on" | "yes"
            )
        };
        let fields_var = std::env::var("ROS_MADAIR_EMIT_TEXT_FIELDS").unwrap_or_default();
        let mut all = false;
        let mut fields = Vec::new();
        for f in fields_var.split(',').map(str::trim).filter(|f| !f.is_empty()) {
            if f == "*" {
                all = true;
            } else {
                fields.push(f.to_string());
            }
        }
        if !truthy("ROS_MADAIR_EMIT_TEXT_INDEX") && !all && fields.is_empty() {
            return None;
        }
        Some(Self {
            descriptors: true,
            fields,
            all_string_nodes: all,
            row_group_size: None,
        })
    }

    /// Refuse a config that names a non-string node of `graph` — it would index
    /// nothing, silently.
    pub(crate) fn validate(&self, graph: &StaticGraph) -> Result<(), EmitError> {
        for alias in &self.fields {
            if let Some(node) = graph.get_node_by_alias(alias) {
                if !is_text_datatype(&node.datatype) {
                    return Err(format!(
                        "text index: field '{alias}' of graph {} is a '{}' node — only string \
                         nodes can be text-indexed",
                        graph.graphid, node.datatype
                    )
                    .into());
                }
            }
        }
        Ok(())
    }
}

/// The DDL of the two text stage tables (created for every emit; they stay empty
/// unless a model's index is on). `text_stage` holds the postings;
/// `text_docs_stage` one row per (resource, field) with the field's length, which
/// the corpus statistics are summed from without touching the postings.
/// `text_fields_stage` lists the fields a model's index covers
/// ([`stage_indexed_fields`]), with or without a posting.
pub(crate) const STAGE_DDL: &str = "
    CREATE TABLE text_stage (
      model_slug VARCHAR, term VARCHAR, resource_id VARCHAR, nodegroup_id VARCHAR,
      node_id VARCHAR, tile_id VARCHAR, tf INTEGER, dl INTEGER, seq UBIGINT);
    CREATE TABLE text_docs_stage (
      model_slug VARCHAR, resource_id VARCHAR, node_id VARCHAR, dl INTEGER);
    CREATE TABLE text_fields_stage (model_slug VARCHAR, node_id VARCHAR);";

/// The plain strings inside a string-node value: a bare string
/// (`non-localized-string`), or Arches' localised object
/// `{"<lang>": {"value": "…", "direction": …}}` / `{"<lang>": "…"}` — every
/// language, in language-code order (so the token stream is deterministic).
fn value_strings(value: &serde_json::Value) -> Vec<&str> {
    use serde_json::Value;
    match value {
        Value::String(s) => vec![s.as_str()],
        Value::Object(m) => {
            let mut langs: Vec<(&String, &Value)> = m.iter().collect();
            langs.sort_unstable_by(|a, b| a.0.cmp(b.0));
            langs
                .into_iter()
                .filter_map(|(_, v)| match v {
                    Value::String(s) => Some(s.as_str()),
                    Value::Object(o) => o.get("value").and_then(Value::as_str),
                    _ => None,
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// One field of one resource: per TILE KEY, term → occurrences; and the field's
/// total token count over all its tiles.
///
/// The tile key is the tile's id where a resource can hold SEVERAL tiles of the
/// field's nodegroup — a cardinality-n nodegroup, or one nested under a parent
/// nodegroup ([`keyed_by_tile`]) — so that a stacked reader can hide one tile's
/// words when a higher layer replaces that tile and keep the words of the
/// field's other tiles (`docs/design/layer-composition.md`). It is `None` for a
/// top-level cardinality-1 nodegroup (one tile per resource: the
/// `(resource, nodegroup)` pair already names it) and for the descriptors,
/// which is what keeps the column from costing anything for such fields: a
/// tile id per posting is as large as the rest of the posting.
#[derive(Default)]
struct FieldTokens {
    tf: BTreeMap<Option<String>, BTreeMap<String, i32>>,
    dl: i32,
}

impl FieldTokens {
    fn add(&mut self, tile_id: Option<&str>, text: &str) {
        for token in tokenize(text) {
            *self
                .tf
                .entry(tile_id.map(str::to_string))
                .or_default()
                .entry(token)
                .or_insert(0) += 1;
            self.dl += 1;
        }
    }
}

/// Tokenise one resource's indexed text and append its postings to the stage.
/// Called once per resource that survived the tier's ROW cut; `exclude_nodegroups`
/// is the tier's FIELD cut and is applied here, to the tiles, exactly as the
/// tile/concept/edge stores apply it — a token of an excluded nodegroup is never
/// staged, so it cannot reach the file.
pub(crate) fn append_resource_postings(
    stage: &mut StageAppenders<'_>,
    model_slug: &str,
    r: &StaticResource,
    graph: &StaticGraph,
    cfg: &TextIndexConfig,
    exclude_nodegroups: &HashSet<String>,
) -> Result<(), EmitError> {
    // (nodegroup, node) → tokens. BTreeMap: postings are staged in a fixed order.
    let mut fields: BTreeMap<(String, String), FieldTokens> = BTreeMap::new();
    if cfg.descriptors {
        let d = &r.resourceinstance.descriptors;
        for (field, text) in [(FIELD_NAME, &d.name), (FIELD_DESCRIPTION, &d.description)] {
            if let Some(text) = text {
                fields
                    .entry((DESCRIPTOR_NODEGROUP.to_string(), field.to_string()))
                    .or_default()
                    .add(None, text);
            }
        }
    }
    if cfg.all_string_nodes || !cfg.fields.is_empty() {
        // Per nodegroup: are its postings keyed by tile?
        let mut keyed: std::collections::HashMap<&str, bool> = std::collections::HashMap::new();
        for tile in r.tiles.iter().flatten() {
            // The tier FIELD cut. Must stay the first thing done with a tile.
            if exclude_nodegroups.contains(tile.nodegroup_id.as_str()) {
                continue;
            }
            for (node_id, value) in &tile.data {
                if value.is_null() {
                    continue;
                }
                let Some(node) = graph.get_node_by_id(node_id) else {
                    continue;
                };
                if !is_text_datatype(&node.datatype) {
                    continue;
                }
                let wanted = cfg.all_string_nodes
                    || node
                        .alias
                        .as_deref()
                        .is_some_and(|a| cfg.fields.iter().any(|f| f == a));
                if !wanted {
                    continue;
                }
                let entry = fields
                    .entry((tile.nodegroup_id.clone(), node_id.clone()))
                    .or_default();
                for s in value_strings(value) {
                    let by_tile = *keyed
                        .entry(tile.nodegroup_id.as_str())
                        .or_insert_with(|| keyed_by_tile(graph, &tile.nodegroup_id));
                    entry.add(tile.tileid.as_deref().filter(|_| by_tile), s);
                }
            }
        }
    }
    let rid = &r.resourceinstance.resourceinstanceid;
    for ((nodegroup, node), tokens) in &fields {
        if tokens.dl == 0 {
            continue;
        }
        stage
            .text_docs
            .append_row(params![model_slug, rid, node, tokens.dl])?;
        for (tile_id, terms) in &tokens.tf {
            for (term, tf) in terms {
                let seq = stage.next_seq();
                stage.text.append_row(params![
                    model_slug, term, rid, nodegroup, node, tile_id, tf, tokens.dl, seq
                ])?;
            }
        }
    }
    Ok(())
}

/// Whether the postings of `nodegroup_id` carry their tile's id: a resource can
/// hold more than one tile of it (cardinality-n, or nested under a parent
/// nodegroup, where there is one tile per parent tile). A nodegroup the graph
/// does not know is keyed, to be safe.
pub(crate) fn keyed_by_tile(graph: &StaticGraph, nodegroup_id: &str) -> bool {
    match graph.get_nodegroup_by_id(nodegroup_id) {
        Some(ng) => {
            ng.cardinality.as_deref() == Some("n")
                || ng.parentnodegroup_id.as_deref().is_some_and(|p| !p.is_empty())
        }
        None => true,
    }
}

/// The corpus statistics of one model's staged postings (see [`TextStats`]).
fn stage_stats(conn: &Connection, slug: &str) -> Result<TextStats, EmitError> {
    let docs: i64 = conn.query_row(
        "SELECT count(DISTINCT resource_id) FROM text_docs_stage WHERE model_slug = ?",
        params![slug],
        |r| r.get(0),
    )?;
    let mut stats = TextStats {
        docs: docs.max(0) as u64,
        fields: BTreeMap::new(),
    };
    let mut stmt = conn.prepare(
        "SELECT node_id, count(*), sum(dl)::BIGINT FROM text_docs_stage \
         WHERE model_slug = ? GROUP BY node_id ORDER BY node_id",
    )?;
    let rows = stmt.query_map(params![slug], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
    })?;
    for row in rows {
        let (node, docs, len) = row?;
        stats.fields.insert(
            node,
            FieldStats {
                docs: docs.max(0) as u64,
                len: len.max(0) as u64,
            },
        );
    }
    Ok(stats)
}

/// The `node_id`s `cfg` indexes for `graph`, sorted: the descriptors and the
/// selected string nodes, whether or not any resource has a value for them.
/// A node in `exclude_nodegroups` (the tier's field cut) is not indexed and is
/// not listed — its id must not reach the file.
pub(crate) fn indexed_fields(
    cfg: &TextIndexConfig,
    graph: &StaticGraph,
    exclude_nodegroups: &HashSet<String>,
) -> Vec<String> {
    let mut out: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    if cfg.descriptors {
        out.insert(FIELD_NAME.to_string());
        out.insert(FIELD_DESCRIPTION.to_string());
    }
    for node in graph.nodes_slice() {
        if !is_text_datatype(&node.datatype) {
            continue;
        }
        let Some(ng) = node.nodegroup_id.as_deref() else {
            continue;
        };
        if exclude_nodegroups.contains(ng) {
            continue;
        }
        let wanted = cfg.all_string_nodes
            || node
                .alias
                .as_deref()
                .is_some_and(|a| cfg.fields.iter().any(|f| f == a));
        if wanted {
            out.insert(node.nodeid.clone());
        }
    }
    out.into_iter().collect()
}

/// Record [`indexed_fields`] for one model in the stage, for
/// [`write_text_store`] to put in the store's footer ([`KV_FIELDS`]). Called
/// once per model whose index is on, before its store is written.
pub(crate) fn stage_indexed_fields(
    conn: &Connection,
    slug: &str,
    graph: &StaticGraph,
    cfg: &TextIndexConfig,
    exclude_nodegroups: &HashSet<String>,
) -> Result<(), EmitError> {
    conn.execute(
        "DELETE FROM text_fields_stage WHERE model_slug = ?",
        params![slug],
    )?;
    for node in indexed_fields(cfg, graph, exclude_nodegroups) {
        conn.execute(
            "INSERT INTO text_fields_stage VALUES (?, ?)",
            params![slug, node],
        )?;
    }
    Ok(())
}

/// The `KV_METADATA` clause carrying the tokeniser id, `stats` and — when the
/// model's indexed fields were staged — which fields the store indexes.
pub(crate) fn kv_metadata(stats: &TextStats, fields: Option<&[String]>) -> Result<String, EmitError> {
    let lit = |s: &str| s.replace('\'', "''");
    let fields = match fields {
        Some(fields) => format!(", '{}': '{}'", KV_FIELDS, lit(&serde_json::to_string(fields)?)),
        None => String::new(),
    };
    Ok(format!(
        "KV_METADATA {{'{}': '{}', '{}': '{}'{fields}}}",
        KV_TOKENIZER,
        lit(TOKENIZER_ID),
        KV_STATS,
        lit(&serde_json::to_string(stats)?)
    ))
}

/// `COPY` one model's staged postings to `path`, sorted `(term, resource_id,
/// nodegroup_id, node_id)` so a term — or a term prefix — is one contiguous run
/// and a probe prunes on the row-group min/max of `term`. The sort is DuckDB's
/// external (disk-spilling) sort under the stage's memory limit, like every other
/// store's. `seq` ends the key so the order is total even if a resource id occurs
/// twice in the input. Returns the number of postings written.
///
/// **No Bloom filters** (`WRITE_BLOOM_FILTER false`). DuckDB writes one per row
/// group for every dictionary-encoded column, and its reader probes it for any
/// equality filter the min/max cannot decide — column by column, before another
/// column's statistics get to prune the row group. Every text query carries
/// `graph_id = …` (constant per file, so never decided by min/max): over HTTP
/// that was one 47-byte request PER ROW GROUP on a reader's first query
/// (measured: 297 requests, 1.6 s on localhost, for a 9.7M-posting store). The
/// filters buy nothing here — `term` is the sort key, so its min/max prune
/// exactly — so they are not written.
///
/// The footer carries the tokeniser id and the statistics BM25 needs (document
/// count; per field, document count and total length) as key-value metadata —
/// see `docs/design/text-index.md` for why the footer and not reserved rows.
pub(crate) fn write_text_store(
    conn: &Connection,
    slug: &str,
    graph_id: &str,
    path: &Path,
    row_group_size: usize,
) -> Result<usize, EmitError> {
    let lit = |s: &str| s.replace('\'', "''");
    let started = std::time::Instant::now();
    let stats = stage_stats(conn, slug)?;
    let stats_secs = started.elapsed().as_secs_f64();
    // The indexed fields, if the caller staged them (`stage_indexed_fields`).
    let fields: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT node_id FROM text_fields_stage WHERE model_slug = ? ORDER BY node_id",
        )?;
        let rows = stmt.query_map(params![slug], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<_, _>>()?
    };
    let fields = (!fields.is_empty()).then_some(fields.as_slice());
    let copy = format!(
        "COPY (SELECT term, resource_id, '{gid}' AS graph_id, nodegroup_id, node_id, tf, dl, \
                      tile_id \
         FROM text_stage WHERE model_slug = '{slug}' \
         ORDER BY term, resource_id, nodegroup_id, node_id, seq) \
         TO '{path}' (FORMAT PARQUET, ROW_GROUP_SIZE {row_group_size}, \
                      WRITE_BLOOM_FILTER false, {kv});",
        gid = lit(graph_id),
        slug = lit(slug),
        path = lit(&path.display().to_string()),
        kv = kv_metadata(&stats, fields)?,
    );
    if let Err(first) = conn.execute_batch(&copy) {
        // The postings are the emitter's LARGEST sort by row count (one row per
        // distinct term per field per resource). Under the default 512MB cap and
        // DuckDB's default thread count (one sort run per core) it runs out of
        // memory at around 10M postings, where 2 threads fit — measured, see
        // docs/design/text-index.md. So an out-of-memory COPY is retried ONCE at 2
        // threads (the emitter's floor: a 1-thread COPY cuts row groups
        // differently). The bytes written do not depend on the thread count
        // (`TileStage::write_model`'s determinism note), so the retry cannot change
        // the head; it only trades speed for fitting.
        if !first.to_string().contains("Out of Memory") {
            return Err(format!("duckdb COPY (text): {first}").into());
        }
        let threads: i64 =
            conn.query_row("SELECT current_setting('threads')::BIGINT", [], |r| r.get(0))?;
        if threads <= 2 {
            return Err(format!("duckdb COPY (text): {first}").into());
        }
        eprintln!(
            "ros-madair-emit: text index sort ran out of memory at {threads} threads; \
             retrying at 2 (raise --memory-limit to keep it parallel)"
        );
        conn.execute_batch("SET threads=2;")?;
        let retried = conn.execute_batch(&copy);
        conn.execute_batch(&format!("SET threads={threads};"))?;
        retried.map_err(|e| format!("duckdb COPY (text), retried at 2 threads: {e}"))?;
    }
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM text_stage WHERE model_slug = ?",
        params![slug],
        |r| r.get(0),
    )?;
    if std::env::var_os("ROS_MADAIR_EMIT_TIMINGS").is_some() {
        eprintln!(
            "ros-madair-emit: text_{graph_id}.parquet: {n} postings in {:.3}s \
             (statistics {stats_secs:.3}s)",
            started.elapsed().as_secs_f64()
        );
    }
    Ok(n.max(0) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn value_strings_reads_every_language_in_order() {
        assert_eq!(value_strings(&json!("plain")), vec!["plain"]);
        assert_eq!(
            value_strings(&json!({"ga": {"value": "ríomhaire", "direction": "ltr"},
                                  "en": {"value": "computer"}, "ta": "கணினி"})),
            vec!["computer", "ríomhaire", "கணினி"]
        );
        assert!(value_strings(&json!(42)).is_empty());
        assert!(value_strings(&json!({"en": {"value": null}})).is_empty());
    }

    #[test]
    fn kv_metadata_is_stable_and_quoted() {
        let mut stats = TextStats { docs: 1, ..Default::default() };
        stats.fields.insert("o'node".into(), FieldStats { docs: 1, len: 2 });
        assert_eq!(
            kv_metadata(&stats, None).unwrap(),
            "KV_METADATA {'rm.text.tokenizer': 'rm-fold-1', 'rm.text.stats': \
             '{\"docs\":1,\"fields\":{\"o''node\":{\"docs\":1,\"len\":2}}}'}"
        );
    }
}
