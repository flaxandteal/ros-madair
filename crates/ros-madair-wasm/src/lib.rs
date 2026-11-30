// SPDX-License-Identifier: AGPL-3.0-or-later
//! The browser's half of "one compiler, two consumers" (Slice 4).
//!
//! A thin wasm-bindgen wrapper over [`ros_madair_compile`]: it takes the model
//! graph(s) and the typed `Query` as JSON, builds the alizarin `StaticGraph`s and
//! the handler registry in-wasm, and returns the DuckDB SQL string — which the
//! page hands straight to duckdb-wasm. No execution here (duckdb-wasm does that)
//! and no hand-written SQL (the drift hazard this replaces): the SQL is the exact
//! output of the same `compile_query` that `ros-madair-duck` runs natively.
//!
//! The capability booleans mirror the ones `DuckReader` derives natively from its
//! registered views — but here the caller supplies them, because only the page
//! knows which Parquet artifacts it registered with duckdb-wasm:
//! - `has_catalog` — a `concept_catalog.parquet` is registered (enables `DescendantOrSelfOf`)
//! - `has_edges` — an `edges_*.parquet` is registered (enables `HasLink`/`OnLink`)
//! - `has_concept_index` — a `concepts_*.parquet` melt is registered (enables `Concept`)
//! - `has_ordered` — an `ordered_*.parquet` melt is registered (enables `Range`)
//! - `spatial` — the DuckDB spatial extension is loaded (exact `ST_Intersects`); in the
//!   browser this is normally `false` → coarse bbox-overlap.
//! - `has_resources` (facets only) — a `resources_*.parquet` entry table is registered
//!   (needed by a `model` facet).
//!
//! Faceted counts follow the same split: [`Compiler::compile_facets`] returns a
//! [`FacetPlan`] whose `sql` the page runs in duckdb-wasm, and whose
//! [`FacetPlan::assemble`] decodes the rows with the same decoder the native
//! reader uses (`DuckReader::facet_counts`).

use alizarin_core::extension_type_registry::ExtensionTypeRegistry;
use alizarin_core::graph::StaticGraph;
use ros_madair_query::Query;
use wasm_bindgen::prelude::*;

/// A reusable compiler bound to one model set. **Construct once, compile many.**
///
/// The expensive work — deserializing the (large) Arches model graph(s) and
/// `build_indices()` — happens once in [`Compiler::new`]; each [`Compiler::compile`]
/// then crosses only the small query-IR string. This is the design that matters
/// for a UI firing many queries at one model (facets, autocomplete): without it,
/// the free [`compile`] one-shot re-parses and re-indexes the whole graph on every
/// call. Mirrors native `DuckReader` (open once, query many).
#[wasm_bindgen]
pub struct Compiler {
    graphs: Vec<StaticGraph>,
    registry: ExtensionTypeRegistry,
}

#[wasm_bindgen]
impl Compiler {
    /// Parse the model graph(s) once. `graphs_json` is a JSON array of Arches model
    /// documents (or a single document); each element may be a bare graph object or
    /// the `{"graph":[{…}]}` envelope. Throws on malformed JSON.
    #[wasm_bindgen(constructor)]
    pub fn new(graphs_json: &str) -> Result<Compiler, JsError> {
        let graphs = parse_graphs(graphs_json).map_err(|e| JsError::new(&e))?;
        Ok(Compiler {
            graphs,
            registry: ros_madair_handlers::default_registry(),
        })
    }

    /// Lower one `Query` IR to a `SELECT DISTINCT resource_id` DuckDB SQL string,
    /// reusing this compiler's already-parsed graphs. Only the query string crosses
    /// the boundary. The capability booleans say which Parquet artifacts the caller
    /// registered with duckdb-wasm (see the module docs). Throws on malformed query
    /// JSON, a `model` absent from the graph set, or a typed compile error.
    #[wasm_bindgen]
    #[allow(clippy::too_many_arguments)]
    pub fn compile(
        &self,
        query_json: &str,
        has_catalog: bool,
        has_edges: bool,
        has_concept_index: bool,
        has_ordered: bool,
        has_grid: bool,
        spatial: bool,
    ) -> Result<String, JsError> {
        // Thin FFI shell over the pure core (a `#[wasm_bindgen]` method returning
        // `Result<_, JsError>` runs JS-interop ABI glue that can't execute on native,
        // so the testable core must not touch JsError). Map String → JsError.
        self.lower(
            query_json,
            has_catalog,
            has_edges,
            has_concept_index,
            has_ordered,
            has_grid,
            spatial,
        )
        .map_err(|e| JsError::new(&e))
    }

    /// Lower one `Query` IR plus a JSON array of facet specs (`FacetSpec` wire
    /// form, e.g. `[{"concept":{"field":"period","rollup":true}}, "model"]`) to ONE
    /// grouped-count statement. Run `plan.sql` in duckdb-wasm and hand the rows to
    /// [`FacetPlan::assemble`]. Same refusals as the native reader: an unknown or
    /// unindexed field, a missing store, rollup without the catalog.
    #[wasm_bindgen(js_name = compileFacets)]
    #[allow(clippy::too_many_arguments)]
    pub fn compile_facets(
        &self,
        query_json: &str,
        facets_json: &str,
        has_catalog: bool,
        has_edges: bool,
        has_concept_index: bool,
        has_ordered: bool,
        has_grid: bool,
        has_resources: bool,
        spatial: bool,
    ) -> Result<FacetPlan, JsError> {
        self.lower_facets(
            query_json,
            facets_json,
            ros_madair_compile::facet::Capabilities {
                has_catalog,
                has_edges,
                has_concept_index,
                has_ordered,
                has_grid,
                has_resources,
                spatial,
            },
        )
        .map_err(|e| JsError::new(&e))
    }

    /// Convert a raw date / number literal to the quantized key an `ordered`
    /// facet's `boundaries` (and `Range` filters) are expressed in, for the field
    /// `alias` of model `model` (a graph id). Returned as a decimal string, since
    /// the key is an i64.
    #[wasm_bindgen(js_name = quantizeOrdered)]
    pub fn quantize_ordered(&self, model: &str, alias: &str, raw: &str) -> Result<String, JsError> {
        self.quantize(model, alias, raw).map_err(|e| JsError::new(&e))
    }
}

/// A compiled facet request: the statement to run, and the decoder for its rows.
#[wasm_bindgen]
pub struct FacetPlan {
    inner: ros_madair_compile::facet::FacetPlan,
}

#[wasm_bindgen]
impl FacetPlan {
    /// The one `SELECT` to run in duckdb-wasm, as is. Columns:
    /// `facet, row_kind, key, label, n`.
    #[wasm_bindgen(getter)]
    pub fn sql(&self) -> String {
        self.inner.sql.clone()
    }

    /// Decode the statement's rows into the `FacetResults` JSON
    /// (`{"total":…, "facets":[{"buckets":[…], "bucket_count":…, "missing":…}]}`).
    /// `rows_json` is a JSON array of row objects with the statement's column
    /// names, in any order. `facet` and `n` may be numbers or decimal strings
    /// (duckdb-wasm yields BigInt, which `JSON.stringify` cannot write: map them
    /// with `Number(…)` or `String(…)` first).
    #[wasm_bindgen]
    pub fn assemble(&self, rows_json: &str) -> Result<String, JsError> {
        self.assemble_json(rows_json).map_err(|e| JsError::new(&e))
    }
}

impl FacetPlan {
    fn assemble_json(&self, rows_json: &str) -> Result<String, String> {
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(rows_json).map_err(|e| format!("rows JSON: {e}"))?;
        let int = |row: &serde_json::Value, col: &str| -> Result<i64, String> {
            match row.get(col) {
                Some(serde_json::Value::Number(n)) => n.as_i64(),
                Some(serde_json::Value::String(s)) => s.trim().parse().ok(),
                _ => None,
            }
            .ok_or_else(|| format!("facet row: `{col}` is missing or not an integer: {row}"))
        };
        let text = |row: &serde_json::Value, col: &str| -> Result<Option<String>, String> {
            match row.get(col) {
                None | Some(serde_json::Value::Null) => Ok(None),
                Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
                Some(other) => Err(format!("facet row: `{col}` is not a string: {other}")),
            }
        };
        let mut decoded = Vec::with_capacity(rows.len());
        for row in &rows {
            decoded.push(ros_madair_compile::facet::FacetRow {
                facet: int(row, "facet")?,
                row_kind: text(row, "row_kind")?
                    .ok_or_else(|| format!("facet row: `row_kind` is missing: {row}"))?,
                key: text(row, "key")?,
                label: text(row, "label")?,
                n: int(row, "n")?,
            });
        }
        let results = self.inner.assemble(decoded).map_err(|e| e.0)?;
        serde_json::to_string(&results).map_err(|e| format!("results JSON: {e}"))
    }
}

impl Compiler {
    /// The pure core of [`Compiler::compile_facets`] (see `lower`).
    fn lower_facets(
        &self,
        query_json: &str,
        facets_json: &str,
        caps: ros_madair_compile::facet::Capabilities,
    ) -> Result<FacetPlan, String> {
        let query: Query =
            serde_json::from_str(query_json).map_err(|e| format!("query JSON: {e}"))?;
        let specs: Vec<ros_madair_query::FacetSpec> =
            serde_json::from_str(facets_json).map_err(|e| format!("facets JSON: {e}"))?;
        let graph_refs: Vec<&StaticGraph> = self.graphs.iter().collect();
        let primary = self.primary(&query)?;
        ros_madair_compile::facet::compile_facets(
            &query,
            primary,
            &graph_refs,
            &self.registry,
            &caps,
            // No tier enforcement in the browser runtime (see `lower`).
            &std::collections::HashSet::new(),
            &ros_madair_query::OntologyExpansion::default(),
            &specs,
        )
        .map(|inner| FacetPlan { inner })
        .map_err(|e| e.0)
    }

    fn quantize(&self, model: &str, alias: &str, raw: &str) -> Result<String, String> {
        let graph = self
            .graphs
            .iter()
            .find(|g| g.graphid == model)
            .ok_or_else(|| format!("model '{model}' is not among the supplied graph(s)"))?;
        ros_madair_compile::facet::quantize_ordered(graph, alias, &self.registry, raw)
            .map(|k| k.to_string())
            .map_err(|e| e.0)
    }

    /// The nominal primary graph of a query: the named model, or (class-addressed)
    /// any supplied graph, since the compiler picks the models of the class.
    fn primary(&self, query: &Query) -> Result<&StaticGraph, String> {
        match query.model.as_id() {
            Some(id) => self.graphs.iter().find(|g| g.graphid == id),
            None => self.graphs.first(),
        }
        .ok_or_else(|| {
            format!(
                "query model '{}' is not among the {} supplied graph(s)",
                query.model,
                self.graphs.len()
            )
        })
    }

    /// The pure core — no wasm-bindgen types, so it runs on native (the round-trip
    /// tests exercise it). Errors are plain messages.
    #[allow(clippy::too_many_arguments)]
    fn lower(
        &self,
        query_json: &str,
        has_catalog: bool,
        has_edges: bool,
        has_concept_index: bool,
        has_ordered: bool,
        has_grid: bool,
        spatial: bool,
    ) -> Result<String, String> {
        let query: Query =
            serde_json::from_str(query_json).map_err(|e| format!("query JSON: {e}"))?;
        let graph_refs: Vec<&StaticGraph> = self.graphs.iter().collect();
        // A class-addressed query ranges over every supplied model of the class;
        // the compiler picks them, so any graph serves as the nominal primary.
        let primary = self.primary(&query)?;
        ros_madair_compile::compile_query(
            &query,
            primary,
            &graph_refs,
            &self.registry,
            has_catalog,
            has_edges,
            has_concept_index,
            has_ordered,
            has_grid,
            spatial,
            // No tier enforcement in the browser runtime: the insurer-window (L1
            // audited deny) is a native/signed-head feature. The browser compiles a
            // full head, so nothing is scoped out.
            &std::collections::HashSet::new(),
        )
        .map_err(|e| e.0)
    }
}

/// One-shot convenience: parse the graph(s) AND compile one query. Prefer
/// [`Compiler`] when issuing more than one query against the same model — this
/// re-parses and re-indexes the graph every call.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn compile(
    graphs_json: &str,
    query_json: &str,
    has_catalog: bool,
    has_edges: bool,
    has_concept_index: bool,
    has_ordered: bool,
    has_grid: bool,
    spatial: bool,
) -> Result<String, JsError> {
    Compiler::new(graphs_json)?.compile(
        query_json,
        has_catalog,
        has_edges,
        has_concept_index,
        has_ordered,
        has_grid,
        spatial,
    )
}

/// The grid cells a bounding box overlaps, as a comma-separated list the browser
/// splices straight into `… WHERE cell IN (<here>)`. Uses the SAME
/// `ros_madair_handlers::cells_in_box` contract emit's `grid_cell` wrote with, so a
/// browser-built grid render query (`SELECT resource_id, descriptor, render_summary
/// FROM grid WHERE cell IN (…)`) hits exactly the cells the compiler's `GridBox`
/// would. Throws on a degenerate or too-large box (see `cells_in_box`).
#[wasm_bindgen]
pub fn cells_in_box(
    min_lng: f64,
    min_lat: f64,
    max_lng: f64,
    max_lat: f64,
) -> Result<String, JsError> {
    ros_madair_handlers::cells_in_box(min_lng, min_lat, max_lng, max_lat)
        .map(|cells| {
            cells
                .iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(",")
        })
        .map_err(|e| JsError::new(&e))
}

/// Parse one-or-many Arches model documents into indexed `StaticGraph`s. Mirrors
/// the native loader (`ros-madair-emit`'s `input`): deserialize, then the
/// mandatory `build_indices()` so alias/edge lookups resolve.
fn parse_graphs(graphs_json: &str) -> Result<Vec<StaticGraph>, String> {
    let val: serde_json::Value =
        serde_json::from_str(graphs_json).map_err(|e| format!("graphs JSON: {e}"))?;
    let docs = match val {
        serde_json::Value::Array(a) => a,
        other => vec![other],
    };
    let mut graphs = Vec::with_capacity(docs.len());
    for doc in docs {
        // Accept a bare graph object OR the Arches `{"graph":[{…}]}` envelope.
        let graph_val = doc
            .get("graph")
            .and_then(|g| g.get(0))
            .cloned()
            .unwrap_or(doc);
        let mut graph: StaticGraph =
            serde_json::from_value(graph_val).map_err(|e| format!("graph deserialize: {e}"))?;
        graph.build_indices();
        graphs.push(graph);
    }
    Ok(graphs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // The `#[wasm_bindgen]` entry is an ordinary Rust fn on native (the rlib), so
    // these exercise the real JSON → StaticGraph → registry → compile_query glue
    // without a JS runtime. The actual wasm-boundary smoke test is a node script
    // run against the wasm-pack artifact.

    fn graph_json() -> String {
        json!([{
            "graphid": "test-g",
            "name": "TestGraph",
            "root": { "nodeid": "root", "name": "Root", "datatype": "semantic", "graph_id": "test-g" },
            "nodes": [
                { "nodeid": "root", "name": "Root", "datatype": "semantic", "graph_id": "test-g" },
                { "nodeid": "cat-node", "name": "Category", "alias": "category",
                  "datatype": "reference", "nodegroup_id": "cat-ng",
                  "graph_id": "test-g", "is_collector": true },
            ],
            "nodegroups": [ {"nodegroupid": "cat-ng", "cardinality": "1", "parentnodegroup_id": null} ],
            "edges": [ {"domainnode_id": "root", "rangenode_id": "cat-node", "graph_id": "test-g"} ],
        }])
        .to_string()
    }

    #[test]
    fn compiles_a_concept_query_to_the_expected_sql() {
        let query = json!({
            "model": "test-g",
            "where": { "concept": { "path": "category", "op": "is", "value": "my-concept" } },
            "measures": []
        })
        .to_string();
        // has_concept_index = true (the melt is registered); nothing else.
        let sql = Compiler::new(&graph_json())
            .unwrap()
            .lower(&query, false, false, true, false, false, false)
            .expect("compile should succeed");
        assert_eq!(
            sql,
            "SELECT DISTINCT resource_id FROM concept_index \
             WHERE node_id = 'cat-node' AND concept_id = 'my-concept'"
        );
    }

    #[test]
    fn empty_where_is_all_resources_of_the_model() {
        let query = json!({ "model": "test-g", "measures": [] }).to_string();
        let sql = Compiler::new(&graph_json())
            .unwrap()
            .lower(&query, false, false, false, false, false, false)
            .unwrap();
        // Scoped to the query's model via its nodegroups (the `tiles` view spans
        // every model in the head) — not the bare all-tiles select.
        assert_eq!(
            sql,
            "SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = 'cat-ng'"
        );
    }

    #[test]
    fn unknown_model_is_a_loud_error() {
        let query = json!({ "model": "no-such-graph", "measures": [] }).to_string();
        let err = Compiler::new(&graph_json())
            .unwrap()
            .lower(&query, false, false, false, false, false, false);
        assert!(
            err.is_err(),
            "a query naming an absent model must fail, not mis-compile"
        );
    }

    #[test]
    fn missing_concept_melt_is_refused() {
        let query = json!({
            "model": "test-g",
            "where": { "concept": { "path": "category", "op": "is", "value": "x" } },
            "measures": []
        })
        .to_string();
        // has_concept_index = false → the Concept predicate cannot be served.
        let err = Compiler::new(&graph_json())
            .unwrap()
            .lower(&query, false, false, false, false, false, false);
        assert!(
            err.is_err(),
            "a Concept filter without the melt must be a typed error"
        );
    }

    const CAPS: ros_madair_compile::facet::Capabilities = ros_madair_compile::facet::Capabilities {
        has_catalog: false,
        has_edges: false,
        has_concept_index: true,
        has_ordered: false,
        has_grid: false,
        has_resources: false,
        spatial: false,
    };

    #[test]
    fn a_concept_facet_compiles_and_its_rows_decode() {
        let query = json!({ "model": "test-g", "measures": [] }).to_string();
        let facets = json!([{ "concept": { "field": "category" } }]).to_string();
        let plan = Compiler::new(&graph_json())
            .unwrap()
            .lower_facets(&query, &facets, CAPS)
            .expect("facet compile should succeed");
        assert!(plan.sql().starts_with("WITH "), "{}", plan.sql());
        assert!(plan.sql().contains("concept_index"), "{}", plan.sql());
        // `facet` / `n` as a number and as a string (BigInt mapped either way).
        let rows = json!([
            { "facet": -1, "row_kind": "total", "key": null, "label": null, "n": 5 },
            { "facet": 0, "row_kind": "bucket", "key": "c-a", "label": null, "n": "3" },
            { "facet": "0", "row_kind": "bucket", "key": "c-b", "label": null, "n": 1 },
        ]);
        // Ask the decoder which auxiliary rows it wants by trying the bare set first;
        // whatever it reports, the totals and buckets it was given must come back.
        let out = plan.assemble_json(&rows.to_string()).expect("rows decode");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["total"], 5, "{out}");
        let buckets = v["facets"][0]["buckets"].as_array().unwrap();
        assert_eq!(buckets.len(), 2, "{out}");
        assert_eq!(buckets[0]["count"], 3, "{out}");
    }

    #[test]
    fn a_facet_without_its_store_is_refused() {
        let query = json!({ "model": "test-g", "measures": [] }).to_string();
        let facets = json!([{ "concept": { "field": "category" } }]).to_string();
        let mut caps = CAPS;
        caps.has_concept_index = false;
        let err = Compiler::new(&graph_json())
            .unwrap()
            .lower_facets(&query, &facets, caps);
        assert!(err.is_err(), "a concept facet without the melt must be an error");
    }

    #[test]
    fn a_malformed_facet_row_is_an_error() {
        let query = json!({ "model": "test-g", "measures": [] }).to_string();
        let facets = json!([{ "concept": { "field": "category" } }]).to_string();
        let plan = Compiler::new(&graph_json())
            .unwrap()
            .lower_facets(&query, &facets, CAPS)
            .unwrap();
        let rows = json!([{ "facet": 0, "row_kind": "bucket", "key": "c-a", "n": {} }]);
        assert!(plan.assemble_json(&rows.to_string()).is_err());
    }
}
