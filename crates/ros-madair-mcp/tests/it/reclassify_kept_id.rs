// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Spike for `docs/design/reclassify-kept-id.md`: what a stack does TODAY
//! with a record whose KIND a layer changes while its resource id stays.**
//!
//! Nothing here is a feature. A "reclassifying" overlay carries an entry row
//! for an id under model B and tiles under B's field groups, over a base that
//! holds the id under model A. Each test reads the stack three ways
//! (`ros-madair-duck`; the compiler's layered views and SQL on a bare DuckDB
//! connection, as the browser runs them; the MCP tools), prints what it saw on
//! lines starting `SPIKE|`, and pins the answers the note quotes. A pin that
//! moves means the note's table is out of date.
//!
//! Two routes make the overlays, and each test says which:
//! - **emitter**: the business data is handed to `ros_madair_emit` directly;
//! - **journal**: a memory directory's `journal.jsonl` is written by hand (the
//!   `remember` tool cannot express a fact of model B on a record of model A)
//!   and the server replays it, emits and reads it as it does its own.
//!
//! The fixture world is `support/structured_world.rs`: model A is `NPC`, model
//! B is `Place`. Brother Alder (an NPC with ties, a standing and a home) is
//! the "man with a horse's head" who turns out to be a sign; Hollowmere (a
//! Place with a polygon) goes the other way for the map-grid check.
//!
//! **Since the spike:** the tier leak `k6` found is closed by the tier's cut by
//! values (`docs/design/tier-cut-by-values.md`). `k6`'s pins say what the
//! stack does now; the tests `t1`…`t8` at the end pin that RULE and are not
//! part of the spike.
//!
//! Run: `cargo test -j2 --release -p ros-madair-mcp --test it reclassify_kept_id:: -- --nocapture --test-threads=1`

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_compile::layering::{shadow_set_union, Layer, Stack, EDGE_KEYS, MELT_KEYS};
use ros_madair_duck::{DuckReader, TrustPolicy};
use ros_madair_emit::{ClusterConfig, TextIndexConfig, TierFilter};
use ros_madair_format::ComposeMode;
use ros_madair_handlers::default_registry;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut};
use ros_madair_query::{ConceptOp, Expr, FacetSpec, Measure, ModelRef, Query};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::fixture;
use crate::structured_world as world;
use world::*;

const N: &str = G_NPC;
const P: &str = G_PLACE;

fn note(test: &str, what: &str, saw: impl std::fmt::Display) {
    eprintln!("SPIKE|{test}|{what}|{saw}");
}

fn short(v: &Value, n: usize) -> String {
    let s = v.to_string();
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n).collect::<String>())
    } else {
        s
    }
}

fn said(r: &Result<Value, String>, n: usize) -> String {
    match r {
        Ok(v) => short(v, n),
        Err(e) => format!("REFUSED {}", e.chars().take(n).collect::<String>()),
    }
}

fn load(doc: &Value) -> StaticGraph {
    let raw = doc
        .get("graph")
        .and_then(|g| g.get(0))
        .cloned()
        .unwrap_or_else(|| doc.clone());
    let mut g: StaticGraph = serde_json::from_value(raw).expect("graph");
    g.build_indices();
    g
}

fn base_graph(id: &str) -> StaticGraph {
    load(&graphs().into_iter().find(|(g, _)| *g == id).unwrap().1)
}

fn text(t: &str) -> Value {
    json!({"en": {"value": t, "direction": "ltr"}})
}

fn a_tile(id: &str, record: &str, nodegroup: &str, parent: Option<&str>, data: Value) -> Value {
    json!({"tileid": id, "nodegroup_id": nodegroup, "parenttile_id": parent, "resourceinstance_id": record,
           "sortorder": 0, "provisionaledits": null, "data": data})
}

fn record(graph: &str, id: &str, name: &str, tiles: Vec<Value>) -> Value {
    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": graph, "name": name, "legacyid": null,
            "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
           "tiles": tiles})
}

/// A tile id of overlay `layer`.
fn tid(layer: u8, n: u8) -> String {
    format!("9{layer}000000-0000-4000-8000-0000000000{n:02}")
}

fn model_name(graph_id: &str) -> &str {
    match graph_id {
        N => "NPC",
        P => "Place",
        other => other,
    }
}

fn name_of(id: &str) -> String {
    for (n, name) in [(1u8, "Alder"), (2, "Marta"), (3, "Hroth"), (4, "Ysolde")] {
        if id == npc(n) {
            return name.into();
        }
    }
    for (n, name) in [(1u8, "Hollowmere"), (2, "Marrow Ford"), (3, "Cael Tower")] {
        if id == place(n) {
            return name.into();
        }
    }
    id.chars().take(8).collect()
}

fn names(ids: &[String]) -> String {
    format!("{:?}", ids.iter().map(|i| name_of(i)).collect::<Vec<_>>())
}

/// Emit a head from `graphs` and `records` (the emitter route): the graph
/// files beside the business data, a text index over every string, the given
/// compose mode and tier. Returns the head.
fn emit(
    tag: &str,
    graphs: &[&StaticGraph],
    records: Vec<(&str, Vec<Value>)>,
    mode: ComposeMode,
    tier: Option<&TierFilter>,
) -> PathBuf {
    emit_with(tag, graphs, records, mode, tier, false)
}

/// [`emit`], with the world's vocabulary beside the business data when
/// `vocabulary` is set (a published head carries one; an overlay does not).
fn emit_with(
    tag: &str,
    graphs: &[&StaticGraph],
    records: Vec<(&str, Vec<Value>)>,
    mode: ComposeMode,
    tier: Option<&TierFilter>,
    vocabulary: bool,
) -> PathBuf {
    let src = fixture::scratch(&format!("kept-{tag}-in"));
    std::fs::create_dir_all(src.join("graphs")).unwrap();
    if vocabulary {
        std::fs::create_dir_all(src.join("vocabularies")).unwrap();
        std::fs::write(
            src.join("vocabularies").join("vocab.json"),
            serde_json::to_vec(&skos()).unwrap(),
        )
        .unwrap();
    }
    let mut cfg: HashMap<String, ClusterConfig> = HashMap::new();
    for g in graphs {
        let doc = json!({"graph": [serde_json::to_value(g).unwrap()]});
        std::fs::write(
            src.join("graphs").join(format!("{}.json", g.graphid)),
            doc.to_string(),
        )
        .unwrap();
        cfg.insert(
            g.graphid.clone(),
            ClusterConfig {
                text: Some(TextIndexConfig {
                    all_string_nodes: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
    }
    for (graph, rs) in records {
        let rdir = src.join("resources").join(graph);
        std::fs::create_dir_all(&rdir).unwrap();
        std::fs::write(
            rdir.join("r.json"),
            json!({"business_data": {"resources": rs}}).to_string(),
        )
        .unwrap();
    }
    // What `remember` hands the emitter beside the tiles: the concept each
    // stored label value id stands for (an overlay carries no vocabulary).
    let value_concepts: BTreeMap<String, String> = [
        ALLY, FRIEND, ENEMY, RIVAL, TRUSTED, SHUNNED, SETTLEMENT, VILLAGE, CROSSING, FORD, TOWER,
        RUIN, DAMP, HAUNTED, FORTIFIED,
    ]
    .iter()
    .map(|n| (value(*n), concept(*n)))
    .collect();
    std::fs::write(
        src.join(ros_madair_emit::RESTATE_FILE),
        json!({"value_concepts": value_concepts, "entries": {}}).to_string(),
    )
    .unwrap();
    let out = fixture::scratch(&format!("kept-{tag}-out"));
    let _g = fixture::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ros_madair_emit::emit_parquet_composing(
        src.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &cfg,
        tier,
        None,
        None,
        mode,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .unwrap_or_else(|e| panic!("emit {tag}: {e}"));
    out
}

fn manifest(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap()
}

fn files(dir: &Path, prefix: &str) -> Option<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(prefix) && n.ends_with(".parquet"))
        .map(|n| format!("'{}'", dir.join(n).display()))
        .collect();
    found.sort();
    (!found.is_empty()).then(|| format!("read_parquet([{}], union_by_name=true)", found.join(", ")))
}

/// The compiler alone, as the browser package runs it: the layered views of
/// `ros_madair_compile::layering` (what `ros-madair-wasm`'s `LayerStack` hands
/// to duckdb-wasm) over the layers' files, each layer's `compose` taken from
/// its manifest, then `compile_query`'s SQL, with no spatial extension. No
/// tier is applied here and there is no text view (the shared
/// `text_index_select` is run through `ros-madair-duck` only).
struct Bare {
    conn: duckdb::Connection,
    has: HashSet<&'static str>,
}

/// One layer's files of a store, as a table source. With `kind_rule` (the
/// PROTOTYPE of `k9`, test-only SQL, in no reader): each per-model file
/// `<prefix><graph id>.parquet` is read without the rows of a record whose
/// composed entry row (`_top`, the topmost layer's) names ANOTHER model. The
/// reader needs no graph for this: a layer's files are already one per model.
fn source(dir: &Path, prefix: &str, key: &str, kind_rule: bool) -> Option<String> {
    if !kind_rule {
        return files(dir, prefix);
    }
    let mut parts: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(prefix) && n.ends_with(".parquet"))
        .map(|n| {
            let graph = n[prefix.len()..n.len() - ".parquet".len()].to_string();
            format!("SELECT * FROM read_parquet('{}') WHERE {key} NOT IN (SELECT resource_id FROM _top WHERE graph_id <> '{graph}')", dir.join(&n).display())
        })
        .collect();
    parts.sort();
    (!parts.is_empty()).then(|| format!("({})", parts.join(" UNION ALL BY NAME ")))
}

impl Bare {
    fn open(dirs: &[&Path]) -> Bare {
        Bare::open_with(dirs, false)
    }

    fn open_with(dirs: &[&Path], kind_rule: bool) -> Bare {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        if kind_rule {
            let rows: Vec<(usize, String)> = dirs
                .iter()
                .enumerate()
                .filter_map(|(rank, d)| files(d, "resources_").map(|s| (rank, s)))
                .collect();
            conn.execute_batch(&format!(
                "CREATE TEMP TABLE _top AS SELECT resource_id, graph_id FROM ({})",
                shadow_set_union(&rows, &["resource_id"], "*")
            ))
            .unwrap();
        }
        let layers: Vec<Layer> = dirs
            .iter()
            .enumerate()
            .map(|(rank, dir)| Layer {
                rank,
                compose: manifest(dir)
                    .get("compose")
                    .filter(|c| !c.is_null())
                    .map(|c| serde_json::from_value(c.clone()).unwrap())
                    .unwrap_or_default(),
                tiles: source(dir, "tiles_", "resource_id", kind_rule),
            })
            .collect();
        let stack = Stack::new(layers);
        let run = |sql: &str| {
            conn.execute_batch(sql)
                .unwrap_or_else(|e| panic!("{e}: {sql}"))
        };
        for s in stack.prepare_sql() {
            run(&s);
        }
        run(&format!("CREATE VIEW tiles AS {}", stack.tiles_select()));
        let mut has: HashSet<&'static str> = HashSet::new();
        for (prefix, view) in [
            ("edges_", "edges"),
            ("redges_", "edges_rev"),
            ("concepts_", "concept_index"),
            ("ordered_", "ordered_index"),
            ("grid_", "grid"),
            ("resources_", "resources"),
        ] {
            let key = if view.starts_with("edges") {
                "src_resource"
            } else {
                "resource_id"
            };
            let held: Vec<(usize, String)> = dirs
                .iter()
                .enumerate()
                .filter_map(|(rank, d)| source(d, prefix, key, kind_rule).map(|s| (rank, s)))
                .collect();
            if held.is_empty() {
                continue;
            }
            let select = match view {
                "edges" | "edges_rev" => stack.derived_select(&held, EDGE_KEYS, "*"),
                "concept_index" | "ordered_index" => stack.derived_select(&held, MELT_KEYS, "*"),
                _ => shadow_set_union(&held, &["resource_id"], "*"),
            };
            run(&format!("CREATE VIEW {view} AS {select}"));
            has.insert(view);
        }
        Bare { conn, has }
    }

    fn ids(
        &self,
        graph: &StaticGraph,
        all: &[&StaticGraph],
        cond: Option<Expr>,
    ) -> Result<Vec<String>, String> {
        let query = Query {
            model: graph.graphid.as_str().into(),
            r#where: cond,
            measures: vec![Measure::SelectIds],
            limit: None,
        };
        let sql = ros_madair_compile::compile_query(
            &query,
            graph,
            all,
            &default_registry(),
            false,
            self.has.contains("edges"),
            self.has.contains("concept_index"),
            self.has.contains("ordered_index"),
            self.has.contains("grid"),
            false,
            &HashSet::new(),
        )
        .map_err(|e| e.0)?;
        let mut stmt = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let mut ids: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    /// The first column of a statement's rows, as text, sorted.
    fn rows(&self, sql: &str) -> Vec<String> {
        let mut stmt = self
            .conn
            .prepare(sql)
            .unwrap_or_else(|e| panic!("{e}: {sql}"));
        let mut rows = stmt
            .query_map([], |r| r.get::<_, Option<String>>(0))
            .unwrap()
            .map(|r| r.unwrap().unwrap_or_else(|| "∅".into()))
            .collect::<Vec<_>>();
        rows.sort();
        rows
    }

    fn count(&self, view: &str, cond: &str) -> i64 {
        if view != "tiles" && !self.has.contains(view) {
            return -1;
        }
        self.conn
            .query_row(
                &format!("SELECT count(*) FROM {view} WHERE {cond}"),
                [],
                |r| r.get(0),
            )
            .unwrap()
    }
}

/// Everything the tests ask of one stack.
struct Readers {
    duck: DuckReader,
    bare: Bare,
    session: Session,
    npc: StaticGraph,
    place: StaticGraph,
}

fn session(layers: Vec<PathBuf>, graphs: Vec<PathBuf>) -> Result<Session, String> {
    Session::open(&Config {
        layers,
        graphs,
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
}

impl Readers {
    fn open(dirs: &[&Path]) -> Readers {
        let (_, base_graphs) = head().clone();
        Readers {
            duck: DuckReader::open_layers(dirs)
                .unwrap_or_else(|e| panic!("the stack does not open: {e}")),
            bare: Bare::open(dirs),
            session: session(
                dirs.iter().map(|d| d.to_path_buf()).collect(),
                vec![base_graphs],
            )
            .expect("session"),
            npc: base_graph(N),
            place: base_graph(P),
        }
    }

    fn graph(&self, id: &str) -> &StaticGraph {
        if id == N {
            &self.npc
        } else {
            &self.place
        }
    }

    /// A condition on model `graph`, through both SQL readers. `None` is "all
    /// records of the model".
    fn ids(
        &self,
        graph: &str,
        cond: Option<Expr>,
    ) -> (Result<Vec<String>, String>, Result<Vec<String>, String>) {
        let g = self.graph(graph);
        let other = self.graph(if graph == N { P } else { N });
        let query = Query {
            model: g.graphid.as_str().into(),
            r#where: cond.clone(),
            measures: vec![Measure::SelectIds],
            limit: None,
        };
        let mut a = self
            .duck
            .resolve_ids_linked(&query, g, &[other], &default_registry())
            .map_err(|e| e.to_string());
        if let Ok(ids) = &mut a {
            ids.sort();
        }
        (a, self.bare.ids(g, &[g, other], cond))
    }

    /// The same, noted; the two must agree. Returns the names.
    fn both(&self, t: &str, what: &str, graph: &str, cond: Option<Expr>) -> Vec<String> {
        let (a, b) = self.ids(graph, cond);
        let show = |r: &Result<Vec<String>, String>| match r {
            Ok(ids) => names(ids),
            Err(e) => format!("REFUSED: {}", e.chars().take(140).collect::<String>()),
        };
        note(
            t,
            what,
            format!("duck {} ; compiler-sql {}", show(&a), show(&b)),
        );
        assert_eq!(
            a.as_ref().ok(),
            b.as_ref().ok(),
            "{what}: the two readers disagree"
        );
        a.unwrap_or_default().iter().map(|i| name_of(i)).collect()
    }

    /// The model of `id` in each reader: duck's composed entry row, the bare
    /// connection's, and what the MCP `get` calls it.
    fn kind(&self, id: &str) -> (String, String, String) {
        let duck = self
            .duck
            .resource_entries(&[id.to_string()])
            .unwrap()
            .get(id)
            .map(|e| model_name(&e.0).to_string())
            .unwrap_or_else(|| "no entry row".into());
        let bare = self
            .bare
            .rows(&format!(
                "SELECT graph_id FROM resources WHERE resource_id = '{id}'"
            ))
            .iter()
            .map(|g| model_name(g).to_string())
            .collect::<Vec<_>>()
            .join("+");
        let mcp = match call(&self.session, "get", json!({"id": id})) {
            Ok(v) => v["model"]
                .as_str()
                .or_else(|| v["record"]["model"].as_str())
                .map(String::from)
                .unwrap_or_else(|| short(&v, 120)),
            Err(e) => format!("REFUSED {}", e.chars().take(100).collect::<String>()),
        };
        (duck, bare, mcp)
    }

    /// Records per model: duck's composed counts, duck's model facet over each
    /// model's query, the bare connection's entry table, the MCP `query` count.
    fn counts(&self) -> String {
        let composed = self
            .duck
            .composed_model_counts()
            .unwrap()
            .unwrap_or_default();
        let mut out = vec![format!(
            "duck composed entry rows NPC {} Place {}",
            composed.get(N).copied().unwrap_or(0),
            composed.get(P).copied().unwrap_or(0)
        )];
        for g in [N, P] {
            let query = Query {
                model: g.into(),
                r#where: None,
                measures: vec![Measure::SelectIds],
                limit: None,
            };
            let facet = self.duck.facet_counts(
                &query,
                self.graph(g),
                &default_registry(),
                &[FacetSpec::Model],
            );
            out.push(format!(
                "duck model facet of {}: {}",
                model_name(g),
                match facet {
                    Ok(f) => format!(
                        "total {} buckets {:?}",
                        f.total,
                        f.facets[0]
                            .buckets
                            .iter()
                            .map(|b| format!(
                                "{}={}",
                                serde_json::to_value(b)
                                    .map(|v| model_name(v["key"].as_str().unwrap_or("?"))
                                        .to_string())
                                    .unwrap_or_default(),
                                serde_json::to_value(b)
                                    .map(|v| v["count"].clone())
                                    .unwrap_or_default()
                            ))
                            .collect::<Vec<_>>()
                    ),
                    Err(e) => format!(
                        "REFUSED {}",
                        e.to_string().chars().take(100).collect::<String>()
                    ),
                }
            ));
        }
        out.push(format!(
            "bare entry table {:?}",
            self.bare
                .rows("SELECT graph_id || '=' || count(*) FROM resources GROUP BY graph_id")
                .iter()
                .map(|r| r.replace(N, "NPC").replace(P, "Place"))
                .collect::<Vec<_>>()
        ));
        for m in ["npc", "place"] {
            out.push(format!(
                "mcp query {m} count {}",
                call(
                    &self.session,
                    "query",
                    json!({"model": m, "count_only": true})
                )
                .map(|v| v["count"].to_string())
                .unwrap_or_else(|e| format!("REFUSED {e}"))
            ));
        }
        out.join(" ; ")
    }

    /// The record's tiles as duck composes them: field group → how many, and
    /// how many of those hold no value.
    fn tiles(&self, id: &str) -> String {
        match self.duck.resource_tiles(id) {
            Err(e) => format!(
                "REFUSED {}",
                e.to_string().chars().take(120).collect::<String>()
            ),
            Ok(tiles) => {
                let mut by: BTreeMap<String, (usize, usize)> = BTreeMap::new();
                for t in &tiles {
                    let e = by.entry(group_name(&t.nodegroup_id)).or_default();
                    e.0 += 1;
                    e.1 += t.data.is_empty() as usize;
                }
                by.iter()
                    .map(|(g, (n, empty))| {
                        if *empty > 0 {
                            format!("{g}×{n} ({empty} empty)")
                        } else {
                            format!("{g}×{n}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
    }

    fn mcp(&self, tool: &str, args: Value) -> Result<Value, String> {
        call(&self.session, tool, args)
    }
}

/// `NPC.ties`, `Place.status`, …
fn group_name(nodegroup: &str) -> String {
    for (g, m, groups) in [
        (
            N,
            "NPC",
            vec![
                (0u8, "label"),
                (TIES, "ties"),
                (TIE_SINCE, "tie_since"),
                (TIE_NOTES, "tie_notes"),
                (STANDING, "standing"),
                (HOME, "home"),
            ],
        ),
        (
            P,
            "Place",
            vec![
                (0u8, "label"),
                (KIND, "kind"),
                (TAGS, "tags"),
                (GEOMETRY, "geometry"),
                (MARKERS, "markers"),
                (STATUS, "status"),
                (PHOTO, "photo"),
            ],
        ),
    ] {
        for (n, name) in groups {
            if nodegroup == group(g, n) {
                return format!("{m}.{name}");
            }
        }
    }
    nodegroup.to_string()
}

fn has(path: &str) -> Option<Expr> {
    Some(Expr::HasValue { path: path.into() })
}
fn is(path: &str, concept_no: u8) -> Option<Expr> {
    Some(Expr::Concept {
        path: path.into(),
        op: ConceptOp::Is,
        value: concept(concept_no),
    })
}
fn links(path: &str, target: &str) -> Option<Expr> {
    Some(Expr::HasLink {
        path: path.into(),
        target: Some(target.to_string()),
    })
}
fn words(query: &str) -> Option<Expr> {
    Some(Expr::Text {
        query: query.into(),
        fields: vec![],
        mode: Default::default(),
    })
}
fn since(graph: &StaticGraph, lo: &str, hi: &str) -> Option<Expr> {
    let key = |raw: &str| {
        ros_madair_compile::quantize_ordered(graph, "tie_since", &default_registry(), raw)
            .unwrap_or_else(|e| panic!("{raw}: {}", e.0))
    };
    Some(Expr::Range {
        path: "tie_since".into(),
        lo: key(lo),
        hi: key(hi),
    })
}

// ---------------------------------------------------------------------------
// The overlays.
// ---------------------------------------------------------------------------

/// Brother Alder's tiles as the base holds them: `(tile id, field group, parent)`.
fn alder_base_tiles() -> Vec<(String, String, Option<String>)> {
    let a = npc(1);
    vec![
        (tile(N, 0, 0, &a), group(N, 0), None),
        (tile(N, TIES, 1, &a), group(N, TIES), None),
        (
            tile(N, TIE_SINCE, 1, &a),
            group(N, TIE_SINCE),
            Some(tile(N, TIES, 1, &a)),
        ),
        (tile(N, TIES, 2, &a), group(N, TIES), None),
        (tile(N, STANDING, 1, &a), group(N, STANDING), None),
        (tile(N, HOME, 1, &a), group(N, HOME), None),
    ]
}

fn hollowmere_base_tiles() -> Vec<(String, String, Option<String>)> {
    let h = place(1);
    [0u8, KIND, TAGS, GEOMETRY, STATUS]
        .iter()
        .map(|n| {
            (
                tile(P, *n, if *n == 0 { 0 } else { 1 }, &h),
                group(P, *n),
                None,
            )
        })
        .collect()
}

/// A tile with no value under each given base tile's id: the stand-in for
/// "hide this tile".
fn empties(record: &str, base: &[(String, String, Option<String>)]) -> Vec<Value> {
    base.iter()
        .map(|(id, ng, parent)| a_tile(id, record, ng, parent.as_deref(), json!({})))
        .collect()
}

/// Brother Alder as a Place, under his own id: a name, a status and a kind.
fn alder_as_place(layer: u8, hide: bool) -> Value {
    let a = npc(1);
    let mut tiles = vec![
        a_tile(
            &tid(layer, 1),
            &a,
            &group(P, 0),
            None,
            json!({node(P, 0, 1): text("Brother Alder")}),
        ),
        a_tile(
            &tid(layer, 2),
            &a,
            &group(P, STATUS),
            None,
            json!({node(P, STATUS, 1): text("A painted sign above the inn door")}),
        ),
        a_tile(
            &tid(layer, 3),
            &a,
            &group(P, KIND),
            None,
            json!({node(P, KIND, 1): value(RUIN)}),
        ),
    ];
    if hide {
        tiles.extend(empties(&a, &alder_base_tiles()));
    }
    record(P, &a, "Brother Alder", tiles)
}

/// Hollowmere as an NPC, under its own id: a name and a standing.
fn hollowmere_as_npc(layer: u8, hide: bool) -> Value {
    let h = place(1);
    let mut tiles = vec![
        a_tile(
            &tid(layer, 11),
            &h,
            &group(N, 0),
            None,
            json!({node(N, 0, 1): text("Hollowmere")}),
        ),
        a_tile(
            &tid(layer, 12),
            &h,
            &group(N, STANDING),
            None,
            json!({node(N, STANDING, 1): value(SHUNNED)}),
        ),
    ];
    if hide {
        tiles.extend(empties(&h, &hollowmere_base_tiles()));
    }
    record(N, &h, "Hollowmere", tiles)
}

fn reclassify(tag: &str, mode: ComposeMode, hide: bool) -> PathBuf {
    emit(
        tag,
        &[&base_graph(N), &base_graph(P)],
        vec![
            (P, vec![alder_as_place(1, hide)]),
            (N, vec![hollowmere_as_npc(1, hide)]),
        ],
        mode,
        None,
    )
}

fn mode_name(mode: ComposeMode) -> &'static str {
    match mode {
        ComposeMode::Contribute => "contributing",
        _ => "edit",
    }
}

/// What every reader says of the two records, in one place.
fn survey(t: &str, label: &str, r: &Readers) {
    let (a, h) = (npc(1), place(1));
    note(
        t,
        &format!("{label}: Alder's model (duck / compiler-sql / mcp get)"),
        format!("{:?}", r.kind(&a)),
    );
    note(
        t,
        &format!("{label}: Hollowmere's model (duck / compiler-sql / mcp get)"),
        format!("{:?}", r.kind(&h)),
    );
    note(t, &format!("{label}: counts"), r.counts());
    r.both(t, &format!("{label}: all records of NPC"), N, None);
    r.both(t, &format!("{label}: all records of Place"), P, None);
    note(t, &format!("{label}: Alder's tiles (duck)"), r.tiles(&a));
    note(
        t,
        &format!("{label}: Hollowmere's tiles (duck)"),
        r.tiles(&h),
    );
}

// ---------------------------------------------------------------------------
// 2. A published record reclassified in an overlay under the same id.
// ---------------------------------------------------------------------------

#[test]
fn k2_a_published_record_reclassified_under_its_own_id() {
    let t = "k2";
    let (base, _) = head().clone();
    {
        let r = Readers::open(&[&base]);
        survey(t, "base alone", &r);
    }
    for mode in [ComposeMode::Contribute, ComposeMode::Edit] {
        let label = format!("base + {} overlay (emitter)", mode_name(mode));
        let over = reclassify(&format!("k2-{}", mode_name(mode)), mode, false);
        let listing: Vec<String> = std::fs::read_dir(&over)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with("resources_") || n.starts_with("tiles_"))
            .map(|n| n.replace(N, "NPC").replace(P, "Place"))
            .collect();
        note(
            t,
            &format!("{label}: the overlay's entry and tile files"),
            format!("{listing:?}"),
        );
        let r = Readers::open(&[&base, &over]);
        survey(t, &label, &r);
        let a = npc(1);
        // THE KIND: the topmost entry row, in every reader.
        assert_eq!(r.kind(&a), ("Place".into(), "Place".into(), "Place".into()));
        assert_eq!(
            r.kind(&place(1)),
            ("NPC".into(), "NPC".into(), "NPC".into())
        );
        // MEMBERSHIP: a query's "all records of a model" is "has a tile in one
        // of its field groups", so the record is in BOTH models; the entry
        // table (counts, the model facet, `find`) has it in ONE.
        let (all_n, all_p) = (r.ids(N, None).0.unwrap(), r.ids(P, None).0.unwrap());
        assert!(
            all_n.contains(&a)
                && all_p.contains(&a)
                && all_n.contains(&place(1))
                && all_p.contains(&place(1))
        );
        let composed = r.duck.composed_model_counts().unwrap().unwrap();
        assert_eq!(
            (composed[N], composed[P]),
            (4, 3),
            "the entry table counts each record once, under its top row"
        );
        assert_eq!(
            r.mcp("query", json!({"model": "npc", "count_only": true}))
                .unwrap()["count"],
            5,
            "`query` counts by tiles"
        );
        assert_eq!(
            r.mcp("find", json!({"name": "Brother Alder", "model": "npc"}))
                .unwrap()["candidates"],
            json!([])
        );
        // A's fields on a record that now claims to be B: still answered.
        r.both(
            t,
            &format!("{label}: NPC has a standing"),
            N,
            has("standing"),
        );
        assert_eq!(
            r.both(
                t,
                &format!("{label}: NPC standing is Trusted"),
                N,
                is("standing", TRUSTED)
            ),
            ["Alder"]
        );
        let got = r.mcp("get", json!({"id": a})).unwrap();
        assert!(
            got["record"].get("standing_group").is_none()
                && got["record"].get("status_group").is_some(),
            "`get` shows the fields of the top row's model only: {got}"
        );
        assert!(
            !got.to_string().contains("NPC"),
            "nothing in `get` says it was published as an NPC: {got}"
        );
        r.both(
            t,
            &format!("{label}: NPC tie_since in 0700..0900"),
            N,
            since(&r.npc, "0700", "0900"),
        );
        r.both(t, &format!("{label}: Place has a status"), P, has("status"));
        r.both(
            t,
            &format!("{label}: Place kind is Ruin"),
            P,
            is("kind", RUIN),
        );
        let (dn, _) = r.ids(N, words("alder"));
        let (dp, _) = r.ids(P, words("painted"));
        let (dpn, _) = r.ids(P, words("alder"));
        note(
            t,
            &format!("{label}: text 'alder' on NPC / 'painted' on Place / 'alder' on Place (duck)"),
            format!(
                "{:?} / {:?} / {:?}",
                dn.map(|i| names(&i)),
                dp.map(|i| names(&i)),
                dpn.map(|i| names(&i))
            ),
        );
        // A posting carries the model its OWN layer filed the record under:
        // Hollowmere's base status is found under Place, not under NPC.
        let (burned_n, _) = r.ids(N, words("burned"));
        let (burned_p, _) = r.ids(P, words("burned"));
        note(
            t,
            &format!("{label}: text 'burned' (Hollowmere's base status) on NPC / on Place (duck)"),
            format!(
                "{:?} / {:?}",
                burned_n.as_ref().map(|i| names(i)),
                burned_p.as_ref().map(|i| names(i))
            ),
        );
        assert_eq!(
            (burned_n.unwrap(), burned_p.unwrap()),
            (vec![], vec![place(1)])
        );
        for g in [N, P] {
            let tree = r.duck.hydrate(&a, r.graph(g), &["en"]);
            note(
                t,
                &format!(
                    "{label}: duck hydrate of Alder with the {} graph",
                    model_name(g)
                ),
                match tree {
                    Ok(v) => short(&v, 330),
                    Err(e) => format!(
                        "ERROR {}",
                        e.to_string().chars().take(160).collect::<String>()
                    ),
                },
            );
        }
        // Facets of each model.
        let concept_facet = |g: &str, field: &str| {
            let query = Query {
                model: g.into(),
                r#where: None,
                measures: vec![Measure::SelectIds],
                limit: None,
            };
            r.duck
                .facet_counts(
                    &query,
                    r.graph(g),
                    &default_registry(),
                    &[FacetSpec::Concept {
                        field: field.into(),
                        limit: None,
                        rollup: false,
                        under: None,
                    }],
                )
                .map(|f| {
                    format!(
                        "total {} missing {} buckets {}",
                        f.total,
                        f.facets[0].missing,
                        short(&serde_json::to_value(&f.facets[0].buckets).unwrap(), 200)
                    )
                })
                .unwrap_or_else(|e| format!("REFUSED {e}"))
        };
        note(
            t,
            &format!("{label}: duck facet NPC.standing"),
            concept_facet(N, "standing"),
        );
        note(
            t,
            &format!("{label}: duck facet Place.kind"),
            concept_facet(P, "kind"),
        );
        // The MCP tools.
        note(
            t,
            &format!("{label}: mcp get Alder"),
            said(&r.mcp("get", json!({"id": a})), 700),
        );
        note(
            t,
            &format!("{label}: mcp get Alder, field standing"),
            said(&r.mcp("get", json!({"id": a, "fields": ["standing"]})), 300),
        );
        note(
            t,
            &format!("{label}: mcp scene Alder"),
            said(&r.mcp("scene", json!({"about": a})), 900),
        );
        note(
            t,
            &format!("{label}: mcp find 'Brother Alder'"),
            said(&r.mcp("find", json!({"name": "Brother Alder"})), 400),
        );
        note(
            t,
            &format!("{label}: mcp find 'Brother Alder' among npc"),
            said(
                &r.mcp("find", json!({"name": "Brother Alder", "model": "npc"})),
                300,
            ),
        );
        note(
            t,
            &format!("{label}: mcp find 'Brother Alder' among place"),
            said(
                &r.mcp("find", json!({"name": "Brother Alder", "model": "place"})),
                300,
            ),
        );
        note(
            t,
            &format!("{label}: mcp query npc"),
            said(&r.mcp("query", json!({"model": "npc"})), 600),
        );
        note(
            t,
            &format!("{label}: mcp query place"),
            said(&r.mcp("query", json!({"model": "place"})), 600),
        );
        note(t, &format!("{label}: mcp query npc standing Trusted"), said(&r.mcp("query", json!({"model": "npc", "where": {"concept": {"path": "standing", "value": "Trusted"}}})), 300));
        note(t, &format!("{label}: mcp query npc facets model+standing"), said(&r.mcp("query", json!({"model": "npc", "facets": ["model", {"concept": {"field": "standing"}}], "limit": 0})), 500));
        note(t, &format!("{label}: mcp query place facets model+kind"), said(&r.mcp("query", json!({"model": "place", "facets": ["model", {"concept": {"field": "kind"}}], "limit": 0})), 500));
    }
}

// ---------------------------------------------------------------------------
// 3. Hiding the old model's tiles with an empty tile under each base tile id.
// ---------------------------------------------------------------------------

/// Rows of each store the stack shows for `id` under the field groups of
/// `old` (the model the base filed it under), on the bare connection.
fn store_rows(r: &Readers, id: &str, old: &str) -> String {
    let groups: Vec<String> = (0u8..8).map(|n| format!("'{}'", group(old, n))).collect();
    let ngs = groups.join(", ");
    let b = &r.bare;
    format!(
        "tiles {} (with a value {}) edges {} edges_rev {} concept_index {} ordered_index {} grid {}",
        b.count("tiles", &format!("resource_id = '{id}' AND nodegroup_id IN ({ngs})")),
        b.count("tiles", &format!("resource_id = '{id}' AND nodegroup_id IN ({ngs}) AND data NOT IN ('{{}}', 'null')")),
        b.count("edges", &format!("src_resource = '{id}' AND src_nodegroup IN ({ngs})")),
        b.count("edges_rev", &format!("src_resource = '{id}' AND src_nodegroup IN ({ngs})")),
        b.count("concept_index", &format!("resource_id = '{id}' AND nodegroup_id IN ({ngs})")),
        b.count("ordered_index", &format!("resource_id = '{id}' AND nodegroup_id IN ({ngs})")),
        b.count("grid", &format!("resource_id = '{id}'")),
    )
}

fn hollowmere_box(grid: bool) -> Option<Expr> {
    let (min_lng, min_lat, max_lng, max_lat) = (10.05, 50.02, 10.15, 50.08);
    Some(if grid {
        Expr::GridBox {
            path: "geometry".into(),
            min_lng,
            min_lat,
            max_lng,
            max_lat,
        }
    } else {
        Expr::Bbox {
            path: "geometry".into(),
            min_lng,
            min_lat,
            max_lng,
            max_lat,
        }
    })
}

/// Every question whose answer rests on a tile of the OLD model, asked of one
/// stack. Returns `(what, names)` for pinning.
fn old_kind_answers(t: &str, label: &str, r: &Readers) -> BTreeMap<&'static str, Vec<String>> {
    let (a, h) = (npc(1), place(1));
    let mut out: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    note(
        t,
        &format!("{label}: stores, Alder under NPC's groups"),
        store_rows(r, &a, N),
    );
    note(
        t,
        &format!("{label}: stores, Hollowmere under Place's groups"),
        store_rows(r, &h, P),
    );
    out.insert(
        "all NPC",
        r.both(t, &format!("{label}: all records of NPC"), N, None),
    );
    out.insert(
        "all Place",
        r.both(t, &format!("{label}: all records of Place"), P, None),
    );
    out.insert(
        "standing",
        r.both(
            t,
            &format!("{label}: NPC has a standing"),
            N,
            has("standing"),
        ),
    );
    out.insert(
        "trusted",
        r.both(
            t,
            &format!("{label}: NPC standing is Trusted (concept index)"),
            N,
            is("standing", TRUSTED),
        ),
    );
    out.insert(
        "since",
        r.both(
            t,
            &format!("{label}: NPC tie_since in 0700..0900 (ordered index)"),
            N,
            since(&r.npc, "0700", "0900"),
        ),
    );
    out.insert(
        "tie to marta",
        r.both(
            t,
            &format!("{label}: NPC tie_with -> Marta (edges)"),
            N,
            links("tie_with", &npc(2)),
        ),
    );
    out.insert(
        "home hollowmere",
        r.both(
            t,
            &format!("{label}: NPC home -> Hollowmere (edges)"),
            N,
            links("home", &h),
        ),
    );
    out.insert(
        "village",
        r.both(
            t,
            &format!("{label}: Place kind is Village (concept index)"),
            P,
            is("kind", VILLAGE),
        ),
    );
    out.insert(
        "bbox",
        r.both(
            t,
            &format!("{label}: Place bbox on Hollowmere's polygon (tiles)"),
            P,
            hollowmere_box(false),
        ),
    );
    out.insert(
        "grid",
        r.both(
            t,
            &format!("{label}: Place grid_box on Hollowmere's polygon (grid)"),
            P,
            hollowmere_box(true),
        ),
    );
    let text = |g: &str, q: &str| {
        r.ids(g, words(q))
            .0
            .map(|i| i.iter().map(|x| name_of(x)).collect::<Vec<_>>())
            .unwrap_or_else(|e| vec![format!("REFUSED {e}")])
    };
    out.insert("text burned", text(P, "burned"));
    out.insert("text alder", text(N, "alder"));
    note(
        t,
        &format!("{label}: text 'burned' on Place / 'alder' on NPC (duck text postings)"),
        format!("{:?} / {:?}", out["text burned"], out["text alder"]),
    );
    let cited = |node: String, target: &str| {
        let mut ids = r.duck.cited_by(&node, target).unwrap();
        ids.sort();
        ids.iter().map(|i| name_of(i)).collect::<Vec<_>>()
    };
    out.insert("lives at hollowmere", cited(node(N, HOME, 1), &h));
    out.insert("tied to marta", cited(node(N, TIES, 1), &npc(2)));
    note(
        t,
        &format!("{label}: cited_by home -> Hollowmere / tie_with -> Marta (duck, reverse edges)"),
        format!(
            "{:?} / {:?}",
            out["lives at hollowmere"], out["tied to marta"]
        ),
    );
    out
}

#[test]
fn k3_an_empty_tile_under_each_base_tile_id() {
    let t = "k3";
    let (base, _) = head().clone();
    let before = {
        let r = Readers::open(&[&base]);
        old_kind_answers(t, "base alone", &r)
    };
    note(t, "base alone: answers", format!("{before:?}"));
    for mode in [ComposeMode::Contribute, ComposeMode::Edit] {
        let label = format!(
            "base + {} overlay with empty tiles (emitter)",
            mode_name(mode)
        );
        let over = reclassify(&format!("k3-{}", mode_name(mode)), mode, true);
        let r = Readers::open(&[&base, &over]);
        survey(t, &label, &r);
        let after = old_kind_answers(t, &label, &r);
        note(t, &format!("{label}: answers"), format!("{after:?}"));
        // HIDDEN, in both modes: the values, and every store derived from them.
        for gone in [
            "trusted",
            "since",
            "tie to marta",
            "tied to marta",
            "village",
            "bbox",
            "text burned",
            "text alder",
        ] {
            assert!(
                !before[gone].is_empty() && after[gone].is_empty(),
                "{label}: {gone}: {:?} -> {:?}",
                before[gone],
                after[gone]
            );
        }
        assert_eq!(
            (
                after["home hollowmere"].clone(),
                after["lives at hollowmere"].clone()
            ),
            (vec!["Marta".to_string()], vec!["Marta".to_string()])
        );
        assert_eq!(after["standing"], ["Hroth", "Hollowmere"]);
        // NOT hidden. (1) The empty tile is itself a tile of the old model's
        // field group, so the record is still one of "all records" of it.
        assert!(
            after["all NPC"].contains(&"Alder".to_string())
                && after["all Place"].contains(&"Hollowmere".to_string()),
            "{after:?}"
        );
        // (2) The map grid is composed by record, not by tile: the base's
        // cells stay unless the overlay has cells of its own for the record.
        assert_eq!(
            after["grid"],
            ["Hollowmere"],
            "the base footprint is still in the grid"
        );
        assert!(
            r.bare
                .count("grid", &format!("resource_id = '{}'", place(1)))
                > 0
        );
        // (3) The record's tiles as read back carry the empty shells.
        assert!(r.tiles(&npc(1)).contains("NPC.ties×2 (2 empty)"));
        let (a, h) = (npc(1), place(1));
        for g in [N, P] {
            note(
                t,
                &format!(
                    "{label}: duck hydrate of Alder with the {} graph",
                    model_name(g)
                ),
                r.duck
                    .hydrate(&a, r.graph(g), &["en"])
                    .map(|v| short(&v, 300))
                    .unwrap_or_else(|e| format!("ERROR {e}")),
            );
        }
        note(
            t,
            &format!("{label}: mcp get Alder"),
            said(&r.mcp("get", json!({"id": a})), 420),
        );
        note(
            t,
            &format!("{label}: mcp get Hollowmere"),
            said(&r.mcp("get", json!({"id": h})), 420),
        );
        note(
            t,
            &format!("{label}: mcp scene Hollowmere"),
            said(&r.mcp("scene", json!({"about": h})), 700),
        );
        note(
            t,
            &format!("{label}: mcp query npc"),
            said(&r.mcp("query", json!({"model": "npc"})), 520),
        );
        note(
            t,
            &format!("{label}: mcp query place"),
            said(&r.mcp("query", json!({"model": "place"})), 520),
        );
        note(
            t,
            &format!("{label}: mcp query npc where standing is missing"),
            said(
                &r.mcp(
                    "query",
                    json!({"model": "npc", "where": {"missing": {"path": "standing"}}}),
                ),
                400,
            ),
        );
        note(
            t,
            &format!("{label}: map pin of Hollowmere in the composed entry row"),
            format!(
                "{:?}",
                r.bare.rows(&format!(
                    "SELECT geo_descriptor FROM resources WHERE resource_id = '{h}'"
                ))
            ),
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Links to and from the reclassified record.
// ---------------------------------------------------------------------------

#[test]
fn k4_links_to_and_from_the_reclassified_record() {
    let t = "k4";
    let (base, base_graphs) = head().clone();
    let (a, h, marta) = (npc(1), place(1), npc(2));
    for hide in [false, true] {
        let label = if hide {
            "contributing overlay, old tiles hidden"
        } else {
            "contributing overlay, old tiles left"
        };
        let over = reclassify(&format!("k4-{hide}"), ComposeMode::Contribute, hide);
        let r = Readers::open(&[&base, &over]);
        // IN: Marta's tie points at Alder through `tie_with`, which allows NPC only.
        let mut cited = r.duck.cited_by(&node(N, TIES, 1), &a).unwrap();
        cited.sort();
        note(
            t,
            &format!("{label}: cited_by tie_with -> Alder (duck)"),
            names(&cited),
        );
        // The base's link TO the record stays, whatever the field allows.
        assert_eq!(cited, vec![marta.clone()]);
        let scene = r.mcp("scene", json!({"about": marta})).unwrap();
        assert_eq!(scene["entities"][0]["groups"]["ties"][0]["tie_with"]["model"], "Place", "`scene` names the target with its new model, under a field that allows NPC only: {scene}");
        // The record's own links under the old model's fields: queryable until hidden.
        assert_eq!(r.ids(N, links("home", &h)).0.unwrap().contains(&a), !hide);
        let own = r.mcp("scene", json!({"about": a})).unwrap();
        assert!(
            own["entities"][0].get("links").is_none(),
            "`scene` of the record shows none of them either way: {own}"
        );
        r.both(
            t,
            &format!("{label}: NPC tie_with -> Alder"),
            N,
            links("tie_with", &a),
        );
        r.both(
            t,
            &format!("{label}: NPC with a tie to an NPC (on_link tie_with, model NPC, any)"),
            N,
            Some(Expr::OnLink {
                path: "tie_with".into(),
                model: ModelRef::Id(N.into()),
                r#where: Box::new(Expr::All(vec![])),
            }),
        );
        r.both(
            t,
            &format!("{label}: NPC with a tie to an NPC that has a standing"),
            N,
            Some(Expr::OnLink {
                path: "tie_with".into(),
                model: ModelRef::Id(N.into()),
                r#where: Box::new(Expr::HasValue {
                    path: "standing".into(),
                }),
            }),
        );
        r.both(
            t,
            &format!("{label}: NPC whose home is a Place (on_link home, model Place, any)"),
            N,
            Some(Expr::OnLink {
                path: "home".into(),
                model: ModelRef::Id(P.into()),
                r#where: Box::new(Expr::All(vec![])),
            }),
        );
        note(
            t,
            &format!("{label}: mcp get Marta"),
            said(&r.mcp("get", json!({"id": marta})), 520),
        );
        note(
            t,
            &format!("{label}: mcp scene Marta"),
            said(&r.mcp("scene", json!({"about": marta})), 900),
        );
        note(t, &format!("{label}: mcp query npc tie_with -> Alder"), said(&r.mcp("query", json!({"model": "npc", "where": {"has_link": {"path": "tie_with", "target": a}}})), 360));
        note(t, &format!("{label}: mcp query npc facet link tie_with"), said(&r.mcp("query", json!({"model": "npc", "facets": [{"link": {"field": "tie_with"}}], "limit": 0})), 520));
        // OUT: Alder's own links sit under NPC fields (ties, home).
        r.both(
            t,
            &format!("{label}: NPC home -> Hollowmere"),
            N,
            links("home", &h),
        );
        note(
            t,
            &format!("{label}: mcp scene Alder"),
            said(&r.mcp("scene", json!({"about": a})), 700),
        );
        note(
            t,
            &format!("{label}: mcp scene Hollowmere"),
            said(&r.mcp("scene", json!({"about": h})), 900),
        );
        // What `remember` now accepts as a link to Alder (the real tool, dry run).
        let mut s = session(vec![base.clone(), over.clone()], vec![base_graphs.clone()]).unwrap();
        s.attach_memory(&fixture::scratch(&format!("kept-k4-mem-{hide}")), None)
            .expect("attach");
        for (field, about) in [("tie_with", npc(4)), ("home", npc(4))] {
            let tried = call_mut(
                &mut s,
                "remember",
                json!({"facts": [{"about": about, "set": {field: a}}], "dry_run": true}),
            );
            note(
                t,
                &format!("{label}: remember Ysolde {field} -> Alder (dry run)"),
                said(&tried, 260),
            );
            // A NEW link is judged by the record's model now.
            assert_eq!(tried.is_ok(), field == "home", "{tried:?}");
        }
        let tried = call_mut(
            &mut s,
            "remember",
            json!({"facts": [{"about": a, "set": {"standing": "Shunned"}, "replace": true}], "dry_run": true}),
        );
        note(
            t,
            &format!("{label}: remember a standing (an NPC field) on Alder (dry run)"),
            said(&tried, 260),
        );
        let tried = call_mut(
            &mut s,
            "remember",
            json!({"facts": [{"about": a, "set": {"tags": "Haunted"}}], "dry_run": true}),
        );
        note(
            t,
            &format!("{label}: remember tags (a Place field) on Alder (dry run)"),
            said(&tried, 260),
        );
    }
}

// ---------------------------------------------------------------------------
// The journal route: a memory directory whose journal is written by hand.
// ---------------------------------------------------------------------------

const AT: u64 = 1_800_000_000;

#[allow(clippy::too_many_arguments)]
fn fact_line(
    tile_id: &str,
    record: &str,
    graph: &str,
    nodegroup: &str,
    data: Value,
    shown: Value,
    name: &str,
    created: bool,
) -> Value {
    json!({"op": "fact", "tile_id": tile_id, "resource_id": record, "graph_id": graph, "nodegroup_id": nodegroup,
           "data": data, "shown": shown, "header": {"name": name, "description": null, "created": created}, "at": AT})
}

/// The reclassification of Brother Alder as journal lines: three facts under
/// Place's field groups on his own id and, with `hide`, a fact with no value
/// standing in for each of his base tiles.
fn alder_journal(layer: u8, hide: bool) -> Vec<Value> {
    let a = npc(1);
    let mut lines = vec![
        fact_line(
            &tid(layer, 1),
            &a,
            P,
            &group(P, 0),
            json!({node(P, 0, 1): text("Brother Alder")}),
            json!({"label": "Brother Alder"}),
            "Brother Alder",
            false,
        ),
        fact_line(
            &tid(layer, 2),
            &a,
            P,
            &group(P, STATUS),
            json!({node(P, STATUS, 1): text("A painted sign above the inn door")}),
            json!({"status": "A painted sign above the inn door"}),
            "Brother Alder",
            false,
        ),
        fact_line(
            &tid(layer, 3),
            &a,
            P,
            &group(P, KIND),
            json!({node(P, KIND, 1): value(RUIN)}),
            json!({"kind": "Ruin"}),
            "Brother Alder",
            false,
        ),
    ];
    if hide {
        for (id, ng, parent) in alder_base_tiles() {
            let mut line = fact_line(
                &id,
                &a,
                P,
                &ng,
                json!({}),
                json!({}),
                "Brother Alder",
                false,
            );
            line["supersedes"] = json!(true);
            if let Some(p) = parent {
                line["parent_tile"] = json!(p);
            }
            lines.push(line);
        }
    }
    lines
}

fn write_journal(dir: &Path, lines: &[Value]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("journal.jsonl"),
        lines
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();
}

/// A memory layer made by replaying `lines` over `below`: the head the server
/// emitted, or why it would not.
fn journal_layer(
    tag: &str,
    name: &str,
    below: &[&Path],
    lines: &[Value],
) -> Result<PathBuf, String> {
    let (_, base_graphs) = head().clone();
    let dir = fixture::scratch(tag).join("memory");
    write_journal(&dir, lines);
    let mut s = session(
        below.iter().map(|p| p.to_path_buf()).collect(),
        vec![base_graphs],
    )?;
    s.attach_memory_named(&dir, None, Some(name))?;
    s.memory
        .as_ref()
        .unwrap()
        .layer()
        .ok_or_else(|| "no layer was emitted".to_string())
}

/// Another agent's memory layer over the base, written with the real tool.
fn remembered_layer(tag: &str, name: &str, below: &[&Path], calls: &[Value]) -> PathBuf {
    let (_, base_graphs) = head().clone();
    let dir = fixture::scratch(tag).join("memory");
    let mut s = session(
        below.iter().map(|p| p.to_path_buf()).collect(),
        vec![base_graphs],
    )
    .unwrap();
    s.attach_memory_named(&dir, None, Some(name))
        .expect("attach");
    for c in calls {
        call_mut(&mut s, "remember", c.clone()).unwrap_or_else(|e| panic!("remember {c}: {e}"));
    }
    s.memory.as_ref().unwrap().layer().expect("a layer")
}

// ---------------------------------------------------------------------------
// 1. A record that exists only in the memory layer, moved under its own id.
// ---------------------------------------------------------------------------

#[test]
fn k1_a_record_of_the_layers_own_moved_under_its_own_id() {
    let t = "k1";
    let (base, base_graphs) = head().clone();
    for forget_old in [true, false] {
        let label = if forget_old {
            "journal: old-kind facts forgotten, new-kind fact added"
        } else {
            "journal: new-kind fact added, old-kind facts left live"
        };
        let dir = fixture::scratch(&format!("kept-k1-{forget_old}")).join("memory");
        // The real tool makes the misfiled record and a link to it.
        let (old_id, old_tiles) = {
            let mut s = session(vec![base.clone()], vec![base_graphs.clone()]).unwrap();
            s.attach_memory(&dir, None).expect("attach");
            let made = call_mut(&mut s, "remember", json!({"facts": [{"about": {"new": {"model": "npc", "name": "The Horse-Headed Man"}}, "set": {"standing": "Shunned", "home": "Hollowmere"}}]})).expect("new npc");
            let id = made["remembered"][0]["record"]["id"]
                .as_str()
                .or_else(|| made["remembered"][0]["id"].as_str())
                .unwrap()
                .to_string();
            let tiles: Vec<String> = made["remembered"][0]["tiles"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x["tile"].as_str().unwrap().to_string())
                .collect();
            call_mut(&mut s, "remember", json!({"facts": [{"about": "Ysolde", "set": {"tie_with": id, "tie_kind": "Friend"}}]})).expect("link");
            (id, tiles)
        };
        // By hand, in the journal: the same id under Place.
        let mut journal = std::fs::read_to_string(dir.join("journal.jsonl")).unwrap();
        if forget_old {
            for tile in &old_tiles {
                journal.push_str(&json!({"op": "forget", "tile_id": tile, "at": AT, "because": "it is the inn's sign"}).to_string());
                journal.push('\n');
            }
        }
        journal.push_str(
            &fact_line(
                &tid(7, 1),
                &old_id,
                P,
                &group(P, STATUS),
                json!({node(P, STATUS, 1): text("A painted pub sign, not a man")}),
                json!({"status": "A painted pub sign, not a man"}),
                "The Horse-Headed Man",
                true,
            )
            .to_string(),
        );
        journal.push('\n');
        std::fs::write(dir.join("journal.jsonl"), journal).unwrap();
        let mut s = session(vec![base.clone()], vec![base_graphs.clone()]).unwrap();
        let attached = s.attach_memory(&dir, None);
        note(
            t,
            &format!("{label}: the server replays it and emits"),
            attached
                .as_ref()
                .map(|_| "accepted".to_string())
                .unwrap_or_else(|e| format!("REFUSED {e}")),
        );
        attached.expect("nothing objects to one id under two models in a journal");
        let layer = s.memory.as_ref().unwrap().layer().expect("layer");
        let r = Readers::open(&[&base, &layer]);
        note(
            t,
            &format!("{label}: entry rows the layer holds for the id"),
            format!(
                "{:?}",
                r.bare
                    .rows(&format!(
                        "SELECT graph_id FROM {} WHERE resource_id = '{old_id}'",
                        files(&layer, "resources_").unwrap()
                    ))
                    .iter()
                    .map(|g| model_name(g).to_string())
                    .collect::<Vec<_>>()
            ),
        );
        note(
            t,
            &format!("{label}: its model (duck / compiler-sql / mcp get)"),
            format!("{:?}", r.kind(&old_id)),
        );
        note(t, &format!("{label}: counts"), r.counts());
        let in_npc = r.both(t, &format!("{label}: all records of NPC"), N, None);
        let in_place = r.both(t, &format!("{label}: all records of Place"), P, None);
        note(
            t,
            &format!("{label}: listed under NPC / Place"),
            format!(
                "{} / {}",
                in_npc.contains(&name_of(&old_id)),
                in_place.contains(&name_of(&old_id))
            ),
        );
        if forget_old {
            // Clean: one entry row, one model in every reader, no trace under NPC.
            assert_eq!(
                r.kind(&old_id),
                ("Place".into(), "Place".into(), "Place".into())
            );
            assert!(!in_npc.contains(&name_of(&old_id)) && in_place.contains(&name_of(&old_id)));
            // The link to it (through a field that allows NPC only) still resolves.
            assert_eq!(
                call(&s, "get", json!({"id": npc(4), "fields": ["tie_with"]})).unwrap()["record"]
                    ["ties"][0]["tie_with"]["id"],
                old_id.as_str()
            );
            // A new NPC of that name gets THIS id (ids come from model + name)
            // and is taken for the record itself: the old kind would come back.
            let again = call_mut(&mut s, "remember", json!({"facts": [{"about": {"new": {"model": "npc", "name": "The Horse-Headed Man"}}, "set": {"standing": "Trusted"}}], "dry_run": true})).expect("accepted");
            assert_eq!(
                (
                    again["remembered"][0]["id"].as_str(),
                    again["remembered"][0]["model"].as_str()
                ),
                (Some(old_id.as_str()), Some("NPC")),
                "{again}"
            );
        } else {
            // ONE layer, TWO entry rows for the id: counted under both models.
            assert_eq!(
                r.bare
                    .rows(&format!(
                        "SELECT graph_id FROM {} WHERE resource_id = '{old_id}'",
                        files(&layer, "resources_").unwrap()
                    ))
                    .len(),
                2
            );
            assert!(in_npc.contains(&name_of(&old_id)) && in_place.contains(&name_of(&old_id)));
        }
        note(t, &format!("{label}: its tiles (duck)"), r.tiles(&old_id));
        note(
            t,
            &format!("{label}: mcp get"),
            said(&call(&s, "get", json!({"id": old_id})), 520),
        );
        note(
            t,
            &format!("{label}: mcp find by name"),
            said(
                &call(&s, "find", json!({"name": "The Horse-Headed Man"})),
                420,
            ),
        );
        note(
            t,
            &format!("{label}: mcp get Ysolde (the link to it, through an NPC-only field)"),
            said(
                &call(&s, "get", json!({"id": npc(4), "fields": ["tie_with"]}))
                    .map(|v| v["record"].clone()),
                320,
            ),
        );
        note(
            t,
            &format!("{label}: mcp scene of it"),
            said(&call(&s, "scene", json!({"about": old_id})), 700),
        );
        // The real tool on the moved record.
        for (what, args) in [
            (
                "set a Place field on it",
                json!({"facts": [{"about": old_id, "set": {"tags": "Haunted"}}], "dry_run": true}),
            ),
            (
                "set an NPC field on it",
                json!({"facts": [{"about": old_id, "set": {"standing": "Trusted"}, "replace": true}], "dry_run": true}),
            ),
            (
                "a new Place of the same name",
                json!({"facts": [{"about": {"new": {"model": "place", "name": "The Horse-Headed Man"}}, "set": {"status": "x"}}], "dry_run": true}),
            ),
            (
                "a new NPC of the same name",
                json!({"facts": [{"about": {"new": {"model": "npc", "name": "The Horse-Headed Man"}}, "set": {"standing": "Trusted"}}], "dry_run": true}),
            ),
        ] {
            note(
                t,
                &format!("{label}: remember, {what} (dry run)"),
                said(&call_mut(&mut s, "remember", args), 300),
            );
        }
        note(
            t,
            &format!("{label}: remember list + history"),
            said(
                &call_mut(&mut s, "remember", json!({"list": true, "history": true})),
                900,
            ),
        );
    }
}

// ---------------------------------------------------------------------------
// 5. A second layer with remembered facts on the record under the old kind.
// ---------------------------------------------------------------------------

#[test]
fn k5_another_layer_holds_facts_under_the_old_kind() {
    let t = "k5";
    let (base, _) = head().clone();
    let a = npc(1);
    // Bo knows Alder as an NPC: a new standing (stands in for the base's) and one more tie.
    let bo = remembered_layer(
        "kept-k5-bo",
        "Bo",
        &[&base],
        &[
            json!({"facts": [{"about": a, "set": {"standing": "Shunned"}, "replace": true, "note": "Bo saw him turned away"}]}),
            json!({"facts": [{"about": a, "set": {"tie_with": "Ysolde", "tie_kind": "Friend"}, "note": "Bo saw them talk"}]}),
        ],
    );
    for hide in [false, true] {
        let ann = journal_layer(
            &format!("kept-k5-ann-{hide}"),
            "Ann",
            &[&base],
            &alder_journal(3, hide),
        )
        .expect("Ann's layer");
        for (order, dirs) in [
            (
                "base, Bo (NPC facts), Ann (reclassifies)",
                vec![base.as_path(), bo.as_path(), ann.as_path()],
            ),
            (
                "base, Ann (reclassifies), Bo (NPC facts)",
                vec![base.as_path(), ann.as_path(), bo.as_path()],
            ),
        ] {
            let label = format!(
                "{order}{}",
                if hide {
                    ", Ann hides the base tiles"
                } else {
                    ""
                }
            );
            let r = Readers::open(&dirs);
            note(
                t,
                &format!("{label}: entry rows per layer"),
                format!(
                    "{:?}",
                    dirs.iter()
                        .map(|d| files(d, "resources_")
                            .map(|f| r
                                .bare
                                .rows(&format!(
                                    "SELECT graph_id FROM {f} WHERE resource_id = '{a}'"
                                ))
                                .iter()
                                .map(|g| model_name(g).to_string())
                                .collect::<Vec<_>>()
                                .join("+"))
                            .unwrap_or_default())
                        .collect::<Vec<_>>()
                ),
            );
            note(
                t,
                &format!("{label}: Alder's model (duck / compiler-sql / mcp get)"),
                format!("{:?}", r.kind(&a)),
            );
            // THE ORDER DECIDES: whichever layer is on top restates the entry row.
            let top = if order.ends_with("Ann (reclassifies)") {
                "Place"
            } else {
                "NPC"
            };
            assert_eq!(r.kind(&a), (top.into(), top.into(), top.into()), "{label}");
            // Bo's facts under the old kind are in the stack in every case:
            // Ann's empty tiles sit under the BASE's tile ids, not Bo's.
            assert!(
                r.ids(N, is("standing", SHUNNED)).0.unwrap().contains(&a)
                    && r.ids(N, links("tie_with", &npc(4))).0.unwrap() == vec![a.clone()],
                "{label}"
            );
            // PROVENANCE: only the facts of the top row's kind are listed, and
            // nothing says another layer holds facts under another kind.
            let got = r.mcp("get", json!({"id": a})).unwrap();
            let (other, other_kind) = if top == "Place" {
                ("Bo@", "NPC")
            } else {
                ("Ann@", "Place")
            };
            assert!(
                !got["remembered"].to_string().contains(other)
                    && got.get("not_shown").is_none()
                    && !got["record"].to_string().contains(other_kind),
                "{label}: {got}"
            );
            note(t, &format!("{label}: counts"), r.counts());
            note(t, &format!("{label}: Alder's tiles (duck)"), r.tiles(&a));
            r.both(
                t,
                &format!("{label}: NPC standing is Shunned"),
                N,
                is("standing", SHUNNED),
            );
            r.both(
                t,
                &format!("{label}: NPC standing is Trusted"),
                N,
                is("standing", TRUSTED),
            );
            r.both(
                t,
                &format!("{label}: NPC tie_with -> Ysolde"),
                N,
                links("tie_with", &npc(4)),
            );
            r.both(t, &format!("{label}: Place has a status"), P, has("status"));
            note(
                t,
                &format!("{label}: mcp get Alder"),
                said(&r.mcp("get", json!({"id": a})), 1500),
            );
            note(
                t,
                &format!("{label}: mcp scene Alder"),
                said(&r.mcp("scene", json!({"about": a})), 1500),
            );
            note(
                t,
                &format!("{label}: mcp find Alder"),
                said(
                    &r.mcp("find", json!({"name": "Brother Alder"}))
                        .map(|v| v["candidates"].clone()),
                    400,
                ),
            );
            note(
                t,
                &format!("{label}: mcp overview source"),
                said(
                    &r.mcp("overview", json!({})).map(|v| v["source"].clone()),
                    900,
                ),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 6. The tier.
// ---------------------------------------------------------------------------

/// The structured world under a tier that excludes one model.
fn tiered_world(tag: &str, exclude: &str) -> PathBuf {
    let gs: Vec<StaticGraph> = [N, P].iter().map(|g| base_graph(g)).collect();
    let tier = TierFilter {
        name: format!("no-{}", model_name(exclude)),
        exclude_models: HashSet::from([exclude.to_string()]),
        ..Default::default()
    };
    let records: Vec<(&str, Vec<Value>)> = resources()
        .into_iter()
        .map(|(slug, rs)| (if slug == "npc" { N } else { P }, rs))
        .collect();
    emit(
        tag,
        &gs.iter().collect::<Vec<_>>(),
        records,
        ComposeMode::Edit,
        Some(&tier),
    )
}

#[test]
fn k6_the_tier_and_a_kind_that_differs_by_layer() {
    let t = "k6";
    let (base, base_graphs) = head().clone();
    let over = reclassify("k6-over", ComposeMode::Contribute, false);
    let hidden = reclassify("k6-over-hide", ComposeMode::Contribute, true);
    let (a, h) = (npc(1), place(1));
    for exclude in [N, P] {
        let tiered = tiered_world(&format!("k6-tier-{}", model_name(exclude)), exclude);
        // The record the overlay moves OUT of the excluded model, and the one it moves INTO it.
        let (out_id, in_id) = if exclude == N {
            (a.clone(), h.clone())
        } else {
            (h.clone(), a.clone())
        };
        for (stack, dirs) in [
            (
                "full base under the tiered head, no overlay",
                vec![base.as_path(), tiered.as_path()],
            ),
            (
                "full base, tiered head, overlay",
                vec![base.as_path(), tiered.as_path(), over.as_path()],
            ),
            (
                "full base, tiered head, overlay with empty tiles",
                vec![base.as_path(), tiered.as_path(), hidden.as_path()],
            ),
            (
                "tiered head alone under the overlay",
                vec![tiered.as_path(), over.as_path()],
            ),
        ] {
            let label = format!("{} excluded; {stack}", model_name(exclude));
            let duck = match DuckReader::open_layers(&dirs) {
                Ok(d) => d,
                Err(e) => {
                    note(t, &format!("{label}: opens"), format!("REFUSED {e}"));
                    continue;
                }
            };
            let s = session(
                dirs.iter().map(|d| d.to_path_buf()).collect(),
                vec![base_graphs.clone()],
            )
            .expect("session");
            for (which, id) in [
                ("moved OUT of the excluded model", &out_id),
                ("moved INTO the excluded model", &in_id),
            ] {
                let name = if *id == a {
                    "Brother Alder"
                } else {
                    "Hollowmere"
                };
                let w = format!("{label}: {name}, {which}");
                note(
                    t,
                    &format!("{w}: duck entry row"),
                    format!(
                        "{:?}",
                        duck.resource_entries(std::slice::from_ref(id))
                            .unwrap()
                            .get(id)
                            .map(|e| model_name(&e.0).to_string())
                    ),
                );
                note(
                    t,
                    &format!("{w}: duck resource_tiles"),
                    duck.resource_tiles(id)
                        .map(|ts| format!("{} tiles", ts.len()))
                        .unwrap_or_else(|e| {
                            format!(
                                "REFUSED {}",
                                e.to_string().chars().take(110).collect::<String>()
                            )
                        }),
                );
                note(
                    t,
                    &format!("{w}: mcp get"),
                    said(&call(&s, "get", json!({"id": id})), 330),
                );
                note(
                    t,
                    &format!("{w}: mcp find by name"),
                    said(
                        &call(&s, "find", json!({"name": name})).map(|v| v["candidates"].clone()),
                        260,
                    ),
                );
                note(
                    t,
                    &format!("{w}: mcp scene"),
                    said(&call(&s, "scene", json!({"about": id})), 420),
                );
            }
            let visible = if exclude == N { P } else { N };
            let g = base_graph(visible);
            let query = Query {
                model: visible.into(),
                r#where: None,
                measures: vec![Measure::SelectIds],
                limit: None,
            };
            note(
                t,
                &format!(
                    "{label}: duck all records of {} (the visible model)",
                    model_name(visible)
                ),
                duck.resolve_ids(&query, &g, &default_registry())
                    .map(|i| names(&i))
                    .unwrap_or_else(|e| format!("REFUSED {e}")),
            );
            note(
                t,
                &format!(
                    "{label}: mcp query {} (the visible model)",
                    model_name(visible)
                ),
                said(
                    &call(
                        &s,
                        "query",
                        json!({"model": model_name(visible).to_lowercase()}),
                    )
                    .map(|v| json!({"count": v["count"], "results": v["results"]})),
                    520,
                ),
            );
            note(
                t,
                &format!(
                    "{label}: mcp query {} (the excluded model)",
                    model_name(exclude)
                ),
                said(
                    &call(
                        &s,
                        "query",
                        json!({"model": model_name(exclude).to_lowercase()}),
                    ),
                    200,
                ),
            );
            if stack == "full base, tiered head, overlay" {
                // What the spike found here (2026-12-03, before the rule):
                // OUT of the excluded model, `get` refused while `find`, `scene`
                // and `query` NAMED the record; INTO it, `get` refused and
                // `find` empty while `query` on the published model still
                // listed it. Since the tier's cut by values
                // (`docs/design/tier-cut-by-values.md`; the `t1`…`t6` tests
                // below pin it path by path) every path gives ONE answer: the
                // record is what the layers file under the model the caller
                // reads. OUT: the overlay's filing, by every path.
                let name = if out_id == a {
                    "Brother Alder"
                } else {
                    "Hollowmere"
                };
                let shown = model_name(visible);
                assert_eq!(
                    call(&s, "get", json!({"id": out_id})).unwrap()["model"],
                    shown
                );
                assert_eq!(
                    call(&s, "find", json!({"name": name})).unwrap()["candidates"][0]["id"],
                    out_id.as_str()
                );
                let listed = call(
                    &s,
                    "query",
                    json!({"model": model_name(visible).to_lowercase()}),
                )
                .unwrap()["results"]
                    .to_string();
                assert!(listed.contains(&out_id), "{listed}");
                // INTO: the base's record, by every path, as if the overlay had
                // not touched it.
                let name = if in_id == a {
                    "Brother Alder"
                } else {
                    "Hollowmere"
                };
                assert_eq!(
                    call(&s, "get", json!({"id": in_id})).unwrap()["model"],
                    shown
                );
                assert_eq!(
                    call(&s, "find", json!({"name": name})).unwrap()["candidates"][0]["id"],
                    in_id.as_str()
                );
                assert!(listed.contains(&in_id), "{listed}");
                // No VALUE of the excluded model comes out by text: a posting
                // is found only under the model its own layer filed the record
                // as. (Hollowmere's base status, with Place excluded.)
                if exclude == P {
                    let by_text =
                        call(&s, "query", json!({"model": "npc", "text": "burned"})).unwrap();
                    note(t, &format!("{label}: mcp query npc for the text 'burned' (Hollowmere's base Place status)"), by_text["count"].to_string());
                    assert_eq!(by_text["count"], 0);
                }
            }
            note(
                t,
                &format!("{label}: duck composed counts"),
                format!(
                    "{:?}",
                    duck.composed_model_counts().unwrap().map(|m| m
                        .iter()
                        .map(|(k, v)| format!("{}={v}", model_name(k)))
                        .collect::<std::collections::BTreeSet<_>>())
                ),
            );
            // Links across the cut: Marta (NPC) lives at Hollowmere (Place) and is tied to Alder (NPC).
            let mut cited_home = duck.cited_by(&node(N, HOME, 1), &h).unwrap();
            cited_home.sort();
            let mut cited_tie = duck.cited_by(&node(N, TIES, 1), &a).unwrap();
            cited_tie.sort();
            note(
                t,
                &format!("{label}: duck cited_by home -> Hollowmere / tie_with -> Alder"),
                format!("{} / {}", names(&cited_home), names(&cited_tie)),
            );
            if exclude == P {
                let m = call(&s, "get", json!({"id": npc(2)})).unwrap();
                note(
                    t,
                    &format!("{label}: mcp get Marta (her home is Hollowmere, her tie is Alder)"),
                    short(&m["record"], 400),
                );
                // A link to a record SOME layer files under the excluded model is cut.
                assert_eq!(
                    m["record"]["ties"][0].get("tie_with").is_some(),
                    stack.contains("no overlay"),
                    "{label}: {m}"
                );
                note(t, &format!("{label}: mcp query npc tie_with -> Alder"), said(&call(&s, "query", json!({"model": "npc", "where": {"has_link": {"path": "tie_with", "target": a}}})).map(|v| json!({"count": v["count"], "results": v["results"]})), 300));
            } else {
                note(
                    t,
                    &format!("{label}: mcp scene Hollowmere (who lives there is an NPC matter)"),
                    said(&call(&s, "scene", json!({"about": h})), 500),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 7. Round trip: forget the reclassification.
// ---------------------------------------------------------------------------

#[test]
fn k7_forgetting_the_reclassification_brings_the_base_record_back() {
    let t = "k7";
    let (base, base_graphs) = head().clone();
    let a = npc(1);
    let plain = session(vec![base.clone()], vec![base_graphs.clone()]).unwrap();
    let asked = |s: &Session| {
        json!({
            "get": call(s, "get", json!({"id": a})).map(|v| json!({"model": v["model"], "record": v["record"]})).unwrap_or_else(|e| json!(e)),
            "npc": call(s, "query", json!({"model": "npc"})).map(|v| json!({"count": v["count"], "results": v["results"]})).unwrap_or_else(|e| json!(e)),
            "place": call(s, "query", json!({"model": "place"})).map(|v| json!({"count": v["count"], "results": v["results"]})).unwrap_or_else(|e| json!(e)),
            "trusted": call(s, "query", json!({"model": "npc", "where": {"concept": {"path": "standing", "value": concept(TRUSTED)}}})).map(|v| v["count"].clone()).unwrap_or_else(|e| json!(e)),
            "marta": call(s, "get", json!({"id": npc(2)})).map(|v| v["record"].clone()).unwrap_or_else(|e| json!(e)),
        })
    };
    let before = asked(&plain);
    note(t, "base alone", short(&before, 900));
    let dir = fixture::scratch("kept-k7").join("memory");
    write_journal(&dir, &alder_journal(4, true));
    let mut s = session(vec![base.clone()], vec![base_graphs.clone()]).unwrap();
    s.attach_memory(&dir, None).expect("the journal replays");
    let during = asked(&s);
    note(
        t,
        "journal route, reclassified with the base tiles hidden",
        short(&during, 900),
    );
    let listed = call_mut(&mut s, "remember", json!({"list": true})).expect("list");
    note(t, "remember list", short(&listed, 900));
    let mine: Vec<String> = s
        .memory
        .as_ref()
        .unwrap()
        .facts()
        .iter()
        .map(|f| f.tile_id.clone())
        .collect();
    note(
        t,
        "facts the layer holds / of them listed by the tool",
        format!(
            "{} / {}",
            mine.len(),
            listed["facts"].as_array().map(|f| f.len()).unwrap_or(0)
        ),
    );
    // First only the stand-ins: the old kind's values come back while the record is still a Place.
    let stand_ins: Vec<String> = alder_base_tiles()
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    let half = call_mut(
        &mut s,
        "remember",
        json!({"forget": stand_ins, "because": "the old values should show"}),
    );
    note(
        t,
        "forget the empty stand-ins (the real tool)",
        said(&half, 300),
    );
    note(t, "…then", short(&asked(&s), 700));
    let rest: Vec<String> = s
        .memory
        .as_ref()
        .unwrap()
        .facts()
        .iter()
        .map(|f| f.tile_id.clone())
        .collect();
    let all = call_mut(
        &mut s,
        "remember",
        json!({"forget": rest, "because": "he was a man after all"}),
    );
    note(
        t,
        "forget everything else of the layer (the real tool)",
        said(&all, 300),
    );
    let after = asked(&s);
    note(t, "after the forget", short(&after, 900));
    note(
        t,
        "the base record is back whole (get, both model listings, a concept query, the link to it)",
        after == before,
    );
    assert_ne!(during, before);
    assert_eq!(after, before);
    note(
        t,
        "the owner's history",
        said(
            &call_mut(&mut s, "remember", json!({"list": true, "history": true}))
                .map(|v| v["retracted"].clone()),
            700,
        ),
    );
    note(
        t,
        "get with history",
        said(&call(&s, "get", json!({"id": a, "history": true})), 500),
    );
}

// ---------------------------------------------------------------------------
// 8. alizarin's own resource-layer composition.
// ---------------------------------------------------------------------------

#[test]
fn k8_alizarin_composes_two_kinds_of_one_id() {
    use alizarin_core::graph::{compose_resource_across_layers, LayeredGraph, StaticResource};
    let t = "k8";
    let a = npc(1);
    let base_alder: Value = resources()
        .into_iter()
        .find(|(slug, _)| *slug == "npc")
        .unwrap()
        .1
        .into_iter()
        .find(|r| r["resourceinstance"]["resourceinstanceid"] == a.as_str())
        .unwrap();
    let parse = |v: &Value| serde_json::from_value::<StaticResource>(v.clone()).expect("resource");
    let (npc_graph, place_graph) = (base_graph(N), base_graph(P));
    let layered_np = LayeredGraph::new(Arc::new(base_graph(N)), vec![Arc::new(base_graph(P))]);
    for hide in [false, true] {
        let over = alder_as_place(1, hide);
        for (order, layers) in [
            (
                "overlay (Place) on top",
                vec![parse(&over), parse(&base_alder)],
            ),
            ("base (NPC) on top", vec![parse(&base_alder), parse(&over)]),
        ] {
            let label = format!(
                "{order}{}",
                if hide {
                    ", with empty tiles under the base tile ids"
                } else {
                    ""
                }
            );
            let show = |r: Result<(StaticResource, Vec<String>), String>| match r {
                Err(e) => format!("REFUSED {e}"),
                Ok((res, warnings)) => {
                    // The topmost layer's header, whatever graph is handed in;
                    // every tile of both kinds; no word about the kind.
                    assert_eq!(
                        res.resourceinstance.graph_id,
                        if order.starts_with("overlay") { P } else { N }
                    );
                    assert!(
                        !warnings.iter().any(|w| w.to_lowercase().contains("graph")),
                        "{warnings:?}"
                    );
                    let tiles = res.tiles.unwrap_or_default();
                    assert_eq!(tiles.len(), 9);
                    let mut by: BTreeMap<String, (usize, usize)> = BTreeMap::new();
                    for x in &tiles {
                        let e = by.entry(group_name(&x.nodegroup_id)).or_default();
                        e.0 += 1;
                        e.1 += x.data.is_empty() as usize;
                    }
                    format!(
                        "graph {} ; tiles {:?} ; warnings {:?}",
                        model_name(&res.resourceinstance.graph_id),
                        by,
                        warnings
                            .iter()
                            .map(|w| w.chars().take(110).collect::<String>())
                            .collect::<Vec<_>>()
                    )
                }
            };
            note(
                t,
                &format!("{label}: compose_resource_across_layers with the NPC graph"),
                show(compose_resource_across_layers(
                    layers.clone(),
                    &npc_graph,
                    false,
                )),
            );
            note(
                t,
                &format!("{label}: … with the Place graph"),
                show(compose_resource_across_layers(
                    layers.clone(),
                    &place_graph,
                    false,
                )),
            );
            note(
                t,
                &format!("{label}: … with LayeredGraph(NPC, [Place]), strict"),
                show(compose_resource_across_layers(
                    layers.clone(),
                    &layered_np,
                    true,
                )),
            );
        }
    }
    note(
        t,
        "LayeredGraph(NPC, [Place]): its graph id / has NPC.standing / has Place.status",
        {
            use alizarin_core::graph::GraphLookup;
            format!(
                "{} / {} / {}",
                model_name(layered_np.graph_id()),
                layered_np
                    .get_nodegroup_by_id(&group(N, STANDING))
                    .is_some(),
                layered_np.get_nodegroup_by_id(&group(P, STATUS)).is_some()
            )
        },
    );
    // Rós Madair's own free function over the two directories.
    let (base, _) = head().clone();
    let over = reclassify("k8-over", ComposeMode::Contribute, false);
    for (which, g) in [
        (
            "LayeredGraph(NPC)",
            LayeredGraph::new(Arc::new(base_graph(N)), vec![]),
        ),
        (
            "LayeredGraph(Place)",
            LayeredGraph::new(Arc::new(base_graph(P)), vec![]),
        ),
        (
            "LayeredGraph(NPC, [Place])",
            LayeredGraph::new(Arc::new(base_graph(N)), vec![Arc::new(base_graph(P))]),
        ),
    ] {
        let tree = ros_madair_duck::hydrate_layers(
            &[base.as_path(), over.as_path()],
            &a,
            &g,
            &["en"],
            None,
            &alizarin_core::FunctionsRegistry::default(),
        );
        note(
            t,
            &format!("hydrate_layers(base, overlay) with {which}"),
            tree.map(|v| short(&v, 420)).unwrap_or_else(|e| {
                format!(
                    "ERROR {}",
                    e.to_string().chars().take(200).collect::<String>()
                )
            }),
        );
    }
}

// ---------------------------------------------------------------------------
// 9. PROTOTYPE, test-only SQL: the rule a reader would need.
// ---------------------------------------------------------------------------

/// "A row a layer filed under model M is not shown for a record whose composed
/// entry row names another model." Built here from the layers' per-model file
/// names and the entry tables alone (`source`, `Bare::open_with`), then the
/// compiler's unchanged views and SQL on top. No reader does this today.
#[test]
fn k9_prototype_rows_filed_under_another_kind_are_not_shown() {
    let t = "k9";
    let (base, _) = head().clone();
    let (a, h) = (npc(1), place(1));
    // The PLAIN overlay: three Place tiles and an entry row. No empty tiles.
    let over = reclassify("k9-over", ComposeMode::Contribute, false);
    let bare = Bare::open_with(&[&base, &over], true);
    let (ng, pg) = (base_graph(N), base_graph(P));
    let ask = |b: &Bare, g: &StaticGraph, cond: Option<Expr>| -> Vec<String> {
        b.ids(g, &[&ng, &pg], cond)
            .unwrap()
            .iter()
            .map(|i| name_of(i))
            .collect()
    };
    let seen: Vec<(&str, Vec<String>)> = vec![
        ("all records of NPC", ask(&bare, &ng, None)),
        ("all records of Place", ask(&bare, &pg, None)),
        ("NPC has a standing", ask(&bare, &ng, has("standing"))),
        (
            "NPC standing is Trusted",
            ask(&bare, &ng, is("standing", TRUSTED)),
        ),
        (
            "NPC tie_since in 0700..0900",
            ask(&bare, &ng, since(&ng, "0700", "0900")),
        ),
        (
            "NPC tie_with -> Marta",
            ask(&bare, &ng, links("tie_with", &npc(2))),
        ),
        (
            "NPC tie_with -> Alder (a base link TO the record)",
            ask(&bare, &ng, links("tie_with", &a)),
        ),
        ("NPC home -> Hollowmere", ask(&bare, &ng, links("home", &h))),
        (
            "Place kind is Village",
            ask(&bare, &pg, is("kind", VILLAGE)),
        ),
        ("Place kind is Ruin", ask(&bare, &pg, is("kind", RUIN))),
        ("Place has a status", ask(&bare, &pg, has("status"))),
        (
            "Place bbox on Hollowmere's polygon",
            ask(&bare, &pg, hollowmere_box(false)),
        ),
        (
            "Place grid_box on Hollowmere's polygon",
            ask(&bare, &pg, hollowmere_box(true)),
        ),
    ];
    for (what, who) in &seen {
        note(
            t,
            &format!("base + plain contributing overlay, prototype rule: {what}"),
            format!("{who:?}"),
        );
    }
    let answer = |what: &str| seen.iter().find(|(w, _)| *w == what).unwrap().1.clone();
    assert_eq!(
        answer("all records of NPC"),
        ["Marta", "Hroth", "Ysolde", "Hollowmere"]
    );
    assert_eq!(
        answer("all records of Place"),
        ["Alder", "Marrow Ford", "Cael Tower"]
    );
    assert_eq!(answer("NPC has a standing"), ["Hroth", "Hollowmere"]);
    for gone in [
        "NPC standing is Trusted",
        "NPC tie_since in 0700..0900",
        "NPC tie_with -> Marta",
        "Place kind is Village",
        "Place bbox on Hollowmere's polygon",
        "Place grid_box on Hollowmere's polygon",
    ] {
        assert!(answer(gone).is_empty(), "{gone}: {:?}", answer(gone));
    }
    assert_eq!(
        answer("NPC tie_with -> Alder (a base link TO the record)"),
        ["Marta"]
    );
    assert_eq!(
        answer("NPC home -> Hollowmere"),
        ["Marta"],
        "Marta's link to Hollowmere stays; Alder's own is gone with his old kind"
    );
    assert_eq!(answer("Place kind is Ruin"), ["Alder"]);
    assert_eq!(answer("Place has a status"), ["Alder", "Marrow Ford"]);
    note(
        t,
        "prototype rule: rows left for Alder under NPC's groups / Hollowmere under Place's",
        format!(
            "{} / {}",
            bare.count(
                "tiles",
                &format!("resource_id = '{a}' AND nodegroup_id LIKE 'c1%'")
            ),
            bare.count(
                "tiles",
                &format!("resource_id = '{h}' AND nodegroup_id LIKE 'c2%'")
            )
        ),
    );
    assert_eq!(bare.count("grid", &format!("resource_id = '{h}'")), 0);
    // Without the overlay the same connection shows the base whole: nothing
    // was removed, so undoing is dropping the overlay's entry row.
    let alone = Bare::open_with(&[&base], true);
    assert_eq!(
        ask(&alone, &ng, None),
        ["Alder", "Marta", "Hroth", "Ysolde"]
    );
    assert_eq!(ask(&alone, &pg, hollowmere_box(true)), ["Hollowmere"]);

    // Another layer's facts under the old kind, both orders: the record is
    // whole under whichever kind the TOP entry row names, and the other
    // layer's facts are not shown. The order still decides.
    let bo = remembered_layer(
        "kept-k9-bo",
        "Bo",
        &[&base],
        &[json!({"facts": [{"about": a, "set": {"standing": "Shunned"}, "replace": true}]})],
    );
    let ann = journal_layer("kept-k9-ann", "Ann", &[&base], &alder_journal(5, false)).expect("Ann");
    for (order, dirs, kind) in [
        (
            "base, Bo, Ann",
            vec![base.as_path(), bo.as_path(), ann.as_path()],
            "Place",
        ),
        (
            "base, Ann, Bo",
            vec![base.as_path(), ann.as_path(), bo.as_path()],
            "NPC",
        ),
    ] {
        let b = Bare::open_with(&dirs, true);
        let (in_npc, in_place, shunned, status) = (
            ask(&b, &ng, None).contains(&"Alder".to_string()),
            ask(&b, &pg, None).contains(&"Alder".to_string()),
            ask(&b, &ng, is("standing", SHUNNED)).contains(&"Alder".to_string()),
            ask(&b, &pg, has("status")).contains(&"Alder".to_string()),
        );
        note(t, &format!("{order}, prototype rule: Alder among NPC / among Place / NPC standing Shunned finds him / Place status finds him"), format!("{in_npc} / {in_place} / {shunned} / {status}"));
        assert_eq!(
            (in_npc, in_place, shunned, status),
            (
                kind == "NPC",
                kind == "Place",
                kind == "NPC",
                kind == "Place"
            ),
            "{order}"
        );
    }
}

// ---------------------------------------------------------------------------
// 10. The tier, cut by values (`docs/design/tier-cut-by-values.md`).
//
// NOT part of the spike above: these pin the RULE. A record that layers file
// under two models, one of them excluded by a tier, is read by a tiered
// reader as what the layers file under the model it may read, and as nothing
// else, by every read path alike. `TIER|` lines print what was seen.
//
// What these tests show is what a READER DOES over files that are all on its
// disk. In every stack with the full base, the excluded model's values are
// physically present in what the reader was handed; the reader does not show
// them. That is honest UX, not protection. Only the stacks without the full
// base (`tiered head alone`) show absence.
// ---------------------------------------------------------------------------

fn seen(test: &str, what: &str, saw: impl std::fmt::Display) {
    eprintln!("TIER|{test}|{what}|{saw}");
}

/// The structured world under a tier that excludes `models` and `groups`.
fn tiered(tag: &str, models: &[&str], groups: &[String]) -> PathBuf {
    let gs: Vec<StaticGraph> = [N, P].iter().map(|g| base_graph(g)).collect();
    let tier = TierFilter {
        name: "tier".into(),
        exclude_models: models.iter().map(|m| m.to_string()).collect(),
        exclude_nodegroups: groups.iter().cloned().collect(),
        ..Default::default()
    };
    let records: Vec<(&str, Vec<Value>)> = resources()
        .into_iter()
        .map(|(slug, rs)| (if slug == "npc" { N } else { P }, rs))
        .collect();
    emit_with(
        tag,
        &gs.iter().collect::<Vec<_>>(),
        records,
        ComposeMode::Edit,
        Some(&tier),
        true,
    )
}

const NAMES: [&str; 7] = [
    "Brother Alder",
    "Marta",
    "Hroth",
    "Ysolde",
    "Hollowmere",
    "Marrow Ford",
    "Cael Tower",
];

fn every_id() -> Vec<String> {
    (1..=4).map(npc).chain((1..=3).map(place)).collect()
}

/// What no answer to a reader under a tier excluding `model` may contain: a
/// value some layer files under it, the name of a record only it holds, its
/// name as a record's model. (The emitter overlay of `reclassify` files Brother
/// Alder as a Place with a status and a kind, and Hollowmere as an NPC with a
/// standing; a memory layer of `bo_and_ann` adds the words of its notes.)
fn withheld_words(model: &str) -> Vec<&'static str> {
    if model == N {
        vec![
            "Trusted",
            "Shunned",
            "Friend",
            "Rival",
            "0800",
            "Marta",
            "Hroth",
            "Ysolde",
            "brother-alder",
            "\"model\":\"NPC\"",
            "turned away",
            "saw them talk",
            "Bo@",
        ]
    } else {
        vec![
            "Burned",
            "Open",
            "Village",
            "Damp",
            "Fortified",
            "Marrow Ford",
            "Cael Tower",
            "painted sign",
            "Ruin",
            "10.2",
            "\"hollowmere\"",
            "\"model\":\"Place\"",
            "Ann@",
        ]
    }
}

/// Every record-shaped answer the tools give a caller, as text: `get`,
/// `scene` (both with and without history), `find` by every name, the
/// listing and the count of the model the caller may read, and a text search
/// for words of each side.
fn sweep(s: &Session, visible: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut ask = |tool: &str, args: Value| {
        let text = match call(s, tool, args.clone()) {
            Ok(mut v) => {
                // The layer list differs between the stacks compared, and the
                // size of an answer with the length of a label.
                if let Some(o) = v.as_object_mut() {
                    o.remove("source");
                    o.remove("budget");
                }
                v.to_string()
            }
            Err(e) => format!("REFUSED {e}"),
        };
        out.push((format!("{tool} {args}"), text));
    };
    for id in every_id() {
        ask("get", json!({"id": id}));
        ask("get", json!({"id": id, "history": true}));
        ask("scene", json!({"about": id}));
        ask("scene", json!({"about": id, "history": true}));
    }
    for name in NAMES {
        ask("find", json!({"name": name}));
        ask("scene", json!({"about": name}));
    }
    let model = model_name(visible).to_lowercase();
    ask("query", json!({"model": model}));
    ask("query", json!({"model": model, "count_only": true}));
    for word in [
        "burned",
        "painted",
        "sign",
        "alder",
        "hollowmere",
        "marta",
        "open",
    ] {
        ask("query", json!({"model": model, "text": word}));
        ask("find", json!({"name": word}));
    }
    ask("overview", json!({}));
    out
}

/// No answer of `sweep` holds a withheld word. `overview` is checked for the
/// names and free text only: it lists the vocabulary, which a full base holds
/// whole (not this fault; see the note's "not covered").
fn no_withheld_word(label: &str, answers: &[(String, String)], excluded: &str) {
    let vocabulary = [
        "Trusted",
        "Shunned",
        "Friend",
        "Rival",
        "Village",
        "Damp",
        "Fortified",
        "Ruin",
        "Open",
    ];
    for (asked, text) in answers {
        for word in withheld_words(excluded) {
            if asked.starts_with("overview") && vocabulary.contains(&word) {
                continue;
            }
            // What the caller itself sent is not a disclosure.
            if asked.to_lowercase().contains(&word.to_lowercase()) {
                continue;
            }
            assert!(
                !text.contains(word),
                "{label}: '{word}' in the answer to {asked}: {text}"
            );
        }
    }
}

/// One record as every read path sees it, for a reader that may read
/// `visible`: `Some((model, name))` when all of them show it so, `None` when
/// none of them shows it. Panics where they disagree.
fn one_answer(
    label: &str,
    duck: &DuckReader,
    s: &Session,
    visible: &str,
    id: &str,
) -> Option<(String, String)> {
    let g = base_graph(visible);
    let query = Query {
        model: visible.into(),
        r#where: None,
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let model = model_name(visible).to_string();
    let lower = model.to_lowercase();
    let name = NAMES[every_id().iter().position(|i| i == id).unwrap()];
    let entry = duck
        .resource_entries(&[id.to_string()])
        .unwrap()
        .remove(id)
        .filter(|e| e.0 == visible);
    let get = call(s, "get", json!({"id": id}));
    let scene = call(s, "scene", json!({"about": id})).unwrap();
    let find = call(s, "find", json!({"name": name})).unwrap();
    let listed = call(s, "query", json!({"model": lower})).unwrap();
    let by: Vec<(&str, bool)> = vec![
        ("duck entry row", entry.is_some()),
        (
            "duck all records of the model",
            duck.resolve_ids(&query, &g, &default_registry())
                .unwrap()
                .contains(&id.to_string()),
        ),
        (
            "duck resource_tiles",
            duck.resource_tiles(id).is_ok_and(|t| !t.is_empty()),
        ),
        (
            "mcp get",
            get.as_ref().is_ok_and(|v| v["model"] == model.as_str()),
        ),
        (
            "mcp scene",
            scene["entities"].as_array().is_some_and(|e| {
                e.iter()
                    .any(|x| x["id"] == id && x["model"] == model.as_str())
            }),
        ),
        (
            "mcp find",
            find["candidates"].as_array().is_some_and(|c| {
                c.iter()
                    .any(|x| x["id"] == id && x["model"] == model.as_str())
            }),
        ),
        (
            "mcp query",
            listed["results"]
                .as_array()
                .is_some_and(|r| r.iter().any(|x| x["id"] == id)),
        ),
    ];
    let shown: Vec<&str> = by.iter().filter(|(_, yes)| *yes).map(|(w, _)| *w).collect();
    seen(
        "visibility",
        &format!("{label}: {name}"),
        format!("{shown:?}"),
    );
    assert!(
        shown.is_empty() || shown.len() == by.len(),
        "{label}: the read paths disagree about {name}: shown by {shown:?} of {:?}",
        by.iter().map(|(w, _)| *w).collect::<Vec<_>>()
    );
    // Refused or not found, never answered, when it is not shown; and no
    // tile of it is handed back.
    if shown.is_empty() {
        assert!(get.is_err(), "{label}: get answered for {name}: {get:?}");
        assert!(
            duck.resource_tiles(id)
                .map(|t| t.is_empty())
                .unwrap_or(true),
            "{label}: tiles of {name}"
        );
        return None;
    }
    Some((
        model,
        get.unwrap()["name"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    ))
}

/// The counts every path gives for the model the caller may read.
fn counts_agree(label: &str, duck: &DuckReader, s: &Session, visible: &str, want: usize) {
    let g = base_graph(visible);
    let query = Query {
        model: visible.into(),
        r#where: None,
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let lower = model_name(visible).to_lowercase();
    let composed = duck.composed_model_counts().unwrap().unwrap_or_default();
    let facet = duck
        .facet_counts(&query, &g, &default_registry(), &[FacetSpec::Model])
        .unwrap();
    let overview = call(s, "overview", json!({})).unwrap();
    let in_overview = overview["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == visible)
        .map(|m| m["records"].clone());
    let got = (
        composed.get(visible).copied().unwrap_or(0) as usize,
        duck.count_records(&query, &g, &default_registry()).unwrap(),
        facet.total as usize,
        call(s, "query", json!({"model": lower, "count_only": true})).unwrap()["count"]
            .as_u64()
            .unwrap() as usize,
        call(s, "query", json!({"model": lower})).unwrap()["results"]
            .as_array()
            .map(|r| r.len())
            .unwrap_or(0),
        in_overview.and_then(|n| n.as_u64()).unwrap_or(0) as usize,
    );
    seen("counts", label, format!("composed entry rows / count_records / model facet total / mcp count / mcp listing / overview = {got:?}"));
    assert_eq!(
        got,
        (want, want, want, want, want, want),
        "{label}: the counts of {} disagree",
        model_name(visible)
    );
    // The excluded model is counted nowhere.
    assert!(
        composed.keys().all(|k| k == visible),
        "{label}: {composed:?}"
    );
    assert!(
        overview["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["id"] == visible),
        "{label}: {}",
        overview["models"]
    );
}

/// Open a stack as the two readers a tiered caller has.
fn tiered_readers(dirs: &[&Path]) -> (DuckReader, Session) {
    let (_, base_graphs) = head().clone();
    (
        DuckReader::open_layers(dirs).unwrap_or_else(|e| panic!("the stack does not open: {e}")),
        session(
            dirs.iter().map(|d| d.to_path_buf()).collect(),
            vec![base_graphs],
        )
        .expect("session"),
    )
}

/// The rule, model by model, for the emitter overlay of `reclassify` over a
/// full base under a tiered head: both directions, contributing and edit,
/// with and without the overlay's empty tiles.
#[test]
fn t1_a_tiered_reader_sees_what_is_filed_under_the_model_it_reads_and_nothing_else() {
    let (base, _) = head().clone();
    let (a, h) = (npc(1), place(1));
    for exclude in [N, P] {
        let visible = if exclude == N { P } else { N };
        let head_tier = tiered(&format!("t1-tier-{}", model_name(exclude)), &[exclude], &[]);
        for (mode, hide) in [
            (ComposeMode::Contribute, false),
            (ComposeMode::Contribute, true),
            (ComposeMode::Edit, false),
        ] {
            let over = reclassify(&format!("t1-over-{}-{hide}", mode_name(mode)), mode, hide);
            let label = format!(
                "{} excluded, {} overlay{}",
                model_name(exclude),
                mode_name(mode),
                if hide { " with empty tiles" } else { "" }
            );
            let full = [base.as_path(), head_tier.as_path(), over.as_path()];
            let (duck, s) = tiered_readers(&full);
            assert_eq!(
                duck.split_records().unwrap(),
                2,
                "{label}: Alder and Hollowmere are filed under both models"
            );

            // 1. Every read path agrees on which records there are, and as what.
            let got: Vec<Option<(String, String)>> = every_id()
                .iter()
                .map(|id| one_answer(&label, &duck, &s, visible, id))
                .collect();
            let want: Vec<Option<(String, String)>> = every_id()
                .iter()
                .zip(NAMES)
                .map(|(id, name)| {
                    // A record is there when some layer files it under the model
                    // the caller reads: the base's own records of that model, and
                    // the one the overlay files under it.
                    let base_files_it = if visible == N {
                        id.starts_with("71")
                    } else {
                        id.starts_with("72")
                    };
                    let overlay_files_it = *id == if visible == P { a.clone() } else { h.clone() };
                    (base_files_it || overlay_files_it)
                        .then(|| (model_name(visible).to_string(), name.to_string()))
                })
                .collect();
            assert_eq!(got, want, "{label}");
            counts_agree(&label, &duck, &s, visible, want.iter().flatten().count());

            // 2. No withheld value, name or model label in any answer.
            let answers = sweep(&s, visible);
            no_withheld_word(&label, &answers, exclude);

            // 3. The record moved OUT of the excluded model is what the overlay
            // files under the model the caller reads; the one moved INTO it is
            // what the base says, whole, as if the overlay had not touched it.
            let (out_id, in_id) = if exclude == N { (&a, &h) } else { (&h, &a) };
            let out = call(&s, "get", json!({"id": out_id})).unwrap();
            let into = call(&s, "get", json!({"id": in_id})).unwrap();
            seen(
                "t1",
                &format!("{label}: get, moved OUT"),
                short(&out["record"], 400),
            );
            seen(
                "t1",
                &format!("{label}: get, moved INTO"),
                short(&into["record"], 400),
            );
            if exclude == N {
                assert_eq!(
                    out["record"]["status_group"]["status"], "A painted sign above the inn door",
                    "{label}: {out}"
                );
                assert_eq!(
                    into["record"]["status_group"]["status"], "Burned",
                    "{label}: {into}"
                );
                assert_eq!(
                    into["record"]["geometry_group"]["geometry"],
                    hollowmere_polygon(),
                    "{label}: {into}"
                );
                assert!(!into.to_string().contains("standing"), "{label}: {into}");
            } else {
                assert_eq!(
                    out["record"]["standing_group"]["standing"], "Shunned",
                    "{label}: {out}"
                );
                assert_eq!(into["record"]["standing_group"]["standing"], "Trusted", "{label}: the base's standing, not hidden by a tile the caller cannot read: {into}");
                assert_eq!(
                    into["record"]["ties"].as_array().map(|t| t.len()),
                    Some(2),
                    "{label}: {into}"
                );
            }
            // Its tiles, as duck hands them back: of the model the caller reads only.
            let g = base_graph(visible);
            for id in [out_id, in_id] {
                for t in duck
                    .resource_tiles(id)
                    .unwrap()
                    .iter()
                    .filter(|t| !t.data.is_empty())
                {
                    assert!(
                        g.get_nodegroup_by_id(&t.nodegroup_id).is_some(),
                        "{label}: a tile of {} under {}",
                        name_of(id),
                        group_name(&t.nodegroup_id)
                    );
                }
            }

            // NOT covered, pinned (the note, "Where the rule needed
            // interpretation", 2): the overlay's EMPTY tiles under the base's
            // NPC tile ids are tiles of a record it files as a Place, so they
            // are read: shells with a tile id and a nodegroup id, no value.
            if exclude == N && hide {
                let tiles = duck.resource_tiles(&a).unwrap();
                assert_eq!(
                    (
                        tiles.len(),
                        tiles.iter().filter(|t| t.data.is_empty()).count()
                    ),
                    (9, 6),
                    "{label}"
                );
                assert!(
                    !call(&s, "get", json!({"id": a})).unwrap()["record"]
                        .to_string()
                        .contains("ties"),
                    "{label}: the MCP tools do not show them"
                );
            }

            // 4. Text: a word of a withheld value finds nothing; a word of a
            // value the caller reads finds its record.
            let lower = model_name(visible).to_lowercase();
            let hits = |word: &str| {
                call(&s, "query", json!({"model": lower, "text": word})).unwrap()["count"]
                    .as_u64()
                    .unwrap()
            };
            if exclude == N {
                assert_eq!((hits("painted"), hits("burned")), (1, 1), "{label}");
            } else {
                assert_eq!(
                    (hits("painted"), hits("burned"), hits("sign")),
                    (0, 0, 0),
                    "{label}"
                );
            }

            // 5. Space. Hollowmere's polygon is a Place value of the base.
            let by_place = duck.ids_in_bbox([10.05, 50.02, 10.15, 50.08], 10).unwrap();
            let pin = duck
                .render_summaries(std::slice::from_ref(&h))
                .unwrap()
                .remove(&h)
                .and_then(|r| r.1);
            seen(
                "t1",
                &format!("{label}: in Hollowmere's box / its pin"),
                format!("{} / {pin:?}", names(&by_place)),
            );
            if exclude == N {
                for grid in [false, true] {
                    let q = Query {
                        model: P.into(),
                        r#where: hollowmere_box(grid),
                        measures: vec![Measure::SelectIds],
                        limit: None,
                    };
                    assert_eq!(
                        duck.resolve_ids(&q, &g, &default_registry()).unwrap(),
                        std::slice::from_ref(&h),
                        "{label}: grid {grid}"
                    );
                }
                assert_eq!(by_place, std::slice::from_ref(&h), "{label}");
                assert!(pin.is_some(), "{label}: the base's pin");
            } else {
                assert!(
                    by_place.is_empty(),
                    "{label}: found by a polygon the caller cannot read: {by_place:?}"
                );
                assert_eq!(
                    pin, None,
                    "{label}: a pin made from a polygon the caller cannot read"
                );
            }

            // 6. The same answers as over the tiered head ALONE, where what the
            // tier excludes is absent from the files: the full base under it
            // changes nothing a caller is told.
            let alone = [head_tier.as_path(), over.as_path()];
            let (_, s_alone) = tiered_readers(&alone);
            let absent = sweep(&s_alone, visible);
            for ((asked, with_base), (_, without)) in answers.iter().zip(&absent) {
                // (The tiered head carries the vocabulary its own fields use,
                // so a term reads the same in both stacks.)
                // And for the wording of a refusal by id: a record only the
                // excluded model holds is "denied: model … (excluded model)"
                // where the full base holds it, and "no record with id" where
                // no layer does. (As before this rule, and for every stack: a
                // caller who already has the id learns that it is on file.)
                if with_base.starts_with("REFUSED") && without.starts_with("REFUSED") {
                    assert!(
                        with_base.contains("excluded model") || with_base == without,
                        "{label}: {asked}: {with_base}"
                    );
                    continue;
                }
                // And for the list of vocabularies in `overview`: a full base
                // holds the whole vocabulary, the excluded model's pick-lists
                // with it (NOT this rule's doing; the note's "not covered").
                if asked.starts_with("overview") {
                    let part = |t: &str| {
                        serde_json::from_str::<Value>(t)
                            .map(|v| json!([v["models"], v["relationships"]]))
                            .unwrap()
                    };
                    assert_eq!(part(with_base), part(without), "{label}: {asked}");
                    continue;
                }
                let denied = format!(
                    r#""reason":"denied: model '{exclude}' is out of scope for this tier (excluded model)","status":"denied""#
                );
                assert_eq!(
                    with_base.replace(&denied, r#""status":"unmatched""#),
                    *without,
                    "{label}: {asked} differs with the full base under the tier"
                );
            }
        }
    }
}

/// Links (PROVISIONAL, the conservative reading): a link whose target ANY
/// layer files under an excluded model is not shown, also when another layer
/// files that target under a model the caller reads.
#[test]
fn t2_a_link_to_a_record_some_layer_files_under_an_excluded_model_is_cut() {
    let (base, _) = head().clone();
    let (a, h) = (npc(1), place(1));
    let head_tier = tiered("t2-tier", &[P], &[]);
    let over = reclassify("t2-over", ComposeMode::Contribute, false);
    let (duck, s) = tiered_readers(&[base.as_path(), head_tier.as_path(), over.as_path()]);
    // Marta (NPC) lives at Hollowmere and is tied to Alder. Hollowmere is
    // shown (the overlay files it as an NPC) and so is Alder (the base's NPC).
    assert!(call(&s, "get", json!({"id": h})).is_ok() && call(&s, "get", json!({"id": a})).is_ok());
    let marta = call(&s, "get", json!({"id": npc(2)})).unwrap();
    seen("t2", "Marta", short(&marta["record"], 300));
    assert!(
        marta["record"].get("home_group").is_none() && marta["record"].get("home").is_none(),
        "her home is a link to a record the base files as a Place: {marta}"
    );
    assert!(
        marta["record"]["ties"][0].get("tie_with").is_none(),
        "PROVISIONAL: her tie to Alder goes because the overlay files him as a Place: {marta}"
    );
    assert_eq!(
        marta["record"]["ties"][0]["tie_kind"], "Friend",
        "the rest of the tie stays: {marta}"
    );
    for (node, target) in [(node(N, HOME, 1), &h), (node(N, TIES, 1), &a)] {
        assert!(duck.cited_by(&node, target).unwrap().is_empty());
    }
    for (path, target) in [("home", &h), ("tie_with", &a)] {
        let q = call(
            &s,
            "query",
            json!({"model": "npc", "where": {"has_link": {"path": path, "target": target}}}),
        )
        .unwrap();
        assert_eq!(q["count"], 0, "{path}: {q}");
    }
    // Who links to Hollowmere: nobody the caller is told of. (Alder's scene
    // names Marta through his OWN tie to her, an NPC value the caller reads.)
    let scene = call(&s, "scene", json!({"about": h})).unwrap().to_string();
    assert!(
        !scene.contains("Marta") && !scene.contains("Brother Alder"),
        "who links to it: {scene}"
    );
    assert_eq!(
        duck.withheld_link_targets(&[a.clone(), h.clone(), npc(2)])
            .unwrap(),
        HashSet::from([a.clone(), h.clone()])
    );

    // The same for a REMEMBERED link, in the record and in what is said of
    // the fact: another agent's layer (written over the full base) says
    // Ysolde lives at Hollowmere and is tied to Brother Alder.
    let bo = remembered_layer(
        "t2-bo",
        "Bo",
        &[&base],
        &[
            json!({"facts": [{"about": npc(4), "set": {"home": h}, "note": "Bo saw her door"}]}),
            json!({"facts": [{"about": npc(4), "set": {"tie_with": a, "tie_kind": "Rival"}, "note": "Bo saw them quarrel"}]}),
        ],
    );
    let (_, s) = tiered_readers(&[
        base.as_path(),
        head_tier.as_path(),
        over.as_path(),
        bo.as_path(),
    ]);
    for args in [
        json!({"id": npc(4)}),
        json!({"id": npc(4), "history": true}),
    ] {
        let mut ysolde = call(&s, "get", args).unwrap();
        ysolde.as_object_mut().unwrap().remove("source");
        seen("t2", "Ysolde, with Bo's layer", short(&ysolde, 700));
        let text = ysolde.to_string();
        assert!(
            !text.contains("Hollowmere") && !text.contains(&h) && !text.contains("home"),
            "a remembered link to a record the base files as a Place: {ysolde}"
        );
        assert!(
            !text.contains("Brother Alder") && !text.contains(&a) && !text.contains("tie_with"),
            "PROVISIONAL: a remembered link to a record the overlay files as a Place: {ysolde}"
        );
        assert!(
            !text.contains("Bo saw her door"),
            "the note of a fact left with no field: {ysolde}"
        );
        assert_eq!(
            ysolde["record"]["ties"][0]["tie_kind"], "Rival",
            "the rest of the remembered tie stays: {ysolde}"
        );
    }
}

/// A withheld FIELD GROUP (no model is excluded): a value under it is shown
/// from no layer, whatever model the layer files its record under.
#[test]
fn t3_a_value_under_a_withheld_field_group_is_shown_from_no_layer() {
    let (base, _) = head().clone();
    let (a, h) = (npc(1), place(1));
    let groups = [group(P, STATUS), group(N, STANDING)];
    let head_tier = tiered("t3-tier", &[], &groups);
    for mode in [ComposeMode::Contribute, ComposeMode::Edit] {
        // The overlay files Alder as a Place with a status, Hollowmere as an NPC with a standing.
        let over = reclassify(&format!("t3-over-{}", mode_name(mode)), mode, false);
        let label = format!("status and standing withheld, {} overlay", mode_name(mode));
        let (duck, s) = tiered_readers(&[base.as_path(), head_tier.as_path(), over.as_path()]);
        assert_eq!(
            duck.split_records().unwrap(),
            0,
            "{label}: no MODEL is excluded"
        );
        for id in every_id() {
            for (tool, args) in [
                ("get", json!({"id": id})),
                ("get", json!({"id": id, "history": true})),
                ("scene", json!({"about": id})),
            ] {
                let text = call(&s, tool, args.clone())
                    .map(|v| v.to_string())
                    .unwrap_or_else(|e| e);
                for word in ["Burned", "Open", "painted sign", "Trusted", "Shunned"] {
                    assert!(
                        !text.contains(word),
                        "{label}: '{word}' from {tool} {args}: {text}"
                    );
                }
            }
            for t in duck.resource_tiles(&id).unwrap() {
                assert!(
                    !groups.contains(&t.nodegroup_id),
                    "{label}: a tile of {}",
                    group_name(&t.nodegroup_id)
                );
            }
        }
        // Asked for by name, by value or by word: refused, or nothing.
        for (model, cond) in [
            ("place", json!({"has_value": {"path": "status"}})),
            ("npc", json!({"has_value": {"path": "standing"}})),
        ] {
            let e = call(&s, "query", json!({"model": model, "where": cond})).unwrap_err();
            assert!(e.contains("out of scope for this tier"), "{label}: {e}");
        }
        for (model, word) in [
            ("place", "burned"),
            ("place", "painted"),
            ("npc", "painted"),
        ] {
            assert_eq!(
                call(&s, "query", json!({"model": model, "text": word})).unwrap()["count"],
                0,
                "{label}: {model} {word}"
            );
        }
        // What the overlay says under groups the caller reads is there.
        assert_eq!(
            call(&s, "get", json!({"id": a}))
                .ok()
                .and_then(|v| v["record"].get("kind_group").cloned())
                .is_some(),
            duck.resource_entries(std::slice::from_ref(&a)).unwrap()[&a].0 == P,
            "{label}"
        );
        let _ = h;
    }
}

/// Bo (the real tool) remembers NPC facts about Brother Alder; Ann (a journal
/// written by hand) files him as a Place.
fn bo_and_ann(tag: &str, below: &[&Path]) -> (PathBuf, PathBuf) {
    let a = npc(1);
    let bo = remembered_layer(
        &format!("{tag}-bo"),
        "Bo",
        below,
        &[
            json!({"facts": [{"about": a, "set": {"standing": "Shunned"}, "replace": true, "note": "Bo saw him turned away"}]}),
            json!({"facts": [{"about": a, "set": {"tie_with": "Ysolde", "tie_kind": "Friend"}, "note": "Bo saw them talk"}]}),
        ],
    );
    let ann = journal_layer(
        &format!("{tag}-ann"),
        "Ann",
        below,
        &alder_journal(3, false),
    )
    .expect("Ann's layer");
    (bo, ann)
}

/// MEMORY layers over a full base under a tiered head, in both orders: the
/// record is what the layers file under the model the caller reads, whichever
/// layer is on top, and nothing marks, counts or explains a fact the caller
/// cannot read (`remembered`, `not_shown`, `also_new_in`, history, notes,
/// reasons).
#[test]
fn t4_memory_layers_that_file_one_record_under_two_models() {
    let (base, _) = head().clone();
    let a = npc(1);
    let (bo, ann) = bo_and_ann("t4", &[&base]);
    for exclude in [N, P] {
        let visible = if exclude == N { P } else { N };
        let head_tier = tiered(&format!("t4-tier-{}", model_name(exclude)), &[exclude], &[]);
        let mut answers: Vec<Vec<(String, String)>> = Vec::new();
        for (order, upper) in [
            ("Bo under Ann", [bo.as_path(), ann.as_path()]),
            ("Ann under Bo", [ann.as_path(), bo.as_path()]),
        ] {
            let label = format!("{} excluded, {order}", model_name(exclude));
            let (duck, s) =
                tiered_readers(&[base.as_path(), head_tier.as_path(), upper[0], upper[1]]);
            // The model does not follow the order of the layers.
            assert_eq!(
                one_answer(&label, &duck, &s, visible, &a),
                Some((model_name(visible).to_string(), "Brother Alder".to_string())),
                "{label}"
            );
            counts_agree(&label, &duck, &s, visible, 4);
            let swept = sweep(&s, visible);
            no_withheld_word(&label, &swept, exclude);
            let mut got = call(&s, "get", json!({"id": a, "history": true})).unwrap();
            // The layer list names every layer of the stack: not a fact.
            got.as_object_mut().unwrap().remove("source");
            seen(
                "t4",
                &format!("{label}: get Alder, with history"),
                short(&got, 900),
            );
            let text = got.to_string();
            assert!(
                got.get("not_shown").is_none() && !text.contains("also_new_in"),
                "{label}: {got}"
            );
            if exclude == N {
                // A Place, by Ann's facts; nothing of Bo's.
                assert_eq!(
                    got["record"]["status_group"]["status"], "A painted sign above the inn door",
                    "{label}: {got}"
                );
                assert!(
                    got["remembered"].to_string().contains("Ann@") && !text.contains("Bo@"),
                    "{label}: {got}"
                );
            } else {
                // An NPC, by the base and Bo's facts; nothing of Ann's.
                assert_eq!(
                    got["record"]["standing_group"]["standing"], "Shunned",
                    "{label}: {got}"
                );
                assert!(
                    got["remembered"].to_string().contains("Bo@") && !text.contains("Ann@"),
                    "{label}: {got}"
                );
                assert!(
                    text.contains("Bo saw him turned away"),
                    "{label}: a note on a fact the caller reads stays: {got}"
                );
            }
            answers.push(swept);
        }
        // Either order of the two memory layers gives the same answers, but
        // for the layer labels (which carry no value).
        for ((asked, x), (_, y)) in answers[0].iter().zip(&answers[1]) {
            let level = |t: &str| {
                t.replace("layer-2", "layer-n")
                    .replace("layer-3", "layer-n")
            };
            assert_eq!(
                level(x),
                level(y),
                "{} excluded: {asked} follows the order of the layers",
                model_name(exclude)
            );
        }
    }
}

/// An OFFLINE SLICE cut from the stack: its files are one per store, not one
/// per model, so what a layer files under an excluded model is found by the
/// layer's own entry rows. The slice of the full base PHYSICALLY HOLDS the
/// excluded model's rows of a record the caller may read under another model.
#[test]
fn t5_an_offline_slice_of_the_stack_is_cut_the_same_way() {
    use ros_madair_duck::{export_offline_layers, LayerSpec};
    let (base, base_graphs) = head().clone();
    let (a, h) = (npc(1), place(1));
    // Brother Alder as a Place WITH a point inside the region, so that the
    // region's closure holds him; Hollowmere as an NPC, as before.
    let alder = record(
        P,
        &a,
        "Brother Alder",
        vec![
            a_tile(
                &tid(5, 1),
                &a,
                &group(P, 0),
                None,
                json!({node(P, 0, 1): text("Brother Alder")}),
            ),
            a_tile(
                &tid(5, 2),
                &a,
                &group(P, STATUS),
                None,
                json!({node(P, STATUS, 1): text("A painted sign above the inn door")}),
            ),
            a_tile(
                &tid(5, 3),
                &a,
                &group(P, GEOMETRY),
                None,
                json!({node(P, GEOMETRY, 1): {"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [10.1, 50.05]}}]}}),
            ),
        ],
    );
    let over = emit(
        "t5-over",
        &[&base_graph(N), &base_graph(P)],
        vec![(P, vec![alder]), (N, vec![hollowmere_as_npc(5, false)])],
        ComposeMode::Contribute,
        None,
    );
    let head_tier = tiered("t5-tier", &[N], &[]);
    let dirs = [base.as_path(), head_tier.as_path(), over.as_path()];
    let out = fixture::scratch("t5-slice");
    let layers: Vec<LayerSpec> = dirs
        .iter()
        .map(|d| LayerSpec::Local(d.to_path_buf()))
        .collect();
    let summary =
        export_offline_layers(&layers, [10.0, 50.0, 10.2, 50.1], 100, 0, &out).expect("export");
    seen(
        "t5",
        "slice",
        format!("seed {} hop1 {}", summary.seed, summary.hop1),
    );
    // What the slice of the FULL BASE holds on disk: Alder's NPC rows.
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let held: i64 = conn.query_row(&format!("SELECT count(*) FROM read_parquet('{}/layer-0/tiles_slice.parquet') WHERE resource_id = '{a}'", out.display()), [], |r| r.get(0)).unwrap();
    seen(
        "t5",
        "tiles of Alder (NPC) physically in the slice of the full base",
        held,
    );
    assert!(
        held > 0,
        "the withheld values are PRESENT in the slice; the reader does not show them"
    );
    let (duck, s) = (
        DuckReader::open_layers(&[out.as_path()]).expect("the slice opens"),
        session(vec![out.clone()], vec![base_graphs.clone()]).expect("session"),
    );
    let (duck_local, s_local) = tiered_readers(&dirs);
    assert!(
        duck.excluded_models().contains(N),
        "the slice carries the tier of its source"
    );
    for (label, duck, s) in [
        ("the stack", &duck_local, &s_local),
        ("its slice", &duck, &s),
    ] {
        assert_eq!(duck.split_records().unwrap(), 2, "{label}");
        for id in [&a, &h] {
            assert_eq!(
                one_answer(label, duck, s, P, id).map(|x| x.0),
                Some("Place".to_string()),
                "{label}"
            );
            let got = call(s, "get", json!({"id": id})).unwrap().to_string();
            for word in withheld_words(N) {
                assert!(!got.contains(word), "{label}: '{word}' in {got}");
            }
            for t in duck.resource_tiles(id).unwrap() {
                assert!(
                    base_graph(P).get_nodegroup_by_id(&t.nodegroup_id).is_some(),
                    "{label}: a tile under {}",
                    group_name(&t.nodegroup_id)
                );
            }
        }
        assert_eq!(
            call(s, "get", json!({"id": h})).unwrap()["record"]["status_group"]["status"],
            "Burned",
            "{label}"
        );
        assert_eq!(
            call(s, "get", json!({"id": a})).unwrap()["record"]["status_group"]["status"],
            "A painted sign above the inn door",
            "{label}"
        );
        let listed = call(s, "query", json!({"model": "place"})).unwrap();
        assert!(
            listed["results"].to_string().contains(&a)
                && listed["results"].to_string().contains(&h),
            "{label}: {listed}"
        );
    }
}

/// The same stack with every layer read over HTTP (`open_http_layers`): the
/// reader's own cut, over files a host serves whole.
/// Needs `python3` and DuckDB's `httpfs` extension:
/// `cargo test -j2 --release -p ros-madair-mcp --test it reclassify_kept_id::t6 -- --ignored --nocapture`.
#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn t6_layers_opened_over_http_are_cut_the_same_way() {
    struct Server(std::process::Child, String);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let serve = |dir: &Path| {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/multihop/range_log_server.py");
        let child = std::process::Command::new("python3")
            .arg(&script)
            .arg(port.to_string())
            .arg(dir)
            .arg(fixture::scratch("t6-log").join("requests.jsonl"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn the range server");
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Server(child, format!("http://127.0.0.1:{port}"))
    };
    let (base, _) = head().clone();
    let (a, h) = (npc(1), place(1));
    let over = reclassify("t6-over", ComposeMode::Contribute, false);
    for exclude in [N, P] {
        let visible = if exclude == N { P } else { N };
        let head_tier = tiered(&format!("t6-tier-{}", model_name(exclude)), &[exclude], &[]);
        let dirs = [base.as_path(), head_tier.as_path(), over.as_path()];
        let servers: Vec<Server> = dirs.iter().map(|d| serve(d)).collect();
        let urls: Vec<&str> = servers.iter().map(|s| s.1.as_str()).collect();
        let remote = DuckReader::open_http_layers(&urls).expect("the stack opens over HTTP");
        let local = DuckReader::open_layers(&dirs).unwrap();
        let g = base_graph(visible);
        let all = Query {
            model: visible.into(),
            r#where: None,
            measures: vec![Measure::SelectIds],
            limit: None,
        };
        for (label, duck) in [("local", &local), ("http", &remote)] {
            let label = format!("{} excluded, {label}", model_name(exclude));
            assert_eq!(duck.split_records().unwrap(), 2, "{label}");
            let mut ids = duck.resolve_ids(&all, &g, &default_registry()).unwrap();
            ids.sort();
            seen(
                "t6",
                &format!("{label}: all records of {}", model_name(visible)),
                names(&ids),
            );
            assert_eq!(ids.len(), if visible == N { 5 } else { 4 }, "{label}");
            assert_eq!(
                duck.composed_model_counts().unwrap().unwrap(),
                HashMap::from([(visible.to_string(), ids.len() as u64)]),
                "{label}"
            );
            for id in [&a, &h] {
                assert_eq!(
                    duck.resource_entries(std::slice::from_ref(id)).unwrap()[id].0,
                    visible,
                    "{label}"
                );
                let tiles = duck.resource_tiles(id).unwrap();
                assert!(
                    !tiles.is_empty()
                        && tiles
                            .iter()
                            .all(|t| g.get_nodegroup_by_id(&t.nodegroup_id).is_some()),
                    "{label}: {}",
                    name_of(id)
                );
            }
            let other = base_graph(exclude);
            let refused = duck.resolve_ids(
                &Query {
                    model: exclude.into(),
                    r#where: None,
                    measures: vec![Measure::SelectIds],
                    limit: None,
                },
                &other,
                &default_registry(),
            );
            assert!(
                refused.is_err_and(|e| e.to_string().contains("excluded model")),
                "{label}"
            );
        }
    }
}

/// ONE layer that files a record under two models (the journal of `k1` with
/// the old kind's facts left live): the layer's own record, an NPC and a
/// Place at once. A tiered reader sees the half filed under the model it reads.
#[test]
fn t7_one_layer_that_files_its_own_record_under_two_models() {
    let (base, base_graphs) = head().clone();
    let dir = fixture::scratch("t7").join("memory");
    let id = {
        let mut s = session(vec![base.clone()], vec![base_graphs.clone()]).unwrap();
        s.attach_memory_named(&dir, None, Some("Cy"))
            .expect("attach");
        let made = call_mut(&mut s, "remember", json!({"facts": [{"about": {"new": {"model": "npc", "name": "The Horse-Headed Man"}}, "set": {"standing": "Shunned"}, "note": "Cy heard he is cursed"}]})).expect("new npc");
        made["remembered"][0]["record"]["id"]
            .as_str()
            .or_else(|| made["remembered"][0]["id"].as_str())
            .unwrap()
            .to_string()
    };
    let mut journal = std::fs::read_to_string(dir.join("journal.jsonl")).unwrap();
    journal.push_str(
        &fact_line(
            &tid(7, 1),
            &id,
            P,
            &group(P, STATUS),
            json!({node(P, STATUS, 1): text("A painted pub sign, not a man")}),
            json!({"status": "A painted pub sign, not a man"}),
            "The Horse-Headed Man",
            true,
        )
        .to_string(),
    );
    journal.push('\n');
    std::fs::write(dir.join("journal.jsonl"), journal).unwrap();
    let layer = {
        let mut s = session(vec![base.clone()], vec![base_graphs.clone()]).unwrap();
        s.attach_memory_named(&dir, None, Some("Cy"))
            .expect("the journal replays");
        s.memory.as_ref().unwrap().layer().expect("layer")
    };
    for exclude in [N, P] {
        let visible = if exclude == N { P } else { N };
        let head_tier = tiered(&format!("t7-tier-{}", model_name(exclude)), &[exclude], &[]);
        let label = format!("{} excluded", model_name(exclude));
        let (duck, s) = tiered_readers(&[base.as_path(), head_tier.as_path(), layer.as_path()]);
        assert_eq!(duck.split_records().unwrap(), 1, "{label}");
        let mut got = call(&s, "get", json!({"id": id, "history": true})).unwrap();
        got.as_object_mut().unwrap().remove("source");
        seen("t7", &format!("{label}: get"), short(&got, 700));
        assert_eq!(got["model"], model_name(visible), "{label}: {got}");
        let text = got.to_string();
        let (shown, hidden) = if exclude == N {
            ("painted pub sign", ["Shunned", "cursed"])
        } else {
            ("Shunned", ["painted pub sign", "status"])
        };
        assert!(
            text.contains(shown) && hidden.iter().all(|w| !text.contains(w)),
            "{label}: {got}"
        );
        for t in duck.resource_tiles(&id).unwrap() {
            assert!(
                base_graph(visible)
                    .get_nodegroup_by_id(&t.nodegroup_id)
                    .is_some(),
                "{label}: a tile under {}",
                group_name(&t.nodegroup_id)
            );
        }
        let g = base_graph(visible);
        let all = Query {
            model: visible.into(),
            r#where: None,
            measures: vec![Measure::SelectIds],
            limit: None,
        };
        assert!(
            duck.resolve_ids(&all, &g, &default_registry())
                .unwrap()
                .contains(&id),
            "{label}"
        );
        assert_eq!(
            duck.resource_entries(std::slice::from_ref(&id)).unwrap()[&id].0,
            visible,
            "{label}"
        );
        let found = call(&s, "find", json!({"name": "The Horse-Headed Man"})).unwrap();
        assert_eq!(
            (
                found["candidates"].as_array().map(|c| c.len()),
                &found["candidates"][0]["model"]
            ),
            (Some(1), &json!(model_name(visible))),
            "{label}: {found}"
        );
        let scene = call(&s, "scene", json!({"about": id})).unwrap();
        assert!(
            hidden.iter().all(|w| !scene.to_string().contains(w)),
            "{label}: {scene}"
        );
        // The layer's fact store as the READER hands it out (before the
        // server cuts it to the model's fields): no fact, note or retracted
        // fact of the half the caller cannot read.
        let facts = format!(
            "{:?} {:?}",
            duck.layer_facts(2).unwrap(),
            duck.layer_retracted(2).unwrap()
        );
        seen(
            "t7",
            &format!("{label}: the reader's facts of the layer"),
            short(&json!(facts), 500),
        );
        // (A term is in the store by its value id.)
        let (held, not_held) = if exclude == N {
            (
                "painted pub sign",
                vec!["cursed".to_string(), value(SHUNNED)],
            )
        } else {
            (
                "Cy heard he is cursed",
                vec!["painted pub sign".to_string()],
            )
        };
        assert!(
            facts.contains(held) && not_held.iter().all(|w| !facts.contains(w.as_str())),
            "{label}: {facts}"
        );
    }
}

/// **Was OPEN (pinned 2026-12-03); closed by `docs/design/memory-layer-tier.md`.
/// NOT the two-models fault.** A layer written with a WIDER view than the
/// reader's (here a memory layer whose writer read the full base) restates a
/// record's entry row, and that row carries columns DERIVED from field groups
/// the reader's tier withholds: the map pin (from the geometry) and the render
/// fields (the status VALUE itself). The withheld value is PHYSICALLY PRESENT
/// in the layer, so no reader's cut is the fix: the layer must not be handed
/// to a tiered reader at all.
///
/// What is asserted now:
/// 1. the layer as written still HOLDS the values, and a reader handed it
///    still reads them out (`render_summaries`): that is what "present" means,
///    and it is why (2) and (3) exist;
/// 2. the reader REPORTS such a stack (`tier_gaps`), and a policy that does
///    not allow an undeclared remembered layer refuses to open it;
/// 3. the copy CUT for the tier (`Session::cut_memory`) holds neither value in
///    any file, declares the tier, opens under the refusing policy, and reads
///    as the tiered head alone does.
///
/// A by-place lookup (`ids_in_bbox`) over a full base under the tiered head
/// still reads the base's own tile bounds: that base is in the reader's
/// hands, and is `tier-cut-by-values.md`'s "Not covered", unchanged.
#[test]
fn t8_derived_columns_of_a_layer_written_with_a_wider_view() {
    let (base, base_graphs) = head().clone();
    let h = place(1);
    let groups = [group(P, STATUS), group(P, GEOMETRY)];
    let head_tier = tiered("t8-tier", &[], &groups);
    // Bo reads the FULL base and remembers a tag on Hollowmere: his layer
    // restates the record's entry row, pin and render fields included.
    let dir = fixture::scratch("t8-bo").join("memory");
    let mut bo_session = session(vec![base.clone()], vec![base_graphs]).unwrap();
    bo_session
        .attach_memory_named(&dir, None, Some("Bo"))
        .expect("attach");
    call_mut(
        &mut bo_session,
        "remember",
        json!({"facts": [{"about": h, "set": {"tags": "Haunted"}}]}),
    )
    .unwrap();
    let bo = bo_session
        .memory
        .as_ref()
        .unwrap()
        .layer()
        .expect("a layer");
    // The copy cut for the tiered head.
    let cut = fixture::scratch("t8-cut").join("cut");
    let report = bo_session
        .cut_memory(
            &TierFilter::default(),
            std::slice::from_ref(&head_tier),
            &cut,
            None,
        )
        .expect("cut");
    seen("t8", "the cut", &report);
    let refusing = TrustPolicy {
        allow_untiered_memory: false,
        ..TrustPolicy::permissive()
    };
    let row = |dirs: &[&Path]| {
        let duck = DuckReader::open_layers(dirs).unwrap();
        let r = duck
            .render_summaries(std::slice::from_ref(&h))
            .unwrap()
            .remove(&h)
            .unwrap();
        (
            r.1.is_some(),
            r.3,
            duck.ids_in_bbox([10.05, 50.02, 10.15, 50.08], 10)
                .unwrap()
                .len(),
            duck.tier_gaps().len(),
        )
    };
    let burned = Some(r#"{"status":"Burned"}"#.to_string());
    for (stack, dirs, want, opens_when_refusing) in [
        // As it should be everywhere: no pin, no render field, not found by place.
        (
            "the tiered head alone",
            vec![head_tier.as_path()],
            (false, None, 0, 0),
            true,
        ),
        // The tiered head's entry row is on top; the base's geometry tile is found by place.
        (
            "the full base under the tiered head",
            vec![base.as_path(), head_tier.as_path()],
            (false, None, 1, 0),
            true,
        ),
        // (1) and (2): Bo's row is on top, with the pin and the withheld
        // status. The values are in his layer. Reported; refused on request.
        (
            "the tiered head under Bo's layer AS WRITTEN (no full base)",
            vec![head_tier.as_path(), bo.as_path()],
            (true, burned.clone(), 0, 1),
            false,
        ),
        (
            "the full base, the tiered head, Bo's layer AS WRITTEN",
            vec![base.as_path(), head_tier.as_path(), bo.as_path()],
            (true, burned.clone(), 1, 1),
            false,
        ),
        // (3): the cut copy reads as the tiered head alone does.
        (
            "the tiered head under Bo's layer CUT for it",
            vec![head_tier.as_path(), cut.as_path()],
            (false, None, 0, 0),
            true,
        ),
        (
            "the full base, the tiered head, Bo's layer CUT for it",
            vec![base.as_path(), head_tier.as_path(), cut.as_path()],
            (false, None, 1, 0),
            true,
        ),
    ] {
        let got = row(&dirs);
        seen("t8", &format!("{stack}: has a pin / render fields / records found in Hollowmere's box / layers reported as not declaring the tier"), format!("{got:?}"));
        assert_eq!(got, want, "{stack}");
        let opened = DuckReader::open_layers_with_policy(&dirs, &refusing);
        assert_eq!(
            opened.is_ok(),
            opens_when_refusing,
            "{stack}: {:?}",
            opened.err().map(|e| e.to_string())
        );
    }
    // The FILES, not the reader: Bo's layer holds the status value and the
    // pin; the cut holds neither, in any Parquet file or in its manifest.
    let held = |dir: &Path, needle: &str| -> Vec<String> {
        let conn = duckdb::Connection::open_in_memory().unwrap();
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = if name.ends_with(".parquet") {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT CAST(COLUMNS(*) AS VARCHAR) FROM read_parquet('{}')",
                        path.display()
                    ))
                    .unwrap();
                let mut rows = stmt.query([]).unwrap();
                let mut text = String::new();
                while let Some(r) = rows.next().unwrap() {
                    let mut i = 0;
                    while let Ok(v) = r.get::<_, Option<String>>(i) {
                        text.push_str(v.as_deref().unwrap_or(""));
                        text.push('\t');
                        i += 1;
                    }
                }
                text
            } else {
                String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned()
            };
            if text.contains(needle) {
                found.push(name);
            }
        }
        found
    };
    for needle in ["Burned", "10.1,50.05"] {
        seen(
            "t8",
            &format!("files of Bo's layer as written holding {needle:?}"),
            format!("{:?}", held(&bo, needle)),
        );
        assert!(
            !held(&bo, needle).is_empty(),
            "{needle}: the layer as written holds it (the fault)"
        );
        assert_eq!(
            held(&cut, needle),
            Vec::<String>::new(),
            "{needle}: the cut holds it"
        );
    }
    assert_eq!(
        manifest(&cut)["tier"]["exclude_nodegroups"],
        manifest(&head_tier)["tier"]["exclude_nodegroups"]
    );
    // The MCP tools show neither column, and no withheld value, over either.
    for top in [&bo, &cut] {
        let (_, s) = tiered_readers(&[base.as_path(), head_tier.as_path(), top.as_path()]);
        for (tool, args) in [
            ("get", json!({"id": h})),
            ("get", json!({"id": h, "history": true})),
            ("scene", json!({"about": h})),
            ("find", json!({"name": "Hollowmere"})),
        ] {
            let text = call(&s, tool, args).unwrap().to_string();
            assert!(
                !text.contains("Burned") && !text.contains("10.1") && !text.contains("50.05"),
                "{tool}: {text}"
            );
        }
    }
}
