// SPDX-License-Identifier: AGPL-3.0-or-later
//! Step 2 of the vector-channel measurement
//! (`crates/ros-madair-resolve/examples/vector_eval.rs`): give every listed
//! text its vector.
//!
//! ```text
//! term_vectors_dump <model dir> <texts.tsv> <out.tsv> [--head <head dir>] [--threads <n>]
//! ```
//!
//! `texts.tsv` lines are `KIND<TAB>"json string"`, KIND one of
//!
//! | | |
//! |---|---|
//! | `L` | a label string: its STORED vector (int8) |
//! | `N` | a note string: its STORED vector (int8) |
//! | `Q` | a query text for the label channel (float32, the model's label prefix) |
//! | `D` | a query text for the note channel (float32, the model's note prefix) |
//!
//! Every `L` and `Q` text is also written as a `P` line: the word pieces the
//! model's tokenizer cuts it into (`P<TAB>"text"<TAB>[["per","sp","ex"]]`).
//!
//! With `--head`, an `L` or `N` string the head's `terms_vectors.parquet`
//! carries is READ FROM THAT FILE (through the reader, so the layer rule and
//! the verify gate apply); only the rest are embedded and quantised here. The
//! `#` header lines of the output say how many came from where, and what the
//! embedding cost.
//!
//! Output lines: `KIND<TAB>"json string"<TAB>hex` (int8 bytes, or float32
//! little-endian).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use ros_madair_duck::DuckReader;
use ros_madair_embed::OnnxEmbedder;
use ros_madair_format::term_vectors::{quantize, Embedder};

fn hex(bytes: impl Iterator<Item = u8>) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        eprintln!("usage: term_vectors_dump <model dir> <texts.tsv> <out.tsv> [--head <head dir>] [--threads <n>]");
        std::process::exit(2);
    }
    let mut head: Option<PathBuf> = None;
    let mut threads = 0usize;
    let mut i = 3;
    while i < args.len() {
        match args[i].as_str() {
            "--head" => {
                i += 1;
                head = args.get(i).map(PathBuf::from);
            }
            "--threads" => {
                i += 1;
                threads = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            other => panic!("unknown argument {other}"),
        }
        i += 1;
    }
    let started = Instant::now();
    let embedder = OnnxEmbedder::open(Path::new(&args[0]), threads).expect("open the model");
    let load = started.elapsed();
    let space = embedder.space().clone();

    let stored = head.as_ref().map(|dir| {
        let reader = DuckReader::open_layers(&[dir.as_path()]).expect("open the head");
        let load = reader
            .term_vectors(Some(&space))
            .expect("read the head's vectors");
        for l in &load.layers {
            eprintln!("layer {}: {:?}", l.layer, l.status);
        }
        load.vectors
            .expect("the head carries no vectors in this model's space")
    });

    let mut texts: Vec<(char, String)> = Vec::new();
    for line in std::io::BufReader::new(std::fs::File::open(&args[1]).expect("texts file")).lines()
    {
        let line = line.unwrap();
        let Some((kind, json)) = line.split_once('\t') else {
            continue;
        };
        texts.push((
            kind.chars().next().unwrap(),
            serde_json::from_str(json).expect("json string"),
        ));
    }

    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[2]).expect("create output"));
    let mut lines: Vec<String> = Vec::new();
    let mut from_head = [0usize; 2];
    let mut embedded = [0usize; 2];
    let mut pending: Vec<(char, String, String)> = Vec::new(); // kind, text, text to embed
    for (kind, text) in &texts {
        match kind {
            'L' | 'N' => {
                let found = stored.as_ref().and_then(|v| {
                    if *kind == 'L' {
                        v.label(text)
                    } else {
                        v.note(text)
                    }
                });
                match found {
                    Some(v) => {
                        from_head[(*kind == 'N') as usize] += 1;
                        lines.push(format!(
                            "{kind}\t{}\t{}",
                            serde_json::to_string(text).unwrap(),
                            hex(v.iter().map(|x| *x as u8))
                        ));
                    }
                    None => {
                        embedded[(*kind == 'N') as usize] += 1;
                        pending.push((*kind, text.clone(), text.clone()));
                    }
                }
            }
            'Q' => pending.push((
                'Q',
                text.clone(),
                format!("{}{}", space.query_prefix_label, text),
            )),
            'D' => pending.push((
                'D',
                text.clone(),
                format!("{}{}", space.query_prefix_note, text),
            )),
            _ => {}
        }
    }
    let started = Instant::now();
    let inputs: Vec<&str> = pending.iter().map(|p| p.2.as_str()).collect();
    let vectors = embedder.embed(&inputs).expect("embed");
    let batch = started.elapsed();
    for ((kind, text, _), v) in pending.iter().zip(&vectors) {
        let h = match kind {
            'L' | 'N' => hex(quantize(v, space.scale).iter().map(|x| *x as u8)),
            _ => hex(v.iter().flat_map(|x| x.to_le_bytes())),
        };
        lines.push(format!(
            "{kind}\t{}\t{h}",
            serde_json::to_string(text).unwrap()
        ));
    }
    // One at a time, as a server embeds a guess: the label-channel query texts.
    let singles: Vec<&str> = pending
        .iter()
        .filter(|p| p.0 == 'Q')
        .map(|p| p.2.as_str())
        .take(200)
        .collect();
    let started = Instant::now();
    for t in &singles {
        embedder.embed(&[t]).expect("embed");
    }
    let single = started.elapsed();

    writeln!(
        out,
        "# model {} ({} d), weights sha256 {}",
        space.model,
        space.dim,
        space.model_sha256.clone().unwrap_or_default()
    )
    .unwrap();
    writeln!(
        out,
        "# stored vectors read from the head's terms_vectors.parquet: {} labels, {} notes; embedded here because the head does not carry the string: {} labels, {} notes",
        from_head[0], from_head[1], embedded[0], embedded[1]
    )
    .unwrap();
    writeln!(
        out,
        "# model load {:.2} s; {} texts embedded in one pass in {:.2} s; one text at a time: {:.2} ms each (mean of {})",
        load.as_secs_f64(),
        pending.len(),
        batch.as_secs_f64(),
        if singles.is_empty() { 0.0 } else { single.as_secs_f64() * 1000.0 / singles.len() as f64 },
        singles.len()
    )
    .unwrap();
    for l in lines {
        writeln!(out, "{l}").unwrap();
    }
    // How the tokenizer cuts each label string and each label-channel query
    // text into pieces (`P` lines), for the subword-artefact check.
    let mut cut = 0usize;
    for (kind, text) in &texts {
        if !matches!(kind, 'L' | 'Q') {
            continue;
        }
        if let Some(pieces) = embedder.pieces(text) {
            cut += 1;
            writeln!(
                out,
                "P\t{}\t{}",
                serde_json::to_string(text).unwrap(),
                serde_json::to_string(&pieces).unwrap()
            )
            .unwrap();
        }
    }
    eprintln!("{}: {cut} texts with their word pieces", args[2]);
    eprintln!(
        "{}: {} from the head, {} embedded; batch {:.2}s",
        args[2],
        from_head[0] + from_head[1],
        pending.len(),
        batch.as_secs_f64()
    );
}
