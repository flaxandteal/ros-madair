// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Facet timing harness** over a multihop benchmark corpus
//! (`bench/multihop/SPEC.md`; see `docs/design/facets.md`).
//!
//! ```text
//! cargo build --release -j2 -p ros-madair-duck --example facet_bench
//! target/release/examples/facet_bench <corpus_dir> [--threads N] [--overlay <dir>] [--out file.json]
//! target/release/examples/facet_bench <corpus_dir> --make-overlay <dir> [--overlay-size N]
//! ```
//!
//! For each case it reports, as p50 / p95 over 20 warm runs (2 unrecorded
//! warm-ups first), through the public `DuckReader` API on a reader opened with
//! `open_layers` (the app's path):
//!
//! - `count`: `count_records_linked` of the query — what resolving the matching
//!   set costs on its own;
//! - `facet`: `facet_counts_linked` of the query with the case's facet(s) — the
//!   matching set plus the grouped counts, in one statement. For a query with
//!   no `where` its base set is the entry table when the reader says the head
//!   allows it (`entry_table_is_universe`, printed first), else the tiles;
//! - `tiles`: the same through `facet_counts_from_tiles` — the base set forced
//!   to the tiles, which is what `facet` was before the entry table became the
//!   default for a full head. Its answer must equal `facet`'s;
//! - `ref`: the same through `facet_counts_reference_plan` — the statement as it
//!   was before a query with no `where` was special-cased (base set from the
//!   tiles, every facet store semijoined to it). Its answer must equal `facet`'s;
//! - `entry`: the same through `facet_counts_from_entry_table` (the base set of
//!   a query with no `where` from the entry table). Whether its answer equals
//!   `facet`'s is reported (`=` / `DIFFERS`): it need not on a corpus that has
//!   resources with no tiles.
//!
//! `--overlay <dir>` opens `[head, dir]` as a two-layer reader, to measure what
//! layer composition costs. `--make-overlay <dir>` writes such an overlay with
//! the real emitter: every k-th Building's profile tile re-emitted with its role
//! set to `Depot` and its keyholder list cleared (default 1000 buildings).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_query::{Expr, FacetSpec, Measure, Query};
use serde_json::{json, Value};

const RUNS: usize = 20;
const WARMUPS: usize = 2;

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("facet_bench: {msg}");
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

/// p50 / p95 ms of `f` over [`RUNS`] runs after [`WARMUPS`], and its last value.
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

struct Corpus {
    graphs: Vec<StaticGraph>,
    gid: HashMap<String, String>,
    registry: ros_madair_handlers::ExtensionTypeRegistry,
}
impl Corpus {
    fn around(&self, model: &str) -> (&StaticGraph, Vec<&StaticGraph>) {
        let id = &self.gid[model];
        (
            self.graphs
                .iter()
                .find(|g| g.graphid == *id)
                .unwrap_or_else(|| die(format!("no graph {model}"))),
            self.graphs.iter().filter(|g| g.graphid != *id).collect(),
        )
    }
    fn query(&self, model: &str, w: Option<Expr>) -> Query {
        Query {
            model: self.gid[model].as_str().into(),
            r#where: w,
            measures: vec![Measure::CountRecords],
            limit: None,
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut corpus_dir: Option<PathBuf> = None;
    let (mut threads, mut overlay, mut make_overlay, mut out) = (None, None, None, None);
    let mut overlay_size = 1000usize;
    let mut i = 1;
    let next = |i: &mut usize| -> String {
        *i += 1;
        args.get(*i)
            .cloned()
            .unwrap_or_else(|| die(format!("{} needs a value", args[*i - 1])))
    };
    while i < args.len() {
        match args[i].as_str() {
            "--threads" => threads = Some(next(&mut i).parse::<usize>().unwrap_or_else(|e| die(e))),
            "--overlay" => overlay = Some(PathBuf::from(next(&mut i))),
            "--make-overlay" => make_overlay = Some(PathBuf::from(next(&mut i))),
            "--overlay-size" => overlay_size = next(&mut i).parse().unwrap_or_else(|e| die(e)),
            "--out" => out = Some(PathBuf::from(next(&mut i))),
            a if corpus_dir.is_none() => corpus_dir = Some(PathBuf::from(a)),
            a => die(format!("unexpected arg {a}")),
        }
        i += 1;
    }
    let corpus_dir = corpus_dir
        .unwrap_or_else(|| die("usage: facet_bench <corpus_dir> [--threads N] [--overlay dir]"));
    let head = corpus_dir.join("head");
    let params = read_json(&corpus_dir.join("params.json"));
    let manifest: ros_madair_format::Manifest =
        serde_json::from_value(read_json(&head.join("manifest.json"))).unwrap_or_else(|e| die(e));
    let mut graph_files: Vec<PathBuf> = std::fs::read_dir(corpus_dir.join("input/graphs"))
        .unwrap_or_else(|e| die(e))
        .map(|e| e.unwrap().path())
        .collect();
    graph_files.sort();
    let corpus = Corpus {
        graphs: graph_files.iter().map(|p| load_graph(p)).collect(),
        gid: params["graph_ids"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
            .collect(),
        registry: ros_madair_handlers::registry_from_declarations(&manifest.handlers)
            .unwrap_or_else(|e| die(e)),
    };

    if let Some(dir) = make_overlay {
        write_overlay(&corpus, &corpus_dir, &head, &dir, overlay_size);
        return;
    }

    let mut layers: Vec<&Path> = vec![head.as_path()];
    if let Some(o) = &overlay {
        layers.push(o.as_path());
    }
    let reader = DuckReader::open_layers(&layers).unwrap_or_else(|e| die(e));
    if let Some(n) = threads {
        reader.set_threads(n).unwrap_or_else(|e| die(e));
    }
    let threads = reader.threads().unwrap_or_else(|e| die(e));
    println!(
        "corpus {} | layers {} | threads {threads} | {RUNS} warm runs",
        corpus_dir.display(),
        layers.len()
    );

    let frontier = read_json(&corpus_dir.join("frontier.json"));
    let bbox = |b: &Value| Expr::Bbox {
        path: "footprint".into(),
        min_lng: b["min_lng"].as_f64().unwrap(),
        min_lat: b["min_lat"].as_f64().unwrap(),
        max_lng: b["max_lng"].as_f64().unwrap(),
        max_lat: b["max_lat"].as_f64().unwrap(),
    };
    let role = FacetSpec::Concept {
        field: "role".into(),
        limit: None,
        rollup: false,
        under: None,
    };
    let top10 = |field: &str| FacetSpec::Link {
        field: field.into(),
        limit: Some(10),
    };

    // (label, model, where, facets)
    let mut cases: Vec<(String, &str, Option<Expr>, Vec<FacetSpec>)> = vec![(
        "role / all Buildings".into(),
        "Building",
        None,
        vec![role.clone()],
    )];
    for b in frontier["F2"]["buckets"].as_array().into_iter().flatten() {
        cases.push((
            format!(
                "role / Buildings in bbox F2@{}",
                b["bucket"].as_str().unwrap_or("?")
            ),
            "Building",
            Some(bbox(&b["bbox"])),
            vec![role.clone()],
        ));
    }
    // Multi-hop: Buildings with a keyholder who is a member of the seed
    // Organisation (the largest F1 bucket's first seed).
    if let Some(seed) = frontier["F1"]["buckets"]
        .as_array()
        .and_then(|b| b.last())
        .and_then(|b| b["seeds"][0].as_str())
    {
        cases.push((
            "role / Buildings -keyholder-> Person -member_of-> seed Org".into(),
            "Building",
            Some(Expr::OnLink {
                path: "keyholder".into(),
                model: corpus.gid["Person"].as_str().into(),
                r#where: Box::new(Expr::OnLink {
                    path: "member_of".into(),
                    model: corpus.gid["Organisation"].as_str().into(),
                    r#where: Box::new(Expr::Resource {
                        ids: vec![seed.to_string()],
                    }),
                }),
            }),
            vec![role.clone()],
        ));
    }
    cases.push((
        "keyholder top 10 / all Buildings".into(),
        "Building",
        None,
        vec![top10("keyholder")],
    ));
    cases.push((
        "member_of top 10 / all Persons".into(),
        "Person",
        None,
        vec![top10("member_of")],
    ));
    cases.push((
        "role + keyholder top 10 / all Buildings (one request)".into(),
        "Building",
        None,
        vec![role.clone(), top10("keyholder")],
    ));
    if let Some(b) = params.pointer("/C1/bbox") {
        cases.push((
            "role / C1 (role = Shelter in the C1 bbox)".into(),
            "Building",
            Some(Expr::All(vec![
                Expr::Concept {
                    path: "role".into(),
                    op: ros_madair_query::ConceptOp::Is,
                    value: "Shelter".into(),
                },
                bbox(b),
            ])),
            vec![role.clone()],
        ));
    }

    match reader.entry_table_is_universe() {
        Ok(()) => println!("unfiltered base set: the entry table (a stack of full heads)"),
        Err(why) => println!("unfiltered base set: the tiles ({why})"),
    }
    println!(
        "{:<58} {:>9} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>2}  buckets",
        "case",
        "total",
        "count p50",
        "count p95",
        "facet p50",
        "facet p95",
        "tiles p50",
        "ref p50",
        "entry p50",
        ""
    );
    let expansion = ros_madair_duck::OntologyExpansion::default();
    let mut records = Vec::new();
    for (label, model, w, specs) in cases {
        let q = corpus.query(model, w);
        let (root, linked) = corpus.around(model);
        let (c50, c95, n) = timed(|| {
            reader
                .count_records_linked(&q, root, &linked, &corpus.registry)
                .unwrap_or_else(|e| die(format!("{label}: {e}")))
        });
        let (f50, f95, r) = timed(|| {
            reader
                .facet_counts_linked(&q, root, &linked, &corpus.registry, &specs)
                .unwrap_or_else(|e| die(format!("{label}: {e}")))
        });
        if r.total as usize != n {
            die(format!(
                "{label}: facet total {} != count_records {n}",
                r.total
            ));
        }
        let (t50, _, tiles) = timed(|| {
            reader
                .facet_counts_from_tiles(&q, root, &linked, &corpus.registry, &expansion, &specs)
                .unwrap_or_else(|e| die(format!("{label}: tiles plan: {e}")))
        });
        if tiles != r {
            die(format!("{label}: the tiles plan answers differently"));
        }
        let (r50, _, reference) = timed(|| {
            reader
                .facet_counts_reference_plan(
                    &q,
                    root,
                    &linked,
                    &corpus.registry,
                    &expansion,
                    &specs,
                )
                .unwrap_or_else(|e| die(format!("{label}: reference plan: {e}")))
        });
        if reference != r {
            die(format!("{label}: the reference plan answers differently"));
        }
        let (e50, _, entry) = timed(|| {
            reader
                .facet_counts_from_entry_table(
                    &q,
                    root,
                    &linked,
                    &corpus.registry,
                    &expansion,
                    &specs,
                )
                .unwrap_or_else(|e| die(format!("{label}: entry-table plan: {e}")))
        });
        let entry_same = if entry == r { "=" } else { "DIFFERS" };
        let shape: Vec<String> = r
            .facets
            .iter()
            .map(|f| {
                let top = f.buckets.first().map(|b| b.count).unwrap_or(0);
                format!(
                    "{} of {} (top {top}, missing {})",
                    f.buckets.len(),
                    f.bucket_count,
                    f.missing
                )
            })
            .collect();
        println!(
            "{label:<58} {n:>9} {c50:>10.2} {c95:>10.2} {f50:>10.2} {f95:>10.2} {t50:>10.2} {r50:>10.2} {e50:>10.2} {entry_same:>2}  {}",
            shape.join("; ")
        );
        records.push(json!({
            "case": label, "total": n, "threads": threads, "layers": layers.len(),
            "count_p50_ms": (c50 * 100.0).round() / 100.0, "count_p95_ms": (c95 * 100.0).round() / 100.0,
            "facet_p50_ms": (f50 * 100.0).round() / 100.0, "facet_p95_ms": (f95 * 100.0).round() / 100.0,
            "tiles_base_p50_ms": (t50 * 100.0).round() / 100.0,
            "entry_table_is_universe": reader.entry_table_is_universe().is_ok(),
            "reference_plan_p50_ms": (r50 * 100.0).round() / 100.0,
            "entry_table_p50_ms": (e50 * 100.0).round() / 100.0,
            "entry_table_total": entry.total, "entry_table_same_answer": entry == r,
            "facets": r,
        }));
    }
    if let Some(out) = out {
        std::fs::write(&out, serde_json::to_vec_pretty(&records).unwrap())
            .unwrap_or_else(|e| die(e));
        println!("wrote {}", out.display());
    }
}

/// Write an overlay head into `dir`: every k-th Building re-emitted with its
/// profile tile's role set to `Depot` and its keyholder list cleared.
fn write_overlay(corpus: &Corpus, corpus_dir: &Path, head: &Path, dir: &Path, size: usize) {
    let reader = DuckReader::open_layers(&[head]).unwrap_or_else(|e| die(e));
    let (building, linked) = corpus.around("Building");
    let ids = reader
        .resolve_ids_linked(
            &corpus.query("Building", None),
            building,
            &linked,
            &corpus.registry,
        )
        .unwrap_or_else(|e| die(e));
    let step = (ids.len() / size.max(1)).max(1);
    let node = |alias: &str| building.find_node_by_alias(alias).unwrap().nodeid.clone();
    let (role, keyholder) = (node("role"), node("keyholder"));
    let mut resources = Vec::new();
    for id in ids.iter().step_by(step).take(size) {
        let tiles: Vec<Value> = reader
            .resource_tiles(id)
            .unwrap_or_else(|e| die(e))
            .into_iter()
            .filter(|t| t.data.contains_key(&role))
            .map(|mut t| {
                t.data.insert(role.clone(), json!("Depot"));
                t.data.insert(keyholder.clone(), json!([]));
                serde_json::to_value(&t).unwrap()
            })
            .collect();
        resources.push(json!({
            "resourceinstance": {"resourceinstanceid": id, "graph_id": building.graphid, "name": id,
                "legacyid": null,
                "descriptors": {"en": {"name": id, "description": "", "map_popup": ""}}},
            "tiles": tiles}));
    }
    let input = dir.join("input");
    let out = dir.join("head");
    for d in [
        input.join("graphs"),
        input.join("resources/building"),
        out.clone(),
    ] {
        std::fs::create_dir_all(&d).unwrap_or_else(|e| die(e));
    }
    for entry in std::fs::read_dir(corpus_dir.join("input/graphs")).unwrap_or_else(|e| die(e)) {
        let p = entry.unwrap().path();
        std::fs::copy(&p, input.join("graphs").join(p.file_name().unwrap()))
            .unwrap_or_else(|e| die(e));
    }
    let n = resources.len();
    std::fs::write(
        input.join("resources/building/overlay.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": resources}})).unwrap(),
    )
    .unwrap_or_else(|e| die(e));
    ros_madair_emit::emit_parquet(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &corpus.registry,
        &HashMap::new(),
    )
    .unwrap_or_else(|e| die(format!("emit overlay: {e:?}")));
    println!("wrote an overlay of {n} Buildings to {}", out.display());
}
