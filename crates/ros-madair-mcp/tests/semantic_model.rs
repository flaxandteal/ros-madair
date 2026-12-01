// SPDX-License-Identifier: AGPL-3.0-or-later
//! The semantic channel with a REAL model, end to end: emit the fixture head,
//! embed its strings with the ONNX supplier, serve it, guess by meaning.
//!
//! Needs a model directory, so it is feature-gated, `#[ignore]`d, and skips
//! cleanly without one:
//!
//! ```text
//! RM_EMBED_MODEL=<dir with model.onnx, tokenizer.json, rm-embed.json> \
//!   cargo test --release -p ros-madair-mcp --features vectors --test semantic_model -- --ignored --nocapture
//! ```
//!
//! The assertions are ones any reasonable sentence model should meet on the
//! fixture's nine concepts; the model-free behaviour is in `tests/semantic.rs`.
#![cfg(feature = "vectors")]

use std::path::PathBuf;

use ros_madair_duck::TrustPolicy;
use ros_madair_embed::OnnxEmbedder;
use ros_madair_emit::vectors::add_term_vectors;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::call;
use serde_json::{json, Value};

#[path = "support/fixture.rs"]
mod fixture;
use fixture::*;

fn slot<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["needs_choice"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["slot"] == name))
        .unwrap_or_else(|| panic!("no pending slot {name} in {v}"))
}

#[test]
#[ignore = "needs RM_EMBED_MODEL (a local model directory)"]
fn a_real_model_ranks_by_meaning_and_resolves_nothing_by_it() {
    let Some(model) = std::env::var_os("RM_EMBED_MODEL").map(PathBuf::from) else {
        eprintln!("skipped: RM_EMBED_MODEL is not set");
        return;
    };
    let head = emit("semantic-model", None, true, false);
    let input = head.1.parent().unwrap().to_path_buf();
    let (stats, _) = add_term_vectors(
        &head.0,
        Some(&input),
        &OnnxEmbedder::open(&model, 2).expect("model"),
    )
    .unwrap();
    let stats = stats.expect("strings to embed");
    eprintln!(
        "{} label + {} note vectors, {} d",
        stats.labels, stats.notes, stats.space.dim
    );

    let mut s = Session::open(&Config {
        layers: vec![head.0.clone()],
        graphs: vec![head.1.clone()],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open");
    assert!(s
        .enable_vectors(Box::new(OnnxEmbedder::open(&model, 2).expect("model")))
        .unwrap());
    let ask =
        |args: Value| call(&s, "query", args.clone()).unwrap_or_else(|e| panic!("{args}: {e}"));
    let material = |value: Value| json!({"model": "Site", "where": {"concept": {"path": "material", "value": value}}});

    // Spelling resolves what it always did.
    let v = ask(material(json!({"guess": "gold", "under": "metal"})));
    assert_eq!(
        v["resolved_as"]["where"]["concept"]["value"], GOLD_METAL,
        "{v}"
    );
    let v = ask(material(json!({"guess": "aurum"})));
    assert_eq!(
        v["resolved_as"]["where"]["concept"]["value"], GOLD_METAL,
        "{v}"
    );

    // A description finds the term whose scope note says it; never resolved.
    let v = ask(material(
        json!({"guess": "a mixture of copper with tin", "kind": "description"}),
    ));
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "described");
    assert_eq!(pending["candidates"][0]["id"], BRONZE, "{pending}");
    assert_eq!(pending["candidates"][0]["match"], "note-vector");

    // A word that is no label: offered by meaning, with `match`, not taken.
    let v = ask(material(json!({"guess": "rock"})));
    assert_eq!(
        v["status"], "needs_choice",
        "a vector match must not resolve: {v}"
    );
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "unmatched");
    let c = pending["candidates"].as_array().unwrap();
    assert!(c.iter().all(|x| x.get("match").is_some()));
    let stone = c
        .iter()
        .position(|x| x["id"] == STONE)
        .expect("stone is listed");
    assert!(
        stone < 3,
        "stone should be near the top for `rock`: {pending}"
    );
    assert_eq!(c[stone]["match"], "label-vector");

    // A field by what it means.
    let v = ask(
        json!({"model": "Site", "where": {"concept": {"path": {"guess": "what it is made of"}, "value": "stone"}}}),
    );
    let pending = slot(&v, "where.concept.path");
    assert_eq!(pending["status"], "unmatched");
    let ids: Vec<&str> = pending["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(
        ids[..2].contains(&"material") || ids[..2].contains(&"material_type"),
        "{ids:?}"
    );
    assert_eq!(v["semantic"]["model"], stats.space.model);
}

/// The fault this floor was built for, with the real model: `perspex` is a
/// word `bge-small-en-v1.5` has no entry for (its tokenizer cuts it into
/// `per`, `sp`, `ex`), so its nearest labels are its spelling lookalikes
/// (perspiration 0.73, perlite 0.72, peroba 0.68: `bench/terms/results/vectors.md`).
/// They were offered as matches by MEANING. Now nothing is, and the answer
/// says so; a word the model does know still finds its synonym.
#[test]
#[ignore = "needs RM_EMBED_MODEL (a local model directory)"]
fn perspex_is_answered_nothing_close_and_not_with_its_lookalikes() {
    let Some(model) = std::env::var_os("RM_EMBED_MODEL").map(PathBuf::from) else {
        eprintln!("skipped: RM_EMBED_MODEL is not set");
        return;
    };
    // The fixture's vocabulary plus the lookalikes, and three real answers.
    let mut vocab = vocabulary();
    let extra = [
        "perspiration",
        "peroba",
        "persimmon",
        "perlite",
        "pepper",
        "dispersant",
        "polymethyl methacrylate",
        "polyvinyl chloride",
        "gasoline",
    ];
    for (n, label) in extra.iter().enumerate() {
        vocab[0]["concepts"].as_array_mut().unwrap().push(json!({
            "id": format!("c0000000-0000-4000-8000-0000000001{n:02}"),
            "prefLabel": {"en": label},
        }));
    }
    let head = emit_with("semantic-perspex", None, Some(vocab), false);
    let input = head.1.parent().unwrap().to_path_buf();
    add_term_vectors(
        &head.0,
        Some(&input),
        &OnnxEmbedder::open(&model, 2).expect("model"),
    )
    .unwrap();
    let mut s = Session::open(&Config {
        layers: vec![head.0.clone()],
        graphs: vec![head.1.clone()],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open");
    assert!(s
        .enable_vectors(Box::new(OnnxEmbedder::open(&model, 2).expect("model")))
        .unwrap());
    if s.semantic.floor.is_none() {
        eprintln!(
            "skipped: no similarity floor is calibrated for this model ({})",
            s.semantic.status_json()["model"]
        );
        return;
    }
    let ask =
        |args: Value| call(&s, "query", args.clone()).unwrap_or_else(|e| panic!("{args}: {e}"));
    let material = |value: Value| json!({"model": "Site", "where": {"concept": {"path": "material", "value": value}}});
    let listed = |pending: &Value| -> Vec<(String, String)> {
        pending["candidates"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|c| {
                        (
                            c["label"].as_str().unwrap_or("").to_string(),
                            c["match"].as_str().unwrap_or("").to_string(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    };

    let v = ask(material(json!({"guess": "perspex"})));
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "unmatched", "{pending}");
    let got = listed(pending);
    eprintln!("perspex: {got:?}\n{}", pending["note"]);
    assert!(
        got.iter().all(|(_, how)| how == "lexical"),
        "nothing may be offered for perspex by meaning: {got:?}"
    );
    for lookalike in [
        "perspiration",
        "peroba",
        "persimmon",
        "perlite",
        "dispersant",
    ] {
        assert!(
            got.iter().all(|(label, _)| label != lookalike),
            "{lookalike} is a lookalike of perspex, not a match: {got:?}"
        );
    }
    assert!(
        pending["note"].as_str().unwrap().contains("othing close")
            || pending["note"].as_str().unwrap().contains("NOTHING CLOSE"),
        "{pending}"
    );

    // What the caller is told to do works: its own other names for the thing.
    let v = ask(material(
        json!({"guess": ["perspex", "acrylic", "polymethyl methacrylate"]}),
    ));
    assert_eq!(
        v["resolved_as"]["slots"][0]["label"], "polymethyl methacrylate",
        "the caller's alternative resolves on spelling: {v}"
    );

    // Words the model knows still reach their synonym by meaning (never
    // resolved): the floor does not cost these.
    for (guess, want) in [("PVC", "polyvinyl chloride"), ("petrol", "gasoline")] {
        let v = ask(material(json!({"guess": guess})));
        let pending = slot(&v, "where.concept.value");
        let got = listed(pending);
        eprintln!("{guess}: {got:?}");
        assert!(
            got.iter()
                .any(|(label, how)| label == want && how == "label-vector"),
            "{guess} should be offered {want} by meaning: {got:?}"
        );
    }
}
