// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Shared sub-plans for unrolled transitive queries (AUDIT G2).**
//!
//! The IR has no variable-length path, so "reachable within d steps" is written
//! `Any(chain_1, …, chain_d)` where `chain_k` contains `chain_{k-1}`. Lowered
//! independently that is `1 + 2 + … + d` edge semijoins; the compiler now lowers
//! each distinct sub-expression once (a materialized CTE read by every
//! occurrence), so it is `d`. This asserts BOTH halves: the answers are those of
//! the chains evaluated one by one, and the lowered SQL reads `edges` `d` times.
//!
//! Self-contained: a hand-written tiles/edges Parquet pair over a one-model graph
//! with a branching, cyclic `related` relation.

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_handlers::default_registry;
use ros_madair_query::{Expr, Measure, Query};
use serde_json::json;

const G: &str = "test-g";
const NG_NAME: &str = "aa000000-0000-4000-8000-00000000000a";
const NG_LINK: &str = "bb000000-0000-4000-8000-00000000000b";

const A: &str = "0a000000-0000-4000-8000-000000000001";
const B: &str = "0b000000-0000-4000-8000-000000000001";
const C: &str = "0c000000-0000-4000-8000-000000000001";
const D: &str = "0d000000-0000-4000-8000-000000000001";
const E: &str = "0e000000-0000-4000-8000-000000000001";
const F: &str = "0f000000-0000-4000-8000-000000000001";
const X: &str = "01000000-0000-4000-8000-000000000001";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-shared-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn graph() -> StaticGraph {
    let mut g: StaticGraph = serde_json::from_value(json!({
        "graphid": G, "name": "TestGraph",
        "root": {"nodeid": "root", "name": "Root", "datatype": "semantic", "graph_id": G},
        "nodes": [
            {"nodeid": "root", "name": "Root", "datatype": "semantic", "graph_id": G},
            {"nodeid": NG_NAME, "name": "Label", "alias": "label", "datatype": "string",
             "nodegroup_id": NG_NAME, "graph_id": G, "is_collector": true},
            {"nodeid": NG_LINK, "name": "Related", "alias": "related",
             "datatype": "resource-instance-list", "nodegroup_id": NG_LINK,
             "graph_id": G, "is_collector": true},
        ],
        "nodegroups": [
            {"nodegroupid": NG_NAME, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_LINK, "cardinality": "n", "parentnodegroup_id": null},
        ],
        "edges": [
            {"domainnode_id": "root", "rangenode_id": NG_NAME, "graph_id": G},
            {"domainnode_id": "root", "rangenode_id": NG_LINK, "graph_id": G},
        ],
    }))
    .unwrap();
    g.build_indices();
    g
}

/// `related`: a → b → c → d → e → f, plus x → c (a branch) and c → a (a cycle).
/// Every resource carries a label tile, so it is in the model's universe.
fn fixture() -> PathBuf {
    let dir = scratch("fix");
    let con = duckdb::Connection::open_in_memory().unwrap();
    let tiles = [A, B, C, D, E, F, X]
        .iter()
        .map(|r| {
            format!("('{r}','{NG_NAME}','t-{r}',NULL,0,'{{}}','{r}',NULL,NULL,NULL,NULL,NULL)")
        })
        .collect::<Vec<_>>()
        .join(",");
    let edges = [(A, B), (B, C), (C, D), (D, E), (E, F), (X, C), (C, A)]
        .iter()
        .map(|(s, t)| format!("('{s}','{NG_LINK}','{NG_LINK}','l-{s}-{t}','{t}')"))
        .collect::<Vec<_>>()
        .join(",");
    con.execute_batch(&format!(
        "COPY (SELECT * FROM (VALUES {tiles}) t(resource_id, nodegroup_id, tileid, \
           parenttile_id, sortorder, data, descriptor_name, geo_min_lng, geo_max_lng, \
           geo_min_lat, geo_max_lat, link_targets)) \
         TO '{0}/tiles_test.parquet' (FORMAT PARQUET); \
         COPY (SELECT * FROM (VALUES {edges}) e(src_resource, src_node, src_nodegroup, \
           src_tile, target_resource)) \
         TO '{0}/edges_test.parquet' (FORMAT PARQUET);",
        dir.display()
    ))
    .unwrap();
    dir
}

fn q(w: Expr) -> Query {
    Query {
        model: G.into(),
        r#where: Some(w),
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}
fn set(xs: &[&str]) -> BTreeSet<String> {
    xs.iter().map(|s| s.to_string()).collect()
}

/// `reaches(k)`: resources with a `related` path of exactly k steps to F — a
/// `HasLink` leaf under k - 1 forward hops. `reaches(k)` contains `reaches(k - 1)`.
fn reaches(k: usize) -> Expr {
    (1..k).fold(
        Expr::HasLink {
            path: "related".into(),
            target: Some(F.into()),
        },
        |inner, _| Expr::OnLink {
            path: "related".into(),
            model: G.into(),
            r#where: Box::new(inner),
        },
    )
}
/// `walk(k)`: resources k `related` steps FROM A (the Q1 shape: reverse hops from
/// a seed set). The seed set is "who links to B" = {A}.
fn walk(k: usize) -> Expr {
    (0..k).fold(
        Expr::HasLink {
            path: "related".into(),
            target: Some(B.into()),
        },
        |inner, _| Expr::OnBacklink {
            path: "related".into(),
            model: G.into(),
            r#where: Box::new(inner),
        },
    )
}

/// The lowered SQL, straight from the one compiler (what the reader executes).
fn sql(w: &Expr) -> String {
    let g = graph();
    ros_madair_compile::compile_query(
        &q(w.clone()),
        &g,
        &[&g],
        &default_registry(),
        false,
        true,
        false,
        false,
        false,
        false,
        &HashSet::new(),
    )
    .expect("compiles")
}
/// Edge-table reads in the lowered SQL: one per hop/leaf actually evaluated.
fn edge_reads(sql: &str) -> usize {
    sql.matches("FROM edges WHERE").count()
}

#[test]
fn unrolled_transitive_query_shares_sub_plans_and_keeps_its_answer() {
    let dir = fixture();
    let g = graph();
    let registry = default_registry();
    // Both ways the app opens a head: the plain glob and the layered composition
    // (whose `edges`/`tiles` are composed views the CTEs must read through).
    let plain = DuckReader::open(dir.join("tiles_test.parquet").to_str().unwrap()).unwrap();
    let layered = DuckReader::open_layers(&[dir.as_path()]).unwrap();

    for duck in [&plain, &layered] {
        let ids = |w: &Expr| -> BTreeSet<String> {
            let query = q(w.clone());
            let v = duck.resolve_ids(&query, &g, &registry).unwrap();
            assert_eq!(
                duck.count_records(&query, &g, &registry).unwrap(),
                v.len(),
                "count_records wraps the same (possibly WITH-prefixed) SQL"
            );
            v.into_iter().collect()
        };

        // Sanity: the chains themselves, each lowered on its own (no sharing).
        assert_eq!(ids(&reaches(1)), set(&[E]));
        assert_eq!(ids(&reaches(4)), set(&[B, X]));
        assert_eq!(
            ids(&reaches(6)),
            set(&[C]),
            "the c → a cycle, walked once more"
        );
        assert_eq!(ids(&walk(3)), set(&[A, D]));

        for chain in [reaches as fn(usize) -> Expr, walk] {
            for d in 1..=6usize {
                let chains: Vec<Expr> = (1..=d).map(chain).collect();
                let unrolled = Expr::Any(chains.clone());

                // ANSWER: the union of the chains evaluated one by one.
                let mut expected = BTreeSet::new();
                let mut unshared_reads = 0;
                for c in &chains {
                    let c_sql = sql(c);
                    assert!(
                        !c_sql.contains("WITH"),
                        "a lone chain has no repeat:\n{c_sql}"
                    );
                    unshared_reads += edge_reads(&c_sql);
                    expected.extend(ids(c));
                }
                assert_eq!(
                    ids(&unrolled),
                    expected,
                    "depth {d}: same answer as chain-by-chain"
                );

                // SHAPE: one edge read per distinct sub-expression, not per occurrence.
                let u_sql = sql(&unrolled);
                // `reaches(k)` is k edge reads; `walk(k)` is k hops over a leaf, k + 1.
                let distinct = edge_reads(&sql(&chains[d - 1]));
                assert_eq!(edge_reads(&u_sql), distinct, "depth {d}:\n{u_sql}");
                if d > 1 {
                    assert!(
                        edge_reads(&u_sql) < unshared_reads,
                        "depth {d}: {} shared vs {unshared_reads} lowered independently",
                        edge_reads(&u_sql)
                    );
                }
            }
        }

        // The Q1 shape end to end: reachable from the seed within 4 steps, seed's
        // own referrers excluded. The seed leaf is shared by all four chains AND
        // by the negation.
        let seed = walk(0);
        let q1 = Expr::All(vec![
            Expr::Any((1..=4).map(walk).collect()),
            Expr::Not(Box::new(seed.clone())),
        ]);
        assert_eq!(ids(&walk(0)), set(&[A]));
        assert_eq!(
            ids(&q1),
            set(&[B, C, D, E]),
            "a → b → c → {{d, a}} → {{e, b}}, minus a"
        );
        let q1_sql = sql(&q1);
        // 4 hop semijoins + the seed leaf, each exactly once (unshared: 10 + 5).
        assert_eq!(edge_reads(&q1_sql), 5, "{q1_sql}");
    }

    // The headline numbers, as the audit states them: depth 4 → 4, depth 10 → 10
    // (lowered independently: 10 and 55).
    assert_eq!(
        edge_reads(&sql(&Expr::Any((1..=4).map(reaches).collect()))),
        4
    );
    assert_eq!(
        edge_reads(&sql(&Expr::Any((1..=10).map(reaches).collect()))),
        10
    );
}
