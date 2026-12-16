// SPDX-License-Identifier: AGPL-3.0-or-later
//! A small head for the MCP tests, emitted with the real emitter.
//!
//! **Models**
//!
//! ```text
//! Site   (crm:E27_Site)
//!   label              string
//!   material           reference  "Material"       crm:E57_Material  crm:P45_consists_of  list: Materials
//!   material_type      reference  "Material Type"  crm:E55_Type      crm:P2_has_type
//!   finish             reference  "Surface Colour" crm:E55_Type      (no property)        list: Colours
//!   built              date       "Date Built"     crm:E52_Time-Span
//!   parish             link       "Parish"         crm:E53_Place     crm:P89_falls_within -> Parish
//!   secret             reference  "Secret"                                                 (cut by the tier head)
//! Parish (crm:E53_Place)
//!   label              string
//!   title              string     "Title"          schema:name
//!   alt_name           string     "Other Name"     foaf:name
//! Person (crm:E21_Person)
//!   label              string
//!   lives_in           link       "Lives In"       crm:P74_has_current_or_former_residence -> Parish
//! ```
//!
//! **Vocabulary** (two collections; the label `gold` occurs three times)
//!
//! ```text
//! Materials: metal -> gold (alt "aurum", note), silver (alt "argent"), bronze
//!            plastic -> gold
//!            stone
//! Colours:   gold (note), red
//! ```
//!
//! **Records**
//!
//! | site | name        | material       | finish        | built | parish |
//! |------|-------------|----------------|---------------|-------|--------|
//! | 1    | Gold Hall   | gold (metal)   | red           | 1850  | 1      |
//! | 2    | Toy Factory | gold (plastic) |               | 1950  |        |
//! | 3    | Silver Mill | silver         | gold (colour) |       | 1      |
//! | 4    | Old Forge   | metal          |               | 1700  | 2      |
//! | 5    | Quiet House |                |               |       |        |  (secret: hush)
//!
//! Parishes 1 "Ardmore" and 2 "Ballybeg"; one Person living in parish 1.

#![allow(dead_code)]

#[allow(clippy::duplicate_mod)]
#[path = "../../../ros-madair-emit/tests/support/skos_fixture.rs"]
mod skos_fixture;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

pub const CRM: &str = "http://www.cidoc-crm.org/cidoc-crm/";
pub const G_SITE: &str = "a1000000-0000-4000-8000-0000000000a0";
pub const G_PARISH: &str = "a2000000-0000-4000-8000-0000000000a0";
pub const G_PERSON: &str = "a3000000-0000-4000-8000-0000000000a0";

pub const C_MATERIALS: &str = "c1000000-0000-4000-8000-000000000001";
pub const C_COLOURS: &str = "c1000000-0000-4000-8000-000000000002";
pub const METAL: &str = "c0000000-0000-4000-8000-000000000001";
pub const GOLD_METAL: &str = "c0000000-0000-4000-8000-000000000002";
pub const SILVER: &str = "c0000000-0000-4000-8000-000000000003";
pub const BRONZE: &str = "c0000000-0000-4000-8000-000000000004";
pub const PLASTIC: &str = "c0000000-0000-4000-8000-000000000005";
pub const GOLD_PLASTIC: &str = "c0000000-0000-4000-8000-000000000006";
pub const STONE: &str = "c0000000-0000-4000-8000-000000000007";
pub const GOLD_COLOUR: &str = "c0000000-0000-4000-8000-000000000008";
pub const RED: &str = "c0000000-0000-4000-8000-000000000009";
pub const HUSH: &str = "c0000000-0000-4000-8000-0000000000ee";

// Site field numbers (each its own nodegroup); 0 is every model's label.
pub const MATERIAL: u8 = 1;
pub const MATERIAL_TYPE: u8 = 2;
pub const FINISH: u8 = 3;
pub const BUILT: u8 = 4;
pub const PARISH: u8 = 5;
pub const SECRET: u8 = 6;

pub fn site(n: u8) -> String {
    format!("51000000-0000-4000-8000-0000000000{n:02}")
}
pub fn parish(n: u8) -> String {
    format!("52000000-0000-4000-8000-0000000000{n:02}")
}
pub fn person(n: u8) -> String {
    format!("53000000-0000-4000-8000-0000000000{n:02}")
}

pub fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-mcp-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn ng(graph: &str, n: u8) -> String {
    format!("{}{n}00000-0000-4000-8000-00000000000a", &graph[..2])
}
pub fn nid(graph: &str, n: u8) -> String {
    format!("{}{n}00000-0000-4000-8000-00000000000b", &graph[..2])
}

/// One field: alias, display name, datatype, class, property, config.
pub struct F(
    pub &'static str,
    pub &'static str,
    pub &'static str,
    pub Option<String>,
    pub Option<String>,
    pub Value,
);

pub fn crm(local: &str) -> Option<String> {
    Some(format!("{CRM}{local}"))
}

pub fn model(graph: &str, name: &str, class: &str, fields: &[F]) -> Value {
    let root_id = format!("{}f00000-0000-4000-8000-0000000000a1", &graph[..2]);
    let root = json!({"nodeid": root_id, "name": name, "alias": name.to_lowercase(),
                      "datatype": "semantic", "graph_id": graph, "istopnode": true,
                      "ontologyclass": [format!("{CRM}{class}")]});
    let (mut nodes, mut nodegroups, mut edges) = (vec![root], vec![], vec![]);
    let label = F("label", "Label", "string", None, None, json!({}));
    for (i, f) in std::iter::once(&label).chain(fields.iter()).enumerate() {
        let n = i as u8;
        let F(alias, display, dt, class, prop, config) = f;
        nodes.push(json!({"nodeid": ng(graph, n), "nodegroup_id": ng(graph, n), "name": format!("{display} group"),
            "alias": format!("{alias}_group"), "datatype": "semantic", "graph_id": graph, "istopnode": false,
            "is_collector": true, "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0}));
        nodes.push(json!({"nodeid": nid(graph, n), "nodegroup_id": ng(graph, n), "name": display, "alias": alias,
            "datatype": dt, "graph_id": graph, "istopnode": false, "is_collector": false, "isrequired": false,
            "issearchable": true, "exportable": false, "sortorder": 0, "config": config,
            "ontologyclass": class.as_ref().map(|c| vec![c.clone()]), "parentproperty": prop}));
        nodegroups.push(
            json!({"nodegroupid": ng(graph, n), "cardinality": "n", "parentnodegroup_id": null}),
        );
        edges.push(json!({"edgeid": format!("{alias}-e1"), "domainnode_id": root_id, "rangenode_id": ng(graph, n), "graph_id": graph}));
        edges.push(json!({"edgeid": format!("{alias}-e2"), "domainnode_id": ng(graph, n), "rangenode_id": nid(graph, n), "graph_id": graph}));
    }
    json!({"graph": [{"graphid": graph, "name": name, "root": nodes[0].clone(),
                      "nodes": nodes, "nodegroups": nodegroups, "edges": edges}]})
}

pub fn graph_docs() -> Vec<(&'static str, Value)> {
    vec![
        (
            G_SITE,
            model(
                G_SITE,
                "Site",
                "E27_Site",
                &[
                    F(
                        "material",
                        "Material",
                        "reference",
                        crm("E57_Material"),
                        crm("P45_consists_of"),
                        json!({"controlledList": C_MATERIALS}),
                    ),
                    F(
                        "material_type",
                        "Material Type",
                        "reference",
                        crm("E55_Type"),
                        crm("P2_has_type"),
                        json!({}),
                    ),
                    F(
                        "finish",
                        "Surface Colour",
                        "reference",
                        crm("E55_Type"),
                        None,
                        json!({"controlledList": C_COLOURS}),
                    ),
                    F(
                        "built",
                        "Date Built",
                        "date",
                        crm("E52_Time-Span"),
                        None,
                        json!({}),
                    ),
                    F(
                        "parish",
                        "Parish",
                        "resource-instance-list",
                        crm("E53_Place"),
                        crm("P89_falls_within"),
                        json!({"graphs": [{"graphid": G_PARISH}]}),
                    ),
                    F("secret", "Secret", "reference", None, None, json!({})),
                ],
            ),
        ),
        (
            G_PARISH,
            model(
                G_PARISH,
                "Parish",
                "E53_Place",
                &[
                    F(
                        "title",
                        "Title",
                        "string",
                        None,
                        Some("https://schema.org/name".into()),
                        json!({}),
                    ),
                    F(
                        "alt_name",
                        "Other Name",
                        "string",
                        None,
                        Some("http://xmlns.com/foaf/0.1/name".into()),
                        json!({}),
                    ),
                ],
            ),
        ),
        (
            G_PERSON,
            model(
                G_PERSON,
                "Person",
                "E21_Person",
                &[F(
                    "lives_in",
                    "Lives In",
                    "resource-instance-list",
                    crm("E53_Place"),
                    crm("P74_has_current_or_former_residence"),
                    json!({"graphs": [{"graphid": G_PARISH}]}),
                )],
            ),
        ),
    ]
}

pub fn vocabulary() -> Value {
    json!([
        {"id": C_MATERIALS, "name": "Materials", "concepts": [
            {"id": METAL, "prefLabel": {"en": "metal"}},
            {"id": GOLD_METAL, "prefLabel": {"en": "gold", "ga": "ór"}, "broader": [METAL],
             "altLabels": {"en": ["aurum"]}, "scopeNote": {"en": "The yellow precious metal used for coins and jewellery."}},
            {"id": SILVER, "prefLabel": {"en": "silver"}, "broader": [METAL], "altLabels": {"en": ["argent"]}},
            {"id": BRONZE, "prefLabel": {"en": "bronze"}, "broader": [METAL],
             "scopeNote": {"en": "An alloy of copper and tin."}},
            {"id": PLASTIC, "prefLabel": {"en": "plastic"}},
            {"id": GOLD_PLASTIC, "prefLabel": {"en": "gold"}, "broader": [PLASTIC]},
            {"id": STONE, "prefLabel": {"en": "stone"}},
        ]},
        {"id": C_COLOURS, "name": "Colours", "concepts": [
            {"id": GOLD_COLOUR, "prefLabel": {"en": "gold"}, "scopeNote": {"en": "A deep lustrous yellow."}},
            {"id": RED, "prefLabel": {"en": "red"}},
        ]},
    ])
}

fn resource(graph: &str, id: &str, name: &str, fields: &[(u8, Value)]) -> Value {
    let tile = |field: u8, value: Value| {
        json!({"tileid": format!("{field}0{}", &id[2..]), "nodegroup_id": ng(graph, field), "parenttile_id": null,
               "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null, "data": {nid(graph, field): value}})
    };
    let mut tiles = vec![tile(0, json!({"en": {"value": name, "direction": "ltr"}}))];
    for (field, v) in fields {
        tiles.push(tile(*field, v.clone()));
    }
    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": graph, "name": name, "legacyid": null,
            "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
           "tiles": tiles})
}

pub fn link(ids: &[String]) -> Value {
    Value::Array(ids.iter().map(|t| json!({"resourceId": t})).collect())
}

fn resources() -> Vec<(&'static str, &'static str, Vec<Value>)> {
    vec![
        (
            "site",
            G_SITE,
            vec![
                resource(
                    G_SITE,
                    &site(1),
                    "Gold Hall",
                    &[
                        (MATERIAL, json!([GOLD_METAL])),
                        (FINISH, json!([RED])),
                        (BUILT, json!("1850-01-01")),
                        (PARISH, link(&[parish(1)])),
                    ],
                ),
                resource(
                    G_SITE,
                    &site(2),
                    "Toy Factory",
                    &[
                        (MATERIAL, json!([GOLD_PLASTIC])),
                        (BUILT, json!("1950-06-01")),
                    ],
                ),
                resource(
                    G_SITE,
                    &site(3),
                    "Silver Mill",
                    &[
                        (MATERIAL, json!([SILVER])),
                        (FINISH, json!([GOLD_COLOUR])),
                        (PARISH, link(&[parish(1)])),
                    ],
                ),
                resource(
                    G_SITE,
                    &site(4),
                    "Old Forge",
                    &[
                        (MATERIAL, json!([METAL])),
                        (BUILT, json!("1700-01-01")),
                        (PARISH, link(&[parish(2)])),
                    ],
                ),
                resource(G_SITE, &site(5), "Quiet House", &[(SECRET, json!([HUSH]))]),
            ],
        ),
        (
            "parish",
            G_PARISH,
            vec![
                resource(
                    G_PARISH,
                    &parish(1),
                    "Ardmore",
                    &[(1, json!({"en": {"value": "Ardmore", "direction": "ltr"}}))],
                ),
                resource(G_PARISH, &parish(2), "Ballybeg", &[]),
            ],
        ),
        (
            "person",
            G_PERSON,
            vec![resource(
                G_PERSON,
                &person(1),
                "Áine",
                &[(1, link(&[parish(1)]))],
            )],
        ),
    ]
}

/// Emit switches are process environment; every emit holds this.
pub static ENV_LOCK: Mutex<()> = Mutex::new(());

pub const YELLOW: &str = "c0000000-0000-4000-8000-00000000000a";

/// The vocabulary with `gold` the metal ALSO listed in Colours, under a new
/// `yellow`: one concept in two collections, with a different parent in each.
pub fn shared_vocabulary() -> Value {
    let mut v = vocabulary();
    let colours = v[1]["concepts"].as_array_mut().unwrap();
    colours.push(json!({"id": YELLOW, "prefLabel": {"en": "yellow"}}));
    colours.push(json!({"id": GOLD_METAL, "prefLabel": {"en": "gold"}, "broader": [YELLOW]}));
    v
}

/// Write the inputs and emit. Returns `(head dir, graphs dir)`.
pub fn emit(
    tag: &str,
    tier: Option<ros_madair_emit::TierFilter>,
    vocab: bool,
    text: bool,
) -> (PathBuf, PathBuf) {
    emit_with(tag, tier, vocab.then(vocabulary), text)
}

pub fn emit_with(
    tag: &str,
    tier: Option<ros_madair_emit::TierFilter>,
    vocab: Option<Value>,
    text: bool,
) -> (PathBuf, PathBuf) {
    let resources = resources()
        .into_iter()
        .map(|(slug, _, rs)| (slug, rs))
        .collect();
    emit_docs(tag, graph_docs(), resources, tier, vocab, text, true)
}

/// Emit any graphs and resources. `render_cache: false` leaves the linked
/// records' titles out of the tiles (as a lean head does).
pub fn emit_docs(
    tag: &str,
    graphs: Vec<(&'static str, Value)>,
    resources: Vec<(&'static str, Vec<Value>)>,
    tier: Option<ros_madair_emit::TierFilter>,
    vocab: Option<Value>,
    text: bool,
    render_cache: bool,
) -> (PathBuf, PathBuf) {
    emit_docs_text(
        tag,
        graphs,
        resources,
        tier,
        vocab,
        text.then_some("*"),
        render_cache,
    )
}

/// [`emit_docs`], saying WHICH fields the text index covers: `None` = no text
/// index, `Some("*")` = every string field, `Some("a,b")` = those aliases,
/// `Some("")` = the record names and descriptions only.
pub fn emit_docs_text(
    tag: &str,
    graphs: Vec<(&'static str, Value)>,
    resources: Vec<(&'static str, Vec<Value>)>,
    tier: Option<ros_madair_emit::TierFilter>,
    vocab: Option<Value>,
    text: Option<&str>,
    render_cache: bool,
) -> (PathBuf, PathBuf) {
    let dir = scratch(&format!("{tag}-in"));
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    for (g, v) in graphs {
        std::fs::write(
            dir.join("graphs").join(format!("{g}.json")),
            serde_json::to_vec(&v).unwrap(),
        )
        .unwrap();
    }
    for (slug, rs) in resources {
        let rdir = dir.join("resources").join(slug);
        std::fs::create_dir_all(&rdir).unwrap();
        std::fs::write(
            rdir.join("r.json"),
            serde_json::to_vec(&json!({"business_data": {"resources": rs}})).unwrap(),
        )
        .unwrap();
    }
    if let Some(vocab) = vocab {
        std::fs::create_dir_all(dir.join("vocabularies")).unwrap();
        // Stated flat (`vocabulary`), written as the `SkosCollection` JSON alizarin reads.
        let vocab = Value::Array(
            vocab
                .as_array()
                .unwrap()
                .iter()
                .map(skos_fixture::skos_collection)
                .collect(),
        );
        std::fs::write(
            dir.join("vocabularies").join("vocab.json"),
            serde_json::to_vec(&vocab).unwrap(),
        )
        .unwrap();
    }
    let out = scratch(&format!("{tag}-out"));
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::remove_var("ROS_MADAIR_EMIT_TEXT_FIELDS");
    std::env::remove_var("ROS_MADAIR_EMIT_TEXT_INDEX");
    match text {
        Some("") => std::env::set_var("ROS_MADAIR_EMIT_TEXT_INDEX", "1"),
        Some(fields) => std::env::set_var("ROS_MADAIR_EMIT_TEXT_FIELDS", fields),
        None => {}
    }
    if render_cache {
        std::env::remove_var("ROS_MADAIR_EMIT_RENDER_CACHE");
    } else {
        std::env::set_var("ROS_MADAIR_EMIT_RENDER_CACHE", "0");
    }
    let result = ros_madair_emit::emit_parquet_with_progress(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &ros_madair_handlers::default_registry(),
        &HashMap::new(),
        tier.as_ref(),
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    );
    std::env::remove_var("ROS_MADAIR_EMIT_TEXT_FIELDS");
    std::env::remove_var("ROS_MADAIR_EMIT_TEXT_INDEX");
    std::env::remove_var("ROS_MADAIR_EMIT_RENDER_CACHE");
    result.expect("emit");
    (out, dir.join("graphs"))
}

pub const G_BUILDING: &str = "a4000000-0000-4000-8000-0000000000a0";
pub fn building(n: u8) -> String {
    format!("54000000-0000-4000-8000-0000000000{n:02}")
}

/// A head as plain as they come: one model, **no ontology terms anywhere**, no
/// vocabulary, no title cache. `Building` has a `label`, and ONE nodegroup
/// `profile` holding three fields: `role` (string), `floors` (number) and
/// `keyholder` (links to other buildings).
///
/// | building | name      | role   | floors | keyholder |
/// |----------|-----------|--------|--------|-----------|
/// | 1        | Depot One | Depot  | 2      | 2, 3      |
/// | 2        | Gate Lodge| Lodge  | 1      |           |
/// | 3        | (no name) | Store  | 1      |           |
pub fn plain() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| {
        let g = G_BUILDING;
        let root_id = format!("{}f00000-0000-4000-8000-0000000000a1", &g[..2]);
        let node = |id: String, group: String, name: &str, alias: &str, dt: &str, config: Value| {
            json!({"nodeid": id, "nodegroup_id": group, "name": name, "alias": alias, "datatype": dt, "graph_id": g,
                   "istopnode": false, "is_collector": dt == "semantic", "isrequired": false, "issearchable": true,
                   "exportable": false, "sortorder": 0, "config": config})
        };
        let root = json!({"nodeid": root_id, "name": "Building", "alias": "building", "datatype": "semantic",
                          "graph_id": g, "istopnode": true});
        let (role, floors, keyholder) = (nid(g, 2), nid(g, 3), nid(g, 4));
        let nodes = vec![
            root.clone(),
            node(ng(g, 0), ng(g, 0), "Label group", "label_group", "semantic", json!({})),
            node(nid(g, 0), ng(g, 0), "Label", "label", "string", json!({})),
            node(ng(g, 1), ng(g, 1), "Profile", "profile", "semantic", json!({})),
            node(role.clone(), ng(g, 1), "Role", "role", "string", json!({})),
            node(floors.clone(), ng(g, 1), "Floors", "floors", "number", json!({})),
            node(keyholder.clone(), ng(g, 1), "Keyholder", "keyholder", "resource-instance-list",
                 json!({"graphs": [{"graphid": g}]})),
        ];
        let edge = |n: usize, from: &str, to: &str| json!({"edgeid": format!("e{n}"), "domainnode_id": from, "rangenode_id": to, "graph_id": g});
        let edges = vec![
            edge(0, &root_id, &ng(g, 0)), edge(1, &ng(g, 0), &nid(g, 0)), edge(2, &root_id, &ng(g, 1)),
            edge(3, &ng(g, 1), &role), edge(4, &ng(g, 1), &floors), edge(5, &ng(g, 1), &keyholder),
        ];
        let nodegroups = vec![
            json!({"nodegroupid": ng(g, 0), "cardinality": "n", "parentnodegroup_id": null}),
            json!({"nodegroupid": ng(g, 1), "cardinality": "1", "parentnodegroup_id": null}),
        ];
        let graph = json!({"graph": [{"graphid": g, "name": "Building", "root": root, "nodes": nodes,
                                      "nodegroups": nodegroups, "edges": edges}]});
        let one = |n: u8, name: &str, role_v: &str, floors_v: u8, keys: &[String]| {
            let id = building(n);
            let text = |t: &str| json!({"en": {"value": t, "direction": "ltr"}});
            let mut tiles = vec![json!({"tileid": format!("10{}", &id[2..]), "nodegroup_id": ng(g, 1), "parenttile_id": null,
                "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null,
                "data": {role.clone(): text(role_v), floors.clone(): floors_v, keyholder.clone(): link(keys)}})];
            if !name.is_empty() {
                tiles.push(json!({"tileid": format!("00{}", &id[2..]), "nodegroup_id": ng(g, 0), "parenttile_id": null,
                    "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null, "data": {nid(g, 0): text(name)}}));
            }
            json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": g, "name": name, "legacyid": null,
                    "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
                   "tiles": tiles})
        };
        let rs = vec![
            one(1, "Depot One", "Depot", 2, &[building(2), building(3)]),
            one(2, "Gate Lodge", "Lodge", 1, &[]),
            one(3, "", "Store", 1, &[]),
        ];
        emit_docs("plain", vec![(g, graph)], vec![("building", rs)], None, None, false, false)
    })
}

/// The base data with a text index over the record names only: the `label`
/// string field of every model is NOT indexed.
pub fn names_only() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| {
        let resources = resources()
            .into_iter()
            .map(|(slug, _, rs)| (slug, rs))
            .collect();
        emit_docs_text(
            "names-only",
            graph_docs(),
            resources,
            None,
            Some(vocabulary()),
            Some(""),
            true,
        )
    })
}

/// The full head (vocabulary and text index), emitted once per test binary.
pub fn base() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| emit("base", None, true, true))
}

/// The same data with the `secret` nodegroup cut by a tier.
pub fn tiered() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| {
        emit(
            "tier",
            Some(ros_madair_emit::TierFilter {
                name: "public".into(),
                exclude_nodegroups: HashSet::from([ng(G_SITE, SECRET)]),
                ..Default::default()
            }),
            true,
            false,
        )
    })
}

/// No vocabulary files at all: concept ids only.
pub fn bare() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| emit("bare", None, false, false))
}
