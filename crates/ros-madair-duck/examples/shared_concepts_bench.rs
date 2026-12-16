// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Timing harness for hierarchy queries over the concept catalogue**: a
//! `descendant_or_self_of` filter and a roll-up facet, on a head whose
//! catalogue may hold a concept in two collections (two rows, two intervals).
//!
//! ```text
//! cargo build --release -j2 -p ros-madair-duck --example shared_concepts_bench
//! shared_concepts_bench <head_dir> <graph.json> <field> [<field>…]
//! RM_STACK=2 shared_concepts_bench …     # the head twice, as a 2-layer stack
//! RM_HTTP=http://host:port RM_OPEN_ONLY=1 RM_STACK=2 shared_concepts_bench …   # that stack's open, over HTTP
//! shared_concepts_bench --sql <head_dir> <node_id> <concept_id>   # plan A/B
//! ```
//!
//! The first form runs through the public `DuckReader` API, on the head opened
//! both ways (`open_with_catalog`: the catalogue file as written;
//! `open_layers`: the layered view), p50 / p95 over 20 warm runs after 2
//! warm-ups. The concepts are chosen from the catalogue: the widest
//! single-interval concept, one of middling width, a leaf, and (if there is
//! one) a concept with two rows. An error is printed, not fatal.
//!
//! `--sql` times and explains the two lowerings of `descendant_or_self_of`
//! side by side on a raw connection: the scalar-subquery form (one interval
//! per concept assumed) and the set form (a semijoin over the value's rows).

use std::path::{Path, PathBuf};
use std::time::Instant;

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_query::{ConceptOp, Expr, FacetSpec, Measure, Query};

const RUNS: usize = 20;
const WARMUPS: usize = 2;

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("shared_concepts_bench: {msg}");
    std::process::exit(1)
}

fn pct(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[(p / 100.0 * (s.len() - 1) as f64).round() as usize]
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

fn load_graph(p: &Path) -> StaticGraph {
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(p).unwrap_or_else(|e| die(e)))
            .unwrap_or_else(|e| die(e));
    let g = raw
        .get("graph")
        .and_then(|g| g.get(0))
        .cloned()
        .unwrap_or(raw);
    let mut g: StaticGraph = serde_json::from_value(g).unwrap_or_else(|e| die(e));
    g.build_indices();
    g
}

/// (what, concept_id) picked from the catalogue for `field`'s node.
fn pick(head: &Path, node_id: &str) -> Vec<(String, String)> {
    let con = duckdb::Connection::open_in_memory().unwrap_or_else(|e| die(e));
    let cat = format!("read_parquet('{}/concept_catalog.parquet')", head.display());
    let used = format!(
        "(SELECT DISTINCT concept_id FROM read_parquet('{}/concepts_*.parquet') WHERE node_id = '{node_id}')",
        head.display()
    );
    let one = |what: &str, sql: String| -> Option<(String, String)> {
        con.query_row(&sql, [], |r| r.get::<_, String>(0))
            .ok()
            .map(|id| (what.to_string(), id))
    };
    // Single-row concepts with an interval that contains a used concept's
    // interval, widest first.
    let anc = format!(
        "SELECT a.concept_id, a.dfs_leave - a.dfs_enter AS w \
         FROM {cat} a WHERE a.concept_id IN (SELECT concept_id FROM {cat} GROUP BY 1 HAVING count(*) = 1) \
           AND EXISTS (SELECT 1 FROM {cat} c JOIN {used} u USING (concept_id) \
                       WHERE c.dfs_enter BETWEEN a.dfs_enter AND a.dfs_leave) \
         ORDER BY w DESC, a.concept_id"
    );
    let rows: Vec<(String, i64)> = con
        .prepare(&anc)
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .unwrap_or_else(|e| die(e));
    let mut out = Vec::new();
    if let Some(r) = rows.first() {
        out.push(("widest".to_string(), r.0.clone()));
    }
    if let Some(r) = rows
        .iter()
        .filter(|r| r.1 > 0)
        .nth(rows.iter().filter(|r| r.1 > 0).count() / 2)
    {
        out.push(("middling".to_string(), r.0.clone()));
    }
    if let Some(r) = rows.iter().find(|r| r.1 == 0) {
        out.push(("leaf".to_string(), r.0.clone()));
    }
    out.extend(one(
        "two-row",
        format!(
            "SELECT concept_id FROM {cat} WHERE concept_id IN (SELECT concept_id FROM {used}) \
             GROUP BY 1 HAVING count(*) > 1 ORDER BY 1 LIMIT 1"
        ),
    ));
    out
}

fn sql_ab(head: &Path, node: &str, value: &str) {
    let con = duckdb::Connection::open_in_memory().unwrap_or_else(|e| die(e));
    con.execute_batch(&format!(
        "CREATE VIEW concept_index AS SELECT * FROM read_parquet('{0}/concepts_*.parquet'); \
         CREATE VIEW concepts AS SELECT * FROM read_parquet('{0}/concept_catalog.parquet');",
        head.display()
    ))
    .unwrap_or_else(|e| die(e));
    let scalar = format!(
        "SELECT DISTINCT ci.resource_id FROM concept_index ci \
         JOIN concepts c ON c.concept_id = ci.concept_id \
         WHERE ci.node_id = '{node}' AND c.dfs_enter BETWEEN \
           (SELECT dfs_enter FROM concepts WHERE concept_id = '{value}') AND \
           (SELECT dfs_leave FROM concepts WHERE concept_id = '{value}')"
    );
    let set = format!(
        "SELECT DISTINCT ci.resource_id FROM concept_index ci \
         WHERE ci.node_id = '{node}' AND ci.concept_id IN (\
           SELECT c.concept_id FROM concepts x JOIN concepts c \
             ON c.dfs_enter BETWEEN x.dfs_enter AND x.dfs_leave \
           WHERE x.concept_id = '{value}')"
    );
    for (name, sql) in [("scalar-subquery form", &scalar), ("set form", &set)] {
        let count = |con: &duckdb::Connection| {
            con.query_row(&format!("SELECT count(*) FROM ({sql})"), [], |r| {
                r.get::<_, i64>(0)
            })
            .map_err(|e| e.to_string())
        };
        let (p50, p95, n) = timed(|| count(&con));
        println!("== {name}: p50 {p50:.2} ms  p95 {p95:.2} ms  -> {n:?}");
        if n.is_ok() {
            let mut stmt = con
                .prepare(&format!("EXPLAIN ANALYZE {sql}"))
                .unwrap_or_else(|e| die(e));
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .unwrap_or_else(|e| die(e));
            for r in rows {
                println!("{}", r.unwrap_or_else(|e| die(e)));
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--sql") {
        if args.len() != 4 {
            die("usage: --sql <head_dir> <node_id> <concept_id>");
        }
        return sql_ab(Path::new(&args[1]), &args[2], &args[3]);
    }
    if args.len() < 3 {
        die("usage: shared_concepts_bench <head_dir> <graph.json> <field> [<field>…]");
    }
    let head = PathBuf::from(&args[0]);
    let graph = load_graph(Path::new(&args[1]));
    let manifest: ros_madair_format::Manifest = serde_json::from_slice(
        &std::fs::read(head.join("manifest.json")).unwrap_or_else(|e| die(e)),
    )
    .unwrap_or_else(|e| die(e));
    let registry = ros_madair_handlers::registry_from_declarations(&manifest.handlers)
        .unwrap_or_else(|e| die(e));
    let single = DuckReader::open_with_catalog(
        &format!("{}/tiles_*.parquet", head.display()),
        &format!("{}/concept_catalog.parquet", head.display()),
    )
    .unwrap_or_else(|e| die(e));
    // RM_STACK=n opens the head n times as an n-layer stack: n catalogues of
    // one numbering, which the layered view must compare at open and union.
    let depth: usize = std::env::var("RM_STACK")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let stack: Vec<&Path> = vec![head.as_path(); depth];
    // RM_HTTP=<base url of the same head> reads the layered stack over HTTP
    // instead (one open, timed once: every open refetches the manifests).
    let (open50, open95, layered) = match std::env::var("RM_HTTP") {
        Ok(url) => {
            let urls = vec![url.as_str(); depth];
            let t = Instant::now();
            let r = DuckReader::open_http_layers(&urls).unwrap_or_else(|e| die(e));
            let ms = t.elapsed().as_secs_f64() * 1e3;
            if std::env::var_os("RM_OPEN_ONLY").is_some() {
                println!("http open_http_layers x{depth} {ms:.2} ms");
                return;
            }
            (ms, ms, r)
        }
        Err(_) => timed(|| DuckReader::open_layers(&stack).unwrap_or_else(|e| die(e))),
    };
    println!("head {} | {RUNS} warm runs | ms p50 / p95", head.display());
    println!("layered open_layers x{depth}                          {open50:>8.2} / {open95:>8.2}");
    let query = |w: Option<Expr>| Query {
        model: graph.graphid.as_str().into(),
        r#where: w,
        measures: vec![Measure::CountRecords],
        limit: None,
    };
    for field in &args[2..] {
        let node = graph
            .nodes
            .iter()
            .find(|n| n.alias.as_deref() == Some(field.as_str()))
            .unwrap_or_else(|| die(format!("no field {field}")));
        let picks = pick(&head, &node.nodeid);
        for (what, id) in &picks {
            println!("{field} (node {}): {what} = {id}", node.nodeid);
        }
        for (name, reader) in [("single ", &single), ("layered", &layered)] {
            for (what, id) in &picks {
                let q = query(Some(Expr::Concept {
                    path: field.as_str().into(),
                    op: ConceptOp::DescendantOrSelfOf,
                    value: id.clone(),
                }));
                let (p50, p95, n) = timed(|| {
                    reader
                        .count_records(&q, &graph, &registry)
                        .map_err(|e| e.to_string())
                });
                let n = n
                    .map(|n| n.to_string())
                    .unwrap_or_else(|e| format!("ERR {}", &e[..e.len().min(60)]));
                println!("{name} {field:<9} descendant_or_self_of {what:<9} {p50:>8.2} / {p95:>8.2}   -> {n}");
            }
            let mut facets = vec![("rollup".to_string(), None)];
            facets.extend(
                picks
                    .iter()
                    .map(|(what, id)| (format!("rollup under {what}"), Some(id.clone()))),
            );
            for (what, under) in facets {
                let spec = FacetSpec::Concept {
                    field: field.as_str().into(),
                    limit: None,
                    rollup: true,
                    under,
                };
                let q = query(None);
                let (p50, p95, n) = timed(|| {
                    reader
                        .facet_counts(&q, &graph, &registry, std::slice::from_ref(&spec))
                        .map(|r| {
                            let f = &r.facets[0];
                            format!(
                                "{} buckets, sum {}",
                                f.buckets.len(),
                                f.buckets.iter().map(|b| b.count).sum::<u64>()
                            )
                        })
                        .map_err(|e| e.to_string())
                });
                let n = n.unwrap_or_else(|e| format!("ERR {}", &e[..e.len().min(60)]));
                println!("{name} {field:<9} facet {what:<31} {p50:>8.2} / {p95:>8.2}   -> {n}");
            }
        }
    }
}
