// SPDX-License-Identifier: AGPL-3.0-or-later
//! `<data_dir>/memory_facts.json` → `<out>/memory_facts.parquet`
//! ([`ros_madair_format::MEMORY_FACTS_FILE`]): what a REMEMBERED layer says
//! about its own facts besides their values, namely when each was remembered
//! and the note its writer gave, and what it has RETRACTED: the facts it once
//! held and no longer does, with when and why. Optional; a data directory
//! without the input emits exactly as before (no file, the same manifest
//! bytes), so no existing head and no base head is affected.
//!
//! ```json
//! {"facts": [{"tile": "<tile id>", "resource": "<resource id>", "at": 1796175974,
//!             "note": "Alder said", "new_record": true, "stands_in": false,
//!             "because": "why it replaced what it replaced"}],
//!  "retracted": [{"tile": "<tile id>", "resource": "<resource id>", "graph": "<graph id>",
//!                 "nodegroup": "<nodegroup id>", "at": 1796175974, "note": "Alder said",
//!                 "new_record": false, "stands_in": false, "retracted_at": 1796179999,
//!                 "because": "it was the inn's sign", "replaced_by": "<tile id>",
//!                 "data": {"<node id>": "the value it held"}}]}
//! ```
//!
//! **Live rows: only what the head holds.** A row is written for a fact only
//! when the emit staged a tile of that `(resource, tile id)`: a tile a tier
//! cut, or a tile the input never had, gets no row, so the store cannot say
//! anything about a value the head does not carry. The row's `nodegroup_id`
//! is the staged tile's, not the input's word for it.
//!
//! **Retracted rows: history, never data.** A retracted fact has no tile in
//! the head (that is what retracting it means), so no query, facet or text
//! search can meet it; its row carries the value it held (`was`, the tile's
//! data as JSON text) and is told from a live row by `retracted_at` not being
//! NULL. With no tier, retracted rows are written as given. **When the emit
//! applies a tier** nothing staged vouches for a retracted value, so each row
//! is judged by the tier itself and written only when all of these hold: its
//! model is one of the input's and not excluded; its field group is not
//! excluded (the APPLIED list, descendants included); and the value it held
//! names no link the tier's link cut would remove (a closed field, or a
//! target known to be a record of an excluded model). A row that fails is
//! left out WHOLE, with its note and its reason: a retracted value is never
//! edited. (`docs/design/memory-layer-tier.md`.)
//!
//! **Signed like every store.** The file is a `*.parquet` in the head
//! directory, written before the manifest, so `hash_parquet_artifacts` lists
//! and hashes it and the `snapshot_id` covers it; `sign_head` re-hashes it.
//!
//! **Not searchable.** Notes are not put in the text index.

use std::path::Path;

use duckdb::Connection;
use ros_madair_format::MEMORY_FACTS_FILE;
use serde::Deserialize;

use crate::EmitError;

/// The name of the input file in a data directory.
pub const MEMORY_FACTS_INPUT: &str = "memory_facts.json";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FactIn {
    tile: String,
    resource: String,
    at: u64,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    new_record: bool,
    #[serde(default)]
    stands_in: bool,
    #[serde(default)]
    because: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetractedIn {
    tile: String,
    resource: String,
    graph: String,
    nodegroup: String,
    at: u64,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    new_record: bool,
    #[serde(default)]
    stands_in: bool,
    retracted_at: u64,
    #[serde(default)]
    because: Option<String>,
    #[serde(default)]
    replaced_by: Option<String>,
    #[serde(default)]
    data: serde_json::Map<String, serde_json::Value>,
}
// The order of `retracted` in the input is the order of retraction, and is
// kept in the store as `seq` (times are whole seconds and can tie).

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FactsIn {
    #[serde(default)]
    facts: Vec<FactIn>,
    #[serde(default)]
    retracted: Vec<RetractedIn>,
}

/// The emit's step, run while the stage still holds the tiles and before the
/// manifest is written: remove a store an earlier emit left in `out`, then,
/// if the data directory carries the input, write the rows whose tile this
/// emit staged, and the retracted rows: as given, or, when the emit applies a
/// tier, those `tier_keeps(graph id, nodegroup id, data)` lets through (see
/// the module docs). Present and not of the documented shape: the emit fails,
/// naming the file. Returns the rows written (`None`: no input).
#[allow(clippy::type_complexity)]
pub(crate) fn emit_step(
    conn: &Connection,
    data_dir: &Path,
    out: &Path,
    tier_keeps: Option<&dyn Fn(&str, &str, &serde_json::Map<String, serde_json::Value>) -> bool>,
) -> Result<Option<usize>, EmitError> {
    let target = out.join(MEMORY_FACTS_FILE);
    let _ = std::fs::remove_file(&target);
    let path = data_dir.join(MEMORY_FACTS_INPUT);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display()).into()),
    };
    let input: FactsIn =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    conn.execute_batch(
        "CREATE TEMP TABLE memory_facts_in (resource_id VARCHAR, tile_id VARCHAR, remembered_at BIGINT, note VARCHAR, \
         new_record BOOLEAN, stands_in BOOLEAN, because VARCHAR); \
         CREATE TEMP TABLE memory_retracted_in (resource_id VARCHAR, tile_id VARCHAR, nodegroup_id VARCHAR, remembered_at BIGINT, \
         note VARCHAR, new_record BOOLEAN, stands_in BOOLEAN, because VARCHAR, retracted_at BIGINT, replaced_by VARCHAR, \
         graph_id VARCHAR, was VARCHAR, seq BIGINT);",
    )
    .map_err(|e| format!("duckdb memory facts: {e}"))?;
    {
        let mut app = conn
            .appender("memory_facts_in")
            .map_err(|e| format!("duckdb memory facts: {e}"))?;
        for f in &input.facts {
            app.append_row(duckdb::params![
                f.resource,
                f.tile,
                f.at as i64,
                f.note,
                f.new_record,
                f.stands_in,
                f.because
            ])
            .map_err(|e| format!("duckdb memory facts: {e}"))?;
        }
        app.flush()
            .map_err(|e| format!("duckdb memory facts: {e}"))?;
    }
    {
        let mut app = conn
            .appender("memory_retracted_in")
            .map_err(|e| format!("duckdb memory facts: {e}"))?;
        // `seq` is the place in the INPUT, kept also where a tier leaves rows out.
        for (seq, r) in input.retracted.iter().enumerate() {
            if tier_keeps.is_some_and(|keeps| !keeps(&r.graph, &r.nodegroup, &r.data)) {
                continue;
            }
            let was = serde_json::Value::Object(r.data.clone()).to_string();
            app.append_row(duckdb::params![
                r.resource,
                r.tile,
                r.nodegroup,
                r.at as i64,
                r.note,
                r.new_record,
                r.stands_in,
                r.because,
                r.retracted_at as i64,
                r.replaced_by,
                r.graph,
                was,
                seq as i64
            ])
            .map_err(|e| format!("duckdb memory facts: {e}"))?;
        }
        app.flush()
            .map_err(|e| format!("duckdb memory facts: {e}"))?;
    }
    // One row per staged tile that a fact names; the last word wins where the
    // input names a tile twice. Then the retracted rows, as given.
    let lit = target.display().to_string().replace('\'', "''");
    crate::memory::run(
        conn,
        "memory facts",
        &format!(
            "COPY (SELECT * FROM ( \
               SELECT f.resource_id, f.tile_id, t.nodegroup_id, f.remembered_at, f.note, f.new_record, f.stands_in, \
                      f.because, NULL::BIGINT AS retracted_at, NULL::VARCHAR AS replaced_by, NULL::VARCHAR AS graph_id, \
                      NULL::VARCHAR AS was, NULL::BIGINT AS seq \
               FROM (SELECT resource_id, tile_id, last(remembered_at) AS remembered_at, last(note) AS note, \
                            last(new_record) AS new_record, last(stands_in) AS stands_in, last(because) AS because \
                     FROM memory_facts_in GROUP BY resource_id, tile_id) f \
               JOIN (SELECT DISTINCT resource_id, tileid, nodegroup_id FROM stage) t \
                 ON t.resource_id = f.resource_id AND t.tileid = f.tile_id \
               UNION ALL \
               SELECT resource_id, tile_id, nodegroup_id, remembered_at, note, new_record, stands_in, because, \
                      retracted_at, replaced_by, graph_id, was, seq FROM memory_retracted_in) \
             ORDER BY resource_id, tile_id, seq NULLS FIRST) TO '{lit}' (FORMAT PARQUET);"
        ),
    )?;
    let rows: i64 = conn
        .query_row(
            &format!("SELECT count(*) FROM read_parquet('{lit}')"),
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("duckdb memory facts: {e}"))?;
    conn.execute_batch("DROP TABLE memory_facts_in; DROP TABLE memory_retracted_in;")
        .map_err(|e| format!("duckdb memory facts: {e}"))?;
    Ok(Some(rows as usize))
}
