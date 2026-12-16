// SPDX-License-Identifier: AGPL-3.0-or-later
//! **The opt-in zstd codec** (`--zstd` / `ROS_MADAIR_EMIT_COMPRESSION=zstd`).
//!
//! A head that carries the render cache is mostly JSON text in three columns
//! (`tiles.data` with its `__cache` slice, `render_summary` in the entry table
//! and in the grid edge); as snappy it is about twice the size it is as zstd.
//! The codec is not part of the format: this checks that a zstd head has the
//! same files, the same columns and types, the same row groups and the same
//! rows as the default one, and differs only in its bytes.
//!
//! One test, in a binary of its own: it sets a process environment variable
//! that every emit reads.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use duckdb::Connection;
use ros_madair_emit::ClusterConfig;
use ros_madair_handlers::default_registry;
use serde_json::json;

const GRAPH: &str = "de000000-0000-4000-8000-000000000001";
const ROOT: &str = "de000000-1ae0-11f0-b22a-8fd6f4eb1a02";
const NG: &str = "de0000a0-0000-4000-8000-00000000000a";
const LINK: &str = "de0000b0-0000-4000-8000-00000000000b";
const NOTE: &str = "de0000c0-0000-4000-8000-00000000000c";
const N: usize = 3000;

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rm-compression-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rid(i: usize) -> String {
    format!("de000000-0000-4000-8000-{i:012x}")
}

/// One model: a nodegroup with a link to two other records and a line of
/// text. With the render cache on, each tile carries its targets' titles.
fn write_corpus() -> PathBuf {
    let dir = scratch("in");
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
                      node(LINK, "related", "resource-instance-list", false),
                      node(NOTE, "note", "string", false)],
            "nodegroups": [{"nodegroupid": NG, "cardinality": "1", "parentnodegroup_id": null}],
            "edges": [
                {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": NG, "graph_id": GRAPH},
                {"edgeid": "e2", "domainnode_id": NG, "rangenode_id": LINK, "graph_id": GRAPH},
                {"edgeid": "e3", "domainnode_id": NG, "rangenode_id": NOTE, "graph_id": GRAPH}],
        }]}))
        .unwrap(),
    )
    .unwrap();
    let rdir = dir.join("resources").join("linked");
    std::fs::create_dir_all(&rdir).unwrap();
    let resources: Vec<serde_json::Value> = (0..N)
        .map(|i| {
            let r = rid(i);
            let name = format!("Record number {i}");
            json!({
                "resourceinstance": {"resourceinstanceid": r, "graph_id": GRAPH, "name": name, "legacyid": null,
                    "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
                "tiles": [{"tileid": format!("de0000d0-0000-4000-8000-{i:012x}"), "nodegroup_id": NG,
                    "parenttile_id": null, "resourceinstance_id": r, "sortorder": 0, "provisionaledits": null,
                    "data": {LINK: [{"resourceId": rid((i + 1) % N)}, {"resourceId": rid((i * 7 + 3) % N)}],
                             NOTE: {"en": {"value": format!("a note about record number {i}, which links to two others"), "direction": "ltr"}}}}],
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

fn emit(input: &Path, out: &Path) {
    let mut cfg = HashMap::new();
    cfg.insert(
        GRAPH.to_string(),
        ClusterConfig {
            row_group_size: 1024,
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
    .expect("emit");
}

fn parquet_files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".parquet"))
        .collect();
    v.sort();
    v
}

/// Every row of `sql`, each as one string (the row cast to text as a struct).
fn rows(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare(&format!("SELECT CAST(t AS VARCHAR) FROM ({sql}) t"))
        .unwrap();
    let got = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    got
}

#[test]
fn a_zstd_head_is_the_same_head_in_fewer_bytes() {
    let input = write_corpus();
    let (plain, zstd) = (scratch("snappy"), scratch("zstd"));
    std::env::remove_var("ROS_MADAIR_EMIT_COMPRESSION");
    emit(&input, &plain);
    std::env::set_var("ROS_MADAIR_EMIT_COMPRESSION", "zstd");
    emit(&input, &zstd);
    std::env::remove_var("ROS_MADAIR_EMIT_COMPRESSION");

    // The same files.
    let files = parquet_files(&plain);
    assert_eq!(files, parquet_files(&zstd));
    assert!(
        files.iter().any(|f| f.starts_with("tiles_"))
            && files.iter().any(|f| f.starts_with("resources_")),
        "{files:?}"
    );

    let conn = Connection::open_in_memory().unwrap();
    let (mut a_bytes, mut b_bytes) = (0u64, 0u64);
    for f in &files {
        let (a, b) = (plain.join(f), zstd.join(f));
        let q = |p: &Path, sql: &str| {
            rows(
                &conn,
                &sql.replace("{f}", &p.display().to_string().replace('\'', "''")),
            )
        };
        // Same columns and types, in the same order.
        assert_eq!(
            q(
                &a,
                "SELECT name, type, converted_type FROM parquet_schema('{f}')"
            ),
            q(
                &b,
                "SELECT name, type, converted_type FROM parquet_schema('{f}')"
            ),
            "{f}: schema"
        );
        // Same row groups, of the same sizes.
        let groups = "SELECT row_group_id, max(row_group_num_rows) FROM parquet_metadata('{f}') GROUP BY 1 ORDER BY 1";
        assert_eq!(q(&a, groups), q(&b, groups), "{f}: row groups");
        // Same rows, in the same (file) order.
        assert_eq!(
            q(&a, "SELECT * FROM read_parquet('{f}')"),
            q(&b, "SELECT * FROM read_parquet('{f}')"),
            "{f}: rows"
        );
        // The per-model stores are zstd; the default is whatever DuckDB writes (snappy).
        let per_model = [
            "tiles_",
            "edges_",
            "redges_",
            "concepts_",
            "ordered_",
            "grid_",
            "resources_",
        ]
        .iter()
        .any(|p| f.starts_with(p));
        let codecs = "SELECT DISTINCT compression FROM parquet_metadata('{f}') ORDER BY 1";
        if per_model {
            // (An empty store has no column chunk to have a codec.)
            let (ca, cb) = (q(&a, codecs), q(&b, codecs));
            assert!(
                cb.is_empty() || cb == ["{'compression': ZSTD}"],
                "{f}: {cb:?}"
            );
            assert!(
                ca.is_empty() || ca == ["{'compression': SNAPPY}"],
                "{f}: {ca:?}"
            );
            assert_eq!(ca.is_empty(), cb.is_empty(), "{f}");
        } else {
            assert_eq!(
                q(&a, codecs),
                q(&b, codecs),
                "{f}: a store the flag does not touch"
            );
        }
        a_bytes += std::fs::metadata(&a).unwrap().len();
        b_bytes += std::fs::metadata(&b).unwrap().len();
    }
    // The tiles carry the title cache, as JSON text: that is what zstd shrinks.
    let data = rows(
        &conn,
        &format!(
            "SELECT data FROM read_parquet('{}/tiles_*.parquet') LIMIT 1",
            zstd.display()
        ),
    );
    assert!(data[0].contains("__cache"), "{data:?}");
    assert!(
        b_bytes * 10 < a_bytes * 8,
        "zstd {b_bytes} B against snappy {a_bytes} B"
    );
    // The format is the format: the manifests differ in the snapshot id (it is
    // derived from the bytes) and in nothing a reader is gated on.
    let manifest = |d: &Path| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(d.join("manifest.json")).unwrap()).unwrap()
    };
    let (ma, mb) = (manifest(&plain), manifest(&zstd));
    assert_eq!(ma["format_version"], mb["format_version"]);
    assert_ne!(
        ma["snapshot_id"], mb["snapshot_id"],
        "different bytes, a different snapshot"
    );
}
