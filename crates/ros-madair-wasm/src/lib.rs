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
//!
//! Full-text search (the opt-in `text_<graphid>.parquet` index): build a
//! [`TextIndex`] from the files the page has, run its `viewSql` and per-layer
//! `footerSql`, feed the footer rows back (`addFooters`), then
//! [`Compiler::compile_search`] gives the ranked statement. The view
//! composition, the tokeniser check and the BM25 statement are the native
//! reader's (`ros_madair_compile::text_search`). A `Query` with a `text` filter
//! compiles through [`Compiler::compile`] as before; call
//! [`Compiler::text_gaps`] first, since `compile` does not see the index: it
//! throws when the view is not there or a condition names only fields the index
//! does not cover, and returns the fields some layer's store lacks.
//!
//! The vocabulary detail (`concept_labels.parquet`): [`concept_labels_view_sql`]
//! gives the `CREATE VIEW concept_labels AS …` over the layers' files, composed
//! as the native reader composes it. Nothing else is needed: the view is plain
//! rows, read with ordinary SQL.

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
    /// Whether an unfiltered facet takes its base set from the entry table —
    /// decided by [`Compiler::set_layers`]; "no" until that is called.
    entry_universe: Result<(), String>,
    /// `ros_madair_compile::reference_grade` of the layers given to
    /// [`Compiler::set_layers`]; `false` until then (the statement as it always
    /// was).
    reference_grade: bool,
    /// The caller's languages, best first ([`Compiler::set_languages`]); empty
    /// until then (every label as the head's single-label stores hold it).
    languages: Vec<String>,
    /// Whether the page registered the `concept_labels` view: without it a
    /// facet's labels stay the catalogue's, whatever the languages.
    has_concept_labels: bool,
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
            entry_universe: Err(NO_LAYERS.to_string()),
            reference_grade: false,
            languages: Vec::new(),
            has_concept_labels: false,
        })
    }

    /// Set the languages this compiler answers in, best first
    /// (`languages_json`: a JSON array of language tags, `["ga", "en"]`; `[]`
    /// clears it), and say whether the page registered the `concept_labels`
    /// view ([`conceptLabelsViewSql`](concept_labels_view_sql)).
    ///
    /// What it changes, and nothing else:
    /// - [`compileFacets`](Compiler::compile_facets): each concept bucket's
    ///   `label` is the concept's preferred label in the first of these
    ///   languages it has one in (then English, then its lowest language tag),
    ///   read from `concept_labels`. Without the view, or with no languages,
    ///   the label is the catalogue's one label, as before.
    /// - [`schemaLabels`](Compiler::schema_labels): model, field and field-group
    ///   names in these languages.
    ///
    /// What it does NOT change, because the head holds one string or no
    /// language tag there: a record's display name and description
    /// (`resources.descriptor`), link titles (`render_summary`), and the text
    /// index (a posting does not record the language of the word, so
    /// [`compileSearch`](Compiler::compile_search) searches every language).
    /// A localised string of a tile (`{"en": …, "ga": …}`) is not this
    /// package's to pick: the page reads `tiles.data` and renders it.
    #[wasm_bindgen(js_name = setLanguages)]
    pub fn set_languages(
        &mut self,
        languages_json: &str,
        has_concept_labels: bool,
    ) -> Result<(), JsError> {
        self.languages = parse_languages(languages_json).map_err(|e| JsError::new(&e))?;
        self.has_concept_labels = has_concept_labels;
        Ok(())
    }

    /// The languages given to [`setLanguages`](Compiler::set_languages), as a
    /// JSON array (`[]` until it is called).
    #[wasm_bindgen(getter)]
    pub fn languages(&self) -> String {
        serde_json::to_string(&self.languages).unwrap_or_else(|_| "[]".into())
    }

    /// The names of the models and their fields in the languages given to
    /// [`setLanguages`](Compiler::set_languages), as JSON:
    ///
    /// ```json
    /// {"<graph id>": {"name": "Duine", "lang": "ga",
    ///   "fields": {"<alias>": {"name": "Ról", "lang": "ga", "from": "widget"}},
    ///   "groups": {"<nodegroup id>": {"name": "Ról", "lang": "ga", "from": "card"}}}}
    /// ```
    ///
    /// A model's name is the graph's `name`; a field's is its widget label
    /// (`cards_x_nodes_x_widgets[].label`), a field group's its card's `name`:
    /// the three places an Arches graph has a name per language. Each is the
    /// first of the languages it is written in, else English, else its lowest
    /// language tag, and `lang` is the one given. A field with no widget (or a
    /// group with no card) gets the node's `name`, which has no language:
    /// `"lang": null, "from": "node"`. Nothing here is read from the head: the
    /// graphs are the ones the page constructed this compiler with.
    #[wasm_bindgen(js_name = schemaLabels)]
    pub fn schema_labels(&self) -> String {
        self.schema_labels_value().to_string()
    }

    /// Tell the compiler what the page's layer stack is, so
    /// [`compileFacets`](Compiler::compile_facets) can choose the base set of an
    /// unfiltered facet as the native reader does
    /// (`ros_madair_compile::entry_universe`, the one rule both use).
    ///
    /// `layers_json`: a JSON array, base first, one element per registered
    /// layer: `{"manifest": <the layer's manifest.json, as an object or as its
    /// text; null if none was read>, "entryRows": <the number of rows in that
    /// layer's resources_*.parquet files; 0 if it has none; null if not
    /// counted>}`. Pass the manifest the page has JUDGED (hashes / signature),
    /// and for a slice the slice root's manifest. Leave OUT a layer that
    /// registers none of the stores a facet reads (no `tiles_*`, `resources_*`,
    /// `edges_*`, `concepts_*` or `ordered_*` file: a labels-only overlay); it
    /// cannot change the answer, and the native reader ignores it too.
    /// `entryRows` is one
    /// `SELECT count(*)` per layer — [`entry_rows_sql`] writes it — which
    /// duckdb-wasm answers from the Parquet footers.
    ///
    /// Returns `undefined` when the entry table will be used, else the reason it
    /// will not (also [`entryUniverseRefusal`](Compiler::entry_universe_refusal)):
    /// a layer with no manifest, a slice, a tiered head, or an entry table whose
    /// row count is not the manifest's count of resources with tiles. Until this
    /// is called the answer is "no": the tile-based plan, as before.
    ///
    /// It also tells the compiler when the stack has an offline slice (or a
    /// layer with no manifest): an unfiltered facet is then compiled like a
    /// filtered one, every store semijoined to the base set, because a slice's
    /// edge store holds rows of resources that have no tile. WITHOUT this call
    /// the compiler assumes there is no such layer — so a page that registers a
    /// slice must call it, or its unfiltered link facets over-count.
    #[wasm_bindgen(js_name = setLayers)]
    pub fn set_layers(&mut self, layers_json: &str) -> Result<Option<String>, JsError> {
        let (entry_universe, reference_grade) =
            entry_universe_of(layers_json).map_err(|e| JsError::new(&e))?;
        self.entry_universe = entry_universe;
        self.reference_grade = reference_grade;
        Ok(self.entry_universe.clone().err())
    }

    /// Whether `compileFacets` takes an unfiltered facet's base set from the
    /// entry table when its `entry_universe` argument is omitted.
    #[wasm_bindgen(getter, js_name = entryUniverse)]
    pub fn entry_universe(&self) -> bool {
        self.entry_universe.is_ok()
    }

    /// Why [`entryUniverse`](Compiler::entry_universe) is `false`; `undefined`
    /// when it is `true`.
    #[wasm_bindgen(getter, js_name = entryUniverseRefusal)]
    pub fn entry_universe_refusal(&self) -> Option<String> {
        self.entry_universe.clone().err()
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
    ///
    /// `entry_universe` (optional): for a query with no `where`, take "every
    /// resource of the model" from the `resources` view (the entry table, one
    /// row per resource) instead of from `tiles`. Over HTTP that is the
    /// difference between reading one small column and reading two columns of
    /// every tile row group. OMIT it and the compiler decides from the layers
    /// given to [`setLayers`](Compiler::set_layers) — yes for a stack of full
    /// heads, no for anything else, and no if `setLayers` was never called.
    /// `true` / `false` override that: pass `true` only when every row of the
    /// entry table is a resource with tiles, since `total` and `missing`
    /// otherwise count rows that `Compiler.compile` would not return (an offline
    /// slice's reference-grade resources; a resource with no tiles). Needs
    /// `has_resources`.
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
        entry_universe: Option<bool>,
    ) -> Result<FacetPlan, JsError> {
        self.lower_facets_labelled(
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
                entry_universe: entry_universe.unwrap_or(self.entry_universe.is_ok()),
                // An explicit `true` is the caller saying every entry row has
                // tiles, which a slice's reference-grade rows would contradict.
                reference_grade: self.reference_grade && entry_universe != Some(true),
            },
        )
        .map_err(|e| JsError::new(&e))
    }

    /// The ranked full-text search statement for `text`: the resources in which
    /// every term occurs, best first, as rows `(resource_id, graph_id, score)`
    /// (BM25; identical to native `DuckReader::search`). Returns `undefined` when
    /// `text` holds no term or the limit is 0: no hits, nothing to run.
    ///
    /// `options_json`: `{"fields": […], "prefix": false, "limit": 20,
    /// "model": "<graph id>", "filter": {<Query>}}`, every key optional. `fields`
    /// uses the `text` filter's wire form (`"alias"` or `{"descriptor": "name"}`);
    /// an alias needs `model` or `filter`. The capability booleans are for
    /// compiling `filter` (see the module docs). Throws when `index` cannot be
    /// searched (`TextIndex.refusal`), and when `fields` (or a `text` condition
    /// of `filter`) names only fields that no layer's text store indexes: the
    /// message names them and lists the fields that are indexed. A field only
    /// some layers index does not throw; `searchGaps` reports it.
    #[wasm_bindgen(js_name = compileSearch)]
    #[allow(clippy::too_many_arguments)]
    pub fn compile_search(
        &self,
        text: &str,
        options_json: &str,
        index: &TextIndex,
        has_catalog: bool,
        has_edges: bool,
        has_concept_index: bool,
        has_ordered: bool,
        has_grid: bool,
        spatial: bool,
    ) -> Result<Option<String>, JsError> {
        self.lower_search(
            text,
            options_json,
            index,
            [
                has_catalog,
                has_edges,
                has_concept_index,
                has_ordered,
                has_grid,
                spatial,
            ],
        )
        .map_err(|e| JsError::new(&e))
    }

    /// For the search `compileSearch(…, options_json, index, …)` compiles: the
    /// fields it names that a layer's text store does not index, as a JSON array
    /// of `{"layer": i, "store": "<graph id>", "field": "<as named>"}` — the
    /// per-field counterpart of `TextIndex.gaps`. The search still answers; what
    /// those layers hold for those fields is not in it, and the page should say
    /// so. `[]` when every named field is indexed wherever its model has a text
    /// store. Throws exactly when `compileSearch` would.
    #[wasm_bindgen(js_name = searchGaps)]
    pub fn search_gaps(&self, options_json: &str, index: &TextIndex) -> Result<String, JsError> {
        self.lower_search_full("", options_json, index, None)
            .map(|(_, gaps)| gaps_json(&gaps))
            .map_err(|e| JsError::new(&e))
    }

    /// Check a `Query` that has `text` conditions against `index` before running
    /// what `compile` / `compileFacets` gave for it (they do not see the index).
    /// Throws when the index cannot answer (`TextIndex.refusal`) or when a
    /// condition names only fields that no layer's text store indexes — it
    /// would match nothing, or under a `not` exclude nothing. Returns the field
    /// gaps as `searchGaps` does (`[]` for a query with no `text` condition).
    /// Use it in place of `TextIndex.require()`.
    #[wasm_bindgen(js_name = textGaps)]
    pub fn text_gaps(&self, query_json: &str, index: &TextIndex) -> Result<String, JsError> {
        self.query_text_gaps(query_json, index)
            .map(|gaps| gaps_json(&gaps))
            .map_err(|e| JsError::new(&e))
    }

    /// Convert a raw date / number literal to the quantized key an `ordered`
    /// facet's `boundaries` (and `Range` / `Before` / `After` filters) are
    /// expressed in, for the field `alias` of model `model` (a graph id).
    /// Returned as a decimal string, since the key is an i64.
    ///
    /// A dated value covers a span of days, so it has two keys (format 8).
    /// `end` picks one: omitted or `"lower"` gives its FIRST day (a facet
    /// boundary, a range's `lo`, the key of `before`); `"upper"` gives its LAST
    /// day (a range's `hi`, the key of `after`). `"0812"` is 0812-01-01 and
    /// 0812-12-31; "in 812" is the range from the one to the other. For a
    /// number the two are equal.
    #[wasm_bindgen(js_name = quantizeOrdered)]
    pub fn quantize_ordered(
        &self,
        model: &str,
        alias: &str,
        raw: &str,
        end: Option<String>,
    ) -> Result<String, JsError> {
        self.quantize(model, alias, raw, end.as_deref())
            .map_err(|e| JsError::new(&e))
    }
}

const NO_LAYERS: &str = "the layer stack was not given (Compiler.setLayers)";

/// [`Compiler::set_layers`]'s decision, natively testable: `Err` for malformed
/// input, else the rule's verdict and `reference_grade` of the stack.
fn entry_universe_of(layers_json: &str) -> Result<(Result<(), String>, bool), String> {
    use ros_madair_compile::EntryLayer;
    let val: serde_json::Value =
        serde_json::from_str(layers_json).map_err(|e| format!("layers JSON: {e}"))?;
    let arr = val
        .as_array()
        .ok_or("layers JSON: expected an array of layer objects")?;
    let mut layers = Vec::with_capacity(arr.len());
    for (i, layer) in arr.iter().enumerate() {
        let entry_rows = match layer.get("entryRows") {
            None | Some(serde_json::Value::Null) => None,
            // A BigInt count arrives as a string from some JSON encoders.
            Some(v) => Some(
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    .ok_or_else(|| {
                        format!("layers JSON: layer {i}: `entryRows` must be a count")
                    })?,
            ),
        };
        let manifest = match layer.get("manifest") {
            None | Some(serde_json::Value::Null) => serde_json::Value::Null,
            Some(serde_json::Value::String(text)) => serde_json::from_str(text)
                .map_err(|e| format!("layers JSON: layer {i}: manifest text: {e}"))?,
            Some(v) => v.clone(),
        };
        layers.push(EntryLayer::from_manifest_json(&manifest, entry_rows));
    }
    Ok((
        ros_madair_compile::entry_universe(&layers),
        ros_madair_compile::reference_grade(&layers),
    ))
}

/// `SELECT count(*)` over one layer's entry-table files (`files_json`: a JSON
/// array of the `resources_*.parquet` URLs / registered names): the `entryRows`
/// [`Compiler::set_layers`] wants, as column `n`. duckdb-wasm answers it from
/// the Parquet footers. `undefined` for an empty list (the count is then 0).
#[wasm_bindgen(js_name = entryRowsSql)]
pub fn entry_rows_sql(files_json: &str) -> Result<Option<String>, JsError> {
    let files: Vec<String> =
        serde_json::from_str(files_json).map_err(|e| JsError::new(&format!("files JSON: {e}")))?;
    if files.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "SELECT count(*)::BIGINT AS n FROM read_parquet({}, union_by_name=true)",
        ros_madair_compile::text_search::file_list(&files)
    )))
}

/// Split text exactly as the text index does (case and diacritics folded, no
/// stemming, no stop words): the terms a search for `text` looks up.
#[wasm_bindgen]
pub fn tokenize(text: &str) -> Vec<String> {
    ros_madair_handlers::text::tokenize(text)
}

/// The id of the tokeniser this build implements; a text store written with
/// another one is refused ([`TextIndex::add_footers`]).
#[wasm_bindgen(js_name = textTokenizerId)]
pub fn text_tokenizer_id() -> String {
    ros_madair_handlers::text::TOKENIZER_ID.to_string()
}

/// The page's text index over a stack of layers (base first): how to register
/// it, whether it can be searched, and its statistics.
///
/// `layers_json` is a JSON array, one object per layer:
/// `{"text": [urls], "tiles": [urls], "resources": [urls], "tilesHive": false,
///   "compose": <the layer's manifest.compose, or absent>}`
/// (every key optional). `tiles` / `resources` are needed even for a layer with
/// no text store: they are what hides the text of a record an overlay re-emits,
/// and what reveals a layer that holds records but no index (`gaps`).
///
/// `compose` is how the layer composes with those below it (absent = edit).
/// Under a CONTRIBUTING layer the postings below it are hidden tile by tile,
/// which needs their `tile_id` column: run `tileIdSql(i)` for each layer with a
/// text store and pass its two answers to `setTileId(i, hasColumn, anySet)`
/// before reading `viewSql` or compiling a search. A layer not so marked is treated as lacking the column (its
/// postings are then hidden by `(resource, nodegroup)`, as under an edit
/// layer). If `prepareSql` is not empty, run its statements before the view.
#[wasm_bindgen]
pub struct TextIndex {
    layers: Vec<ros_madair_compile::text_search::TextLayer>,
    footers_read: Vec<bool>,
    refusal: Option<String>,
    stats: ros_madair_handlers::text::TextStats,
    /// Which fields each layer's stores index (from the footers).
    coverage: ros_madair_compile::text_search::TextCoverage,
}

#[wasm_bindgen]
impl TextIndex {
    #[wasm_bindgen(constructor)]
    pub fn new(layers_json: &str) -> Result<TextIndex, JsError> {
        Self::parse(layers_json).map_err(|e| JsError::new(&e))
    }

    /// `CREATE VIEW text_index AS …` over the layers, or `undefined` when no
    /// layer has a text store (then there is nothing to search).
    #[wasm_bindgen(getter, js_name = viewSql)]
    pub fn view_sql(&self) -> Option<String> {
        ros_madair_compile::text_search::text_index_select(
            &self.layers,
            // No tier enforcement in the browser runtime (see `Compiler::lower`).
            &std::collections::HashSet::new(),
        )
        .map(|select| format!("CREATE VIEW text_index AS {select}"))
    }

    /// The statements to run BEFORE creating the view (a JSON array of SQL
    /// strings; `[]` for most stacks): what `LayerStack.prepareSql` returns for
    /// the same layers. Idempotent, so running both is harmless.
    #[wasm_bindgen(getter, js_name = prepareSql)]
    pub fn prepare_sql(&self) -> String {
        let statements = ros_madair_compile::text_search::text_stack(&self.layers).prepare_sql();
        serde_json::to_string(&statements).unwrap_or_else(|_| "[]".to_string())
    }

    /// The statement that says what layer `layer`'s text files hold of the
    /// `tile_id` column, from their footers — one row, two booleans:
    /// `has_column`, `any_set` — or `undefined` for a layer with no text store.
    /// Pass both to `setTileId`.
    #[wasm_bindgen(js_name = tileIdSql)]
    pub fn tile_id_sql(&self, layer: usize) -> Option<String> {
        let files = &self.layers.get(layer)?.text_files;
        (!files.is_empty()).then(|| ros_madair_compile::text_search::has_tile_id_sql(files))
    }

    /// Record what `tileIdSql(layer)` answered: whether the layer's text files
    /// carry `tile_id` (`has_column`: what a contributing layer above hides its
    /// postings by) and whether any posting has one (`any_set`: a field may then
    /// have a posting per tile, and `compileSearch` sums them).
    #[wasm_bindgen(js_name = setTileId)]
    pub fn set_tile_id(&mut self, layer: usize, has_column: bool, any_set: bool) {
        if let Some(l) = self.layers.get_mut(layer) {
            l.has_tile_id = has_column;
            l.tile_ids_set = has_column && any_set;
        }
    }

    /// Number of layers.
    #[wasm_bindgen(getter, js_name = layerCount)]
    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    /// The statement reading layer `layer`'s tokeniser id and statistics from
    /// its files' footers (columns `file_name`, `key`, `value`), or `undefined`
    /// for a layer with no text store. Run it and pass the rows to `addFooters`.
    #[wasm_bindgen(js_name = footerSql)]
    pub fn footer_sql(&self, layer: usize) -> Option<String> {
        let files = &self.layers.get(layer)?.text_files;
        (!files.is_empty()).then(|| ros_madair_compile::text_search::footer_sql(files))
    }

    /// Record layer `layer`'s footer rows (a JSON array of
    /// `{file_name, key, value}`). A store from another tokeniser, or without
    /// readable statistics, makes the index refuse searches (`refusal`); it does
    /// not throw. Throws only on malformed input.
    #[wasm_bindgen(js_name = addFooters)]
    pub fn add_footers(&mut self, layer: usize, rows_json: &str) -> Result<(), JsError> {
        self.add_footer_rows(layer, rows_json)
            .map_err(|e| JsError::new(&e))
    }

    /// The layers holding records that no text store covers, as a JSON array of
    /// `{"layer": i, "store": "<graph id>"}`. A search still answers; these
    /// records are simply not in it, and the page should say so.
    #[wasm_bindgen(getter)]
    pub fn gaps(&self) -> String {
        let gaps: Vec<serde_json::Value> = ros_madair_compile::text_search::text_gaps(&self.layers)
            .into_iter()
            .map(|g| serde_json::json!({ "layer": g.layer, "store": g.store }))
            .collect();
        serde_json::Value::Array(gaps).to_string()
    }

    /// Why text queries cannot be answered, or `undefined` when they can: no
    /// text store, footers not yet supplied, or a refused store.
    #[wasm_bindgen(getter)]
    pub fn refusal(&self) -> Option<String> {
        self.check().err()
    }

    /// Throw unless text queries can be answered. Call before running a `Query`
    /// that has a `text` filter.
    #[wasm_bindgen]
    pub fn require(&self) -> Result<(), JsError> {
        self.check().map_err(|e| JsError::new(&e))
    }

    /// The statistics added up over the layers (`{"docs":…, "fields":{…}}`).
    #[wasm_bindgen(getter)]
    pub fn stats(&self) -> String {
        serde_json::to_string(&self.stats).unwrap_or_else(|_| "{}".to_string())
    }
}

impl TextIndex {
    fn parse(layers_json: &str) -> Result<TextIndex, String> {
        use ros_madair_compile::text_search::{file_list, store_stem, TextLayer};
        let val: serde_json::Value =
            serde_json::from_str(layers_json).map_err(|e| format!("layers JSON: {e}"))?;
        let arr = val
            .as_array()
            .ok_or("layers JSON: expected an array of layer objects")?;
        let urls = |layer: &serde_json::Value, key: &str| -> Result<Vec<String>, String> {
            match layer.get(key) {
                None | Some(serde_json::Value::Null) => Ok(Vec::new()),
                Some(serde_json::Value::Array(a)) => a
                    .iter()
                    .map(|u| {
                        u.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| format!("layers JSON: `{key}` must hold strings"))
                    })
                    .collect(),
                Some(_) => Err(format!("layers JSON: `{key}` must be an array")),
            }
        };
        // The store of a file: the `<X>` of the first `tiles_<X>` / `resources_<X>`
        // path segment (a partitioned model is `tiles_<X>/nodegroup_id=…/…`).
        let stem = |url: &str, prefix: &str| -> Option<String> {
            url.split(['/', '\\'])
                .find(|seg| seg.starts_with(prefix))
                .and_then(|seg| store_stem(seg, prefix))
        };
        let mut layers = Vec::with_capacity(arr.len());
        for layer in arr {
            let text_files = urls(layer, "text")?;
            let tiles = urls(layer, "tiles")?;
            let resources = urls(layer, "resources")?;
            let hive = layer
                .get("tilesHive")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let stores = tiles
                .iter()
                .filter_map(|u| stem(u, "tiles_"))
                .chain(resources.iter().filter_map(|u| stem(u, "resources_")))
                .collect();
            let src = |files: &[String], hive: bool| {
                let list = file_list(files);
                if hive {
                    format!("read_parquet({list}, hive_partitioning=true, union_by_name=true)")
                } else {
                    format!("read_parquet({list}, union_by_name=true)")
                }
            };
            layers.push(TextLayer {
                tiles_src: (!tiles.is_empty()).then(|| src(&tiles, hive)),
                resources_src: (!resources.is_empty()).then(|| src(&resources, false)),
                text_files,
                stores,
                compose: layer_compose(layer)?,
                has_tile_id: false,
                tile_ids_set: false,
            });
        }
        Ok(TextIndex {
            footers_read: vec![false; layers.len()],
            layers,
            refusal: None,
            stats: Default::default(),
            coverage: Default::default(),
        })
    }

    fn add_footer_rows(&mut self, layer: usize, rows_json: &str) -> Result<(), String> {
        let files = &self
            .layers
            .get(layer)
            .ok_or_else(|| format!("no layer {layer} (there are {})", self.layers.len()))?
            .text_files;
        if self.footers_read[layer] {
            return Err(format!("layer {layer}: footers were already supplied"));
        }
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(rows_json).map_err(|e| format!("footer rows JSON: {e}"))?;
        let mut decoded = Vec::with_capacity(rows.len());
        for row in &rows {
            let col = |name: &str| -> Result<String, String> {
                row.get(name)
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| {
                        format!("footer row: `{name}` is missing or not a string: {row}")
                    })
            };
            decoded.push((col("file_name")?, col("key")?, col("value")?));
        }
        let refusal = ros_madair_compile::text_search::read_footers(
            layer,
            files,
            decoded,
            &mut self.stats,
            &mut self.coverage,
        );
        if let Some(why) = refusal {
            self.refusal.get_or_insert(why);
        }
        self.footers_read[layer] = true;
        Ok(())
    }

    /// `Ok` when a text query can be answered; the reason otherwise.
    fn check(&self) -> Result<(), String> {
        if let Some(why) = &self.refusal {
            return Err(format!("text search refused: {why}"));
        }
        if self.layers.iter().all(|l| l.text_files.is_empty()) {
            return Err(
                "text search needs the native text index — none of the registered layers \
                 has a text_*.parquet (emit with --text-index)"
                    .to_string(),
            );
        }
        for (i, layer) in self.layers.iter().enumerate() {
            if !layer.text_files.is_empty() && !self.footers_read[i] {
                return Err(format!(
                    "text search refused: layer {i}'s footers have not been supplied \
                     (run footerSql({i}) and pass the rows to addFooters) — the tokeniser \
                     is unchecked"
                ));
            }
        }
        Ok(())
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

/// A JSON array of language tags, as [`Compiler::set_languages`] takes it.
fn parse_languages(languages_json: &str) -> Result<Vec<String>, String> {
    let v: Vec<String> = serde_json::from_str(languages_json)
        .map_err(|e| format!("languages JSON (an array of language tags): {e}"))?;
    Ok(v.into_iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

/// The text of a translatable string in the first of `languages` it has, else
/// English, else its lowest language tag (never the map's iteration order),
/// with the tag given.
fn pick_translation(
    translations: &std::collections::HashMap<String, String>,
    languages: &[String],
) -> Option<(String, String)> {
    let under = |want: &str| {
        let mut hits: Vec<(&String, &String)> = translations
            .iter()
            .filter(|(k, _)| k.as_str() == want || k.starts_with(&format!("{want}-")))
            .collect();
        hits.sort();
        hits.first().map(|(k, v)| ((*k).clone(), (*v).clone()))
    };
    languages
        .iter()
        .find_map(|l| under(l))
        .or_else(|| under("en"))
        .or_else(|| {
            let mut all: Vec<(&String, &String)> = translations.iter().collect();
            all.sort();
            all.first().map(|(k, v)| ((*k).clone(), (*v).clone()))
        })
}

/// `SELECT concept_id, label, lang FROM …`: every concept's preferred label in
/// the first of the given languages it has one in (then English, then its
/// lowest language tag), over the `concept_labels` view
/// ([`conceptLabelsViewSql`](concept_labels_view_sql)); `lang` is the language
/// of the label given, so the page can show when it fell back.
/// `languages_json` is a JSON array of language tags, best first. The rule is
/// `ros_madair_compile::concept_labels::preferred_labels_select`, which is
/// also what a facet's labels use after [`Compiler::set_languages`].
#[wasm_bindgen(js_name = preferredLabelsSql)]
pub fn preferred_labels_sql(languages_json: &str) -> Result<String, JsError> {
    let languages = parse_languages(languages_json).map_err(|e| JsError::new(&e))?;
    let refs: Vec<&str> = languages.iter().map(String::as_str).collect();
    Ok(ros_madair_compile::concept_labels::preferred_labels_select(
        &refs,
    ))
}

impl Compiler {
    /// [`lower_facets`](Self::lower_facets), then the labels in this compiler's
    /// languages where the page has the view they are read from.
    fn lower_facets_labelled(
        &self,
        query_json: &str,
        facets_json: &str,
        caps: ros_madair_compile::facet::Capabilities,
    ) -> Result<FacetPlan, String> {
        let plan = self.lower_facets(query_json, facets_json, caps)?;
        if self.languages.is_empty() || !self.has_concept_labels {
            return Ok(plan);
        }
        let refs: Vec<&str> = self.languages.iter().map(String::as_str).collect();
        Ok(FacetPlan {
            inner: plan.inner.with_label_languages(&refs),
        })
    }

    /// The value behind [`Compiler::schema_labels`].
    fn schema_labels_value(&self) -> serde_json::Value {
        use serde_json::json;
        let named = |t: &std::collections::HashMap<String, String>, from: &str| {
            pick_translation(t, &self.languages)
                .filter(|(_, text)| !text.is_empty())
                .map(|(lang, name)| json!({"name": name, "lang": lang, "from": from}))
        };
        let mut out = serde_json::Map::new();
        for g in &self.graphs {
            let model = named(&g.name.translations, "graph")
                .unwrap_or_else(|| json!({"name": "", "lang": null, "from": "graph"}));
            let mut fields = serde_json::Map::new();
            let mut groups = serde_json::Map::new();
            for n in &g.nodes {
                let Some(alias) = n.alias.as_deref().filter(|a| !a.is_empty()) else {
                    continue;
                };
                let widget = g
                    .cards_x_nodes_x_widgets
                    .iter()
                    .flatten()
                    .find(|w| w.node_id == n.nodeid)
                    .and_then(|w| named(&w.label.translations, "widget"));
                fields.insert(
                    alias.to_string(),
                    widget.unwrap_or_else(|| json!({"name": n.name, "lang": null, "from": "node"})),
                );
                if n.nodegroup_id.as_deref() == Some(n.nodeid.as_str()) {
                    let card = g
                        .cards
                        .iter()
                        .flatten()
                        .find(|c| c.nodegroup_id == n.nodeid)
                        .and_then(|c| named(&c.name.translations, "card"));
                    groups.insert(
                        n.nodeid.clone(),
                        card.unwrap_or_else(
                            || json!({"name": n.name, "lang": null, "from": "node"}),
                        ),
                    );
                }
            }
            let mut m = model;
            m["fields"] = serde_json::Value::Object(fields);
            m["groups"] = serde_json::Value::Object(groups);
            out.insert(g.graphid.clone(), m);
        }
        serde_json::Value::Object(out)
    }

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

    /// The pure core of [`Compiler::compile_search`].
    fn lower_search(
        &self,
        text: &str,
        options_json: &str,
        index: &TextIndex,
        caps: [bool; 6],
    ) -> Result<Option<String>, String> {
        self.lower_search_full(text, options_json, index, Some(caps))
            .map(|(sql, _)| sql)
    }

    /// The pure core of [`Compiler::text_gaps`].
    fn query_text_gaps(
        &self,
        query_json: &str,
        index: &TextIndex,
    ) -> Result<Vec<ros_madair_compile::text_search::TextFieldGap>, String> {
        let query: Query =
            serde_json::from_str(query_json).map_err(|e| format!("query JSON: {e}"))?;
        if !query
            .r#where
            .as_ref()
            .is_some_and(ros_madair_query::uses_text)
        {
            return Ok(Vec::new());
        }
        index.check()?;
        let graph_refs: Vec<&StaticGraph> = self.graphs.iter().collect();
        ros_madair_compile::text_search::check_query_fields(
            &index.layers,
            &index.coverage,
            &query,
            self.primary(&query)?,
            &graph_refs,
            &ros_madair_query::OntologyExpansion::default(),
            &std::collections::HashSet::new(),
        )
    }

    /// The statement and the field gaps of one search. `caps`: `None` to check
    /// only (the filter is then not compiled, and no statement is returned).
    fn lower_search_full(
        &self,
        text: &str,
        options_json: &str,
        index: &TextIndex,
        caps: Option<[bool; 6]>,
    ) -> Result<
        (
            Option<String>,
            Vec<ros_madair_compile::text_search::TextFieldGap>,
        ),
        String,
    > {
        index.check()?;
        let opts: serde_json::Value = if options_json.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(options_json).map_err(|e| format!("options JSON: {e}"))?
        };
        if !opts.is_object() {
            return Err("options JSON: expected an object".to_string());
        }
        for key in opts.as_object().into_iter().flat_map(|o| o.keys()) {
            if !["fields", "prefix", "limit", "model", "filter"].contains(&key.as_str()) {
                return Err(format!("options JSON: unknown key `{key}`"));
            }
        }
        let fields: Vec<ros_madair_query::TextField> = match opts.get("fields") {
            None | Some(serde_json::Value::Null) => Vec::new(),
            Some(v) => serde_json::from_value(v.clone())
                .map_err(|e| format!("options JSON: `fields`: {e}"))?,
        };
        let prefix = match opts.get("prefix") {
            None | Some(serde_json::Value::Null) => false,
            Some(v) => v
                .as_bool()
                .ok_or("options JSON: `prefix` must be a boolean")?,
        };
        let limit = match opts.get("limit") {
            None | Some(serde_json::Value::Null) => 20,
            Some(v) => v
                .as_u64()
                .ok_or("options JSON: `limit` must be a non-negative integer")?
                as usize,
        };
        let model = match opts.get("model") {
            None | Some(serde_json::Value::Null) => None,
            Some(v) => {
                let id = v
                    .as_str()
                    .ok_or("options JSON: `model` must be a graph id")?;
                Some(
                    self.graphs
                        .iter()
                        .find(|g| g.graphid == id)
                        .ok_or_else(|| {
                            format!("model '{id}' is not among the supplied graph(s)")
                        })?,
                )
            }
        };
        let filter: Option<Query> = match opts.get("filter") {
            None | Some(serde_json::Value::Null) => None,
            Some(v) => Some(
                serde_json::from_value(v.clone())
                    .map_err(|e| format!("options JSON: `filter`: {e}"))?,
            ),
        };
        // The fields named — the search's own and those of the filter's `text`
        // conditions — must be in the index somewhere, else this is refused.
        let graph_refs: Vec<&StaticGraph> = self.graphs.iter().collect();
        let no_cut = std::collections::HashSet::new();
        let filter_graph = match &filter {
            Some(query) => Some(self.primary(query)?),
            None => None,
        };
        let mut gaps = ros_madair_compile::text_search::check_search_fields(
            &index.layers,
            &index.coverage,
            &fields,
            model.or(filter_graph),
            model,
            &graph_refs,
            &no_cut,
        )?;
        if let (Some(query), Some(primary)) = (&filter, filter_graph) {
            for gap in ros_madair_compile::text_search::check_query_fields(
                &index.layers,
                &index.coverage,
                query,
                primary,
                &graph_refs,
                &ros_madair_query::OntologyExpansion::default(),
                &no_cut,
            )? {
                if !gaps.contains(&gap) {
                    gaps.push(gap);
                }
            }
        }
        let Some(caps) = caps else {
            return Ok((None, gaps));
        };
        let (filter_select, filter_graph) = match &filter {
            Some(query) => {
                let primary = self.primary(query)?;
                let [has_catalog, has_edges, has_concept_index, has_ordered, has_grid, spatial] =
                    caps;
                let select = ros_madair_compile::compile_query(
                    query,
                    primary,
                    &graph_refs,
                    &self.registry,
                    has_catalog,
                    has_edges,
                    has_concept_index,
                    has_ordered,
                    has_grid,
                    spatial,
                    &std::collections::HashSet::new(),
                )
                .map_err(|e| e.0)?;
                (Some(select), Some(primary))
            }
            None => (None, None),
        };
        ros_madair_compile::text_search::search_sql(&ros_madair_compile::text_search::SearchSpec {
            text,
            fields: &fields,
            prefix,
            limit,
            model,
            path_graph: model.or(filter_graph),
            filter_select: filter_select.as_deref(),
            stats: &index.stats,
            excluded_nodegroups: &std::collections::HashSet::new(),
            split_postings: ros_madair_compile::text_search::split_postings(&index.layers),
        })
        .map(|sql| (sql, gaps))
        .map_err(|e| e.0)
    }

    fn quantize(
        &self,
        model: &str,
        alias: &str,
        raw: &str,
        end: Option<&str>,
    ) -> Result<String, String> {
        let graph = self
            .graphs
            .iter()
            .find(|g| g.graphid == model)
            .ok_or_else(|| format!("model '{model}' is not among the supplied graph(s)"))?;
        let upper = match end {
            None | Some("lower") => false,
            Some("upper") => true,
            Some(other) => {
                return Err(format!("end must be \"lower\" or \"upper\", not '{other}'"))
            }
        };
        ros_madair_compile::facet::quantize_ordered_bounds(graph, alias, &self.registry, raw)
            .map(|(lo, hi)| if upper { hi } else { lo }.to_string())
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

/// `[{"layer": i, "store": "…", "field": "…"}]`.
fn gaps_json(gaps: &[ros_madair_compile::text_search::TextFieldGap]) -> String {
    serde_json::Value::Array(
        gaps.iter()
            .map(|g| serde_json::json!({ "layer": g.layer, "store": g.store, "field": g.field }))
            .collect(),
    )
    .to_string()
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

/// `CREATE VIEW concept_labels AS …` over the layers' `concept_labels.parquet`
/// files — the vocabulary detail (collection membership, every label in every
/// language, scope notes) as the native reader composes it
/// (`ros_madair_compile::concept_labels`: the topmost layer wins per
/// (collection, concept, language) for preferred labels, notes and collection
/// labels; alternative and hidden labels are the union). `undefined` when no
/// layer has the file — then there is no view.
///
/// `layers_json` is a JSON array, one entry per layer (base first): the URL of
/// that layer's `concept_labels.parquet`, an array of URLs, or `null` / `[]` for
/// a layer without one. The page names the files (from each layer's manifest
/// artifact list), as it does for every other store. Throws on malformed JSON.
#[wasm_bindgen(js_name = conceptLabelsViewSql)]
pub fn concept_labels_view_sql(layers_json: &str) -> Result<Option<String>, JsError> {
    concept_labels_view(layers_json).map_err(|e| JsError::new(&e))
}

/// A layer object's `compose` key: the layer's `manifest.compose`, verbatim
/// (absent or `null` = edit).
fn layer_compose(
    layer: &serde_json::Value,
) -> Result<ros_madair_handlers::compose::LayerCompose, String> {
    match layer.get("compose") {
        None | Some(serde_json::Value::Null) => Ok(Default::default()),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| format!("layers JSON: `compose` is not a manifest compose block: {e}")),
    }
}

/// **The layered views of a stack of heads**: the `CREATE VIEW` statements
/// that compose the layers' stores as the native reader's `open_layers` /
/// `open_http_layers` does (`ros_madair_compile::layering`), each layer hiding
/// what is below it as its manifest declares (`compose`: edit, the default, or
/// contribute).
///
/// `layers_json` is a JSON array, base first, one object per layer:
///
/// ```json
/// {"compose": <manifest.compose or absent>,
///  "tiles": [urls], "tilesHive": false,
///  "edges": [urls], "redges": [urls], "concepts": [urls], "ordered": [urls],
///  "grid": [urls], "resources": [urls]}
/// ```
///
/// every key optional; the page names the files from each layer's manifest
/// artifact list (`concepts` are the melted `concepts_<graph>.parquet` stores,
/// not `concept_catalog.parquet`). Run `prepareSql`'s statements, then
/// `viewsSql`'s. The views are `tiles`, `edges`, `edges_rev`, `concept_index`,
/// `ordered_index`, `grid`, `resources` — those with a file in some layer.
///
/// NOT built here: the text index (`TextIndex`, which takes the same `compose`
/// key), the vocabulary labels (`conceptLabelsViewSql`), the concept catalogue
/// (`concepts`: for more than one catalogue layer the native reader reads the
/// catalogues to band them, which is not SQL text), the per-layer relationship
/// summaries, and any tier refusal (the browser runtime enforces none).
#[wasm_bindgen]
pub struct LayerStack {
    stack: ros_madair_compile::layering::Stack,
    /// Per store, the `(rank, source)` of the layers that hold it.
    stores: Vec<(&'static str, Vec<(usize, String)>)>,
}

/// `(JSON key, view name)` of the stores a [`LayerStack`] composes besides tiles.
const STACK_STORES: [(&str, &str); 6] = [
    ("edges", "edges"),
    ("redges", "edges_rev"),
    ("concepts", "concept_index"),
    ("ordered", "ordered_index"),
    ("grid", "grid"),
    ("resources", "resources"),
];

#[wasm_bindgen]
impl LayerStack {
    #[wasm_bindgen(constructor)]
    pub fn new(layers_json: &str) -> Result<LayerStack, JsError> {
        Self::parse(layers_json).map_err(|e| JsError::new(&e))
    }

    /// The statements to run BEFORE the views, as a JSON array of SQL strings.
    /// Empty unless a contributing layer declares nested cardinality-1
    /// nodegroups: then they build the temp table the views read
    /// (`_rm_hidden_tiles`), reading that layer's tile keys and probing the
    /// lower layers' for those nodegroups.
    #[wasm_bindgen(getter, js_name = prepareSql)]
    pub fn prepare_sql(&self) -> String {
        serde_json::to_string(&self.stack.prepare_sql()).unwrap_or_else(|_| "[]".to_string())
    }

    /// The `CREATE VIEW` statements, as a JSON array of SQL strings.
    #[wasm_bindgen(getter, js_name = viewsSql)]
    pub fn views_sql(&self) -> String {
        serde_json::to_string(&self.views()).unwrap_or_else(|_| "[]".to_string())
    }

    /// Whether some layer above the base contributes (so the tile-keyed forms
    /// of the views are in use).
    #[wasm_bindgen(getter)]
    pub fn contributing(&self) -> bool {
        self.stack.any_contributing()
    }
}

impl LayerStack {
    fn parse(layers_json: &str) -> Result<LayerStack, String> {
        use ros_madair_compile::layering::{Layer, Stack};
        use ros_madair_compile::text_search::file_list;
        let val: serde_json::Value =
            serde_json::from_str(layers_json).map_err(|e| format!("layers JSON: {e}"))?;
        let arr = val
            .as_array()
            .ok_or("layers JSON: expected an array of layer objects")?;
        let src =
            |layer: &serde_json::Value, key: &str, hive: bool| -> Result<Option<String>, String> {
                let urls: Vec<String> = match layer.get(key) {
                    None | Some(serde_json::Value::Null) => Vec::new(),
                    Some(serde_json::Value::Array(a)) => a
                        .iter()
                        .map(|u| {
                            u.as_str()
                                .map(str::to_string)
                                .ok_or_else(|| format!("layers JSON: `{key}` must hold strings"))
                        })
                        .collect::<Result<_, _>>()?,
                    Some(_) => return Err(format!("layers JSON: `{key}` must be an array")),
                };
                if urls.is_empty() {
                    return Ok(None);
                }
                let list = file_list(&urls);
                Ok(Some(if hive {
                    format!("read_parquet({list}, hive_partitioning=true, union_by_name=true)")
                } else {
                    format!("read_parquet({list}, union_by_name=true)")
                }))
            };
        let mut layers = Vec::with_capacity(arr.len());
        let mut stores: Vec<(&'static str, Vec<(usize, String)>)> = STACK_STORES
            .iter()
            .map(|(_, view)| (*view, Vec::new()))
            .collect();
        for (rank, layer) in arr.iter().enumerate() {
            let hive = layer
                .get("tilesHive")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            layers.push(Layer {
                rank,
                compose: layer_compose(layer)?,
                tiles: src(layer, "tiles", hive)?,
            });
            for (i, (key, _)) in STACK_STORES.iter().enumerate() {
                if let Some(s) = src(layer, key, false)? {
                    stores[i].1.push((rank, s));
                }
            }
        }
        Ok(LayerStack {
            stack: Stack::new(layers),
            stores,
        })
    }

    fn views(&self) -> Vec<String> {
        use ros_madair_compile::layering::{shadow_set_union, EDGE_KEYS, MELT_KEYS};
        let mut out = Vec::new();
        if self.stack.layers().iter().any(|l| l.tiles.is_some()) {
            out.push(format!(
                "CREATE VIEW tiles AS {}",
                self.stack.tiles_select()
            ));
        }
        for (view, layers) in &self.stores {
            if layers.is_empty() {
                continue;
            }
            let select = match *view {
                "edges" | "edges_rev" => self.stack.derived_select(layers, EDGE_KEYS, "*"),
                "concept_index" | "ordered_index" => {
                    self.stack.derived_select(layers, MELT_KEYS, "*")
                }
                // One row per resource: the topmost layer's, whatever the modes.
                _ => shadow_set_union(layers, &["resource_id"], "*"),
            };
            out.push(format!("CREATE VIEW {view} AS {select}"));
        }
        out
    }
}

/// The pure core of [`concept_labels_view_sql`] (a `JsError` cannot be built off
/// wasm, so the tests call this).
fn concept_labels_view(layers_json: &str) -> Result<Option<String>, String> {
    let val: serde_json::Value =
        serde_json::from_str(layers_json).map_err(|e| format!("layers JSON: {e}"))?;
    let arr = val
        .as_array()
        .ok_or("layers JSON: expected an array, one entry per layer")?;
    let mut layers: Vec<Vec<String>> = Vec::with_capacity(arr.len());
    for layer in arr {
        layers.push(match layer {
            serde_json::Value::Null => Vec::new(),
            serde_json::Value::String(url) => vec![url.clone()],
            serde_json::Value::Array(urls) => urls
                .iter()
                .map(|u| {
                    u.as_str()
                        .map(str::to_string)
                        .ok_or("layers JSON: a layer's files must be strings")
                })
                .collect::<Result<_, _>>()?,
            _ => return Err("layers JSON: a layer is a URL, an array of URLs, or null".into()),
        });
    }
    Ok(
        ros_madair_compile::concept_labels::concept_labels_select(&layers)
            .map(|select| format!("CREATE VIEW concept_labels AS {select}")),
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
    fn compiles_has_value_and_its_negation_as_the_native_compiler_does() {
        // The same lowering `ros-madair-duck` runs: a concept field's presence
        // is its rows in the melted store; "has no value" is the model minus those.
        let lower = |w: serde_json::Value, concept_index: bool| {
            let query = json!({"model": "test-g", "where": w, "measures": []}).to_string();
            Compiler::new(&graph_json())
                .unwrap()
                .lower(&query, false, false, concept_index, false, false, false)
                .expect("compile should succeed")
        };
        let has = json!({"has_value": {"path": "category"}});
        assert_eq!(
            lower(has.clone(), true),
            "SELECT DISTINCT resource_id FROM concept_index WHERE node_id = 'cat-node'"
        );
        assert_eq!(
            lower(json!({"not": has.clone()}), true),
            "SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = 'cat-ng' EXCEPT \
             (SELECT DISTINCT resource_id FROM concept_index WHERE node_id = 'cat-node')"
        );
        // A head with no concept store still answers, from the tile rows.
        let scan = lower(has, false);
        assert!(
            scan.starts_with("SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = 'cat-ng' AND (json_extract(data, '$.\"cat-node\"') IS NOT NULL"),
            "{scan}"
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
        entry_universe: false,
        reference_grade: false,
    };

    #[test]
    fn the_facet_base_follows_the_layers_unless_overridden() {
        let head = |tiled: u64| {
            json!({"format_version": 8, "base_uri": "x", "handlers": [], "artifacts": [],
                   "models": [{"slug": "test-g", "graph_id": "test-g",
                               "spine_table": "tiles_test_g", "resource_count": tiled}]})
        };
        let layers = |v: serde_json::Value| entry_universe_of(&v.to_string()).unwrap().0;
        assert_eq!(
            layers(json!([{"manifest": head(5), "entryRows": 5}])),
            Ok(())
        );
        // The manifest as text, the count as a string (a BigInt).
        assert_eq!(
            layers(json!([{"manifest": head(5).to_string(), "entryRows": "5"}])),
            Ok(())
        );
        assert_eq!(
            layers(
                json!([{"manifest": head(5), "entryRows": 5}, {"manifest": head(2), "entryRows": 2}])
            ),
            Ok(())
        );
        for (stack, why) in [
            (json!([{"manifest": head(5), "entryRows": 6}]), "6 rows"),
            (json!([{"manifest": head(5)}]), "not known"),
            (
                json!([{"manifest": null, "entryRows": 5}]),
                "without a judged manifest",
            ),
            (
                json!([{"manifest": head(5), "entryRows": 5},
                       {"manifest": {"kind": "offline-slice", "layers": []}, "entryRows": 9}]),
                "layer 1 is an offline slice",
            ),
            (
                json!([{"manifest": {"tier": {"name": "public"}, "models": []}, "entryRows": 0}]),
                "tiered head",
            ),
            (json!([]), "no layer"),
        ] {
            let e = layers(stack).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
        assert!(entry_universe_of("{}").is_err(), "not an array");

        // And what the compiler does with it: the statement's base set.
        let query = json!({ "model": "test-g", "measures": [] }).to_string();
        let facets = json!([{ "concept": { "field": "category" } }]).to_string();
        let caps = |entry_universe| ros_madair_compile::facet::Capabilities {
            has_resources: true,
            entry_universe,
            ..CAPS
        };
        let mut c = Compiler::new(&graph_json()).unwrap();
        let from_entry = |c: &Compiler, explicit: Option<bool>| {
            // What `compileFacets` passes for its trailing argument.
            let flag = explicit.unwrap_or(c.entry_universe.is_ok());
            c.lower_facets(&query, &facets, caps(flag))
                .unwrap()
                .sql()
                .contains("FROM resources WHERE")
        };
        assert!(!c.entry_universe(), "nothing known until setLayers");
        assert!(c.entry_universe_refusal().unwrap().contains("setLayers"));
        assert!(!from_entry(&c, None));
        assert!(from_entry(&c, Some(true)), "the override");
        (c.entry_universe, c.reference_grade) =
            entry_universe_of(&json!([{"manifest": head(5), "entryRows": 5}]).to_string()).unwrap();
        assert!(!c.reference_grade);
        assert!(c.entry_universe() && c.entry_universe_refusal().is_none());
        assert!(from_entry(&c, None), "a full head: the entry table");
        assert!(!from_entry(&c, Some(false)), "the override");

        // A slice in the stack: the unfiltered statement is the filtered one's
        // (the store semijoined to the base set), unless the caller overrides.
        let slice = json!([{"manifest": head(5), "entryRows": 5},
                           {"manifest": {"kind": "offline-slice", "layers": []}, "entryRows": 9}]);
        let (verdict, reference_grade) = entry_universe_of(&slice.to_string()).unwrap();
        assert!(verdict.is_err() && reference_grade);
        let semijoined = |reference_grade| {
            c.lower_facets(
                &query,
                &facets,
                ros_madair_compile::facet::Capabilities {
                    reference_grade,
                    ..caps(false)
                },
            )
            .unwrap()
            .sql()
            .contains("FROM _rm_base)")
        };
        assert!(semijoined(true) && !semijoined(false));
    }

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
        assert!(
            err.is_err(),
            "a concept facet without the melt must be an error"
        );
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

    #[test]
    fn facet_labels_follow_the_languages_only_where_the_labels_view_is_registered() {
        let query = json!({ "model": "test-g", "measures": [] }).to_string();
        let facets = json!([{ "concept": { "field": "category" } }]).to_string();
        // A bucket has a label only with the catalogue registered.
        let caps = ros_madair_compile::facet::Capabilities {
            has_catalog: true,
            ..CAPS
        };
        let mut c = Compiler::new(&graph_json()).unwrap();
        let plain = c
            .lower_facets_labelled(&query, &facets, caps)
            .unwrap()
            .inner
            .sql;
        assert!(
            !plain.contains("concept_labels"),
            "no languages: the catalogue's label"
        );
        assert_eq!(c.languages(), "[]");

        // Languages, but no view to read them from: unchanged.
        c.languages = parse_languages(r#"["ga", "en"]"#).unwrap();
        let no_view = c
            .lower_facets_labelled(&query, &facets, caps)
            .unwrap()
            .inner
            .sql;
        assert_eq!(no_view, plain);

        c.has_concept_labels = true;
        assert_eq!(c.languages(), r#"["ga","en"]"#);
        let ga = c
            .lower_facets_labelled(&query, &facets, caps)
            .unwrap()
            .inner
            .sql;
        assert!(ga.contains("FROM concept_labels"), "{ga}");
        assert!(ga.contains("WHEN lang = 'ga'"));
        assert!(
            ga.contains("coalesce(l.label, k.label)"),
            "the catalogue's label is the fallback"
        );
        // Nothing but the label source differs: same statement around it.
        let localised = ga.find("(SELECT k.concept_id").unwrap();
        assert_eq!(&ga[..localised], &plain[..localised]);

        c.languages = parse_languages("[]").unwrap();
        assert_eq!(
            c.lower_facets_labelled(&query, &facets, caps)
                .unwrap()
                .inner
                .sql,
            plain
        );
        assert!(parse_languages("\"ga\"").is_err(), "an array, not a string");
    }

    #[test]
    fn schema_labels_give_model_field_and_group_names_in_the_languages() {
        let graphs = json!([{
            "graphid": "g", "name": {"en": "Person", "ga": "Duine"},
            "root": { "nodeid": "root", "name": "Person", "datatype": "semantic", "graph_id": "g" },
            "nodes": [
                { "nodeid": "root", "name": "Person", "datatype": "semantic", "graph_id": "g" },
                { "nodeid": "role-ng", "name": "Role group", "alias": "role_group", "datatype": "semantic",
                  "nodegroup_id": "role-ng", "graph_id": "g", "is_collector": true },
                { "nodeid": "role", "name": "Role", "alias": "role", "datatype": "reference",
                  "nodegroup_id": "role-ng", "graph_id": "g" },
                { "nodeid": "born", "name": "Born", "alias": "born", "datatype": "edtf",
                  "nodegroup_id": "born", "graph_id": "g", "is_collector": true },
            ],
            "nodegroups": [ {"nodegroupid": "role-ng", "cardinality": "n", "parentnodegroup_id": null},
                            {"nodegroupid": "born", "cardinality": "1", "parentnodegroup_id": null} ],
            "edges": [ {"domainnode_id": "root", "rangenode_id": "role-ng", "graph_id": "g"},
                       {"domainnode_id": "role-ng", "rangenode_id": "role", "graph_id": "g"},
                       {"domainnode_id": "root", "rangenode_id": "born", "graph_id": "g"} ],
            "cards": [{ "active": true, "cardid": "c1", "component_id": "x", "graph_id": "g",
                        "helpenabled": false, "helptext": {"en": ""}, "helptitle": {"en": ""},
                        "instructions": {"en": ""}, "name": {"en": "Role", "ga": "Ról"},
                        "nodegroup_id": "role-ng", "visible": true }],
            "cards_x_nodes_x_widgets": [{ "card_id": "c1", "id": "w1", "label": {"en": "Role", "ga": "Ról"},
                        "node_id": "role", "visible": true, "widget_id": "w" }],
        }])
        .to_string();
        let mut c = Compiler::new(&graphs).unwrap();
        let labels =
            |c: &Compiler| serde_json::from_str::<serde_json::Value>(&c.schema_labels()).unwrap();

        // No languages: English (never whichever key a hash map yields first).
        let en = labels(&c);
        assert_eq!(en["g"]["name"], "Person");
        assert_eq!(en["g"]["lang"], "en");
        assert_eq!(
            en["g"]["fields"]["role"],
            json!({"name": "Role", "lang": "en", "from": "widget"})
        );

        c.languages = parse_languages(r#"["ga"]"#).unwrap();
        let ga = labels(&c);
        assert_eq!(ga["g"]["name"], "Duine");
        assert_eq!(ga["g"]["lang"], "ga");
        assert_eq!(
            ga["g"]["fields"]["role"],
            json!({"name": "Ról", "lang": "ga", "from": "widget"})
        );
        assert_eq!(
            ga["g"]["groups"]["role-ng"],
            json!({"name": "Ról", "lang": "ga", "from": "card"})
        );
        // A field with no widget has only its node name, which has no language.
        assert_eq!(
            ga["g"]["fields"]["born"],
            json!({"name": "Born", "lang": null, "from": "node"})
        );
        assert_eq!(
            ga["g"]["groups"]["born"],
            json!({"name": "Born", "lang": null, "from": "node"})
        );

        // A language the graph does not have falls back to English and says so.
        c.languages = parse_languages(r#"["gd"]"#).unwrap();
        assert_eq!(labels(&c)["g"]["lang"], "en");
    }

    fn footer_rows(file: &str) -> String {
        json!([
            { "file_name": file, "key": "rm.text.tokenizer", "value": text_tokenizer_id() },
            { "file_name": file, "key": "rm.text.stats",
              "value": "{\"docs\":4,\"fields\":{\"__name\":{\"docs\":4,\"len\":8}}}" },
        ])
        .to_string()
    }

    #[test]
    fn a_layer_stack_builds_every_layered_view_by_the_declared_modes() {
        let layer = |dir: &str, compose: serde_json::Value| {
            json!({
                "compose": compose,
                "tiles": [format!("https://h/{dir}/tiles_g.parquet")],
                "edges": [format!("https://h/{dir}/edges_g.parquet")],
                "redges": [format!("https://h/{dir}/redges_g.parquet")],
                "concepts": [format!("https://h/{dir}/concepts_g.parquet")],
                "ordered": [format!("https://h/{dir}/ordered_g.parquet")],
                "grid": [format!("https://h/{dir}/grid_g.parquet")],
                "resources": [format!("https://h/{dir}/resources_g.parquet")],
            })
        };
        // Undeclared layers: the edit views, nothing to prepare.
        let edit = LayerStack::parse(
            &json!([layer("base", json!(null)), layer("over", json!(null))]).to_string(),
        )
        .unwrap();
        assert!(!edit.contributing());
        assert_eq!(edit.prepare_sql(), "[]");
        let views = edit.views();
        let names: Vec<&str> = views
            .iter()
            .map(|v| {
                v.strip_prefix("CREATE VIEW ")
                    .unwrap()
                    .split(' ')
                    .next()
                    .unwrap()
            })
            .collect();
        assert_eq!(
            names,
            [
                "tiles",
                "edges",
                "edges_rev",
                "concept_index",
                "ordered_index",
                "grid",
                "resources"
            ]
        );
        assert!(
            views.iter().all(|v| !v.contains("_rm_t")),
            "edit: no tile-keyed anti-join"
        );
        // A contributing overlay: tile-keyed in the tile-derived views, and the
        // resource-keyed stores unchanged.
        let compose = json!({"mode": "contribute", "single_nodegroups": ["one"],
                             "single_nested_nodegroups": ["kid"]});
        let stack = LayerStack::parse(
            &json!([layer("base", json!(null)), layer("over", compose)]).to_string(),
        )
        .unwrap();
        assert!(stack.contributing());
        let prepare: Vec<String> = serde_json::from_str(&stack.prepare_sql()).unwrap();
        assert_eq!(prepare.len(), 3, "{prepare:?}");
        let contributing = stack.views();
        for (i, name) in names.iter().enumerate() {
            let tile_keyed = contributing[i].contains("_rm_t");
            assert_eq!(tile_keyed, !matches!(*name, "grid" | "resources"), "{name}");
        }
        assert_eq!(
            contributing[5..],
            views[5..],
            "grid and resources do not depend on the mode"
        );
        assert!(
            contributing[1].contains("src_tile AS _rm_t"),
            "{}",
            contributing[1]
        );
        assert!(
            contributing[0].contains("_rm_hidden_tiles"),
            "{}",
            contributing[0]
        );
        // A malformed declaration is refused, not read as edit.
        assert!(LayerStack::parse(&json!([{"compose": {"mode": "append"}}]).to_string()).is_err());
    }

    #[test]
    fn a_text_index_under_a_contributing_layer_needs_the_tile_ids() {
        let layers = json!([
            { "text": ["https://h/base/text_g.parquet"], "tiles": ["https://h/base/tiles_g.parquet"] },
            { "text": ["https://h/over/text_g.parquet"], "tiles": ["https://h/over/tiles_g.parquet"],
              "compose": {"mode": "contribute"} },
        ])
        .to_string();
        let mut index = TextIndex::parse(&layers).unwrap();
        assert!(index.tile_id_sql(0).unwrap().contains("parquet_metadata"));
        let by_pair = index.view_sql().unwrap();
        assert!(
            !by_pair.contains("_rm_t"),
            "unmarked: hidden by pair: {by_pair}"
        );
        index.set_tile_id(0, true, true);
        index.set_tile_id(1, true, false);
        let by_tile = index.view_sql().unwrap();
        assert!(by_tile.contains("ht._rm_t = base.tile_id"), "{by_tile}");
        assert_eq!(index.prepare_sql(), "[]");
    }

    fn layered_index() -> TextIndex {
        TextIndex::parse(
            &json!([
                { "text": ["https://h/base/text_test-g.parquet"],
                  "tiles": ["https://h/base/tiles_test-g.parquet"],
                  "resources": ["https://h/base/resources_test-g.parquet"] },
                { "tiles": ["https://h/over/tiles_test-g/nodegroup_id=cat-ng/data_0.parquet"],
                  "resources": ["https://h/over/resources_test-g.parquet"], "tilesHive": true },
            ])
            .to_string(),
        )
        .unwrap()
    }

    #[test]
    fn the_concept_labels_view_is_the_native_composition() {
        // No layer has the file: no view.
        assert_eq!(concept_labels_view("[null, []]").unwrap(), None);
        // One layer: a plain scan of its file.
        let one = concept_labels_view(r#"[null, "https://h/over/concept_labels.parquet"]"#)
            .unwrap()
            .unwrap();
        assert!(
            one.starts_with("CREATE VIEW concept_labels AS SELECT concept_id, "),
            "{one}"
        );
        assert!(
            one.contains("read_parquet(['https://h/over/concept_labels.parquet']"),
            "{one}"
        );
        assert!(!one.contains(" OVER "), "{one}");
        // Two layers: ranked base-first, composed by the reader's rule.
        let two = concept_labels_view(
            r#"["https://h/base/concept_labels.parquet", ["https://h/over/concept_labels.parquet"]]"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            two,
            format!(
                "CREATE VIEW concept_labels AS {}",
                ros_madair_compile::concept_labels::concept_labels_select(&[
                    vec!["https://h/base/concept_labels.parquet".to_string()],
                    vec!["https://h/over/concept_labels.parquet".to_string()],
                ])
                .unwrap()
            )
        );
        assert!(
            two.contains("0 AS _layer") && two.contains("1 AS _layer"),
            "{two}"
        );
        assert!(concept_labels_view("{}").is_err());
        assert!(concept_labels_view("[1]").is_err());
        assert!(concept_labels_view("[[1]]").is_err());
    }

    #[test]
    fn tokenize_folds_like_the_index() {
        assert_eq!(tokenize("Ríomhaire  MÓR"), vec!["riomhaire", "mor"]);
    }

    #[test]
    fn a_text_index_composes_layers_and_reports_the_unindexed_one() {
        let idx = layered_index();
        let view = idx.view_sql().expect("the base has a text store");
        assert!(
            view.starts_with("CREATE VIEW text_index AS SELECT "),
            "{view}"
        );
        // The overlay has no text store, yet its tiles and entries hide the base's text.
        assert!(view.contains("NOT EXISTS"), "{view}");
        assert!(view.contains("hive_partitioning=true"), "{view}");
        assert!(view.contains("over/resources_test-g.parquet"), "{view}");
        assert_eq!(idx.gaps(), r#"[{"layer":1,"store":"test-g"}]"#);
        assert!(idx.footer_sql(0).unwrap().contains("parquet_kv_metadata"));
        assert_eq!(idx.footer_sql(1), None);
    }

    #[test]
    fn search_is_refused_until_the_tokeniser_is_checked() {
        let compiler = Compiler::new(&graph_json()).unwrap();
        let mut idx = layered_index();
        let err = compiler
            .lower_search("mor", "", &idx, [false; 6])
            .unwrap_err();
        assert!(err.contains("footers have not been supplied"), "{err}");

        idx.add_footer_rows(0, &footer_rows("https://h/base/text_test-g.parquet"))
            .unwrap();
        assert_eq!(idx.check(), Ok(()));
        let sql = compiler
            .lower_search(
                "Aonach Mó",
                &json!({ "prefix": true, "limit": 5, "model": "test-g",
                         "fields": [{ "descriptor": "name" }],
                         "filter": { "model": "test-g", "measures": [],
                                     "where": { "concept": { "path": "category", "op": "is",
                                                             "value": "c" } } } })
                .to_string(),
                &idx,
                [false, false, true, false, false, false],
            )
            .unwrap()
            .expect("two terms");
        assert!(sql.contains("term = 'aonach'"), "{sql}");
        assert!(sql.contains("term >= 'mo' AND term < 'mp'"), "{sql}");
        assert!(sql.contains("graph_id = 'test-g'"), "{sql}");
        assert!(
            sql.contains("FROM concept_index"),
            "the filter is compiled in: {sql}"
        );
        assert!(sql.contains("2.0::DOUBLE"), "avgdl from the footers: {sql}");
        assert!(sql.trim_end().ends_with("LIMIT 5"), "{sql}");
        // No term: nothing to run.
        assert_eq!(
            compiler.lower_search(" ,", "", &idx, [false; 6]).unwrap(),
            None
        );
        // A typo in the options is an error, not a silently ignored key.
        assert!(compiler
            .lower_search("x", r#"{"limt": 3}"#, &idx, [false; 6])
            .is_err());
    }

    /// A model with two string fields, and a text index (one layer, then two)
    /// that covers `title` but not `notes`.
    fn doc_graph_json() -> String {
        let node = |alias: &str, datatype: &str| {
            json!({ "nodeid": format!("n-{alias}"), "nodegroup_id": format!("ng-{alias}"),
                    "name": alias, "alias": alias, "datatype": datatype, "graph_id": "doc-g",
                    "is_collector": true })
        };
        let aliases = ["title", "notes", "kind"];
        json!({
            "graphid": "doc-g", "name": "Doc",
            "root": { "nodeid": "root", "name": "Doc", "datatype": "semantic", "graph_id": "doc-g" },
            "nodes": [
                { "nodeid": "root", "name": "Doc", "datatype": "semantic", "graph_id": "doc-g" },
                node("title", "string"), node("notes", "string"), node("kind", "concept"),
            ],
            "nodegroups": aliases.iter().map(|a| json!({
                "nodegroupid": format!("ng-{a}"), "cardinality": "1", "parentnodegroup_id": null
            })).collect::<Vec<_>>(),
            "edges": aliases.iter().map(|a| json!({
                "domainnode_id": "root", "rangenode_id": format!("n-{a}"), "graph_id": "doc-g"
            })).collect::<Vec<_>>(),
        })
        .to_string()
    }
    fn doc_footer(file: &str, fields: &[&str]) -> String {
        json!([
            { "file_name": file, "key": "rm.text.tokenizer", "value": text_tokenizer_id() },
            { "file_name": file, "key": "rm.text.stats",
              "value": "{\"docs\":4,\"fields\":{\"n-title\":{\"docs\":4,\"len\":8}}}" },
            { "file_name": file, "key": "rm.text.fields", "value": json!(fields).to_string() },
        ])
        .to_string()
    }
    fn doc_index(layers: &[&[&str]]) -> TextIndex {
        let spec: Vec<serde_json::Value> = (0..layers.len())
            .map(|i| {
                json!({ "text": [format!("https://h/l{i}/text_doc-g.parquet")],
                             "tiles": [format!("https://h/l{i}/tiles_doc-g.parquet")],
                             "resources": [format!("https://h/l{i}/resources_doc-g.parquet")] })
            })
            .collect();
        let mut idx = TextIndex::parse(&json!(spec).to_string()).unwrap();
        for (i, fields) in layers.iter().enumerate() {
            idx.add_footer_rows(
                i,
                &doc_footer(&format!("https://h/l{i}/text_doc-g.parquet"), fields),
            )
            .unwrap();
        }
        idx
    }

    /// A search (or a `text` filter) restricted to a field the index does not
    /// cover is refused, naming the field and what is indexed — it used to
    /// compile to a statement that returns nothing.
    #[test]
    fn a_field_that_is_not_indexed_is_refused() {
        let compiler = Compiler::new(&doc_graph_json()).unwrap();
        let idx = doc_index(&[&["__name", "__description", "n-title"]]);
        let search = |fields: serde_json::Value| {
            compiler.lower_search(
                "cairn",
                &json!({ "model": "doc-g", "fields": fields }).to_string(),
                &idx,
                [false; 6],
            )
        };
        assert!(search(json!(["title"])).unwrap().is_some());
        let why = search(json!(["notes"])).unwrap_err();
        assert!(
            why.starts_with("text search refused: 'notes' is not in the text index of any layer"),
            "{why}"
        );
        assert!(
            why.contains(
                r#"Indexed: {"descriptor": "description"}, {"descriptor": "name"}, 'title'."#
            ),
            "{why}"
        );
        // Named with an indexed field: compiled, and reported as a gap.
        assert!(search(json!(["title", "notes"])).unwrap().is_some());
        let gaps = |fields: serde_json::Value| {
            compiler
                .lower_search_full(
                    "",
                    &json!({ "model": "doc-g", "fields": fields }).to_string(),
                    &idx,
                    None,
                )
                .map(|(_, gaps)| gaps_json(&gaps))
        };
        assert_eq!(
            gaps(json!(["title", "notes"])).unwrap(),
            r#"[{"field":"notes","layer":0,"store":"doc-g"}]"#
        );
        assert_eq!(gaps(json!(["title"])).unwrap(), "[]");
        assert!(gaps(json!(["notes"])).is_err());
        // "No such field" and "not a string" are the lowering's own errors.
        let why = search(json!(["nonesuch"])).unwrap_err();
        assert!(why.contains("unknown field alias 'nonesuch'"), "{why}");
        let why = search(json!(["kind"])).unwrap_err();
        assert!(why.contains("not a string field"), "{why}");

        // The filter leaf, checked before the compiled query is run.
        let query = |w: serde_json::Value| {
            json!({ "model": "doc-g", "measures": ["select_ids"], "where": w }).to_string()
        };
        let text =
            |fields: serde_json::Value| json!({ "text": { "query": "cairn", "fields": fields } });
        assert_eq!(
            compiler
                .query_text_gaps(&query(text(json!(["title"]))), &idx)
                .unwrap(),
            vec![]
        );
        for w in [
            text(json!(["notes"])),
            json!({ "not": text(json!(["notes"])) }),
        ] {
            let why = compiler.query_text_gaps(&query(w), &idx).unwrap_err();
            assert!(why.contains("'notes' is not in the text index"), "{why}");
        }
        // As a search's filter too.
        let why = compiler
            .lower_search(
                "cairn",
                &json!({ "filter": serde_json::from_str::<serde_json::Value>(&query(text(json!(["notes"])))).unwrap() })
                    .to_string(),
                &idx,
                [false; 6],
            )
            .unwrap_err();
        assert!(why.contains("'notes' is not in the text index"), "{why}");
        // A query with no text condition asks nothing of the index.
        let bare = TextIndex::parse("[]").unwrap();
        assert_eq!(
            compiler
                .query_text_gaps(
                    &json!({ "model": "doc-g", "measures": [] }).to_string(),
                    &bare
                )
                .unwrap(),
            vec![]
        );
        assert!(compiler
            .query_text_gaps(&query(text(json!([]))), &bare)
            .is_err());
    }

    /// Indexed by the base, not by the overlay: answered, the gap per layer.
    #[test]
    fn a_field_only_some_layers_index_is_a_gap() {
        let compiler = Compiler::new(&doc_graph_json()).unwrap();
        let idx = doc_index(&[&["__name", "n-title", "n-notes"], &["__name", "n-title"]]);
        let opts = json!({ "model": "doc-g", "fields": ["notes"] }).to_string();
        assert!(compiler
            .lower_search("cairn", &opts, &idx, [false; 6])
            .unwrap()
            .is_some());
        let (_, gaps) = compiler.lower_search_full("", &opts, &idx, None).unwrap();
        assert_eq!(
            gaps_json(&gaps),
            r#"[{"field":"notes","layer":1,"store":"doc-g"}]"#
        );
    }

    #[test]
    fn a_foreign_tokeniser_refuses_search_without_throwing_at_load() {
        let mut idx = layered_index();
        let rows = json!([
            { "file_name": "https://h/base/text_test-g.parquet",
              "key": "rm.text.tokenizer", "value": "someone-elses-1" },
        ])
        .to_string();
        idx.add_footer_rows(0, &rows).expect("recorded, not thrown");
        let why = idx.check().unwrap_err();
        assert!(why.contains("someone-elses-1"), "{why}");
    }

    #[test]
    fn no_text_store_is_a_clear_refusal() {
        let idx = TextIndex::parse(r#"[{"tiles":["tiles_g.parquet"]}]"#).unwrap();
        assert_eq!(idx.view_sql(), None);
        assert!(idx
            .check()
            .unwrap_err()
            .contains("none of the registered layers"));
    }

    /// Format 8: a dated value has two keys, and a date range is an overlap.
    #[test]
    fn a_dated_field_quantizes_to_two_ends_and_ranges_by_overlap() {
        let graph = json!([{
            "graphid": "test-g",
            "name": "TestGraph",
            "root": { "nodeid": "root", "name": "Root", "datatype": "semantic", "graph_id": "test-g" },
            "nodes": [
                { "nodeid": "root", "name": "Root", "datatype": "semantic", "graph_id": "test-g" },
                { "nodeid": "built-node", "name": "Built", "alias": "built", "datatype": "edtf",
                  "nodegroup_id": "built-ng", "graph_id": "test-g", "is_collector": true },
            ],
            "nodegroups": [ {"nodegroupid": "built-ng", "cardinality": "1", "parentnodegroup_id": null} ],
            "edges": [ {"domainnode_id": "root", "rangenode_id": "built-node", "graph_id": "test-g"} ],
        }])
        .to_string();
        let c = Compiler::new(&graph).unwrap();
        let day = |s: &str| {
            alizarin_core::quantize::quantize_date(s)
                .unwrap()
                .to_string()
        };
        assert_eq!(
            c.quantize("test-g", "built", "0812", None).unwrap(),
            day("0812-01-01")
        );
        assert_eq!(
            c.quantize("test-g", "built", "0812", Some("lower"))
                .unwrap(),
            day("0812-01-01")
        );
        assert_eq!(
            c.quantize("test-g", "built", "0812", Some("upper"))
                .unwrap(),
            day("0812-12-31")
        );
        assert_eq!(
            c.quantize("test-g", "built", "0812-02", Some("upper"))
                .unwrap(),
            day("0812-02-29")
        );
        assert!(c
            .quantize("test-g", "built", "0812", Some("middle"))
            .is_err());
        // An edtf field reads what alizarin's quantize_edtf reads: an interval's two
        // ends, a qualified date's own bounds; not a set.
        assert_eq!(
            c.quantize("test-g", "built", "0800/0812", None).unwrap(),
            day("0800-01-01")
        );
        assert_eq!(
            c.quantize("test-g", "built", "0800/0812", Some("upper"))
                .unwrap(),
            day("0812-12-31")
        );
        assert_eq!(
            c.quantize("test-g", "built", "0812?", Some("upper"))
                .unwrap(),
            day("0812-12-31")
        );
        assert!(c.quantize("test-g", "built", "[0812,0813]", None).is_err());

        let lower = |where_: serde_json::Value| {
            let q = json!({ "model": "test-g", "where": where_, "measures": [] }).to_string();
            c.lower(&q, false, false, false, true, false, false)
                .expect("compile")
        };
        let sql = lower(json!({ "range": { "path": "built", "lo": 10, "hi": 20 } }));
        assert!(sql.contains("q_lo <= 20 AND q_hi >= 10"), "{sql}");
        assert!(
            sql.contains(
                "open_ends > 0 AND (q_lo IS NULL OR q_lo <= 20) AND (q_hi IS NULL OR q_hi >= 10)"
            ),
            "{sql}"
        );
        assert!(!sql.contains("q_ordered"), "{sql}");
        let sql = lower(json!({ "before": { "path": "built", "key": 10 } }));
        assert!(
            sql.ends_with("WHERE node_id = 'built-node' AND q_hi < 10"),
            "{sql}"
        );
        let sql = lower(json!({ "after": { "path": "built", "key": 20 } }));
        assert!(
            sql.ends_with("WHERE node_id = 'built-node' AND q_lo > 20"),
            "{sql}"
        );
    }
}
