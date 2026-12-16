// SPDX-License-Identifier: AGPL-3.0-or-later
//! `graft`: a memory layer adds a published branch to a model, with the guards
//! alizarin's `AddSubgraph` lacks (`docs/design/branch-graft.md`).
//!
//! What is asserted: the library offers only branches that pass the ontology
//! and says why not; a valid graft and writes to its fields (a string, a
//! concept, a link, a nested field, a value moved from an old field); every
//! refusal; replay at the next start, and its refusals; two layers that graft
//! independently and read as one field; what a reader without the grafted
//! graphs is told; that a tier holds; literal classes (the CIDOC CRM
//! primitives, and an ontology's own); and the check of the base's own models
//! against the ontology at start.
//!
//! Run: `cargo test -j2 --release -p ros-madair-mcp --test it graft:: -- --nocapture`

use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use alizarin_core::graph_mutator::apply_mutations_create_from_json;
use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::protocol::handle_line_mut;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut, tool_list_for};
use serde_json::{json, Value};

use crate::fixture;
use crate::scene_world;
use crate::structured_world as world;
use world::*;

// ---------------------------------------------------------------------------
// The ontology, the branch, the models with classes.
// ---------------------------------------------------------------------------

const BEING: &str = "urn:o/Being";
const PLACE_C: &str = "urn:o/Place";
const HAS_SIGN: &str = "urn:o/has_sign";
const HAS_OMEN: &str = "urn:o/has_omen";

/// `has_sign` runs from a Being to a Sign; `has_omen` from any Thing. So a
/// Being may take a Sign by either, a Place by `has_omen` only.
const ONT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
         xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#" xml:base="urn:o/">
  <rdfs:Class rdf:about="Thing"/>
  <rdfs:Class rdf:about="Being"><rdfs:subClassOf rdf:resource="Thing"/></rdfs:Class>
  <rdfs:Class rdf:about="Place"><rdfs:subClassOf rdf:resource="Thing"/></rdfs:Class>
  <rdfs:Class rdf:about="Sign"/>
  <rdfs:Class rdf:about="Meaning"/>
  <rdfs:Class rdf:about="Sighting"/>
  <rdfs:Class rdf:about="Kind"/>
  <rdf:Property rdf:about="has_sign">
    <rdfs:domain rdf:resource="Being"/><rdfs:range rdf:resource="Sign"/>
  </rdf:Property>
  <rdf:Property rdf:about="has_omen">
    <rdfs:domain rdf:resource="Thing"/><rdfs:range rdf:resource="Sign"/>
  </rdf:Property>
  <rdf:Property rdf:about="has_meaning">
    <rdfs:domain rdf:resource="Sign"/><rdfs:range rdf:resource="Meaning"/>
  </rdf:Property>
  <rdf:Property rdf:about="has_kind">
    <rdfs:domain rdf:resource="Sign"/><rdfs:range rdf:resource="Kind"/>
  </rdf:Property>
  <rdf:Property rdf:about="seen_at">
    <rdfs:domain rdf:resource="Sign"/><rdfs:range rdf:resource="Place"/>
  </rdf:Property>
  <rdf:Property rdf:about="has_sighting">
    <rdfs:domain rdf:resource="Sign"/><rdfs:range rdf:resource="Sighting"/>
  </rdf:Property>
  <rdf:Property rdf:about="has_note">
    <rdfs:domain rdf:resource="Sighting"/><rdfs:range rdf:resource="Meaning"/>
  </rdf:Property>
</rdf:RDF>"#;

fn add(
    parent: Option<&str>,
    alias: &str,
    datatype: &str,
    cardinality: &str,
    class: Option<&str>,
    property: &str,
    config: Value,
) -> Value {
    json!({"AddNode": {"parent_alias": parent, "alias": alias, "name": alias, "cardinality": cardinality, "datatype": datatype,
        "ontology_class": class, "parent_property": property, "description": null, "config": config, "options": {}}})
}

fn create(mutations: Vec<Value>) -> Value {
    let g: StaticGraph = apply_mutations_create_from_json(
        &json!({"mutations": mutations, "options": {"autocreate_card": false, "autocreate_widget": false}}).to_string(),
        None,
    )
    .expect("create");
    json!({"graph": [serde_json::to_value(&g).unwrap()]})
}

/// The Sign branch: a string, a concept, a link, and a nested list of
/// sightings. One Sign per record (the skeleton root's cardinality).
///
/// ```text
/// Sign                                      class Sign
///   sign_meaning    string                  Meaning   via has_meaning
///   sign_kind       concept (Place Kinds)   Kind      via has_kind
///   sign_seen_at    link > Place            Place     via seen_at
///   sign_sightings  (list)                  Sighting  via has_sighting
///     sighting_note string                  Meaning   via has_note
/// ```
fn sign_branch() -> Value {
    create(vec![
        json!({"CreateGraph": {"name": "Sign", "is_resource": false, "root_alias": "sign", "root_ontology_class": "urn:o/Sign"}}),
        add(
            None,
            "sign_meaning",
            "string",
            "1",
            Some("urn:o/Meaning"),
            "urn:o/has_meaning",
            json!(null),
        ),
        add(
            None,
            "sign_kind",
            "concept",
            "1",
            Some("urn:o/Kind"),
            "urn:o/has_kind",
            json!({"rdmCollection": C_KINDS}),
        ),
        add(
            None,
            "sign_seen_at",
            "resource-instance",
            "1",
            Some(PLACE_C),
            "urn:o/seen_at",
            json!({"graphs": [{"graphid": G_PLACE}]}),
        ),
        add(
            None,
            "sign_sightings",
            "semantic",
            "n",
            Some("urn:o/Sighting"),
            "urn:o/has_sighting",
            json!(null),
        ),
        add(
            Some("sign_sightings"),
            "sighting_note",
            "string",
            "1",
            Some("urn:o/Meaning"),
            "urn:o/has_note",
            json!(null),
        ),
    ])
}

/// A scratch directory holding the ontology file and a library of `entries`
/// (`file name → graph file`). `(library dir, ontology file)`.
fn library(tag: &str, ontology: &str, entries: &[(&str, Value)]) -> (PathBuf, PathBuf) {
    let dir = fixture::scratch(&format!("graft-lib-{tag}"));
    let lib = dir.join("branches");
    std::fs::create_dir_all(&lib).unwrap();
    for (name, doc) in entries {
        std::fs::write(lib.join(name), doc.to_string()).unwrap();
    }
    let ont = dir.join("ontology.rdfs");
    std::fs::write(&ont, ontology).unwrap();
    (lib, ont)
}

/// The structured world's model graphs with ontology classes on their roots
/// (the fixture's carry none; graphs are handed to a server from outside),
/// after `edit`. NPC is a Being, Place a Place; NPC's `ties` group is a Being
/// too, so a branch can be attached under it.
fn classed_graphs(tag: &str, edit: &dyn Fn(&str, &mut Value)) -> PathBuf {
    let dir = fixture::scratch(&format!("graft-graphs-{tag}"));
    for (id, mut doc) in world::graphs() {
        let class = if id == G_NPC { BEING } else { PLACE_C };
        {
            let g = &mut doc["graph"][0];
            g["root"]["ontologyclass"] = json!([class]);
            g["nodes"][0]["ontologyclass"] = json!([class]);
            for n in g["nodes"].as_array_mut().unwrap() {
                if n["alias"] == "ties" {
                    n["ontologyclass"] = json!([BEING]);
                }
            }
            edit(id, g);
        }
        std::fs::write(dir.join(format!("{id}.json")), doc.to_string()).unwrap();
    }
    dir
}

fn plain_graphs(tag: &str) -> PathBuf {
    classed_graphs(tag, &|_, _| {})
}

#[derive(Clone)]
struct Setup<'a> {
    layers: Vec<PathBuf>,
    graphs: Vec<PathBuf>,
    library: Option<(&'a Path, &'a Path)>,
    memory: Option<&'a Path>,
}

fn open(setup: &Setup) -> Result<Session, String> {
    let mut s = Session::open(&Config {
        layers: setup.layers.clone(),
        graphs: setup.graphs.clone(),
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })?;
    if let Some((lib, ont)) = setup.library {
        s.attach_branches(lib, &[ont.to_path_buf()])?;
    }
    if let Some(dir) = setup.memory {
        s.attach_memory_named(
            dir,
            None,
            dir.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.split('-').nth(4).unwrap_or(n)),
        )?;
    }
    Ok(s)
}

/// The base head, the classed graphs, a library with the Sign branch and a
/// fresh memory directory named `who`.
fn server(tag: &str, who: &str) -> (Session, PathBuf, PathBuf, (PathBuf, PathBuf)) {
    let (lib, ont) = library(tag, ONT, &[("sign.json", sign_branch())]);
    let graphs = plain_graphs(tag);
    let mem = fixture::scratch(&format!("graft-mem-{who}-{tag}"));
    let s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    })
    .expect("open");
    (s, mem, graphs, (lib, ont))
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}
fn write(s: &mut Session, tool: &str, args: Value) -> Value {
    call_mut(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}
fn journal(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(dir.join("journal.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}
/// A refused graft: its message, having checked that nothing was journalled
/// and the model is as it was.
fn refused(s: &mut Session, dir: &Path, args: Value) -> String {
    let before = (
        journal(dir).len(),
        ok(s, "browse", json!({"model": "npc"})),
        ok(s, "browse", json!({"model": "place"})),
    );
    let e = match call_mut(s, "graft", args.clone()) {
        Err(e) => e,
        Ok(v) => panic!("graft {args}: answered {v}"),
    };
    eprintln!("REFUSED|{args}|{e}");
    let after = (
        journal(dir).len(),
        ok(s, "browse", json!({"model": "npc"})),
        ok(s, "browse", json!({"model": "place"})),
    );
    assert_eq!(before.0, after.0, "a refusal journals nothing: {e}");
    assert_eq!(
        (&before.1["fields"], &before.2["fields"]),
        (&after.1["fields"], &after.2["fields"]),
        "a refusal leaves the models as they were: {e}"
    );
    e
}
fn graft_sign(s: &mut Session, into: &str, property: &str) -> Value {
    write(
        s,
        "graft",
        json!({"branch": "Sign", "into": into, "property": property, "because": "a man with a horse's head is a sign, not a body part"}),
    )
}
fn field_ids(browse: &Value) -> Vec<&str> {
    browse["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["id"].as_str())
        .collect()
}
fn count(v: &Value) -> Option<u64> {
    v["count"].as_u64()
}
fn has_value(model: &str, field: &str) -> Value {
    json!({"model": model, "where": {"has_value": {"path": field}}})
}

// ---------------------------------------------------------------------------
// 1. The library.
// ---------------------------------------------------------------------------

#[test]
fn the_library_offers_only_checked_branches_and_says_why_not() {
    let sign = sign_branch();
    // A branch whose inside the ontology does not have.
    let odd = create(vec![
        json!({"CreateGraph": {"name": "Odd", "is_resource": false, "root_alias": "odd", "root_ontology_class": "urn:o/Sign"}}),
        add(
            None,
            "odd_value",
            "string",
            "1",
            Some("urn:o/NoSuchClass"),
            "urn:o/has_meaning",
            json!(null),
        ),
    ]);
    // A property that does not run between its two ends (has_note is Sighting -> Meaning).
    let crooked = create(vec![
        json!({"CreateGraph": {"name": "Crooked", "is_resource": false, "root_alias": "crooked", "root_ontology_class": "urn:o/Sign"}}),
        add(
            None,
            "crooked_value",
            "string",
            "1",
            Some("urn:o/Meaning"),
            "urn:o/has_note",
            json!(null),
        ),
    ]);
    // A node with no class, and one with no property.
    let bare = create(vec![
        json!({"CreateGraph": {"name": "Bare", "is_resource": false, "root_alias": "bare", "root_ontology_class": "urn:o/Sign"}}),
        add(
            None,
            "bare_classless",
            "string",
            "1",
            None,
            "urn:o/has_meaning",
            json!(null),
        ),
        add(
            None,
            "bare_propertyless",
            "string",
            "1",
            Some("urn:o/Meaning"),
            "",
            json!(null),
        ),
    ]);
    // Never published.
    let mut unpublished = create(vec![
        json!({"CreateGraph": {"name": "Unpublished", "is_resource": false, "root_alias": "unpublished", "root_ontology_class": "urn:o/Sign"}}),
        add(
            None,
            "unpublished_value",
            "string",
            "1",
            Some("urn:o/Meaning"),
            "urn:o/has_meaning",
            json!(null),
        ),
    ]);
    unpublished["graph"][0]
        .as_object_mut()
        .unwrap()
        .remove("publication");
    // A branch whose graph id is a model's (alizarin: one id per name; here by an explicit id).
    let as_model = create(vec![
        json!({"CreateGraph": {"name": "Shadow", "is_resource": false, "root_alias": "shadow", "root_ontology_class": "urn:o/Sign", "graph_id": G_NPC}}),
        add(
            None,
            "shadow_value",
            "string",
            "1",
            Some("urn:o/Meaning"),
            "urn:o/has_meaning",
            json!(null),
        ),
    ]);
    // A resource model in the library.
    let model = create(vec![
        json!({"CreateGraph": {"name": "Beast", "is_resource": true, "root_alias": "beast", "root_ontology_class": BEING}}),
    ]);
    // Two entries of one graph id: the same recipe under two file names.
    let twin = create(vec![
        json!({"CreateGraph": {"name": "Twin", "is_resource": false, "root_alias": "twin", "root_ontology_class": "urn:o/Sign"}}),
        add(
            None,
            "twin_value",
            "string",
            "1",
            Some("urn:o/Meaning"),
            "urn:o/has_meaning",
            json!(null),
        ),
    ]);
    let (lib, ont) = library(
        "offers",
        ONT,
        &[
            ("sign.json", sign.clone()),
            ("odd.json", odd),
            ("crooked.json", crooked),
            ("bare.json", bare),
            ("unpublished.json", unpublished),
            ("shadow.json", as_model),
            ("beast.json", model),
            ("twin-a.json", twin.clone()),
            ("twin-b.json", twin),
            ("notjson.json", json!("not a graph")),
        ],
    );
    std::fs::write(lib.join("_skipped.json"), "{").unwrap();
    let graphs = plain_graphs("offers");
    let mem = fixture::scratch("graft-mem-offers");
    let base = Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        library: None,
        memory: Some(&mem),
    };
    // Without a library: no tool, nothing in overview, and a call is an unknown tool.
    let mut plain = open(&base).unwrap();
    let before = ok(&plain, "overview", json!({}));
    assert!(before["memory"].get("branches").is_none());
    assert!(!tool_list_for(&plain)["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "graft"));
    assert!(call_mut(
        &mut plain,
        "graft",
        json!({"branch": "Sign", "into": "npc", "property": HAS_SIGN})
    )
    .unwrap_err()
    .contains("unknown tool 'graft'"));
    drop(plain);

    let s = open(&Setup {
        library: Some((&lib, &ont)),
        ..base.clone()
    })
    .unwrap();
    let library = s.branches.as_ref().unwrap();
    assert_eq!(
        library
            .branches
            .iter()
            .map(|b| b.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Sign"],
        "one branch passes"
    );
    let why = |file: &str| {
        library
            .rejected
            .iter()
            .find(|r| r.file == file)
            .unwrap_or_else(|| panic!("{file} not rejected"))
            .why
            .clone()
    };
    for r in &library.rejected {
        eprintln!("NOT OFFERED|{}|{}", r.file, r.why);
    }
    assert!(
        why("odd.json").contains("node 'odd_value': the ontology has no class 'urn:o/NoSuchClass'"),
        "{}",
        why("odd.json")
    );
    assert!(
        why("crooked.json").contains("edge 'crooked' -> 'crooked_value'")
            && why("crooked.json").contains("has_note")
            && why("crooked.json").contains("declared domain: Sighting"),
        "{}",
        why("crooked.json")
    );
    assert!(
        why("bare.json").contains("node 'bare_classless' has no ontology class"),
        "{}",
        why("bare.json")
    );
    assert!(
        why("bare.json").contains("edge 'bare' -> 'bare_propertyless': no ontology property"),
        "{}",
        why("bare.json")
    );
    assert!(why("unpublished.json").contains("it is not published"));
    assert!(
        why("shadow.json").contains("its graph id is the id of the model 'NPC'"),
        "{}",
        why("shadow.json")
    );
    assert!(why("beast.json").contains("it is a resource model, not a branch"));
    assert!(
        why("twin-a.json").contains("another library entry has the same graph id")
            && why("twin-b.json").contains("another library entry has the same graph id")
    );
    assert!(why("notjson.json").contains("it is not a graph"));
    assert_eq!(
        library.rejected.len(),
        9,
        "the `_`-prefixed file is skipped, not reported"
    );

    // `overview`: what is offered, briefly, and what is not, with the reason.
    let overview = ok(&s, "overview", json!({}));
    let branches = &overview["memory"]["branches"];
    eprintln!("OVERVIEW|branches|{branches}");
    assert_eq!(branches["offered"].as_array().unwrap().len(), 1);
    let offered = &branches["offered"][0];
    assert_eq!(
        (
            offered["name"].as_str(),
            &offered["root_class"],
            offered["holds"].as_str()
        ),
        (Some("Sign"), &json!(["urn:o/Sign"]), Some("one per record"))
    );
    assert_eq!(
        offered["fields"],
        "sign_kind term [Kind via has_kind]; sign_meaning text [Meaning via has_meaning]; sign_seen_at link [Place via seen_at]; sign_sightings+{sighting_note text [Meaning via has_note]} [Sighting via has_sighting]"
    );
    assert_eq!(branches["not_offered"].as_array().unwrap().len(), 9);
    assert!(branches["not_offered"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["file"] == "odd.json"
            && r["name"] == "Odd"
            && r["why"].as_str().unwrap().contains("NoSuchClass")));
    // The size: what one offered branch adds to `overview`.
    let entry = serde_json::to_string(offered).unwrap().len();
    let legend = serde_json::to_string(&branches["how_to_read"])
        .unwrap()
        .len();
    eprintln!("SIZE|one branch (5 fields)|{entry} bytes|legend|{legend} bytes|whole block incl. 9 rejections|{} bytes", serde_json::to_string(branches).unwrap().len());
    assert!(entry < 400 && legend < 600, "{entry} {legend}");
    // The tool is listed, naming the branches; the instructions mention it.
    let tools = tool_list_for(&s);
    let tool = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "graft")
        .expect("graft is listed");
    assert!(tool["description"]
        .as_str()
        .unwrap()
        .contains("Branches on offer: Sign"));
    assert!(ros_madair_mcp::tools::instructions_for(&s).contains("`graft`"));
    drop(s);

    // With the field list off, the branches go by name only.
    let mut s = open(&Setup {
        library: Some((&lib, &ont)),
        ..base.clone()
    })
    .unwrap();
    s.memory_fields = false;
    let brief = ok(&s, "overview", json!({}));
    assert_eq!(brief["memory"]["branches"]["offered"], json!(["Sign"]));
    assert!(
        brief["memory"]["branches"]["not_offered"]
            .as_array()
            .is_some(),
        "what is not offered is always said"
    );
    drop(s);

    // A library needs an ontology, and an ontology that parses.
    let mut s = open(&Setup {
        library: None,
        memory: None,
        ..base.clone()
    })
    .unwrap();
    assert!(s
        .attach_branches(&lib, &[])
        .err()
        .unwrap()
        .contains("needs the base's ontology"));
    let broken = lib.parent().unwrap().join("broken.rdfs");
    std::fs::write(&broken, "<rdf:RDF").unwrap();
    assert!(s
        .attach_branches(&lib, &[broken])
        .err()
        .unwrap()
        .contains("Ontology parse error"));
    assert!(s
        .attach_branches(&lib.join("nowhere"), std::slice::from_ref(&ont))
        .err()
        .unwrap()
        .contains("reading the branch library"));
}

// ---------------------------------------------------------------------------
// 2. A valid graft, and writes to its fields.
// ---------------------------------------------------------------------------

#[test]
fn a_valid_graft_and_writes_to_its_fields() {
    let (mut s, mem, _graphs, _lib) = server("valid", "wren");
    // Before: a value filed where it does not belong, for want of a field.
    let old = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(4), "set": {"label": "the one with a horse's head"}}]}),
    );
    let old_tile = old["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!field_ids(&ok(&s, "browse", json!({"model": "npc"}))).contains(&"sign_meaning"));

    // A dry run says what would be added and writes nothing.
    let dry = write(
        &mut s,
        "graft",
        json!({"branch": "sign", "into": "NPC", "property": HAS_SIGN, "dry_run": true}),
    );
    assert_eq!(
        dry["would_graft"]["fields"],
        json!([
            "sign_meaning (text)",
            "sign_kind (term)",
            "sign_seen_at (link)",
            "sighting_note (text)"
        ])
    );
    assert_eq!(journal(&mem).len(), 1);

    let done = graft_sign(&mut s, "npc", HAS_SIGN);
    eprintln!("GRAFT|{done}");
    assert_eq!(
        (
            done["grafted"]["branch"].as_str(),
            done["grafted"]["into"].as_str(),
            done["grafted"]["at"].as_str(),
            done["grafted"]["property"].as_str(),
            done["grafted"]["holds"].as_str()
        ),
        (
            Some("Sign"),
            Some("NPC"),
            Some("npc"),
            Some(HAS_SIGN),
            Some("one per record")
        )
    );
    assert_eq!(done["memory"]["grafts"], 1);
    // The journal line: the values the graft replays from.
    let lines = journal(&mem);
    let line = lines
        .iter()
        .find(|l| l["op"] == "graft")
        .expect("journalled");
    let branch: StaticGraph = serde_json::from_value(sign_branch()["graph"][0].clone()).unwrap();
    assert_eq!(line["branch"], "Sign");
    assert_eq!(line["branch_graph_id"], json!(branch.graphid));
    assert_eq!(
        line["publication"],
        branch.publication.as_ref().unwrap()["publicationid"]
    );
    assert_eq!(line["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(
        (
            line["graph_id"].as_str(),
            line["at_alias"].as_str(),
            line["property"].as_str()
        ),
        (Some(G_NPC), Some("npc"), Some(HAS_SIGN))
    );
    assert_eq!(
        line["at_node"],
        json!(
            s.models[s.model_index(G_NPC).unwrap()]
                .graph
                .get_root()
                .nodeid
        )
    );
    assert_eq!(
        line["because"],
        "a man with a horse's head is a sign, not a body part"
    );
    assert!(line["at"].as_u64().unwrap() > 1_700_000_000);
    assert_eq!(
        line.as_object().unwrap().len(),
        11,
        "op and ten values, nothing else: {line}"
    );

    // The fields are now the model's: `browse` lists them with class and property.
    let browse = ok(&s, "browse", json!({"model": "npc"}));
    let field = |id: &str| {
        browse["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == id)
            .unwrap_or_else(|| panic!("no {id}"))
            .clone()
    };
    assert_eq!(
        (
            field("sign_meaning")["path"].as_str(),
            field("sign_meaning")["class"].as_str(),
            field("sign_meaning")["property"].as_str()
        ),
        (
            Some("sign.sign_meaning"),
            Some("urn:o/Meaning"),
            Some("urn:o/has_meaning")
        )
    );
    assert_eq!(field("sign_kind")["property"], "urn:o/has_kind");
    assert_eq!(field("sign_seen_at")["property"], "urn:o/seen_at");
    assert_eq!(
        field("sighting_note")["path"],
        "sign.sign_sightings.sighting_note"
    );
    // The other model is untouched.
    assert!(!field_ids(&ok(&s, "browse", json!({"model": "place"}))).contains(&"sign_meaning"));
    // `overview`: the model's field list has them, and the layer says what it grafted.
    let overview = ok(&s, "overview", json!({}));
    assert!(
        overview["memory"]["fields"]["models"]["NPC"]
            .as_str()
            .unwrap()
            .contains("sign{sign_kind term; sign_meaning text; sign_seen_at link > Place}"),
        "{}",
        overview["memory"]["fields"]["models"]["NPC"]
    );
    assert_eq!(overview["memory"]["grafted"][0]["branch"], "Sign");
    assert_eq!(
        overview["memory"]["grafted"][0]["because"],
        "a man with a horse's head is a sign, not a body part"
    );

    // Ordinary writes: the string moved from the old field with a reason,
    // the concept and the link in the same entry, and a nested note.
    let moved = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(4), "set": {"sign_meaning": "a horse's head", "sign_kind": "Ford", "sign_seen_at": "Marrow Ford"}}],
               "forget": [old_tile], "because": "it is a sign she bears, not what she is called"}),
    );
    eprintln!("MOVED|{moved}");
    assert_eq!(
        moved["remembered"][0]["tiles"].as_array().unwrap().len(),
        1,
        "three fields of one group make one entry"
    );
    assert_eq!(moved["forgotten"], json!([old_tile]));
    assert!(moved.get("no_reason").is_none());
    let sign_tile = moved["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    let nested = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(4), "set": {"sighting_note": "over the mill door"}}]}),
    );
    assert_eq!(
        nested["remembered"][0]["tiles"][0]["under"],
        json!(sign_tile)
    );
    // One Sign per record: a second is refused unless it replaces.
    assert!(call_mut(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(4), "set": {"sign_meaning": "a black hound"}}]})
    )
    .unwrap_err()
    .contains("single-valued"));
    // A term outside the field's vocabulary and a link to the wrong model are refused as for any field.
    assert!(call_mut(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"sign_kind": "Enemy"}}]})
    )
    .is_err());
    assert!(call_mut(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"sign_seen_at": "Hroth"}}]})
    )
    .is_err());

    // Reads.
    let got = ok(&s, "get", json!({"id": npc(4), "history": true}));
    eprintln!("GET|{got}");
    assert_eq!(got["record"]["sign"]["sign_meaning"], "a horse's head");
    assert_eq!(got["record"]["sign"]["sign_kind"], "Ford");
    assert!(
        got["record"]["sign"]["sign_seen_at"]
            .to_string()
            .contains(&place(2)),
        "{}",
        got["record"]["sign"]
    );
    assert_eq!(
        got["record"]["sign"]["sign_sightings"],
        json!([{"sighting_note": "over the mill door"}])
    );
    assert!(
        !got["record"]
            .to_string()
            .contains("the one with a horse's head"),
        "the old value is retracted"
    );
    let history = got["remembered"]["history"].as_array().expect("history");
    assert!(
        history.iter().any(
            |h| h["because"] == "it is a sign she bears, not what she is called"
                && h["how"] == "forgotten"
        ),
        "{history:?}"
    );
    let scene = ok(&s, "scene", json!({"about": npc(4)}));
    assert_eq!(
        scene["entities"][0]["fields"]["sign_meaning"],
        "a horse's head"
    );
    assert_eq!(
        count(&ok(&s, "query", has_value("npc", "sign_meaning"))),
        Some(1)
    );
    assert_eq!(
        count(&ok(&s, "query", has_value("npc", "sighting_note"))),
        Some(1)
    );
    // The concept answers a term filter (Ford is under Crossing) and the link a hop by property.
    assert_eq!(
        count(&ok(
            &s,
            "query",
            json!({"model": "npc", "where": {"concept": {"path": "sign_kind", "value": "Crossing"}}})
        )),
        Some(1)
    );
    assert_eq!(
        count(&ok(
            &s,
            "query",
            json!({"model": "npc", "where": {"has_value": {"path": {"property": "urn:o/seen_at"}}}})
        )),
        Some(1)
    );
    assert_eq!(
        ok(&s, "find", json!({"name": "horse's head"}))["candidates"][0]["name"],
        "Ysolde"
    );

    // The emitted layer is format 8 and its manifest has no key the base's lacks.
    let layer = s.memory.as_ref().unwrap().layer().expect("a head");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(layer.join("manifest.json")).unwrap()).unwrap();
    let base: Value =
        serde_json::from_slice(&std::fs::read(head().0.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["format_version"], 8);
    assert_eq!(ros_madair_format::FORMAT_VERSION, 8);
    let allowed: Vec<&str> = base
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .chain(["compose", "provenance"])
        .collect();
    for key in manifest.as_object().unwrap().keys() {
        assert!(
            allowed.contains(&key.as_str()),
            "manifest key '{key}' is new"
        );
    }
    assert!(
        !manifest.to_string().contains(&branch.graphid) && !manifest.to_string().contains("graft"),
        "the head names no graft"
    );

    // A value in a grafted field is corrected as any other (2026-12-04,
    // `mcp-remember.md`, "Corrections"): the new value shown, the old kept as
    // history with the reason, the marker on the live fact; and what was
    // remembered under the entry stays under it.
    let fixed = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(4), "set": {"sign_meaning": "a black hound"}, "replace": true, "because": "it was the hound she bore"}]}),
    );
    assert_eq!(
        fixed["remembered"][0]["because"], "it was the hound she bore",
        "{fixed}"
    );
    assert_eq!(
        fixed["remembered"][0]["tiles"][0]["carried_over"],
        json!(["sign_kind", "sign_seen_at"]),
        "{fixed}"
    );
    let got = ok(&s, "get", json!({"id": npc(4), "history": true}));
    assert_eq!(got["record"]["sign"]["sign_meaning"], "a black hound");
    assert_eq!(
        got["record"]["sign"]["sign_sightings"],
        json!([{"sighting_note": "over the mill door"}])
    );
    let live = got["remembered"]["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["fields"].get("sign_meaning").is_some())
        .unwrap();
    assert_eq!(
        (&live["replaces_earlier"], &live["because"]),
        (&json!(1), &json!("it was the hound she bore")),
        "{got}"
    );
    assert!(
        got["remembered"]["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["was"]["sign_meaning"] == "a horse's head"
                && h["how"] == "replaced"
                && h["because"] == "it was the hound she bore"),
        "{got}"
    );
}

// ---------------------------------------------------------------------------
// 3. Every refusal.
// ---------------------------------------------------------------------------

#[test]
fn what_a_graft_refuses() {
    // Place has a field already called `sign_meaning` (its `status`, renamed).
    let (lib, ont) = library(
        "refuse",
        ONT,
        &[
            ("sign.json", sign_branch()),
            (
                "odd.json",
                create(vec![
                    json!({"CreateGraph": {"name": "Odd", "is_resource": false, "root_alias": "odd", "root_ontology_class": "urn:o/NoSuchClass"}}),
                    add(
                        None,
                        "odd_value",
                        "string",
                        "1",
                        Some("urn:o/Meaning"),
                        "urn:o/has_meaning",
                        json!(null),
                    ),
                ]),
            ),
            // A branch nothing in the ontology leads to.
            (
                "lone.json",
                create(vec![
                    json!({"CreateGraph": {"name": "Lone", "is_resource": false, "root_alias": "lone", "root_ontology_class": "urn:o/Kind"}}),
                ]),
            ),
        ],
    );
    let graphs = classed_graphs("refuse", &|id, g| {
        if id == G_PLACE {
            for n in g["nodes"].as_array_mut().unwrap() {
                if n["alias"] == "status" {
                    n["alias"] = json!("sign_meaning");
                }
            }
        }
    });
    let mem = fixture::scratch("graft-mem-refuse");
    let setup = Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    };
    let mut s = open(&setup).unwrap();
    let g = |branch: &str, into: &str, property: Value| json!({"branch": branch, "into": into, "property": property});

    // The attaching property.
    let e = refused(&mut s, &mem, json!({"branch": "Sign", "into": "npc"}));
    assert!(
        e.contains("\"property\" is required")
            && e.contains("from 'npc' of NPC (Being) to the root of branch Sign (Sign)"),
        "{e}"
    );
    assert!(
        e.contains("Valid from Being to Sign: urn:o/has_omen, urn:o/has_sign")
            && e.ends_with("Nothing was written"),
        "{e}"
    );
    let e = refused(&mut s, &mem, g("Sign", "npc", json!("  ")));
    assert!(e.contains("\"property\" is required"), "{e}");
    // Wrong domain: has_sign is Being -> Sign, and a Place is no Being.
    let e = refused(&mut s, &mem, g("Sign", "place", json!(HAS_SIGN)));
    assert!(
        e.contains(
            "Property 'has_sign' is not valid for domain class 'Place' (declared domain: Being)"
        ),
        "{e}"
    );
    assert!(e.contains("'has_sign' is declared from Being to Sign; here it would run from 'place' of Place (Place) to the root of branch Sign (Sign)"), "{e}");
    assert!(
        e.contains("Valid from Place to Sign: urn:o/has_omen."),
        "{e}"
    );
    // Wrong range: has_meaning is Sign -> Meaning.
    let e = refused(&mut s, &mem, g("Sign", "npc", json!("urn:o/has_meaning")));
    assert!(
        e.contains("'has_meaning' is declared from Sign to Meaning")
            && e.contains("Valid from Being to Sign"),
        "{e}"
    );
    // A property the ontology does not have.
    let e = refused(&mut s, &mem, g("Sign", "npc", json!("urn:o/has_portent")));
    assert!(e.contains("graft: the ontology has no property 'urn:o/has_portent'. Here it would run from 'npc' of NPC (Being)") && e.contains("Valid from Being to Sign: urn:o/has_omen, urn:o/has_sign"), "{e}");
    // No property leads from this class to this branch at all.
    let e = refused(&mut s, &mem, g("Lone", "npc", json!(HAS_SIGN)));
    assert!(e.contains("The ontology has no property that runs from Being to Kind, so this branch cannot be attached here"), "{e}");

    // The branch.
    let e = refused(&mut s, &mem, g("Omen", "npc", json!(HAS_SIGN)));
    assert!(
        e.contains("no branch 'Omen' is on offer") && e.contains("Branches on offer: Lone, Sign"),
        "{e}"
    );
    let e = refused(&mut s, &mem, g("Odd", "npc", json!(HAS_SIGN)));
    assert!(
        e.contains("'Odd' is in the library (odd.json) but is NOT offered")
            && e.contains("the ontology has no class 'urn:o/NoSuchClass'"),
        "{e}"
    );

    // The model and the attach point.
    let e = refused(&mut s, &mem, g("Sign", "beast", json!(HAS_SIGN)));
    assert!(e.contains("no model 'beast'. Models: NPC, Place"), "{e}");
    let e = refused(
        &mut s,
        &mem,
        json!({"branch": "Sign", "into": "npc", "at": "nowhere", "property": HAS_SIGN}),
    );
    assert!(e.contains("model NPC has no node 'nowhere'"), "{e}");
    let e = refused(
        &mut s,
        &mem,
        json!({"branch": "Sign", "into": "npc", "at": "tie_kind", "property": HAS_SIGN}),
    );
    assert!(
        e.contains("'tie_kind' of model NPC holds a value (concept)"),
        "{e}"
    );
    // A field group with no ontology class: nothing to check the property against.
    let e = refused(
        &mut s,
        &mem,
        json!({"branch": "Sign", "into": "npc", "at": "home_group", "property": HAS_SIGN}),
    );
    assert!(
        e.contains("'home_group' of model NPC has no ontology class")
            && e.contains("nothing unchecked is grafted"),
        "{e}"
    );

    // A field name the model already uses: refused, not renamed `_n1`.
    let e = refused(&mut s, &mem, g("Sign", "place", json!(HAS_OMEN)));
    assert!(e.contains("branch Sign names a field 'sign_meaning', and model Place already has a node of that name") && e.contains("sign_meaning_n1"), "{e}");

    // Bad arguments and an over-long reason.
    assert!(call_mut(
        &mut s,
        "graft",
        json!({"branch": "Sign", "into": "npc", "property": HAS_SIGN, "suffix": "2"})
    )
    .unwrap_err()
    .contains("bad arguments for `graft`"));
    let long = "x".repeat(201);
    assert!(call_mut(
        &mut s,
        "graft",
        json!({"branch": "Sign", "into": "npc", "property": HAS_SIGN, "because": long})
    )
    .unwrap_err()
    .contains("at most 200"));
    assert!(journal(&mem).is_empty());

    // The valid graft; then the same again is a no-op that says so.
    graft_sign(&mut s, "npc", HAS_SIGN);
    assert_eq!(journal(&mem).len(), 1);
    let again = graft_sign(&mut s, "npc", HAS_SIGN);
    eprintln!("AGAIN|{again}");
    assert_eq!(again["already_grafted"]["branch"], "Sign");
    assert!(again["note"]
        .as_str()
        .unwrap()
        .contains("your layer already grafted this branch here: nothing was written"));
    assert_eq!(journal(&mem).len(), 1, "a repeat journals nothing");
    let ids: Vec<String> = s.models[s.model_index(G_NPC).unwrap()]
        .graph
        .nodes_slice()
        .iter()
        .map(|n| n.nodeid.clone())
        .collect();
    assert_eq!(
        ids.len(),
        ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
        "no node id twice"
    );
    // The same branch at another node, or by another property: the same ids
    // under another shape.
    let e = refused(
        &mut s,
        &mem,
        json!({"branch": "Sign", "into": "npc", "at": "ties", "property": HAS_SIGN}),
    );
    assert!(
        e.contains("branch Sign is already in model NPC, attached at 'npc' by urn:o/has_sign")
            && e.contains("cannot also be attached at 'ties'"),
        "{e}"
    );
    let e = refused(&mut s, &mem, g("Sign", "npc", json!(HAS_OMEN)));
    assert!(
        e.contains("already in model NPC, attached at 'npc' by urn:o/has_sign")
            && e.contains("by urn:o/has_omen"),
        "{e}"
    );
    drop(s);

    // A model whose root has no class: nothing unchecked is grafted.
    let classless = fixture::scratch("graft-graphs-classless");
    for (id, doc) in world::graphs() {
        std::fs::write(classless.join(format!("{id}.json")), doc.to_string()).unwrap();
    }
    let mem2 = fixture::scratch("graft-mem-classless");
    let mut s = open(&Setup {
        graphs: vec![classless],
        memory: Some(&mem2),
        ..setup.clone()
    })
    .unwrap();
    let e = refused(&mut s, &mem2, g("Sign", "npc", json!(HAS_SIGN)));
    assert!(
        e.contains("'npc' of model NPC has no ontology class"),
        "{e}"
    );
    drop(s);

    // A model graph handed over ALREADY carrying the branch (another party's
    // graft, by the same rules): the model is left as it is and the layer
    // records the graft; elsewhere: refused.
    let s0 = open(&setup).unwrap();
    let grafted = fixture::scratch("graft-graphs-pregrafted");
    for m in &s0.models {
        std::fs::write(
            grafted.join(format!("{}.json", m.graph_id)),
            json!({"graph": [serde_json::to_value(&m.graph).unwrap()]}).to_string(),
        )
        .unwrap();
    }
    drop(s0);
    let mem3 = fixture::scratch("graft-mem-pregrafted");
    let mut s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![grafted],
        library: Some((&lib, &ont)),
        memory: Some(&mem3),
    })
    .unwrap();
    let nodes_before = s.models[s.model_index(G_NPC).unwrap()]
        .graph
        .nodes_slice()
        .len();
    let present = graft_sign(&mut s, "npc", HAS_SIGN);
    assert!(
        present["grafted"]["already_in_model"]
            .as_str()
            .unwrap()
            .contains("the model graph this server was given already carries this branch here"),
        "{present}"
    );
    assert_eq!(
        s.models[s.model_index(G_NPC).unwrap()]
            .graph
            .nodes_slice()
            .len(),
        nodes_before,
        "the model is not grafted twice"
    );
    assert_eq!(
        journal(&mem3).len(),
        1,
        "the layer records that it relies on the graft"
    );
    assert!(graft_sign(&mut s, "npc", HAS_SIGN)
        .get("already_grafted")
        .is_some());
    let e = refused(
        &mut s,
        &mem3,
        json!({"branch": "Sign", "into": "npc", "at": "ties", "property": HAS_SIGN}),
    );
    assert!(e.contains("already in model NPC, attached at 'npc'"), "{e}");
}

// ---------------------------------------------------------------------------
// 4. Replay.
// ---------------------------------------------------------------------------

#[test]
fn reopening_replays_the_graft_or_says_why_it_cannot() {
    let (mut s, mem, graphs, (lib, ont)) = server("replay", "wren");
    graft_sign(&mut s, "npc", HAS_SIGN);
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(4), "set": {"sign_meaning": "a horse's head"}}]}),
    );
    let model_then = serde_json::to_value(&s.models[s.model_index(G_NPC).unwrap()].graph).unwrap();
    let generation = std::fs::read_to_string(mem.join("current")).unwrap();
    drop(s);

    let setup = Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    };
    // Reopened on the BASE's graphs: the journal's graft is replayed.
    let s = open(&setup).expect("reopens");
    assert_eq!(
        serde_json::to_value(&s.models[s.model_index(G_NPC).unwrap()].graph).unwrap(),
        model_then,
        "replay gives the same graph, to the byte"
    );
    assert_eq!(
        std::fs::read_to_string(mem.join("current")).unwrap(),
        generation,
        "nothing was stale: the head was not re-emitted"
    );
    assert_eq!(
        ok(&s, "get", json!({"id": npc(4)}))["record"]["sign"]["sign_meaning"],
        "a horse's head"
    );
    assert_eq!(
        count(&ok(&s, "query", has_value("npc", "sign_meaning"))),
        Some(1)
    );
    assert!(field_ids(&ok(&s, "browse", json!({"model": "npc"}))).contains(&"sighting_note"));
    assert_eq!(
        ok(&s, "scene", json!({"about": npc(4)}))["entities"][0]["fields"]["sign_meaning"],
        "a horse's head"
    );
    assert_eq!(s.memory.as_ref().unwrap().grafts().count(), 1);
    // The graph file the layer was emitted from is the same graph.
    let emitted: Value = serde_json::from_slice(
        &std::fs::read(mem.join("src/graphs").join(format!("{G_NPC}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(emitted["graph"][0], model_then);
    drop(s);

    let fails = |setup: &Setup, words: &[&str]| {
        let e = open(setup).err().expect("the memory is not attached");
        eprintln!("REPLAY REFUSED|{e}");
        for w in words {
            assert!(e.contains(w), "'{w}' not in: {e}");
        }
        assert!(
            e.contains("the memory journal's graft 1 (branch Sign into model NPC")
                && e.contains("so the memory is not attached"),
            "{e}"
        );
    };
    // No library.
    fails(
        &Setup {
            library: None,
            ..setup.clone()
        },
        &["this server was started without a branch library"],
    );
    // The branch file changed (a field added): the graph id is the same; the hash is not, and
    // (from alizarin 2.0.0-alpha.154) neither is the publication id.
    let (lib2, ont2) = library("replay-changed", ONT, &[]);
    let mut changed = sign_branch();
    let before: StaticGraph = serde_json::from_value(changed["graph"][0].clone()).unwrap();
    let mut recipe = vec![
        json!({"CreateGraph": {"name": "Sign", "is_resource": false, "root_alias": "sign", "root_ontology_class": "urn:o/Sign"}}),
    ];
    recipe.push(add(
        None,
        "sign_meaning",
        "string",
        "1",
        Some("urn:o/Meaning"),
        "urn:o/has_meaning",
        json!(null),
    ));
    recipe.push(add(
        None,
        "sign_colour",
        "string",
        "1",
        Some("urn:o/Meaning"),
        "urn:o/has_meaning",
        json!(null),
    ));
    changed = create(recipe);
    let after: StaticGraph = serde_json::from_value(changed["graph"][0].clone()).unwrap();
    assert_eq!(before.graphid, after.graphid);
    assert_ne!(
        before.publication.as_ref().unwrap()["publicationid"],
        after.publication.as_ref().unwrap()["publicationid"],
        "alizarin tells the versions apart"
    );
    std::fs::write(lib2.join("sign.json"), changed.to_string()).unwrap();
    fails(
        &Setup {
            library: Some((&lib2, &ont2)),
            ..setup.clone()
        },
        &[
            "has changed since it was grafted",
            "its SHA-256 was",
            "a published branch must not change",
        ],
    );
    // The same graph, re-serialised with other whitespace, is also a changed file.
    std::fs::write(
        lib2.join("sign.json"),
        serde_json::to_string_pretty(&sign_branch()).unwrap(),
    )
    .unwrap();
    fails(
        &Setup {
            library: Some((&lib2, &ont2)),
            ..setup.clone()
        },
        &["has changed since it was grafted"],
    );
    // The branch is gone.
    std::fs::remove_file(lib2.join("sign.json")).unwrap();
    fails(
        &Setup {
            library: Some((&lib2, &ont2)),
            ..setup.clone()
        },
        &["has no branch with graph id"],
    );
    // The branch is there, unchanged, and no longer passes (the ontology lost a property).
    let (lib3, ont3) = library(
        "replay-ontology",
        &ONT.replace("has_kind", "had_kind"),
        &[("sign.json", sign_branch())],
    );
    fails(
        &Setup {
            library: Some((&lib3, &ont3)),
            ..setup.clone()
        },
        &[
            "holds the branch (sign.json) but does not offer it",
            "the ontology has no property 'urn:o/has_kind'",
        ],
    );
    // The attaching edge is no longer valid (has_sign now runs from a Place).
    let (lib4, ont4) = library(
        "replay-edge",
        &ONT.replace(
            r#"<rdfs:domain rdf:resource="Being"/><rdfs:range rdf:resource="Sign"/>"#,
            r#"<rdfs:domain rdf:resource="Place"/><rdfs:range rdf:resource="Sign"/>"#,
        ),
        &[("sign.json", sign_branch())],
    );
    // A replay is not checked against the ontology: the memory is attached, the value read, and overview says it.
    let drifted = open(&Setup {
        library: Some((&lib4, &ont4)),
        ..setup.clone()
    })
    .expect("attached");
    assert_eq!(
        ok(&drifted, "get", json!({"id": npc(4)}))["record"]["sign"]["sign_meaning"],
        "a horse's head"
    );
    let drift = ok(&drifted, "overview", json!({}))["source"]["schema_drift"].clone();
    eprintln!("DRIFT|edge|{drift}");
    assert_eq!(
        drift["fields"],
        json!([{
            "branch": "Sign", "into": "NPC", "layers": ["memory"],
            "no_longer_fits": ["'sign' hangs from 'npc' by has_sign, which no longer holds: Property 'has_sign' is not valid for domain class 'Being' (declared domain: Place). What its values mean there is in doubt"],
        }])
    );
    drop(drifted);
    // The model is not among the graphs handed over.
    let only_place = fixture::scratch("graft-graphs-only-place");
    std::fs::copy(
        graphs.join(format!("{G_PLACE}.json")),
        only_place.join(format!("{G_PLACE}.json")),
    )
    .unwrap();
    let e = open(&Setup {
        graphs: vec![only_place],
        ..setup.clone()
    })
    .err()
    .unwrap();
    assert!(
        e.contains("this server was given no model graph")
            && e.contains("so the memory is not attached"),
        "{e}"
    );

    // A failed attach leaves the session reading the graphs it was handed.
    let mut s = Session::open(&Config {
        layers: setup.layers.clone(),
        graphs: setup.graphs.clone(),
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .unwrap();
    assert!(s.attach_memory(&mem, None).is_err());
    assert!(s.memory.is_none());
    assert!(!field_ids(&ok(&s, "browse", json!({"model": "npc"}))).contains(&"sign_meaning"));
    drop(s);

    // And with everything back as it was, it opens again and writes.
    let mut s = open(&setup).expect("reopens");
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"sign_meaning": "a broken oar"}}]}),
    );
    assert_eq!(
        count(&ok(&s, "query", has_value("npc", "sign_meaning"))),
        Some(2)
    );
}

// ---------------------------------------------------------------------------
// 5. Two layers graft independently; what a reader without the graft is told.
// ---------------------------------------------------------------------------

#[test]
fn two_layers_that_graft_independently_read_as_one_field() {
    // Two parties who share the base, its graphs and the published library,
    // and nothing else: separate servers, separate memory directories.
    let (mut a, mem_a, graphs, (lib, ont)) = server("two-a", "wren");
    graft_sign(&mut a, "npc", HAS_SIGN);
    write(
        &mut a,
        "remember",
        json!({"facts": [
        {"about": npc(1), "set": {"sign_meaning": "a horse's head"}, "note": "seen at the ford"},
        {"about": npc(4), "set": {"sign_meaning": "a white hart"}}]}),
    );
    let graph_a = serde_json::to_value(&a.models[a.model_index(G_NPC).unwrap()].graph).unwrap();
    let layer_a = a.memory.as_ref().unwrap().layer().unwrap();
    drop(a);
    let mem_b = fixture::scratch("graft-mem-finch-two-b");
    let b_alone = Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        library: Some((&lib, &ont)),
        memory: Some(&mem_b),
    };
    let mut b = open(&b_alone).unwrap();
    graft_sign(&mut b, "npc", HAS_SIGN);
    write(
        &mut b,
        "remember",
        json!({"facts": [
        {"about": npc(3), "set": {"sign_meaning": "a broken oar"}},
        {"about": npc(4), "set": {"sign_meaning": "a black hound"}}]}),
    );
    let graph_b = serde_json::to_value(&b.models[b.model_index(G_NPC).unwrap()].graph).unwrap();
    assert_eq!(
        graph_a, graph_b,
        "two independent grafts: the same model graph, every id"
    );
    let layer_b = b.memory.as_ref().unwrap().layer().unwrap();
    drop(b);

    // B reads A's layer beneath its own. Its journal's graft is replayed;
    // A's values sit under the same field ids.
    let b_over_a = Setup {
        layers: vec![head().0.clone(), layer_a.clone()],
        graphs: vec![graphs.clone()],
        library: Some((&lib, &ont)),
        memory: Some(&mem_b),
    };
    let mut s = open(&b_over_a).expect("B over A");
    let all = ok(&s, "query", has_value("npc", "sign_meaning"));
    eprintln!("STACKED|query|{all}");
    assert_eq!(
        count(&all),
        Some(3),
        "Alder (A), Hroth (B), Ysolde (both): one field"
    );
    let alder = ok(&s, "get", json!({"id": npc(1)}));
    eprintln!("STACKED|get Alder|{alder}");
    assert_eq!(alder["record"]["sign"]["sign_meaning"], "a horse's head");
    assert!(
        alder["remembered"].to_string().contains("wren@unsigned")
            && alder["remembered"].to_string().contains("seen at the ford"),
        "{}",
        alder["remembered"]
    );
    assert_eq!(
        ok(&s, "get", json!({"id": npc(3)}))["record"]["sign"]["sign_meaning"],
        "a broken oar"
    );
    // One Sign per record: where both layers hold one, the upper layer's is read.
    let ysolde = ok(&s, "get", json!({"id": npc(4)}));
    eprintln!("STACKED|get Ysolde|{ysolde}");
    assert_eq!(ysolde["record"]["sign"]["sign_meaning"], "a black hound");
    assert!(
        ok(&s, "overview", json!({}))["source"]
            .get("schema_not_in_use")
            .is_none(),
        "nothing is missing here"
    );
    // A graft of the same branch at the same place again is still a no-op;
    // at another place it is refused.
    assert!(graft_sign(&mut s, "npc", HAS_SIGN)
        .get("already_grafted")
        .is_some());
    drop(s);

    // A third party over A's layer: it must graft where A did.
    let mem_c = fixture::scratch("graft-mem-crow-two-c");
    let c_over_a = Setup {
        memory: Some(&mem_c),
        ..b_over_a.clone()
    };
    let mut c = open(&c_over_a).unwrap();
    // Before it grafts, it is told what it cannot show.
    let gaps = ok(&c, "overview", json!({}))["source"]["schema_not_in_use"].clone();
    eprintln!("GAPS|C before grafting|{gaps}");
    assert_eq!(gaps["layers"][0]["layer"], "wren@unsigned");
    assert_eq!(
        (
            gaps["layers"][0]["values_not_shown"].as_u64(),
            gaps["layers"][0]["unknown_field_groups"].as_u64()
        ),
        (Some(2), Some(1))
    );
    assert_eq!(
        (
            gaps["layers"][0]["grafts"][0]["branch"].as_str(),
            gaps["layers"][0]["grafts"][0]["into"].as_str(),
            gaps["layers"][0]["grafts"][0]["in_use"].as_bool()
        ),
        (Some("Sign"), Some("NPC"), Some(false))
    );
    assert!(
        !ok(&c, "get", json!({"id": npc(1)}))
            .to_string()
            .contains("horse"),
        "and does not show it"
    );
    let e = refused(
        &mut c,
        &mem_c,
        json!({"branch": "Sign", "into": "npc", "at": "ties", "property": HAS_SIGN}),
    );
    assert!(e.contains("layer wren@unsigned, lower in this stack, grafted branch Sign into NPC at 'npc' by urn:o/has_sign") && e.contains("Graft it there, or not at all"), "{e}");
    let e = refused(
        &mut c,
        &mem_c,
        json!({"branch": "Sign", "into": "npc", "property": HAS_OMEN}),
    );
    assert!(
        e.contains("layer wren@unsigned, lower in this stack"),
        "{e}"
    );
    let done = graft_sign(&mut c, "npc", HAS_SIGN);
    assert_eq!(done["grafted"]["same_fields_as"], json!(["wren@unsigned"]));
    // Having grafted, it reads A's values; nothing is missing any more.
    assert_eq!(
        ok(&c, "get", json!({"id": npc(1)}))["record"]["sign"]["sign_meaning"],
        "a horse's head"
    );
    assert_eq!(
        count(&ok(&c, "query", has_value("npc", "sign_meaning"))),
        Some(2)
    );
    assert!(ok(&c, "overview", json!({}))["source"]
        .get("schema_not_in_use")
        .is_none());
    drop(c);

    // A changed branch under A's graft: a layer above may not graft the other version.
    let (lib2, ont2) = library(
        "two-changed",
        ONT,
        &[(
            "sign.json",
            serde_json::from_str(&serde_json::to_string_pretty(&sign_branch()).unwrap()).unwrap(),
        )],
    );
    std::fs::write(
        lib2.join("sign.json"),
        serde_json::to_string_pretty(&sign_branch()).unwrap(),
    )
    .unwrap();
    let mem_d = fixture::scratch("graft-mem-dove-two-d");
    let mut d = open(&Setup {
        memory: Some(&mem_d),
        library: Some((&lib2, &ont2)),
        ..b_over_a.clone()
    })
    .unwrap();
    let e = refused(
        &mut d,
        &mem_d,
        json!({"branch": "Sign", "into": "npc", "property": HAS_SIGN}),
    );
    assert!(
        e.contains("layer wren@unsigned grafted ANOTHER VERSION of branch Sign into NPC"),
        "{e}"
    );
    drop(d);

    // A reader of both layers with the BASE's graphs and no library: it is
    // told, per layer, what it does not show.
    let both = vec![head().0.clone(), layer_a.clone(), layer_b.clone()];
    let reader = open(&Setup {
        layers: both.clone(),
        graphs: vec![graphs.clone()],
        library: None,
        memory: None,
    })
    .unwrap();
    let overview = ok(&reader, "overview", json!({}));
    let gaps = &overview["source"]["schema_not_in_use"];
    eprintln!("GAPS|reader of both, base graphs|{gaps}");
    let layers = gaps["layers"].as_array().expect("said");
    assert_eq!(
        layers
            .iter()
            .map(|l| l["layer"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["wren@unsigned", "finch@unsigned"]
    );
    assert_eq!(
        layers
            .iter()
            .map(|l| l["values_not_shown"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![2, 2]
    );
    assert!(layers.iter().all(|l| l["grafts"][0]["in_use"] == false
        && l["grafts"][0]["note"]
            .as_str()
            .unwrap()
            .contains("does not carry this branch")));
    assert!(gaps["means"].as_str().unwrap().contains("NOT shown"));
    assert!(!ok(&reader, "get", json!({"id": npc(1)}))["record"]
        .to_string()
        .contains("horse"));
    drop(reader);

    // The same reader handed A's model graphs (the files its layer was emitted
    // from): both layers' values, one field, nothing missing.
    let reader = open(&Setup {
        layers: both,
        graphs: vec![mem_a.join("src/graphs"), graphs.clone()],
        library: None,
        memory: None,
    })
    .unwrap();
    let overview = ok(&reader, "overview", json!({}));
    assert!(
        overview["source"].get("schema_not_in_use").is_none(),
        "{}",
        overview["source"]
    );
    let all = ok(&reader, "query", has_value("npc", "sign_meaning"));
    assert_eq!(count(&all), Some(3));
    assert_eq!(
        ok(&reader, "get", json!({"id": npc(1)}))["record"]["sign"]["sign_meaning"],
        "a horse's head"
    );
    assert_eq!(
        ok(&reader, "get", json!({"id": npc(3)}))["record"]["sign"]["sign_meaning"],
        "a broken oar"
    );
    let ysolde = ok(&reader, "get", json!({"id": npc(4)}));
    eprintln!("READER|get Ysolde|{ysolde}");
    assert_eq!(
        ysolde["record"]["sign"]["sign_meaning"], "a black hound",
        "the upper layer's, for a single-valued group"
    );
    assert!(
        ysolde.to_string().contains("wren@unsigned"),
        "and the lower layer's is named as not shown: {ysolde}"
    );
}

// ---------------------------------------------------------------------------
// 6. The tier.
// ---------------------------------------------------------------------------

/// The scene world's ontology: the classes its models use (the base's own
/// models are checked against the ontology at start) and the properties the
/// branch needs. The world's edges carry no property.
const CRM_ONT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
         xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#" xml:base="http://www.cidoc-crm.org/cidoc-crm/">
  <rdfs:Class rdf:about="E21_Person"/>
  <rdfs:Class rdf:about="E53_Place"/>
  <rdfs:Class rdf:about="E13_Attribute_Assignment"/>
  <rdfs:Class rdf:about="E62_String"/>
  <rdfs:Class rdf:about="E5_Event"/>
  <rdfs:Class rdf:about="E29_Design_or_Procedure"/>
  <rdfs:Class rdf:about="E52_Time-Span"/>
  <rdfs:Class rdf:about="E55_Type"/>
  <rdfs:Class rdf:about="E74_Group"/>
  <rdf:Property rdf:about="P140i_was_attributed_by">
    <rdfs:domain rdf:resource="E21_Person"/><rdfs:range rdf:resource="E13_Attribute_Assignment"/>
  </rdf:Property>
  <rdf:Property rdf:about="P3_has_note">
    <rdfs:domain rdf:resource="E13_Attribute_Assignment"/><rdfs:range rdf:resource="E62_String"/>
  </rdf:Property>
  <rdf:Property rdf:about="P14_carried_out_by">
    <rdfs:domain rdf:resource="E13_Attribute_Assignment"/><rdfs:range rdf:resource="E21_Person"/>
  </rdf:Property>
</rdf:RDF>"#;

#[test]
fn a_tier_holds_for_a_graft_and_after_it() {
    use scene_world::{full, informant, person, player, G_INFORMANT, G_PERSON, P_SECRET, WITHHELD};
    let crm = |l: &str| format!("{}{l}", fixture::CRM);
    // A branch with a link that may point at a Person or at an Informant (a model the tier withholds).
    let rumour = create(vec![
        json!({"CreateGraph": {"name": "Rumour", "is_resource": false, "root_alias": "rumour", "root_ontology_class": crm("E13_Attribute_Assignment")}}),
        add(
            None,
            "rumour_text",
            "string",
            "1",
            Some(&crm("E62_String")),
            &crm("P3_has_note"),
            json!(null),
        ),
        add(
            None,
            "rumour_from",
            "resource-instance",
            "1",
            Some(&crm("E21_Person")),
            &crm("P14_carried_out_by"),
            json!({"graphs": [{"graphid": G_PERSON}, {"graphid": G_INFORMANT}]}),
        ),
    ]);
    // A branch whose link is classed a person, yet may point at a Place.
    let sighting = create(vec![
        json!({"CreateGraph": {"name": "Sighting", "is_resource": false, "root_alias": "sighting", "root_ontology_class": crm("E13_Attribute_Assignment")}}),
        add(
            None,
            "seen_by",
            "resource-instance",
            "1",
            Some(&crm("E21_Person")),
            &crm("P14_carried_out_by"),
            json!({"graphs": [{"graphid": G_PERSON}, {"graphid": scene_world::G_PLACE}]}),
        ),
    ]);
    let (lib, ont) = library(
        "tier",
        CRM_ONT,
        &[("rumour.json", rumour), ("sighting.json", sighting)],
    );
    let by = crm("P140i_was_attributed_by");
    let (full_head, graphs) = full().clone();
    let (tier, _) = player().clone();
    let mem = fixture::scratch("graft-mem-tier");
    let mut s = open(&Setup {
        layers: vec![full_head, tier],
        graphs: vec![graphs],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    })
    .unwrap();
    assert_eq!(
        s.branches.as_ref().unwrap().branches.len(),
        2,
        "{:?}",
        s.branches.as_ref().unwrap().rejected
    );
    let journal_len = || journal(&mem).len();

    // Into a withheld model: refused in the reader's own words.
    let e = call_mut(
        &mut s,
        "graft",
        json!({"branch": "Rumour", "into": "Informant", "property": by}),
    )
    .unwrap_err();
    assert_eq!(e, format!("denied: model '{G_INFORMANT}' is out of scope for this tier (excluded model). Nothing was written"));
    let e = call_mut(
        &mut s,
        "graft",
        json!({"branch": "Rumour", "into": G_INFORMANT, "property": by}),
    )
    .unwrap_err();
    assert!(e.starts_with("denied: model"), "{e}");
    // Under a withheld field group: refused.
    let e = call_mut(
        &mut s,
        "graft",
        json!({"branch": "Rumour", "into": "person", "at": "secret_notes_group", "property": by}),
    )
    .unwrap_err();
    assert!(
        e.contains("denied: 'secret_notes_group' is out of scope for this tier")
            && e.contains(&fixture::ng(G_PERSON, P_SECRET)),
        "{e}"
    );
    // A refusal that lists the models does not list the withheld one.
    let e = call_mut(
        &mut s,
        "graft",
        json!({"branch": "Rumour", "into": "nobody", "property": by}),
    )
    .unwrap_err();
    assert!(
        e.contains("Models: Person, Place, Event, Group, Rule") && !e.contains("Informant"),
        "{e}"
    );
    // A branch with a link to a model that is not of the link's class: refused with the
    // models named, and the withheld Informant (a person too) is not among those it could point at.
    let e = call_mut(
        &mut s,
        "graft",
        json!({"branch": "Sighting", "into": "person", "property": by}),
    )
    .unwrap_err();
    assert_eq!(
        e,
        "graft: branch Sighting: link 'seen_by' is classed E21 Person, so the records it points at must be of that class or one beneath it. Not so: Place (E53 Place). Models it could point at: Person. Nothing was written"
    );
    assert_eq!(journal_len(), 0);

    let before_browse = ok(&s, "browse", json!({"model": "person"}));
    // Into a readable model: grafted, and written to.
    let done = write(
        &mut s,
        "graft",
        json!({"branch": "Rumour", "into": "person", "property": by, "because": "hearsay needs its source"}),
    );
    assert_eq!(
        done["grafted"]["fields"],
        json!(["rumour_text (text)", "rumour_from (link)"])
    );
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": person(2), "set": {"rumour_text": "trades with the reeve", "rumour_from": person(1)}}]}),
    );
    // A link into the withheld model through the grafted field: refused, and no oracle.
    let to_informant = call_mut(&mut s, "remember", json!({"facts": [{"about": person(3), "set": {"rumour_text": "x", "rumour_from": informant(1)}}]})).unwrap_err();
    let to_nobody = call_mut(&mut s, "remember", json!({"facts": [{"about": person(3), "set": {"rumour_text": "x", "rumour_from": "99999999-0000-4000-8000-000000000001"}}]})).unwrap_err();
    eprintln!("TIER|link to an excluded record|{to_informant}");
    assert_eq!(
        to_informant.replace(&informant(1), "ID"),
        to_nobody.replace("99999999-0000-4000-8000-000000000001", "ID"),
        "absent and withheld are worded alike"
    );

    // Nothing withheld shows anywhere a graft touched.
    let overview = ok(&s, "overview", json!({}));
    let person_fields = overview["memory"]["fields"]["models"]["Person"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        person_fields.contains("rumour{rumour_from link > Person; rumour_text text}"),
        "the withheld model is not named as a target: {person_fields}"
    );
    assert!(overview["memory"]["fields"]["models"]
        .get("Informant")
        .is_none());
    assert!(!person_fields.contains("secret_notes"));
    assert!(!overview["models"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["name"] == "Informant"));
    let browse = ok(&s, "browse", json!({"model": "person"}));
    assert!(
        field_ids(&browse).contains(&"rumour_text")
            && !field_ids(&browse).contains(&"secret_notes")
    );
    let got = ok(&s, "get", json!({"id": person(2)}));
    assert_eq!(
        got["record"]["rumour"]["rumour_text"],
        "trades with the reeve"
    );
    let scene = ok(&s, "scene", json!({"about": person(2)}));
    for answer in [
        &overview,
        &browse,
        &got,
        &scene,
        &done,
        &ok(&s, "query", has_value("person", "rumour_text")),
    ] {
        let text = answer.to_string().to_lowercase();
        for word in WITHHELD {
            assert!(
                !text.contains(word),
                "'{word}' through a player's tier: {answer}"
            );
        }
    }
    for answer in [&overview, &got, &scene, &done] {
        assert!(
            !answer.to_string().to_lowercase().contains("informant"),
            "the withheld model is named: {answer}"
        );
    }
    // NOT the graft's doing, and pinned so that it is seen: `browse` names a
    // link field's DECLARED target models from the model graph, a withheld
    // one included. It did so before the graft (the base's `handler`), and
    // does so for a grafted link field that declares one.
    assert_eq!(
        before_browse["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == "handler")
            .unwrap()["links_to"][0]["model"],
        "Informant"
    );
    assert!(browse["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "rumour_from")
        .unwrap()["links_to"]
        .to_string()
        .contains("Informant"));
    // The emitted layer's graph file for Person is the session's graph: the
    // layer carries no model the tier withholds.
    let emitted: Vec<String> = std::fs::read_dir(mem.join("src/graphs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(emitted, vec![format!("{G_PERSON}.json")]);
    // Reopened under the same tier, the graft replays and the tier still holds.
    drop(s);
    let (full_head, graphs) = full().clone();
    let (tier, _) = player().clone();
    let s = open(&Setup {
        layers: vec![full_head, tier],
        graphs: vec![graphs],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    })
    .expect("reopens");
    assert_eq!(
        ok(&s, "get", json!({"id": person(2)}))["record"]["rumour"]["rumour_text"],
        "trades with the reeve"
    );
    assert!(call(&s, "query", has_value("person", "secret_notes"))
        .unwrap_err()
        .contains("denied: 'secret_notes' is out of scope for this tier"));
    assert!(call(&s, "get", json!({"id": informant(1)})).is_err());
}

// ---------------------------------------------------------------------------
// 7. Over the wire.
// ---------------------------------------------------------------------------

#[test]
fn graft_over_the_protocol() {
    let (mut s, mem, _graphs, _lib) = server("wire", "wren");
    let call_line = |s: &mut Session, id: u64, name: &str, args: Value| -> Value {
        let line = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}}).to_string();
        handle_line_mut(s, &line).expect("an answer")
    };
    let answer = call_line(
        &mut s,
        1,
        "graft",
        json!({"branch": "Sign", "into": "place", "property": HAS_SIGN}),
    );
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    assert!(
        answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Valid from Place to Sign: urn:o/has_omen"),
        "{answer}"
    );
    let answer = call_line(
        &mut s,
        2,
        "graft",
        json!({"branch": "Sign", "into": "place", "property": HAS_OMEN}),
    );
    assert_ne!(answer["result"]["isError"], true, "{answer}");
    assert_eq!(journal(&mem).len(), 1);
    let answer = call_line(
        &mut s,
        3,
        "remember",
        json!({"facts": [{"about": place(3), "set": {"sign_meaning": "three crows"}}]}),
    );
    assert_ne!(answer["result"]["isError"], true, "{answer}");
    assert_eq!(
        ok(&s, "get", json!({"id": place(3)}))["record"]["sign"]["sign_meaning"],
        "three crows"
    );
}

// ---------------------------------------------------------------------------
// 8. Literal classes, and the base's own models against the ontology.
// ---------------------------------------------------------------------------

const E62: &str = "http://www.cidoc-crm.org/cidoc-crm/E62_String";

/// The published CIDOC CRM RDFS in miniature: no primitive value class is
/// declared, and `P3_has_note` ranges over `rdfs:Literal`.
const CRM_AS_PUBLISHED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
         xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#" xml:base="http://www.cidoc-crm.org/cidoc-crm/">
  <rdfs:Class rdf:about="E1_CRM_Entity"/>
  <rdfs:Class rdf:about="E21_Person"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E53_Place"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E55_Type"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E73_Information_Object"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdf:Property rdf:about="P3_has_note">
    <rdfs:domain rdf:resource="E1_CRM_Entity"/><rdfs:range rdf:resource="http://www.w3.org/2000/01/rdf-schema#Literal"/>
  </rdf:Property>
  <rdf:Property rdf:about="P2_has_type">
    <rdfs:domain rdf:resource="E1_CRM_Entity"/><rdfs:range rdf:resource="E55_Type"/>
  </rdf:Property>
  <rdf:Property rdf:about="P129i_is_subject_of">
    <rdfs:domain rdf:resource="E1_CRM_Entity"/><rdfs:range rdf:resource="E73_Information_Object"/>
  </rdf:Property>
</rdf:RDF>"#;

/// The structured world's models as CRM classes: NPC an E21_Person, Place an E53_Place.
fn crm_graphs(tag: &str) -> PathBuf {
    let crm = |l: &str| format!("{}{l}", fixture::CRM);
    classed_graphs(tag, &|id, g| {
        let class = json!([crm(if id == G_NPC {
            "E21_Person"
        } else {
            "E53_Place"
        })]);
        g["root"]["ontologyclass"] = class.clone();
        for n in g["nodes"].as_array_mut().unwrap() {
            if n["ontologyclass"].is_array() {
                n["ontologyclass"] = class.clone();
            }
        }
    })
}

fn not_offered<'a>(s: &'a Session, file: &str) -> &'a str {
    let library = s.branches.as_ref().unwrap();
    library
        .rejected
        .iter()
        .find(|r| r.file == file)
        .map(|r| r.why.as_str())
        .unwrap_or_else(|| panic!("{file} is offered; rejected: {:?}", library.rejected))
}

#[test]
fn a_crm_primitive_is_valid_exactly_where_the_property_takes_a_literal() {
    let crm = |l: &str| format!("{}{l}", fixture::CRM);
    let branch = |name: &str, fields: Vec<Value>| {
        let mut m = vec![
            json!({"CreateGraph": {"name": name, "is_resource": false, "root_alias": name.to_lowercase(), "root_ontology_class": crm("E73_Information_Object")}}),
        ];
        m.extend(fields);
        create(m)
    };
    // As the Cairn models type a text field: an E62_String by P3_has_note.
    let note = branch(
        "Note",
        vec![add(
            None,
            "note_text",
            "string",
            "1",
            Some(E62),
            &crm("P3_has_note"),
            json!(null),
        )],
    );
    // P3_has_note takes a literal: a person is none.
    let person = branch(
        "Whose",
        vec![add(
            None,
            "pn_who",
            "string",
            "1",
            Some(&crm("E21_Person")),
            &crm("P3_has_note"),
            json!(null),
        )],
    );
    // P2_has_type takes an E55_Type: a string is none.
    let typed = branch(
        "Typed",
        vec![add(
            None,
            "typed_as",
            "string",
            "1",
            Some(E62),
            &crm("P2_has_type"),
            json!(null),
        )],
    );
    // A literal has no properties of its own.
    let deep = branch(
        "Deep",
        vec![
            add(
                None,
                "deep_text",
                "semantic",
                "1",
                Some(E62),
                &crm("P3_has_note"),
                json!(null),
            ),
            add(
                Some("deep_text"),
                "deep_more",
                "string",
                "1",
                Some(E62),
                &crm("P3_has_note"),
                json!(null),
            ),
        ],
    );
    let (lib, ont) = library(
        "literal",
        CRM_AS_PUBLISHED,
        &[
            ("note.json", note),
            ("person.json", person),
            ("typed.json", typed),
            ("deep.json", deep),
        ],
    );
    let graphs = crm_graphs("literal");
    let mem = fixture::scratch("graft-mem-literal");
    let setup = Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    };
    let mut s = open(&setup).unwrap();
    {
        let library = s.branches.as_ref().unwrap();
        // The six primitives were added, as literal classes, because the ontology defines the CRM namespace.
        for c in [
            "E59_Primitive_Value",
            "E60_Number",
            "E61_Time_Primitive",
            "E62_String",
            "E94_Space_Primitive",
            "E95_Spacetime_Primitive",
        ] {
            assert!(
                library.ontology.has_class(&crm(c)) && library.ontology.is_literal(&crm(c)),
                "{c}"
            );
        }
        assert!(!library.ontology.is_literal(&crm("E21_Person")));
        assert_eq!(
            library.ontology.literal_said(),
            "6 literal classes (the CIDOC CRM primitive value classes among them)"
        );
        assert_eq!(
            library
                .branches
                .iter()
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Note"],
            "{:?}",
            library.rejected
        );
        assert!(library.base.agrees(), "{:?}", library.base);
    }
    for file in ["person.json", "typed.json", "deep.json"] {
        eprintln!("LITERAL|not offered|{file}|{}", not_offered(&s, file));
    }
    assert!(
        not_offered(&s, "person.json").contains("edge 'whose' -> 'pn_who': P3_has_note takes a literal (E59_Primitive_Value, E60_Number, E61_Time_Primitive, E62_String, E94_Space_Primitive, E95_Spacetime_Primitive, Literal), not E21_Person"),
        "{}",
        not_offered(&s, "person.json")
    );
    assert!(
        not_offered(&s, "typed.json").contains("edge 'typed' -> 'typed_as': E62_String is a literal class (a value), and P2_has_type does not take a literal (declared range: E55_Type)"),
        "{}",
        not_offered(&s, "typed.json")
    );
    assert!(
        not_offered(&s, "deep.json").contains("edge 'deep_text' -> 'deep_more': E62_String is a literal class (a value): it cannot be the domain of P3_has_note, or of any property"),
        "{}",
        not_offered(&s, "deep.json")
    );
    // The branch typed with a primitive is offered, grafts, and its field is written and read.
    let overview = ok(&s, "overview", json!({}));
    assert_eq!(
        overview["memory"]["branches"]["offered"][0]["fields"],
        "note_text text [E62_String via P3_has_note]"
    );
    // A literal is no attach point's range either: the root of Note is an E73, and P3_has_note does not lead to it.
    let e = refused(
        &mut s,
        &mem,
        json!({"branch": "Note", "into": "npc", "property": crm("P3_has_note")}),
    );
    assert!(
        e.contains("P3_has_note takes a literal (")
            && e.contains("), not E73_Information_Object")
            && e.contains("P129i_is_subject_of"),
        "{e}"
    );
    write(
        &mut s,
        "graft",
        json!({"branch": "Note", "into": "npc", "property": crm("P129i_is_subject_of"), "because": "what is said of someone fits no field"}),
    );
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"note_text": "walks with a limp"}}]}),
    );
    assert_eq!(
        ok(&s, "get", json!({"id": npc(1)}))["record"]["note"]["note_text"],
        "walks with a limp"
    );
    let browse = ok(&s, "browse", json!({"model": "npc"}));
    let field = browse["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "note_text")
        .expect("listed");
    assert_eq!(
        (field["class"].as_str(), field["property"].as_str()),
        (Some(E62), Some(crm("P3_has_note").as_str()))
    );
    // There is no switch: alizarin's validator has the six itself.
    let library = s.branches.as_ref().unwrap();
    assert!(library.ontology.has_class(E62) && library.ontology.is_literal(E62));
}

#[test]
fn an_ontology_that_is_not_crm_gets_no_primitives_and_may_declare_its_own_literals() {
    // The toy ontology the other tests use: nothing is added to it.
    let (s, _mem, _graphs, _lib) = server("toy-literal", "wren");
    let toy = &s.branches.as_ref().unwrap().ontology;
    assert_eq!(toy.literal_said(), "0 literal classes");
    assert_eq!(
        toy.classes(),
        7,
        "Thing, Being, Place, Sign, Meaning, Sighting, Kind, and no more"
    );
    assert!(!toy.has_class(E62) && !toy.is_literal(E62));
    drop(s);

    // The same ontology with a second file that declares literal classes of its own:
    // Text and Count are literal, Word is a Text; `says` takes any literal, `spells` a Text.
    let own = ONT.replace(
        "</rdf:RDF>",
        r#"  <rdfs:Class rdf:about="Text"><rdfs:subClassOf rdf:resource="http://www.w3.org/2000/01/rdf-schema#Literal"/></rdfs:Class>
  <rdfs:Class rdf:about="Word"><rdfs:subClassOf rdf:resource="Text"/></rdfs:Class>
  <rdfs:Class rdf:about="Count"><rdfs:subClassOf rdf:resource="http://www.w3.org/2000/01/rdf-schema#Literal"/></rdfs:Class>
  <rdf:Property rdf:about="says">
    <rdfs:domain rdf:resource="Sign"/><rdfs:range rdf:resource="http://www.w3.org/2000/01/rdf-schema#Literal"/>
  </rdf:Property>
  <rdf:Property rdf:about="spells">
    <rdfs:domain rdf:resource="Sign"/><rdfs:range rdf:resource="Text"/>
  </rdf:Property>
</rdf:RDF>"#,
    );
    let branch = |name: &str, fields: Vec<Value>| {
        let mut m = vec![
            json!({"CreateGraph": {"name": name, "is_resource": false, "root_alias": name.to_lowercase(), "root_ontology_class": "urn:o/Sign"}}),
        ];
        m.extend(fields);
        create(m)
    };
    let spoken = branch(
        "Spoken",
        vec![
            add(
                None,
                "spoken_said",
                "string",
                "1",
                Some("urn:o/Count"),
                "urn:o/says",
                json!(null),
            ),
            add(
                None,
                "spoken_word",
                "string",
                "1",
                Some("urn:o/Word"),
                "urn:o/spells",
                json!(null),
            ),
        ],
    );
    let meant = branch(
        "Meant",
        vec![add(
            None,
            "meant_said",
            "string",
            "1",
            Some("urn:o/Meaning"),
            "urn:o/says",
            json!(null),
        )],
    );
    // Which literal a literal range takes is alizarin's to decide: a Count is no Text.
    let counted = branch(
        "Counted",
        vec![add(
            None,
            "counted_word",
            "string",
            "1",
            Some("urn:o/Count"),
            "urn:o/spells",
            json!(null),
        )],
    );
    let (lib, ont) = library(
        "own-literal",
        &own,
        &[
            ("spoken.json", spoken),
            ("meant.json", meant),
            ("counted.json", counted),
        ],
    );
    let graphs = plain_graphs("own-literal");
    let mem = fixture::scratch("graft-mem-own-literal");
    let mut s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    })
    .unwrap();
    {
        let library = s.branches.as_ref().unwrap();
        assert_eq!(library.ontology.literal_said(), "3 literal classes");
        assert!(
            library.ontology.is_literal("urn:o/Word")
                && !library.ontology.is_literal("urn:o/Meaning")
                && !library.ontology.has_class(E62)
        );
        assert_eq!(
            library
                .branches
                .iter()
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Spoken"],
            "{:?}",
            library.rejected
        );
        assert!(library.base.agrees());
    }
    eprintln!("LITERAL|own|meant.json|{}", not_offered(&s, "meant.json"));
    eprintln!(
        "LITERAL|own|counted.json|{}",
        not_offered(&s, "counted.json")
    );
    assert!(
        not_offered(&s, "meant.json")
            .contains("says takes a literal (Literal, Count, Text, Word), not Meaning"),
        "{}",
        not_offered(&s, "meant.json")
    );
    assert!(
        not_offered(&s, "counted.json")
            .contains("Class 'Count' is not a valid range for property 'spells'")
            && not_offered(&s, "counted.json").contains("declared range: Text"),
        "{}",
        not_offered(&s, "counted.json")
    );
    write(
        &mut s,
        "graft",
        json!({"branch": "Spoken", "into": "npc", "property": HAS_SIGN, "because": "what a sign says fits no field"}),
    );
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"spoken_said": "three", "spoken_word": "crows"}}]}),
    );
    let got = ok(&s, "get", json!({"id": npc(1)}));
    assert_eq!(
        (
            &got["record"]["spoken"]["spoken_said"],
            &got["record"]["spoken"]["spoken_word"]
        ),
        (&json!("three"), &json!("crows"))
    );
}

#[test]
fn the_base_is_checked_against_the_ontology_when_the_server_starts() {
    // A base that agrees: grafting is offered, and `overview` says what was checked.
    let (mut s, mem, graphs, (lib, ont)) = server("basecheck", "wren");
    {
        let base = &s.branches.as_ref().unwrap().base;
        eprintln!("BASE|consistent|{:?}", base.report());
        assert!(
            base.agrees() && base.models == 2 && base.nodes > 0 && base.edges > 0,
            "{base:?}"
        );
        // The fixture's fields carry no class and its edges no property: counted, and no bar.
        assert!(
            base.without_class > 0 && base.without_property > 0,
            "{base:?}"
        );
    }
    assert!(s.grafting_offered());
    let said = ok(&s, "overview", json!({}))["memory"]["branches"]["base_ontology"]
        .as_str()
        .expect("one line")
        .to_string();
    eprintln!("BASE|overview|{said}");
    assert!(
        said.contains("of 2 models agree with the ontology this server was given")
            && said.contains("have no class")
            && said.contains("no property (not checked"),
        "{said}"
    );
    graft_sign(&mut s, "npc", HAS_SIGN);
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"sign_meaning": "a horse's head"}}]}),
    );
    drop(s);

    // The same base against an ontology it was not built with: Being and Place are not in it,
    // one edge has a property it lacks, and one a property that does not fit its ends.
    let wrong = ONT
        .replace(
            r#"<rdfs:Class rdf:about="Place"><rdfs:subClassOf rdf:resource="Thing"/></rdfs:Class>"#,
            "",
        )
        .replace(
            r#"<rdfs:range rdf:resource="Place"/>"#,
            r#"<rdfs:range rdf:resource="Thing"/>"#,
        );
    assert!(!wrong.contains("\"Place\""));
    let (wrong_lib, wrong_ont) =
        library("basecheck-wrong", &wrong, &[("sign.json", sign_branch())]);
    let edited = classed_graphs("basecheck-wrong", &|id, g| {
        if id != G_NPC {
            return;
        }
        let id_of = |g: &Value, alias: &str| {
            g["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["alias"] == alias)
                .unwrap()["nodeid"]
                .clone()
        };
        let (ties, tie_kind) = (id_of(g, "ties"), id_of(g, "tie_kind"));
        for n in g["nodes"].as_array_mut().unwrap() {
            if n["alias"] == "tie_kind" {
                n["ontologyclass"] = json!(["urn:o/Kind"]);
            }
        }
        for e in g["edges"].as_array_mut().unwrap() {
            if e["rangenode_id"] == ties {
                // has_sign runs from a Being to a Sign; `ties` is a Being.
                e["ontologyproperty"] = json!(HAS_SIGN);
            }
            if e["rangenode_id"] == tie_kind {
                e["ontologyproperty"] = json!("urn:o/has_portent");
            }
        }
    });
    let wrong_mem = fixture::scratch("graft-mem-basecheck-wrong");
    let mut s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![edited],
        library: Some((&wrong_lib, &wrong_ont)),
        memory: Some(&wrong_mem),
    })
    .expect("the server still starts");
    {
        let base = &s.branches.as_ref().unwrap().base;
        for line in base.report() {
            eprintln!("BASE|wrong|{line}");
        }
        assert!(!base.agrees());
        let why: Vec<(&str, usize, &str)> = base
            .disagreements
            .iter()
            .map(|d| (d.why.as_str(), d.count, d.first.as_str()))
            .collect();
        assert_eq!(why.len(), 3, "{why:?}");
        assert!(
            why.contains(&(
                "the ontology has no class 'urn:o/Place'",
                1,
                "Place: 'place'"
            )),
            "{why:?}"
        );
        assert!(
            why.contains(&(
                "the ontology has no property 'urn:o/has_portent'",
                1,
                "NPC: 'ties' -> 'tie_kind'"
            )),
            "{why:?}"
        );
        assert!(
            why.iter().any(|(w, n, at)| w
                .contains("Class 'Being' is not a valid range for property 'has_sign'")
                && *n == 1
                && *at == "NPC: 'npc' -> 'ties'"),
            "{why:?}"
        );
        assert_eq!(base.failing(), 3);
    }
    // Grafting is not offered: not in the tool list, not in the instructions, and a call says why.
    assert!(!s.grafting_offered());
    assert!(!tool_list_for(&s)["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "graft"));
    assert!(
        tool_list_for(&s)["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "remember"),
        "the memory is as it was"
    );
    assert!(!ros_madair_mcp::tools::instructions_for(&s).contains("`graft`"));
    let e = refused(
        &mut s,
        &wrong_mem,
        json!({"branch": "Sign", "into": "npc", "property": HAS_SIGN}),
    );
    assert!(e.starts_with("graft: grafting is NOT OFFERED: the models this server reads disagree with the ontology it was given (--ontology) in 3 places (3 kinds)") && e.ends_with("Nothing was written"), "{e}");
    let e = refused(
        &mut s,
        &wrong_mem,
        json!({"branch": "Sign", "into": "npc", "property": HAS_SIGN, "dry_run": true}),
    );
    assert!(e.contains("NOT OFFERED"), "{e}");
    // `overview` says so, with what disagrees; no branch is listed as on offer.
    let overview = ok(&s, "overview", json!({}));
    let branches = &overview["memory"]["branches"];
    eprintln!("BASE|wrong|overview|{branches}");
    assert!(branches["grafting"].as_str().unwrap().starts_with(
        "NOT OFFERED: the models this server reads disagree with the ontology it was given"
    ));
    assert!(branches.get("offered").is_none() && branches.get("how_to_read").is_none());
    let base = &branches["base_ontology"];
    assert_eq!((&base["disagree"], &base["kinds"]), (&json!(3), &json!(3)));
    assert!(
        base["first"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["why"] == "the ontology has no class 'urn:o/Place'"
                && d["count"] == 1
                && d["first"] == "Place: 'place'"),
        "{base}"
    );
    assert!(
        base["not_checked"]["nodes_without_class"].as_u64().unwrap() > 0
            && base.get("withheld").is_none(),
        "{base}"
    );
    // Everything else is as it was.
    assert!(ok(&s, "get", json!({"id": npc(1)}))["record"].is_object());
    drop(s);
    let _ = graphs;

    // A memory that grafted while the base agreed, reopened over a base that no longer does
    // (Place has become a class the ontology lacks): the graft is replayed, checked as it was
    // when made, its values are read, and nothing NEW is grafted.
    let drifted = classed_graphs("basecheck-drifted", &|id, g| {
        if id != G_NPC {
            g["root"]["ontologyclass"] = json!(["urn:o/Nowhere"]);
            g["nodes"][0]["ontologyclass"] = json!(["urn:o/Nowhere"]);
        }
    });
    let mut s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![drifted],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    })
    .expect("replayed");
    assert_eq!(
        ok(&s, "get", json!({"id": npc(1)}))["record"]["sign"]["sign_meaning"],
        "a horse's head"
    );
    // What overview lists as no longer fitting is marked as possibly the ontology's doing.
    let drift = ok(&s, "overview", json!({}))["source"]["schema_drift"].clone();
    eprintln!("DRIFT|base disagrees|{drift}");
    assert!(
        drift["fields"].as_array().is_some_and(|f| !f.is_empty()),
        "{drift}"
    );
    assert!(
        drift["ontology_in_doubt"]
            .as_str()
            .is_some_and(|d| d.starts_with(
                "the base's own models disagree with the ontology this server was given in "
            ) && d.ends_with("not of a change to the models")),
        "{drift}"
    );
    assert!(!s.grafting_offered());
    let e = refused(
        &mut s,
        &mem,
        json!({"branch": "Sign", "into": "place", "property": HAS_OMEN}),
    );
    assert!(
        e.contains("NOT OFFERED") && e.contains("in 1 places (1 kinds)"),
        "{e}"
    );
}

/// A branch whose link points at a withheld model that is not of the link's class: refused
/// under the tier without the model's id, name or class.
#[test]
fn a_graft_refused_over_a_withheld_model_names_nothing_of_it() {
    use scene_world::{full, player, G_INFORMANT, G_PLACE};
    let crm = |l: &str| format!("{}{l}", fixture::CRM);
    // `seen_at` is a place; Informant (withheld under the player's tier) is a person.
    let sighting = create(vec![
        json!({"CreateGraph": {"name": "Sighting", "is_resource": false, "root_alias": "sighting", "root_ontology_class": crm("E13_Attribute_Assignment")}}),
        add(
            None,
            "seen_at",
            "resource-instance",
            "1",
            Some(&crm("E53_Place")),
            &crm("P7_took_place_at"),
            json!({"graphs": [{"graphid": G_PLACE}, {"graphid": G_INFORMANT}]}),
        ),
    ]);
    let with_p7 = CRM_ONT.replace(
        "</rdf:RDF>",
        r#"  <rdf:Property rdf:about="P7_took_place_at">
    <rdfs:domain rdf:resource="E13_Attribute_Assignment"/><rdfs:range rdf:resource="E53_Place"/>
  </rdf:Property>
</rdf:RDF>"#,
    );
    let (lib, ont) = library("tier-misfit", &with_p7, &[("sighting.json", sighting)]);
    let by = crm("P140i_was_attributed_by");
    let (full_head, graphs) = full().clone();
    let (tier, _) = player().clone();
    let mem = fixture::scratch("graft-mem-tier-misfit");
    let mut s = open(&Setup {
        layers: vec![full_head, tier],
        graphs: vec![graphs],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    })
    .unwrap();
    assert_eq!(
        s.branches.as_ref().unwrap().branches.len(),
        1,
        "{:?}",
        s.branches
            .as_ref()
            .unwrap()
            .rejected
            .iter()
            .map(|r| &r.why)
            .collect::<Vec<_>>()
    );
    let e = call_mut(
        &mut s,
        "graft",
        json!({"branch": "Sighting", "into": "person", "property": by}),
    )
    .unwrap_err();
    eprintln!("TIER MISFIT|{e}");
    assert!(
        !e.contains(G_INFORMANT) && !e.to_lowercase().contains("informant") && !e.contains("E21"),
        "{e}"
    );
    assert_eq!(e, "denied: branch Sighting has a link to a model that is out of scope for this tier, and cannot be grafted under it. Nothing was written");
    assert_eq!(journal(&mem).len(), 0);
}

/// The scene world's graphs, each published as `{graph id}-v1`, then edited.
fn published_scene_graphs(tag: &str, edit: &dyn Fn(&str, &mut Value)) -> PathBuf {
    let dir = fixture::scratch(&format!("graft-drift-graphs-{tag}"));
    for (id, mut doc) in scene_world::graphs() {
        let g = &mut doc["graph"][0];
        g["publication"] = json!({"publicationid": format!("{id}-v1")});
        edit(id, g);
        std::fs::write(dir.join(format!("{id}.json")), doc.to_string()).unwrap();
    }
    dir
}

/// A grafted branch whose link points at a model that has changed since: `overview` says so,
/// naming the branch. Under a tier, a withheld model is neither kept in the line nor named.
#[test]
fn overview_says_where_a_grafted_branch_no_longer_fits_models_that_changed() {
    use scene_world::{full, informant, person, player, G_INFORMANT, G_PERSON};
    let crm = |l: &str| format!("{}{l}", fixture::CRM);
    let rumour = create(vec![
        json!({"CreateGraph": {"name": "Rumour", "is_resource": false, "root_alias": "rumour", "root_ontology_class": crm("E13_Attribute_Assignment")}}),
        add(
            None,
            "rumour_text",
            "string",
            "1",
            Some(&crm("E62_String")),
            &crm("P3_has_note"),
            json!(null),
        ),
        add(
            None,
            "rumour_from",
            "resource-instance",
            "1",
            Some(&crm("E21_Person")),
            &crm("P14_carried_out_by"),
            json!({"graphs": [{"graphid": G_PERSON}, {"graphid": G_INFORMANT}]}),
        ),
    ]);
    let (lib, ont) = library("drift", CRM_ONT, &[("rumour.json", rumour)]);
    let by = crm("P140i_was_attributed_by");
    let informant_changed = |reclassed: bool| {
        move |id: &str, g: &mut Value| {
            if id == G_INFORMANT {
                g["publication"]["publicationid"] = json!(format!("{id}-v2"));
                if reclassed {
                    g["root"]["ontologyclass"] = json!([format!("{}E53_Place", fixture::CRM)]);
                    g["nodes"][0]["ontologyclass"] = json!([format!("{}E53_Place", fixture::CRM)]);
                }
            }
        }
    };
    let drift_of = |s: &Session| ok(s, "overview", json!({}))["source"]["schema_drift"].clone();

    // The full head: the line keeps the host's publication id and both targets'.
    let mem = fixture::scratch("graft-mem-drift-full");
    let over = |graphs: PathBuf| Setup {
        layers: vec![full().0.clone()],
        graphs: vec![graphs],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    };
    let mut s = open(&over(published_scene_graphs("made", &|_, _| {}))).unwrap();
    write(
        &mut s,
        "graft",
        json!({"branch": "Rumour", "into": "person", "property": by}),
    );
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": person(2), "set": {"rumour_text": "trades with the reeve", "rumour_from": informant(1)}}]}),
    );
    let line = journal(&mem)
        .into_iter()
        .find(|l| l["op"] == "graft")
        .unwrap();
    assert_eq!(
        line["models_as_made"],
        json!({G_PERSON: format!("{G_PERSON}-v1"), G_INFORMANT: format!("{G_INFORMANT}-v1")})
    );
    assert!(drift_of(&s).is_null());
    drop(s);
    // Informant published again, a person still: nothing to say.
    let s = open(&over(published_scene_graphs(
        "same-class",
        &informant_changed(false),
    )))
    .unwrap();
    assert!(drift_of(&s).is_null());
    drop(s);
    // Informant published again as a place: the memory attaches, the value is read, and it is said.
    let s = open(&over(published_scene_graphs(
        "reclassed",
        &informant_changed(true),
    )))
    .expect("attached");
    assert!(ok(&s, "get", json!({"id": person(2)}))["record"]
        .to_string()
        .contains("trades with the reeve"));
    let drift = drift_of(&s);
    eprintln!("DRIFT|graft|{drift}");
    assert_eq!(
        drift["fields"],
        json!([{
            "branch": "Rumour", "into": "Person", "layers": ["memory"], "models_changed": ["Informant"],
            "no_longer_fits": ["link 'rumour_from' is classed E21 Person, so the records it points at must be of that class or one beneath it. Not so: Informant (E53 Place). Models it could point at: Person"],
        }])
    );
    drop(s);

    // Under the player's tier: Informant is withheld, so its publication id is not kept...
    let (tier, _) = player().clone();
    let mem = fixture::scratch("graft-mem-drift-tier");
    let over = |graphs: PathBuf| Setup {
        layers: vec![full().0.clone(), tier.clone()],
        graphs: vec![graphs],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    };
    let mut s = open(&over(published_scene_graphs("tier-made", &|_, _| {}))).unwrap();
    write(
        &mut s,
        "graft",
        json!({"branch": "Rumour", "into": "person", "property": by}),
    );
    let line = journal(&mem)
        .into_iter()
        .find(|l| l["op"] == "graft")
        .unwrap();
    assert_eq!(
        line["models_as_made"],
        json!({G_PERSON: format!("{G_PERSON}-v1")})
    );
    assert!(!line.to_string().contains(G_INFORMANT), "{line}");
    drop(s);
    // ... and when it changes, nothing in overview speaks of it.
    let s = open(&over(published_scene_graphs(
        "tier-reclassed",
        &informant_changed(true),
    )))
    .expect("attached");
    let overview = ok(&s, "overview", json!({}));
    assert!(
        overview["source"].get("schema_drift").is_none(),
        "{overview}"
    );
    // (`source.excluded_models` has the withheld model's graph id, as it always did: not its name.)
    assert!(
        !overview.to_string().to_lowercase().contains("informant"),
        "{overview}"
    );
    // The full line read under the tier (the memory made on the full head, opened by a player) names no withheld model either.
    let mem_full = fixture::scratch("graft-mem-drift-full");
    let s = open(&Setup {
        layers: vec![full().0.clone(), tier.clone()],
        graphs: vec![published_scene_graphs(
            "tier-full-line",
            &informant_changed(true),
        )],
        library: Some((&lib, &ont)),
        memory: Some(&mem_full),
    });
    let s = s.expect("attached");
    let overview = ok(&s, "overview", json!({}));
    eprintln!(
        "DRIFT|full line under the tier|{}",
        overview["source"]["schema_drift"]
    );
    assert!(
        overview["source"].get("schema_drift").is_none(),
        "{overview}"
    );
    assert!(
        !overview.to_string().to_lowercase().contains("informant"),
        "{overview}"
    );
}

#[test]
fn the_base_check_names_nothing_a_tier_withholds() {
    use scene_world::{full, player, WITHHELD};
    // The scene world (CRM classes) against the toy ontology: every class disagrees.
    let (lib, ont) = library("basecheck-tier", ONT, &[("sign.json", sign_branch())]);
    let (full_head, graphs) = full().clone();
    let (tier, _) = player().clone();
    let mem = fixture::scratch("graft-mem-basecheck-tier");
    let s = open(&Setup {
        layers: vec![full_head, tier],
        graphs: vec![graphs],
        library: Some((&lib, &ont)),
        memory: Some(&mem),
    })
    .unwrap();
    let base = &s.branches.as_ref().unwrap().base;
    assert!(!base.agrees());
    // The operator's report names everything, the withheld model included.
    assert!(
        base.disagreements
            .iter()
            .any(|d| d.first.starts_with("Informant:") || d.shown < d.count),
        "{base:?}"
    );
    let branches = ok(&s, "overview", json!({}))["memory"]["branches"].clone();
    eprintln!("BASE|tier|overview|{branches}");
    let text = branches.to_string().to_lowercase();
    for word in WITHHELD
        .iter()
        .copied()
        .chain(["informant", "secret_notes"])
    {
        assert!(
            !text.contains(word),
            "'{word}' through a player's tier: {branches}"
        );
    }
    let shown = branches["base_ontology"]["disagree"].as_u64().unwrap() as usize;
    assert!(shown < base.failing(), "{branches}");
    assert_eq!(
        branches["base_ontology"]["withheld"],
        format!(
            "{} more are in models or field groups this tier does not show",
            base.failing() - shown
        )
    );
}

// ---------------------------------------------------------------------------
// 9. The real Cairn models and the real CIDOC CRM (read only; not in the repo).
// ---------------------------------------------------------------------------

/// cairn-world declares the terms it adds to CRM in a CSV
/// (`worlds/cairn/ontology/extensions.csv`: term, kind, label, parent, domain,
/// range, comment), not in RDFS. The ontology its models were built against
/// is the CRM RDFS AND those terms, so this writes them as the RDFS/XML a
/// server is given as a second `--ontology` file.
fn cairn_extensions_as_rdfs(csv: &str) -> String {
    let uri = |t: &str| match t.trim() {
        t if t.starts_with("http") => t.to_string(),
        t if t.starts_with("cairn:") => format!("http://cairn-world.example/ns/{}", &t[6..]),
        t => format!("{}{t}", fixture::CRM),
    };
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:rdfs=\"http://www.w3.org/2000/01/rdf-schema#\">\n");
    for line in csv.lines().skip(1).filter(|l| !l.trim().is_empty()) {
        let c: Vec<&str> = line.splitn(7, ',').collect();
        let parents = c[3].split('|').filter(|p| !p.trim().is_empty());
        if c[1] == "class" {
            out.push_str(&format!("  <rdfs:Class rdf:about=\"{}\">", uri(c[0])));
            parents.for_each(|p| {
                out.push_str(&format!("<rdfs:subClassOf rdf:resource=\"{}\"/>", uri(p)))
            });
            out.push_str("</rdfs:Class>\n");
        } else {
            out.push_str(&format!("  <rdf:Property rdf:about=\"{}\"><rdfs:domain rdf:resource=\"{}\"/><rdfs:range rdf:resource=\"{}\"/>", uri(c[0]), uri(c[4]), uri(c[5])));
            parents.for_each(|p| {
                out.push_str(&format!(
                    "<rdfs:subPropertyOf rdf:resource=\"{}\"/>",
                    uri(p)
                ))
            });
            out.push_str("</rdf:Property>\n");
        }
    }
    out + "</rdf:RDF>\n"
}

/// Grafts against cairn-world's own models, validated with the CIDOC CRM
/// 7.1.3 RDFS cairn-world ships and the terms its world adds, and the
/// start-up check of ALL its models against them. Nothing of cairn-world is
/// copied into the repo or written to: the test reads
/// `$RM_CAIRN_WORLD/packages/engine/ontology/cidoc_crm_v7.1.3.rdfs`,
/// `$RM_CAIRN_WORLD/worlds/cairn/ontology/extensions.csv` and
/// `$RM_CAIRN_HEAD/{head,input/graphs}` (a head emitted from cairn-world, as
/// `bench/mcp-scene/results/blind.md` describes), and writes its library and
/// memory under `$RM_BENCH_DATA/ontology-primitives/` (or the temp directory).
///
/// `RM_CAIRN_WORLD=…/cairn-world RM_CAIRN_HEAD=…/rm-bench-data/blind-rerun/cairn RM_BENCH_DATA=…/rm-bench-data \
///  cargo test -j2 --release -p ros-madair-mcp --test it graft:: -- --ignored --nocapture`
#[test]
#[ignore = "needs RM_CAIRN_WORLD and RM_CAIRN_HEAD (read only)"]
fn a_graft_into_the_real_cairn_models() {
    let cairn = PathBuf::from(std::env::var("RM_CAIRN_WORLD").expect("RM_CAIRN_WORLD"));
    let built = PathBuf::from(std::env::var("RM_CAIRN_HEAD").expect("RM_CAIRN_HEAD"));
    let rdfs = cairn.join("packages/engine/ontology/cidoc_crm_v7.1.3.rdfs");
    let out = match std::env::var("RM_BENCH_DATA") {
        Ok(d) => {
            let dir = PathBuf::from(d)
                .join("ontology-primitives")
                .join(format!("cairn-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }
        Err(_) => fixture::scratch("graft-cairn"),
    };
    let crm = |l: &str| format!("http://www.cidoc-crm.org/cidoc-crm/{l}");
    // A sign as an information object a person carries: what it means (a
    // linguistic object that refers to it) and where it was seen.
    let place_graph = "1878a189-d21a-5c1a-8eb1-e609b97abe70";
    let sign = create(vec![
        json!({"CreateGraph": {"name": "Sign", "is_resource": false, "root_alias": "sign", "root_ontology_class": crm("E73_Information_Object")}}),
        add(
            None,
            "sign_meaning",
            "string",
            "1",
            Some(&crm("E33_Linguistic_Object")),
            &crm("P67i_is_referred_to_by"),
            json!(null),
        ),
        add(
            None,
            "sign_seen_at",
            "resource-instance",
            "1",
            Some(&crm("E53_Place")),
            &crm("P129_is_about"),
            json!({"graphs": [{"graphid": place_graph}]}),
        ),
    ]);
    // As cairn-world's own models type a text field: E62_String by P3_has_note.
    let as_cairn_types_text = create(vec![
        json!({"CreateGraph": {"name": "Omen", "is_resource": false, "root_alias": "omen", "root_ontology_class": crm("E73_Information_Object")}}),
        add(
            None,
            "omen_text",
            "string",
            "1",
            Some(&crm("E62_String")),
            &crm("P3_has_note"),
            json!(null),
        ),
    ]);
    // And what CRM does not allow: an entity where a literal goes, a literal where an entity goes.
    let entity_as_note = create(vec![
        json!({"CreateGraph": {"name": "Whose", "is_resource": false, "root_alias": "whose", "root_ontology_class": crm("E73_Information_Object")}}),
        add(
            None,
            "whose_who",
            "string",
            "1",
            Some(&crm("E21_Person")),
            &crm("P3_has_note"),
            json!(null),
        ),
    ]);
    let string_as_type = create(vec![
        json!({"CreateGraph": {"name": "Typed", "is_resource": false, "root_alias": "typed", "root_ontology_class": crm("E73_Information_Object")}}),
        add(
            None,
            "typed_as",
            "string",
            "1",
            Some(&crm("E62_String")),
            &crm("P2_has_type"),
            json!(null),
        ),
    ]);
    let lib = out.join("branches");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(lib.join("sign.json"), sign.to_string()).unwrap();
    std::fs::write(lib.join("omen.json"), as_cairn_types_text.to_string()).unwrap();
    std::fs::write(lib.join("whose.json"), entity_as_note.to_string()).unwrap();
    std::fs::write(lib.join("typed.json"), string_as_type.to_string()).unwrap();
    let mem = out.join("memory");
    let setup = Setup {
        layers: vec![built.join("head")],
        graphs: vec![built.join("input/graphs")],
        library: Some((&lib, &rdfs)),
        memory: Some(&mem),
    };
    // The world's own terms, as RDFS (written beside the library, outside both repos).
    let extensions = out.join("cairn-extensions.rdfs");
    std::fs::write(
        &extensions,
        cairn_extensions_as_rdfs(
            &std::fs::read_to_string(cairn.join("worlds/cairn/ontology/extensions.csv")).unwrap(),
        ),
    )
    .unwrap();
    let open_all = |setup: &Setup| -> Result<Session, String> {
        let mut s = Session::open(&Config {
            layers: setup.layers.clone(),
            graphs: setup.graphs.clone(),
            policy: TrustPolicy::permissive(),
            languages: vec![],
            expansion: Default::default(),
        })?;
        s.attach_branches(&lib, &[rdfs.clone(), extensions.clone()])?;
        if let Some(dir) = setup.memory {
            s.attach_memory_named(dir, None, Some("cairn"))?;
        }
        Ok(s)
    };

    // FINDING: the CRM RDFS alone is not the ontology the Cairn models were built against.
    // They use properties of the world's own (extensions.csv), which the RDFS does not have.
    let s = open(&Setup {
        memory: None,
        ..setup.clone()
    })
    .expect("the Cairn head opens");
    for line in s.branches.as_ref().unwrap().base.report() {
        eprintln!("CAIRN|CRM RDFS alone|base|{line}");
    }
    assert!(!s.grafting_offered());
    assert!(s
        .branches
        .as_ref()
        .unwrap()
        .base
        .disagreements
        .iter()
        .all(|d| d
            .why
            .starts_with("the ontology has no property 'http://cairn-world.example/ns/")));
    drop(s);

    let mut s = open_all(&setup).expect("the Cairn head opens");
    let library = s.branches.as_ref().unwrap();
    eprintln!(
        "CAIRN|ontology|{} classes, {} properties, {}",
        library.ontology.classes(),
        library.ontology.property_count(),
        library.ontology.literal_said()
    );
    // The start-up check of every Cairn model against the RDFS, and its time.
    for line in library.base.report() {
        eprintln!("CAIRN|base|{line}");
    }
    eprintln!("CAIRN|base|check ms|{:.2}|models|{}|nodes|{}|edges|{}|disagreements|{}|without class|{}|without property|{}",
        library.base.ms, library.base.models, library.base.nodes, library.base.edges, library.base.failing(), library.base.without_class, library.base.without_property);
    assert_eq!(library.base.models, 21);
    assert!(
        library.base.agrees(),
        "the Cairn models disagree with the CRM RDFS: {:?}",
        library.base.disagreements
    );
    // The branch typed as the Cairn models type a text field is offered; the two CRM refuses are not.
    assert_eq!(
        library
            .branches
            .iter()
            .map(|b| b.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Omen", "Sign"],
        "{:?}",
        library.rejected
    );
    for file in ["whose.json", "typed.json"] {
        eprintln!("CAIRN|not offered|{file}|{}", not_offered(&s, file));
    }
    assert!(not_offered(&s, "whose.json").contains("P3_has_note takes a literal (E59_Primitive_Value, E60_Number, E61_Time_Primitive, E62_String, E94_Space_Primitive, E95_Spacetime_Primitive, Literal), not E21_Person"), "{}", not_offered(&s, "whose.json"));
    assert!(not_offered(&s, "typed.json").contains("E62_String is a literal class (a value), and P2_has_type does not take a literal (declared range: E55_Type)"), "{}", not_offered(&s, "typed.json"));
    let before = ok(&s, "overview", json!({}));
    let size = |v: &Value| serde_json::to_string(v).unwrap().len();
    eprintln!(
        "CAIRN|overview bytes|{}|of which branches|{}|base_ontology|{}",
        size(&before),
        size(&before["memory"]["branches"]),
        before["memory"]["branches"]["base_ontology"]
    );

    // A Place is no physical thing: P128_carries is refused, with the valid choices.
    let e = call_mut(
        &mut s,
        "graft",
        json!({"branch": "Sign", "into": "Place", "property": crm("P128_carries")}),
    )
    .unwrap_err();
    eprintln!("CAIRN|refused|{e}");
    assert!(e.contains("Property 'P128_carries' is not valid for domain class 'E53_Place' (declared domain: E18_Physical_Thing)"), "{e}");
    assert!(
        e.contains("'P128_carries' is declared from E18_Physical_Thing to E90_Symbolic_Object")
            && e.contains("Valid from E53_Place to E73_Information_Object:")
            && e.contains("P67i_is_referred_to_by"),
        "{e}"
    );
    // A Person is one.
    let done = write(
        &mut s,
        "graft",
        json!({"branch": "Sign", "into": "NPC", "property": crm("P128_carries"), "because": "a man with a horse's head is a sign"}),
    );
    eprintln!("CAIRN|grafted|{}", done["grafted"]);
    let npcs = ok(&s, "query", json!({"model": "npc", "limit": 1}));
    let places = ok(&s, "query", json!({"model": "place", "limit": 1}));
    let (who, where_) = (
        npcs["results"][0]["id"]
            .as_str()
            .expect("an NPC")
            .to_string(),
        places["results"][0]["id"]
            .as_str()
            .expect("a Place")
            .to_string(),
    );
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": who, "set": {"sign_meaning": "a horse's head", "sign_seen_at": where_}}]}),
    );
    let got = ok(&s, "get", json!({"id": who}));
    eprintln!("CAIRN|get|{}", got["record"]["sign"]);
    assert_eq!(got["record"]["sign"]["sign_meaning"], "a horse's head");
    assert!(got["record"]["sign"]["sign_seen_at"]
        .to_string()
        .contains(&where_));
    assert_eq!(
        count(&ok(&s, "query", has_value("npc", "sign_meaning"))),
        Some(1)
    );
    let browse = ok(&s, "browse", json!({"model": "npc"}));
    let field = browse["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "sign_meaning")
        .expect("listed");
    assert_eq!(
        (field["class"].as_str(), field["property"].as_str()),
        (
            Some(crm("E33_Linguistic_Object").as_str()),
            Some(crm("P67i_is_referred_to_by").as_str())
        )
    );
    // The branch typed with a primitive grafts too, and its text is written and read.
    let done = write(
        &mut s,
        "graft",
        json!({"branch": "Omen", "into": "NPC", "property": crm("P129i_is_subject_of"), "because": "an omen told of someone fits no field"}),
    );
    eprintln!("CAIRN|grafted|{}", done["grafted"]);
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": who, "set": {"omen_text": "three crows at dawn"}}]}),
    );
    assert_eq!(
        ok(&s, "get", json!({"id": who}))["record"]["omen"]["omen_text"],
        "three crows at dawn"
    );
    let browse = ok(&s, "browse", json!({"model": "npc"}));
    let field = browse["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "omen_text")
        .expect("listed");
    assert_eq!(
        (field["class"].as_str(), field["property"].as_str()),
        (
            Some(crm("E62_String").as_str()),
            Some(crm("P3_has_note").as_str())
        )
    );
    // Reopened: both replayed.
    drop(s);
    let s = open_all(&setup).expect("reopens");
    assert_eq!(
        ok(&s, "get", json!({"id": who}))["record"]["sign"]["sign_meaning"],
        "a horse's head"
    );
    assert_eq!(
        ok(&s, "get", json!({"id": who}))["record"]["omen"]["omen_text"],
        "three crows at dawn"
    );
}
