// SPDX-License-Identifier: AGPL-3.0-or-later
//! Two claims of `docs/design/llm-query-resolution.md` about vocabularies,
//! checked against the real emitter and reader. The tests pin what the code
//! DOES today. Claim (b) described a defect (a concept in two collections lost
//! one of its two positions); it is fixed and the tests now assert the correct
//! behaviour.
//!
//! The vocabulary (SKOS, two collections sharing one concept):
//!
//! ```text
//! Materials: Metals  -> Gold
//! Colours:   Yellow  -> Gold      (the SAME concept)
//!            Blue
//! ```
//!
//! One model with two reference fields, `material` and `colour`:
//!
//! | record | material | colour |
//! |--------|----------|--------|
//! | r1     | Gold     |        |
//! | r2     | Metals   |        |
//! | r3     |          | Yellow |
//! | r4     |          | Gold   |

use std::collections::HashMap;
use std::path::PathBuf;

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::{DuckReader, LabelSource};
use ros_madair_handlers::default_registry;
use ros_madair_query::{ConceptOp, Expr, Measure, Query};
use serde_json::{json, Value};

use crate::trust_fixture;

const BASE: &str = "https://example.org/";
const G: &str = "a1000000-0000-4000-8000-0000000000a0";
const COLL_MATERIALS: &str = "c1000000-0000-4000-8000-000000000001";
const COLL_COLOURS: &str = "c2000000-0000-4000-8000-000000000002";
const METALS: &str = "c0000000-0000-4000-8000-000000000001";
const GOLD: &str = "c0000000-0000-4000-8000-000000000002";
const YELLOW: &str = "c0000000-0000-4000-8000-000000000003";
const BLUE: &str = "c0000000-0000-4000-8000-000000000004";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-vclaims-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ng(n: u8) -> String {
    format!("a1{n}00000-0000-4000-8000-00000000000a")
}
fn nid(n: u8) -> String {
    format!("a1{n}00000-0000-4000-8000-00000000000b")
}
fn rid(n: u8) -> String {
    format!("51000000-0000-4000-8000-0000000000{n:02}")
}

/// Root + `label` (field 0) + `material` (1) + `colour` (2), each its own nodegroup.
fn graph_doc() -> Value {
    let root_id = "a1f00000-0000-4000-8000-0000000000a1";
    let node = |id: String, group: String, alias: &str, dt: &str, collector: bool| {
        json!({"nodeid": id, "nodegroup_id": group, "name": alias, "alias": alias, "datatype": dt,
               "graph_id": G, "istopnode": false, "is_collector": collector, "isrequired": false,
               "issearchable": true, "exportable": false, "sortorder": 0})
    };
    let mut nodes = vec![
        json!({"nodeid": root_id, "name": "Object", "alias": "object",
        "datatype": "semantic", "graph_id": G, "istopnode": true}),
    ];
    let (mut nodegroups, mut edges) = (vec![], vec![]);
    for (n, alias, dt) in [
        (0u8, "label", "string"),
        (1, "material", "reference"),
        (2, "colour", "reference"),
    ] {
        nodes.push(node(
            ng(n),
            ng(n),
            &format!("{alias}_group"),
            "semantic",
            true,
        ));
        nodes.push(node(nid(n), ng(n), alias, dt, false));
        nodegroups
            .push(json!({"nodegroupid": ng(n), "cardinality": "n", "parentnodegroup_id": null}));
        edges.push(
            json!({"edgeid": format!("{alias}-e1"), "domainnode_id": root_id,
                          "rangenode_id": ng(n), "graph_id": G}),
        );
        edges.push(
            json!({"edgeid": format!("{alias}-e2"), "domainnode_id": ng(n),
                          "rangenode_id": nid(n), "graph_id": G}),
        );
    }
    json!({"graph": [{"graphid": G, "name": "Object", "root": nodes[0].clone(),
                      "nodes": nodes, "nodegroups": nodegroups, "edges": edges}]})
}

fn graph() -> StaticGraph {
    let mut g: StaticGraph = serde_json::from_value(graph_doc()["graph"][0].clone()).unwrap();
    g.build_indices();
    g
}

fn skos() -> String {
    let concept = |id: &str, label: &str, rel: &[(&str, &str)]| {
        let rels: String = rel
            .iter()
            .map(|(k, v)| format!("    <skos:{k} rdf:resource=\"{BASE}{v}\"/>\n"))
            .collect();
        format!(
            "  <skos:Concept rdf:about=\"{BASE}{id}\">\n    <skos:prefLabel xml:lang=\"en\">{label}</skos:prefLabel>\n{rels}  </skos:Concept>\n"
        )
    };
    let collection = |id: &str, label: &str, members: &[&str]| {
        let m: String = members
            .iter()
            .map(|c| format!("    <skos:member>\n      <skos:Concept rdf:about=\"{BASE}{c}\"/>\n    </skos:member>\n"))
            .collect();
        format!(
            "  <skos:Collection rdf:about=\"{BASE}{id}\">\n    <skos:prefLabel xml:lang=\"en\">{label}</skos:prefLabel>\n{m}  </skos:Collection>\n"
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
         xmlns:skos=\"http://www.w3.org/2004/02/skos/core#\">\n{}{}{}{}{}{}</rdf:RDF>\n",
        collection(COLL_MATERIALS, "Materials", &[METALS, GOLD]),
        collection(COLL_COLOURS, "Colours", &[YELLOW, GOLD, BLUE]),
        concept(METALS, "Metals", &[("narrower", GOLD)]),
        concept(YELLOW, "Yellow", &[("narrower", GOLD)]),
        concept(GOLD, "Gold", &[("broader", METALS), ("broader", YELLOW)]),
        concept(BLUE, "Blue", &[]),
    )
}

fn resource(n: u8, field: u8, concept: &str) -> Value {
    let id = rid(n);
    let tile = |f: u8, value: Value| {
        json!({"tileid": format!("{f}0{}", &id[2..]), "nodegroup_id": ng(f), "parenttile_id": null,
               "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null,
               "data": {nid(f): value}})
    };
    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": G, "name": id, "legacyid": null,
            "descriptors": {"en": {"name": id, "description": "", "map_popup": ""}}},
           "tiles": [tile(0, json!({"en": {"value": id, "direction": "ltr"}})), tile(field, json!([concept]))]})
}

/// Emit with the real emitter, the SKOS file under `vocabularies/`.
fn emit() -> PathBuf {
    let dir = scratch("in");
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    std::fs::write(
        dir.join("graphs").join(format!("{G}.json")),
        serde_json::to_vec(&graph_doc()).unwrap(),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("vocabularies")).unwrap();
    std::fs::write(dir.join("vocabularies").join("v.xml"), skos()).unwrap();
    let rdir = dir.join("resources").join("object");
    std::fs::create_dir_all(&rdir).unwrap();
    let rs = vec![
        resource(1, 1, GOLD),
        resource(2, 1, METALS),
        resource(3, 2, YELLOW),
        resource(4, 2, GOLD),
    ];
    std::fs::write(
        rdir.join("r.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": rs}})).unwrap(),
    )
    .unwrap();
    let out = scratch("out");
    ros_madair_emit::emit_parquet(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        BASE,
        &default_registry(),
        &HashMap::new(),
    )
    .expect("emit");
    out
}

fn concept(path: &str, op: ConceptOp, value: &str) -> Query {
    Query {
        model: G.into(),
        r#where: Some(Expr::Concept {
            path: path.into(),
            op,
            value: value.into(),
        }),
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}

/// The raw rows of `concept_catalog.parquet`, bypassing the reader.
fn raw_catalogue(head: &std::path::Path) -> Vec<(String, i64, i64, String)> {
    let con = duckdb::Connection::open_in_memory().unwrap();
    let mut stmt = con
        .prepare(&format!(
            "SELECT concept_id, dfs_enter, dfs_leave, label FROM read_parquet('{}') ORDER BY dfs_enter",
            head.join("concept_catalog.parquet").display()
        ))
        .unwrap();
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap();
    rows.map(Result::unwrap).collect()
}

fn run(duck: &DuckReader, path: &str, op: ConceptOp, value: &str) -> Result<Vec<String>, String> {
    duck.resolve_ids(&concept(path, op, value), &graph(), &default_registry())
        .map_err(|e| e.to_string())
}

/// Claim (a): "The compiler does not check membership. A `Concept` filter with
/// a concept from the wrong vocabulary compiles and returns nothing."
///
/// TRUE. `Blue` is a colour and no `material` value; both operators compile
/// and select nothing, with no error or warning to tell that from "no record
/// is blue".
#[test]
fn a_concept_from_the_wrong_vocabulary_compiles_and_returns_nothing() {
    let head = emit();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    assert_eq!(run(&duck, "material", ConceptOp::Is, BLUE), Ok(vec![]));
    assert_eq!(
        run(&duck, "material", ConceptOp::DescendantOrSelfOf, BLUE),
        Ok(vec![])
    );
    // The control: the same concept on its own field's sibling value works.
    assert_eq!(
        run(&duck, "material", ConceptOp::Is, GOLD),
        Ok(vec![rid(1)])
    );
    assert_eq!(
        run(&duck, "colour", ConceptOp::Is, YELLOW),
        Ok(vec![rid(3)])
    );
}

/// Claim (b), as it stood: "A concept that belongs to two collections gets a
/// catalogue row in each. The layered `concepts` view keeps one row per
/// `concept_id`, so one interval is dropped."
///
/// The first sentence is TRUE and stays so (the catalogue is right): `Gold` is
/// written twice, once under Metals and once under Yellow. The second WAS true
/// and changed answers — Gold was a descendant of only one of its two parents.
/// FIXED: the layered view keeps every row of the topmost layer that lists the
/// concept, so a record tagged Gold is found under each parent.
#[test]
fn a_concept_in_two_collections_has_two_catalogue_rows_and_the_layered_view_keeps_both() {
    let head = emit();
    let raw = raw_catalogue(&head);
    let gold: Vec<(i64, i64)> = raw
        .iter()
        .filter(|r| r.0 == GOLD)
        .map(|r| (r.1, r.2))
        .collect();
    assert_eq!(gold.len(), 2, "one catalogue row per collection: {raw:?}");
    let interval = |id: &str| raw.iter().find(|r| r.0 == id).map(|r| (r.1, r.2)).unwrap();
    let within = |outer: (i64, i64)| {
        gold.iter()
            .filter(|g| outer.0 <= g.0 && g.0 <= outer.1)
            .count()
    };
    assert_eq!(
        within(interval(METALS)),
        1,
        "one Gold row lies under Metals"
    );
    assert_eq!(within(interval(YELLOW)), 1, "the other lies under Yellow");

    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let vocabulary = duck.vocabulary().unwrap();
    // The labels view (emitted beside the catalogue) states Gold's parent in
    // EACH collection.
    assert_eq!(vocabulary.source, LabelSource::LabelsView);
    let mut parents: Vec<&str> = vocabulary
        .labels
        .iter()
        .filter(|l| l.concept_id == GOLD)
        .filter_map(|l| l.parent_id.as_deref())
        .collect();
    parents.sort_unstable();
    parents.dedup();
    assert_eq!(parents, [METALS, YELLOW]);
    // And the layered catalogue view agrees: both rows, as written.
    let mut kept: Vec<(i64, i64)> = vocabulary
        .intervals
        .iter()
        .filter(|i| i.concept_id == GOLD)
        .map(|i| (i.dfs_enter, i.dfs_leave))
        .collect();
    kept.sort_unstable();
    let mut written = gold.clone();
    written.sort_unstable();
    assert_eq!(
        kept, written,
        "the layered view keeps EVERY row of the concept"
    );
    assert_eq!(vocabulary.intervals.len(), raw.len());

    // The consequence. r1 is Gold on `material`, r4 is Gold on `colour`; each
    // is found under its field's parent.
    assert_eq!(
        run(&duck, "material", ConceptOp::DescendantOrSelfOf, METALS),
        Ok(vec![rid(1), rid(2)])
    );
    assert_eq!(
        run(&duck, "colour", ConceptOp::DescendantOrSelfOf, YELLOW),
        Ok(vec![rid(3), rid(4)])
    );
    // Hierarchy belongs to the vocabulary, not the field: Gold is below Yellow
    // on `material` too, and below Metals on `colour`.
    assert_eq!(
        run(&duck, "material", ConceptOp::DescendantOrSelfOf, YELLOW),
        Ok(vec![rid(1)])
    );
    assert_eq!(
        run(&duck, "colour", ConceptOp::DescendantOrSelfOf, METALS),
        Ok(vec![rid(4)])
    );
    // Gold itself resolves on both fields.
    assert_eq!(
        run(&duck, "material", ConceptOp::DescendantOrSelfOf, GOLD),
        Ok(vec![rid(1)])
    );
    assert_eq!(
        run(&duck, "colour", ConceptOp::DescendantOrSelfOf, GOLD),
        Ok(vec![rid(4)])
    );
}

/// The same head through the NON-layered opener (`open_with_catalog`), whose
/// `concepts` view is the file as written. Each parent finds its Gold record,
/// and so does `descendant_or_self_of Gold` itself — which used to fail here
/// ("More than one row returned by a subquery": the compiled statement read
/// the concept's interval with a scalar subquery and got two rows). FIXED: the
/// statement joins the concept's rows. The two openers now agree on this head.
#[test]
fn the_unlayered_view_keeps_both_rows_and_agrees_with_the_layered_one() {
    let head = emit();
    let tiles = format!("{}/tiles_*.parquet", head.display());
    let cat = format!("{}/concept_catalog.parquet", head.display());
    let duck = DuckReader::open_with_catalog(&tiles, &cat).unwrap();
    let layered = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let vocabulary = duck.vocabulary().unwrap();
    assert_eq!(
        vocabulary
            .intervals
            .iter()
            .filter(|i| i.concept_id == GOLD)
            .count(),
        2
    );
    assert_eq!(
        vocabulary.intervals,
        layered.vocabulary().unwrap().intervals
    );
    assert_eq!(
        run(&duck, "material", ConceptOp::DescendantOrSelfOf, METALS),
        Ok(vec![rid(1), rid(2)])
    );
    assert_eq!(
        run(&duck, "colour", ConceptOp::DescendantOrSelfOf, YELLOW),
        Ok(vec![rid(3), rid(4)])
    );
    assert_eq!(
        run(&duck, "colour", ConceptOp::DescendantOrSelfOf, GOLD),
        Ok(vec![rid(4)])
    );
    assert_eq!(
        run(&duck, "material", ConceptOp::DescendantOrSelfOf, GOLD),
        Ok(vec![rid(1)])
    );
    for (field, value) in [
        ("material", METALS),
        ("material", YELLOW),
        ("material", GOLD),
        ("colour", METALS),
        ("colour", YELLOW),
        ("colour", GOLD),
        ("colour", BLUE),
    ] {
        assert_eq!(
            run(&duck, field, ConceptOp::DescendantOrSelfOf, value),
            run(&layered, field, ConceptOp::DescendantOrSelfOf, value),
            "{field} / {value}"
        );
    }
}

/// The same head read over HTTP as a layered reader (`open_http_layers`
/// composes its `concepts` view from the same rule as `open_layers`): both
/// Gold rows are kept and each parent finds its Gold record.
/// Needs `python3` and DuckDB's `httpfs` extension:
/// `cargo test --release -p ros-madair-duck --test it vocabulary_claims:: -- --ignored`.
#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_the_layered_view_keeps_both_rows() {
    let head = emit();
    let server = trust_fixture::Server::start(&head);
    let duck = DuckReader::open_http_layers(&[server.url.as_str()]).unwrap();
    let local = DuckReader::open_layers(&[head.as_path()]).unwrap();
    assert_eq!(
        duck.vocabulary().unwrap().intervals,
        local.vocabulary().unwrap().intervals
    );
    assert_eq!(
        duck.vocabulary()
            .unwrap()
            .intervals
            .iter()
            .filter(|i| i.concept_id == GOLD)
            .count(),
        2
    );
    for (field, value, want) in [
        ("material", METALS, vec![rid(1), rid(2)]),
        ("colour", YELLOW, vec![rid(3), rid(4)]),
        ("material", GOLD, vec![rid(1)]),
        ("colour", GOLD, vec![rid(4)]),
        ("material", YELLOW, vec![rid(1)]),
    ] {
        assert_eq!(
            run(&duck, field, ConceptOp::DescendantOrSelfOf, value),
            Ok(want),
            "{field} / {value}"
        );
    }
}
