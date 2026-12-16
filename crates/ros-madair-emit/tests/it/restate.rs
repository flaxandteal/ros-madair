// SPDX-License-Identifier: AGPL-3.0-or-later
//! **`restate.json`**: what an overlay's data directory restates of the layers
//! it will be stacked on (the `restate` module).
//!
//! - `value_concepts`: a `concept` tile's label VALUE id is indexed under the
//!   concept it names, though the data directory carries no vocabulary, and no
//!   vocabulary file is written for it;
//! - `entries`: a record's map pin is taken from the restatement where the
//!   overlay has no geometry for it, and from the overlay's own geometry where
//!   it has; the two render columns are written as given;
//! - a data directory WITHOUT the file emits the same bytes as before (the
//!   snapshot id of the same input does not move), and a file of another
//!   shape fails the emit.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use duckdb::Connection;
use serde_json::{json, Value};

const GRAPH: &str = "d1000000-0000-4000-8000-000000000001";
const ROOT: &str = "d1000000-0000-4000-8000-000000000002";
const NG_KIND: &str = "d1000000-0000-4000-8000-0000000000a1";
const N_KIND: &str = "d1000000-0000-4000-8000-0000000000a2";
const NG_GEOM: &str = "d1000000-0000-4000-8000-0000000000b1";
const N_GEOM: &str = "d1000000-0000-4000-8000-0000000000b2";
const CONCEPT: &str = "d3000000-0000-4000-8000-000000000001";
const VALUE: &str = "d4000000-0000-4000-8000-000000000001";
const R1: &str = "d5000000-0000-4000-8000-000000000001";
const R2: &str = "d5000000-0000-4000-8000-000000000002";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("rm-emit-restate-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Two records of one model: R1 with a concept tile only, R2 with a concept
/// tile and a point geometry. No vocabulary files.
fn write_input(dir: &Path, restate: Option<Value>) {
    let node = |id: &str, ng: Option<&str>, alias: &str, dt: &str| {
        json!({"nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias, "datatype": dt, "graph_id": GRAPH,
               "istopnode": ng.is_none(), "is_collector": false, "isrequired": false, "issearchable": true,
               "exportable": false, "sortorder": 0, "config": {}})
    };
    let graph = json!({"graph": [{"graphid": GRAPH, "name": "Thing", "root": node(ROOT, None, "thing", "semantic"),
        "nodes": [node(ROOT, None, "thing", "semantic"), node(NG_KIND, Some(NG_KIND), "kind_group", "semantic"),
                  node(N_KIND, Some(NG_KIND), "kind", "concept"), node(NG_GEOM, Some(NG_GEOM), "geom_group", "semantic"),
                  node(N_GEOM, Some(NG_GEOM), "geom", "geojson-feature-collection")],
        "nodegroups": [{"nodegroupid": NG_KIND, "cardinality": "1", "parentnodegroup_id": null},
                       {"nodegroupid": NG_GEOM, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [{"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": NG_KIND, "graph_id": GRAPH},
                  {"edgeid": "e2", "domainnode_id": NG_KIND, "rangenode_id": N_KIND, "graph_id": GRAPH},
                  {"edgeid": "e3", "domainnode_id": ROOT, "rangenode_id": NG_GEOM, "graph_id": GRAPH},
                  {"edgeid": "e4", "domainnode_id": NG_GEOM, "rangenode_id": N_GEOM, "graph_id": GRAPH}]}]});
    let tile = |id: &str, n: u8, ng: &str, data: Value| {
        json!({"tileid": format!("d6{n}00000-0000-4000-8000-{}", &id[24..]), "nodegroup_id": ng, "parenttile_id": null,
               "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null, "data": data})
    };
    let record = |id: &str, name: &str, tiles: Vec<Value>| {
        json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": GRAPH, "name": name, "legacyid": null,
                "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}}, "tiles": tiles})
    };
    let point = json!({"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {},
        "geometry": {"type": "Point", "coordinates": [3.0, 4.0]}}]});
    let resources = vec![
        record(
            R1,
            "One",
            vec![tile(R1, 1, NG_KIND, json!({N_KIND: VALUE}))],
        ),
        record(
            R2,
            "Two",
            vec![
                tile(R2, 1, NG_KIND, json!({N_KIND: VALUE})),
                tile(R2, 2, NG_GEOM, json!({N_GEOM: point})),
            ],
        ),
    ];
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    std::fs::create_dir_all(dir.join("resources/thing")).unwrap();
    std::fs::write(
        dir.join("graphs").join(format!("{GRAPH}.json")),
        graph.to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("resources/thing/r.json"),
        json!({"business_data": {"resources": resources}}).to_string(),
    )
    .unwrap();
    if let Some(r) = restate {
        std::fs::write(dir.join(ros_madair_emit::RESTATE_FILE), r.to_string()).unwrap();
    }
}

fn emit(input: &Path, out: &Path) -> Result<(), String> {
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &ros_madair_handlers::default_registry(),
        &HashMap::new(),
        None,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn snapshot(out: &Path) -> String {
    let m: Value =
        serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap();
    m["snapshot_id"].as_str().unwrap().to_string()
}

fn rows(out: &Path, sql: &str) -> Vec<Vec<Option<String>>> {
    let conn = Connection::open_in_memory().unwrap();
    let sql = sql.replace("{out}", &out.display().to_string());
    let mut stmt = conn.prepare(&sql).unwrap();
    let n = {
        let mut probe = conn.prepare(&sql).unwrap();
        let _ = probe.query([]).unwrap();
        probe.column_count()
    };
    let found = stmt
        .query_map([], |r| {
            (0..n)
                .map(|i| r.get::<_, Option<String>>(i))
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap();
    found.map(|r| r.unwrap()).collect()
}

#[test]
fn an_overlay_restates_value_ids_and_entry_rows() {
    let plain_in = scratch("plain-in");
    write_input(&plain_in, None);
    let plain = scratch("plain-out");
    emit(&plain_in, &plain).unwrap();
    // Without the file: the value id is indexed as it stands, and there is no pin for R1.
    let concepts = "SELECT DISTINCT concept_id FROM read_parquet('{out}/concepts_*.parquet')";
    assert_eq!(rows(&plain, concepts), [[Some(VALUE.to_string())]]);
    let entry = "SELECT resource_id, geo_descriptor, render_summary, render_fields FROM read_parquet('{out}/resources_*.parquet') ORDER BY resource_id";
    let own_pin = Some(r#"{"type":"Point","coordinates":[3,4]}"#.to_string());
    assert_eq!(
        rows(&plain, entry),
        [
            vec![Some(R1.into()), None, None, None],
            vec![Some(R2.into()), own_pin.clone(), None, None]
        ]
    );
    // The same input emits the same head: nothing about an emit without the file moved.
    let again = scratch("plain-again");
    emit(&plain_in, &again).unwrap();
    assert_eq!(snapshot(&plain), snapshot(&again));

    let pin = r#"{"type":"Point","coordinates":[10,50]}"#;
    let restated_in = scratch("restated-in");
    write_input(
        &restated_in,
        Some(json!({
        "value_concepts": {VALUE: CONCEPT},
        "entries": {
            R1: {"geo_descriptor": pin, "render_summary": r#"{"n":[{"id":"x","title":"X"}]}"#, "render_fields": r#"{"status":"Burned"}"#},
            R2: {"geo_descriptor": pin, "render_fields": r#"{"status":"Open"}"#},
        }})),
    );
    let restated = scratch("restated-out");
    emit(&restated_in, &restated).unwrap();
    // The value id is indexed under its concept; no vocabulary file is written for it.
    assert_eq!(rows(&restated, concepts), [[Some(CONCEPT.to_string())]]);
    assert!(
        !restated.join("concept_catalog.parquet").exists()
            && !restated.join("concept_labels.parquet").exists()
    );
    // R1 has no geometry here: the restated pin. R2 has one: its own. Render columns as given.
    assert_eq!(
        rows(&restated, entry),
        [
            vec![
                Some(R1.into()),
                Some(pin.into()),
                Some(r#"{"n":[{"id":"x","title":"X"}]}"#.into()),
                Some(r#"{"status":"Burned"}"#.into())
            ],
            vec![
                Some(R2.into()),
                own_pin,
                None,
                Some(r#"{"status":"Open"}"#.into())
            ],
        ]
    );
    // A restated pin makes no grid row: the grid is of this layer's own geometry.
    assert_eq!(
        rows(
            &restated,
            "SELECT DISTINCT resource_id FROM read_parquet('{out}/grid_*.parquet')"
        ),
        [[Some(R2.to_string())]]
    );
    // The tiles are the same whether or not anything was restated.
    let tiles = "SELECT tileid, data FROM read_parquet('{out}/tiles_*.parquet') ORDER BY tileid";
    assert_eq!(rows(&plain, tiles), rows(&restated, tiles));

    // A file of another shape fails the emit, naming it.
    let bad_in = scratch("bad-in");
    write_input(&bad_in, Some(json!({"entry": {}})));
    let e = emit(&bad_in, &scratch("bad-out")).unwrap_err();
    assert!(e.contains("restate.json"), "{e}");
}
