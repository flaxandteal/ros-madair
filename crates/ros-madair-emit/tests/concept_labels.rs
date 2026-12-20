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
//! - a TIERED head's catalogue and labels hold only the vocabulary the tier's
//!   remaining fields use (the kept set of the emitter's `tiervocab` module),
//!   with the full vocabulary's DFS numbers; an untiered head is unchanged;
//! - which INPUT FORM delivers which kind of label is pinned here, because
//!   most of them deliver less than the source file holds (see
//!   [`what_each_input_form_delivers`]).
//!
//! The tests share process env (`ROS_MADAIR_EMIT_CONCEPT_LABELS`), so every
//! emit serialises on `ENV_LOCK`.

#[path = "support/skos_fixture.rs"]
mod skos_fixture;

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
const C_FINISHES: &str = "c2000000-0000-4000-8000-000000000004"; // SkosCollection JSON, with alt labels and notes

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
const V_CRIMSON_EN: &str = "c4000000-0000-4000-8000-000000000109";

// The tier corpus ([`write_tier_corpus`]) adds to the above: a second field in
// NG_SECRET that declares the SAME collection as `material`, a concept field
// that declares no collection, a second model whose one field declares its
// collection as `controlledList`, and a collection no field uses.
const N_SECRET_MATERIAL: &str = "c1000000-0000-4000-8000-0000000000b3";
const NG_SHADE: &str = "c1000000-0000-4000-8000-0000000000d1";
const N_SHADE: &str = "c1000000-0000-4000-8000-0000000000d2";
const GRAPH2: &str = "c1000000-0000-4000-8000-000000000011";
const ROOT2: &str = "c1000000-0000-4000-8000-000000000012";
const NG_GLAZE: &str = "c1000000-0000-4000-8000-0000000000e1";
const N_GLAZE: &str = "c1000000-0000-4000-8000-0000000000e2";
const C_GLAZES: &str = "c2000000-0000-4000-8000-000000000005"; // SkosCollection JSON
const C_TOOLS: &str = "c2000000-0000-4000-8000-000000000006"; // SkosCollection JSON, unused
const CELADON: &str = "c3000000-0000-4000-8000-00000000000a";
const TENMOKU: &str = "c3000000-0000-4000-8000-00000000000b";
const ADZE: &str = "c3000000-0000-4000-8000-00000000000c";

/// The snapshot id of [`write_corpus`]`(dir, false)` as emitted at commit
/// cd1a082 — the last commit before `concept_labels.parquet` existed
/// (`ros-madair-emit <input> <out>`, default flags). If
/// [`the_off_switch_restores_the_head_from_before_the_file_existed`] fails, an
/// emit with the labels off no longer writes the bytes it used to.
///
/// Re-pinned at FORMAT_VERSION 8 with alizarin 2.0.0-alpha.153, which moves every
/// snapshot id, so this is NO LONGER the id of that older emitter's head and
/// the pin no longer proves byte-identity with it (its last such value was
/// `"bc751d63b70677b1"`, format 7). Against the format 7 emitter the same input
/// differs in the manifest (`format_version`, the clm handler version), in the
/// `ordered_*.parquet` files (interval columns) and, where SKOS XML states
/// alternative labels or scope notes, in `concept_labels.parquet` (alizarin 153
/// delivers them): checked file by file on the concept-labels corpus when this
/// was taken. What the pin protects now: with the feature off, a later change
/// that moves this output has to be noticed and explained here.
// Re-taken for alizarin 2.0.0-alpha.154 (was `ade894f166c33731`): compared file by file with the head the
// alpha.153 build emitted, every data file is byte-identical; only the manifest's `handlers`
// (the provider version of `alizarin-clm-core`) and the `snapshot_id` made from it differ.
// Re-taken for alizarin 2.0.0-alpha.157 (was `4d313b67a18608cd`): compared file by file with the head the
// alpha.156 build emitted, every data file is byte-identical; only the manifest's `handlers`
// (the provider version of `alizarin-clm-core`) and the `snapshot_id` made from it differ.
// Re-taken for alizarin 2.0.0-alpha.158 (was `4aab472d65f26332`): the manifest's `handlers` (the provider version of
// `alizarin-clm-core`) and the `snapshot_id` made from it moved, as at every alizarin bump. Checked on the Cairn
// world (124 files, with the text index) emitted by the alpha.157 and alpha.158 builds: every file is
// byte-identical bar `manifest.json`, which differs in those two values only. This fixture was not compared.
// Re-taken for the 0.1.0-alpha.35 version bump (was `a2943d797b6ea462`): the manifest's `handlers` also records this
// workspace's own handler crate version, so the id moves at every release. Same check, same corpus: the Cairn
// world emitted by the alpha.34-numbered 157 build and by this one differs in `manifest.json` only (the two
// handler versions and the `snapshot_id`).
const SNAPSHOT_BEFORE_CONCEPT_LABELS: &str = "c0dc921fdf57686f";

/// sha256 of `concept_catalog.parquet` in that same pre-feature head: the
/// catalogue must not change by a byte, with the labels on or off.
const CATALOGUE_BEFORE_CONCEPT_LABELS: &str =
    "5b58613eec1cfa32f498f86257fd94039533ad89b50f8c51a36aa8bb63a38030";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-clabels-{tag}-{}-{n}", std::process::id()));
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
/// depend on HashMap order upstream — nothing to do with this file.
///
/// Up to alizarin 2.0.0-alpha.152 the concepts here also carried `altLabels` /
/// `hiddenLabels` / `scopeNotes` keys in made-up shapes (`{"en": ["golden"]}`,
/// `{"en": "…"}`), to pin that an unknown key was dropped. From alpha.153 those
/// are real fields of `SkosConcept` (`{lang: [{id, value}]}`), and a file
/// carrying them in another shape is REJECTED WHOLE ("not a valid
/// SkosCollection"), taking the collection with it. They were removed so the
/// file is the valid `SkosCollection` it claims to be.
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
                   "source": null, "sortOrder": null, "children": null},
            RED: {"id": RED,
                  "prefLabels": {"en": {"id": "c4000000-0000-4000-8000-000000000106", "value": "red"},
                                 "ga": {"id": "c4000000-0000-4000-8000-000000000107", "value": "dearg"},
                                 "ta": {"id": "c4000000-0000-4000-8000-000000000108", "value": "சிவப்பு"}},
                  "source": null, "sortOrder": null,
                  "children": [{"id": CRIMSON,
                                "prefLabels": {"en": {"id": V_CRIMSON_EN, "value": "crimson"}},
                                "source": null, "sortOrder": null, "children": null}]},
            BARE: {"id": BARE, "prefLabels": {}, "source": null, "sortOrder": null,
                   "children": null},
        },
    })
}

/// Finishes, stated FLAT (`{id, name, concepts: [..]}` with `broader` links):
/// alizarin's `RdmCollection` JSON form, which the emitter read with a loader of
/// its own until that was retired. [`finishes_json`] is what the corpus holds:
/// the same collection as `SkosCollection` JSON (`skos_fixture`), with the
/// alternative labels and scope notes as `{lang: [{id, value}]}` and the
/// hierarchy nested.
fn finishes_flat() -> serde_json::Value {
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

fn finishes_json() -> serde_json::Value {
    skos_fixture::skos_collection(&finishes_flat())
}

/// One model with two concept fields (`material` in NG, `finish` in NG_SECRET)
/// and two resources. `with_rdm` adds Finishes — the collection that carries
/// alternative labels and scope notes in JSON (once in the `RdmCollection` form,
/// hence the name), which the pinned-id test leaves out.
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

/// Two more collections with alternative labels and scope notes, stated flat
/// and written as `SkosCollection` JSON like Finishes: Glazes, used only by the
/// second model's field, and Tools, used by no field at all.
fn glazes_json() -> serde_json::Value {
    skos_fixture::skos_collection(&json!({
        "id": C_GLAZES,
        "name": "Glazes",
        "concepts": [
            {"id": CELADON,
             "prefLabel": {"en": "celadon"},
             "altLabels": {"en": ["greenware"]},
             "scopeNote": {"en": "Jade-green stoneware glaze."}},
            {"id": TENMOKU,
             "prefLabel": {"en": "tenmoku"},
             "broader": [CELADON]},
        ],
    }))
}

fn tools_json() -> serde_json::Value {
    skos_fixture::skos_collection(&json!({
        "id": C_TOOLS,
        "name": "Toolkit",
        "concepts": [
            {"id": ADZE,
             "prefLabel": {"en": "adze"},
             "altLabels": {"en": ["chisel-axe"]},
             "scopeNote": {"en": "Woodworking blade."}},
        ],
    }))
}

/// [`write_corpus`]`(dir, true)` extended for the tier tests. Same vocabulary
/// files plus Glazes and Tools; the model and the records are replaced:
///
/// | model  | field             | nodegroup  | declares                      |
/// |--------|-------------------|------------|-------------------------------|
/// | Thing  | `material`        | NG         | `rdmCollection` = Materials   |
/// | Thing  | `finish`          | NG_SECRET  | `rdmCollection` = Finishes    |
/// | Thing  | `secret_material` | NG_SECRET  | `rdmCollection` = Materials   |
/// | Thing  | `shade`           | NG_SHADE   | nothing                       |
/// | Vessel | `glaze`           | NG_GLAZE   | `controlledList` = Glazes     |
///
/// | record        | material | shade   | finish   | secret_material | glaze   |
/// |---------------|----------|---------|----------|-----------------|---------|
/// | Torc (Thing)  | stone    | crimson | polished | gold            |         |
/// | Ring (Thing)  | silver   |         | satin    |                 |         |
/// | Bowl (Vessel) |          |         |          |                 | celadon |
///
/// Gold is in Materials, Colours, Precious and Finishes, and occurs ONLY in the
/// NG_SECRET tile; silver is in Materials and Precious; no field uses Precious,
/// Colours (declared by none; `shade` holds its values) or Tools.
fn write_tier_corpus(dir: &Path) {
    write_corpus(dir, true);
    let node = |graph: &str,
                id: &str,
                ng: &str,
                alias: &str,
                datatype: &str,
                config: serde_json::Value| {
        json!({"nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias,
               "datatype": datatype, "graph_id": graph, "istopnode": false,
               "is_collector": true, "isrequired": false, "issearchable": true,
               "exportable": false, "sortorder": 0, "config": config})
    };
    let root = json!({"nodeid": ROOT, "name": "Thing", "alias": "thing", "datatype": "semantic",
                      "graph_id": GRAPH, "istopnode": true});
    let thing = json!({"graph": [{
        "graphid": GRAPH, "name": "Thing", "root": root.clone(),
        "nodes": [root,
                  node(GRAPH, N_MATERIAL, NG, "material", "concept", json!({"rdmCollection": C_MATERIALS})),
                  node(GRAPH, N_FINISH, NG_SECRET, "finish", "concept", json!({"rdmCollection": C_FINISHES})),
                  node(GRAPH, N_SECRET_MATERIAL, NG_SECRET, "secret_material", "concept",
                       json!({"rdmCollection": C_MATERIALS})),
                  node(GRAPH, N_SHADE, NG_SHADE, "shade", "concept", json!({}))],
        "nodegroups": [
            {"nodegroupid": NG, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_SECRET, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_SHADE, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": N_MATERIAL, "graph_id": GRAPH},
            {"edgeid": "e2", "domainnode_id": ROOT, "rangenode_id": N_FINISH, "graph_id": GRAPH},
            {"edgeid": "e3", "domainnode_id": N_FINISH, "rangenode_id": N_SECRET_MATERIAL, "graph_id": GRAPH},
            {"edgeid": "e4", "domainnode_id": ROOT, "rangenode_id": N_SHADE, "graph_id": GRAPH}],
    }]});
    std::fs::write(
        dir.join("graphs").join("thing.json"),
        serde_json::to_vec(&thing).unwrap(),
    )
    .unwrap();
    let root2 = json!({"nodeid": ROOT2, "name": "Vessel", "alias": "vessel", "datatype": "semantic",
                       "graph_id": GRAPH2, "istopnode": true});
    let vessel = json!({"graph": [{
        "graphid": GRAPH2, "name": "Vessel", "root": root2.clone(),
        "nodes": [root2,
                  node(GRAPH2, N_GLAZE, NG_GLAZE, "glaze", "reference", json!({"controlledList": C_GLAZES}))],
        "nodegroups": [
            {"nodegroupid": NG_GLAZE, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT2, "rangenode_id": N_GLAZE, "graph_id": GRAPH2}],
    }]});
    std::fs::write(
        dir.join("graphs").join("vessel.json"),
        serde_json::to_vec(&vessel).unwrap(),
    )
    .unwrap();

    let resource = |graph: &str, i: usize, name: &str, tiles: &[(&str, serde_json::Value)]| {
        let r = format!("c5000000-0000-4000-8000-{i:012x}");
        let tiles: Vec<serde_json::Value> = tiles
            .iter()
            .enumerate()
            .map(|(k, (ng, data))| {
                json!({"tileid": format!("c6000000-0000-4000-8000-{:012x}", i * 16 + k),
                       "nodegroup_id": ng, "parenttile_id": null, "resourceinstance_id": r,
                       "sortorder": 0, "provisionaledits": null, "data": data})
            })
            .collect();
        json!({
            "resourceinstance": {"resourceinstanceid": r, "graph_id": graph, "name": name,
                "legacyid": null,
                "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
            "tiles": tiles,
        })
    };
    let rdir = dir.join("resources").join("thing");
    std::fs::write(
        rdir.join("things.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": [
            resource(GRAPH, 1, "Torc", &[
                (NG, json!({N_MATERIAL: STONE})),
                (NG_SHADE, json!({N_SHADE: V_CRIMSON_EN})),
                (NG_SECRET, json!({N_FINISH: POLISHED, N_SECRET_MATERIAL: V_GOLD_EN})),
            ]),
            resource(GRAPH, 2, "Ring", &[
                (NG, json!({N_MATERIAL: SILVER})),
                (NG_SECRET, json!({N_FINISH: SATIN})),
            ]),
        ]}}))
        .unwrap(),
    )
    .unwrap();
    let vdir = dir.join("resources").join("vessel");
    std::fs::create_dir_all(&vdir).unwrap();
    std::fs::write(
        vdir.join("vessels.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": [
            resource(GRAPH2, 3, "Bowl", &[(NG_GLAZE, json!({N_GLAZE: [CELADON]}))]),
        ]}}))
        .unwrap(),
    )
    .unwrap();

    let cdir = dir.join("reference_data").join("collections");
    std::fs::write(
        cdir.join("glazes.json"),
        serde_json::to_vec_pretty(&glazes_json()).unwrap(),
    )
    .unwrap();
    std::fs::write(
        cdir.join("tools.json"),
        serde_json::to_vec_pretty(&tools_json()).unwrap(),
    )
    .unwrap();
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
    xs.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// **Which input form delivers what.** The fixture's files hold, per concept,
/// alternative labels, hidden labels and scope notes in all three forms. What
/// reaches `concept_labels.parquet`:
///
/// | form | pref (all languages) | alt | hidden | scope note | collection label |
/// |---|---|---|---|---|---|
/// | SKOS XML `ConceptScheme` | yes | yes | LOST | first per language | `dcterms:title` as `en` only; its `prefLabel`s LOST |
/// | SKOS XML `Collection` | yes | yes | LOST | first per language | every language |
/// | `SkosCollection` JSON | yes | yes | LOST | first per language | every language |
/// | `RdmCollection` JSON | REFUSED: the emit fails, naming the file and the collection |
///
/// All three forms go through alizarin's SKOS loading: `skos::SkosConcept`
/// carries `alt_labels`, `hidden_labels` and `scope_notes` (from 2.0.0-alpha.153),
/// and `rdm_cache::skos_to_rdm_collection` passes the alternative labels and the
/// FIRST scope note per language on to `RdmConcept`, which is what this crate's
/// labels emitter writes out. Hidden labels stop there: `RdmConcept` has no
/// field for them, so they are parsed and then dropped, from every form. (They
/// never did arrive: the `RdmCollection` JSON form this crate once read with a
/// loader of its own had no field for them either.)
#[test]
fn what_each_input_form_delivers() {
    let input = scratch("forms-in");
    write_corpus(&input, true);
    // Finishes again, with a hidden label and a second scope note in one
    // language on `polished`: what the JSON form can state and the head drops.
    let mut finishes = finishes_json();
    finishes["concepts"][POLISHED]["hiddenLabels"] =
        json!({"en": [{"id": "c4000000-0000-4000-8000-000000000201", "value": "pollished"}]});
    finishes["concepts"][POLISHED]["scopeNotes"]["en"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "", "value": "A second note."}));
    std::fs::write(
        input
            .join("reference_data")
            .join("collections")
            .join("finishes.json"),
        serde_json::to_vec_pretty(&finishes).unwrap(),
    )
    .unwrap();

    // --- What alizarin hands the emitter, before the emitter does anything. ---
    let skos = alizarin_core::PrebuildLoader::new(&input)
        .unwrap()
        .load_collections("http://example.org/")
        .unwrap();
    let ids: BTreeSet<&str> = skos.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        ids,
        BTreeSet::from([C_MATERIALS, C_COLOURS, C_PRECIOUS, C_FINISHES]),
        "every collection arrives through alizarin's loader"
    );
    // alizarin holds the hidden label and both notes on the SkosConcept...
    let polished = &skos.iter().find(|c| c.id == C_FINISHES).unwrap().concepts[POLISHED];
    assert_eq!(polished.hidden_labels["en"][0].value, "pollished");
    assert_eq!(polished.scope_notes["en"].len(), 2);
    let mut cache = RdmCache::new();
    cache.add_from_skos_collections(&skos);
    // From alizarin 153 a SKOS XML concept's alternative labels and scope note arrive.
    let gold = cache
        .lookup_concept(C_MATERIALS, GOLD)
        .expect("concept loaded");
    assert_eq!(gold.alt_labels["en"], vec!["aurum".to_string()]);
    assert_eq!(gold.scope_note["en"], "The yellow precious metal.");
    let metal = cache
        .lookup_concept(C_MATERIALS, METAL)
        .expect("concept loaded");
    assert_eq!(
        metal.alt_labels["en"],
        vec!["metallic material".to_string()]
    );
    // The Colours fixture states none.
    let c = cache
        .lookup_concept(C_COLOURS, GOLD)
        .expect("concept loaded");
    assert!(c.alt_labels.is_empty() && c.scope_note.is_empty());
    // ...and the cache keeps the alternative labels and ONE note per language.
    let p = cache
        .lookup_concept(C_FINISHES, POLISHED)
        .expect("concept loaded");
    assert_eq!(p.scope_note["en"], "Smoothed to a shine.");
    // Collection-level alt labels and scope notes DO arrive (and are not emitted:
    // the file has no kind for them).
    let materials = skos.iter().find(|c| c.id == C_MATERIALS).unwrap();
    assert_eq!(materials.alt_labels["en"][0].value, "Substances");
    assert_eq!(
        materials.scope_notes["en"].value,
        "What a thing is made of."
    );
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
    assert_eq!(
        of(&rows, C_MATERIALS, C_MATERIALS, "collection"),
        pairs(&[("en", "Materials")])
    );
    assert_eq!(
        of(&rows, C_PRECIOUS, C_PRECIOUS, "collection"),
        pairs(&[("en", "Precious metals"), ("ga", "Miotail lómhara")])
    );
    assert_eq!(
        of(&rows, C_COLOURS, C_COLOURS, "collection"),
        pairs(&[("en", "Colours"), ("ga", "Dathanna")])
    );
    // A SkosCollection's label always has a language (the retired RdmCollection
    // form had a bare `name`, which was written with an empty language).
    assert_eq!(
        of(&rows, C_FINISHES, C_FINISHES, "collection"),
        pairs(&[("en", "Finishes")])
    );

    // Preferred labels: every language, from every form.
    assert_eq!(
        of(&rows, C_MATERIALS, METAL, "pref"),
        pairs(&[("en", "metal"), ("ga", "miotal")])
    );
    assert_eq!(
        of(&rows, C_MATERIALS, GOLD, "pref"),
        pairs(&[("en", "gold"), ("ga", "ór")])
    );
    assert_eq!(
        of(&rows, C_COLOURS, RED, "pref"),
        pairs(&[("en", "red"), ("ga", "dearg"), ("ta", "சிவப்பு")])
    );
    assert_eq!(
        of(&rows, C_PRECIOUS, GOLD, "pref"),
        pairs(&[("en", "gold"), ("ga", "ór")])
    );
    assert_eq!(
        of(&rows, C_FINISHES, POLISHED, "pref"),
        pairs(&[("en", "polished"), ("ga", "snasta")])
    );

    // Alternative labels and scope notes: from SkosCollection JSON and from the
    // SKOS XML forms alike.
    assert_eq!(
        of(&rows, C_FINISHES, POLISHED, "alt"),
        pairs(&[("en", "buffed"), ("en", "burnished"), ("ga", "líofa")])
    );
    assert_eq!(
        of(&rows, C_FINISHES, POLISHED, "note"),
        pairs(&[("en", "Smoothed to a shine."), ("ga", "Snasta go lonrach.")])
    );
    assert_eq!(
        of(&rows, C_FINISHES, GOLD, "alt"),
        pairs(&[("en", "gilded"), ("en", "gilt")])
    );
    assert_eq!(
        of(&rows, C_FINISHES, GOLD, "note"),
        pairs(&[("en", "A gold-coloured finish.")])
    );
    assert_eq!(
        of(&rows, C_MATERIALS, GOLD, "alt"),
        pairs(&[("en", "aurum")])
    );
    assert_eq!(
        of(&rows, C_MATERIALS, GOLD, "note"),
        pairs(&[("en", "The yellow precious metal.")])
    );
    assert_eq!(
        of(&rows, C_MATERIALS, METAL, "alt"),
        pairs(&[("en", "metallic material")])
    );
    assert_eq!(
        of(&rows, C_MATERIALS, METAL, "note"),
        pairs(&[("en", "Any metallic substance.")])
    );
    // The same concept reached through the XML Collection carries them too.
    assert_eq!(
        of(&rows, C_PRECIOUS, GOLD, "alt"),
        pairs(&[("en", "aurum")])
    );
    assert_eq!(
        of(&rows, C_PRECIOUS, GOLD, "note"),
        pairs(&[("en", "The yellow precious metal.")])
    );
    assert!(
        !rows
            .iter()
            .any(|r| r.collection == C_COLOURS && r.kind != "pref" && r.kind != "collection"),
        "the Colours fixture states preferred labels only"
    );
    // What does NOT arrive, from any form: hidden labels (XML `metl`, JSON
    // `pollished`) and a second scope note in one language.
    assert!(
        !rows.iter().any(|r| r.kind == "hidden"),
        "no form delivers hidden labels"
    );
    assert!(!rows
        .iter()
        .any(|r| r.text == "metl" || r.text == "pollished"));
    assert!(!rows.iter().any(|r| r.text == "A second note."));

    // A concept in several collections has rows under each: membership is a
    // DISTINCT over the two id columns.
    let gold_in: BTreeSet<&str> = rows
        .iter()
        .filter(|r| r.concept == GOLD)
        .map(|r| r.collection.as_str())
        .collect();
    assert_eq!(
        gold_in,
        BTreeSet::from([C_MATERIALS, C_COLOURS, C_PRECIOUS, C_FINISHES])
    );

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
    assert_eq!(
        (
            one(C_MATERIALS, METAL).parent,
            one(C_MATERIALS, METAL).depth
        ),
        (None, Some(0))
    );
    let gold = one(C_MATERIALS, GOLD);
    assert_eq!((gold.parent.as_deref(), gold.depth), (Some(METAL), Some(1)));
    assert_eq!(
        gold.value_id.as_deref(),
        Some(V_GOLD_EN),
        "what a tile stores"
    );
    assert_eq!(
        one(C_COLOURS, GOLD).depth,
        Some(0),
        "a top concept in Colours"
    );
    assert_eq!(one(C_COLOURS, CRIMSON).parent.as_deref(), Some(RED));
    // Finishes nests satin under polished.
    let satin = one(C_FINISHES, SATIN);
    assert_eq!(
        (satin.parent.as_deref(), satin.depth),
        (Some(POLISHED), Some(1))
    );
    // A concept with no label at all keeps its membership row.
    let bare = one(C_COLOURS, BARE);
    assert_eq!(
        (bare.kind.as_str(), bare.lang.as_str(), bare.text.as_str()),
        ("pref", "", "")
    );
    // Collection rows carry no tree.
    let c = one(C_COLOURS, C_COLOURS);
    assert_eq!(
        (c.kind.as_str(), c.parent, c.depth),
        ("collection", None, None)
    );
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
        .prepare(&format!(
            "DESCRIBE SELECT * FROM read_parquet('{}')",
            file.display()
        ))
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
    let rank = |k: &str| {
        ["collection", "pref", "alt", "hidden", "note"]
            .iter()
            .position(|x| *x == k)
    };
    let key = |r: &Row| {
        (
            r.collection.clone(),
            r.kind != "collection",
            r.concept.clone(),
            rank(&r.kind),
            r.lang.clone(),
            r.text.clone(),
        )
    };
    let mut sorted = rows.clone();
    sorted.sort_by_key(key);
    assert_eq!(rows, sorted);
    let keys: HashSet<_> = rows.iter().map(key).collect();
    assert_eq!(
        keys.len(),
        rows.len(),
        "one row per (collection, concept, language, kind, text)"
    );
    assert!(rows.iter().all(|r| rank(&r.kind).is_some()));

    // Listed and hashed in the manifest like any artifact; no version bump.
    let m = manifest(&out);
    assert_eq!(m["format_version"], 8);
    let entry = m["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["path"] == "concept_labels.parquet")
        .expect("listed in the manifest");
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(entry["bytes"], bytes.len() as u64);
    assert_eq!(
        entry["sha256"].as_str().unwrap(),
        format!("{:x}", Sha256::digest(&bytes))
    );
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
                assert_eq!(
                    ha.get(name),
                    Some(hash),
                    "{name} must not change with the labels on"
                );
            }
        }
        let added: Vec<&String> = ha.keys().filter(|k| !hoff.contains_key(*k)).collect();
        assert_eq!(added, vec!["concept_labels.parquet"]);
        assert_ne!(
            snapshot_id(&a),
            snapshot_id(&off),
            "the manifest lists one more artifact"
        );
        if !with_rdm {
            assert_eq!(
                ha["concept_catalog.parquet"],
                CATALOGUE_BEFORE_CONCEPT_LABELS
            );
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
        assert_eq!(
            snapshot_id(&out),
            SNAPSHOT_BEFORE_CONCEPT_LABELS,
            "switch = {off:?}"
        );
        assert_eq!(
            hash_tree(&out)["concept_catalog.parquet"],
            CATALOGUE_BEFORE_CONCEPT_LABELS
        );
    }
    let on = scratch("off-on");
    emit(&input, &on, None, None);
    assert!(
        on.join("concept_labels.parquet").exists(),
        "written by default"
    );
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

// ---------------------------------------------------------------------------
// The tier cut of the vocabulary
// ---------------------------------------------------------------------------

/// The snapshot id of [`write_tier_corpus`] emitted UNTIERED (default flags,
/// labels on) by the emitter at commit b3b2ba5 — the last commit before a tier
/// cut the vocabulary. The cut must not change an untiered head by a byte.
///
/// Re-pinned at FORMAT_VERSION 8 with alizarin 2.0.0-alpha.153, which moves every
/// snapshot id, so this is NO LONGER the id of that older emitter's head and
/// the pin no longer proves byte-identity with it (its last such value was
/// `"34f45c5955daf097"`, format 7). Against the format 7 emitter the same input
/// differs in the manifest (`format_version`, the clm handler version), in the
/// `ordered_*.parquet` files (interval columns) and, where SKOS XML states
/// alternative labels or scope notes, in `concept_labels.parquet` (alizarin 153
/// delivers them): checked file by file on the concept-labels corpus when this
/// was taken. What the pin protects now: with the feature off, a later change
/// that moves this output has to be noticed and explained here.
///
/// Re-pinned again when the emitter's own `RdmCollection` JSON loader was
/// retired and Finishes / Glazes / Tools became `SkosCollection` JSON (last
/// value with that loader: `"f25d42fc1fd4b80b"`). Checked file by file against
/// the old loader's head of the same vocabulary: every file is byte-identical
/// except `concept_labels.parquet` (and so the manifest), where exactly three
/// rows differ — the `collection` rows of those three collections, whose
/// language is now `en` where the old form's bare `name` gave an empty one.
// Re-taken for alizarin 2.0.0-alpha.154 (was `7be602b35ccccb67`): compared file by file with the head the
// alpha.153 build emitted, every data file is byte-identical; only the manifest's `handlers`
// (the provider version of `alizarin-clm-core`) and the `snapshot_id` made from it differ.
// Re-taken for alizarin 2.0.0-alpha.157 (was `ffd9d3b40a91ce62`): compared file by file with the head the
// alpha.156 build emitted, every data file is byte-identical; only the manifest's `handlers`
// (the provider version of `alizarin-clm-core`) and the `snapshot_id` made from it differ.
// Re-taken for alizarin 2.0.0-alpha.158 (was `de460fb29bb64a01`): the manifest's `handlers` (the provider version of
// `alizarin-clm-core`) and the `snapshot_id` made from it moved, as at every alizarin bump. Checked on the Cairn
// world (124 files, with the text index) emitted by the alpha.157 and alpha.158 builds: every file is
// byte-identical bar `manifest.json`, which differs in those two values only. This fixture was not compared.
// Re-taken for the 0.1.0-alpha.35 version bump (was `837eae14007e57c3`): the manifest's `handlers` also records this
// workspace's own handler crate version, so the id moves at every release. Same check, same corpus: the Cairn
// world emitted by the alpha.34-numbered 157 build and by this one differs in `manifest.json` only (the two
// handler versions and the `snapshot_id`).
const SNAPSHOT_UNTIERED_BEFORE_TIER_VOCABULARY: &str = "3250964860a9e5a7";

fn tier(name: &str, ngs: &[&str], models: &[&str], include: Option<&[&str]>) -> TierFilter {
    TierFilter {
        name: name.into(),
        exclude_nodegroups: ngs.iter().map(|s| s.to_string()).collect(),
        exclude_models: models.iter().map(|s| s.to_string()).collect(),
        include_resources: include.map(|xs| xs.iter().map(|s| s.to_string()).collect()),
    }
}

/// The `(collection, concept)` pairs the labels file states, and the
/// collections that have their own `kind = 'collection'` row.
fn labelled(head: &Path) -> (BTreeSet<(String, String)>, BTreeSet<String>) {
    let rows = rows(head);
    (
        rows.iter()
            .filter(|r| r.kind != "collection")
            .map(|r| (r.collection.clone(), r.concept.clone()))
            .collect(),
        rows.iter()
            .filter(|r| r.kind == "collection")
            .map(|r| r.collection.clone())
            .collect(),
    )
}

fn pair_set(xs: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    xs.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

/// The catalogue as written: `(concept, dfs_enter, dfs_leave, label, value_ids)`.
type CatRow = (String, i64, i64, String, Vec<String>);
fn catalogue(head: &Path) -> Vec<CatRow> {
    let conn = Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!(
            "SELECT concept_id, dfs_enter, dfs_leave, label, \
                    array_to_string(value_ids, ',') \
             FROM read_parquet('{}') ORDER BY dfs_enter",
            head.join("concept_catalog.parquet").display()
        ))
        .unwrap();
    st.query_map([], |r| {
        let ids: String = r.get(4)?;
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            ids.split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
        ))
    })
    .unwrap()
    .map(|x| x.unwrap())
    .collect()
}

fn files_of(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_of(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// The files of a head (every file, recursively) whose RAW BYTES contain
/// `token`, plus the Parquet files in which some row, decoded and cast to text,
/// contains it (`<name> (decoded)`) — the second because a compressed page need
/// not hold a string literally.
fn files_containing(head: &Path, token: &str) -> BTreeSet<String> {
    let mut files = Vec::new();
    files_of(head, &mut files);
    let conn = Connection::open_in_memory().unwrap();
    let mut hits = BTreeSet::new();
    for f in files {
        let name = f.strip_prefix(head).unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&f).unwrap();
        if bytes.windows(token.len()).any(|w| w == token.as_bytes()) {
            hits.insert(name.clone());
        }
        if name.ends_with(".parquet") {
            let n: i64 = conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM read_parquet('{}') t \
                         WHERE contains(CAST(t AS VARCHAR), '{}')",
                        f.display(),
                        token.replace('\'', "''")
                    ),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            if n > 0 {
                hits.insert(format!("{name} (decoded)"));
            }
        }
    }
    hits
}

/// Every token is in the FULL head (the control: the probe can see it) and in
/// NO file of the tiered head, raw bytes or decoded rows. Returns the tokens
/// the control found in the full head's RAW bytes. That is the preferred
/// labels and the ids only: `concept_catalog.parquet` is uncompressed, but
/// alternative labels and scope notes exist nowhere except the zstd-compressed
/// `concept_labels.parquet`, whose raw bytes show no string even in the full
/// head. For those the decoded probe is the test; the raw one proves nothing.
fn assert_absent(full: &Path, tiered: &Path, tier: &str, tokens: &[&str]) -> BTreeSet<String> {
    let mut raw = BTreeSet::new();
    for token in tokens {
        let control = files_containing(full, token);
        assert!(
            !control.is_empty(),
            "control: {token:?} must be in the untiered head"
        );
        if control.iter().any(|f| !f.ends_with("(decoded)")) {
            raw.insert(token.to_string());
        }
        let hits = files_containing(tiered, token);
        assert!(
            hits.is_empty(),
            "{tier}: {token:?} is in the tiered head: {hits:?}"
        );
    }
    raw
}

fn assert_raw_control(raw: &BTreeSet<String>, tokens: &[&str]) {
    for t in tokens {
        assert!(
            raw.contains(*t),
            "control: the raw-byte probe sees {t:?} in the untiered head (it sees {raw:?})"
        );
    }
}

/// What every tiered head must satisfy against the full head of the same
/// input: the labels follow the catalogue, and the catalogue is a SUBSET of
/// the full one with the same intervals (not renumbered) and no new value id.
fn check_against_full(full: &Path, tiered: &Path, name: &str, want: &BTreeSet<(String, String)>) {
    let (pairs, collections) = labelled(tiered);
    assert_eq!(&pairs, want, "{name}: the (collection, concept) pairs kept");
    assert_eq!(
        collections,
        want.iter().map(|(c, _)| c.clone()).collect(),
        "{name}: a collection's own row exactly when it has a kept concept"
    );
    let cat = catalogue(tiered);
    assert_eq!(
        cat.len(),
        want.len(),
        "{name}: one catalogue row per kept pair"
    );
    assert_eq!(
        cat.iter().map(|r| r.0.clone()).collect::<BTreeSet<_>>(),
        want.iter().map(|(_, c)| c.clone()).collect(),
        "{name}: the catalogue's concepts are the labelled ones"
    );
    let full_cat = catalogue(full);
    for row in &cat {
        let same = full_cat
            .iter()
            .find(|f| (f.0.as_str(), f.1, f.2) == (row.0.as_str(), row.1, row.2))
            .unwrap_or_else(|| panic!("{name}: {row:?} is not a row of the full catalogue"));
        assert_eq!(same.3, row.3, "{name}: label");
        assert!(
            row.4.iter().all(|v| same.4.contains(v)),
            "{name}: value ids are a subset of the full row's"
        );
    }
    // Containment still holds among the survivors: a kept row's parent (from
    // the labels) is kept, and its interval contains the child's.
    for r in rows(tiered).iter().filter(|r| r.kind != "collection") {
        if let Some(parent) = &r.parent {
            assert!(
                want.contains(&(r.collection.clone(), parent.clone())),
                "{name}: {}'s parent in {} is kept",
                r.concept,
                r.collection
            );
        }
    }
}

/// **Field cut.** `finish` and `secret_material` (NG_SECRET) are excluded.
///
/// - Finishes — declared only by the excluded `finish` — is absent: no
///   catalogue row, no label row, no collection row, and none of its labels,
///   alternative labels or scope notes in any file of the head.
/// - Materials is declared by the excluded `secret_material` AND the kept
///   `material`: it stays, whole (metal and gold are in no kept record).
/// - `shade` declares nothing: Colours keeps what `shade` holds (crimson) and
///   its ancestor (red) — not gold, not the unlabelled concept.
/// - Tools, which no field uses, is absent.
/// - Precious, which no field declares either, is absent too, though a kept
///   record holds silver and Precious lists silver: the field that holds it,
///   `material`, has a pick-list (Materials), and a concept held by such a
///   field keeps no row outside the declared collections. (Rule (b), the
///   every-collection fallback, is only for a field that declares nothing,
///   like `shade`; `ros-madair-duck/tests/tier_shared_collection.rs` pins it.)
/// - Glazes stays whole: the Vessel model remains and declares it
///   (`controlledList`).
#[test]
fn a_field_cut_removes_the_vocabulary_only_that_field_uses() {
    let input = scratch("tierf-in");
    write_tier_corpus(&input);
    let full = scratch("tierf-full");
    emit(&input, &full, None, None);
    let out = scratch("tierf-out");
    emit(
        &input,
        &out,
        None,
        Some(&tier("no-finish", &[NG_SECRET], &[], None)),
    );

    let want = pair_set(&[
        (C_MATERIALS, METAL),
        (C_MATERIALS, GOLD),
        (C_MATERIALS, SILVER),
        (C_MATERIALS, STONE),
        (C_COLOURS, RED),
        (C_COLOURS, CRIMSON),
        (C_GLAZES, CELADON),
        (C_GLAZES, TENMOKU),
    ]);
    check_against_full(&full, &out, "no-finish", &want);

    let raw = assert_absent(
        &full,
        &out,
        "no-finish",
        &[
            // Finishes: ids, labels (two languages), alternative labels, scope notes.
            C_FINISHES,
            POLISHED,
            SATIN,
            "Finishes",
            "polished",
            "snasta",
            "satin",
            "burnished",
            "buffed",
            "semi-matt",
            "gilded",
            "Smoothed to a shine",
            "Snasta go lonrach",
            "A gold-coloured finish",
            // Tools.
            C_TOOLS,
            ADZE,
            "Toolkit",
            "adze",
            "chisel-axe",
            "Woodworking blade",
            // The parts of Colours `shade` does not hold.
            BARE,
            // Precious: silver is in the tier's records, but under a field with
            // a pick-list, so the collection that merely also lists it is gone.
            C_PRECIOUS,
            "Precious metals",
            "Miotail lómhara",
            // Gold's Irish label VALUE ID in Colours: gold stays (Materials), but a
            // value id only a dropped row states does not.
            "c4000000-0000-4000-8000-000000000105",
        ],
    );
    // The raw-byte probe has a positive control for the excluded vocabulary's
    // preferred labels and ids (see `assert_absent` for why not the rest).
    assert_raw_control(&raw, &["polished", "satin", POLISHED, "adze"]);
    // Gold is kept in Materials only, with the value ids Materials states.
    let gold: Vec<CatRow> = catalogue(&out)
        .into_iter()
        .filter(|r| r.0 == GOLD)
        .collect();
    assert_eq!(gold.len(), 1);
    assert!(gold[0].4.contains(&V_GOLD_EN.to_string()));
    assert_eq!(catalogue(&full).iter().filter(|r| r.0 == GOLD).count(), 4);
    // Silver is kept in Materials only (of the full head's two rows).
    assert_eq!(catalogue(&out).iter().filter(|r| r.0 == SILVER).count(), 1);
    assert_eq!(catalogue(&full).iter().filter(|r| r.0 == SILVER).count(), 2);
    assert!(of(&rows(&out), C_PRECIOUS, C_PRECIOUS, "collection").is_empty());

    // The untiered head holds all of it (the same probe, the other way round).
    let (all, _) = labelled(&full);
    assert!(want.is_subset(&all) && all.len() == 16, "{all:?}");
}

/// **Model cut**, both ways round, and a row cut.
#[test]
fn a_model_cut_removes_the_vocabulary_only_that_model_uses() {
    let input = scratch("tierm-in");
    write_tier_corpus(&input);
    let full = scratch("tierm-full");
    emit(&input, &full, None, None);

    // Vessel excluded: Glazes (declared only by its `glaze`) is absent; so is
    // Tools. Every Thing field remains, so Materials and Finishes are whole.
    // Gold is now observed (the NG_SECRET tile) and silver too, but by fields
    // with a pick-list: neither keeps a row in Colours or Precious, which no
    // field declares. Colours keeps what `shade` (no pick-list) holds.
    let out = scratch("tierm-novessel");
    emit(
        &input,
        &out,
        None,
        Some(&tier("no-vessel", &[], &[GRAPH2], None)),
    );
    let want = pair_set(&[
        (C_MATERIALS, METAL),
        (C_MATERIALS, GOLD),
        (C_MATERIALS, SILVER),
        (C_MATERIALS, STONE),
        (C_FINISHES, POLISHED),
        (C_FINISHES, SATIN),
        (C_FINISHES, GOLD),
        (C_COLOURS, RED),
        (C_COLOURS, CRIMSON),
    ]);
    check_against_full(&full, &out, "no-vessel", &want);
    let raw = assert_absent(
        &full,
        &out,
        "no-vessel",
        &[
            C_GLAZES,
            CELADON,
            TENMOKU,
            N_GLAZE,
            "Glazes",
            "celadon",
            "tenmoku",
            "greenware",
            "Jade-green stoneware glaze",
            "Bowl",
            C_TOOLS,
            ADZE,
            "Toolkit",
            "chisel-axe",
            "Woodworking blade",
            C_PRECIOUS,
            "Precious metals",
        ],
    );
    assert_raw_control(&raw, &["celadon", "tenmoku", CELADON, "Bowl"]);
    assert!(rows(&out)
        .iter()
        .any(|r| r.collection == C_FINISHES && r.kind == "note"));

    // Thing excluded: only Glazes is left.
    let out = scratch("tierm-nothing");
    emit(
        &input,
        &out,
        None,
        Some(&tier("no-thing", &[], &[GRAPH], None)),
    );
    let want = pair_set(&[(C_GLAZES, CELADON), (C_GLAZES, TENMOKU)]);
    check_against_full(&full, &out, "no-thing", &want);
    assert_absent(
        &full,
        &out,
        "no-thing",
        &[
            C_MATERIALS,
            C_COLOURS,
            C_PRECIOUS,
            C_FINISHES,
            C_TOOLS,
            GOLD,
            V_GOLD_EN,
            CRIMSON,
            "Materials",
            "miotal",
            "Dathanna",
            "crimson",
            "Precious metals",
            "burnished",
            "Smoothed to a shine",
            "Toolkit",
            "Torc",
        ],
    );

    // A row cut alone (only the Ring is included; no field or model excluded):
    // declared collections stay whole whatever the records hold; Colours, which
    // no field declares, has no observed concept left and is absent; so is
    // Precious (the Ring's silver is held by `material`, which has a pick-list).
    let ring = "c5000000-0000-4000-8000-000000000002";
    let out = scratch("tierm-ring");
    emit(
        &input,
        &out,
        None,
        Some(&tier("ring-only", &[], &[], Some(&[ring]))),
    );
    let want = pair_set(&[
        (C_MATERIALS, METAL),
        (C_MATERIALS, GOLD),
        (C_MATERIALS, SILVER),
        (C_MATERIALS, STONE),
        (C_FINISHES, POLISHED),
        (C_FINISHES, SATIN),
        (C_FINISHES, GOLD),
        (C_GLAZES, CELADON),
        (C_GLAZES, TENMOKU),
    ]);
    check_against_full(&full, &out, "ring-only", &want);
    assert_absent(
        &full,
        &out,
        "ring-only",
        &[
            C_COLOURS,
            RED,
            CRIMSON,
            BARE,
            "Dathanna",
            "crimson",
            "dearg",
            C_TOOLS,
            "Toolkit",
            "Torc",
            "Bowl",
            C_PRECIOUS,
            "Precious metals",
        ],
    );
}

/// A tier that cuts every field that uses a vocabulary leaves no vocabulary
/// files at all — and a catalogue left in the output directory by an earlier
/// emit does not survive into the tiered head.
#[test]
fn a_tier_that_keeps_no_vocabulary_writes_no_vocabulary_files() {
    let input = scratch("tiernone-in");
    write_tier_corpus(&input);
    let out = scratch("tiernone-out");
    emit(&input, &out, None, None);
    let stale = std::fs::read(out.join("concept_catalog.parquet")).unwrap();
    let stale_labels = std::fs::read(out.join("concept_labels.parquet")).unwrap();
    let t = tier("nothing", &[], &[GRAPH, GRAPH2], None);
    // `emit` clears the directory; put the full head's files back first, as a
    // re-emit into a used directory would find them.
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("concept_catalog.parquet"), &stale).unwrap();
    std::fs::write(out.join("concept_labels.parquet"), &stale_labels).unwrap();
    std::env::remove_var("ROS_MADAIR_EMIT_CONCEPT_LABELS");
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &HashMap::new(),
        Some(&t),
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
    assert!(!out.join("concept_catalog.parquet").exists());
    assert!(!out.join("concept_labels.parquet").exists());
    let m = manifest(&out);
    assert!(!m["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["path"].as_str().unwrap().starts_with("concept_")));
}

/// The cut changes nothing in an untiered head (a pinned snapshot id from the
/// commit before it), and a tiered emit is deterministic. With the labels
/// switched off a tiered head still gets the cut catalogue.
#[test]
fn untiered_bytes_are_unchanged_and_a_tiered_emit_is_deterministic() {
    let input = scratch("tierpin-in");
    write_tier_corpus(&input);
    let full = scratch("tierpin-full");
    emit(&input, &full, None, None);
    assert_eq!(snapshot_id(&full), SNAPSHOT_UNTIERED_BEFORE_TIER_VOCABULARY);

    let t = tier("no-finish", &[NG_SECRET], &[], None);
    let (a, b, off) = (
        scratch("tierpin-a"),
        scratch("tierpin-b"),
        scratch("tierpin-off"),
    );
    emit(&input, &a, None, Some(&t));
    emit(&input, &b, None, Some(&t));
    emit(&input, &off, Some("0"), Some(&t));
    assert_eq!(
        hash_tree(&a),
        hash_tree(&b),
        "same input and tier, same bytes"
    );
    assert_eq!(snapshot_id(&a), snapshot_id(&b));
    assert_ne!(
        hash_tree(&a)["concept_catalog.parquet"],
        hash_tree(&full)["concept_catalog.parquet"],
        "the tiered catalogue is not the untiered one"
    );
    assert!(!off.join("concept_labels.parquet").exists());
    assert_eq!(
        hash_tree(&off)["concept_catalog.parquet"],
        hash_tree(&a)["concept_catalog.parquet"],
        "the catalogue is cut the same with the labels off"
    );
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

// ---------------------------------------------------------------------------
// A vocabulary file alizarin would skip is an error, not a missing vocabulary
// ---------------------------------------------------------------------------

/// Emit, expecting a refusal; returns the message.
fn emit_err(input: &Path) -> String {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let out = scratch("refused-out");
    let result = ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &HashMap::new(),
        None,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    );
    let e = result.expect_err("the emit must refuse").to_string();
    assert!(
        !out.join("concept_catalog.parquet").exists() && !out.join("manifest.json").exists(),
        "nothing is written for a refused vocabulary"
    );
    e
}

/// alizarin 2.0.0-alpha.153 rejects a `SkosCollection` JSON file WHOLE when a
/// concept's `altLabels` / `hiddenLabels` / `scopeNotes` are not `{lang: [{id,
/// value}]}` — it warns on stderr and loads the rest. The emitter refuses
/// instead, naming the file and the collection, for each shape seen in the wild.
#[test]
fn a_collection_with_a_malformed_optional_label_is_refused_by_name() {
    for (key, bad) in [
        ("altLabels", json!({"en": ["golden"]})), // the RdmConcept shape
        ("altLabels", json!({"en": "golden"})),
        ("hiddenLabels", json!({"en": ["gowld"]})),
        ("scopeNotes", json!({"en": "A warm yellow."})),
        (
            "scopeNotes",
            json!({"en": {"id": "x", "value": "A warm yellow."}}),
        ),
    ] {
        let input = scratch("malformed-in");
        write_corpus(&input, false);
        let mut colours = colours_json();
        colours["concepts"][GOLD][key] = bad.clone();
        let file = input
            .join("reference_data")
            .join("collections")
            .join("colours.json");
        std::fs::write(&file, serde_json::to_vec_pretty(&colours).unwrap()).unwrap();

        // What alizarin does with it: the collection is simply not there.
        let loaded = alizarin_core::PrebuildLoader::new(&input)
            .unwrap()
            .load_collections("http://example.org/")
            .unwrap();
        assert!(
            !loaded.iter().any(|c| c.id == C_COLOURS),
            "{key} = {bad}: alizarin skips it"
        );

        let e = emit_err(&input);
        assert!(e.contains("colours.json"), "names the file: {e}");
        assert!(
            e.contains(C_COLOURS) && e.contains("\"Colours\""),
            "names the collection: {e}"
        );
        assert!(e.contains("not a valid SkosCollection"), "{e}");
        assert!(
            e.contains("{lang: [{id, value}]}"),
            "says what shape is read: {e}"
        );
    }
    // The same in a file holding a LIST of collections: the one at fault is named.
    let input = scratch("malformed-list-in");
    write_corpus(&input, false);
    let mut colours = colours_json();
    colours["concepts"][RED]["altLabels"] = json!({"en": ["scarlet"]});
    std::fs::write(
        input
            .join("reference_data")
            .join("collections")
            .join("colours.json"),
        serde_json::to_vec_pretty(&json!([finishes_json(), colours])).unwrap(),
    )
    .unwrap();
    let e = emit_err(&input);
    assert!(e.contains(C_COLOURS) && !e.contains(C_FINISHES), "{e}");
}

/// The `RdmCollection` JSON form (`concepts` as a list) was read by a loader of
/// the emitter's own, now retired. alizarin's loader skips such a file with a
/// warning; the emitter refuses it and says what to write instead.
#[test]
fn an_rdm_collection_file_is_refused_with_what_to_write_instead() {
    let input = scratch("rdm-in");
    write_corpus(&input, false);
    for dir in ["reference_data/collections", "vocabularies"] {
        let _ = std::fs::remove_dir_all(input.join("vocabularies"));
        let _ = std::fs::remove_file(input.join("reference_data/collections/finishes.json"));
        std::fs::create_dir_all(input.join(dir)).unwrap();
        std::fs::write(
            input.join(dir).join("finishes.json"),
            serde_json::to_vec_pretty(&finishes_flat()).unwrap(),
        )
        .unwrap();
        let e = emit_err(&input);
        assert!(e.contains("finishes.json"), "{dir}: {e}");
        assert!(
            e.contains(C_FINISHES) && e.contains("\"Finishes\""),
            "{dir}: {e}"
        );
        assert!(
            e.contains("RdmCollection JSON form") && e.contains("no longer reads"),
            "{dir}: {e}"
        );
        assert!(e.contains("SkosCollection JSON"), "{dir}: {e}");
    }
}

/// SKOS XML that does not parse, and JSON that is not a collection at all, are
/// skipped by alizarin in the same way; refused here in the same way.
#[test]
fn an_unreadable_vocabulary_file_is_refused() {
    let input = scratch("unreadable-in");
    write_corpus(&input, false);
    let cdir = input.join("reference_data").join("collections");
    std::fs::write(cdir.join("broken.xml"), "<rdf:RDF><skos:Concept>").unwrap();
    let e = emit_err(&input);
    assert!(e.contains("broken.xml") && e.contains("SKOS XML"), "{e}");
    std::fs::remove_file(cdir.join("broken.xml")).unwrap();

    std::fs::write(cdir.join("notes.json"), r#"{"about": "not a collection"}"#).unwrap();
    let e = emit_err(&input);
    assert!(
        e.contains("notes.json") && e.contains("not a valid SkosCollection"),
        "{e}"
    );
    std::fs::remove_file(cdir.join("notes.json")).unwrap();

    std::fs::write(cdir.join("cut.json"), r#"{"id": "#).unwrap();
    let e = emit_err(&input);
    assert!(e.contains("cut.json") && e.contains("not JSON"), "{e}");
}
