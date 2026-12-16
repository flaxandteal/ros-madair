// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Stacked per-layer heads against alizarin's composition of the same
//! layers.** A publisher can compose layers with alizarin BEFORE emitting (one
//! head per composed view) or emit one head per layer and stack them at read
//! (`DuckReader::open_layers`). These tests PIN what the second route gives and
//! say, case by case, whether it is what
//! `alizarin_core::graph::compose_resource_across_layers` gives for the same
//! two layers. `docs/design/layer-composition.md` is the prose.
//!
//! Each layer DECLARES how it composes (`manifest.compose`, emitter
//! `--compose`). Every case is pinned twice: with the overlay undeclared (an
//! EDIT layer, the rule below — what every stack did before the declaration
//! existed), and with the overlay CONTRIBUTING, where the stack must give
//! alizarin's result, in the tiles and in every derived store.
//!
//! The two rules:
//!
//! - **alizarin** (`merge_resources` then `unify_cardinality_one_tiles` in
//!   `PerNodegroup` mode): tiles with the SAME tile id collapse to the topmost;
//!   a cardinality-1 nodegroup (per parent tile) collapses to the topmost tile,
//!   whole, with no field inherited from below; a cardinality-n nodegroup keeps
//!   every tile whose id is distinct.
//! - **RM's layered views** (`shadow_set_union`): the topmost layer holding any
//!   tile for `(resource_id, nodegroup_id)` hides every lower tile for that
//!   pair. Tile ids and cardinality are not consulted.
//!
//! So they agree wherever the nodegroup is a top-level cardinality-1 one or the
//! tile id is shared, and differ where alizarin looks at something RM's key
//! does not hold: an upper layer ADDING a tile (a new tile id) to a
//! cardinality-n nodegroup (alizarin appends; RM replaces), and a nested
//! cardinality-1 nodegroup (alizarin: one tile per parent; RM: per resource).
//!
//! | resource | case | base | overlay |
//! |---|---|---|---|
//! | 1 | a, same tile id      | `state` {status α, note}      | `state` {status β} |
//! | 2 | a, other tile id     | `state` {status α, note}      | `state` {status β} |
//! | 3 | b, other tile id     | `multi` {mark α, label, ally F1} | `multi` {mark β, label, ally F2} |
//! | 4 | b, same tile id      | as 3                          | as 3 |
//! | 5 | c, same tile         | `lists` {tags [α], allies [F1]} | `lists` {tags [β], allies [F2]} |
//! | 6 | c, other tile id     | as 5                          | as 5 |
//! | 7 | d, pure extension    | `state` {status α, note}      | `extra` {extra γ} |
//! | 8 | d, overlay renames   | as 7                          | as 7, another descriptor name |
//! | 9 | a, nested            | 2 `multi`, a `child` under each | `child` under the first only |
//! | 10 | a, with children    | `state` + a `sub` under it    | `state` {status β}, other tile id |
//! | 11 | b, one of two restated | 2 `multi` (labels base, kept) | the first `multi`, same tile id, another label |
//!
//! `state`, `lists`, `extra` are cardinality-1; `multi` is cardinality-n;
//! `child` is cardinality-1 under `multi`; `sub` is cardinality-n under `state`.
//! Every `multi` tile also carries a date (`when`, an `edtf` year set by its
//! mark), and every base resource a point (`site`, for the offline slice).
//! Case e (the derived stores) is checked for EVERY resource: what the concept
//! index, the ordered store (date ranges), the edges, the text index and the
//! facets answer is recomputed from the tiles the layered reader returns, and
//! must match.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use alizarin_core::graph::{compose_resource_across_layers, StaticGraph, StaticResource};
use ros_madair_duck::{export_offline_layers, DuckReader, LayerSpec};
use ros_madair_emit::{ClusterConfig, TextIndexConfig};
use ros_madair_format::{ComposeMode, LayerCompose};
use ros_madair_handlers::default_registry;
use ros_madair_query::{ConceptOp, Expr, FacetKey, FacetSpec, Measure, Query, TextMode};
use serde_json::{json, Value};

use crate::skos_fixture;

const GRAPH: &str = "a1000000-0000-4000-8000-000000000001";
const ROOT: &str = "a1000000-0000-4000-8000-000000000002";
const NG_STATE: &str = "a2000000-0000-4000-8000-0000000000a0";
const N_STATUS: &str = "a2000000-0000-4000-8000-0000000000a1";
const N_NOTE: &str = "a2000000-0000-4000-8000-0000000000a2";
const NG_MULTI: &str = "a2000000-0000-4000-8000-0000000000b0";
const N_MARK: &str = "a2000000-0000-4000-8000-0000000000b1";
const N_LABEL: &str = "a2000000-0000-4000-8000-0000000000b2";
const N_ALLY: &str = "a2000000-0000-4000-8000-0000000000b3";
/// A dated field (`edtf`) in `multi`: the ordered store's interval rows.
const N_WHEN: &str = "a2000000-0000-4000-8000-0000000000b4";
/// The year a `multi` tile is dated, by its mark.
fn year_of(mark: &str) -> &'static str {
    match mark {
        ALPHA => "1200",
        BETA => "1300",
        _ => "1400",
    }
}
const YEARS: [&str; 3] = ["1200", "1300", "1400"];
const NG_LISTS: &str = "a2000000-0000-4000-8000-0000000000c0";
const N_TAGS: &str = "a2000000-0000-4000-8000-0000000000c1";
const N_ALLIES: &str = "a2000000-0000-4000-8000-0000000000c2";
const NG_EXTRA: &str = "a2000000-0000-4000-8000-0000000000d0";
const N_EXTRA: &str = "a2000000-0000-4000-8000-0000000000d1";
// Nested: cardinality-1 under the cardinality-n `multi`.
const NG_CHILD: &str = "a2000000-0000-4000-8000-0000000000e0";
const N_DETAIL: &str = "a2000000-0000-4000-8000-0000000000e1";
// Nested: cardinality-n under the cardinality-1 `state`.
const NG_SUB: &str = "a2000000-0000-4000-8000-0000000000f0";
const N_SUB: &str = "a2000000-0000-4000-8000-0000000000f1";

// A point geometry, in the base only: what an offline slice seeds on.
const NG_SITE: &str = "a2000000-0000-4000-8000-0000000000a9";
const N_SITE: &str = "a2000000-0000-4000-8000-0000000000aa";
const BBOX: [f64; 4] = [-1.0, -1.0, 1.0, 1.0];

const COLLECTION: &str = "a3000000-0000-4000-8000-000000000001";
const ALPHA: &str = "a3000000-0000-4000-8000-0000000000a1";
const BETA: &str = "a3000000-0000-4000-8000-0000000000a2";
const GAMMA: &str = "a3000000-0000-4000-8000-0000000000a3";
const CONCEPTS: [&str; 3] = [ALPHA, BETA, GAMMA];

const WORDS: [&str; 4] = ["basenote", "baselabel", "toplabel", "keptlabel"];

/// (alias, node id, kind) of every value field.
const CONCEPT_FIELDS: [(&str, &str); 6] = [
    ("status", N_STATUS),
    ("mark", N_MARK),
    ("tags", N_TAGS),
    ("extra", N_EXTRA),
    ("detail", N_DETAIL),
    ("sub", N_SUB),
];
const LINK_FIELDS: [(&str, &str); 2] = [("ally", N_ALLY), ("allies", N_ALLIES)];
const TEXT_NODES: [&str; 2] = [N_NOTE, N_LABEL];

fn place(n: usize) -> String {
    format!("a5000000-0000-4000-8000-{n:012x}")
}
fn f1() -> String {
    place(101)
}
fn f2() -> String {
    place(102)
}
/// A tile id: `layer` 0 = base, 1 = overlay; `slot` distinguishes tiles of one
/// resource within a layer.
fn tile_id(layer: usize, n: usize, slot: usize) -> String {
    format!("a6{layer}{slot}0000-0000-4000-8000-{n:012x}")
}

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-layercomp-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn graph_doc() -> Value {
    let node = |id: &str, ng: &str, alias: &str, dt: &str, config: Value| {
        json!({"nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias, "datatype": dt,
               "graph_id": GRAPH, "istopnode": false, "is_collector": id == ng,
               "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0,
               "config": config})
    };
    let coll = || json!({"rdmCollection": COLLECTION});
    let root = json!({"nodeid": ROOT, "name": "Place", "alias": "place", "datatype": "semantic",
                      "graph_id": GRAPH, "istopnode": true});
    let ng = |id: &str, card: &str| json!({"nodegroupid": id, "cardinality": card, "parentnodegroup_id": null});
    let nested = |id: &str, card: &str, parent: &str| json!({"nodegroupid": id, "cardinality": card, "parentnodegroup_id": parent});
    let mut edges = Vec::new();
    for (from, to) in [
        (ROOT, NG_STATE),
        (NG_STATE, N_STATUS),
        (NG_STATE, N_NOTE),
        (ROOT, NG_MULTI),
        (NG_MULTI, N_MARK),
        (NG_MULTI, N_LABEL),
        (NG_MULTI, N_ALLY),
        (NG_MULTI, N_WHEN),
        (ROOT, NG_LISTS),
        (NG_LISTS, N_TAGS),
        (NG_LISTS, N_ALLIES),
        (ROOT, NG_EXTRA),
        (NG_EXTRA, N_EXTRA),
        (NG_MULTI, NG_CHILD),
        (NG_CHILD, N_DETAIL),
        (NG_STATE, NG_SUB),
        (NG_SUB, N_SUB),
        (ROOT, NG_SITE),
        (NG_SITE, N_SITE),
    ] {
        edges.push(
            json!({"edgeid": format!("e{}", edges.len()), "domainnode_id": from,
                          "rangenode_id": to, "graph_id": GRAPH}),
        );
    }
    json!({"graph": [{
        "graphid": GRAPH, "name": "Place", "root": root.clone(),
        "nodes": [root,
            node(NG_STATE, NG_STATE, "state", "semantic", json!({})),
            node(N_STATUS, NG_STATE, "status", "concept", coll()),
            node(N_NOTE, NG_STATE, "note", "string", json!({})),
            node(NG_MULTI, NG_MULTI, "multi", "semantic", json!({})),
            node(N_MARK, NG_MULTI, "mark", "concept", coll()),
            node(N_LABEL, NG_MULTI, "label", "string", json!({})),
            node(N_ALLY, NG_MULTI, "ally", "resource-instance", json!({})),
            node(N_WHEN, NG_MULTI, "when", "edtf", json!({})),
            node(NG_LISTS, NG_LISTS, "lists", "semantic", json!({})),
            node(N_TAGS, NG_LISTS, "tags", "concept-list", coll()),
            node(N_ALLIES, NG_LISTS, "allies", "resource-instance-list", json!({})),
            node(NG_EXTRA, NG_EXTRA, "extras", "semantic", json!({})),
            node(N_EXTRA, NG_EXTRA, "extra", "concept", coll()),
            node(NG_CHILD, NG_CHILD, "child", "semantic", json!({})),
            node(N_DETAIL, NG_CHILD, "detail", "concept", coll()),
            node(NG_SUB, NG_SUB, "subs", "semantic", json!({})),
            node(N_SUB, NG_SUB, "sub", "concept", coll()),
            node(NG_SITE, NG_SITE, "sites", "semantic", json!({})),
            node(N_SITE, NG_SITE, "site", "geojson-feature-collection", json!({}))],
        "nodegroups": [ng(NG_STATE, "1"), ng(NG_MULTI, "n"), ng(NG_LISTS, "1"), ng(NG_EXTRA, "1"),
                       ng(NG_SITE, "1"),
                       nested(NG_CHILD, "1", NG_MULTI), nested(NG_SUB, "n", NG_STATE)],
        "edges": edges,
    }]})
}

fn graph() -> StaticGraph {
    let mut g: StaticGraph = serde_json::from_value(graph_doc()["graph"][0].clone()).unwrap();
    g.build_indices();
    g
}

fn text(s: &str) -> Value {
    json!({"en": {"value": s, "direction": "ltr"}})
}
fn link(id: &str) -> Value {
    json!([{"resourceId": id}])
}

/// `(tile id, nodegroup, data)`; see [`under`] for a parented tile.
type TileSpec = (String, &'static str, Value);

/// `tile`, as a child of the tile `parent`.
fn under(parent: &str, mut tile: TileSpec) -> TileSpec {
    tile.2["__parent"] = json!(parent);
    tile
}

fn resource(n: usize, name: &str, tiles: Vec<TileSpec>) -> Value {
    let id = place(n);
    let tiles: Vec<Value> = tiles
        .into_iter()
        .map(|(tileid, ng, mut data)| {
            let parent = data
                .as_object_mut()
                .unwrap()
                .remove("__parent")
                .unwrap_or(Value::Null);
            json!({"tileid": tileid, "nodegroup_id": ng, "parenttile_id": parent,
                   "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null,
                   "data": data})
        })
        .collect();
    json!({
        "resourceinstance": {"resourceinstanceid": id, "graph_id": GRAPH, "name": name,
            "legacyid": null,
            "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
        "tiles": tiles,
    })
}

fn state(layer: usize, n: usize, slot: usize, status: &str, note: Option<&str>) -> TileSpec {
    let mut data = json!({N_STATUS: status});
    if let Some(note) = note {
        data[N_NOTE] = text(note);
    }
    (tile_id(layer, n, slot), NG_STATE, data)
}
fn multi(layer: usize, n: usize, slot: usize, mark: &str, label: &str, ally: &str) -> TileSpec {
    (
        tile_id(layer, n, slot),
        NG_MULTI,
        json!({N_MARK: mark, N_LABEL: text(label), N_ALLY: link(ally), N_WHEN: year_of(mark)}),
    )
}
fn lists(layer: usize, n: usize, slot: usize, tag: &str, ally: &str) -> TileSpec {
    (
        tile_id(layer, n, slot),
        NG_LISTS,
        json!({N_TAGS: [tag], N_ALLIES: link(ally)}),
    )
}

/// The base layer's resources, by number.
fn base() -> BTreeMap<usize, Value> {
    let name = |n: usize| format!("Place {n}");
    let mut out = BTreeMap::new();
    for n in [1, 2, 7, 8] {
        out.insert(
            n,
            resource(n, &name(n), vec![state(0, n, 0, ALPHA, Some("basenote"))]),
        );
    }
    for n in [3, 4] {
        out.insert(
            n,
            resource(n, &name(n), vec![multi(0, n, 0, ALPHA, "baselabel", &f1())]),
        );
    }
    for n in [5, 6] {
        out.insert(n, resource(n, &name(n), vec![lists(0, n, 0, ALPHA, &f1())]));
    }
    // 9: two `multi` tiles, each with its own (cardinality-1) `child` tile.
    out.insert(
        9,
        resource(
            9,
            &name(9),
            vec![
                multi(0, 9, 0, ALPHA, "baselabel", &f1()),
                multi(0, 9, 1, ALPHA, "baselabel", &f1()),
                under(
                    &tile_id(0, 9, 0),
                    (tile_id(0, 9, 2), NG_CHILD, json!({N_DETAIL: ALPHA})),
                ),
                under(
                    &tile_id(0, 9, 1),
                    (tile_id(0, 9, 3), NG_CHILD, json!({N_DETAIL: GAMMA})),
                ),
            ],
        ),
    );
    // 10: a `state` tile with a (cardinality-n) `sub` tile under it.
    out.insert(
        10,
        resource(
            10,
            &name(10),
            vec![
                state(0, 10, 0, ALPHA, Some("basenote")),
                under(
                    &tile_id(0, 10, 0),
                    (tile_id(0, 10, 1), NG_SUB, json!({N_SUB: GAMMA})),
                ),
            ],
        ),
    );
    // 11: two `multi` tiles; the overlay restates the first under its tile id.
    out.insert(
        11,
        resource(
            11,
            &name(11),
            vec![
                multi(0, 11, 0, ALPHA, "baselabel", &f1()),
                multi(0, 11, 1, GAMMA, "keptlabel", &f1()),
            ],
        ),
    );
    // Every case resource has a point (the base's alone), inside `BBOX`.
    for n in CASES {
        let fc = json!({"type": "FeatureCollection", "features": [{"type": "Feature",
            "properties": {}, "geometry": {"type": "Point",
            "coordinates": [n as f64 * 0.001, 0.0]}}]});
        let site = json!({"tileid": tile_id(0, n, 9), "nodegroup_id": NG_SITE,
            "parenttile_id": null, "resourceinstance_id": place(n), "sortorder": 0,
            "provisionaledits": null, "data": {N_SITE: fc}});
        out.get_mut(&n).unwrap()["tiles"]
            .as_array_mut()
            .unwrap()
            .push(site);
    }
    for n in [101, 102] {
        out.insert(n, resource(n, &name(n), vec![]));
    }
    out
}

/// Every numbered case resource.
const CASES: [usize; 11] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

/// The overlay's resources. A "same tile id" case reuses the base's id
/// (`layer` 0); an "other tile id" case mints the overlay's own (`layer` 1).
fn overlay() -> BTreeMap<usize, Value> {
    let name = |n: usize| format!("Place {n}");
    let mut out = BTreeMap::new();
    out.insert(1, resource(1, &name(1), vec![state(0, 1, 0, BETA, None)]));
    out.insert(2, resource(2, &name(2), vec![state(1, 2, 0, BETA, None)]));
    out.insert(
        3,
        resource(3, &name(3), vec![multi(1, 3, 0, BETA, "toplabel", &f2())]),
    );
    out.insert(
        4,
        resource(4, &name(4), vec![multi(0, 4, 0, BETA, "toplabel", &f2())]),
    );
    out.insert(5, resource(5, &name(5), vec![lists(0, 5, 0, BETA, &f2())]));
    out.insert(6, resource(6, &name(6), vec![lists(1, 6, 0, BETA, &f2())]));
    let extra = |n: usize| (tile_id(1, n, 1), NG_EXTRA, json!({N_EXTRA: GAMMA}));
    out.insert(7, resource(7, &name(7), vec![extra(7)]));
    out.insert(8, resource(8, "Zzz renamed in the overlay", vec![extra(8)]));
    // 9: restates the `child` under the FIRST `multi` tile only, under its own id.
    out.insert(
        9,
        resource(
            9,
            &name(9),
            vec![under(
                &tile_id(0, 9, 0),
                (tile_id(1, 9, 2), NG_CHILD, json!({N_DETAIL: BETA})),
            )],
        ),
    );
    // 10: overrides `state` under its own tile id; says nothing of `sub`.
    out.insert(
        10,
        resource(10, &name(10), vec![state(1, 10, 0, BETA, None)]),
    );
    // 11: restates the first `multi` tile under the base's tile id.
    out.insert(
        11,
        resource(
            11,
            &name(11),
            vec![multi(0, 11, 0, BETA, "toplabel", &f2())],
        ),
    );
    out
}

fn emit(tag: &str, resources: &BTreeMap<usize, Value>) -> PathBuf {
    emit_as(tag, resources, ComposeMode::Edit)
}

/// Emit `resources` as a head that declares `mode` (`Edit` declares nothing).
fn emit_as(tag: &str, resources: &BTreeMap<usize, Value>, mode: ComposeMode) -> PathBuf {
    let input = scratch(&format!("{tag}-in"));
    std::fs::create_dir_all(input.join("graphs")).unwrap();
    std::fs::write(
        input.join("graphs").join("place.json"),
        serde_json::to_vec(&graph_doc()).unwrap(),
    )
    .unwrap();
    let cdir = input.join("reference_data").join("collections");
    std::fs::create_dir_all(&cdir).unwrap();
    let concepts: Vec<Value> = [(ALPHA, "Alpha"), (BETA, "Beta"), (GAMMA, "Gamma")]
        .iter()
        .map(|(id, label)| json!({"id": id, "prefLabel": {"en": label}, "broader": []}))
        .collect();
    std::fs::write(
        cdir.join(format!("{COLLECTION}.json")),
        serde_json::to_vec(&skos_fixture::skos_collection(
            &json!({"id": COLLECTION, "name": "Greek", "concepts": concepts}),
        ))
        .unwrap(),
    )
    .unwrap();
    let rdir = input.join("resources").join("place");
    std::fs::create_dir_all(&rdir).unwrap();
    let list: Vec<&Value> = resources.values().collect();
    std::fs::write(
        rdir.join("places.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": list}})).unwrap(),
    )
    .unwrap();
    let out = scratch(&format!("{tag}-out"));
    let mut by_graph = HashMap::new();
    by_graph.insert(
        GRAPH.to_string(),
        ClusterConfig {
            text: Some(TextIndexConfig {
                all_string_nodes: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    ros_madair_emit::emit_parquet_composing(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &by_graph,
        None,
        None,
        None,
        mode,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
    out
}

/// A tile as `(nodegroup, tile id, {node: value}, parent tile id)`, restricted
/// to the model's own nodes (the emitter's `__cache` carry is not compared).
type Tiles = BTreeSet<(String, String, String, Option<String>)>;

fn tile_set<'a>(tiles: impl Iterator<Item = &'a alizarin_core::graph::StaticTile>) -> Tiles {
    tiles
        .map(|t| {
            let data: BTreeMap<&String, &Value> = t
                .data
                .iter()
                .filter(|(k, _)| !k.starts_with("__"))
                .collect();
            (
                t.nodegroup_id.clone(),
                t.tileid.clone().unwrap_or_default(),
                serde_json::to_string(&data).unwrap(),
                t.parenttile_id.clone(),
            )
        })
        .collect()
}

/// What `tiles` hold, field by field: `(concept field, concept)`,
/// `(link field, target)`, and the text words.
#[derive(Debug, Default, PartialEq, Eq)]
struct Held {
    concepts: BTreeSet<(String, String)>,
    links: BTreeSet<(String, String)>,
    words: BTreeSet<String>,
}

/// The years the `multi` tiles of `tiles` are dated (`when`).
fn years(tiles: &Tiles) -> BTreeSet<String> {
    tiles
        .iter()
        .filter_map(|(_, _, data, _)| {
            let data: BTreeMap<String, Value> = serde_json::from_str(data).unwrap();
            data.get(N_WHEN).and_then(Value::as_str).map(str::to_string)
        })
        .collect()
}

fn held(tiles: &Tiles) -> Held {
    let mut out = Held::default();
    for (_, _, data, _) in tiles {
        let data: BTreeMap<String, Value> = serde_json::from_str(data).unwrap();
        for (alias, node) in CONCEPT_FIELDS {
            match data.get(node) {
                Some(Value::String(c)) => {
                    out.concepts.insert((alias.to_string(), c.clone()));
                }
                Some(Value::Array(cs)) => {
                    for c in cs {
                        out.concepts
                            .insert((alias.to_string(), c.as_str().unwrap().to_string()));
                    }
                }
                _ => {}
            }
        }
        for (alias, node) in LINK_FIELDS {
            for t in data
                .get(node)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                out.links.insert((
                    alias.to_string(),
                    t["resourceId"].as_str().unwrap().to_string(),
                ));
            }
        }
        for node in TEXT_NODES {
            if let Some(v) = data.get(node) {
                out.words
                    .insert(v["en"]["value"].as_str().unwrap().to_string());
            }
        }
    }
    out
}

struct Stack {
    duck: DuckReader,
    graph: StaticGraph,
    base: BTreeMap<usize, Value>,
    overlay: BTreeMap<usize, Value>,
    dirs: (PathBuf, PathBuf),
}

fn stack(tag: &str) -> Stack {
    stack_as(tag, ComposeMode::Edit)
}

/// The base under the overlay, the overlay declaring `mode`.
fn stack_as(tag: &str, mode: ComposeMode) -> Stack {
    let (base, overlay) = (base(), overlay());
    let (b, o) = (
        emit(&format!("{tag}-base"), &base),
        emit_as(&format!("{tag}-top"), &overlay, mode),
    );
    let duck = DuckReader::open_layers(&[b.as_path(), o.as_path()]).expect("open_layers");
    Stack {
        duck,
        graph: graph(),
        base,
        overlay,
        dirs: (b, o),
    }
}

impl Stack {
    /// Which of [`WORDS`] the tree `hydrate_layers` renders for resource `n` holds.
    fn hydrated_words(&self, n: usize) -> BTreeSet<String> {
        let layered = alizarin_core::LayeredGraph::new(std::sync::Arc::new(graph()), vec![]);
        let dump = ros_madair_duck::hydrate_layers(
            &[self.dirs.0.as_path(), self.dirs.1.as_path()],
            &place(n),
            &layered,
            &["en"],
            None,
            &alizarin_core::default_functions_registry(),
        )
        .expect("hydrate_layers")
        .to_string();
        WORDS
            .iter()
            .filter(|w| dump.contains(*w))
            .map(|w| w.to_string())
            .collect()
    }

    /// The tiles the layered reader returns for resource `n`.
    fn rm_tiles(&self, n: usize) -> Tiles {
        tile_set(
            self.duck
                .resource_tiles(&place(n))
                .expect("resource_tiles")
                .iter(),
        )
    }

    /// alizarin's composition of the same two layers of resource `n`.
    fn alizarin_tiles(&self, n: usize) -> Tiles {
        let layer = |m: &BTreeMap<usize, Value>| -> Option<StaticResource> {
            m.get(&n)
                .map(|v| serde_json::from_value(v.clone()).expect("resource"))
        };
        // Topmost first.
        let layers: Vec<StaticResource> = [layer(&self.overlay), layer(&self.base)]
            .into_iter()
            .flatten()
            .collect();
        let (composed, _warnings) =
            compose_resource_across_layers(layers, &self.graph, false).expect("compose");
        tile_set(composed.tiles.iter().flatten())
    }

    fn matches(&self, n: usize, leaf: Expr) -> bool {
        let q = Query {
            model: GRAPH.into(),
            r#where: Some(Expr::All(vec![
                Expr::Resource {
                    ids: vec![place(n)],
                },
                leaf,
            ])),
            measures: vec![Measure::SelectIds],
            limit: None,
        };
        let ids = self
            .duck
            .resolve_ids(&q, &self.graph, &default_registry())
            .expect("resolve");
        assert!(
            ids.len() <= 1 && ids.iter().all(|i| *i == place(n)),
            "{ids:?}"
        );
        !ids.is_empty()
    }

    /// What the DERIVED stores answer for resource `n`, by filters: the concept
    /// index (`Concept`), the edges (`HasLink` and the reverse `cited_by`), the
    /// text index (`Text`).
    fn filtered(&self, n: usize) -> Held {
        let mut out = Held::default();
        for (alias, _) in CONCEPT_FIELDS {
            for c in CONCEPTS {
                let leaf = Expr::Concept {
                    path: alias.into(),
                    op: ConceptOp::Is,
                    value: c.into(),
                };
                if self.matches(n, leaf) {
                    out.concepts.insert((alias.to_string(), c.to_string()));
                }
            }
        }
        for (alias, node) in LINK_FIELDS {
            for target in [f1(), f2()] {
                let leaf = Expr::HasLink {
                    path: alias.into(),
                    target: Some(target.clone()),
                };
                let forward = self.matches(n, leaf);
                let reverse = self
                    .duck
                    .cited_by(node, &target)
                    .expect("cited_by")
                    .contains(&place(n));
                assert_eq!(
                    forward, reverse,
                    "edges and reverse edges disagree: {alias} {target}"
                );
                if forward {
                    out.links.insert((alias.to_string(), target));
                }
            }
        }
        for w in WORDS {
            let leaf = Expr::Text {
                query: w.into(),
                fields: vec![],
                mode: TextMode::Terms,
            };
            if self.matches(n, leaf) {
                out.words.insert(w.to_string());
            }
        }
        out
    }

    /// The years of [`YEARS`] the ORDERED store (date intervals) answers for
    /// resource `n`: a range over each year's own days.
    fn dated(&self, n: usize) -> BTreeSet<String> {
        let bounds = |y: &str| ros_madair_handlers::date_bounds("edtf", y).unwrap();
        YEARS
            .iter()
            .filter(|y| {
                let b = bounds(y);
                let leaf = Expr::Range {
                    path: "when".into(),
                    lo: b.lower.unwrap(),
                    hi: b.upper.unwrap(),
                };
                self.matches(n, leaf)
            })
            .map(|y| y.to_string())
            .collect()
    }

    /// The same, by FACETS over the one resource (concept and link buckets).
    fn faceted(&self, n: usize) -> Held {
        let q = Query {
            model: GRAPH.into(),
            r#where: Some(Expr::Resource {
                ids: vec![place(n)],
            }),
            measures: vec![Measure::SelectIds],
            limit: None,
        };
        let mut specs: Vec<FacetSpec> = CONCEPT_FIELDS
            .iter()
            .map(|(alias, _)| FacetSpec::Concept {
                field: (*alias).into(),
                limit: None,
                rollup: false,
                under: None,
            })
            .collect();
        specs.extend(LINK_FIELDS.iter().map(|(alias, _)| FacetSpec::Link {
            field: (*alias).into(),
            limit: None,
        }));
        let r = self
            .duck
            .facet_counts(&q, &self.graph, &default_registry(), &specs)
            .expect("facets");
        let aliases = CONCEPT_FIELDS.iter().chain(LINK_FIELDS.iter()).map(|f| f.0);
        let mut out = Held::default();
        for (alias, facet) in aliases.zip(&r.facets) {
            for b in &facet.buckets {
                match &b.key {
                    FacetKey::Concept(c) => out.concepts.insert((alias.to_string(), c.clone())),
                    FacetKey::Resource(t) => out.links.insert((alias.to_string(), t.clone())),
                    other => panic!("unexpected bucket {other:?}"),
                };
            }
        }
        out
    }
}

fn pairs(v: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    v.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}
fn words(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// **Case a.** An upper layer sets a single-valued field in a nodegroup the
/// lower layer also holds. Same result by both rules, with the same tile id or
/// another: the overlay's tile stands alone. The lower tile's OTHER field
/// (`note`) is not inherited — a nodegroup is replaced whole, by RM and by
/// alizarin alike. (A consumer that sees blanks inherited has each field in
/// its own nodegroup.)
#[test]
fn a_single_valued_override_replaces_the_whole_nodegroup_as_alizarin_does() {
    let s = stack("a");
    for n in [1, 2] {
        let rm = s.rm_tiles(n);
        assert_eq!(rm, s.alizarin_tiles(n), "resource {n}: RM == alizarin");
        let got = held(&rm);
        assert_eq!(got.concepts, pairs(&[("status", BETA)]), "resource {n}");
        assert!(
            got.words.is_empty(),
            "resource {n}: the base's note is not inherited"
        );
    }
}

/// **Case b: the difference.** An upper layer adds a tile, under a NEW tile id,
/// to a cardinality-n nodegroup. alizarin keeps both tiles (the list grows); the
/// layered reader keeps only the overlay's. With the SAME tile id both keep
/// only the overlay's tile.
#[test]
fn b_a_second_tile_in_a_cardinality_n_nodegroup_replaces_where_alizarin_appends() {
    let s = stack("b");
    // Other tile id: alizarin appends, RM replaces.
    let (rm, az) = (s.rm_tiles(3), s.alizarin_tiles(3));
    let multis = |t: &Tiles| t.iter().filter(|x| x.0 == NG_MULTI).count();
    assert_eq!(multis(&az), 2, "alizarin: both tiles survive");
    assert_eq!(
        held(&az),
        Held {
            concepts: pairs(&[("mark", ALPHA), ("mark", BETA)]),
            links: pairs(&[("ally", &f1()), ("ally", &f2())]),
            words: words(&["baselabel", "toplabel"]),
        }
    );
    assert_eq!(multis(&rm), 1, "RM: the overlay's tile only");
    assert_eq!(
        held(&rm),
        Held {
            concepts: pairs(&[("mark", BETA)]),
            links: pairs(&[("ally", &f2())]),
            words: words(&["toplabel"]),
        }
    );
    assert!(
        rm.is_subset(&az) && rm != az,
        "RM holds the overlay's part of alizarin's result"
    );

    // Same tile id: the topmost tile by both rules.
    assert_eq!(s.rm_tiles(4), s.alizarin_tiles(4));
    assert_eq!(held(&s.rm_tiles(4)).concepts, pairs(&[("mark", BETA)]));
}

/// `hydrate_layers` (the free function over the layer directories) composes by
/// the layers' declarations, as the layered views do: under an EDIT overlay the
/// tree it renders for resource 3 holds the overlay's tile only, as every query
/// sees. (It used to compose every stack as alizarin does, and so rendered both
/// tiles while the queries saw one.)
#[test]
fn b_hydrate_layers_renders_what_the_layered_views_hold() {
    let s = stack("bh");
    for n in CASES {
        assert_eq!(
            s.hydrated_words(n),
            held(&s.rm_tiles(n)).words,
            "resource {n}"
        );
    }
    assert_eq!(s.hydrated_words(3), words(&["toplabel"]));
}

/// **Case c.** An upper layer changes a multi-valued FIELD (a concept list, a
/// resource-instance list) inside one tile. Neither rule merges values within
/// a tile: the overlay's list is the list, with the same tile id or (the
/// nodegroup being cardinality-1) another. To add to a list by layering, the
/// field must sit in a cardinality-n nodegroup with a tile per layer — which is
/// case b.
#[test]
fn c_a_list_inside_one_tile_is_replaced_never_merged_as_in_alizarin() {
    let s = stack("c");
    for n in [5, 6] {
        let rm = s.rm_tiles(n);
        assert_eq!(rm, s.alizarin_tiles(n), "resource {n}: RM == alizarin");
        assert_eq!(
            held(&rm),
            Held {
                concepts: pairs(&[("tags", BETA)]),
                links: pairs(&[("allies", &f2())]),
                words: BTreeSet::new(),
            },
            "resource {n}"
        );
    }
}

/// **Case d.** An upper layer holds only a nodegroup the lower layer lacks:
/// the resource is the union of both layers' nodegroups, by both rules.
#[test]
fn d_a_nodegroup_only_the_overlay_holds_extends_the_resource_as_in_alizarin() {
    let s = stack("d");
    let rm = s.rm_tiles(7);
    assert_eq!(rm, s.alizarin_tiles(7));
    assert_eq!(
        held(&rm),
        Held {
            concepts: pairs(&[("status", ALPHA), ("extra", GAMMA)]),
            links: BTreeSet::new(),
            words: words(&["basenote"]),
        }
    );
}

/// Case d again, where the overlay gives the resource ANOTHER descriptor name.
/// A layer writes its tiles under the `cluster_key` IT computed (from its own
/// descriptor name and geometry), so the base's tiles and the overlay's sit
/// under different keys. `resource_tiles` — the per-resource read `hydrate`
/// uses — looks under every layer's key for the resource, and returns what the
/// layered views hold: the union.
#[test]
fn d_resource_tiles_finds_lower_tiles_when_the_overlay_moves_the_cluster_key() {
    let s = stack("dk");
    let union = Held {
        concepts: pairs(&[("status", ALPHA), ("extra", GAMMA)]),
        links: BTreeSet::new(),
        words: words(&["basenote"]),
    };
    assert_eq!(held(&s.alizarin_tiles(8)), union);
    assert_eq!(s.filtered(8), union, "the layered views hold the union");
    assert_eq!(
        s.rm_tiles(8),
        s.alizarin_tiles(8),
        "resource_tiles == alizarin"
    );
    let tree = s
        .duck
        .hydrate(&place(8), &s.graph, &["en"])
        .expect("hydrate")
        .to_string();
    assert!(
        tree.contains("basenote"),
        "hydrate renders the base's note: {tree}"
    );
}

/// **Case a, nested.** alizarin scopes a cardinality-1 nodegroup per PARENT
/// tile: restating the `child` under one `multi` tile leaves the `child` under
/// the other. RM's key has no parent in it: the overlay's one `child` tile
/// hides every `child` tile of the resource below it.
#[test]
fn a_nested_single_valued_override_hides_the_siblings_under_other_parents() {
    let s = stack("an");
    let (rm, az) = (s.rm_tiles(9), s.alizarin_tiles(9));
    let details = |t: &Tiles| -> BTreeSet<(String, String)> {
        held(t)
            .concepts
            .into_iter()
            .filter(|c| c.0 == "detail")
            .collect()
    };
    assert_eq!(details(&az), pairs(&[("detail", BETA), ("detail", GAMMA)]));
    assert_eq!(details(&rm), pairs(&[("detail", BETA)]));
    assert!(rm.is_subset(&az) && rm.len() + 1 == az.len());
}

/// **Case a, with children.** When an overlay overrides a cardinality-1 tile
/// under ANOTHER tile id, alizarin re-parents the lower tile's children onto
/// the surviving tile. RM keeps the children (their nodegroup is untouched)
/// with the parent id they were written with, which is no longer a tile of the
/// resource. Canonical (shared) tile ids for cardinality-1 nodegroups avoid it.
#[test]
fn a_children_of_an_overridden_tile_keep_a_parent_id_that_is_gone() {
    let s = stack("ac");
    let (rm, az) = (s.rm_tiles(10), s.alizarin_tiles(10));
    let sub = |t: &Tiles| t.iter().find(|x| x.0 == NG_SUB).cloned().expect("sub tile");
    assert_eq!(held(&rm), held(&az), "the same values either way");
    assert_eq!(
        sub(&az).3,
        Some(tile_id(1, 10, 0)),
        "alizarin: re-parented to the overlay's tile"
    );
    assert_eq!(
        sub(&rm).3,
        Some(tile_id(0, 10, 0)),
        "RM: still the base's tile id"
    );
    assert!(
        !rm.iter().any(|t| t.1 == tile_id(0, 10, 0)),
        "which the stack no longer holds"
    );
}

/// **Case e.** The derived stores — concept index, edges and reverse edges,
/// text index — and the facets over them answer exactly what the layered tiles
/// hold, in every case above: a lower layer's concept, link or word is hidden
/// with its tile, never left behind.
#[test]
fn e_derived_stores_and_facets_agree_with_the_layered_tiles() {
    let s = stack("e");
    for n in CASES {
        let want = held(&s.rm_tiles(n));
        assert_eq!(s.filtered(n), want, "resource {n}: filters vs tiles");
        assert_eq!(
            s.dated(n),
            years(&s.rm_tiles(n)),
            "resource {n}: date ranges vs tiles"
        );
        let faceted = s.faceted(n);
        assert_eq!(
            faceted.concepts, want.concepts,
            "resource {n}: concept facets vs tiles"
        );
        assert_eq!(
            faceted.links, want.links,
            "resource {n}: link facets vs tiles"
        );
    }
    assert_eq!(s.dated(3), years(&s.rm_tiles(3)));
    assert_eq!(
        s.dated(3).into_iter().collect::<Vec<_>>(),
        ["1300"],
        "b: the overlay's date only"
    );
    let ids: Vec<String> = CASES.iter().map(|n| place(*n)).collect();
    let many = s
        .duck
        .resource_tiles_many(&ids)
        .expect("resource_tiles_many");
    for n in CASES {
        assert_eq!(
            tile_set(many[&place(n)].iter()),
            s.rm_tiles(n),
            "resource {n}: batched read"
        );
    }
}

/// **One writer per field group, made checkable.** The stack's report lists
/// each nodegroup that both layers hold for the same resource (resources 1, 2
/// and 10 for `state`; 3, 4 and 11 for `multi`; 5 and 6 for `lists`; 9 for
/// `child`), and `require_single_writer` turns any into a refusal. A nodegroup
/// only one layer holds per resource (`extra`, `sub`) is not listed, and a
/// single head has nothing to report.
#[test]
fn the_stack_reports_nodegroups_with_more_than_one_writer() {
    let s = stack("mw");
    let report = s.duck.multi_writer_nodegroups().expect("report");
    let got: Vec<(&str, u64, &[usize])> = report
        .iter()
        .map(|m| (m.nodegroup_id.as_str(), m.resources, m.layers.as_slice()))
        .collect();
    assert_eq!(
        got,
        vec![
            (NG_STATE, 3, &[0usize, 1][..]),
            (NG_MULTI, 3, &[0, 1]),
            (NG_LISTS, 2, &[0, 1]),
            (NG_CHILD, 1, &[0, 1]),
        ]
    );
    assert_eq!(s.duck.multi_writer_nodegroups().expect("again"), report);

    let err = DuckReader::open_layers(&[s.dirs.0.as_path(), s.dirs.1.as_path()])
        .expect("open")
        .require_single_writer()
        .err()
        .expect("refused")
        .to_string();
    assert!(
        err.contains(NG_STATE) && err.contains("3 resources") && err.contains("[0, 1]"),
        "{err}"
    );

    let alone = DuckReader::open_layers(&[s.dirs.0.as_path()]).expect("open");
    assert!(alone.multi_writer_nodegroups().expect("report").is_empty());
    assert!(alone.require_single_writer().is_ok());
}

// ---------------------------------------------------------------------------
// The overlay declared CONTRIBUTING: the stack must give alizarin's result.
// ---------------------------------------------------------------------------

/// The declaration is in the manifest, names the model's cardinality-1
/// nodegroups (top-level and nested apart), and moves the `snapshot_id`; an
/// edit head's manifest does not mention it at all.
#[test]
fn a_contributing_head_declares_its_mode_and_single_nodegroups() {
    let overlay = overlay();
    let edit = emit("decl-edit", &overlay);
    let contributing = emit_as("decl-contribute", &overlay, ComposeMode::Contribute);
    let manifest = |dir: &PathBuf| -> (ros_madair_format::Manifest, String) {
        let bytes = std::fs::read(dir.join("manifest.json")).unwrap();
        (
            serde_json::from_slice(&bytes).unwrap(),
            String::from_utf8(bytes).unwrap(),
        )
    };
    let (e, e_text) = manifest(&edit);
    let (c, _) = manifest(&contributing);
    assert!(
        e.compose.is_none() && !e_text.contains("compose"),
        "absent = edit, and unwritten"
    );
    assert_eq!(
        c.compose,
        Some(LayerCompose {
            mode: ComposeMode::Contribute,
            single_nodegroups: vec![
                NG_STATE.into(),
                NG_SITE.into(),
                NG_LISTS.into(),
                NG_EXTRA.into(),
            ],
            single_nested_nodegroups: vec![NG_CHILD.into()],
        })
    );
    assert_ne!(
        e.snapshot_id, c.snapshot_id,
        "the declaration is covered by the snapshot id"
    );
    // The data files do not depend on the mode.
    let hashes = |m: &ros_madair_format::Manifest| -> Vec<(String, String)> {
        m.artifacts
            .iter()
            .map(|a| (a.path.clone(), a.sha256.clone()))
            .collect()
    };
    assert_eq!(hashes(&e), hashes(&c));
    // Verification reads the declaration from the bytes it judged.
    assert!(ros_madair_duck::verify_snapshot(&contributing).is_ok());
}

/// **Every case, contributing.** The tiles a stack with a contributing overlay
/// returns are alizarin's composition of the two layers, tile for tile: ids,
/// values AND parent ids (case a″: the children of an overridden tile are
/// re-parented). Case b appends; case a′ replaces the child under its own
/// parent only; resource 11 keeps the tile the overlay did not restate.
#[test]
fn contributing_every_case_is_alizarins_composition() {
    let s = stack_as("ct", ComposeMode::Contribute);
    for n in CASES {
        assert_eq!(
            s.rm_tiles(n),
            s.alizarin_tiles(n),
            "resource {n}: RM == alizarin"
        );
    }
    // b: the list grows.
    assert_eq!(
        held(&s.rm_tiles(3)),
        Held {
            concepts: pairs(&[("mark", ALPHA), ("mark", BETA)]),
            links: pairs(&[("ally", &f1()), ("ally", &f2())]),
            words: words(&["baselabel", "toplabel"]),
        }
    );
    // a′: the child under the other parent stays.
    let details: BTreeSet<(String, String)> = held(&s.rm_tiles(9))
        .concepts
        .into_iter()
        .filter(|c| c.0 == "detail")
        .collect();
    assert_eq!(details, pairs(&[("detail", BETA), ("detail", GAMMA)]));
    // a″: re-parented onto the overlay's tile.
    let rm = s.rm_tiles(10);
    let sub = rm.iter().find(|x| x.0 == NG_SUB).expect("sub tile");
    assert_eq!(sub.3, Some(tile_id(1, 10, 0)));
    // 11: one tile restated (same id), the other kept.
    assert_eq!(
        held(&s.rm_tiles(11)),
        Held {
            concepts: pairs(&[("mark", BETA), ("mark", GAMMA)]),
            links: pairs(&[("ally", &f1()), ("ally", &f2())]),
            words: words(&["keptlabel", "toplabel"]),
        }
    );
    // The batched read gives the same tiles, re-parenting included.
    let ids: Vec<String> = CASES.iter().map(|n| place(*n)).collect();
    let many = s
        .duck
        .resource_tiles_many(&ids)
        .expect("resource_tiles_many");
    for n in CASES {
        assert_eq!(
            tile_set(many[&place(n)].iter()),
            s.rm_tiles(n),
            "resource {n}: batched read"
        );
    }
    // The composed `tiles` view holds exactly those tiles (no more, no fewer).
    let total: usize = CASES.iter().map(|n| s.rm_tiles(*n).len()).sum();
    assert_eq!(s.duck.count_tiles().expect("count"), total);
}

/// **Case e, contributing.** Concept index, edges, reverse edges, text index,
/// the facets and `hydrate_layers` all answer what the composed tiles hold —
/// including a word of a tile the overlay restated (hidden) beside a word of
/// its sibling tile in the same field (kept), which is what the text
/// postings' `tile_id` is for.
#[test]
fn contributing_derived_stores_facets_and_hydrate_layers_agree_with_the_tiles() {
    let s = stack_as("ce", ComposeMode::Contribute);
    for n in CASES {
        let want = held(&s.rm_tiles(n));
        assert_eq!(s.filtered(n), want, "resource {n}: filters vs tiles");
        let faceted = s.faceted(n);
        assert_eq!(
            faceted.concepts, want.concepts,
            "resource {n}: concept facets vs tiles"
        );
        assert_eq!(
            faceted.links, want.links,
            "resource {n}: link facets vs tiles"
        );
        assert_eq!(
            s.dated(n),
            years(&s.rm_tiles(n)),
            "resource {n}: date ranges vs tiles"
        );
        assert_eq!(
            s.hydrated_words(n),
            want.words,
            "resource {n}: hydrate_layers vs tiles"
        );
        let tree = s
            .duck
            .hydrate(&place(n), &s.graph, &["en"])
            .expect("hydrate")
            .to_string();
        for w in WORDS {
            assert_eq!(
                tree.contains(w),
                want.words.contains(w),
                "resource {n}: hydrate, {w}"
            );
        }
    }
    // Ranked search sees the same words.
    let hit = |word: &str, n: usize| -> bool {
        s.duck
            .search(word, &ros_madair_duck::SearchOptions::default())
            .expect("search")
            .hits
            .iter()
            .any(|h| h.resource_id == place(n))
    };
    assert!(
        hit("baselabel", 3) && hit("toplabel", 3),
        "b: both tiles' words"
    );
    // The ordered store (date intervals): both tiles' dates; and for 11 the
    // restated tile's old date is gone while its sibling's stays.
    assert_eq!(s.dated(3).into_iter().collect::<Vec<_>>(), ["1200", "1300"]);
    assert_eq!(
        s.dated(11).into_iter().collect::<Vec<_>>(),
        ["1300", "1400"]
    );
    assert!(!hit("baselabel", 11) && hit("keptlabel", 11) && hit("toplabel", 11));
}

/// A stack may MIX the modes: each layer hides what is below it by its own
/// rule. An edit layer above a contributing one replaces, for the pairs it
/// holds, everything below — the base's tile and the contributed one.
#[test]
fn an_edit_layer_above_a_contributing_one_replaces_both() {
    let (base, overlay) = (base(), overlay());
    let mut top = BTreeMap::new();
    top.insert(
        3,
        resource(
            3,
            "Place 3",
            vec![multi(2, 3, 0, GAMMA, "keptlabel", &f1())],
        ),
    );
    let dirs = [
        emit("mix-base", &base),
        emit_as("mix-mid", &overlay, ComposeMode::Contribute),
        emit("mix-top", &top),
    ];
    let paths: Vec<&std::path::Path> = dirs.iter().map(|d| d.as_path()).collect();
    let duck = DuckReader::open_layers(&paths).expect("open_layers");
    let tiles = |n: usize| tile_set(duck.resource_tiles(&place(n)).expect("tiles").iter());
    assert_eq!(
        held(&tiles(3)),
        Held {
            concepts: pairs(&[("mark", GAMMA)]),
            links: pairs(&[("ally", &f1())]),
            words: words(&["keptlabel"]),
        }
    );
    // Untouched by the top layer: still the contributing composition.
    assert_eq!(held(&tiles(11)).words, words(&["keptlabel", "toplabel"]));
    // And the other order: a contributing layer above an edit one adds to
    // what the edit layer left.
    let dirs = [
        emit("mix2-base", &base),
        emit("mix2-mid", &overlay),
        emit_as("mix2-top", &top, ComposeMode::Contribute),
    ];
    let paths: Vec<&std::path::Path> = dirs.iter().map(|d| d.as_path()).collect();
    let duck = DuckReader::open_layers(&paths).expect("open_layers");
    let got = held(&tile_set(
        duck.resource_tiles(&place(3)).expect("tiles").iter(),
    ));
    assert_eq!(got.concepts, pairs(&[("mark", BETA), ("mark", GAMMA)]));
    assert_eq!(got.words, words(&["toplabel", "keptlabel"]));
}

/// The one function the mode is resolved through, and the in-memory
/// composition built on it, without a head: the same rule the views apply.
#[test]
fn the_in_memory_composition_follows_the_declared_mode() {
    use ros_madair_format::{compose_resource_tiles, ComposeTile};
    let t = |ng: &str, id: &str, parent: Option<&str>| ComposeTile {
        nodegroup_id: ng.to_string(),
        tile_id: Some(id.to_string()),
        parent_tile_id: parent.map(str::to_string),
        tile: (),
    };
    let ids = |v: Vec<ComposeTile<()>>| -> Vec<(String, Option<String>)> {
        v.into_iter()
            .map(|t| (t.tile_id.unwrap(), t.parent_tile_id))
            .collect()
    };
    let edit = LayerCompose::default();
    let contribute = LayerCompose {
        mode: ComposeMode::Contribute,
        single_nodegroups: vec!["one".into()],
        single_nested_nodegroups: vec!["kid".into()],
    };
    assert_eq!(edit.mode_for("r", "many"), ComposeMode::Edit);
    assert_eq!(contribute.mode_for("r", "many"), ComposeMode::Contribute);
    let base = || {
        vec![
            t("many", "m1", None),
            t("many", "m2", None),
            t("one", "o1", None),
            t("kid", "k1", Some("m1")),
            t("kid", "k2", Some("m2")),
            t("grandkid", "g1", Some("k1")),
        ]
    };
    let top = || {
        vec![
            t("many", "m3", None),
            t("one", "o2", None),
            t("kid", "k9", Some("m1")),
        ]
    };
    // Edit: the pairs the overlay holds are replaced whole.
    assert_eq!(
        ids(compose_resource_tiles(
            "r",
            vec![(&edit, base()), (&edit, top())]
        )),
        [
            ("m3", None),
            ("o2", None),
            ("k9", Some("m1")),
            ("g1", Some("k1"))
        ]
        .map(|(a, b)| (a.to_string(), b.map(str::to_string)))
    );
    // Contribute: by tile; cardinality-1 per scope; children re-parented.
    assert_eq!(
        ids(compose_resource_tiles(
            "r",
            vec![(&edit, base()), (&contribute, top())]
        )),
        [
            ("m3", None),
            ("o2", None),
            ("k9", Some("m1")),
            ("m1", None),
            ("m2", None),
            ("k2", Some("m2")),
            ("g1", Some("k9")),
        ]
        .map(|(a, b)| (a.to_string(), b.map(str::to_string)))
    );
}

/// **Where a contributing stack and alizarin still differ: sort order.**
/// alizarin sorts the merged tiles by `(nodegroup, sortorder)` before it
/// collapses a cardinality-1 scope, so the tile it keeps is the one with the
/// LOWEST sort order, and the topmost layer's only on a tie. RM keeps the
/// topmost layer's tile whatever the sort orders. The two agree whenever the
/// layers give a cardinality-1 tile the same sort order (or none), which is
/// what an emitter writing one tile per scope does.
#[test]
fn contributing_keeps_the_topmost_single_tile_where_alizarin_keeps_the_lowest_sortorder() {
    use ros_madair_format::{compose_resource_tiles, ComposeTile};
    let res = |tile: &str, sortorder: i32, status: &str| -> StaticResource {
        let mut v = resource(
            1,
            "Place 1",
            vec![(tile.to_string(), NG_STATE, json!({N_STATUS: status}))],
        );
        v["tiles"][0]["sortorder"] = json!(sortorder);
        serde_json::from_value(v).unwrap()
    };
    let (top, base) = (res("top-tile", 1, BETA), res("base-tile", 0, ALPHA));
    let (az, _) =
        compose_resource_across_layers(vec![top, base], &graph(), false).expect("compose");
    let az: Vec<String> = az
        .tiles
        .unwrap()
        .into_iter()
        .filter_map(|t| t.tileid)
        .collect();
    assert_eq!(
        az,
        ["base-tile"],
        "alizarin: the lower sort order wins over the upper layer"
    );
    let contribute = LayerCompose {
        mode: ComposeMode::Contribute,
        single_nodegroups: vec![NG_STATE.into()],
        single_nested_nodegroups: vec![],
    };
    let tile = |id: &str| ComposeTile {
        nodegroup_id: NG_STATE.to_string(),
        tile_id: Some(id.to_string()),
        parent_tile_id: None,
        tile: (),
    };
    let rm = compose_resource_tiles(
        "r",
        vec![
            (&LayerCompose::default(), vec![tile("base-tile")]),
            (&contribute, vec![tile("top-tile")]),
        ],
    );
    let rm: Vec<String> = rm.into_iter().filter_map(|t| t.tile_id).collect();
    assert_eq!(rm, ["top-tile"], "RM: the topmost layer's tile");
}

/// **An offline slice carries each layer's mode.** A slice cut from the
/// contributing stack records the overlay's declaration in its own manifest
/// (covered by the slice id), and — opened by its root, by its `layer-<i>`
/// directories, or rendered with `hydrate_layers` over them — composes as the
/// stack it was cut from did.
#[test]
fn a_slice_of_a_contributing_stack_composes_as_its_sources_did() {
    let s = stack_as("sl", ComposeMode::Contribute);
    let out = scratch("sl-slice");
    let summary = export_offline_layers(
        &[
            LayerSpec::Local(s.dirs.0.clone()),
            LayerSpec::Local(s.dirs.1.clone()),
        ],
        BBOX,
        100,
        0,
        &out,
    )
    .expect("export");
    assert_eq!(summary.seed, CASES.len());
    let manifest: ros_madair_format::DerivedManifest =
        serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap();
    assert!(
        manifest.layers[0].compose.is_none(),
        "the base declared nothing"
    );
    assert_eq!(
        manifest.layers[1].compose.as_ref().map(|c| c.mode),
        Some(ComposeMode::Contribute)
    );
    let layer_dirs: Vec<&std::path::Path> =
        summary.layer_dirs.iter().map(|p| p.as_path()).collect();
    for (how, dirs) in [
        ("root", vec![out.as_path()]),
        ("layer dirs", layer_dirs.clone()),
    ] {
        let sliced = Stack {
            duck: DuckReader::open_layers(&dirs).expect("open the slice"),
            graph: graph(),
            base: s.base.clone(),
            overlay: s.overlay.clone(),
            dirs: (summary.layer_dirs[0].clone(), summary.layer_dirs[1].clone()),
        };
        for n in CASES {
            let tiles = sliced.rm_tiles(n);
            assert_eq!(
                tiles,
                s.rm_tiles(n),
                "{how}: resource {n}: slice == source stack"
            );
            let want = held(&tiles);
            assert_eq!(
                sliced.filtered(n),
                want,
                "{how}: resource {n}: filters vs tiles"
            );
            assert_eq!(
                sliced.faceted(n).concepts,
                want.concepts,
                "{how}: resource {n}"
            );
            assert_eq!(
                sliced.hydrated_words(n),
                want.words,
                "{how}: resource {n}: hydrate_layers"
            );
        }
    }
    // The same cut of the EDIT stack records nothing and composes as edit.
    let e = stack("sle");
    let out = scratch("sle-slice");
    export_offline_layers(
        &[
            LayerSpec::Local(e.dirs.0.clone()),
            LayerSpec::Local(e.dirs.1.clone()),
        ],
        BBOX,
        100,
        0,
        &out,
    )
    .expect("export");
    assert!(!std::fs::read_to_string(out.join("manifest.json"))
        .unwrap()
        .contains("compose"));
    let sliced = DuckReader::open_layers(&[out.as_path()]).expect("open the slice");
    assert_eq!(
        tile_set(sliced.resource_tiles(&place(3)).unwrap().iter()),
        e.rm_tiles(3)
    );
}

use crate::trust_fixture as fixture;

/// The HTTP layered opener composes by the same declarations (read from each
/// remote head's judged manifest), including the nested cardinality-1 probe.
#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_contributing_remote_overlay_composes_as_it_does_locally() {
    let s = stack_as("ht", ComposeMode::Contribute);
    let (b, o) = (
        fixture::Server::start(&s.dirs.0),
        fixture::Server::start(&s.dirs.1),
    );
    let remote = Stack {
        duck: DuckReader::open_http_layers(&[b.url.as_str(), o.url.as_str()])
            .expect("open_http_layers"),
        graph: graph(),
        base: s.base.clone(),
        overlay: s.overlay.clone(),
        dirs: s.dirs.clone(),
    };
    for n in CASES {
        let tiles = remote.rm_tiles(n);
        assert_eq!(tiles, s.rm_tiles(n), "resource {n}: remote == local");
        assert_eq!(
            tiles,
            s.alizarin_tiles(n),
            "resource {n}: remote == alizarin"
        );
        assert_eq!(
            remote.filtered(n),
            held(&tiles),
            "resource {n}: filters vs tiles"
        );
    }
}

/// The text postings of a cardinality-n field are one per TILE (that is what a
/// contributing layer hides them by), and the ranked search still scores the
/// FIELD: a word in two tiles of one resource counts twice in one posting list,
/// not as two documents. Resource 9 has `baselabel` in two `multi` tiles,
/// resource 11 in one of its two.
#[test]
fn ranked_search_sums_a_fields_postings_over_its_tiles() {
    let base = emit("rs-base", &base());
    let duck = DuckReader::open_layers(&[base.as_path()]).expect("open");
    let hits = duck
        .search("baselabel", &ros_madair_duck::SearchOptions::default())
        .expect("search")
        .hits;
    let score = |n: usize| -> f64 {
        let mine: Vec<f64> = hits
            .iter()
            .filter(|h| h.resource_id == place(n))
            .map(|h| h.score)
            .collect();
        assert_eq!(mine.len(), 1, "resource {n} is one hit");
        mine[0]
    };
    assert!(
        score(9) > score(11),
        "tf 2 outranks tf 1 at the same field length"
    );
    assert_eq!(score(3), score(4), "one tile each: the same score");
}
