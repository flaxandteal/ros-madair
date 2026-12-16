// SPDX-License-Identifier: AGPL-3.0-or-later
//! The native reader's answers for the browser harness (`bench/wasm-browser`).
//!
//! ```text
//! wasm_browser_native <site_dir> <cases.json> <out.json>
//! ```
//!
//! `<site_dir>` is the directory the harness serves: `heads/<name>/` per layer
//! and `graphs/<dataset>/*.json`. `<cases.json>` is the file the page reads too
//! (see `bench/wasm-browser/cases.json`). Each dataset is opened with
//! `DuckReader::open_layers` (the app's path) and each case answered through the
//! public API; the page runs the same cases through the wasm package and
//! duckdb-wasm, and the runner compares the two.
//!
//! The output maps a case id to its answer, or to `{"error": "..."}` when the
//! reader refused it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_compile::quantize_ordered;
use ros_madair_duck::{DuckReader, SearchFilter, SearchOptions};
use ros_madair_handlers::default_registry;
use ros_madair_query::{Expr, FacetSpec, Query, TextField};
use serde_json::{json, Value};

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("wasm_browser_native: {msg}");
    std::process::exit(2)
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(
        &std::fs::read(p).unwrap_or_else(|e| die(format!("{}: {e}", p.display()))),
    )
    .unwrap_or_else(|e| die(format!("{}: {e}", p.display())))
}

/// The dataset's graphs, in file-name order (the order the page loads them in).
fn load_graphs(dir: &Path) -> Vec<StaticGraph> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| die(format!("{}: {e}", dir.display())))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
        .iter()
        .map(|p| {
            let raw = read_json(p);
            let g = raw
                .get("graph")
                .and_then(|g| g.get(0))
                .cloned()
                .unwrap_or(raw);
            let mut g: StaticGraph = serde_json::from_value(g).unwrap_or_else(|e| die(e));
            g.build_indices();
            g
        })
        .collect()
}

struct Dataset {
    reader: DuckReader,
    graphs: Vec<StaticGraph>,
}

impl Dataset {
    fn graph(&self, id: &str) -> &StaticGraph {
        self.graphs
            .iter()
            .find(|g| g.graphid == id)
            .unwrap_or_else(|| die(format!("no graph {id}")))
    }
    fn others(&self, id: &str) -> Vec<&StaticGraph> {
        self.graphs.iter().filter(|g| g.graphid != id).collect()
    }
    fn model_of<'a>(&'a self, query: &Query) -> &'a StaticGraph {
        self.graph(
            query
                .model
                .as_id()
                .unwrap_or_else(|| die("a case's query names its model by id")),
        )
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        die("usage: wasm_browser_native <site_dir> <cases.json> <out.json>");
    }
    let site = Path::new(&args[1]);
    let spec = read_json(Path::new(&args[2]));
    let registry = default_registry();
    let mut open: HashMap<String, Dataset> = HashMap::new();
    let mut out: BTreeMap<String, Value> = BTreeMap::new();

    for case in spec["cases"]
        .as_array()
        .unwrap_or_else(|| die("cases.json: no `cases`"))
    {
        let id = case["id"]
            .as_str()
            .unwrap_or_else(|| die("a case has no id"));
        let name = case["dataset"]
            .as_str()
            .unwrap_or_else(|| die(format!("{id}: no dataset")));
        if !open.contains_key(name) {
            let d = &spec["datasets"][name];
            let layers: Vec<PathBuf> = d["layers"]
                .as_array()
                .unwrap_or_else(|| die(format!("dataset {name}: no layers")))
                .iter()
                .map(|l| site.join("heads").join(l.as_str().unwrap()))
                .collect();
            let dirs: Vec<&Path> = layers.iter().map(|p| p.as_path()).collect();
            let reader = DuckReader::open_layers(&dirs)
                .unwrap_or_else(|e| die(format!("dataset {name}: {e}")));
            let graphs = load_graphs(&site.join("graphs").join(d["graphs"].as_str().unwrap()));
            open.insert(name.to_string(), Dataset { reader, graphs });
        }
        let ds = &open[name];
        let answer: Result<Value, String> = match case["kind"].as_str() {
            Some("search") => search(ds, case, &registry),
            Some("ids") => {
                let mut q: Query =
                    serde_json::from_value(case["query"].clone()).unwrap_or_else(|e| die(e));
                let g = ds.model_of(&q);
                // `date`: a condition on a dated field as a person would say it
                // (the page builds the same `where` with `quantizeOrdered`).
                if let Some(d) = case.get("date") {
                    let alias = d["alias"]
                        .as_str()
                        .unwrap_or_else(|| die(format!("{id}: date.alias")));
                    let bounds = |k: &str| {
                        let raw = d[k]
                            .as_str()
                            .unwrap_or_else(|| die(format!("{id}: date.{k}")));
                        ros_madair_compile::quantize_ordered_bounds(g, alias, &registry, raw)
                            .unwrap_or_else(|e| die(format!("{id}: {}", e.0)))
                    };
                    q.r#where = Some(match d["op"].as_str() {
                        Some("range") => Expr::Range {
                            path: alias.into(),
                            lo: bounds("from").0,
                            hi: bounds("to").1,
                        },
                        Some("before") => Expr::Before {
                            path: alias.into(),
                            key: bounds("value").0,
                        },
                        Some("after") => Expr::After {
                            path: alias.into(),
                            key: bounds("value").1,
                        },
                        other => die(format!("{id}: date.op {other:?}")),
                    });
                }
                ds.reader
                    .resolve_ids_linked(&q, g, &ds.others(&g.graphid), &registry)
                    .map_err(|e| e.to_string())
                    .and_then(|mut ids| {
                        ids.sort();
                        Ok(json!({ "ids": ids, "field_gaps": query_field_gaps(ds, &q)? }))
                    })
            }
            Some("facets") => facets(ds, case, &registry),
            Some("labels") => labels(ds, case),
            Some("text_stats") => Ok(json!({
                "has_index": ds.reader.has_text_index(),
                "stats": serde_json::to_value(ds.reader.text_stats()).unwrap(),
                "gaps": gaps(ds.reader.text_unindexed()),
            })),
            other => die(format!("{id}: unknown kind {other:?}")),
        };
        out.insert(
            id.to_string(),
            answer.unwrap_or_else(|e| json!({ "error": e })),
        );
    }
    std::fs::write(&args[3], serde_json::to_vec_pretty(&out).unwrap()).unwrap_or_else(|e| die(e));
    eprintln!("wrote {} answers to {}", out.len(), args[3]);
}

fn gaps(gaps: &[ros_madair_duck::TextGap]) -> Value {
    Value::Array(
        gaps.iter()
            .map(|g| json!({ "layer": g.layer, "store": g.store }))
            .collect(),
    )
}

fn field_gaps(gaps: &[ros_madair_duck::TextFieldGap]) -> Value {
    Value::Array(
        gaps.iter()
            .map(|g| json!({ "layer": g.layer, "store": g.store, "field": g.field }))
            .collect(),
    )
}

/// The fields `q`'s text conditions name that a layer's text store lacks.
fn query_field_gaps(ds: &Dataset, q: &Query) -> Result<Value, String> {
    let g = ds.model_of(q);
    ds.reader
        .text_field_gaps(q, g, &ds.others(&g.graphid), &Default::default())
        .map(|gaps| field_gaps(&gaps))
        .map_err(|e| e.to_string())
}

fn search(
    ds: &Dataset,
    case: &Value,
    registry: &ros_madair_handlers::ExtensionTypeRegistry,
) -> Result<Value, String> {
    let o = &case["options"];
    let fields: Vec<TextField> = match o.get("fields") {
        Some(f) => serde_json::from_value(f.clone()).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };
    let filter: Option<Query> = match o.get("filter") {
        Some(f) => Some(serde_json::from_value(f.clone()).map_err(|e| e.to_string())?),
        None => None,
    };
    let linked: Vec<&StaticGraph> = ds.graphs.iter().collect();
    let opts = SearchOptions {
        fields,
        prefix: o["prefix"].as_bool().unwrap_or(false),
        limit: o["limit"].as_u64().unwrap_or(20) as usize,
        model: o["model"].as_str().map(|m| ds.graph(m)),
        filter: filter.as_ref().map(|q| SearchFilter {
            query: q,
            graph: ds.model_of(q),
            linked: &linked,
            registry,
        }),
    };
    let answer = ds
        .reader
        .search(case["text"].as_str().unwrap_or(""), &opts)
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "hits": answer.hits.iter().map(|h| json!({
            "resource_id": h.resource_id, "graph_id": h.graph_id, "score": h.score,
        })).collect::<Vec<_>>(),
        "gaps": gaps(&answer.unindexed),
        "field_gaps": field_gaps(&answer.unindexed_fields),
    }))
}

fn facets(
    ds: &Dataset,
    case: &Value,
    registry: &ros_madair_handlers::ExtensionTypeRegistry,
) -> Result<Value, String> {
    let q: Query = serde_json::from_value(case["query"].clone()).map_err(|e| e.to_string())?;
    let g = ds.model_of(&q);
    let mut specs = case["facets"].clone();
    // `quantize`: raw date / number boundaries for facet `facet`, turned into
    // the keys the spec takes (the page does this with `Compiler.quantizeOrdered`).
    let mut boundaries = Value::Null;
    if let Some(qz) = case.get("quantize") {
        let model = ds.graph(qz["model"].as_str().unwrap_or(&g.graphid));
        let alias = qz["alias"].as_str().ok_or("quantize: no alias")?;
        let keys: Vec<i64> = qz["raw"]
            .as_array()
            .ok_or("quantize: no raw")?
            .iter()
            .map(|r| {
                quantize_ordered(model, alias, registry, r.as_str().unwrap_or("")).map_err(|e| e.0)
            })
            .collect::<Result<_, _>>()?;
        let i = qz["facet"].as_u64().unwrap_or(0) as usize;
        specs[i]["ordered"]["boundaries"] = json!(keys);
        boundaries = json!(keys.iter().map(|k| k.to_string()).collect::<Vec<_>>());
    }
    let specs: Vec<FacetSpec> = serde_json::from_value(specs).map_err(|e| e.to_string())?;
    let results = ds
        .reader
        .facet_counts_linked(&q, g, &ds.others(&g.graphid), registry, &specs)
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "results": results,
        "boundaries": boundaries,
        "field_gaps": query_field_gaps(ds, &q)?,
    }))
}

/// Every row the reader's vocabulary holds for the case's concept, as
/// `DuckReader::vocabulary` normalises it.
fn labels(ds: &Dataset, case: &Value) -> Result<Value, String> {
    let concept = case["concept"].as_str().ok_or("labels: no concept")?;
    let vocab = ds.reader.vocabulary().map_err(|e| e.to_string())?;
    let rows: Vec<Value> = vocab
        .labels
        .iter()
        .filter(|l| l.concept_id == concept)
        .map(|l| {
            json!({
                "concept_id": l.concept_id, "collection_id": l.collection_id, "lang": l.lang,
                "kind": l.kind, "text": l.text, "parent_id": l.parent_id,
            })
        })
        .collect();
    Ok(json!({ "has_labels_view": ds.reader.has_concept_labels(), "rows": rows }))
}
