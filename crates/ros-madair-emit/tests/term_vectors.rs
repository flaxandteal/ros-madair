// SPDX-License-Identifier: AGPL-3.0-or-later
//! `terms_vectors.parquet`: what it holds, that the manifest covers it, and
//! that a TIERED head carries vectors only for strings it still carries.
//!
//! No model is needed: the supplier here is the format crate's deterministic
//! [`HashingEmbedder`]. What is under test is the emitter's choice of strings,
//! the file and the manifest, not the quality of any embedding.
//!
//! | model  | field    | nodegroup | declares              | description |
//! |--------|----------|-----------|-----------------------|-------------|
//! | Thing  | material | NG        | `rdmCollection` Materials | "What the object is made of." |
//! | Thing  | finish   | NG_SECRET | `rdmCollection` Finishes  | "Confidential surface treatment." |
//! | Vessel | glaze    | NG_GLAZE  | `rdmCollection` Glazes    | "The fired coating." |
//!
//! Gold is in Materials AND in Finishes (as "gold leaf", under "gilt work"),
//! and the one record holds it in `material`. When the tier cuts `finish`,
//! gold's row in Finishes goes with that collection (the kept field has its
//! own pick-list), so neither "gold leaf" nor "gilt work" may keep a vector.

#[path = "support/skos_fixture.rs"]
mod skos_fixture;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use duckdb::Connection;
use ros_madair_emit::vectors::{add_term_vectors, MODEL_ENV};
use ros_madair_emit::{TierFilter, TERM_VECTORS_FILE};
use ros_madair_format::term_vectors::{
    quantize, term_key, Embedder, HashingEmbedder, TermVectorSpace, CHANNEL_LABEL, CHANNEL_NOTE,
    SCALE,
};
use ros_madair_handlers::default_registry;
use serde_json::json;

static ENV_LOCK: Mutex<()> = Mutex::new(());

const GRAPH: &str = "e1000000-0000-4000-8000-000000000001";
const ROOT: &str = "e1000000-0000-4000-8000-000000000002";
const NG: &str = "e1000000-0000-4000-8000-0000000000a1";
const N_MATERIAL: &str = "e1000000-0000-4000-8000-0000000000a2";
const NG_SECRET: &str = "e1000000-0000-4000-8000-0000000000b1";
const N_FINISH: &str = "e1000000-0000-4000-8000-0000000000b2";
const GRAPH2: &str = "e1000000-0000-4000-8000-000000000011";
const ROOT2: &str = "e1000000-0000-4000-8000-000000000012";
const NG_GLAZE: &str = "e1000000-0000-4000-8000-0000000000e1";
const N_GLAZE: &str = "e1000000-0000-4000-8000-0000000000e2";

const C_MATERIALS: &str = "e2000000-0000-4000-8000-000000000001";
const C_FINISHES: &str = "e2000000-0000-4000-8000-000000000002";
const C_GLAZES: &str = "e2000000-0000-4000-8000-000000000003";
const METAL: &str = "e3000000-0000-4000-8000-000000000001";
const GOLD: &str = "e3000000-0000-4000-8000-000000000002";
const STONE: &str = "e3000000-0000-4000-8000-000000000003";
const POLISHED: &str = "e3000000-0000-4000-8000-000000000004";
const CELADON: &str = "e3000000-0000-4000-8000-000000000005";
const GILT: &str = "e3000000-0000-4000-8000-000000000006";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-termvec-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_corpus(dir: &Path) {
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    let node =
        |graph: &str, id: &str, ng: &str, alias: &str, name: &str, coll: &str, desc: &str| {
            json!({"nodeid": id, "nodegroup_id": ng, "name": name, "alias": alias,
               "datatype": "concept", "graph_id": graph, "istopnode": false,
               "is_collector": true, "isrequired": false, "issearchable": true,
               "exportable": false, "sortorder": 0, "description": desc,
               "config": {"rdmCollection": coll}})
        };
    let root = json!({"nodeid": ROOT, "name": "Thing", "alias": "thing", "datatype": "semantic",
                      "graph_id": GRAPH, "istopnode": true});
    let thing = json!({"graph": [{
        "graphid": GRAPH, "name": "Thing", "root": root.clone(),
        "nodes": [root,
                  node(GRAPH, N_MATERIAL, NG, "made_of", "Material", C_MATERIALS, "What the object is made of."),
                  node(GRAPH, N_FINISH, NG_SECRET, "surface_finish", "Finish", C_FINISHES, "Confidential surface treatment.")],
        "nodegroups": [
            {"nodegroupid": NG, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_SECRET, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": N_MATERIAL, "graph_id": GRAPH},
            {"edgeid": "e2", "domainnode_id": ROOT, "rangenode_id": N_FINISH, "graph_id": GRAPH}],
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
        "nodes": [root2, node(GRAPH2, N_GLAZE, NG_GLAZE, "glaze", "Glaze", C_GLAZES, "The fired coating.")],
        "nodegroups": [{"nodegroupid": NG_GLAZE, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [{"edgeid": "e1", "domainnode_id": ROOT2, "rangenode_id": N_GLAZE, "graph_id": GRAPH2}],
    }]});
    std::fs::write(
        dir.join("graphs").join("vessel.json"),
        serde_json::to_vec(&vessel).unwrap(),
    )
    .unwrap();

    let cdir = dir.join("reference_data").join("collections");
    std::fs::create_dir_all(&cdir).unwrap();
    let collections = [
        json!({"id": C_MATERIALS, "name": "Materials", "concepts": [
            {"id": METAL, "prefLabel": {"en": "metal"}},
            {"id": GOLD, "prefLabel": {"en": "gold", "ga": "ór"}, "altLabels": {"en": ["aurum"]},
             "scopeNote": {"en": "A soft yellow precious metal."}, "broader": [METAL]},
            {"id": STONE, "prefLabel": {"en": "stone"}}]}),
        json!({"id": C_FINISHES, "name": "Finishes", "concepts": [
            {"id": POLISHED, "prefLabel": {"en": "polished"}, "altLabels": {"en": ["burnished"]},
             "scopeNote": {"en": "Rubbed to a shine."}},
            // A SHARED concept: gold is also in Finishes, under another parent
            // and another name. The kept field `material` holds it and
            // declares Materials only.
            {"id": GILT, "prefLabel": {"en": "gilt work"}},
            {"id": GOLD, "prefLabel": {"en": "gold leaf"}, "broader": [GILT]}]}),
        json!({"id": C_GLAZES, "name": "Glazes", "concepts": [
            {"id": CELADON, "prefLabel": {"en": "celadon"}, "altLabels": {"en": ["greenware"]},
             "scopeNote": {"en": "Jade-green stoneware glaze."}}]}),
    ];
    for (i, c) in collections.iter().enumerate() {
        std::fs::write(
            cdir.join(format!("c{i}.json")),
            serde_json::to_vec_pretty(&skos_fixture::skos_collection(c)).unwrap(),
        )
        .unwrap();
    }

    let resource = |graph: &str, i: usize, name: &str, tiles: &[(&str, serde_json::Value)]| {
        let r = format!("e5000000-0000-4000-8000-{i:012x}");
        let tiles: Vec<serde_json::Value> = tiles
            .iter()
            .enumerate()
            .map(|(k, (ng, data))| {
                json!({"tileid": format!("e6000000-0000-4000-8000-{:012x}", i * 16 + k),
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
    std::fs::create_dir_all(&rdir).unwrap();
    std::fs::write(
        rdir.join("things.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": [
            resource(GRAPH, 1, "Torc", &[(NG, json!({N_MATERIAL: GOLD})), (NG_SECRET, json!({N_FINISH: POLISHED}))]),
        ]}}))
        .unwrap(),
    )
    .unwrap();
    let vdir = dir.join("resources").join("vessel");
    std::fs::create_dir_all(&vdir).unwrap();
    std::fs::write(
        vdir.join("vessels.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": [
            resource(GRAPH2, 2, "Bowl", &[(NG_GLAZE, json!({N_GLAZE: CELADON}))]),
        ]}}))
        .unwrap(),
    )
    .unwrap();
}

fn emit(input: &Path, out: &Path, tier: Option<&TierFilter>) {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = std::fs::remove_dir_all(out);
    std::env::remove_var(MODEL_ENV);
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &HashMap::new(),
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
}

fn tier(name: &str, ngs: &[&str], models: &[&str]) -> TierFilter {
    TierFilter {
        name: name.into(),
        exclude_nodegroups: ngs.iter().map(|s| s.to_string()).collect(),
        exclude_models: models.iter().map(|s| s.to_string()).collect(),
        include_resources: None,
    }
}

fn manifest(head: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap()
}

fn listed(head: &Path) -> BTreeSet<String> {
    manifest(head)["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["path"].as_str().unwrap().to_string())
        .collect()
}

/// `(channel, key)` → vector, read back with DuckDB as a reader would.
fn rows(head: &Path) -> BTreeMap<(String, String), Vec<i8>> {
    let conn = Connection::open_in_memory().unwrap();
    let path = head.join(TERM_VECTORS_FILE);
    let mut stmt = conn
        .prepare(&format!(
            "SELECT channel, key, CAST(vec AS VARCHAR) FROM read_parquet('{}')",
            path.display()
        ))
        .unwrap();
    let out = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .unwrap()
        .map(|r| {
            let (c, k, v) = r.unwrap();
            let vec: Vec<i8> = v
                .trim_matches(['[', ']'])
                .split(',')
                .map(|x| x.trim().parse().unwrap())
                .collect();
            ((c, k), vec)
        })
        .collect();
    out
}

fn footer(head: &Path) -> HashMap<String, String> {
    let conn = Connection::open_in_memory().unwrap();
    let path = head.join(TERM_VECTORS_FILE);
    let mut stmt = conn
        .prepare(&format!(
            "SELECT decode(key), decode(value) FROM parquet_kv_metadata('{}')",
            path.display()
        ))
        .unwrap();
    let out = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    out
}

fn keys(head: &Path, channel: &str) -> BTreeSet<String> {
    rows(head)
        .into_keys()
        .filter(|(c, _)| c == channel)
        .map(|(_, k)| k)
        .collect()
}

fn key_set(texts: &[&str]) -> BTreeSet<String> {
    texts.iter().map(|t| term_key(t)).collect()
}

// What each head should carry, as plain strings.
const VOCAB_KEPT: [&str; 7] = [
    "Materials",
    "metal",
    "gold",
    "ór",
    "aurum",
    "stone",
    "Thing",
];
const SCHEMA_KEPT: [&str; 3] = ["thing", "Material", "made of"];
const FINISH_ONLY: [&str; 7] = [
    "Finishes",
    "polished",
    "burnished",
    "Finish",
    "surface finish",
    "gilt work",
    "gold leaf",
];
const VESSEL_ONLY: [&str; 7] = [
    "Glazes",
    "celadon",
    "greenware",
    "Vessel",
    "vessel",
    "Glaze",
    "glaze",
];
const NOTES_KEPT: [&str; 2] = [
    "A soft yellow precious metal.",
    "What the object is made of.",
];
const NOTES_FINISH: [&str; 2] = ["Rubbed to a shine.", "Confidential surface treatment."];
const NOTES_VESSEL: [&str; 2] = ["Jade-green stoneware glaze.", "The fired coating."];

#[test]
fn an_untiered_head_has_one_vector_per_distinct_string_and_the_manifest_covers_it() {
    let input = scratch("in-full");
    write_corpus(&input);
    let out = scratch("out-full");
    emit(&input, &out, None);
    assert!(
        !out.join(TERM_VECTORS_FILE).exists(),
        "no model configured, no file"
    );
    assert!(!listed(&out).contains(TERM_VECTORS_FILE));
    let before = manifest(&out)["snapshot_id"].as_str().unwrap().to_string();
    let before_format = manifest(&out)["format_version"].clone();

    let embedder = HashingEmbedder::new("toy-model", 24);
    let (stats, stale) = add_term_vectors(&out, Some(&input), &embedder).unwrap();
    let stats = stats.expect("strings to embed");
    assert!(!stale, "an unsigned head has no signature to go stale");

    // Listed, hashed, and the id moved; the format version did not.
    assert!(listed(&out).contains(TERM_VECTORS_FILE));
    let after = manifest(&out);
    assert_ne!(after["snapshot_id"].as_str().unwrap(), before);
    assert_eq!(after["format_version"], before_format);
    assert!(matches!(
        ros_madair_emit::verify_head(&out).unwrap(),
        ros_madair_emit::HeadTrust::Unsigned
    ));

    // Every string, once, in its channel.
    let mut labels: Vec<&str> = Vec::new();
    labels.extend(VOCAB_KEPT);
    labels.extend(SCHEMA_KEPT);
    labels.extend(FINISH_ONLY);
    labels.extend(VESSEL_ONLY);
    let mut notes: Vec<&str> = Vec::new();
    notes.extend(NOTES_KEPT);
    notes.extend(NOTES_FINISH);
    notes.extend(NOTES_VESSEL);
    assert_eq!(keys(&out, CHANNEL_LABEL), key_set(&labels));
    assert_eq!(keys(&out, CHANNEL_NOTE), key_set(&notes));
    assert_eq!(stats.labels, key_set(&labels).len());
    assert_eq!(stats.notes, notes.len());

    // The vector is the supplier's, quantised; sorted by (channel, key).
    let all = rows(&out);
    let want = quantize(&embedder.embed(&["gold"]).unwrap()[0], SCALE);
    assert_eq!(all[&(CHANNEL_LABEL.to_string(), term_key("gold"))], want);
    assert!(all.values().all(|v| v.len() == 24));

    // The footer names the space.
    let meta = footer(&out);
    let space =
        TermVectorSpace::from_metadata(meta.iter().map(|(k, v)| (k.as_str(), v.as_str()))).unwrap();
    assert_eq!(space, *embedder.space());

    // The strings themselves are not in the file.
    let bytes = std::fs::read(out.join(TERM_VECTORS_FILE)).unwrap();
    for needle in ["aurum", "Confidential", "celadon"] {
        assert!(
            !bytes.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "the vector file contains the text {needle:?}"
        );
    }

    // Deterministic: the same strings and supplier give the same bytes.
    let (_, _) = add_term_vectors(&out, Some(&input), &embedder).unwrap();
    assert_eq!(std::fs::read(out.join(TERM_VECTORS_FILE)).unwrap(), bytes);
    assert_eq!(manifest(&out)["snapshot_id"], after["snapshot_id"]);
}

#[test]
fn a_tiered_head_carries_vectors_only_for_the_strings_it_still_carries() {
    let input = scratch("in-tier");
    write_corpus(&input);
    let embedder = HashingEmbedder::new("toy-model", 24);

    // The field cut: `finish` (NG_SECRET) and the vocabulary only it uses.
    let field_cut = scratch("out-fieldcut");
    emit(
        &input,
        &field_cut,
        Some(&tier("no-finish", &[NG_SECRET], &[])),
    );
    add_term_vectors(&field_cut, Some(&input), &embedder)
        .unwrap()
        .0
        .unwrap();
    let labels = keys(&field_cut, CHANNEL_LABEL);
    let notes = keys(&field_cut, CHANNEL_NOTE);
    for gone in FINISH_ONLY {
        assert!(
            !labels.contains(&term_key(gone)),
            "{gone:?} belongs only to the excluded field"
        );
    }
    for gone in NOTES_FINISH {
        assert!(
            !notes.contains(&term_key(gone)),
            "{gone:?} belongs only to the excluded field"
        );
    }
    let mut kept: Vec<&str> = Vec::new();
    kept.extend(VOCAB_KEPT);
    kept.extend(SCHEMA_KEPT);
    kept.extend(VESSEL_ONLY);
    assert_eq!(labels, key_set(&kept));
    let mut kept_notes: Vec<&str> = Vec::new();
    kept_notes.extend(NOTES_KEPT);
    kept_notes.extend(NOTES_VESSEL);
    assert_eq!(notes, key_set(&kept_notes));

    // The model cut: Vessel, its field and its vocabulary.
    let model_cut = scratch("out-modelcut");
    emit(&input, &model_cut, Some(&tier("no-vessel", &[], &[GRAPH2])));
    add_term_vectors(&model_cut, Some(&input), &embedder)
        .unwrap()
        .0
        .unwrap();
    let labels = keys(&model_cut, CHANNEL_LABEL);
    let notes = keys(&model_cut, CHANNEL_NOTE);
    for gone in VESSEL_ONLY {
        assert!(
            !labels.contains(&term_key(gone)),
            "{gone:?} belongs only to the excluded model"
        );
    }
    for gone in NOTES_VESSEL {
        assert!(!notes.contains(&term_key(gone)));
    }
    let mut kept: Vec<&str> = Vec::new();
    kept.extend(VOCAB_KEPT);
    kept.extend(SCHEMA_KEPT);
    kept.extend(FINISH_ONLY);
    assert_eq!(labels, key_set(&kept));

    // The rule, stated on the files: every label key of a tiered head is the
    // key of a string in ITS OWN labels file or of a remaining schema string.
    let conn = Connection::open_in_memory().unwrap();
    let own: BTreeSet<String> = conn
        .prepare(&format!(
            "SELECT DISTINCT substr(sha256(text), 1, 32) FROM read_parquet('{}') WHERE kind <> 'note' AND text <> ''",
            field_cut.join("concept_labels.parquet").display()
        ))
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let schema = key_set(&[
        "Thing", "thing", "Material", "made of", "Vessel", "vessel", "Glaze", "glaze",
    ]);
    for k in keys(&field_cut, CHANNEL_LABEL) {
        assert!(
            own.contains(&k) || schema.contains(&k),
            "a vector for a string the tiered head does not carry: {k}"
        );
    }
}

#[test]
fn a_head_with_no_strings_gets_no_file_and_a_stale_file_does_not_survive_an_emit() {
    let input = scratch("in-stale");
    write_corpus(&input);
    let out = scratch("out-stale");
    emit(&input, &out, None);
    let embedder = HashingEmbedder::new("toy-model", 8);
    add_term_vectors(&out, Some(&input), &embedder).unwrap();
    assert!(out.join(TERM_VECTORS_FILE).exists());
    // Emitting again into the same directory with no model configured must not
    // leave the old vectors behind (they could name strings since removed).
    {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var(MODEL_ENV);
        ros_madair_emit::emit_parquet_with_progress(
            input.to_str().unwrap(),
            out.to_str().unwrap(),
            "http://example.org/",
            &default_registry(),
            &HashMap::new(),
            None,
            None,
            None,
            &mut |_| std::ops::ControlFlow::Continue(()),
        )
        .expect("emit");
    }
    assert!(!out.join(TERM_VECTORS_FILE).exists());
    assert!(!listed(&out).contains(TERM_VECTORS_FILE));

    // Vocabulary only (no graphs given): just the labels file's strings.
    let (stats, _) = add_term_vectors(&out, None, &embedder).unwrap();
    let stats = stats.unwrap();
    assert_eq!(stats.notes, 3);
    assert!(!keys(&out, CHANNEL_LABEL).contains(&term_key("made of")));
}

#[cfg(not(feature = "vectors"))]
#[test]
fn asking_for_vectors_without_the_feature_is_an_error_not_a_silent_no_op() {
    let input = scratch("in-nofeat");
    write_corpus(&input);
    let out = scratch("out-nofeat");
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var(MODEL_ENV, "/nonexistent/model");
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
    std::env::remove_var(MODEL_ENV);
    let err = result.err().expect("refused").to_string();
    assert!(err.contains("without the `vectors` feature"), "{err}");
}
