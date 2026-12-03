// SPDX-License-Identifier: AGPL-3.0-or-later
//! `<data_dir>/memory_facts.json` → `<out>/memory_facts.parquet`
//! ([`ros_madair_format::MEMORY_FACTS_FILE`]): what a REMEMBERED layer says
//! about its own facts besides their values, namely when each was remembered
//! and the note its writer gave. Optional; a data directory without the input
//! emits exactly as before (no file, the same manifest bytes), so no existing
//! head and no base head is affected.
//!
//! ```json
//! {"facts": [{"tile": "<tile id>", "resource": "<resource id>", "at": 1796175974,
//!             "note": "Alder said", "new_record": true, "stands_in": false}]}
//! ```
//!
//! **Only what the head holds.** A row is written for a fact only when the
//! emit staged a tile of that `(resource, tile id)`: a tile a tier cut, or a
//! tile the input never had, gets no row, so the store cannot say anything
//! about a value the head does not carry. The row's `nodegroup_id` is the
//! staged tile's, not the input's word for it.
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
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FactsIn {
    #[serde(default)]
    facts: Vec<FactIn>,
}

/// The emit's step, run while the stage still holds the tiles and before the
/// manifest is written: remove a store an earlier emit left in `out`, then,
/// if the data directory carries the input, write the rows whose tile this
/// emit staged. Present and not of the documented shape: the emit fails,
/// naming the file. Returns the rows written (`None`: no input).
pub(crate) fn emit_step(conn: &Connection, data_dir: &Path, out: &Path) -> Result<Option<usize>, EmitError> {
    let target = out.join(MEMORY_FACTS_FILE);
    let _ = std::fs::remove_file(&target);
    let path = data_dir.join(MEMORY_FACTS_INPUT);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display()).into()),
    };
    let input: FactsIn = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    conn.execute_batch(
        "CREATE TEMP TABLE memory_facts_in (resource_id VARCHAR, tile_id VARCHAR, remembered_at BIGINT, note VARCHAR, \
         new_record BOOLEAN, stands_in BOOLEAN);",
    )
    .map_err(|e| format!("duckdb memory facts: {e}"))?;
    {
        let mut app = conn.appender("memory_facts_in").map_err(|e| format!("duckdb memory facts: {e}"))?;
        for f in &input.facts {
            app.append_row(duckdb::params![f.resource, f.tile, f.at as i64, f.note, f.new_record, f.stands_in])
                .map_err(|e| format!("duckdb memory facts: {e}"))?;
        }
        app.flush().map_err(|e| format!("duckdb memory facts: {e}"))?;
    }
    // One row per staged tile that a fact names; the last word wins where the
    // input names a tile twice.
    let lit = target.display().to_string().replace('\'', "''");
    crate::memory::run(
        conn,
        "memory facts",
        &format!(
            "COPY (SELECT f.resource_id, f.tile_id, t.nodegroup_id, f.remembered_at, f.note, f.new_record, f.stands_in \
             FROM (SELECT resource_id, tile_id, last(remembered_at) AS remembered_at, last(note) AS note, \
                          last(new_record) AS new_record, last(stands_in) AS stands_in \
                   FROM memory_facts_in GROUP BY resource_id, tile_id) f \
             JOIN (SELECT DISTINCT resource_id, tileid, nodegroup_id FROM stage) t \
               ON t.resource_id = f.resource_id AND t.tileid = f.tile_id \
             ORDER BY f.resource_id, f.tile_id) TO '{lit}' (FORMAT PARQUET);"
        ),
    )?;
    let rows: i64 = conn
        .query_row(&format!("SELECT count(*) FROM read_parquet('{lit}')"), [], |r| r.get(0))
        .map_err(|e| format!("duckdb memory facts: {e}"))?;
    conn.execute_batch("DROP TABLE memory_facts_in;").map_err(|e| format!("duckdb memory facts: {e}"))?;
    Ok(Some(rows as usize))
}
