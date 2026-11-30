// SPDX-License-Identifier: AGPL-3.0-or-later
//! **`concept_labels.parquet`** — the vocabulary detail beside the concept
//! catalogue (collection membership, every label in every language, scope notes).
//!
//! - it is written by default beside `concept_catalog.parquet`, listed in the
//!   manifest, deterministic, and adds nothing but itself (the catalogue and
//!   every other store keep their bytes);
//! - `ROS_MADAIR_EMIT_CONCEPT_LABELS=0` restores the head the emitter wrote
//!   before the file existed (a pinned snapshot id);
//! - it names no concept its head's catalogue does not carry, tiered or not;
//! - which INPUT FORM delivers which kind of label is pinned here, because
//!   most of them deliver less than the source file holds (see
//!   [`what_each_input_form_delivers`]).
//!
//! The tests share process env (`ROS_MADAIR_EMIT_CONCEPT_LABELS`), so every
//! emit serialises on `ENV_LOCK`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use alizarin_core::rdm_cache::RdmCache;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use duckdb::Connection;
use ros_madair_emit::TierFilter;
use ros_madair_handlers::default_registry;
use serde_json::json;
use sha2::{Digest, Sha256};

static ENV_LOCK: Mutex<()> = Mutex::new(());

const GRAPH: &str = "c1000000-0000-4000-8000-000000000001";
const ROOT: &str = "c1000000-0000-4000-8000-000000000002";
const NG: &str = "c1000000-0000-4000-8000-0000000000a1";
const N_MATERIAL: &str = "c1000000-0000-4000-8000-0000000000a2";
const NG_SECRET: &str = "c1000000-0000-4000-8000-0000000000b1";
const N_FINISH: &str = "c1000000-0000-4000-8000-0000000000b2";

// Collections.
const C_MATERIALS: &str = "c2000000-0000-4000-8000-000000000001"; // SKOS XML ConceptScheme
const C_COLOURS: &str = "c2000000-0000-4000-8000-000000000002"; // SkosCollection JSON
const C_PRECIOUS: &str = "c2000000-0000-4000-8000-000000000003"; // SKOS XML Collection
const C_FINISHES: &str = "c2000000-0000-4000-8000-000000000004"; // RdmCollection JSON

// Concepts. GOLD is in all four collections.
const METAL: &str = "c3000000-0000-4000-8000-000000000001";
const GOLD: &str = "c3000000-0000-4000-8000-000000000002";
const SILVER: &str = "c3000000-0000-4000-8000-000000000003";
const STONE: &str = "c3000000-0000-4000-8000-000000000004";
const RED: &str = "c3000000-0000-4000-8000-000000000005";
const CRIMSON: &str = "c3000000-0000-4000-8000-000000000006";
const POLISHED: &str = "c3000000-0000-4000-8000-000000000007";
const SATIN: &str = "c3000000-0000-4000-8000-000000000008";
const BARE: &str = "c3000000-0000-4000-8000-000000000009";

const V_GOLD_EN: &str = "c4000000-0000-4000-8000-000000000002";

/// The snapshot id of [`write_corpus`]`(dir, false)` as emitted at commit
/// cd1a082 — the last commit before `concept_labels.parquet` existed
/// (`ros-madair-emit <input> <out>`, default flags). If
/// [`the_off_switch_restores_the_head_from_before_the_file_existed`] fails, an
/// emit with the labels off no longer writes the bytes it used to.
const SNAPSHOT_BEFORE_CONCEPT_LABELS: &str = "bc751d63b70677b1";

/// sha256 of `concept_catalog.parquet` in that same pre-feature head: the
/// catalogue must not change by a byte, with the labels on or off.
const CATALOGUE_BEFORE_CONCEPT_LABELS: &str =
    "5b58613eec1cfa32f498f86257fd94039533ad89b50f8c51a36aa8bb63a38030";

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rm-clabels-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn uri(id: &str) -> String {
    format!("http://example.org/{id}")
}

/// A SKOS ConceptScheme (metal → {gold, silver}, stone) and, in the same
/// document, a flat SKOS Collection of two of its concepts. Every concept-level
/// `altLabel` / `hiddenLabel` / `scopeNote` here is in the FILE; the tests pin
/// how little of it reaches the emitter.
fn materials_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<rdf:RDF xmlns:skos="http://www.w3.org/2004/02/skos/core#"
         xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
         xmlns:dcterms="http://purl.org/dc/terms/">
  <skos:ConceptScheme rdf:about="{scheme}">
    <dcterms:title>Materials</dcterms:title>
    <skos:prefLabel xml:lang="ga">Ábhair</skos:prefLabel>
    <skos:altLabel xml:lang="en">Substances</skos:altLabel>
    <skos:scopeNote xml:lang="en">What a thing is made of.</skos:scopeNote>
  </skos:ConceptScheme>
  <skos:Concept rdf:about="{metal}">
    <skos:prefLabel xml:lang="en">metal</skos:prefLabel>
    <skos:prefLabel xml:lang="ga">miotal</skos:prefLabel>
    <skos:altLabel xml:lang="en">metallic material</skos:altLabel>
    <skos:hiddenLabel xml:lang="en">metl</skos:hiddenLabel>
    <skos:scopeNote xml:lang="en">Any metallic substance.</skos:scopeNote>
    <skos:inScheme rdf:resource="{scheme}"/>
    <skos:narrower rdf:resource="{gold}"/>
    <skos:narrower rdf:resource="{silver}"/>
  </skos:Concept>
  <skos:Concept rdf:about="{gold}">
    <skos:prefLabel xml:lang="en">{{"id": "{v_gold}", "value": "gold"}}</skos:prefLabel>
    <skos:prefLabel xml:lang="ga">ór</skos:prefLabel>
    <skos:altLabel xml:lang="en">aurum</skos:altLabel>
    <skos:scopeNote xml:lang="en">The yellow precious metal.</skos:scopeNote>
    <skos:inScheme rdf:resource="{scheme}"/>
  </skos:Concept>
  <skos:Concept rdf:about="{silver}">
    <skos:prefLabel xml:lang="en">silver</skos:prefLabel>
    <skos:inScheme rdf:resource="{scheme}"/>
  </skos:Concept>
  <skos:Concept rdf:about="{stone}">
    <skos:prefLabel xml:lang="en">stone</skos:prefLabel>
    <skos:inScheme rdf:resource="{scheme}"/>
  </skos:Concept>
  <skos:Collection rdf:about="{precious}">
    <skos:prefLabel xml:lang="en">Precious metals</skos:prefLabel>
    <skos:prefLabel xml:lang="ga">Miotail lómhara</skos:prefLabel>
    <skos:altLabel xml:lang="en">Noble metals</skos:altLabel>
    <skos:scopeNote xml:lang="en">Metals of high value.</skos:scopeNote>
    <skos:member rdf:resource="{gold}"/>
    <skos:member rdf:resource="{silver}"/>
  </skos:Collection>
</rdf:RDF>
"#,
        scheme = uri(C_MATERIALS),
        precious = uri(C_PRECIOUS),
        metal = uri(METAL),
        gold = uri(GOLD),
        silver = uri(SILVER),
        stone = uri(STONE),
        v_gold = V_GOLD_EN,
    )
}

/// The JSON form alizarin's loader reads (a serialised `SkosCollection`): gold
/// (the SAME concept as in the scheme), red → crimson, and a concept with no
/// label at all. Every label has its own value id, as a real export does: two
/// labels sharing one (an empty one, say) make the CATALOGUE's `value_ids`
/// depend on HashMap order upstream — nothing to do with this file. The `altLabels` / `scopeNotes` / `hiddenLabels` keys on the
/// concepts are not part of that type; they are here to pin that they are dropped.
fn colours_json() -> serde_json::Value {
    json!({
        "id": C_COLOURS,
        "prefLabels": {"en": {"id": "c4000000-0000-4000-8000-000000000101", "value": "Colours"}, "ga": {"id": "c4000000-0000-4000-8000-000000000102", "value": "Dathanna"}},
        "altLabels": {"en": [{"id": "c4000000-0000-4000-8000-000000000103", "value": "Hues"}]},
        "scopeNotes": {"en": {"id": "c4000000-0000-4000-8000-000000000104", "value": "Colour terms."}},
        "concepts": {
            GOLD: {"id": GOLD,
                   "prefLabels": {"en": {"id": V_GOLD_EN, "value": "gold"},
                                  "ga": {"id": "c4000000-0000-4000-8000-000000000105", "value": "ór"}},
                   "altLabels": {"en": ["golden"]},
                   "hiddenLabels": {"en": ["gld"]},
                   "scopeNotes": {"en": "The colour of the metal."},
                   "source": null, "sortOrder": null, "children": null},
            RED: {"id": RED,
                  "prefLabels": {"en": {"id": "c4000000-0000-4000-8000-000000000106", "value": "red"},
                                 "ga": {"id": "c4000000-0000-4000-8000-000000000107", "value": "dearg"},
                                 "ta": {"id": "c4000000-0000-4000-8000-000000000108", "value": "சிவப்பு"}},
                  "source": null, "sortOrder": null,
                  "children": [{"id": CRIMSON,
                                "prefLabels": {"en": {"id": "c4000000-0000-4000-8000-000000000109", "value": "crimson"}},
                                "source": null, "sortOrder": null, "children": null}]},
            BARE: {"id": BARE, "prefLabels": {}, "source": null, "sortOrder": null,
                   "children": null},
        },
    })
}

/// The JSON form of alizarin's `RdmCollection` (`{id, name, concepts: [..]}`, the
/// concepts as `RdmConcept` serialises them). It is the one form whose TYPE has
/// alternative labels and scope notes. Hierarchy is stated by `broader` only, on
/// purpose: the emitter completes the inverse links.
fn finishes_json() -> serde_json::Value {
    json!({
        "id": C_FINISHES,
        "name": "Finishes",
        "concepts": [
            {"id": POLISHED,
             "prefLabel": {"en": "polished", "ga": "snasta"},
             "altLabels": {"en": ["burnished", "buffed"], "ga": ["líofa"]},
             "scopeNote": {"en": "Smoothed to a shine.", "ga": "Snasta go lonrach."}},
            {"id": SATIN,
             "prefLabel": {"en": "satin"},
             "altLabels": {"en": ["semi-matt"]},
             "broader": [POLISHED]},
            {"id": GOLD,
             "prefLabel": {"en": {"id": V_GOLD_EN, "value": "gold"}},
             "altLabels": {"en": ["gilt", "gilded"]},
             "scopeNote": {"en": "A gold-coloured finish."}},
        ],
    })
}

/// One model with two concept fields (`material` in NG, `finish` in NG_SECRET)
/// and two resources. `with_rdm` adds the `RdmCollection`-form JSON — a file the
/// emitter did not load before this feature, so the pinned-id test leaves it out.
fn write_corpus(dir: &Path, with_rdm: bool) {
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    let root = json!({"nodeid": ROOT, "name": "Thing", "alias": "thing", "datatype": "semantic",
                      "graph_id": GRAPH, "istopnode": true});
    let node = |id: &str, ng: &str, alias: &str, coll: &str| {
        json!({"nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias,
               "datatype": "concept", "graph_id": GRAPH, "istopnode": false,
               "is_collector": true, "isrequired": false, "issearchable": true,
               "exportable": false, "sortorder": 0, "config": {"rdmCollection": coll}})
    };
    let graph = json!({"graph": [{
        "graphid": GRAPH, "name": "Thing", "root": root.clone(),
        "nodes": [root, node(N_MATERIAL, NG, "material", C_MATERIALS),
                  node(N_FINISH, NG_SECRET, "finish", C_FINISHES)],
        "nodegroups": [
            {"nodegroupid": NG, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_SECRET, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": N_MATERIAL, "graph_id": GRAPH},
            {"edgeid": "e2", "domainnode_id": ROOT, "rangenode_id": N_FINISH, "graph_id": GRAPH}],
    }]});
    std::fs::write(
        dir.join("graphs").join("thing.json"),
        serde_json::to_vec(&graph).unwrap(),
    )
    .unwrap();

    let resource = |i: usize, name: &str, material: &str| {
        let r = format!("c5000000-0000-4000-8000-{i:012x}");
        json!({
            "resourceinstance": {"resourceinstanceid": r, "graph_id": GRAPH, "name": name,
                "legacyid": null,
                "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
            "tiles": [{"tileid": format!("c6000000-0000-4000-8000-{i:012x}"),
                       "nodegroup_id": NG, "parenttile_id": null, "resourceinstance_id": r,
                       "sortorder": 0, "provisionaledits": null,
                       "data": {N_MATERIAL: material}}],
        })
    };
    let rdir = dir.join("resources").join("thing");
    std::fs::create_dir_all(&rdir).unwrap();
    std::fs::write(
        rdir.join("things.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": [
            resource(1, "Torc", V_GOLD_EN),
            resource(2, "Ring", V_GOLD_EN),
        ]}}))
        .unwrap(),
    )
    .unwrap();

    let cdir = dir.join("reference_data").join("collections");
    std::fs::create_dir_all(&cdir).unwrap();
    std::fs::write(cdir.join("materials.xml"), materials_xml()).unwrap();
    std::fs::write(
        cdir.join("colours.json"),
        serde_json::to_vec_pretty(&colours_json()).unwrap(),
    )
    .unwrap();
    if with_rdm {
        std::fs::write(
            cdir.join("finishes.json"),
            serde_json::to_vec_pretty(&finishes_json()).unwrap(),
        )
        .unwrap();
    }
}

/// Emit with the labels switch set as given (`None` = the default, unset).
fn emit(input: &Path, out: &Path, switch: Option<&str>, tier: Option<&TierFilter>) {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = std::fs::remove_dir_all(out);
    match switch {
        Some(v) => std::env::set_var("ROS_MADAIR_EMIT_CONCEPT_LABELS", v),
        None => std::env::remove_var("ROS_MADAIR_EMIT_CONCEPT_LABELS"),
    }
    let result = ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &HashMap::new(),
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    );
    std::env::remove_var("ROS_MADAIR_EMIT_CONCEPT_LABELS");
    result.expect("emit");
}

fn hash_tree(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            let h = Sha256::digest(std::fs::read(&p).unwrap());
            out.insert(
                p.file_name().unwrap().to_string_lossy().into_owned(),
                format!("{h:x}"),
            );
        }
    }
    out
}

fn manifest(head: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap()
}

fn snapshot_id(head: &Path) -> String {
    manifest(head)["snapshot_id"].as_str().unwrap().to_string()
}

/// One row of the labels file, in file order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    collection: String,
    concept: String,
    lang: String,
    kind: String,
    text: String,
    value_id: Option<String>,
    parent: Option<String>,
    depth: Option<i32>,
}

fn rows(head: &Path) -> Vec<Row> {
    let conn = Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!(
            "SELECT collection_id, concept_id, lang, kind, text, value_id, parent_id, depth \
             FROM read_parquet('{}')",
            head.join("concept_labels.parquet").display()
        ))
        .unwrap();
    st.query_map([], |r| {
        Ok(Row {
            collection: r.get(0)?,
            concept: r.get(1)?,
            lang: r.get(2)?,
            kind: r.get(3)?,
            text: r.get(4)?,
            value_id: r.get(5)?,
            parent: r.get(6)?,
            depth: r.get(7)?,
        })
    })
    .unwrap()
    .map(|x| x.unwrap())
    .collect()
}

/// `(lang, text)` of the rows of one kind for one (collection, concept).
fn of(rows: &[Row], collection: &str, concept: &str, kind: &str) -> Vec<(String, String)> {
    rows.iter()
        .filter(|r| r.collection == collection && r.concept == concept && r.kind == kind)
        .map(|r| (r.lang.clone(), r.text.clone()))
        .collect()
}

fn pairs(xs: &[(&str, &str)]) -> Vec<(String, String)> {
    xs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn catalogue_ids(head: &Path) -> BTreeSet<String> {
    let conn = Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!(
            "SELECT DISTINCT concept_id FROM read_parquet('{}')",
            head.join("concept_catalog.parquet").display()
        ))
        .unwrap();
    st.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}


/// **Which input form delivers what.** The fixture's files hold, per concept,
/// alternative labels, hidden labels and scope notes in all three forms. What
/// reaches `concept_labels.parquet`:
///
/// | form | pref (all languages) | alt | hidden | scope note | collection label |
/// |---|---|---|---|---|---|
/// | SKOS XML `ConceptScheme` | yes | LOST | LOST | LOST | `dcterms:title` as `en` only; its `prefLabel`s LOST |
/// | SKOS XML `Collection` | yes | LOST | LOST | LOST | every language |
/// | `SkosCollection` JSON | yes | LOST | LOST | LOST | every language |
/// | `RdmCollection` JSON | yes | yes | no field | yes | `name` only, no language |
///
/// The losses are upstream of this crate, in alizarin-core 2.0.0-alpha.152:
/// `skos::SkosConcept` has `pref_labels` and nothing else, so neither
/// `parse_skos_to_collections` (which does read the `altLabel` and `scopeNote`
/// triples of a concept into `ParsedData`) nor serde over the JSON can keep
/// them, and `rdm_cache::skos_to_rdm_collection` sets `alt_labels` and
/// `scope_note` to empty maps. No alizarin type has hidden labels, and
/// `skos:hiddenLabel` is not a predicate its parser matches.
#[test]
fn what_each_input_form_delivers() {
    let input = scratch("forms-in");
    write_corpus(&input, true);

    // --- What alizarin hands the emitter, before the emitter does anything. ---
    let skos = alizarin_core::PrebuildLoader::new(&input)
        .unwrap()
        .load_collections("http://example.org/")
        .unwrap();
    let ids: BTreeSet<&str> = skos.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        ids,
        BTreeSet::from([C_MATERIALS, C_COLOURS, C_PRECIOUS]),
        "alizarin's loader rejects the RdmCollection-form file"
    );
    let mut cache = RdmCache::new();
    cache.add_from_skos_collections(&skos);
    for (coll, concept) in [(C_MATERIALS, METAL), (C_MATERIALS, GOLD), (C_COLOURS, GOLD)] {
        let c = cache.lookup_concept(coll, concept).expect("concept loaded");
        assert!(c.alt_labels.is_empty(), "{coll}/{concept}: alt labels do not arrive");
        assert!(c.scope_note.is_empty(), "{coll}/{concept}: scope notes do not arrive");
    }
    // Collection-level alt labels and scope notes DO arrive (and are not emitted:
    // the file has no kind for them).
    let materials = skos.iter().find(|c| c.id == C_MATERIALS).unwrap();
    assert_eq!(materials.alt_labels["en"][0].value, "Substances");
    assert_eq!(materials.scope_notes["en"].value, "What a thing is made of.");
    // A ConceptScheme's label is its dcterms:title, as English; its own
    // skos:prefLabel (here Irish) is not read.
    assert_eq!(
        materials.pref_labels.keys().collect::<Vec<_>>(),
        vec!["en"],
        "the scheme's ga prefLabel does not arrive"
    );

    // --- What the head then carries. ---
    let out = scratch("forms-out");
    emit(&input, &out, None, None);
    let rows = rows(&out);

    // Collections: one row per language that arrived.
    assert_eq!(of(&rows, C_MATERIALS, C_MATERIALS, "collection"), pairs(&[("en", "Materials")]));
    assert_eq!(
        of(&rows, C_PRECIOUS, C_PRECIOUS, "collection"),
        pairs(&[("en", "Precious metals"), ("ga", "Miotail lómhara")])
    );
    assert_eq!(
        of(&rows, C_COLOURS, C_COLOURS, "collection"),
        pairs(&[("en", "Colours"), ("ga", "Dathanna")])
    );
    assert_eq!(of(&rows, C_FINISHES, C_FINISHES, "collection"), pairs(&[("", "Finishes")]));

    // Preferred labels: every language, from every form.
    assert_eq!(of(&rows, C_MATERIALS, METAL, "pref"), pairs(&[("en", "metal"), ("ga", "miotal")]));
    assert_eq!(of(&rows, C_MATERIALS, GOLD, "pref"), pairs(&[("en", "gold"), ("ga", "ór")]));
    assert_eq!(
        of(&rows, C_COLOURS, RED, "pref"),
        pairs(&[("en", "red"), ("ga", "dearg"), ("ta", "சிவப்பு")])
    );
    assert_eq!(of(&rows, C_PRECIOUS, GOLD, "pref"), pairs(&[("en", "gold"), ("ga", "ór")]));
    assert_eq!(
        of(&rows, C_FINISHES, POLISHED, "pref"),
        pairs(&[("en", "polished"), ("ga", "snasta")])
    );

    // Alternative labels and scope notes: the RdmCollection form only.
    assert_eq!(
        of(&rows, C_FINISHES, POLISHED, "alt"),
        pairs(&[("en", "buffed"), ("en", "burnished"), ("ga", "líofa")])
    );
    assert_eq!(
        of(&rows, C_FINISHES, POLISHED, "note"),
        pairs(&[("en", "Smoothed to a shine."), ("ga", "Snasta go lonrach.")])
    );
    assert_eq!(of(&rows, C_FINISHES, GOLD, "alt"), pairs(&[("en", "gilded"), ("en", "gilt")]));
    assert_eq!(of(&rows, C_FINISHES, GOLD, "note"), pairs(&[("en", "A gold-coloured finish.")]));
    for coll in [C_MATERIALS, C_COLOURS, C_PRECIOUS] {
        assert!(
            !rows.iter().any(|r| r.collection == coll && r.kind != "pref" && r.kind != "collection"),
            "{coll}: a SKOS form delivers preferred labels only"
        );
    }
    assert!(!rows.iter().any(|r| r.kind == "hidden"), "no form delivers hidden labels");

    // A concept in several collections has rows under each: membership is a
    // DISTINCT over the two id columns.
    let gold_in: BTreeSet<&str> = rows
        .iter()
        .filter(|r| r.concept == GOLD)
        .map(|r| r.collection.as_str())
        .collect();
    assert_eq!(gold_in, BTreeSet::from([C_MATERIALS, C_COLOURS, C_PRECIOUS, C_FINISHES]));

    // ...and one CATALOGUE row per collection too (four intervals for one id):
    // the catalogue's de-duplication is per collection. What the readers make
    // of that is pinned in ros-madair-duck's `descendant` test.
    let gold_rows: i64 = Connection::open_in_memory()
        .unwrap()
        .query_row(
            &format!(
                "SELECT count(*) FROM read_parquet('{}') WHERE concept_id = '{GOLD}'",
                out.join("concept_catalog.parquet").display()
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(gold_rows, 4);

    // The tree: parent and depth per collection; the pref label's value id.
    let one = |coll: &str, concept: &str| {
        rows.iter()
            .find(|r| r.collection == coll && r.concept == concept)
            .unwrap_or_else(|| panic!("{coll}/{concept} has a row"))
            .clone()
    };
    assert_eq!((one(C_MATERIALS, METAL).parent, one(C_MATERIALS, METAL).depth), (None, Some(0)));
    let gold = one(C_MATERIALS, GOLD);
    assert_eq!((gold.parent.as_deref(), gold.depth), (Some(METAL), Some(1)));
    assert_eq!(gold.value_id.as_deref(), Some(V_GOLD_EN), "what a tile stores");
    assert_eq!(one(C_COLOURS, GOLD).depth, Some(0), "a top concept in Colours");
    assert_eq!(one(C_COLOURS, CRIMSON).parent.as_deref(), Some(RED));
    // The RdmCollection file states `broader` only; the emitter completed the
    // inverse link, so the child is reached.
    let satin = one(C_FINISHES, SATIN);
    assert_eq!((satin.parent.as_deref(), satin.depth), (Some(POLISHED), Some(1)));
    // A concept with no label at all keeps its membership row.
    let bare = one(C_COLOURS, BARE);
    assert_eq!((bare.kind.as_str(), bare.lang.as_str(), bare.text.as_str()), ("pref", "", ""));
    // Collection rows carry no tree.
    let c = one(C_COLOURS, C_COLOURS);
    assert_eq!((c.kind.as_str(), c.parent, c.depth), ("collection", None, None));
}

#[test]
fn schema_sort_and_manifest_listing() {
    let input = scratch("schema-in");
    write_corpus(&input, true);
    let out = scratch("schema-out");
    emit(&input, &out, None, None);
    let file = out.join("concept_labels.parquet");

    let conn = Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!("DESCRIBE SELECT * FROM read_parquet('{}')", file.display()))
        .unwrap();
    let schema: Vec<(String, String)> = st
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .map(|x| x.unwrap())
        .collect();
    assert_eq!(
        schema,
        pairs(&[
            ("concept_id", "VARCHAR"),
            ("collection_id", "VARCHAR"),
            ("lang", "VARCHAR"),
            ("kind", "VARCHAR"),
            ("text", "VARCHAR"),
            ("value_id", "VARCHAR"),
            ("parent_id", "VARCHAR"),
            ("depth", "INTEGER"),
        ])
    );

    // File order: collection, that collection's own label rows, concept, kind
    // (pref, alt, hidden, note), language, text.
    let rows = rows(&out);
    let rank = |k: &str| ["collection", "pref", "alt", "hidden", "note"].iter().position(|x| *x == k);
    let key = |r: &Row| {
        (r.collection.clone(), r.kind != "collection", r.concept.clone(), rank(&r.kind),
         r.lang.clone(), r.text.clone())
    };
    let mut sorted = rows.clone();
    sorted.sort_by_key(key);
    assert_eq!(rows, sorted);
    let keys: HashSet<_> = rows.iter().map(key).collect();
    assert_eq!(keys.len(), rows.len(), "one row per (collection, concept, language, kind, text)");
    assert!(rows.iter().all(|r| rank(&r.kind).is_some()));

    // Listed and hashed in the manifest like any artifact; no version bump.
    let m = manifest(&out);
    assert_eq!(m["format_version"], 7);
    let entry = m["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["path"] == "concept_labels.parquet")
        .expect("listed in the manifest");
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(entry["bytes"], bytes.len() as u64);
    assert_eq!(entry["sha256"].as_str().unwrap(), format!("{:x}", Sha256::digest(&bytes)));
}

#[test]
fn deterministic_and_changes_no_other_file() {
    for with_rdm in [false, true] {
        let input = scratch("det-in");
        write_corpus(&input, with_rdm);
        let (a, b, off) = (scratch("det-a"), scratch("det-b"), scratch("det-off"));
        emit(&input, &a, None, None);
        emit(&input, &b, Some("1"), None);
        emit(&input, &off, Some("0"), None);
        let (ha, hb, hoff) = (hash_tree(&a), hash_tree(&b), hash_tree(&off));
        assert_eq!(ha, hb, "same input, same bytes");
        for (name, hash) in &hoff {
            if name != "manifest.json" {
                assert_eq!(ha.get(name), Some(hash), "{name} must not change with the labels on");
            }
        }
        let added: Vec<&String> = ha.keys().filter(|k| !hoff.contains_key(*k)).collect();
        assert_eq!(added, vec!["concept_labels.parquet"]);
        assert_ne!(snapshot_id(&a), snapshot_id(&off), "the manifest lists one more artifact");
        if !with_rdm {
            assert_eq!(ha["concept_catalog.parquet"], CATALOGUE_BEFORE_CONCEPT_LABELS);
        }
    }
}

#[test]
fn the_off_switch_restores_the_head_from_before_the_file_existed() {
    let input = scratch("off-in");
    write_corpus(&input, false);
    if let Ok(keep) = std::env::var("RM_CLABELS_KEEP_INPUT") {
        // For re-deriving the pinned id with an older emitter binary.
        let _ = std::fs::remove_dir_all(&keep);
        write_corpus(Path::new(&keep), false);
    }
    for off in ["0", "false", "off", "no"] {
        let out = scratch("off-out");
        emit(&input, &out, Some(off), None);
        assert!(!out.join("concept_labels.parquet").exists());
        eprintln!(
            "off={off}: snapshot {} catalogue {}",
            snapshot_id(&out),
            hash_tree(&out)["concept_catalog.parquet"]
        );
        assert_eq!(snapshot_id(&out), SNAPSHOT_BEFORE_CONCEPT_LABELS, "switch = {off:?}");
        assert_eq!(hash_tree(&out)["concept_catalog.parquet"], CATALOGUE_BEFORE_CONCEPT_LABELS);
    }
    let on = scratch("off-on");
    emit(&input, &on, None, None);
    assert!(on.join("concept_labels.parquet").exists(), "written by default");
    assert_ne!(snapshot_id(&on), SNAPSHOT_BEFORE_CONCEPT_LABELS);
}

/// No vocabulary, no catalogue, no labels file.
#[test]
fn no_catalogue_no_labels_file() {
    let input = scratch("novocab-in");
    write_corpus(&input, false);
    std::fs::remove_dir_all(input.join("reference_data")).unwrap();
    let out = scratch("novocab-out");
    emit(&input, &out, None, None);
    assert!(!out.join("concept_catalog.parquet").exists());
    assert!(!out.join("concept_labels.parquet").exists());
}

/// **Tier and absence.** The labels file names exactly the concepts its own
/// head's catalogue carries — and the catalogue of a TIERED head is the whole
/// vocabulary: neither a field cut nor a model cut removes a concept from it.
/// So a tiered head carries the labels (and here the alternative labels and
/// scope notes) of a vocabulary only an excluded field uses. That is the
/// catalogue's existing behaviour, pinned here, not changed.
#[test]
fn labels_follow_the_catalogue_of_a_tiered_head() {
    let input = scratch("tier-in");
    write_corpus(&input, true);
    let labelled = |head: &Path| -> BTreeSet<String> {
        rows(head)
            .into_iter()
            .filter(|r| r.kind != "collection")
            .map(|r| r.concept)
            .collect()
    };

    let full = scratch("tier-full");
    emit(&input, &full, None, None);
    assert_eq!(labelled(&full), catalogue_ids(&full));

    let tiers = [
        TierFilter {
            name: "no-finish".into(),
            exclude_nodegroups: HashSet::from([NG_SECRET.to_string()]),
            exclude_models: HashSet::new(),
            include_resources: None,
        },
        TierFilter {
            name: "no-model".into(),
            exclude_nodegroups: HashSet::new(),
            exclude_models: HashSet::from([GRAPH.to_string()]),
            include_resources: None,
        },
    ];
    for tier in &tiers {
        let out = scratch("tier-out");
        emit(&input, &out, None, Some(tier));
        assert_eq!(
            labelled(&out),
            catalogue_ids(&out),
            "{}: no concept in the labels that is not in this head's catalogue, and none missing",
            tier.name
        );
        // The finding: the cut does not reach the vocabulary.
        assert_eq!(
            hash_tree(&out)["concept_catalog.parquet"],
            hash_tree(&full)["concept_catalog.parquet"],
            "{}: a tiered head carries the untiered catalogue",
            tier.name
        );
        assert_eq!(
            hash_tree(&out)["concept_labels.parquet"],
            hash_tree(&full)["concept_labels.parquet"]
        );
        assert!(
            rows(&out).iter().any(|r| r.collection == C_FINISHES && r.kind == "note"),
            "{}: the excluded field's vocabulary, scope notes included, is in the head",
            tier.name
        );
    }
}

/// A signed head with the file verifies; the file is covered by the signature.
#[test]
fn a_signed_head_covers_the_labels_file() {
    use ros_madair_emit::HeadTrust;
    let input = scratch("sign-in");
    write_corpus(&input, true);
    let out = scratch("sign-out");
    emit(&input, &out, None, None);
    let key = scratch("sign-key").join("signing_ed25519.key");
    ros_madair_emit::sign_head(&out, &key).expect("sign_head");
    assert!(matches!(
        ros_madair_emit::verify_head(&out).unwrap(),
        HeadTrust::Verified { .. }
    ));

    // Alter the file: refused.
    let file = out.join("concept_labels.parquet");
    let original = std::fs::read(&file).unwrap();
    let mut altered = original.clone();
    let mid = altered.len() / 2;
    altered[mid] ^= 0x01;
    std::fs::write(&file, &altered).unwrap();
    assert!(matches!(
        ros_madair_emit::verify_head(&out).unwrap(),
        HeadTrust::Failed { .. }
    ));
    std::fs::write(&file, &original).unwrap();
    assert!(matches!(
        ros_madair_emit::verify_head(&out).unwrap(),
        HeadTrust::Verified { .. }
    ));

    // A labels file dropped into a head whose manifest does not list it: refused.
    let off = scratch("sign-off");
    emit(&input, &off, Some("0"), None);
    ros_madair_emit::sign_head(&off, &key).expect("sign_head");
    assert!(matches!(
        ros_madair_emit::verify_head(&off).unwrap(),
        HeadTrust::Verified { .. }
    ));
    std::fs::write(off.join("concept_labels.parquet"), &original).unwrap();
    assert!(matches!(
        ros_madair_emit::verify_head(&off).unwrap(),
        HeadTrust::Failed { .. }
    ));
}
