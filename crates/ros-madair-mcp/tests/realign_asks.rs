// SPDX-License-Identifier: AGPL-3.0-or-later
//! What alizarin-core does today with the mutations a schema REVIEW would
//! use (retype a field, move it, give it a term list), pinned as it is. The
//! evidence behind `docs/alizarin-handoff-realign.md`: each test states the
//! behaviour found, so a release that changes it fails here and the note is
//! revisited.
//!
//! Run: `cargo test -j2 --release -p ros-madair-mcp --test realign_asks -- --nocapture --test-threads=1`

use alizarin_core::graph::StaticGraph;
use alizarin_core::graph_mutator::{apply_mutations, apply_mutations_create_from_json, GraphMutation, MutatorOptions};
use alizarin_core::OntologyValidator;
use serde_json::{json, Value};

const BEING: &str = "urn:o/Being";
const PLACE: &str = "urn:o/Place";
const NAME: &str = "urn:o/Name";
const KIND: &str = "urn:o/Kind";
const HAS_NAME: &str = "urn:o/has_name";
const HAS_KIND: &str = "urn:o/has_kind";
const LIVES_AT: &str = "urn:o/lives_at";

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
        ontology_validator: Some(OntologyValidator::from_rdfs_xml(&[ONT]).expect("ontology")),
        strict_ontology: true,
        skip_publication: true,
        ..Default::default()
    }
}

fn add(parent: Option<&str>, alias: &str, datatype: &str, class: &str, property: &str, config: Value) -> Value {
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
    let m: GraphMutation = serde_json::from_value(mutation).expect("a mutation");
    apply_mutations(g, vec![m], strict()).map(|mut g| {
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
    g.nodes_slice().iter().find(|n| n.alias.as_deref() == Some(alias)).expect("the node")
}

/// A1. `AddNode` checks the edge when it is made. `UpdateNode` and
/// `ChangeNodeType` can then change the class or the property to ones the
/// same validator would refuse.
#[test]
fn a1_retyping_a_node_is_not_checked_against_the_ontology() {
    let t = "a1";
    let host = model("Being", BEING);
    let made = run(&host, add(None, "byname", "string", NAME, HAS_NAME, Value::Null)).expect("a valid field");
    // The same statement, wrong, at creation: refused.
    let wrong = run(&host, add(None, "byname", "string", PLACE, HAS_NAME, Value::Null));
    note(t, "AddNode: a Place by has_name", said(&wrong));
    assert!(wrong.is_err());

    let update_class = run(&made, json!({"UpdateNode": {"node_id": "byname", "ontology_class": PLACE, "options": {}}}));
    note(t, "UpdateNode: class to Place, property still has_name", said(&update_class));
    let update_property = run(&made, json!({"UpdateNode": {"node_id": "byname", "parent_property": LIVES_AT, "options": {}}}));
    note(t, "UpdateNode: property to lives_at, class still Name", said(&update_property));
    let update_unknown = run(&made, json!({"UpdateNode": {"node_id": "byname", "ontology_class": "urn:o/NoSuchClass", "options": {}}}));
    note(t, "UpdateNode: class to one the ontology lacks", said(&update_unknown));
    let retype = run(&made, json!({"ChangeNodeType": {"node_id": "byname", "datatype": "concept", "ontology_class": "urn:o/NoSuchClass", "parent_property": "urn:o/no_such_property", "options": {}}}));
    note(t, "ChangeNodeType: to concept, an unknown class and property", said(&retype));

    assert!(update_class.is_ok(), "FOUND: the edge is not re-checked when the class changes");
    assert!(update_property.is_ok(), "FOUND: the edge is not re-checked when the property changes");
    assert!(update_unknown.is_err(), "an unknown class IS refused by UpdateNode");
    assert!(retype.is_ok(), "FOUND: ChangeNodeType is given no validator at all");
}

/// A2. What a node's config points at is not looked at: a link field's
/// target models, a term field's collection.
#[test]
fn a2_what_a_link_or_a_term_field_points_at_is_not_checked() {
    let t = "a2";
    let host = model("Being", BEING);
    let other = model("Being2", BEING);
    // `lives_at` runs to a Place. The node is classed Place; the model it
    // links to is of class Being.
    let link = run(&host, add(None, "home", "resource-instance", PLACE, LIVES_AT, json!({"graphs": [{"graphid": other.graphid, "name": "Being2"}]})));
    note(t, "AddNode: a link classed Place whose target model is of class Being", said(&link));
    let nowhere = run(&host, add(None, "home", "resource-instance", PLACE, LIVES_AT, json!({"graphs": [{"graphid": "00000000-0000-0000-0000-000000000000", "name": "none"}]})));
    note(t, "AddNode: a link to a graph id that is no graph", said(&nowhere));
    let term = run(&host, add(None, "kind", "concept", KIND, HAS_KIND, json!({"rdmCollection": "00000000-0000-0000-0000-000000000000"})));
    note(t, "AddNode: a concept node whose collection does not exist", said(&term));
    let made = term.clone().expect("the concept node");
    let moved = run(&made, json!({"ConceptChangeCollection": {"node_id": "kind", "collection_id": "not-even-a-uuid"}}));
    note(t, "ConceptChangeCollection: to a collection id that is no id", said(&moved));
    assert!(link.is_ok() && nowhere.is_ok() && term.is_ok() && moved.is_ok(), "FOUND: none of the four is refused");
}

/// A3. A node's id is made from the graph id and its alias alone: two
/// parties who add a field of one name with different meanings get one id.
#[test]
fn a3_a_node_id_is_its_alias_and_nothing_else() {
    let t = "a3";
    let host = model("Being", BEING);
    let text = run(&host, add(None, "standing", "string", NAME, HAS_NAME, Value::Null)).unwrap();
    let term = run(&host, add(None, "standing", "concept", KIND, HAS_KIND, json!({"rdmCollection": "00000000-0000-0000-0000-000000000000"}))).unwrap();
    let (a, b) = (node(&text, "standing"), node(&term, "standing"));
    note(t, "the two ids", format!("{} / {}", a.nodeid, b.nodeid));
    assert_eq!(a.nodeid, b.nodeid, "FOUND: one id for a text Name by has_name and a concept Kind by has_kind");
    assert_ne!(a.datatype, b.datatype);
}

/// A4. Nothing moves a node: there is no mutation that gives a node another
/// parent, and deleting takes the node out altogether.
#[test]
fn a4_no_mutation_moves_or_retires_a_node() {
    let t = "a4";
    let host = model("Being", BEING);
    let made = run(&host, add(None, "byname", "string", NAME, HAS_NAME, Value::Null)).unwrap();
    for name in ["MoveNode", "ReparentNode", "RetireNode", "DeprecateNode", "MergeNodes"] {
        let known = serde_json::from_value::<GraphMutation>(json!({name: {"node_id": "byname"}})).is_ok();
        note(t, &format!("a mutation called {name}"), if known { "exists" } else { "does not exist" });
        assert!(!known);
    }
    let gone = run(&made, json!({"DeleteNode": {"node_id": "byname"}})).expect("delete");
    assert!(gone.nodes_slice().iter().all(|n| n.alias.as_deref() != Some("byname")), "DeleteNode leaves no trace of the node in the graph");
}
