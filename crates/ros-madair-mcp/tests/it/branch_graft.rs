// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Spike for `docs/design/branch-graft-spike.md`: what happens TODAY when a
//! reusable branch is grafted into a model with alizarin's `AddSubgraph`, and
//! what a stack does with values filed under the grafted fields.**
//!
//! **Since built (`docs/design/branch-graft.md`, `tests/graft.rs`):** the
//! `graft` tool. These tests drive alizarin and the reader DIRECTLY, not
//! through that tool: they pin what alizarin itself does.
//!
//! **Moved to alizarin-core `=2.0.0-alpha.154` (4 Dec 2026).** The spike was
//! written against alpha.153, and every `GAP` it found in alizarin was handed
//! off (`docs/alizarin-handoff-branch-graft.md`) and answered in 154. Where a
//! pin moved, the comment says `WAS A GAP` and the assertion now pins the
//! fix. The gaps that are Rós Madair's own (the query side, in `q3`) stand.
//!
//! Nothing here is a feature. Each test asserts what alizarin-core and Rós
//! Madair do now and prints what it saw on lines starting `SPIKE|`.
//!
//! The branch is the owner's example, a *sign*:
//!
//! ```text
//! Sign (branch, is_resource = false)       class Sign
//!   sign_meaning    string, one            class Meaning   via has_meaning
//!   sign_sightings  (list)                 class Sighting  via has_sighting
//!     sighting_note string                 class Meaning   via has_note
//! ```
//!
//! Run: `cargo test -j2 --release -p ros-madair-mcp --test it branch_graft:: -- --nocapture --test-threads=1`

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use alizarin_core::graph_mutator::{
    apply_mutations, apply_mutations_create_from_json, generate_uuid_v5, AddSubgraphParams,
    AliasClash, GraftedItem, GraphMutation, MutatorOptions,
};
use alizarin_core::OntologyValidator;
use ros_madair_duck::{DuckReader, OntologyExpansion, TrustPolicy};
use ros_madair_emit::{ClusterConfig, TextIndexConfig};
use ros_madair_format::ComposeMode;
use ros_madair_handlers::default_registry;
use ros_madair_mcp::session::{load_graphs, Config, Session};
use ros_madair_mcp::tools::{call, call_mut};
use ros_madair_query::{by_class, Expr, Measure, ModelRef, Query};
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

// ---------------------------------------------------------------------------
// A toy ontology, the branch, and host models.
// ---------------------------------------------------------------------------

const THING: &str = "urn:o/Thing";
const BEING: &str = "urn:o/Being";
const PLACE_C: &str = "urn:o/Place";
const SIGN: &str = "urn:o/Sign";
const MEANING: &str = "urn:o/Meaning";
const SIGHTING: &str = "urn:o/Sighting";
const HAS_SIGN: &str = "urn:o/has_sign";
const HAS_MEANING: &str = "urn:o/has_meaning";
const HAS_SIGHTING: &str = "urn:o/has_sighting";
const HAS_NOTE: &str = "urn:o/has_note";

/// `has_sign` runs from a Being to a Sign: a Place may not have one.
const ONT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
         xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#" xml:base="urn:o/">
  <rdfs:Class rdf:about="Thing"/>
  <rdfs:Class rdf:about="Being"><rdfs:subClassOf rdf:resource="Thing"/></rdfs:Class>
  <rdfs:Class rdf:about="Place"><rdfs:subClassOf rdf:resource="Thing"/></rdfs:Class>
  <rdfs:Class rdf:about="Sign"/>
  <rdfs:Class rdf:about="Meaning"/>
  <rdfs:Class rdf:about="Sighting"/>
  <rdf:Property rdf:about="has_sign">
    <rdfs:domain rdf:resource="Being"/><rdfs:range rdf:resource="Sign"/>
  </rdf:Property>
  <rdf:Property rdf:about="has_meaning">
    <rdfs:domain rdf:resource="Sign"/><rdfs:range rdf:resource="Meaning"/>
  </rdf:Property>
  <rdf:Property rdf:about="has_sighting">
    <rdfs:domain rdf:resource="Sign"/><rdfs:range rdf:resource="Sighting"/>
  </rdf:Property>
  <rdf:Property rdf:about="has_note">
    <rdfs:domain rdf:resource="Sighting"/><rdfs:range rdf:resource="Meaning"/>
  </rdf:Property>
</rdf:RDF>"#;

fn validator() -> OntologyValidator {
    OntologyValidator::from_rdfs_xml(&[ONT]).expect("ontology")
}

fn add(
    parent: Option<&str>,
    alias: &str,
    datatype: &str,
    cardinality: &str,
    class: Option<&str>,
    property: &str,
) -> Value {
    json!({"AddNode": {"parent_alias": parent, "alias": alias, "name": alias, "cardinality": cardinality, "datatype": datatype,
        "ontology_class": class, "parent_property": property, "description": null, "config": null, "options": {}}})
}

fn create(mutations: Vec<Value>, cards: bool) -> StaticGraph {
    let mut g = apply_mutations_create_from_json(
        &json!({"mutations": mutations, "options": {"autocreate_card": cards, "autocreate_widget": cards}}).to_string(),
        None,
    )
    .expect("create");
    g.build_indices();
    g
}

/// The Sign branch, from its recipe. Anyone who runs the recipe gets the same graph.
fn sign_branch(cards: bool) -> StaticGraph {
    create(
        vec![
            json!({"CreateGraph": {"name": "Sign", "is_resource": false, "root_alias": "sign", "root_ontology_class": SIGN}}),
            add(
                None,
                "sign_meaning",
                "string",
                "1",
                Some(MEANING),
                HAS_MEANING,
            ),
            add(
                None,
                "sign_sightings",
                "semantic",
                "n",
                Some(SIGHTING),
                HAS_SIGHTING,
            ),
            add(
                Some("sign_sightings"),
                "sighting_note",
                "string",
                "1",
                Some(MEANING),
                HAS_NOTE,
            ),
        ],
        cards,
    )
}

/// A host model made with alizarin: a root of `class`, a `name`, and a field
/// group `body` to graft under instead of the root.
fn skeleton_host(name: &str, class: &str, cards: bool) -> StaticGraph {
    create(
        vec![
            json!({"CreateGraph": {"name": name, "is_resource": true, "root_alias": name.to_lowercase(), "root_ontology_class": class}}),
            add(None, "name", "string", "1", None, ""),
            add(None, "body", "semantic", "n", Some(class), ""),
        ],
        cards,
    )
}

fn options(cards: bool, validator: Option<OntologyValidator>) -> MutatorOptions {
    MutatorOptions {
        autocreate_card: cards,
        autocreate_widget: cards,
        ontology_validator: validator.map(std::sync::Arc::new),
        ..Default::default()
    }
}

fn mutate_with(
    g: &StaticGraph,
    ms: Vec<GraphMutation>,
    options: MutatorOptions,
) -> Result<StaticGraph, String> {
    apply_mutations(g, ms, options).map(|mut g| {
        g.build_indices();
        g
    })
}

fn m(v: Value) -> GraphMutation {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("mutation {v}: {e}"))
}

fn graft_mutation(
    branch: &StaticGraph,
    target: &str,
    property: &str,
    prefix: Option<&str>,
    suffix: Option<&str>,
) -> GraphMutation {
    GraphMutation::AddSubgraph(AddSubgraphParams {
        subgraph: branch.clone(),
        target_node_id: target.to_string(),
        ontology_property: property.to_string(),
        alias_suffix: suffix.map(String::from),
        alias_prefix: prefix.map(String::from),
        name_prefix: None,
    })
}

fn graft(
    host: &StaticGraph,
    branch: &StaticGraph,
    target: &str,
    prefix: Option<&str>,
    suffix: Option<&str>,
) -> Result<StaticGraph, String> {
    let cards = !host.cards_slice().is_empty();
    mutate_with(
        host,
        vec![graft_mutation(branch, target, HAS_SIGN, prefix, suffix)],
        options(cards, None),
    )
}

/// The ids the graft added, by kind. A node is listed with its alias.
#[derive(Debug, PartialEq, Eq, Clone, Default)]
struct Added {
    nodes: BTreeMap<String, String>,
    nodegroups: BTreeSet<String>,
    edges: BTreeSet<String>,
    cards: BTreeSet<String>,
    widgets: BTreeSet<String>,
}

fn added(before: &StaticGraph, after: &StaticGraph) -> Added {
    let v = |g: &StaticGraph| serde_json::to_value(g).unwrap();
    let (b, a) = (v(before), v(after));
    let ids = |doc: &Value, list: &str, key: &str| -> BTreeSet<String> {
        doc[list]
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| x[key].as_str().unwrap_or("").to_string())
            .collect()
    };
    let new = |list: &str, key: &str| {
        ids(&a, list, key)
            .difference(&ids(&b, list, key))
            .cloned()
            .collect::<BTreeSet<_>>()
    };
    let nodes = new("nodes", "nodeid");
    Added {
        nodes: after
            .nodes_slice()
            .iter()
            .filter(|n| nodes.contains(&n.nodeid))
            .map(|n| (n.nodeid.clone(), n.alias.clone().unwrap_or_default()))
            .collect(),
        nodegroups: new("nodegroups", "nodegroupid"),
        edges: new("edges", "edgeid"),
        cards: new("cards", "cardid"),
        widgets: new("cards_x_nodes_x_widgets", "id"),
    }
}

fn by_alias(g: &StaticGraph, alias: &str) -> String {
    g.find_node_by_alias(alias)
        .unwrap_or_else(|| panic!("no node {alias}"))
        .nodeid
        .clone()
}

/// The id a branch NODE has once grafted: alizarin's own, public derivation
/// (the host's graph id, the node's id in the branch, the attach node, the suffix).
fn grafted_id(host: &str, branch_node: &str, attach: &str, suffix: Option<&str>) -> String {
    alizarin_core::graph_mutator::grafted_id(host, GraftedItem::Node, branch_node, attach, suffix)
}

// ---------------------------------------------------------------------------
// Q1. Same ids across layers?
// ---------------------------------------------------------------------------

#[test]
fn q1_ids_of_a_graft() {
    let t = "q1";
    // Two parties who share nothing but the recipes.
    let (branch_a, branch_b) = (sign_branch(true), sign_branch(true));
    let (host_a, host_b) = (
        skeleton_host("Being", BEING, true),
        skeleton_host("Being", BEING, true),
    );
    assert_eq!(
        serde_json::to_value(&branch_a).unwrap(),
        serde_json::to_value(&branch_b).unwrap(),
        "the branch recipe is deterministic"
    );
    // A branch made with alizarin: its graph id is a function of its NAME and
    // of its being a branch, its node ids of graph id + alias. (A branch
    // exported from Arches has whatever ids Arches gave it; then the FILE is
    // the shared input.) WAS A GAP: a model of the same name had the same id.
    assert_eq!(branch_a.graphid, generate_uuid_v5(("branch", None), "Sign"));
    assert_ne!(
        branch_a.graphid,
        skeleton_host("Sign", SIGN, false).graphid,
        "a model named Sign is another graph"
    );
    assert_eq!(
        by_alias(&branch_a, "sign_meaning"),
        generate_uuid_v5(("graph", Some(&branch_a.graphid)), "node-sign_meaning")
    );

    let a = graft(&host_a, &branch_a, "being", None, None).expect("graft A");
    let b = graft(&host_b, &branch_b, "being", None, None).expect("graft B");
    let ia = added(&host_a, &a);
    note(
        t,
        "graft at the root: added",
        format!(
            "{} nodes {:?}, {} nodegroups, {} edges, {} cards, {} widgets",
            ia.nodes.len(),
            ia.nodes.values().collect::<Vec<_>>(),
            ia.nodegroups.len(),
            ia.edges.len(),
            ia.cards.len(),
            ia.widgets.len()
        ),
    );
    // The branch root is kept as a node (4 nodes, not 3); one edge is new (host -> root).
    assert_eq!(
        (
            ia.nodes.len(),
            ia.nodegroups.len(),
            ia.edges.len(),
            ia.cards.len(),
            ia.widgets.len()
        ),
        (4, 2, 4, 2, 2)
    );
    // YES: every id, and the whole serialised graph, is the same for both.
    assert_eq!(ia, added(&host_b, &b));
    assert_eq!(
        serde_json::to_value(&a).unwrap(),
        serde_json::to_value(&b).unwrap(),
        "two parties, same branch, same host, same attach point"
    );
    note(
        t,
        "two parties, same branch, same host, same attach point: whole graphs equal",
        true,
    );

    // What the ids are made from: the HOST's graph id, the id the thing has
    // IN THE BRANCH, the ATTACH NODE and the alias_suffix. Not the alias, the
    // branch's graph id or publication, the clock, or anything random.
    let host = host_a.graphid.clone();
    let being = by_alias(&a, "being");
    let made = |item: GraftedItem, old: &str| {
        alizarin_core::graph_mutator::grafted_id(&host, item, old, &being, None)
    };
    for n in branch_a.nodes_slice() {
        let alias = n.alias.clone().unwrap();
        assert_eq!(
            by_alias(&a, &alias),
            grafted_id(&host, &n.nodeid, &being, None),
            "{alias}"
        );
    }
    for e in branch_a.edges_slice() {
        assert!(
            ia.edges.contains(&made(GraftedItem::Edge, &e.edgeid)),
            "edge {}",
            e.edgeid
        );
    }
    for c in branch_a.cards_slice() {
        assert!(
            ia.cards.contains(&made(GraftedItem::Card, &c.cardid)),
            "card {}",
            c.cardid
        );
    }
    let (root, meaning, sightings, sighting_note) = (
        by_alias(&a, "sign"),
        by_alias(&a, "sign_meaning"),
        by_alias(&a, "sign_sightings"),
        by_alias(&a, "sighting_note"),
    );
    // The one edge that is not the branch's: host node -> grafted root. Its
    // id is made the same way, from the branch root's id.
    assert!(ia.edges.contains(&made(
        GraftedItem::ConnectingEdge,
        &by_alias(&branch_a, "sign")
    )));
    // Field groups: a nodegroup's id is its grouping node's NEW id. The
    // branch root becomes a group of its own in the host, holding the
    // fields that sat directly under it; its cardinality is the branch's.
    let ng = |g: &StaticGraph, alias: &str| {
        g.find_node_by_alias(alias)
            .unwrap()
            .nodegroup_id
            .clone()
            .unwrap()
    };
    assert_eq!(
        (ng(&a, "sign"), ng(&a, "sign_meaning")),
        (root.clone(), root.clone())
    );
    assert_eq!(
        (ng(&a, "sign_sightings"), ng(&a, "sighting_note")),
        (sightings.clone(), sightings.clone())
    );
    let group = |g: &StaticGraph, id: &str| {
        g.nodegroups_slice()
            .iter()
            .find(|x| x.nodegroupid == id)
            .map(|x| (x.cardinality.clone(), x.parentnodegroup_id.clone()))
            .unwrap()
    };
    note(
        t,
        "the grafted root's field group / the nested one: (cardinality, parent)",
        format!("{:?} / {:?}", group(&a, &root), group(&a, &sightings)),
    );
    assert_eq!(
        group(&a, &root),
        (Some("1".into()), None),
        "one Sign per record: the skeleton branch root is single-valued"
    );
    assert_eq!(
        group(&a, &sightings),
        (Some("n".into()), Some(root.clone()))
    );
    let _ = (meaning, sighting_note);

    // A different attach point: OTHER ids throughout, the same aliases.
    // WAS A GAP: the ids were the same, so two layers that grafted the branch
    // at different places wrote under one set of field ids with different
    // shapes above them. Now they are two sets of fields.
    let at_body = graft(&host_a, &branch_a, "body", None, None).expect("graft at body");
    let ibody = added(&host_a, &at_body);
    assert_eq!(
        ibody
            .nodes
            .keys()
            .filter(|k| ia.nodes.contains_key(*k))
            .count(),
        0
    );
    assert_eq!(
        (
            ibody.nodegroups.intersection(&ia.nodegroups).count(),
            ibody.edges.intersection(&ia.edges).count(),
            ibody.cards.intersection(&ia.cards).count()
        ),
        (0, 0, 0)
    );
    assert_eq!(
        ibody.nodes.values().collect::<BTreeSet<_>>(),
        ia.nodes.values().collect::<BTreeSet<_>>()
    );
    assert_eq!(
        group(&at_body, &by_alias(&at_body, "sign")).1,
        Some(by_alias(&host_a, "body"))
    );
    note(
        t,
        "attach at `body` instead of the root",
        "no id in common; the same aliases; the root group's parent is `body`",
    );

    // alias_prefix: other aliases, the SAME ids. WAS A GAP: the kept root was
    // not prefixed.
    let prefixed = graft(&host_a, &branch_a, "being", Some("omen"), None).expect("prefix");
    let ip = added(&host_a, &prefixed);
    note(
        t,
        "alias_prefix `omen`: aliases",
        format!("{:?}", ip.nodes.values().collect::<BTreeSet<_>>()),
    );
    assert!(ip.nodes.keys().eq(ia.nodes.keys()));
    assert_eq!(
        ip.nodes.values().cloned().collect::<BTreeSet<_>>(),
        [
            "omen_sighting_note",
            "omen_sign",
            "omen_sign_meaning",
            "omen_sign_sightings"
        ]
        .map(String::from)
        .into_iter()
        .collect()
    );

    // alias_suffix: other ids, the SAME aliases (it is a salt for the ids;
    // an alias only changes when it clashes).
    let suffixed = graft(&host_a, &branch_a, "being", None, Some("2")).expect("suffix");
    let is = added(&host_a, &suffixed);
    assert_eq!(
        is.nodes
            .keys()
            .filter(|k| ia.nodes.contains_key(*k))
            .count(),
        0
    );
    assert_eq!(
        is.nodes.values().collect::<BTreeSet<_>>(),
        ia.nodes.values().collect::<BTreeSet<_>>()
    );
    assert_eq!(
        by_alias(&suffixed, "sign_meaning"),
        grafted_id(
            &host,
            &by_alias(&branch_a, "sign_meaning"),
            &being,
            Some("2")
        )
    );
    note(
        t,
        "alias_suffix `2`",
        "every id differs; the aliases do not",
    );

    // Different prior mutations: no effect on the ids. An alias the host
    // already uses renames the grafted field (`_n1`) and keeps its id.
    let cards = options(true, None);
    let unrelated = mutate_with(
        &host_a,
        vec![m(add(None, "height", "number", "1", None, ""))],
        cards.clone(),
    )
    .unwrap();
    assert_eq!(
        added(
            &unrelated,
            &graft(&unrelated, &branch_a, "being", None, None).unwrap()
        ),
        ia
    );
    let clash = mutate_with(
        &host_a,
        vec![m(add(None, "sign_meaning", "number", "1", None, ""))],
        cards.clone(),
    )
    .unwrap();
    let ic = added(
        &clash,
        &graft(&clash, &branch_a, "being", None, None).unwrap(),
    );
    note(
        t,
        "the host already has an alias `sign_meaning`: grafted aliases",
        format!("{:?}", ic.nodes.values().collect::<BTreeSet<_>>()),
    );
    assert!(ic.nodes.keys().eq(ia.nodes.keys()));
    assert_eq!(ic.nodes[&by_alias(&a, "sign_meaning")], "sign_meaning_n1");
    // Asked to (`AliasClash::Refuse`), alizarin refuses instead, naming the alias.
    let refuse = MutatorOptions {
        alias_clash: AliasClash::Refuse,
        ..cards.clone()
    };
    let refused = mutate_with(
        &clash,
        vec![graft_mutation(&branch_a, "being", HAS_SIGN, None, None)],
        refuse,
    )
    .expect_err("refused");
    note(
        t,
        "the same, with alias_clash = Refuse",
        format!("REFUSED: {refused}"),
    );
    assert!(refused.contains("sign_meaning"), "{refused}");

    // The same branch twice into one model at one node, no suffix.
    // WAS A GAP: accepted, and the graph then held each grafted node id
    // twice (11 nodes, 7 distinct ids). Now refused.
    let twice = mutate_with(
        &host_a,
        vec![
            graft_mutation(&branch_a, "being", HAS_SIGN, None, None),
            graft_mutation(&branch_a, "being", HAS_SIGN, None, None),
        ],
        cards.clone(),
    )
    .expect_err("refused");
    note(t, "grafted twice, no suffix", format!("REFUSED: {twice}"));
    assert!(
        twice.contains("already grafted") && twice.contains("alias_suffix"),
        "{twice}"
    );
    let aliases = |g: &StaticGraph| {
        g.nodes_slice()
            .iter()
            .filter_map(|n| n.alias.clone())
            .filter(|x| x.contains("sign") || x.contains("sighting"))
            .collect::<Vec<_>>()
    };
    // With a suffix on the second: distinct ids, clashing aliases get `_n1`.
    // WAS A GAP: the kept root was not renamed, so two nodes were aliased `sign`.
    let twice_suffixed = mutate_with(
        &host_a,
        vec![
            graft_mutation(&branch_a, "being", HAS_SIGN, None, None),
            graft_mutation(&branch_a, "being", HAS_SIGN, None, Some("2")),
        ],
        cards.clone(),
    )
    .expect("twice, suffixed");
    let i2 = added(&host_a, &twice_suffixed);
    note(
        t,
        "grafted twice, the second with suffix `2`: aliases",
        format!("{:?}", aliases(&twice_suffixed)),
    );
    assert_eq!(i2.nodes.len(), 8);
    assert_eq!(i2.nodes.keys().collect::<BTreeSet<_>>().len(), 8);
    assert_eq!(
        (
            i2.nodes.values().filter(|x| *x == "sign").count(),
            i2.nodes.values().filter(|x| *x == "sign_n1").count()
        ),
        (1, 1)
    );
    assert_eq!(
        i2.nodes
            .values()
            .filter(|x| *x == "sign_meaning_n1")
            .count(),
        1
    );

    // Another host model: no id in common. The aliases are the same.
    let spot = skeleton_host("Spot", PLACE_C, true);
    let ispot = added(&spot, &graft(&spot, &branch_a, "spot", None, None).unwrap());
    assert_eq!(
        ispot
            .nodes
            .keys()
            .filter(|k| ia.nodes.contains_key(*k))
            .count(),
        0
    );
    assert_eq!(
        ispot.nodes.values().collect::<BTreeSet<_>>(),
        ia.nodes.values().collect::<BTreeSet<_>>()
    );
    note(
        t,
        "the same branch in another host model",
        "no node id in common; the same aliases",
    );
}

// ---------------------------------------------------------------------------
// Q2. Does branch origin survive? Are class and property kept, and checked?
// ---------------------------------------------------------------------------

#[test]
fn q2_origin_class_and_property() {
    let t = "q2";
    let branch = sign_branch(false);
    let host = skeleton_host("Being", BEING, false);
    let g = graft(&host, &branch, "being", None, None).expect("graft");
    let new = added(&host, &g);
    let publication = branch
        .publication
        .as_ref()
        .and_then(|p| p["publicationid"].as_str())
        .expect("published")
        .to_string();
    // The origin mark is the branch's PUBLICATION id. WAS A GAP: alizarin
    // derived it from the branch's graph id alone, so a changed branch had the
    // same mark. Now it is made from the graph id and the branch's content.
    assert_ne!(
        publication,
        generate_uuid_v5(("publication", Some(&branch.graphid)), &branch.graphid)
    );
    let branch_v2 = mutate_with(
        &branch,
        vec![m(add(
            None,
            "sign_colour",
            "string",
            "1",
            Some(MEANING),
            HAS_MEANING,
        ))],
        options(false, None),
    )
    .unwrap();
    assert_eq!(branch_v2.graphid, branch.graphid);
    assert_ne!(
        branch_v2.publication.as_ref().unwrap()["publicationid"],
        json!(publication),
        "another version, another mark"
    );
    assert_eq!(
        sign_branch(false).publication.as_ref().unwrap()["publicationid"],
        json!(publication),
        "the same content, the same mark"
    );

    // Every grafted node carries it, the kept root too; no host node does.
    for n in g.nodes_slice() {
        note(
            t,
            &format!("node `{}`", n.alias.clone().unwrap_or_default()),
            format!(
                "grafted {} ; sourcebranchpublication_id {:?} ; class {:?} ; parentproperty {:?}",
                new.nodes.contains_key(&n.nodeid),
                n.sourcebranchpublication_id,
                n.ontologyclass,
                n.parentproperty
            ),
        );
        assert_eq!(
            n.sourcebranchpublication_id.as_deref(),
            new.nodes
                .contains_key(&n.nodeid)
                .then_some(publication.as_str()),
            "{:?}",
            n.alias
        );
    }
    // It survives serialisation and the graph file a reader is handed.
    let doc = serde_json::to_value(&g).unwrap();
    let dir = fixture::scratch("graft-q2-graphs");
    std::fs::write(
        dir.join("being.json"),
        json!({"graph": [doc.clone()]}).to_string(),
    )
    .unwrap();
    let loaded = load_graphs(std::slice::from_ref(&dir)).expect("load");
    assert_eq!(
        loaded[0]
            .nodes_slice()
            .iter()
            .filter(|n| n.sourcebranchpublication_id.as_deref() == Some(publication.as_str()))
            .count(),
        4
    );
    // WAS A GAP: the branch's GRAPH id was nowhere in the host. It is now on
    // the grafted root's field group, and only there.
    let from_branch: Vec<&str> = g
        .nodegroups_slice()
        .iter()
        .filter(|x| x.sourcebranch_graph_id.as_deref() == Some(branch.graphid.as_str()))
        .map(|x| x.nodegroupid.as_str())
        .collect();
    assert_eq!(from_branch, vec![by_alias(&g, "sign").as_str()]);
    assert_eq!(
        g.nodegroups_slice()
            .iter()
            .filter(|x| x.sourcebranch_graph_id.is_some())
            .count(),
        1
    );
    // Still not recorded: the attach point as such, the prefix or the suffix
    // that was used; and the publication mark is on nodes only.
    for part in ["nodegroups", "edges", "cards"] {
        assert!(!doc[part].to_string().contains(&publication), "{part}");
    }
    note(t, "origin", "the branch's publication id on the 4 grafted nodes; its graph id on the grafted root's field group; both survive a graph file");

    // A branch that was never published is refused.
    let mut raw = serde_json::to_value(&branch).unwrap();
    raw.as_object_mut().unwrap().remove("publication");
    let mut unpublished: StaticGraph = serde_json::from_value(raw).unwrap();
    unpublished.build_indices();
    let refused = graft(&host, &unpublished, "being", None, None).expect_err("unpublished");
    note(t, "an unpublished branch", format!("REFUSED: {refused}"));
    assert!(refused.contains("must be published"));

    // Classes and properties are carried over unchanged, node by node and
    // edge by edge. The attaching property is put on the new edge only: the
    // kept root's own `parentproperty` stays empty.
    let edge_into = |graph: &StaticGraph, alias: &str| {
        let id = by_alias(graph, alias);
        graph
            .edges_slice()
            .iter()
            .filter(|e| e.rangenode_id == id)
            .map(|e| e.ontologyproperty.clone())
            .collect::<Vec<_>>()
    };
    for n in branch.nodes_slice() {
        let alias = n.alias.clone().unwrap();
        let grafted = g.find_node_by_alias(&alias).unwrap();
        assert_eq!(
            (&grafted.ontologyclass, &grafted.parentproperty),
            (&n.ontologyclass, &n.parentproperty),
            "{alias}"
        );
        if alias != "sign" {
            assert_eq!(edge_into(&g, &alias), edge_into(&branch, &alias), "{alias}");
        }
    }
    assert_eq!(edge_into(&g, "sign"), vec![Some(HAS_SIGN.to_string())]);
    assert_eq!(g.find_node_by_alias("sign").unwrap().parentproperty, None);
    assert_eq!(
        g.find_node_by_alias("sign").unwrap().ontologyclass,
        Some(vec![SIGN.to_string()])
    );
    note(t, "classes and properties", "every grafted node's class and parentproperty and every branch edge's property are the branch's; the attaching property is on the new edge");

    // VALIDATION. `has_sign` runs Being -> Sign in the ontology.
    // WAS A GAP: AddSubgraph checked nothing against the ontology. With a
    // validator it now checks the attaching edge and the branch's inside; a
    // MISSING property or class is refused only when `strict_ontology` is set.
    let spot = skeleton_host("Spot", PLACE_C, false);
    let checked_with =
        |host: &StaticGraph, target: &str, property: &str, branch: &StaticGraph, strict: bool| {
            mutate_with(
                host,
                vec![graft_mutation(branch, target, property, None, None)],
                MutatorOptions {
                    strict_ontology: strict,
                    ..options(false, Some(validator()))
                },
            )
        };
    let checked = |host: &StaticGraph, target: &str, property: &str, branch: &StaticGraph| {
        checked_with(host, target, property, branch, false)
    };
    let odd = create(
        vec![
            json!({"CreateGraph": {"name": "Odd", "is_resource": false, "root_alias": "odd", "root_ontology_class": "urn:o/NoSuchClass"}}),
            add(
                None,
                "odd_value",
                "string",
                "1",
                Some("urn:o/AlsoNoSuchClass"),
                "urn:o/no_such_property",
            ),
        ],
        false,
    );
    for (what, result, accepted) in [
        (
            "has_sign from a Being (valid)",
            checked(&host, "being", HAS_SIGN, &branch),
            true,
        ),
        (
            "has_sign from a Being (valid), strict",
            checked_with(&host, "being", HAS_SIGN, &branch, true),
            true,
        ),
        (
            "has_sign from a Place (wrong domain)",
            checked(&spot, "spot", HAS_SIGN, &branch),
            false,
        ),
        (
            "a property the ontology does not have",
            checked(&host, "being", "urn:o/no_such_property", &branch),
            false,
        ),
        (
            "no property at all",
            checked(&host, "being", "", &branch),
            true,
        ),
        (
            "no property at all, strict",
            checked_with(&host, "being", "", &branch, true),
            false,
        ),
        (
            "a branch whose classes and properties the ontology does not have",
            checked(&host, "being", HAS_SIGN, &odd),
            false,
        ),
    ] {
        note(
            t,
            &format!("AddSubgraph, validator on: {what}"),
            match &result {
                Ok(_) => "ACCEPTED".to_string(),
                Err(e) => format!("REFUSED: {e}"),
            },
        );
        assert_eq!(
            result.is_ok(),
            accepted,
            "{what}: {:?}",
            result.as_ref().err()
        );
    }
    let no_property = checked(&host, "being", "", &branch).unwrap();
    assert_eq!(
        edge_into(&no_property, "sign"),
        vec![None],
        "not strict: an empty property is an edge with none"
    );

    // The same statements made with AddNode ARE checked, when a class AND a
    // property are given and the parent has a class.
    let add_checked = |host: &StaticGraph, class: Option<&str>, property: &str| {
        mutate_with(
            host,
            vec![m(add(None, "a_sign", "semantic", "n", class, property))],
            options(false, Some(validator())),
        )
    };
    let add_strict = |host: &StaticGraph, class: Option<&str>, property: &str| {
        mutate_with(
            host,
            vec![m(add(None, "a_sign", "semantic", "n", class, property))],
            MutatorOptions {
                strict_ontology: true,
                ..options(false, Some(validator()))
            },
        )
    };
    for (what, result, expect) in [
        (
            "Sign via has_sign under a Being",
            add_checked(&host, Some(SIGN), HAS_SIGN),
            None,
        ),
        (
            "Sign via has_sign under a Place",
            add_checked(&spot, Some(SIGN), HAS_SIGN),
            Some("not valid for domain class"),
        ),
        (
            "an unknown class",
            add_checked(&host, Some("urn:o/NoSuchClass"), HAS_SIGN),
            Some("Unknown ontology class"),
        ),
        (
            "an unknown property",
            add_checked(&host, Some(SIGN), "urn:o/no_such_property"),
            Some("not valid for domain class"),
        ),
        // Not strict: a class with no property, and a property with no class, pass.
        (
            "a class and no property",
            add_checked(&host, Some(SIGN), ""),
            None,
        ),
        (
            "no class and an unknown property",
            add_checked(&host, None, "urn:o/no_such_property"),
            None,
        ),
        // WAS A GAP: nothing refused them. `strict_ontology` does.
        (
            "a class and no property, strict",
            add_strict(&host, Some(SIGN), ""),
            Some("strict"),
        ),
        (
            "no class and an unknown property, strict",
            add_strict(&host, None, "urn:o/no_such_property"),
            Some("strict"),
        ),
    ] {
        note(
            t,
            &format!("AddNode, validator on: {what}"),
            match &result {
                Ok(_) => "ACCEPTED".to_string(),
                Err(e) => format!("REFUSED: {e}"),
            },
        );
        match expect {
            None => assert!(result.is_ok(), "{what}"),
            Some(words) => assert!(
                result.as_ref().err().is_some_and(|e| e.contains(words)),
                "{what}: {result:?}"
            ),
        }
    }

    // The validator asked directly, as a caller had to before alpha.154.
    // It answers the attaching edge correctly, and waves through a host node
    // that has no class (the fixture world's models have none).
    let v = validator();
    let classes = |g: &StaticGraph| g.get_root().ontologyclass.clone().unwrap_or_default();
    assert!(v
        .validate_edge_multi(&classes(&host), HAS_SIGN, &classes(&branch))
        .is_ok());
    let wrong = v.validate_edge_multi(&classes(&spot), HAS_SIGN, &classes(&branch));
    note(
        t,
        "validate_edge_multi(Place, has_sign, Sign)",
        format!("{wrong:?}"),
    );
    assert!(matches!(
        wrong,
        Err(alizarin_core::OntologyValidationDetail::InvalidDomainForProperty { .. })
    ));
    assert!(
        v.validate_edge_multi(&[], HAS_SIGN, &classes(&branch))
            .is_ok(),
        "no class on the host node: not checked"
    );
}

// ---------------------------------------------------------------------------
// Q3. One branch in two host models: can a stack be asked about its fields?
// ---------------------------------------------------------------------------

/// A model of the structured fixture world, its root given `classes` (the
/// fixture's graphs carry none; graphs are handed to a reader from outside).
fn fixture_host(id: &str, classes: &[&str]) -> StaticGraph {
    let mut doc = graphs().into_iter().find(|(g, _)| *g == id).unwrap().1;
    let g = &mut doc["graph"][0];
    g["root"]["ontologyclass"] = json!(classes);
    g["nodes"][0]["ontologyclass"] = json!(classes);
    let mut g: StaticGraph = serde_json::from_value(g.clone()).expect("graph");
    g.build_indices();
    g
}

fn text(t: &str) -> Value {
    json!({"en": {"value": t, "direction": "ltr"}})
}
fn a_tile(id: &str, record: &str, nodegroup: &str, parent: Option<&str>, data: Value) -> Value {
    json!({"tileid": id, "nodegroup_id": nodegroup, "parenttile_id": parent, "resourceinstance_id": record,
           "sortorder": 0, "provisionaledits": null, "data": data})
}
fn record(graph: &str, id: &str, name: &str, tiles: Vec<Value>) -> Value {
    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": graph, "name": name, "legacyid": null,
            "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
           "tiles": tiles})
}
fn tid(n: u8) -> String {
    format!("91000000-0000-4000-8000-0000000000{n:02}")
}

/// Emit an overlay head from `graphs` and `records` (graph id → records), as
/// `remember` does (the pattern of `schema_realignment.rs`). `(head, graphs dir)`.
fn overlay(
    tag: &str,
    graphs: &[&StaticGraph],
    records: Vec<(&str, Vec<Value>)>,
) -> (PathBuf, PathBuf) {
    let src = fixture::scratch(&format!("graft-{tag}-in"));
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
    let out = fixture::scratch(&format!("graft-{tag}-out"));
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
        ComposeMode::Contribute,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .unwrap_or_else(|e| panic!("emit {tag}: {e}"));
    (out, src.join("graphs"))
}

fn manifest(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap()
}

fn has(path: &str) -> Expr {
    Expr::HasValue { path: path.into() }
}

fn ids(
    duck: &DuckReader,
    model: impl Into<ModelRef>,
    graph: &StaticGraph,
    linked: &[&StaticGraph],
    cond: Expr,
) -> Result<Vec<String>, String> {
    let q = Query {
        model: model.into(),
        r#where: Some(cond),
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let mut ids = duck
        .resolve_ids_linked_expanding(
            &q,
            graph,
            linked,
            &default_registry(),
            &OntologyExpansion::default(),
        )
        .map_err(|e| e.to_string())?;
    ids.sort();
    Ok(ids)
}

fn who(id: &str) -> String {
    for (i, name) in [
        (npc(1), "Alder"),
        (npc(2), "Marta"),
        (npc(3), "Hroth"),
        (npc(4), "Ysolde"),
        (place(1), "Hollowmere"),
        (place(2), "Marrow Ford"),
        (place(3), "Cael Tower"),
    ] {
        if id == i {
            return name.into();
        }
    }
    id.chars().take(8).collect()
}
fn show(r: &Result<Vec<String>, String>) -> String {
    match r {
        Ok(ids) => format!("{:?}", ids.iter().map(|i| who(i)).collect::<Vec<_>>()),
        Err(e) => format!("REFUSED: {}", e.chars().take(200).collect::<String>()),
    }
}

fn session(layers: Vec<PathBuf>, graphs: Vec<PathBuf>) -> Session {
    Session::open(&Config {
        layers,
        graphs,
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("session")
}

struct World {
    base: PathBuf,
    base_graphs: PathBuf,
    ov: PathBuf,
    ov_graphs: PathBuf,
    branch: StaticGraph,
    npc0: StaticGraph,
    place0: StaticGraph,
    npc_s: StaticGraph,
    place_s: StaticGraph,
}

/// The base head of the structured world (models without the branch), and a
/// contributing layer whose NPC and Place graphs both carry the Sign branch at
/// their root (in Place under `place_prefix`, if given). Brother Alder and
/// Hroth (NPCs) and Hollowmere (a Place) are given a sign; Alder's has a
/// sighting.
fn world_with_signs(tag: &str, place_prefix: Option<&str>) -> World {
    let (base, base_graphs) = head().clone();
    let branch = sign_branch(false);
    let npc0 = fixture_host(G_NPC, &[BEING, THING]);
    let place0 = fixture_host(G_PLACE, &[PLACE_C, THING]);
    let npc_s = graft(&npc0, &branch, "npc", None, None).expect("graft into NPC");
    let place_s = graft(&place0, &branch, "place", place_prefix, None).expect("graft into Place");
    // By the id the branch field has in each host, whatever it is called there.
    let field = |g: &StaticGraph, alias: &str| {
        grafted_id(
            &g.graphid,
            &by_alias(&branch, alias),
            &g.get_root().nodeid,
            None,
        )
    };
    let sign = |g: &StaticGraph, record: &str, n: u8, meaning: &str| {
        a_tile(
            &tid(n),
            record,
            &field(g, "sign"),
            None,
            json!({field(g, "sign_meaning"): text(meaning)}),
        )
    };
    let (ov, ov_graphs) = overlay(
        tag,
        &[&npc_s, &place_s],
        vec![
            (
                G_NPC,
                vec![
                    record(
                        G_NPC,
                        &npc(1),
                        "Brother Alder",
                        vec![
                            sign(&npc_s, &npc(1), 1, "a horse's head"),
                            a_tile(
                                &tid(2),
                                &npc(1),
                                &field(&npc_s, "sign_sightings"),
                                Some(&tid(1)),
                                json!({field(&npc_s, "sighting_note"): text("seen at the ford")}),
                            ),
                        ],
                    ),
                    record(
                        G_NPC,
                        &npc(3),
                        "Hroth",
                        vec![sign(&npc_s, &npc(3), 3, "a broken oar")],
                    ),
                ],
            ),
            (
                G_PLACE,
                vec![record(
                    G_PLACE,
                    &place(1),
                    "Hollowmere",
                    vec![sign(&place_s, &place(1), 4, "a nag's head on a board")],
                )],
            ),
        ],
    );
    World {
        base,
        base_graphs,
        ov,
        ov_graphs,
        branch,
        npc0,
        place0,
        npc_s,
        place_s,
    }
}

/// PROTOTYPE, test only: every record with a value in a field OF THE BRANCH,
/// whatever model hosts it, wherever it is attached and whatever it is called
/// there. From the published branch and the model graphs alone: a host's
/// grafted root is the field group that names the branch's graph id; the node
/// above it is the attach node; the field's id is alizarin's `grafted_id` of
/// (host graph, branch node, attach node), checked against the origin mark;
/// then one ordinary alias query per graft, united. Nothing is read from the
/// head that is not read today.
fn records_with_branch_field(
    duck: &DuckReader,
    branch: &StaticGraph,
    branch_alias: &str,
    hosts: &[StaticGraph],
) -> (Vec<String>, Vec<String>) {
    let publication = branch.publication.as_ref().unwrap()["publicationid"]
        .as_str()
        .unwrap()
        .to_string();
    let field = by_alias(branch, branch_alias);
    let (mut all, mut called) = (BTreeSet::new(), Vec::new());
    for g in hosts {
        for root in g
            .nodegroups_slice()
            .iter()
            .filter(|x| x.sourcebranch_graph_id.as_deref() == Some(branch.graphid.as_str()))
        {
            let Some(attach) = g
                .edges_slice()
                .iter()
                .find(|e| e.rangenode_id == root.nodegroupid)
                .map(|e| e.domainnode_id.clone())
            else {
                continue;
            };
            let id = grafted_id(&g.graphid, &field, &attach, None);
            let Some(node) = g.nodes_slice().iter().find(|n| {
                n.nodeid == id
                    && n.sourcebranchpublication_id.as_deref() == Some(publication.as_str())
            }) else {
                continue;
            };
            let alias = node.alias.clone().unwrap();
            all.extend(ids(duck, g.graphid.as_str(), g, &[], has(&alias)).unwrap());
            called.push(alias);
        }
    }
    (all.into_iter().collect(), called)
}

fn count(answer: &Value) -> Option<u64> {
    answer["count"].as_u64()
}

#[test]
fn q3_a_branch_field_across_two_hosts() {
    let t = "q3";
    let w = world_with_signs("q3", None);
    // A contributing layer whose graphs carry the graft, over a base built
    // from the ungrafted models: the stack opens.
    let dirs = [w.base.as_path(), w.ov.as_path()];
    let duck = DuckReader::open_layers(&dirs).expect("opens");
    let (npc_field, place_field) = (
        by_alias(&w.npc_s, "sign_meaning"),
        by_alias(&w.place_s, "sign_meaning"),
    );
    note(
        t,
        "grafted `sign_meaning` node id in NPC / in Place",
        format!("{npc_field} / {place_field}"),
    );
    assert_ne!(
        npc_field, place_field,
        "one branch field, two ids: nothing stored says they are the same field"
    );
    // The head holds no schema: no key of the layer's manifest names the
    // graph, the graft or the branch. Its one trace of the graft is the
    // grafted root groups among the single-valued field groups.
    let man = manifest(&w.ov);
    note(
        t,
        "overlay manifest keys",
        format!("{:?}", man.as_object().unwrap().keys().collect::<Vec<_>>()),
    );
    let publication = w.branch.publication.as_ref().unwrap()["publicationid"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        !man.to_string().contains(&publication) && !man.to_string().contains(&w.branch.graphid)
    );
    let single: Vec<&str> = man["compose"]["single_nodegroups"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(
        single.contains(&by_alias(&w.npc_s, "sign").as_str())
            && single.contains(&by_alias(&w.place_s, "sign").as_str())
    );
    assert!(!single.contains(&by_alias(&w.npc_s, "sign_sightings").as_str()));

    // Per model, by alias, with the grafted graph: yes.
    let (alder, hroth, hollowmere) = (npc(1), npc(3), place(1));
    let run =
        |what: &str, model: ModelRef, graph: &StaticGraph, linked: &[&StaticGraph], cond: Expr| {
            let r = ids(&duck, model, graph, linked, cond);
            note(t, &format!("IR, {what}"), show(&r));
            r
        };
    assert_eq!(
        run(
            "model NPC, has_value sign_meaning (grafted graph)",
            G_NPC.into(),
            &w.npc_s,
            &[],
            has("sign_meaning")
        )
        .unwrap(),
        vec![alder.clone(), hroth.clone()]
    );
    assert_eq!(
        run(
            "model Place, has_value sign_meaning (grafted graph)",
            G_PLACE.into(),
            &w.place_s,
            &[],
            has("sign_meaning")
        )
        .unwrap(),
        vec![hollowmere.clone()]
    );
    assert_eq!(
        run(
            "model NPC, has_value sighting_note (nested)",
            G_NPC.into(),
            &w.npc_s,
            &[],
            has("sighting_note")
        )
        .unwrap(),
        vec![alder.clone()]
    );
    assert_eq!(
        run(
            "model NPC, text `horse`",
            G_NPC.into(),
            &w.npc_s,
            &[],
            Expr::Text {
                query: "horse".into(),
                fields: vec![],
                mode: Default::default()
            }
        )
        .unwrap(),
        vec![alder.clone()]
    );
    // The base's own fields answer as before.
    assert_eq!(
        run(
            "model NPC, a base field (grafted graph)",
            G_NPC.into(),
            &w.npc_s,
            &[],
            has("standing")
        )
        .unwrap(),
        vec![alder.clone(), hroth.clone()]
    );
    // With the base's graph the field does not exist: a refusal.
    assert!(run(
        "model NPC, has_value sign_meaning (BASE graph)",
        G_NPC.into(),
        &w.npc0,
        &[],
        has("sign_meaning")
    )
    .unwrap_err()
    .contains("unknown path alias"));

    // Across both hosts in one query: only through a class BOTH ROOTS carry,
    // and only because the field has the same alias in both.
    let everyone = vec![alder.clone(), hroth.clone(), hollowmere.clone()];
    assert_eq!(
        run(
            "model {class Thing}, has_value sign_meaning, both grafted",
            by_class(THING),
            &w.npc_s,
            &[&w.place_s],
            has("sign_meaning")
        )
        .unwrap(),
        everyone
    );
    assert_eq!(
        run(
            "model {class Being}, has_value sign_meaning",
            by_class(BEING),
            &w.npc_s,
            &[&w.place_s],
            has("sign_meaning")
        )
        .unwrap(),
        vec![alder.clone(), hroth.clone()]
    );
    // GAP: one model of the class without the branch refuses the whole query.
    assert!(run(
        "model {class Thing}, has_value sign_meaning, Place NOT grafted",
        by_class(THING),
        &w.npc_s,
        &[&w.place0],
        has("sign_meaning")
    )
    .unwrap_err()
    .contains("unknown path alias"));
    // GAP: the branch's own class names no model. A class reaches a model
    // through its ROOT only; "everything that has a Sign" cannot be said.
    assert!(run(
        "model {class Sign} (the BRANCH's class)",
        by_class(SIGN),
        &w.npc_s,
        &[&w.place_s],
        has("sign_meaning")
    )
    .unwrap_err()
    .contains("no supplied model has class"));

    // By branch origin: nothing in Rós Madair reads it. The prototype.
    let hosts = load_graphs(std::slice::from_ref(&w.ov_graphs)).expect("the layer's graph files");
    let (found, called) = records_with_branch_field(&duck, &w.branch, "sign_meaning", &hosts);
    note(
        t,
        "PROTOTYPE: records with a value in the branch's `sign_meaning`",
        format!(
            "{:?} (called {called:?})",
            found.iter().map(|i| who(i)).collect::<Vec<_>>()
        ),
    );
    assert_eq!(found, everyone);

    // The MCP tools, handed the layer's graphs before the base's.
    let s = session(
        vec![w.base.clone(), w.ov.clone()],
        vec![w.ov_graphs.clone(), w.base_graphs.clone()],
    );
    let ask = |what: &str, tool: &str, args: Value| {
        let r = call(&s, tool, args);
        note(
            t,
            &format!("MCP {what}"),
            match &r {
                Ok(v) => short(v, 420),
                Err(e) => format!("REFUSED: {}", e.chars().take(300).collect::<String>()),
            },
        );
        r
    };
    // `browse` lists the grafted fields with class and property, under the
    // kept root; nothing says they came from a branch.
    let browse = ask("browse npc", "browse", json!({"model": "npc"})).unwrap();
    let grafted: Vec<&Value> = browse["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["path"].as_str().is_some_and(|p| p.starts_with("sign.")))
        .collect();
    note(
        t,
        "MCP browse npc: the grafted fields",
        format!("{grafted:?}"),
    );
    assert_eq!(grafted.len(), 2);
    assert_eq!(
        (
            grafted[0]["id"].as_str(),
            grafted[0]["class"].as_str(),
            grafted[0]["property"].as_str()
        ),
        (Some("sign_meaning"), Some(MEANING), Some(HAS_MEANING))
    );
    assert!(!browse.to_string().contains(&publication));
    let has_sign =
        |model: Value, path: Value| json!({"model": model, "where": {"has_value": {"path": path}}});
    assert_eq!(
        count(
            &ask(
                "query npc has_value sign_meaning",
                "query",
                has_sign(json!("npc"), json!("sign_meaning"))
            )
            .unwrap()
        ),
        Some(2)
    );
    assert_eq!(
        count(
            &ask(
                "query place has_value sign_meaning",
                "query",
                has_sign(json!("place"), json!("sign_meaning"))
            )
            .unwrap()
        ),
        Some(1)
    );
    // Across hosts: by the shared root class and the shared alias.
    let across = ask(
        "query {class Thing} has_value sign_meaning",
        "query",
        has_sign(json!({"class": THING}), json!("sign_meaning")),
    )
    .unwrap();
    assert_eq!(
        (count(&across), &across["models"]),
        (Some(3), &json!(["NPC", "Place"]))
    );
    // By ontology property (the server turns it into the one alias it names).
    assert_eq!(
        count(
            &ask(
                "query npc has_value {property has_meaning}",
                "query",
                has_sign(json!("npc"), json!({"property": HAS_MEANING}))
            )
            .unwrap()
        ),
        Some(2)
    );
    assert_eq!(
        count(
            &ask(
                "query {class Thing} has_value {property has_meaning}",
                "query",
                has_sign(json!({"class": THING}), json!({"property": HAS_MEANING}))
            )
            .unwrap()
        ),
        Some(3)
    );
    // By a guess with the field's class: within one model it resolves...
    assert_eq!(
        count(
            &ask(
                "query npc has_value {guess sign, class Meaning, property has_meaning}",
                "query",
                has_sign(
                    json!("npc"),
                    json!({"guess": "sign", "class": MEANING, "property": HAS_MEANING})
                )
            )
            .unwrap()
        ),
        Some(2)
    );
    // GAP: ...across the two hosts it asks the caller to choose between "NPC
    // > Sign > sign_meaning" and "Place > Sign > sign_meaning": to the
    // resolver they are two fields that happen to share a name.
    let choice = ask(
        "query {class Thing} has_value {guess sign meaning, class Meaning}",
        "query",
        has_sign(
            json!({"class": THING}),
            json!({"guess": "sign meaning", "class": MEANING}),
        ),
    )
    .unwrap();
    assert!(choice.get("needs_choice").is_some() && count(&choice).is_none());
    // GAP: the branch's class is no model.
    let no_model = ask(
        "query {guess sign, class Sign}",
        "query",
        json!({"model": {"guess": "sign", "class": SIGN}}),
    )
    .unwrap();
    assert!(no_model.to_string().contains("no model carries this class"));
    // `find` (names and text, every model) reaches the values in both hosts.
    let found = ask("find `head`", "find", json!({"name": "head"})).unwrap();
    let mut names: Vec<&str> = found["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    names.sort();
    assert_eq!(names, vec!["Brother Alder", "Hollowmere"]);
    // `browse` by description lists the field once per host.
    let near = ask(
        "browse describe `sign meaning`",
        "browse",
        json!({"describe": "sign meaning"}),
    )
    .unwrap();
    assert_eq!(
        near["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["id"] == "sign_meaning")
            .count(),
        2
    );
    // Reads: the base's values and the layer's grafted values in one record.
    let got = ask("get Alder", "get", json!({"id": alder})).unwrap();
    note(t, "MCP get Alder: record", &got["record"]);
    assert_eq!(
        got["record"]["sign"],
        json!({"sign_meaning": "a horse's head", "sign_sightings": [{"sighting_note": "seen at the ford"}]})
    );
    assert_eq!(got["record"]["standing_group"]["standing"], "Trusted");
    let scene = ask("scene Alder", "scene", json!({"about": alder})).unwrap();
    assert_eq!(
        scene["entities"][0]["fields"]["sign_meaning"],
        "a horse's head"
    );

    // GAP (seen before, `schema_realignment.rs` s2): a reader handed only
    // the base's graphs shows the record WITHOUT the sign and says nothing;
    // a query on the field finds no such field. The text index still finds
    // the value, so `find` names a record whose `get` does not show why.
    let s0 = session(
        vec![w.base.clone(), w.ov.clone()],
        vec![w.base_graphs.clone()],
    );
    assert!(!call(&s0, "get", json!({"id": alder}))
        .unwrap()
        .to_string()
        .contains("horse"));
    assert!(
        call(&s0, "query", has_sign(json!("npc"), json!("sign_meaning")))
            .unwrap()
            .get("needs_choice")
            .is_some()
    );
    assert_eq!(
        call(&s0, "find", json!({"name": "horse's head"})).unwrap()["candidates"][0]["name"],
        "Brother Alder"
    );
    let tiles = duck.resource_tiles(&alder).unwrap();
    assert_eq!(
        (
            tiles.len(),
            tiles
                .iter()
                .filter(|x| x.nodegroup_id == by_alias(&w.npc_s, "sign")
                    || x.nodegroup_id == by_alias(&w.npc_s, "sign_sightings"))
                .count()
        ),
        (8, 2)
    );
    for (which, g, shown) in [
        ("base graph", &w.npc0, false),
        ("grafted graph", &w.npc_s, true),
    ] {
        let tree = duck
            .hydrate(&alder, g, &["en"])
            .expect("hydrate")
            .to_string();
        note(
            t,
            &format!("duck hydrate Alder with the {which}"),
            format!(
                "sign {} sighting {} base ties {}",
                tree.contains("horse"),
                tree.contains("ford"),
                tree.contains("tie_kind")
            ),
        );
        assert_eq!(
            (
                tree.contains("horse"),
                tree.contains("ford"),
                tree.contains("tie_kind")
            ),
            (shown, shown, true)
        );
    }
}

/// The same, with the branch under an alias prefix in ONE of the hosts (as a
/// clash, or a second graft, would also rename it).
#[test]
fn q3b_the_field_is_called_something_else_in_one_host() {
    let t = "q3b";
    let w = world_with_signs("q3b", Some("omen"));
    assert!(
        w.place_s.find_node_by_alias("sign_meaning").is_none()
            && w.place_s.find_node_by_alias("omen_sign_meaning").is_some()
    );
    let dirs = [w.base.as_path(), w.ov.as_path()];
    let duck = DuckReader::open_layers(&dirs).expect("opens");
    let everyone = vec![npc(1), npc(3), place(1)];
    // GAP: the class + alias route is gone.
    let by_alias_route = ids(
        &duck,
        by_class(THING),
        &w.npc_s,
        &[&w.place_s],
        has("sign_meaning"),
    );
    note(
        t,
        "IR, model {class Thing}, has_value sign_meaning",
        show(&by_alias_route),
    );
    assert!(by_alias_route.unwrap_err().contains("unknown path alias"));
    let s = session(
        vec![w.base.clone(), w.ov.clone()],
        vec![w.ov_graphs.clone(), w.base_graphs.clone()],
    );
    for (what, path) in [
        ("{property has_meaning}", json!({"property": HAS_MEANING})),
        (
            "{guess sign meaning, class Meaning}",
            json!({"guess": "sign meaning", "class": MEANING}),
        ),
    ] {
        let r = call(
            &s,
            "query",
            json!({"model": {"class": THING}, "where": {"has_value": {"path": path}}}),
        );
        note(
            t,
            &format!("MCP query {{class Thing}} has_value {what}"),
            match &r {
                Ok(v) => short(v, 700),
                Err(e) => format!("REFUSED: {}", e.chars().take(400).collect::<String>()),
            },
        );
        // GAP: neither runs; both come back asking which of the two fields
        // is meant. Outside a link hop the IR takes ONE alias.
        let r = r.expect("an answer, not an error");
        assert!(
            r.get("needs_choice").is_some() && count(&r).is_none(),
            "{what}"
        );
    }
    // The prototype is indifferent to the alias: it goes by the id.
    let hosts = load_graphs(std::slice::from_ref(&w.ov_graphs)).unwrap();
    let (found, called) = records_with_branch_field(&duck, &w.branch, "sign_meaning", &hosts);
    note(
        t,
        "PROTOTYPE: records with a value in the branch's `sign_meaning`",
        format!(
            "{:?} (called {called:?})",
            found.iter().map(|i| who(i)).collect::<Vec<_>>()
        ),
    );
    assert_eq!(found, everyone);
    let mut called = called;
    called.sort();
    assert_eq!(called, vec!["omen_sign_meaning", "sign_meaning"]);
}

// ---------------------------------------------------------------------------
// On the way: `remember`, handed the grafted graphs.
// ---------------------------------------------------------------------------

#[test]
fn o1_remember_writes_to_grafted_fields() {
    let t = "o1";
    let w = world_with_signs("o1", None);
    // The base alone, the GRAFTED graphs, and a memory.
    let mut s = session(
        vec![w.base.clone()],
        vec![w.ov_graphs.clone(), w.base_graphs.clone()],
    );
    let dir = fixture::scratch("graft-o1-memory");
    s.attach_memory(&dir, None).expect("attach");
    let say = |s: &mut Session, what: &str, args: Value| {
        let r = call_mut(s, "remember", args);
        note(
            t,
            what,
            match &r {
                Ok(v) => short(v, 500),
                Err(e) => format!("REFUSED: {e}"),
            },
        );
        r
    };
    let fact = |about: String, field: &str, value: &str| json!({"facts": [{"about": about, "set": {field: value}}]});
    // It writes under a grafted field as under any other.
    let first = say(
        &mut s,
        "Ysolde sign_meaning",
        fact(npc(4), "sign_meaning", "a white hart"),
    )
    .expect("written");
    let sign_tile = first["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    // The grafted root group is single-valued (the branch's cardinality), so
    // a second sign on the record is refused unless it replaces.
    assert!(say(
        &mut s,
        "Ysolde a second sign_meaning",
        fact(npc(4), "sign_meaning", "a black hound")
    )
    .unwrap_err()
    .contains("single-valued"));
    // A field of the nested group is filed under the record's sign.
    let nested = say(
        &mut s,
        "Ysolde sighting_note",
        fact(npc(4), "sighting_note", "over the mill door"),
    )
    .expect("written");
    assert_eq!(
        nested["remembered"][0]["tiles"][0]["under"],
        json!(sign_tile)
    );
    // The other host.
    say(
        &mut s,
        "Cael Tower sign_meaning (the other host)",
        fact(place(3), "sign_meaning", "three crows"),
    )
    .expect("written");
    let got = call(&s, "get", json!({"id": npc(4)})).unwrap();
    note(t, "get Ysolde: record", &got["record"]);
    assert_eq!(
        got["record"]["sign"],
        json!({"sign_meaning": "a white hart", "sign_sightings": [{"sighting_note": "over the mill door"}]})
    );
    let across = call(
        &s,
        "query",
        json!({"model": {"class": THING}, "where": {"has_value": {"path": "sign_meaning"}}}),
    )
    .unwrap();
    note(
        t,
        "query {class Thing} has_value sign_meaning",
        short(&across, 300),
    );
    assert_eq!(count(&across), Some(2));
    // GAP: `remember` grafts nothing itself and validates nothing against an
    // ontology. Handed the base's graphs it does not know the field.
    let mut s0 = session(vec![w.base.clone()], vec![w.base_graphs.clone()]);
    s0.attach_memory(&fixture::scratch("graft-o1-memory0"), None)
        .expect("attach");
    let unknown = say(
        &mut s0,
        "BASE graphs: Ysolde sign_meaning",
        fact(npc(4), "sign_meaning", "a white hart"),
    )
    .unwrap();
    assert!(unknown.get("needs_choice").is_some());
}
