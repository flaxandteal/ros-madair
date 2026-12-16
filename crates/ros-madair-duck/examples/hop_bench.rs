// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Multihop timing harness** (Phase 0, WP0.1) — `bench/multihop/SPEC.md`.
//!
//! ```text
//! cargo build --release -j2 -p ros-madair-duck --example hop_bench
//! target/release/examples/hop_bench <corpus_dir> --scale 1M \
//!     [--queries bench/multihop/queries] [--out bench/multihop/results/rm-1M.json] \
//!     [--only Q1,Q4] [--verify-csv]
//! ```
//!
//! `<corpus_dir>` is a `gen_hop_corpus` output (`head/`, `input/graphs/`, `seeds.json`,
//! `params.json`, `csv/`). For every query file it substitutes the seed, compiles the
//! Query IR with the ONE compiler (`ros_madair_compile::compile_query`), runs it from
//! each of the 20 seeds (one unrecorded warm-up run first), and records p50/p95 wall
//! ms, rows out, and per-hop frontier sizes (each `hop_prefixes` entry evaluated on
//! its own, untimed).
//!
//! **How the head is opened.** `DuckReader::open_layers(&[head])` is called first —
//! the app's path, including the FORMAT_VERSION and tamper gates — and is used to
//! cross-check (and separately time) every query the IR can express end to end. The
//! timed runs go through a second in-memory connection whose views are the exact
//! single-layer form `open_layers` builds (`SELECT * FROM read_parquet('<glob>') base`),
//! because `DuckReader` does not expose its connection and the forward-from-seed
//! queries need one SQL splice the IR cannot express (AUDIT gap G1: no resource-id
//! leaf). The splice replaces the compiled `$SELF` placeholder backlink with
//! `SELECT '<seed>' AS resource_id`; nothing else in the compiled SQL is touched.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use alizarin_core::graph::StaticGraph;
use duckdb::Connection;
use ros_madair_duck::DuckReader;
use ros_madair_query::{Expr, Query};
use serde_json::{json, Value};

const SELF_PLACEHOLDER: &str = "$SELF";
/// Timed runs per seed (baselines/run.py `--runs` default).
const RUNS: usize = 5;

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("hop_bench: {msg}");
    std::process::exit(1)
}

/// SPIKE (--src-sorted): point every forward hop at `edges_src`. A forward hop is exactly
/// `FROM edges WHERE src_node = '<uuid>' AND src_nodegroup = '<uuid>' AND src_resource IN`;
/// target-bound reads (`… AND target_resource …`) keep the target-sorted `edges`.
fn forward_hops_to_edges_src(sql: &str) -> String {
    const HEAD: &str = "FROM edges WHERE src_node = '";
    const MID: &str = "' AND src_nodegroup = '";
    const TAIL: &str = "' AND src_resource IN";
    let mut out = String::with_capacity(sql.len() + 64);
    let mut rest = sql;
    while let Some(i) = rest.find(HEAD) {
        let after = &rest[i + HEAD.len()..];
        let is_fwd = after.len() >= 36 + MID.len() + 36 + TAIL.len()
            && after.is_char_boundary(36)
            && after[36..].starts_with(MID)
            && after[36 + MID.len() + 36..].starts_with(TAIL);
        out.push_str(&rest[..i]);
        out.push_str(if is_fwd {
            "FROM edges_src WHERE src_node = '"
        } else {
            HEAD
        });
        rest = after;
    }
    out.push_str(rest);
    out
}

fn lit(s: &str) -> String {
    s.replace('\'', "''")
}

/// Load a graph file; returns (display name, graph).
fn load_graph(p: &Path) -> (String, StaticGraph) {
    let raw: Value = serde_json::from_slice(&std::fs::read(p).unwrap_or_else(|e| die(e)))
        .unwrap_or_else(|e| die(e));
    let g = raw
        .get("graph")
        .and_then(|g| g.get(0))
        .cloned()
        .unwrap_or(raw);
    let name = g
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or_default()
        .to_string();
    let mut g: StaticGraph = serde_json::from_value(g).unwrap_or_else(|e| die(e));
    g.build_indices();
    (name, g)
}

/// Rewrite human model names to graph ids (the compiler matches hops by graph id).
fn rewrite_models(e: &mut Expr, name2gid: &HashMap<String, String>) {
    match e {
        Expr::All(v) | Expr::Any(v) | Expr::OnTile(v) => {
            v.iter_mut().for_each(|c| rewrite_models(c, name2gid))
        }
        Expr::Not(b) => rewrite_models(b, name2gid),
        Expr::OnLink { model, r#where, .. } | Expr::OnBacklink { model, r#where, .. } => {
            if let Some(g) = model.as_id().and_then(|m| name2gid.get(m)) {
                *model = g.as_str().into();
            }
            rewrite_models(r#where, name2gid);
        }
        _ => {}
    }
}

struct Ctx {
    conn: Connection,
    reader: DuckReader,
    graphs: Vec<StaticGraph>,
    name2gid: HashMap<String, String>,
    registry: ros_madair_handlers::ExtensionTypeRegistry,
    has_catalog: bool,
    has_edges: bool,
    has_concept_index: bool,
    has_ordered: bool,
    has_grid: bool,
    params: Value,
    /// SPIKE (--src-sorted): forward hops read the source-sorted `edges_src` view.
    src_sorted: bool,
}

impl Ctx {
    /// Seed/param substitution on the raw IR JSON, then parse + model rewrite.
    fn instantiate(&self, ir: &Value, seed: Option<&str>) -> Query {
        let mut text = serde_json::to_string(ir).unwrap();
        if let Some(s) = seed {
            text = text.replace("\"$SEED\"", &format!("\"{s}\""));
        }
        if let Some(b) = self.params.pointer("/C1/bbox") {
            for k in ["min_lng", "min_lat", "max_lng", "max_lat"] {
                text = text.replace(&format!("\"$C1.{k}\""), &b[k].to_string());
            }
        }
        let mut q: Query = serde_json::from_str(&text).unwrap_or_else(|e| die(format!("IR: {e}")));
        if let Some(g) = q.model.as_id().and_then(|m| self.name2gid.get(m)) {
            q.model = g.as_str().into();
        }
        if let Some(w) = q.r#where.as_mut() {
            rewrite_models(w, &self.name2gid);
        }
        q
    }

    fn root_and_graphs(&self, q: &Query) -> (&StaticGraph, Vec<&StaticGraph>) {
        let root = self
            .graphs
            .iter()
            .find(|g| g.graphid == q.model)
            .unwrap_or_else(|| die(format!("no graph for model {}", q.model)));
        let mut all: Vec<&StaticGraph> = vec![root];
        all.extend(self.graphs.iter().filter(|g| g.graphid != q.model));
        (root, all)
    }

    /// Compile with the one compiler, then splice the seed identity (gap G1).
    fn compile(&self, q: &Query, seed: Option<&str>) -> Result<String, String> {
        let (root, all) = self.root_and_graphs(q);
        let sql = ros_madair_compile::compile_query(
            q,
            root,
            &all,
            &self.registry,
            self.has_catalog,
            self.has_edges,
            self.has_concept_index,
            self.has_ordered,
            self.has_grid,
            false,
            &Default::default(),
        )
        .map_err(|e| e.0)?;
        let marker = format!(
            "SELECT DISTINCT src_resource AS resource_id FROM edges_rev WHERE target_resource = '{}'",
            SELF_PLACEHOLDER
        );
        let ir_uses_self = serde_json::to_string(q)
            .map_err(|e| e.to_string())?
            .contains(SELF_PLACEHOLDER);
        let sql = if ir_uses_self {
            // Fail closed: if the compiler's Backlink lowering ever changes shape, the
            // splice must not silently leave a literal '$SELF' probe (empty answer).
            if !sql.contains(&marker) {
                return Err(format!(
                    "IR contains {SELF_PLACEHOLDER} but the compiled SQL lacks the splice marker \
                     `{marker}` — the Backlink lowering changed; refusing to run\n{sql}"
                ));
            }
            let s = seed.ok_or("query uses $SELF but has no seed")?;
            sql.replace(&marker, &format!("SELECT '{}' AS resource_id", lit(s)))
        } else {
            sql
        };
        Ok(format!(
            "SELECT resource_id FROM ({sql}) t ORDER BY resource_id"
        ))
    }

    fn run_sql(&self, sql: &str) -> Vec<String> {
        let rewritten;
        let sql = if self.src_sorted {
            rewritten = forward_hops_to_edges_src(sql);
            rewritten.as_str()
        } else {
            sql
        };
        let mut stmt = self
            .conn
            .prepare(sql)
            .unwrap_or_else(|e| die(format!("prepare: {e}\n{sql}")));
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap_or_else(|e| die(format!("query: {e}")));
        rows.map(|r| r.unwrap()).collect()
    }

    /// Instantiate + compile (+ splice), OUTSIDE the timed region.
    fn sql_for(&self, ir: &Value, seed: Option<&str>) -> String {
        let q = self.instantiate(ir, seed);
        self.compile(&q, seed).unwrap_or_else(|e| die(e))
    }

    /// One timed execution of already-compiled SQL: prepare + execute + collect every id.
    fn exec_timed(&self, sql: &str) -> (f64, Vec<String>) {
        let t = Instant::now();
        let ids = self.run_sql(sql);
        (t.elapsed().as_secs_f64() * 1e3, ids)
    }

    /// The app path, for IR-native queries (no $SELF): `resolve_ids_linked`.
    fn via_reader(&self, ir: &Value, seed: Option<&str>) -> (f64, Vec<String>) {
        let t = Instant::now();
        let q = self.instantiate(ir, seed);
        let (root, all) = self.root_and_graphs(&q);
        let ids = self
            .reader
            .resolve_ids_linked(&q, root, &all[1..], &self.registry)
            .unwrap_or_else(|e| die(format!("reader: {e}")));
        (t.elapsed().as_secs_f64() * 1e3, ids)
    }
}

fn pct(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if s.is_empty() {
        return f64::NAN;
    }
    // Nearest-rank percentile.
    let rank = ((p / 100.0) * s.len() as f64).ceil().max(1.0) as usize;
    s[rank.min(s.len()) - 1]
}
fn median_u(v: &[usize]) -> usize {
    let f: Vec<f64> = v.iter().map(|x| *x as f64).collect();
    pct(&f, 50.0) as usize
}
fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut corpus: Option<PathBuf> = None;
    let mut scale = String::from("?");
    let mut queries_dir = PathBuf::from("bench/multihop/queries");
    let mut out: Option<PathBuf> = None;
    let mut only: Option<Vec<String>> = None;
    let mut verify_csv = false;
    let mut threads_flag: Option<usize> = None;
    let mut dump_sql: Option<PathBuf> = None;
    let mut native: Option<String> = None;
    let mut src_sorted: Option<PathBuf> = None;
    let mut sets: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--scale" => {
                i += 1;
                scale = args[i].clone();
            }
            "--queries" => {
                i += 1;
                queries_dir = PathBuf::from(&args[i]);
            }
            "--out" => {
                i += 1;
                out = Some(PathBuf::from(&args[i]));
            }
            "--only" => {
                i += 1;
                only = Some(args[i].split(',').map(String::from).collect());
            }
            "--verify-csv" => verify_csv = true,
            "--set" => {
                // SPIKE: `--set name=value` runs `SET name=value` on the timed connection.
                i += 1;
                sets.push(args[i].clone());
            }
            "--src-sorted" => {
                i += 1;
                src_sorted = Some(PathBuf::from(&args[i]));
            }
            "--native" => {
                i += 1;
                native = Some(args[i].clone());
            }
            "--threads" => {
                i += 1;
                threads_flag = Some(
                    args.get(i)
                        .and_then(|v| v.parse::<usize>().ok())
                        .filter(|n| *n >= 1)
                        .unwrap_or_else(|| die("--threads needs an integer >= 1")),
                );
            }
            "--dump-sql" => {
                i += 1;
                dump_sql = Some(PathBuf::from(&args[i]));
            }
            a if corpus.is_none() => corpus = Some(PathBuf::from(a)),
            a => die(format!("unexpected arg {a}")),
        }
        i += 1;
    }
    let corpus = corpus.unwrap_or_else(|| die("usage: hop_bench <corpus_dir> --scale S ..."));
    let head = corpus.join("head");
    let out =
        out.unwrap_or_else(|| PathBuf::from(format!("bench/multihop/results/rm-{scale}.json")));

    // --- open: the app path first (version + tamper gates) ---
    let t_open = Instant::now();
    let reader = DuckReader::open_layers(&[head.as_path()]).unwrap_or_else(|e| die(e));
    let open_ms = t_open.elapsed().as_secs_f64() * 1e3;
    let trust = ros_madair_duck::verify_snapshot(&head)
        .map(|t| format!("{t:?}"))
        .unwrap_or_else(|e| format!("verify error: {e}"));
    let trust_short: String = trust.chars().take(60).collect();

    let manifest: ros_madair_format::Manifest = serde_json::from_slice(
        &std::fs::read(head.join("manifest.json")).unwrap_or_else(|e| die(e)),
    )
    .unwrap_or_else(|e| die(e));
    let registry = ros_madair_handlers::registry_from_declarations(&manifest.handlers)
        .unwrap_or_else(|e| die(e));

    // --- the mirror connection: open_layers' single-layer views, verbatim ---
    let conn = Connection::open_in_memory().unwrap();
    // Mirror the reader's open-time defaults (thread cap, Parquet metadata cache) so the
    // timed connection measures what a `DuckReader` does; --threads / --set override below.
    conn.execute_batch(&format!(
        "SET threads = {}; SET parquet_metadata_cache = {};",
        ros_madair_duck::default_threads(),
        ros_madair_duck::DEFAULT_PARQUET_METADATA_CACHE
    ))
    .unwrap_or_else(|e| die(format!("reader defaults: {e}")));
    let glob_has = |pat: &str| -> Option<String> {
        let g = format!("{}/{}", head.display(), pat);
        let n: i64 = conn
            .query_row(
                &format!("SELECT count(*) FROM glob('{}')", lit(&g)),
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        (n > 0).then(|| format!("read_parquet('{}')", lit(&g)))
    };
    let mut flags = HashMap::new();
    for (view, pat) in [
        ("tiles", "tiles_*.parquet"),
        ("edges", "edges_*.parquet"),
        ("edges_rev", "redges_*.parquet"),
        ("concept_index", "concepts_*.parquet"),
        ("ordered_index", "ordered_*.parquet"),
        ("grid", "grid_*.parquet"),
        ("resources", "resources_*.parquet"),
    ] {
        let src = glob_has(pat);
        if let Some(src) = &src {
            conn.execute_batch(&format!("CREATE VIEW {view} AS SELECT * FROM {src} base;"))
                .unwrap_or_else(|e| die(e));
        }
        flags.insert(view, src.is_some());
    }
    let has_catalog = if let Some(src) = glob_has("concept_catalog.parquet") {
        conn.execute_batch(&format!(
            "CREATE VIEW concepts AS SELECT concept_id, dfs_enter, dfs_leave, label, value_ids FROM \
             (SELECT *, 0 AS _layer FROM {src}) \
             QUALIFY row_number() OVER (PARTITION BY concept_id ORDER BY _layer DESC) = 1;"
        ))
        .unwrap_or_else(|e| die(e));
        true
    } else {
        false
    };
    // --native SPEC (SPIKE, "index at open"): replace the Parquet views named in SPEC with
    // in-memory native tables loaded from them, on the timed connection only. SPEC is a
    // comma list: `edges` (edges + edges_rev), `tiles`, `resources`, plus modifiers `art`
    // (ART indexes on src_resource / target_resource of both edge tables) and `srcsort`
    // (load `edges` ordered (src_node, src_resource, target_resource) instead of file order).
    // The DuckReader cross-check connection is untouched, so its answers still come from
    // the Parquet files and are compared with the native ones.
    let mut native_note = String::new();
    for kv in &sets {
        conn.execute_batch(&format!("SET {kv};"))
            .unwrap_or_else(|e| die(format!("--set {kv}: {e}")));
        native_note.push_str(&format!(" [SPIKE SET {kv}]"));
    }
    if let Some(dir) = &src_sorted {
        // SPIKE: a source-sorted copy of the edge files (src_node, src_resource, target_resource),
        // written outside the head by an external script; see results/spike-srcsort/README.md.
        let g = format!("{}/*.parquet", dir.display());
        conn.execute_batch(&format!(
            "CREATE VIEW edges_src AS SELECT * FROM read_parquet('{}') base;",
            lit(&g)
        ))
        .unwrap_or_else(|e| die(format!("--src-sorted: {e}")));
        native_note.push_str(&format!(" [SPIKE src-sorted edges from {}]", dir.display()));
    }
    if let Some(spec) = &native {
        let parts: Vec<&str> = spec.split(',').collect();
        let has = |k: &str| parts.contains(&k);
        let t0 = Instant::now();
        let load = |view: &str, order: &str| {
            if flags.get(view).copied().unwrap_or(false) {
                conn.execute_batch(&format!(
                    "CREATE TABLE {view}__n AS SELECT * FROM {view}{order}; DROP VIEW {view}; \
                     ALTER TABLE {view}__n RENAME TO {view};"
                ))
                .unwrap_or_else(|e| die(format!("--native load {view}: {e}")));
            }
        };
        if has("edges") && has("perpred") && flags.get("edges").copied().unwrap_or(false) {
            // One native table per (src_node, src_nodegroup), sorted by src_resource, behind a
            // UNION ALL view that re-adds the two constant columns: the compiled SQL is
            // unchanged and DuckDB prunes the other branches on the constant.
            let preds: Vec<(String, String)> = {
                let mut st = conn
                    .prepare("SELECT DISTINCT src_node, src_nodegroup FROM edges ORDER BY 1, 2")
                    .unwrap_or_else(|e| die(e));
                st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                    .unwrap_or_else(|e| die(e))
                    .map(|r| r.unwrap_or_else(|e| die(e)))
                    .collect()
            };
            let mut branches = Vec::new();
            for (i, (n, g)) in preds.iter().enumerate() {
                conn.execute_batch(&format!(
                    "CREATE TABLE edges__p{i} AS SELECT src_resource, src_tile, target_resource FROM edges \
                     WHERE src_node = '{}' AND src_nodegroup = '{}' ORDER BY src_resource, target_resource;",
                    lit(n), lit(g)
                ))
                .unwrap_or_else(|e| die(format!("--native perpred {i}: {e}")));
                if has("art") {
                    conn.execute_batch(&format!(
                        "CREATE INDEX edges__p{i}_s ON edges__p{i}(src_resource); \
                         CREATE INDEX edges__p{i}_t ON edges__p{i}(target_resource);"
                    ))
                    .unwrap_or_else(|e| die(format!("--native perpred index {i}: {e}")));
                }
                branches.push(format!(
                    "SELECT src_resource, '{}' AS src_node, '{}' AS src_nodegroup, src_tile, target_resource FROM edges__p{i}",
                    lit(n), lit(g)
                ));
            }
            conn.execute_batch(&format!(
                "DROP VIEW edges; CREATE VIEW edges AS {};",
                branches.join(" UNION ALL ")
            ))
            .unwrap_or_else(|e| die(format!("--native perpred view: {e}")));
            load("edges_rev", "");
            if has("art") && flags.get("edges_rev").copied().unwrap_or(false) {
                conn.execute_batch("CREATE INDEX edges_rev_tgt ON edges_rev(target_resource);")
                    .unwrap_or_else(|e| die(format!("--native index edges_rev: {e}")));
            }
        } else if has("edges") {
            load(
                "edges",
                if has("srcsort") {
                    " ORDER BY src_node, src_resource, target_resource"
                } else {
                    ""
                },
            );
            load("edges_rev", "");
        }
        if has("tiles") {
            load("tiles", "");
        }
        if has("resources") {
            load("resources", "");
        }
        let load_ms = t0.elapsed().as_secs_f64() * 1e3;
        let t1 = Instant::now();
        if has("art") && has("edges") && !has("perpred") {
            for t in ["edges", "edges_rev"] {
                if flags.get(t).copied().unwrap_or(false) {
                    conn.execute_batch(&format!(
                        "CREATE INDEX {t}_src ON {t}(src_resource); CREATE INDEX {t}_tgt ON {t}(target_resource);"
                    ))
                    .unwrap_or_else(|e| die(format!("--native index {t}: {e}")));
                }
            }
        }
        let index_ms = t1.elapsed().as_secs_f64() * 1e3;
        let mem: i64 = conn
            .query_row(
                "SELECT sum(memory_usage_bytes)::BIGINT FROM duckdb_memory()",
                [],
                |r| r.get(0),
            )
            .unwrap_or(-1);
        native_note.push_str(&format!(
            " [SPIKE native={spec}: load {load_ms:.0} ms, index {index_ms:.0} ms, DuckDB memory {:.0} MiB]",
            mem as f64 / 1048576.0
        ));
        eprintln!("{native_note}");
    }
    // --threads N: limit DuckDB on the connection every TIMED statement runs on. The value
    // recorded in each row is read back from DuckDB, not echoed from the flag.
    // The same limit is applied to the `DuckReader` cross-check connection via
    // `DuckReader::set_threads`, and read back the same way.
    if let Some(n) = threads_flag {
        conn.execute_batch(&format!("SET threads = {n};"))
            .unwrap_or_else(|e| die(format!("SET threads: {e}")));
        reader
            .set_threads(n)
            .unwrap_or_else(|e| die(format!("reader set_threads: {e}")));
        let rt = reader
            .threads()
            .unwrap_or_else(|e| die(format!("reader threads: {e}")));
        if rt != n {
            die(format!(
                "--threads {n} did not take effect on the reader (reports {rt})"
            ));
        }
    }
    let threads: i64 = conn
        .query_row("SELECT current_setting('threads')::BIGINT", [], |r| {
            r.get(0)
        })
        .unwrap_or_else(|e| die(format!("current_setting('threads'): {e}")));
    if let Some(n) = threads_flag {
        if threads != n as i64 {
            die(format!(
                "--threads {n} did not take effect (DuckDB reports {threads})"
            ));
        }
    }
    let reader_threads_note = if threads_flag.is_some() {
        " (reader connection thread-limited likewise)"
    } else {
        ""
    };
    let duck_version: String = conn
        .query_row("SELECT version()", [], |r| r.get(0))
        .unwrap_or_default();

    // --- graphs, params, seeds ---
    let mut graphs = Vec::new();
    let mut name2gid: HashMap<String, String> = HashMap::new();
    let mut gpaths: Vec<PathBuf> = std::fs::read_dir(corpus.join("input/graphs"))
        .unwrap_or_else(|e| die(e))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    gpaths.sort();
    for p in gpaths {
        let (name, g) = load_graph(&p);
        name2gid.insert(name, g.graphid.clone());
        graphs.push(g);
    }
    let params: Value =
        serde_json::from_slice(&std::fs::read(corpus.join("params.json")).unwrap()).unwrap();
    let seeds: Value =
        serde_json::from_slice(&std::fs::read(corpus.join("seeds.json")).unwrap()).unwrap();
    let edges_total =
        serde_json::from_slice::<Value>(&std::fs::read(corpus.join("stats.json")).unwrap())
            .unwrap()["edges_total"]
            .as_u64()
            .unwrap_or(0);

    // Corpus fingerprint = sha256(stats.json bytes || seeds.json bytes) (what make_corpus.sh
    // writes into READY); sha1 of the same bytes too, which is what baselines/run.py records.
    let fp_bytes = [
        std::fs::read(corpus.join("stats.json")).unwrap(),
        std::fs::read(corpus.join("seeds.json")).unwrap(),
    ]
    .concat();
    let hexdig = |cmd: &str| -> String {
        use std::io::Write as _;
        let mut ch = std::process::Command::new(cmd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| die(format!("{cmd}: {e}")));
        ch.stdin.take().unwrap().write_all(&fp_bytes).unwrap();
        let out = ch.wait_with_output().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string()
    };
    let fingerprint = hexdig("sha256sum");
    let fingerprint_sha1 = hexdig("sha1sum");
    if let Ok(ready) = std::fs::read_to_string(corpus.join("READY")) {
        if ready.trim() != fingerprint {
            eprintln!(
                "WARNING: READY ({}) does not match the corpus fingerprint {fingerprint}",
                ready.trim()
            );
        }
    } else {
        eprintln!("WARNING: no READY file in {}", corpus.display());
    }
    let ctx = Ctx {
        conn,
        reader,
        graphs,
        name2gid,
        registry,
        has_catalog,
        has_edges: flags["edges"],
        has_concept_index: flags["concept_index"],
        has_ordered: flags["ordered_index"],
        has_grid: flags["grid"],
        params,
        src_sorted: src_sorted.is_some(),
    };
    eprintln!(
        "opened {} in {open_ms:.1} ms ({trust_short}); duckdb {duck_version}; threads={threads}; edges={edges_total}",
        head.display()
    );

    // --- queries ---
    let mut qpaths: Vec<PathBuf> = std::fs::read_dir(&queries_dir)
        .unwrap_or_else(|e| die(format!("{}: {e}", queries_dir.display())))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    qpaths.sort_by_key(|p| {
        let s = p.file_stem().unwrap().to_string_lossy().to_string();
        (if s.starts_with('Q') { 0 } else { 1 }, s)
    });

    // --- frontier-size parameters (F1/F2), SPEC "Frontier-size dimension" ---
    let frontier: Option<Value> = match std::fs::read(corpus.join("frontier.json")) {
        Ok(b) => {
            let f: Value =
                serde_json::from_slice(&b).unwrap_or_else(|e| die(format!("frontier.json: {e}")));
            let ready = std::fs::read_to_string(corpus.join("READY")).unwrap_or_default();
            let ffp = f["corpus_fingerprint"].as_str().unwrap_or("");
            if ffp != ready.trim() || ffp != fingerprint {
                die(format!(
                    "frontier.json corpus_fingerprint {ffp:?} differs from READY {:?} / computed {fingerprint}: refusing",
                    ready.trim()
                ));
            }
            Some(f)
        }
        Err(_) => {
            eprintln!("no frontier.json in {}: F1/F2 skipped", corpus.display());
            None
        }
    };

    // One job per result row: Q*/C* files give one job; F1/F2 give one per frontier bucket.
    struct Job {
        id: String,  // query file id (Q1, F1, ...)
        row: String, // result row / answers key (Q1, F1@100, ...)
        ir: Value,
        prefixes: Vec<Value>,
        seeds: Vec<String>,           // empty = seedless
        bfs_dedupe: bool,             // Q*: first-reached counts; F*: plain set sizes
        expect_first_hop: Vec<usize>, // from frontier.json, checked against hop 1
        notes: String,
    }
    let subst_bbox = |v: &Value, b: &Value| -> Value {
        let mut t = serde_json::to_string(v).unwrap();
        for k in ["min_lng", "min_lat", "max_lng", "max_lat"] {
            t = t.replace(&format!("\"$BBOX.{k}\""), &b[k].to_string());
        }
        serde_json::from_str(&t).unwrap()
    };
    let mut jobs: Vec<Job> = Vec::new();
    for qp in &qpaths {
        let qf: Value = serde_json::from_slice(&std::fs::read(qp).unwrap()).unwrap();
        let id = qf["id"].as_str().unwrap().to_string();
        if let Some(o) = &only {
            if !o.contains(&id) {
                continue;
            }
        }
        let prefixes = qf["hop_prefixes"].as_array().cloned().unwrap_or_default();
        let notes = qf["notes"].as_str().unwrap_or("").to_string();
        if id == "F1" || id == "F2" {
            let Some(f) = &frontier else { continue };
            for b in f[&id]["buckets"].as_array().cloned().unwrap_or_default() {
                let bucket = b["bucket"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| b["bucket"].to_string());
                let strs = |v: &Value| -> Vec<String> {
                    v.as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let (ir, prefixes, seeds, expect) = if id == "F1" {
                    let exp = b["first_hop"]
                        .as_array()
                        .map(|a| a.iter().map(|x| x.as_u64().unwrap_or(0) as usize).collect())
                        .unwrap_or_default();
                    (
                        qf["query"].clone(),
                        prefixes.clone(),
                        strs(&b["seeds"]),
                        exp,
                    )
                } else {
                    (
                        subst_bbox(&qf["query"], &b["bbox"]),
                        prefixes.iter().map(|p| subst_bbox(p, &b["bbox"])).collect(),
                        Vec::new(),
                        b["buildings"]
                            .as_u64()
                            .map(|n| vec![n as usize])
                            .unwrap_or_default(),
                    )
                };
                jobs.push(Job {
                    id: id.clone(),
                    row: format!("{id}@{bucket}"),
                    ir,
                    prefixes,
                    seeds,
                    bfs_dedupe: false,
                    expect_first_hop: expect,
                    notes: format!("{notes} hop_frontier = plain distinct set size per hop ({}), not deduplicated across depths. Bucket params: {}", qf["frontier"].as_str().unwrap_or(""), if id == "F2" { b["bbox"].to_string() } else { format!("target {}", b["target"]) }),
                });
            }
            continue;
        }
        jobs.push(Job {
            row: id.clone(),
            ir: qf["query"].clone(),
            prefixes,
            seeds: seeds
                .get(&id)
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            bfs_dedupe: true,
            expect_first_hop: Vec::new(),
            notes,
            id,
        });
    }

    let mut results = Vec::new();
    let mut answers: HashMap<String, Vec<(String, Vec<String>)>> = HashMap::new();
    let mut dumped: std::collections::HashSet<String> = Default::default();
    for job in &jobs {
        let id = job.id.clone();
        let ir = &job.ir;
        if let (Some(d), true) = (&dump_sql, dumped.insert(id.clone())) {
            let seeds_of = job.seeds.first().cloned();
            let q = ctx.instantiate(ir, seeds_of.as_deref());
            let raw = {
                let (root, all) = ctx.root_and_graphs(&q);
                ros_madair_compile::compile_query(
                    &q,
                    root,
                    &all,
                    &ctx.registry,
                    ctx.has_catalog,
                    ctx.has_edges,
                    ctx.has_concept_index,
                    ctx.has_ordered,
                    ctx.has_grid,
                    false,
                    &Default::default(),
                )
            };
            std::fs::create_dir_all(d).ok();
            let txt = match raw {
                Ok(sql) => format!("-- {id}: compiled by ros_madair_compile::compile_query (seed {:?})\n-- (harness splices $SELF -> SELECT '<seed>' AS resource_id; see AUDIT G1)\n{sql}\n", seeds_of),
                Err(e) => format!("-- {id}: COMPILE ERROR: {}\n", e.0),
            };
            std::fs::write(d.join(format!("{id}.sql")), txt).unwrap();
        }
        let uses_self = serde_json::to_string(ir)
            .unwrap()
            .contains(SELF_PLACEHOLDER);
        let seed_list: Vec<Option<String>> = if job.seeds.is_empty() {
            vec![None]
        } else {
            job.seeds.iter().cloned().map(Some).collect()
        };
        // Timing protocol = baselines/run.py: a global warm-up pass over every seed (seedless:
        // 3 runs), then per seed 1 warm-up + RUNS timed runs, seed time = median; p50/p95 over
        // the seed times (seedless: over 20 timed runs). Compile is outside the timed region.
        let seedless = job.seeds.is_empty();
        let compiled: Vec<String> = seed_list
            .iter()
            .map(|s| ctx.sql_for(ir, s.as_deref()))
            .collect();
        if seedless {
            for _ in 0..3 {
                let _ = ctx.exec_timed(&compiled[0]);
            }
        } else {
            for sql in &compiled {
                let _ = ctx.exec_timed(sql);
            }
        }
        let mut times = Vec::new();
        let mut rows = Vec::new();
        let prefixes = &job.prefixes;
        let mut frontiers: Vec<Vec<usize>> = vec![Vec::new(); prefixes.len()];
        let mut ans = Vec::new();
        for (si, s) in seed_list.iter().enumerate() {
            let sql = &compiled[si];
            let (_, ids) = ctx.exec_timed(sql); // per-seed warm-up; also the answer
            if seedless {
                if si == 0 {
                    for _ in 0..20 {
                        times.push(ctx.exec_timed(sql).0);
                    }
                }
            } else {
                let per: Vec<f64> = (0..RUNS).map(|_| ctx.exec_timed(sql).0).collect();
                times.push(pct(&per, 50.0));
            }
            rows.push(ids.len());
            // hop_frontier: nodes FIRST reached at each depth (BFS: deduplicated against the
            // seed and every shallower depth), per the SPEC's resolved semantics.
            let mut seen: std::collections::HashSet<String> = s.iter().cloned().collect();
            for (k, p) in prefixes.iter().enumerate() {
                let q = ctx.instantiate(p, s.as_deref());
                let sql = ctx.compile(&q, s.as_deref()).unwrap_or_else(|e| die(e));
                let level = ctx.run_sql(&sql);
                let fresh = if job.bfs_dedupe {
                    level.iter().filter(|x| !seen.contains(*x)).count()
                } else {
                    level.len() // F1/F2: the frontier actually expanded at this hop
                };
                if k == 0 {
                    let exp = job
                        .expect_first_hop
                        .get(si)
                        .or(job.expect_first_hop.first().filter(|_| seedless));
                    if let Some(e) = exp {
                        if *e != fresh {
                            die(format!(
                                "{}: first-hop frontier {fresh} != frontier.json {e} (seed {s:?})",
                                job.row
                            ));
                        }
                    }
                }
                frontiers[k].push(fresh);
                seen.extend(level);
            }
            ans.push((s.clone().unwrap_or_default(), ids));
        }
        let mut notes = job.notes.clone();
        notes.push_str(&native_note);
        if uses_self {
            notes.push_str(" [seed identity spliced into compiled SQL: gap G1]");
        } else {
            // IR-native end to end: cross-check against the app's reader + time it there.
            let _ = ctx.via_reader(ir, seed_list[0].as_deref());
            let mut rt = Vec::new();
            for (s, ids) in &ans {
                let sd = (!s.is_empty()).then_some(s.as_str());
                let (ms, rids) = ctx.via_reader(ir, sd);
                if &rids != ids {
                    die(format!(
                        "{id}: open_layers reader disagrees for seed {s:?} ({} vs {})",
                        rids.len(),
                        ids.len()
                    ));
                }
                rt.push(ms);
            }
            notes.push_str(&format!(
                " [cross-checked: DuckReader::open_layers resolve_ids_linked returns identical ids; one run per seed after one warm-up, compile included{reader_threads_note}: p50={:.2} ms p95={:.2} ms]",
                pct(&rt, 50.0),
                pct(&rt, 95.0)
            ));
        }
        // C3's IR only selects the organisations; the C3 row is the paired aggregate below.
        let row_id = if id == "C3" {
            "C3-ir".to_string()
        } else {
            job.row.clone()
        };
        if id == "C3" {
            notes.push_str(" [RM measurement for C3: the IR selection alone. The SPEC aggregate row C3 is hand SQL wrapping this IR (G3)]");
        }
        let rec = json!({
            "system": "ros-madair",
            "version": format!("ros-madair-duck {} / duckdb {}", env!("CARGO_PKG_VERSION"), duck_version),
            "scale_edges": edges_total,
            "query": row_id,
            "seeds": if seedless { 0 } else { seed_list.len() },
            "timed_runs_per_seed": if seedless { 20 } else { RUNS },
            "corpus_fingerprint": fingerprint,
            "corpus_fingerprint_sha1": fingerprint_sha1,
            "threads": threads,
            "p50_ms": r3(pct(&times, 50.0)),
            "p95_ms": r3(pct(&times, 95.0)),
            "rows_out_p50": median_u(&rows),
            "hop_frontier_p50": frontiers.iter().map(|f| median_u(f)).collect::<Vec<_>>(),
            "warm": true,
            "notes": notes,
        });
        eprintln!(
            "{row_id:<9} p50={:>9.2} ms  p95={:>9.2} ms  rows_p50={:<7} frontier_p50={}",
            pct(&times, 50.0),
            pct(&times, 95.0),
            median_u(&rows),
            rec["hop_frontier_p50"]
        );
        results.push(rec);
        answers.insert(job.row.clone(), ans);
    }

    // --- C3: the real aggregate = the compiled C3 IR (selects the organisations) paired
    // with counting SQL over the same views (gap G3: the IR has no per-group count). ---
    let mut c3_counts: Vec<(String, i64)> = Vec::new();
    if only.as_ref().is_none_or(|o| o.iter().any(|x| x == "C3")) {
        let qf: Value =
            serde_json::from_slice(&std::fs::read(queries_dir.join("C3.json")).unwrap()).unwrap();
        let ir_sql = ctx
            .compile(&ctx.instantiate(&qf["query"], None), None)
            .unwrap_or_else(|e| die(e));
        let kh = ctx
            .params
            .pointer("/node_ids/Building/keyholder")
            .and_then(|v| v.as_str())
            .unwrap();
        let mo = ctx
            .params
            .pointer("/node_ids/Person/member_of")
            .and_then(|v| v.as_str())
            .unwrap();
        let sql = format!(
            "SELECT m.target_resource AS org, count(DISTINCT k.target_resource) AS n \
             FROM edges k JOIN edges m ON m.src_resource = k.target_resource \
             WHERE k.src_node = '{kh}' AND m.src_node = '{mo}' \
               AND m.target_resource IN ({ir_sql}) GROUP BY 1 ORDER BY 1"
        );
        {
            let mut stmt = ctx.conn.prepare(&sql).unwrap();
            c3_counts = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                .unwrap()
                .map(|x| x.unwrap())
                .collect();
        }
        let run = || {
            let t = Instant::now();
            let mut stmt = ctx.conn.prepare(&sql).unwrap();
            let n = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                .unwrap()
                .count();
            (t.elapsed().as_secs_f64() * 1e3, n)
        };
        for _ in 0..4 {
            let _ = run(); // seedless protocol: 3 global warm-ups + 1 warm-up
        }
        let mut times = Vec::new();
        let mut n = 0;
        for _ in 0..20 {
            let (ms, k) = run();
            times.push(ms);
            n = k;
        }
        eprintln!(
            "C3     p50={:>9.2} ms  p95={:>9.2} ms  rows={n}",
            pct(&times, 50.0),
            pct(&times, 95.0)
        );
        results.push(json!({
            "system": "ros-madair",
            "version": format!("ros-madair-duck {} / duckdb {}", env!("CARGO_PKG_VERSION"), duck_version),
            "scale_edges": edges_total,
            "query": "C3",
            "seeds": 0,
            "timed_runs_per_seed": 20,
            "corpus_fingerprint": fingerprint,
            "corpus_fingerprint_sha1": fingerprint_sha1,
            "threads": threads,
            "rm_measurement": "C3-ir",
            "p50_ms": r3(pct(&times, 50.0)),
            "p95_ms": r3(pct(&times, 95.0)),
            "rows_out_p50": n,
            "hop_frontier_p50": [],
            "warm": true,
            "notes": format!("hand SQL (IR not expressive enough, G3). The SPEC C3 aggregate: the compiled C3 IR (organisations with >=1 keyholder member) inside hand-written counting SQL, because the IR has no group-by/count-per-group measure. The RM measurement is row C3-ir (the IR alone). Compile outside the timed region. Rows = organisations. SQL: {sql}"),
        }));
    }

    if verify_csv {
        verify_against_csv(&corpus, &ctx, &answers, &c3_counts, frontier.as_ref());
    }

    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p).ok();
    }
    std::fs::write(
        &out,
        serde_json::to_vec_pretty(&Value::Array(results)).unwrap(),
    )
    .unwrap_or_else(|e| die(e));
    eprintln!("wrote {}", out.display());
}

/// Independent answers straight from the baseline CSV export (a fresh in-memory DuckDB,
/// `read_csv`, no Parquet, no compiler) for Q1–Q7, C1, C2, the C3 per-organisation counts,
/// and every F1 seed / F2 bucket in `frontier.json`.
fn verify_against_csv(
    corpus: &Path,
    ctx: &Ctx,
    answers: &HashMap<String, Vec<(String, Vec<String>)>>,
    c3_counts: &[(String, i64)],
    frontier: Option<&Value>,
) {
    let c = Connection::open_in_memory().unwrap();
    let csv = corpus.join("csv");
    let e = |s: &str, p: &str, t: &str| {
        format!(
            "read_csv('{}', header=true, all_varchar=true)",
            csv.join(format!("edges__{s}__{p}__{t}.csv")).display()
        )
    };
    let ids = |sql: &str| -> Vec<String> {
        let mut st = c
            .prepare(sql)
            .unwrap_or_else(|er| die(format!("{er}\n{sql}")));
        let mut v: Vec<String> = st
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        v.sort();
        v
    };
    let mut checked = 0;
    let mut bad = 0;
    let mut check = |q: &str, f: &dyn Fn(&str) -> String| {
        let Some(ans) = answers.get(q) else { return };
        let mut nonempty = 0;
        for (seed, got) in ans {
            let want = ids(&f(seed));
            checked += 1;
            if !want.is_empty() {
                nonempty += 1;
            }
            if &want != got {
                bad += 1;
                eprintln!(
                    "VERIFY {q} seed {seed}: harness {} rows vs CSV {} rows",
                    got.len(),
                    want.len()
                );
            }
        }
        eprintln!(
            "VERIFY {q}: {} seeds checked against CSV ({nonempty} non-empty answers)",
            ans.len()
        );
    };
    check("Q1", &|s| {
        format!(
            "WITH RECURSIVE d AS (SELECT src, tgt FROM {sa}), \
         w(id, depth) AS (SELECT tgt, 1 FROM d WHERE src = '{s}' \
           UNION SELECT d.tgt, w.depth + 1 FROM w JOIN d ON d.src = w.id WHERE w.depth < 4) \
         SELECT DISTINCT id FROM w WHERE id <> '{s}'",
            sa = e("Lemma", "see_also", "Lemma")
        )
    });
    check("Q5", &|s| {
        format!(
        "WITH RECURSIVE d AS (SELECT src, tgt FROM {pa}), \
         anc(id, depth) AS (SELECT tgt, 1 FROM d WHERE src = '{s}' \
           UNION ALL SELECT d.tgt, anc.depth + 1 FROM anc JOIN d ON d.src = anc.id WHERE anc.depth < 8) \
         SELECT DISTINCT id FROM anc WHERE id NOT IN (SELECT src FROM d)",
        pa = e("Organisation", "parent", "Organisation"))
    });
    check("Q2", &|s| {
        format!(
        "WITH RECURSIVE d AS (SELECT src, tgt FROM {df}), \
         anc(id, depth) AS (SELECT tgt, 1 FROM d WHERE src = '{s}' \
           UNION ALL SELECT d.tgt, anc.depth + 1 FROM anc JOIN d ON d.src = anc.id WHERE anc.depth < 10) \
         SELECT DISTINCT id FROM anc WHERE id NOT IN (SELECT src FROM d)",
        df = e("Lemma", "derived_from", "Lemma"))
    });
    check("Q4", &|s| {
        format!(
            "WITH p AS (SELECT tgt FROM {kh} WHERE src = '{s}'), \
         o AS (SELECT DISTINCT m.tgt FROM {mo} m JOIN p ON m.src = p.tgt) \
         SELECT DISTINCT h.tgt FROM {hk} h JOIN o ON h.src = o.tgt WHERE h.tgt <> '{s}'",
            kh = e("Building", "keyholder", "Person"),
            mo = e("Person", "member_of", "Organisation"),
            hk = e("Organisation", "holds_keys_for", "Building")
        )
    });
    check("Q6", &|s| {
        format!(
        "WITH p AS (SELECT tgt FROM {ib} WHERE src = '{s}'), \
         i AS (SELECT DISTINCT n.tgt FROM {ins} n JOIN p ON n.src = p.tgt), \
         p2 AS (SELECT DISTINCT n.src FROM {ins} n JOIN i ON n.tgt = i.tgt) \
         SELECT DISTINCT c.tgt FROM {cov} c JOIN p2 ON c.src = p2.src \
         JOIN read_csv('{nb}', header=true, all_varchar=true) b ON b.id = c.tgt WHERE b.role = 'Shelter'",
        ib = e("Building", "insured_by", "Policy"), ins = e("Policy", "insurer", "Organisation"),
        cov = e("Policy", "covers", "Building"), nb = csv.join("nodes_Building.csv").display())
    });
    check("Q7", &|s| {
        format!(
            "WITH p AS (SELECT src FROM {la} WHERE tgt = '{s}'), \
         c AS (SELECT DISTINCT r.tgt FROM {ca} r JOIN p ON r.src = p.src) \
         SELECT DISTINCT l.tgt FROM {la} l JOIN c ON l.src = c.tgt",
            la = e("Person", "lives_at", "Building"),
            ca = e("Person", "carer", "Person")
        )
    });
    check("Q3", &|s| {
        format!(
            "SELECT DISTINCT c.tgt FROM {ls} a JOIN {sg} g ON g.src = a.tgt \
         JOIN {se} x ON x.src = g.tgt JOIN {ec} c ON c.src = x.tgt WHERE a.src = '{s}'",
            ls = e("Lemma", "sense", "Sense"),
            sg = e("Sense", "gloss", "Sense"),
            se = e("Sense", "example", "Example"),
            ec = e("Example", "contributor", "Person")
        )
    });
    check("C2", &|s| {
        format!(
        "SELECT DISTINCT src FROM read_csv('{}', header=true, all_varchar=true) WHERE tgt = '{s}'",
        csv.join("edges__*.csv").display())
    });
    // F1/F2: every bucket (and for F1 every seed) present in frontier.json.
    if let Some(f) = frontier {
        for b in f["F1"]["buckets"].as_array().cloned().unwrap_or_default() {
            let key = format!("F1@{}", b["bucket"].as_str().unwrap_or(""));
            check(&key, &|s| {
                format!(
                    "WITH m AS (SELECT src FROM {mo} WHERE tgt = '{s}'), \
                 bl AS (SELECT DISTINCT l.tgt FROM {la} l JOIN m ON l.src = m.src) \
                 SELECT DISTINCT k.tgt FROM {kh} k JOIN bl ON k.src = bl.tgt",
                    mo = e("Person", "member_of", "Organisation"),
                    la = e("Person", "lives_at", "Building"),
                    kh = e("Building", "keyholder", "Person")
                )
            });
        }
        for b in f["F2"]["buckets"].as_array().cloned().unwrap_or_default() {
            let key = format!("F2@{}", b["bucket"].as_str().unwrap_or(""));
            let bb = &b["bbox"];
            check(&key, &|_| {
                format!(
                    "WITH bl AS (SELECT id FROM read_csv('{nb}', header=true) \
                   WHERE lng BETWEEN {} AND {} AND lat BETWEEN {} AND {}), \
                 p AS (SELECT DISTINCT k.tgt FROM {kh} k JOIN bl ON k.src = bl.id) \
                 SELECT DISTINCT m.tgt FROM {mo} m JOIN p ON m.src = p.tgt",
                    bb["min_lng"],
                    bb["max_lng"],
                    bb["min_lat"],
                    bb["max_lat"],
                    nb = csv.join("nodes_Building.csv").display(),
                    kh = e("Building", "keyholder", "Person"),
                    mo = e("Person", "member_of", "Organisation")
                )
            });
        }
    }
    let b = &ctx.params["C1"]["bbox"];
    check("C1", &|_| {
        format!(
            "SELECT id FROM read_csv('{}', header=true) WHERE role = 'Shelter' \
         AND lng BETWEEN {} AND {} AND lat BETWEEN {} AND {}",
            csv.join("nodes_Building.csv").display(),
            b["min_lng"],
            b["max_lng"],
            b["min_lat"],
            b["max_lat"]
        )
    });
    if !c3_counts.is_empty() {
        let sql = format!(
            "SELECT m.tgt, count(DISTINCT k.tgt) FROM {kh} k JOIN {mo} m ON m.src = k.tgt GROUP BY 1 ORDER BY 1",
            kh = e("Building", "keyholder", "Person"), mo = e("Person", "member_of", "Organisation"));
        let mut st = c.prepare(&sql).unwrap();
        let want: Vec<(String, i64)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        checked += 1;
        if want.as_slice() != c3_counts {
            bad += 1;
            eprintln!(
                "VERIFY C3: harness {} orgs vs CSV {} orgs (or counts differ)",
                c3_counts.len(),
                want.len()
            );
        } else {
            eprintln!(
                "VERIFY C3: per-organisation keyholder counts identical to CSV ({} orgs)",
                want.len()
            );
        }
    }
    eprintln!("VERIFY total: {checked} answers checked, {bad} mismatches");
    if bad > 0 {
        die("CSV verification failed");
    }
}
