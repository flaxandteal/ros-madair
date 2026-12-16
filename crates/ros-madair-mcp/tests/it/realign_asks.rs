// SPDX-License-Identifier: AGPL-3.0-or-later
//! What alizarin-core does with the mutations a schema REVIEW would use
//! (retype a field, move it, give it a term list), pinned as it is. These
//! began as the evidence behind `docs/alizarin-handoff-realign.md`, each
//! stating a fault found in 2.0.0-alpha.154. alizarin answered them in
//! alpha.155 and 156; each test now states the ANSWER, so a release that
//! goes back on it fails here.
//!
//! Run: `cargo test -j2 --release -p ros-madair-mcp --test it realign_asks:: -- --nocapture --test-threads=1`

use alizarin_core::graph::StaticGraph;
use alizarin_core::graph_mutator::{
    apply_mutations, apply_mutations_create_from_json, GraphMutation, MutatorOptions,
};
use alizarin_core::OntologyValidator;
use serde_json::{json, Value};

const BEING: &str = "urn:o/Being";
const PLACE: &str = "urn:o/Place";
const NAME: &str = "urn:o/Name";
const KIND: &str = "urn:o/Kind";
const HAS_NAME: &str = "urn:o/has_name";
const HAS_KIND: &str = "urn:o/has_kind";
const LIVES_AT: &str = "urn:o/lives_at";
/// A term list the tests tell alizarin of; `NO_LIST` is one nobody knows.
const KINDS: &str = "e1000000-0000-4000-8000-000000000003";
const NO_LIST: &str = "00000000-0000-0000-0000-000000000000";

/// `has_name` Being -> Name; `has_kind` Being -> Kind; `lives_at` Being -> Place.
const ONT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
         xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#" xml:base="urn:o/">
  <rdfs:Class rdf:about="Being"/>
  <rdfs:Class rdf:about="Place"/>
  <rdfs:Class rdf:about="Name"/>
  <rdfs:Class rdf:about="Kind"/>
  <rdf:Property rdf:about="has_name"><rdfs:domain rdf:resource="Being"/><rdfs:range rdf:resource="Name"/></rdf:Property>
  <rdf:Property rdf:about="has_kind"><rdfs:domain rdf:resource="Being"/><rdfs:range rdf:resource="Kind"/></rdf:Property>
  <rdf:Property rdf:about="lives_at"><rdfs:domain rdf:resource="Being"/><rdfs:range rdf:resource="Place"/></rdf:Property>
</rdf:RDF>"#;

fn note(test: &str, what: &str, saw: impl std::fmt::Display) {
    eprintln!("ASK|{test}|{what}|{saw}");
}

fn strict() -> MutatorOptions {
    MutatorOptions {
        autocreate_card: false,
        autocreate_widget: false,
        ontology_validator: Some(std::sync::Arc::new(
            OntologyValidator::from_rdfs_xml(&[ONT]).expect("ontology"),
        )),
        strict_ontology: true,
        skip_publication: true,
        ..Default::default()
    }
}

fn add(
    parent: Option<&str>,
    alias: &str,
    datatype: &str,
    class: &str,
    property: &str,
    config: Value,
) -> Value {
    json!({"AddNode": {"parent_alias": parent, "alias": alias, "name": alias, "cardinality": "1", "datatype": datatype,
        "ontology_class": class, "parent_property": property, "description": null, "config": config, "options": {}}})
}

fn model(name: &str, class: &str) -> StaticGraph {
    let mut g = apply_mutations_create_from_json(
        &json!({"mutations": [
            {"CreateGraph": {"name": name, "is_resource": true, "root_alias": name.to_lowercase(), "root_ontology_class": class}},
        ], "options": {"autocreate_card": false, "autocreate_widget": false}})
        .to_string(),
        None,
    )
    .expect("create");
    g.build_indices();
    g
}

fn run(g: &StaticGraph, mutation: Value) -> Result<StaticGraph, String> {
    run_with(g, mutation, strict())
}

/// Strict, and told of these models and of one term list (`KINDS`).
fn knowing(models: &[&StaticGraph]) -> MutatorOptions {
    let mut concepts = alizarin_core::rdm_cache::RdmCache::new();
    concepts.add_collection(alizarin_core::rdm_cache::RdmCollection::new(
        KINDS.to_string(),
    ));
    MutatorOptions {
        target_graphs: models
            .iter()
            .map(|g| std::sync::Arc::new((*g).clone()))
            .collect(),
        target_concepts: Some(std::sync::Arc::new(concepts)),
        ..strict()
    }
}

fn run_with(
    g: &StaticGraph,
    mutation: Value,
    options: MutatorOptions,
) -> Result<StaticGraph, String> {
    let m: GraphMutation = serde_json::from_value(mutation).expect("a mutation");
    apply_mutations(g, vec![m], options).map(|mut g| {
        g.build_indices();
        g
    })
}

fn said(r: &Result<StaticGraph, String>) -> String {
    match r {
        Ok(_) => "ACCEPTED".into(),
        Err(e) => format!("REFUSED: {e}"),
    }
}

fn node<'a>(g: &'a StaticGraph, alias: &str) -> &'a alizarin_core::graph::StaticNode {
    g.nodes_slice()
        .iter()
        .find(|n| n.alias.as_deref() == Some(alias))
        .expect("the node")
}

/// A1 (hand-off item 3). `AddNode` checks the edge when it is made, and now
/// `UpdateNode` and `ChangeNodeType` check it again as it will be.
#[test]
fn a1_retyping_a_node_is_checked_against_the_ontology() {
    let t = "a1";
    let host = model("Being", BEING);
    let made = run(
        &host,
        add(None, "byname", "string", NAME, HAS_NAME, Value::Null),
    )
    .expect("a valid field");
    let wrong = run(
        &host,
        add(None, "byname", "string", PLACE, HAS_NAME, Value::Null),
    );
    note(t, "AddNode: a Place by has_name", said(&wrong));
    assert!(wrong.is_err());

    let update_class = run(
        &made,
        json!({"UpdateNode": {"node_id": "byname", "ontology_class": PLACE, "options": {}}}),
    );
    note(
        t,
        "UpdateNode: class to Place, property still has_name",
        said(&update_class),
    );
    let update_property = run(
        &made,
        json!({"UpdateNode": {"node_id": "byname", "parent_property": LIVES_AT, "options": {}}}),
    );
    note(
        t,
        "UpdateNode: property to lives_at, class still Name",
        said(&update_property),
    );
    let update_both = run(
        &made,
        json!({"UpdateNode": {"node_id": "byname", "ontology_class": PLACE, "parent_property": LIVES_AT, "options": {}}}),
    );
    note(
        t,
        "UpdateNode: class to Place and property to lives_at",
        said(&update_both),
    );
    let update_unknown = run(
        &made,
        json!({"UpdateNode": {"node_id": "byname", "ontology_class": "urn:o/NoSuchClass", "options": {}}}),
    );
    note(
        t,
        "UpdateNode: class to one the ontology lacks",
        said(&update_unknown),
    );
    let retype = run_with(
        &made,
        json!({"ChangeNodeType": {"node_id": "byname", "datatype": "concept", "ontology_class": "urn:o/NoSuchClass", "parent_property": "urn:o/no_such_property", "options": {}}}),
        knowing(&[]),
    );
    note(
        t,
        "ChangeNodeType: to concept, an unknown class and property",
        said(&retype),
    );

    assert!(
        update_class.is_err(),
        "the edge is re-checked when the class changes"
    );
    assert!(
        update_property.is_err(),
        "the edge is re-checked when the property changes"
    );
    assert!(
        update_both.is_ok(),
        "a change that leaves a valid edge is taken: {}",
        said(&update_both)
    );
    assert!(
        update_unknown.is_err(),
        "an unknown class is refused by UpdateNode"
    );
    assert!(
        retype.is_err(),
        "ChangeNodeType is checked as UpdateNode is"
    );
}

/// A2 (item 4). What a node's config points at is checked under strict: a
/// link field's target models (known, and of the node's class or beneath
/// it), a term field's collection (known).
#[test]
fn a2_what_a_link_or_a_term_field_points_at_is_checked() {
    let t = "a2";
    let host = model("Being", BEING);
    let other = model("Being2", BEING);
    let place = model("Place", PLACE);
    let link_to = |g: &StaticGraph| {
        add(
            None,
            "home",
            "resource-instance",
            PLACE,
            LIVES_AT,
            json!({"graphs": [{"graphid": g.graphid, "name": "a model"}]}),
        )
    };
    // `lives_at` runs to a Place. The node is classed Place.
    let to_a_being = run_with(&host, link_to(&other), knowing(&[&other, &place]));
    note(
        t,
        "AddNode: a link classed Place whose target model is of class Being",
        said(&to_a_being),
    );
    let to_a_place = run_with(&host, link_to(&place), knowing(&[&other, &place]));
    note(
        t,
        "AddNode: a link classed Place whose target model is of class Place",
        said(&to_a_place),
    );
    let untold = run(&host, link_to(&place));
    note(
        t,
        "AddNode: the same, alizarin not told of the model",
        said(&untold),
    );
    let lax = run_with(
        &host,
        link_to(&place),
        MutatorOptions {
            strict_ontology: false,
            ..strict()
        },
    );
    note(t, "AddNode: the same, not told and not strict", said(&lax));
    let term = |list: &str| {
        add(
            None,
            "kind",
            "concept",
            KIND,
            HAS_KIND,
            json!({"rdmCollection": list}),
        )
    };
    let no_list = run_with(&host, term(NO_LIST), knowing(&[]));
    note(
        t,
        "AddNode: a concept node whose collection nobody knows",
        said(&no_list),
    );
    let listed = run_with(&host, term(KINDS), knowing(&[]));
    note(
        t,
        "AddNode: a concept node whose collection is known",
        said(&listed),
    );
    let moved = run_with(
        &listed.clone().expect("the concept node"),
        json!({"ConceptChangeCollection": {"node_id": "kind", "collection_id": "not-even-a-uuid"}}),
        knowing(&[]),
    );
    note(
        t,
        "ConceptChangeCollection: to a collection id that is no id",
        said(&moved),
    );

    assert!(
        to_a_being.is_err() && said(&to_a_being).contains("class"),
        "a target model of another class is refused: {}",
        said(&to_a_being)
    );
    assert!(to_a_place.is_ok(), "{}", said(&to_a_place));
    assert!(
        untold.is_err() && lax.is_ok(),
        "an unknown model is refused under strict only"
    );
    assert!(
        no_list.is_err() && listed.is_ok() && moved.is_err(),
        "a collection must be known, when made and when changed"
    );
}

/// A3 (item 6, decided). A node's id is the alias it was added with and
/// nothing else: two parties who add a field of one name with different
/// meanings get one id. What tells them apart is the definition's fingerprint.
#[test]
fn a3_a_node_id_is_its_alias_and_a_fingerprint_tells_two_definitions_apart() {
    use alizarin_core::graph_mutator::{added_node_id, NodeDefinition};
    let t = "a3";
    let host = model("Being", BEING);
    let text = run(
        &host,
        add(None, "standing", "string", NAME, HAS_NAME, Value::Null),
    )
    .unwrap();
    let term = run_with(
        &host,
        add(
            None,
            "standing",
            "concept",
            KIND,
            HAS_KIND,
            json!({"rdmCollection": KINDS}),
        ),
        knowing(&[]),
    )
    .unwrap();
    let (a, b) = (node(&text, "standing"), node(&term, "standing"));
    note(t, "the two ids", format!("{} / {}", a.nodeid, b.nodeid));
    assert_eq!(
        a.nodeid, b.nodeid,
        "one id for a text Name by has_name and a concept Kind by has_kind"
    );
    assert_eq!(
        a.nodeid,
        added_node_id(&host.graphid, "standing"),
        "and alizarin states how it is made"
    );
    assert_ne!(a.datatype, b.datatype);
    let (fa, fb) = (
        NodeDefinition::of(&text, &a.nodeid)
            .expect("a definition")
            .fingerprint(),
        NodeDefinition::of(&term, &b.nodeid)
            .expect("a definition")
            .fingerprint(),
    );
    note(t, "the two fingerprints", format!("{fa} / {fb}"));
    assert_ne!(fa, fb, "the two definitions differ");
    let renamed = run(
        &text,
        json!({"RenameNode": {"node_id": a.nodeid, "alias": "rank"}}),
    );
    note(t, "RenameNode: standing to rank", said(&renamed));
    if let Ok(g) = &renamed {
        assert_eq!(node(g, "rank").nodeid, a.nodeid, "a rename keeps the id");
    }
}

/// A4 (item 2). A node can be moved (`MoveNode`, keeping its id). Retiring
/// was refused: a field taken out of use is removed (`DeleteNode`), and
/// merging is a data rule of a realignment, not a mutation of its own.
#[test]
fn a4_a_node_can_be_moved_and_is_removed_not_retired() {
    let t = "a4";
    let host = model("Being", BEING);
    let made = run(
        &host,
        add(None, "byname", "string", NAME, HAS_NAME, Value::Null),
    )
    .unwrap();
    for name in ["ReparentNode", "RetireNode", "DeprecateNode", "MergeNodes"] {
        let known =
            serde_json::from_value::<GraphMutation>(json!({name: {"node_id": "byname"}})).is_ok();
        note(
            t,
            &format!("a mutation called {name}"),
            if known { "exists" } else { "does not exist" },
        );
        assert!(!known);
    }
    let grouped = run(
        &made,
        add(None, "names", "semantic", NAME, HAS_NAME, Value::Null),
    )
    .expect("a group");
    let group = node(&grouped, "names").nodeid.clone();
    let before = node(&grouped, "byname").nodeid.clone();
    let moved = serde_json::from_value::<GraphMutation>(
        json!({"MoveNode": {"node_id": before, "parent_id": group, "parent_property": HAS_NAME}}),
    );
    note(
        t,
        "a mutation called MoveNode",
        if moved.is_ok() {
            "exists"
        } else {
            "does not exist"
        },
    );
    assert!(moved.is_ok(), "MoveNode exists");
    let gone = run(&made, json!({"DeleteNode": {"node_id": "byname"}})).expect("delete");
    assert!(
        gone.nodes_slice()
            .iter()
            .all(|n| n.alias.as_deref() != Some("byname")),
        "DeleteNode leaves no trace of the node in the graph"
    );
}
