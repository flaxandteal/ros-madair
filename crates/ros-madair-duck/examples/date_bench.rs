// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Ordered-store timing harness** over a multihop benchmark corpus generated
//! with `gen_hop_corpus --dates` (see `docs/design/date-intervals.md`).
//!
//! ```text
//! cargo build --release -j2 -p ros-madair-duck --example date_bench
//! target/release/examples/date_bench <corpus_dir> [--threads N] [--out file.json]
//! ```
//!
//! Reports p50 / p95 over 20 warm runs (2 unrecorded warm-ups first), through
//! the public `DuckReader` API on a reader opened with `open_layers`:
//!
//! - date range counts on `Building.built` (edtf: years, months, days) and
//!   `Person.born` (date: days), at several widths;
//! - a number range count on `Person.height`;
//! - ordered facets on each of the three.

use std::path::{Path, PathBuf};
use std::time::Instant;

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_query::{Expr, FacetSpec, Measure, Query};
use serde_json::{json, Value};

const RUNS: usize = 20;
const WARMUPS: usize = 2;

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("date_bench: {msg}");
    std::process::exit(1)
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(
        &std::fs::read(p).unwrap_or_else(|e| die(format!("{}: {e}", p.display()))),
    )
    .unwrap_or_else(|e| die(format!("{}: {e}", p.display())))
}

fn load_graph(p: &Path) -> StaticGraph {
    let raw = read_json(p);
    let g = raw
        .get("graph")
        .and_then(|g| g.get(0))
        .cloned()
        .unwrap_or(raw);
    let mut g: StaticGraph = serde_json::from_value(g).unwrap_or_else(|e| die(e));
    g.build_indices();
    g
}

fn pct(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let rank = (p / 100.0 * (s.len() - 1) as f64).round() as usize;
    s[rank]
}

fn timed<T>(mut f: impl FnMut() -> T) -> (f64, f64, T) {
    for _ in 0..WARMUPS {
        f();
    }
    let mut ms = Vec::with_capacity(RUNS);
    let mut last = None;
    for _ in 0..RUNS {
        let t = Instant::now();
        last = Some(f());
        ms.push(t.elapsed().as_secs_f64() * 1e3);
    }
    (pct(&ms, 50.0), pct(&ms, 95.0), last.unwrap())
}

/// The two ends of a date range: the first day of `from`, the last day of `to`.
fn date_range(from: &str, to: &str) -> (i64, i64) {
    let lo = ros_madair_handlers::date_bounds("edtf", from).and_then(|b| b.lower);
    let hi = ros_madair_handlers::date_bounds("edtf", to).and_then(|b| b.upper);
    match (lo, hi) {
        (Some(lo), Some(hi)) => (lo, hi),
        _ => die(format!("bad date range {from}..{to}")),
    }
}

fn date_key(s: &str) -> i64 {
    date_range(s, s).0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut corpus_dir: Option<PathBuf> = None;
    let (mut threads, mut out) = (None, None);
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--threads" => {
                i += 1;
                threads = args.get(i).and_then(|v| v.parse::<usize>().ok());
            }
            "--out" => {
                i += 1;
                out = args.get(i).map(PathBuf::from);
            }
            a if corpus_dir.is_none() => corpus_dir = Some(PathBuf::from(a)),
            a => die(format!("unexpected arg {a}")),
        }
        i += 1;
    }
    let corpus_dir =
        corpus_dir.unwrap_or_else(|| die("usage: date_bench <corpus_dir> [--threads N] [--out f]"));
    let head = corpus_dir.join("head");
    let manifest: ros_madair_format::Manifest =
        serde_json::from_value(read_json(&head.join("manifest.json"))).unwrap_or_else(|e| die(e));
    let registry = ros_madair_handlers::registry_from_declarations(&manifest.handlers)
        .unwrap_or_else(|e| die(e));
    let graph = |name: &str| load_graph(&corpus_dir.join(format!("input/graphs/{name}.json")));
    let (building, person) = (graph("building"), graph("person"));

    let reader = DuckReader::open_layers(&[head.as_path()]).unwrap_or_else(|e| die(e));
    if let Some(n) = threads {
        reader.set_threads(n).unwrap_or_else(|e| die(e));
    }
    let threads = reader.threads().unwrap_or_else(|e| die(e));
    println!(
        "corpus {} | threads {threads} | {RUNS} warm runs",
        corpus_dir.display()
    );

    let range = |path: &str, (lo, hi): (i64, i64)| Expr::Range {
        path: path.into(),
        lo,
        hi,
    };
    let num = |v: f64| ros_madair_handlers::quantize_number(v, 6).unwrap();
    let ordered = |field: &str, boundaries: Vec<i64>| FacetSpec::Ordered {
        field: field.into(),
        boundaries,
    };
    let centuries: Vec<i64> = (-12..=8).map(|c| date_key(&year4(c * 100))).collect();
    let decades: Vec<i64> = (190..=201).map(|d| date_key(&year4(d * 10))).collect();
    let heights: Vec<i64> = (15..=19).map(|h| num(h as f64 * 10.0)).collect();

    // (label, model graph, where, facet)
    let cases: Vec<(&str, &StaticGraph, Option<Expr>, Option<FacetSpec>)> = vec![
        (
            "built in 0800 (one year)",
            &building,
            Some(range("built", date_range("0800", "0800"))),
            None,
        ),
        (
            "built 0800..0809 (a decade)",
            &building,
            Some(range("built", date_range("0800", "0809"))),
            None,
        ),
        (
            "built -0500..-0401 (a century)",
            &building,
            Some(range("built", date_range("-0500", "-0401"))),
            None,
        ),
        (
            "built -1200..0812 (everything)",
            &building,
            Some(range("built", date_range("-1200", "0812"))),
            None,
        ),
        (
            "built 0812-03..0812-06 (four months)",
            &building,
            Some(range("built", date_range("0812-03", "0812-06"))),
            None,
        ),
        (
            "born 1970 (one year)",
            &person,
            Some(range("born", date_range("1970", "1970"))),
            None,
        ),
        (
            "born 1970-06-15 (one day)",
            &person,
            Some(range("born", date_range("1970-06-15", "1970-06-15"))),
            None,
        ),
        (
            "height 150.0..160.0 (number)",
            &person,
            Some(Expr::Range {
                path: "height".into(),
                lo: num(150.0),
                hi: num(160.0),
            }),
            None,
        ),
        (
            "height = 171.3 (number)",
            &person,
            Some(Expr::Range {
                path: "height".into(),
                lo: num(171.3),
                hi: num(171.3),
            }),
            None,
        ),
        (
            "facet built by century / all Buildings",
            &building,
            None,
            Some(ordered("built", centuries.clone())),
        ),
        (
            "facet built by century / built -0500..-0401",
            &building,
            Some(range("built", date_range("-0500", "-0401"))),
            Some(ordered("built", centuries)),
        ),
        (
            "facet born by decade / all Persons",
            &person,
            None,
            Some(ordered("born", decades)),
        ),
        (
            "facet height by 10 / all Persons",
            &person,
            None,
            Some(ordered("height", heights)),
        ),
    ];

    println!(
        "{:<48} {:>9} {:>10} {:>10} {:>10} {:>10}  buckets",
        "case", "total", "count p50", "count p95", "facet p50", "facet p95"
    );
    let mut records = Vec::new();
    for (label, g, w, facet) in cases {
        let q = Query {
            model: g.graphid.as_str().into(),
            r#where: w,
            measures: vec![Measure::CountRecords],
            limit: None,
        };
        let (c50, c95, n) = timed(|| {
            reader
                .count_records(&q, g, &registry)
                .unwrap_or_else(|e| die(format!("{label}: {e}")))
        });
        let mut rec = json!({
            "case": label, "total": n, "threads": threads,
            "count_p50_ms": (c50 * 100.0).round() / 100.0, "count_p95_ms": (c95 * 100.0).round() / 100.0,
        });
        let mut tail = String::new();
        let (mut f50s, mut f95s) = ("-".to_string(), "-".to_string());
        if let Some(spec) = facet {
            let specs = [spec];
            let (f50, f95, r) = timed(|| {
                reader
                    .facet_counts(&q, g, &registry, &specs)
                    .unwrap_or_else(|e| die(format!("{label}: {e}")))
            });
            f50s = format!("{f50:.2}");
            f95s = format!("{f95:.2}");
            let sum: u64 = r.facets[0].buckets.iter().map(|b| b.count).sum();
            tail = format!(
                "{} buckets, counts sum {sum}, missing {}",
                r.facets[0].buckets.len(),
                r.facets[0].missing
            );
            rec["facet_p50_ms"] = json!((f50 * 100.0).round() / 100.0);
            rec["facet_p95_ms"] = json!((f95 * 100.0).round() / 100.0);
            rec["bucket_count_sum"] = json!(sum);
            rec["facets"] = json!(r);
        }
        println!("{label:<48} {n:>9} {c50:>10.2} {c95:>10.2} {f50s:>10} {f95s:>10}  {tail}");
        records.push(rec);
    }
    if let Some(out) = out {
        std::fs::write(&out, serde_json::to_vec_pretty(&records).unwrap())
            .unwrap_or_else(|e| die(e));
        println!("wrote {}", out.display());
    }
}

fn year4(y: i64) -> String {
    format!("{}{:04}", if y < 0 { "-" } else { "" }, y.abs())
}
