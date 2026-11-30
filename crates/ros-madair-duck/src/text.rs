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
//! layer supersedes. A posting of `(resource, nodegroup)` is hidden when a higher
//! layer carries a TILE of that `(resource, nodegroup)`; a descriptor posting is
//! hidden when a higher layer carries the resource's entry row (`resources_*`).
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
use ros_madair_compile::{sql_lit, text_term_cond};
use ros_madair_format::text::{
    is_text_datatype, tokenize, FieldStats, TextStats, DESCRIPTOR_NODEGROUP, FIELD_DESCRIPTION,
    DEFAULT_TEXT_ROW_GROUP_SIZE, FIELD_NAME, KV_STATS, KV_TOKENIZER, TEXT_FILE_PREFIX,
    TOKENIZER_ID,
};
use ros_madair_query::{Descriptor, OntologyExpansion, Query, TextField};

use crate::{DuckError, DuckReader};

/// The columns of a postings row, in store order.
const COLS: &str = "term, resource_id, graph_id, nodegroup_id, node_id, tf, dl";
/// Per-field average lengths (`node_id`, `avgdl`), summed over the layers at open.
const FIELDS_TABLE: &str = "_rm_text_fields";

/// BM25 term-frequency saturation.
pub const BM25_K1: f64 = 1.2;
/// BM25 length normalisation.
pub const BM25_B: f64 = 0.75;

/// A layer's resources that no text store covers: layer `layer` (stack index,
/// base = 0) has `resources_<store>.parquet` / `tiles_<store>.parquet` but no
/// `text_<store>.parquet`. `store` is the graph id for a head, `slice` for an
/// offline slice's layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextGap {
    pub layer: usize,
    pub store: String,
}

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
}

fn file_list(files: &[String]) -> String {
    let list = files
        .iter()
        .map(|f| format!("'{}'", sql_lit(f)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{list}]")
}

/// `text_<X>.parquet` → `X`, for any of the store prefixes.
fn store_stem(file: &str, prefix: &str) -> Option<String> {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    name.strip_prefix(prefix)
        .map(|rest| rest.strip_suffix(".parquet").unwrap_or(rest).to_string())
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
        // Which layers hold resources no text store covers.
        for (i, layer) in layers.iter().enumerate() {
            let indexed: BTreeSet<String> = layer
                .text_files
                .iter()
                .filter_map(|f| store_stem(f, TEXT_FILE_PREFIX))
                .collect();
            for store in layer.stores.difference(&indexed) {
                state.gaps.push(TextGap {
                    layer: i,
                    store: store.clone(),
                });
            }
        }
        let cut = if excluded.is_empty() {
            String::new()
        } else {
            let mut ngs: Vec<&String> = excluded.iter().collect();
            ngs.sort();
            format!(
                "base.nodegroup_id NOT IN ({})",
                ngs.iter()
                    .map(|ng| format!("'{}'", sql_lit(ng)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let mut parts = Vec::new();
        for (i, layer) in layers.iter().enumerate() {
            if layer.text_files.is_empty() {
                continue;
            }
            // The keys every HIGHER layer redefines — whether or not it has a text
            // store of its own (see the module docs).
            let mut higher = Vec::new();
            for above in &layers[i + 1..] {
                if let Some(tiles) = &above.tiles_src {
                    higher.push(format!("SELECT resource_id, nodegroup_id FROM {tiles}"));
                }
                if let Some(resources) = &above.resources_src {
                    higher.push(format!(
                        "SELECT resource_id, '{DESCRIPTOR_NODEGROUP}' AS nodegroup_id \
                         FROM {resources}"
                    ));
                }
            }
            let mut conds = Vec::new();
            if !cut.is_empty() {
                conds.push(cut.clone());
            }
            if !higher.is_empty() {
                conds.push(format!(
                    "NOT EXISTS (SELECT 1 FROM ({}) h WHERE h.resource_id = base.resource_id \
                     AND h.nodegroup_id = base.nodegroup_id)",
                    higher.join(" UNION ALL ")
                ));
            }
            let filter = if conds.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", conds.join(" AND "))
            };
            parts.push(format!(
                "SELECT {COLS} FROM read_parquet({}, union_by_name=true) base{filter}",
                file_list(&layer.text_files)
            ));
            state.load_footers(conn, i, &layer.text_files);
        }
        conn.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {FIELDS_TABLE} (node_id VARCHAR, avgdl DOUBLE);"
        ))?;
        if parts.is_empty() {
            return Ok(state);
        }
        conn.execute_batch(&format!(
            "CREATE VIEW text_index AS {};",
            parts.join("\nUNION ALL\n")
        ))?;
        state.has_index = true;
        {
            let mut app = conn.appender(FIELDS_TABLE)?;
            for (node, f) in &state.stats.fields {
                if f.docs > 0 {
                    app.append_row(duckdb::params![node, f.len as f64 / f.docs as f64])?;
                }
            }
            app.flush()?;
        }
        Ok(state)
    }

    /// Read the tokeniser id and statistics from the footers of one layer's text
    /// files, adding the statistics up. Anything unexpected becomes the refusal.
    fn load_footers(&mut self, conn: &Connection, layer: usize, files: &[String]) {
        let mut refuse = |why: String| {
            self.refusal.get_or_insert(why);
        };
        let mut seen: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
        let rows: Result<Vec<(String, String, String)>, duckdb::Error> = (|| {
            let mut stmt = conn.prepare(&format!(
                "SELECT file_name, decode(key), decode(value) FROM parquet_kv_metadata({}) \
                 WHERE decode(key) IN ('{KV_TOKENIZER}', '{KV_STATS}')",
                file_list(files)
            ))?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect()
        })();
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => {
                refuse(format!(
                    "layer {layer}: cannot read the text index's footer metadata: {e}"
                ));
                return;
            }
        };
        for (file, key, value) in rows {
            let entry = seen.entry(file).or_default();
            if key == KV_TOKENIZER {
                entry.0 = Some(value);
            } else {
                entry.1 = Some(value);
            }
        }
        if seen.len() != files.len() {
            refuse(format!(
                "layer {layer}: a text index file carries no tokeniser id — it was not \
                 written by a Rós Madair emitter; re-emit the head"
            ));
        }
        for (file, (tokenizer, stats)) in seen {
            match tokenizer.as_deref() {
                Some(TOKENIZER_ID) => {}
                found => {
                    refuse(format!(
                        "layer {layer}: text index {file} was built with tokeniser {} but this \
                         reader implements '{TOKENIZER_ID}' — its terms would not match; re-emit \
                         the head (or upgrade the reader)",
                        found.map_or("<none>".to_string(), |t| format!("'{t}'"))
                    ));
                    continue;
                }
            }
            match stats.as_deref().map(serde_json::from_str::<TextStats>) {
                Some(Ok(s)) => {
                    self.stats.docs += s.docs;
                    for (node, f) in s.fields {
                        let sum = self.stats.fields.entry(node).or_default();
                        sum.docs += f.docs;
                        sum.len += f.len;
                    }
                }
                _ => refuse(format!(
                    "layer {layer}: text index {file} has no readable statistics \
                     ('{KV_STATS}'); re-emit the head"
                )),
            }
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
}

impl SearchAnswer {
    /// Whether every layer's resources were searchable.
    pub fn is_complete(&self) -> bool {
        self.unindexed.is_empty()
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
    /// it (no store, or one built with a different tokeniser).
    pub(crate) fn require_text_for(&self, query: &Query) -> Result<(), DuckError> {
        match &query.r#where {
            Some(expr) if ros_madair_query::uses_text(expr) => self.text.require(),
            _ => Ok(()),
        }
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
    /// error. A stack only partly indexed answers and says so in
    /// [`SearchAnswer::unindexed`].
    pub fn search(&self, text: &str, opts: &SearchOptions<'_>) -> Result<SearchAnswer, DuckError> {
        self.text.require()?;
        let unindexed = self.text.gaps.clone();
        let terms = tokenize(text);
        if terms.is_empty() || opts.limit == 0 {
            return Ok(SearchAnswer {
                hits: Vec::new(),
                unindexed,
            });
        }
        // Scope: model + fields.
        let mut scope: Vec<String> = Vec::new();
        if let Some(model) = opts.model {
            scope.push(format!("graph_id = '{}'", sql_lit(&model.graphid)));
        }
        let path_graph = opts.model.or(opts.filter.as_ref().map(|f| f.graph));
        let mut nodes: Vec<String> = Vec::new();
        for field in &opts.fields {
            let id = match field {
                TextField::Descriptor(Descriptor::Name) => FIELD_NAME.to_string(),
                TextField::Descriptor(Descriptor::Description) => FIELD_DESCRIPTION.to_string(),
                TextField::Path(path) => {
                    let graph = path_graph.ok_or_else(|| {
                        DuckError::Compile(format!(
                            "search: field '{path}' is a node path — set `model` (or a \
                             `filter`) so it can be resolved"
                        ))
                    })?;
                    let node = graph.find_node_by_alias(path).ok_or_else(|| {
                        DuckError::Compile(format!("search: unknown field alias '{path}'"))
                    })?;
                    if !is_text_datatype(&node.datatype) {
                        return Err(DuckError::Compile(format!(
                            "search: '{path}' is a '{}' node, not a string field",
                            node.datatype
                        )));
                    }
                    if let Some(ng) = node.nodegroup_id.as_ref() {
                        if self.excluded_nodegroups.contains(ng) {
                            return Err(DuckError::Compile(format!(
                                "denied: '{path}' is out of scope for this tier \
                                 (nodegroup '{ng}' was excluded at emit)"
                            )));
                        }
                    }
                    node.nodeid.clone()
                }
            };
            if !nodes.contains(&id) {
                nodes.push(id);
            }
        }
        if !nodes.is_empty() {
            scope.push(format!(
                "node_id IN ({})",
                nodes
                    .iter()
                    .map(|n| format!("'{}'", sql_lit(n)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let scope = if scope.is_empty() {
            String::new()
        } else {
            format!("{} AND ", scope.join(" AND "))
        };
        // One arm per distinct term; the prefix term is the last one typed.
        let last = terms.len() - 1;
        let mut seen: HashSet<(&str, bool)> = HashSet::new();
        let mut arms = Vec::new();
        for (i, term) in terms.iter().enumerate() {
            let prefix = opts.prefix && i == last;
            if !seen.insert((term.as_str(), prefix)) {
                continue;
            }
            let ti = arms.len();
            let cond = text_term_cond(term, prefix);
            arms.push(if prefix {
                format!(
                    "SELECT {ti} AS ti, resource_id, any_value(graph_id) AS graph_id, node_id, \
                     sum(tf)::DOUBLE AS tf, any_value(dl)::DOUBLE AS dl \
                     FROM text_index WHERE {scope}{cond} \
                     GROUP BY resource_id, nodegroup_id, node_id"
                )
            } else {
                format!(
                    "SELECT {ti} AS ti, resource_id, graph_id, node_id, \
                     tf::DOUBLE AS tf, dl::DOUBLE AS dl \
                     FROM text_index WHERE {scope}{cond}"
                )
            });
        }
        let filter = match &opts.filter {
            Some(f) => {
                self.require_text_for(f.query)?;
                let mut graphs: Vec<&StaticGraph> = Vec::with_capacity(1 + f.linked.len());
                graphs.push(f.graph);
                graphs.extend_from_slice(f.linked);
                format!(
                    " WHERE resource_id IN ({})",
                    self.matching_ids_select(
                        f.query,
                        f.graph,
                        &graphs,
                        f.registry,
                        &OntologyExpansion::default()
                    )?
                )
            }
            None => String::new(),
        };
        let n = self.text.stats.docs as f64;
        let sql = format!(
            "WITH q AS MATERIALIZED ({arms}),
             df AS (SELECT ti, count(DISTINCT resource_id)::DOUBLE AS df FROM q GROUP BY ti),
             m AS (SELECT resource_id FROM q{filter} GROUP BY resource_id \
                   HAVING count(DISTINCT ti) = {n_terms})
             SELECT q.resource_id, any_value(q.graph_id),
                    round(sum(ln(1 + (greatest({n}, df.df) - df.df + 0.5) / (df.df + 0.5))
                              * q.tf * ({k1} + 1)
                              / (q.tf + {k1} * (1 - {b} + {b} * q.dl / coalesce(f.avgdl, q.dl)))), 6)
                      AS score
             FROM q JOIN m ON m.resource_id = q.resource_id
                    JOIN df ON df.ti = q.ti
                    LEFT JOIN {FIELDS_TABLE} f ON f.node_id = q.node_id
             GROUP BY q.resource_id
             ORDER BY score DESC, q.resource_id
             LIMIT {limit}",
            arms = arms.join("\nUNION ALL\n"),
            n_terms = arms.len(),
            k1 = BM25_K1,
            b = BM25_B,
            limit = opts.limit,
        );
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
        Ok(SearchAnswer { hits, unindexed })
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
        self.conn.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE _rm_text_slice AS \
             SELECT {COLS} FROM text_index WHERE \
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
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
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
        let path = out_dir.join(format!("{TEXT_FILE_PREFIX}{stem}.parquet"));
        self.conn.execute_batch(&format!(
            "COPY (SELECT {COLS} FROM _rm_text_slice \
                   ORDER BY term, resource_id, nodegroup_id, node_id) \
             TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE {DEFAULT_TEXT_ROW_GROUP_SIZE}, \
                      WRITE_BLOOM_FILTER false, \
                      KV_METADATA {{'{KV_TOKENIZER}': '{}', '{KV_STATS}': '{}'}}); \
             DROP TABLE _rm_text_slice;",
            sql_lit(&path.display().to_string()),
            sql_lit(TOKENIZER_ID),
            sql_lit(&stats_json),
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
            },
            // An overlay with NO text store that re-emits (r7, ng).
            LayerText {
                text_files: vec![],
                stores: BTreeSet::from(["over".to_string()]),
                tiles_src: Some(crate::local_src(&over_tiles.display().to_string())),
                resources_src: Some(crate::local_src(&over_resources.display().to_string())),
            },
        ];
        let state = TextState::register(&conn, &layers, &HashSet::new()).unwrap();
        assert!(state.has_index);
        assert!(state.refusal.is_none(), "{:?}", state.refusal);
        assert_eq!(state.gaps, vec![TextGap { layer: 1, store: "over".into() }]);
        assert_eq!(state.stats.docs, 100);

        // 100 resources carry each term; the overlay hides r7's.
        let hits: i64 = conn
            .query_row("SELECT count(*) FROM text_index WHERE term = 't00042'", [], |r| r.get(0))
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
        assert_eq!(store_stem("/a/b/text_abc-1.parquet", "text_").as_deref(), Some("abc-1"));
        assert_eq!(store_stem("http://h/x/resources_g.parquet", "resources_").as_deref(), Some("g"));
        assert_eq!(store_stem("tiles_g", "tiles_").as_deref(), Some("g"));
        assert_eq!(store_stem("/a/context_g.parquet", "text_"), None);
        assert_eq!(store_stem("/a/redges_g.parquet", "edges_"), None);
    }
}
