// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Spike for `docs/design/schema-realignment.md`: what a stack does TODAY
//! with an overlay whose model graph was changed by alizarin's graph mutator.**
//!
//! Nothing here is a feature. Each test builds an overlay over the structured
//! fixture world (`support/structured_world.rs`), reads it back three ways
//! (`ros-madair-duck`; the compiler's layered views and SQL run on a bare
//! DuckDB connection, as the browser runs them; the MCP tools), prints what it
//! saw on lines starting `SPIKE|`, and pins the answers the design note quotes.
//! A pin that moves means the note's table is out of date.
//!
//! Run: `cargo test -j2 --release -p ros-madair-mcp --test it schema_realignment:: -- --nocapture --test-threads=1`

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use alizarin_core::graph_mutator::{
    apply_mutations, apply_mutations_create_from_json, generate_uuid_v5, GraphMutation,
    MutatorOptions,
};
use ros_madair_compile::layering::{shadow_set_union, Layer, Stack, EDGE_KEYS, MELT_KEYS};
use ros_madair_duck::{DuckReader, TrustPolicy};
use ros_madair_emit::{ClusterConfig, TextIndexConfig};
use ros_madair_format::ComposeMode;
use ros_madair_handlers::default_registry;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut};
use ros_madair_query::{Expr, FacetSpec, Measure, Query};
use serde_json::{json, Value};

use crate::fixture;
use crate::structured_world as world;
use world::*;

fn note(test: &str, what: &str, saw: impl std::fmt::Display) {
    eprintln!("SPIKE|{test}|{what}|{saw}");
}

fn short(v: &Value, n: usize) -> String {
    let s = v.to_string();
    if s.len() > n {
        format!("{}…", s.chars().take(n).collect::<String>())
    } else {
        s
    }
}

fn load(doc: &Value) -> StaticGraph {
    let raw = doc
        .get("graph")
        .and_then(|g| g.get(0))
        .cloned()
        .unwrap_or_else(|| doc.clone());
    let mut g: StaticGraph = serde_json::from_value(raw).expect("graph");
    g.build_indices();
    g
}

fn base_graph(id: &str) -> StaticGraph {
    load(&graphs().into_iter().find(|(g, _)| *g == id).unwrap().1)
}

fn m(v: Value) -> GraphMutation {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("mutation {v}: {e}"))
}

/// No cards or widgets: the fixture graphs have none, and a widget on a node
/// makes `ChangeNodeType` refuse (seen in `alizarin_migrates_no_tiles`).
fn bare() -> MutatorOptions {
    MutatorOptions {
        autocreate_card: false,
        autocreate_widget: false,
        ..Default::default()
    }
}

fn mutate(g: &StaticGraph, ms: Vec<GraphMutation>) -> Result<StaticGraph, String> {
    apply_mutations(g, ms, bare()).map(|mut g| {
        g.build_indices();
        g
    })
}

fn add_node(alias: &str, datatype: &str, cardinality: &str) -> GraphMutation {
    m(
        json!({"AddNode": {"parent_alias": null, "alias": alias, "name": alias, "cardinality": cardinality,
        "datatype": datatype, "ontology_class": null, "parent_property": "", "description": null, "config": null,
        "options": {}}}),
    )
}

fn text(t: &str) -> Value {
    json!({"en": {"value": t, "direction": "ltr"}})
}
fn point(lng: f64, lat: f64) -> Value {
    json!({"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [lng, lat]}}]})
}
fn a_tile(id: &str, record: &str, nodegroup: &str, data: Value) -> Value {
    json!({"tileid": id, "nodegroup_id": nodegroup, "parenttile_id": null, "resourceinstance_id": record,
           "sortorder": 0, "provisionaledits": null, "data": data})
}
fn record(graph: &str, id: &str, name: &str, tiles: Vec<Value>) -> Value {
    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": graph, "name": name, "legacyid": null,
            "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
           "tiles": tiles})
}
/// A tile id of overlay `layer`.
fn tid(layer: u8, n: u8) -> String {
    format!("9{layer}000000-0000-4000-8000-0000000000{n:02}")
}

/// Emit an overlay head from `graphs` and `records` (graph id → records), as
/// `remember` does: the graph files beside the business data, a text index
/// over every string, the given compose mode. Returns `(head, graphs dir)`.
fn overlay(
    tag: &str,
    graphs: &[&StaticGraph],
    records: Vec<(&str, Vec<Value>)>,
    mode: ComposeMode,
) -> (PathBuf, PathBuf) {
    let src = fixture::scratch(&format!("realign-{tag}-in"));
    std::fs::create_dir_all(src.join("graphs")).unwrap();
    let mut cfg: HashMap<String, ClusterConfig> = HashMap::new();
    for g in graphs {
        let doc = json!({"graph": [serde_json::to_value(g).unwrap()]});
        std::fs::write(
            src.join("graphs").join(format!("{}.json", g.graphid)),
            doc.to_string(),
        )
        .unwrap();
        cfg.insert(
            g.graphid.clone(),
            ClusterConfig {
                text: Some(TextIndexConfig {
                    all_string_nodes: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
    }
    for (graph, rs) in records {
        let rdir = src.join("resources").join(graph);
        std::fs::create_dir_all(&rdir).unwrap();
        std::fs::write(
            rdir.join("r.json"),
            json!({"business_data": {"resources": rs}}).to_string(),
        )
        .unwrap();
    }
    let out = fixture::scratch(&format!("realign-{tag}-out"));
    let _g = fixture::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ros_madair_emit::emit_parquet_composing(
        src.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &cfg,
        None,
        None,
        None,
        mode,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .unwrap_or_else(|e| panic!("emit {tag}: {e}"));
    (out, src.join("graphs"))
}

fn manifest(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap()
}

fn q(model: &str, cond: Expr) -> Query {
    Query {
        model: model.into(),
        r#where: Some(cond),
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}

/// Through `ros-madair-duck`.
fn duck_ids(duck: &DuckReader, graph: &StaticGraph, cond: Expr) -> Result<Vec<String>, String> {
    let mut ids = duck
        .resolve_ids(&q(&graph.graphid, cond), graph, &default_registry())
        .map_err(|e| e.to_string())?;
    ids.sort();
    Ok(ids)
}

/// Through the compiler alone, as the browser package does it: the layered
/// views of `ros_madair_compile::layering` (what `ros-madair-wasm`'s
/// `LayerStack` hands to duckdb-wasm) over the layers' files, each layer's
/// `compose` taken from its manifest, then `compile_query`'s SQL, with no
/// spatial extension (the browser's coarse box test).
fn compiled_ids(dirs: &[&Path], graph: &StaticGraph, cond: Expr) -> Result<Vec<String>, String> {
    let conn = duckdb::Connection::open_in_memory().map_err(|e| e.to_string())?;
    let src = |dir: &Path, prefix: &str| -> Option<String> {
        let mut files: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with(prefix) && n.ends_with(".parquet"))
            .map(|n| format!("'{}'", dir.join(n).display()))
            .collect();
        files.sort();
        (!files.is_empty())
            .then(|| format!("read_parquet([{}], union_by_name=true)", files.join(", ")))
    };
    let layers: Vec<Layer> = dirs
        .iter()
        .enumerate()
        .map(|(rank, dir)| Layer {
            rank,
            compose: manifest(dir)
                .get("compose")
                .filter(|c| !c.is_null())
                .map(|c| serde_json::from_value(c.clone()).unwrap())
                .unwrap_or_default(),
            tiles: src(dir, "tiles_"),
        })
        .collect();
    let stack = Stack::new(layers);
    let run = |sql: &str| conn.execute_batch(sql).map_err(|e| format!("{e}: {sql}"));
    for s in stack.prepare_sql() {
        run(&s)?;
    }
    run(&format!("CREATE VIEW tiles AS {}", stack.tiles_select()))?;
    let mut has: HashSet<&str> = HashSet::new();
    for (prefix, view) in [
        ("edges_", "edges"),
        ("redges_", "edges_rev"),
        ("concepts_", "concept_index"),
        ("ordered_", "ordered_index"),
        ("grid_", "grid"),
        ("resources_", "resources"),
    ] {
        let held: Vec<(usize, String)> = dirs
            .iter()
            .enumerate()
            .filter_map(|(rank, d)| src(d, prefix).map(|s| (rank, s)))
            .collect();
        if held.is_empty() {
            continue;
        }
        let select = match view {
            "edges" | "edges_rev" => stack.derived_select(&held, EDGE_KEYS, "*"),
            "concept_index" | "ordered_index" => stack.derived_select(&held, MELT_KEYS, "*"),
            _ => shadow_set_union(&held, &["resource_id"], "*"),
        };
        run(&format!("CREATE VIEW {view} AS {select}"))?;
        has.insert(view);
    }
    let sql = ros_madair_compile::compile_query(
        &q(&graph.graphid, cond),
        graph,
        &[graph],
        &default_registry(),
        false,
        has.contains("edges"),
        has.contains("concept_index"),
        has.contains("ordered_index"),
        has.contains("grid"),
        false,
        &HashSet::new(),
    )
    .map_err(|e| e.0)?;
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mut ids: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// Both readers, which must agree; the answer in a short form.
fn both(
    test: &str,
    what: &str,
    dirs: &[&Path],
    graph: &StaticGraph,
    cond: Expr,
) -> Result<Vec<String>, String> {
    let duck = DuckReader::open_layers(dirs).map_err(|e| e.to_string())?;
    let a = duck_ids(&duck, graph, cond.clone());
    let b = compiled_ids(dirs, graph, cond);
    let show = |r: &Result<Vec<String>, String>| match r {
        Ok(ids) => format!("{:?}", ids.iter().map(|i| name_of(i)).collect::<Vec<_>>()),
        Err(e) => format!("REFUSED: {}", e.chars().take(140).collect::<String>()),
    };
    note(
        test,
        what,
        format!("duck {} ; compiler-sql {}", show(&a), show(&b)),
    );
    assert_eq!(
        a.as_ref().ok(),
        b.as_ref().ok(),
        "{what}: the two readers disagree"
    );
    assert_eq!(a.is_err(), b.is_err(), "{what}: one reader refused");
    a
}

fn name_of(id: &str) -> String {
    for (n, name) in [(1u8, "Hollowmere"), (2, "Marrow Ford"), (3, "Cael Tower")] {
        if id == place(n) {
            return name.into();
        }
    }
    id.chars().take(8).collect()
}

fn bbox(path: &str, lng: f64, lat: f64) -> Expr {
    Expr::Bbox {
        path: path.into(),
        min_lng: lng - 0.5,
        min_lat: lat - 0.5,
        max_lng: lng + 0.5,
        max_lat: lat + 0.5,
    }
}
fn grid(path: &str, lng: f64, lat: f64) -> Expr {
    Expr::GridBox {
        path: path.into(),
        min_lng: lng - 0.02,
        min_lat: lat - 0.02,
        max_lng: lng + 0.02,
        max_lat: lat + 0.02,
    }
}
/// `lo ≤ field ≤ hi` on a number field, in the keys the emitter stored.
fn between(graph: &StaticGraph, path: &str, lo: &str, hi: &str) -> Expr {
    let key = |raw: &str| {
        ros_madair_compile::quantize_ordered(graph, path, &default_registry(), raw)
            .unwrap_or_else(|e| panic!("{path} {raw}: {}", e.0))
    };
    Expr::Range {
        path: path.into(),
        lo: key(lo),
        hi: key(hi),
    }
}
fn has(path: &str) -> Expr {
    Expr::HasValue { path: path.into() }
}

fn tiles_of(duck: &DuckReader, id: &str, nodegroup: &str) -> usize {
    duck.resource_tiles(id)
        .expect("tiles")
        .iter()
        .filter(|t| t.nodegroup_id == nodegroup)
        .count()
}

fn session(layers: Vec<PathBuf>, graphs: Vec<PathBuf>) -> Result<Session, String> {
    Session::open(&Config {
        layers,
        graphs,
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
}

const P: &str = G_PLACE;

// ---------------------------------------------------------------------------
// 1. ChangeCardinality (one → many) on the geometry group.
// ---------------------------------------------------------------------------

#[test]
fn s1_a_geometry_group_widened_to_many() {
    let t = "s1";
    let (base, base_graphs) = head().clone();
    let place0 = base_graph(P);
    let geo_ng = group(P, GEOMETRY);
    let geo = node(P, GEOMETRY, 1);
    let place_n = mutate(
        &place0,
        vec![m(
            json!({"ChangeCardinality": {"node_id": "geometry_group", "cardinality": "n"}}),
        )],
    )
    .expect("mutate");
    let card = |g: &StaticGraph| {
        g.nodegroups_slice()
            .iter()
            .find(|n| n.nodegroupid == geo_ng)
            .unwrap()
            .cardinality
            .clone()
    };
    note(
        t,
        "cardinality before/after",
        format!("{:?} / {:?}", card(&place0), card(&place_n)),
    );
    assert_eq!(card(&place_n).as_deref(), Some("n"));
    // The mutator changed nothing else: same node ids, same nodegroup ids.
    let ids = |g: &StaticGraph| {
        g.nodes_slice()
            .iter()
            .map(|n| n.nodeid.clone())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(ids(&place0), ids(&place_n));

    // Hollowmere (base: a polygon at 10.0–10.2, 50.0–50.1) gains a second
    // geometry at (20, 60), in a tile of the overlay's own.
    let second = |layer: u8, lng: f64, lat: f64| {
        vec![(
            P,
            vec![record(
                P,
                &place(1),
                "Hollowmere",
                vec![a_tile(
                    &tid(layer, 1),
                    &place(1),
                    &geo_ng,
                    json!({geo.clone(): point(lng, lat)}),
                )],
            )],
        )]
    };
    let (widened, widened_graphs) = overlay(
        "s1-widened",
        &[&place_n],
        second(1, 20.0, 60.0),
        ComposeMode::Contribute,
    );
    let (unwidened, _) = overlay(
        "s1-unwidened",
        &[&place0],
        second(1, 20.0, 60.0),
        ComposeMode::Contribute,
    );
    let (later_unwidened, _) = overlay(
        "s1-later",
        &[&place0],
        second(2, 30.0, 70.0),
        ComposeMode::Contribute,
    );

    let single = |dir: &Path| {
        manifest(dir)["compose"]["single_nodegroups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == geo_ng.as_str())
    };
    note(
        t,
        "overlay manifest lists the geometry group as single-valued: widened / unwidened",
        format!("{} / {}", single(&widened), single(&unwidened)),
    );
    assert!(!single(&widened) && single(&unwidened));

    for (label, dirs, expect_tiles) in [
        (
            "base+widened",
            vec![base.as_path(), widened.as_path()],
            2usize,
        ),
        (
            "base+unwidened (control)",
            vec![base.as_path(), unwidened.as_path()],
            1,
        ),
        (
            "base+widened+later layer that did not widen",
            vec![base.as_path(), widened.as_path(), later_unwidened.as_path()],
            1,
        ),
        (
            "base+later unwidened+widened (order swapped)",
            vec![base.as_path(), later_unwidened.as_path(), widened.as_path()],
            2,
        ),
    ] {
        let duck =
            DuckReader::open_layers(&dirs).unwrap_or_else(|e| panic!("{label} does not open: {e}"));
        let n = tiles_of(&duck, &place(1), &geo_ng);
        note(
            t,
            &format!("{label}: opens; geometry tiles of Hollowmere"),
            n,
        );
        assert_eq!(n, expect_tiles, "{label}");
    }

    let dirs = [base.as_path(), widened.as_path()];
    // The same answers whichever graph the READER is given: a condition is
    // lowered by node id and datatype, and cardinality is not consulted.
    for (which, g) in [("base graph", &place0), ("widened graph", &place_n)] {
        let at_base = both(
            t,
            &format!("{which}: bbox on the base polygon"),
            &dirs,
            g,
            bbox("geometry", 10.1, 50.05),
        )
        .unwrap();
        let at_new = both(
            t,
            &format!("{which}: bbox on the second geometry"),
            &dirs,
            g,
            bbox("geometry", 20.0, 60.0),
        )
        .unwrap();
        let grid_base = both(
            t,
            &format!("{which}: grid_box on the base polygon"),
            &dirs,
            g,
            grid("geometry", 10.1, 50.05),
        )
        .unwrap();
        let grid_new = both(
            t,
            &format!("{which}: grid_box on the second geometry"),
            &dirs,
            g,
            grid("geometry", 20.0, 60.0),
        )
        .unwrap();
        let any = both(
            t,
            &format!("{which}: has a geometry"),
            &dirs,
            g,
            has("geometry"),
        )
        .unwrap();
        assert_eq!(at_base, vec![place(1)]);
        assert_eq!(at_new, vec![place(1)]);
        // THE OBSTACLE: the grid holds one row per record, the topmost
        // layer's. The base polygon is no longer found by the grid.
        assert_eq!(
            grid_base,
            Vec::<String>::new(),
            "the base footprint is gone from the grid"
        );
        assert_eq!(grid_new, vec![place(1)]);
        assert_eq!(any, vec![place(1), place(2)]);
    }

    // The tree: with either graph, both geometries are rendered.
    let duck = DuckReader::open_layers(&dirs).unwrap();
    for (which, g) in [("base graph", &place0), ("widened graph", &place_n)] {
        let tree = duck.hydrate(&place(1), g, &["en"]).map(|v| v.to_string());
        let n = tree
            .as_ref()
            .map(|s| s.matches("\"coordinates\"").count())
            .unwrap_or(0);
        note(
            t,
            &format!("hydrate with the {which}: geometries rendered"),
            match &tree {
                Ok(_) => n.to_string(),
                Err(e) => format!("ERROR {e}"),
            },
        );
        // A reader that was not given the widened graph renders ONE of the
        // two tiles, without a word.
        assert_eq!(n, if which == "base graph" { 1 } else { 2 });
    }

    // The MCP server, given the base's graph files and then the widened ones.
    for (which, gdir) in [
        ("base graphs", base_graphs.clone()),
        ("widened graphs", widened_graphs.clone()),
    ] {
        // The NPC graph is needed either way (the widened dir holds only Place).
        let s = session(
            vec![base.clone(), widened.clone()],
            vec![gdir, base_graphs.clone()],
        )
        .expect("session");
        let got = call(&s, "get", json!({"id": place(1), "fields": ["geometry"]})).expect("get");
        let shown = got["record"].to_string().matches("\"coordinates\"").count();
        note(
            t,
            &format!("MCP get, {which}: geometries shown"),
            format!("{shown} ; {}", short(&got["record"], 200)),
        );
        assert_eq!(shown, if which == "base graphs" { 1 } else { 2 });
        let found = call(
            &s,
            "query",
            json!({"model": "place", "where": {"bbox": {"path": "geometry", "min_lng": 19.5, "min_lat": 59.5, "max_lng": 20.5, "max_lat": 60.5}}}),
        );
        note(
            t,
            &format!("MCP query bbox on the second geometry, {which}"),
            found
                .map(|v| short(&v["results"], 200))
                .unwrap_or_else(|e| format!("REFUSED {e}")),
        );
    }
}

// ---------------------------------------------------------------------------
// 2. A new field on an existing model; a new model only in the overlay.
// ---------------------------------------------------------------------------

#[test]
fn s2_a_new_field_and_a_new_model() {
    let t = "s2";
    let (base, base_graphs) = head().clone();
    let place0 = base_graph(P);
    let place_toll = mutate(&place0, vec![add_node("toll", "number", "1")]).expect("AddNode");
    let toll = place_toll.find_node_by_alias("toll").expect("toll").clone();
    let toll_ng = toll.nodegroup_id.clone().unwrap();
    note(
        t,
        "AddNode toll (number): node id, nodegroup id",
        format!("{} {}", toll.nodeid, toll_ng),
    );
    assert_eq!(
        toll.nodeid,
        generate_uuid_v5(("graph", Some(P)), "node-toll"),
        "the id is a function of graph id and alias"
    );
    assert_eq!(
        toll_ng, toll.nodeid,
        "a field added under the root gets a field group of its own, under its own id"
    );

    // AddNodegroup alone, then a node in it: a field group of two fields.
    let grouped = mutate(
        &place0,
        vec![
            m(json!({"AddNode": {"parent_alias": null, "alias": "tolls", "name": "tolls", "cardinality": "n", "datatype": "semantic",
                "ontology_class": null, "parent_property": "", "description": null, "config": null, "options": {}}})),
            m(json!({"AddNode": {"parent_alias": "tolls", "alias": "toll_amount", "name": "toll_amount", "cardinality": "1", "datatype": "number",
                "ontology_class": null, "parent_property": "", "description": null, "config": null, "options": {}}})),
            m(json!({"AddNode": {"parent_alias": "tolls", "alias": "toll_since", "name": "toll_since", "cardinality": "1", "datatype": "edtf",
                "ontology_class": null, "parent_property": "", "description": null, "config": null, "options": {}}})),
        ],
    )
    .expect("a group of two fields");
    let ng_of = |a: &str| {
        grouped
            .find_node_by_alias(a)
            .unwrap()
            .nodegroup_id
            .clone()
            .unwrap()
    };
    note(
        t,
        "a semantic node (many) + two fields under it share one field group",
        ng_of("toll_amount") == ng_of("tolls") && ng_of("toll_since") == ng_of("tolls"),
    );
    assert_eq!(ng_of("toll_amount"), ng_of("toll_since"));
    let lone = mutate(
        &place0,
        vec![m(
            json!({"AddNodegroup": {"parent_alias": null, "nodegroup_id": "b0000000-0000-4000-8000-000000000001", "cardinality": "n"}}),
        )],
    );
    note(
        t,
        "AddNodegroup alone",
        match &lone {
            Ok(g) => format!(
                "ok: {} nodegroups (was {}), {} nodes (was {}): a group with no node in it",
                g.nodegroups_slice().len(),
                place0.nodegroups_slice().len(),
                g.nodes_slice().len(),
                place0.nodes_slice().len()
            ),
            Err(e) => format!("ERROR {e}"),
        },
    );

    // The overlay: Hollowmere's toll is 3.
    let (ov, ov_graphs) = overlay(
        "s2-toll",
        &[&place_toll],
        vec![(
            P,
            vec![record(
                P,
                &place(1),
                "Hollowmere",
                vec![a_tile(
                    &tid(1, 1),
                    &place(1),
                    &toll_ng,
                    json!({toll.nodeid.clone(): 3}),
                )],
            )],
        )],
        ComposeMode::Contribute,
    );
    let dirs = [base.as_path(), ov.as_path()];
    let duck = DuckReader::open_layers(&dirs).expect("the stack opens");
    note(
        t,
        "base + overlay with a new field: opens; toll tiles of Hollowmere",
        tiles_of(&duck, &place(1), &toll_ng),
    );

    let with_new = both(
        t,
        "widened graph: has a toll",
        &dirs,
        &place_toll,
        has("toll"),
    )
    .unwrap();
    assert_eq!(with_new, vec![place(1)]);
    let ranged = both(
        t,
        "widened graph: toll in 0..10",
        &dirs,
        &place_toll,
        between(&place_toll, "toll", "0", "10"),
    );
    assert_eq!(ranged.unwrap(), vec![place(1)]);
    let with_old = both(t, "base graph: has a toll", &dirs, &place0, has("toll"));
    assert!(
        with_old.is_err(),
        "the base graph does not know the field: a refusal, not an empty answer"
    );
    // The base's own fields still answer, with either graph.
    for g in [&place0, &place_toll] {
        assert_eq!(
            both(t, "an old field still answers", &dirs, g, has("status")).unwrap(),
            vec![place(1), place(2)]
        );
    }
    let facet = duck.facet_counts(
        &Query {
            model: P.into(),
            r#where: None,
            measures: vec![Measure::CountRecords],
            limit: None,
        },
        &place_toll,
        &default_registry(),
        &[FacetSpec::Ordered {
            field: "toll".into(),
            boundaries: ["0", "5", "10"]
                .iter()
                .map(|r| {
                    ros_madair_compile::quantize_ordered(
                        &place_toll,
                        "toll",
                        &default_registry(),
                        r,
                    )
                    .unwrap()
                })
                .collect(),
        }],
    );
    note(
        t,
        "ordered facet on the new field (widened graph)",
        match &facet {
            Ok(r) => format!(
                "total {} ; {}",
                r.total,
                serde_json::to_string(&r.facets[0]).unwrap()
            ),
            Err(e) => format!("REFUSED {e}"),
        },
    );
    for (which, g) in [("base graph", &place0), ("widened graph", &place_toll)] {
        let tree = duck.hydrate(&place(1), g, &["en"]);
        note(
            t,
            &format!("hydrate with the {which}: shows the toll"),
            match &tree {
                Ok(v) => format!(
                    "{} ; status shown {}",
                    v.to_string().contains("toll"),
                    v.to_string().contains("Burned")
                ),
                Err(e) => format!("ERROR {e}"),
            },
        );
    }
    for (which, gdirs) in [
        ("base graphs", vec![base_graphs.clone()]),
        (
            "widened graphs first",
            vec![ov_graphs.clone(), base_graphs.clone()],
        ),
        (
            "base graphs first, widened second",
            vec![base_graphs.clone(), ov_graphs.clone()],
        ),
    ] {
        let s = session(vec![base.clone(), ov.clone()], gdirs).expect("session");
        let got = call(&s, "get", json!({"id": place(1)})).map(|v| v["record"].to_string());
        let q = call(
            &s,
            "query",
            json!({"model": "place", "where": {"has_value": {"path": "toll"}}}),
        );
        note(
            t,
            &format!("MCP, {which}: get shows toll / query on toll"),
            format!(
                "{} / {}",
                got.map(|s| s.contains("\"toll\"").to_string())
                    .unwrap_or_else(|e| format!("ERROR {e}")),
                q.map(|v| short(&v, 160)).unwrap_or_else(|e| format!(
                    "REFUSED {}",
                    e.chars().take(160).collect::<String>()
                ))
            ),
        );
    }

    // A model that exists only in the overlay.
    let sign = apply_mutations_create_from_json(
        &json!({"mutations": [
            {"CreateGraph": {"name": "Sign", "is_resource": true, "root_alias": "sign", "root_ontology_class": null}},
            {"AddNode": {"parent_alias": null, "alias": "label", "name": "label", "cardinality": "1", "datatype": "string",
                "ontology_class": null, "parent_property": "", "description": null, "config": null, "options": {}}},
            {"AddNode": {"parent_alias": null, "alias": "hangs_at", "name": "hangs_at", "cardinality": "n", "datatype": "resource-instance-list",
                "ontology_class": null, "parent_property": "", "description": null, "config": {"graphs": [{"graphid": G_PLACE}]}, "options": {}}}
        ], "options": {"autocreate_card": false, "autocreate_widget": false}})
        .to_string(),
        None,
    )
    .map(|mut g| {
        g.build_indices();
        g
    })
    .expect("CreateGraph");
    note(t, "CreateGraph Sign: graph id", &sign.graphid);
    assert_eq!(
        sign.graphid,
        generate_uuid_v5(("skeleton", None), "Sign"),
        "the graph id is a function of the NAME alone"
    );
    let label = sign.find_node_by_alias("label").unwrap().nodeid.clone();
    let hangs = sign.find_node_by_alias("hangs_at").unwrap().nodeid.clone();
    let sign_id = "9f000000-0000-4000-8000-000000000001";
    let (ov_sign, sign_graphs) = overlay(
        "s2-sign",
        &[&sign],
        vec![(
            sign.graphid.as_str(),
            vec![record(
                &sign.graphid,
                sign_id,
                "The Nag's Head",
                vec![
                    a_tile(
                        &tid(3, 1),
                        sign_id,
                        &label,
                        json!({label.clone(): text("The Nag's Head")}),
                    ),
                    a_tile(
                        &tid(3, 2),
                        sign_id,
                        &hangs,
                        json!({hangs.clone(): [{"resourceId": place(1)}]}),
                    ),
                ],
            )],
        )],
        ComposeMode::Contribute,
    );
    let dirs = [base.as_path(), ov_sign.as_path()];
    let duck = DuckReader::open_layers(&dirs).expect("a stack with an overlay-only model opens");
    let signs = duck_ids(&duck, &sign, has("label")).unwrap();
    let linked = both(
        t,
        "the new model's records linking to Hollowmere",
        &dirs,
        &sign,
        Expr::HasLink {
            path: "hangs_at".into(),
            target: Some(place(1)),
        },
    );
    note(
        t,
        "overlay-only model: records with a label / with the link",
        format!("{signs:?} / {linked:?}"),
    );
    assert_eq!(signs, vec![sign_id.to_string()]);
    let cited = duck.cited_by(&hangs, &place(1));
    note(
        t,
        "the base record is cited by the new model's record (reverse edges)",
        format!("{cited:?}"),
    );
    for (which, gdirs) in [
        ("base graphs only", vec![base_graphs.clone()]),
        (
            "base + Sign graphs",
            vec![base_graphs.clone(), sign_graphs.clone()],
        ),
    ] {
        let s = session(vec![base.clone(), ov_sign.clone()], gdirs).expect("session");
        let overview = call(&s, "overview", json!({})).expect("overview");
        let models: Vec<String> = overview["models"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| format!("{}:{}", m["name"].as_str().unwrap_or("?"), m["records"]))
            .collect();
        let found = call(&s, "find", json!({"name": "The Nag's Head"}));
        let got = call(&s, "get", json!({"id": sign_id}));
        let scene = call(&s, "scene", json!({"about": place(1)}));
        note(t, &format!("MCP, {which}: models"), format!("{models:?}"));
        note(
            t,
            &format!("MCP, {which}: find"),
            found
                .map(|v| short(&v, 220))
                .unwrap_or_else(|e| format!("REFUSED {e}")),
        );
        note(
            t,
            &format!("MCP, {which}: get"),
            got.map(|v| short(&v, 220))
                .unwrap_or_else(|e| format!("REFUSED {e}")),
        );
        note(
            t,
            &format!("MCP, {which}: scene of Hollowmere names the sign"),
            scene
                .map(|v| v.to_string().contains("Nag"))
                .map(|b| b.to_string())
                .unwrap_or_else(|e| format!("REFUSED {e}")),
        );
    }
}

// ---------------------------------------------------------------------------
// 3. Two overlays that each widen the same model.
// ---------------------------------------------------------------------------

#[test]
fn s3_two_layers_widen_one_model() {
    let t = "s3";
    let (base, _) = head().clone();
    let place0 = base_graph(P);

    // (a) Different new fields.
    let (ma, mb) = (
        add_node("toll", "number", "1"),
        add_node("knock", "string", "n"),
    );
    let ga = mutate(&place0, vec![ma.clone()]).unwrap();
    let gb = mutate(&place0, vec![mb.clone()]).unwrap();
    let ab = mutate(&place0, vec![ma.clone(), mb.clone()]).unwrap();
    let ba = mutate(&place0, vec![mb.clone(), ma.clone()]).unwrap();
    let shape = |g: &StaticGraph| {
        let nodes: BTreeMap<String, (String, Option<String>)> = g
            .nodes_slice()
            .iter()
            .map(|n| {
                (
                    n.nodeid.clone(),
                    (n.datatype.clone(), n.nodegroup_id.clone()),
                )
            })
            .collect();
        let groups: BTreeMap<String, Option<String>> = g
            .nodegroups_slice()
            .iter()
            .map(|n| (n.nodegroupid.clone(), n.cardinality.clone()))
            .collect();
        let edges: BTreeSet<(String, String)> = g
            .edges_slice()
            .iter()
            .map(|e| (e.domainnode_id.clone(), e.rangenode_id.clone()))
            .collect();
        (nodes, groups, edges)
    };
    note(
        t,
        "(a) two different AddNodes applied in either order give the same nodes, groups and edges",
        shape(&ab) == shape(&ba),
    );
    assert_eq!(shape(&ab), shape(&ba));
    let (toll, knock) = (
        ab.find_node_by_alias("toll").unwrap().nodeid.clone(),
        ab.find_node_by_alias("knock").unwrap().nodeid.clone(),
    );
    let (ova, _) = overlay(
        "s3-a",
        &[&ga],
        vec![(
            P,
            vec![record(
                P,
                &place(1),
                "Hollowmere",
                vec![a_tile(
                    &tid(1, 1),
                    &place(1),
                    &toll,
                    json!({toll.clone(): 3}),
                )],
            )],
        )],
        ComposeMode::Contribute,
    );
    let (ovb, _) = overlay(
        "s3-b",
        &[&gb],
        vec![(
            P,
            vec![record(
                P,
                &place(1),
                "Hollowmere",
                vec![a_tile(
                    &tid(2, 1),
                    &place(1),
                    &knock,
                    json!({knock.clone(): text("three raps")}),
                )],
            )],
        )],
        ComposeMode::Contribute,
    );
    for (order, dirs) in [
        ("A below B", [base.as_path(), ova.as_path(), ovb.as_path()]),
        ("B below A", [base.as_path(), ovb.as_path(), ova.as_path()]),
    ] {
        let a = both(
            t,
            &format!("(a) {order}: has a toll (graph with both fields)"),
            &dirs,
            &ab,
            has("toll"),
        )
        .unwrap();
        let b = both(
            t,
            &format!("(a) {order}: has a knock (graph with both fields)"),
            &dirs,
            &ab,
            has("knock"),
        )
        .unwrap();
        assert_eq!((a, b), (vec![place(1)], vec![place(1)]), "{order}");
        // Each writer's own graph does not know the other's field.
        assert!(both(
            t,
            &format!("(a) {order}: has a knock, asked with A's graph"),
            &dirs,
            &ga,
            has("knock")
        )
        .is_err());
    }

    // (b) The same alias, declared with two datatypes.
    let mb2 = add_node("toll", "string", "1");
    let gb2 = mutate(&place0, vec![mb2.clone()]).unwrap();
    let toll_b = gb2.find_node_by_alias("toll").unwrap().clone();
    note(
        t,
        "(b) `toll` declared as number and as string: node ids",
        format!("{toll} / {}", toll_b.nodeid),
    );
    assert_eq!(
        toll, toll_b.nodeid,
        "one alias, one id, whatever the datatype"
    );
    let replay = mutate(&place0, vec![ma.clone(), mb2.clone()]);
    note(
        t,
        "(b) both declarations replayed onto one graph",
        match &replay {
            Ok(_) => "accepted".to_string(),
            Err(e) => format!("REFUSED: {e}"),
        },
    );
    assert!(replay.is_err());
    // A's layer: Hollowmere 3, Marrow Ford 5. B's layer: Hollowmere "three gold", Cael Tower "free".
    let (ova, _) = overlay(
        "s3-num",
        &[&ga],
        vec![(
            P,
            vec![
                record(
                    P,
                    &place(1),
                    "Hollowmere",
                    vec![a_tile(
                        &tid(1, 1),
                        &place(1),
                        &toll,
                        json!({toll.clone(): 3}),
                    )],
                ),
                record(
                    P,
                    &place(2),
                    "Marrow Ford",
                    vec![a_tile(
                        &tid(1, 2),
                        &place(2),
                        &toll,
                        json!({toll.clone(): 5}),
                    )],
                ),
            ],
        )],
        ComposeMode::Contribute,
    );
    let (ovb, _) = overlay(
        "s3-str",
        &[&gb2],
        vec![(
            P,
            vec![
                record(
                    P,
                    &place(1),
                    "Hollowmere",
                    vec![a_tile(
                        &tid(2, 1),
                        &place(1),
                        &toll,
                        json!({toll.clone(): text("three gold")}),
                    )],
                ),
                record(
                    P,
                    &place(3),
                    "Cael Tower",
                    vec![a_tile(
                        &tid(2, 3),
                        &place(3),
                        &toll,
                        json!({toll.clone(): text("free")}),
                    )],
                ),
            ],
        )],
        ComposeMode::Contribute,
    );
    for (order, dirs) in [
        (
            "number below string",
            [base.as_path(), ova.as_path(), ovb.as_path()],
        ),
        (
            "string below number",
            [base.as_path(), ovb.as_path(), ova.as_path()],
        ),
    ] {
        let duck = DuckReader::open_layers(&dirs).expect("opens");
        let stored: Vec<String> = duck
            .resource_tiles(&place(1))
            .unwrap()
            .iter()
            .filter(|x| x.nodegroup_id == toll)
            .map(|x| x.data.get(&toll).map(|v| v.to_string()).unwrap_or_default())
            .collect();
        note(
            t,
            &format!("(b) {order}: Hollowmere's toll tile(s)"),
            format!("{stored:?}"),
        );
        for (which, g) in [("number graph", &ga), ("string graph", &gb2)] {
            let _ = both(
                t,
                &format!("(b) {order}, {which}: has a toll"),
                &dirs,
                g,
                has("toll"),
            );
            let tree = duck.hydrate(&place(1), g, &["en"]);
            note(
                t,
                &format!("(b) {order}, {which}: hydrate Hollowmere"),
                match &tree {
                    Ok(v) => short(&v["toll"], 120),
                    Err(e) => format!(
                        "ERROR {}",
                        e.to_string().chars().take(160).collect::<String>()
                    ),
                },
            );
            let tree3 = duck.hydrate(
                &place(if which == "number graph" { 3 } else { 2 }),
                g,
                &["en"],
            );
            note(
                t,
                &format!("(b) {order}, {which}: hydrate a record the OTHER layer wrote"),
                match &tree3 {
                    Ok(v) => short(&v["toll"], 120),
                    Err(e) => format!(
                        "ERROR {}",
                        e.to_string().chars().take(160).collect::<String>()
                    ),
                },
            );
        }
        let r = both(
            t,
            &format!("(b) {order}, number graph: toll in 0..10"),
            &dirs,
            &ga,
            between(&ga, "toll", "0", "10"),
        );
        note(
            t,
            &format!("(b) {order}: range answer"),
            format!(
                "{:?}",
                r.as_ref()
                    .map(|ids| ids.iter().map(|i| name_of(i)).collect::<Vec<_>>())
            ),
        );
        // Both `toll`s are single-valued under ONE group id, so on Hollowmere
        // the upper layer's value hides the lower's, whatever their types; a
        // number condition then finds only the values that are numbers.
        assert_eq!(stored.len(), 1);
        assert_eq!(
            r.unwrap(),
            if order == "number below string" {
                vec![place(2)]
            } else {
                vec![place(1), place(2)]
            }
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Ids the mutator makes.
// ---------------------------------------------------------------------------

#[test]
fn s4_ids_are_a_function_of_graph_and_alias() {
    let t = "s4";
    let place0 = base_graph(P);
    let npc0 = base_graph(G_NPC);
    let id = |g: &StaticGraph, mu: GraphMutation, alias: &str| {
        mutate(g, vec![mu])
            .unwrap()
            .find_node_by_alias(alias)
            .unwrap()
            .nodeid
            .clone()
    };
    let a = id(&place0, add_node("toll", "number", "1"), "toll");
    let again = id(&place0, add_node("toll", "number", "1"), "toll");
    let other_type = id(&place0, add_node("toll", "string", "n"), "toll");
    let other_alias = id(&place0, add_node("Toll", "number", "1"), "Toll");
    let near_alias = id(&place0, add_node("toll_gold", "number", "1"), "toll_gold");
    let other_model = id(&npc0, add_node("toll", "number", "1"), "toll");
    note(t, "same graph, same alias, twice", a == again);
    note(
        t,
        "same alias, another datatype and cardinality",
        a == other_type,
    );
    note(t, "alias differing only in case", a == other_alias);
    note(t, "another alias for the same idea", a == near_alias);
    note(t, "same alias on another model", a == other_model);
    assert!(
        a == again && a == other_type && a != other_alias && a != near_alias && a != other_model
    );
    // After another mutation first: still the same id (no counter, no order).
    let later = mutate(
        &place0,
        vec![
            add_node("knock", "string", "n"),
            add_node("toll", "number", "1"),
        ],
    )
    .unwrap()
    .find_node_by_alias("toll")
    .unwrap()
    .nodeid
    .clone();
    assert_eq!(a, later);
    // Rename a declared field, then declare its old alias again: the new node
    // takes the id the renamed one still holds.
    let twice = mutate(
        &place0,
        vec![
            add_node("toll", "number", "1"),
            m(json!({"RenameNode": {"node_id": "toll", "alias": "fee"}})),
            add_node("toll", "string", "1"),
        ],
    );
    note(
        t,
        "AddNode toll, RenameNode toll→fee, AddNode toll again",
        match &twice {
            Ok(g) => {
                let (fee, toll) = (
                    g.find_node_by_alias("fee").map(|n| n.nodeid.clone()),
                    g.find_node_by_alias("toll").map(|n| n.nodeid.clone()),
                );
                format!(
                    "accepted: fee {:?}, toll {:?}, nodes with that id: {}",
                    fee,
                    toll,
                    g.nodes_slice()
                        .iter()
                        .filter(|n| Some(&n.nodeid) == toll.as_ref())
                        .count()
                )
            }
            Err(e) => format!("REFUSED {e}"),
        },
    );
    let g = twice.expect("alizarin accepts it");
    let id_of_toll = g.find_node_by_alias("toll").unwrap().nodeid.clone();
    assert_eq!(
        g.nodes_slice()
            .iter()
            .filter(|n| n.nodeid == id_of_toll)
            .count(),
        2,
        "two nodes, one id"
    );
    // A model made twice under one name is one graph id; under two names, two.
    let make = |name: &str| {
        apply_mutations_create_from_json(&json!({"mutations": [{"CreateGraph": {"name": name, "is_resource": true, "root_alias": "root", "root_ontology_class": null}}]}).to_string(), None).unwrap().graphid
    };
    note(
        t,
        "CreateGraph `Sign` twice / `Sign` and `Pub Sign`",
        format!(
            "{} / {}",
            make("Sign") == make("Sign"),
            make("Sign") == make("Pub Sign")
        ),
    );
    assert!(make("Sign") == make("Sign") && make("Sign") != make("Pub Sign"));
}

// ---------------------------------------------------------------------------
// 5. Nothing in the mutator touches tiles.
// ---------------------------------------------------------------------------

#[test]
fn s5_alizarin_migrates_no_tiles() {
    let t = "s5";
    let (base, _) = head().clone();
    let place0 = base_graph(P);
    let status = node(P, STATUS, 1);
    let markers_ng = group(P, MARKERS);

    // Rename: the node keeps its id, so stored values are still found; every
    // caller that named the field by alias is not.
    let renamed = mutate(
        &place0,
        vec![m(
            json!({"RenameNode": {"node_id": "status", "alias": "condition"}}),
        )],
    )
    .unwrap();
    assert_eq!(
        renamed.find_node_by_alias("condition").unwrap().nodeid,
        status
    );
    let dirs = [base.as_path()];
    let by_new = both(
        t,
        "after RenameNode status→condition: has a condition (renamed graph, base head untouched)",
        &dirs,
        &renamed,
        has("condition"),
    )
    .unwrap();
    let by_old = both(
        t,
        "after RenameNode: has a status (renamed graph)",
        &dirs,
        &renamed,
        has("status"),
    );
    assert_eq!(by_new, vec![place(1), place(2)]);
    assert!(by_old.is_err());

    // Retype: the node keeps its id and the stored values keep their old form.
    let retyped = mutate(
        &place0,
        vec![m(
            json!({"ChangeNodeType": {"node_id": "status", "datatype": "number"}}),
        )],
    );
    note(
        t,
        "ChangeNodeType status string→number (no widgets on the node)",
        retyped
            .as_ref()
            .map(|g| g.find_node_by_alias("status").unwrap().datatype.clone())
            .unwrap_or_else(|e| format!("REFUSED {e}")),
    );
    if let Ok(g) = &retyped {
        let duck = DuckReader::open_layers(&dirs).unwrap();
        let tree = duck.hydrate(&place(1), g, &["en"]);
        note(
            t,
            "hydrate a string value under a graph that now says number",
            match &tree {
                Ok(v) => short(&v["status_group"], 160),
                Err(e) => format!(
                    "ERROR {}",
                    e.to_string().chars().take(200).collect::<String>()
                ),
            },
        );
        let r = both(
            t,
            "range on the retyped field over the base's string values",
            &dirs,
            g,
            between(g, "status", "0", "10"),
        );
        note(t, "…answer", format!("{r:?}"));
    }
    // With the mutator's default options a node gets a widget, and then the
    // retype is refused until the widget is deleted.
    let with_widget = apply_mutations(
        &place0,
        vec![
            add_node("toll", "number", "1"),
            m(json!({"ChangeNodeType": {"node_id": "toll", "datatype": "string"}})),
        ],
        MutatorOptions::default(),
    );
    note(
        t,
        "ChangeNodeType on a node made with the default options (it has a widget)",
        with_widget
            .map(|_| "accepted".to_string())
            .unwrap_or_else(|e| format!("REFUSED {e}")),
    );

    // Many → one on a group that holds two tiles: the graph changes, nothing else can.
    let narrowed = mutate(
        &place0,
        vec![m(
            json!({"ChangeCardinality": {"node_id": "markers_group", "cardinality": "1"}}),
        )],
    )
    .unwrap();
    note(
        t,
        "ChangeCardinality many→one: accepted with no resource in sight",
        narrowed
            .nodegroups_slice()
            .iter()
            .find(|n| n.nodegroupid == markers_ng)
            .unwrap()
            .cardinality
            .clone()
            .unwrap_or_default(),
    );

    // Delete: the node is gone from the graph; the tiles still hold its values.
    let deleted = mutate(
        &place0,
        vec![m(json!({"DeleteNode": {"node_id": "status_group"}}))],
    )
    .unwrap();
    assert!(deleted.find_node_by_alias("status").is_none());
    let duck = DuckReader::open_layers(&dirs).unwrap();
    let still = duck
        .resource_tiles(&place(1))
        .unwrap()
        .iter()
        .any(|x| x.data.contains_key(&status));
    let tree = duck.hydrate(&place(1), &deleted, &["en"]);
    note(
        t,
        "after DeleteNode: the stored tile still holds the value / hydrate with the new graph",
        format!(
            "{still} / {}",
            match &tree {
                Ok(v) => format!("ok, shows Burned: {}", v.to_string().contains("Burned")),
                Err(e) => format!(
                    "ERROR {}",
                    e.to_string().chars().take(160).collect::<String>()
                ),
            }
        ),
    );
    // …and an overlay emitted with the deleting graph that still carries a
    // tile of the deleted group.
    let orphan = std::panic::catch_unwind(|| {
        overlay(
            "s5-orphan",
            &[&deleted],
            vec![(
                P,
                vec![record(
                    P,
                    &place(3),
                    "Cael Tower",
                    vec![a_tile(
                        &tid(1, 1),
                        &place(3),
                        &group(P, STATUS),
                        json!({status.clone(): text("Ruined")}),
                    )],
                )],
            )],
            ComposeMode::Contribute,
        )
    });
    match orphan {
        Err(_) => note(
            t,
            "emit of a tile whose field the graph no longer has",
            "PANIC / refused",
        ),
        Ok((dir, _)) => {
            let dirs = [base.as_path(), dir.as_path()];
            let duck = DuckReader::open_layers(&dirs).unwrap();
            let kept = duck
                .resource_tiles(&place(3))
                .unwrap()
                .iter()
                .any(|x| x.data.contains_key(&status));
            let found = both(
                t,
                "…asked with the ORIGINAL graph: has a status",
                &dirs,
                &place0,
                has("status"),
            );
            note(t, "emit of a tile whose field the graph no longer has: tile kept / found by the original graph", format!("{kept} / {:?}", found.map(|ids| ids.iter().map(|i| name_of(i)).collect::<Vec<_>>())));
        }
    }
}

// ---------------------------------------------------------------------------
// 6. Moving a remembered record to another model, with today's `remember`.
// ---------------------------------------------------------------------------

#[test]
fn s6_moving_a_remembered_record_to_another_model() {
    let t = "s6";
    let (base, base_graphs) = head().clone();
    let mut s = session(vec![base], vec![base_graphs]).expect("session");
    let dir = fixture::scratch("realign-s6-memory");
    s.attach_memory(&dir, None).expect("attach");
    let remember = |s: &mut Session, args: Value| {
        call_mut(s, "remember", args.clone()).map_err(|e| format!("{args}: {e}"))
    };

    // Filed as the wrong kind of thing: a person. And another record points at it.
    let made = remember(&mut s, json!({"facts": [{"about": {"new": {"model": "npc", "name": "The Horse-Headed Man"}}, "set": {"standing": "Shunned", "home": "Hollowmere"}, "note": "seen above the door at Hollowmere"}]})).expect("new npc");
    let old_id = made["remembered"][0]["record"]["id"]
        .as_str()
        .or_else(|| made["remembered"][0]["id"].as_str())
        .unwrap_or_else(|| panic!("no id in {made}"))
        .to_string();
    let old_tiles: Vec<String> = made["remembered"][0]["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["tile"].as_str().unwrap().to_string())
        .collect();
    let tie = remember(&mut s, json!({"facts": [{"about": "Ysolde", "set": {"tie_with": old_id, "tie_kind": "Friend"}, "note": "Ysolde drinks under him"}]})).expect("link to it");
    let tie_tile = tie["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    note(
        t,
        "the misfiled record: id, its tiles",
        format!("{old_id} {old_tiles:?}"),
    );

    // It was a pub sign: it belongs with the places. Today that is three
    // separate things the caller must do and get right.
    // (1) a new record of the right model. Since stage 1 this is REFUSED
    // first: the name is a record of another model, and the refusal shows it.
    let quietly = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "place", "name": "The Horse-Headed Man"}}, "set": {"status": "A painted pub sign, not a man"}, "note": "it was the inn's sign"}]}),
    );
    note(
        t,
        "a second record of the name under another model, nothing said",
        quietly
            .as_ref()
            .map(|v| short(v, 120))
            .unwrap_or_else(|e| format!("REFUSED {}", e.chars().take(260).collect::<String>())),
    );
    assert!(
        quietly
            .as_ref()
            .is_err_and(|e| e.contains(&old_id) && e.contains("\"separate\": true")),
        "{quietly:?}"
    );
    // Said to be separate, it is made. Its id is another id: the model is part of it.
    let new = remember(&mut s, json!({"facts": [{"about": {"new": {"model": "place", "name": "The Horse-Headed Man", "separate": true}}, "set": {"status": "A painted pub sign, not a man"}, "note": "it was the inn's sign"}]})).expect("new place");
    let new_id = new["remembered"][0]["record"]["id"]
        .as_str()
        .or_else(|| new["remembered"][0]["id"].as_str())
        .unwrap()
        .to_string();
    note(
        t,
        "the same name in another model: same id?",
        old_id == new_id,
    );
    assert_ne!(old_id, new_id);
    // The old record's fields: `standing` and `home` have no counterpart on Place.
    let carried = remember(
        &mut s,
        json!({"facts": [{"about": new_id, "set": {"standing": "Shunned"}}], "dry_run": true}),
    );
    note(
        t,
        "a field of the old model set on the new record",
        carried
            .map(|v| short(&v, 120))
            .unwrap_or_else(|e| format!("REFUSED {}", e.chars().take(200).collect::<String>())),
    );
    // (2) the link that pointed at the old record. `tie_with` allows only NPCs.
    let relink = remember(
        &mut s,
        json!({"facts": [{"about": "Ysolde", "set": {"tie_with": new_id}, "replaces": tie_tile}]}),
    );
    note(
        t,
        "re-pointing a link at the moved record, where the field allows only the old model",
        relink
            .map(|v| short(&v, 120))
            .unwrap_or_else(|e| format!("REFUSED {}", e.chars().take(220).collect::<String>())),
    );
    // (3) forget the old record's tiles. Since stage 1, with the reason.
    let forgot = remember(
        &mut s,
        json!({"forget": old_tiles, "because": "the landlord says it is the inn's sign"}),
    );
    note(
        t,
        "forget every tile of the old record",
        forgot
            .as_ref()
            .map(|v| short(v, 160))
            .unwrap_or_else(|e| format!("REFUSED {e}")),
    );
    let old_get = call(&s, "get", json!({"id": old_id}));
    note(
        t,
        "get the old id afterwards",
        old_get
            .as_ref()
            .map(|v| short(v, 200))
            .unwrap_or_else(|e| format!("REFUSED {e}")),
    );
    assert!(
        old_get.is_err(),
        "the old record is still gone from `get` (answering for an old id is stage 2)"
    );
    // Since stage 1 the retracted version IS readable by its owner, with the reason.
    let history =
        call_mut(&mut s, "remember", json!({"list": true, "history": true})).expect("history");
    note(
        t,
        "the owner's history afterwards",
        short(&history["retracted"], 420),
    );
    let gone = history["retracted"].as_array().unwrap();
    assert_eq!(gone.len(), old_tiles.len());
    assert!(
        gone.iter().all(|g| g["about"]["id"] == old_id.as_str()
            && g["how"] == "forgotten"
            && g["because"] == "the landlord says it is the inn's sign"),
        "{history}"
    );
    let ysolde =
        call(&s, "get", json!({"id": npc(4), "fields": ["tie_with"]})).expect("get ysolde");
    note(
        t,
        "the link that pointed at it, afterwards",
        short(&ysolde["record"], 260),
    );
    // The link is left pointing at an id no record has, and nothing says so.
    assert_eq!(
        ysolde["record"]["ties"][0]["tie_with"],
        json!({"id": old_id})
    );
    let found = call(&s, "find", json!({"name": "The Horse-Headed Man"})).expect("find");
    note(t, "find by the name afterwards", short(&found, 300));
    // What the journal holds of the move: nothing says one record became the other.
    let journal = std::fs::read_to_string(dir.join("journal.jsonl")).unwrap();
    let lines: Vec<Value> = journal
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    note(
        t,
        "journal lines (op)",
        format!(
            "{:?}",
            lines
                .iter()
                .map(|l| l["op"].as_str().unwrap_or("?").to_string())
                .collect::<Vec<_>>()
        ),
    );
    note(
        t,
        "journal: any line naming both the old and the new id",
        lines.iter().any(|l| {
            let s = l.to_string();
            s.contains(&old_id) && s.contains(&new_id)
        }),
    );
    note(
        t,
        "a journal fact names its model by graph id and its fields by node id",
        format!(
            "graph_id {} ; data keys {:?}",
            lines[0]["graph_id"],
            lines[0]["data"]
                .as_object()
                .map(|o| o.keys().cloned().collect::<Vec<_>>())
        ),
    );
}

// ---------------------------------------------------------------------------
// 7. Can a head carry a file this reader does not know, under its signature?
// ---------------------------------------------------------------------------

#[test]
fn s7_an_unknown_parquet_file_in_a_signed_head() {
    let t = "s7";
    let (base, _) = head().clone();
    let place0 = base_graph(P);
    let place_toll = mutate(&place0, vec![add_node("toll", "number", "1")]).unwrap();
    let toll = place_toll
        .find_node_by_alias("toll")
        .unwrap()
        .nodeid
        .clone();
    let (ov, _) = overlay(
        "s7",
        &[&place_toll],
        vec![(
            P,
            vec![record(
                P,
                &place(1),
                "Hollowmere",
                vec![a_tile(
                    &tid(1, 1),
                    &place(1),
                    &toll,
                    json!({toll.clone(): 3}),
                )],
            )],
        )],
        ComposeMode::Contribute,
    );
    let keys = fixture::scratch("realign-s7-keys");
    let signed_base = fixture::scratch("realign-s7-base");
    for entry in std::fs::read_dir(&base).unwrap() {
        let p = entry.unwrap().path();
        if p.is_file() {
            std::fs::copy(&p, signed_base.join(p.file_name().unwrap())).unwrap();
        }
    }
    ros_madair_emit::sign_head(&signed_base, &keys.join("publisher.key")).unwrap();
    ros_madair_emit::sign_head(&ov, &keys.join("player.key")).unwrap();
    let open = || {
        DuckReader::open_layers_with_policy(
            &[signed_base.as_path(), ov.as_path()],
            &TrustPolicy::strict_any_signer(),
        )
    };
    assert!(open().is_ok(), "the signed stack opens");

    // The mutation that made the field, as rows of a Parquet file in the head.
    let log = ov.join("realign.parquet");
    let conn = duckdb::Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "COPY (SELECT 1 AS seq, 'mutate' AS kind, '{P}' AS graph_id, '{}' AS body) TO '{}' (FORMAT PARQUET)",
        serde_json::to_string(&add_node("toll", "number", "1")).unwrap().replace('\'', "''"),
        log.display()
    ))
    .unwrap();
    let unlisted = open();
    note(
        t,
        "a Parquet file added to a signed head and not listed",
        unlisted
            .as_ref()
            .map(|_| "opens".to_string())
            .unwrap_or_else(|e| {
                format!(
                    "REFUSED {}",
                    e.to_string().chars().take(170).collect::<String>()
                )
            }),
    );
    assert!(unlisted.is_err());
    // Listed, hashed into the snapshot id, and signed again.
    ros_madair_emit::seal_and_sign(&ov, &keys.join("player.key"), None).unwrap();
    let listed = manifest(&ov)["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["path"] == "realign.parquet");
    let duck = open().expect("the stack opens with the listed file");
    let found = duck_ids(&duck, &place_toll, has("toll")).unwrap();
    note(t, "the same file listed in the manifest and the head re-signed: listed / opens / the layer's data reads", format!("{listed} / true / {:?}", found.iter().map(|i| name_of(i)).collect::<Vec<_>>()));
    assert!(listed && found == vec![place(1)]);
    // Altered afterwards: refused, like any data file.
    conn.execute_batch(&format!("COPY (SELECT 2 AS seq, 'mutate' AS kind, '{P}' AS graph_id, 'other' AS body) TO '{}' (FORMAT PARQUET)", log.display())).unwrap();
    let altered = open();
    note(
        t,
        "that file altered after signing",
        altered
            .as_ref()
            .map(|_| "opens".to_string())
            .unwrap_or_else(|e| {
                format!(
                    "REFUSED {}",
                    e.to_string().chars().take(170).collect::<String>()
                )
            }),
    );
    assert!(altered.is_err());
}

// ---------------------------------------------------------------------------
// 8. What the mutator says about a field the caller's tier cannot see.
// ---------------------------------------------------------------------------

#[test]
fn s8_the_mutator_names_what_it_refuses() {
    let t = "s8";
    // Suppose a tier excludes Place's `photo` group. The server holds the
    // WHOLE graph (it was given the graph files), so a mutation applied to it
    // answers about fields the caller cannot read.
    let place0 = base_graph(P);
    let clash = mutate(&place0, vec![add_node("photo", "string", "1")]);
    let fresh = mutate(&place0, vec![add_node("portrait", "string", "1")]);
    note(
        t,
        "AddNode with the alias of an existing field / of none",
        format!(
            "{} / {}",
            clash
                .as_ref()
                .map(|_| "accepted".to_string())
                .unwrap_or_else(|e| format!("REFUSED {e}")),
            fresh.map(|_| "accepted").unwrap_or("refused")
        ),
    );
    assert!(
        clash.unwrap_err().contains("photo"),
        "the refusal is an answer to 'is there a field called photo'"
    );
    let widen = mutate(
        &place0,
        vec![m(
            json!({"ChangeCardinality": {"node_id": "photo_group", "cardinality": "n"}}),
        )],
    );
    let absent = mutate(
        &place0,
        vec![m(
            json!({"ChangeCardinality": {"node_id": "no_such_group", "cardinality": "n"}}),
        )],
    );
    note(
        t,
        "ChangeCardinality on an existing group / on none",
        format!(
            "{} / {}",
            widen
                .map(|_| "accepted".to_string())
                .unwrap_or_else(|e| format!("REFUSED {e}")),
            absent
                .map(|_| "accepted".to_string())
                .unwrap_or_else(|e| format!("REFUSED {e}"))
        ),
    );
}
