// SPDX-License-Identifier: AGPL-3.0-or-later
//! **`duration` and `relative-time` end to end: emit → ordered store → `Range`.**
//!
//! The two datatypes are alizarin-datetime-core's, registered over the
//! extension C ABI (`ros_madair_handlers::default_registry`). A value is whole
//! ticks on its node's scale and its index key is those ticks, so the emitter
//! melts it into `ordered_<graph>.parquet` as it stands and the compiler reads
//! a bound, written as an ISO 8601 duration, through the same handler
//! (`quantize_ordered_bounds`). This test emits a model with one node of each,
//! then asks ranges over them, and checks which heads declare the handlers.

use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_compile::quantize_ordered_bounds;
use ros_madair_duck::DuckReader;
use ros_madair_handlers::default_registry;
use ros_madair_query::{Expr, Measure, Query};
use serde_json::json;

const GRAPH: &str = "b7e11d00-0000-4000-8000-0000000000d1";
const ROOT: &str = "b7e11d00-1ae0-11f0-b22a-8fd6f4eb1ad1";
// A cardinality-1 `closure` nodegroup: how long a place stays shut (a
// `duration` in quarter-days) and when it reopens, counted in days from the
// day the company set out (a `relative-time`).
const NG: &str = "cccc1111-0000-4000-8000-0000000000d1";
const LEN: &str = "dddd1111-0000-4000-8000-0000000000d1";
const OPENS: &str = "dddd1111-0000-4000-8000-0000000000d2";

const R_HOUR: &str = "11111111-0000-4000-8000-0000000000d1"; // shut 6 hours, opens day 1
const R_DAYS: &str = "22221111-0000-4000-8000-0000000000d1"; // shut 2 days, opens day 3
const R_WEEK: &str = "33331111-0000-4000-8000-0000000000d1"; // shut 7 days, opens day 8
const R_OTHER: &str = "44441111-0000-4000-8000-0000000000d1"; // shut 30 days, opens day 2 OF ANOTHER COUNT

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-dur-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn edge(id: &str, from: &str, to: &str) -> serde_json::Value {
    json!({ "edgeid": id, "domainnode_id": from, "rangenode_id": to, "graph_id": GRAPH })
}

fn node(id: &str, alias: &str, datatype: &str, config: serde_json::Value) -> serde_json::Value {
    json!({
        "nodeid": id, "nodegroup_id": NG, "name": alias, "alias": alias,
        "datatype": datatype, "graph_id": GRAPH, "istopnode": false,
        "is_collector": id == NG, "isrequired": false, "issearchable": true,
        "exportable": false, "sortorder": 0, "config": config,
    })
}

/// The model; `timed` is whether it has the two datetime nodes at all.
fn write_graph(gp: &Path, timed: bool) {
    std::fs::create_dir_all(gp.parent().unwrap()).unwrap();
    let root = json!({
        "nodeid": ROOT, "name": "Place", "alias": "place", "datatype": "semantic",
        "graph_id": GRAPH, "istopnode": true,
    });
    let mut nodes = vec![root.clone(), node(NG, "closure", "semantic", json!(null))];
    let mut edges = vec![edge("e1110000-0000-4000-8000-0000000000d1", ROOT, NG)];
    if timed {
        nodes.push(node(
            LEN,
            "length",
            "duration",
            json!({"unit": "day", "precision": 2}),
        ));
        nodes.push(node(
            OPENS,
            "opens",
            "relative-time",
            json!({"unit": "day", "epochDefault": "setting-out"}),
        ));
        edges.push(edge("e1110000-0000-4000-8000-0000000000d2", NG, LEN));
        edges.push(edge("e1110000-0000-4000-8000-0000000000d3", NG, OPENS));
    } else {
        nodes.push(node(LEN, "length", "number", json!(null)));
        edges.push(edge("e1110000-0000-4000-8000-0000000000d2", NG, LEN));
    }
    let doc = json!({ "graph": [{
        "graphid": GRAPH, "name": "Place", "root": root,
        "nodes": nodes,
        "nodegroups": [
            { "nodegroupid": NG, "cardinality": "1", "parentnodegroup_id": null },
        ],
        "edges": edges,
    }]});
    std::fs::write(gp, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
}

fn resource(r: &str, tile: &str, data: serde_json::Value) -> serde_json::Value {
    json!({
        "resourceinstance": { "resourceinstanceid": r, "graph_id": GRAPH, "name": r, "legacyid": null,
            "descriptors": { "en": { "name": r, "description": "", "map_popup": "" } } },
        "tiles": [ json!({
            "tileid": tile, "nodegroup_id": NG, "parenttile_id": null,
            "resourceinstance_id": r, "sortorder": 0, "provisionaledits": null,
            "data": data,
        }) ],
    })
}

/// Emit the model and its records; returns the head directory and the graph.
fn corpus(timed: bool) -> (PathBuf, StaticGraph) {
    let dir = scratch("corpus");
    let gp = dir.join("graphs").join(format!("{GRAPH}.json"));
    write_graph(&gp, timed);
    let rdir = dir.join("resources").join("place");
    std::fs::create_dir_all(&rdir).unwrap();
    // Tile values as the handlers' coercion writes them: ticks on the node's
    // scale (hundredths of a day for `length`, days for `opens`).
    let resources = if timed {
        vec![
            resource(
                R_HOUR,
                "a1110000-0000-4000-8000-0000000000d0",
                json!({ LEN: {"ticks": 25}, OPENS: {"ticks": 1} }),
            ),
            resource(
                R_DAYS,
                "a2220000-0000-4000-8000-0000000000d0",
                json!({ LEN: {"ticks": 200}, OPENS: {"ticks": 3} }),
            ),
            resource(
                R_WEEK,
                "a3330000-0000-4000-8000-0000000000d0",
                json!({ LEN: {"ticks": 700}, OPENS: {"ticks": 8} }),
            ),
            resource(
                R_OTHER,
                "a4440000-0000-4000-8000-0000000000d0",
                json!({ LEN: {"ticks": 3000}, OPENS: {"ticks": 2, "epoch": "the-flood"} }),
            ),
        ]
    } else {
        vec![resource(
            R_HOUR,
            "a1110000-0000-4000-8000-0000000000d0",
            json!({ LEN: 6 }),
        )]
    };
    std::fs::write(
        rdir.join("places.json"),
        serde_json::to_vec_pretty(&json!({ "business_data": { "resources": resources } })).unwrap(),
    )
    .unwrap();

    let pq = scratch("pq");
    ros_madair_emit::emit_parquet(
        dir.to_str().unwrap(),
        pq.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &std::collections::HashMap::new(),
    )
    .expect("emit parquet");

    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&gp).unwrap()).unwrap();
    let graph: StaticGraph = serde_json::from_value(raw["graph"][0].clone()).unwrap();
    (pq, graph)
}

fn declared(head: &Path) -> Vec<String> {
    let m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
    m["handlers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["datatype"].as_str().unwrap().to_string())
        .collect()
}

fn q(w: Expr) -> Query {
    Query {
        model: GRAPH.into(),
        r#where: Some(w),
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}

#[test]
fn a_duration_and_a_relative_time_are_range_queryable_by_iso_bounds() {
    let (head, graph) = corpus(true);
    let registry = default_registry();
    let duck = DuckReader::open(
        head.join(format!("tiles_{GRAPH}.parquet"))
            .to_str()
            .unwrap(),
    )
    .expect("open duck");
    // A bound as a person writes it, read on the node's scale by the handler.
    let between = |path: &str, lo: &str, hi: &str| Expr::Range {
        path: path.into(),
        lo: quantize_ordered_bounds(&graph, path, &registry, lo)
            .unwrap()
            .0,
        hi: quantize_ordered_bounds(&graph, path, &registry, hi)
            .unwrap()
            .1,
    };
    let ids = |w: Expr| {
        let mut v = duck.resolve_ids(&q(w), &graph, &registry).unwrap();
        v.sort();
        v
    };
    let set = |xs: &[&str]| {
        let mut v: Vec<String> = xs.iter().map(|s| s.to_string()).collect();
        v.sort();
        v
    };

    // The bound is on the node's scale: two days are 200 hundredths of a day.
    assert_eq!(
        quantize_ordered_bounds(&graph, "length", &registry, "P2D").unwrap(),
        (200, 200)
    );
    assert_eq!(
        quantize_ordered_bounds(&graph, "length", &registry, "PT6H").unwrap(),
        (25, 25)
    );
    assert_eq!(
        quantize_ordered_bounds(&graph, "opens", &registry, "P8D").unwrap(),
        (8, 8)
    );
    // What the handler refuses is not a bound: no unit, and a calendar unit
    // on a node counted in days.
    assert!(quantize_ordered_bounds(&graph, "length", &registry, "2").is_err());
    assert!(quantize_ordered_bounds(&graph, "length", &registry, "P1M").is_err());

    // "Shut for two days or less": the six hours and the two days (ON the bound).
    assert_eq!(
        ids(between("length", "PT0S", "P2D")),
        set(&[R_HOUR, R_DAYS])
    );
    // "More than two days, up to a week".
    assert_eq!(ids(between("length", "P2DT6H", "P7D")), set(&[R_WEEK]));
    assert_eq!(ids(between("length", "P8D", "P60D")), set(&[R_OTHER]));

    // "Opens by day 3": day 1 and day 3. The record counted from another epoch
    // (its day 2) is not on this node's count, so it has no key and no match.
    assert_eq!(ids(between("opens", "P0D", "P3D")), set(&[R_HOUR, R_DAYS]));
    assert_eq!(
        ids(between("opens", "P0D", "P100D")),
        set(&[R_HOUR, R_DAYS, R_WEEK])
    );

    // The head says which handlers indexed it.
    assert_eq!(
        declared(&head),
        ["duration", "number", "reference", "relative-time"]
    );
}

#[test]
fn a_head_with_no_such_node_declares_neither_handler() {
    let (head, _) = corpus(false);
    assert_eq!(declared(&head), ["number", "reference"]);
}
