// SPDX-License-Identifier: AGPL-3.0-or-later
//! A small world shaped like the Cairn models the long-session experiment
//! ran on (`bench/mcp-scene/long-session/RESULTS.md`): every model has a
//! single-valued `name` and a single-valued `description` string field, no
//! descriptor function (the name and description arrive rendered in the
//! data), and a Document `refers_to` other records through a LIST-valued
//! field group whose one entry holds a list of links.
//!
//! ```text
//! Document
//!   name         (single) string
//!   description  (single) string
//!   refers_to    (list)   resource-instance-list -> NPC, Document
//!   status       (single) string
//! NPC
//!   name         (single) string
//!   description  (single) string
//!   epithets     (list)   epithet string
//!   secret       (single) string            (cut by the player's tier)
//!   ties         (list)   tie_with -> NPC (one record), tie_kind string
//! ```
//!
//! | npc | name          | description               | secret             |
//! |-----|---------------|---------------------------|--------------------|
//! | 1   | Sister Alda   | A novice of the Chapter.  |                    |
//! | 2   | Hroth         | A raider with antlers.    | wears a real skull |
//! | 3   | Old Marta     |                           |                    |
//! | 4   | Brother Alder | The bell-keeper.          |                    |
//!
//! Document 1 "The Tally Stick" ("A notched stick."), refers to Old Marta.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::{json, Value};

use crate::fixture::{link, scratch, ENV_LOCK};

pub const G_DOC: &str = "f1000000-0000-4000-8000-0000000000a0";
pub const G_NPC: &str = "f2000000-0000-4000-8000-0000000000a0";

pub fn doc(n: u8) -> String {
    format!("81000000-0000-4000-8000-0000000000{n:02}")
}
pub fn npc(n: u8) -> String {
    format!("82000000-0000-4000-8000-0000000000{n:02}")
}

/// Nodegroup `n` of a model, and node `k` within it.
pub fn group(graph: &str, n: u8) -> String {
    format!("{}{n}00000-0000-4000-8000-00000000000a", &graph[..2])
}
pub fn node(graph: &str, n: u8, k: u8) -> String {
    format!("{}{n}{k}0000-0000-4000-8000-00000000000b", &graph[..2])
}

// Nodegroups of both models.
pub const NAME: u8 = 1;
pub const DESCRIPTION: u8 = 2;
// Document.
pub const REFERS_TO: u8 = 3;
pub const STATUS: u8 = 4;
// NPC.
pub const EPITHETS: u8 = 3;
pub const SECRET: u8 = 4;
pub const TIES: u8 = 5;

/// One field group: number, alias, cardinality, its fields `(alias, datatype, config)`.
struct Ng(
    u8,
    &'static str,
    &'static str,
    Vec<(&'static str, &'static str, Value)>,
);

fn model(graph: &str, name: &str, groups: Vec<Ng>) -> Value {
    let root_id = format!("{}f00000-0000-4000-8000-0000000000a1", &graph[..2]);
    let root = json!({"nodeid": root_id, "name": name, "alias": name.to_lowercase(), "datatype": "semantic",
                      "graph_id": graph, "istopnode": true});
    let (mut nodes, mut nodegroups, mut edges) = (vec![root.clone()], vec![], vec![]);
    for Ng(n, alias, cardinality, fields) in groups {
        let ng = group(graph, n);
        nodes.push(json!({"nodeid": ng, "nodegroup_id": ng, "name": alias, "alias": alias, "datatype": "semantic",
            "graph_id": graph, "istopnode": false, "is_collector": true, "isrequired": false, "issearchable": true,
            "exportable": false, "sortorder": 0, "config": {}}));
        nodegroups.push(
            json!({"nodegroupid": ng, "cardinality": cardinality, "parentnodegroup_id": null}),
        );
        edges.push(json!({"edgeid": format!("{alias}-up"), "domainnode_id": root_id, "rangenode_id": ng, "graph_id": graph}));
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
    let text = |alias: &'static str| vec![(alias, "string", json!({}))];
    vec![
        (
            G_DOC,
            model(
                G_DOC,
                "Document",
                vec![
                    Ng(NAME, "name_group", "1", text("name")),
                    Ng(DESCRIPTION, "description_group", "1", text("description")),
                    Ng(
                        REFERS_TO,
                        "refers_to_group",
                        "n",
                        vec![(
                            "refers_to",
                            "resource-instance-list",
                            json!({"graphs": [{"graphid": G_NPC}, {"graphid": G_DOC}]}),
                        )],
                    ),
                    Ng(STATUS, "status_group", "1", text("status")),
                ],
            ),
        ),
        (
            G_NPC,
            model(
                G_NPC,
                "NPC",
                vec![
                    Ng(NAME, "name_group", "1", text("name")),
                    Ng(DESCRIPTION, "description_group", "1", text("description")),
                    Ng(EPITHETS, "epithets", "n", text("epithet")),
                    Ng(SECRET, "secret_group", "1", text("secret")),
                    Ng(
                        TIES,
                        "ties",
                        "n",
                        vec![
                            (
                                "tie_with",
                                "resource-instance",
                                json!({"graphs": [{"graphid": G_NPC}]}),
                            ),
                            ("tie_kind", "string", json!({})),
                        ],
                    ),
                ],
            ),
        ),
    ]
}

fn text(t: &str) -> Value {
    json!({"en": {"value": t, "direction": "ltr"}})
}

/// A base tile id: `<group>10000-…-<record's last two digits>`.
pub fn tile(graph: &str, n: u8, record: &str) -> String {
    format!("{}{n}10000-0000-4000-8000-{}", &graph[..2], &record[24..])
}

fn a_tile(graph: &str, record: &str, n: u8, data: Value) -> Value {
    json!({"tileid": tile(graph, n, record), "nodegroup_id": group(graph, n), "parenttile_id": null,
           "resourceinstance_id": record, "sortorder": 0, "provisionaledits": null, "data": data})
}

fn resource(graph: &str, id: &str, name: &str, description: &str, mut tiles: Vec<Value>) -> Value {
    tiles.insert(
        0,
        a_tile(graph, id, NAME, json!({node(graph, NAME, 1): text(name)})),
    );
    if !description.is_empty() {
        tiles.insert(
            1,
            a_tile(
                graph,
                id,
                DESCRIPTION,
                json!({node(graph, DESCRIPTION, 1): text(description)}),
            ),
        );
    }
    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": graph, "name": name, "legacyid": null,
            "descriptors": {"en": {"name": name, "description": description, "map_popup": ""}}},
           "tiles": tiles})
}

pub fn resources() -> Vec<(&'static str, Vec<Value>)> {
    let (d, n) = (G_DOC, G_NPC);
    vec![
        (
            "npc",
            vec![
                resource(
                    n,
                    &npc(1),
                    "Sister Alda",
                    "A novice of the Chapter.",
                    vec![],
                ),
                resource(
                    n,
                    &npc(2),
                    "Hroth",
                    "A raider with antlers.",
                    vec![a_tile(
                        n,
                        &npc(2),
                        SECRET,
                        json!({node(n, SECRET, 1): text("wears a real skull")}),
                    )],
                ),
                resource(n, &npc(3), "Old Marta", "", vec![]),
                resource(n, &npc(4), "Brother Alder", "The bell-keeper.", vec![]),
            ],
        ),
        (
            "document",
            vec![resource(
                d,
                &doc(1),
                "The Tally Stick",
                "A notched stick.",
                vec![a_tile(
                    d,
                    &doc(1),
                    REFERS_TO,
                    json!({node(d, REFERS_TO, 1): link(&[npc(3)])}),
                )],
            )],
        ),
    ]
}

fn emit(tag: &str, tier: Option<ros_madair_emit::TierFilter>) -> (PathBuf, PathBuf) {
    let dir = scratch(&format!("{tag}-in"));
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
    let out = scratch(&format!("{tag}-out"));
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("ROS_MADAIR_EMIT_TEXT_FIELDS", "*");
    std::env::remove_var("ROS_MADAIR_EMIT_TEXT_INDEX");
    std::env::remove_var("ROS_MADAIR_EMIT_RENDER_CACHE");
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
    result.expect("emit");
    (out, dir.join("graphs"))
}

/// The whole world, with a text index over every string field and the
/// record names and descriptions. `(head, graphs dir)`.
pub fn full() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| emit("notes-world", None))
}

/// The same world as a player's tier: no `secret` of an NPC.
pub fn player() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| {
        let tier = ros_madair_emit::TierFilter {
            name: "player".into(),
            exclude_nodegroups: HashSet::from([group(G_NPC, SECRET)]),
            ..Default::default()
        };
        emit("notes-world-player", Some(tier))
    })
}
