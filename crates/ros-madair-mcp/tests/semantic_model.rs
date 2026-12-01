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
