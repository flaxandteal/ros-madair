// SPDX-License-Identifier: AGPL-3.0-or-later
//! **WP0.3 — bytes per hop.** For a multihop query over a head, how many bytes and HTTP
//! round trips does a Range reader fetch, per hop and in total, and what fraction of the
//! fileset is that?
//!
//! Two measurements, per (query, seed, hop):
//!
//! 1. **Ground truth** (`--url` + `--log`): the hop SQL (chain mode) or the WP0.1 IR's
//!    hop-prefix IRs and full IR compiled by the real compiler (IR mode), run over httpfs
//!    against a head served by `bench/multihop/range_log_server.py`, one FRESH
//!    connection per run, each bracketed by `/__mark/` requests so the server log can be
//!    segmented. Hop k's wire bytes = prefix(k) − prefix(k−1). `total_bytes` and
//!    `fraction_of_fileset` are the full query's WIRE bytes (body only; response
//!    headers are `header_bytes`).
//! 2. **Model** (`model_*` fields): evaluate each hop's frontier locally, then from each
//!    store file's own `parquet_metadata` predict which column chunks and Bloom blocks
//!    DuckDB 1.5.5 fetches (see [`lazy_hop`]). `minmax` / `inlist` / `bloom` whole-row-
//!    group rules are kept under `alt_rules` for comparison only.
//!
//! The hop SQL is the compiler's own lowering (`ros-madair-compile`, `OnBacklink` /
//! `OnLink` / `Backlink` arms): a forward hop from a frontier is
//! `SELECT DISTINCT target_resource … FROM edges WHERE src_node=… AND src_nodegroup=…
//! AND src_resource IN (<inner>)`, nested. The seed leaf is `= '<seed>'` (as `HasLink` /
//! `Backlink` lower a single target).
//!
//! ```text
//! hop_bytes --head DIR --graphs DIR --queries chain.json|IRDIR [--seeds seeds.json]
//!           [--url http://127.0.0.1:PORT --log server.jsonl] [--scale N]
//!           [--threads N] [--repeats N [--repeat-only Q1,Q2,Q5]]
//!           [--max-seeds 20] [--only Q1,Q4] [--out full.json] [--e2e] [--explain]
//!           [--allow-unready]
//! hop_bytes --summarize --out results/bytes-1M.json full1.json [full2.json …]
//! hop_bytes --head … --graphs … --queries … --sql "<q>" ["<q>" …]
//! ```
//!
//! The corpus fingerprint sha256(stats.json ‖ seeds.json) next to the head must equal
//! `READY` (abort otherwise; `--allow-unready` for a scratch head without one).
//! `--threads` sets `SET threads=N` on every replica connection; `--e2e` runs only at
//! DuckDB's default thread count, because `DuckReader::open_http` exposes no connection.
//!
//! `chain.json`: `{"queries":[{"id":"Q4","seed_model":"Building",
//!   "hops":[["fwd","Building","keyholder"],["rev","Person","lives_at"],["backlink"]]}]}`
//! — `fwd M p`: from sources of model M along M.p to targets; `rev M p`: from targets
//! back to the M sources whose `p` points at them; `backlink`: untyped reverse hop over
//! `edges_rev`.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use duckdb::Connection;
use serde_json::{json, Value};

// ---------------------------------------------------------------- args / schema

struct Args {
    head: PathBuf,
    graphs: PathBuf,
    queries: PathBuf,
    seeds: Option<PathBuf>,
    url: Option<String>,
    log: Option<PathBuf>,
    out: Option<PathBuf>,
    scale: i64,
    max_seeds: usize,
    only: Option<String>,
    e2e: bool,
    explain: bool,
    /// `SET threads=N` on every replica connection (default: DuckDB's, = nproc).
    threads: Option<i64>,
    /// Full-IR wire repeats for the queries in `repeat_only` (concurrent-UNION variance).
    repeats: usize,
    repeat_only: Vec<String>,
    /// Run without a READY corpus fingerprint (scratch heads only).
    allow_unready: bool,
}

fn args() -> Args {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| {
        a.iter()
            .position(|x| x == k)
            .and_then(|i| a.get(i + 1))
            .cloned()
    };
    let req = |k: &str| {
        get(k).unwrap_or_else(|| {
            eprintln!("missing {k}; see the module docs for usage");
            std::process::exit(2)
        })
    };
    Args {
        head: req("--head").into(),
        graphs: req("--graphs").into(),
        queries: req("--queries").into(),
        seeds: get("--seeds").map(Into::into),
        url: get("--url").map(|u| u.trim_end_matches('/').to_string()),
        log: get("--log").map(Into::into),
        out: get("--out").map(Into::into),
        scale: get("--scale").and_then(|s| s.parse().ok()).unwrap_or(0),
        max_seeds: get("--max-seeds")
            .and_then(|s| s.parse().ok())
            .unwrap_or(20),
        only: get("--only"),
        e2e: a.iter().any(|x| x == "--e2e"),
        explain: a.iter().any(|x| x == "--explain"),
        threads: get("--threads").map(|s| s.parse().expect("--threads N")),
        repeats: get("--repeats")
            .and_then(|s| s.parse().ok())
            .unwrap_or(1)
            .max(1),
        repeat_only: get("--repeat-only")
            .map(|s| s.split(',').map(String::from).collect())
            .unwrap_or_else(|| vec!["Q1".into(), "Q2".into(), "Q5".into()]),
        allow_unready: a.iter().any(|x| x == "--allow-unready"),
    }
}

/// model name → graph id; (model, alias) → (node id, nodegroup id).
struct Schema {
    models: HashMap<String, String>,
    nodes: HashMap<(String, String), (String, String)>,
    /// graph id → parsed graph (for the real-reader `--e2e` check)
    graphs: HashMap<String, alizarin_core::graph::StaticGraph>,
}

fn load_schema(dir: &Path) -> Schema {
    let mut s = Schema {
        models: HashMap::new(),
        nodes: HashMap::new(),
        graphs: HashMap::new(),
    };
    for e in std::fs::read_dir(dir).expect("graphs dir") {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        for g in v["graph"].as_array().into_iter().flatten() {
            let name = g["name"].as_str().unwrap_or("").to_string();
            let gid = g["graphid"].as_str().unwrap().to_string();
            s.models.insert(name.clone(), gid.clone());
            if let Ok(sg) = serde_json::from_value(g.clone()) {
                s.graphs.insert(gid, sg);
            }
            for n in g["nodes"].as_array().into_iter().flatten() {
                if let (Some(alias), Some(id), Some(ng)) = (
                    n["alias"].as_str(),
                    n["nodeid"].as_str(),
                    n["nodegroup_id"].as_str(),
                ) {
                    s.nodes
                        .insert((name.clone(), alias.to_string()), (id.into(), ng.into()));
                }
            }
        }
    }
    s
}

// ---------------------------------------------------------------- hops / SQL

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fwd,
    Rev,
    Backlink,
}

#[derive(Clone)]
struct Hop {
    kind: Kind,
    node: String,
    ng: String,
    label: String,
}

impl Hop {
    fn store(&self) -> &'static str {
        if self.kind == Kind::Backlink {
            "edges_rev"
        } else {
            "edges"
        }
    }
    fn probe_col(&self) -> &'static str {
        if self.kind == Kind::Fwd {
            "src_resource"
        } else {
            "target_resource"
        }
    }
    fn out_col(&self) -> &'static str {
        if self.kind == Kind::Fwd {
            "target_resource"
        } else {
            "src_resource"
        }
    }
    /// Columns DuckDB must read for this hop (src_tile is never touched).
    fn cols(&self) -> Vec<&'static str> {
        match self.kind {
            Kind::Backlink => vec!["target_resource", "src_resource"],
            _ => vec![
                "src_node",
                "src_nodegroup",
                "src_resource",
                "target_resource",
            ],
        }
    }
    /// The compiler's lowering of one hop around an inner probe (`= 'x'` or `IN (…)`).
    fn sql(&self, probe: &str) -> String {
        let (out, pc) = (self.out_col(), self.probe_col());
        match self.kind {
            Kind::Backlink => {
                format!("SELECT DISTINCT {out} AS resource_id FROM edges_rev WHERE {pc} {probe}")
            }
            _ => format!(
                "SELECT DISTINCT {out} AS resource_id FROM edges \
                 WHERE src_node = '{}' AND src_nodegroup = '{}' AND {pc} {probe}",
                self.node, self.ng
            ),
        }
    }
}

/// SQL of hops[0..k] from `seed` (k ≥ 1).
fn prefix_sql(hops: &[Hop], seed: &str, k: usize) -> String {
    let mut s = hops[0].sql(&format!("= '{seed}'"));
    for h in &hops[1..k] {
        s = h.sql(&format!("IN ({s})"));
    }
    s
}

struct QSpec {
    id: String,
    seed_model: String,
    hops: Vec<Hop>,
    /// Optional real IR for the same query (`$SEED` / `$M:<Model>` placeholders), run
    /// through `DuckReader::open_http` + `resolve_ids_linked` under `--e2e`.
    ir: Option<String>,
    /// IR mode (`--queries <dir>` of WP0.1 files): per-hop prefix IRs and the full IR,
    /// compiled by the real compiler for the ground truth.
    prefix_ir: Vec<Value>,
    full_ir: Option<Value>,
    /// What the hop-chain model does NOT cover (residual terms of the IR).
    notes: Vec<String>,
}

/// Rewrite model names to graph ids (every `"model": "<Name>"`), and C1's bbox
/// placeholders (`"$C1.min_lng"` …) to numbers from `params.json`.
fn ir_subst(v: &Value, schema: &Schema, params: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| {
                    let nx = match (k.as_str(), x.as_str()) {
                        ("model", Some(name)) if schema.models.contains_key(name) => {
                            Value::String(schema.models[name].clone())
                        }
                        _ => ir_subst(x, schema, params),
                    };
                    (k.clone(), nx)
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(|x| ir_subst(x, schema, params)).collect()),
        Value::String(t) if t.starts_with("$C1.") => params["C1"]["bbox"][&t[4..]].clone(),
        _ => v.clone(),
    }
}

/// Model name for a graph id.
fn model_of(schema: &Schema, gid: &str) -> String {
    schema
        .models
        .iter()
        .find(|(_, g)| g.as_str() == gid)
        .map(|(m, _)| m.clone())
        .unwrap_or_else(|| gid.to_string())
}

fn mk_hop(schema: &Schema, kind: Kind, model: &str, path: &str) -> Hop {
    let (node, ng) = schema
        .nodes
        .get(&(model.to_string(), path.to_string()))
        .unwrap_or_else(|| panic!("no node {model}.{path}"))
        .clone();
    let k = if kind == Kind::Fwd { "fwd" } else { "rev" };
    Hop {
        kind,
        node,
        ng,
        label: format!("{k}:{model}.{path}"),
    }
}

/// Extract the seed-anchored hop chain (innermost first) from an IR expression in
/// `model` (a model NAME). `None` = no seed-anchored chain in this subtree. Residual
/// terms (a `not`, a `concept`, the shorter unrolled depths of an `any`) are noted.
fn ir_chain(e: &Value, model: &str, schema: &Schema, notes: &mut Vec<String>) -> Option<Vec<Hop>> {
    let (tag, body) = e.as_object()?.iter().next()?;
    match tag.as_str() {
        "backlink" => match body["target"].as_str()? {
            "$SELF" => Some(vec![]),
            "$SEED" => Some(vec![Hop {
                kind: Kind::Backlink,
                node: String::new(),
                ng: String::new(),
                label: "backlink".into(),
            }]),
            _ => None,
        },
        "has_link" if body["target"].as_str() == Some("$SEED") => Some(vec![mk_hop(
            schema,
            Kind::Rev,
            model,
            body["path"].as_str()?,
        )]),
        "on_backlink" => {
            let src = model_of(schema, body["model"].as_str()?);
            let mut c = ir_chain(&body["where"], &src, schema, notes)?;
            c.push(mk_hop(schema, Kind::Fwd, &src, body["path"].as_str()?));
            Some(c)
        }
        "on_link" => {
            let tgt = model_of(schema, body["model"].as_str()?);
            let mut c = ir_chain(&body["where"], &tgt, schema, notes)?;
            c.push(mk_hop(schema, Kind::Rev, model, body["path"].as_str()?));
            Some(c)
        }
        "all" | "any" => {
            let mut best: Option<Vec<Hop>> = None;
            for ch in body.as_array()? {
                let mut sub = vec![];
                match ir_chain(ch, model, schema, &mut sub) {
                    Some(c) if best.as_ref().map(|b| c.len() > b.len()).unwrap_or(true) => {
                        if let Some(b) = &best {
                            notes.push(format!(
                                "{tag}: shorter chain of {} hops not modelled",
                                b.len()
                            ));
                        }
                        best = Some(c);
                    }
                    Some(c) => notes.push(format!(
                        "{tag}: shorter chain of {} hops not modelled",
                        c.len()
                    )),
                    None => notes.push(format!(
                        "{tag}: residual term `{}` not modelled",
                        ch.as_object()
                            .and_then(|o| o.keys().next().cloned())
                            .unwrap_or_default()
                    )),
                }
                notes.extend(sub);
            }
            best
        }
        _ => None,
    }
}

fn load_ir_dir(dir: &Path, schema: &Schema) -> Vec<QSpec> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("json"))
        .collect();
    files.sort();
    let mut out = vec![];
    for p in files {
        let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        let mut notes = vec![];
        let model = v["query"]["model"].as_str().unwrap_or("").to_string();
        let hops = ir_chain(&v["query"]["where"], &model, schema, &mut notes).unwrap_or_default();
        out.push(QSpec {
            id: v["id"].as_str().unwrap().into(),
            seed_model: v["seed_model"].as_str().unwrap_or("").into(),
            hops,
            ir: None,
            prefix_ir: v["hop_prefixes"].as_array().cloned().unwrap_or_default(),
            full_ir: Some(v["query"].clone()),
            notes,
        });
    }
    out
}

fn load_queries(path: &Path, schema: &Schema) -> Vec<QSpec> {
    if path.is_dir() {
        return load_ir_dir(path, schema);
    }
    let v: Value = serde_json::from_slice(&std::fs::read(path).expect("queries")).unwrap();
    let mut out = vec![];
    for q in v["queries"].as_array().expect("queries[]") {
        let mut hops = vec![];
        for h in q["hops"].as_array().unwrap() {
            let h: Vec<&str> = h
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap())
                .collect();
            let kind = match h[0] {
                "fwd" => Kind::Fwd,
                "rev" => Kind::Rev,
                "backlink" => Kind::Backlink,
                k => panic!("hop kind {k}"),
            };
            let (node, ng, label) = if kind == Kind::Backlink {
                (String::new(), String::new(), "backlink".to_string())
            } else {
                let (n, g) = schema
                    .nodes
                    .get(&(h[1].to_string(), h[2].to_string()))
                    .unwrap_or_else(|| panic!("no node {}.{}", h[1], h[2]))
                    .clone();
                (n, g, format!("{}:{}.{}", h[0], h[1], h[2]))
            };
            hops.push(Hop {
                kind,
                node,
                ng,
                label,
            });
        }
        out.push(QSpec {
            id: q["id"].as_str().unwrap().into(),
            seed_model: q["seed_model"].as_str().unwrap_or("").into(),
            hops,
            ir: q.get("ir").map(|v| {
                let mut t = v.to_string();
                for (m, g) in &schema.models {
                    t = t.replace(&format!("$M:{m}"), g);
                }
                t
            }),
            prefix_ir: vec![],
            full_ir: None,
            notes: vec![],
        });
    }
    out
}

// ---------------------------------------------------------------- head files / metadata

struct Head {
    /// store view name → [(artifact path relative to head, local path)]
    stores: HashMap<&'static str, Vec<(String, PathBuf)>>,
    /// EVERY view `DuckReader::open_http` registers: (view, hive, artifact paths)
    views: Vec<(&'static str, bool, Vec<String>)>,
    fileset_bytes: i64,
}

fn load_head(head: &Path) -> Head {
    let m: Value =
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).expect("manifest"))
            .unwrap();
    let mut stores: HashMap<&'static str, Vec<(String, PathBuf)>> = HashMap::new();
    let mut fileset = std::fs::metadata(head.join("manifest.json")).unwrap().len() as i64;
    let mut views: Vec<(&'static str, bool, Vec<String>)> = [
        ("tiles", true),
        ("edges", false),
        ("edges_rev", false),
        ("concept_index", false),
        ("ordered_index", false),
        ("grid", false),
        ("resources", false),
        ("concepts", false),
    ]
    .iter()
    .map(|(v, h)| (*v, *h, vec![]))
    .collect();
    for a in m["artifacts"].as_array().expect("artifacts") {
        let p = a["path"].as_str().unwrap().to_string();
        let local = head.join(&p);
        fileset += std::fs::metadata(&local)
            .map(|m| m.len() as i64)
            .unwrap_or(0);
        // same prefix order as `http_layer_stores`
        let view = if p.starts_with("tiles_") {
            Some(0)
        } else if p.starts_with("redges_") {
            Some(2)
        } else if p.starts_with("edges_") {
            Some(1)
        } else if p.starts_with("concept_catalog") {
            Some(7)
        } else if p.starts_with("concepts_") {
            Some(3)
        } else if p.starts_with("ordered_") {
            Some(4)
        } else if p.starts_with("grid_") {
            Some(5)
        } else if p.starts_with("resources_") {
            Some(6)
        } else {
            None
        };
        if let Some(i) = view {
            views[i].2.push(p.clone());
        }
        let store = if p.starts_with("redges_") {
            "edges_rev"
        } else if p.starts_with("edges_") {
            "edges"
        } else {
            continue;
        };
        stores.entry(store).or_default().push((p, local));
    }
    for v in stores.values_mut() {
        v.sort();
    }
    views.retain(|v| !v.2.is_empty());
    Head {
        stores,
        views,
        fileset_bytes: fileset,
    }
}

#[derive(Default, Clone)]
struct Chunk {
    min: String,
    max: String,
    size: i64,
    bloom: bool,
    /// schema position (DuckDB evaluates filter columns in this order)
    col_id: i64,
    /// byte offset of the chunk's first page (dictionary page if any)
    start: i64,
    /// Bloom-filter block (offset, length); length 0 = none
    bloom_off: i64,
    bloom_len: i64,
}

struct FileMeta {
    path: PathBuf,
    footer: i64,
    /// row_group_id → column → chunk
    rgs: BTreeMap<i64, HashMap<String, Chunk>>,
    /// row_group_id → (first row, num rows)
    rows: BTreeMap<i64, (i64, i64)>,
}

fn footer_len(p: &Path) -> i64 {
    let mut f = std::fs::File::open(p).unwrap();
    use std::io::Seek;
    f.seek(std::io::SeekFrom::End(-8)).unwrap();
    let mut b = [0u8; 8];
    f.read_exact(&mut b).unwrap();
    u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64 + 8
}

fn file_meta(conn: &Connection, p: &Path) -> FileMeta {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT row_group_id, path_in_schema, coalesce(stats_min_value,''), \
             coalesce(stats_max_value,''), total_compressed_size, \
             coalesce(bloom_filter_length, 0) > 0, column_id, \
             CASE WHEN coalesce(dictionary_page_offset, 0) > 0 \
                  THEN least(dictionary_page_offset, data_page_offset) ELSE data_page_offset END, \
             coalesce(bloom_filter_offset, 0), coalesce(bloom_filter_length, 0) \
             FROM parquet_metadata('{}')",
            p.display()
        ))
        .unwrap();
    let mut rgs: BTreeMap<i64, HashMap<String, Chunk>> = BTreeMap::new();
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                Chunk {
                    min: r.get(2)?,
                    max: r.get(3)?,
                    size: r.get(4)?,
                    bloom: r.get(5)?,
                    col_id: r.get(6)?,
                    start: r.get(7)?,
                    bloom_off: r.get(8)?,
                    bloom_len: r.get(9)?,
                },
            ))
        })
        .unwrap();
    for r in rows {
        let (rg, col, c) = r.unwrap();
        rgs.entry(rg).or_default().insert(col, c);
    }
    let mut st = conn
        .prepare(&format!(
            "SELECT DISTINCT row_group_id, row_group_num_rows FROM parquet_metadata('{}') ORDER BY 1",
            p.display()
        ))
        .unwrap();
    let mut rows = BTreeMap::new();
    let mut at = 0i64;
    for r in st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
        .unwrap()
    {
        let (rg, n) = r.unwrap();
        rows.insert(rg, (at, n));
        at += n;
    }
    FileMeta {
        path: p.to_path_buf(),
        footer: footer_len(p),
        rgs,
        rows,
    }
}

// ---------------------------------------------------------------- the model

#[derive(Default, Clone, Debug)]
struct Acc {
    bytes: i64,
    rgs: i64,
}

#[derive(Default, Clone, Debug)]
struct HopModel {
    band_rgs: i64,
    total_rgs: i64,
    band_bytes: i64,
    minmax: Acc,
    inlist: Acc,
    bloom: Acc,
    bloom_present: bool,
    footer_bytes: i64,
    files: usize,
    /// (file idx, rg) under each rule — for cross-hop union accounting
    minmax_set: Vec<(usize, i64)>,
}

fn in_range(c: &Chunk, v: &str) -> bool {
    c.min.as_str() <= v && v <= c.max.as_str()
}

/// `frontier` sorted ascending; for hop 1 it is `[seed]`.
fn model_hop(
    conn: &Connection,
    files: &[FileMeta],
    file_base: usize,
    h: &Hop,
    frontier: &[String],
) -> HopModel {
    let mut m = HopModel {
        files: files.len(),
        ..Default::default()
    };
    let cols = h.cols();
    let pc = h.probe_col();
    let (lo, hi) = match (frontier.first(), frontier.last()) {
        (Some(a), Some(b)) => (a.as_str(), b.as_str()),
        _ => ("", ""),
    };
    for (fi, f) in files.iter().enumerate() {
        m.footer_bytes += f.footer;
        // Bloom probes, per file, only when the probe column carries filters.
        let has_bloom = f
            .rgs
            .values()
            .any(|cs| cs.get(pc).map(|c| c.bloom).unwrap_or(false));
        let mut bloom_keep: HashMap<i64, bool> = HashMap::new();
        for (&rg, cs) in &f.rgs {
            m.total_rgs += 1;
            let size: i64 = cols
                .iter()
                .map(|c| cs.get(*c).map(|x| x.size).unwrap_or(0))
                .sum();
            if h.kind != Kind::Backlink {
                let ok = cs
                    .get("src_node")
                    .map(|c| in_range(c, &h.node))
                    .unwrap_or(false)
                    && cs
                        .get("src_nodegroup")
                        .map(|c| in_range(c, &h.ng))
                        .unwrap_or(false);
                if !ok {
                    continue;
                }
            }
            m.band_rgs += 1;
            m.band_bytes += size;
            if frontier.is_empty() {
                continue;
            }
            let c = &cs[pc];
            // minmax: dynamic [lo, hi] range filter
            if !(hi < c.min.as_str() || lo > c.max.as_str()) {
                m.minmax.bytes += size;
                m.minmax.rgs += 1;
                m.minmax_set.push((file_base + fi, rg));
            }
            // inlist: some frontier value inside [min, max]
            let i = frontier.partition_point(|v| v.as_str() < c.min.as_str());
            let hit = i < frontier.len() && frontier[i].as_str() <= c.max.as_str();
            if hit {
                m.inlist.bytes += size;
                m.inlist.rgs += 1;
                let keep = if has_bloom && c.bloom {
                    m.bloom_present = true;
                    if bloom_keep.is_empty() {
                        bloom_keep = bloom_probe(conn, &f.path, pc, frontier);
                    }
                    *bloom_keep.get(&rg).unwrap_or(&true)
                } else {
                    true
                };
                if keep {
                    m.bloom.bytes += size;
                    m.bloom.rgs += 1;
                }
            }
        }
    }
    m
}

/// **The lazy-fetch model** — what DuckDB 1.5.5's Parquet reader actually pulls, per chunk.
/// 1. Row-group prune on stats, CONSTANT filters only: `src_node`, `src_nodegroup`, and
///    the probe column when the hop's frontier is a single id (the seed leaf `= 'x'`, or
///    a one-key build side, which DuckDB pushes as a plain equality). A frontier of ≥2
///    ids pushes `optional: IN (…) AND optional: >= min AND optional: <= max` plus a
///    runtime Bloom filter: OPTIONAL filters do not prune row groups by stats, they only
///    filter rows after the probe column is fetched — so every band row group pays for
///    its probe-column chunk.
/// 2. Bloom probes: per row group, the constant equalities are checked in turn
///    (`src_resource` equality, `src_nodegroup`, `src_node`, `target_resource` equality):
///    a stats test, stopping on exclusion; then, if the chunk carries a Bloom filter —
///    even when the stats say always-true — one GET of the filter block
///    (`~bloom:<col>`), stopping on exclusion. Blocks inside the tail the open phase
///    already cached (the last max(16 KiB, footer) bytes) cost nothing.
/// 3. In a surviving row group, filter columns are fetched one by one in schema
///    order; after each, if no row of the row group survives the filters so far, the
///    remaining columns are never fetched.
/// 4. If rows survive every filter, the projection-only columns are fetched too.
/// 5. An EMPTY build side pushes nothing; the probe stops early, but each scan thread
///    has already claimed a row group: up to `min(threads, band row groups)` row groups
///    are read (the first ones in scan order — an approximation).
///    Survivor counts are exact, from the local file (frontier membership is exact; the
///    runtime Bloom filter's false positives are ignored).
///    Returns the pieces fetched: (file index, row group, column | `~bloom:c` | `~tail`, bytes).
fn lazy_hop(
    conn: &Connection,
    files: &[FileMeta],
    file_base: usize,
    h: &Hop,
    frontier: &[String],
    is_seed: bool,
    threads: i64,
) -> Vec<(usize, i64, String, i64)> {
    let pc = h.probe_col();
    let mut filters: Vec<(&str, String)> = vec![];
    // constant-equality columns: stats-pruned and Bloom-probed
    let mut consts: Vec<(&str, String)> = vec![];
    if h.kind != Kind::Backlink {
        filters.push(("src_node", format!("src_node = '{}'", h.node)));
        filters.push(("src_nodegroup", format!("src_nodegroup = '{}'", h.ng)));
        // Observed check order (server log, 1M + small head): a `src_resource` equality
        // first (schema position 0), then src_nodegroup, src_node, then a
        // `target_resource` equality.
        consts.push(("src_nodegroup", h.ng.clone()));
        consts.push(("src_node", h.node.clone()));
    }
    let single = is_seed || frontier.len() == 1;
    let empty = !is_seed && frontier.is_empty();
    if single {
        filters.push((pc, format!("{pc} = '{}'", frontier[0])));
        if pc == "src_resource" {
            consts.insert(0, (pc, frontier[0].clone()));
        } else {
            consts.push((pc, frontier[0].clone()));
        }
    } else if !empty {
        conn.execute_batch("CREATE OR REPLACE TEMP TABLE frontier (v VARCHAR);")
            .unwrap();
        {
            let mut app = conn.appender("frontier").unwrap();
            for v in frontier {
                app.append_row([v.as_str()]).unwrap();
            }
        }
        filters.push((pc, format!("{pc} IN (SELECT v FROM frontier)")));
    }
    let mut out = vec![];
    let mut empty_budget = threads.max(1);
    for (fi, f) in files.iter().enumerate() {
        // 1+2. per row group, each constant filter in turn: stats check (stop on
        // exclusion), then — even when the stats say always-true — a Bloom probe GET if
        // the chunk has a filter (stop on exclusion).
        let mut probes: HashMap<&str, HashMap<i64, bool>> = HashMap::new();
        // The open phase reads the last max(16 KiB, footer) bytes of each file and the
        // external file cache keeps them: a Bloom block inside that tail costs no GET.
        let fsize = std::fs::metadata(&f.path)
            .map(|m| m.len() as i64)
            .unwrap_or(0);
        let cached_from = fsize - f.footer.max(16384);
        let mut keep: Vec<i64> = vec![];
        let mut blooms: Vec<(i64, String, i64)> = vec![];
        for (&rg, cs) in &f.rgs {
            let mut ok = true;
            for (c, v) in &consts {
                let ch = &cs[*c];
                if !in_range(ch, v) {
                    ok = false;
                    break;
                }
                if ch.bloom_len > 0 {
                    if ch.bloom_off < cached_from {
                        blooms.push((rg, format!("~bloom:{c}"), ch.bloom_len));
                    }
                    let pr = probes
                        .entry(*c)
                        .or_insert_with(|| bloom_probe(conn, &f.path, c, std::slice::from_ref(v)));
                    if !*pr.get(&rg).unwrap_or(&true) {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                keep.push(rg);
            }
        }
        if empty {
            let n = (empty_budget as usize).min(keep.len());
            keep.truncate(n);
            empty_budget -= n as i64;
        }
        for (rg, c, b) in blooms {
            out.push((file_base + fi, rg, c, b));
        }
        if keep.is_empty() {
            continue;
        }
        // 3. survivors per row group after each filter prefix (schema order)
        let any = f.rgs.values().next().unwrap();
        let mut fl = filters.clone();
        fl.sort_by_key(|(c, _)| any[*c].col_id);
        let case = f
            .rows
            .iter()
            .map(|(rg, (a, n))| format!("WHEN file_row_number < {} THEN {rg}", a + n))
            .collect::<Vec<_>>()
            .join(" ");
        let mut conds = vec![];
        let mut acc = String::from("true");
        for (_, p) in &fl {
            acc = format!("{acc} AND {p}");
            conds.push(format!("count(*) FILTER (WHERE {acc})"));
        }
        let counts_sql = format!(
            "SELECT rg{} FROM (SELECT *, CASE {case} END AS rg FROM              read_parquet('{}', file_row_number=true)) WHERE rg IN ({}) GROUP BY rg",
            conds.iter().map(|c| format!(", {c}")).collect::<String>(),
            f.path.display(),
            keep.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")
        );
        let mut st = conn.prepare(&counts_sql).unwrap();
        let mut surv: HashMap<i64, Vec<i64>> = HashMap::new();
        for r in st
            .query_map([], |r| {
                let rg: i64 = r.get(0)?;
                let mut v = vec![];
                for j in 0..fl.len() {
                    v.push(r.get::<_, i64>(j + 1)?);
                }
                Ok((rg, v))
            })
            .unwrap()
        {
            let (rg, v) = r.unwrap();
            surv.insert(rg, v);
        }
        let proj: Vec<&str> = h
            .cols()
            .into_iter()
            .filter(|c| !fl.iter().any(|(fc, _)| fc == c))
            .collect();
        for rg in keep {
            let cs = &f.rgs[&rg];
            let counts = surv.get(&rg).cloned().unwrap_or_else(|| vec![0; fl.len()]);
            let mut alive = true;
            for (j, (c, _)) in fl.iter().enumerate() {
                out.push((file_base + fi, rg, c.to_string(), cs[*c].size));
                if counts[j] == 0 {
                    alive = false;
                    break;
                }
            }
            if alive {
                for c in &proj {
                    out.push((file_base + fi, rg, c.to_string(), cs[*c].size));
                }
            }
        }
        // Tail over-read (observed, DuckDB 1.5.5 + httpfs): when the chunk that ends
        // exactly where the file's FINAL row group begins is fetched, the GET runs on to
        // the footer — pulling the whole last row group (every column, src_tile too)
        // plus the Bloom-filter block. Charged as a pseudo-chunk `~tail`.
        let last = *f.rows.keys().last().unwrap();
        let last_start = f.rgs[&last].values().map(|c| c.start).min().unwrap();
        let size = std::fs::metadata(&f.path)
            .map(|m| m.len() as i64)
            .unwrap_or(0);
        let footer_start = size - f.footer;
        // ...but only when the last row group is not itself being read this hop (then
        // its chunks are fetched individually and the run-on does not happen).
        let real = |c: &str| !c.starts_with('~');
        let last_read = out
            .iter()
            .any(|(fx, rg, c, _)| *fx == file_base + fi && *rg == last && real(c));
        let hit = !last_read
            && out.iter().any(|(fx, rg, c, _)| {
                *fx == file_base + fi
                    && real(c)
                    && f.rgs[rg][c].start + f.rgs[rg][c].size == last_start
            });
        if hit {
            out.push((
                file_base + fi,
                last,
                "~tail".to_string(),
                footer_start - last_start,
            ));
        }
    }
    out
}

/// row_group_id → "some frontier value may be present" by the chunk's Bloom filter.
fn bloom_probe(conn: &Connection, p: &Path, col: &str, frontier: &[String]) -> HashMap<i64, bool> {
    let mut keep: HashMap<i64, bool> = HashMap::new();
    for v in frontier.iter().take(5000) {
        let mut st = conn
            .prepare(&format!(
                "SELECT row_group_id, bloom_filter_excludes FROM parquet_bloom_probe('{}', '{col}', '{v}')",
                p.display()
            ))
            .unwrap();
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)))
            .unwrap();
        for r in rows {
            let (rg, excl) = r.unwrap();
            let e = keep.entry(rg).or_insert(false);
            *e |= !excl;
        }
    }
    keep
}

// ---------------------------------------------------------------- ground truth

fn mark(base: &str, label: &str) {
    let hostport = base.trim_start_matches("http://");
    let hostport = hostport.split('/').next().unwrap();
    let mut s = std::net::TcpStream::connect(hostport).expect("connect to log server");
    write!(
        s,
        "GET /__mark/{label} HTTP/1.1\r\nHost: {hostport}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut buf = vec![];
    let _ = s.read_to_end(&mut buf);
}

/// Fresh httpfs connection with the `edges` / `edges_rev` views exactly as
/// `DuckReader::open_http` builds them (explicit URL lists, `union_by_name`).
fn http_conn(base: &str, head: &Head) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("INSTALL httpfs; LOAD httpfs;")
        .expect("httpfs (INSTALL needs network once, or a cached ~/.duckdb/extensions)");
    for (view, hive, files) in &head.views {
        let list = files
            .iter()
            .map(|p| format!("'{base}/{p}'"))
            .collect::<Vec<_>>()
            .join(", ");
        let opts = if *hive {
            ", hive_partitioning=true"
        } else {
            ""
        };
        conn.execute_batch(&format!(
            "CREATE VIEW {view} AS SELECT * FROM read_parquet([{list}]{opts}, union_by_name=true);"
        ))
        .unwrap();
    }
    conn
}

/// Compile one WP0.1 IR (placeholders substituted) with the real compiler, and apply
/// the harness's `$SELF` splice (AUDIT.md G1).
fn compile_ir(ir: &Value, seed: &str, schema: &Schema, params: &Value, head: &Head) -> String {
    let v = ir_subst(ir, schema, params);
    let txt = v.to_string().replace("$SEED", seed);
    let q: ros_madair_query::Query = serde_json::from_str(&txt).expect("IR parse");
    let graph = &schema.graphs[q.model.as_id().expect("a model, not a class")];
    let all: Vec<&alizarin_core::graph::StaticGraph> = std::iter::once(graph)
        .chain(
            schema
                .graphs
                .iter()
                .filter(|(g, _)| **g != q.model)
                .map(|(_, v)| v),
        )
        .collect();
    let has = |n: &str| head.views.iter().any(|(v, _, _)| *v == n);
    let sql = ros_madair_compile::compile_query(
        &q,
        graph,
        &all,
        &ros_madair_handlers::default_registry(),
        has("concepts"),
        has("edges"),
        has("concept_index"),
        has("ordered_index"),
        has("grid"),
        false, // no spatial extension loaded (as open_layers; Bbox lowers coarse)
        &std::collections::HashSet::new(),
    )
    .expect("compile");
    sql.replace(
        "SELECT DISTINCT src_resource AS resource_id FROM edges_rev WHERE target_resource = '$SELF'",
        &format!("SELECT '{seed}' AS resource_id"),
    )
}

fn local_conn(head: &Head) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    for (view, files) in &head.stores {
        let list = files
            .iter()
            .map(|(_, l)| format!("'{}'", l.display()))
            .collect::<Vec<_>>()
            .join(", ");
        conn.execute_batch(&format!(
            "CREATE VIEW {view} AS SELECT * FROM read_parquet([{list}], union_by_name=true);"
        ))
        .unwrap();
    }
    conn
}

fn ids_raw(conn: &Connection, sql: &str) -> Vec<String> {
    let mut st = conn.prepare(sql).unwrap();
    st.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn ids(conn: &Connection, sql: &str) -> Vec<String> {
    let mut st = conn.prepare(sql).unwrap();
    let mut v: Vec<String> = st
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    v.sort();
    v
}

#[derive(Default, Clone, Debug)]
struct Wire {
    bytes: i64,
    /// response status line + header bytes (server-measured; not in `bytes`)
    header_bytes: i64,
    gets: i64,
    heads: i64,
    per_file: BTreeMap<String, (i64, i64)>,
    /// (path, first byte, last byte) of every ranged GET
    ranges: Vec<(String, i64, i64)>,
}

/// Segment the server log between two marks.
fn wire_between(log: &[Value], from: &str, to: &str) -> Wire {
    let mut w = Wire::default();
    let mut on = false;
    for r in log {
        if let Some(m) = r["mark"].as_str() {
            if m == from {
                on = true;
            } else if m == to && on {
                break;
            }
            continue;
        }
        if !on {
            continue;
        }
        let b = r["bytes"].as_i64().unwrap_or(0);
        w.bytes += b;
        w.header_bytes += r["header_bytes"].as_i64().unwrap_or(0);
        let path = r["path"].as_str().unwrap_or("").to_string();
        let e = w.per_file.entry(path).or_default();
        e.0 += b;
        e.1 += 1;
        match r["method"].as_str() {
            Some("HEAD") => w.heads += 1,
            _ => w.gets += 1,
        }
        if let Some(rg) = r["range"].as_str() {
            let sp: Vec<&str> = rg.trim_start_matches("bytes=").split('-').collect();
            if let (Ok(a), Ok(b)) = (
                sp[0].parse::<i64>(),
                sp.get(1).unwrap_or(&"").parse::<i64>(),
            ) {
                w.ranges
                    .push((r["path"].as_str().unwrap_or("").to_string(), a, b));
            }
        }
    }
    w
}

#[derive(Default)]
struct Attr {
    /// bytes by "file#rg:col"
    chunks: BTreeMap<String, i64>,
    footer: i64,
    /// bytes inside Bloom-filter blocks, and the GETs that touch Bloom blocks only
    bloom: i64,
    bloom_gets: i64,
    other: i64,
    /// distinct (file, row group) touched by a column-chunk range
    rgs: usize,
}

/// Attribute wire ranges to (file, row group, column) chunks / Bloom blocks / footer / other.
fn attribute(w: &Wire, by_path: &HashMap<String, &FileMeta>) -> Attr {
    let mut at = Attr::default();
    let mut rgs: std::collections::HashSet<(String, i64)> = Default::default();
    for (path, a, b) in &w.ranges {
        let Some(f) = by_path.get(path.trim_start_matches('/')) else {
            at.other += b - a + 1;
            continue;
        };
        let size = std::fs::metadata(&f.path)
            .map(|m| m.len() as i64)
            .unwrap_or(0);
        let fstart = size - f.footer;
        let mut covered = 0i64;
        let (mut in_chunk, mut in_bloom) = (0i64, 0i64);
        if *b >= fstart {
            let o = b.min(&(size - 1)) - a.max(&fstart) + 1;
            at.footer += o;
            covered += o;
        }
        for (rg, cs) in &f.rgs {
            for (col, c) in cs {
                let (cs0, ce) = (c.start, c.start + c.size - 1);
                let o = (*b).min(ce) - (*a).max(cs0) + 1;
                if o > 0 {
                    covered += o;
                    in_chunk += o;
                    *at.chunks
                        .entry(format!("{}#{rg}:{col}", short(path)))
                        .or_default() += o;
                    rgs.insert((path.clone(), *rg));
                }
                if c.bloom_len > 0 {
                    let (b0, be) = (c.bloom_off, c.bloom_off + c.bloom_len - 1);
                    let o = (*b).min(be) - (*a).max(b0) + 1;
                    if o > 0 {
                        covered += o;
                        in_bloom += o;
                        at.bloom += o;
                    }
                }
            }
        }
        if in_bloom > 0 && in_chunk == 0 {
            at.bloom_gets += 1;
        }
        at.other += (b - a + 1) - covered;
    }
    at.rgs = rgs.len();
    at
}

fn short(p: &str) -> String {
    let p = p.trim_start_matches('/').trim_end_matches(".parquet");
    let (kind, rest) = p.split_once('_').unwrap_or((p, ""));
    format!("{kind}..{}", &rest[rest.len().saturating_sub(4)..])
}

fn read_log(p: &Path) -> Vec<Value> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

// ---------------------------------------------------------------- seeds

fn pick_seeds(local: &Connection, q: &QSpec, n: usize) -> Vec<String> {
    let h = &q.hops[0];
    // Resources that have ≥1 edge on the first hop, in the seed's role (source for
    // fwd, target for rev/backlink).
    let sql = match h.kind {
        Kind::Fwd => format!(
            "SELECT DISTINCT src_resource FROM edges WHERE src_node='{}' ORDER BY 1",
            h.node
        ),
        Kind::Rev => format!(
            "SELECT DISTINCT target_resource FROM edges WHERE src_node='{}' ORDER BY 1",
            h.node
        ),
        Kind::Backlink => "SELECT DISTINCT target_resource FROM edges_rev ORDER BY 1".into(),
    };
    let cand = ids(local, &sql);
    // Deterministic draw without replacement (LCG, seed 42).
    let mut a: u64 = 42;
    let mut idx: Vec<usize> = (0..cand.len()).collect();
    let mut out = vec![];
    for i in 0..n.min(cand.len()) {
        a = a
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let j = i + (a >> 33) as usize % (idx.len() - i);
        idx.swap(i, j);
        out.push(cand[idx[i]].clone());
    }
    out
}

fn sh(s: &str) -> &str {
    &s[..s.len().min(8)]
}

fn kb(b: i64) -> String {
    format!("{:.1}K", b as f64 / 1024.0)
}

// ---------------------------------------------------------------- main

/// Corpus fingerprint = sha256(stats.json bytes ‖ seeds.json bytes) — what
/// `make_corpus.sh` writes into `READY`, computed the way `hop_bench.rs` does it.
/// `None` when the corpus has no stats.json / seeds.json (a scratch head).
fn corpus_fingerprint(dir: &Path) -> Option<String> {
    let bytes = [
        std::fs::read(dir.join("stats.json")).ok()?,
        std::fs::read(dir.join("seeds.json")).ok()?,
    ]
    .concat();
    let mut ch = std::process::Command::new("sha256sum")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("sha256sum");
    ch.stdin.take().unwrap().write_all(&bytes).unwrap();
    let out = ch.wait_with_output().unwrap();
    Some(
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string(),
    )
}

/// One fresh replica connection, timed out of the log by marks: (open, query, end).
type Labels = (String, String, String);

fn bracket<T>(url: &str, l: &dyn Fn(&str) -> String, f: impl FnOnce() -> T) -> (T, Labels) {
    let (lo, lq, le) = (l("open"), l("query"), l("end"));
    mark(url, &lo);
    let r = f();
    mark(url, &le);
    (r, (lo, lq, le))
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--summarize") {
        return summarize();
    }
    let a = args();
    let schema = load_schema(&a.graphs);
    let head = load_head(&a.head);
    let queries = load_queries(&a.queries, &schema);
    let seeds_file: Option<Value> = a
        .seeds
        .as_ref()
        .map(|p| serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap());
    let local = local_conn(&head);
    // Diagnostic: run SQL on the local head views (edges / edges_rev) and exit. A
    // statement starting with SET (or any batch) runs as a batch, once.
    if let Some(i) = std::env::args().position(|x| x == "--sql") {
        let rest: Vec<String> = std::env::args()
            .skip(i + 1)
            .take_while(|x| !x.starts_with("--"))
            .collect();
        assert!(!rest.is_empty(), "--sql <query>...");
        for q in rest {
            if q.trim_start().to_uppercase().starts_with("SET") {
                local.execute_batch(&q).unwrap();
                continue;
            }
            for row in ids_raw(&local, &format!("SELECT to_json(t)::VARCHAR FROM ({q}) t")) {
                println!("{row}");
            }
        }
        return;
    }
    // Corpus provenance: stats.json / seeds.json / READY next to the head (WP0.1 layout).
    let corpus_dir = std::fs::canonicalize(&a.head)
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_default();
    let params: Value = std::fs::read(corpus_dir.join("params.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    let fingerprint = corpus_fingerprint(&corpus_dir);
    let ready = std::fs::read_to_string(corpus_dir.join("READY"))
        .ok()
        .map(|s| s.trim().to_string());
    match (&fingerprint, &ready) {
        (Some(f), Some(r)) if f == r => eprintln!("corpus fingerprint {f} = READY"),
        (Some(f), Some(r)) => {
            eprintln!(
                "ABORT: corpus fingerprint {f} != READY {r} ({})",
                corpus_dir.display()
            );
            std::process::exit(3)
        }
        _ if a.allow_unready => eprintln!(
            "WARNING: no READY / stats.json / seeds.json in {} (--allow-unready); fingerprint {:?}",
            corpus_dir.display(),
            fingerprint
        ),
        _ => {
            eprintln!(
                "ABORT: {} has no READY (or no stats.json + seeds.json); pass --allow-unready for a scratch head",
                corpus_dir.display()
            );
            std::process::exit(3)
        }
    }
    let version: String = local
        .query_row("SELECT version()", [], |r| r.get(0))
        .unwrap();
    // DuckDB's default thread count (what `DuckReader::open_http` gets: it exposes no
    // connection to SET threads on).
    let default_threads: i64 = Connection::open_in_memory()
        .unwrap()
        .query_row("SELECT current_setting('threads')::BIGINT", [], |r| {
            r.get(0)
        })
        .unwrap();
    let threads = a.threads.unwrap_or(default_threads);
    let e2e = a.e2e && threads == default_threads;
    if a.e2e && !e2e {
        eprintln!(
            "WARNING: --e2e skipped: DuckReader::open_http runs at {default_threads} threads, replica at {threads}"
        );
    }
    eprintln!(
        "duckdb {version}; fileset {} bytes; threads {threads} (default {default_threads})",
        head.fileset_bytes
    );

    // Metadata for every store file (index space shared across stores for union sets).
    let mut metas: HashMap<&'static str, (usize, Vec<FileMeta>)> = HashMap::new();
    let mut base = 0usize;
    let mut store_bytes: HashMap<&'static str, i64> = HashMap::new();
    for (store, files) in &head.stores {
        let fm: Vec<FileMeta> = files.iter().map(|(_, l)| file_meta(&local, l)).collect();
        let total: i64 = files
            .iter()
            .map(|(_, l)| std::fs::metadata(l).unwrap().len() as i64)
            .sum();
        store_bytes.insert(store, total);
        let n = fm.len();
        metas.insert(store, (base, fm));
        base += n;
    }
    for (store, (_, fs)) in &metas {
        for col in [
            "src_resource",
            "src_tile",
            "target_resource",
            "src_node",
            "src_nodegroup",
        ] {
            let (mut n, mut with) = (0, 0);
            for f in fs {
                for cs in f.rgs.values() {
                    if let Some(c) = cs.get(col) {
                        n += 1;
                        with += (c.bloom_len > 0) as i32;
                    }
                }
            }
            if n > 0 {
                eprintln!("{store}.{col}: Bloom filters in {with}/{n} row groups");
            }
        }
    }
    eprintln!(
        "edges {} B in {} files, edges_rev {} B",
        store_bytes.get("edges").unwrap_or(&0),
        head.stores.get("edges").map(|v| v.len()).unwrap_or(0),
        store_bytes.get("edges_rev").unwrap_or(&0)
    );

    let log_path = a.log.clone();
    let run_tag = format!("r{}", std::process::id());
    let mut results = vec![];
    struct Pending {
        rec_idx: usize,
        labels: Vec<Labels>, // per prefix k
        e2e: Option<Labels>,
        full: Vec<Labels>, // per repeat
    }
    let mut pending: Vec<Pending> = vec![];
    let conn_for = |url: &str| {
        let c = http_conn(url, &head);
        c.execute_batch(&format!("SET threads={threads};")).unwrap();
        c
    };

    for q in &queries {
        if let Some(o) = &a.only {
            if !o.split(',').any(|x| x == q.id) {
                continue;
            }
        }
        let seeds: Vec<String> = match seeds_file.as_ref().and_then(|s| s[&q.id].as_array()) {
            // Seedless (C1/C3): one run of the full query, wire bytes only.
            Some(v) if v.is_empty() => vec![String::new()],
            Some(v) => v
                .iter()
                .take(a.max_seeds)
                .map(|x| x.as_str().unwrap().to_string())
                .collect(),
            None => pick_seeds(&local, q, a.max_seeds),
        };
        eprintln!(
            "\n== {} ({} hops, {} seeds, seed model {})",
            q.id,
            q.hops.len(),
            seeds.len(),
            q.seed_model
        );
        let model_hops: Vec<Hop> = if seeds.len() == 1 && seeds[0].is_empty() {
            vec![]
        } else {
            q.hops.clone()
        };
        for n in &q.notes {
            eprintln!("   note: {n}");
        }
        for seed in &seeds {
            let mut frontier = vec![seed.clone()];
            let mut hops_out = vec![];
            let mut rows_local = vec![];
            let mut union: std::collections::HashSet<(usize, i64)> = Default::default();
            let mut union_bytes = 0i64;
            let mut tot = (0i64, 0i64, 0i64, 0i64); // minmax, inlist, bloom, footers(first touch)
            let mut footer_seen: std::collections::HashSet<&'static str> = Default::default();
            let mut lazy_seen: std::collections::HashSet<(usize, i64, String)> = Default::default();
            let mut lazy_files: std::collections::HashSet<usize> = Default::default();
            let (mut lazy_total, mut lazy_chunks_total, mut lazy_bloom_total) = (0i64, 0i64, 0i64);
            let mut head_files = 0i64; // one HEAD per file of each store scanned, per query
            for (k, h) in model_hops.iter().enumerate() {
                let (fbase, files) = &metas[h.store()];
                let m = model_hop(&local, files, *fbase, h, &frontier);
                let lazy = lazy_hop(&local, files, *fbase, h, &frontier, k == 0, threads);
                let lazy_all: i64 = lazy.iter().map(|x| x.3).sum();
                let (mut lazy_new, mut lazy_new_chunks, mut lazy_new_blooms) = (0i64, 0i64, 0i64);
                let mut lazy_rgs: std::collections::HashSet<(usize, i64)> = Default::default();
                for (fi, rg, c, b) in &lazy {
                    let bloom = c.starts_with("~bloom:");
                    if !bloom {
                        lazy_rgs.insert((*fi, *rg));
                    }
                    // a run-on tail is skipped if the last row group was already fetched
                    let tail_dup =
                        c == "~tail" && lazy_seen.iter().any(|(sf, sr, _)| sf == fi && sr == rg);
                    if !tail_dup
                        && !lazy_seen.contains(&(*fi, *rg, "~tail".to_string()))
                        && lazy_seen.insert((*fi, *rg, c.clone()))
                    {
                        lazy_new += b;
                        if bloom {
                            lazy_new_blooms += 1;
                        } else {
                            lazy_new_chunks += 1;
                            lazy_files.insert(*fi);
                        }
                    }
                }
                if footer_seen.insert(h.store()) {
                    tot.3 += m.footer_bytes;
                    head_files += files.len() as i64;
                }
                if a.explain {
                    eprintln!(
                        "  model {} {} hop {}: {} pieces",
                        q.id,
                        sh(seed),
                        k + 1,
                        lazy.len()
                    );
                    for (fi, rg, c, b) in &lazy {
                        let (_, fs) = &metas[h.store()];
                        let name = fs[fi - fbase]
                            .path
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .to_string();
                        eprintln!("      {:<40} {b}", format!("{}#{rg}:{c}", short(&name)));
                    }
                }
                lazy_total += lazy_new;
                lazy_chunks_total += lazy_new_chunks;
                lazy_bloom_total += lazy_new_blooms;
                let next = ids(&local, &prefix_sql(&q.hops, seed, k + 1));
                // union over hops of (file, rg) chunks under minmax
                for key in &m.minmax_set {
                    if union.insert(*key) {
                        let f = &files[key.0 - fbase];
                        union_bytes += h
                            .cols()
                            .iter()
                            .map(|c| f.rgs[&key.1].get(*c).map(|x| x.size).unwrap_or(0))
                            .sum::<i64>();
                    }
                }
                tot.0 += m.minmax.bytes;
                tot.1 += m.inlist.bytes;
                tot.2 += m.bloom.bytes;
                hops_out.push(json!({
                    "store": h.store(), "hop": h.label,
                    // `bytes` = this hop's WIRE bytes (prefix(k) − prefix(k−1)), filled
                    // from the server log; null when no per-hop prefix was measured.
                    "bytes": Value::Null,
                    "model_bytes": lazy_new,
                    "row_groups_read": lazy_rgs.len(), "row_groups_total": m.total_rgs,
                    "chunks_fetched": lazy_new_chunks, "bloom_gets": lazy_new_blooms,
                    "model_requests": lazy_new_chunks + lazy_new_blooms,
                    "lazy_bytes_uncached": lazy_all,
                    "band_row_groups": m.band_rgs, "band_bytes": m.band_bytes,
                    "frontier_in": frontier.len(), "frontier_out": next.len(),
                    "alt_rules": {"minmax": {"bytes": m.minmax.bytes, "row_groups": m.minmax.rgs},
                              "inlist": {"bytes": m.inlist.bytes, "row_groups": m.inlist.rgs},
                              "bloom": {"bytes": m.bloom.bytes, "row_groups": m.bloom.rgs,
                                        "present": m.bloom_present}},
                    "footer_bytes": m.footer_bytes, "files": m.files,
                }));
                rows_local.push(next.len());
                frontier = next;
            }
            if a.explain && seed == &seeds[0] && !model_hops.is_empty() {
                let sql = prefix_sql(&q.hops, seed, q.hops.len());
                let plan: Vec<String> = {
                    let mut st = local.prepare(&format!("EXPLAIN ANALYZE {sql}")).unwrap();
                    st.query_map([], |r| r.get::<_, String>(1))
                        .unwrap()
                        .map(|r| r.unwrap())
                        .collect()
                };
                eprintln!("--- {} SQL:\n{sql}\n--- plan:\n{}", q.id, plan.join("\n"));
            }
            let edge_file_bytes = *store_bytes.get("edges").unwrap_or(&0);
            let has_model = !model_hops.is_empty();
            let rec = json!({
                "query": q.id, "scale_edges": a.scale, "seed": seed,
                "threads": threads,
                "corpus_fingerprint": fingerprint,
                "hops": hops_out,
                // WIRE bytes of the full query (full IR in IR mode; whole chain in chain
                // mode); filled from the server log, null without --url.
                "total_bytes": Value::Null,
                "model_total_bytes": if has_model { json!(lazy_total) } else { Value::Null },
                "model_chunks_fetched": lazy_chunks_total,
                "model_bloom_gets": lazy_bloom_total,
                "model_requests": if has_model { json!(lazy_chunks_total + lazy_bloom_total + head_files) } else { Value::Null },
                "model_files_touched": lazy_files.len(),
                "alt_rules_total": {"minmax_sum": tot.0, "inlist_sum": tot.1, "bloom_sum": tot.2,
                                    "union_minmax": union_bytes},
                "footer_bytes": tot.3,
                "fileset_bytes": head.fileset_bytes,
                "edges_store_bytes": edge_file_bytes,
                "fraction_of_fileset": Value::Null,
                "model_fraction_of_fileset": if has_model { json!(lazy_total as f64 / head.fileset_bytes as f64) } else { Value::Null },
                "rows_out": if has_model { json!(frontier.len()) } else { Value::Null },
                "http_validated": false,
                "model_notes": q.notes,
                "corpus_dir": corpus_dir.display().to_string(),
                "duckdb": version,
            });
            results.push(rec);

            // Ground truth: one fresh connection per prefix.
            if let Some(url) = &a.url {
                let mut labels = vec![];
                // full seed: WP0.1 ids share long prefixes, so a short tag collides
                let sid = seed.as_str();
                let sid = if sid.is_empty() { "noseed" } else { sid };
                let ir_mode = q.full_ir.is_some();
                let mut sqls: Vec<String> = vec![];
                if ir_mode {
                    if q.prefix_ir.len() == model_hops.len() {
                        for ir in &q.prefix_ir {
                            sqls.push(compile_ir(ir, seed, &schema, &params, &head));
                        }
                    }
                } else {
                    for k in 1..=q.hops.len() {
                        sqls.push(prefix_sql(&q.hops, seed, k));
                    }
                }
                let mut http_rows = vec![];
                for (k0, sql) in sqls.iter().enumerate() {
                    let k = k0 + 1;
                    let l = |p: &str| format!("{run_tag}/{}/{sid}/{k}/{p}", q.id);
                    let (got, lab) = bracket(url, &l, || {
                        let conn = conn_for(url);
                        mark(url, &l("query"));
                        ids(&conn, sql)
                    });
                    if !ir_mode {
                        assert_eq!(
                            got.len(),
                            rows_local[k - 1],
                            "http and local disagree on {} hop {k}",
                            q.id
                        );
                    }
                    http_rows.push(got.len());
                    labels.push(lab);
                }
                let rec = results.last_mut().unwrap();
                rec["http_prefix_rows"] = json!(http_rows);
                let mut full = vec![];
                let mut full_rows = None;
                if let Some(ir) = &q.full_ir {
                    let sql = compile_ir(ir, seed, &schema, &params, &head);
                    let reps = if a.repeat_only.contains(&q.id) {
                        a.repeats
                    } else {
                        1
                    };
                    for r in 0..reps {
                        let l = |p: &str| format!("{run_tag}/{}/{sid}/full{r}/{p}", q.id);
                        let (got, lab) = bracket(url, &l, || {
                            let conn = conn_for(url);
                            mark(url, &l("query"));
                            ids(&conn, &sql)
                        });
                        if let Some(n) = full_rows {
                            assert_eq!(n, got.len(), "{} repeat {r} row count changed", q.id);
                        }
                        full_rows = Some(got.len());
                        full.push(lab);
                    }
                    rec["http_rows_out"] = json!(full_rows);
                }
                // Real reader, same query through the compiler (chain spec `ir`, or the
                // IR-mode full IR when it needs no harness splice).
                let query: Option<ros_madair_query::Query> = if !e2e || seed.is_empty() {
                    None
                } else if let Some(ir) = &q.ir {
                    Some(serde_json::from_str(&ir.replace("$SEED", seed)).expect("ir"))
                } else if let Some(ir) = &q.full_ir {
                    let txt = ir_subst(ir, &schema, &params).to_string();
                    if txt.contains("$SELF") {
                        None
                    } else {
                        Some(serde_json::from_str(&txt.replace("$SEED", seed)).expect("ir"))
                    }
                } else {
                    None
                };
                let mut e2e_lab = None;
                if let Some(query) = query {
                    let graph = &schema.graphs[query.model.as_id().expect("a model, not a class")];
                    let linked: Vec<&alizarin_core::graph::StaticGraph> = schema
                        .graphs
                        .iter()
                        .filter(|(g, _)| **g != query.model)
                        .map(|(_, v)| v)
                        .collect();
                    let l = |p: &str| format!("{run_tag}/{}/{sid}/e2e/{p}", q.id);
                    let (got, lab) = bracket(url, &l, || {
                        let reader =
                            ros_madair_duck::DuckReader::open_http(url).expect("open_http");
                        mark(url, &l("query"));
                        reader
                            .resolve_ids_linked(
                                &query,
                                graph,
                                &linked,
                                &ros_madair_handlers::default_registry(),
                            )
                            .expect("resolve_ids_linked")
                    });
                    let want = full_rows.unwrap_or_else(|| *rows_local.last().unwrap());
                    assert_eq!(
                        got.len(),
                        want,
                        "DuckReader::open_http disagrees with the replica on {}",
                        q.id
                    );
                    e2e_lab = Some(lab);
                }
                pending.push(Pending {
                    rec_idx: results.len() - 1,
                    labels,
                    e2e: e2e_lab,
                    full,
                });
            }
        }
    }

    // Parse the server log once, attach wire numbers.
    if let (Some(lp), false) = (&log_path, pending.is_empty()) {
        let log = read_log(lp);
        let mut by_path: HashMap<String, &FileMeta> = HashMap::new();
        for (store, files) in &head.stores {
            for (i, (p, _)) in files.iter().enumerate() {
                by_path.insert(p.clone(), &metas[store].1[i]);
            }
        }
        let per_store = |w: &Wire| {
            w.per_file
                .iter()
                .fold(serde_json::Map::new(), |mut m, (f, (b, _))| {
                    let k = f
                        .trim_start_matches('/')
                        .split('_')
                        .next()
                        .unwrap_or("")
                        .to_string();
                    let e = m.entry(k).or_insert(json!(0));
                    *e = json!(e.as_i64().unwrap() + b);
                    m
                })
        };
        for p in &pending {
            let rec = &mut results[p.rec_idx];
            let mut prev = Wire::default();
            let mut total: Option<Wire> = None;
            let mut open = Wire::default();
            let mut model_cum = 0i64;
            let mut prev_bloom_gets = 0i64;
            for (k, (lo, lq, le)) in p.labels.iter().enumerate() {
                open = wire_between(&log, lo, lq);
                let qw = wire_between(&log, lq, le);
                let hop = &mut rec["hops"][k];
                let hb = qw.bytes - prev.bytes;
                let mb = hop["model_bytes"].as_i64().unwrap_or(0);
                model_cum += mb;
                hop["bytes"] = json!(hb);
                hop["requests"] = json!(qw.gets + qw.heads - prev.gets - prev.heads);
                hop["wire_model_ratio"] = if mb > 0 {
                    json!(hb as f64 / mb as f64)
                } else {
                    Value::Null
                };
                hop["http_prefix_bytes"] = json!(qw.bytes);
                hop["http_prefix_header_bytes"] = json!(qw.header_bytes);
                hop["http_prefix_requests"] = json!(qw.gets + qw.heads);
                hop["http_prefix_heads"] = json!(qw.heads);
                hop["prefix_wire_model_ratio"] = if model_cum > 0 {
                    json!(qw.bytes as f64 / model_cum as f64)
                } else {
                    Value::Null
                };
                hop["http_prefix_per_file"] = json!(qw
                    .per_file
                    .iter()
                    .map(|(f, (b, n))| (f.clone(), json!({"bytes": b, "requests": n})))
                    .collect::<serde_json::Map<_, _>>());
                let at = attribute(&qw, &by_path);
                hop["bloom_gets_wire"] = json!(at.bloom_gets - prev_bloom_gets);
                prev_bloom_gets = at.bloom_gets;
                hop["http_prefix_attr"] = json!({"chunk_bytes": at.chunks.values().sum::<i64>(),
                    "chunks": at.chunks.len(), "row_groups": at.rgs, "footer_bytes": at.footer,
                    "bloom_bytes": at.bloom, "bloom_gets": at.bloom_gets, "other_bytes": at.other});
                if a.explain {
                    eprintln!("  [{}] prefix {}: chunks {} ({} rgs) bloom {} in {} GETs, footer {} other {}",
                        rec["query"].as_str().unwrap(), k + 1, at.chunks.len(), at.rgs, at.bloom,
                        at.bloom_gets, at.footer, at.other);
                    for (c, b) in &at.chunks {
                        eprintln!("      {c:<40} {b}");
                    }
                }
                prev = qw.clone();
                total = Some(qw);
            }
            if !p.full.is_empty() {
                let mut reps = vec![];
                for (r, (lo, lq, le)) in p.full.iter().enumerate() {
                    let o = wire_between(&log, lo, lq);
                    let w = wire_between(&log, lq, le);
                    reps.push(w.bytes);
                    if r == 0 {
                        let at = attribute(&w, &by_path);
                        rec["http_full_query"] = json!({"bytes": w.bytes, "header_bytes": w.header_bytes,
                            "requests": w.gets + w.heads, "heads": w.heads, "row_groups": at.rgs,
                            "footer_bytes": at.footer, "bloom_bytes": at.bloom, "bloom_gets": at.bloom_gets,
                            "other_bytes": at.other, "open_bytes": o.bytes,
                            "per_store": per_store(&w)});
                        open = o;
                        total = Some(w);
                    }
                }
                rec["total_bytes_repeats"] = json!(reps);
                rec["total_bytes_min"] = json!(reps.iter().min());
                rec["total_bytes_max"] = json!(reps.iter().max());
            }
            // A one-hop query with no residual terms IS its chain: hop 1 = the full query.
            let pure1 = p.labels.is_empty()
                && rec["hops"].as_array().map(|h| h.len()) == Some(1)
                && rec["model_notes"]
                    .as_array()
                    .map(|n| n.is_empty())
                    .unwrap_or(true);
            if let (true, Some(t)) = (pure1, &total) {
                let hop = &mut rec["hops"][0];
                let mb = hop["model_bytes"].as_i64().unwrap_or(0);
                hop["bytes"] = json!(t.bytes);
                hop["requests"] = json!(t.gets + t.heads);
                hop["wire_model_ratio"] = if mb > 0 {
                    json!(t.bytes as f64 / mb as f64)
                } else {
                    Value::Null
                };
                hop["prefix_wire_model_ratio"] = hop["wire_model_ratio"].clone();
                let at = attribute(t, &by_path);
                hop["bloom_gets_wire"] = json!(at.bloom_gets);
            }
            rec["http_validated"] = json!(total.is_some());
            if let Some(t) = &total {
                rec["total_bytes"] = json!(t.bytes);
                rec["fraction_of_fileset"] = json!(t.bytes as f64 / head.fileset_bytes as f64);
                rec["header_bytes"] = json!(t.header_bytes);
                rec["requests"] = json!(t.gets + t.heads);
                rec["wire_by_store"] = json!(per_store(t));
                rec["open_bytes"] = json!(open.bytes);
                rec["open_header_bytes"] = json!(open.header_bytes);
                rec["open_requests"] = json!(open.gets + open.heads);
                if let Some(m) = rec["model_total_bytes"].as_i64() {
                    // full-query wire vs the model's chain (IR residuals excluded from the
                    // model: see model_notes)
                    rec["wire_model_ratio"] = json!(t.bytes as f64 / m.max(1) as f64);
                }
            }
            if let Some((lo, lq, le)) = &p.e2e {
                let o = wire_between(&log, lo, lq);
                let w = wire_between(&log, lq, le);
                let rep = total.as_ref().map(|t| t.bytes).unwrap_or(0);
                rec["e2e_open_http"] = json!({"threads": default_threads,
                    "open_bytes": o.bytes, "open_requests": o.gets + o.heads,
                    "query_bytes": w.bytes, "query_requests": w.gets + w.heads,
                    "replica_query_bytes": rep,
                    "replica_requests": total.as_ref().map(|t| t.gets + t.heads),
                    "query_over_replica": w.bytes as f64 / rep.max(1) as f64});
            }
        }
    }

    // Per-hop table (KiB).
    eprintln!(
        "\n{:<5} {:<9} {:<34} {:>6} {:>9} {:>9} {:>9} {:>8} {:>9} {:>9} {:>6}",
        "q", "seed", "hop (KiB)", "front", "band", "model", "wire", "rg r/b", "mreq", "wreq", "w/m"
    );
    let opt = |v: &Value| v.as_i64().map(kb).unwrap_or_else(|| "-".into());
    for r in &results {
        for h in r["hops"].as_array().unwrap() {
            eprintln!(
                "{:<5} {:<9} {:<34} {:>6} {:>9} {:>9} {:>9} {:>8} {:>9} {:>9} {:>6}",
                r["query"].as_str().unwrap(),
                sh(r["seed"].as_str().unwrap()),
                h["hop"].as_str().unwrap(),
                h["frontier_in"],
                kb(h["band_bytes"].as_i64().unwrap()),
                kb(h["model_bytes"].as_i64().unwrap()),
                opt(&h["bytes"]),
                format!("{}/{}", h["row_groups_read"], h["band_row_groups"]),
                h["model_requests"],
                h["requests"]
                    .as_i64()
                    .map(|x| x.to_string())
                    .unwrap_or("-".into()),
                h["wire_model_ratio"]
                    .as_f64()
                    .map(|x| format!("{x:.2}"))
                    .unwrap_or("-".into()),
            );
        }
        eprintln!(
            "      total wire {} in {} req (min {} max {}; +headers {}; +open {})  model {} in {} req  w/m {}",
            opt(&r["total_bytes"]),
            r["requests"],
            opt(&r["total_bytes_min"]),
            opt(&r["total_bytes_max"]),
            opt(&r["header_bytes"]),
            opt(&r["open_bytes"]),
            opt(&r["model_total_bytes"]),
            r["model_requests"],
            r["wire_model_ratio"].as_f64().map(|x| format!("{x:.2}")).unwrap_or("-".into()),
        );
    }
    for r in &results {
        if let Some(e) = r.get("e2e_open_http") {
            eprintln!(
                "e2e {} {}: DuckReader::open_http query {} in {} req (open {}); replica {} in {} req",
                r["query"].as_str().unwrap(), sh(r["seed"].as_str().unwrap()),
                kb(e["query_bytes"].as_i64().unwrap()), e["query_requests"],
                kb(e["open_bytes"].as_i64().unwrap()),
                kb(e["replica_query_bytes"].as_i64().unwrap_or(0)), e["replica_requests"]
            );
        }
    }
    if let Some(o) = &a.out {
        std::fs::write(
            o,
            serde_json::to_vec_pretty(&Value::Array(results)).unwrap(),
        )
        .unwrap();
        eprintln!("wrote {}", o.display());
    }
}

// ---------------------------------------------------------------- summary

fn p50(mut v: Vec<f64>) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    json!(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

/// Median of byte / count values, rounded to an integer.
fn p50i(v: Vec<f64>) -> Value {
    match p50(v).as_f64() {
        Some(m) => json!(m.round() as i64),
        None => Value::Null,
    }
}

fn nums(rs: &[&Value], f: impl Fn(&Value) -> Option<f64>) -> Vec<f64> {
    rs.iter().filter_map(|r| f(r)).collect()
}

fn mm(v: &[f64]) -> (Value, Value) {
    if v.is_empty() {
        return (Value::Null, Value::Null);
    }
    (
        json!(v.iter().cloned().fold(f64::INFINITY, f64::min)),
        json!(v.iter().cloned().fold(f64::NEG_INFINITY, f64::max)),
    )
}

/// `hop_bytes --summarize --out results/bytes-1M.json full1.json [full2.json …]`: the
/// commit-sized results file. An array of (a) one row per (query, seed, threads) in the
/// SPEC's bytes fields (+ wire/model extras), then (b) one `"summary": true` row per
/// (query, threads) with `"seed": null` — p50 over seeds, min/max over seeds × repeats.
fn summarize() {
    let a: Vec<String> = std::env::args().skip(2).collect();
    let mut out: Option<PathBuf> = None;
    let mut inputs: Vec<PathBuf> = vec![];
    let mut it = a.iter();
    while let Some(x) = it.next() {
        if x == "--out" {
            out = it.next().map(Into::into);
        } else {
            inputs.push(x.into());
        }
    }
    let mut all: Vec<Value> = vec![];
    let mut sources = vec![];
    for p in &inputs {
        let b = std::fs::read(p).expect("input");
        let v: Value = serde_json::from_slice(&b).expect("json");
        sources.push(p.display().to_string());
        all.extend(v.as_array().expect("array").iter().cloned());
    }
    let pick = |r: &Value, keys: &[&str]| -> Value {
        Value::Object(
            keys.iter()
                .filter_map(|k| r.get(*k).map(|v| (k.to_string(), v.clone())))
                .collect(),
        )
    };
    let mut rows: Vec<Value> = vec![];
    for r in &all {
        let mut row = pick(
            r,
            &[
                "query",
                "scale_edges",
                "seed",
                "threads",
                "corpus_fingerprint",
                "total_bytes",
                "total_bytes_min",
                "total_bytes_max",
                "model_total_bytes",
                "requests",
                "model_requests",
                "header_bytes",
                "open_bytes",
                "fileset_bytes",
                "fraction_of_fileset",
                "wire_by_store",
                "wire_model_ratio",
                "rows_out",
                "http_rows_out",
                "http_validated",
                "duckdb",
            ],
        );
        // per-seed hops: the SPEC fields + the model and frontier (labels, ratios and
        // per-hop requests are in the summary rows and the full-detail file)
        row["hops"] = json!(r["hops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| pick(
                h,
                &[
                    "store",
                    "bytes",
                    "model_bytes",
                    "row_groups_read",
                    "row_groups_total",
                    "frontier_in"
                ]
            ))
            .collect::<Vec<_>>());
        if let Some(e) = r.get("e2e_open_http") {
            row["e2e_open_http"] = e.clone();
        }
        rows.push(row);
    }
    // groups in first-seen order
    let mut keys: Vec<(String, i64)> = vec![];
    for r in &all {
        let k = (
            r["query"].as_str().unwrap().to_string(),
            r["threads"].as_i64().unwrap_or(0),
        );
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    for (q, t) in &keys {
        let rs: Vec<&Value> = all
            .iter()
            .filter(|r| r["query"].as_str() == Some(q) && r["threads"].as_i64().unwrap_or(0) == *t)
            .collect();
        let f = |k: &'static str| move |r: &Value| r[k].as_f64();
        let mut lo_hi: Vec<f64> = nums(&rs, f("total_bytes_min"));
        lo_hi.extend(nums(&rs, f("total_bytes_max")));
        lo_hi.extend(nums(&rs, f("total_bytes")));
        let (tmin, tmax) = mm(&lo_hi);
        let mut stores = serde_json::Map::new();
        for r in &rs {
            for (s, _) in r["wire_by_store"].as_object().into_iter().flatten() {
                stores.entry(s.clone()).or_insert_with(|| {
                    p50i(nums(&rs, |x| {
                        x["wire_by_store"][s.as_str()].as_f64().or(Some(0.0))
                    }))
                });
            }
        }
        let nh = rs
            .iter()
            .map(|r| r["hops"].as_array().unwrap().len())
            .max()
            .unwrap_or(0);
        let mut hops = vec![];
        for k in 0..nh {
            let hk = |key: &'static str| move |r: &Value| r["hops"][k][key].as_f64();
            let ratios = nums(&rs, hk("wire_model_ratio"));
            let (rmin, rmax) = mm(&ratios);
            let h0 = &rs[0]["hops"][k];
            hops.push(json!({"store": h0["store"], "hop": h0["hop"],
                "bytes": p50i(nums(&rs, hk("bytes"))), "model_bytes": p50i(nums(&rs, hk("model_bytes"))),
                "wire_model_ratio": {"p50": p50(ratios.clone()), "min": rmin, "max": rmax, "n": ratios.len()},
                "row_groups_read": p50i(nums(&rs, hk("row_groups_read"))),
                "row_groups_total": h0["row_groups_total"],
                "band_row_groups": p50i(nums(&rs, hk("band_row_groups"))),
                "frontier_in": p50i(nums(&rs, hk("frontier_in"))),
                "requests": p50i(nums(&rs, hk("requests")))}));
        }
        let e2e: Vec<f64> = nums(&rs, |r| r["e2e_open_http"]["query_over_replica"].as_f64());
        let (emin, emax) = mm(&e2e);
        rows.push(json!({
            "query": q, "scale_edges": rs[0]["scale_edges"], "seed": Value::Null, "summary": true,
            "threads": t, "corpus_fingerprint": rs[0]["corpus_fingerprint"], "n_seeds": rs.len(),
            "total_bytes": p50i(nums(&rs, f("total_bytes"))),
            "total_bytes_min": tmin, "total_bytes_max": tmax,
            "model_total_bytes": p50i(nums(&rs, f("model_total_bytes"))),
            "requests": p50i(nums(&rs, f("requests"))),
            "model_requests": p50i(nums(&rs, f("model_requests"))),
            "header_bytes": p50i(nums(&rs, f("header_bytes"))),
            "open_bytes": p50i(nums(&rs, f("open_bytes"))),
            "fileset_bytes": rs[0]["fileset_bytes"],
            "fraction_of_fileset": p50(nums(&rs, f("fraction_of_fileset"))),
            "wire_by_store": stores,
            "wire_model_ratio": p50(nums(&rs, f("wire_model_ratio"))),
            "hops": hops,
            "http_validated": rs.iter().all(|r| r["http_validated"].as_bool() == Some(true)),
            "e2e_query_over_replica": {"n": e2e.len(), "min": emin, "max": emax},
        }));
    }
    // one record per line: diffable and commit-sized
    let mut body = b"[\n".to_vec();
    for (i, r) in rows.iter().enumerate() {
        body.extend(serde_json::to_vec(r).unwrap());
        body.extend(if i + 1 < rows.len() {
            &b",\n"[..]
        } else {
            &b"\n"[..]
        });
    }
    body.extend(b"]\n");
    match out {
        Some(o) => {
            std::fs::write(&o, body).unwrap();
            eprintln!(
                "summarized {} records from {sources:?} -> {}",
                all.len(),
                o.display()
            );
        }
        None => std::io::stdout().write_all(&body).unwrap(),
    }
}
