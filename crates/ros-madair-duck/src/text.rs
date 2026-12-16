// SPDX-License-Identifier: AGPL-3.0-or-later
//! The reader side of the native full-text index: the composed `text_index`
//! view over the layers' optional `text_<graphid>.parquet` postings stores, the
//! per-layer bookkeeping (which layers lack an index, which tokeniser built
//! each one, the BM25 statistics), ranked [`DuckReader::search`], and the text
//! part of an offline slice. Store schema and tokeniser:
//! [`ros_madair_format::text`]; the set-valued `Expr::Text` leaf is lowered by
//! `ros-madair-compile` against the view registered here.
//!
//! # Layers
//!
//! `text_index` is the layers' postings unioned, each layer minus what a HIGHER
//! layer supersedes. Under an EDIT layer (the default) a posting of
//! `(resource, nodegroup)` is hidden when that layer carries a TILE of the
//! pair; under a CONTRIBUTING layer (`manifest.compose`) a posting is hidden
//! when that layer restates its tile (`tile_id`), or holds a tile of its pair
//! and the nodegroup is cardinality-1 or the posting has no tile id
//! (`ros_madair_compile::text_search::text_index_select`). A descriptor posting
//! is hidden when a higher layer carries the resource's entry row
//! (`resources_*`), whatever the mode.
//! The test is against the higher layers' `tiles` / `resources` keys — NOT their
//! text stores — so an overlay that clears a field, re-emits it with different
//! words, or has no text index at all still hides the base's stale tokens. It is
//! the same anti-join shape as `shadow_set_union` (no window over the base), so
//! a `term = …` filter still pushes into each layer's scan and prunes on the
//! row-group statistics.
//!
//! A layer that holds resources but has no text store for them is NOT silently
//! skipped: it is listed by [`DuckReader::text_unindexed`], and every
//! [`SearchAnswer`] carries that list. Combined with the rule above this means an
//! unindexed overlay makes the resources it touches unfindable by text (their
//! base tokens are hidden, correctly — they may be stale) and says so.
//!
//! # The tier cut
//!
//! A tiered head's text store has no token of an excluded nodegroup (the emitter
//! builds it after the cut). The view additionally drops every row whose
//! `nodegroup_id` is in the reader's `excluded_nodegroups` (the union over the
//! layers), so a mixed stack — a full base under a tiered overlay — cannot
//! answer a text query out of the excluded field either.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use alizarin_core::extension_type_registry::ExtensionTypeRegistry;
use alizarin_core::graph::StaticGraph;
use duckdb::Connection;
use ros_madair_compile::sql_lit;
use ros_madair_compile::text_search::{
    check_query_fields, check_search_fields, footer_sql, has_tile_id_sql, read_footers, search_sql,
    store_stem, text_gaps, text_index_select, SearchSpec, TextCoverage, TextLayer,
    TEXT_COLS as COLS,
};
pub use ros_madair_compile::text_search::{TextFieldGap, TextGap, BM25_B, BM25_K1};
use ros_madair_format::text::{
    FieldStats, TextStats, DEFAULT_TEXT_ROW_GROUP_SIZE, DESCRIPTOR_NODEGROUP, KV_FIELDS, KV_STATS,
    KV_TOKENIZER, TEXT_FILE_PREFIX, TOKENIZER_ID,
};
use ros_madair_query::{OntologyExpansion, Query, TextField};

use crate::{DuckError, DuckReader};

/// What ONE layer contributes to the composition.
pub(crate) struct LayerText {
    /// The layer's text store files (paths or URLs); empty = no index.
    pub text_files: Vec<String>,
    /// The `<X>` of every `resources_<X>` / `tiles_<X>` store in the layer.
    pub stores: BTreeSet<String>,
    /// Table-source expression over the layer's tiles (`read_parquet(…)`).
    pub tiles_src: Option<String>,
    /// Table-source expression over the layer's entry table.
    pub resources_src: Option<String>,
    /// How the layer composes with those below it (`manifest.compose`).
    pub compose: ros_madair_format::LayerCompose,
}

/// The reader's text-index state, fixed at open.
#[derive(Debug, Default)]
pub(crate) struct TextState {
    /// A `text_index` view is registered (some layer has a text store).
    has_index: bool,
    gaps: Vec<TextGap>,
    /// Why text queries are refused although a store exists (a tokeniser this
    /// reader does not implement, unreadable statistics).
    refusal: Option<String>,
    /// The layers' statistics added up.
    stats: TextStats,
    /// The layers as composed (base first), and which fields each one's text
    /// stores index: what a request naming fields is checked against.
    layers: Vec<TextLayer>,
    coverage: TextCoverage,
    /// Every layer's text files carry `tile_id` (see [`TextLayer::has_tile_id`]).
    all_tile_ids: bool,
    /// A field may have several postings per term (per tile, or per layer under
    /// a contributing one): the ranked search sums them.
    split_postings: bool,
}

fn glob_files(conn: &Connection, glob: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(mut stmt) = conn.prepare(&format!(
        "SELECT file FROM glob('{}') ORDER BY file",
        sql_lit(glob)
    )) {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            out.extend(rows.flatten());
        }
    }
    out
}

impl LayerText {
    fn as_layer(&self) -> TextLayer {
        TextLayer {
            text_files: self.text_files.clone(),
            stores: self.stores.clone(),
            tiles_src: self.tiles_src.clone(),
            resources_src: self.resources_src.clone(),
            compose: self.compose.clone(),
            has_tile_id: false,
            tile_ids_set: false,
        }
    }

    /// The same layer, declared to compose as `compose`.
    pub(crate) fn composing(mut self, compose: ros_madair_format::LayerCompose) -> Self {
        self.compose = compose;
        self
    }

    /// The same layer, hiding the layers below by `tiles` / `resources`: the
    /// tile and entry sources the reader composes for it, when those are not
    /// the layer's files as held (a stack cut by filing, `crate::layers`: a
    /// tile the reader does not read must not hide a posting it does).
    pub(crate) fn shadowing_by(mut self, tiles: Option<String>, resources: Option<String>) -> Self {
        self.tiles_src = tiles;
        self.resources_src = resources;
        self
    }

    /// A local layer directory.
    pub(crate) fn local(conn: &Connection, dir: &Path) -> Self {
        let pattern = |p: &str| format!("{}/{p}*.parquet", dir.display());
        let text_files = glob_files(conn, &pattern(TEXT_FILE_PREFIX));
        let tiles = glob_files(conn, &pattern("tiles_"));
        let resources = glob_files(conn, &pattern("resources_"));
        let stores = tiles
            .iter()
            .filter_map(|f| store_stem(f, "tiles_"))
            .chain(resources.iter().filter_map(|f| store_stem(f, "resources_")))
            .collect();
        Self {
            text_files,
            stores,
            tiles_src: (!tiles.is_empty()).then(|| crate::local_src(&pattern("tiles_"))),
            resources_src: (!resources.is_empty())
                .then(|| crate::local_src(&pattern("resources_"))),
            compose: Default::default(),
        }
    }

    /// The stores beside a bare tiles glob (the ungated single-head openers).
    pub(crate) fn beside_glob(conn: &Connection, tiles_glob: &str) -> Self {
        let sibling = |prefix: &str| tiles_glob.replace("tiles_", prefix);
        let text_glob = sibling(TEXT_FILE_PREFIX);
        let text_files = if text_glob == tiles_glob {
            Vec::new()
        } else {
            glob_files(conn, &text_glob)
        };
        let tiles = glob_files(conn, tiles_glob);
        let resources_glob = sibling("resources_");
        let resources = if resources_glob == tiles_glob {
            Vec::new()
        } else {
            glob_files(conn, &resources_glob)
        };
        let stores = tiles
            .iter()
            .filter_map(|f| store_stem(f, "tiles_"))
            .chain(resources.iter().filter_map(|f| store_stem(f, "resources_")))
            .collect();
        Self {
            text_files,
            stores,
            // One layer: nothing above it to shadow against.
            tiles_src: None,
            resources_src: None,
            compose: Default::default(),
        }
    }

    /// A remote layer, from its already-judged manifest (never a second fetch).
    pub(crate) fn remote(base: &str, manifest: &ros_madair_format::Manifest) -> Self {
        let s = crate::layer_stores(base, manifest);
        let base = base.trim_end_matches('/');
        let mut text_files = Vec::new();
        let mut stores = BTreeSet::new();
        for path in manifest.artifacts.iter().map(|a| a.path.as_str()) {
            if path.starts_with(TEXT_FILE_PREFIX) && path.ends_with(".parquet") {
                text_files.push(format!("{base}/{path}"));
            }
            // A partitioned model lists `tiles_<X>/nodegroup_id=…/…`: its store is `<X>`.
            let head = path.split('/').next().unwrap_or(path);
            for prefix in ["tiles_", "resources_"] {
                if let Some(stem) = store_stem(head, prefix) {
                    stores.insert(stem);
                }
            }
        }
        Self {
            text_files,
            stores,
            tiles_src: (!s.tiles.is_empty()).then(|| crate::url_src(&s.tiles, true)),
            resources_src: (!s.resources.is_empty()).then(|| crate::url_src(&s.resources, false)),
            compose: manifest.compose_decl(),
        }
    }
}

impl TextState {
    /// Compose the layers (base first) into the `text_index` view and load their
    /// statistics. `excluded` is the reader's tier field cut.
    pub(crate) fn register(
        conn: &Connection,
        layers: &[LayerText],
        excluded: &HashSet<String>,
    ) -> Result<Self, DuckError> {
        let mut state = TextState::default();
        let mut layers: Vec<TextLayer> = layers.iter().map(LayerText::as_layer).collect();
        // Whether each layer's postings carry the tile id (a footer read).
        state.all_tile_ids = true;
        for layer in layers.iter_mut().filter(|l| !l.text_files.is_empty()) {
            (layer.has_tile_id, layer.tile_ids_set) = conn
                .query_row(&has_tile_id_sql(&layer.text_files), [], |r| {
                    Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?))
                })
                .unwrap_or((false, false));
            state.all_tile_ids &= layer.has_tile_id;
        }
        state.split_postings = ros_madair_compile::text_search::split_postings(&layers);
        // Which layers hold resources no text store covers.
        state.gaps = text_gaps(&layers);
        for (i, layer) in layers.iter().enumerate() {
            if !layer.text_files.is_empty() {
                state.load_footers(conn, i, &layer.text_files);
            }
        }
        // The composition (shadowing, tier cut) is the shared one the browser runs.
        if let Some(select) = text_index_select(&layers, excluded) {
            conn.execute_batch(&format!("CREATE VIEW text_index AS {select};"))?;
            state.has_index = true;
        }
        state.layers = layers;
        Ok(state)
    }

    /// Read the tokeniser id and statistics from the footers of one layer's text
    /// files, adding the statistics up. Anything unexpected becomes the refusal.
    fn load_footers(&mut self, conn: &Connection, layer: usize, files: &[String]) {
        let rows: Result<Vec<(String, String, String)>, duckdb::Error> = (|| {
            let mut stmt = conn.prepare(&footer_sql(files))?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect()
        })();
        let refusal = match rows {
            Ok(rows) => read_footers(layer, files, rows, &mut self.stats, &mut self.coverage),
            Err(e) => Some(format!(
                "layer {layer}: cannot read the text index's footer metadata: {e}"
            )),
        };
        if let Some(why) = refusal {
            self.refusal.get_or_insert(why);
        }
    }

    /// `Ok` when a text query can be answered; the reason otherwise.
    pub(crate) fn require(&self) -> Result<(), DuckError> {
        if let Some(why) = &self.refusal {
            return Err(DuckError::Compile(format!("text search refused: {why}")));
        }
        if !self.has_index {
            return Err(DuckError::Compile(
                "text search needs the native text index — this reader has no \
                 text_*.parquet in any layer (emit with --text-index, or use the \
                 sidecar search this head was built for)"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// A structured filter applied to a [`DuckReader::search`]: only resources the
/// query matches are returned. Compiled exactly as
/// [`DuckReader::resolve_ids_linked`] compiles it.
pub struct SearchFilter<'a> {
    pub query: &'a Query,
    /// The query's model (and the model `Path` fields resolve against when
    /// [`SearchOptions::model`] is not set).
    pub graph: &'a StaticGraph,
    /// Further models an `OnLink` hop in the filter may target.
    pub linked: &'a [&'a StaticGraph],
    pub registry: &'a ExtensionTypeRegistry,
}

/// Options of a ranked [`DuckReader::search`].
pub struct SearchOptions<'a> {
    /// Restrict matching to these fields; empty = every indexed field.
    pub fields: Vec<TextField>,
    /// The last term matches as a prefix (as-you-type).
    pub prefix: bool,
    /// Maximum hits returned.
    pub limit: usize,
    /// Restrict to one model. Required to use a [`TextField::Path`] without a
    /// [`filter`](Self::filter) (a path is resolved against a graph).
    pub model: Option<&'a StaticGraph>,
    /// An optional structured filter.
    pub filter: Option<SearchFilter<'a>>,
}

impl Default for SearchOptions<'_> {
    fn default() -> Self {
        Self {
            fields: Vec::new(),
            prefix: false,
            limit: 20,
            model: None,
            filter: None,
        }
    }
}

/// One ranked hit.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub resource_id: String,
    /// The resource's model (graph id).
    pub graph_id: String,
    /// BM25 over the matched terms; see [`DuckReader::search`]. Comparable within
    /// one answer, not across readers or queries.
    pub score: f64,
}

/// The answer to a [`DuckReader::search`]: the hits, and the part of the stack
/// that could NOT be searched.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchAnswer {
    /// Best first; ties broken by ascending `resource_id`.
    pub hits: Vec<SearchHit>,
    /// Layers holding resources that no text store covers
    /// ([`DuckReader::text_unindexed`]). Non-empty means `hits` is true as far as
    /// it goes but NOT exhaustive: an empty `hits` is then not "no match".
    pub unindexed: Vec<TextGap>,
    /// Fields the search named that a layer's text store does not index, per
    /// layer — the same caveat, for that layer and field. (A search ALL of whose
    /// named fields are indexed nowhere is an error, not an answer.)
    pub unindexed_fields: Vec<TextFieldGap>,
}

impl SearchAnswer {
    /// Whether every layer's resources were searchable, in every field named.
    pub fn is_complete(&self) -> bool {
        self.unindexed.is_empty() && self.unindexed_fields.is_empty()
    }
}

impl DuckReader {
    /// Whether any layer carries a native text index (`text_*.parquet`).
    pub fn has_text_index(&self) -> bool {
        self.text.has_index
    }

    /// The layers (and the stores within them) that hold resources but carry no
    /// text index for them — empty when a text query covers the whole stack. The
    /// text analogue of [`summary_unknown_layers`](Self::summary_unknown_layers):
    /// with an entry here, a text match set (from [`search`](Self::search) or an
    /// `Expr::Text` in [`resolve_ids`](Self::resolve_ids)) is not exhaustive.
    pub fn text_unindexed(&self) -> &[TextGap] {
        &self.text.gaps
    }

    /// The text statistics BM25 uses, summed over the layers' stores.
    pub fn text_stats(&self) -> &TextStats {
        &self.text.stats
    }

    /// Refuse a query that needs the text index when this reader cannot answer
    /// it: no store, one built with a different tokeniser, or a `text` condition
    /// restricted to fields that no layer indexes (it would silently match
    /// nothing — or, under a `not`, exclude nothing).
    pub(crate) fn require_text_for(
        &self,
        query: &Query,
        graph: &StaticGraph,
        graphs: &[&StaticGraph],
        expansion: &OntologyExpansion,
    ) -> Result<(), DuckError> {
        self.text_field_gaps_in(query, graph, graphs, expansion)
            .map(|_| ())
    }

    fn text_field_gaps_in(
        &self,
        query: &Query,
        graph: &StaticGraph,
        graphs: &[&StaticGraph],
        expansion: &OntologyExpansion,
    ) -> Result<Vec<TextFieldGap>, DuckError> {
        match &query.r#where {
            Some(expr) if ros_madair_query::uses_text(expr) => {
                self.text.require()?;
                check_query_fields(
                    &self.text.layers,
                    &self.text.coverage,
                    query,
                    graph,
                    graphs,
                    expansion,
                    &self.excluded_nodegroups,
                )
                .map_err(DuckError::Compile)
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Whether a text request restricted to the field `node_id` of model
    /// `graph_id` can find anything: some layer's text store indexes it. (`false`
    /// for every field of a reader with no text index.) A browser of the schema
    /// uses it to say which string fields are searchable; a request restricted
    /// to fields for which this is `false` is refused.
    pub fn text_indexes_field(&self, graph_id: &str, node_id: &str) -> bool {
        let slice_like = !self.text.layers.iter().any(|l| l.stores.contains(graph_id));
        self.text.coverage.layers.iter().any(|stores| {
            stores
                .iter()
                .any(|(store, nodes)| (store == graph_id || slice_like) && nodes.contains(node_id))
        })
    }

    /// For a query with `text` conditions that name fields: the (layer, field)
    /// pairs where the layer's text store does not index the field, so the
    /// matching set ([`resolve_ids`](Self::resolve_ids), a count, a facet) is not
    /// exhaustive for that layer — the per-field counterpart of
    /// [`text_unindexed`](Self::text_unindexed). Empty when every named field is
    /// indexed wherever its model has a text store. An error when the query
    /// would be refused (a condition all of whose fields are indexed nowhere).
    pub fn text_field_gaps(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        expansion: &OntologyExpansion,
    ) -> Result<Vec<TextFieldGap>, DuckError> {
        let mut graphs: Vec<&StaticGraph> = Vec::with_capacity(1 + linked.len());
        graphs.push(graph);
        graphs.extend_from_slice(linked);
        self.text_field_gaps_in(query, graph, &graphs, expansion)
    }

    /// Ranked full-text search: the resources in which EVERY term of `text`
    /// occurs (the last as a prefix if `opts.prefix`), best first.
    ///
    /// `text` is split with the index's tokeniser (case and diacritics folded, no
    /// stemming, no stop words). Terms may match in different fields of a
    /// resource. `opts.fields` restricts the fields, `opts.model` the model, and
    /// `opts.filter` keeps only resources a structured [`Query`] matches. Text
    /// with no term in it returns no hits.
    ///
    /// # Score
    ///
    /// BM25 ([`BM25_K1`], [`BM25_B`]), summed over every matched posting — every
    /// (query term, field) the term occurs in:
    ///
    /// ```text
    /// score(r) = Σ idf(t) · tf·(k1+1) / (tf + k1·(1 − b + b·dl/avgdl(field)))
    /// idf(t)   = ln(1 + (N − df(t) + 0.5) / (df(t) + 0.5))
    /// ```
    ///
    /// `tf`/`dl` are the posting's; a prefix term counts as one term whose `tf` is
    /// the sum over the tokens it expands to. `df(t)` is counted from the composed
    /// view at query time (within the field/model restriction, before the
    /// structured filter), so it is exact for what is visible. `N` and `avgdl` come
    /// from the stores' footers.
    ///
    /// **Under layers** `N` and each field's `avgdl` are the per-layer statistics
    /// ADDED UP (documents and lengths summed, then divided) — they are not
    /// recomputed for the composition. A resource present in two layers is counted
    /// in both and a shadowed base field still contributes its length, so `N` is
    /// an upper bound and `avgdl` an approximation; `df` stays exact. The effect is
    /// on the absolute score, slightly, not on which resources match. Scores are
    /// rounded to 6 decimals so the order (score, then `resource_id`) is
    /// reproducible.
    ///
    /// A reader with no text index, or one built with another tokeniser, is an
    /// error. So is a search restricted to `opts.fields` when NONE of them is in
    /// the index of any layer: the error names them and lists the fields that
    /// are indexed, where it used to answer "no hits". A stack only partly
    /// indexed answers and says so in [`SearchAnswer::unindexed`] (a layer with
    /// no text store) and [`SearchAnswer::unindexed_fields`] (a layer whose text
    /// store lacks a named field).
    ///
    /// A search restricted to a model some layer's tier excludes is refused
    /// (before the field check: `denied` wins); an unrestricted one does not
    /// return that model's records (`crate::layers`).
    pub fn search(&self, text: &str, opts: &SearchOptions<'_>) -> Result<SearchAnswer, DuckError> {
        if let Some(model) = opts.model {
            self.deny_model(&model.graphid)?;
        }
        let excluded = self.excluded_models();
        if excluded.is_empty() || opts.model.is_some() {
            return self.search_limited(text, opts, opts.limit);
        }
        // Hits of an excluded model (a full layer below a tiered one holds them)
        // are dropped AFTER ranking, so fetch more until the limit is met or the
        // matches run out.
        let mut fetch = opts.limit;
        loop {
            let mut answer = self.search_limited(text, opts, fetch)?;
            let exhausted = answer.hits.len() < fetch;
            answer
                .hits
                .retain(|h| !excluded.contains(h.graph_id.as_str()));
            if answer.hits.len() >= opts.limit || exhausted {
                answer.hits.truncate(opts.limit);
                return Ok(answer);
            }
            fetch = fetch.saturating_mul(4).max(16);
        }
    }

    /// [`search`](Self::search) with an explicit limit, before the model cut.
    fn search_limited(
        &self,
        text: &str,
        opts: &SearchOptions<'_>,
        limit: usize,
    ) -> Result<SearchAnswer, DuckError> {
        self.text.require()?;
        let unindexed = self.text.gaps.clone();
        // The fields named must be in the index somewhere (else: refuse), and
        // where a layer's store lacks one, say so.
        let path_graph = opts.model.or(opts.filter.as_ref().map(|f| f.graph));
        let mut known: Vec<&StaticGraph> = opts.model.into_iter().collect();
        if let Some(f) = &opts.filter {
            known.push(f.graph);
            known.extend_from_slice(f.linked);
        }
        let mut unindexed_fields = check_search_fields(
            &self.text.layers,
            &self.text.coverage,
            &opts.fields,
            path_graph,
            opts.model,
            &known,
            &self.excluded_nodegroups,
        )
        .map_err(DuckError::Compile)?;
        let filter_select = match &opts.filter {
            Some(f) => {
                let mut graphs: Vec<&StaticGraph> = Vec::with_capacity(1 + f.linked.len());
                graphs.push(f.graph);
                graphs.extend_from_slice(f.linked);
                let expansion = OntologyExpansion::default();
                // `denied` (a filter addressed to an excluded model) before
                // "not indexed": the refusal must not describe what is cut.
                self.deny_excluded_models(f.query, f.graph, &graphs, &expansion)?;
                for gap in self.text_field_gaps_in(f.query, f.graph, &graphs, &expansion)? {
                    if !unindexed_fields.contains(&gap) {
                        unindexed_fields.push(gap);
                    }
                }
                Some(self.matching_ids_select(
                    f.query,
                    f.graph,
                    &graphs,
                    f.registry,
                    &OntologyExpansion::default(),
                )?)
            }
            None => None,
        };
        // The statement is the shared one the browser runs (scope, BM25, order).
        let sql = search_sql(&SearchSpec {
            text,
            fields: &opts.fields,
            prefix: opts.prefix,
            limit,
            model: opts.model,
            path_graph,
            filter_select: filter_select.as_deref(),
            stats: &self.text.stats,
            excluded_nodegroups: &self.excluded_nodegroups,
            split_postings: self.text.split_postings,
        })?;
        let Some(sql) = sql else {
            return Ok(SearchAnswer {
                hits: Vec::new(),
                unindexed,
                unindexed_fields,
            });
        };
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(SearchHit {
                resource_id: r.get(0)?,
                graph_id: r.get(1)?,
                score: r.get(2)?,
            })
        })?;
        let mut hits = Vec::new();
        for row in rows {
            hits.push(row?);
        }
        Ok(SearchAnswer {
            hits,
            unindexed,
            unindexed_fields,
        })
    }

    /// The text part of [`excise`](Self::excise): write `text_<stem>.parquet` for
    /// the slice, so it stays searchable offline. Descriptor postings are kept for
    /// every resource the slice names (`_all` — a reference-grade resource can be
    /// found by name, as it can be listed by name); field postings only for the
    /// full-grade closure (`_closure`), like the tiles they come from.
    ///
    /// The statistics in the slice's footer are RECOMPUTED from the rows written —
    /// a slice's BM25 describes the slice, not the head it was cut from.
    ///
    /// Written only when this reader's text index covers everything it holds
    /// (no [`text_unindexed`](Self::text_unindexed) entry, tokeniser understood).
    /// Otherwise no file is written and the slice reports itself unindexed — the
    /// slice merges a layer's models into one store, so it could not say WHICH
    /// part was missing. Expects the `_closure` / `_all` temp tables `excise` fills.
    pub(crate) fn excise_text(
        &self,
        out_dir: &Path,
        stem: &str,
    ) -> Result<Option<std::path::PathBuf>, DuckError> {
        if !self.text.has_index || !self.text.gaps.is_empty() || self.text.refusal.is_some() {
            return Ok(None);
        }
        // A slice of postings written before the `tile_id` column carries no such
        // column either: all-NULL ids would read as "composable by tile".
        let cols = match self.text.all_tile_ids {
            true => COLS.to_string(),
            false => COLS.replace(", tile_id", ""),
        };
        let cols = cols.as_str();
        self.conn.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE _rm_text_slice AS \
             SELECT {cols} FROM text_index WHERE \
               (nodegroup_id = '{DESCRIPTOR_NODEGROUP}' AND resource_id IN (SELECT id FROM _all)) \
               OR (nodegroup_id <> '{DESCRIPTOR_NODEGROUP}' \
                   AND resource_id IN (SELECT id FROM _closure));"
        ))?;
        let mut stats = TextStats {
            docs: self
                .conn
                .query_row(
                    "SELECT count(DISTINCT resource_id) FROM _rm_text_slice",
                    [],
                    |r| r.get::<_, i64>(0),
                )?
                .max(0) as u64,
            fields: BTreeMap::new(),
        };
        {
            let mut stmt = self.conn.prepare(
                "SELECT node_id, count(*), sum(dl)::BIGINT FROM \
                 (SELECT DISTINCT resource_id, nodegroup_id, node_id, dl FROM _rm_text_slice) \
                 GROUP BY node_id ORDER BY node_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (node, docs, len) = row?;
                stats.fields.insert(
                    node,
                    FieldStats {
                        docs: docs.max(0) as u64,
                        len: len.max(0) as u64,
                    },
                );
            }
        }
        let stats_json = serde_json::to_string(&stats)
            .map_err(|e| DuckError::Compile(format!("excise: text statistics: {e}")))?;
        // What the slice's store indexes: every field some layer of this reader
        // indexes. (The slice merges layers and models into one store, so it
        // cannot say more; a field with no value in the slice is still listed,
        // which is what keeps "indexed, nothing matched" apart from "not indexed".)
        //
        // NOT under a tier's field cut: a full layer below a tiered one lists the
        // excluded fields' node ids in its footer, and they must not reach the
        // slice. The reader knows excluded nodegroups, not which nodes are in
        // them, so the slice then carries no list and is read as indexing the
        // descriptors and the fields it has postings for.
        let fields_kv = if self.excluded_nodegroups.is_empty() {
            let fields: std::collections::BTreeSet<&String> = self
                .text
                .coverage
                .layers
                .iter()
                .flat_map(|stores| stores.values().flatten())
                .collect();
            let json = serde_json::to_string(&fields)
                .map_err(|e| DuckError::Compile(format!("excise: text fields: {e}")))?;
            format!(", '{KV_FIELDS}': '{}'", sql_lit(&json))
        } else {
            String::new()
        };
        let path = out_dir.join(format!("{TEXT_FILE_PREFIX}{stem}.parquet"));
        self.conn.execute_batch(&format!(
            "COPY (SELECT {cols} FROM _rm_text_slice \
                   ORDER BY term, resource_id, nodegroup_id, node_id, {order_tile}) \
             TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE {DEFAULT_TEXT_ROW_GROUP_SIZE}, \
                      WRITE_BLOOM_FILTER false, \
                      KV_METADATA {{'{KV_TOKENIZER}': '{}', '{KV_STATS}': '{}'{fields_kv}}}); \
             DROP TABLE _rm_text_slice;",
            sql_lit(&path.display().to_string()),
            sql_lit(TOKENIZER_ID),
            sql_lit(&stats_json),
            order_tile = if self.text.all_tile_ids {
                "tile_id, tf"
            } else {
                "tf"
            },
        ))?;
        Ok(Some(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The layered `text_index` keeps PUSHDOWN: a `term = …` probe must prune the
    /// base on its row-group statistics, not scan it to resolve the shadowing.
    /// (The same property `shadow_set_union_prunes_where_the_window_scanned`
    /// checks for the edge composition.)
    #[test]
    fn a_term_probe_prunes_the_base_under_an_overlay() {
        const POSTINGS: i64 = 200_000;
        const TERMS: i64 = 2_000;
        let dir = std::env::temp_dir().join(format!("rm-text-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("text_base.parquet");
        let over_tiles = dir.join("tiles_over.parquet");
        let over_resources = dir.join("resources_over.parquet");
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(&format!(
            "COPY (SELECT ('t'||lpad((i%{TERMS})::VARCHAR,5,'0')) AS term, \
                   ('r'||(i//{TERMS})::VARCHAR) AS resource_id, 'g' AS graph_id, \
                   'ng' AS nodegroup_id, 'n' AS node_id, 1 AS tf, {TERMS} AS dl \
                   FROM range({POSTINGS}) t(i) ORDER BY term, resource_id) \
             TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE 2048, \
                      KV_METADATA {{'{KV_TOKENIZER}': '{TOKENIZER_ID}', \
                                   '{KV_STATS}': '{{\"docs\":100,\"fields\":{{\"n\":{{\"docs\":100,\"len\":200000}}}}}}'}});
             COPY (SELECT 'r7' AS resource_id, 'ng' AS nodegroup_id) TO '{}' (FORMAT PARQUET);
             COPY (SELECT 'r7' AS resource_id) TO '{}' (FORMAT PARQUET);",
            base.display(),
            over_tiles.display(),
            over_resources.display()
        ))
        .unwrap();
        let layers = vec![
            LayerText {
                text_files: vec![base.display().to_string()],
                stores: BTreeSet::new(),
                tiles_src: None,
                resources_src: None,
                compose: Default::default(),
            },
            // An overlay with NO text store that re-emits (r7, ng).
            LayerText {
                text_files: vec![],
                stores: BTreeSet::from(["over".to_string()]),
                tiles_src: Some(crate::local_src(&over_tiles.display().to_string())),
                resources_src: Some(crate::local_src(&over_resources.display().to_string())),
                compose: Default::default(),
            },
        ];
        let state = TextState::register(&conn, &layers, &HashSet::new()).unwrap();
        assert!(state.has_index);
        assert!(state.refusal.is_none(), "{:?}", state.refusal);
        assert_eq!(
            state.gaps,
            vec![TextGap {
                layer: 1,
                store: "over".into()
            }]
        );
        assert_eq!(state.stats.docs, 100);

        // 100 resources carry each term; the overlay hides r7's.
        let hits: i64 = conn
            .query_row(
                "SELECT count(*) FROM text_index WHERE term = 't00042'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 99);
        let range: i64 = conn
            .query_row(
                "SELECT count(*) FROM text_index WHERE term >= 't0004' AND term < 't0005'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(range, 990, "ten terms share the prefix");

        let plan: String = conn
            .query_row(
                "EXPLAIN ANALYZE SELECT count(*) FROM text_index WHERE term = 't00042'",
                [],
                |r| r.get::<_, String>(1),
            )
            .unwrap();
        let max_rows = plan
            .split_whitespace()
            .filter_map(|tok| {
                let digits: String = tok.chars().filter(|c| c.is_ascii_digit()).collect();
                (!digits.is_empty() && tok.chars().all(|c| c.is_ascii_digit() || c == ','))
                    .then(|| digits.parse::<i64>().ok())
                    .flatten()
            })
            .max()
            .unwrap_or(0);
        eprintln!("max operator cardinality for a term probe: {max_rows} of {POSTINGS}");
        assert!(
            max_rows * 20 < POSTINGS,
            "the term probe must prune the base ({max_rows} of {POSTINGS} rows reached an operator)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_stems_are_read_from_file_names() {
        assert_eq!(
            store_stem("/a/b/text_abc-1.parquet", "text_").as_deref(),
            Some("abc-1")
        );
        assert_eq!(
            store_stem("http://h/x/resources_g.parquet", "resources_").as_deref(),
            Some("g")
        );
        assert_eq!(store_stem("tiles_g", "tiles_").as_deref(), Some("g"));
        assert_eq!(store_stem("/a/context_g.parquet", "text_"), None);
        assert_eq!(store_stem("/a/redges_g.parquet", "edges_"), None);
    }
}
