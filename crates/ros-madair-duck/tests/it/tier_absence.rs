// SPDX-License-Identifier: AGPL-3.0-or-later
//! **RM's own absence check for a tiered head.** A tier protects by absence:
//! what it excludes must not be in the bytes it writes, by value, by name or by
//! id. This emits a corpus in which everything a tier excludes is marked with a
//! distinctive token, then searches EVERY byte of the tiered head — file and
//! directory names, raw bytes, every Parquet column decoded, column names and
//! footer metadata (`support/absence_scan.rs`) — for each token.
//!
//! The head is searched AS PUBLISHED: the emitter's output plus each remaining
//! model's graph, cut for the tier (`ros_madair_emit::tier_graph`), in
//! `graphs/<graphid>.json` — a publisher copies model files into a head, and a
//! reader needs them.
//!
//! The corpus (`Building` kept, `Person` kept, `Zqxmodel` excluded):
//!
//! ```text
//! Building
//!   open    (kept)      kind, owner -> Person | Zqxmodel, period [Periods], neighbour -> Building, built (edtf)
//!   secret  (EXCLUDED)  note, concept [Zqsecretcoll], list [Zqlistcoll], link -> Zqxmodel, geometry,
//!                       date (edtf, a value that cannot be indexed), when (edtf, indexed, approximate)
//!     child (under secret, NOT listed in the tier)  childval, date (edtf, cannot be indexed)
//!   descriptors: name, map popup and slug are templates over `secret`;
//!                description is a template over `open`
//!   cards + widgets for every nodegroup; a second function whose config names
//!   a `secret` node; `relatable_resource_model_ids` names Zqxmodel
//! ```
//!
//! What a tiered head is ALLOWED to say about what it excludes is the
//! [`ALLOWED`] table, and nothing else: the excluded nodegroup and model ids in
//! `manifest.json` (the reader refuses a query on them). The id of an excluded
//! model's record where a KEPT link field points at it used to be allowed; the
//! link cut removes that value, so the record's id is a sentinel like any
//! other (`XREC1`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_emit::{ClusterConfig, TextIndexConfig, TierFilter};
use ros_madair_handlers::default_registry;
use ros_madair_query::{ConceptOp, Expr, Measure, Query};
use serde_json::{json, Value};

use crate::absence_scan;
use crate::trust_fixture;

use crate::skos_fixture;

const G_BUILDING: &str = "b1000000-0000-4000-8000-000000000001";
const G_PERSON: &str = "b1000000-0000-4000-8000-000000000002";
const G_X: &str = "b1000000-0000-4000-8000-0000000000ee";
const ROOT_B: &str = "b1000000-0000-4000-8000-0000000000f1";
const ROOT_P: &str = "b1000000-0000-4000-8000-0000000000f2";
const ROOT_X: &str = "b1000000-0000-4000-8000-0000000000fe";

// Building, kept.
const NG_OPEN: &str = "b2000000-0000-4000-8000-0000000000a0";
const N_KIND: &str = "b2000000-0000-4000-8000-0000000000a1";
const N_OWNER: &str = "b2000000-0000-4000-8000-0000000000a2";
const N_PERIOD: &str = "b2000000-0000-4000-8000-0000000000a3";
const N_NEIGHBOUR: &str = "b2000000-0000-4000-8000-0000000000a4";
// A KEPT edtf field: what `manifest.date_coverage` looks like for a field the
// tier does not exclude (the control for the excluded ones below).
const N_BUILT: &str = "b2000000-0000-4000-8000-0000000000a5";
// Building, excluded by the tier.
const NG_SECRET: &str = "b2000000-0000-4000-8000-0000000000c0";
const N_SNOTE: &str = "b2000000-0000-4000-8000-0000000000c1";
const N_SCONCEPT: &str = "b2000000-0000-4000-8000-0000000000c2";
const N_SLIST: &str = "b2000000-0000-4000-8000-0000000000c3";
const N_SLINK: &str = "b2000000-0000-4000-8000-0000000000c4";
const N_SGEO: &str = "b2000000-0000-4000-8000-0000000000c5";
// Two edtf fields: one whose value cannot be indexed (it would be an EXAMPLE in
// `manifest.date_coverage` if it leaked), one whose value is indexed and
// marked approximate (it would be a row of the ordered store).
const N_SDATE: &str = "b2000000-0000-4000-8000-0000000000c6";
const N_SWHEN: &str = "b2000000-0000-4000-8000-0000000000c7";
// Building, a nodegroup UNDER the excluded one that the tier does not list.
const NG_CHILD: &str = "b2000000-0000-4000-8000-0000000000d0";
const N_CHILDVAL: &str = "b2000000-0000-4000-8000-0000000000d1";
const N_CHILDDATE: &str = "b2000000-0000-4000-8000-0000000000d2";
// Person (kept) and the excluded model.
const NG_PNAME: &str = "b2000000-0000-4000-8000-0000000000e0";
const N_PNAME: &str = "b2000000-0000-4000-8000-0000000000e1";
const NG_X: &str = "b2000000-0000-4000-8000-0000000000f0";
const N_XNAME: &str = "b2000000-0000-4000-8000-0000000000f1";
const N_XCONCEPT: &str = "b2000000-0000-4000-8000-0000000000f2";
const N_XDATE: &str = "b2000000-0000-4000-8000-0000000000f3";

const CARD_OPEN: &str = "b7000000-0000-4000-8000-0000000000a0";
const CARD_SECRET: &str = "b7000000-0000-4000-8000-0000000000c0";
const CARD_CHILD: &str = "b7000000-0000-4000-8000-0000000000d0";
const FN_DESCRIPTOR: &str = "60000000-0000-0000-0000-000000000001";
const FN_OTHER: &str = "b8000000-0000-4000-8000-000000000001";

const C_PERIODS: &str = "b3000000-0000-4000-8000-000000000001";
const C_SECRET: &str = "b3000000-0000-4000-8000-0000000000c1";
const C_SLIST: &str = "b3000000-0000-4000-8000-0000000000c2";
const C_X: &str = "b3000000-0000-4000-8000-0000000000ee";
const P_IRON: &str = "b4000000-0000-4000-8000-000000000001";
const SC1: &str = "b4000000-0000-4000-8000-0000000000c1";
const SL1: &str = "b4000000-0000-4000-8000-0000000000c2";
const XC1: &str = "b4000000-0000-4000-8000-0000000000ee";

const HALL: &str = "b5000000-0000-4000-8000-000000000001";
const BARN: &str = "b5000000-0000-4000-8000-000000000002";
const URSULA: &str = "b5000000-0000-4000-8000-000000000011";
const XREC1: &str = "b5000000-0000-4000-8000-0000000000e1"; // linked from the KEPT `owner`
const XREC2: &str = "b5000000-0000-4000-8000-0000000000e2"; // linked from `secret` only
                                                            // A record whose model has NO graph in the input: nothing can judge it against
                                                            // a tier. Linked from the KEPT `owner`.
const G_GHOST: &str = "b1000000-0000-4000-8000-0000000000dd";
const GHOST: &str = "b5000000-0000-4000-8000-0000000000d1";
const T_SECRET_HALL: &str = "b6000000-0000-4000-8000-0000000000c1";

/// Everything the tier excludes, as `(what it is, token)`. Tokens are single
/// lower-case words or whole ids (see `absence_scan`).
const SENTINELS: &[(&str, &str)] = &[
    // --- an excluded FIELD of a kept model ---
    ("excluded field: a string value", "zqsecretvalue"),
    ("excluded field: geometry coordinate", "12.345678"),
    ("excluded field: node name", "zqnodename"),
    ("excluded field: node alias", "zqnodealias"),
    ("excluded field: node description", "zqnodedesc"),
    ("excluded field: card name", "zqcardname"),
    ("excluded field: card help text", "zqcardhelp"),
    ("excluded field: widget label", "zqwidgetlabel"),
    ("excluded field: other function's config", "zqfnconfig"),
    ("excluded field: nodegroup id", NG_SECRET),
    ("excluded field: node id (string)", N_SNOTE),
    ("excluded field: node id (concept)", N_SCONCEPT),
    ("excluded field: node id (list)", N_SLIST),
    ("excluded field: node id (link)", N_SLINK),
    ("excluded field: node id (geometry)", N_SGEO),
    ("excluded field: card id", CARD_SECRET),
    ("excluded field: a tile id", T_SECRET_HALL),
    ("excluded field: record linked only through it", XREC2),
    // --- dates of an excluded field (format 8: the ordered store and the
    //     manifest's `date_coverage`, which carries example VALUES) ---
    ("excluded field: node id (edtf, unindexable value)", N_SDATE),
    ("excluded field: node id (edtf, indexed value)", N_SWHEN),
    (
        "excluded field: an edtf value that cannot be indexed",
        "[1776,1777]",
    ),
    (
        "excluded field: an indexed edtf value, as written",
        "1066-10-14",
    ),
    (
        "excluded field: that value's day number (q_lo / q_hi)",
        "-329893",
    ),
    // --- vocabulary only excluded fields declare ---
    ("rdmCollection of an excluded field: id", C_SECRET),
    ("rdmCollection of an excluded field: name", "zqsecretcoll"),
    ("rdmCollection of an excluded field: concept id", SC1),
    (
        "rdmCollection of an excluded field: concept label",
        "zqsecretconcept",
    ),
    (
        "rdmCollection of an excluded field: alt label",
        "zqsecretalt",
    ),
    (
        "rdmCollection of an excluded field: scope note",
        "zqsecretscope",
    ),
    ("controlledList of an excluded field: id", C_SLIST),
    ("controlledList of an excluded field: name", "zqlistcoll"),
    ("controlledList of an excluded field: concept id", SL1),
    (
        "controlledList of an excluded field: concept label",
        "zqlistconcept",
    ),
    // --- descriptors rendered from an excluded field ---
    ("descriptor over an excluded field: name", "zqdescname"),
    (
        "descriptor over an excluded field: map popup",
        "zqdescpopup",
    ),
    ("descriptor over an excluded field: slug", "zqdescslug"),
    (
        "descriptor point (the only geometry is excluded)",
        "23.456789",
    ),
    // --- a nodegroup UNDER an excluded one ---
    ("under an excluded nodegroup: nodegroup id", NG_CHILD),
    ("under an excluded nodegroup: node id", N_CHILDVAL),
    ("under an excluded nodegroup: node alias", "zqchildalias"),
    ("under an excluded nodegroup: value", "zqchildvalue"),
    ("under an excluded nodegroup: card id", CARD_CHILD),
    ("under an excluded nodegroup: node id (edtf)", N_CHILDDATE),
    (
        "under an excluded nodegroup: an edtf value that cannot be indexed",
        "[1492,1493]",
    ),
    // --- an excluded MODEL ---
    ("excluded model: graph id", G_X),
    ("excluded model: name", "zqxmodel"),
    ("excluded model: root node id", ROOT_X),
    ("excluded model: nodegroup id", NG_X),
    ("excluded model: node id", N_XNAME),
    ("excluded model: node id (concept)", N_XCONCEPT),
    ("excluded model: node alias", "zqxalias"),
    ("excluded model: node name", "zqxnodename"),
    ("excluded model: collection id", C_X),
    ("excluded model: collection name", "zqxcoll"),
    ("excluded model: concept id", XC1),
    ("excluded model: concept label", "zqxconcept"),
    ("excluded model: record title", "zqxrecord"),
    ("excluded model: record value", "zqxvalue"),
    ("excluded model: record linked from a KEPT field", XREC1),
    ("excluded model: node id (edtf)", N_XDATE),
    (
        "excluded model: an edtf value that cannot be indexed",
        "[1215,1216]",
    ),
    // --- a model the emitter was given no graph for ---
    (
        "record of a model with no graph: title (as a link target)",
        "zqghost",
    ),
];

/// What a tiered head may still say about what it excludes: `(token, file)`,
/// where `file` is a file name or the stem of a store (`tiles_<graph>` is the
/// one file, or the directory of its partitions). Anything outside this table
/// fails the test.
fn allowed() -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    let mut allow = |token: &str, file: String| {
        out.insert((token.to_ascii_lowercase(), file));
    };
    // The head's own declaration of its scope: ids, which the reader needs to
    // refuse a query on an excluded field.
    allow(NG_SECRET, "manifest.json".into());
    allow(NG_CHILD, "manifest.json".into());
    allow(G_X, "manifest.json".into());
    // Nothing else. In particular NOT the id of an excluded model's record
    // under a kept link field (`owner` -> XREC1): that value is cut.
    out
}

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-tierabsence-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[allow(clippy::too_many_arguments)]
fn node(g: &str, id: &str, ng: &str, name: &str, alias: &str, dt: &str, config: Value) -> Value {
    json!({"nodeid": id, "nodegroup_id": ng, "name": name, "alias": alias, "datatype": dt,
           "description": format!("{} description", alias.replace("alias", "desc")),
           "graph_id": g, "istopnode": false, "is_collector": id == ng, "isrequired": false,
           "issearchable": true, "exportable": false, "sortorder": 0, "config": config})
}

fn edges(g: &str, pairs: &[(&str, &str)]) -> Vec<Value> {
    pairs
        .iter()
        .enumerate()
        .map(|(n, (from, to))| {
            json!({"edgeid": format!("{}-e{n}", &g[..8]), "domainnode_id": from,
                   "rangenode_id": to, "graph_id": g})
        })
        .collect()
}

fn building_graph() -> Value {
    let g = G_BUILDING;
    let root = json!({"nodeid": ROOT_B, "name": "Building", "alias": "building",
                      "datatype": "semantic", "graph_id": g, "istopnode": true});
    let card = |id: &str, ng: &str, name: &str, help: &str| {
        json!({"active": true, "cardid": id, "component_id": "b9000000-0000-4000-8000-000000000001",
               "config": {}, "constraints": [], "graph_id": g, "helpenabled": false,
               "helptext": {"en": help}, "helptitle": {"en": ""}, "instructions": {"en": ""},
               "name": {"en": name}, "nodegroup_id": ng, "sortorder": 0, "visible": true})
    };
    let widget = |n: usize, card: &str, node: &str, label: &str| {
        json!({"card_id": card, "config": {"label": label}, "id": format!("b9100000-0000-4000-8000-{n:012x}"),
               "label": {"en": label}, "node_id": node, "sortorder": n, "visible": true,
               "widget_id": "b9200000-0000-4000-8000-000000000001"})
    };
    json!({"graph": [{
        "graphid": g, "name": "Building", "root": root.clone(),
        "relatable_resource_model_ids": [G_PERSON, G_X],
        "nodes": [root,
            node(g, NG_OPEN, NG_OPEN, "Open", "open", "semantic", json!({})),
            node(g, N_KIND, NG_OPEN, "Kind", "kind", "string", json!({})),
            node(g, N_OWNER, NG_OPEN, "Owner", "owner", "resource-instance",
                 json!({"graphs": [{"graphid": G_PERSON, "name": "Person"},
                                   {"graphid": G_X, "name": "Zqxmodel Name"}]})),
            node(g, N_PERIOD, NG_OPEN, "Period", "period", "concept",
                 json!({"rdmCollection": C_PERIODS})),
            node(g, N_NEIGHBOUR, NG_OPEN, "Neighbour", "neighbour", "resource-instance",
                 json!({"graphs": [{"graphid": g, "name": "Building"}]})),
            node(g, N_BUILT, NG_OPEN, "Built", "built", "edtf", json!({})),
            node(g, NG_SECRET, NG_SECRET, "Zqnodename Group", "zqnodealias_group", "semantic", json!({})),
            node(g, N_SNOTE, NG_SECRET, "Zqnodename Note", "zqnodealias_note", "string", json!({})),
            node(g, N_SCONCEPT, NG_SECRET, "Zqnodename Concept", "zqnodealias_concept", "concept",
                 json!({"rdmCollection": C_SECRET})),
            node(g, N_SLIST, NG_SECRET, "Zqnodename List", "zqnodealias_list", "concept",
                 json!({"controlledList": C_SLIST})),
            node(g, N_SLINK, NG_SECRET, "Zqnodename Link", "zqnodealias_link", "resource-instance",
                 json!({"graphs": [{"graphid": G_X, "name": "Zqxmodel Name"}]})),
            node(g, N_SGEO, NG_SECRET, "Zqnodename Spot", "zqnodealias_spot",
                 "geojson-feature-collection", json!({})),
            node(g, N_SDATE, NG_SECRET, "Zqnodename Date", "zqnodealias_date", "edtf", json!({})),
            node(g, N_SWHEN, NG_SECRET, "Zqnodename When", "zqnodealias_when", "edtf", json!({})),
            node(g, NG_CHILD, NG_CHILD, "Zqchildalias Group", "zqchildalias_group", "semantic", json!({})),
            node(g, N_CHILDVAL, NG_CHILD, "Zqchildalias Value", "zqchildalias_value", "string", json!({})),
            node(g, N_CHILDDATE, NG_CHILD, "Zqchildalias Date", "zqchildalias_date", "edtf", json!({}))],
        "nodegroups": [
            {"nodegroupid": NG_OPEN, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_SECRET, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_CHILD, "cardinality": "n", "parentnodegroup_id": NG_SECRET}],
        "edges": edges(g, &[
            (ROOT_B, NG_OPEN), (NG_OPEN, N_KIND), (NG_OPEN, N_OWNER), (NG_OPEN, N_PERIOD),
            (NG_OPEN, N_NEIGHBOUR),
            (ROOT_B, NG_SECRET), (NG_SECRET, N_SNOTE), (NG_SECRET, N_SCONCEPT),
            (NG_SECRET, N_SLIST), (NG_SECRET, N_SLINK), (NG_SECRET, N_SGEO),
            (NG_SECRET, NG_CHILD), (NG_CHILD, N_CHILDVAL),
            // Appended, so the edge ids above are as they were.
            (NG_OPEN, N_BUILT), (NG_SECRET, N_SDATE), (NG_SECRET, N_SWHEN), (NG_CHILD, N_CHILDDATE)]),
        "cards": [
            card(CARD_OPEN, NG_OPEN, "Open", "what anyone may see"),
            card(CARD_SECRET, NG_SECRET, "Zqcardname Secret", "zqcardhelp text"),
            card(CARD_CHILD, NG_CHILD, "Zqcardname Child", "zqcardhelp text")],
        "cards_x_nodes_x_widgets": [
            widget(1, CARD_OPEN, N_KIND, "Kind"),
            widget(2, CARD_SECRET, N_SNOTE, "Zqwidgetlabel Note"),
            widget(3, CARD_SECRET, N_SCONCEPT, "Zqwidgetlabel Concept"),
            widget(4, CARD_CHILD, N_CHILDVAL, "Zqwidgetlabel Child")],
        "functions_x_graphs": [
            {"id": "b8100000-0000-4000-8000-000000000001", "function_id": FN_DESCRIPTOR, "graph_id": g,
             "config": {"descriptor_types": {
                 "name": {"nodegroup_id": NG_SECRET, "string_template": "<Zqnodename Note>"},
                 "description": {"nodegroup_id": NG_OPEN, "string_template": "<Kind>"},
                 "map_popup": {"nodegroup_id": NG_SECRET, "string_template": "<Zqnodename Note> popup"},
                 "slug": {"nodegroup_id": NG_SECRET, "string_template": "<Zqnodename Note>"}}}},
            {"id": "b8100000-0000-4000-8000-000000000002", "function_id": FN_OTHER, "graph_id": g,
             "config": {"triggering_nodegroups": [NG_SECRET], "zqfnconfig_target": N_SNOTE}}],
    }]})
}

fn person_graph() -> Value {
    let g = G_PERSON;
    let root = json!({"nodeid": ROOT_P, "name": "Person", "alias": "person",
                      "datatype": "semantic", "graph_id": g, "istopnode": true});
    json!({"graph": [{
        "graphid": g, "name": "Person", "root": root.clone(),
        "nodes": [root,
            node(g, NG_PNAME, NG_PNAME, "Names", "names", "semantic", json!({})),
            node(g, N_PNAME, NG_PNAME, "Pname", "pname", "string", json!({}))],
        "nodegroups": [{"nodegroupid": NG_PNAME, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": edges(g, &[(ROOT_P, NG_PNAME), (NG_PNAME, N_PNAME)]),
    }]})
}

fn x_graph() -> Value {
    let g = G_X;
    let root = json!({"nodeid": ROOT_X, "name": "Zqxmodel Name", "alias": "zqxalias_root",
                      "datatype": "semantic", "graph_id": g, "istopnode": true});
    json!({"graph": [{
        "graphid": g, "name": "Zqxmodel Name", "root": root.clone(),
        "nodes": [root,
            node(g, NG_X, NG_X, "Zqxnodename Group", "zqxalias_group", "semantic", json!({})),
            node(g, N_XNAME, NG_X, "Zqxnodename Name", "zqxalias_name", "string", json!({})),
            node(g, N_XCONCEPT, NG_X, "Zqxnodename Concept", "zqxalias_concept", "concept",
                 json!({"rdmCollection": C_X})),
            node(g, N_XDATE, NG_X, "Zqxnodename Date", "zqxalias_date", "edtf", json!({}))],
        "nodegroups": [{"nodegroupid": NG_X, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": edges(g, &[(ROOT_X, NG_X), (NG_X, N_XNAME), (NG_X, N_XCONCEPT), (NG_X, N_XDATE)]),
    }]})
}

/// `(file stem, graph id, document)` of every model.
fn graphs() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        ("building", G_BUILDING, building_graph()),
        ("person", G_PERSON, person_graph()),
        ("zqxmodel", G_X, x_graph()),
    ]
}

fn text(s: &str) -> Value {
    json!({"en": {"value": s, "direction": "ltr"}})
}
fn link(ids: &[&str]) -> Value {
    Value::Array(ids.iter().map(|id| json!({"resourceId": id})).collect())
}

fn resource(
    g: &str,
    id: &str,
    descriptors: Value,
    tiles: Vec<(String, &str, Option<&str>, Value)>,
) -> Value {
    let tiles: Vec<Value> = tiles
        .into_iter()
        .map(|(tileid, ng, parent, data)| {
            json!({"tileid": tileid, "nodegroup_id": ng, "parenttile_id": parent,
                   "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null,
                   "data": data})
        })
        .collect();
    // The slug and the point have no language: they sit beside the language
    // entries, not inside one (alizarin reads them nowhere else).
    let name = descriptors["name"].clone();
    let mut by_language = descriptors;
    let mut all = serde_json::Map::new();
    if let Some(entry) = by_language.as_object_mut() {
        for key in ["slug", "point"] {
            if let Some(v) = entry.remove(key) {
                all.insert(key.to_string(), v);
            }
        }
    }
    all.insert("en".to_string(), by_language);
    json!({
        "resourceinstance": {"resourceinstanceid": id, "graph_id": g,
            "name": name, "legacyid": null,
            "descriptors": Value::Object(all)},
        "tiles": tiles,
    })
}

fn write_corpus(dir: &Path) {
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    for (stem, _, doc) in graphs() {
        std::fs::write(
            dir.join("graphs").join(format!("{stem}.json")),
            serde_json::to_vec(&doc).unwrap(),
        )
        .unwrap();
    }
    let cdir = dir.join("reference_data").join("collections");
    std::fs::create_dir_all(&cdir).unwrap();
    for (coll, name, concept, label, alt, note) in [
        (
            C_PERIODS,
            "Periods",
            P_IRON,
            "Iron Age",
            "Ferrous",
            "after bronze",
        ),
        (
            C_SECRET,
            "Zqsecretcoll Name",
            SC1,
            "Zqsecretconcept Label",
            "zqsecretalt",
            "zqsecretscope note",
        ),
        (
            C_SLIST,
            "Zqlistcoll Name",
            SL1,
            "Zqlistconcept Label",
            "",
            "",
        ),
        (C_X, "Zqxcoll Name", XC1, "Zqxconcept Label", "", ""),
    ] {
        let mut c = json!({"id": concept, "prefLabel": {"en": label}, "broader": []});
        if !alt.is_empty() {
            c["altLabels"] = json!({"en": [alt]});
            c["scopeNote"] = json!({"en": note});
        }
        std::fs::write(
            cdir.join(format!("{coll}.json")),
            serde_json::to_vec(&skos_fixture::skos_collection(
                &json!({"id": coll, "name": name, "concepts": [c]}),
            ))
            .unwrap(),
        )
        .unwrap();
    }

    let tid = |n: usize| format!("b6000000-0000-4000-8000-{n:012x}");
    let spot = json!({"type": "FeatureCollection", "features": [
        {"type": "Feature", "properties": {},
         "geometry": {"type": "Point", "coordinates": [12.345678, 45.678912]}}]});
    let building = |id: &str, tag: &str, kind: &str, open: Value, secret_tile: String| {
        resource(
            G_BUILDING,
            id,
            json!({"name": format!("Zqdescname {tag}"), "description": kind,
                   "map_popup": format!("Zqdescpopup {tag}"),
                   "slug": format!("zqdescslug-{}", tag.to_lowercase()),
                   "point": r#"{"type":"Point","coordinates":[23.456789,34.567891]}"#}),
            vec![
                (tid(id.len() + tag.len()), NG_OPEN, None, open),
                (
                    secret_tile.clone(),
                    NG_SECRET,
                    None,
                    json!({N_SNOTE: text(&format!("Zqsecretvalue {tag}")), N_SCONCEPT: SC1,
                        N_SLIST: SL1, N_SLINK: link(&[XREC2]), N_SGEO: spot.clone(),
                        N_SDATE: "[1776,1777]", N_SWHEN: "1066-10-14~"}),
                ),
                (
                    format!("{}9", &secret_tile[..35]),
                    NG_CHILD,
                    Some(T_SECRET_HALL),
                    json!({N_CHILDVAL: text("zqchildvalue"), N_CHILDDATE: "[1492,1493]"}),
                ),
            ],
        )
    };
    let plain = |g: &str, id: &str, name: &str, ng: &str, data: Value| {
        resource(
            g,
            id,
            json!({"name": name, "description": "", "map_popup": ""}),
            vec![(
                format!("b6100000-0000-4000-8000-{}", &id[24..]),
                ng,
                None,
                data,
            )],
        )
    };
    let resources = json!([
        building(
            HALL,
            "Hall",
            "granary",
            json!({N_KIND: text("granary"), N_OWNER: link(&[XREC1, URSULA, GHOST]), N_PERIOD: P_IRON,
                        N_BUILT: "1850~"}),
            T_SECRET_HALL.to_string()
        ),
        // The barn's KEPT `neighbour` link points at the hall: the hall's title
        // is what the link cache and the render summary would carry.
        building(
            BARN,
            "Barn",
            "byre",
            json!({N_KIND: text("byre"), N_NEIGHBOUR: link(&[HALL]), N_BUILT: "[1900,1901]"}),
            "b6000000-0000-4000-8000-0000000000c2".to_string()
        ),
        plain(
            G_PERSON,
            URSULA,
            "Ursula Yarrow",
            NG_PNAME,
            json!({N_PNAME: text("Ursula Yarrow")})
        ),
        plain(
            G_X,
            XREC1,
            "Zqxrecord One",
            NG_X,
            json!({N_XNAME: text("zqxvalue one"), N_XCONCEPT: XC1, N_XDATE: "[1215,1216]"})
        ),
        plain(
            G_X,
            XREC2,
            "Zqxrecord Two",
            NG_X,
            json!({N_XNAME: text("zqxvalue two"), N_XCONCEPT: XC1, N_XDATE: "1215?"})
        ),
        plain(
            G_GHOST,
            GHOST,
            "Zqghost Title",
            NG_PNAME,
            json!({N_PNAME: text("unjudged")})
        ),
    ]);
    let rdir = dir.join("resources").join("all");
    std::fs::create_dir_all(&rdir).unwrap();
    std::fs::write(
        rdir.join("all.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": resources}})).unwrap(),
    )
    .unwrap();
}

fn tier() -> TierFilter {
    TierFilter {
        name: "public".into(),
        exclude_nodegroups: HashSet::from([NG_SECRET.to_string()]),
        exclude_models: HashSet::from([G_X.to_string()]),
        include_resources: None,
    }
}

/// The graph of one model as a publisher puts it into a head: cut for the tier.
/// `None` = the model is not published in this head.
fn published_graph(doc: &Value, tier: Option<&TierFilter>) -> Option<Value> {
    match tier {
        Some(t) => ros_madair_emit::tier_graph(doc, t).expect("the graph can be cut"),
        None => Some(doc.clone()),
    }
}

/// Emit the corpus (text index over every string, a render field on an excluded
/// node, the nodegroup-interval sidecar) and publish the graphs into the head.
fn head(tag: &str, tier: Option<&TierFilter>, partitioned: bool) -> PathBuf {
    let input = scratch(&format!("{tag}-in"));
    write_corpus(&input);
    INPUTS
        .lock()
        .unwrap()
        .insert(tag.to_string(), input.clone());
    let out = scratch(&format!("{tag}-out"));
    let cfg = ClusterConfig {
        render_fields: vec![
            "kind".into(),
            "zqnodealias_note".into(),
            "zqchildalias_value".into(),
        ],
        nodegroup_hierarchical_order: true,
        partition_by_nodegroup: partitioned,
        text: Some(TextIndexConfig {
            all_string_nodes: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let by_graph: HashMap<String, ClusterConfig> = [G_BUILDING, G_PERSON, G_X]
        .iter()
        .map(|g| (g.to_string(), cfg.clone()))
        .collect();
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &by_graph,
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
    std::fs::create_dir_all(out.join("graphs")).unwrap();
    for (_, id, doc) in graphs() {
        if let Some(cut) = published_graph(&doc, tier) {
            std::fs::write(
                out.join("graphs").join(format!("{id}.json")),
                serde_json::to_vec(&cut).unwrap(),
            )
            .unwrap();
        }
    }
    out
}

/// The emit input directory of the head built under `tag` (see [`head`]).
fn input_of(tag: &str) -> PathBuf {
    INPUTS
        .lock()
        .unwrap()
        .get(tag)
        .cloned()
        .unwrap_or_else(|| panic!("no head was built under {tag:?}"))
}

/// Where [`head`] put each tag's emit input: scratch directories are unique
/// per call, so the path cannot be recomputed from the tag.
static INPUTS: std::sync::Mutex<std::collections::BTreeMap<String, PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Add `terms_vectors.parquet` to an emitted head the way the CLI's
/// `vectors <head> --data <input>` does, with the model-free supplier. `data`
/// is the FULL emit input (every graph, excluded ones included): what the head
/// may be given vectors for must come from the head's own manifest and labels
/// file, not from what the input offers.
fn add_vectors(head: &Path, data: &Path) {
    let embedder = ros_madair_format::term_vectors::HashingEmbedder::new("toy-model", 16);
    ros_madair_emit::vectors::add_term_vectors(head, Some(data), &embedder).expect("vectors");
    assert!(head.join(ros_madair_emit::TERM_VECTORS_FILE).is_file());
}

/// Every STRING the tier excludes that the vector file would hold a key for if
/// it were embedded, exactly as the emitter forms it: an excluded model's name
/// and slug words; the name, alias-as-words and description of every node of
/// an excluded model, an excluded nodegroup or a nodegroup below one; and the
/// vocabulary only excluded fields declare. `(what, string)`.
fn excluded_strings() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (_, id, doc) in graphs() {
        let g = &doc["graph"][0];
        let whole = id == G_X;
        if whole {
            let name = g["name"].as_str().unwrap();
            out.push(("excluded model: name".into(), name.to_string()));
            out.push(("excluded model: slug words".into(), name.to_lowercase()));
        }
        for n in g["nodes"].as_array().unwrap() {
            let ng = n["nodegroup_id"].as_str().unwrap_or_default();
            if !(whole || ng == NG_SECRET || ng == NG_CHILD) {
                continue;
            }
            let of = if whole {
                "excluded model"
            } else {
                "excluded field"
            };
            out.push((
                format!("{of}: node name"),
                n["name"].as_str().unwrap().to_string(),
            ));
            out.push((
                format!("{of}: node alias as words"),
                n["alias"].as_str().unwrap().replace('_', " "),
            ));
            if let Some(d) = n["description"].as_str() {
                out.push((format!("{of}: node description"), d.to_string()));
            }
        }
    }
    for (what, text) in [
        ("collection name", "Zqsecretcoll Name"),
        ("concept label", "Zqsecretconcept Label"),
        ("alt label", "zqsecretalt"),
        ("scope note", "zqsecretscope note"),
        ("collection name", "Zqlistcoll Name"),
        ("concept label", "Zqlistconcept Label"),
        ("collection name", "Zqxcoll Name"),
        ("concept label", "Zqxconcept Label"),
    ] {
        out.push((format!("excluded vocabulary: {what}"), text.to_string()));
    }
    out
}

/// The vector file stores a HASH of each string, not the string, so the token
/// scan cannot see it. This looks for the key of every excluded string
/// instead, anywhere in the head.
fn check_no_vector_of_an_excluded_string(full: &Path, tiered: &Path) {
    use ros_madair_format::term_vectors::term_key;
    let strings = excluded_strings();
    let keys: Vec<String> = strings.iter().map(|s| term_key(&s.1)).collect();
    let key_refs: Vec<&str> = keys.iter().map(String::as_str).collect();
    let what = |key: &str| -> String {
        let i = keys.iter().position(|k| k == key).unwrap();
        format!("{} {:?}", strings[i].0, strings[i].1)
    };
    // Control: the untiered head has a vector for every one of them, and the
    // tiered head for what it keeps.
    let in_full = absence_scan::scan(full, &key_refs);
    let unseen: Vec<String> = keys
        .iter()
        .filter(|k| !in_full.contains_key(*k))
        .map(|k| what(k))
        .collect();
    assert!(
        unseen.is_empty(),
        "control: no vector in the untiered head for {unseen:?}"
    );
    let kept: Vec<String> = ["Building", "Kind", "kind", "Periods", "Iron Age", "Person"]
        .iter()
        .map(|s| term_key(s))
        .collect();
    let kept_refs: Vec<&str> = kept.iter().map(String::as_str).collect();
    assert_eq!(
        absence_scan::scan(tiered, &kept_refs).len(),
        kept.len(),
        "kept strings have vectors"
    );

    let hits = absence_scan::scan(tiered, &key_refs);
    assert!(
        hits.is_empty(),
        "the tiered head holds vectors of strings it excludes:\n{}",
        absence_scan::table(&hits, &what)
    );
}

fn describe(token: &str) -> String {
    SENTINELS
        .iter()
        .find(|s| s.1.eq_ignore_ascii_case(token))
        .map(|s| s.0.to_string())
        .unwrap_or_default()
}

fn tokens() -> Vec<&'static str> {
    SENTINELS.iter().map(|s| s.1).collect()
}

/// The inventory: every sentinel, everywhere in the tiered head as published.
fn check_absent(tag: &str, partitioned: bool) {
    // Control: the scan finds every sentinel in the UNTIERED head.
    let full = head(&format!("{tag}-full"), None, partitioned);
    let in_full = absence_scan::scan(&full, &tokens());
    let unseen: Vec<&str> = tokens()
        .into_iter()
        .filter(|t| !in_full.contains_key(&t.to_ascii_lowercase()))
        .collect();
    assert!(
        unseen.is_empty(),
        "control: not found in the untiered head: {unseen:?}"
    );

    let tiered = head(&format!("{tag}-tiered"), Some(&tier()), partitioned);
    // Both heads get term vectors, the tiered one from the FULL input.
    add_vectors(&full, &input_of(&format!("{tag}-full")));
    add_vectors(&tiered, &input_of(&format!("{tag}-full")));
    check_no_vector_of_an_excluded_string(&full, &tiered);
    let hits = absence_scan::scan(&tiered, &tokens());
    let allowed = allowed();
    let permits = |token: &str, file: &str| -> Option<&(String, String)> {
        allowed.iter().find(|(t, stem)| {
            t == token
                && (file == stem
                    || file
                        .strip_prefix(stem.as_str())
                        .is_some_and(|rest| rest == ".parquet" || rest.starts_with('/')))
        })
    };
    let used: BTreeSet<&(String, String)> = hits
        .iter()
        .flat_map(|(t, places)| places.iter().filter_map(|p| permits(t, &p.file)))
        .collect();
    let leaks: absence_scan::Hits = hits
        .iter()
        .map(|(t, places)| {
            let places: BTreeSet<_> = places
                .iter()
                .filter(|p| permits(t, &p.file).is_none())
                .cloned()
                .collect();
            (t.clone(), places)
        })
        .filter(|(_, places)| !places.is_empty())
        .collect();
    assert!(
        leaks.is_empty(),
        "the tiered head names what it excludes ({} places):\n{}",
        leaks.values().map(BTreeSet::len).sum::<usize>(),
        absence_scan::table(&leaks, &describe)
    );
    // The allowed residuals are all still there: this table is a statement of
    // what the head says, not a ceiling.
    let gone: Vec<_> = allowed.iter().filter(|a| !used.contains(a)).collect();
    assert!(
        gone.is_empty(),
        "allowed but no longer present (tighten the table): {gone:?}"
    );
}

#[test]
fn a_tiered_head_names_nothing_it_excludes() {
    check_absent("flat", false);
}

/// The same with tiles partitioned by nodegroup: the partition directories are
/// named after nodegroup ids.
#[test]
fn a_partitioned_tiered_head_names_nothing_it_excludes() {
    check_absent("part", true);
}

fn column(head: &Path, file: &str, col: &str) -> Vec<Option<String>> {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!(
            "SELECT CAST({col} AS VARCHAR) FROM read_parquet('{}') ORDER BY resource_id",
            head.join(file).display()
        ))
        .unwrap();
    st.query_map([], |r| r.get::<_, Option<String>>(0))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

/// The descriptor rule: a descriptor whose template (in the model's descriptor
/// function) draws on an excluded nodegroup is DROPPED, not re-rendered; one
/// over kept fields stays. The supplied `point` is dropped when the tier
/// excludes a geometry of the model.
/// The node ids a head's text stores say they index (`rm.text.fields`).
fn text_fields(head: &Path) -> BTreeSet<String> {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let mut stmt = conn
        .prepare(&format!(
            "SELECT decode(value) FROM parquet_kv_metadata('{}/text_*.parquet') \
             WHERE decode(key) = 'rm.text.fields'",
            head.display()
        ))
        .unwrap();
    let lists: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(!lists.is_empty(), "the text stores carry rm.text.fields");
    lists
        .iter()
        .flat_map(|json| serde_json::from_str::<Vec<String>>(json).unwrap())
        .collect()
}

/// The text stores' footer lists the fields they index BY NODE ID. Under a tier
/// it must list the kept string fields and none of the excluded ones — neither
/// a field of an excluded nodegroup nor one of a nodegroup below it. (The
/// sentinel scan covers these ids too; this says where they would have been.)
#[test]
fn a_tiered_text_store_does_not_list_an_excluded_field_as_indexed() {
    let full = text_fields(&head("fields-full", None, false));
    for id in [N_KIND, N_SNOTE, N_CHILDVAL] {
        assert!(
            full.contains(id),
            "control: the untiered head indexes {id}: {full:?}"
        );
    }
    let tiered = text_fields(&head("fields-tiered", Some(&tier()), false));
    assert!(
        tiered.contains(N_KIND),
        "a kept string field is listed: {tiered:?}"
    );
    for id in [N_SNOTE, N_CHILDVAL] {
        assert!(
            !tiered.contains(id),
            "an excluded field's node id is listed: {tiered:?}"
        );
    }
}

#[test]
fn a_descriptor_over_an_excluded_field_is_dropped_and_others_kept() {
    let tiered = head("desc-tiered", Some(&tier()), false);
    let full = head("desc-full", None, false);
    let resources = format!("resources_{G_BUILDING}.parquet");
    // HALL, BARN in id order.
    assert_eq!(
        column(&full, &resources, "descriptor"),
        vec![
            Some("Zqdescname Hall".into()),
            Some("Zqdescname Barn".into())
        ]
    );
    assert_eq!(column(&tiered, &resources, "descriptor"), vec![None, None]);
    assert_eq!(
        column(&tiered, &resources, "descriptor_description"),
        vec![Some("granary".into()), Some("byre".into())],
        "the description is a template over a kept nodegroup"
    );
    assert_eq!(
        column(&tiered, &resources, "geo_descriptor"),
        vec![None, None]
    );
    assert!(column(&full, &resources, "geo_descriptor")[0]
        .as_deref()
        .unwrap()
        .contains("23.456789"));
    // A model with no descriptor function keeps what it was given.
    assert_eq!(
        column(
            &tiered,
            &format!("resources_{G_PERSON}.parquet"),
            "descriptor"
        ),
        vec![Some("Ursula Yarrow".into())]
    );
}

fn load(doc: &Value) -> StaticGraph {
    StaticGraph::from_json_string(&doc.to_string()).expect("graph loads in alizarin-core")
}

fn query(w: Expr) -> Query {
    Query {
        model: G_BUILDING.into(),
        r#where: Some(w),
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}

/// The cut graph is still a model: it loads in alizarin-core, the compiler and
/// the reader answer on its kept fields, hydration renders them, and the
/// excluded fields are simply not fields of it.
#[test]
fn the_cut_graph_loads_and_the_reader_answers_on_it() {
    let tiered = head("graph-tiered", Some(&tier()), false);
    let t = tier();
    assert!(
        published_graph(&x_graph(), Some(&t)).is_none(),
        "an excluded model has no graph"
    );
    let cut = published_graph(&building_graph(), Some(&t)).expect("a kept model");
    let graph = load(&cut);

    let aliases: BTreeSet<&str> = graph
        .nodes_slice()
        .iter()
        .filter_map(|n| n.alias.as_deref())
        .collect();
    assert_eq!(
        aliases,
        BTreeSet::from([
            "building",
            "open",
            "kind",
            "owner",
            "period",
            "neighbour",
            "built"
        ])
    );
    assert_eq!(graph.nodegroups_slice().len(), 1);
    // A kept link field no longer lists the excluded model as a target.
    let owner = graph.get_node_by_id(N_OWNER).unwrap();
    assert_eq!(
        serde_json::to_value(&owner.config).unwrap()["graphs"],
        json!([{"graphid": G_PERSON, "name": "Person"}])
    );
    // The descriptor function keeps the template over kept fields only.
    let fxg = serde_json::to_value(graph.functions_x_graphs.as_ref().unwrap()).unwrap();
    assert_eq!(
        fxg.as_array().unwrap().len(),
        1,
        "the function naming an excluded node is gone"
    );
    assert_eq!(
        fxg[0]["config"]["descriptor_types"],
        json!({"description": {"nodegroup_id": NG_OPEN, "string_template": "<Kind>"}})
    );

    let duck = DuckReader::open_layers(&[tiered.as_path()]).expect("open");
    let ids = |w: Expr| duck.resolve_ids(&query(w), &graph, &default_registry());
    assert_eq!(
        ids(Expr::Concept {
            path: "period".into(),
            op: ConceptOp::Is,
            value: P_IRON.into()
        })
        .unwrap(),
        vec![HALL.to_string()]
    );
    assert_eq!(
        ids(Expr::HasLink {
            path: "owner".into(),
            target: Some(URSULA.into())
        })
        .unwrap(),
        vec![HALL.to_string()]
    );
    assert_eq!(
        ids(Expr::HasLink {
            path: "neighbour".into(),
            target: Some(HALL.into())
        })
        .unwrap(),
        vec![BARN.to_string()]
    );
    // An excluded field is not a field of the cut graph.
    let err = ids(Expr::Concept {
        path: "zqnodealias_concept".into(),
        op: ConceptOp::Is,
        value: SC1.into(),
    })
    .expect_err("no such field");
    assert!(!format!("{err:?}").contains(NG_SECRET), "{err:?}");
    // The wording a consumer sees: with the cut graph the field is unknown…
    assert_eq!(
        err.to_string(),
        "compile: unknown path alias 'zqnodealias_concept'"
    );
    // With the FULL graph the reader still refuses it, from the manifest.
    let full_graph = load(&building_graph());
    let denied = duck
        .resolve_ids(
            &query(Expr::Concept {
                path: "zqnodealias_concept".into(),
                op: ConceptOp::Is,
                value: SC1.into(),
            }),
            &full_graph,
            &default_registry(),
        )
        .expect_err("denied");
    assert!(format!("{denied:?}").contains("out of scope"), "{denied:?}");
    // …and with the full graph it is the tier refusal, which names the nodegroup.
    assert_eq!(
        denied.to_string(),
        format!(
            "compile: denied: 'zqnodealias_concept' is out of scope for this tier \
             (nodegroup '{NG_SECRET}' was excluded at emit)"
        )
    );
    // …and a field of the nodegroup BELOW it, which the tier did not list: the
    // manifest records the applied cut. (`Not` so that an empty answer could
    // not pass for a refusal.)
    let below = duck
        .resolve_ids(
            &query(Expr::Not(Box::new(Expr::Text {
                query: "zqchildvalue".into(),
                fields: vec![ros_madair_query::TextField::Path(
                    "zqchildalias_value".into(),
                )],
                mode: ros_madair_query::TextMode::Terms,
            }))),
            &full_graph,
            &default_registry(),
        )
        .expect_err("denied");
    assert!(format!("{below:?}").contains("out of scope"), "{below:?}");
    // Hydration over the cut graph renders the kept fields and nothing else.
    let tree = duck
        .hydrate(HALL, &graph, &["en"])
        .expect("hydrate on the cut graph");
    let dump = tree.to_string();
    assert!(dump.contains("granary"), "{dump}");
    assert!(!dump.to_lowercase().contains("zq"), "{dump}");
}

/// The snapshot id of the corpus emitted UNTIERED (flat layout) by the emitter
/// before the cuts this file tests. None of them may change an untiered head
/// by a byte.
///
/// The id covers every file of that head, so it has been re-taken twice, each
/// time for a change that was meant to move it and nothing else:
/// `a0bf1dc1200b74e8` at 94a8e49; at 4ae72de, with no change to the emitter,
/// when the record of a graph-less model joined the corpus; and on the merge of
/// that with `fix/text-refusal-facet-base`, whose emitter writes one more
/// footer key into the text stores (`rm.text.fields`, the fields a store
/// indexes), so `text_*.parquet` differ by that key and no other file does
/// (`20f7a11d5f88f9b4`, the last format 7 value).
///
/// Re-taken a third time on the merge with `feat/date-intervals`, for two
/// reasons at once, so this id NO LONGER means "byte-identical to the head
/// from before the cuts": (1) FORMAT_VERSION 8 and alizarin 153 — the manifest
/// (`format_version`, the clm handler version, `date_coverage`) and the
/// `ordered_*.parquet` files (interval columns) differ from format 7 by
/// design; (2) the corpus gained dated fields (kept, excluded, under an
/// excluded nodegroup, in the excluded model) for the date sentinels above.
/// Checked when it was taken: the format 7 emitter of `feat/multihop` and this
/// one, run by the CLI on this corpus's input, differ in `manifest.json` and
/// the three `ordered_*.parquet` files and in no other file. What the pin
/// protects from here on: a change to the tier cuts (or anything else) that
/// moves an UNTIERED head has to be noticed and explained here.
///
/// Re-taken a fourth time (`4e402cdfba6ec396` before), for two changes that met
/// in one merge:
///
/// - `feat/layer-compose-mode` (alone: `76f7d23632eaee23`): the text postings
///   gained a `tile_id` column (inside the unreleased format 8), and the
///   postings of a field whose nodegroup is cardinality-n or nested are now one
///   row per tile, so the `text_*.parquet` files of this corpus differ. NOT
///   checked file by file against the previous emitter; what was checked is
///   that a head with no text index is byte-identical (`ros-madair-emit`'s
///   `tier_carriers::untiered_bytes_are_unchanged`, whose pin did not move).
/// - the retirement of the emitter's own `RdmCollection` JSON loader (alone:
///   `3010edacf4af6697`): this corpus's four collections became `SkosCollection`
///   JSON (`skos_fixture`), and each collection's own row in
///   `concept_labels.parquet` has `lang = 'en'` where the old form's bare `name`
///   gave an empty language. Checked file by file on the concept-labels tier
///   corpus (`ros-madair-emit`'s `concept_labels` test) and on the
///   5,563-concept AAT head, old loader against the SKOS path: every other file
///   is byte-identical and no other label row differs.
///
/// The value of the two together, taken from this test on the merged tree and
/// NOT itself compared with either parent file by file, was `536821bff1dac9f5`.
///
/// Re-taken a fifth time for the move to alizarin 2.0.0-alpha.154. The head
/// this test emits was compared file by file with the one the alpha.153 build
/// emitted from the same corpus: EVERY data file is byte-identical. Only
/// `manifest.json` differs, and in it only `handlers` (the `reference`
/// handler's provider version, `alizarin-clm-core` alpha.153 to alpha.154) and
/// the `snapshot_id` made from it. So a head re-emitted after any alizarin
/// bump has a new snapshot id though its data is the same.
// Re-taken for alizarin 2.0.0-alpha.157 (was `38d0dc572b62ab1c`): compared file by file with the head the
// alpha.156 build emitted, every data file is byte-identical; only the manifest's `handlers`
// (the provider version of `alizarin-clm-core`) and the `snapshot_id` made from it differ.
// Re-taken for alizarin 2.0.0-alpha.158 (was `892c6680d1b48461`): the manifest's `handlers` (the provider version of
// `alizarin-clm-core`) and the `snapshot_id` made from it moved, as at every alizarin bump. Checked on the Cairn
// world (124 files, with the text index) emitted by the alpha.157 and alpha.158 builds: every file is
// byte-identical bar `manifest.json`, which differs in those two values only. This fixture was not compared.
// Re-taken for the 0.1.0-alpha.35 version bump (was `2b3247df1ec89bb6`): the manifest's `handlers` also records this
// workspace's own handler crate version, so the id moves at every release. Same check, same corpus: the Cairn
// world emitted by the alpha.34-numbered 157 build and by this one differs in `manifest.json` only (the two
// handler versions and the `snapshot_id`).
const SNAPSHOT_UNTIERED_BEFORE: &str = "7715f371d227c2f6";

#[test]
fn untiered_bytes_are_unchanged() {
    let full = head("pin-full", None, false);
    let m: Value =
        serde_json::from_slice(&std::fs::read(full.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["snapshot_id"], SNAPSHOT_UNTIERED_BEFORE);
}

/// Format 8: the ordered store's interval rows and the manifest's
/// `date_coverage` (per-field counts, the field's nodegroup id and up to five
/// example VALUES of what could not be indexed). An excluded field — in an
/// excluded nodegroup, in a nodegroup UNDER one, or of an excluded model —
/// contributes no entry, no nodegroup id, no example and no row. (The sentinel
/// scan covers these values and ids too; this says where they would have been,
/// and that a KEPT dated field is reported, so the absence is the cut's doing.)
#[test]
fn a_tiered_head_reports_no_dates_of_what_it_excludes() {
    let coverage = |head: &Path| -> Vec<ros_madair_format::DateCoverage> {
        let m: ros_madair_format::Manifest =
            serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(m.format_version, 8);
        m.date_coverage
    };
    let ordered = |head: &Path| -> BTreeSet<(String, String, String)> {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        let mut st = conn
            .prepare(&format!(
                "SELECT nodegroup_id, node_id, resource_id FROM read_parquet('{}')",
                head.join("ordered_*.parquet").display()
            ))
            .unwrap();
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        rows.map(|r| r.unwrap()).collect()
    };
    // Control: the untiered head reports all five dated fields, with the values
    // that could not be indexed as examples, and stores the indexed ones.
    let full = head("dates-full", None, false);
    let by_node: HashMap<String, ros_madair_format::DateCoverage> = coverage(&full)
        .into_iter()
        .map(|c| (c.node_id.clone(), c))
        .collect();
    assert_eq!(
        by_node.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        BTreeSet::from([N_BUILT, N_SDATE, N_SWHEN, N_CHILDDATE, N_XDATE])
    );
    assert_eq!(by_node[N_SDATE].examples, vec!["[1776,1777]"]);
    assert_eq!(by_node[N_CHILDDATE].examples, vec!["[1492,1493]"]);
    assert_eq!(by_node[N_XDATE].examples, vec!["[1215,1216]"]);
    assert_eq!(
        (
            by_node[N_SWHEN].values,
            by_node[N_SWHEN].unindexed,
            by_node[N_SWHEN].approximate
        ),
        (2, 0, 2)
    );
    let rows = ordered(&full);
    assert!(rows.contains(&(NG_SECRET.into(), N_SWHEN.into(), HALL.into())));
    assert!(rows.contains(&(NG_X.into(), N_XDATE.into(), XREC2.into())));

    for partitioned in [false, true] {
        let tiered = head(
            &format!("dates-tiered-{partitioned}"),
            Some(&tier()),
            partitioned,
        );
        // One entry: the kept field, as the untiered head has it.
        let cov = coverage(&tiered);
        assert_eq!(cov.len(), 1, "{cov:?}");
        assert_eq!(cov[0], by_node[N_BUILT]);
        assert_eq!(
            (
                cov[0].nodegroup_id.as_str(),
                cov[0].values,
                cov[0].unindexed,
                cov[0].approximate
            ),
            (NG_OPEN, 2, 1, 1)
        );
        assert_eq!(cov[0].examples, vec!["[1900,1901]"]);
        // The ordered store: the kept field's one indexed value and nothing else.
        assert_eq!(
            ordered(&tiered),
            BTreeSet::from([(NG_OPEN.into(), N_BUILT.into(), HALL.into())])
        );
    }
}

/// A stack of the full head under the tiered one still holds, in the full
/// layer, the ordered rows and the `date_coverage` of what the tier excludes.
/// Every way of asking about a date refuses or answers nothing for them.
#[test]
fn a_stack_answers_nothing_about_the_dates_of_what_a_tier_excludes() {
    let tiered = head("xd-tiered", Some(&tier()), false);
    let full = head("xd-full", None, false);
    let x = load(&x_graph());
    let building = load(&building_graph());
    let registry = default_registry();
    let key = |s: &str| ros_madair_handlers::date_bounds("edtf", s).unwrap();
    let in_1066 = |path: &str| Expr::Range {
        path: path.into(),
        lo: key("1066").lower.unwrap(),
        hi: key("1066").upper.unwrap(),
    };
    // The full head alone answers all of it (the control).
    let alone = DuckReader::open_layers(&[full.as_path()]).unwrap();
    assert_eq!(
        alone
            .resolve_ids(&query(in_1066("zqnodealias_when")), &building, &registry)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        alone
            .date_qualifiers(N_SWHEN, &[HALL.into(), BARN.into()])
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        alone.date_qualifiers(N_XDATE, &[XREC2.into()]).unwrap()[XREC2],
        (false, true)
    );
    assert_eq!(alone.date_coverage().len(), 5);

    for (name, dirs) in [
        ("tiered alone", vec![tiered.as_path()]),
        ("full under tiered", vec![full.as_path(), tiered.as_path()]),
        ("tiered under full", vec![tiered.as_path(), full.as_path()]),
    ] {
        let duck = DuckReader::open_layers(&dirs).expect("open");
        let denied = |what: &str, r: Result<String, ros_madair_duck::DuckError>, needle: &str| {
            let e = match r {
                Err(e) => format!("{e:?}"),
                Ok(v) => panic!("{name}: {what}: answered {v} instead of refusing"),
            };
            assert!(
                e.contains("denied") && e.contains(needle),
                "{name}: {what}: {e}"
            );
        };
        // Date conditions and a date facet on a field in an excluded nodegroup,
        // and in a nodegroup under one.
        for (alias, ng) in [
            ("zqnodealias_when", NG_SECRET),
            ("zqnodealias_date", NG_SECRET),
            ("zqchildalias_date", NG_CHILD),
        ] {
            for (what, w) in [
                ("range", in_1066(alias)),
                (
                    "before",
                    Expr::Before {
                        path: alias.into(),
                        key: 0,
                    },
                ),
                (
                    "after",
                    Expr::After {
                        path: alias.into(),
                        key: i64::MIN + 1,
                    },
                ),
                ("on_tile", Expr::OnTile(vec![in_1066(alias)])),
                ("not", Expr::Not(Box::new(in_1066(alias)))),
            ] {
                denied(
                    what,
                    duck.resolve_ids(&query(w.clone()), &building, &registry)
                        .map(|v| format!("{v:?}")),
                    ng,
                );
                denied(
                    what,
                    duck.count_records(&query(w), &building, &registry)
                        .map(|v| format!("{v}")),
                    ng,
                );
            }
            let facet = ros_madair_query::FacetSpec::Ordered {
                field: alias.into(),
                boundaries: vec![0],
            };
            let all = Query {
                model: G_BUILDING.into(),
                r#where: None,
                measures: vec![Measure::SelectIds],
                limit: None,
            };
            denied(
                "facet",
                duck.facet_counts(&all, &building, &registry, std::slice::from_ref(&facet))
                    .map(|v| format!("{v:?}")),
                ng,
            );
            denied(
                "facet (entry-table plan)",
                duck.facet_counts_from_entry_table(
                    &all,
                    &building,
                    &[],
                    &registry,
                    &Default::default(),
                    std::slice::from_ref(&facet),
                )
                .map(|v| format!("{v:?}")),
                ng,
            );
            denied(
                "facet (reference plan)",
                duck.facet_counts_reference_plan(
                    &all,
                    &building,
                    &[],
                    &registry,
                    &Default::default(),
                    &[facet],
                )
                .map(|v| format!("{v:?}")),
                ng,
            );
        }
        // The same on the excluded model: refused for the model.
        let on_x = Query {
            model: G_X.into(),
            r#where: Some(in_1066("zqxalias_date")),
            measures: vec![Measure::SelectIds],
            limit: None,
        };
        denied(
            "model",
            duck.resolve_ids(&on_x, &x, &registry)
                .map(|v| format!("{v:?}")),
            G_X,
        );
        denied(
            "model facet",
            duck.facet_counts(
                &on_x,
                &x,
                &registry,
                &[ros_madair_query::FacetSpec::Ordered {
                    field: "zqxalias_date".into(),
                    boundaries: vec![0],
                }],
            )
            .map(|v| format!("{v:?}")),
            G_X,
        );
        // Coverage: the kept field only — not the full layer's entries for the
        // excluded fields or the excluded model, with their example values.
        let nodes: BTreeSet<&str> = duck
            .date_coverage()
            .iter()
            .map(|c| c.node_id.as_str())
            .collect();
        assert_eq!(nodes, BTreeSet::from([N_BUILT]), "{name}");
        for n in [N_SDATE, N_SWHEN, N_CHILDDATE, N_XDATE] {
            assert!(duck.date_coverage_of(n).is_none(), "{name}: {n}");
        }
        let said = format!("{:?}", duck.date_coverage());
        for value in [
            "[1776,1777]",
            "[1492,1493]",
            "[1215,1216]",
            NG_SECRET,
            NG_CHILD,
            NG_X,
        ] {
            assert!(!said.contains(value), "{name}: date_coverage says {value}");
        }
        // Qualifier flags: nothing for an excluded field, nothing for a record
        // of an excluded model; the kept field still answers.
        let all_ids: Vec<String> = [HALL, BARN, XREC1, XREC2]
            .iter()
            .map(|s| s.to_string())
            .collect();
        for n in [N_SDATE, N_SWHEN, N_CHILDDATE, N_XDATE] {
            assert!(
                duck.date_qualifiers(n, &all_ids).unwrap().is_empty(),
                "{name}: {n}"
            );
        }
        let kept = duck.date_qualifiers(N_BUILT, &all_ids).unwrap();
        assert_eq!(kept.len(), 1, "{name}");
        assert_eq!(kept[HALL], (true, false), "{name}");
        // And a date condition on the kept field answers.
        let y1850 = Expr::Range {
            path: "built".into(),
            lo: key("1850").lower.unwrap(),
            hi: key("1850").upper.unwrap(),
        };
        assert_eq!(
            duck.resolve_ids(&query(y1850), &building, &registry)
                .unwrap(),
            vec![HALL.to_string()],
            "{name}"
        );
    }
}

/// A kept link field loses the value that points at an excluded model's
/// record, and keeps its others: the target of a kept model, and a target whose
/// model cannot be established (a record whose model has no graph in the input
/// and is not excluded).
#[test]
fn a_kept_link_to_an_excluded_models_record_is_cut_and_the_others_stay() {
    let tiered = head("residual-tiered", Some(&tier()), false);
    let full = head("residual-full", None, false);
    let count = |head: &Path, file: &str, col: &str, id: &str| -> i64 {
        duckdb::Connection::open_in_memory()
            .unwrap()
            .query_row(
                &format!(
                    "SELECT count(*) FROM read_parquet('{}') WHERE contains(CAST({col} AS VARCHAR), '{id}')",
                    head.join(file).display()
                ),
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    for (file, col) in [
        (format!("tiles_{G_BUILDING}.parquet"), "data"),
        (format!("edges_{G_BUILDING}.parquet"), "target_resource"),
        (format!("redges_{G_BUILDING}.parquet"), "target_resource"),
    ] {
        assert_eq!(count(&full, &file, col, XREC1), 1, "control: {file}");
        assert_eq!(count(&tiered, &file, col, XREC1), 0, "{file}");
        assert_eq!(
            count(&tiered, &file, col, URSULA),
            1,
            "{file}: a kept model's record"
        );
        assert_eq!(
            count(&tiered, &file, col, GHOST),
            1,
            "{file}: a record whose model is unknown"
        );
    }
    // The summary: `owner` reaches Person once, and one target that is not a
    // record of this head (the ghost). The cut link is counted nowhere.
    let rows: Vec<(Option<String>, i64)> = {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        let mut st = conn
            .prepare(&format!(
                "SELECT tgt_graph, edge_count FROM read_parquet('{}') WHERE src_node = '{N_OWNER}' \
                 ORDER BY tgt_graph NULLS LAST",
                tiered.join("summary.parquet").display()
            ))
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|x| x.unwrap())
            .collect()
    };
    assert_eq!(rows, vec![(Some(G_PERSON.to_string()), 1), (None, 1)]);
}

/// What `manifest.tier` says: the tier's name and the excluded ids — the
/// nodegroups (with every nodegroup under them) and the models — and that
/// links into those models were cut. No alias, no name, no count of records.
#[test]
fn manifest_tier_states_ids_only() {
    let tiered = head("manifest-tiered", Some(&tier()), false);
    let m: Value =
        serde_json::from_slice(&std::fs::read(tiered.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        m["tier"],
        json!({"name": "public", "exclude_nodegroups": [NG_SECRET, NG_CHILD], "exclude_models": [G_X],
               "links_cut": true})
    );
    let models: Vec<&str> = m["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["graph_id"].as_str().unwrap())
        .collect();
    assert_eq!(models, vec![G_BUILDING, G_PERSON]);
}

/// **Over-reach on an excluded MODEL.** A reader whose stack holds a layer that
/// excludes a model refuses anything addressed to that model, naming the
/// refusal — alone (where the answer would otherwise be an unexplained empty)
/// and stacked with the full head (where the full layer holds the records).
/// The exclusions are the union over the layers, as for nodegroups.
#[test]
fn a_stack_refuses_what_is_addressed_to_an_excluded_model() {
    let tiered = head("xm-tiered", Some(&tier()), false);
    let full = head("xm-full", None, false);
    let x = load(&x_graph());
    let building = load(&building_graph());
    let person = load(&person_graph());
    let registry = default_registry();
    let refused = |what: &str, r: Result<String, ros_madair_duck::DuckError>| {
        let e = match r {
            Err(e) => format!("{e:?}"),
            Ok(v) => panic!("{what}: answered {v} instead of refusing"),
        };
        assert!(
            e.contains("denied") && e.contains(G_X) && e.contains("out of scope"),
            "{what}: {e}"
        );
    };
    for (name, dirs) in [
        ("tiered alone", vec![tiered.as_path()]),
        ("full under tiered", vec![full.as_path(), tiered.as_path()]),
        ("tiered under full", vec![tiered.as_path(), full.as_path()]),
    ] {
        let duck = DuckReader::open_layers(&dirs).expect("open");
        let on_x = Query {
            model: G_X.into(),
            r#where: None,
            measures: vec![Measure::SelectIds],
            limit: None,
        };
        refused(
            name,
            duck.resolve_ids(&on_x, &x, &registry)
                .map(|v| format!("{v:?}")),
        );
        refused(
            name,
            duck.count_records(&on_x, &x, &registry)
                .map(|v| format!("{v:?}")),
        );
        refused(
            name,
            duck.facet_counts(&on_x, &x, &registry, &[ros_madair_query::FacetSpec::Model])
                .map(|v| format!("{v:?}")),
        );
        // A hop INTO the excluded model from a kept one.
        let hop = query(Expr::OnLink {
            path: "owner".into(),
            model: G_X.into(),
            r#where: Box::new(Expr::All(vec![])),
        });
        refused(
            name,
            duck.resolve_ids_linked(&hop, &building, &[&x, &person], &registry)
                .map(|v| format!("{v:?}")),
        );
        // A ranked search restricted to it.
        let opts = ros_madair_duck::SearchOptions {
            model: Some(&x),
            ..Default::default()
        };
        refused(
            name,
            duck.search("zqxrecord", &opts)
                .map(|a| format!("{:?}", a.hits.len())),
        );
        // Its record, by id.
        refused(
            name,
            duck.hydrate(XREC1, &x, &["en"]).map(|v| v.to_string()),
        );
        // By id alone, with no graph: refused where a layer holds the record
        // (its entry row says which model it is); where none does there is
        // nothing to refuse and nothing to return.
        if dirs.len() > 1 {
            refused(
                name,
                duck.resource_tiles(XREC1)
                    .map(|v| format!("{} tiles", v.len())),
            );
        } else {
            assert!(duck.resource_tiles(XREC1).expect("absent").is_empty());
        }
        // The summary does not describe it: no model row, and no relationship
        // row from it or naming it as the model reached.
        let models = duck.models(None).known().expect("summaries");
        assert!(
            !models.iter().any(|m| m.graph_id == G_X),
            "{name}: {models:?}"
        );
        let rels = duck
            .relationships(None, None, None)
            .known()
            .expect("summaries");
        assert!(
            !rels
                .iter()
                .any(|r| r.src_graph == G_X || r.tgt_graph.as_deref() == Some(G_X)),
            "{name}: {rels:?}"
        );
        // …nor a link field in an excluded nodegroup.
        assert!(
            !rels.iter().any(|r| r.src_nodegroup == NG_SECRET),
            "{name}: {rels:?}"
        );
        // A kept record's tiles: every layer's (the tiered head wrote the hall
        // under another cluster key, having dropped its name and geometry), but
        // never an excluded nodegroup's, which the full layer still holds.
        let tiles = duck.resource_tiles(HALL).expect("tiles");
        let groups: BTreeSet<&str> = tiles.iter().map(|t| t.nodegroup_id.as_str()).collect();
        assert_eq!(groups, BTreeSet::from([NG_OPEN]), "{name}");
        let tree = duck
            .hydrate(HALL, &building, &["en"])
            .expect("hydrate")
            .to_string();
        assert!(
            tree.contains("granary") && !tree.to_lowercase().contains("zqsecret"),
            "{name}: {tree}"
        );
        // What is kept still answers, and an unrestricted search does not
        // return the excluded model's records.
        let kept = query(Expr::HasLink {
            path: "owner".into(),
            target: Some(URSULA.into()),
        });
        assert_eq!(
            duck.resolve_ids(&kept, &building, &registry).unwrap(),
            vec![HALL.to_string()],
            "{name}"
        );
        // THE LINK CUT, read side: the kept `owner` field's link INTO the
        // excluded model is not answered — by the tiered head alone (the value
        // is absent) nor with the full head in the stack (whose tile, edge and
        // reverse-edge rows, cache and summary still hold it).
        let cut = query(Expr::HasLink {
            path: "owner".into(),
            target: Some(XREC1.into()),
        });
        assert_eq!(
            duck.resolve_ids(&cut, &building, &registry).unwrap(),
            Vec::<String>::new(),
            "{name}"
        );
        let same_tile = query(Expr::OnTile(vec![Expr::HasLink {
            path: "owner".into(),
            target: Some(XREC1.into()),
        }]));
        assert_eq!(
            duck.resolve_ids(&same_tile, &building, &registry).unwrap(),
            Vec::<String>::new(),
            "{name}"
        );
        let any_owner = query(Expr::HasLink {
            path: "owner".into(),
            target: None,
        });
        assert_eq!(
            duck.resolve_ids(&any_owner, &building, &registry).unwrap(),
            vec![HALL.to_string()],
            "{name}"
        );
        assert!(duck.cited_by(N_OWNER, XREC1).unwrap().is_empty(), "{name}");
        assert_eq!(
            duck.cited_by(N_OWNER, URSULA).unwrap(),
            vec![HALL.to_string()],
            "{name}"
        );
        let owners: Vec<Value> = tiles
            .iter()
            .filter_map(|t| t.data.get(N_OWNER))
            .flat_map(|v| v.as_array().cloned().unwrap_or_default())
            .collect();
        assert_eq!(
            owners,
            link(&[URSULA, GHOST]).as_array().unwrap().clone(),
            "{name}: the permitted values, in order"
        );
        let all_tiles = serde_json::to_string(&tiles).unwrap().to_lowercase();
        assert!(
            !all_tiles.contains(XREC1) && !all_tiles.contains("zqxrecord"),
            "{name}: {all_tiles}"
        );
        assert!(
            !tree.contains(XREC1) && !tree.to_lowercase().contains("zqxrecord"),
            "{name}: {tree}"
        );
        let summaries = duck
            .render_summaries(&[HALL.to_string()])
            .expect("summaries");
        let rendered = format!("{summaries:?}").to_lowercase();
        assert!(
            !rendered.contains(XREC1) && !rendered.contains("zqxrecord"),
            "{name}: {rendered}"
        );
        if let Some(counts) = duck.composed_link_counts().expect("link counts") {
            let owner: Vec<_> = counts.iter().filter(|c| c.0 == N_OWNER).collect();
            assert_eq!(
                owner.iter().map(|c| c.2).sum::<u64>(),
                2,
                "{name}: {owner:?}"
            );
        }
        let facets = duck
            .facet_counts(
                &query(Expr::All(vec![])),
                &building,
                &registry,
                &[ros_madair_query::FacetSpec::Link {
                    field: "owner".into(),
                    limit: None,
                }],
            )
            .map(|f| format!("{f:?}"))
            .expect("link facet");
        assert!(
            facets.contains(URSULA) && !facets.contains(XREC1),
            "{name}: {facets}"
        );
        let any = duck
            .search("zqxrecord", &ros_madair_duck::SearchOptions::default())
            .expect("search");
        assert!(any.hits.is_empty(), "{name}: {:?}", any.hits);
        // The by-resource reads that apply the tier themselves (`around`):
        // a name scan does not list the excluded model's records;
        let named = duck
            .resources_named(&["zqxrecord".to_string()], 50)
            .expect("scan");
        assert!(named.is_empty(), "{name}: {named:?}");
        // a batched tile read leaves its record out (it does not fail the
        // read of the kept one beside it) and reads no excluded nodegroup;
        let many = duck
            .resource_tiles_many(&[XREC1.to_string(), HALL.to_string()])
            .expect("tiles");
        assert_eq!(
            many.keys().map(String::as_str).collect::<Vec<_>>(),
            [HALL],
            "{name}"
        );
        assert!(
            !serde_json::to_string(&many[HALL]).unwrap().contains(XREC1),
            "{name}"
        );
        let groups: BTreeSet<&str> = many[HALL].iter().map(|t| t.nodegroup_id.as_str()).collect();
        assert_eq!(groups, BTreeSet::from([NG_OPEN]), "{name}");
        // and "who links to these" names no source of the excluded model and
        // no link held by an excluded field, while the kept link is there.
        let ids: Vec<String> = [URSULA, HALL, BARN, XREC1, XREC2]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let into = duck.links_to(&ids, 1000).expect("links");
        assert!(into.complete, "{name}");
        assert!(
            into.links.iter().all(|l| l.target_resource != XREC1),
            "{name}: {:?}",
            into.links
        );
        assert!(
            into.links
                .iter()
                .all(|l| l.src_graph != G_X && l.src_node != N_SLINK),
            "{name}: {:?}",
            into.links
        );
        assert!(
            into.links.iter().any(|l| l.src_resource == HALL
                && l.src_node == N_OWNER
                && l.target_resource == URSULA),
            "{name}: {:?}",
            into.links
        );
    }
}

/// The same over HTTP: the remote openers take the union of the layers'
/// excluded models as they do the nodegroups, locate a record's tiles in every
/// layer, and report nodegroups with more than one writer.
/// Needs `python3` and DuckDB's `httpfs` extension:
/// `cargo test --release -p ros-madair-duck --test it tier_absence:: -- --ignored`.
#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_stack_refuses_an_excluded_model_and_reads_every_layers_tiles() {
    let tiered = head("xh-tiered", Some(&tier()), false);
    let full = head("xh-full", None, false);
    let (sf, st) = (
        trust_fixture::Server::start(&full),
        trust_fixture::Server::start(&tiered),
    );
    let x = load(&x_graph());
    let on_x = Query {
        model: G_X.into(),
        r#where: None,
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let denied = |e: ros_madair_duck::DuckError| {
        let e = e.to_string();
        assert!(
            e.contains(&format!(
                "denied: model '{G_X}' is out of scope for this tier"
            )),
            "{e}"
        );
    };
    // One remote tiered head, and the full head under it.
    let one = DuckReader::open_http(st.url.as_str()).expect("open_http");
    denied(
        one.resolve_ids(&on_x, &x, &default_registry())
            .expect_err("refused"),
    );
    let duck = DuckReader::open_http_layers(&[sf.url.as_str(), st.url.as_str()])
        .expect("open_http_layers");
    assert_eq!(duck.excluded_models(), HashSet::from([G_X.to_string()]));
    denied(
        duck.resolve_ids(&on_x, &x, &default_registry())
            .expect_err("refused"),
    );
    denied(duck.resource_tiles(XREC1).expect_err("refused"));
    let groups: BTreeSet<String> = duck
        .resource_tiles(HALL)
        .expect("tiles")
        .into_iter()
        .map(|t| t.nodegroup_id)
        .collect();
    assert_eq!(groups, BTreeSet::from([NG_OPEN.to_string()]));
    let writers = duck.multi_writer_nodegroups().expect("report");
    assert!(
        writers
            .iter()
            .any(|w| w.nodegroup_id == NG_OPEN && w.layers == [0, 1]),
        "{writers:?}"
    );
}
