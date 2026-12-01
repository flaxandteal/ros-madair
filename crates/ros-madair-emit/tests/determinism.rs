// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Emit determinism regressions** (WP0.5). The snapshot id is content-derived, so
//! the same input must give byte-identical heads:
//!
//! - whatever `ROS_MADAIR_EMIT_THREADS` says — at 1 thread DuckDB writes Parquet row
//!   groups differently (an 8193..~10239-row file is one row group at >=2 threads,
//!   `[8192, rest]` at 1), so `TileStage` clamps to >= 2;
//! - across stage-appender flush batches (`STAGE_FLUSH_EVERY` = 2048 resources), with
//!   every staged row landing exactly once.
//!
//! Both tests mutate / depend on process env, so they serialize on `ENV_LOCK`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use duckdb::Connection;
use ros_madair_emit::{ClusterConfig, ParquetModelSummary};
use ros_madair_handlers::default_registry;
use serde_json::json;
use sha2::{Digest, Sha256};

static ENV_LOCK: Mutex<()> = Mutex::new(());

const GRAPH: &str = "dd000000-0000-4000-8000-000000000001";
const ROOT: &str = "dd000000-1ae0-11f0-b22a-8fd6f4eb1a02";
const NG: &str = "dd0000a0-0000-4000-8000-00000000000a";
const LINK: &str = "dd0000b0-0000-4000-8000-00000000000b";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-determinism-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rid(i: usize) -> String {
    format!("dd000000-0000-4000-8000-{i:012x}")
}

/// One model, one nodegroup holding a `resource-instance-list` link node. Resource `i`
/// links to `links(i)` (targets within the same model); `tileless(i)` resources carry
/// no tiles at all (entry row only). Returns the input dir.
fn write_corpus(
    tag: &str,
    n: usize,
    links: impl Fn(usize) -> Vec<usize>,
    tileless: impl Fn(usize) -> bool,
) -> PathBuf {
    let dir = scratch(tag);
    let gp = dir.join("graphs").join(format!("{GRAPH}.json"));
    std::fs::create_dir_all(gp.parent().unwrap()).unwrap();
    let root = json!({"nodeid": ROOT, "name": "Linked", "alias": "linked", "datatype": "semantic",
                      "graph_id": GRAPH, "istopnode": true});
    let node = |id: &str, alias: &str, dt: &str, collector: bool| {
        json!({"nodeid": id, "nodegroup_id": NG, "name": alias, "alias": alias, "datatype": dt,
               "graph_id": GRAPH, "istopnode": false, "is_collector": collector,
               "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0})
    };
    std::fs::write(
        &gp,
        serde_json::to_vec(&json!({"graph": [{
            "graphid": GRAPH, "name": "Linked", "root": root.clone(),
            "nodes": [root, node(NG, "rel", "semantic", true),
                      node(LINK, "related", "resource-instance-list", false)],
            "nodegroups": [{"nodegroupid": NG, "cardinality": "1", "parentnodegroup_id": null}],
            "edges": [
                {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": NG, "graph_id": GRAPH},
                {"edgeid": "e2", "domainnode_id": NG, "rangenode_id": LINK, "graph_id": GRAPH}],
        }]}))
        .unwrap(),
    )
    .unwrap();

    let rdir = dir.join("resources").join("linked");
    std::fs::create_dir_all(&rdir).unwrap();
    let resources: Vec<serde_json::Value> = (0..n)
        .map(|i| {
            let r = rid(i);
            let tiles = if tileless(i) {
                json!([])
            } else {
                let targets: Vec<serde_json::Value> = links(i)
                    .into_iter()
                    .map(|t| json!({"resourceId": rid(t)}))
                    .collect();
                json!([{"tileid": format!("dd0000d0-0000-4000-8000-{i:012x}"), "nodegroup_id": NG,
                        "parenttile_id": null, "resourceinstance_id": r, "sortorder": 0,
                        "provisionaledits": null, "data": {LINK: targets}}])
            };
            json!({
                "resourceinstance": {"resourceinstanceid": r, "graph_id": GRAPH, "name": r,
                    "legacyid": null,
                    "descriptors": {"en": {"name": r, "description": "", "map_popup": ""}}},
                "tiles": tiles,
            })
        })
        .collect();
    std::fs::write(
        rdir.join("linked.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": resources}})).unwrap(),
    )
    .unwrap();
    dir
}

fn emit(input: &Path, out: &Path) -> Vec<ParquetModelSummary> {
    let _ = std::fs::remove_dir_all(out);
    let mut cfg = HashMap::new();
    cfg.insert(
        GRAPH.to_string(),
        ClusterConfig {
            row_group_size: 8192,
            ..Default::default()
        },
    );
    ros_madair_emit::emit_parquet(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &cfg,
    )
    .expect("emit")
}

/// sha256 of every file under `dir`, keyed by relative path.
fn hash_tree(dir: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, d: &Path, out: &mut BTreeMap<String, String>) {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let h = Sha256::digest(std::fs::read(&p).unwrap());
                let rel = p.strip_prefix(root).unwrap().display().to_string();
                out.insert(rel, format!("{h:x}"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn parquet_rows(path: &Path) -> i64 {
    Connection::open_in_memory()
        .unwrap()
        .query_row(
            &format!("SELECT count(*) FROM read_parquet('{}')", path.display()),
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn row_groups(path: &Path) -> Vec<i64> {
    let conn = Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!(
            "SELECT DISTINCT row_group_id, row_group_num_rows FROM parquet_metadata('{}') \
             ORDER BY row_group_id",
            path.display()
        ))
        .unwrap();
    st.query_map([], |r| r.get::<_, i64>(1))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

/// ~9k edges in one model — inside the 8193..10239 window where a 1-thread COPY would
/// cut `[8192, rest]` but a batched (>=2-thread) COPY writes one row group. Requesting
/// 1 thread must give the same bytes as the default (clamped to >= 2).
#[test]
fn thread_count_does_not_change_the_head() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const N: usize = 3000;
    // 3 links per resource → 9000 edges; targets collide, so (src_node, target) ties.
    let input = write_corpus(
        "threads-in",
        N,
        |i| vec![(i + 1) % N, (i + 7) % N, (i * 13 + 5) % N],
        |_| false,
    );
    let base = scratch("threads-out");

    std::env::set_var("ROS_MADAIR_EMIT_THREADS", "1");
    let s1 = emit(&input, &base.join("t1"));
    std::env::remove_var("ROS_MADAIR_EMIT_THREADS");
    let sd = emit(&input, &base.join("default"));

    assert_eq!(s1[0].edges, 9000);
    assert_eq!(sd[0].edges, 9000);
    let edges = base.join("default").join(format!("edges_{GRAPH}.parquet"));
    assert_eq!(
        row_groups(&edges),
        vec![9000],
        "a 9000-row file is one batched row group"
    );
    let (h1, hd) = (
        hash_tree(&base.join("t1")),
        hash_tree(&base.join("default")),
    );
    assert!(!hd.is_empty());
    assert_eq!(h1, hd, "ROS_MADAIR_EMIT_THREADS=1 must not change any file");

    let _ = std::fs::remove_dir_all(&input);
    let _ = std::fs::remove_dir_all(&base);
}

/// ~5k small resources — crosses the 2048-resource appender flush boundary twice, and
/// includes tile-less resources (entry row only). Every staged row must land once, and
/// a re-run must be byte-identical.
#[test]
fn flush_batches_lose_nothing_and_rerun_is_identical() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const N: usize = 5000;
    let tileless = |i: usize| i % 7 == 3;
    let links = |i: usize| -> Vec<usize> { (0..(i % 3)).map(|k| (i + k + 1) % N).collect() };
    let input = write_corpus("flush-in", N, links, tileless);
    let expected_tiles = (0..N).filter(|&i| !tileless(i)).count();
    let expected_edges: usize = (0..N)
        .filter(|&i| !tileless(i))
        .map(|i| links(i).len())
        .sum();
    let base = scratch("flush-out");

    let a = emit(&input, &base.join("a"));
    let b = emit(&input, &base.join("b"));
    assert_eq!(a.len(), 1);
    let s = &a[0];
    assert_eq!(s.tiles, expected_tiles, "every tile staged once");
    assert_eq!(s.resources, expected_tiles, "tile-bearing resources");
    assert_eq!(s.edges, expected_edges, "every link edge staged once");
    let out = base.join("a");
    assert_eq!(
        parquet_rows(&out.join(format!("resources_{GRAPH}.parquet"))),
        N as i64,
        "one entry row per input resource, tile-less included"
    );
    assert_eq!(
        parquet_rows(&out.join(format!("tiles_{GRAPH}.parquet"))),
        expected_tiles as i64
    );
    assert_eq!(
        parquet_rows(&out.join(format!("edges_{GRAPH}.parquet"))),
        expected_edges as i64
    );
    assert_eq!(
        parquet_rows(&out.join(format!("redges_{GRAPH}.parquet"))),
        expected_edges as i64
    );
    assert_eq!(a[0].tiles, b[0].tiles);
    assert_eq!(
        hash_tree(&base.join("a")),
        hash_tree(&base.join("b")),
        "re-run must be byte-identical"
    );

    let _ = std::fs::remove_dir_all(&input);
    let _ = std::fs::remove_dir_all(&base);
}
