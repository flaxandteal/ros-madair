// SPDX-License-Identifier: AGPL-3.0-or-later
//! Embed a file of texts with the supplier exactly as the emitter and the MCP
//! server do (same tokenizer, pooling and normalisation), for bench scripts.
//!
//! ```text
//! cargo run -j2 --release -p ros-madair-embed --features onnx --example embed_lines -- <model dir> <in.jsonl> <out prefix>
//! ```
//!
//! `in.jsonl`: one JSON string per line. Writes `<out>.f32` (little-endian
//! f32, row-major, one L2-normalised row per line) and `<out>.json`
//! (`{"model", "dim", "n", "seconds", "pieces": [[[piece, …], …], …]}`: per
//! text, per word, the tokenizer's pieces).

use std::io::Write;
use std::path::Path;

use ros_madair_embed::OnnxEmbedder;
use ros_madair_format::term_vectors::Embedder;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("usage: embed_lines <model dir> <in.jsonl> <out prefix>".into());
    }
    let embedder = OnnxEmbedder::open(Path::new(&args[0]), 2)?;
    let input = std::fs::read_to_string(&args[1]).map_err(|e| format!("{}: {e}", args[1]))?;
    let texts: Vec<String> = input
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<String>(l).map_err(|e| format!("{}: {e}", args[1])))
        .collect::<Result<_, _>>()?;
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let started = std::time::Instant::now();
    let vectors = embedder.embed(&refs)?;
    let seconds = started.elapsed().as_secs_f64();
    let mut bytes = Vec::with_capacity(vectors.len() * embedder.space().dim * 4);
    for v in &vectors {
        for x in v {
            bytes.extend_from_slice(&x.to_le_bytes());
        }
    }
    std::fs::File::create(format!("{}.f32", args[2]))
        .and_then(|mut f| f.write_all(&bytes))
        .map_err(|e| format!("{}.f32: {e}", args[2]))?;
    let pieces: Vec<_> = refs.iter().map(|t| embedder.pieces(t)).collect();
    let meta = serde_json::json!({
        "model": embedder.space().model, "dim": embedder.space().dim, "n": vectors.len(),
        "seconds": seconds, "pieces": pieces,
    });
    std::fs::write(format!("{}.json", args[2]), meta.to_string())
        .map_err(|e| format!("{}.json: {e}", args[2]))?;
    eprintln!(
        "{} texts, dim {}, {:.2} s",
        vectors.len(),
        embedder.space().dim,
        seconds
    );
    Ok(())
}
