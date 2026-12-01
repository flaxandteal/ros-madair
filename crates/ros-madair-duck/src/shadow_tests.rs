// SPDX-License-Identifier: AGPL-3.0-or-later
//! Layer composition of the stores DERIVED from tiles (`shadow_set_union_under`):
//! a re-emitted tile hides the lower layers' derived rows even when the overlay
//! has no derived row of its own for it, and doing so costs no base scan.

use duckdb::Connection;

use super::{local_src, shadow_set_union, shadow_set_union_under};

fn scratch(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-shadow-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Base: r1 and r2 each hold a concept on nodegroup `ng`. Overlay: re-emits r1's
/// `ng` tile with the value cleared (a tile row, no concept row) and gives r3 a
/// concept. Composed on the store's own keys r1's base row survives (the stale
/// value); composed under the tile keys it is hidden.
#[test]
fn a_re_emitted_tile_hides_the_derived_rows_below_it() {
    let dir = scratch("cleared");
    let p = |name: &str| dir.join(name).display().to_string();
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "COPY (SELECT * FROM (VALUES ('r1','ng','n','c1'), ('r2','ng','n','c2')) \
               t(resource_id, nodegroup_id, node_id, concept_id)) TO '{}' (FORMAT PARQUET); \
         COPY (SELECT * FROM (VALUES ('r3','ng','n','c3')) \
               t(resource_id, nodegroup_id, node_id, concept_id)) TO '{}' (FORMAT PARQUET); \
         COPY (SELECT * FROM (VALUES ('r1','ng'), ('r2','ng')) t(resource_id, nodegroup_id)) \
               TO '{}' (FORMAT PARQUET); \
         COPY (SELECT * FROM (VALUES ('r1','ng'), ('r3','ng'), ('r2','other')) \
               t(resource_id, nodegroup_id)) TO '{}' (FORMAT PARQUET);",
        p("concepts_base.parquet"),
        p("concepts_over.parquet"),
        p("tiles_base.parquet"),
        p("tiles_over.parquet"),
    ))
    .unwrap();
    let concepts = vec![
        (0usize, local_src(&p("concepts_base.parquet"))),
        (1usize, local_src(&p("concepts_over.parquet"))),
    ];
    let tiles = vec![
        (0usize, local_src(&p("tiles_base.parquet"))),
        (1usize, local_src(&p("tiles_over.parquet"))),
    ];
    let keys = ["resource_id", "nodegroup_id"];
    let rows = |view: &str| -> Vec<String> {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT resource_id || ':' || concept_id FROM ({view}) ORDER BY 1"
            ))
            .unwrap();
        let got = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
        got.map(|r| r.unwrap()).collect()
    };
    assert_eq!(
        rows(&shadow_set_union(&concepts, &keys, "*")),
        ["r1:c1", "r2:c2", "r3:c3"],
        "own keys only: r1's cleared value is still there"
    );
    let under = shadow_set_union_under(&concepts, &keys, "*", &tiles);
    assert_eq!(
        rows(&under),
        ["r2:c2", "r3:c3"],
        "r1's tile was re-emitted: its base row is gone; r2's overlay tile is another nodegroup"
    );
    assert!(!under.to_uppercase().contains("OVER ("), "no window");
    assert!(
        !under.contains("NOT EXISTS"),
        "a plain anti-join, not a correlated one"
    );
    // An explicit column list composes the same rows.
    assert_eq!(
        rows(&shadow_set_union_under(
            &concepts,
            &keys,
            "resource_id, concept_id",
            &tiles
        )),
        ["r2:c2", "r3:c3"]
    );

    // A store only ONE layer carries is still shadowed by a higher layer's tiles.
    let base_only = shadow_set_union_under(&concepts[..1], &keys, "*", &tiles);
    assert_eq!(rows(&base_only), ["r2:c2"]);
    // The edge stores name the same pair (src_resource, src_nodegroup).
    let edges = shadow_set_union_under(
        &[(0, "base_edges".to_string())],
        &["src_resource", "src_nodegroup"],
        "*",
        &tiles,
    );
    assert!(
        edges.contains("ON h._rm_r = base.src_resource AND h._rm_ng = base.src_nodegroup"),
        "{edges}"
    );
    // The topmost layer, and any layer with nothing above it (a single-layer
    // reader above all), is a plain scan: byte-for-byte what `shadow_set_union`
    // gives, so a one-layer head reads exactly as it did.
    for (layers, tiles) in [(&concepts[1..], &tiles[..]), (&concepts[..1], &tiles[..1])] {
        assert_eq!(
            shadow_set_union_under(layers, &keys, "*", tiles),
            shadow_set_union(layers, &keys, "*")
        );
    }
}

/// The pruning guarantee of `shadow_set_union_prunes_where_the_window_scanned`,
/// for the tile-shadowed form: a selective filter on a large base still prunes
/// (the anti-join build side is the overlay's keys, never a scan of the base),
/// and it reaches no more rows than the own-keys `NOT EXISTS` form does.
#[test]
fn shadowing_under_tile_keys_keeps_the_base_pruned() {
    const BASE: i64 = 50_000;
    const DOMAIN: i64 = 50;
    let dir = scratch("prune");
    let p = |name: &str| dir.join(name).display().to_string();
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "COPY (SELECT ('r'||i)::VARCHAR AS src_resource, 'works_at' AS src_node, \
               'ng' AS src_nodegroup, ('tl'||i)::VARCHAR AS src_tile, \
               ('t'||lpad((i%{DOMAIN})::VARCHAR,4,'0')) AS target_resource \
         FROM range({BASE}) t(i) ORDER BY target_resource, src_resource) \
         TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE 2048); \
         COPY (SELECT ('o'||i)::VARCHAR AS src_resource, 'works_at' AS src_node, \
               'ng' AS src_nodegroup, ('ot'||i)::VARCHAR AS src_tile, 't0000' AS target_resource \
         FROM range(10) t(i)) TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE 2048); \
         COPY (SELECT ('r'||(i*{DOMAIN}))::VARCHAR AS resource_id, 'ng' AS nodegroup_id \
         FROM range(100) t(i)) TO '{}' (FORMAT PARQUET);",
        p("edges_base.parquet"),
        p("edges_over.parquet"),
        p("tiles_over.parquet"),
    ))
    .unwrap();
    let edges = vec![
        (0usize, local_src(&p("edges_base.parquet"))),
        (1usize, local_src(&p("edges_over.parquet"))),
    ];
    let tiles = vec![(1usize, local_src(&p("tiles_over.parquet")))];
    let view = shadow_set_union_under(&edges, &["src_resource", "src_nodegroup"], "*", &tiles);
    conn.execute_batch(&format!("CREATE VIEW e AS {view};"))
        .unwrap();
    // The 100 re-emitted tiles (r0, r50, …: exactly the base rows targeting t0000
    // among the first 5000) hide their base edges.
    let n: i64 = conn
        .query_row(
            "SELECT count(*) FROM e WHERE target_resource = 't0000'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, BASE / DOMAIN - 100 + 10);
    let plan: String = conn
        .query_row(
            "EXPLAIN ANALYZE SELECT count(*) FROM e WHERE target_resource = 't0000'",
            [],
            |r| r.get::<_, String>(1),
        )
        .unwrap();
    let max_rows = plan
        .split_whitespace()
        .filter_map(|tok| {
            let digits: String = tok.chars().filter(|c| c.is_ascii_digit()).collect();
            (!digits.is_empty() && tok.chars().all(|c| c.is_ascii_digit() || c == ','))
                .then(|| digits.parse::<i64>().ok())
                .flatten()
        })
        .max()
        .unwrap_or(0);
    assert!(
        max_rows * 3 < BASE,
        "the base is pruned, not scanned ({max_rows} of {BASE})"
    );
}
