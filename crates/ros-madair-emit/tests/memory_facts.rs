// SPDX-License-Identifier: AGPL-3.0-or-later
//! **`memory_facts.json` → `memory_facts.parquet`** (the `facts` module): what
//! a remembered layer says about its own facts besides their values.
//!
//! - a data directory WITHOUT the input emits no such file and the same head
//!   as before (the snapshot id of the same input does not move);
//! - with it, the store is written, listed and hashed in the manifest, and the
//!   head's `FORMAT_VERSION` is what it was;
//! - a row is written only for a tile the head holds: not for a tile the input
//!   does not have, and not for one a tier cut;
//! - an input of another shape fails the emit.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use duckdb::Connection;
use serde_json::{json, Value};

const GRAPH: &str = "d1000000-0000-4000-8000-000000000001";
const ROOT: &str = "d1000000-0000-4000-8000-000000000002";
const NG_A: &str = "d1000000-0000-4000-8000-0000000000a1";
const N_A: &str = "d1000000-0000-4000-8000-0000000000a2";
const NG_B: &str = "d1000000-0000-4000-8000-0000000000b1";
const N_B: &str = "d1000000-0000-4000-8000-0000000000b2";
const R1: &str = "d5000000-0000-4000-8000-000000000001";
const R2: &str = "d5000000-0000-4000-8000-000000000002";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("rm-emit-facts-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn tile_id(record: &str, n: u8) -> String {
    format!("d6{n}00000-0000-4000-8000-{}", &record[24..])
}

/// Two records of one model with two number fields, each its own field group:
/// R1 holds both, R2 the first only.
fn write_input(dir: &Path, facts: Option<Value>) {
    let node = |id: &str, ng: Option<&str>, alias: &str, dt: &str| {
        json!({"nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias, "datatype": dt, "graph_id": GRAPH,
               "istopnode": ng.is_none(), "is_collector": false, "isrequired": false, "issearchable": true,
               "exportable": false, "sortorder": 0, "config": {}})
    };
    let graph = json!({"graph": [{"graphid": GRAPH, "name": "Thing", "root": node(ROOT, None, "thing", "semantic"),
        "nodes": [node(ROOT, None, "thing", "semantic"), node(NG_A, Some(NG_A), "a_group", "semantic"),
                  node(N_A, Some(NG_A), "a", "number"), node(NG_B, Some(NG_B), "b_group", "semantic"),
                  node(N_B, Some(NG_B), "b", "number")],
        "nodegroups": [{"nodegroupid": NG_A, "cardinality": "1", "parentnodegroup_id": null},
                       {"nodegroupid": NG_B, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [{"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": NG_A, "graph_id": GRAPH},
                  {"edgeid": "e2", "domainnode_id": NG_A, "rangenode_id": N_A, "graph_id": GRAPH},
                  {"edgeid": "e3", "domainnode_id": ROOT, "rangenode_id": NG_B, "graph_id": GRAPH},
                  {"edgeid": "e4", "domainnode_id": NG_B, "rangenode_id": N_B, "graph_id": GRAPH}]}]});
    let tile = |id: &str, n: u8, ng: &str, data: Value| {
        json!({"tileid": tile_id(id, n), "nodegroup_id": ng, "parenttile_id": null,
               "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null, "data": data})
    };
    let record = |id: &str, name: &str, tiles: Vec<Value>| {
        json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": GRAPH, "name": name, "legacyid": null,
                "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}}, "tiles": tiles})
    };
    let resources = vec![
        record(R1, "One", vec![tile(R1, 1, NG_A, json!({N_A: 5})), tile(R1, 2, NG_B, json!({N_B: 7}))]),
        record(R2, "Two", vec![tile(R2, 1, NG_A, json!({N_A: 9}))]),
    ];
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    std::fs::create_dir_all(dir.join("resources/thing")).unwrap();
    std::fs::write(dir.join("graphs").join(format!("{GRAPH}.json")), graph.to_string()).unwrap();
    std::fs::write(dir.join("resources/thing/r.json"), json!({"business_data": {"resources": resources}}).to_string()).unwrap();
    if let Some(f) = facts {
        std::fs::write(dir.join(ros_madair_emit::MEMORY_FACTS_INPUT), f.to_string()).unwrap();
    }
}

fn emit(input: &Path, out: &Path, tier: Option<&ros_madair_emit::TierFilter>) -> Result<(), String> {
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &ros_madair_handlers::default_registry(),
        &HashMap::new(),
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn manifest(out: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap()
}

/// `(resource, tile, nodegroup, remembered_at, note, new_record, stands_in)` per row, in file order.
fn store(out: &Path) -> Vec<(String, String, String, i64, Option<String>, bool, bool)> {
    let conn = Connection::open_in_memory().unwrap();
    let sql = format!(
        "SELECT resource_id, tile_id, nodegroup_id, remembered_at, note, new_record, stands_in FROM read_parquet('{}')",
        out.join(ros_madair_emit::MEMORY_FACTS_FILE).display()
    );
    let mut stmt = conn.prepare(&sql).unwrap();
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))).unwrap();
    rows.map(|r| r.unwrap()).collect()
}

fn facts() -> Value {
    json!({"facts": [
        {"tile": tile_id(R2, 1), "resource": R2, "at": 300, "new_record": true},
        {"tile": tile_id(R1, 2), "resource": R1, "at": 200, "note": "the smith said", "stands_in": true},
        {"tile": tile_id(R1, 1), "resource": R1, "at": 100, "note": "I counted"},
        // A tile the input does not have: no row.
        {"tile": "d6900000-0000-4000-8000-000000000009", "resource": R1, "at": 400, "note": "about nothing"},
    ]})
}

#[test]
fn without_the_input_the_head_is_as_before_and_with_it_the_store_is_listed_and_hashed() {
    let plain_in = scratch("plain-in");
    write_input(&plain_in, None);
    let (plain, again) = (scratch("plain-out"), scratch("plain-again"));
    emit(&plain_in, &plain, None).unwrap();
    emit(&plain_in, &again, None).unwrap();
    assert!(!plain.join(ros_madair_emit::MEMORY_FACTS_FILE).exists());
    assert_eq!(manifest(&plain)["snapshot_id"], manifest(&again)["snapshot_id"]);
    assert!(!manifest(&plain).to_string().contains("memory_facts"));

    let with_in = scratch("with-in");
    write_input(&with_in, Some(facts()));
    let with = scratch("with-out");
    emit(&with_in, &with, None).unwrap();
    let m = manifest(&with);
    assert_eq!(m["format_version"], manifest(&plain)["format_version"], "no version bump");
    let file = with.join(ros_madair_emit::MEMORY_FACTS_FILE);
    let listed = m["artifacts"].as_array().unwrap().iter().find(|a| a["path"] == ros_madair_emit::MEMORY_FACTS_FILE).expect("listed in the manifest");
    assert_eq!(listed["bytes"], std::fs::metadata(&file).unwrap().len());
    assert_eq!(listed["sha256"].as_str().unwrap().len(), 64);
    assert_ne!(m["snapshot_id"], manifest(&plain)["snapshot_id"], "the id covers the store");
    // Every other file of the head is byte for byte what it is without the store.
    for a in manifest(&plain)["artifacts"].as_array().unwrap() {
        let same = m["artifacts"].as_array().unwrap().iter().find(|b| b["path"] == a["path"]).unwrap_or_else(|| panic!("{} is gone", a["path"]));
        assert_eq!(same["sha256"], a["sha256"], "{}", a["path"]);
    }
    // The rows: one per fact whose tile the head holds, sorted, the field
    // group taken from the tile.
    assert_eq!(
        store(&with),
        [
            (R1.to_string(), tile_id(R1, 1), NG_A.to_string(), 100, Some("I counted".to_string()), false, false),
            (R1.to_string(), tile_id(R1, 2), NG_B.to_string(), 200, Some("the smith said".to_string()), false, true),
            (R2.to_string(), tile_id(R2, 1), NG_A.to_string(), 300, None, true, false),
        ]
    );
    // The same input gives the same store and the same id.
    let with_again = scratch("with-again");
    emit(&with_in, &with_again, None).unwrap();
    assert_eq!(manifest(&with_again)["snapshot_id"], m["snapshot_id"]);
    // Signed: the store is covered; altered, the head fails.
    let key = scratch("key").join("k.key");
    ros_madair_emit::sign_head(&with, &key).unwrap();
    assert!(matches!(ros_madair_emit::verify_head(&with).unwrap(), ros_madair_emit::HeadTrust::Verified { .. }));
    let mut bytes = std::fs::read(&file).unwrap();
    let n = bytes.len() / 2;
    bytes[n] ^= 0xff;
    std::fs::write(&file, bytes).unwrap();
    assert!(matches!(ros_madair_emit::verify_head(&with).unwrap(), ros_madair_emit::HeadTrust::Failed { .. }), "a tampered store verified");
    // An emit into the same directory WITHOUT the input removes the store an
    // earlier emit left there.
    emit(&plain_in, &with_again, None).unwrap();
    assert!(!with_again.join(ros_madair_emit::MEMORY_FACTS_FILE).exists());
    assert_eq!(manifest(&with_again)["snapshot_id"], manifest(&plain)["snapshot_id"]);
}

#[test]
fn a_tier_cuts_the_note_with_the_tile_and_a_wrong_shape_fails() {
    let input = scratch("tier-in");
    write_input(&input, Some(facts()));
    let out = scratch("tier-out");
    let tier = ros_madair_emit::TierFilter { name: "public".into(), exclude_nodegroups: HashSet::from([NG_B.to_string()]), ..Default::default() };
    emit(&input, &out, Some(&tier)).unwrap();
    let rows = store(&out);
    assert_eq!(rows.iter().map(|r| r.1.clone()).collect::<Vec<_>>(), [tile_id(R1, 1), tile_id(R2, 1)], "{rows:?}");
    let bytes = std::fs::read(out.join(ros_madair_emit::MEMORY_FACTS_FILE)).unwrap();
    assert!(!bytes.windows(14).any(|w| w == b"the smith said"), "the note of a cut tile is in the store");

    let bad = scratch("bad-in");
    write_input(&bad, Some(json!({"fact": []})));
    let e = emit(&bad, &scratch("bad-out"), None).unwrap_err();
    assert!(e.contains("memory_facts.json") && e.contains("fact"), "{e}");
}
