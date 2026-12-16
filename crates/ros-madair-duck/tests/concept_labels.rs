// SPDX-License-Identifier: AGPL-3.0-or-later
//! The `concept_labels` view: the vocabulary detail a head carries in
//! `concept_labels.parquet`, as every opener registers it and as layers compose.
//!
//!  * present for a head that has the file, absent for one that does not — and a
//!    layer without it hides nothing;
//!  * **a synonym overlay**: a layer whose only content is extra `hidden` /
//!    `alt` rows adds them to a base vocabulary's concepts without restating it;
//!  * **a correction overlay**: a layer with one `pref` row replaces that one
//!    label and nothing else;
//!  * the file is covered by the head's signature (altered → refused; dropped
//!    into a head that does not list it → refused);
//!  * an offline slice carries neither the catalogue nor the labels;
//!  * the same over HTTP — `#[ignore]` (needs `python3` and DuckDB's `httpfs`):
//!
//! ```bash
//! cargo test --release -p ros-madair-duck --test concept_labels -- --ignored
//! ```

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use ros_madair_duck::{
    export_offline_layers, CollectionInfo, ConceptLabel, DuckReader, HeadTrust, LayerSpec,
    TrustPolicy,
};
use ros_madair_handlers::default_registry;
use serde_json::json;

#[path = "support/trust_fixture.rs"]
mod fixture;

#[path = "../../ros-madair-emit/tests/support/skos_fixture.rs"]
mod skos_fixture;
use fixture::*;

/// The labels switch is process env; every emit here holds this.
static ENV_LOCK: Mutex<()> = Mutex::new(());

const C_MATERIALS: &str = "c2000000-0000-4000-8000-000000000001";
const C_COLOURS: &str = "c2000000-0000-4000-8000-000000000002";
const METAL: &str = "c3000000-0000-4000-8000-000000000001";
const GOLD: &str = "c3000000-0000-4000-8000-000000000002";
const SILVER: &str = "c3000000-0000-4000-8000-000000000003";
const STONE: &str = "c3000000-0000-4000-8000-000000000004";
const RED: &str = "c3000000-0000-4000-8000-000000000005";

/// Two collections sharing `gold`, with alternative labels and a scope note,
/// stated flat and written as `SkosCollection` JSON (`skos_fixture`).
fn vocabulary() -> serde_json::Value {
    let flat = json!([
        {"id": C_MATERIALS, "name": "Materials", "concepts": [
            {"id": METAL, "prefLabel": {"en": "metal", "ga": "miotal"}},
            {"id": GOLD, "prefLabel": {"en": "gold", "ga": "ór"}, "broader": [METAL],
             "altLabels": {"en": ["aurum"]},
             "scopeNote": {"en": "The yellow precious metal."}},
            {"id": SILVER, "prefLabel": {"en": "silver"}, "broader": [METAL]},
            {"id": STONE, "prefLabel": {"en": "stone"}},
        ]},
        {"id": C_COLOURS, "name": "Colours", "concepts": [
            {"id": GOLD, "prefLabel": {"en": "gold"}, "altLabels": {"en": ["golden"]}},
            {"id": RED, "prefLabel": {"en": "red", "ga": "dearg"}},
        ]},
    ]);
    serde_json::Value::Array(
        flat.as_array()
            .unwrap()
            .iter()
            .map(skos_fixture::skos_collection)
            .collect(),
    )
}

/// The trust fixture's three-building head, plus the vocabulary. `labels` is the
/// emitter's switch (`false` = a head as an emitter without the file writes it).
fn emit_head(tag: &str, labels: bool) -> PathBuf {
    let dir = scratch(&format!("{tag}-in"));
    write_graph(&dir.join("graphs").join(format!("{GRAPH}.json")));
    let rdir = dir.join("resources").join("building");
    fs::create_dir_all(&rdir).unwrap();
    let resources = vec![
        building(B1, "One", 0.0, 0.0),
        building(B2, "Two", 0.001, 0.001),
        building(B3, "Three", 0.002, 0.002),
    ];
    fs::write(
        rdir.join("buildings.json"),
        serde_json::to_vec_pretty(&json!({ "business_data": { "resources": resources } })).unwrap(),
    )
    .unwrap();
    fs::create_dir_all(dir.join("vocabularies")).unwrap();
    fs::write(
        dir.join("vocabularies").join("vocab.json"),
        serde_json::to_vec_pretty(&vocabulary()).unwrap(),
    )
    .unwrap();
    let out = scratch(&format!("{tag}-out"));
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if labels {
        std::env::remove_var("ROS_MADAIR_EMIT_CONCEPT_LABELS");
    } else {
        std::env::set_var("ROS_MADAIR_EMIT_CONCEPT_LABELS", "0");
    }
    let result = ros_madair_emit::emit_parquet(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &std::collections::HashMap::new(),
    );
    std::env::remove_var("ROS_MADAIR_EMIT_CONCEPT_LABELS");
    result.expect("emit");
    assert_eq!(out.join("concept_labels.parquet").exists(), labels);
    assert!(out.join("concept_catalog.parquet").exists());
    out
}

/// A layer whose ONLY content is a hand-written `concept_labels.parquet` with the
/// five contract columns — what a synonym or correction overlay is.
/// `rows` = (collection, concept, lang, kind, text).
fn labels_only_layer(tag: &str, rows: &[(&str, &str, &str, &str, &str)]) -> PathBuf {
    let dir = scratch(tag);
    let values = rows
        .iter()
        .map(|(coll, concept, lang, kind, text)| {
            format!(
                "('{concept}','{coll}','{lang}','{kind}','{}')",
                text.replace('\'', "''")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    duckdb::Connection::open_in_memory()
        .unwrap()
        .execute_batch(&format!(
            "COPY (SELECT * FROM (VALUES {values}) \
               t(concept_id, collection_id, lang, kind, text) \
               ORDER BY collection_id, concept_id) \
             TO '{}' (FORMAT PARQUET)",
            dir.join("concept_labels.parquet").display()
        ))
        .unwrap();
    dir
}

/// `(kind, lang, text)` of one concept's rows in one collection, in view order.
fn labels_of(duck: &DuckReader, coll: &str, concept: &str) -> Vec<(String, String, String)> {
    duck.collection_labels(coll)
        .unwrap()
        .into_iter()
        .filter(|l| l.concept_id == concept)
        .map(|l| (l.kind, l.lang, l.text))
        .collect()
}

fn triples(xs: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    xs.iter()
        .map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string()))
        .collect()
}

/// Every row of the view, in a fixed order.
fn all_rows(duck: &DuckReader) -> Vec<ConceptLabel> {
    duck.collections()
        .unwrap()
        .iter()
        .flat_map(|c| duck.collection_labels(&c.id).unwrap())
        .collect()
}

#[test]
fn the_view_is_registered_when_the_head_has_the_file() {
    let head = emit_head("present", true);
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    assert!(duck.has_concept_labels());

    assert_eq!(
        duck.collections().unwrap(),
        vec![
            CollectionInfo {
                id: C_MATERIALS.into(),
                label: Some("Materials".into()),
                concepts: 4
            },
            CollectionInfo {
                id: C_COLOURS.into(),
                label: Some("Colours".into()),
                concepts: 2
            },
        ]
    );

    // One collection's rows: its own label first, then concepts in id order,
    // each by kind (pref, alt, hidden, note), language, text.
    let rows = duck.collection_labels(C_MATERIALS).unwrap();
    assert_eq!(
        rows.iter()
            .map(|l| (
                l.concept_id.as_str(),
                l.kind.as_str(),
                l.lang.as_str(),
                l.text.as_str()
            ))
            .collect::<Vec<_>>(),
        vec![
            (C_MATERIALS, "collection", "en", "Materials"),
            (METAL, "pref", "en", "metal"),
            (METAL, "pref", "ga", "miotal"),
            (GOLD, "pref", "en", "gold"),
            (GOLD, "pref", "ga", "ór"),
            (GOLD, "alt", "en", "aurum"),
            (GOLD, "note", "en", "The yellow precious metal."),
            (SILVER, "pref", "en", "silver"),
            (STONE, "pref", "en", "stone"),
        ]
    );
    let gold = rows.iter().find(|l| l.concept_id == GOLD).unwrap();
    assert_eq!(
        (gold.parent_id.as_deref(), gold.depth),
        (Some(METAL), Some(1))
    );
    assert!(gold.value_id.is_some(), "a pref label carries its value id");
    assert_eq!((rows[0].parent_id.as_deref(), rows[0].depth), (None, None));

    // The shared concept has its own rows under the other collection.
    assert_eq!(
        labels_of(&duck, C_COLOURS, GOLD),
        triples(&[("pref", "en", "gold"), ("alt", "en", "golden")])
    );
    assert!(duck
        .collection_labels("no-such-collection")
        .unwrap()
        .is_empty());

    // The glob openers: with the catalogue it sits beside, not without.
    let tiles = format!("{}/tiles_*.parquet", head.display());
    let catalogue = head.join("concept_catalog.parquet");
    let with = DuckReader::open_with_catalog(&tiles, catalogue.to_str().unwrap()).unwrap();
    assert!(with.has_concept_labels());
    assert_eq!(all_rows(&with), all_rows(&duck));
    assert!(!DuckReader::open(&tiles).unwrap().has_concept_labels());
}

#[test]
fn a_head_without_the_file_has_no_view() {
    let head = emit_head("absent", false);
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    assert!(!duck.has_concept_labels());
    assert!(duck.collections().unwrap().is_empty());
    assert!(duck.collection_labels(C_MATERIALS).unwrap().is_empty());
    // The catalogue is there and reads as it always did.
    assert_eq!(duck.concept_label(GOLD).unwrap().as_deref(), Some("gold"));
    let tiles = format!("{}/tiles_*.parquet", head.display());
    let catalogue = head.join("concept_catalog.parquet");
    let with = DuckReader::open_with_catalog(&tiles, catalogue.to_str().unwrap()).unwrap();
    assert!(!with.has_concept_labels());
}

/// A layer with no labels file hides nothing, wherever it sits in the stack.
#[test]
fn a_layer_without_the_file_hides_nothing() {
    let with = emit_head("mixed-with", true);
    let without = emit_head("mixed-without", false);
    let alone = all_rows(&DuckReader::open_layers(&[with.as_path()]).unwrap());
    assert!(!alone.is_empty());
    for stack in [
        [with.as_path(), without.as_path()],
        [without.as_path(), with.as_path()],
    ] {
        let duck = DuckReader::open_layers(&stack).unwrap();
        assert!(duck.has_concept_labels());
        assert_eq!(all_rows(&duck), alone);
    }
    let neither = DuckReader::open_layers(&[without.as_path(), without.as_path()]).unwrap();
    assert!(!neither.has_concept_labels());
}

/// **The synonym layer.** An overlay holding nothing but extra `hidden` and
/// `alt` rows adds them to the base's concepts; the base's own labels, in every
/// language, stay. Two such overlays both count, in either order.
#[test]
fn a_synonym_overlay_adds_labels_without_restating_the_vocabulary() {
    let base = emit_head("syn-base", true);
    let synonyms = labels_only_layer(
        "syn-overlay",
        &[
            (C_MATERIALS, GOLD, "en", "hidden", "oir"),
            (C_MATERIALS, GOLD, "en", "hidden", "Au"),
            (C_MATERIALS, GOLD, "en", "alt", "aurum"), // already in the base
            (C_MATERIALS, GOLD, "en", "alt", "yellow metal"),
            (C_MATERIALS, STONE, "ga", "hidden", "cloch"),
        ],
    );
    let more = labels_only_layer(
        "syn-overlay-2",
        &[(C_MATERIALS, GOLD, "en", "hidden", "geld")],
    );

    let duck = DuckReader::open_layers(&[base.as_path(), synonyms.as_path()]).unwrap();
    assert!(duck.has_concept_labels());
    // A labels-only layer has no manifest here and none of the stores a facet
    // reads, so it does not stop an unfiltered facet taking its base set from
    // the full head's entry table.
    assert_eq!(duck.entry_table_is_universe(), Ok(()));
    assert_eq!(
        labels_of(&duck, C_MATERIALS, GOLD),
        triples(&[
            ("pref", "en", "gold"),
            ("pref", "ga", "ór"),
            ("alt", "en", "aurum"),
            ("alt", "en", "yellow metal"),
            ("hidden", "en", "Au"),
            ("hidden", "en", "oir"),
            ("note", "en", "The yellow precious metal."),
        ]),
        "the base's labels stay; the overlay's are added; a repeated one is one row"
    );
    assert_eq!(
        labels_of(&duck, C_MATERIALS, STONE),
        triples(&[("pref", "en", "stone"), ("hidden", "ga", "cloch")])
    );
    // The overlay's file states no tree; its rows read the base's.
    let rows = duck.collection_labels(C_MATERIALS).unwrap();
    for l in rows.iter().filter(|l| l.concept_id == GOLD) {
        assert_eq!(
            (l.parent_id.as_deref(), l.depth),
            (Some(METAL), Some(1)),
            "{l:?}"
        );
    }
    // Nothing else moved: every other concept, and the other collection, read
    // as the base alone.
    let alone = DuckReader::open_layers(&[base.as_path()]).unwrap();
    for (coll, concept) in [
        (C_MATERIALS, METAL),
        (C_MATERIALS, SILVER),
        (C_COLOURS, GOLD),
    ] {
        assert_eq!(
            labels_of(&duck, coll, concept),
            labels_of(&alone, coll, concept)
        );
    }
    assert_eq!(duck.collections().unwrap(), alone.collections().unwrap());
    // The catalogue is untouched by a labels-only layer.
    assert_eq!(duck.concept_label(GOLD).unwrap().as_deref(), Some("gold"));

    // Two synonym layers: the union, whatever the order.
    let expect = triples(&[
        ("hidden", "en", "Au"),
        ("hidden", "en", "geld"),
        ("hidden", "en", "oir"),
    ]);
    for stack in [
        [base.as_path(), synonyms.as_path(), more.as_path()],
        [base.as_path(), more.as_path(), synonyms.as_path()],
    ] {
        let duck = DuckReader::open_layers(&stack).unwrap();
        let hidden: Vec<_> = labels_of(&duck, C_MATERIALS, GOLD)
            .into_iter()
            .filter(|(kind, _, _)| kind == "hidden")
            .collect();
        assert_eq!(hidden, expect);
    }
}

/// **The correction layer.** One `pref` row replaces that label — that
/// collection, that concept, that language — and nothing else.
#[test]
fn a_correction_overlay_replaces_one_preferred_label() {
    let base = emit_head("fix-base", true);
    let fix = labels_only_layer(
        "fix-overlay",
        &[
            (C_MATERIALS, GOLD, "en", "pref", "gold (metal)"),
            (C_MATERIALS, GOLD, "en", "note", "Element 79."),
            (
                C_MATERIALS,
                C_MATERIALS,
                "en",
                "collection",
                "Materials and substances",
            ),
        ],
    );
    let duck = DuckReader::open_layers(&[base.as_path(), fix.as_path()]).unwrap();
    assert_eq!(
        labels_of(&duck, C_MATERIALS, GOLD),
        triples(&[
            ("pref", "en", "gold (metal)"),
            ("pref", "ga", "ór"),
            ("alt", "en", "aurum"),
            ("note", "en", "Element 79."),
        ]),
        "the English label and note are the overlay's; Irish and the synonym are the base's"
    );
    // The same concept in the other collection keeps its label.
    assert_eq!(
        labels_of(&duck, C_COLOURS, GOLD),
        triples(&[("pref", "en", "gold"), ("alt", "en", "golden")])
    );
    // The collection's English label is replaced like a concept's. (The base's
    // label has a language because its vocabulary is `SkosCollection` JSON; a
    // base label with NO language would remain beside the overlay's.)
    let rows = duck.collection_labels(C_MATERIALS).unwrap();
    assert_eq!(
        rows.iter()
            .filter(|l| l.kind == "collection")
            .map(|l| (l.lang.as_str(), l.text.as_str()))
            .collect::<Vec<_>>(),
        vec![("en", "Materials and substances")]
    );
    assert_eq!(
        duck.collections().unwrap()[0],
        CollectionInfo {
            id: C_MATERIALS.into(),
            label: Some("Materials and substances".into()),
            concepts: 4
        }
    );
    let gold = rows
        .iter()
        .find(|l| l.concept_id == GOLD && l.kind == "pref")
        .unwrap();
    assert_eq!(
        (gold.parent_id.as_deref(), gold.depth),
        (Some(METAL), Some(1))
    );

    // Under the base instead of over it, the correction loses.
    let under = DuckReader::open_layers(&[fix.as_path(), base.as_path()]).unwrap();
    let alone = DuckReader::open_layers(&[base.as_path()]).unwrap();
    assert_eq!(
        labels_of(&under, C_MATERIALS, GOLD)
            .into_iter()
            .filter(|(kind, _, _)| kind == "pref")
            .collect::<Vec<_>>(),
        triples(&[("pref", "en", "gold"), ("pref", "ga", "ór")])
    );
    assert_eq!(
        labels_of(&under, C_COLOURS, GOLD),
        labels_of(&alone, C_COLOURS, GOLD)
    );
}

/// The file is covered by the head's signature, and an overlay of labels alone
/// can itself be a signed head.
#[test]
fn the_labels_file_is_covered_by_the_signature() {
    let head = emit_head("signed", true);
    let signer = sign(&head, "signed-key");
    let strict = TrustPolicy::strict([signer]);
    let duck = DuckReader::open_layers_with_policy(&[head.as_path()], &strict).unwrap();
    assert!(duck.has_concept_labels());
    assert!(matches!(
        duck.layer_trust()[0].trust,
        HeadTrust::Verified { .. }
    ));

    // A signed labels-only overlay: sealed (manifest over its one file) and signed.
    let overlay = labels_only_layer(
        "signed-overlay",
        &[(C_MATERIALS, GOLD, "en", "hidden", "oir")],
    );
    let key = scratch("signed-overlay-key").join("signing.key");
    ros_madair_emit::seal_and_sign(&overlay, &key, None).unwrap();
    let overlay_signer = ros_madair_duck::SignerKey::from_multibase(
        &ros_madair_emit::SigningIdentity::load_or_create(&key)
            .unwrap()
            .public_key_multibase(),
    )
    .unwrap();
    let both = TrustPolicy::strict([signer, overlay_signer]);
    let duck = DuckReader::open_layers_with_policy(&[head.as_path(), overlay.as_path()], &both)
        .expect("a signed synonym overlay opens under a strict policy");
    assert!(labels_of(&duck, C_MATERIALS, GOLD).contains(&(
        "hidden".into(),
        "en".into(),
        "oir".into()
    )));

    // Alter the overlay's labels: refused.
    let file = overlay.join("concept_labels.parquet");
    let mut bytes = fs::read(&file).unwrap();
    bytes.extend_from_slice(b"tampered");
    fs::write(&file, &bytes).unwrap();
    let msg = err_of(DuckReader::open_layers(&[
        head.as_path(),
        overlay.as_path(),
    ]));
    assert!(msg.contains(&overlay.display().to_string()), "{msg}");

    // Alter the head's labels: refused, by the default policy too.
    let file = head.join("concept_labels.parquet");
    let original = fs::read(&file).unwrap();
    let mut bytes = original.clone();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x01;
    fs::write(&file, &bytes).unwrap();
    err_of(DuckReader::open_layers(&[head.as_path()]));
    fs::write(&file, &original).unwrap();
    DuckReader::open_layers(&[head.as_path()]).expect("restored");

    // A labels file dropped into a signed head that does not list one: refused.
    let bare = emit_head("signed-bare", false);
    sign(&bare, "signed-bare-key");
    DuckReader::open_layers(&[bare.as_path()]).expect("opens before the file is dropped in");
    fs::write(bare.join("concept_labels.parquet"), &original).unwrap();
    err_of(DuckReader::open_layers(&[bare.as_path()]));
}

/// **Slices.** `excise` writes the per-resource stores; it has never copied the
/// concept catalogue, so an offline slice carries no catalogue — and therefore
/// no labels file (the labels follow the catalogue). Pinned here so that a
/// change which starts carrying one is made to carry both.
#[test]
fn an_offline_slice_carries_neither_the_catalogue_nor_the_labels() {
    let head = emit_head("slice", true);
    sign(&head, "slice-key");
    let out = scratch("slice-out");
    let summary = export_offline_layers(&[LayerSpec::Local(head.clone())], BBOX, 100, 0, &out)
        .expect("export");
    assert_eq!(summary.seed, 3);
    let layer = &summary.layer_dirs[0];
    let has = |name: &str| layer.join(name).exists();
    assert!(has("tiles_slice.parquet"));
    assert_eq!(
        has("concept_labels.parquet"),
        has("concept_catalog.parquet"),
        "a slice that carries the catalogue must carry the labels, and only then"
    );
    assert!(
        !has("concept_catalog.parquet"),
        "today a slice carries no catalogue"
    );

    // The slice verifies and opens; it simply has no vocabulary views.
    let check = ros_madair_duck::verify_slice(&out).expect("verify_slice");
    assert!(!matches!(check, HeadTrust::Failed { .. }), "{check:?}");
    let slice = DuckReader::open_layers(&[out.as_path()]).expect("the slice opens");
    assert!(!slice.has_concept_labels());
    assert_eq!(slice.concept_label(GOLD).unwrap(), None);
    assert_eq!(slice.entry_resource_ids().unwrap().len(), 3);

    // A labels file added to the slice afterwards is an unlisted data file.
    fs::copy(
        head.join("concept_labels.parquet"),
        layer.join("concept_labels.parquet"),
    )
    .unwrap();
    err_of(DuckReader::open_layers(&[out.as_path()]));
}

// ---- HTTP (needs python3 + the httpfs extension; run with --ignored) --------------------

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_the_view_is_registered_from_the_judged_manifest_and_layers_compose() {
    let head = emit_head("h-base", true);
    let signer = sign(&head, "h-base-key");
    let local = all_rows(&DuckReader::open_layers(&[head.as_path()]).unwrap());
    let server = Server::start(&head);

    let duck = DuckReader::open_http_with_policy(&server.url, &TrustPolicy::strict([signer]))
        .expect("open_http");
    assert!(duck.has_concept_labels());
    assert_eq!(all_rows(&duck), local, "the same rows as the local reader");
    assert!(server.requests("/concept_labels.parquet") > 0);

    // A head whose manifest lists no labels file: no view, and a labels file on
    // the host beside it is never requested.
    let bare = emit_head("h-bare", false);
    fs::copy(
        head.join("concept_labels.parquet"),
        bare.join("concept_labels.parquet"),
    )
    .unwrap();
    let bare_server = Server::start(&bare);
    let duck = DuckReader::open_http(&bare_server.url).expect("open_http");
    assert!(!duck.has_concept_labels());
    assert!(duck.collections().unwrap().is_empty());
    assert_eq!(
        bare_server.requests("/concept_labels.parquet"),
        0,
        "unlisted: never requested"
    );

    // Layered: base + a sealed, signed synonym overlay.
    let overlay = labels_only_layer(
        "h-overlay",
        &[
            (C_MATERIALS, GOLD, "en", "hidden", "oir"),
            (C_MATERIALS, GOLD, "en", "pref", "gold (metal)"),
        ],
    );
    ros_madair_emit::seal_and_sign(
        &overlay,
        &scratch("h-overlay-key").join("signing.key"),
        None,
    )
    .unwrap();
    let overlay_server = Server::start(&overlay);
    let layered =
        DuckReader::open_http_layers(&[server.url.as_str(), overlay_server.url.as_str()]).unwrap();
    assert!(layered.has_concept_labels());
    assert_eq!(
        labels_of(&layered, C_MATERIALS, GOLD),
        triples(&[
            ("pref", "en", "gold (metal)"),
            ("pref", "ga", "ór"),
            ("alt", "en", "aurum"),
            ("hidden", "en", "oir"),
            ("note", "en", "The yellow precious metal."),
        ])
    );
    let with_bare =
        DuckReader::open_http_layers(&[server.url.as_str(), bare_server.url.as_str()]).unwrap();
    assert_eq!(
        all_rows(&with_bare),
        local,
        "a layer without the file hides nothing"
    );
}
