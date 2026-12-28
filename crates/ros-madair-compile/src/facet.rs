// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Faceted counts**: lower a [`Query`] plus a list of [`FacetSpec`]s to ONE SQL
//! statement that computes the matching set once and groups it per facet.
//!
//! Like the rest of this crate it only generates SQL (no libduckdb), so the
//! native reader and the browser run the same statement and decode it with the
//! same [`FacetPlan::assemble`].
//!
//! # The statement
//!
//! ```text
//! WITH _rm_base AS MATERIALIZED (<the compiled matching-ids SELECT>),
//!      _rm_f0   AS MATERIALIZED (SELECT DISTINCT resource_id, key …),   -- facet 0's (resource, bucket) pairs
//!      _rm_f0g  AS MATERIALIZED (SELECT key, count(*) AS n FROM _rm_f0 GROUP BY key),
//!      …
//! SELECT facet, row_kind, key, label, n, ord …   -- one UNION ALL branch per row kind
//! ORDER BY facet, ord
//! ```
//!
//! Every facet kind reduces to the same intermediate: the DISTINCT
//! `(resource_id, key)` pairs of the matching resources. Grouping that by `key`
//! gives "distinct resources per bucket"; counting its distinct `resource_id`s
//! gives "resources with any value", hence `missing`. The base set is a
//! materialized CTE, so it is evaluated once however many facets read it.
//!
//! # A query with no `where`
//!
//! When the matching set is "every resource of the model(s)" the statement is
//! shorter in two ways (see [`compile_facets`]):
//!
//! - a concept, ordered or forward link facet reads its store WITHOUT the
//!   `resource_id IN (SELECT … FROM _rm_base)` semijoin. Every row of those
//!   stores under one of the model's fields belongs to a tile of that model, and
//!   a resource with a tile is in the base set, so the semijoin removes nothing.
//!   (This holds for the composed views of a layered reader too: a derived row
//!   is visible exactly when the tile it came from is.) Done unless
//!   [`Capabilities::reference_grade`] is set: an offline slice keeps the edges
//!   of its reference-grade resources, which have no tile, so there the
//!   statement is the one a query with a `where` gets.
//! - with [`Capabilities::entry_universe`], `_rm_base` — which then only the
//!   total, a `model` facet and an inverse link facet read — comes from the
//!   entry table (`resources`, one row per resource) instead of from `tiles`.
//!   That is NOT the same set when the entry table lists resources that have no
//!   tile. [`entry_universe`] is the rule that says when it is the same set,
//!   from what a reader has already judged about each layer; every reader
//!   (native, HTTP, browser) sets the flag from it unless the caller overrides.
//!
//! Result columns: `facet INTEGER` (index into the specs; `-1` for the total),
//! `row_kind VARCHAR` (`total` | `with_value` | `bucket_count` | `bucket`),
//! `key VARCHAR`, `label VARCHAR`, `n BIGINT`, `ord BIGINT`.
//!
//! # Layers
//!
//! Nothing here knows about layers: the statement reads the same composed views
//! (`concept_index`, `ordered_index`, `edges`, `resources`, `concepts`) the query
//! lowering reads, so an overlay changes a facet exactly as it changes a filter.

use std::collections::HashSet;

use alizarin_core::extension_type_registry::{ExtensionTypeRegistry, IndexClass};
use alizarin_core::graph::{StaticGraph, StaticNode};
use ros_madair_handlers::ontology::link_properties;
use ros_madair_query::{
    Expr, FacetBucket, FacetKey, FacetResult, FacetResults, FacetSpec, FieldRef, ModelRef,
    OntologyExpansion, Query,
};

use super::{
    compile_query_expanding, describe_model, graphs_of_class, inverse_fields_toward,
    node_config_value, resolve_node, sql_lit, subtree_ids_sql, CompileError,
};

/// Which backend artifacts the caller has registered — the flags
/// [`compile_query`](super::compile_query) takes one by one, plus `has_resources`
/// (the per-resource entry table, which only the `Model` facet reads).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub has_catalog: bool,
    pub has_edges: bool,
    pub has_concept_index: bool,
    pub has_ordered: bool,
    pub has_grid: bool,
    pub has_resources: bool,
    pub spatial: bool,
    /// The entry table (`resources`) lists exactly the resources that count as
    /// "every resource of a model": for a query with no `where`, take the base
    /// set from it (`WHERE graph_id = …`) instead of from `tiles`. Reading one
    /// row per resource instead of every tile row is what makes an unfiltered
    /// facet cheap over HTTP.
    ///
    /// Set it from [`entry_universe`] (which is what the readers do by
    /// default), or leave it `false`. The two sets differ — and so do
    /// `total` and every `missing` — whenever the entry table has a row for a
    /// resource with no tile: an offline slice's reference-grade resources, a
    /// resource emitted with no tiles, a resource whose every tile a tier's
    /// field cut removed. With `false` the base set is the one
    /// `compile_query` gives, so `total` is `count_records`. Ignored without
    /// `has_resources`, and when the reader has a tier field cut.
    pub entry_universe: bool,
    /// The stack may hold derived rows for resources that have NO TILE — an
    /// offline slice does: the edges of its reference-grade resources are in
    /// its edge store. With it, a query with no `where` is compiled exactly as
    /// one with a `where` (the base set from the query lowering, every facet
    /// store semijoined to it; `entry_universe` ignored), because "every row of
    /// the store belongs to a resource in the base set" no longer holds. Set it
    /// from [`reference_grade`].
    pub reference_grade: bool,
}

/// What a reader knows about ONE layer of its stack, for [`entry_universe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryLayer {
    /// A head with a judged `manifest.json`.
    Head {
        /// The manifest has a `tier` (any: a field cut, a model cut or a row cut).
        tiered: bool,
        /// The sum of `models[].resource_count` — which the emitter counts as
        /// the DISTINCT resources that have at least one tile row.
        tiled_resources: u64,
        /// The number of rows in the layer's entry table(s)
        /// (`resources_*.parquet`); `Some(0)` when it has none, `None` when
        /// nobody counted. A Parquet footer answers it (`SELECT count(*)`).
        entry_rows: Option<u64>,
    },
    /// A layer of an offline slice.
    Slice,
    /// A layer opened with no manifest read (a bare glob, or a directory with
    /// no readable `manifest.json` under a permissive policy).
    NoManifest,
}

impl EntryLayer {
    /// From a layer's `manifest.json` as parsed JSON (a head's, or a slice
    /// root's), plus the entry-row count if the caller has it. Anything that is
    /// not an object with a `models` array is [`EntryLayer::NoManifest`].
    pub fn from_manifest_json(manifest: &serde_json::Value, entry_rows: Option<u64>) -> Self {
        if manifest.get("kind").and_then(|k| k.as_str()) == Some("offline-slice") {
            return EntryLayer::Slice;
        }
        let Some(models) = manifest.get("models").and_then(|m| m.as_array()) else {
            return EntryLayer::NoManifest;
        };
        let mut tiled = 0u64;
        for m in models {
            match m.get("resource_count").and_then(|n| n.as_u64()) {
                Some(n) => tiled += n,
                None => return EntryLayer::NoManifest,
            }
        }
        EntryLayer::Head {
            tiered: manifest.get("tier").is_some_and(|t| !t.is_null()),
            tiled_resources: tiled,
            entry_rows,
        }
    }
}

/// Whether the composed entry table (`resources`) of a stack lists EXACTLY the
/// resources its composed `tiles` do — i.e. whether
/// [`Capabilities::entry_universe`] may be set. `Ok(())` when it does; otherwise
/// the first reason it cannot be relied on, naming the layer (by index, base
/// first). `layers` is the whole stack.
///
/// It holds when EVERY layer is a full head whose entry table has one row per
/// resource with tiles:
///
/// 1. the layer has a judged manifest — nothing is known about a bare glob;
/// 2. it is not a layer of an offline slice — a slice's entry table also lists
///    its reference-grade resources, which have no tiles;
/// 3. its manifest has no `tier` — a field cut can remove every tile of a
///    resource and leave its entry row;
/// 4. its entry table has exactly as many rows as the manifest counts
///    resources with tiles (`Σ models[].resource_count`). The emitter writes an
///    entry row for every resource it is given, including one with no tiles,
///    and counts `resource_count` over the tile rows; every resource with a
///    tile has an entry row; so the two numbers are equal exactly when no entry
///    row is tile-less and none is repeated.
///
/// Composition keeps it: the composed `resources` view holds one layer's rows
/// per resource id and the composed `tiles` view at least one tile of every
/// resource any layer has a tile for, so both are the union over the layers.
/// (Assumed, not checked: a resource id is of the same model in every layer.)
pub fn entry_universe(layers: &[EntryLayer]) -> Result<(), String> {
    if layers.is_empty() {
        return Err("no layer with a judged manifest".into());
    }
    for (i, layer) in layers.iter().enumerate() {
        match layer {
            EntryLayer::NoManifest => {
                return Err(format!("layer {i} was opened without a judged manifest"))
            }
            EntryLayer::Slice => {
                return Err(format!(
                    "layer {i} is an offline slice (its entry table also lists reference-grade                      resources, which have no tiles)"
                ))
            }
            EntryLayer::Head { tiered: true, .. } => {
                return Err(format!(
                    "layer {i} is a tiered head (a field cut can leave an entry row with no tile)"
                ))
            }
            EntryLayer::Head { entry_rows: None, .. } => {
                return Err(format!("layer {i}: the entry table's row count is not known"))
            }
            EntryLayer::Head {
                tiled_resources,
                entry_rows: Some(rows),
                ..
            } if rows != tiled_resources => {
                return Err(format!(
                    "layer {i}: the entry table has {rows} rows but the manifest counts                      {tiled_resources} resources with tiles (a resource with no tile, or a                      repeated entry row)"
                ))
            }
            EntryLayer::Head { .. } => {}
        }
    }
    Ok(())
}

/// Whether a stack may hold derived rows (edges) for resources with no tile —
/// what [`Capabilities::reference_grade`] says: `true` when any layer is an
/// offline slice or was opened without a manifest (unknown is treated as "may"),
/// and for an empty stack.
pub fn reference_grade(layers: &[EntryLayer]) -> bool {
    layers.is_empty() || layers.iter().any(|l| !matches!(l, EntryLayer::Head { .. }))
}

/// One decoded row of a facet statement (see the module docs for the columns).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacetRow {
    pub facet: i64,
    pub row_kind: String,
    pub key: Option<String>,
    pub label: Option<String>,
    pub n: i64,
}

/// What a facet's `key` column holds — how [`FacetPlan::assemble`] types it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Shape {
    Concept,
    /// The quantized boundaries; `key` is the bucket index (0..=len). The flag
    /// is set for a dated field, whose values count in every bucket they overlap.
    Ordered(Vec<i64>, bool),
    Resource,
    Model,
}

/// A compiled facet request: the statement to run and how to read its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacetPlan {
    /// One `SELECT` (it starts with `WITH`); run it as is.
    pub sql: String,
    shapes: Vec<Shape>,
}

/// Where a concept bucket's label comes from: the catalogue's one label per
/// concept (English, else the lowest language key, fixed when the head was
/// emitted). [`FacetPlan::with_label_languages`] replaces exactly this text.
const CATALOG_LABELS: &str =
    "(SELECT concept_id, min(label) AS label FROM concepts GROUP BY concept_id)";

impl FacetPlan {
    /// The same statement with every concept bucket labelled in the caller's
    /// languages: the concept's preferred label in the first of `languages` it
    /// has one in, from the `concept_labels` view
    /// ([`preferred_labels_select`](crate::concept_labels::preferred_labels_select)),
    /// and the catalogue's label for a concept that view does not list. Counts,
    /// keys and order are untouched; only the `label` column can differ.
    ///
    /// The caller must have the `concept_labels` view registered (a head
    /// emitted with `--no-concept-labels` has none: then do not call this).
    /// With no languages the plan is returned as it is.
    pub fn with_label_languages(mut self, languages: &[&str]) -> Self {
        if languages.is_empty() {
            return self;
        }
        let localised = format!(
            "(SELECT k.concept_id, coalesce(l.label, k.label) AS label FROM {CATALOG_LABELS} k \
             LEFT JOIN ({}) l ON l.concept_id = k.concept_id)",
            crate::concept_labels::preferred_labels_select(languages)
        );
        self.sql = self.sql.replace(
            &format!("LEFT JOIN {CATALOG_LABELS} c ON"),
            &format!("LEFT JOIN {localised} c ON"),
        );
        self
    }

    /// Turn the statement's rows (any order) into [`FacetResults`].
    pub fn assemble(
        &self,
        rows: impl IntoIterator<Item = FacetRow>,
    ) -> Result<FacetResults, CompileError> {
        let mut total: u64 = 0;
        let mut with_value = vec![0u64; self.shapes.len()];
        let mut bucket_count = vec![0u64; self.shapes.len()];
        let mut buckets: Vec<Vec<FacetBucket>> = vec![Vec::new(); self.shapes.len()];
        // Ordered: the counts per bucket index, filled densely below.
        let mut dense: Vec<Vec<u64>> = self
            .shapes
            .iter()
            .map(|s| match s {
                Shape::Ordered(b, _) => vec![0; b.len() + 1],
                _ => Vec::new(),
            })
            .collect();
        for row in rows {
            let n = row.n.max(0) as u64;
            if row.row_kind == "total" {
                total = n;
                continue;
            }
            let i = usize::try_from(row.facet)
                .ok()
                .filter(|i| *i < self.shapes.len())
                .ok_or_else(|| {
                    CompileError(format!(
                        "facet row names facet {} of {}",
                        row.facet,
                        self.shapes.len()
                    ))
                })?;
            match row.row_kind.as_str() {
                "with_value" => with_value[i] = n,
                "bucket_count" => bucket_count[i] = n,
                "bucket" => {
                    let key = row.key.ok_or_else(|| {
                        CompileError(format!("facet {i}: a bucket row has no key"))
                    })?;
                    let key = match &self.shapes[i] {
                        Shape::Concept => FacetKey::Concept(key),
                        Shape::Resource => FacetKey::Resource(key),
                        Shape::Model => FacetKey::Model(key),
                        Shape::Ordered(..) => {
                            let slot = key
                                .parse::<usize>()
                                .ok()
                                .and_then(|k| dense[i].get_mut(k))
                                .ok_or_else(|| {
                                    CompileError(format!("facet {i}: bad range bucket '{key}'"))
                                })?;
                            *slot = n;
                            continue;
                        }
                    };
                    buckets[i].push(FacetBucket {
                        key,
                        label: row.label.filter(|l| !l.is_empty()),
                        count: n,
                    });
                }
                other => {
                    return Err(CompileError(format!(
                        "facet {i}: unknown row kind '{other}'"
                    )))
                }
            }
        }
        let facets = self
            .shapes
            .iter()
            .enumerate()
            .map(|(i, shape)| {
                let mut out = std::mem::take(&mut buckets[i]);
                let mut count = bucket_count[i];
                match shape {
                    Shape::Ordered(bounds, _) => {
                        out = dense[i]
                            .iter()
                            .enumerate()
                            .map(|(k, n)| FacetBucket {
                                key: FacetKey::Range {
                                    lo: k.checked_sub(1).map(|k| bounds[k]),
                                    hi: bounds.get(k).copied(),
                                },
                                label: None,
                                count: *n,
                            })
                            .collect();
                        count = out.len() as u64;
                    }
                    // The statement already orders and cuts; re-sorting here makes
                    // the answer independent of the order the rows were handed in.
                    _ => out.sort_by(|a, b| {
                        b.count
                            .cmp(&a.count)
                            .then_with(|| a.key_text().cmp(b.key_text()))
                    }),
                }
                FacetResult {
                    buckets: out,
                    bucket_count: count,
                    missing: total.saturating_sub(with_value[i]),
                    spans: matches!(shape, Shape::Ordered(_, true))
                        .then(|| ros_madair_query::facet::FACET_SPANS_NOTE.to_string()),
                }
            })
            .collect();
        Ok(FacetResults { total, facets })
    }
}

/// Sort key for the non-range buckets.
trait KeyText {
    fn key_text(&self) -> &str;
}
impl KeyText for FacetBucket {
    fn key_text(&self) -> &str {
        match &self.key {
            FacetKey::Concept(k) | FacetKey::Resource(k) | FacetKey::Model(k) => k,
            FacetKey::Range { .. } => "",
        }
    }
}

/// Compile `query` and `specs` to one facet statement.
///
/// `graph` / `graphs` / `registry` / `excluded_nodegroups` / `expansion` are
/// exactly what [`compile_query_expanding`] takes, and the query is lowered by
/// it, so its refusals (tier, unknown path, missing store) apply unchanged.
///
/// A facet is refused, like a filter is, when:
/// - its field does not resolve, or is not indexed for that kind;
/// - the store it reads is absent (`concepts_*` / `ordered_*` / `edges_*` /
///   `resources_*` not registered), or `rollup` / `under` is asked without the
///   concept catalog — an error, never empty counts;
/// - ANY field it stands for lies in a tier-excluded nodegroup (`denied: …`).
#[allow(clippy::too_many_arguments)]
pub fn compile_facets(
    query: &Query,
    graph: &StaticGraph,
    graphs: &[&StaticGraph],
    registry: &ExtensionTypeRegistry,
    caps: &Capabilities,
    excluded_nodegroups: &HashSet<String>,
    expansion: &OntologyExpansion,
    specs: &[FacetSpec],
) -> Result<FacetPlan, CompileError> {
    let base = compile_query_expanding(
        query,
        graph,
        graphs,
        registry,
        caps.has_catalog,
        caps.has_edges,
        caps.has_concept_index,
        caps.has_ordered,
        caps.has_grid,
        caps.spatial,
        excluded_nodegroups,
        expansion,
    )?;
    // No `where` (or an empty `all`): the matching set is every resource of the
    // model(s) in scope.
    let whole = match &query.r#where {
        None => true,
        Some(Expr::All(children)) => children.is_empty(),
        Some(_) => false,
    };
    facets_over(
        &base,
        whole,
        &query.model,
        graph,
        graphs,
        registry,
        caps,
        excluded_nodegroups,
        expansion,
        specs,
    )
}

/// [`compile_facets`] over an already-compiled matching-ids `SELECT` (`base`, a
/// query returning a `resource_id` column — what [`compile_query`](super::compile_query)
/// produces). `model` is the `Query.model` that select was compiled for: it
/// decides which models' fields a facet's `field` is looked up in.
#[allow(clippy::too_many_arguments)]
pub fn compile_facets_over(
    base: &str,
    model: &ModelRef,
    graph: &StaticGraph,
    graphs: &[&StaticGraph],
    registry: &ExtensionTypeRegistry,
    caps: &Capabilities,
    excluded_nodegroups: &HashSet<String>,
    expansion: &OntologyExpansion,
    specs: &[FacetSpec],
) -> Result<FacetPlan, CompileError> {
    facets_over(
        base,
        false,
        model,
        graph,
        graphs,
        registry,
        caps,
        excluded_nodegroups,
        expansion,
        specs,
    )
}

/// [`compile_facets_over`]; `whole` says `base` selects every resource of the
/// model(s) in scope (the module docs say what that allows).
#[allow(clippy::too_many_arguments)]
fn facets_over(
    base: &str,
    whole: bool,
    model: &ModelRef,
    graph: &StaticGraph,
    graphs: &[&StaticGraph],
    registry: &ExtensionTypeRegistry,
    caps: &Capabilities,
    excluded_nodegroups: &HashSet<String>,
    expansion: &OntologyExpansion,
    specs: &[FacetSpec],
) -> Result<FacetPlan, CompileError> {
    let roots: Vec<&StaticGraph> = match model {
        ModelRef::Id(_) => vec![graph],
        ModelRef::Class(class) => graphs_of_class(graphs, class, expansion)?,
    };
    // A slice's stores are not closed over its tiles: no shortcut.
    let whole = whole && !caps.reference_grade;
    let cx = Cx {
        roots: &roots,
        graphs,
        registry,
        caps,
        excluded: excluded_nodegroups,
        expansion,
        whole,
        entry: whole && caps.entry_universe && caps.has_resources && excluded_nodegroups.is_empty(),
    };
    let mut ctes = vec![if cx.entry {
        // Not materialized: the total is then a count over the entry table's
        // `graph_id` alone, with no list of ids built.
        format!(
            "_rm_base AS NOT MATERIALIZED (SELECT resource_id FROM resources WHERE {})",
            cx.root_models("graph_id")
        )
    } else {
        format!("_rm_base AS MATERIALIZED (SELECT resource_id FROM ({base}) t)")
    }];
    let mut branches = vec![
        "SELECT -1 AS facet, 'total' AS row_kind, CAST(NULL AS VARCHAR) AS key, \
         CAST(NULL AS VARCHAR) AS label, count(*)::BIGINT AS n, 0::BIGINT AS ord FROM _rm_base"
            .to_string(),
    ];
    let mut shapes = Vec::with_capacity(specs.len());
    for (i, spec) in specs.iter().enumerate() {
        let f = format!("_rm_f{i}");
        let lowered = cx.lower(spec, &f)?;
        ctes.extend(lowered.ctes);
        // The grouped counts, optionally restricted to some keys (`under`).
        ctes.push(format!(
            "{f}g AS MATERIALIZED (SELECT key, count(*)::BIGINT AS n FROM {f}{} GROUP BY key)",
            lowered.key_filter
        ));
        branches.push(format!(
            "SELECT {i}, 'with_value', NULL, NULL, count(DISTINCT resource_id)::BIGINT, 0 FROM {f}"
        ));
        branches.push(format!(
            "SELECT {i}, 'bucket_count', NULL, NULL, count(*)::BIGINT, 0 FROM {f}g"
        ));
        // Top-N first, labels after: the catalog is joined to at most `limit` keys.
        let limit = match lowered.limit {
            Some(n) => format!(" LIMIT {n}"),
            None => String::new(),
        };
        let top = format!(
            "SELECT key, n, row_number() OVER (ORDER BY n DESC, key ASC) AS ord \
             FROM {f}g ORDER BY n DESC, key ASC{limit}"
        );
        branches.push(if lowered.labels {
            format!(
                "SELECT {i}, 'bucket', t.key, c.label, t.n, t.ord FROM ({top}) t \
                 LEFT JOIN {CATALOG_LABELS} c ON c.concept_id = t.key"
            )
        } else {
            format!("SELECT {i}, 'bucket', t.key, NULL, t.n, t.ord FROM ({top}) t")
        });
        shapes.push(lowered.shape);
    }
    let sql = format!(
        "WITH {}\n{}\nORDER BY facet, ord",
        ctes.join(",\n"),
        branches.join("\nUNION ALL\n")
    );
    Ok(FacetPlan { sql, shapes })
}

/// Quantize a raw boundary for an `Ordered` facet on the field `alias` of
/// `graph`: the LOWER end of [`quantize_ordered_bounds`]. A boundary is the first
/// key of the bucket above it, so "the 1800s" is the boundaries `"1800"`,
/// `"1900"` (each its 1 January).
pub fn quantize_ordered(
    graph: &StaticGraph,
    alias: &str,
    registry: &ExtensionTypeRegistry,
    raw: &str,
) -> Result<i64, CompileError> {
    quantize_ordered_bounds(graph, alias, registry, raw).map(|(lower, _)| lower)
}

/// Quantize a raw value for an ordered field into the `(lower, upper)` keys it
/// covers, with the SAME function the emitter used for that field:
///
/// - a `date` / `edtf` field takes what `ros_madair_handlers::date_bounds`
///   reads for that datatype (a plain date; on an `edtf` field also seasons,
///   qualified and `X` dates and intervals): `lower` is the value's first day
///   and `upper` its last, in days from 1970-01-01 — `"0812"` is
///   `(0812-01-01, 0812-12-31)`, `"0800/0812"` is `(0800-01-01, 0812-12-31)`.
///   An open end (`"../0812"`) gives the open-range sentinel on that side
///   (`i64::MIN + 1` / `i64::MAX`), so a `Range` built from it is open there.
///   Qualifiers on an endpoint are ignored;
/// - a `number` field takes a decimal, fixed-point at the node's `decimals`
///   (default 6): `lower == upper`.
///
/// How the two ends are used: a `Range` from A to B is
/// `lo = lower(A), hi = upper(B)` (so "from 0812 to 0812", or "in 812", covers
/// the whole year); `Before X` takes `lower(X)`; `After X` takes `upper(X)`; a
/// facet boundary takes `lower`.
pub fn quantize_ordered_bounds(
    graph: &StaticGraph,
    alias: &str,
    registry: &ExtensionTypeRegistry,
    raw: &str,
) -> Result<(i64, i64), CompileError> {
    let node = resolve_node(graph, alias)?;
    if !matches!(index_class(node, registry), IndexClass::Ordered) {
        return Err(CompileError(format!(
            "'{alias}' (datatype '{}') is not an ordered field",
            node.datatype
        )));
    }
    let key = match key_space(node) {
        KeySpace::Date => ros_madair_handlers::date_bounds(&node.datatype, raw)
            .map(|b| (b.lower.unwrap_or(i64::MIN + 1), b.upper.unwrap_or(i64::MAX))),
        KeySpace::Number(scale) => raw
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(|v| ros_madair_handlers::quantize_number(v, scale))
            .map(|q| (q, q)),
        // An extension's ordered datatype: the bound is read as the emitter
        // read the field's values, through the handler (`ordered_bounds`).
        KeySpace::Other(_) => alizarin_core::quantize::ordered_bounds(
            registry,
            &node.datatype,
            raw.trim(),
            node_config_value(node).as_ref(),
        ),
    };
    key.ok_or_else(|| {
        CompileError(format!(
            "'{raw}' is not a valid value for '{alias}' (datatype '{}')",
            node.datatype
        ))
    })
}

/// How an ordered node's values were quantized at emit (see `ros-madair-emit`'s
/// ordered melt): two fields share boundaries only if this is equal.
#[derive(Debug, Clone, PartialEq, Eq)]
enum KeySpace {
    Date,
    Number(u32),
    /// An extension's ordered datatype, with the node config its keys depend
    /// on (a `duration`'s scale): the datatype, then that config as JSON.
    Other(String),
}

fn key_space(node: &StaticNode) -> KeySpace {
    match node.datatype.as_str() {
        "date" | "edtf" => KeySpace::Date,
        "number" => KeySpace::Number(ros_madair_handlers::number_scale(
            node_config_value(node).as_ref(),
        )),
        // The keys of two such fields compare only on one scale. Which config
        // keys set it is the handler's business, so the whole config is the
        // key space, less what plainly is not part of it (`display` is how a
        // value is shown, and may change with nothing stored changing).
        other => {
            let mut config = node_config_value(node).unwrap_or(serde_json::Value::Null);
            if let Some(o) = config.as_object_mut() {
                o.retain(|k, v| {
                    !v.is_null() && !["label", "i18n_properties", "display"].contains(&k.as_str())
                });
            }
            KeySpace::Other(format!("{other} {config}"))
        }
    }
}

fn index_class(node: &StaticNode, registry: &ExtensionTypeRegistry) -> IndexClass {
    ros_madair_handlers::node_index_class(
        &node.datatype,
        node_config_value(node).as_ref(),
        Some(registry),
    )
}

/// One facet's contribution to the statement.
struct Lowered {
    /// CTEs ending with `<f>`: the distinct `(resource_id, key)` pairs.
    ctes: Vec<String>,
    /// `" WHERE key …"` applied when grouping (not to `with_value`), or empty.
    key_filter: String,
    limit: Option<u32>,
    /// Join the concept catalog for labels.
    labels: bool,
    shape: Shape,
}

struct Cx<'a> {
    /// The models the query ranges over.
    roots: &'a [&'a StaticGraph],
    graphs: &'a [&'a StaticGraph],
    registry: &'a ExtensionTypeRegistry,
    caps: &'a Capabilities,
    excluded: &'a HashSet<String>,
    expansion: &'a OntologyExpansion,
    /// The base set is every resource of `roots` (the query has no `where`).
    whole: bool,
    /// `whole`, and `_rm_base` is read from the entry table.
    entry: bool,
}

const IN_BASE: &str = "IN (SELECT resource_id FROM _rm_base)";

impl Cx<'_> {
    /// `<col> = '<graph id>'` / `<col> IN (…)` over the models in scope.
    fn root_models(&self, col: &str) -> String {
        let ids: Vec<&str> = self.roots.iter().map(|g| g.graphid.as_str()).collect();
        id_cond(col, &ids)
    }

    /// ` AND <col> IN (SELECT resource_id FROM _rm_base)`: keep a facet store's
    /// rows of the matching resources. Empty when the base set is the whole
    /// model — every row under one of its fields is then a matching resource's
    /// (module docs).
    fn in_base(&self, col: &str) -> String {
        if self.whole {
            String::new()
        } else {
            format!(" AND {col} {IN_BASE}")
        }
    }

    fn lower(&self, spec: &FacetSpec, f: &str) -> Result<Lowered, CompileError> {
        match spec {
            FacetSpec::Concept {
                field,
                limit,
                rollup,
                under,
            } => {
                if !self.caps.has_concept_index {
                    return Err(CompileError(format!(
                        "concept facet on '{field}' needs the melted concept store — this \
                         reader has no concepts_*.parquet (this head carries no concept fields)"
                    )));
                }
                if (*rollup || under.is_some()) && !self.caps.has_catalog {
                    return Err(CompileError(format!(
                        "concept facet on '{field}' with rollup/under needs the concept \
                         catalog — this reader has no concept_catalog.parquet"
                    )));
                }
                let nodes = self.fields(field, "concept", |c| {
                    matches!(c, IndexClass::ConceptHierarchical { .. })
                })?;
                let values = format!(
                    "SELECT DISTINCT resource_id, concept_id AS key FROM concept_index \
                     WHERE {}{}",
                    id_cond("node_id", &nodes),
                    self.in_base("resource_id")
                );
                let ctes = if *rollup {
                    // Ancestors are found per DISTINCT VALUE (a handful of rows
                    // against the catalog), then joined back to the resources. The
                    // UNION keeps a value the catalog does not list as itself.
                    // A value with several catalogue rows (a concept two
                    // collections share) joins through each: its ancestors are
                    // the concepts with an interval containing ANY of its
                    // intervals. The UNION and the DISTINCT below fold the
                    // repeats, so a resource still counts once per ancestor.
                    //
                    // The catalogue's intervals are read ONCE, into `{f}c`, and
                    // the range join runs over that. Joining the `concepts` view
                    // to itself instead left the join's cost to how the view
                    // happens to be defined (a plain file scan, or a layered
                    // window): measured on a 5,563-concept catalogue, the same
                    // roll-up took 240 ms over the one and 66-90 ms over the
                    // other. Over the materialized rows it is 60-110 ms either way.
                    vec![
                        format!("{f}v AS MATERIALIZED ({values})"),
                        format!(
                            "{f}c AS MATERIALIZED (\
                             SELECT concept_id, dfs_enter, dfs_leave FROM concepts)"
                        ),
                        format!(
                            "{f}a AS MATERIALIZED (\
                             SELECT d.key AS value, a.concept_id AS key \
                             FROM (SELECT DISTINCT key FROM {f}v) d \
                             JOIN {f}c c ON c.concept_id = d.key \
                             JOIN {f}c a ON c.dfs_enter BETWEEN a.dfs_enter AND a.dfs_leave \
                             UNION SELECT DISTINCT key, key FROM {f}v)"
                        ),
                        format!(
                            "{f} AS MATERIALIZED (SELECT DISTINCT v.resource_id, a.key \
                             FROM {f}v v JOIN {f}a a ON a.value = v.key)"
                        ),
                    ]
                } else {
                    vec![format!("{f} AS MATERIALIZED ({values})")]
                };
                let key_filter = match under {
                    // The subtree of `under` as a set of ids: every interval of
                    // `under` counts, and nothing between two of them does.
                    Some(concept) => format!(" WHERE key IN ({})", subtree_ids_sql(concept)),
                    None => String::new(),
                };
                Ok(Lowered {
                    ctes,
                    key_filter,
                    limit: *limit,
                    labels: self.caps.has_catalog,
                    shape: Shape::Concept,
                })
            }
            FacetSpec::Ordered { field, boundaries } => {
                if !self.caps.has_ordered {
                    return Err(CompileError(format!(
                        "ordered facet on '{field}' needs the melted ordered store — this \
                         reader has no ordered_*.parquet"
                    )));
                }
                if boundaries.is_empty() {
                    return Err(CompileError(format!(
                        "ordered facet on '{field}' needs at least one boundary"
                    )));
                }
                if boundaries.windows(2).any(|w| w[0] >= w[1]) {
                    return Err(CompileError(format!(
                        "ordered facet on '{field}': boundaries must be strictly ascending"
                    )));
                }
                let found =
                    self.field_nodes(field, "ordered", |c| matches!(c, IndexClass::Ordered))?;
                // One list of boundaries cannot serve fields quantized differently.
                let spaces: Vec<KeySpace> = found.iter().map(|n| key_space(n)).collect();
                if spaces.windows(2).any(|w| w[0] != w[1]) {
                    return Err(CompileError(format!(
                        "ordered facet on '{field}' stands for fields quantized differently \
                         ({spaces:?}); facet them separately, each with its own boundaries"
                    )));
                }
                let nodes: Vec<&str> = found.iter().map(|n| n.nodeid.as_str()).collect();
                // Bucket k = the number of boundaries <= the key.
                let bucket_of = |col: &str, null_first: bool| {
                    let mut case = String::from("CASE");
                    if null_first {
                        case.push_str(&format!(" WHEN {col} IS NULL THEN 0"));
                    }
                    for (k, b) in boundaries.iter().enumerate() {
                        case.push_str(&format!(" WHEN {col} < {b} THEN {k}"));
                    }
                    case.push_str(&format!(" ELSE {} END", boundaries.len()));
                    case
                };
                // A dated value is the days it covers: it counts in every bucket
                // from its lower bound's to its upper bound's (an open lower bound
                // reaches the first bucket, an open upper bound the last). A number
                // is a point, in exactly one bucket.
                let spans = spaces.first() == Some(&KeySpace::Date);
                let cte = if spans {
                    format!(
                        "{f} AS MATERIALIZED (SELECT DISTINCT resource_id, \
                         CAST(unnest(range({lo}, {hi} + 1)) AS VARCHAR) AS key FROM ordered_index \
                         WHERE {}{})",
                        id_cond("node_id", &nodes),
                        self.in_base("resource_id"),
                        lo = bucket_of("q_lo", true),
                        hi = bucket_of("q_hi", false),
                    )
                } else {
                    format!(
                        "{f} AS MATERIALIZED (SELECT DISTINCT resource_id, \
                         CAST({case} AS VARCHAR) AS key FROM ordered_index \
                         WHERE {}{})",
                        id_cond("node_id", &nodes),
                        self.in_base("resource_id"),
                        case = bucket_of("q_lo", false),
                    )
                };
                Ok(Lowered {
                    ctes: vec![cte],
                    key_filter: String::new(),
                    limit: None,
                    labels: false,
                    shape: Shape::Ordered(boundaries.clone(), spans),
                })
            }
            FacetSpec::Link { field, limit } => {
                if !self.caps.has_edges {
                    return Err(CompileError(format!(
                        "link facet on '{field}' needs the edge table — this reader has no \
                         edges_*.parquet"
                    )));
                }
                // Forward: fields of the models in scope; the bucket is the target.
                // Inverse (property addressing only): a field of another model that
                // points AT the model in scope and can be read from its side as this
                // property — the same edge from its other end, so the bucket is the
                // SOURCE. A property with no forward match may still have inverses.
                let mut inverse: Vec<&str> = Vec::new();
                if let FieldRef::Property(property) = field {
                    for root in self.roots {
                        for (_, node) in inverse_fields_toward(
                            self.graphs,
                            property,
                            root,
                            self.registry,
                            self.expansion,
                        ) {
                            self.check_tier(field, node)?;
                            if !inverse.contains(&node.nodeid.as_str()) {
                                inverse.push(node.nodeid.as_str());
                            }
                        }
                    }
                }
                let is_link = |c: &IndexClass| matches!(c, IndexClass::Link);
                let forward: Vec<&str> = if inverse.is_empty() {
                    self.fields(field, "link", is_link)?
                } else {
                    self.fields(field, "link", is_link).unwrap_or_default()
                };
                let mut parts = Vec::new();
                if !forward.is_empty() {
                    parts.push(format!(
                        "SELECT src_resource AS resource_id, target_resource AS key FROM edges \
                         WHERE {}{}",
                        id_cond("src_node", &forward),
                        self.in_base("src_resource")
                    ));
                }
                if !inverse.is_empty() {
                    parts.push(format!(
                        "SELECT target_resource AS resource_id, src_resource AS key FROM edges \
                         WHERE {} AND target_resource {IN_BASE}",
                        id_cond("src_node", &inverse)
                    ));
                }
                Ok(Lowered {
                    ctes: vec![format!(
                        "{f} AS MATERIALIZED (SELECT DISTINCT resource_id, key FROM ({}) e)",
                        parts.join(" UNION ALL ")
                    )],
                    key_filter: String::new(),
                    limit: *limit,
                    labels: false,
                    shape: Shape::Resource,
                })
            }
            FacetSpec::Model => {
                if !self.caps.has_resources {
                    return Err(CompileError(
                        "model facet needs the per-resource entry table — this reader has no \
                         resources_*.parquet"
                            .into(),
                    ));
                }
                // With the entry table as the base set, "in the base set" is the
                // same test on the same rows: `graph_id` of a model in scope.
                let matching = if self.entry {
                    self.root_models("graph_id")
                } else {
                    format!("resource_id {IN_BASE} AND graph_id IS NOT NULL")
                };
                Ok(Lowered {
                    ctes: vec![format!(
                        "{f} AS MATERIALIZED (SELECT DISTINCT resource_id, graph_id AS key \
                         FROM resources WHERE {matching})"
                    )],
                    key_filter: String::new(),
                    limit: None,
                    labels: false,
                    shape: Shape::Model,
                })
            }
        }
    }

    /// The node ids `field` stands for (see [`field_nodes`](Self::field_nodes)).
    fn fields(
        &self,
        field: &FieldRef,
        kind: &str,
        ok: impl Fn(&IndexClass) -> bool,
    ) -> Result<Vec<&str>, CompileError> {
        Ok(self
            .field_nodes(field, kind, ok)?
            .into_iter()
            .map(|n| n.nodeid.as_str())
            .collect())
    }

    /// The nodes `field` stands for across the models in scope, each checked to be
    /// indexed for this facet kind and to lie outside the tier's field cut.
    ///
    /// - alias: that node in each model in scope. With one model the alias must
    ///   resolve; with several (a class-addressed query) the models lacking it
    ///   contribute nothing, and none having it is an error.
    /// - property: every node of the right index class carrying the property
    ///   (`parentproperty` / the schema edge into it — the same reading a
    ///   property-addressed link path uses), with the caller's sub-property lists.
    fn field_nodes(
        &self,
        field: &FieldRef,
        kind: &str,
        ok: impl Fn(&IndexClass) -> bool,
    ) -> Result<Vec<&StaticNode>, CompileError> {
        let mut out: Vec<&StaticNode> = Vec::new();
        let mut first_err = None;
        for root in self.roots {
            match field {
                FieldRef::Alias(alias) => match resolve_node(root, alias) {
                    Ok(node) => {
                        if !ok(&index_class(node, self.registry)) {
                            return Err(CompileError(format!(
                                "'{alias}' (datatype '{}') of model {} is not indexed for a \
                                 {kind} facet",
                                node.datatype,
                                describe_model(root)
                            )));
                        }
                        if node.nodegroup_id.is_none() {
                            return Err(CompileError(format!("node '{alias}' has no nodegroup")));
                        }
                        out.push(node);
                    }
                    Err(e) => first_err = first_err.or(Some(e)),
                },
                FieldRef::Property(property) => out.extend(
                    root.nodes_slice()
                        .iter()
                        .filter(|n| n.nodegroup_id.is_some())
                        .filter(|n| ok(&index_class(n, self.registry)))
                        .filter(|n| {
                            link_properties(root, n)
                                .iter()
                                .any(|stored| self.expansion.property_matches(property, stored))
                        }),
                ),
            }
        }
        if out.is_empty() {
            return Err(match (field, first_err) {
                (FieldRef::Alias(_), Some(e)) => e,
                _ => CompileError(format!(
                    "no {kind} field of model(s) {} matches {}",
                    self.roots
                        .iter()
                        .map(|g| describe_model(g))
                        .collect::<Vec<_>>()
                        .join(", "),
                    match field {
                        FieldRef::Alias(a) => format!("alias '{a}'"),
                        FieldRef::Property(p) => format!("property '{p}'"),
                    }
                )),
            });
        }
        let mut seen = HashSet::new();
        out.retain(|n| seen.insert(n.nodeid.as_str()));
        for node in &out {
            self.check_tier(field, node)?;
        }
        Ok(out)
    }

    /// L1 tier refusal, in the words the query lowering uses: a facet over a field
    /// the tier cut is denied, not answered with empty counts. Fail closed — a
    /// property that stands for several fields is refused if ANY of them is cut.
    fn check_tier(&self, field: &FieldRef, node: &StaticNode) -> Result<(), CompileError> {
        match node.nodegroup_id.as_ref() {
            Some(ng) if self.excluded.contains(ng) => Err(CompileError(format!(
                "denied: '{field}' is out of scope for this tier \
                 (nodegroup '{ng}' was excluded at emit)"
            ))),
            _ => Ok(()),
        }
    }
}

/// `col = 'a'` for one id, `col IN ('a', 'b')` for several. `ids` is non-empty.
fn id_cond(col: &str, ids: &[&str]) -> String {
    match ids {
        [one] => format!("{col} = '{}'", sql_lit(one)),
        many => format!(
            "{col} IN ({})",
            many.iter()
                .map(|id| format!("'{}'", sql_lit(id)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ros_madair_query::Measure;
    use serde_json::json;

    const P_TYPE: &str = "http://example.org/onto#has_type";
    const CLASS: &str = "http://example.org/onto#Site";

    /// Model `g` (class Site): `period` (reference, property P_TYPE), `built`
    /// (date), `height` (number, 2 decimals), `parish` (link), `label` (string).
    /// `suffix` makes a second model of the same class with distinct ids.
    fn model(id: &str, suffix: &str) -> StaticGraph {
        let n = |alias: &str, dt: &str, extra: serde_json::Value| {
            let mut v = json!({
                "nodeid": format!("n-{alias}{suffix}"), "name": alias, "alias": alias,
                "datatype": dt, "nodegroup_id": format!("ng-{alias}{suffix}"),
                "graph_id": id, "is_collector": true,
            });
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let aliases = ["period", "built", "height", "parish", "label"];
        let mut g: StaticGraph = serde_json::from_value(json!({
            "graphid": id, "name": id,
            "root": {"nodeid": format!("root{suffix}"), "name": id, "datatype": "semantic",
                     "graph_id": id, "ontologyclass": [CLASS]},
            "nodes": [
                {"nodeid": format!("root{suffix}"), "name": id, "datatype": "semantic",
                 "graph_id": id, "ontologyclass": [CLASS]},
                n("period", "reference", json!({"parentproperty": P_TYPE})),
                n("built", "date", json!({})),
                n("height", "number", json!({"config": {"decimals": 2}})),
                n("parish", "resource-instance-list", json!({})),
                n("label", "string", json!({})),
            ],
            "nodegroups": aliases.iter().map(|a| json!({
                "nodegroupid": format!("ng-{a}{suffix}"), "cardinality": "n",
                "parentnodegroup_id": null})).collect::<Vec<_>>(),
            "edges": aliases.iter().map(|a| json!({
                "domainnode_id": format!("root{suffix}"), "rangenode_id": format!("n-{a}{suffix}"),
                "graph_id": id})).collect::<Vec<_>>(),
        }))
        .unwrap();
        g.build_indices();
        g
    }

    const ALL: Capabilities = Capabilities {
        has_catalog: true,
        has_edges: true,
        has_concept_index: true,
        has_ordered: true,
        has_grid: false,
        has_resources: true,
        spatial: false,
        entry_universe: false,
        reference_grade: false,
    };

    fn query(model: impl Into<ModelRef>) -> Query {
        Query {
            model: model.into(),
            r#where: None,
            measures: vec![Measure::CountRecords],
            limit: None,
        }
    }

    fn plan_with(
        caps: &Capabilities,
        excluded: &[&str],
        specs: &[FacetSpec],
    ) -> Result<FacetPlan, CompileError> {
        let g = model("g", "");
        let registry = ros_madair_handlers::default_registry();
        compile_facets(
            &query("g"),
            &g,
            &[&g],
            &registry,
            caps,
            &excluded.iter().map(|s| s.to_string()).collect(),
            &OntologyExpansion::default(),
            specs,
        )
    }
    fn plan(specs: &[FacetSpec]) -> FacetPlan {
        plan_with(&ALL, &[], specs).expect("compiles")
    }
    fn concept(field: impl Into<FieldRef>) -> FacetSpec {
        FacetSpec::Concept {
            field: field.into(),
            limit: None,
            rollup: false,
            under: None,
        }
    }

    #[test]
    fn label_languages_change_only_where_a_concept_bucket_takes_its_label() {
        let p = plan(&[concept("period"), FacetSpec::Model]);
        assert_eq!(
            p.clone().with_label_languages(&[]),
            p,
            "no languages: the plan as it is"
        );
        let ga = p.clone().with_label_languages(&["ga", "en"]);
        assert_ne!(ga.sql, p.sql);
        assert!(!p.sql.contains("concept_labels"));
        assert!(ga.sql.contains("FROM concept_labels WHERE kind = 'pref'"));
        assert!(ga.sql.contains("coalesce(l.label, k.label)"));
        // The catalogue is still read (the fallback), and the statement is the
        // same on both sides of the label source.
        assert!(ga.sql.contains(CATALOG_LABELS));
        let at = ga.sql.find("(SELECT k.concept_id").unwrap();
        assert_eq!(&ga.sql[..at], &p.sql[..at]);
        let tail = &p.sql[at + CATALOG_LABELS.len()..];
        assert!(ga.sql.ends_with(tail));
        // A plan with no concept facet has no label to change.
        let m = plan(&[FacetSpec::Model]);
        assert_eq!(m.clone().with_label_languages(&["ga"]), m);
    }

    /// `specs` over a query WITH a `where` (a link condition), all stores present.
    fn filtered_plan(specs: &[FacetSpec]) -> FacetPlan {
        let g = model("g", "");
        let mut q = query("g");
        q.r#where = Some(Expr::HasLink {
            path: "parish".into(),
            target: None,
        });
        compile_facets(
            &q,
            &g,
            &[&g],
            &ros_madair_handlers::default_registry(),
            &ALL,
            &HashSet::new(),
            &OntologyExpansion::default(),
            specs,
        )
        .expect("compiles")
    }

    /// With no `where`, the facet stores are read without the semijoin: every row
    /// under one of the model's fields is a resource of the model. The base set
    /// (for the total) still comes from `tiles` unless the caller says the entry
    /// table is the universe.
    #[test]
    fn a_query_with_no_where_reads_the_facet_stores_without_the_base_semijoin() {
        let specs = [
            concept("period"),
            FacetSpec::Ordered {
                field: "built".into(),
                boundaries: vec![0],
            },
            FacetSpec::Link {
                field: "parish".into(),
                limit: None,
            },
        ];
        let p = plan(&specs);
        assert_eq!(p.sql.matches(IN_BASE).count(), 0, "{}", p.sql);
        assert_eq!(p.sql.matches("FROM tiles").count(), 1, "{}", p.sql);
        assert!(p.sql.contains("_rm_base AS MATERIALIZED"), "{}", p.sql);
        assert!(!p.sql.contains("FROM resources"), "{}", p.sql);
        // An empty `all` is the same query.
        let g = model("g", "");
        let mut q = query("g");
        q.r#where = Some(Expr::All(vec![]));
        let same = compile_facets(
            &q,
            &g,
            &[&g],
            &ros_madair_handlers::default_registry(),
            &ALL,
            &HashSet::new(),
            &OntologyExpansion::default(),
            &specs,
        )
        .unwrap();
        assert_eq!(same.sql.matches(IN_BASE).count(), 0, "{}", same.sql);
        // A `where` keeps every semijoin.
        assert_eq!(filtered_plan(&specs).sql.matches(IN_BASE).count(), 3);
        // A model facet reads the entry table for the base set's resources.
        let p = plan(&[FacetSpec::Model]);
        assert_eq!(p.sql.matches(IN_BASE).count(), 1, "{}", p.sql);
    }

    #[test]
    fn the_entry_table_is_the_base_set_only_when_the_caller_says_so() {
        let entry = Capabilities {
            entry_universe: true,
            ..ALL
        };
        let specs = [concept("period"), FacetSpec::Model];
        let p = plan_with(&entry, &[], &specs).unwrap();
        assert!(
            p.sql.contains(
                "_rm_base AS NOT MATERIALIZED (SELECT resource_id FROM resources WHERE graph_id = 'g')"
            ),
            "{}",
            p.sql
        );
        assert!(!p.sql.contains("FROM tiles"), "{}", p.sql);
        assert_eq!(p.sql.matches(IN_BASE).count(), 0, "{}", p.sql);
        assert!(
            p.sql
                .contains("graph_id AS key FROM resources WHERE graph_id = 'g')"),
            "{}",
            p.sql
        );
        // Not without the entry table, and not under a tier's field cut: the
        // base set is then the one the query lowering gives.
        for (caps, excluded) in [
            (
                Capabilities {
                    has_resources: false,
                    ..entry
                },
                &[][..],
            ),
            (entry, &["ng-label"][..]),
        ] {
            let p = plan_with(&caps, excluded, &[concept("period")]).unwrap();
            assert!(p.sql.contains("FROM tiles"), "{}", p.sql);
            assert!(!p.sql.contains("FROM resources"), "{}", p.sql);
        }
        // Nor for a query with a `where`: its base set is its matching set.
        let g = model("g", "");
        let mut q = query("g");
        q.r#where = Some(Expr::HasLink {
            path: "parish".into(),
            target: None,
        });
        let p = compile_facets(
            &q,
            &g,
            &[&g],
            &ros_madair_handlers::default_registry(),
            &entry,
            &HashSet::new(),
            &OntologyExpansion::default(),
            &specs,
        )
        .unwrap();
        assert!(p.sql.contains("_rm_base AS MATERIALIZED"), "{}", p.sql);
        assert_eq!(p.sql.matches(IN_BASE).count(), 2, "{}", p.sql);
    }

    #[test]
    fn the_base_set_is_one_materialized_cte_read_by_every_facet() {
        let p = filtered_plan(&[
            concept("period"),
            FacetSpec::Link {
                field: "parish".into(),
                limit: Some(10),
            },
        ]);
        assert_eq!(p.sql.matches("_rm_base AS MATERIALIZED").count(), 1);
        // The matching set is lowered once, inside that CTE.
        assert_eq!(
            p.sql
                .matches("FROM edges WHERE src_node = 'n-parish'")
                .count(),
            2
        );
        assert_eq!(p.sql.matches(IN_BASE).count(), 2, "{}", p.sql);
        assert!(p
            .sql
            .contains("FROM concept_index WHERE node_id = 'n-period'"));
        assert!(p.sql.contains("FROM edges WHERE src_node = 'n-parish'"));
        assert!(
            p.sql.contains("ORDER BY n DESC, key ASC LIMIT 10"),
            "{}",
            p.sql
        );
        assert!(p.sql.ends_with("ORDER BY facet, ord"));
    }

    #[test]
    fn rollup_and_under_read_the_catalog_and_need_it() {
        let spec = FacetSpec::Concept {
            field: "period".into(),
            limit: None,
            rollup: true,
            under: Some("it's".into()),
        };
        let p = plan(std::slice::from_ref(&spec));
        // The roll-up reads the catalogue's intervals once and range-joins them
        // to themselves: every row of a value against every row of an ancestor.
        assert!(
            p.sql.contains(
                "_rm_f0c AS MATERIALIZED (SELECT concept_id, dfs_enter, dfs_leave FROM concepts),\n\
                 _rm_f0a AS MATERIALIZED (SELECT d.key AS value, a.concept_id AS key \
                 FROM (SELECT DISTINCT key FROM _rm_f0v) d \
                 JOIN _rm_f0c c ON c.concept_id = d.key \
                 JOIN _rm_f0c a ON c.dfs_enter BETWEEN a.dfs_enter AND a.dfs_leave \
                 UNION SELECT DISTINCT key, key FROM _rm_f0v)"
            ),
            "{}",
            p.sql
        );
        // `under` is the set of ids below ANY of the concept's intervals: a join
        // on its catalogue rows, not a min/max over them (which would span the
        // gap between the two intervals of a concept two collections share).
        assert!(
            p.sql.contains(
                "FROM _rm_f0 WHERE key IN (SELECT c.concept_id FROM concepts x \
                 JOIN concepts c ON c.dfs_enter BETWEEN x.dfs_enter AND x.dfs_leave \
                 WHERE x.concept_id = 'it''s') GROUP BY key"
            ),
            "the concept id is escaped: {}",
            p.sql
        );
        assert!(!p.sql.contains("min(dfs_enter)") && !p.sql.contains("max(dfs_leave)"));
        let no_catalog = Capabilities {
            has_catalog: false,
            ..ALL
        };
        let err = plan_with(&no_catalog, &[], &[spec]).unwrap_err();
        assert!(err.0.contains("needs the concept catalog"), "{err}");
        // Without rollup/under the catalog is optional: no labels, no error.
        let p = plan_with(&no_catalog, &[], &[concept("period")]).unwrap();
        assert!(!p.sql.contains("FROM concepts"));
    }

    #[test]
    fn a_missing_store_is_an_error_not_empty_counts() {
        let without = |f: fn(&mut Capabilities)| {
            let mut c = ALL;
            f(&mut c);
            c
        };
        let cases: Vec<(Capabilities, FacetSpec, &str)> = vec![
            (
                without(|c| c.has_concept_index = false),
                concept("period"),
                "no concepts_*.parquet",
            ),
            (
                without(|c| c.has_ordered = false),
                FacetSpec::Ordered {
                    field: "built".into(),
                    boundaries: vec![0],
                },
                "no ordered_*.parquet",
            ),
            (
                without(|c| c.has_edges = false),
                FacetSpec::Link {
                    field: "parish".into(),
                    limit: None,
                },
                "no edges_*.parquet",
            ),
            (
                without(|c| c.has_resources = false),
                FacetSpec::Model,
                "no resources_*.parquet",
            ),
        ];
        for (caps, spec, needle) in cases {
            let err = plan_with(&caps, &[], &[spec]).unwrap_err();
            assert!(err.0.contains(needle), "{err}");
        }
    }

    #[test]
    fn a_field_of_the_wrong_kind_or_unknown_is_refused() {
        let err = plan_with(&ALL, &[], &[concept("built")]).unwrap_err();
        assert!(err.0.contains("not indexed for a concept facet"), "{err}");
        let err = plan_with(&ALL, &[], &[concept("nope")]).unwrap_err();
        assert!(err.0.contains("unknown path alias 'nope'"), "{err}");
        let err = plan_with(&ALL, &[], &[concept(FieldRef::property("x:none"))]).unwrap_err();
        assert!(err.0.contains("no concept field"), "{err}");
    }

    #[test]
    fn a_tier_excluded_field_is_denied() {
        for spec in [
            concept("period"),
            concept(FieldRef::property(P_TYPE)),
            FacetSpec::Ordered {
                field: "built".into(),
                boundaries: vec![0],
            },
            FacetSpec::Link {
                field: "parish".into(),
                limit: None,
            },
        ] {
            let err =
                plan_with(&ALL, &["ng-period", "ng-built", "ng-parish"], &[spec]).unwrap_err();
            assert!(err.0.starts_with("denied: "), "{err}");
            assert!(err.0.contains("was excluded at emit"), "{err}");
        }
        // A cut elsewhere does not touch this facet.
        plan_with(&ALL, &["ng-built"], &[concept("period")]).expect("period is in scope");
    }

    #[test]
    fn ordered_boundaries_are_validated_and_become_a_case() {
        let p = plan(&[FacetSpec::Ordered {
            field: "built".into(),
            boundaries: vec![-5, 10],
        }]);
        // `built` is dated: a value counts from its lower bound's bucket to its
        // upper bound's, an open lower bound reaching the first bucket.
        assert!(
            p.sql.contains(
                "CAST(unnest(range(\
                 CASE WHEN q_lo IS NULL THEN 0 WHEN q_lo < -5 THEN 0 WHEN q_lo < 10 THEN 1 ELSE 2 END, \
                 CASE WHEN q_hi < -5 THEN 0 WHEN q_hi < 10 THEN 1 ELSE 2 END + 1)) AS VARCHAR) AS key"
            ),
            "{}",
            p.sql
        );
        // `height` is a number: one bucket per value, the pre-format-8 statement.
        let p = plan(&[FacetSpec::Ordered {
            field: "height".into(),
            boundaries: vec![-5, 10],
        }]);
        assert!(
            p.sql.contains(
                "CAST(CASE WHEN q_lo < -5 THEN 0 WHEN q_lo < 10 THEN 1 ELSE 2 END AS VARCHAR) AS key"
            ),
            "{}",
            p.sql
        );
        assert!(!p.sql.contains("q_hi"), "{}", p.sql);
        for bad in [vec![], vec![3, 3], vec![5, 1]] {
            assert!(plan_with(
                &ALL,
                &[],
                &[FacetSpec::Ordered {
                    field: "built".into(),
                    boundaries: bad
                }]
            )
            .is_err());
        }
    }

    #[test]
    fn boundaries_quantize_like_the_emitter() {
        let g = model("g", "");
        let registry = ros_madair_handlers::default_registry();
        assert_eq!(
            quantize_ordered(&g, "built", &registry, "1970-01-02").unwrap(),
            1
        );
        assert_eq!(
            quantize_ordered(&g, "built", &registry, "1900").unwrap(),
            alizarin_core::quantize::quantize_date("1900-01-01").unwrap()
        );
        // `height` declares 2 decimals.
        assert_eq!(
            quantize_ordered(&g, "height", &registry, "12.5").unwrap(),
            1250
        );
        // Both ends: a bare year is its first and its last day; a number is a point.
        assert_eq!(
            quantize_ordered_bounds(&g, "built", &registry, "0812").unwrap(),
            (
                alizarin_core::quantize::quantize_date("0812-01-01").unwrap(),
                alizarin_core::quantize::quantize_date("0812-12-31").unwrap()
            )
        );
        assert_eq!(
            quantize_ordered_bounds(&g, "height", &registry, "12.5").unwrap(),
            (1250, 1250)
        );
        // What the emitter would not index is not a query endpoint either.
        // (`built` is a `date` field: plain dates only.)
        for unreadable in [
            "soon",
            "0812?",
            "0812-21",
            "1850-01/1860",
            "2004-06~",
            "2021-02-29",
        ] {
            assert!(
                quantize_ordered(&g, "built", &registry, unreadable).is_err(),
                "{unreadable}"
            );
        }
        assert!(quantize_ordered(&g, "period", &registry, "1900").is_err());
    }

    #[test]
    fn a_class_query_facets_the_field_in_every_model_of_the_class() {
        let (a, b) = (model("g", ""), model("h", "-h"));
        let registry = ros_madair_handlers::default_registry();
        let compile = |spec: FacetSpec| {
            compile_facets(
                &query(ModelRef::class(CLASS)),
                &a,
                &[&a, &b],
                &registry,
                &ALL,
                &HashSet::new(),
                &OntologyExpansion::default(),
                &[spec],
            )
            .unwrap()
            .sql
        };
        for spec in [concept("period"), concept(FieldRef::property(P_TYPE))] {
            let sql = compile(spec);
            assert!(
                sql.contains("node_id IN ('n-period', 'n-period-h')"),
                "{sql}"
            );
        }
        assert!(compile(FacetSpec::Model).contains("graph_id AS key FROM resources"));
    }

    #[test]
    fn rows_assemble_into_typed_results() {
        let p = plan(&[
            FacetSpec::Concept {
                field: "period".into(),
                limit: Some(2),
                rollup: false,
                under: None,
            },
            FacetSpec::Ordered {
                field: "built".into(),
                boundaries: vec![0, 100],
            },
        ]);
        let row =
            |facet: i64, kind: &str, key: Option<&str>, label: Option<&str>, n: i64| FacetRow {
                facet,
                row_kind: kind.into(),
                key: key.map(String::from),
                label: label.map(String::from),
                n,
            };
        let got = p
            .assemble(vec![
                row(1, "bucket", Some("2"), None, 4),
                row(0, "bucket", Some("b"), Some(""), 3),
                row(0, "bucket", Some("a"), Some("A"), 3),
                row(0, "bucket_count", None, None, 5),
                row(0, "with_value", None, None, 7),
                row(-1, "total", None, None, 10),
                row(1, "with_value", None, None, 4),
                row(1, "bucket_count", None, None, 1),
            ])
            .unwrap();
        assert_eq!(got.total, 10);
        let bucket = |key: FacetKey, label: Option<&str>, count: u64| FacetBucket {
            key,
            label: label.map(String::from),
            count,
        };
        assert_eq!(
            got.facets[0],
            FacetResult {
                // Equal counts: key ascending. An empty label reads as none.
                buckets: vec![
                    bucket(FacetKey::Concept("a".into()), Some("A"), 3),
                    bucket(FacetKey::Concept("b".into()), None, 3),
                ],
                bucket_count: 5,
                missing: 3,
                spans: None,
            }
        );
        let range = |lo, hi| FacetKey::Range { lo, hi };
        assert_eq!(
            got.facets[1],
            FacetResult {
                // Dense: empty ranges are present, in order.
                buckets: vec![
                    bucket(range(None, Some(0)), None, 0),
                    bucket(range(Some(0), Some(100)), None, 0),
                    bucket(range(Some(100), None), None, 4),
                ],
                bucket_count: 3,
                missing: 6,
                // `built` is dated.
                spans: Some("a dated value counts in every bucket it overlaps".into()),
            }
        );
        assert!(p
            .assemble(vec![row(7, "bucket", Some("x"), None, 1)])
            .is_err());
    }

    #[test]
    fn entry_universe_holds_only_for_full_heads_whose_entry_rows_match() {
        let full = |tiled, rows| EntryLayer::Head {
            tiered: false,
            tiled_resources: tiled,
            entry_rows: rows,
        };
        assert_eq!(entry_universe(&[full(8, Some(8))]), Ok(()));
        assert_eq!(
            entry_universe(&[full(8, Some(8)), full(3, Some(3))]),
            Ok(())
        );
        // An empty overlay (no resources, no entry table) changes nothing.
        assert_eq!(
            entry_universe(&[full(8, Some(8)), full(0, Some(0))]),
            Ok(())
        );
        let refused = |layers: &[EntryLayer], needle: &str| {
            let e = entry_universe(layers).unwrap_err();
            assert!(e.contains(needle), "{e}");
        };
        refused(&[], "no layer");
        // One row too many: a tile-less resource (or a repeated row).
        refused(&[full(8, Some(9))], "layer 0: the entry table has 9 rows");
        // A layer with tiles and no entry table at all.
        refused(&[full(8, Some(8)), full(2, Some(0))], "layer 1");
        refused(&[full(8, None)], "not known");
        refused(
            &[full(8, Some(8)), EntryLayer::Slice],
            "layer 1 is an offline slice",
        );
        refused(
            &[EntryLayer::NoManifest, full(8, Some(8))],
            "layer 0 was opened without",
        );
        refused(
            &[
                full(8, Some(8)),
                EntryLayer::Head {
                    tiered: true,
                    tiled_resources: 8,
                    entry_rows: Some(8),
                },
            ],
            "layer 1 is a tiered head",
        );
    }

    #[test]
    fn a_reference_grade_stack_gets_the_filtered_statement() {
        let full = EntryLayer::Head {
            tiered: false,
            tiled_resources: 1,
            entry_rows: None,
        };
        let tiered = EntryLayer::Head {
            tiered: true,
            tiled_resources: 1,
            entry_rows: None,
        };
        assert!(!reference_grade(&[full.clone(), tiered]));
        assert!(reference_grade(&[full.clone(), EntryLayer::Slice]));
        assert!(reference_grade(&[EntryLayer::NoManifest, full]));
        assert!(reference_grade(&[]));

        let specs = [concept("period"), FacetSpec::Model];
        let sliced = Capabilities {
            reference_grade: true,
            entry_universe: true,
            ..ALL
        };
        let p = plan_with(&sliced, &[], &specs).unwrap();
        // The concept store is semijoined again, and the entry table is not the base.
        assert_eq!(p.sql.matches(IN_BASE).count(), 2, "{}", p.sql);
        assert!(p.sql.contains("_rm_base AS MATERIALIZED"), "{}", p.sql);
    }

    #[test]
    fn entry_layer_reads_a_manifest() {
        let head = serde_json::json!({
            "format_version": 8, "base_uri": "x",
            "models": [{"slug": "a", "graph_id": "a", "spine_table": "tiles_a", "resource_count": 5},
                       {"slug": "b", "graph_id": "b", "spine_table": "tiles_b", "resource_count": 2}],
        });
        assert_eq!(
            EntryLayer::from_manifest_json(&head, Some(7)),
            EntryLayer::Head {
                tiered: false,
                tiled_resources: 7,
                entry_rows: Some(7)
            }
        );
        let mut tiered = head.clone();
        tiered["tier"] =
            serde_json::json!({"name": "public", "exclude_nodegroups": [], "exclude_models": []});
        assert!(matches!(
            EntryLayer::from_manifest_json(&tiered, Some(7)),
            EntryLayer::Head { tiered: true, .. }
        ));
        let slice = serde_json::json!({"format_version": 8, "kind": "offline-slice", "layers": []});
        assert_eq!(
            EntryLayer::from_manifest_json(&slice, None),
            EntryLayer::Slice
        );
        assert_eq!(
            EntryLayer::from_manifest_json(&serde_json::json!(null), Some(1)),
            EntryLayer::NoManifest
        );
    }
}
