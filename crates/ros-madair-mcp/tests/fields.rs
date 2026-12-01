// SPDX-License-Identifier: AGPL-3.0-or-later
//! Field and model slots against the model graphs alone (no head): an ontology
//! CLASS beside a guess is a hard constraint, a PROPERTY is evidence, and
//! either may be written in any of its usual short forms. The models are the
//! fixture's (`support/fixture.rs`).

use std::collections::HashSet;

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::OntologyExpansion;
use ros_madair_mcp::fields::{resolve_field, resolve_model, Want};
use ros_madair_mcp::request::{FieldSlot, ModelSlot};
use ros_madair_mcp::session::Model;
use ros_madair_mcp::slots::{Log, Pick};
use ros_madair_query::{FieldRef, ModelRef};
use ros_madair_resolve::Params;
use serde_json::{json, Value};

#[path = "support/fixture.rs"]
mod fixture;
use fixture::*;

fn models() -> Vec<Model> {
    let registry = ros_madair_handlers::default_registry();
    graph_docs()
        .into_iter()
        .map(|(_, v)| {
            let mut g: StaticGraph = serde_json::from_value(v["graph"][0].clone()).unwrap();
            g.build_indices();
            Model::from_graph(g, &registry, None, &[])
        })
        .collect()
}

const SITE: usize = 0;
const PARISH_M: usize = 1;

/// Resolve a field slot of `model`; `Ok(alias)` or the log with what is pending.
fn field(model: usize, slot: Value, want: Want) -> (Result<String, String>, Log) {
    field_with(model, slot, want, &OntologyExpansion::default(), &HashSet::new())
}

fn field_with(
    model: usize,
    slot: Value,
    want: Want,
    expansion: &OntologyExpansion,
    excluded: &HashSet<String>,
) -> (Result<String, String>, Log) {
    let models = models();
    let slot: FieldSlot = serde_json::from_value(slot).unwrap();
    let mut log = Log::default();
    let out = resolve_field(&models, &[model], &slot, want, "path", &Params::default(), expansion, excluded, &mut log);
    let out = match out {
        Ok(Pick::Done(pick)) => match pick.reference {
            FieldRef::Alias(a) => Ok(a),
            FieldRef::Property(p) => Ok(format!("property:{p}")),
        },
        Ok(Pick::Pending) => Err("pending".to_string()),
        Err(e) => Err(e),
    };
    (out, log)
}

fn pending_ids(log: &Log, slot: &str) -> Vec<String> {
    let p = log.pending.iter().find(|p| p.slot == slot).unwrap_or_else(|| panic!("no pending {slot}: {:?}", log.pending));
    p.candidates.iter().map(|c| c.id.clone()).collect()
}

#[test]
fn an_exact_alias_resolves_to_itself_with_no_matching() {
    let (out, log) = field(SITE, json!("material"), Want::Concept);
    assert_eq!(out.unwrap(), "material");
    assert!(log.resolved.is_empty() && log.notes.is_empty(), "nothing was guessed");
    // `material_type` exists too and is a closer string to nothing: untouched.
    let (out, _) = field(SITE, json!("material_type"), Want::Concept);
    assert_eq!(out.unwrap(), "material_type");
    // A plain string that is no alias is read as a guess, and the log says so.
    let (out, log) = field(SITE, json!("Surface Colour"), Want::Concept);
    assert_eq!(out.unwrap(), "finish");
    assert!(log.notes[0].contains("read as a guess"), "{:?}", log.notes);
    assert_eq!(log.resolved[0].path, "Site > Surface Colour group > Surface Colour");
}

#[test]
fn a_class_excludes_a_better_named_field_of_another_class() {
    // By name alone "material" is the field called Material (E57).
    let (out, _) = field(SITE, json!({"guess": "material"}), Want::Concept);
    assert_eq!(out.unwrap(), "material");
    // Constrained to E55 it cannot be: the E55 field with the nearest name wins.
    let (out, log) = field(SITE, json!({"guess": "material", "class": "E55_Type"}), Want::Concept);
    assert_eq!(out.unwrap(), "material_type");
    assert_eq!(log.resolved[0].label, "Material Type");
    // A class no fitting field carries: refused as a slot, never an empty pick.
    let (out, log) = field(SITE, json!({"guess": "material", "class": "E21_Person"}), Want::Concept);
    assert!(out.is_err());
    let have = pending_ids(&log, "path.class");
    assert!(have.contains(&format!("{CRM}E57_Material")) && have.contains(&format!("{CRM}E55_Type")), "{have:?}");
}

#[test]
fn class_forms_local_name_prefixed_bare_code_and_label() {
    for form in [
        format!("{CRM}E55_Type"),
        "E55_Type".to_string(),
        "e55_type".to_string(),
        "crm:E55_Type".to_string(),
        "E55".to_string(),
        "Type".to_string(),
    ] {
        let (out, _) = field(SITE, json!({"guess": "material", "class": form}), Want::Concept);
        assert_eq!(out.unwrap(), "material_type", "{form}");
    }
    // The domain class (the parent node's) is its own handle; these parents carry none.
    let (out, log) = field(SITE, json!({"guess": "material", "domain_class": "E55"}), Want::Concept);
    assert!(out.is_err());
    assert!(log.pending.iter().any(|p| p.slot == "path.domain_class"));
}

#[test]
fn a_property_outranks_a_better_name_on_a_field_with_a_different_property() {
    // "material" names Material exactly, but Material carries P45, not P2.
    for form in ["P2_has_type", "P2", "has type", "crm:P2_has_type"] {
        let (out, log) = field(SITE, json!({"guess": "material", "property": form}), Want::Concept);
        assert_eq!(out.unwrap(), "material_type", "{form}");
        assert!(log.resolved[0].matched.contains("property P2 has type"), "{}", log.resolved[0].matched);
    }
    // The property the named field does carry confirms it.
    let (out, log) = field(SITE, json!({"guess": "material", "property": "P45"}), Want::Concept);
    assert_eq!(out.unwrap(), "material");
    assert!(log.resolved[0].matched.contains("property P45 consists of"));
}

#[test]
fn a_field_with_no_recorded_property_is_neither_rewarded_nor_penalised() {
    // `finish` ("Surface Colour") records no property. Named exactly, it still
    // wins when a property is given that other fields carry: they do not match
    // the name, and it loses nothing for being unannotated.
    let (out, log) = field(SITE, json!({"guess": "surface colour", "property": "P2"}), Want::Concept);
    assert_eq!(out.unwrap(), "finish");
    assert!(!log.resolved[0].matched.contains("property"), "{}", log.resolved[0].matched);
}

#[test]
fn a_property_no_candidate_carries_is_a_hint_only_and_says_so() {
    let (out, log) = field(SITE, json!({"guess": "material", "property": "P108_has_produced"}), Want::Concept);
    assert_eq!(out.unwrap(), "material", "resolved on the name");
    assert!(
        log.notes.iter().any(|n| n.contains("\"property\": \"P108_has_produced\" is not recorded on any candidate; used as a hint only")),
        "{:?}",
        log.notes
    );
}

#[test]
fn a_short_form_matching_two_iris_is_reported_not_picked() {
    // Parish.title carries schema:name, Parish.alt_name carries foaf:name.
    let (out, log) = field(PARISH_M, json!({"guess": "title", "property": "name"}), Want::Any);
    assert!(out.is_err());
    let p = log.pending.iter().find(|p| p.slot == "path.property").unwrap();
    assert_eq!(p.status.as_str(), "ambiguous");
    let mut iris = pending_ids(&log, "path.property");
    iris.sort();
    assert_eq!(iris, ["http://xmlns.com/foaf/0.1/name", "https://schema.org/name"]);
    // A prefix says which, across ontologies.
    let (out, _) = field(PARISH_M, json!({"guess": "name", "property": "foaf:name"}), Want::Any);
    assert_eq!(out.unwrap(), "alt_name");
    let (out, _) = field(PARISH_M, json!({"guess": "name", "property": "schema:name"}), Want::Any);
    assert_eq!(out.unwrap(), "title");
}

#[test]
fn a_supplied_sub_class_map_is_honoured_and_nothing_else_is_inferred() {
    let slot = json!({"guess": "material", "class": "E55_Type"});
    // A map saying E57 is a kind of E55 lets the E57 field back in; it then wins on name.
    let mut expansion = OntologyExpansion::default();
    expansion.sub_classes.insert(format!("{CRM}E55_Type"), vec![format!("{CRM}E57_Material")]);
    let (out, _) = field_with(SITE, slot.clone(), Want::Concept, &expansion, &HashSet::new());
    assert_eq!(out.unwrap(), "material");
    let (out, _) = field(SITE, slot, Want::Concept);
    assert_eq!(out.unwrap(), "material_type", "without the map, exact class only");
}

#[test]
fn the_operator_must_fit_the_field_and_a_cut_field_is_denied() {
    let (out, _) = field(SITE, json!("built"), Want::Concept);
    assert!(out.unwrap_err().contains("'built' is a date field"));
    // A guess only ever considers fields the operator fits.
    let (out, _) = field(SITE, json!({"guess": "date built"}), Want::Range);
    assert_eq!(out.unwrap(), "built");
    let (out, log) = field(SITE, json!({"guess": "date built"}), Want::Link);
    assert!(out.is_err());
    assert_eq!(log.pending[0].status.as_str(), "unmatched");
    // The tier's cut, in the compiler's words, for an exact alias and a guess.
    let cut = HashSet::from([ng(G_SITE, SECRET)]);
    for slot in [json!("secret"), json!({"guess": "secret"})] {
        let (out, _) = field_with(SITE, slot, Want::Concept, &OntologyExpansion::default(), &cut);
        assert_eq!(
            out.unwrap_err(),
            format!("denied: 'secret' is out of scope for this tier (nodegroup '{}' was excluded at emit)", ng(G_SITE, SECRET))
        );
    }
}

#[test]
fn a_typed_property_reference_keeps_its_exact_semantics() {
    // On a link the IR addresses a field by property itself: passed through as written.
    let (out, log) = field(SITE, json!({"property": format!("{CRM}P89_falls_within")}), Want::Link);
    assert_eq!(out.unwrap(), format!("property:{CRM}P89_falls_within"));
    assert!(log.resolved.is_empty());
    // A short form is NOT accepted there: exact means exact.
    let (out, _) = field(SITE, json!({"property": "P45"}), Want::Concept);
    assert!(out.unwrap_err().contains("matched as written"));
    let (out, _) = field(SITE, json!({"property": format!("{CRM}P45_consists_of")}), Want::Concept);
    assert_eq!(out.unwrap(), "material");
}

fn model(slot: Value) -> (Result<ModelRef, String>, Log) {
    let models = models();
    let slot: ModelSlot = serde_json::from_value(slot).unwrap();
    let mut log = Log::default();
    let out = match resolve_model(&models, &slot, "model", &Params::default(), &OntologyExpansion::default(), &mut log) {
        Ok(Pick::Done(p)) => Ok(p.reference),
        Ok(Pick::Pending) => Err("pending".into()),
        Err(e) => Err(e),
    };
    (out, log)
}

#[test]
fn models_by_id_slug_name_class_and_guess() {
    for exact in [G_SITE, "site", "Site"] {
        let (out, log) = model(json!(exact));
        assert_eq!(out.unwrap(), ModelRef::Id(G_SITE.into()), "{exact}");
        assert!(log.resolved.is_empty());
    }
    // The typed class form is exact and stays a class reference.
    let (out, _) = model(json!({"class": format!("{CRM}E53_Place")}));
    assert_eq!(out.unwrap(), ModelRef::Class(format!("{CRM}E53_Place")));
    let (out, _) = model(json!({"class": "E53"}));
    assert!(out.unwrap_err().contains("matched as written"));
    // Guesses: a plural, a class label, a class code.
    for guess in [json!({"guess": "parishes"}), json!({"guess": "place"}), json!({"guess": "E53"})] {
        let (out, _) = model(guess.clone());
        assert_eq!(out.unwrap(), ModelRef::Id(G_PARISH.into()), "{guess}");
    }
    // A class beside a model guess is a hard constraint, in any form.
    let (out, _) = model(json!({"guess": "site", "class": "crm:E53_Place"}));
    assert!(out.is_err(), "Site is not an E53 and Parish is not called site");
    let (out, _) = model(json!({"guess": ["township", "parish"], "class": "Place"}));
    assert_eq!(out.unwrap(), ModelRef::Id(G_PARISH.into()));
    // Nothing like it: every model is offered.
    let (out, log) = model(json!({"guess": "spaceship"}));
    assert!(out.is_err());
    assert_eq!(log.pending[0].status.as_str(), "unmatched");
    assert_eq!(log.pending[0].candidates.len(), 3);
}
