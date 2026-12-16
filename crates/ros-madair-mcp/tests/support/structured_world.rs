// SPDX-License-Identifier: AGPL-3.0-or-later
//! A small world that STORES what the other fixtures do not: `concept` and
//! `concept-list` values (as label VALUE ids, the way Arches and alizarin
//! store them), a field group of several fields, field groups nested under
//! it, and geometry. It is the head `remember`'s structured writes are
//! checked against.
//!
//! ```text
//! NPC
//!   label        string
//!   ties         (list)   tie_with -> NPC (one record), tie_kind (Tie Kinds, concept)
//!     tie_since  (single, nested under a tie)   edtf
//!     tie_notes  (list,   nested under a tie)   tie_note string
//!   standing     (single) concept, Standings
//!   home         -> Place
//! Place
//!   label        string
//!   kind         (single) concept, Place Kinds
//!   tags         (list)   concept-list, Place Tags
//!   geometry     (single) geojson-feature-collection
//!   markers      (list)   geojson-feature-collection
//!   status       (single) string            (a render field of the base head)
//!   photo        (single) file-list         (a datatype `remember` does not write)
//! ```
//!
//! Vocabulary (every preferred label has a value id of its own, `e9…` where
//! the concept is `e0…`):
//!
//! ```text
//! Tie Kinds:   Ally -> Friend;  Enemy -> Rival
//! Standings:   Trusted, Shunned
//! Place Kinds: Settlement -> Village;  Crossing -> Ford;  Tower;  Ruin
//! Place Tags:  Damp, Haunted, Fortified
//! ```
//!
//! | npc | name          | ties                                             | standing | home |
//! |-----|---------------|--------------------------------------------------|----------|------|
//! | 1   | Brother Alder | Marta: Friend (since 0800); Hroth: Rival         | Trusted  | 1    |
//! | 2   | Marta         | Brother Alder: Friend                            |          | 1    |
//! | 3   | Hroth         |                                                  | Shunned  |      |
//! | 4   | Ysolde        |                                                  |          |      |
//!
//! | place | name        | kind    | tags        | geometry                    | markers      | status  |
//! |-------|-------------|---------|-------------|-----------------------------|--------------|---------|
//! | 1     | Hollowmere  | Village | Damp        | polygon 10.0–10.2, 50.0–50.1 |              | Burned  |
//! | 2     | Marrow Ford | Ford    |             | point 11, 51                | point 11, 51 | Open    |
//! | 3     | Cael Tower  | Tower   | Fortified   |                             |              |         |

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::{json, Value};

use crate::fixture::{link, scratch, ENV_LOCK};

#[allow(clippy::duplicate_mod)]
#[path = "../../../ros-madair-emit/tests/support/skos_fixture.rs"]
mod skos_fixture;

pub const G_NPC: &str = "c1000000-0000-4000-8000-0000000000a0";
pub const G_PLACE: &str = "c2000000-0000-4000-8000-0000000000a0";

pub const C_TIES: &str = "e1000000-0000-4000-8000-000000000001";
pub const C_STANDINGS: &str = "e1000000-0000-4000-8000-000000000002";
pub const C_KINDS: &str = "e1000000-0000-4000-8000-000000000003";
pub const C_TAGS: &str = "e1000000-0000-4000-8000-000000000004";

pub const ALLY: u8 = 1;
pub const FRIEND: u8 = 2;
pub const ENEMY: u8 = 3;
pub const RIVAL: u8 = 4;
pub const TRUSTED: u8 = 11;
pub const SHUNNED: u8 = 12;
pub const SETTLEMENT: u8 = 21;
pub const VILLAGE: u8 = 22;
pub const CROSSING: u8 = 23;
pub const FORD: u8 = 24;
pub const TOWER: u8 = 25;
pub const RUIN: u8 = 26;
pub const DAMP: u8 = 31;
pub const HAUNTED: u8 = 32;
pub const FORTIFIED: u8 = 33;

/// A concept's id.
pub fn concept(n: u8) -> String {
    format!("e0000000-0000-4000-8000-0000000000{n:02}")
}
/// The id of its preferred label's value: what a concept tile stores.
pub fn value(n: u8) -> String {
    format!("e9000000-0000-4000-8000-0000000000{n:02}")
}
pub fn npc(n: u8) -> String {
    format!("71000000-0000-4000-8000-0000000000{n:02}")
}
pub fn place(n: u8) -> String {
    format!("72000000-0000-4000-8000-0000000000{n:02}")
}

/// Nodegroup `n` of a model, and node `k` within it.
pub fn group(graph: &str, n: u8) -> String {
    format!("{}{n}00000-0000-4000-8000-00000000000a", &graph[..2])
}
pub fn node(graph: &str, n: u8, k: u8) -> String {
    format!("{}{n}{k}0000-0000-4000-8000-00000000000b", &graph[..2])
}

// NPC nodegroups.
pub const TIES: u8 = 1;
pub const TIE_SINCE: u8 = 2;
pub const TIE_NOTES: u8 = 3;
pub const STANDING: u8 = 4;
pub const HOME: u8 = 5;
// Place nodegroups.
pub const KIND: u8 = 1;
pub const TAGS: u8 = 2;
pub const GEOMETRY: u8 = 3;
pub const MARKERS: u8 = 4;
pub const STATUS: u8 = 5;
pub const PHOTO: u8 = 6;

/// One field group: number, alias, cardinality, parent group, its fields
/// `(alias, datatype, config)`.
struct Ng(
    u8,
    &'static str,
    &'static str,
    Option<u8>,
    Vec<(&'static str, &'static str, Value)>,
);

fn model(graph: &str, name: &str, groups: Vec<Ng>) -> Value {
    let root_id = format!("{}f00000-0000-4000-8000-0000000000a1", &graph[..2]);
    let root = json!({"nodeid": root_id, "name": name, "alias": name.to_lowercase(), "datatype": "semantic",
                      "graph_id": graph, "istopnode": true});
    let (mut nodes, mut nodegroups, mut edges) = (vec![root.clone()], vec![], vec![]);
    let mut all = vec![Ng(
        0,
        "label_group",
        "n",
        None,
        vec![("label", "string", json!({}))],
    )];
    all.extend(groups);
    for Ng(n, alias, cardinality, parent, fields) in all {
        let ng = group(graph, n);
        nodes.push(json!({"nodeid": ng, "nodegroup_id": ng, "name": alias, "alias": alias, "datatype": "semantic",
            "graph_id": graph, "istopnode": false, "is_collector": true, "isrequired": false, "issearchable": true,
            "exportable": false, "sortorder": 0, "config": {}}));
        nodegroups.push(json!({"nodegroupid": ng, "cardinality": cardinality, "parentnodegroup_id": parent.map(|p| group(graph, p))}));
        let above = parent
            .map(|p| group(graph, p))
            .unwrap_or_else(|| root_id.clone());
        edges.push(json!({"edgeid": format!("{alias}-up"), "domainnode_id": above, "rangenode_id": ng, "graph_id": graph}));
        for (k, (field, datatype, config)) in fields.into_iter().enumerate() {
            let id = node(graph, n, k as u8 + 1);
            nodes.push(json!({"nodeid": id, "nodegroup_id": ng, "name": field, "alias": field, "datatype": datatype,
                "graph_id": graph, "istopnode": false, "is_collector": false, "isrequired": false, "issearchable": true,
                "exportable": false, "sortorder": k, "config": config}));
            edges.push(json!({"edgeid": format!("{field}-e"), "domainnode_id": ng, "rangenode_id": id, "graph_id": graph}));
        }
    }
    json!({"graph": [{"graphid": graph, "name": name, "root": root, "nodes": nodes, "nodegroups": nodegroups, "edges": edges}]})
}

pub fn graphs() -> Vec<(&'static str, Value)> {
    let coll = |c: &str| json!({"rdmCollection": c});
    vec![
        (
            G_NPC,
            model(
                G_NPC,
                "NPC",
                vec![
                    Ng(
                        TIES,
                        "ties",
                        "n",
                        None,
                        vec![
                            (
                                "tie_with",
                                "resource-instance",
                                json!({"graphs": [{"graphid": G_NPC}]}),
                            ),
                            ("tie_kind", "concept", coll(C_TIES)),
                        ],
                    ),
                    Ng(
                        TIE_SINCE,
                        "tie_since_group",
                        "1",
                        Some(TIES),
                        vec![("tie_since", "edtf", json!({}))],
                    ),
                    Ng(
                        TIE_NOTES,
                        "tie_notes",
                        "n",
                        Some(TIES),
                        vec![("tie_note", "string", json!({}))],
                    ),
                    Ng(
                        STANDING,
                        "standing_group",
                        "1",
                        None,
                        vec![("standing", "concept", coll(C_STANDINGS))],
                    ),
                    Ng(
                        HOME,
                        "home_group",
                        "n",
                        None,
                        vec![(
                            "home",
                            "resource-instance-list",
                            json!({"graphs": [{"graphid": G_PLACE}]}),
                        )],
                    ),
                ],
            ),
        ),
        (
            G_PLACE,
            model(
                G_PLACE,
                "Place",
                vec![
                    Ng(
                        KIND,
                        "kind_group",
                        "1",
                        None,
                        vec![("kind", "concept", coll(C_KINDS))],
                    ),
                    Ng(
                        TAGS,
                        "tags_group",
                        "n",
                        None,
                        vec![("tags", "concept-list", coll(C_TAGS))],
                    ),
                    Ng(
                        GEOMETRY,
                        "geometry_group",
                        "1",
                        None,
                        vec![("geometry", "geojson-feature-collection", json!({}))],
                    ),
                    Ng(
                        MARKERS,
                        "markers_group",
                        "n",
                        None,
                        vec![("markers", "geojson-feature-collection", json!({}))],
                    ),
                    Ng(
                        STATUS,
                        "status_group",
                        "1",
                        None,
                        vec![("status", "string", json!({}))],
                    ),
                    Ng(
                        PHOTO,
                        "photo_group",
                        "1",
                        None,
                        vec![("photo", "file-list", json!({}))],
                    ),
                ],
            ),
        ),
    ]
}

pub fn vocabulary() -> Value {
    let c = |n: u8, label: &str| json!({"id": concept(n), "prefLabel": {"en": {"id": value(n), "value": label}}});
    let under = |n: u8, label: &str, parent: u8| json!({"id": concept(n), "prefLabel": {"en": {"id": value(n), "value": label}}, "broader": [concept(parent)]});
    json!([
        {"id": C_TIES, "name": "Tie Kinds", "concepts": [c(ALLY, "Ally"), under(FRIEND, "Friend", ALLY), c(ENEMY, "Enemy"), under(RIVAL, "Rival", ENEMY)]},
        {"id": C_STANDINGS, "name": "Standings", "concepts": [c(TRUSTED, "Trusted"), c(SHUNNED, "Shunned")]},
        {"id": C_KINDS, "name": "Place Kinds", "concepts": [
            c(SETTLEMENT, "Settlement"), under(VILLAGE, "Village", SETTLEMENT), c(CROSSING, "Crossing"), under(FORD, "Ford", CROSSING),
            c(TOWER, "Tower"), c(RUIN, "Ruin")]},
        {"id": C_TAGS, "name": "Place Tags", "concepts": [c(DAMP, "Damp"), c(HAUNTED, "Haunted"), c(FORTIFIED, "Fortified")]},
    ])
}

/// The vocabulary as the `SkosCollection` JSON alizarin loads.
pub fn skos() -> Value {
    Value::Array(
        vocabulary()
            .as_array()
            .unwrap()
            .iter()
            .map(skos_fixture::skos_collection)
            .collect(),
    )
}

fn text(t: &str) -> Value {
    json!({"en": {"value": t, "direction": "ltr"}})
}

/// A tile id: `<group><serial>0…<record's last two digits>`.
pub fn tile(graph: &str, n: u8, serial: u8, record: &str) -> String {
    format!(
        "{}{n}{serial}0000-0000-4000-8000-{}",
        &graph[..2],
        &record[24..]
    )
}

fn a_tile(
    graph: &str,
    record: &str,
    n: u8,
    serial: u8,
    parent: Option<String>,
    data: Value,
) -> Value {
    json!({"tileid": tile(graph, n, serial, record), "nodegroup_id": group(graph, n), "parenttile_id": parent,
           "resourceinstance_id": record, "sortorder": serial, "provisionaledits": null, "data": data})
}

fn resource(graph: &str, id: &str, name: &str, legacy: &str, mut tiles: Vec<Value>) -> Value {
    tiles.insert(
        0,
        a_tile(
            graph,
            id,
            0,
            0,
            None,
            json!({node(graph, 0, 1): text(name)}),
        ),
    );
    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": graph, "name": name, "legacyid": legacy,
            "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
           "tiles": tiles})
}

pub fn hollowmere_polygon() -> Value {
    json!({"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {}, "geometry":
        {"type": "Polygon", "coordinates": [[[10.0, 50.0], [10.2, 50.0], [10.2, 50.1], [10.0, 50.1], [10.0, 50.0]]]}}]})
}

fn point(lng: f64, lat: f64) -> Value {
    json!({"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [lng, lat]}}]})
}

pub fn resources() -> Vec<(&'static str, Vec<Value>)> {
    let (n, p) = (G_NPC, G_PLACE);
    let tie = |record: &str, serial: u8, with: String, kind: u8| {
        a_tile(
            n,
            record,
            TIES,
            serial,
            None,
            json!({node(n, TIES, 1): link(&[with]), node(n, TIES, 2): value(kind)}),
        )
    };
    let alder = npc(1);
    vec![
        (
            "npc",
            vec![
                resource(
                    n,
                    &alder,
                    "Brother Alder",
                    "brother-alder",
                    vec![
                        tie(&alder, 1, npc(2), FRIEND),
                        a_tile(
                            n,
                            &alder,
                            TIE_SINCE,
                            1,
                            Some(tile(n, TIES, 1, &alder)),
                            json!({node(n, TIE_SINCE, 1): "0800"}),
                        ),
                        tie(&alder, 2, npc(3), RIVAL),
                        a_tile(
                            n,
                            &alder,
                            STANDING,
                            1,
                            None,
                            json!({node(n, STANDING, 1): value(TRUSTED)}),
                        ),
                        a_tile(
                            n,
                            &alder,
                            HOME,
                            1,
                            None,
                            json!({node(n, HOME, 1): link(&[place(1)])}),
                        ),
                    ],
                ),
                resource(
                    n,
                    &npc(2),
                    "Marta",
                    "marta",
                    vec![
                        tie(&npc(2), 1, npc(1), FRIEND),
                        a_tile(
                            n,
                            &npc(2),
                            HOME,
                            1,
                            None,
                            json!({node(n, HOME, 1): link(&[place(1)])}),
                        ),
                    ],
                ),
                resource(
                    n,
                    &npc(3),
                    "Hroth",
                    "hroth",
                    vec![a_tile(
                        n,
                        &npc(3),
                        STANDING,
                        1,
                        None,
                        json!({node(n, STANDING, 1): value(SHUNNED)}),
                    )],
                ),
                resource(n, &npc(4), "Ysolde", "ysolde", vec![]),
            ],
        ),
        (
            "place",
            vec![
                resource(
                    p,
                    &place(1),
                    "Hollowmere",
                    "hollowmere",
                    vec![
                        a_tile(
                            p,
                            &place(1),
                            KIND,
                            1,
                            None,
                            json!({node(p, KIND, 1): value(VILLAGE)}),
                        ),
                        a_tile(
                            p,
                            &place(1),
                            TAGS,
                            1,
                            None,
                            json!({node(p, TAGS, 1): [value(DAMP)]}),
                        ),
                        a_tile(
                            p,
                            &place(1),
                            GEOMETRY,
                            1,
                            None,
                            json!({node(p, GEOMETRY, 1): hollowmere_polygon()}),
                        ),
                        a_tile(
                            p,
                            &place(1),
                            STATUS,
                            1,
                            None,
                            json!({node(p, STATUS, 1): text("Burned")}),
                        ),
                    ],
                ),
                resource(
                    p,
                    &place(2),
                    "Marrow Ford",
                    "marrow-ford",
                    vec![
                        a_tile(
                            p,
                            &place(2),
                            KIND,
                            1,
                            None,
                            json!({node(p, KIND, 1): value(FORD)}),
                        ),
                        a_tile(
                            p,
                            &place(2),
                            GEOMETRY,
                            1,
                            None,
                            json!({node(p, GEOMETRY, 1): point(11.0, 51.0)}),
                        ),
                        a_tile(
                            p,
                            &place(2),
                            MARKERS,
                            1,
                            None,
                            json!({node(p, MARKERS, 1): point(11.0, 51.0)}),
                        ),
                        a_tile(
                            p,
                            &place(2),
                            STATUS,
                            1,
                            None,
                            json!({node(p, STATUS, 1): text("Open")}),
                        ),
                    ],
                ),
                resource(
                    p,
                    &place(3),
                    "Cael Tower",
                    "cael-tower",
                    vec![
                        a_tile(
                            p,
                            &place(3),
                            KIND,
                            1,
                            None,
                            json!({node(p, KIND, 1): value(TOWER)}),
                        ),
                        a_tile(
                            p,
                            &place(3),
                            TAGS,
                            1,
                            None,
                            json!({node(p, TAGS, 1): [value(FORTIFIED)]}),
                        ),
                    ],
                ),
            ],
        ),
    ]
}

/// The head: vocabulary, a text index over every string, the title cache,
/// and `status` promoted as a render field. `(head, graphs dir)`.
pub fn head() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| {
        let dir = scratch("structured-in");
        std::fs::create_dir_all(dir.join("graphs")).unwrap();
        for (g, v) in graphs() {
            std::fs::write(
                dir.join("graphs").join(format!("{g}.json")),
                serde_json::to_vec(&v).unwrap(),
            )
            .unwrap();
        }
        for (slug, rs) in resources() {
            let rdir = dir.join("resources").join(slug);
            std::fs::create_dir_all(&rdir).unwrap();
            std::fs::write(
                rdir.join("r.json"),
                serde_json::to_vec(&json!({"business_data": {"resources": rs}})).unwrap(),
            )
            .unwrap();
        }
        std::fs::create_dir_all(dir.join("vocabularies")).unwrap();
        std::fs::write(
            dir.join("vocabularies").join("vocab.json"),
            serde_json::to_vec(&skos()).unwrap(),
        )
        .unwrap();
        let out = scratch("structured-out");
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("ROS_MADAIR_EMIT_TEXT_FIELDS", "*");
        std::env::remove_var("ROS_MADAIR_EMIT_TEXT_INDEX");
        std::env::remove_var("ROS_MADAIR_EMIT_RENDER_CACHE");
        std::env::set_var("ROS_MADAIR_RENDER_FIELDS", "status");
        let result = ros_madair_emit::emit_parquet_with_progress(
            dir.to_str().unwrap(),
            out.to_str().unwrap(),
            "https://example.org/",
            &ros_madair_handlers::default_registry(),
            &HashMap::new(),
            None,
            None,
            None,
            &mut |_| std::ops::ControlFlow::Continue(()),
        );
        std::env::remove_var("ROS_MADAIR_EMIT_TEXT_FIELDS");
        std::env::remove_var("ROS_MADAIR_RENDER_FIELDS");
        result.expect("emit");
        (out, dir.join("graphs"))
    })
}
