// SPDX-License-Identifier: AGPL-3.0-or-later
//! Timing harness for the native text index (docs/design/text-index.md).
//!
//! ```text
//! text_bench <head_dir | http://…> <graphs_dir> <cases.json> [--runs 20] [--warmup 3]
//!            [--http-log requests.jsonl]
//! ```
//!
//! `<head_dir>` is opened with `DuckReader::open_layers` (the app's path: the
//! FORMAT_VERSION and integrity gates, the reader's default settings); a URL is
//! opened with `DuckReader::open_http` (range reads, Parquet metadata cache off).
//! With `--http-log` (the JSONL log `bench/multihop/range_log_server.py` writes)
//! each case also reports the requests and body bytes it caused — use
//! `--runs 1 --warmup 0` to read them as the cost of ONE query.
//! `<graphs_dir>` holds the models' `*.json` (the emit input's `graphs/`).
//! `<cases.json>` is a list of cases:
//!
//! ```json
//! [{"id": "rare", "kind": "ids", "query": {"model": "<graph id>", "where": {"text": {"query": "x"}},
//!                                          "measures": ["select_ids"]}},
//!  {"id": "top20", "kind": "search", "text": "x", "prefix": false, "limit": 20,
//!   "model": "<graph id>", "filter": { …a Query, optional… }}]
//! ```
//!
//! `ids` runs `resolve_ids_linked`; `search` runs the ranked `DuckReader::search`.
//! Each case runs `warmup` unrecorded times, then `runs` timed times in the same
//! reader (warm: footers and data pages cached). Prints one JSON object per case:
//! p50 / p95 / min wall ms and the number of rows.

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::{DuckReader, SearchFilter, SearchOptions};
use ros_madair_handlers::default_registry;
use ros_madair_query::Query;
use serde_json::{json, Value};

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("text_bench: {msg}");
    std::process::exit(2)
}

fn load_graphs(dir: &Path) -> HashMap<String, StaticGraph> {
    let mut out = HashMap::new();
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| die(e)).flatten() {
        let p = entry.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let raw: Value = serde_json::from_slice(&std::fs::read(&p).unwrap_or_else(|e| die(e)))
            .unwrap_or_else(|e| die(e));
        let g = raw
            .get("graph")
            .and_then(|g| g.get(0))
            .cloned()
            .unwrap_or(raw);
        let mut g: StaticGraph = serde_json::from_value(g).unwrap_or_else(|e| die(e));
        g.build_indices();
        out.insert(g.graphid.clone(), g);
    }
    out
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        die("usage: text_bench <head_dir> <graphs_dir> <cases.json> [--runs N] [--warmup N]");
    }
    let mut runs = 20usize;
    let mut warmup = 3usize;
    let mut http_log: Option<String> = None;
    let mut i = 4;
    while i < args.len() {
        match args[i].as_str() {
            "--runs" => {
                i += 1;
                runs = args[i].parse().unwrap_or_else(|e| die(e));
            }
            "--warmup" => {
                i += 1;
                warmup = args[i].parse().unwrap_or_else(|e| die(e));
            }
            "--http-log" => {
                i += 1;
                http_log = Some(args[i].clone());
            }
            other => die(format!("unknown flag {other}")),
        }
        i += 1;
    }
    let graphs = load_graphs(Path::new(&args[2]));
    let all: Vec<&StaticGraph> = graphs.values().collect();
    let registry = default_registry();
    let cases: Vec<Value> =
        serde_json::from_slice(&std::fs::read(&args[3]).unwrap_or_else(|e| die(e)))
            .unwrap_or_else(|e| die(e));
    // (requests, body bytes) logged by the range server so far.
    let logged = || -> (usize, u64) {
        let Some(path) = &http_log else { return (0, 0) };
        std::thread::sleep(std::time::Duration::from_millis(50));
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let rows: Vec<Value> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        (
            rows.len(),
            rows.iter().filter_map(|r| r["bytes"].as_u64()).sum(),
        )
    };
    let opened = Instant::now();
    let duck = if args[1].starts_with("http://") || args[1].starts_with("https://") {
        DuckReader::open_http(&args[1])
    } else {
        DuckReader::open_layers(&[Path::new(&args[1])])
    }
    .unwrap_or_else(|e| die(e));
    let (open_requests, open_bytes) = logged();
    eprintln!(
        "opened in {:.1} ms ({open_requests} requests, {open_bytes} bytes logged); \
         text index: {}; unindexed: {:?}; docs: {}",
        opened.elapsed().as_secs_f64() * 1e3,
        duck.has_text_index(),
        duck.text_unindexed(),
        duck.text_stats().docs
    );
    let graph_of = |id: &str| {
        graphs
            .get(id)
            .unwrap_or_else(|| die(format!("no graph {id}")))
    };
    for case in &cases {
        let id = case["id"].as_str().unwrap_or("?");
        let filter: Option<Query> = case
            .get("filter")
            .filter(|f| !f.is_null())
            .map(|f| serde_json::from_value(f.clone()).unwrap_or_else(|e| die(e)));
        let query: Option<Query> = case
            .get("query")
            .map(|q| serde_json::from_value(q.clone()).unwrap_or_else(|e| die(e)));
        let run = || -> usize {
            match case["kind"].as_str() {
                Some("ids") => {
                    let q = query
                        .as_ref()
                        .unwrap_or_else(|| die("ids case needs `query`"));
                    let g = graph_of(q.model.as_id().unwrap_or_else(|| die("model by id")));
                    duck.resolve_ids_linked(q, g, &all, &registry)
                        .unwrap_or_else(|e| die(e))
                        .len()
                }
                Some("search") => {
                    let model = case["model"].as_str().map(graph_of);
                    let opts = SearchOptions {
                        prefix: case["prefix"].as_bool().unwrap_or(false),
                        limit: case["limit"].as_u64().unwrap_or(20) as usize,
                        model,
                        filter: filter.as_ref().map(|q| SearchFilter {
                            query: q,
                            graph: graph_of(q.model.as_id().unwrap_or_else(|| die("model by id"))),
                            linked: &all,
                            registry: &registry,
                        }),
                        ..Default::default()
                    };
                    let hits = duck
                        .search(case["text"].as_str().unwrap_or(""), &opts)
                        .unwrap_or_else(|e| die(e))
                        .hits;
                    // RM_PRINT_HITS=1: the hits themselves, to compare with another
                    // consumer of the same statement (the wasm crate under duckdb-wasm).
                    if std::env::var_os("RM_PRINT_HITS").is_some() {
                        let line: Vec<String> = hits
                            .iter()
                            .map(|h| format!("{}:{}", h.resource_id, h.score))
                            .collect();
                        eprintln!("HITS {id} {}", line.join(" "));
                    }
                    hits.len()
                }
                other => die(format!("case {id}: unknown kind {other:?}")),
            }
        };
        let (requests_before, bytes_before) = logged();
        for _ in 0..warmup {
            run();
        }
        let mut ms = Vec::with_capacity(runs);
        let mut rows = 0;
        for _ in 0..runs {
            let t = Instant::now();
            rows = run();
            ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut out = json!({"id": id, "rows": rows, "runs": runs,
                   "p50_ms": (percentile(&ms, 0.5) * 1000.0).round() / 1000.0,
                   "p95_ms": (percentile(&ms, 0.95) * 1000.0).round() / 1000.0,
                   "min_ms": (ms[0] * 1000.0).round() / 1000.0});
        if http_log.is_some() {
            let (requests, bytes) = logged();
            out["http_requests"] = json!(requests - requests_before);
            out["http_bytes"] = json!(bytes - bytes_before);
        }
        println!("{out}");
    }
}
