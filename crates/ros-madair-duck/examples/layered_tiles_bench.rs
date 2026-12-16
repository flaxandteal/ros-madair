// SPDX-License-Identifier: AGPL-3.0-or-later
//! What the per-resource tile read (`DuckReader::resource_tiles`, which
//! `hydrate` uses) costs over a base + overlay stack, for resources the overlay
//! also holds and for resources only the base holds.
//!
//! ```text
//! target/release/examples/layered_tiles_bench <base_head> <overlay_head> [samples]
//! ```
//!
//! Prints, per group: tiles returned, the warm median time of one read, and —
//! from the Parquet footers, not from the reader — how many tile FILES and ROW
//! GROUPS have a `cluster_key` range covering (a) the topmost entry row's key
//! only, and (b) every layer's key for the resource. (b) is what a correct
//! layered read must touch; (a) is what the reader touched while it located a
//! resource by its topmost entry row alone.
//!
//! An overlay to run against: `facet_bench <corpus> --make-overlay <dir>`.

use std::path::Path;
use std::time::Instant;

use duckdb::Connection;
use ros_madair_duck::DuckReader;

fn die(m: impl std::fmt::Display) -> ! {
    eprintln!("{m}");
    std::process::exit(2)
}

fn strings(conn: &Connection, sql: &str) -> Vec<String> {
    let mut st = conn
        .prepare(sql)
        .unwrap_or_else(|e| die(format!("{e}\n{sql}")));
    let rows = st
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap_or_else(|e| die(e));
    rows.map(|r| r.unwrap_or_else(|e| die(e))).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(base), Some(overlay)) = (args.get(1), args.get(2)) else {
        die("usage: layered_tiles_bench <base_head> <overlay_head> [samples]");
    };
    let samples: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(200);
    let conn = Connection::open_in_memory().unwrap_or_else(|e| die(e));
    let res = |dir: &str| format!("read_parquet('{dir}/resources_*.parquet')");
    // Evenly spaced samples: resources of the overlay, and base resources of the
    // same models that the overlay does not hold.
    let in_overlay = strings(
        &conn,
        &format!(
            "SELECT resource_id FROM (SELECT resource_id, row_number() OVER (ORDER BY resource_id) n, \
             count(*) OVER () c FROM {}) WHERE n % greatest(c // {samples}, 1) = 0 LIMIT {samples}",
            res(overlay)
        ),
    );
    let base_only = strings(
        &conn,
        &format!(
            "SELECT resource_id FROM (SELECT resource_id, row_number() OVER (ORDER BY resource_id) n, \
             count(*) OVER () c FROM {b} WHERE graph_id IN (SELECT graph_id FROM {o}) \
               AND resource_id NOT IN (SELECT resource_id FROM {o})) \
             WHERE n % greatest(c // {samples}, 1) = 0 LIMIT {samples}",
            b = res(base),
            o = res(overlay)
        ),
    );
    // Row groups of every tile file, with their cluster_key range.
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE rg AS SELECT file_name, row_group_id, \
           coalesce(stats_min_value, stats_min)::UBIGINT AS lo, \
           coalesce(stats_max_value, stats_max)::UBIGINT AS hi \
         FROM parquet_metadata(['{base}/tiles_*.parquet', '{overlay}/tiles_*.parquet']) \
         WHERE path_in_schema = 'cluster_key'; \
         CREATE TEMP TABLE keys AS \
           SELECT resource_id, cluster_key, 0 AS layer FROM {b} UNION ALL \
           SELECT resource_id, cluster_key, 1 AS layer FROM {o};",
        b = res(base),
        o = res(overlay)
    ))
    .unwrap_or_else(|e| die(e));
    let total: (i64, i64) = conn
        .query_row(
            "SELECT count(DISTINCT file_name), count(*) FROM rg",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or_else(|e| die(e));
    println!("tile files {} | row groups {}", total.0, total.1);

    let reader =
        DuckReader::open_layers(&[Path::new(base), Path::new(overlay)]).unwrap_or_else(|e| die(e));
    for (label, ids) in [("in overlay", &in_overlay), ("base only", &base_only)] {
        if ids.is_empty() {
            println!("{label}: no sample");
            continue;
        }
        // Warm, then time each read once more.
        let mut tiles = 0usize;
        for id in ids {
            tiles += reader.resource_tiles(id).unwrap_or_else(|e| die(e)).len();
        }
        let mut times: Vec<f64> = ids
            .iter()
            .map(|id| {
                let t = Instant::now();
                let _ = reader.resource_tiles(id).unwrap_or_else(|e| die(e));
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let list = ids
            .iter()
            .map(|i| format!("'{i}'"))
            .collect::<Vec<_>>()
            .join(",");
        // Per resource: files / row groups whose key range covers the topmost
        // key only, and any layer's key.
        let cover = |keys: &str| -> (f64, f64) {
            conn.query_row(
                &format!(
                    "WITH k AS ({keys}), hit AS (SELECT DISTINCT k.resource_id, rg.file_name, rg.row_group_id \
                       FROM k JOIN rg ON k.cluster_key BETWEEN rg.lo AND rg.hi) \
                     SELECT count(DISTINCT (resource_id, file_name))::DOUBLE / {n}, count(*)::DOUBLE / {n} FROM hit",
                    n = ids.len()
                ),
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or_else(|e| die(e))
        };
        let top = cover(&format!(
            "SELECT resource_id, arg_max(cluster_key, layer) AS cluster_key FROM keys \
             WHERE resource_id IN ({list}) GROUP BY resource_id"
        ));
        let all = cover(&format!(
            "SELECT DISTINCT resource_id, cluster_key FROM keys WHERE resource_id IN ({list})"
        ));
        println!(
            "{label}: {} resources | {:.2} tiles each | median {:.3} ms, p95 {:.3} ms | \
             per read, files/row groups in key range: topmost key {:.2}/{:.2}, every layer's key {:.2}/{:.2}",
            ids.len(),
            tiles as f64 / ids.len() as f64,
            times[times.len() / 2],
            times[(times.len() * 95 / 100).min(times.len() - 1)],
            top.0,
            top.1,
            all.0,
            all.1
        );
    }
}
