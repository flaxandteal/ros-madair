// SPDX-License-Identifier: AGPL-3.0-or-later
//! The ONNX supplier against reference embeddings from another runtime (the
//! term-resolution spike's PyTorch `sentence-transformers` cache).
//!
//! Needs a model, so it is `#[ignore]`d and skips cleanly without one:
//!
//! ```text
//! RM_EMBED_MODEL=<dir with model.onnx, tokenizer.json, rm-embed.json> \
//! RM_EMBED_REFERENCE=<reference.jsonl: {"text": …, "vec": [f32 …]} per line> \
//!   cargo test --release -p ros-madair-embed --features onnx --test onnx_parity -- --ignored --nocapture
//! ```
#![cfg(feature = "onnx")]

use std::path::PathBuf;

use ros_madair_embed::OnnxEmbedder;
use ros_madair_format::term_vectors::{quantize, Embedder, SCALE};

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    dot / (na * nb)
}

#[test]
#[ignore = "needs RM_EMBED_MODEL (a local model directory)"]
fn onnx_embeddings_agree_with_the_reference_runtime() {
    let Some(model) = std::env::var_os("RM_EMBED_MODEL").map(PathBuf::from) else {
        eprintln!("skipped: RM_EMBED_MODEL is not set");
        return;
    };
    let embedder = OnnxEmbedder::open(&model, 2).expect("open the model");
    let space = embedder.space().clone();
    eprintln!(
        "model {} dim {} sha256 {:?}",
        space.model, space.dim, space.model_sha256
    );

    // Whatever the reference, the contract: unit length, deterministic,
    // identical text → identical vector whatever it is batched with.
    let texts = [
        "gold",
        "obsidian",
        "A soft yellow precious metal used for coins.",
        "gold",
    ];
    let v = embedder.embed(&texts).unwrap();
    assert_eq!(v.len(), 4);
    for x in &v {
        assert_eq!(x.len(), space.dim);
        let n: f32 = x.iter().map(|a| a * a).sum::<f32>().sqrt();
        assert!((n - 1.0).abs() < 1e-4, "not unit length: {n}");
    }
    let alone = embedder.embed(&["gold"]).unwrap();
    assert!(
        cosine(&v[0], &alone[0]) > 0.9999,
        "padding changed the vector"
    );
    assert_eq!(
        quantize(&v[0], SCALE),
        quantize(&v[3], SCALE),
        "identical strings must quantise identically"
    );
    assert!(
        cosine(&v[0], &v[2]) > cosine(&v[1], &v[2]),
        "gold should be nearer its definition than obsidian is"
    );

    let Some(reference) = std::env::var_os("RM_EMBED_REFERENCE").map(PathBuf::from) else {
        eprintln!("no RM_EMBED_REFERENCE: contract checked, parity not");
        return;
    };
    let text = std::fs::read_to_string(&reference).expect("reference file");
    let mut rows: Vec<(String, Vec<f32>)> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).expect("json line");
        let t = v["text"].as_str().expect("text").to_string();
        let vec: Vec<f32> = v["vec"]
            .as_array()
            .expect("vec")
            .iter()
            .map(|x| x.as_f64().unwrap() as f32)
            .collect();
        rows.push((t, vec));
    }
    assert!(!rows.is_empty());
    let started = std::time::Instant::now();
    let ours = embedder
        .embed(&rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>())
        .unwrap();
    let took = started.elapsed();
    let mut worst = (1.0f32, String::new());
    let mut sum = 0f64;
    let mut worst_q = 1.0f32;
    for ((t, want), got) in rows.iter().zip(&ours) {
        let c = cosine(want, got);
        sum += c as f64;
        if c < worst.0 {
            worst = (c, t.clone());
        }
        let q: Vec<f32> = quantize(got, SCALE).iter().map(|x| *x as f32).collect();
        worst_q = worst_q.min(cosine(want, &q));
    }
    eprintln!(
        "{} texts in {:.2}s: mean cosine {:.6}, min {:.6} ({:?}); min after int8 {:.6}",
        rows.len(),
        took.as_secs_f64(),
        sum / rows.len() as f64,
        worst.0,
        worst.1.chars().take(60).collect::<String>(),
        worst_q
    );
    assert!(
        worst.0 >= 0.99,
        "ONNX and the reference disagree: cosine {} on {:?}",
        worst.0,
        worst.1
    );
}
