// SPDX-License-Identifier: AGPL-3.0-or-later
//! `extend`: a memory layer adds ONE node to a model, and the `map` of
//! `overview` (`docs/design/extend-node.md`).
//!
//! What is asserted: a field added to a person-class model, written with
//! `remember` and read back, before and after the journal is replayed, with
//! the same ids; that it needs the ontology and no branch library; where a
//! field goes when `"at"` is left out (one valid node, several); every
//! refusal, and that a refusal names the nodes the edge would be valid
//! under; a field group and a value under it; a field that joins an existing
//! group; extensions and grafts interleaved, and replayed; a lower layer's
//! extension of the same alias; the tier; the `map`.
//!
//! Run: `cargo test -j2 --release -p ros-madair-mcp --test it extend:: -- --nocapture`

use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use alizarin_core::graph_mutator::apply_mutations_create_from_json;
use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::protocol::handle_line_mut;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut, instructions_for, tool_list_for};
use serde_json::{json, Value};

use crate::fixture;
use crate::scene_world;
use crate::structured_world as world;
use world::*;

// ---------------------------------------------------------------------------
// The ontology and the models with classes.
// ---------------------------------------------------------------------------

fn crm(local: &str) -> String {
    format!("{}{local}", fixture::CRM)
}

/// CIDOC CRM in miniature. `P1` runs from any entity to an appellation, `P87`
/// from a place only; `P74` from a person to a place. Because the CRM
/// namespace is defined, the primitive value classes (`E62_String`) are
/// literal classes, and `P3_has_note` takes one.
const ONT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
         xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#" xml:base="http://www.cidoc-crm.org/cidoc-crm/">
  <rdfs:Class rdf:about="E1_CRM_Entity"/>
  <rdfs:Class rdf:about="E21_Person"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E53_Place"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E41_Appellation"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E13_Attribute_Assignment"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E55_Type"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E5_Event"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E29_Design_or_Procedure"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E52_Time-Span"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdfs:Class rdf:about="E74_Group"><rdfs:subClassOf rdf:resource="E1_CRM_Entity"/></rdfs:Class>
  <rdf:Property rdf:about="P1_is_identified_by">
    <rdfs:domain rdf:resource="E1_CRM_Entity"/><rdfs:range rdf:resource="E41_Appellation"/>
  </rdf:Property>
  <rdf:Property rdf:about="P87_is_identified_by">
    <rdfs:domain rdf:resource="E53_Place"/><rdfs:range rdf:resource="E41_Appellation"/>
  </rdf:Property>
  <rdf:Property rdf:about="P74_has_current_or_former_residence">
    <rdfs:domain rdf:resource="E21_Person"/><rdfs:range rdf:resource="E53_Place"/>
  </rdf:Property>
  <rdf:Property rdf:about="P3_has_note">
    <rdfs:domain rdf:resource="E1_CRM_Entity"/><rdfs:range rdf:resource="http://www.w3.org/2000/01/rdf-schema#Literal"/>
  </rdf:Property>
  <rdf:Property rdf:about="P140i_was_attributed_by">
    <rdfs:domain rdf:resource="E1_CRM_Entity"/><rdfs:range rdf:resource="E13_Attribute_Assignment"/>
  </rdf:Property>
  <rdf:Property rdf:about="P14_carried_out_by">
    <rdfs:domain rdf:resource="E13_Attribute_Assignment"/><rdfs:range rdf:resource="E21_Person"/>
  </rdf:Property>
  <rdf:Property rdf:about="P2_has_type">
    <rdfs:domain rdf:resource="E1_CRM_Entity"/><rdfs:range rdf:resource="E55_Type"/>
  </rdf:Property>
</rdf:RDF>"#;

fn ontology_file(tag: &str, text: &str) -> PathBuf {
    let ont = fixture::scratch(&format!("extend-ont-{tag}")).join("ontology.rdfs");
    std::fs::write(&ont, text).unwrap();
    ont
}

/// The structured world's model graphs with CRM classes: NPC is an
/// `E21_Person`, its `home_group` an `E53_Place` (reached by `P74`), its
/// `ties` an `E13_Attribute_Assignment`; Place is an `E53_Place`.
fn classed_graphs(tag: &str) -> PathBuf {
    let dir = fixture::scratch(&format!("extend-graphs-{tag}"));
    for (id, mut doc) in world::graphs() {
        {
            let g = &mut doc["graph"][0];
            let class = json!([crm(if id == G_NPC {
                "E21_Person"
            } else {
                "E53_Place"
            })]);
            g["root"]["ontologyclass"] = class.clone();
            g["nodes"][0]["ontologyclass"] = class;
            let mut home = None;
            for n in g["nodes"].as_array_mut().unwrap() {
                if n["alias"] == "home_group" {
                    n["ontologyclass"] = json!([crm("E53_Place")]);
                    home = n["nodeid"].as_str().map(String::from);
                }
                if n["alias"] == "ties" {
                    n["ontologyclass"] = json!([crm("E13_Attribute_Assignment")]);
                }
            }
            for e in g["edges"].as_array_mut().unwrap() {
                if home.is_some() && e["rangenode_id"].as_str() == home.as_deref() {
                    e["ontologyproperty"] = json!(crm("P74_has_current_or_former_residence"));
                }
            }
        }
        std::fs::write(dir.join(format!("{id}.json")), doc.to_string()).unwrap();
    }
    dir
}

#[derive(Clone)]
struct Setup<'a> {
    layers: Vec<PathBuf>,
    graphs: Vec<PathBuf>,
    ontology: Option<&'a Path>,
    library: Option<&'a Path>,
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
    if let Some(ont) = setup.ontology {
        s.attach_ontology_files(&[ont.to_path_buf()])?;
    }
    if let Some(lib) = setup.library {
        s.attach_branches(lib, &[])?;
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

/// The base head, the classed graphs, the ontology and NO branch library, and
/// a fresh memory directory named `who`. `(session, memory dir, setup parts)`.
fn server(tag: &str, who: &str) -> (Session, PathBuf, PathBuf, PathBuf) {
    let ont = ontology_file(tag, ONT);
    let graphs = classed_graphs(tag);
    let mem = fixture::scratch(&format!("extend-mem-{who}-{tag}"));
    let s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        ontology: Some(&ont),
        library: None,
        memory: Some(&mem),
    })
    .expect("open");
    (s, mem, graphs, ont)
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
fn field_ids(browse: &Value) -> Vec<&str> {
    browse["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["id"].as_str())
        .collect()
}
/// A refused extension: its message, having checked that nothing was
/// journalled and the model is as it was.
fn refused(s: &mut Session, dir: &Path, args: Value) -> String {
    let before = (
        journal(dir).len(),
        ok(s, "browse", json!({"model": "npc"})),
        ok(s, "browse", json!({"model": "place"})),
    );
    let e = match call_mut(s, "extend", args.clone()) {
        Err(e) => e,
        Ok(v) => panic!("extend {args}: answered {v}"),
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
    assert!(e.ends_with("Nothing was written"), "{e}");
    e
}
fn nickname(at: Option<&str>) -> Value {
    let mut v = json!({"into": "NPC", "name": "Nickname", "class": "E41 Appellation", "property": "P1", "type": "text", "because": "what the ferrymen call him is not his name"});
    if let Some(at) = at {
        v["at"] = json!(at);
    }
    v
}
fn npc_graph(s: &Session) -> Value {
    serde_json::to_value(&s.models[s.model_index(G_NPC).unwrap()].graph).unwrap()
}
fn node<'a>(graph: &'a Value, alias: &str) -> &'a Value {
    graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["alias"] == alias)
        .unwrap_or_else(|| panic!("no node {alias}"))
}

// ---------------------------------------------------------------------------
// 0a. A duration and a relative-time: alizarin's datetime types.
// ---------------------------------------------------------------------------

#[test]
fn a_duration_and_a_relative_time_are_added_written_ranged_and_replayed() {
    let (mut s, mem, graphs, ont) = server("time", "warden");
    let length = json!({"into": "npc", "at": "npc", "name": "Watch length", "class": "E60", "property": "P3", "type": "duration", "unit": "hour"});
    let arrives = json!({"into": "npc", "at": "npc", "name": "Arrives", "class": "E60", "property": "P3", "type": "relative-time", "unit": "day", "epoch": "setting-out"});

    // What is refused: no unit, a unit the handler does not have, a
    // relative-time with no epoch, an epoch on a duration, a unit on a number.
    let mut no_unit = length.clone();
    no_unit.as_object_mut().unwrap().remove("unit");
    assert!(refused(&mut s, &mem, no_unit).contains("needs \"unit\""));
    let mut week = length.clone();
    week["unit"] = json!("week");
    let e = refused(&mut s, &mem, week);
    assert!(e.contains("refused"), "{e}");
    let mut no_epoch = arrives.clone();
    no_epoch.as_object_mut().unwrap().remove("epoch");
    assert!(refused(&mut s, &mem, no_epoch).contains("needs \"epoch\""));
    let mut epoch_on_length = length.clone();
    epoch_on_length["epoch"] = json!("setting-out");
    assert!(refused(&mut s, &mem, epoch_on_length).contains("a duration has none"));
    let mut unit_on_number = length.clone();
    unit_on_number["type"] = json!("number");
    assert!(refused(&mut s, &mem, unit_on_number).contains("belong to a duration"));

    let made = write(&mut s, "extend", length.clone());
    eprintln!("TIME|extend|{made}");
    assert_eq!(
        (&made["extended"]["type"], &made["extended"]["unit"]),
        (&json!("duration"), &json!("hour"))
    );
    let made = write(&mut s, "extend", arrives.clone());
    assert_eq!(
        (&made["extended"]["unit"], &made["extended"]["epoch"]),
        (&json!("day"), &json!("setting-out"))
    );
    let graph = npc_graph(&s);
    assert_eq!(node(&graph, "watch_length")["datatype"], "duration");
    assert_eq!(node(&graph, "watch_length")["config"]["unit"], "hour");
    assert_eq!(
        node(&graph, "arrives")["config"]["epochDefault"],
        "setting-out"
    );
    let lines = journal(&mem);
    assert_eq!(lines[0]["config"], json!({"unit": "hour"}));
    assert_eq!(
        lines[1]["config"],
        json!({"unit": "day", "epochDefault": "setting-out"})
    );
    let fields = ok(&s, "overview", json!({}))["memory"]["fields"]["models"]["NPC"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        fields.contains("watch_length duration") && fields.contains("arrives relative-time"),
        "{fields}"
    );

    // Values: ISO 8601 durations, kept as whole ticks of the field's unit.
    for bad in [json!("eight hours"), json!(8), json!("PT30M")] {
        let e = call_mut(
            &mut s,
            "remember",
            json!({"facts": [{"about": npc(1), "set": {"watch_length": bad}}]}),
        )
        .expect_err("refused");
        eprintln!("TIME|refused|{e}");
    }
    let kept = write(
        &mut s,
        "remember",
        json!({"facts": [
            {"about": npc(1), "set": {"watch_length": "PT8H", "arrives": "P3D"}},
            {"about": npc(2), "set": {"watch_length": "P1D", "arrives": "P10D"}}]}),
    );
    eprintln!("TIME|remember|{kept}");
    let got = ok(&s, "get", json!({"id": npc(1)}));
    eprintln!("TIME|get|{got}");
    // The record shows each value as its handler displays it; the remembered
    // fact also names the epoch a relative-time is counted from.
    assert_eq!(got["record"]["watch_length"], "PT8H");
    assert_eq!(got["record"]["arrives"], "P3D");
    let text = got["remembered"].to_string();
    assert!(text.contains("P3D from setting-out"), "{text}");

    // A range condition takes the same form, read by the same handler.
    let count = |s: &Session, path: &str, from: Option<&str>, to: Option<&str>| {
        let mut range = json!({"path": path});
        if let Some(f) = from {
            range["from"] = json!(f);
        }
        if let Some(t) = to {
            range["to"] = json!(t);
        }
        ok(
            s,
            "query",
            json!({"model": "npc", "where": {"range": range}}),
        )["count"]
            .clone()
    };
    assert_eq!(count(&s, "watch_length", Some("PT12H"), None), 1);
    assert_eq!(count(&s, "watch_length", None, Some("PT12H")), 1);
    assert_eq!(count(&s, "watch_length", Some("PT8H"), Some("P1D")), 2);
    assert_eq!(count(&s, "arrives", Some("P5D"), None), 1);
    assert_eq!(count(&s, "arrives", None, Some("P3D")), 1);

    // Replayed from the journal: the same nodes, the same answers.
    drop(s);
    let s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs],
        ontology: Some(&ont),
        library: None,
        memory: Some(&mem),
    })
    .expect("reopen");
    assert_eq!(npc_graph(&s), graph);
    assert_eq!(count(&s, "watch_length", Some("PT8H"), Some("P1D")), 2);
    assert_eq!(count(&s, "arrives", Some("P5D"), None), 1);
    let again = ok(&s, "get", json!({"id": npc(1)}));
    assert_eq!(again["record"]["watch_length"], "PT8H");
    assert!(
        again["remembered"]
            .to_string()
            .contains("P3D from setting-out"),
        "{again}"
    );
}

// ---------------------------------------------------------------------------
// 0. A term field: its terms are those of a collection the head has.
// ---------------------------------------------------------------------------

#[test]
fn a_term_field_takes_its_terms_from_a_collection_the_head_has() {
    let (mut s, mem, graphs, ont) = server("term", "wren");
    let haunt = json!({"into": "NPC", "at": "npc", "name": "Haunt", "class": "E55 Type", "property": "P2",
        "type": "term", "collection": "place kinds", "because": "the kind of place he keeps to"});
    let done = write(&mut s, "extend", haunt.clone());
    eprintln!("EXTEND|{done}");
    let x = &done["extended"];
    assert_eq!(
        (x["field"].as_str(), x["type"].as_str(), x["holds"].as_str()),
        (Some("haunt"), Some("term"), Some("one per record"))
    );
    // The collection was found by its label, whatever its case, and is said by id and label.
    assert_eq!(
        (
            x["collection"]["id"].as_str(),
            x["collection"]["label"].as_str()
        ),
        (Some(C_KINDS), Some("Place Kinds"))
    );

    // The journal keeps the collection; the node's config names it.
    let lines = journal(&mem);
    assert_eq!(lines.len(), 1);
    assert_eq!(
        (
            lines[0]["datatype"].as_str(),
            lines[0]["collection"].as_str()
        ),
        (Some("concept"), Some(C_KINDS))
    );
    let graph = npc_graph(&s);
    let made = node(&graph, "haunt").clone();
    assert_eq!(
        (
            made["datatype"].as_str(),
            made["config"]["rdmCollection"].as_str()
        ),
        (Some("concept"), Some(C_KINDS))
    );

    // `browse` lists it as a term field; a term of the collection is written and read.
    let browse = ok(&s, "browse", json!({"model": "npc"}));
    let field = browse["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "haunt")
        .expect("browse lists it")
        .clone();
    eprintln!("BROWSE|{field}");
    let told = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"haunt": "Ford"}}]}),
    );
    eprintln!("REMEMBER|{told}");
    let got = ok(&s, "get", json!({"id": npc(1)}));
    eprintln!("GET|{got}");
    assert!(got["record"]["haunt"].to_string().contains("Ford"), "{got}");

    // A term of another collection is not one of this field's.
    let e = call_mut(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(2), "set": {"haunt": "Ally"}}]}),
    )
    .unwrap_err();
    eprintln!("OUTSIDE|{e}");
    assert!(
        e.contains("is not a term of the vocabulary of 'haunt'"),
        "{e}"
    );

    // The same field again is refused; `terms` is a list of them.
    let e = refused(&mut s, &mem, haunt);
    assert!(e.contains("already has a node 'haunt'"), "{e}");
    let done = write(
        &mut s,
        "extend",
        json!({"into": "NPC", "at": "npc", "name": "Old haunts", "class": "E55", "property": "P2", "type": "terms", "collection": C_KINDS}),
    );
    assert_eq!(done["extended"]["type"], "terms");
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"old_haunts": ["Ford", "Tower"]}}]}),
    );

    // Replayed from the journal: the same node, the same collection, the same value.
    drop(s);
    let s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs],
        ontology: Some(&ont),
        library: None,
        memory: Some(&mem),
    })
    .expect("reopen");
    let graph = npc_graph(&s);
    assert_eq!(node(&graph, "haunt"), &made);
    let got = ok(&s, "get", json!({"id": npc(1)}));
    eprintln!("GET AGAIN|{got}");
    assert!(got["record"]["haunt"].to_string().contains("Ford"), "{got}");
    let both = got["record"]["old_haunts"].to_string();
    assert!(both.contains("Ford") && both.contains("Tower"), "{got}");
    // And the term filter reads it like any term field.
    let found = ok(
        &s,
        "query",
        json!({"model": "npc", "where": {"concept": {"path": "haunt", "op": "is", "value": {"guess": "Ford"}}}}),
    );
    eprintln!("QUERY|{found}");
    assert_eq!(found["count"], 1, "{found}");
}

// ---------------------------------------------------------------------------
// 1. A nickname: added, written, read, replayed with the same ids.
// ---------------------------------------------------------------------------

#[test]
fn a_nickname_is_added_written_read_and_replayed_with_the_same_ids() {
    let (mut s, mem, graphs, ont) = server("nickname", "wren");
    assert!(
        s.branches.is_none(),
        "no branch library: the ontology alone"
    );
    assert!(!field_ids(&ok(&s, "browse", json!({"model": "npc"}))).contains(&"nickname"));

    // A dry run says what would be added and writes nothing.
    let mut dry = nickname(Some("npc"));
    dry["dry_run"] = json!(true);
    let would = write(&mut s, "extend", dry);
    eprintln!("DRY|{would}");
    assert_eq!(would["dry_run"], "nothing was written");
    assert_eq!(
        (
            would["would_extend"]["field"].as_str(),
            would["would_extend"]["type"].as_str()
        ),
        (Some("nickname"), Some("text"))
    );
    assert_eq!(journal(&mem).len(), 0, "nothing journalled");
    assert!(
        !field_ids(&ok(&s, "browse", json!({"model": "npc"}))).contains(&"nickname"),
        "and the model is as it was"
    );

    let done = write(&mut s, "extend", nickname(Some("npc")));
    eprintln!("EXTEND|{done}");
    let x = &done["extended"];
    assert_eq!(
        (
            x["into"].as_str(),
            x["at"].as_str(),
            x["at_class"].as_str(),
            x["field"].as_str(),
            x["name"].as_str(),
            x["type"].as_str(),
            x["holds"].as_str()
        ),
        (
            Some("NPC"),
            Some("npc"),
            Some("E21 Person"),
            Some("nickname"),
            Some("Nickname"),
            Some("text"),
            Some("one per record")
        )
    );
    // The short forms were settled to the ontology's IRIs.
    assert_eq!(
        (x["class"].as_str(), x["property"].as_str()),
        (
            Some(crm("E41_Appellation").as_str()),
            Some(crm("P1_is_identified_by").as_str())
        )
    );
    assert_eq!(x["field_group"], "its own");
    assert!(
        done["note"]
            .as_str()
            .unwrap()
            .contains("a field of this model IN YOUR LAYER only: set it with `remember`"),
        "{done}"
    );
    assert_eq!(done["memory"]["extensions"], 1);

    // The journal line: the values it replays from, and the ids it was given.
    let lines = journal(&mem);
    assert_eq!(lines.len(), 1);
    let line = &lines[0];
    assert_eq!(line["op"], "extend");
    let graph = npc_graph(&s);
    let made = node(&graph, "nickname").clone();
    assert_eq!(
        (
            line["graph_id"].as_str(),
            line["alias"].as_str(),
            line["name"].as_str(),
            line["datatype"].as_str()
        ),
        (
            Some(G_NPC),
            Some("nickname"),
            Some("Nickname"),
            Some("string")
        )
    );
    assert_eq!(
        (line["class"].as_str(), line["property"].as_str()),
        (
            Some(crm("E41_Appellation").as_str()),
            Some(crm("P1_is_identified_by").as_str())
        )
    );
    assert_eq!(
        (&line["node_id"], &line["nodegroup_id"]),
        (&made["nodeid"], &made["nodegroup_id"])
    );
    assert_eq!(
        made["nodeid"], made["nodegroup_id"],
        "under the model itself: a field group of its own"
    );
    assert_eq!(line["at_node"], graph["root"]["nodeid"]);
    assert_eq!(
        line["because"],
        "what the ferrymen call him is not his name"
    );
    // The id is alizarin's function of the graph id and the alias.
    assert_eq!(
        made["nodeid"],
        json!(ros_madair_mcp::extend::node_id_for(G_NPC, "nickname"))
    );
    assert_eq!(
        (
            made["datatype"].as_str(),
            &made["ontologyclass"],
            made["parentproperty"].as_str()
        ),
        (
            Some("string"),
            &json!(crm("E41_Appellation")),
            Some(crm("P1_is_identified_by").as_str())
        )
    );

    // `browse` and `overview` show it; `remember` writes it; `get` reads it.
    let browse = ok(&s, "browse", json!({"model": "npc"}));
    let field = browse["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "nickname")
        .expect("browse lists it")
        .clone();
    eprintln!("BROWSE|{field}");
    assert_eq!(
        (field["class"].as_str(), field["property"].as_str()),
        (
            Some(crm("E41_Appellation").as_str()),
            Some(crm("P1_is_identified_by").as_str())
        )
    );
    let overview = ok(&s, "overview", json!({}));
    assert!(
        overview["memory"]["fields"]["models"]["NPC"]
            .as_str()
            .unwrap()
            .contains("nickname text"),
        "{}",
        overview["memory"]["fields"]["models"]["NPC"]
    );
    assert_eq!(
        (
            overview["memory"]["extended"][0]["field"].as_str(),
            overview["memory"]["extended"][0]["into"].as_str(),
            overview["memory"]["extended"][0]["at"].as_str()
        ),
        (Some("nickname"), Some("NPC"), Some("npc"))
    );
    assert!(
        overview["memory"]["base_ontology"]
            .as_str()
            .unwrap()
            .contains("agree with the ontology"),
        "{}",
        overview["memory"]
    );
    let told = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": "Brother Alder", "set": {"nickname": "Old Alder"}, "note": "the ferrymen"}]}),
    );
    eprintln!("REMEMBER|{told}");
    let got = ok(&s, "get", json!({"id": npc(1)}));
    eprintln!("GET|{got}");
    assert_eq!(got["record"]["nickname"], "Old Alder");
    assert_eq!(
        ok(
            &s,
            "query",
            json!({"model": "npc", "where": {"has_value": {"path": "nickname"}}})
        )["count"],
        1
    );
    // One per record: a second needs "replace".
    let e = call_mut(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"nickname": "Alder the Grey"}}]}),
    )
    .unwrap_err();
    assert!(e.contains("replace"), "{e}");

    let generation = std::fs::read_to_string(mem.join("current")).unwrap();
    drop(s);

    // Reopened on the BASE's graphs with the ontology and no library: the
    // journal's extension is replayed, to the same graph and so the same ids.
    let setup = Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        ontology: Some(&ont),
        library: None,
        memory: Some(&mem),
    };
    let s = open(&setup).expect("reopens");
    assert_eq!(
        npc_graph(&s),
        graph,
        "replay gives the same graph, to the byte"
    );
    assert_eq!(node(&npc_graph(&s), "nickname")["nodeid"], made["nodeid"]);
    assert_eq!(
        std::fs::read_to_string(mem.join("current")).unwrap(),
        generation,
        "nothing was stale: the head was not re-emitted"
    );
    assert_eq!(
        ok(&s, "get", json!({"id": npc(1)}))["record"]["nickname"],
        "Old Alder"
    );
    assert_eq!(s.memory.as_ref().unwrap().extensions().count(), 1);
    drop(s);

    // Without the ontology the memory is attached all the same (a replay consults none), the
    // value is read, and overview says that nothing was checked. No new field can be added.
    let unchecked = open(&Setup {
        ontology: None,
        ..setup.clone()
    })
    .expect("attached");
    assert_eq!(
        ok(&unchecked, "get", json!({"id": npc(1)}))["record"]["nickname"],
        "Old Alder"
    );
    assert_eq!(
        ok(&unchecked, "overview", json!({}))["source"]["schema_drift"],
        json!({"not_checked": "this server was given no ontology (--ontology), so the fields this memory added to the models are read but not checked against the models as they are now"})
    );
    assert!(!unchecked.extending_offered());
    drop(unchecked);
    // An ontology that no longer allows the edge: the memory is attached all the same (a replay
    // is not checked against the ontology), the value is read, and overview says what no longer holds.
    let narrowed = ontology_file("nickname-narrowed", &ONT.replace(r#"<rdfs:domain rdf:resource="E1_CRM_Entity"/><rdfs:range rdf:resource="E41_Appellation"/>"#, r#"<rdfs:domain rdf:resource="E53_Place"/><rdfs:range rdf:resource="E41_Appellation"/>"#));
    let drifted = open(&Setup {
        ontology: Some(&narrowed),
        ..setup.clone()
    })
    .expect("attached");
    assert_eq!(
        ok(&drifted, "get", json!({"id": npc(1)}))["record"]["nickname"],
        "Old Alder"
    );
    let drift = ok(&drifted, "overview", json!({}))["source"]["schema_drift"].clone();
    eprintln!("DRIFT|ontology narrowed|{drift}");
    let fits = drift["fields"][0]["no_longer_fits"][0].as_str().unwrap();
    eprintln!(
        "DRIFT|ontology narrowed|in doubt|{}",
        drift["ontology_in_doubt"]
    );
    assert!(fits.starts_with("'nickname' hangs from 'npc' by P1_is_identified_by, which no longer holds: Property 'P1_is_identified_by' is not valid for domain class 'E21_Person'") && fits.ends_with("What its values mean there is in doubt"), "{drift}");
    drop(drifted);
    // A journal whose ids are not the ones a replay gives.
    let other = fixture::scratch("extend-mem-wren-nickname-tampered");
    let text = std::fs::read_to_string(mem.join("journal.jsonl")).unwrap();
    std::fs::write(
        other.join("journal.jsonl"),
        text.replace(
            made["nodeid"].as_str().unwrap(),
            "00000000-0000-4000-8000-000000000001",
        ),
    )
    .unwrap();
    let e = open(&Setup {
        memory: Some(&other),
        ..setup.clone()
    })
    .err()
    .expect("not attached");
    eprintln!("REPLAY REFUSED|{e}");
    assert!(
        e.contains("and the journal says 00000000-0000-4000-8000-000000000001")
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
    assert!(s.attach_memory(&other, None).is_err());
    assert!(
        s.memory.is_none()
            && !field_ids(&ok(&s, "browse", json!({"model": "npc"}))).contains(&"nickname")
    );
    drop(s);
    // And with everything back as it was, it opens again and writes.
    let mut s = open(&setup).expect("reopens");
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(3), "set": {"nickname": "the Shunned"}}]}),
    );
    assert_eq!(
        ok(
            &s,
            "query",
            json!({"model": "npc", "where": {"has_value": {"path": "nickname"}}})
        )["count"],
        2
    );
}

// ---------------------------------------------------------------------------
// 2. Offered with the ontology alone.
// ---------------------------------------------------------------------------

#[test]
fn extend_is_offered_with_the_ontology_and_no_branch_library() {
    let (mut s, mem, graphs, ont) = server("offered", "wren");
    let names = |s: &Session| -> Vec<String> {
        tool_list_for(s)["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert!(
        names(&s).contains(&"extend".to_string()) && !names(&s).contains(&"graft".to_string()),
        "{:?}",
        names(&s)
    );
    assert!(s.extending_offered() && !s.grafting_offered());
    let tools = tool_list_for(&s);
    let tool = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "extend")
        .unwrap();
    let text = tool["description"].as_str().unwrap();
    assert!(
        text.contains("ORDER OF PREFERENCE")
            && text.contains("a field the model already has")
            && text.contains("`graft`"),
        "{text}"
    );
    assert!(instructions_for(&s).contains(
        "ORDER OF PREFERENCE: (1) a field the model already has; (2) a published branch (`graft`)"
    ));
    // Over the wire.
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "extend", "arguments": nickname(Some("npc"))}}).to_string();
    let answer = handle_line_mut(&mut s, &line).expect("an answer");
    assert_ne!(answer["result"]["isError"], true, "{answer}");
    assert_eq!(journal(&mem).len(), 1);
    // Unknown arguments are refused.
    let e = call_mut(&mut s, "extend", json!({"into": "npc", "name": "X", "class": "E41", "property": "P1", "type": "text", "branch": "y"})).unwrap_err();
    assert!(e.contains("bad arguments for `extend`"), "{e}");
    drop(s);

    // No ontology: no tool. No memory: no tool.
    let none = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        ontology: None,
        library: None,
        memory: Some(&fixture::scratch("extend-mem-none")),
    })
    .unwrap();
    assert!(!names(&none).contains(&"extend".to_string()));
    let mut none = none;
    assert!(call_mut(&mut none, "extend", nickname(None))
        .unwrap_err()
        .contains("unknown tool 'extend'"));
    let read_only = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        ontology: Some(&ont),
        library: None,
        memory: None,
    })
    .unwrap();
    assert!(!names(&read_only).contains(&"extend".to_string()));

    // A base that disagrees with the ontology: not offered, and it says so.
    let other = ontology_file("offered-other", &ONT.replace("E21_Person", "E21_Human"));
    let mem2 = fixture::scratch("extend-mem-disagree");
    let mut s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs],
        ontology: Some(&other),
        library: None,
        memory: Some(&mem2),
    })
    .unwrap();
    assert!(!s.extending_offered() && !names(&s).contains(&"extend".to_string()));
    let e = call_mut(&mut s, "extend", nickname(Some("npc"))).unwrap_err();
    eprintln!("NOT OFFERED|{e}");
    assert!(
        e.contains("extending is NOT OFFERED") && e.contains("Nothing was written"),
        "{e}"
    );
    let overview = ok(&s, "overview", json!({}));
    assert!(
        overview["memory"]["extending"]
            .as_str()
            .unwrap()
            .starts_with("NOT OFFERED"),
        "{}",
        overview["memory"]
    );
    assert!(
        overview["memory"]["base_ontology"]["first"]
            .to_string()
            .contains("E21_Person"),
        "{}",
        overview["memory"]["base_ontology"]
    );
}

// ---------------------------------------------------------------------------
// 3. Where it goes, and what is refused.
// ---------------------------------------------------------------------------

#[test]
fn where_a_field_goes_and_what_is_refused() {
    let (mut s, mem, _graphs, _ont) = server("where", "wren");
    let postcode = |at: Option<&str>| {
        let mut v = json!({"into": "npc", "name": "Postcode", "class": "E41", "property": "P87", "type": "text"});
        if let Some(at) = at {
            v["at"] = json!(at);
        }
        v
    };

    // "at" left out, several valid nodes: refused, listed. The root is not
    // taken by default.
    let e = refused(&mut s, &mem, nickname(None));
    assert!(
        e.contains("P1_is_identified_by to E41_Appellation is valid under 3 nodes of NPC")
            && e.contains("Say which with \"at\""),
        "{e}"
    );
    assert!(
        e.contains("npc (E21 Person), ties (E13 Attribute Assignment), home_group (E53 Place)"),
        "{e}"
    );

    // A wrong property for the node named: the declared domain and range,
    // the properties that would be valid there, and the nodes of THIS model
    // under which this property and class would be valid.
    let e = refused(&mut s, &mem, postcode(Some("npc")));
    assert!(
        e.contains("'P87_is_identified_by' is declared from E53_Place to E41_Appellation"),
        "{e}"
    );
    assert!(e.contains("it would run from 'npc' of NPC (E21_Person) to the new field 'postcode' (E41_Appellation)"), "{e}");
    assert!(
        e.contains(&format!(
            "Valid from E21_Person to E41_Appellation: {}",
            crm("P1_is_identified_by")
        )),
        "{e}"
    );
    assert!(e.contains("In NPC, P87_is_identified_by to E41_Appellation is valid under: home_group (E53 Place)"), "{e}");
    // A property valid nowhere in the model.
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "name": "Carried out by", "class": "E21", "property": "P14", "type": "link", "to": "NPC", "at": "npc"}),
    );
    assert!(e.contains("In NPC, P14_carried_out_by to E21_Person is valid under: ties (E13 Attribute Assignment)"), "{e}");
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "place", "name": "Carried out by", "class": "E21", "property": "P14", "type": "link", "to": "NPC"}),
    );
    assert!(
        e.contains("no node of Place can take a field of class E21_Person by P14_carried_out_by")
            && e.contains(
                "'P14_carried_out_by' is declared from E13_Attribute_Assignment to E21_Person"
            )
            && e.contains("is valid under: no node"),
        "{e}"
    );

    // "at" left out, one valid node: it is used, and the answer says so.
    let done = write(&mut s, "extend", postcode(None));
    eprintln!("CHOSEN|{done}");
    let x = &done["extended"];
    assert_eq!(
        (
            x["at"].as_str(),
            x["at_class"].as_str(),
            x["holds"].as_str()
        ),
        (
            Some("home_group"),
            Some("E53 Place"),
            Some("one per 'home_group' entry")
        )
    );
    assert_eq!(x["chosen"], "\"at\" was left out: 'home_group' is the one node of NPC that P87_is_identified_by to E41_Appellation is valid under");
    // One value under a field group: it JOINS that group.
    let graph = npc_graph(&s);
    assert_eq!(
        node(&graph, "postcode")["nodegroup_id"],
        node(&graph, "home_group")["nodeid"]
    );
    assert!(
        x["field_group"]
            .as_str()
            .unwrap()
            .starts_with("that of 'home_group'"),
        "{x}"
    );

    // A value node cannot be a parent.
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "label", "name": "Under a value", "class": "E41", "property": "P1", "type": "text"}),
    );
    assert!(e.contains("'label' of model NPC holds a value (string); a field is added to the model itself or to a field group"), "{e}");
    // A parent with no class.
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "standing_group", "name": "Under no class", "class": "E41", "property": "P1", "type": "text"}),
    );
    assert!(
        e.contains("'standing_group' of model NPC has no ontology class")
            && e.contains("nothing unchecked is added")
            && e.contains("is valid under: npc (E21 Person)"),
        "{e}"
    );
    // No such node, model, class, property, type.
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "nowhere", "name": "N", "class": "E41", "property": "P1", "type": "text"}),
    );
    assert!(
        e.contains("model NPC has no node 'nowhere'")
            && e.contains("is valid under: npc (E21 Person)"),
        "{e}"
    );
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "nobody", "name": "N", "class": "E41", "property": "P1", "type": "text"}),
    );
    assert!(e.contains("no model 'nobody'. Models: NPC, Place"), "{e}");
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "name": "N", "class": "E99", "property": "P1", "type": "text"}),
    );
    assert!(e.contains("the ontology has no class 'E99'"), "{e}");
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "name": "N", "class": "E41", "property": "is identified by", "type": "text"}),
    );
    assert!(
        e.contains("'is identified by' names 2 different properties of the ontology")
            && e.contains("give the full IRI"),
        "{e}"
    );
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "name": "N", "class": "E41", "property": "P1", "type": "term"}),
    );
    // A term field names the collection its terms come from: one the head has.
    assert!(
        e.contains("a term field needs \"collection\"")
            && e.contains("`extend` makes no vocabulary and adds no term to one")
            && e.contains("Place Kinds (6 terms)"),
        "{e}"
    );
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "npc", "name": "N", "class": "E55", "property": "P2", "type": "term", "collection": "Moods"}),
    );
    assert!(
        e.contains("\"collection\": no collection 'Moods'. Collections: ")
            && e.contains("Place Kinds (6 terms)"),
        "{e}"
    );
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "name": "N", "class": "E41", "property": "P1", "type": "text", "collection": "Place Kinds"}),
    );
    assert!(
        e.contains("\"collection\" names the vocabulary of a term field, and \"type\" is 'text'"),
        "{e}"
    );
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "name": "N", "class": "E41", "property": "P1", "type": "geo"}),
    );
    assert!(e.contains("'geo' is not a type `extend` adds"), "{e}");
    // A link needs its target; anything else must not have one.
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "ties", "name": "By", "class": "E21", "property": "P14", "type": "link"}),
    );
    assert!(
        e.contains("a link needs \"to\"") && e.contains("Models: NPC, Place"),
        "{e}"
    );
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "npc", "name": "N", "class": "E41", "property": "P1", "type": "text", "to": "Place"}),
    );
    assert!(e.contains("\"to\" names what a link points at"), "{e}");
    // A literal class only where the property takes a literal, and the other way about.
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "npc", "name": "N", "class": "E62", "property": "P1", "type": "text"}),
    );
    assert!(e.contains("E62_String is a literal class (a value), and P1_is_identified_by does not take a literal"), "{e}");
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "npc", "name": "N", "class": "E41", "property": "P3", "type": "text"}),
    );
    assert!(e.contains("P3_has_note takes a literal"), "{e}");
    // An alias the model has: the base's, and the layer's own.
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "npc", "name": "Label", "class": "E41", "property": "P1", "type": "text"}),
    );
    assert!(
        e.contains("model NPC already has a node 'label'") && e.contains("nothing is renamed"),
        "{e}"
    );
    let e = refused(&mut s, &mem, postcode(None));
    assert!(e.contains("model NPC already has a node 'postcode', and it is this same field (set it with `remember`)"), "{e}");
    let e = refused(
        &mut s,
        &mem,
        json!({"into": "npc", "at": "npc", "name": "N", "alias": "Bad Alias", "class": "E41", "property": "P1", "type": "text"}),
    );
    assert!(e.contains("'Bad Alias' cannot be a field's alias"), "{e}");
    // A reason too long.
    let e = call_mut(&mut s, "extend", json!({"into": "npc", "at": "npc", "name": "N", "class": "E41", "property": "P1", "type": "text", "because": "x".repeat(300)})).unwrap_err();
    assert!(e.contains("\"because\" may be at most"), "{e}");
    assert_eq!(
        journal(&mem).len(),
        1,
        "one extension, and no refusal journalled"
    );

    // The joined field is written on an entry of its group and read back.
    let told = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(4), "set": {"home": "Hollowmere", "postcode": "HM1"}}]}),
    );
    eprintln!("JOINED|remember|{told}");
    let got = ok(&s, "get", json!({"id": npc(4)}));
    eprintln!("JOINED|get|{got}");
    assert!(got["record"].to_string().contains("HM1"), "{got}");
    assert!(
        ok(&s, "overview", json!({}))["memory"]["fields"]["models"]["NPC"]
            .as_str()
            .unwrap()
            .contains("postcode text")
    );
}

// ---------------------------------------------------------------------------
// 4. A field group, values under it, links, and "many".
// ---------------------------------------------------------------------------

#[test]
fn a_group_and_the_fields_under_it() {
    let (mut s, mem, graphs, ont) = server("group", "wren");
    let group = write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "npc", "name": "Repute", "class": "E13 Attribute Assignment", "property": "P140i", "type": "group", "many": true, "because": "what is said of him, by whom"}),
    );
    eprintln!("GROUP|{group}");
    assert_eq!(
        (
            group["extended"]["type"].as_str(),
            group["extended"]["holds"].as_str()
        ),
        (Some("group"), Some("several per record"))
    );
    assert!(
        group["note"]
            .as_str()
            .unwrap()
            .contains("it holds no value itself; add fields under it with `extend`"),
        "{group}"
    );
    // Under it: a text (found without "at": P14 runs from E13 only... P3 from anywhere, so named), a link, a date, a number, a bool.
    let text = write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute", "name": "Repute said", "class": "E62", "property": "P3", "type": "text"}),
    );
    assert_eq!(text["extended"]["holds"], "one per 'repute' entry");
    let e = call_mut(&mut s, "extend", json!({"into": "npc", "name": "Repute by", "class": "E21", "property": "P14", "type": "link", "to": ["NPC"]})).unwrap_err();
    assert!(
        e.contains("valid under 2 nodes of NPC")
            && e.contains("ties (E13 Attribute Assignment), repute (E13 Attribute Assignment)"),
        "the extended group is a valid parent like any other: {e}"
    );
    let link = write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute", "name": "Repute by", "class": "E21", "property": "P14", "type": "link", "to": ["NPC"]}),
    );
    assert_eq!(link["extended"]["to"], json!(["NPC"]));
    write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute", "name": "Repute heard", "class": "E61", "property": "P3", "type": "date"}),
    );
    write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute", "name": "Repute weight", "class": "E60", "property": "P3", "type": "number"}),
    );
    write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute", "name": "Repute believed", "class": "E62", "property": "P3", "type": "bool"}),
    );
    // A list of its own under the group.
    let many = write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute", "name": "Repute witness", "class": "E21", "property": "P14", "type": "link", "to": "NPC", "many": true}),
    );
    assert_eq!(
        (
            many["extended"]["holds"].as_str(),
            many["extended"]["field_group"].as_str()
        ),
        (Some("several per 'repute' entry"), Some("its own"))
    );
    let graph = npc_graph(&s);
    let repute = node(&graph, "repute")["nodeid"].clone();
    for alias in [
        "repute_said",
        "repute_by",
        "repute_heard",
        "repute_weight",
        "repute_believed",
    ] {
        assert_eq!(
            node(&graph, alias)["nodegroup_id"],
            repute,
            "{alias} is a field of the group's entries"
        );
    }
    assert_eq!(
        node(&graph, "repute_witness")["nodegroup_id"],
        node(&graph, "repute_witness")["nodeid"]
    );
    let fields = ok(&s, "overview", json!({}))["memory"]["fields"]["models"]["NPC"]
        .as_str()
        .unwrap()
        .to_string();
    eprintln!("FIELDS|{fields}");
    assert!(
        fields.contains("repute+{")
            && fields.contains("repute_by link > NPC")
            && fields.contains("repute_heard date")
            && fields.contains("repute_weight number")
            && fields.contains("repute_believed bool")
            && fields.contains("repute_witness link+ > NPC"),
        "{fields}"
    );

    // One entry, written whole; a second beside it; a witness under the first.
    let first = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"repute_said": "keeps his word", "repute_by": "Marta", "repute_heard": "0811-10", "repute_weight": 3, "repute_believed": true}}]}),
    );
    eprintln!("ENTRY|{first}");
    assert_eq!(
        first["remembered"][0]["tiles"].as_array().unwrap().len(),
        1,
        "five fields of one group make one entry"
    );
    let tile = first["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"repute_said": "cheats at dice", "repute_by": "Hroth"}}]}),
    );
    let nested = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"repute_witness": "Ysolde"}, "under": tile}]}),
    );
    assert_eq!(nested["remembered"][0]["tiles"][0]["under"], json!(tile));
    let got = ok(&s, "get", json!({"id": npc(1)}));
    eprintln!("GROUP|get|{got}");
    let text = got["record"]["repute"].to_string();
    for word in [
        "keeps his word",
        "cheats at dice",
        "0811-10",
        "Marta",
        "Hroth",
        "Ysolde",
    ] {
        assert!(text.contains(word), "'{word}' not in {text}");
    }
    assert_eq!(
        ok(
            &s,
            "query",
            json!({"model": "npc", "where": {"has_value": {"path": "repute_said"}}})
        )["count"],
        1
    );
    // A group under a group. Holding one, it is part of the parent's entries
    // (alizarin: no field group of its own), and so is a value under it;
    // holding several, it is a field group of its own, nested.
    let inner = write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute", "name": "Repute source", "class": "E21", "property": "P14", "type": "group"}),
    );
    eprintln!("INNER|{inner}");
    assert_eq!(inner["extended"]["holds"], "one per 'repute' entry");
    write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute_source", "name": "Source name", "class": "E41", "property": "P1", "type": "text"}),
    );
    let listed = write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute", "name": "Repute retelling", "class": "E13", "property": "P140i", "type": "group", "many": true}),
    );
    assert_eq!(listed["extended"]["field_group"], "its own");
    write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "repute_retelling", "name": "Retelling said", "class": "E62", "property": "P3", "type": "text"}),
    );
    let graph = npc_graph(&s);
    assert_eq!(
        (
            &node(&graph, "repute_source")["nodegroup_id"],
            &node(&graph, "source_name")["nodegroup_id"]
        ),
        (&repute, &repute)
    );
    assert_eq!(
        node(&graph, "retelling_said")["nodegroup_id"],
        node(&graph, "repute_retelling")["nodeid"]
    );
    let third = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(3), "set": {"repute_said": "fears the water", "source_name": "a pedlar"}}]}),
    );
    eprintln!("INNER|remember|{third}");
    assert_eq!(
        third["remembered"][0]["tiles"].as_array().unwrap().len(),
        1,
        "the value under the inner group is a field of the same entry"
    );
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(3), "set": {"retelling_said": "and will not cross the ford"}}]}),
    );
    let hroth = ok(&s, "get", json!({"id": npc(3)}));
    eprintln!("INNER|get|{hroth}");
    let text = hroth["record"]["repute"].to_string();
    assert!(
        text.contains("fears the water")
            && text.contains("a pedlar")
            && text.contains("and will not cross the ford"),
        "{text}"
    );
    let browse = ok(&s, "browse", json!({"model": "npc"}));
    eprintln!(
        "INNER|browse|{}",
        browse["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["id"] == "source_name" || f["id"] == "retelling_said")
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    );
    assert!(
        field_ids(&browse).contains(&"source_name")
            && field_ids(&browse).contains(&"retelling_said")
    );
    // An entry written before the inner group was added shows it empty.
    let alder = ok(&s, "get", json!({"id": npc(1)}));
    // (From alizarin alpha.155 an empty field group is left out of the tree, as Arches leaves it out; it was `{}`.)
    assert_eq!(alder["record"]["repute"][0]["repute_source"], Value::Null);
    let then = npc_graph(&s);
    drop(s);
    let s = open(&Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs],
        ontology: Some(&ont),
        library: None,
        memory: Some(&mem),
    })
    .expect("reopens");
    assert_eq!(
        npc_graph(&s),
        then,
        "eleven extensions replayed in order: the same graph"
    );
    assert_eq!(
        ok(&s, "get", json!({"id": npc(3)}))["record"]["repute"],
        hroth["record"]["repute"]
    );
    assert_eq!(
        ok(&s, "get", json!({"id": npc(1)}))["record"]["repute"],
        alder["record"]["repute"]
    );
}

// ---------------------------------------------------------------------------
// 5. A field that joins a group the base already has entries of.
// ---------------------------------------------------------------------------

#[test]
fn a_field_that_joins_a_group_the_base_has_entries_of() {
    let (mut s, _mem, _graphs, _ont) = server("join", "wren");
    let done = write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "ties", "name": "Tie remark", "class": "E62", "property": "P3", "type": "text"}),
    );
    assert_eq!(done["extended"]["holds"], "one per 'ties' entry");
    // Set on the base's entry that says Marta: the entry's other fields are kept.
    let told = write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(1), "entry": {"tie_with": "Marta"}, "set": {"tie_remark": "since the flood"}}]}),
    );
    eprintln!("JOIN|remember|{told}");
    let got = ok(&s, "get", json!({"id": npc(1)}));
    eprintln!("JOIN|get|{got}");
    let ties = got["record"]["ties"]
        .as_array()
        .expect("a list of ties")
        .clone();
    assert_eq!(ties.len(), 2, "no entry was added: {got}");
    let marta = ties
        .iter()
        .find(|t| t.to_string().contains("Marta"))
        .expect("the tie with Marta");
    assert_eq!(marta["tie_remark"], "since the flood");
    assert!(
        marta.to_string().contains("Friend"),
        "its other fields are kept: {marta}"
    );
    // And as part of a new entry.
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(4), "set": {"tie_with": "Hroth", "tie_kind": "Rival", "tie_remark": "over a boat"}}]}),
    );
    assert!(ok(&s, "get", json!({"id": npc(4)}))["record"]["ties"]
        .to_string()
        .contains("over a boat"));
}

// ---------------------------------------------------------------------------
// 6. Extensions and grafts, interleaved and replayed.
// ---------------------------------------------------------------------------

fn add(
    parent: Option<&str>,
    alias: &str,
    datatype: &str,
    cardinality: &str,
    class: &str,
    property: &str,
) -> Value {
    json!({"AddNode": {"parent_alias": parent, "alias": alias, "name": alias, "cardinality": cardinality, "datatype": datatype,
        "ontology_class": class, "parent_property": property, "description": null, "config": null, "options": {}}})
}

fn branch(name: &str, root_alias: &str, root_class: &str, nodes: Vec<Value>) -> Value {
    let mut mutations = vec![
        json!({"CreateGraph": {"name": name, "is_resource": false, "root_alias": root_alias, "root_ontology_class": root_class}}),
    ];
    mutations.extend(nodes);
    let g: StaticGraph = apply_mutations_create_from_json(&json!({"mutations": mutations, "options": {"autocreate_card": false, "autocreate_widget": false}}).to_string(), None).expect("create");
    json!({"graph": [serde_json::to_value(&g).unwrap()]})
}

/// A library of two branches: Rumour (an `E13`, with a note) and Address (an
/// `E41`, with a line).
fn library(tag: &str) -> PathBuf {
    let lib = fixture::scratch(&format!("extend-lib-{tag}"));
    let rumour = branch(
        "Rumour",
        "rumour",
        &crm("E13_Attribute_Assignment"),
        vec![add(
            None,
            "rumour_text",
            "string",
            "1",
            &crm("E62_String"),
            &crm("P3_has_note"),
        )],
    );
    let address = branch(
        "Address",
        "address",
        &crm("E41_Appellation"),
        vec![add(
            None,
            "address_line",
            "string",
            "1",
            &crm("E62_String"),
            &crm("P3_has_note"),
        )],
    );
    std::fs::write(lib.join("rumour.json"), rumour.to_string()).unwrap();
    std::fs::write(lib.join("address.json"), address.to_string()).unwrap();
    lib
}

#[test]
fn extensions_and_grafts_interleave_and_replay_in_journal_order() {
    let ont = ontology_file("mixed", ONT);
    let graphs = classed_graphs("mixed");
    let lib = library("mixed");
    let mem = fixture::scratch("extend-mem-wren-mixed");
    let setup = Setup {
        layers: vec![head().0.clone()],
        graphs: vec![graphs.clone()],
        ontology: Some(&ont),
        library: Some(&lib),
        memory: Some(&mem),
    };
    let mut s = open(&setup).expect("open");
    assert_eq!(
        s.branches.as_ref().unwrap().branches.len(),
        2,
        "{:?}",
        s.branches.as_ref().unwrap().rejected
    );
    let names: Vec<String> = tool_list_for(&s)["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"extend".to_string()) && names.contains(&"graft".to_string()));

    // graft; extend under the grafted group; extend a group; graft under the extended group.
    write(
        &mut s,
        "graft",
        json!({"branch": "Rumour", "into": "npc", "property": crm("P140i_was_attributed_by")}),
    );
    let under_graft = write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "rumour", "name": "Rumour from", "class": "E21", "property": "P14", "type": "link", "to": "NPC"}),
    );
    assert_eq!(
        (
            under_graft["extended"]["at"].as_str(),
            under_graft["extended"]["holds"].as_str()
        ),
        (Some("rumour"), Some("one per 'rumour' entry"))
    );
    write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "npc", "name": "Dwelling", "class": "E53", "property": "P74", "type": "group"}),
    );
    let under_extension = write(
        &mut s,
        "graft",
        json!({"branch": "Address", "into": "npc", "at": "dwelling", "property": crm("P87_is_identified_by")}),
    );
    assert_eq!(under_extension["grafted"]["at"], "dwelling");
    let ops: Vec<String> = journal(&mem)
        .iter()
        .map(|l| l["op"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ops, ["graft", "extend", "extend", "graft"]);

    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": npc(2), "set": {"rumour_text": "trades with the reeve", "rumour_from": "Hroth", "address_line": "the mill, Hollowmere"}}]}),
    );
    let got = ok(&s, "get", json!({"id": npc(2)}));
    eprintln!("MIXED|get|{got}");
    assert_eq!(
        got["record"]["rumour"]["rumour_text"],
        "trades with the reeve"
    );
    assert!(
        got["record"]["rumour"]["rumour_from"]
            .to_string()
            .contains("Hroth"),
        "{got}"
    );
    assert!(
        got["record"]["dwelling"]
            .to_string()
            .contains("the mill, Hollowmere"),
        "{got}"
    );
    let overview = ok(&s, "overview", json!({}));
    assert_eq!(
        (
            overview["memory"]["grafted"].as_array().unwrap().len(),
            overview["memory"]["extended"].as_array().unwrap().len()
        ),
        (2, 2)
    );
    let then = npc_graph(&s);
    let generation = std::fs::read_to_string(mem.join("current")).unwrap();
    drop(s);

    let s = open(&setup).expect("reopens");
    assert_eq!(
        npc_graph(&s),
        then,
        "replayed in journal order: the same graph, every id"
    );
    assert_eq!(
        std::fs::read_to_string(mem.join("current")).unwrap(),
        generation,
        "the head was not re-emitted"
    );
    assert_eq!(
        ok(&s, "get", json!({"id": npc(2)}))["record"],
        got["record"]
    );
    drop(s);
    // Without the library the first graft cannot be replayed; nothing is half applied.
    let e = open(&Setup {
        library: None,
        ..setup.clone()
    })
    .err()
    .expect("not attached");
    assert!(
        e.contains("the memory journal's graft 1 (branch Rumour into model NPC")
            && e.contains("without a branch library"),
        "{e}"
    );
    // In another order the journal does not replay: the extension's parent is not there yet.
    let swapped = fixture::scratch("extend-mem-wren-mixed-swapped");
    let lines: Vec<String> = std::fs::read_to_string(mem.join("journal.jsonl"))
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    std::fs::write(
        swapped.join("journal.jsonl"),
        [
            lines[1].clone(),
            lines[0].clone(),
            lines[2].clone(),
            lines[3].clone(),
        ]
        .join("\n")
            + "\n",
    )
    .unwrap();
    let e = open(&Setup {
        memory: Some(&swapped),
        ..setup.clone()
    })
    .err()
    .expect("not attached");
    eprintln!("REPLAY REFUSED|{e}");
    assert!(
        e.contains("the memory journal's extension 1 (field 'rumour_from' added to model NPC")
            && e.contains("has no node")
            && e.contains("so the memory is not attached"),
        "{e}"
    );
}

// ---------------------------------------------------------------------------
// 7. A lower layer that extended the same model with the same alias.
// ---------------------------------------------------------------------------

#[test]
fn a_lower_layers_extension_of_the_same_alias() {
    let (mut a, _mem_a, graphs, ont) = server("two-a", "wren");
    write(&mut a, "extend", nickname(Some("npc")));
    write(
        &mut a,
        "remember",
        json!({"facts": [{"about": npc(1), "set": {"nickname": "Old Alder"}}]}),
    );
    let graph_a = npc_graph(&a);
    let layer_a = a.memory.as_ref().unwrap().layer().unwrap();
    drop(a);

    let mem_b = fixture::scratch("extend-mem-finch-two-b");
    let over_a = Setup {
        layers: vec![head().0.clone(), layer_a],
        graphs: vec![graphs],
        ontology: Some(&ont),
        library: None,
        memory: Some(&mem_b),
    };
    let mut b = open(&over_a).expect("B over A");
    // Before it extends, it is told what it cannot show.
    let gaps = ok(&b, "overview", json!({}))["source"]["schema_not_in_use"].clone();
    eprintln!("GAPS|{gaps}");
    assert_eq!(
        (
            gaps["layers"][0]["layer"].as_str(),
            gaps["layers"][0]["extensions"][0]["field"].as_str(),
            gaps["layers"][0]["extensions"][0]["in_use"].as_bool()
        ),
        (Some("wren@unsigned"), Some("nickname"), Some(false))
    );
    assert!(!ok(&b, "get", json!({"id": npc(1)}))
        .to_string()
        .contains("Old Alder"));
    // Another parent, class, property, type or "many": refused, naming the layer and what differs.
    let e = refused(&mut b, &mem_b, nickname(Some("home_group")));
    assert!(e.contains("layer wren@unsigned, lower in this stack, added a field 'nickname' to NPC under 'npc' (here: 'home_group')") && e.contains("one field id with two meanings"), "{e}");
    let mut other = nickname(Some("npc"));
    other["type"] = json!("number");
    assert!(refused(&mut b, &mem_b, other).contains("of type text (here: number)"));
    let mut other = nickname(Some("npc"));
    other["many"] = json!(true);
    assert!(refused(&mut b, &mem_b, other).contains("holding one (here: several)"));
    let mut other = nickname(Some("npc"));
    (other["class"], other["property"]) = (json!("E13"), json!("P140i"));
    let e = refused(&mut b, &mem_b, other);
    assert!(e.contains("of class E41_Appellation (here: E13_Attribute_Assignment), by P1_is_identified_by (here: P140i_was_attributed_by)"), "{e}");
    // The same definition: allowed, and it says it matches that layer.
    let done = write(&mut b, "extend", nickname(Some("npc")));
    eprintln!("MATCHES|{done}");
    assert_eq!(done["extended"]["same_field_as"], json!(["wren@unsigned"]));
    assert!(done["extended"]["matches"]
        .as_str()
        .unwrap()
        .contains("the same field as layer wren@unsigned added"));
    assert_eq!(
        npc_graph(&b),
        graph_a,
        "two independent extensions: the same model graph, every id"
    );
    // Having extended, it reads A's value as its own field.
    assert_eq!(
        ok(&b, "get", json!({"id": npc(1)}))["record"]["nickname"],
        "Old Alder"
    );
    assert!(ok(&b, "overview", json!({}))["source"]
        .get("schema_not_in_use")
        .is_none());
}

// ---------------------------------------------------------------------------
// 8. The tier, and the map.
// ---------------------------------------------------------------------------

/// The scene world's graphs with a class on two field groups of Person:
/// `lives_in_group` (readable) and `secret_notes_group` (withheld by the
/// player's tier), both `E53_Place`.
fn scene_graphs(tag: &str) -> PathBuf {
    let dir = fixture::scratch(&format!("extend-scene-graphs-{tag}"));
    for (id, mut doc) in scene_world::graphs() {
        for n in doc["graph"][0]["nodes"].as_array_mut().unwrap() {
            if n["alias"] == "lives_in_group" || n["alias"] == "secret_notes_group" {
                n["ontologyclass"] = json!([crm("E53_Place")]);
            }
        }
        std::fs::write(dir.join(format!("{id}.json")), doc.to_string()).unwrap();
    }
    dir
}

#[test]
fn the_tier_holds_for_extend_and_for_the_map() {
    use scene_world::{full, person, player, G_INFORMANT, G_PERSON, P_SECRET, WITHHELD};
    let ont = ontology_file("tier", ONT);
    let graphs = scene_graphs("tier");
    let lib = library("tier");
    let postcode = json!({"into": "person", "name": "Postcode", "class": "E41", "property": "P87", "type": "text"});

    // The full head alone: both groups are valid parents, and the map shows everything.
    let mem_full = fixture::scratch("extend-mem-tier-full");
    let mut whole = open(&Setup {
        layers: vec![full().0.clone()],
        graphs: vec![graphs.clone()],
        ontology: Some(&ont),
        library: Some(&lib),
        memory: Some(&mem_full),
    })
    .unwrap();
    assert!(
        whole.extending_offered(),
        "{:?}",
        whole.ontology.as_ref().unwrap().base
    );
    let e = call_mut(&mut whole, "extend", postcode.clone()).unwrap_err();
    assert!(
        e.contains("lives_in_group (E53 Place), secret_notes_group (E53 Place)"),
        "{e}"
    );
    let map = ok(&whole, "overview", json!({}))["map"].clone();
    eprintln!("MAP|full|{map}");
    let people = map["models"]["Person"].as_str().unwrap();
    // A group's class is named in full once (and a model's own class always).
    assert!(
        people.starts_with("E21 Person [lives_in_group (E53 Place); secret_notes_group (E53)] | "),
        "{people}"
    );
    // Links gathered by ontology property, with the models and the fields that carry it.
    // A property is named in full where the map first has it (Group, before Person), by its code after.
    assert_eq!(
        map["models"]["Group"],
        "E74 Group | P74 has current or former residence > Place (seat)"
    );
    assert!(people.contains("P74 > Place (lives_in)"), "{people}");
    assert!(
        people.contains("P107i is current or former member of > Group (member_of)"),
        "{people}"
    );
    assert!(
        people.contains("(no property) > Informant (handler)"),
        "{people}"
    );
    assert_eq!(
        map["models"]["Informant"],
        "E21 Person | (no property) > Person (watches)"
    );
    assert_eq!(map["models"]["Event"], "E5 Event | P11 had participant > Person (participants); P7 took place at > Place (took_place_at)");
    assert_eq!(map["models"]["Rule"], "E29 Design or Procedure");
    // Branches are marked as branches, with the sentence on where they go.
    assert_eq!(map["branches"]["Rumour"], "E13 Attribute Assignment");
    assert_eq!(map["branches"]["Address"], "E41 Appellation");
    assert!(map["branches_note"].as_str().unwrap().contains("a branch can be grafted (`graft`) into any model whose class its attaching property allows"));
    assert!(map["read"].as_str().unwrap().len() < 300);
    // A link is refused when a model it points at is not of the field's class or
    // beneath it: Event, Group and Rule are not places. The rule is alizarin's (from
    // 2.0.0-alpha.156); the words are ours, with the models named and the ones that fit.
    // Nothing is written, and the map is as it was. (That a link names three target
    // models at most and counts the rest is tested beside the map itself.)
    let haunts = |to: Value| json!({"into": "person", "at": "person", "name": "Haunts", "class": "E53", "property": "P74", "type": "link", "to": to});
    let e = call_mut(
        &mut whole,
        "extend",
        haunts(json!(["Place", "Event", "Group", "Rule"])),
    )
    .unwrap_err();
    eprintln!("REFUSED|{e}");
    assert_eq!(
        e,
        "extend: link 'haunts' is classed E53 Place, so the records it points at must be of that class or one beneath it. Not so: Event (E5 Event), Group (E74 Group), Rule (E29 Design or Procedure). Models it could point at: Place. Nothing was written"
    );
    assert_eq!(journal(&mem_full).len(), 0);
    assert_eq!(ok(&whole, "overview", json!({}))["map"], map);
    // The same field to a place alone is taken.
    write(&mut whole, "extend", haunts(json!(["Place"])));
    let map = ok(&whole, "overview", json!({}))["map"].clone();
    assert!(
        map["models"]["Person"]
            .as_str()
            .unwrap()
            .contains("P74 > Place (haunts, lives_in)"),
        "{}",
        map["models"]["Person"]
    );
    drop(whole);

    // Under the player's tier.
    let mem = fixture::scratch("extend-mem-tier");
    let mut s = open(&Setup {
        layers: vec![full().0.clone(), player().0.clone()],
        graphs: vec![graphs],
        ontology: Some(&ont),
        library: Some(&lib),
        memory: Some(&mem),
    })
    .unwrap();
    // Into a withheld model: refused in the reader's own words.
    let mut into_withheld = postcode.clone();
    into_withheld["into"] = json!("Informant");
    assert_eq!(call_mut(&mut s, "extend", into_withheld).unwrap_err(), format!("denied: model '{G_INFORMANT}' is out of scope for this tier (excluded model). Nothing was written"));
    // Under a withheld field group: denied, in graft's words.
    let mut under_withheld = postcode.clone();
    under_withheld["at"] = json!("secret_notes_group");
    let e = call_mut(&mut s, "extend", under_withheld).unwrap_err();
    assert!(
        e.contains("denied: 'secret_notes_group' is out of scope for this tier")
            && e.contains(&fixture::ng(G_PERSON, P_SECRET)),
        "{e}"
    );
    // A link to a withheld model is worded as a model that is not there.
    let to_withheld = call_mut(&mut s, "extend", json!({"into": "person", "at": "person", "name": "Watcher", "class": "E21", "property": "P14", "type": "link", "to": "Informant"})).unwrap_err();
    let to_nothing = call_mut(&mut s, "extend", json!({"into": "person", "at": "person", "name": "Watcher", "class": "E21", "property": "P14", "type": "link", "to": "Nowhere"})).unwrap_err();
    assert_eq!(
        to_withheld.replace("Informant", "X"),
        to_nothing.replace("Nowhere", "X")
    );
    assert!(
        !to_withheld.contains("Models: Person, Place, Event, Group, Rule, Informant")
            && to_withheld.contains("Models: Person, Place, Event, Group, Rule"),
        "{to_withheld}"
    );
    // A refusal that names the valid nodes does not name the withheld one.
    let mut wrong = postcode.clone();
    wrong["at"] = json!("person");
    let e = call_mut(&mut s, "extend", wrong).unwrap_err();
    assert!(
        e.contains("is valid under: lives_in_group (E53 Place)") && !e.contains("secret"),
        "{e}"
    );
    assert_eq!(journal(&mem).len(), 0);
    // "at" left out: the withheld group is not a candidate, so the one readable node is used.
    let done = write(&mut s, "extend", postcode);
    assert_eq!(done["extended"]["at"], "lives_in_group");
    assert!(!done.to_string().contains("secret"), "{done}");

    let overview = ok(&s, "overview", json!({}));
    let map = &overview["map"];
    eprintln!("MAP|tier|{map}");
    assert!(
        map["models"].get("Informant").is_none(),
        "a withheld model has no line"
    );
    let people = map["models"]["Person"].as_str().unwrap();
    assert!(
        people.contains("lives_in_group (E53 Place)") && !people.contains("secret"),
        "{people}"
    );
    assert!(
        people.contains("(no property) > ? (handler)"),
        "a withheld model is not named as a target: {people}"
    );
    let text = map.to_string().to_lowercase();
    assert!(!text.contains("informant"), "{map}");
    for word in WITHHELD {
        assert!(
            !text.contains(word),
            "'{word}' through a player's tier: {map}"
        );
    }
    // The new field is written and read under the tier.
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": person(3), "set": {"postcode": "HM1"}}]}),
    );
    assert!(ok(&s, "get", json!({"id": person(3)}))["record"]
        .to_string()
        .contains("HM1"));
}

#[test]
fn the_map_of_models_with_nested_groups() {
    let (mut s, _mem, _graphs, _ont) = server("map", "wren");
    let map = ok(&s, "overview", json!({}))["map"].clone();
    eprintln!("MAP|structured|{map}");
    // Classed groups only; a link under a classed group is still gathered.
    assert_eq!(map["models"]["NPC"], "E21 Person [home_group (E53 Place); ties (E13 Attribute Assignment)] | (no property) > Place (home), NPC (tie_with)");
    assert_eq!(map["models"]["Place"], "E53 Place");
    assert!(map.get("branches").is_none(), "no library: no branches");
    // An extended group, and a group nested under it, show in the map as the model nests them.
    write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "home_group", "name": "Home address", "class": "E41", "property": "P87", "type": "group", "many": true}),
    );
    write(
        &mut s,
        "extend",
        json!({"into": "npc", "at": "ties", "name": "Tie witness", "class": "E21", "property": "P14", "type": "link", "to": "NPC"}),
    );
    let map = ok(&s, "overview", json!({}))["map"].clone();
    eprintln!("MAP|extended|{map}");
    let npc = map["models"]["NPC"].as_str().unwrap();
    assert!(
        npc.contains("home_group (E53 Place){home_address (E41 Appellation)}"),
        "{npc}"
    );
    assert!(
        npc.contains("P14 carried out by > NPC (tie_witness)"),
        "{npc}"
    );
}

// ---------------------------------------------------------------------------
// 9. Drift: the models a field leans on have changed since it was added.
// ---------------------------------------------------------------------------

/// The scene world's graphs, each published as `{graph id}-v1`, then edited.
fn published_graphs(tag: &str, edit: &dyn Fn(&str, &mut Value)) -> PathBuf {
    let dir = fixture::scratch(&format!("extend-drift-graphs-{tag}"));
    for (id, mut doc) in scene_world::graphs() {
        let g = &mut doc["graph"][0];
        g["publication"] = json!({"publicationid": format!("{id}-v1")});
        for n in g["nodes"].as_array_mut().unwrap() {
            if n["alias"] == "lives_in_group" || n["alias"] == "secret_notes_group" {
                n["ontologyclass"] = json!([crm("E53_Place")]);
            }
        }
        edit(id, g);
        std::fs::write(dir.join(format!("{id}.json")), doc.to_string()).unwrap();
    }
    dir
}

#[test]
fn overview_says_where_an_added_field_no_longer_fits_models_that_changed() {
    use scene_world::{full, person, place, G_PERSON, G_PLACE};
    let ont = ontology_file("drift", ONT);
    let mem = fixture::scratch("extend-mem-drift");
    let republished = |g: &mut Value| g["publication"]["publicationid"] = json!("Place-v2");
    let reopened = |graphs: PathBuf| {
        open(&Setup {
            layers: vec![full().0.clone()],
            graphs: vec![graphs],
            ontology: Some(&ont),
            library: None,
            memory: Some(&mem),
        })
        .unwrap()
    };

    // A link to Place, added while Place is a place. The line keeps both models' publication ids.
    let mut s = reopened(published_graphs("made", &|_, _| {}));
    write(
        &mut s,
        "extend",
        json!({"into": "person", "at": "person", "name": "Haunts", "class": "E53", "property": "P74", "type": "link", "to": "Place"}),
    );
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": person(1), "set": {"haunts": place(1)}}]}),
    );
    let line = journal(&mem)
        .into_iter()
        .find(|l| l["op"] == "extend")
        .unwrap();
    assert_eq!(
        line["models_as_made"],
        json!({G_PERSON: format!("{G_PERSON}-v1"), G_PLACE: format!("{G_PLACE}-v1")})
    );
    assert!(ok(&s, "overview", json!({}))["source"]
        .get("schema_drift")
        .is_none());
    drop(s);

    // Place is published again, still a place: the field fits, and nothing is said.
    let s = reopened(published_graphs("same-class", &|id, g| {
        if id == G_PLACE {
            republished(g);
        }
    }));
    assert!(ok(&s, "overview", json!({}))["source"]
        .get("schema_drift")
        .is_none());
    drop(s);

    // Place is published again as an Event: the memory still attaches and the value is still
    // read, and overview names the field, the model that changed and what no longer holds.
    let s = reopened(published_graphs("reclassed", &|id, g| {
        if id == G_PLACE {
            republished(g);
            g["root"]["ontologyclass"] = json!([crm("E5_Event")]);
            g["nodes"][0]["ontologyclass"] = json!([crm("E5_Event")]);
        }
    }));
    assert!(ok(&s, "get", json!({"id": person(1)}))["record"]
        .to_string()
        .contains(&place(1)));
    let drift = ok(&s, "overview", json!({}))["source"]["schema_drift"].clone();
    eprintln!("DRIFT|{drift}");
    assert_eq!(
        drift["fields"],
        json!([{
            "field": "haunts", "into": "Person", "layers": ["memory"], "models_changed": ["Place"],
            "no_longer_fits": ["link 'haunts' is classed E53 Place, so the records it points at must be of that class or one beneath it. Not so: Place (E5 Event). Models it could point at: none"],
        }])
    );
    assert!(drift["means"]
        .as_str()
        .unwrap()
        .contains("Their values are kept and still shown"));
}

/// A session over the full scene head, these graphs and this memory.
fn drift_setup<'a>(ont: &'a Path, mem: &'a Path, graphs: PathBuf) -> Setup<'a> {
    Setup {
        layers: vec![scene_world::full().0.clone()],
        graphs: vec![graphs],
        ontology: Some(ont),
        library: None,
        memory: Some(mem),
    }
}
fn republish(g: &mut Value) {
    g["publication"]["publicationid"] = json!(format!("{}-v2", g["graphid"].as_str().unwrap()));
}
fn reclass(g: &mut Value, class: &str) {
    g["root"]["ontologyclass"] = json!([crm(class)]);
    g["nodes"][0]["ontologyclass"] = json!([crm(class)]);
}
const HAUNTS: &str = r#"{"into": "person", "at": "person", "name": "Haunts", "class": "E53", "property": "P74", "type": "link", "to": "Place"}"#;
fn haunts() -> Value {
    serde_json::from_str(HAUNTS).unwrap()
}
fn drift_of(s: &Session) -> Value {
    ok(s, "overview", json!({}))["source"]["schema_drift"].clone()
}

#[test]
fn drift_a_model_a_link_points_at_that_this_server_no_longer_has() {
    use scene_world::{person, place, G_PLACE};
    let ont = ontology_file("drift-missing", ONT);
    let mem = fixture::scratch("extend-mem-drift-missing");
    let mut s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("missing-made", &|_, _| {}),
    ))
    .unwrap();
    write(&mut s, "extend", haunts());
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": person(1), "set": {"haunts": place(1)}}]}),
    );
    drop(s);
    let without_place = published_graphs("missing", &|_, _| {});
    std::fs::remove_file(without_place.join(format!("{G_PLACE}.json"))).unwrap();
    let s = open(&drift_setup(&ont, &mem, without_place)).expect("still attached");
    assert_eq!(
        drift_of(&s)["fields"],
        json!([{"field": "haunts", "into": "Person", "layers": ["memory"], "no_longer_fits": [format!("link 'haunts' points at model {G_PLACE}, and this server was given no graph for it")]}])
    );
}

/// The edge a field hangs by is replayed as made too: a host that no longer
/// allows it does not stop the memory attaching, and `overview` says so, more
/// strongly than for a link (what the field's values mean is in doubt).
#[test]
fn drift_a_host_that_no_longer_allows_the_edge_a_field_hangs_by() {
    use scene_world::{person, G_PERSON};
    let ont = ontology_file("drift-host", ONT);
    let mem = fixture::scratch("extend-mem-drift-host");
    let mut s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("host-made", &|_, _| {}),
    ))
    .unwrap();
    let done = write(
        &mut s,
        "extend",
        json!({"into": "person", "at": "lives_in_group", "name": "Postcode", "class": "E41", "property": "P87", "type": "text"}),
    );
    assert_eq!(done["extended"]["at"], "lives_in_group");
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": person(1), "set": {"postcode": "HM1"}}]}),
    );
    let made = serde_json::to_value(&s.models[s.model_index(G_PERSON).unwrap()].graph).unwrap();
    drop(s);
    // The group the field is under is no longer a place.
    let s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("host", &|id, g| {
            if id == G_PERSON {
                republish(g);
                for n in g["nodes"].as_array_mut().unwrap() {
                    if n["alias"] == "lives_in_group" {
                        n["ontologyclass"] = json!([crm("E5_Event")]);
                    }
                }
            }
        }),
    ))
    .expect("attached");
    assert!(ok(&s, "get", json!({"id": person(1)}))["record"]
        .to_string()
        .contains("HM1"));
    // The replayed field has the ids it was journalled with.
    let now = serde_json::to_value(&s.models[s.model_index(G_PERSON).unwrap()].graph).unwrap();
    let node = |g: &Value| {
        g["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["alias"] == "postcode")
            .cloned()
            .unwrap()
    };
    assert_eq!(node(&now), node(&made));
    let drift = drift_of(&s);
    eprintln!("DRIFT|host|{drift}");
    assert_eq!(
        drift["fields"],
        json!([{
            "field": "postcode", "into": "Person", "layers": ["memory"], "models_changed": ["Person"],
            "no_longer_fits": ["'postcode' hangs from 'lives_in_group' by P87_is_identified_by, which no longer holds: Property 'P87_is_identified_by' is not valid for domain class 'E5_Event' (declared domain: E53_Place). What its values mean there is in doubt"],
        }])
    );
    // Nothing NEW is added on such an edge.
    let e = call_mut(&mut { s }, "extend", json!({"into": "person", "at": "lives_in_group", "name": "Second code", "class": "E41", "property": "P87", "type": "text"})).unwrap_err();
    assert!(
        e.contains("is not valid for domain class 'E5_Event'")
            && e.ends_with("Nothing was written"),
        "{e}"
    );

    // The model's own class likewise, for a link under the model itself: the edge and the link's
    // own class are each looked at.
    let mem = fixture::scratch("extend-mem-drift-host-root");
    let mut s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("host-root-made", &|_, _| {}),
    ))
    .unwrap();
    write(&mut s, "extend", haunts());
    drop(s);
    let s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("host-root", &|id, g| {
            if id == G_PERSON {
                republish(g);
                reclass(g, "E5_Event");
            }
        }),
    ))
    .expect("attached");
    let drift = drift_of(&s);
    let fits = drift["fields"][0]["no_longer_fits"].as_array().unwrap();
    assert_eq!(fits.len(), 1, "the link still points at a place: {drift}");
    assert!(fits[0].as_str().unwrap().starts_with("'haunts' hangs from 'person' by P74_has_current_or_former_residence, which no longer holds: Property 'P74_has_current_or_former_residence' is not valid for domain class 'E5_Event'"), "{drift}");
    assert_eq!(drift["fields"][0]["models_changed"], json!(["Person"]));
}

/// The check does not lean on the publication ids: where there is none to
/// compare, a field that no longer fits is listed all the same, without
/// "models_changed".
#[test]
fn drift_is_seen_where_no_publication_id_tells_of_it() {
    use scene_world::{person, place, G_PLACE};
    let ont = ontology_file("drift-gaps", ONT);
    let place_as_event = |republished: bool| {
        move |id: &str, g: &mut Value| {
            if id == G_PLACE {
                if republished {
                    republish(g);
                }
                reclass(g, "E5_Event");
            }
        }
    };

    // The same entry each time, with no "models_changed".
    let unnamed = json!([{
        "field": "haunts", "into": "Person", "layers": ["memory"],
        "no_longer_fits": ["link 'haunts' is classed E53 Place, so the records it points at must be of that class or one beneath it. Not so: Place (E5 Event). Models it could point at: none"],
    }]);

    // 1. A model changed without a new publication id.
    let mem = fixture::scratch("extend-mem-drift-gap-same-id");
    let mut s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("gap1-made", &|_, _| {}),
    ))
    .unwrap();
    write(&mut s, "extend", haunts());
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": person(1), "set": {"haunts": place(1)}}]}),
    );
    drop(s);
    let s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("gap1", &place_as_event(false)),
    ))
    .unwrap();
    assert_eq!(drift_of(&s)["fields"], unnamed);
    drop(s);

    // 2. Models with no publication id: the line keeps none.
    let unpublished = |tag: &str, edit: &dyn Fn(&str, &mut Value)| {
        let dir = published_graphs(tag, edit);
        for f in std::fs::read_dir(&dir).unwrap() {
            let f = f.unwrap().path();
            let mut doc: Value =
                serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
            doc["graph"][0]
                .as_object_mut()
                .unwrap()
                .remove("publication");
            std::fs::write(&f, doc.to_string()).unwrap();
        }
        dir
    };
    let mem = fixture::scratch("extend-mem-drift-gap-unpublished");
    let mut s = open(&drift_setup(
        &ont,
        &mem,
        unpublished("gap2-made", &|_, _| {}),
    ))
    .unwrap();
    write(&mut s, "extend", haunts());
    let line = journal(&mem)
        .into_iter()
        .find(|l| l["op"] == "extend")
        .unwrap();
    assert!(line.get("models_as_made").is_none(), "{line}");
    drop(s);
    let s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("gap2", &place_as_event(true)),
    ))
    .unwrap();
    assert_eq!(drift_of(&s)["fields"], unnamed);
    drop(s);

    // 3. A line journalled before the ids were kept (here: the ids taken out of a new one).
    let mem = fixture::scratch("extend-mem-drift-gap-old-line");
    let mut s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("gap3-made", &|_, _| {}),
    ))
    .unwrap();
    write(&mut s, "extend", haunts());
    drop(s);
    let old: Vec<String> = journal(&mem)
        .into_iter()
        .map(|mut l| {
            l.as_object_mut().unwrap().remove("models_as_made");
            l.to_string()
        })
        .collect();
    std::fs::write(mem.join("journal.jsonl"), old.join("\n") + "\n").unwrap();
    let s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("gap3", &place_as_event(true)),
    ))
    .expect("an older journal is read as before");
    assert!(ok(&s, "browse", json!({"model": "person"}))
        .to_string()
        .contains("haunts"));
    assert_eq!(drift_of(&s)["fields"], unnamed);
}

/// A line that a lower layer's journal has too is listed once, with both layers.
#[test]
fn drift_a_field_two_layers_added_is_listed_once() {
    use scene_world::{full, G_PLACE};
    let ont = ontology_file("drift-two", ONT);
    let made = published_graphs("two-made", &|_, _| {});
    let mem_a = fixture::scratch("extend-mem-wren-drift-two");
    let mut a = open(&drift_setup(&ont, &mem_a, made.clone())).unwrap();
    write(&mut a, "extend", haunts());
    write(
        &mut a,
        "remember",
        json!({"facts": [{"about": scene_world::person(1), "set": {"haunts": scene_world::place(1)}}]}),
    );
    let layer_a = a.memory.as_ref().unwrap().layer().unwrap();
    drop(a);
    let mem_b = fixture::scratch("extend-mem-finch-drift-two");
    let over_a = |graphs: PathBuf| Setup {
        layers: vec![full().0.clone(), layer_a.clone()],
        graphs: vec![graphs],
        ontology: Some(&ont),
        library: None,
        memory: Some(&mem_b),
    };
    let mut b = open(&over_a(made)).unwrap();
    write(&mut b, "extend", haunts());
    assert!(drift_of(&b).is_null());
    drop(b);
    let b = open(&over_a(published_graphs("two", &|id, g| {
        if id == G_PLACE {
            republish(g);
            reclass(g, "E5_Event");
        }
    })))
    .unwrap();
    let drift = drift_of(&b);
    eprintln!("DRIFT|two|{drift}");
    let fields = drift["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 1, "{drift}");
    assert_eq!(
        (
            &fields[0]["field"],
            &fields[0]["models_changed"],
            &fields[0]["layers"]
        ),
        (
            &json!("haunts"),
            &json!(["Place"]),
            &json!(["wren@unsigned", "memory"])
        )
    );
}

/// A field a broader tier added under a field group this tier withholds: when its host no
/// longer allows it, a reader under this tier is told nothing of the field or of the group.
#[test]
fn drift_names_nothing_a_tier_withholds() {
    use scene_world::{full, person, player, G_PERSON, WITHHELD};
    let ont = ontology_file("drift-tier", ONT);
    let mem = fixture::scratch("extend-mem-drift-tier");
    let mut s = open(&drift_setup(
        &ont,
        &mem,
        published_graphs("tier-made", &|_, _| {}),
    ))
    .unwrap();
    write(
        &mut s,
        "extend",
        json!({"into": "person", "at": "secret_notes_group", "name": "Hideout code", "class": "E41", "property": "P87", "type": "text"}),
    );
    write(
        &mut s,
        "remember",
        json!({"facts": [{"about": person(1), "set": {"hideout_code": "HM1"}}]}),
    );
    drop(s);
    let drifted = || {
        published_graphs("tier", &|id, g| {
            if id == G_PERSON {
                republish(g);
                for n in g["nodes"].as_array_mut().unwrap() {
                    if n["alias"] == "secret_notes_group" {
                        n["ontologyclass"] = json!([crm("E5_Event")]);
                    }
                }
            }
        })
    };
    // The full reader is told.
    let s = open(&drift_setup(&ont, &mem, drifted())).expect("attached");
    assert!(
        drift_of(&s)
            .to_string()
            .contains("'hideout_code' hangs from 'secret_notes_group'"),
        "{}",
        drift_of(&s)
    );
    drop(s);
    // The player is not: the memory is read under the tier, and nothing of the field is said.
    match open(&Setup {
        layers: vec![full().0.clone(), player().0.clone()],
        graphs: vec![drifted()],
        ontology: Some(&ont),
        library: None,
        memory: Some(&mem),
    }) {
        Ok(s) => {
            let overview = ok(&s, "overview", json!({}));
            let text = overview["source"].to_string().to_lowercase();
            eprintln!("DRIFT|tier|{}", overview["source"]["schema_drift"]);
            assert!(
                !text.contains("secret") && !text.contains("hideout"),
                "{overview}"
            );
            for word in WITHHELD {
                assert!(!text.contains(word), "'{word}': {overview}");
            }
        }
        // Refusing to attach is tier-safe too, so long as the refusal names nothing withheld.
        Err(e) => {
            eprintln!("DRIFT|tier|not attached|{e}");
            assert!(
                !e.to_lowercase().contains("secret") && !e.to_lowercase().contains("hideout"),
                "{e}"
            );
        }
    }
}
