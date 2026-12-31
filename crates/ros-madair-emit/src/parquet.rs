// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Slice 1 of the DuckDB+Parquet substrate: the tile-row Parquet writer.**
//!
//! This is *additive* — it runs alongside the existing head/chunk writer and
//! touches none of the streaming emit. It reuses the emit front-half (graph load,
//! resource parse, datatype→index classification, geo bbox extraction) and adds a
//! new back-half: tiles → Parquet.
//!
//! The correspondence to the retired RM coarse/fine machinery:
//!   - **tile = one row** (the finest unit of retrieval),
//!   - a **row group** is the RM "chunk" (the unit DuckDB range-fetches + prunes),
//!   - **row order** — sorted by a per-graph *cluster key* — is the RM "locality"
//!     (Hilbert page assignment); here a Z-order blend of geo + descriptor name,
//!   - **promoted typed columns** (`q_lo` / `q_hi`, `concept_ids`, `geo_*`) are the
//!     node-level index; their per-row-group min/max stats in the Parquet footer
//!     ARE the zone-map — no separate index, no `summary_quads`.
//!
//! What stays in the `data` JSON blob is everything hydration needs and nothing
//! the query prunes on — the same head/detail split the SQLite head made, now in
//! one file with the stats for free.
//!
//! Slice-1 scope/limits (called out, not hidden): builds a model's rows in memory
//! (fine for the demo corpus; a streaming writer is a later slice); promotes the
//! FIRST indexed node of each class per tile (a nodegroup with two ordered or two
//! concept nodes would need per-node columns — the wide layout we deferred); the
//! cluster key is a Z-order (Morton), not the full Hilbert curve `locality.rs`
//! already has (a drop-in refinement).

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use alizarin_core::datatype_index::datatype_index_spec;
use alizarin_core::extension_type_registry::{ExtensionTypeRegistry, IndexClass};
use alizarin_core::graph::{
    StaticGraph, StaticNode, StaticNodegroup, StaticResource, StaticResourceRegistry,
};
use alizarin_core::rdm_cache::{RdmCache, RdmCollection};

// Arrow/parquet: the small in-memory concept-catalog writer only. The tile path
// streams through DuckDB (below).
use arrow::array::{Int64Array, ListBuilder, StringArray, StringBuilder};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use parquet::arrow::ArrowWriter;

use duckdb::{params, Appender, Connection};

use crate::EmitError;

// ---------------------------------------------------------------------------
// Per-graph, index-time cluster config
// ---------------------------------------------------------------------------

/// A clustering dimension. Order in [`ClusterConfig::dimensions`] is the Z-order
/// bit priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClusterDim {
    /// The resource's geometry centroid (skipped for a resource with no geometry).
    Geo,
    /// The resource descriptor name, normalized to a sortable prefix code.
    Descriptor,
}

/// How one graph's tiles are clustered into row groups at emit time. Different
/// graphs have different needs, so this is keyed per graph by the caller; the
/// default — geospatial-if-present blended with the descriptor name — is the
/// sensible baseline for a spatial heritage corpus.
#[derive(Debug, Clone)]
pub struct ClusterConfig {
    pub dimensions: Vec<ClusterDim>,
    /// The row-group size — the RM "chunk size". Parquet flushes a row group
    /// every this-many rows.
    pub row_group_size: usize,
    /// When true, write one Parquet per nodegroup under a Hive-partitioned
    /// directory (`tiles_<slug>/nodegroup_id=<ng>/tiles.parquet`) instead of one
    /// file per model. This makes nodegroup a PARTITION axis (orthogonal to the
    /// cluster sort): a "give me tiles of nodegroups X,Y,Z across N resources"
    /// query reads ONLY those partitions and skips every other nodegroup's bytes.
    /// Cost: single-resource hydration then touches one file per nodegroup the
    /// resource has, rather than one contiguous block.
    pub partition_by_nodegroup: bool,
    /// When true, order tiles PRIMARILY by their nodegroup's DFS-interval `pre`
    /// index (then the cluster key), and emit a `*.nodegroup_intervals.json`
    /// sidecar mapping each nodegroup to its `[pre, submax]` subtree interval.
    /// Because a nodegroup's descendants occupy a contiguous `pre` range, a
    /// "nodegroup X and its children" query is then a single `pre BETWEEN pre_X
    /// AND submax_X` range read. Targets the single-file layout; when
    /// `partition_by_nodegroup` is also set, partitioning owns the physical
    /// layout and this only affects in-partition order + the sidecar.
    pub nodegroup_hierarchical_order: bool,
    /// DOMAIN-SUPPLIED render fields: node ALIASES whose display values are promoted onto the
    /// grid edge as a generic `render_fields` JSON column (`{alias: value}`), riding the same
    /// cell-pruned scan as `descriptor`/`render_summary`. So a spatial result carries the fields
    /// a card/pin needs WITHOUT a per-resource hydrate. RM names none of them — the domain does:
    /// a responder passes `["service_roles","capacity","height_m"]`, a dictionary
    /// `["part_of_speech","dialect"]`. Concept values resolve to their label (carried inline in
    /// the tile value); ordered/text pass through. Empty = no column (back-compat).
    pub render_fields: Vec<String>,
    /// The optional native full-text index (`text_<graphid>.parquet`): which of this
    /// model's text is tokenised into the postings store. `None` (the default) = no
    /// index and no file — the head is then byte-identical to one emitted before the
    /// index existed. See [`crate::TextIndexConfig`].
    pub text: Option<crate::TextIndexConfig>,
}

impl Default for ClusterConfig {
    fn default() -> Self {
        Self {
            dimensions: vec![ClusterDim::Geo, ClusterDim::Descriptor],
            row_group_size: 8192,
            partition_by_nodegroup: false,
            nodegroup_hierarchical_order: false,
            render_fields: vec![],
            text: None,
        }
    }
}

/// A node's display value for the grid `render_fields` column: concept/reference → its inline
/// label; number/text/bool → the scalar; list → the labels joined; nested object → its first
/// scalar leaf. Domain-agnostic — operates on whatever the configured node's tile value is.
fn render_display_value(v: &serde_json::Value) -> Option<serde_json::Value> {
    use serde_json::Value;
    match v {
        Value::Null => None,
        Value::Number(_) | Value::String(_) | Value::Bool(_) => Some(v.clone()),
        Value::Array(a) => {
            let parts: Vec<String> = a
                .iter()
                .filter_map(render_display_value)
                .map(|e| match e {
                    Value::String(s) => s,
                    other => other.to_string(),
                })
                .collect();
            (!parts.is_empty()).then(|| Value::String(parts.join(", ")))
        }
        Value::Object(m) => {
            // Arches concept/reference wrapper carries labels inline: {labels:[{value,…}], …}.
            if let Some(Value::Array(ls)) = m.get("labels") {
                if let Some(Value::String(val)) = ls.first().and_then(|l| l.get("value")) {
                    return Some(Value::String(val.clone()));
                }
            }
            // localized {en: "…"} or a value field.
            for k in ["value", "en"] {
                if let Some(Value::String(s)) = m.get(k) {
                    return Some(Value::String(s.clone()));
                }
            }
            // otherwise the first resolvable scalar leaf.
            m.values().find_map(render_display_value)
        }
    }
}

/// Build the grid `render_fields` JSON (`{alias: display_value}`) for the configured node
/// aliases, scanning a resource's tiles. `None` when no field is configured/found (no column).
/// A tile in `exclude_nodegroups` (the tier's field cut) is not read: a render field
/// configured on an excluded node gets no value, exactly as that node gets no tile row.
fn build_render_fields(
    tiles: &[alizarin_core::StaticTile],
    graph: &StaticGraph,
    aliases: &[String],
    exclude_nodegroups: &std::collections::HashSet<String>,
) -> Option<String> {
    if aliases.is_empty() {
        return None;
    }
    // node_id → alias, for the configured aliases that exist on this graph.
    let mut node_to_alias: std::collections::HashMap<String, &str> =
        std::collections::HashMap::new();
    for a in aliases {
        if let Some(n) = graph.get_node_by_alias(a) {
            node_to_alias.insert(n.nodeid.clone(), a.as_str());
        }
    }
    if node_to_alias.is_empty() {
        return None;
    }
    let mut out = serde_json::Map::new();
    for tile in tiles {
        if exclude_nodegroups.contains(tile.nodegroup_id.as_str()) {
            continue;
        }
        for (node_id, value) in &tile.data {
            if value.is_null() {
                continue;
            }
            if let Some(&alias) = node_to_alias.get(node_id) {
                if !out.contains_key(alias) {
                    if let Some(dv) = render_display_value(value) {
                        out.insert(alias.to_string(), dv);
                    }
                }
            }
        }
    }
    (!out.is_empty()).then(|| serde_json::Value::Object(out).to_string())
}

/// What writing one model's Parquet produced.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ParquetModelSummary {
    pub slug: String,
    pub graph_id: String,
    /// The single file, or (when partitioned) the partition root directory.
    pub path: String,
    pub resources: usize,
    pub tiles: usize,
    pub row_groups: usize,
    /// Nodegroup partition count — 0 when written as a single file.
    pub partitions: usize,
    /// Edge rows written to `edges_<slug>.parquet` (one per link target).
    pub edges: usize,
    /// Melted concept rows written to `concepts_<slug>.parquet` (one per node value).
    pub concepts: usize,
    /// Melted ordered (date/edtf/number) rows written to `ordered_<slug>.parquet`.
    pub ordered: usize,
    /// Grid-cell edge rows written to `grid_<slug>.parquet` (one per geo resource).
    pub grid: usize,
    /// Postings written to `text_<slug>.parquet`; 0 when the text index is off
    /// (no file) or the model has no indexed text (an empty file).
    pub text_postings: usize,
}

// ---------------------------------------------------------------------------
// Z-order cluster key
// ---------------------------------------------------------------------------

/// Spread the 32 low bits of `x` into the even bit positions of a u64.
fn spread32(x: u32) -> u64 {
    let mut x = x as u64 & 0xFFFF_FFFF;
    x = (x | (x << 16)) & 0x0000_FFFF_0000_FFFF;
    x = (x | (x << 8)) & 0x00FF_00FF_00FF_00FF;
    x = (x | (x << 4)) & 0x0F0F_0F0F_0F0F_0F0F;
    x = (x | (x << 2)) & 0x3333_3333_3333_3333;
    x = (x | (x << 1)) & 0x5555_5555_5555_5555;
    x
}

/// Interleave the bits of `a` (even positions) and `b` (odd positions) — a
/// 2D Morton / Z-order code.
fn morton2(a: u32, b: u32) -> u64 {
    spread32(a) | (spread32(b) << 1)
}

/// A geometry centroid → a 32-bit Z-order cell (two 16-bit lng/lat cells
/// interleaved). Whole-world extent; ample resolution for locality.
fn geo_cell(cx: f64, cy: f64) -> u32 {
    let nx = ((cx + 180.0) / 360.0).clamp(0.0, 1.0);
    let ny = ((cy + 90.0) / 180.0).clamp(0.0, 1.0);
    let gx = (nx * 65535.0).round() as u32;
    let gy = (ny * 65535.0).round() as u32;
    (morton2(gx, gy) & 0xFFFF_FFFF) as u32
}

/// Normalize a descriptor name to a 4-byte prefix code so lexically-adjacent
/// names cluster. Prefix-lossy by design — the leading characters carry the
/// locality, exactly as a geo cell coarsens coordinates.
fn name_code(name: &str) -> u32 {
    let norm: Vec<u8> = name
        .trim()
        .to_lowercase()
        .bytes()
        .filter(|b| b.is_ascii_alphanumeric() || *b == b' ')
        .collect();
    let mut code = 0u32;
    for i in 0..4 {
        code = (code << 8) | norm.get(i).copied().unwrap_or(0) as u32;
    }
    code
}

/// The per-resource cluster key. Blends the configured dimensions; when geo is
/// wanted but absent, collapses to a name-only ordering.
fn cluster_key(dims: &[ClusterDim], geo_centroid: Option<(f64, f64)>, name: &str) -> u64 {
    let want_geo = dims.contains(&ClusterDim::Geo);
    let want_name = dims.contains(&ClusterDim::Descriptor);
    let g = if want_geo {
        geo_centroid.map(|(cx, cy)| geo_cell(cx, cy))
    } else {
        None
    };
    let n = if want_name { name_code(name) } else { 0 };
    match g {
        Some(gc) => morton2(gc, n),
        None => n as u64,
    }
}

// ---------------------------------------------------------------------------
// Nodegroup hierarchy → DFS intervals (nested-set labels)
// ---------------------------------------------------------------------------

/// DFS pre-order interval `(pre, submax)` for every nodegroup in the graph.
/// A nodegroup is a descendant of X iff its `pre` is in `[pre_X, submax_X]`, so
/// sorting tiles by `pre` makes a whole subtree one contiguous range. This is the
/// nodegroup analogue of the concept-hierarchy DFS intervals the head already
/// uses. Deterministic: children are visited in nodegroup-id order.
fn nodegroup_dfs_intervals(ngs: &[StaticNodegroup]) -> HashMap<String, (i64, i64)> {
    let ids: std::collections::HashSet<&str> = ngs.iter().map(|n| n.nodegroupid.as_str()).collect();
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut roots: Vec<&str> = Vec::new();
    for ng in ngs {
        match &ng.parentnodegroup_id {
            Some(p) if ids.contains(p.as_str()) => children
                .entry(p.as_str())
                .or_default()
                .push(&ng.nodegroupid),
            // No parent, or a parent outside this graph → a root.
            _ => roots.push(&ng.nodegroupid),
        }
    }
    for v in children.values_mut() {
        v.sort_unstable();
    }
    roots.sort_unstable();

    fn visit(
        ng: &str,
        children: &HashMap<&str, Vec<&str>>,
        counter: &mut i64,
        out: &mut HashMap<String, (i64, i64)>,
    ) -> i64 {
        let pre = *counter;
        *counter += 1;
        let mut submax = pre;
        if let Some(kids) = children.get(ng) {
            for k in kids {
                submax = submax.max(visit(k, children, counter, out));
            }
        }
        out.insert(ng.to_string(), (pre, submax));
        submax
    }

    let mut counter = 0i64;
    let mut out = HashMap::new();
    for r in &roots {
        visit(r, &children, &mut counter, &mut out);
    }
    out
}

// ---------------------------------------------------------------------------
// Concept catalog (projected from RdmCache) — DFS-interval + label
// ---------------------------------------------------------------------------

/// One row of the concept catalog: a concept's DFS-interval (so a subtree is a
/// contiguous `dfs_enter` range → `DescendantOrSelfOf` is one DuckDB range read)
/// plus its display label. Projected from the canonical `RdmCache`, not
/// reimplemented — the cache is the source of resolution, hierarchy, and labels.
pub(crate) struct ConceptCatalogRow {
    pub(crate) concept_id: String,
    pub(crate) dfs_enter: i64,
    pub(crate) dfs_leave: i64,
    label: String,
    /// Every prefLabel VALUE id this concept owns — what a tile actually stores
    /// (Arches: `concept.id != prefLabels.en.id`). The bridge that lets the reader
    /// resolve a tile's value-id to this concept's label on hydrate (v5); without it
    /// the value-id leaks raw. Projected from the same `value_to_concept` resolution
    /// the melted concept store uses, so both sides agree on identity.
    pub(crate) value_ids: Vec<String>,
    // The three fields below are NOT written to `concept_catalog.parquet` (its
    // schema and bytes are unchanged). They record where the DFS found this row,
    // for `concept_labels.parquet`, which is derived row for row from these.
    /// The collection whose walk produced this row.
    pub(crate) collection_id: String,
    /// The concept the DFS came from (`None` for a top concept): the parent in
    /// the same tree the interval describes.
    pub(crate) parent_id: Option<String>,
    /// 0 for a top concept.
    pub(crate) depth: i32,
}

/// DFS-number one concept subtree over `narrower`. First occurrence wins on a
/// poly-hierarchy (a repeat visit would fracture the interval) — same rule the
/// head's concept DFS uses.
#[allow(clippy::too_many_arguments)]
fn dfs_concept(
    coll: &RdmCollection,
    id: &str,
    parent: Option<&str>,
    depth: i32,
    counter: &mut i64,
    seen: &mut std::collections::HashSet<String>,
    rows: &mut Vec<ConceptCatalogRow>,
    concept_to_values: &HashMap<String, Vec<String>>,
) {
    if !seen.insert(id.to_string()) {
        return;
    }
    let Some(concept) = coll.get_concept(id) else {
        return;
    };
    let enter = *counter;
    *counter += 1;
    let mut kids: Vec<&str> = concept.narrower.iter().map(String::as_str).collect();
    kids.sort_unstable();
    for k in kids {
        dfs_concept(
            coll,
            k,
            Some(id),
            depth + 1,
            counter,
            seen,
            rows,
            concept_to_values,
        );
    }
    let dfs_leave = *counter - 1; // largest pre assigned within this subtree
    rows.push(ConceptCatalogRow {
        concept_id: id.to_string(),
        dfs_enter: enter,
        dfs_leave,
        label: coll.get_label(id, "en").unwrap_or_default(),
        value_ids: concept_to_values.get(id).cloned().unwrap_or_default(),
        collection_id: coll.id.clone(),
        parent_id: parent.map(str::to_string),
        depth,
    });
}

/// Project the `RdmCache` into (catalog rows, value-id → concept-id map). The map
/// is the emit-time resolution so a promoted concept/reference key becomes the
/// canonical concept id — the same resolution hydration and the head use.
pub(crate) fn build_concept_catalog(
    cache: &RdmCache,
) -> (Vec<ConceptCatalogRow>, HashMap<String, String>) {
    let mut rows = Vec::new();
    let mut value_to_concept = HashMap::new();
    let mut coll_ids = cache.get_collection_ids();
    coll_ids.sort();
    // Pass 1: value-id -> concept-id across all collections (the resolution the melted
    // concept store also uses).
    for cid in &coll_ids {
        let Some(coll) = cache.get_collection(cid) else {
            continue;
        };
        for vid in coll.get_value_ids() {
            if let Some(concept) = coll.get_concept_id_for_value(vid) {
                value_to_concept.insert(vid.clone(), concept.to_string());
            }
        }
    }
    // Invert to concept-id -> [value-id] (sorted, for a deterministic catalog), so each
    // DFS row can carry the value-ids its concept owns — the hydrate-side bridge.
    let mut concept_to_values: HashMap<String, Vec<String>> = HashMap::new();
    for (vid, cid) in &value_to_concept {
        concept_to_values
            .entry(cid.clone())
            .or_default()
            .push(vid.clone());
    }
    for v in concept_to_values.values_mut() {
        v.sort();
    }
    // Pass 2: DFS-number each collection's concepts (unchanged numbering — a shared
    // counter, per-collection `seen`), attaching value_ids.
    let mut counter = 0i64;
    for cid in &coll_ids {
        let Some(coll) = cache.get_collection(cid) else {
            continue;
        };
        let mut tops: Vec<String> = coll
            .get_top_concepts()
            .iter()
            .map(|c| c.id.clone())
            .collect();
        tops.sort_unstable();
        let mut seen = std::collections::HashSet::new();
        for t in &tops {
            dfs_concept(
                coll,
                t,
                None,
                0,
                &mut counter,
                &mut seen,
                &mut rows,
                &concept_to_values,
            );
        }
    }
    (rows, value_to_concept)
}

/// Write the vocabulary files of a head from its catalogue rows:
/// `concept_labels.parquet` (unless switched off) and `concept_catalog.parquet`.
/// Nothing is written for an empty catalogue. The rows are the whole cache for
/// an untiered head, and the tier's kept set ([`crate::tiervocab`]) for a
/// tiered one; the labels are derived from the SAME rows, so they name no
/// concept the catalogue beside them does not carry.
fn write_vocabulary(
    cache: &RdmCache,
    catalog_rows: Vec<ConceptCatalogRow>,
    collection_labels: &std::collections::BTreeMap<String, Vec<crate::closure::CollectionLabel>>,
    out: &Path,
) -> Result<(), EmitError> {
    if catalog_rows.is_empty() {
        return Ok(());
    }
    // A `*.parquet` in `out`, so the manifest lists it and the snapshot id
    // covers it.
    if crate::labels::enabled() {
        let started = std::time::Instant::now();
        let label_rows =
            crate::labels::build_concept_labels(cache, &catalog_rows, collection_labels);
        let n = crate::labels::write_concept_labels(
            &label_rows,
            &out.join(ros_madair_format::CONCEPT_LABELS_FILE),
        )?;
        if std::env::var_os("ROS_MADAIR_EMIT_TIMINGS").is_some() {
            eprintln!(
                "ros-madair-emit: {}: {n} rows in {:.3}s",
                ros_madair_format::CONCEPT_LABELS_FILE,
                started.elapsed().as_secs_f64()
            );
        }
    }
    write_concept_catalog(catalog_rows, &out.join("concept_catalog.parquet"))?;
    Ok(())
}

/// Write the concept catalog to `<out>/concept_catalog.parquet`, DFS-ordered so a
/// subtree is a contiguous row range (zone-map-prunable). Skipped when empty.
fn write_concept_catalog(
    mut rows: Vec<ConceptCatalogRow>,
    path: &Path,
) -> Result<usize, EmitError> {
    rows.sort_by_key(|r| r.dfs_enter);
    // value_ids: a List<Utf8> per concept. `item` is arrow's default child-field name
    // for ListBuilder<StringBuilder>; the schema Field must match the built array's type.
    let mut value_ids_builder = ListBuilder::new(StringBuilder::new());
    for r in &rows {
        for v in &r.value_ids {
            value_ids_builder.values().append_value(v);
        }
        value_ids_builder.append(true); // this concept's list (possibly empty), non-null
    }
    let value_ids_arr = value_ids_builder.finish();
    let schema = Arc::new(Schema::new(vec![
        Field::new("concept_id", DataType::Utf8, false),
        Field::new("dfs_enter", DataType::Int64, false),
        Field::new("dfs_leave", DataType::Int64, false),
        Field::new("label", DataType::Utf8, true),
        Field::new(
            "value_ids",
            DataType::List(Arc::new(Field::new("item", DataType::Utf8, true))),
            true,
        ),
    ]));
    let batch = RecordBatch::try_new(
        schema.clone(),
        vec![
            Arc::new(StringArray::from_iter(
                rows.iter().map(|r| Some(r.concept_id.as_str())),
            )),
            Arc::new(Int64Array::from_iter(
                rows.iter().map(|r| Some(r.dfs_enter)),
            )),
            Arc::new(Int64Array::from_iter(
                rows.iter().map(|r| Some(r.dfs_leave)),
            )),
            Arc::new(StringArray::from_iter(
                rows.iter().map(|r| Some(r.label.as_str())),
            )),
            Arc::new(value_ids_arr),
        ],
    )?;
    let file = fs::File::create(path)?;
    let mut writer = ArrowWriter::try_new(file, schema, None)?;
    writer.write(&batch)?;
    writer.close()?;
    Ok(rows.len())
}

// ---------------------------------------------------------------------------
// Classification helpers (mirror ros-madair-query's datatype seam)
// ---------------------------------------------------------------------------

fn node_config_value(node: &StaticNode) -> Option<serde_json::Value> {
    if node.config.is_empty() {
        return None;
    }
    Some(serde_json::Value::Object(
        node.config
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    ))
}

/// The first geometry bbox on a resource (used for its cluster geo cell), as
/// `(min_lng, min_lat, max_lng, max_lat)`. A tile in `exclude_nodegroups` (the tier's
/// field cut) is not read: a geometry the tier excludes gives the resource no cell, no
/// grid row and no representative point.
fn first_geo_bbox(
    resource: &StaticResource,
    graph: &StaticGraph,
    registry: &ExtensionTypeRegistry,
    exclude_nodegroups: &std::collections::HashSet<String>,
) -> Option<(f64, f64, f64, f64)> {
    let tiles = resource.tiles.as_ref()?;
    for tile in tiles {
        if exclude_nodegroups.contains(tile.nodegroup_id.as_str()) {
            continue;
        }
        // Sorted view: HashMap iteration is per-run randomized, and this picks
        // the FIRST bbox as the row's cluster geo cell — which decides row order.
        let mut sorted: Vec<(&String, &serde_json::Value)> = tile.data.iter().collect();
        sorted.sort_unstable_by(|a, b| a.0.cmp(b.0));
        for &(node_id, value) in &sorted {
            if value.is_null() {
                continue;
            }
            let Some(node) = graph.get_node_by_id(node_id) else {
                continue;
            };
            let spec = datatype_index_spec(
                &node.datatype,
                value,
                node_config_value(node).as_ref(),
                Some(registry),
            );
            if matches!(spec.class, IndexClass::SpatialBbox) {
                if let Ok(s) = serde_json::to_string(value) {
                    if let Some(b) = crate::geo::extract_bbox(&s) {
                        return Some(b);
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Row assembly + write — tiles STREAM through a DuckDB stage (see `TileStage`),
// so there is no in-memory row buffer; each tile is promoted and appended, then
// dropped.
// ---------------------------------------------------------------------------

/// Write one model's tiles to `<out>/tiles_<graph_id>.parquet` (+ melted siblings).
pub fn write_model_parquet(
    slug: &str,
    graph: &StaticGraph,
    resources: &[StaticResource],
    cfg: &ClusterConfig,
    registry: &ExtensionTypeRegistry,
    // value-id → concept-id resolution (from `RdmCache`), so a promoted
    // concept/reference key is the canonical concept id — matching hydration and
    // the head. Empty = identity (a key not in a controlled list passes through).
    value_to_concept: &HashMap<String, String>,
    path: &Path,
) -> Result<ParquetModelSummary, EmitError> {
    let scratch = crate::memory::StageSettings::from_env().scratch(&stage_scratch(path, slug));
    let result = (|| {
        let ng_intervals = nodegroup_dfs_intervals(graph.nodegroups_slice());
        let stage = TileStage::new(&scratch)?;
        // This batch helper emits a full (untiered) model; no nodegroup exclusions.
        let no_exclusions = std::collections::HashSet::new();
        let mut appenders = StageAppenders::new(&stage)?;
        for r in resources {
            append_resource(
                &mut appenders,
                slug,
                r,
                graph,
                cfg,
                registry,
                value_to_concept,
                &ng_intervals,
                &no_exclusions,
            )?;
        }
        appenders.finish()?;
        write_ng_sidecar(&ng_intervals, cfg, path)?;
        if let Some(text_cfg) = &cfg.text {
            crate::text::stage_indexed_fields(&stage.conn, slug, graph, text_cfg, &no_exclusions)?;
        }
        stage.write_model(slug, &graph.graphid, cfg, path)
    })();
    // The stage is closed (a local of the closure); its directory is scratch
    // whether the write succeeded or not.
    let _ = fs::remove_dir_all(&scratch);
    result.map_err(|e| crate::memory::explain(e, "stage (ingest)", &scratch))
}

/// Escape a single-quoted SQL string literal (double the quotes). Used for the
/// paths/slugs spliced into the DuckDB `COPY`/`SET` statements.
fn sql_lit(s: &str) -> String {
    s.replace('\'', "''")
}

/// Reduce an Arches `to_json()`-shaped reference value to the bare list-item
/// UUID(s) the canonical reference index keys on. Arches' reference display
/// representation is an array of `{ list_item_id, labels, list_id, uri }` objects
/// with the concept id at the object level; Arches' own `transform_value_for_tile`
/// discards that wrapper and keeps `list_item_id`. We do the same before indexing
/// so references melt into the concept store. Anything already canonical — a bare
/// UUID string, or a `{ uuid }` marker — passes through untouched.
fn normalize_reference_value(value: &serde_json::Value) -> serde_json::Value {
    fn reduce(v: &serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(m) => match m.get("list_item_id").and_then(|x| x.as_str()) {
                Some(id) => serde_json::Value::String(id.to_string()),
                None => v.clone(),
            },
            other => other.clone(),
        }
    }
    match value {
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(reduce).collect())
        }
        other => reduce(other),
    }
}

/// A scratch dir for a stage keyed to the output path + slug (unique per model,
/// cleaned up after write).
fn stage_scratch(path: &Path, slug: &str) -> std::path::PathBuf {
    path.parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".rmstage_{}", slug.replace('-', "_")))
}

/// Write the subtree-interval sidecar (`<path>.nodegroup_intervals.json`) when
/// hierarchical ordering is on: a consumer maps "nodegroup X" → `[pre, submax]`
/// and reads the single `ng_order BETWEEN pre AND submax` range.
fn write_ng_sidecar(
    ng_intervals: &HashMap<String, (i64, i64)>,
    cfg: &ClusterConfig,
    path: &Path,
) -> Result<(), EmitError> {
    if !cfg.nodegroup_hierarchical_order {
        return Ok(());
    }
    let mut map: Vec<(&String, (i64, i64))> = ng_intervals.iter().map(|(k, v)| (k, *v)).collect();
    map.sort_by_key(|(_, (pre, _))| *pre);
    let obj: serde_json::Map<String, serde_json::Value> = map
        .into_iter()
        .map(|(k, (pre, submax))| (k.clone(), serde_json::json!([pre, submax])))
        .collect();
    let sidecar = path.with_extension("nodegroup_intervals.json");
    if let Some(parent) = sidecar.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        &sidecar,
        serde_json::to_vec_pretty(&serde_json::Value::Object(obj))?,
    )?;
    Ok(())
}

/// Promote one resource's tiles and STREAM them into the stage — no `Vec<Row>`.
/// Every promoted column is a pure function of the tile (+ the resource's
/// cluster key), so this holds one tile's worth of state at a time.
#[allow(clippy::too_many_arguments)]
/// Flatten one related-resource cache object to the compact `{id, title}` a
/// render card needs, dropping the fat `descriptors`/`meta`.
fn push_related(e: &serde_json::Value, acc: &mut Vec<serde_json::Value>) {
    if let serde_json::Value::Object(o) = e {
        acc.push(serde_json::json!({
            "id": o.get("id").cloned().unwrap_or(serde_json::Value::Null),
            "title": o.get("title").cloned().unwrap_or(serde_json::Value::Null),
        }));
    }
}

/// The related-resource table of a resource's cache (`r.cache`, alizarin's value
/// cache: `{"resources": {target id: entry}, …}`), if it has one.
fn related_table(
    cache: Option<&serde_json::Value>,
) -> Option<&serde_json::Map<String, serde_json::Value>> {
    cache?
        .get(ros_madair_handlers::linkcut::CACHE_RESOURCES)?
        .as_object()
        .filter(|t| !t.is_empty())
}

/// The cache entries one tile's own link values name, by node: for each
/// `resource-instance` / `resource-instance-list` node of the tile's nodegroup
/// with a value, the entries of its targets that `table` holds, in the value's
/// order. Read from the tile as it stands, so a value the tier's link cut
/// removed (a cut target, a closed field) names nothing here.
fn tile_related<'a>(
    tile: &alizarin_core::StaticTile,
    graph: &StaticGraph,
    table: &'a serde_json::Map<String, serde_json::Value>,
) -> std::collections::BTreeMap<String, Vec<&'a serde_json::Value>> {
    let mut by_node = std::collections::BTreeMap::new();
    for node in graph.get_nodes_in_nodegroup(&tile.nodegroup_id) {
        if node.datatype != "resource-instance" && node.datatype != "resource-instance-list" {
            continue;
        }
        let Some(value) = tile.data.get(&node.nodeid).filter(|v| !v.is_null()) else {
            continue;
        };
        let entries: Vec<&serde_json::Value> = alizarin_core::value_cache::resource_ids(value)
            .filter_map(|id| table.get(id))
            .collect();
        if !entries.is_empty() {
            by_node.insert(node.nodeid.clone(), entries);
        }
    }
    by_node
}

/// One tile's slice of the resource's cache, as it is embedded in the tile's
/// `data` under `__cache`: `{"resources": {target id: entry}}`, each target of
/// the tile's link values once. `None` when the tile names no cached target.
/// Only the related-resource table is carried: concept labels have their own
/// stores (under the tier's vocabulary cut), and no extension keeps entries
/// here.
fn tile_cache_slice(
    tile: &alizarin_core::StaticTile,
    graph: &StaticGraph,
    table: &serde_json::Map<String, serde_json::Value>,
) -> Option<serde_json::Value> {
    let mut resources: std::collections::BTreeMap<&str, &serde_json::Value> =
        std::collections::BTreeMap::new();
    for entries in tile_related(tile, graph, table).into_values() {
        for e in entries {
            if let Some(id) = e.get("id").and_then(|v| v.as_str()) {
                resources.insert(id, e);
            }
        }
    }
    (!resources.is_empty())
        .then(|| serde_json::json!({ ros_madair_handlers::linkcut::CACHE_RESOURCES: resources }))
}

/// Project the resource's cache into a COMPACT per-resource render summary
/// `{nodeId: [{id, title}]}` — the handful of related titles a result card shows
/// (e.g. the linked site's name → ward). Merged across the resource's tiles (in
/// tile-id order) so it is one blob per resource, carried on the entry table /
/// grid edge instead of buried per-tile. `None` when there is no cache (render
/// cache off, or the resource has no links). This is the Q1 fix: the render
/// header lives with the resource, not scattered across its ~10
/// nodegroup-partition tile rows.
/// A tile in a nodegroup the tier excludes is not read, so a title reached only
/// through an excluded link field is not in the summary.
fn build_render_summary(
    r: &StaticResource,
    graph: &StaticGraph,
    exclude_nodegroups: &std::collections::HashSet<String>,
) -> Option<String> {
    let table = related_table(r.cache.as_ref())?;
    let mut tiles: Vec<&alizarin_core::StaticTile> = r
        .tiles
        .iter()
        .flatten()
        .filter(|t| t.tileid.is_some() && !exclude_nodegroups.contains(t.nodegroup_id.as_str()))
        .collect();
    tiles.sort_by(|a, b| a.tileid.cmp(&b.tileid));
    let mut by_node: std::collections::BTreeMap<String, Vec<serde_json::Value>> =
        std::collections::BTreeMap::new();
    for tile in tiles {
        for (node_id, entries) in tile_related(tile, graph, table) {
            let acc = by_node.entry(node_id).or_default();
            for e in entries {
                push_related(e, acc);
            }
        }
    }
    by_node.retain(|_, v| !v.is_empty());
    if by_node.is_empty() {
        return None;
    }
    serde_json::to_string(&by_node).ok()
}

/// The `COMPRESSION` option of the per-model stores' `COPY`, from
/// `ROS_MADAIR_EMIT_COMPRESSION` (the CLI's `--zstd` sets it): empty for the
/// default (DuckDB's, snappy), `, COMPRESSION ZSTD` for `zstd`.
///
/// A codec is not part of the on-disk schema: the columns, their types, the
/// sort order and the row groups are the same, and any reader of a head
/// already reads zstd (`concept_labels.parquet` and `terms_vectors.parquet`
/// are written with it). It is opt-in because it changes every byte of the
/// stores, and so the snapshot id. Measured on a 1M-edge head (405k records)
/// with the render cache on: 121.3 MB as snappy, 56.0 MB as zstd, the same
/// answers and no measurable difference in read time.
fn compression_clause() -> &'static str {
    match std::env::var("ROS_MADAIR_EMIT_COMPRESSION")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "zstd" => ", COMPRESSION ZSTD",
        _ => "",
    }
}

#[allow(clippy::too_many_arguments)]
fn append_resource(
    stage: &mut StageAppenders<'_>,
    model_slug: &str,
    r: &StaticResource,
    graph: &StaticGraph,
    cfg: &ClusterConfig,
    registry: &ExtensionTypeRegistry,
    value_to_concept: &HashMap<String, String>,
    ng_intervals: &HashMap<String, (i64, i64)>,
    exclude_nodegroups: &std::collections::HashSet<String>,
) -> Result<(), EmitError> {
    append_resource_rows(
        stage,
        model_slug,
        r,
        graph,
        cfg,
        registry,
        value_to_concept,
        ng_intervals,
        exclude_nodegroups,
    )?;
    // Counted for EVERY resource (tile-less ones still append an entry row), so the
    // appender buffers stay bounded whatever the corpus shape.
    stage.appended_resources += 1;
    if stage.appended_resources.is_multiple_of(STAGE_FLUSH_EVERY) {
        stage.flush()?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn append_resource_rows(
    stage: &mut StageAppenders<'_>,
    model_slug: &str,
    r: &StaticResource,
    graph: &StaticGraph,
    cfg: &ClusterConfig,
    registry: &ExtensionTypeRegistry,
    value_to_concept: &HashMap<String, String>,
    ng_intervals: &HashMap<String, (i64, i64)>,
    exclude_nodegroups: &std::collections::HashSet<String>,
) -> Result<(), EmitError> {
    // The opt-in text index: its postings are staged here, from the same resource
    // (already past the tier's row cut) and under the same field cut as the stores
    // below. A separate pass so that with the index off NOTHING changes.
    if let Some(text_cfg) = &cfg.text {
        crate::text::append_resource_postings(
            stage,
            model_slug,
            r,
            graph,
            text_cfg,
            exclude_nodegroups,
        )?;
    }
    let name = r.resourceinstance.descriptors.name().map(str::to_string);
    let geo_bbox = first_geo_bbox(r, graph, registry, exclude_nodegroups);
    let centroid = geo_bbox.map(|(mnx, mny, mxx, mxy)| ((mnx + mxx) / 2.0, (mny + mxy) / 2.0));
    let key = cluster_key(&cfg.dimensions, centroid, name.as_deref().unwrap_or(""));

    // Entry table (resources_<graphid>.parquet): ONE row per resource — the slug
    // + model-scoping + display-name spine a consumer lists/counts/backlinks on,
    // sorted by resource_id so an id-probe prunes. Written for EVERY resource
    // (even tile-less), before the tiles early-return.
    //
    // The TILE LOCATOR: `cluster_key` is carried here too. Tiles are sorted by
    // `(cluster_key, resource_id)`, so a `WHERE resource_id = X` tile read can't prune
    // (ids scatter across every cluster-key row group → the measured N^1.2–1.4 on entry
    // pages). With the key here — on the resource_id-sorted entry table, which DOES prune —
    // hydrate becomes two pruned reads: resource_id → entry → cluster_key → tiles
    // `WHERE cluster_key = ?`. `key` is already computed above; this just persists it.
    let rid = &r.resourceinstance.resourceinstanceid;
    let gid = &r.resourceinstance.graph_id;
    let legacy = &r.resourceinstance.legacyid;

    // The RENDER ROW — domain-generic and NOT geo-gated. The fields a card/list/facet needs
    // WITHOUT a per-resource hydrate: the linked-resource `render_summary`, the own-node
    // `render_fields` (a dictionary's part_of_speech/dialect as much as a building's
    // capacity/role), and `geo_descriptor` (a representative point for geo resources, NULL
    // otherwise). Computed for EVERY resource and carried on the entry table, so a NON-spatial
    // corpus gets a hydrate-free read — the grid edge still carries the same fields inline for
    // the cell-pruned spatial scan. (Previously these were computed only inside the geo branch,
    // so `render_summaries` returned nothing for a non-geo resource — see HANDOFF-rosmadair-
    // nonspatial-render-row.md.)
    // The gloss (description) — carried on the entry table alongside the name, so an install-time
    // reader (a dictionary's FTS) can index English/definition without geometry (handoff 1.3).
    let description = r
        .resourceinstance
        .descriptors
        .description()
        .map(str::to_string);
    // The tier's field cut applies to these per-resource columns as it does to the
    // per-tile stores below: nothing is read from a tile in an excluded nodegroup.
    let summary = build_render_summary(r, graph, exclude_nodegroups);
    let fields = r
        .tiles
        .as_ref()
        .and_then(|t| build_render_fields(t, graph, &cfg.render_fields, exclude_nodegroups));
    let geo_descriptor: Option<String> =
        r.resourceinstance.descriptors.point.clone().or_else(|| {
            centroid.map(|(lng, lat)| format!(r#"{{"type":"Point","coordinates":[{lng},{lat}]}}"#))
        });
    // An overlay's restatement of the lower layers' row (`crate::restate`):
    // the pin where this layer has none of its own, the render columns as given.
    let (geo_descriptor, summary, fields) = match stage.restated.get(rid.as_str()) {
        None => (geo_descriptor, summary, fields),
        Some(e) => (
            geo_descriptor.or_else(|| e.geo_descriptor.clone()),
            e.render_summary.clone().or(summary),
            e.render_fields.clone().or(fields),
        ),
    };
    {
        let seq = stage.next_seq();
        stage.resources.append_row(params![
            model_slug,
            rid,
            gid,
            legacy,
            &name,
            key,
            &geo_descriptor,
            &summary,
            &fields,
            &description,
            seq
        ])?;
    }

    // Grid edge (grid_<graphid>.parquet): one row per (resource, CELL THE FOOTPRINT
    // BBOX OVERLAPS) + the render fields (descriptor, render_summary). Indexing the
    // footprint's whole bbox — not just its centroid — makes `GridBox` a true
    // SUPERSET of "footprint intersects the query box": a building whose footprint
    // reaches into the box is returned even if its centroid lies outside, so a
    // responder NEVER misses an asset in the hazard (over-inclusion is the safe
    // failure; under-inclusion is not). The cell scheme is the SHARED contract
    // (ros_madair_handlers::cells_in_box) emit and the compiler both compute, so a
    // `GridBox`'s `cell IN (…)` can't silently miss. Sorted by cell at write, so a
    // box query reads only the overlapping cells' row groups — and the render data
    // RIDES that prune (the Q1 insight: the render lands on the exact rows the
    // spatial query already touches). A multi-cell footprint yields >1 row, so a
    // reader dedups by resource_id (the compiler's `SELECT DISTINCT` already does).
    if let Some((mnx, mny, mxx, mxy)) = geo_bbox {
        // A building footprint spans O(1) cells; cells_in_box only errs on a
        // degenerate/global box, so fall back to the centroid cell (never drop it).
        let cells = ros_madair_handlers::cells_in_box(mnx, mny, mxx, mxy).unwrap_or_else(|_| {
            vec![ros_madair_handlers::grid_cell(
                (mnx + mxx) / 2.0,
                (mny + mxy) / 2.0,
            )]
        });
        // `summary`, `fields` and `geo_descriptor` are computed once per resource above (the
        // render row) and carried inline here too, so the cell-pruned spatial scan draws cards
        // and pins without touching the tiles.
        for cell in cells {
            let seq = stage.next_seq();
            stage.grid.append_row(params![
                model_slug,
                cell,
                rid,
                &name,
                &geo_descriptor,
                &summary,
                &fields,
                seq
            ])?;
        }
    }

    let Some(tiles) = r.tiles.as_ref() else {
        return Ok(());
    };
    // Edge rows collected across this resource's tiles: one per (linking tile,
    // target). Appended after this resource's tile rows (below) — same links as
    // `link_targets`, unpivoted into the columnar edge table the path/multi-hop
    // compiler and reverse lookups query.
    let mut edge_rows: Vec<(String, String, String, Option<String>, String)> = Vec::new();
    // Melted per-node axis rows, collected across this resource's tiles and appended
    // after this resource's tile rows (exactly like edge_rows). Concepts and dates are
    // no longer crammed into a per-tile concept_ids/q_ordered blob on the tile row —
    // each node's value melts into its own store (concepts_<slug>/ordered_<slug>), so a
    // Concept/Range filter is node-scoped (no cross-node conflation) and range/zone-map
    // prunes instead of scanning the geo-clustered tile row.
    // (resource, tile, nodegroup, node, concept_id)
    let mut concept_rows: Vec<(String, Option<String>, String, String, String)> = Vec::new();
    // (resource, tile, nodegroup, node, q_lo, q_hi, approximate, uncertain)
    #[allow(clippy::type_complexity)]
    let mut ordered_rows: Vec<(
        String,
        Option<String>,
        String,
        String,
        Option<i64>,
        Option<i64>,
        bool,
        bool,
    )> = Vec::new();
    for tile in tiles {
        // Tier FIELD CUT: a tile whose nodegroup is excluded (e.g. `contacts`,
        // `keyholders`) is dropped whole — no tile row, no melted concept/ordered rows,
        // no edges — so the withheld field is ABSENT from every store, not just hidden.
        if exclude_nodegroups.contains(tile.nodegroup_id.as_str()) {
            continue;
        }
        let mut geo = None;
        // Per-NODE link targets `{node_id: [target,...]}` (not just the first Link
        // node's array): a tile's nodegroup can hold >1 link node (e.g. the place
        // graph's name_elements element_entry + concept_entry), and a node-specific
        // query (HasLink / reverse-link geo_points) must tell them apart. Sorted
        // (BTreeMap) so the serialized column is deterministic across emits.
        let mut link_map: std::collections::BTreeMap<&str, Vec<String>> =
            std::collections::BTreeMap::new();

        // `StaticTile.data` is a HashMap — per-run randomized iteration order. A
        // sorted view makes BOTH the `is_none()` "first wins" promotions below
        // AND the serialized `data` column (further down) deterministic run-to-
        // run, the same reason `ros-madair-format`'s `ChunkTile.data` is a
        // `BTreeMap` (see that crate's comment). Without it, content hashes on
        // the parquet output vary between identical emits.
        let mut sorted: Vec<(&String, &serde_json::Value)> = tile.data.iter().collect();
        sorted.sort_unstable_by(|a, b| a.0.cmp(b.0));
        for &(node_id, value) in &sorted {
            if value.is_null() {
                continue;
            }
            let Some(node) = graph.get_node_by_id(node_id) else {
                continue;
            };
            // Arches' reference `to_json()` representation — what business-data bundles
            // carry — wraps each value as `{ list_item_id, labels, list_id, uri }`, with
            // the concept id at the OBJECT level. The canonical stored shape (and hence
            // alizarin's index extractor) keys on the bare list-item UUID. Mirror Arches'
            // own `transform_value_for_tile` (arches_controlled_lists), which reduces that
            // display wrapper to its `list_item_id` on ingest, so a reference indexes into
            // the concept store instead of silently melting to nothing. No-op on an
            // already-canonical value (bare uuid / marker); the stored `data` column keeps
            // the original value, so hydration/display is unaffected.
            let normalized_ref;
            let value: &serde_json::Value = if node.datatype == "reference" {
                normalized_ref = normalize_reference_value(value);
                &normalized_ref
            } else {
                value
            };
            let spec = datatype_index_spec(
                &node.datatype,
                value,
                node_config_value(node).as_ref(),
                Some(registry),
            );
            match spec.class {
                IndexClass::Ordered => {
                    // EVERY ordered node melts (not just the first): one row per node
                    // in the ordered store, sorted (node_id, q_lo, q_hi) so a range
                    // predicate zone-map-prunes instead of scanning across the
                    // geo-clustered tile row. Keys are RAW; the emitter owns the
                    // quantizer per IndexClass::Ordered's contract — date/edtf →
                    // the days the value covers (`date_bounds`, the ONE reading the
                    // query side also uses), number → fixed-point with
                    // q_lo = q_hi (RM owns `number`; alizarin-core does not
                    // classify it).
                    let q = match node.datatype.as_str() {
                        "date" | "edtf" => {
                            // Counted here: past the tier's row cut (the caller) and
                            // field cut (the `continue` above), so an excluded field
                            // or record leaves no count and no example.
                            let bounds = spec
                                .keys
                                .first()
                                .and_then(|k| ros_madair_handlers::date_bounds(&node.datatype, k));
                            stage.date_coverage.record(
                                &graph.graphid,
                                node_id,
                                &tile.nodegroup_id,
                                &node.datatype,
                                value,
                                bounds.as_ref(),
                            );
                            bounds.map(|b| (b.lower, b.upper, b.approximate, b.uncertain))
                        }
                        "number" => {
                            let decimals =
                                ros_madair_handlers::number_scale(node_config_value(node).as_ref());
                            spec.keys
                                .first()
                                .and_then(|k| k.parse::<f64>().ok())
                                .and_then(|v| ros_madair_handlers::quantize_number(v, decimals))
                                .map(|q| (Some(q), Some(q), false, false))
                        }
                        // An extension's ordered datatype (`duration`,
                        // `relative-time`): its one key IS the sortable integer
                        // (`quantize::ordered_key`), which the query side reads
                        // a bound to with `quantize::ordered_bounds`. A value
                        // with no key (a relative-time on another epoch than
                        // its node's) has no row.
                        _ => alizarin_core::quantize::ordered_key(&spec)
                            .map(|k| (Some(k), Some(k), false, false)),
                    };
                    if let Some((lo, hi, approximate, uncertain)) = q {
                        ordered_rows.push((
                            tile.resourceinstance_id.clone(),
                            tile.tileid.clone(),
                            tile.nodegroup_id.clone(),
                            node_id.clone(),
                            lo,
                            hi,
                            approximate,
                            uncertain,
                        ));
                    }
                }
                IndexClass::SpatialBbox if geo.is_none() => {
                    if let Ok(s) = serde_json::to_string(value) {
                        geo = crate::geo::extract_bbox(&s);
                    }
                }
                IndexClass::ConceptHierarchical { .. } => {
                    // Melt EVERY concept id (each ConceptHierarchical node, each value)
                    // into a node-scoped row (resource, tile, nodegroup, node, concept).
                    // A concept-list node with several values, or two concept nodes in one
                    // nodegroup, each contribute their own rows — so a `Concept` filter is
                    // exact per node, never conflating across nodes the way the old
                    // per-tile concept_ids array did. Resolve value-id → canonical
                    // concept-id, falling back to the raw key for non-controlled values.
                    for k in &spec.keys {
                        let cid = value_to_concept
                            .get(k)
                            .cloned()
                            .unwrap_or_else(|| k.clone());
                        concept_rows.push((
                            tile.resourceinstance_id.clone(),
                            tile.tileid.clone(),
                            tile.nodegroup_id.clone(),
                            node_id.clone(),
                            cid,
                        ));
                    }
                }
                // Links are EXACT here (unlike the head's coarse
                // chunk_link_summary): the tile carries its actual target ids.
                // Keyed per node so a multi-link nodegroup stays distinguishable.
                IndexClass::Link => {
                    if !spec.keys.is_empty() {
                        link_map.insert(node_id.as_str(), spec.keys.clone());
                    }
                }
                _ => {}
            }
        }

        // Unpivot the tile's links into edge rows (src tile → each target). This
        // is now the ONLY consumer of `link_map`: the read path (HasLink,
        // cited_by, geo_points) queries the columnar edge table, not a per-tile
        // `link_targets` JSON column (dropped — hydration reads `data`, not it).
        for (node_id, targets) in &link_map {
            for t in targets {
                edge_rows.push((
                    tile.resourceinstance_id.clone(),
                    (*node_id).to_string(),
                    tile.nodegroup_id.clone(),
                    tile.tileid.clone(),
                    t.clone(),
                ));
            }
        }

        // Unknown nodegroups sort last (sentinel), so a malformed tile never
        // lands inside a real subtree's range.
        let ng_order = ng_intervals
            .get(&tile.nodegroup_id)
            .map(|(pre, _)| *pre)
            .unwrap_or(i64::MAX);
        // Sorted key order (see the sorted view above) so the content-hashed
        // `data` column is byte-identical across runs.
        let mut data_obj: std::collections::BTreeMap<String, serde_json::Value> = sorted
            .iter()
            .map(|(k, v)| ((*k).clone(), (*v).clone()))
            .collect();
        // Render-summary carry (anti-N+1): embed this tile's slice of the resource
        // cache (populate_caches filled `r.cache` with alizarin's value cache; its
        // `resources` table holds each linked target's title + descriptors) under
        // the reserved "__cache" key, as `{"resources": {target id: entry}}` for
        // the targets this tile's own link values name. Hydrate reads it to
        // resolve related-resource display from the single `data` fetch instead of
        // loading every linked target; it strips the key back out before building
        // StaticTiles. BTreeMap keeps the column byte-identical.
        if let (Some(table), Some(_)) = (related_table(r.cache.as_ref()), tile.tileid.as_deref()) {
            if let Some(slice) = tile_cache_slice(tile, graph, table) {
                data_obj.insert(ros_madair_handlers::linkcut::CACHE_KEY.to_string(), slice);
            }
        }
        let data_json = serde_json::to_string(&data_obj)?;

        // Concepts and dates are melted into concepts_<slug>/ordered_<slug> (below),
        // not promoted onto the tile row — so the tile row is the 1:1 axis only
        // (geo bbox, cluster_key, hydration `data`), and facet/range filters hit their
        // own node/value-sorted store instead of scanning this geo-clustered row.
        let seq = stage.next_seq();
        stage.tiles.append_row(params![
            model_slug,
            tile.resourceinstance_id,
            name,
            tile.nodegroup_id,
            tile.tileid,
            tile.parenttile_id,
            tile.sortorder,
            key,
            ng_order,
            geo.map(|g| g.0),
            geo.map(|g| g.1),
            geo.map(|g| g.2),
            geo.map(|g| g.3),
            data_json,
            seq,
        ])?;
    }
    // Each table's rows are appended in the same per-resource order as before (the
    // long-lived appenders only batch the commits); `seq` records that order.
    for (src_resource, src_node, src_nodegroup, src_tile, target) in &edge_rows {
        let seq = stage.next_seq();
        stage.edges.append_row(params![
            model_slug,
            src_resource,
            src_node,
            src_nodegroup,
            src_tile,
            target,
            seq,
        ])?;
    }
    for (resource, tile, ng, node, concept) in &concept_rows {
        let seq = stage.next_seq();
        stage
            .concepts
            .append_row(params![model_slug, resource, tile, ng, node, concept, seq])?;
    }
    for (resource, tile, ng, node, lo, hi, approximate, uncertain) in &ordered_rows {
        let seq = stage.next_seq();
        stage.ordered.append_row(params![
            model_slug,
            resource,
            tile,
            ng,
            node,
            lo,
            hi,
            approximate,
            uncertain,
            seq
        ])?;
    }
    Ok(())
}

/// Resources between stage-appender flushes. Each `Appender::flush` is a DuckDB
/// commit (WAL write + fsync on the file-backed stage); flushing six appenders per
/// resource made the ingest commit-bound (~2.9 ms/resource). Batching the commits
/// keeps the rows streaming to disk — the appenders' buffers hold at most this many
/// resources' rows — while amortizing the commit to a negligible per-resource cost.
const STAGE_FLUSH_EVERY: usize = 2048;

/// One long-lived [`Appender`] per stage table, for the whole ingest. Creating and
/// flushing an appender per resource per table was the emit's throughput floor; these
/// are created once, flushed every [`STAGE_FLUSH_EVERY`] resources, and flushed a final
/// time by [`finish`](Self::finish) before [`TileStage::write_model`] reads the stage.
/// Each table still receives the same rows in the same per-resource sequence, and every
/// row carries `seq` — a stage-wide counter in ingest order, which is deterministic
/// (`business_data_files` sorts the input; each file streams in document order). Batching
/// DOES change the stage's physical row-group layout (commit boundaries), and DuckDB's
/// sort is not stable, so output order must never rest on layout: `write_model` ends
/// every sort key with `seq`. See there for what is (and is not) guaranteed.
pub(crate) struct StageAppenders<'a> {
    resources: Appender<'a>,
    grid: Appender<'a>,
    tiles: Appender<'a>,
    edges: Appender<'a>,
    concepts: Appender<'a>,
    ordered: Appender<'a>,
    /// The text index's postings / per-field lengths (see `crate::text`); untouched
    /// unless a model's `ClusterConfig::text` is on.
    pub(crate) text: Appender<'a>,
    pub(crate) text_docs: Appender<'a>,
    appended_resources: usize,
    /// Next `seq` value (stage-wide, strictly increasing across all tables).
    seq: u64,
    /// What could and could not be indexed, per dated field (`Manifest::date_coverage`).
    date_coverage: DateCoverageCounts,
    /// Entry-row columns an overlay restates of the layers below it
    /// (`restate.json`, see `crate::restate`); empty for every other emit.
    restated: HashMap<String, crate::restate::RestatedEntry>,
}

/// Per `(graph, node)` counts of `date` / `edtf` values seen and values that
/// `ros_madair_handlers::date_bounds` could not read, with a few examples.
#[derive(Default)]
pub(crate) struct DateCoverageCounts {
    fields: std::collections::BTreeMap<(String, String), DateCoverageCount>,
}

struct DateCoverageCount {
    nodegroup_id: String,
    datatype: String,
    values: u64,
    unindexed: u64,
    approximate: u64,
    uncertain: u64,
    open_ended: u64,
    /// The lexicographically smallest distinct unindexed values: independent of
    /// ingest order, so the manifest (and the snapshot id) is reproducible.
    examples: std::collections::BTreeSet<String>,
}

impl DateCoverageCounts {
    fn record(
        &mut self,
        graph_id: &str,
        node_id: &str,
        nodegroup_id: &str,
        datatype: &str,
        value: &serde_json::Value,
        indexed: Option<&ros_madair_handlers::DateBounds>,
    ) {
        let field = self
            .fields
            .entry((graph_id.to_string(), node_id.to_string()))
            .or_insert_with(|| DateCoverageCount {
                nodegroup_id: nodegroup_id.to_string(),
                datatype: datatype.to_string(),
                values: 0,
                unindexed: 0,
                approximate: 0,
                uncertain: 0,
                open_ended: 0,
                examples: Default::default(),
            });
        field.values += 1;
        if let Some(b) = indexed {
            field.approximate += u64::from(b.approximate);
            field.uncertain += u64::from(b.uncertain);
            field.open_ended += u64::from(b.lower.is_none() || b.upper.is_none());
            return;
        }
        field.unindexed += 1;
        let example: String = match value {
            serde_json::Value::String(s) => s.chars().take(64).collect(),
            other => other.to_string().chars().take(64).collect(),
        };
        if field.examples.len() < ros_madair_format::DATE_COVERAGE_EXAMPLES
            || field.examples.last().is_some_and(|last| example < *last)
        {
            field.examples.insert(example);
            if field.examples.len() > ros_madair_format::DATE_COVERAGE_EXAMPLES {
                field.examples.pop_last();
            }
        }
    }

    pub(crate) fn into_manifest(self) -> Vec<ros_madair_format::DateCoverage> {
        self.fields
            .into_iter()
            .map(|((graph_id, node_id), c)| ros_madair_format::DateCoverage {
                graph_id,
                node_id,
                nodegroup_id: c.nodegroup_id,
                datatype: c.datatype,
                values: c.values,
                unindexed: c.unindexed,
                examples: c.examples.into_iter().collect(),
                approximate: c.approximate,
                uncertain: c.uncertain,
                open_ended: c.open_ended,
            })
            .collect()
    }
}

impl<'a> StageAppenders<'a> {
    fn new(stage: &'a TileStage) -> Result<Self, EmitError> {
        Ok(Self {
            resources: stage.conn.appender("resources_stage")?,
            grid: stage.conn.appender("grid_stage")?,
            tiles: stage.conn.appender("stage")?,
            edges: stage.conn.appender("edges")?,
            concepts: stage.conn.appender("concepts_stage")?,
            ordered: stage.conn.appender("ordered_stage")?,
            text: stage.conn.appender("text_stage")?,
            text_docs: stage.conn.appender("text_docs_stage")?,
            appended_resources: 0,
            seq: 0,
            date_coverage: DateCoverageCounts::default(),
            restated: HashMap::new(),
        })
    }

    /// The ingest-order sequence number for the next staged row (any table).
    pub(crate) fn next_seq(&mut self) -> u64 {
        let s = self.seq;
        self.seq += 1;
        s
    }

    fn flush(&mut self) -> Result<(), EmitError> {
        self.resources.flush()?;
        self.grid.flush()?;
        self.tiles.flush()?;
        self.edges.flush()?;
        self.concepts.flush()?;
        self.ordered.flush()?;
        self.text.flush()?;
        self.text_docs.flush()?;
        Ok(())
    }

    /// Flush every pending row and release the appenders. Must run (and succeed)
    /// before the stage is queried; an un-finished drop would flush silently,
    /// swallowing any error.
    fn finish(mut self) -> Result<Vec<ros_madair_format::DateCoverage>, EmitError> {
        self.flush()?;
        Ok(self.date_coverage.into_manifest())
    }
}

/// A file-backed DuckDB staging table for tile rows. Rows STREAM in via the
/// Appender (never held in Rust memory); [`write_model`](Self::write_model) runs
/// `COPY (… ORDER BY …)` — an external, disk-spilling sort — so a full-corpus
/// build is memory-bounded. The same engine that reads the substrate writes it.
/// `model_slug` separates models sharing one stage.
pub(crate) struct TileStage {
    conn: Connection,
}

impl TileStage {
    fn new(scratch: &Path) -> Result<Self, EmitError> {
        fs::create_dir_all(scratch)?;
        let db = scratch.join("stage.duckdb");
        let _ = fs::remove_file(&db);
        let conn = Connection::open(&db).map_err(|e| format!("duckdb open: {e}"))?;
        // The stage's memory settings — limit, worker threads, spill directory —
        // are `crate::memory`'s: see its module docs for what each is for and how
        // the defaults were chosen. Partitioning by nodegroup (CLI
        // `--partition-by-nodegroup`) is the orthogonal lever: it shrinks each
        // sort so a modest cap suffices.
        let settings = crate::memory::StageSettings::from_env();
        if settings.temp_dir.is_none() && crate::memory::is_ram_backed(scratch) {
            eprintln!(
                "ros-madair-emit: the output directory is on tmpfs, so the stage database and \
                 its spill files ({}) are held in RAM, outside the {} memory limit; pass \
                 --temp-dir DIR (or {}) to put them on a real disk",
                scratch.display(),
                settings.memory_limit,
                crate::memory::TEMP_DIR_ENV
            );
        }
        let pragmas = settings.pragmas(scratch);
        conn.execute_batch(&format!(
            "{pragmas}CREATE TABLE stage (
               model_slug VARCHAR, resource_id VARCHAR, descriptor_name VARCHAR,
               nodegroup_id VARCHAR, tileid VARCHAR, parenttile_id VARCHAR,
               sortorder INTEGER, cluster_key UBIGINT, ng_order BIGINT,
               geo_min_lng DOUBLE, geo_min_lat DOUBLE, geo_max_lng DOUBLE, geo_max_lat DOUBLE,
               data VARCHAR, seq UBIGINT);
             CREATE TABLE edges (
               model_slug VARCHAR, src_resource VARCHAR, src_node VARCHAR,
               src_nodegroup VARCHAR, src_tile VARCHAR, target_resource VARCHAR, seq UBIGINT);
             CREATE TABLE concepts_stage (
               model_slug VARCHAR, resource_id VARCHAR, tile_id VARCHAR,
               nodegroup_id VARCHAR, node_id VARCHAR, concept_id VARCHAR, seq UBIGINT);
             CREATE TABLE ordered_stage (
               model_slug VARCHAR, resource_id VARCHAR, tile_id VARCHAR,
               nodegroup_id VARCHAR, node_id VARCHAR, q_lo BIGINT, q_hi BIGINT,
               approximate BOOLEAN, uncertain BOOLEAN, seq UBIGINT);
             CREATE TABLE resources_stage (
               model_slug VARCHAR, resource_id VARCHAR, graph_id VARCHAR,
               legacyid VARCHAR, descriptor VARCHAR, cluster_key UBIGINT,
               geo_descriptor VARCHAR, render_summary VARCHAR, render_fields VARCHAR,
               descriptor_description VARCHAR, seq UBIGINT);
             CREATE TABLE grid_stage (
               model_slug VARCHAR, cell BIGINT, resource_id VARCHAR,
               descriptor VARCHAR, geo_descriptor VARCHAR, render_summary VARCHAR,
               render_fields VARCHAR, seq UBIGINT);
             {}",
            crate::text::STAGE_DDL
        ))
        .map_err(|e| format!("duckdb stage settings/schema: {e}"))?;
        // Clamp to >= 2 threads (whether 1 came from ROS_MADAIR_EMIT_THREADS or from a
        // single-core default). DuckDB plans `COPY … TO parquet` differently at exactly
        // one thread: `PhysicalPlanGenerator::UseBatchIndex` returns false when
        // `NumberOfThreads() == 1`, so the writer takes REGULAR_COPY_TO_FILE (cuts a row
        // group at every ROW_GROUP_SIZE rows) instead of BATCH_COPY_TO_FILE (repartitions
        // the sort's output batches, and keeps a batch within one vector of ROW_GROUP_SIZE
        // whole). E.g. an 8505-row file is one row group at >=2 threads but [8192, 313] at
        // 1 — same rows, same order, different bytes and snapshot id. 2 threads keeps the
        // low-memory profile (~0.5 GB peak at 1M edges vs ~0.36 GB at 1).
        let threads: i64 = conn
            .query_row("SELECT current_setting('threads')::BIGINT", [], |r| {
                r.get(0)
            })
            .map_err(|e| format!("duckdb threads: {e}"))?;
        if threads < 2 {
            eprintln!(
                "ros-madair-emit: DuckDB threads={threads} raised to 2 (a 1-thread COPY \
                 writes different Parquet row groups, so the head would not be reproducible)"
            );
            conn.execute_batch("SET threads=2;")
                .map_err(|e| format!("duckdb threads: {e}"))?;
        }
        Ok(Self { conn })
    }

    /// `COPY` one model's staged rows to Parquet, sorted (external) by the
    /// cluster key — or, hierarchical, by the nodegroup DFS `pre` first.
    fn write_model(
        &self,
        slug: &str,
        graph_id: &str,
        cfg: &ClusterConfig,
        path: &Path,
    ) -> Result<ParquetModelSummary, EmitError> {
        // DETERMINISM — what is guaranteed, and on what grounds:
        // * ROW ORDER is fixed by the data. Every sort key below is the layout key (what
        //   row-group pruning relies on), then identifying columns, then the stage's `seq`
        //   (ingest order, deterministic — see `StageAppenders`). `seq` is unique, so each
        //   key is a TOTAL order even with NULL tileids or duplicate resource ids. That
        //   matters because DuckDB's sort is not stable: without it, tie order would
        //   follow the stage's physical layout (commit batching) and the sort's threads.
        //   `seq` is a stage-only column — never in a SELECT list, so no output schema
        //   carries it.
        // * ROW-GROUP CUTS: `TileStage::new` clamps DuckDB to >= 2 threads, so every COPY
        //   takes BATCH_COPY_TO_FILE. Reading the bundled DuckDB (1.5.x) source, its cuts
        //   are a function of the file's row count alone: the sort source emits fixed
        //   partitions of min(total, 122880) rows (one batch each), and the repartitioner
        //   slices batches at ROW_GROUP_SIZE (keeping a batch within one vector of it
        //   whole). That is version-specific source reading, checked empirically at
        //   2/3/4/20 threads — not a documented DuckDB contract, so re-verify on a DuckDB
        //   bump. A 1-thread COPY cuts differently (hence the clamp).
        // * NOT covered: the `--partition-by-nodegroup` tiles path. DuckDB plans a
        //   PARTITION_BY copy without preserving insertion order (PARALLEL_COPY_TO_FILE),
        //   so row order inside each partition file is not guaranteed by the ORDER BY.
        let order = if cfg.nodegroup_hierarchical_order {
            "ng_order, cluster_key, resource_id, sortorder, nodegroup_id, tileid, seq"
        } else {
            "cluster_key, resource_id, nodegroup_id, sortorder, tileid, seq"
        };
        // NB: model_slug is excluded from the output — it is a stage-only routing
        // column, not part of the frozen tile-row schema.
        let cols = "resource_id, descriptor_name, nodegroup_id, tileid, parenttile_id, \
                    sortorder, cluster_key, ng_order, \
                    geo_min_lng, geo_min_lat, geo_max_lng, geo_max_lat, data";
        let slug_lit = sql_lit(slug);
        let rgs = cfg.row_group_size.max(1);
        let codec = compression_clause();
        let count = |sql: &str| -> Result<i64, EmitError> {
            Ok(self.conn.query_row(sql, params![slug], |r| r.get(0))?)
        };
        let tiles = count("SELECT count(*) FROM stage WHERE model_slug = ?")? as usize;
        let resources =
            count("SELECT count(DISTINCT resource_id) FROM stage WHERE model_slug = ?")? as usize;

        // The tile row is the emitter's widest (`data`, with the render cache in
        // it): its sorted write is given as many workers as that width allows
        // (`memory::threads_for_rows`). One extra read of the column to know.
        let tile_rows = crate::memory::wide_rows(
            &self.conn,
            &format!(
                "SELECT count(*), avg(strlen(data) + coalesce(strlen(descriptor_name), 0)) \
                 FROM stage WHERE model_slug = '{slug_lit}'"
            ),
            // five ids as strings, the fixed columns, and the row format's overhead
            320,
        );
        let (out_path, glob, partitions) = if cfg.partition_by_nodegroup {
            let dir = path.with_extension(""); // drop `.parquet` → partition root
            let _ = fs::remove_dir_all(&dir);
            // WRITE_PARTITION_COLUMNS keeps `nodegroup_id` inside each file (a
            // plain `read_parquet(glob)` then still has the column), matching the
            // prior layout; the path also carries it (Hive) for partition prune.
            // A failed attempt leaves partition files behind, and DuckDB refuses to
            // write a partitioned COPY into a non-empty directory: clear it before
            // the 2-thread retry.
            crate::memory::run_with(
                &self.conn,
                "tiles (partitioned)",
                &format!(
                    "COPY (SELECT {cols} FROM stage WHERE model_slug = '{slug_lit}' ORDER BY {order}) \
                     TO '{}' (FORMAT PARQUET, PARTITION_BY (nodegroup_id), \
                              WRITE_PARTITION_COLUMNS true, ROW_GROUP_SIZE {rgs}{codec});",
                    dir.display()
                ),
                &|| {
                    let _ = fs::remove_dir_all(&dir);
                },
            )?;
            let parts =
                count("SELECT count(DISTINCT nodegroup_id) FROM stage WHERE model_slug = ?")?
                    as usize;
            (
                dir.display().to_string(),
                format!("{}/**/*.parquet", dir.display()),
                parts,
            )
        } else {
            if let Some(p) = path.parent() {
                fs::create_dir_all(p)?;
            }
            crate::memory::run_wide(
                &self.conn,
                "tiles",
                &format!(
                    "COPY (SELECT {cols} FROM stage WHERE model_slug = '{slug_lit}' ORDER BY {order}) \
                     TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE {rgs}{codec});",
                    path.display()
                ),
                tile_rows,
            )?;
            (path.display().to_string(), path.display().to_string(), 0)
        };

        // The melted sibling stores share the tiles file's stem so they always track
        // its naming (`tiles_<X>.parquet` → `edges_`/`concepts_`/`ordered_<X>.parquet`),
        // whatever `<X>` is — the caller names the tiles file by graph id, and these
        // follow. Derived from the tiles path once, so there is one source of the stem.
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("tiles"))
            .unwrap_or("");
        let sibling = |kind: &str| path.with_file_name(format!("{kind}{stem}.parquet"));

        // Edge table: one row per (linking tile, target), for the path/multi-hop
        // compiler and reverse lookups. Sorted by (src_node, target_resource) so a
        // forward hop (filter src_node, semijoin target) zone-map prunes, and a
        // node-scoped reverse hop (cited_by, which fixes src_node) prunes on the
        // target range WITHIN that node's band. Always a single file — nodegroup
        // partitioning is the TILES layout axis; edges partition by src_node later.
        let edge_path = sibling("edges");
        if let Some(p) = edge_path.parent() {
            fs::create_dir_all(p)?;
        }
        crate::memory::run(
            &self.conn,
            "edge table",
            &format!(
                "COPY (SELECT src_resource, src_node, src_nodegroup, src_tile, target_resource \
                 FROM edges WHERE model_slug = '{slug_lit}' ORDER BY src_node, target_resource, src_resource, src_tile, src_nodegroup, seq) \
                 TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE {rgs}{codec});",
                edge_path.display()
                ),
            )?;
        let edges = count("SELECT count(*) FROM edges WHERE model_slug = ?")? as usize;

        // Reverse edge index: the SAME edge rows sorted (target_resource, src_node),
        // so a TARGET-anchored access prunes on `target_resource`. The forward file
        // is sorted src-first, so its per-row-group target ranges span the whole
        // domain across the node bands — useless for a reverse probe that does NOT
        // fix src_node (an untyped "who links to T?", or a shared-neighbour self-join
        // "resources sharing a related resource", the v1 "same city" pattern). This
        // sibling makes that one a range read. Named `redges_` (NOT `edges_rev_`) so
        // the forward `edges_*` view glob can't swallow it and double-count.
        //
        // Sort is the ONLY prune lever here: the bundled DuckDB 1.1.x Parquet writer
        // emits no Bloom filters (WRITE_BLOOM_FILTER parses but is a no-op, verified),
        // so a scattered id-probe can't prune by hash — only by this target ordering.
        let edge_rev_path = sibling("redges");
        crate::memory::run(
            &self.conn,
            "reverse edge table",
            &format!(
                "COPY (SELECT src_resource, src_node, src_nodegroup, src_tile, target_resource \
                 FROM edges WHERE model_slug = '{slug_lit}' ORDER BY target_resource, src_node, src_resource, src_tile, src_nodegroup, seq) \
                 TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE {rgs}{codec});",
                edge_rev_path.display()
            ),
        )?;

        // Melted concept store: one row per (tile, concept-node, concept value), sorted
        // (node_id, concept_id) so a node-scoped Concept semijoin zone-map-prunes and the
        // DFS-interval catalog range-joins it for ⊑. Its own axis, joined by resource/tile.
        let concept_path = sibling("concepts");
        crate::memory::run(
            &self.conn,
            "concept store",
            &format!(
                "COPY (SELECT resource_id, tile_id, nodegroup_id, node_id, concept_id \
                 FROM concepts_stage WHERE model_slug = '{slug_lit}' ORDER BY node_id, concept_id, resource_id, tile_id, nodegroup_id, seq) \
                 TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE {rgs}{codec});",
                concept_path.display()
            ),
        )?;
        let concepts = count("SELECT count(*) FROM concepts_stage WHERE model_slug = ?")? as usize;

        // Melted ordered store (FORMAT_VERSION 8): one row per (tile, ordered node, value)
        // with the value's lower and upper bound, sorted (node_id, open_ends, q_lo, q_hi)
        // so a Range predicate prunes instead of scanning the tile row. `q_hi` follows
        // `q_lo` closely for most dated values (and equals it for numbers), so its
        // row-group min/max are near-sorted too and the `q_hi >= lo` half of an overlap
        // test also prunes.
        //
        // `open_ends` (0 closed, 1 open start, 2 open end, 3 both: which bound is NULL)
        // leads the sort so the open rows of a node sit together after its closed ones,
        // in row groups a reader can find by that column's min/max. A NULL has no place
        // in a min/max, and DuckDB does not prune row groups on `IS NULL` by their null
        // counts (measured), so without it one open-ended value costs every query on the
        // field a read of all its `q_lo`. An integer, not a boolean: DuckDB prunes row
        // groups on an integer's min/max but (measured) reads a boolean column to filter.
        let ordered_path = sibling("ordered");
        crate::memory::run(
            &self.conn,
            "ordered store",
            &format!(
                "COPY (SELECT resource_id, tile_id, nodegroup_id, node_id, q_lo, q_hi, approximate, uncertain, \
                 CAST((q_lo IS NULL)::INTEGER + 2 * (q_hi IS NULL)::INTEGER AS TINYINT) AS open_ends \
                 FROM ordered_stage WHERE model_slug = '{slug_lit}' ORDER BY node_id, open_ends, q_lo, q_hi, resource_id, tile_id, nodegroup_id, seq) \
                 TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE {rgs}{codec});",
                ordered_path.display()
            ),
        )?;
        let ordered = count("SELECT count(*) FROM ordered_stage WHERE model_slug = ?")? as usize;

        // Entry table: one row per resource (slug/model/display-name spine),
        // sorted by resource_id so a scattered id-probe prunes to the row groups
        // the ids hit (the only prune available — no Bloom filters). Carries no
        // hydration `data`, so it is small; a consumer lists/counts/backlinks on it.
        let resources_path = sibling("resources");
        // The entry table and the grid carry the render columns: wide rows too.
        let render_width = |table: &str| {
            crate::memory::wide_rows(
                &self.conn,
                &format!(
                    "SELECT count(*), avg(coalesce(strlen(descriptor), 0) + coalesce(strlen(geo_descriptor), 0) \
                     + coalesce(strlen(render_summary), 0) + coalesce(strlen(render_fields), 0)) \
                     FROM {table} WHERE model_slug = '{slug_lit}'"
                ),
                240,
            )
        };
        crate::memory::run_wide(
            &self.conn,
            "entry table",
            &format!(
                "COPY (SELECT resource_id, graph_id, legacyid, descriptor, cluster_key, \
                 geo_descriptor, render_summary, render_fields, descriptor_description \
                 FROM resources_stage WHERE model_slug = '{slug_lit}' ORDER BY resource_id, seq) \
                 TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE {rgs}{codec});",
                resources_path.display()
            ),
            render_width("resources_stage"),
        )?;

        // Grid edge: one row per geo-bearing resource, sorted by the Z-order cell
        // so a `GridBox`'s `cell IN (…)` reads only the overlapping cells' row
        // groups — and the render fields (descriptor, geo_descriptor, render_summary)
        // ride that prune, so a spatial result renders its cards AND pins without a
        // scattered second fetch (geo_descriptor is the representative point).
        let grid_path = sibling("grid");
        crate::memory::run_wide(
            &self.conn,
            "grid",
            &format!(
                "COPY (SELECT cell, resource_id, descriptor, geo_descriptor, render_summary, render_fields \
                 FROM grid_stage WHERE model_slug = '{slug_lit}' ORDER BY cell, resource_id, seq) \
                 TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE {rgs}{codec});",
                grid_path.display()
            ),
            render_width("grid_stage"),
        )?;
        let grid = count("SELECT count(*) FROM grid_stage WHERE model_slug = ?")? as usize;

        // The opt-in text index: postings sorted by term (see `crate::text`). Written
        // whenever the model's index is on — even with zero postings — so a reader can
        // tell "indexed, no text" from "not indexed".
        let text_postings = match &cfg.text {
            Some(text_cfg) => crate::text::write_text_store(
                &self.conn,
                slug,
                graph_id,
                &sibling(ros_madair_format::text::TEXT_FILE_PREFIX.trim_end_matches('_')),
                text_cfg
                    .row_group_size
                    .unwrap_or(ros_madair_format::text::DEFAULT_TEXT_ROW_GROUP_SIZE)
                    .max(1),
            )?,
            None => 0,
        };

        let row_groups: i64 = self
            .conn
            .query_row(
                &format!(
                    "SELECT coalesce(sum(num_row_groups), 0) FROM parquet_file_metadata('{}')",
                    sql_lit(&glob)
                ),
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);

        Ok(ParquetModelSummary {
            slug: slug.to_string(),
            graph_id: graph_id.to_string(),
            path: out_path,
            resources,
            tiles,
            row_groups: row_groups as usize,
            partitions,
            edges,
            concepts,
            ordered,
            grid,
            text_postings,
        })
    }

    /// The distinct `(model_slug, node_id, concept_id)` of the staged concept
    /// store, over every model: what the head's `concepts_*` files will hold, by
    /// the field that holds it. For a tiered head this is after the row and
    /// field cuts, which is what makes it the tier's OWN use of the vocabulary
    /// (`crate::tiervocab`). Call after the appenders are finished.
    pub(crate) fn observed_concepts(&self) -> Result<Vec<(String, String, String)>, EmitError> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT model_slug, node_id, concept_id FROM concepts_stage")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Write `summary.parquet` — the ontology-keyed relationship summary: one row
    /// per (link field, observed target model) over EVERY model's staged edges,
    /// plus one MODEL row (`src_node` NULL) per model this head declares — every
    /// loaded graph the tier does not exclude, whether or not it has resources or
    /// edges here — carrying its root class(es) and its resource count. The model
    /// rows are what lets a reader union a model's classes across layers without
    /// missing a layer that only extends the model.
    /// The schema is documented on [`ros_madair_format::SUMMARY_FILE`].
    ///
    /// Two inputs, joined in one statement:
    /// - the **counts**, from the stage: the edge table left-joined to the staged
    ///   resources for each target's model. They are taken from the same stage the
    ///   edge files are copied from, so the summary describes exactly the edges
    ///   this head carries (after any tier cut) — a field or resource the tier
    ///   withheld contributes nothing. A target that is not a resource of this
    ///   head has no staged row, so its `tgt_graph` is NULL ("not in this layer").
    /// - the **annotations**, from the models: each model's root class(es) and each
    ///   observed link field's `(domain_class, property, range_class)` — read with
    ///   the same functions the query compiler matches property/class references
    ///   against (`ros_madair_handlers::ontology`), so the two agree.
    ///
    /// Representations the reader relies on: a class list is never NULL for a
    /// model/field this head knows (`[]` = unannotated); `tgt_model_class` is NULL
    /// exactly when `tgt_graph` is NULL (external target), and `[]` when the target
    /// IS in this head but its model has no root class. A head with no link edges
    /// gets a valid file with the same schema and only its model rows.
    ///
    /// Deterministic: the row key `(src_graph, src_node, src_nodegroup, tgt_graph)`
    /// is unique and is the sort key (a model row sorts before its model's
    /// relationship rows). Returns the number of rows written.
    fn write_summary(
        &self,
        models: &[crate::input::LoadedModel],
        excluded_models: &std::collections::HashSet<String>,
        path: &Path,
    ) -> Result<usize, EmitError> {
        use ros_madair_handlers::ontology;
        let list = |xs: &[String]| -> String {
            let items = xs
                .iter()
                .map(|x| format!("'{}'", sql_lit(x)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{items}]::VARCHAR[]")
        };
        self.conn
            .execute_batch(
                "CREATE OR REPLACE TEMP TABLE summary_models (
                   model_slug VARCHAR, graph_id VARCHAR, classes VARCHAR[],
                   slug_owner BOOLEAN);
                 CREATE OR REPLACE TEMP TABLE summary_fields (
                   model_slug VARCHAR, node_id VARCHAR, domain_class VARCHAR[],
                   property VARCHAR, properties VARCHAR[], range_class VARCHAR[]);",
            )
            .map_err(|e| format!("duckdb summary schema: {e}"))?;
        // The stage routes rows by slug, so the model of an edge row is the first
        // loaded model with that slug (`slug_owner`) — the same model whose files the
        // rows land in. Every model is listed (by graph id) for the target side.
        let mut seen_slugs = std::collections::HashSet::new();
        let mut seen_graphs = std::collections::HashSet::new();
        let mut inserts = String::new();
        let mut by_slug: HashMap<&str, &StaticGraph> = HashMap::new();
        for m in models {
            // A model the tier excludes wholesale is not declared by this head: no
            // model row, and (having no staged resources) it is never a target model.
            if excluded_models.contains(m.graph.graphid.as_str())
                || !seen_graphs.insert(m.graph.graphid.as_str())
            {
                continue;
            }
            let slug_owner = seen_slugs.insert(m.slug.as_str());
            if slug_owner {
                by_slug.insert(m.slug.as_str(), &m.graph);
            }
            inserts.push_str(&format!(
                "INSERT INTO summary_models VALUES ('{}', '{}', {}, {slug_owner});\n",
                sql_lit(&m.slug),
                sql_lit(&m.graph.graphid),
                list(&ontology::model_classes(&m.graph))
            ));
        }
        // Only the fields that actually carry edges need their annotations read.
        let observed: Vec<(String, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT model_slug, src_node FROM edges ORDER BY 1, 2")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (slug, node_id) in &observed {
            let Some(graph) = by_slug.get(slug.as_str()) else {
                continue;
            };
            let Some(node) = graph.nodes_slice().iter().find(|n| &n.nodeid == node_id) else {
                continue;
            };
            let properties = ontology::link_properties(graph, node);
            inserts.push_str(&format!(
                "INSERT INTO summary_fields VALUES ('{}', '{}', {}, {}, {}, {});\n",
                sql_lit(slug),
                sql_lit(node_id),
                list(&ontology::link_domain_classes(graph, node)),
                match properties.first() {
                    Some(p) => format!("'{}'", sql_lit(p)),
                    None => "NULL".to_string(),
                },
                list(&properties),
                list(&ontology::node_classes(node)),
            ));
        }
        self.conn
            .execute_batch(&inserts)
            .map_err(|e| format!("duckdb summary annotations: {e}"))?;
        // One blocking operator per statement (see `SUMMARY_STEPS`), then the
        // final statement over the small results.
        for (what, sql) in SUMMARY_STEPS {
            crate::memory::run(&self.conn, &format!("relationship summary ({what})"), sql)?;
        }
        crate::memory::run(
            &self.conn,
            "relationship summary",
            &format!(
                "COPY ({SUMMARY_SELECT}) TO '{}' (FORMAT PARQUET);",
                sql_lit(&path.display().to_string())
            ),
        )?;
        let rows: i64 = self.conn.query_row(
            &format!(
                "SELECT count(*) FROM read_parquet('{}')",
                sql_lit(&path.display().to_string())
            ),
            [],
            |r| r.get(0),
        )?;
        Ok(rows as usize)
    }
}

/// The staged steps behind `summary.parquet` (see [`TileStage::write_summary`]),
/// run in order before [`SUMMARY_SELECT`]. Each is a table in the stage database
/// (so its rows are on disk, not in the buffer pool) and each has ONE large
/// blocking operator — a hash join or a hash aggregation — so that operator has
/// the whole memory limit to itself and spills when it needs to.
///
/// That is the point of the staging. Written as one statement, the summary held
/// two hash-join builds (the per-resource model lookup, once per aggregation), a
/// materialised CTE and two hash aggregations of one group per (field, target
/// model, endpoint) AT THE SAME TIME, keyed on four 36-character strings. DuckDB
/// sizes each operator against the limit without regard to the others, so
/// together they overran it: at 1M edges the single statement needed more than
/// 400 MB at 20 threads (and more than 200 MB at 2), which is what failed —
/// intermittently, being that close — under the 512 MB default. Staged, with the
/// field and the target model reduced to small integers, the same summary fits
/// in 100 MB at any thread count.
///
/// * `sum_graph` — a number per model (graph id), in graph-id order, so `min`
///   over the number is `min` over the id.
/// * `sum_tgt` — the model of each staged resource (the first, by id, if a
///   resource id is staged under two).
/// * `sum_field` — a number per link field `(model_slug, src_node, src_nodegroup)`.
/// * `sum_e` — the edge list reduced to `(field, target model, source, target)`:
///   the one join.
/// * `sum_o` / `sum_i` — per (field, target model): the edges, the distinct
///   sources / targets, and the largest fan-out / fan-in. One aggregation over the
///   endpoints each; the fold above it has a handful of groups.
/// * `sum_rc` — resources per model.
const SUMMARY_STEPS: &[(&str, &str)] = &[
    (
        "models",
        "CREATE OR REPLACE TABLE sum_graph AS
         SELECT (row_number() OVER (ORDER BY graph_id))::INTEGER AS gid, graph_id
         FROM (SELECT DISTINCT graph_id FROM resources_stage WHERE graph_id IS NOT NULL);",
    ),
    (
        "resource models",
        "CREATE OR REPLACE TABLE sum_tgt AS
         SELECT r.resource_id, min(g.gid) AS gid
         FROM resources_stage r JOIN sum_graph g ON g.graph_id = r.graph_id
         GROUP BY r.resource_id;",
    ),
    (
        "fields",
        "CREATE OR REPLACE TABLE sum_field AS
         SELECT (row_number() OVER (ORDER BY model_slug, src_node, src_nodegroup))::INTEGER AS fid,
                model_slug, src_node, src_nodegroup
         FROM (SELECT DISTINCT model_slug, src_node, src_nodegroup FROM edges);",
    ),
    (
        "edge models",
        "CREATE OR REPLACE TABLE sum_e AS
         SELECT f.fid, t.gid, e.src_resource, e.target_resource
         FROM edges e
         JOIN sum_field f ON f.model_slug IS NOT DISTINCT FROM e.model_slug
                         AND f.src_node IS NOT DISTINCT FROM e.src_node
                         AND f.src_nodegroup IS NOT DISTINCT FROM e.src_nodegroup
         LEFT JOIN sum_tgt t ON t.resource_id = e.target_resource;",
    ),
    (
        "sources",
        "CREATE OR REPLACE TABLE sum_o AS
         SELECT fid, gid, sum(n)::BIGINT AS edge_count, count(*)::BIGINT AS src_count,
                max(n)::BIGINT AS max_out
         FROM (SELECT fid, gid, src_resource, count(*) AS n FROM sum_e GROUP BY ALL)
         GROUP BY ALL;",
    ),
    (
        "targets",
        "CREATE OR REPLACE TABLE sum_i AS
         SELECT fid, gid, count(*)::BIGINT AS tgt_count, max(n)::BIGINT AS max_in
         FROM (SELECT fid, gid, target_resource, count(*) AS n FROM sum_e GROUP BY ALL)
         GROUP BY ALL;",
    ),
    (
        "resource counts",
        "CREATE OR REPLACE TABLE sum_rc AS
         SELECT graph_id, count(*)::BIGINT AS n
         FROM (SELECT DISTINCT graph_id, resource_id FROM resources_stage
               WHERE resource_id IS NOT NULL)
         GROUP BY graph_id;",
    ),
];

/// The statement behind `summary.parquet`, over the small tables
/// [`SUMMARY_STEPS`] leave and the two annotation tables: one row per (field,
/// target model) with `edge_count`, `src_count` / `tgt_count` and `max_out` /
/// `max_in`, and one row per declared model with its resource count.
const SUMMARY_SELECT: &str = "
WITH o AS (
  SELECT f.model_slug, f.src_node, f.src_nodegroup, g.graph_id AS tgt_graph,
         o.edge_count, o.src_count, o.max_out, o.fid, o.gid
  FROM sum_o o JOIN sum_field f ON f.fid = o.fid
  LEFT JOIN sum_graph g ON g.gid = o.gid
  WHERE f.model_slug IS NOT NULL AND f.src_node IS NOT NULL
)
SELECT * FROM (
SELECT
  coalesce(sm.graph_id, '') AS src_graph,
  coalesce(sm.classes, []::VARCHAR[]) AS src_model_class,
  o.src_node AS src_node,
  o.src_nodegroup AS src_nodegroup,
  coalesce(f.domain_class, []::VARCHAR[]) AS domain_class,
  f.property AS property,
  coalesce(f.properties, []::VARCHAR[]) AS properties,
  coalesce(f.range_class, []::VARCHAR[]) AS range_class,
  o.tgt_graph AS tgt_graph,
  CASE WHEN o.tgt_graph IS NULL THEN NULL
       ELSE coalesce(tm.classes, []::VARCHAR[]) END AS tgt_model_class,
  o.edge_count AS edge_count,
  o.src_count AS src_count,
  i.tgt_count AS tgt_count,
  o.max_out AS max_out,
  i.max_in AS max_in,
  NULL::BIGINT AS resource_count
FROM o
JOIN sum_i i ON i.fid = o.fid AND i.gid IS NOT DISTINCT FROM o.gid
LEFT JOIN summary_models sm ON sm.model_slug = o.model_slug AND sm.slug_owner
LEFT JOIN summary_fields f ON f.model_slug = o.model_slug AND f.node_id = o.src_node
LEFT JOIN summary_models tm ON tm.graph_id = o.tgt_graph
UNION ALL
-- Model rows: every declared model, with zero resources allowed.
SELECT
  m.graph_id, m.classes, NULL::VARCHAR, NULL::VARCHAR, NULL::VARCHAR[], NULL::VARCHAR,
  NULL::VARCHAR[], NULL::VARCHAR[], NULL::VARCHAR, NULL::VARCHAR[],
  NULL::BIGINT, NULL::BIGINT, NULL::BIGINT, NULL::BIGINT, NULL::BIGINT,
  coalesce(rc.n, 0)::BIGINT
FROM summary_models m
LEFT JOIN sum_rc rc ON rc.graph_id = m.graph_id
)
ORDER BY src_graph, src_node NULLS FIRST, src_nodegroup, tgt_graph NULLS LAST";

/// A **tier** — the egress-by-emit cut that makes a default-deny scoped head (the
/// insurer window). The withheld data is physically ABSENT from the emitted
/// artifacts (not filtered at read time), so an over-reach returns empty because
/// the bytes are not there — "safe by construction," and tamper-evident since the
/// manifest's `tier` is inside the signed `snapshot_id`. Two cuts:
///
/// - **field cut** (`exclude_nodegroups`): a tile whose nodegroup is listed is
///   dropped across every per-node store (tiles row, melted concept/ordered, edge
///   table) — e.g. drop `contacts`/`keyholders`, keep the building profile + geo.
///   The per-resource columns (`render_fields`, `render_summary`, the
///   representative point, grid cells, cluster key) read no such tile either.
/// - **row cut** (`include_resources` / `exclude_models`): only the named
///   resources (the insurer's covered book) are emitted; a model listed in
///   `exclude_models` is skipped wholesale. A record that is cut is not a title
///   source for a kept record's link cache.
/// - **link cut** (follows `exclude_models`): a kept link field's values whose
///   target is known to be a record of an excluded model are removed, and a
///   tile left with no value is dropped — see [`crate::tiercut`].
///
/// Both reach the VOCABULARY: `concept_catalog.parquet` and
/// `concept_labels.parquet` hold only the collections the remaining fields
/// declare and the concepts (with ancestors) the tier's own concept store holds
/// under fields that declare none — see [`crate::tiervocab`] for the rule.
///
/// A listed nodegroup is excluded WITH every nodegroup below it, and a
/// descriptor (name, description, map popup, slug, point) rendered from an
/// excluded field is dropped — see [`crate::tiercut`].
///
/// `None` tier = a normal full head. The filter as applied (the excluded
/// nodegroups with their descendants, the excluded models; never
/// `include_resources`) is recorded into [`ros_madair_format::TierManifest`] so
/// the head self-declares its scope: ids only.
#[derive(Debug, Clone, Default)]
pub struct TierFilter {
    /// The tier name (e.g. `"insurer-book"`), surfaced in the manifest + the UI.
    pub name: String,
    /// Nodegroup ids whose tiles are dropped from every store (the field cut).
    pub exclude_nodegroups: std::collections::HashSet<String>,
    /// Graph ids skipped entirely (the model-level row cut).
    pub exclude_models: std::collections::HashSet<String>,
    /// If `Some`, ONLY these resource ids are emitted (the row cut); `None` = all.
    pub include_resources: Option<std::collections::HashSet<String>>,
}

impl TierFilter {
    /// The ROW cut: whether this tier carries `r` — its model is not excluded,
    /// and it is one of the included resources when those are listed.
    fn carries(&self, r: &StaticResource) -> bool {
        !self
            .exclude_models
            .contains(r.resourceinstance.graph_id.as_str())
            && self
                .include_resources
                .as_ref()
                .is_none_or(|inc| inc.contains(&r.resourceinstance.resourceinstanceid))
    }
}

/// Emit tile-row Parquet for every model in `data_dir` into `out_dir`, one
/// `tiles_<slug>.parquet` per model. `config_by_graph` maps a graph id to its
/// [`ClusterConfig`]; graphs without an entry get the default. See
/// [`emit_parquet_with_progress`] for the progress-reporting variant.
pub fn emit_parquet(
    data_dir: &str,
    out_dir: &str,
    base_uri: &str,
    registry: &ExtensionTypeRegistry,
    config_by_graph: &HashMap<String, ClusterConfig>,
) -> Result<Vec<ParquetModelSummary>, EmitError> {
    emit_parquet_with_progress(
        data_dir,
        out_dir,
        base_uri,
        registry,
        config_by_graph,
        None,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
}

/// Like [`emit_parquet`], but reports [`EmitProgress`] through `on_progress`.
///
/// Unlike the sqlite `emit_with_progress` (which holds the whole resource `Vec` in
/// memory and so knows `total`), `emit_parquet` STREAMS resources to stay memory-
/// bounded and never learns the total. It therefore reports `Streaming { done,
/// total: 0 }` every [`PROGRESS_STEP`] resources during the (long) ingest, leaving
/// the caller - which already has its own resource count - to map `done` to a
/// fraction. Then it fires `Phase("writing")` once before the per-model
/// `COPY ... ORDER BY -> parquet` external sort, which is a single opaque DuckDB
/// call with no sub-progress. Returning `Break` from `on_progress` cancels the emit.
#[allow(clippy::too_many_arguments)]
pub fn emit_parquet_with_progress(
    data_dir: &str,
    out_dir: &str,
    base_uri: &str,
    registry: &ExtensionTypeRegistry,
    config_by_graph: &HashMap<String, ClusterConfig>,
    tier: Option<&TierFilter>,
    provenance: Option<&ros_madair_format::ProvenanceManifest>,
    layer: Option<&ros_madair_format::LayerPairing>,
    on_progress: &mut dyn FnMut(crate::EmitProgress) -> std::ops::ControlFlow<()>,
) -> Result<Vec<ParquetModelSummary>, EmitError> {
    emit_parquet_composing(
        data_dir,
        out_dir,
        base_uri,
        registry,
        config_by_graph,
        tier,
        provenance,
        layer,
        ros_madair_format::ComposeMode::Edit,
        on_progress,
    )
}

/// The cardinality-1 nodegroups of `graphs`, as a contributing head declares
/// them (`manifest.compose`): those with no parent nodegroup, and those with
/// one. A nodegroup with no stated cardinality is cardinality-1, as alizarin's
/// `unify_cardinality_one_tiles` reads it. `excluded` (the tier's field cut) is
/// left out: the head holds no tile of those, and their ids are not its to name.
pub fn compose_declaration<'a>(
    mode: ros_madair_format::ComposeMode,
    graphs: impl IntoIterator<Item = &'a StaticGraph>,
    excluded: &std::collections::HashSet<String>,
) -> Option<ros_madair_format::LayerCompose> {
    if mode == ros_madair_format::ComposeMode::Edit {
        return None;
    }
    let mut top = std::collections::BTreeSet::new();
    let mut nested = std::collections::BTreeSet::new();
    for graph in graphs {
        for ng in graph.nodegroups_slice() {
            if ng.cardinality.as_deref() == Some("n") || excluded.contains(&ng.nodegroupid) {
                continue;
            }
            if ng
                .parentnodegroup_id
                .as_deref()
                .is_some_and(|p| !p.is_empty())
            {
                nested.insert(ng.nodegroupid.clone());
            } else {
                top.insert(ng.nodegroupid.clone());
            }
        }
    }
    Some(ros_madair_format::LayerCompose {
        mode,
        single_nodegroups: top.into_iter().collect(),
        single_nested_nodegroups: nested.into_iter().collect(),
    })
}

/// [`emit_parquet_with_progress`] for a head that declares how it composes
/// when stacked (`manifest.compose`, CLI `--compose`). `Edit` writes nothing
/// and is exactly [`emit_parquet_with_progress`]; `Contribute` records the mode
/// and the emitted models' cardinality-1 nodegroups ([`compose_declaration`]).
/// The data files do not depend on the mode.
#[allow(clippy::too_many_arguments)]
pub fn emit_parquet_composing(
    data_dir: &str,
    out_dir: &str,
    base_uri: &str,
    registry: &ExtensionTypeRegistry,
    config_by_graph: &HashMap<String, ClusterConfig>,
    tier: Option<&TierFilter>,
    provenance: Option<&ros_madair_format::ProvenanceManifest>,
    layer: Option<&ros_madair_format::LayerPairing>,
    compose: ros_madair_format::ComposeMode,
    on_progress: &mut dyn FnMut(crate::EmitProgress) -> std::ops::ControlFlow<()>,
) -> Result<Vec<ParquetModelSummary>, EmitError> {
    let out = Path::new(out_dir);
    fs::create_dir_all(out)?;
    // The manifest is what makes a directory a head, and it is written LAST. A
    // manifest left by an earlier emit into the same directory is removed FIRST,
    // so an emit that fails (or is killed) part-way never leaves a directory whose
    // manifest describes — and, with an `attestations.json` still beside it, could
    // verify — files this run has started to replace. No manifest: not a head.
    for stale in ["manifest.json", MANIFEST_TMP] {
        match fs::remove_file(out.join(stale)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot remove the previous {stale}: {e}").into()),
        }
    }
    let scratch = crate::memory::StageSettings::from_env().scratch(&out.join(".rmstage"));
    let result = emit_parquet_staged(
        data_dir,
        out,
        &scratch,
        base_uri,
        registry,
        config_by_graph,
        tier,
        provenance,
        layer,
        compose,
        on_progress,
    );
    // The stage (closed by now: it is a local of the call above) is scratch
    // whether the emit succeeded or not — a failed emit must not leave a
    // corpus-sized `stage.duckdb` in the output directory.
    let _ = fs::remove_dir_all(&scratch);
    result.map_err(|e| crate::memory::explain(e, "stage (ingest)", &scratch))
}

/// The manifest is written here and renamed into place, so a reader never sees
/// a partly written `manifest.json`.
const MANIFEST_TMP: &str = "manifest.json.tmp";

/// Refuse a node whose config its datatype's handler refuses, in the models
/// and fields the head carries. Such a node's values would be given no index
/// key, so the field would be in the head and silently unqueryable.
fn check_node_configs(
    models: &[crate::input::LoadedModel],
    tier: Option<&TierFilter>,
    registry: &ExtensionTypeRegistry,
) -> Result<(), EmitError> {
    for m in models {
        if tier.is_some_and(|t| t.exclude_models.contains(&m.graph.graphid)) {
            continue;
        }
        for n in m.graph.nodes_slice() {
            let cut = tier.is_some_and(|t| {
                n.nodegroup_id
                    .as_deref()
                    .is_some_and(|ng| t.exclude_nodegroups.contains(ng))
            });
            if cut {
                continue;
            }
            let config = node_config_value(n).unwrap_or(serde_json::Value::Null);
            if let Err(reason) = registry.check_node_config(&n.datatype, None, &config) {
                return Err(format!(
                    "model {}: node {} ({}): its {} config is refused: {reason}",
                    m.graph.graphid,
                    n.alias.as_deref().unwrap_or("(no alias)"),
                    n.nodeid,
                    n.datatype,
                )
                .into());
            }
        }
    }
    Ok(())
}

/// Refuse a tiered emit that would carry, inside a string, what the tier cuts.
/// The tier's cuts work on fields, records and link values; they do not look
/// inside text. Two cases:
///
/// - **A `linked-text` field under a tier that leaves records out** (excluded
///   models, or a list of included records). Its text names its targets,
///   `[[model/key|label]]`, so a kept text could name a record the tier
///   leaves out. Cut the field's nodegroup, or emit the model untiered.
/// - **linked-text's rendered text STORED** (its Derive function declared in
///   `stored` mode into an ordinary `string` node). Rendered text holds copies
///   of the values it embeds, which may be of fields the tier cuts. In
///   `on_render` mode, the mode alizarin's own model rows declare and the only
///   one a transient `@` node takes, nothing is stored.
fn check_linked_text_under_tier(
    models: &[crate::input::LoadedModel],
    tier: Option<&TierFilter>,
) -> Result<(), EmitError> {
    let Some(tier) = tier else {
        return Ok(());
    };
    let leaves_records_out = !tier.exclude_models.is_empty() || tier.include_resources.is_some();
    for m in models {
        if tier.exclude_models.contains(&m.graph.graphid) {
            continue;
        }
        if leaves_records_out {
            let kept = m.graph.nodes_slice().iter().find(|n| {
                n.datatype == ros_madair_handlers::LINKED_TEXT_DATATYPE
                    && !n
                        .nodegroup_id
                        .as_deref()
                        .is_some_and(|ng| tier.exclude_nodegroups.contains(ng))
            });
            if let Some(n) = kept {
                return Err(format!(
                    "model {}: field {} is linked-text, whose text names the records it links \
                     to, and tier '{}' leaves records out: a kept text could name one of them, \
                     and the tier does not cut inside text. Exclude the field's nodegroup ({}), \
                     or emit this model untiered",
                    m.graph.graphid,
                    n.alias.as_deref().unwrap_or(&n.nodeid),
                    tier.name,
                    n.nodegroup_id.as_deref().unwrap_or("none"),
                )
                .into());
            }
        }
        for f in m.graph.functions_x_graphs.iter().flatten() {
            if f.config["provider"] == "linked-text" && f.config["mode"] == "stored" {
                return Err(format!(
                    "model {}: its linked-text function ({}) is declared in stored mode, so its \
                     rendered text holds the ids and values it mentions inside a string, where \
                     tier '{}' cannot cut them. Declare it on_render, or emit this model untiered",
                    m.graph.graphid, f.id, tier.name
                )
                .into());
            }
        }
    }
    Ok(())
}

/// [`emit_parquet_composing`] proper, staging in `scratch`.
#[allow(clippy::too_many_arguments)]
fn emit_parquet_staged(
    data_dir: &str,
    out: &Path,
    scratch: &Path,
    base_uri: &str,
    registry: &ExtensionTypeRegistry,
    config_by_graph: &HashMap<String, ClusterConfig>,
    tier: Option<&TierFilter>,
    provenance: Option<&ros_madair_format::ProvenanceManifest>,
    layer: Option<&ros_madair_format::LayerPairing>,
    compose: ros_madair_format::ComposeMode,
    on_progress: &mut dyn FnMut(crate::EmitProgress) -> std::ops::ControlFlow<()>,
) -> Result<Vec<ParquetModelSummary>, EmitError> {
    let empty_ngs = std::collections::HashSet::new();
    let data_dir = Path::new(data_dir);

    // Build the canonical RDM cache from the collections emit already loads, and
    // project it into (a) the value→concept resolution used for the tile
    // `concept_ids` column and (b) the DFS-ordered concept catalog Parquet that a
    // DuckDB `DescendantOrSelfOf` range-joins.
    let collections = crate::closure::load_collections(data_dir, base_uri)?;
    let mut cache = RdmCache::new();
    cache.add_from_skos_collections(&collections);
    let (catalog_rows, mut value_to_concept) = build_concept_catalog(&cache);
    // What an overlay restates of the layers below it (`restate.json`): value
    // ids of a vocabulary this data directory does not carry, and entry-row
    // columns. The data directory's own vocabulary wins over a restated id.
    let restate = crate::restate::load(data_dir)?;
    for (value_id, concept_id) in &restate.value_concepts {
        value_to_concept
            .entry(value_id.clone())
            .or_insert_with(|| concept_id.clone());
    }
    let collection_labels = crate::closure::collection_labels(&collections);
    // The vocabulary files. An untiered head carries the whole catalogue and it
    // is written here, as it always was. A TIERED head carries only the
    // vocabulary its remaining fields use (`crate::tiervocab`), which is known
    // once the tier's own concept store is staged — so its rows are held until
    // after the ingest below.
    let mut tier_catalog: Option<Vec<ConceptCatalogRow>> = None;
    if tier.is_some() {
        // A catalogue left in `out` by an earlier emit must not survive into a
        // tiered head whose own cut keeps nothing.
        for stale in [
            "concept_catalog.parquet",
            ros_madair_format::CONCEPT_LABELS_FILE,
        ] {
            let _ = fs::remove_file(out.join(stale));
        }
        tier_catalog = Some(catalog_rows);
    } else {
        write_vocabulary(&cache, catalog_rows, &collection_labels, out)?;
    }

    let models = crate::input::load_graphs(data_dir)?;
    // The tier as APPLIED from here on: its listed nodegroups plus every
    // nodegroup below one (`crate::tiercut`). This is what cuts every store and
    // what the manifest records.
    let applied_tier = tier.map(|t| crate::tiercut::with_descendants(t, &models));
    let tier = applied_tier.as_ref();
    // The field cut: nodegroups whose tiles are dropped from every per-node store.
    // Empty when untiered, so `append_resource`'s membership check is a cheap no-op.
    let exclude_ngs = tier.map(|t| &t.exclude_nodegroups).unwrap_or(&empty_ngs);
    check_node_configs(&models, tier, registry)?;
    check_linked_text_under_tier(&models, tier)?;
    // The descriptors each model's resources lose to the field cut (all-false
    // when untiered, and for a model whose templates draw on kept fields only).
    let descriptor_cuts: Vec<crate::tiercut::DescriptorCut> = models
        .iter()
        .map(|m| crate::tiercut::DescriptorCut::of(&m.graph, exclude_ngs, registry))
        .collect();
    let by_graph: HashMap<&str, usize> = models
        .iter()
        .enumerate()
        .map(|(i, m)| (m.graph.graphid.as_str(), i))
        .collect();
    // The LINK cut (`crate::tiercut`, "Links into an excluded model"): what each
    // model's link fields are under the tier, and — read here, before anything is
    // written — which records of the input belong to a model the tier excludes.
    // One extra pass over the business data, only for a tier that excludes a
    // model.
    let link_models: Vec<crate::tiercut::ModelLinkCut> = models
        .iter()
        .map(|m| match tier {
            Some(t) => crate::tiercut::ModelLinkCut::of(&m.graph, t, registry),
            None => Default::default(),
        })
        .collect();
    // The nodegroups the head neither lists nor numbers: the field cut, plus
    // those the link cut leaves with no field (`ModelLinkCut::emptied_nodegroups`).
    let unlisted_ngs: std::collections::HashSet<String> = exclude_ngs
        .iter()
        .chain(link_models.iter().flat_map(|m| m.emptied_nodegroups.iter()))
        .cloned()
        .collect();
    let mut link_cut = crate::tiercut::LinkCut::default();
    if let Some(t) = tier.filter(|t| !t.exclude_models.is_empty()) {
        for path in crate::input::business_data_files(data_dir)? {
            let file = fs::File::open(&path)?;
            let _ = alizarin_core::stream_business_data_resources(file, |_offset, bytes| {
                if let Ok(r) = alizarin_core::parse_business_data_resource_bytes(bytes) {
                    link_cut.observe(
                        t,
                        &r.resourceinstance.graph_id,
                        &r.resourceinstance.resourceinstanceid,
                    );
                }
                Ok(())
            });
        }
    }

    // Per-model config + nodegroup DFS intervals, computed once. A graph with no
    // explicit config gets the default; `ROS_MADAIR_EMIT_PARTITION_BY_NODEGROUP`
    // (CLI `--partition-by-nodegroup`) flips the default's partition flag so a large
    // emit splits each model into per-nodegroup files — each COPY sort is then one
    // nodegroup, not the whole model. An explicit per-graph config (library API)
    // still wins.
    let partition_default = matches!(
        std::env::var("ROS_MADAIR_EMIT_PARTITION_BY_NODEGROUP")
            .unwrap_or_default()
            .trim(),
        "1" | "true" | "on" | "yes"
    );
    let default_cfg = ClusterConfig {
        partition_by_nodegroup: partition_default,
        // Domain supplies the promoted render-field aliases via env (comma-list) — RM names none.
        // A responder sets ROS_MADAIR_RENDER_FIELDS=service_roles,capacity,height_m,cluster_type;
        // a dictionary sets its own. A graph lacking an alias simply skips it (build_render_fields).
        render_fields: std::env::var("ROS_MADAIR_RENDER_FIELDS")
            .ok()
            .map(|s| {
                s.split(',')
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        // The opt-in text index (CLI `--text-index` / `--text-fields` /
        // `--text-all-strings`, via env like the levers above). `None` = no index.
        text: crate::TextIndexConfig::from_env(),
        ..Default::default()
    };

    let cfgs: Vec<ClusterConfig> = models
        .iter()
        .map(|m| {
            config_by_graph
                .get(&m.graph.graphid)
                .cloned()
                .unwrap_or_else(|| default_cfg.clone())
        })
        .collect();
    for (m, cfg) in models.iter().zip(&cfgs) {
        if let Some(text_cfg) = &cfg.text {
            text_cfg.validate(&m.graph)?;
        }
    }
    // Over the nodegroups the head carries: a tiered head numbers (and lists, in
    // the interval sidecar) only what remains, so neither the ids nor the count
    // of the excluded nodegroups can be read from it.
    let ng_intervals: Vec<HashMap<String, (i64, i64)>> = models
        .iter()
        .map(|m| {
            if unlisted_ngs.is_empty() {
                return nodegroup_dfs_intervals(m.graph.nodegroups_slice());
            }
            let remaining: Vec<StaticNodegroup> = m
                .graph
                .nodegroups_slice()
                .iter()
                .filter(|ng| !unlisted_ngs.contains(ng.nodegroupid.as_str()))
                .cloned()
                .collect();
            nodegroup_dfs_intervals(&remaining)
        })
        .collect();

    // STREAM: one shared file-backed stage; parse each business-data file and
    // append its resources' tiles, never accumulating resources or rows. `emit`'s
    // model routing tags each row with `model_slug`.
    let stage = TileStage::new(scratch)?;
    let mut appenders = StageAppenders::new(&stage)?;
    appenders.restated = restate.entries;
    let mut nonempty = vec![false; models.len()];
    // Progress: tick every PROGRESS_STEP resources through the (long) ingest. total
    // is unknown while streaming, so report `done` with total:0; the caller maps it
    // to a fraction against the count it already has. A Break cancels the emit.
    const PROGRESS_STEP: usize = 2000;
    let mut done: usize = 0;
    let mut cancelled = false;

    // Render-summary `__cache` embedding is ON by default (one-fetch hydrate), but
    // can be disabled — it inflates tile `data` ~49% (each linked resource's title +
    // descriptors), which a consumer that composes its own render path does not want,
    // and which tips a very large sorted COPY over the memory cap. Disable with the
    // CLI `--no-render-cache` (which sets this env) or `ROS_MADAIR_EMIT_RENDER_CACHE=0`.
    let render_cache = !matches!(
        std::env::var("ROS_MADAIR_EMIT_RENDER_CACHE")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "0" | "false" | "off" | "no"
    );

    // PASS 1 (render-summary prerequisite): a lightweight registry of resource
    // SUMMARIES (id → descriptors) over ALL business data, so pass 2's
    // `populate_caches` can resolve a linked target's title without holding every
    // full resource in memory. Summaries only — memory-bounded even at 763k.
    // Skipped entirely when the cache is off.
    let mut summary_registry = StaticResourceRegistry::new();
    if render_cache {
        for path in crate::input::business_data_files(data_dir)? {
            let file = fs::File::open(&path)?;
            let _ = alizarin_core::stream_business_data_resources(file, |_offset, bytes| {
                if let Ok(mut r) = alizarin_core::parse_business_data_resource_bytes(bytes) {
                    // The tier's ROW cut applies here too: a record the tier does
                    // not carry is not a title source, so a kept link to it
                    // resolves to nothing in `__cache` / `render_summary`. (A
                    // link to a record of an EXCLUDED MODEL is cut altogether,
                    // below; the id of a record dropped by `include_resources`
                    // stays, as the kept field's value.)
                    if tier.is_some_and(|t| !t.carries(&r)) {
                        return Ok(());
                    }
                    // …and the FIELD cut: a title rendered from an excluded field
                    // is not a title source either.
                    match by_graph.get(r.resourceinstance.graph_id.as_str()) {
                        Some(&gi) => {
                            descriptor_cuts[gi].apply(&mut r);
                            // …and the LINK cut: a title rendered from a link
                            // into an excluded model is not one either.
                            if let Some(t) = tier {
                                link_cut.apply(
                                    &link_models[gi],
                                    &mut r,
                                    &models[gi].graph,
                                    t,
                                    registry,
                                );
                            }
                        }
                        // A record whose model was not loaded cannot be judged
                        // against the tier at all (is its model excluded? does
                        // its title draw on an excluded field?), so in a TIERED
                        // emit it is not a title source. Untiered: as before.
                        None if tier.is_some() => return Ok(()),
                        None => {}
                    }
                    summary_registry.insert_summary(r.to_summary());
                }
                Ok(())
            });
        }
    }

    // STREAM the business-data too: element-by-element, never a whole-file parse.
    // Téarma ships as ONE ~486 MB business_data JSON; `fs::read` + whole-file
    // `parse_business_data_bytes` balloons to multiple GB and OOMs on-device (the
    // tile-WRITE side was already disk-spill-bounded; the READ side was not).
    // `stream_business_data_resources` walks the `resources` array and hands us one
    // element's bytes at a time, so peak memory stays bounded to a single resource
    // plus the disk-spilling DuckDB stage.
    for path in crate::input::business_data_files(data_dir)? {
        if cancelled {
            break;
        }
        let file = fs::File::open(&path)?;
        // Preserve the whole-parse semantics: a *parse* error skips the file
        // (below), but an *append* error is FATAL — capture it out-of-band and
        // re-raise, rather than letting the file-skip swallow it.
        let mut append_err: Option<EmitError> = None;
        let stream_res = alizarin_core::stream_business_data_resources(file, |_offset, bytes| {
            let mut r = alizarin_core::parse_business_data_resource_bytes(bytes)?;
            // Tier ROW CUT: a resource the insurer book does not cover, or a model the
            // tier excludes wholesale, is skipped here — its rows never reach any store,
            // so the scoped head cannot name it (default-deny by absence, not by filter).
            if tier.is_some_and(|t| !t.carries(&r)) {
                return Ok(());
            }
            if let Some(&gi) = by_graph.get(r.resourceinstance.graph_id.as_str()) {
                // A descriptor rendered from an excluded field is dropped before
                // anything reads it (entry table, tile rows, grid, text index,
                // cluster key) — see `crate::tiercut`.
                descriptor_cuts[gi].apply(&mut r);
                // The link cut: values of a kept link field whose target is a
                // record of an excluded model are removed from the record before
                // any store is written from it (tile `data`, edges, the cache, the
                // render columns, the text index, the relationship summary).
                if let Some(t) = tier {
                    link_cut.apply(&link_models[gi], &mut r, &models[gi].graph, t, registry);
                }
                // PASS 2: fill `r.cache` (__cache) with each linked target's title +
                // descriptors from the pass-1 summary registry. enrich/recompute are
                // OFF — we only want the cache (hydrate re-derives descriptors from
                // the tiles), so the sole `data` change is the added `__cache` key on
                // resources that carry links. Best-effort — a dangling ref just leaves
                // its entry unresolved, never fails the emit. Skipped when the cache
                // is off (then no `__cache` key is embedded at all).
                if render_cache {
                    let _ = summary_registry.populate_caches(
                        std::slice::from_mut(&mut r),
                        &models[gi].graph,
                        false,
                        false,
                        false,
                    );
                }
                if let Err(e) = append_resource(
                    &mut appenders,
                    &models[gi].slug,
                    &r,
                    &models[gi].graph,
                    &cfgs[gi],
                    registry,
                    &value_to_concept,
                    &ng_intervals[gi],
                    exclude_ngs,
                ) {
                    append_err = Some(e);
                    return Err(alizarin_core::loader::LoaderError::Other(
                        "append failed".into(),
                    ));
                }
                nonempty[gi] = true;
                done += 1;
                if done.is_multiple_of(PROGRESS_STEP)
                    && on_progress(crate::EmitProgress::Streaming { done, total: 0 }).is_break()
                {
                    cancelled = true;
                    return Err(alizarin_core::loader::LoaderError::Other(
                        "emit cancelled".into(),
                    ));
                }
            }
            Ok(())
        });
        if let Some(e) = append_err {
            return Err(e);
        }
        if let Err(e) = stream_res {
            if cancelled {
                return Err("emit cancelled".into());
            }
            eprintln!("skipping {} ({e})", path.display());
            continue;
        }
    }
    // Commit the last partial batch before the stage is read by `write_model`.
    let date_coverage = appenders.finish()?;
    // Always said, on stderr, when a dated value was left out of the ordered store:
    // an emit that quietly drops a tenth of a field's dates is the failure this is for.
    for c in date_coverage.iter().filter(|c| c.unindexed > 0) {
        let alias = models
            .iter()
            .find(|m| m.graph.graphid == c.graph_id)
            .and_then(|m| m.graph.get_node_by_id(&c.node_id))
            .and_then(|n| n.alias.clone())
            .unwrap_or_else(|| c.node_id.clone());
        eprintln!(
            "ros-madair-emit: {} of {} {} values of '{alias}' (graph {}) are not in the ordered \
             store: {} (e.g. {})",
            c.unindexed,
            c.values,
            c.datatype,
            c.graph_id,
            ros_madair_handlers::unreadable_dates_why(&c.datatype),
            c.examples
                .iter()
                .map(|e| format!("{e:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    // The tier's vocabulary cut: declared collections of the remaining fields,
    // plus what the staged concept store (already past the row and field cuts)
    // holds under fields that declare no collection. DFS numbers are not
    // reassigned.
    if let (Some(t), Some(rows)) = (tier, tier_catalog.take()) {
        let declared = crate::tiervocab::declared_collections(&models, t);
        let staged = stage.observed_concepts()?;
        let open = crate::tiervocab::open_observations(&models, &staged, &|c| {
            cache.get_collection(c).is_some()
        });
        let rows = crate::tiervocab::cut_catalog(rows, &cache, &declared, &open);
        write_vocabulary(&cache, rows, &collection_labels, out)?;
    }
    // Land the ingest bar on the true resource count before the write phase.
    let _ = on_progress(crate::EmitProgress::Streaming { done, total: 0 });

    let mut summaries = Vec::new();
    // The per-model `COPY ... ORDER BY -> parquet` external sort is one opaque DuckDB
    // call with no sub-progress; report it as a single phase so the UI shows activity
    // ("writing") rather than a frozen bar for the duration of the sort.
    let _ = on_progress(crate::EmitProgress::Phase("writing"));
    for (i, m) in models.iter().enumerate() {
        if !nonempty[i] {
            continue;
        }
        // Name the tile file (and its melted siblings, which derive their stem from
        // it) by GRAPH ID, not the slug: graph id is the stable key consumers index on
        // (the manifest's `model_for_graph`, and the docs' `tiles_<graphid>.parquet`),
        // and it cannot collide the way two same-named graphs' slugs would. Verbatim
        // (hyphens kept) so it matches the graph id everywhere else.
        let path = out.join(format!("tiles_{}.parquet", m.graph.graphid));
        write_ng_sidecar(&ng_intervals[i], &cfgs[i], &path)?;
        if let Some(text_cfg) = &cfgs[i].text {
            crate::text::stage_indexed_fields(
                &stage.conn,
                &m.slug,
                &m.graph,
                text_cfg,
                exclude_ngs,
            )?;
        }
        summaries.push(stage.write_model(&m.slug, &m.graph.graphid, &cfgs[i], &path)?);
    }
    // The relationship summary (FORMAT_VERSION 7): one small file per head, over
    // every model's staged edges — written even when there are none (zero rows), so
    // a reader can tell "no relationships" from "no summary". It is a `*.parquet` in
    // `out`, so `hash_parquet_artifacts` below lists it in the manifest and the
    // snapshot id (and therefore the signature) covers it like every other file.
    let summary_started = std::time::Instant::now();
    let no_excluded_models = std::collections::HashSet::new();
    let summary_rows = stage.write_summary(
        &models,
        tier.map(|t| &t.exclude_models)
            .unwrap_or(&no_excluded_models),
        &out.join(ros_madair_format::SUMMARY_FILE),
    )?;
    if std::env::var_os("ROS_MADAIR_EMIT_TIMINGS").is_some() {
        eprintln!(
            "ros-madair-emit: summary.parquet: {summary_rows} rows in {:.3}s",
            summary_started.elapsed().as_secs_f64()
        );
    }
    // What a remembered layer says of its own facts (`memory_facts.parquet`):
    // written only when the data directory carries the input, from the tiles
    // still staged, and the retracted facts it lists as history: as given,
    // or under a tier those the tier lets through (model, field group, link
    // cut). A `*.parquet` in `out`, so the manifest below lists it.
    let tier_keeps_retracted = |graph_id: &str,
                                nodegroup_id: &str,
                                data: &serde_json::Map<String, serde_json::Value>|
     -> bool {
        let Some(t) = tier else {
            return true;
        };
        let Some(&gi) = by_graph.get(graph_id) else {
            // A model this input does not carry cannot be judged against the tier.
            return false;
        };
        !t.exclude_models.contains(graph_id)
            && !exclude_ngs.contains(nodegroup_id)
            && !link_cut.cuts(&link_models[gi], data, &models[gi].graph, registry)
    };
    crate::facts::emit_step(
        &stage.conn,
        data_dir,
        out,
        tier.is_some().then_some(
            &tier_keeps_retracted
                as &dyn Fn(&str, &str, &serde_json::Map<String, serde_json::Value>) -> bool,
        ),
    )?;
    // Close the stage before the caller removes its directory.
    drop(stage);
    let _ = fs::remove_dir_all(scratch);

    // The optional term vectors (`terms_vectors.parquet`): one per string this
    // head carries, derived from the vocabulary files written above and the
    // tier's remaining fields. Written only when a model is configured; a
    // `*.parquet` in `out`, so the manifest below lists it.
    crate::vectors::emit_step(out, &models, tier)?;

    // Self-describing manifest (A6/I6/P17) — retires the JS-hand-crafted one for
    // the on-device path. Same derivation as the sqlite head: a real snapshot_id
    // over the content-file hashes plus the manifest itself, the ACTUAL handler
    // set (so the query side rebuilds exactly what was indexed, not a guessed
    // default), and the models. `models`/`artifacts` are unused by the duck read
    // path, but `artifacts` is what the id is computed over and a sync client
    // reads, so it is populated, not stubbed.
    let manifest_models = summaries
        .iter()
        .map(|s| ros_madair_format::ModelManifest {
            slug: s.slug.clone(),
            graph_id: s.graph_id.clone(),
            spine_table: format!("tiles_{}", s.slug.replace('-', "_")),
            resource_count: s.resources,
        })
        .collect();
    let artifacts = crate::manifest::hash_parquet_artifacts(out)?;
    let mut manifest = ros_madair_format::Manifest {
        snapshot_id: String::new(),
        format_version: ros_madair_format::FORMAT_VERSION,
        base_uri: base_uri.to_string(),
        // Self-declare the tier so the head carries its own scope (and the signed
        // snapshot_id covers it → the exclusions can't be edited back in without
        // breaking the signature). Sorted, for a deterministic manifest/id.
        tier: tier.map(|t| {
            let mut exclude_nodegroups: Vec<String> =
                t.exclude_nodegroups.iter().cloned().collect();
            exclude_nodegroups.sort();
            let mut exclude_models: Vec<String> = t.exclude_models.iter().cloned().collect();
            exclude_models.sort();
            ros_madair_format::TierManifest {
                name: t.name.clone(),
                exclude_nodegroups,
                // Links into the excluded models were cut where the target's
                // model was known (`crate::tiercut`). Not set for a tier that
                // excludes no model, whose bytes this rule does not touch.
                links_cut: !exclude_models.is_empty(),
                exclude_models,
            }
        }),
        // Owner-declared provenance (presentation/policy, not crypto identity).
        // Cloned straight through — caller-provided, so the manifest stays
        // reproducible; absent → None → skipped in serialization → no id change.
        provenance: provenance.cloned(),
        // Split-layers pairing (open/closed). Same discipline as provenance:
        // caller-declared, cloned through, absent → None → skipped → no id change.
        // Covered by the signed snapshot_id, so a closed layer can't lie about its
        // existence level or grants.
        layer: layer.cloned(),
        // The handlers the head was emitted with; the datetime ones only where a
        // node the head carries is of their datatype (so no other head's manifest
        // changes, and a tier names no handler for a field or model it excludes).
        handlers: ros_madair_handlers::describe_registry_in_use(registry, &|datatype| {
            models.iter().any(|m| {
                !tier.is_some_and(|t| t.exclude_models.contains(&m.graph.graphid))
                    && m.graph.nodes_slice().iter().any(|n| {
                        n.datatype == datatype
                            && !tier.is_some_and(|t| {
                                n.nodegroup_id
                                    .as_deref()
                                    .is_some_and(|ng| t.exclude_nodegroups.contains(ng))
                            })
                    })
            })
        }),
        models: manifest_models,
        artifacts,
        budgets: ros_madair_format::Budgets {
            max_result_rows: 1000,
            max_group_count: 500,
        },
        date_coverage,
        // How this head composes when stacked. `Edit` → None → skipped → no id
        // change; a contributing head names its cardinality-1 nodegroups, minus
        // the tier's field cut.
        compose: compose_declaration(compose, models.iter().map(|m| &m.graph), &unlisted_ngs),
    };
    manifest.snapshot_id = ros_madair_format::snapshot_id(
        &manifest.artifacts,
        &ros_madair_format::manifest_digest_bytes(&manifest)?,
    );
    let tmp = out.join(MANIFEST_TMP);
    fs::write(&tmp, serde_json::to_vec_pretty(&manifest)?)?;
    fs::rename(&tmp, out.join("manifest.json"))?;

    Ok(summaries)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The Arches `to_json()` reference shape (what business-data bundles carry):
    // the concept id is a top-level `list_item_id`, labels are plain prefLabels.
    // Normalization must reduce it to the bare id so the canonical reference index
    // keys on it (and melts the reference into the concept store). Then verify the
    // registry path actually extracts that key — the end-to-end contract.
    #[test]
    fn reference_to_json_shape_normalizes_and_indexes() {
        const ITEM: &str = "388293d0-bb7d-5468-91e5-9baa4088b7de";
        let display = serde_json::json!([{
            "list_id": "2730d609-3a8d-49dc-bf51-6ac34e80294a",
            "list_item_id": ITEM,
            "labels": [{ "value": "Listed Building Grade II", "language_id": "en", "valuetype_id": "prefLabel" }]
        }]);
        let normalized = normalize_reference_value(&display);
        assert_eq!(normalized, serde_json::json!([ITEM]));

        let registry = ros_madair_handlers::default_registry();
        let config =
            serde_json::json!({ "controlledList": "2730d609-3a8d-49dc-bf51-6ac34e80294a" });
        let spec = datatype_index_spec("reference", &normalized, Some(&config), Some(&registry));
        assert!(
            matches!(spec.class, IndexClass::ConceptHierarchical { .. }),
            "got {:?}",
            spec.class
        );
        assert_eq!(
            spec.keys,
            vec![ITEM.to_string()],
            "reference must melt on list_item_id"
        );
    }

    // An already-canonical value (bare uuid / {uuid} marker) is untouched.
    #[test]
    fn render_display_value_resolves_labels_numbers_and_lists() {
        use serde_json::json;
        // ordered number passes through (e.g. height_m)
        assert_eq!(render_display_value(&json!(9)), Some(json!(9)));
        // concept/reference wrapper → its inline label (e.g. cluster_type → "Residential")
        let concept = json!({ "list_item_id": "abc", "labels": [{ "value": "Residential", "language": "en" }], "uri": "x" });
        assert_eq!(render_display_value(&concept), Some(json!("Residential")));
        // concept-LIST → labels joined (e.g. service_roles)
        let list = json!([
            { "labels": [{ "value": "Shelter" }] },
            { "labels": [{ "value": "Muster point" }] }
        ]);
        assert_eq!(
            render_display_value(&list),
            Some(json!("Shelter, Muster point"))
        );
        // plain string passes through; null drops
        assert_eq!(
            render_display_value(&json!("Non-listed")),
            Some(json!("Non-listed"))
        );
        assert_eq!(render_display_value(&serde_json::Value::Null), None);
    }

    #[test]
    fn normalize_reference_value_is_a_noop_on_canonical_shapes() {
        let bare = serde_json::json!(["388293d0-bb7d-5468-91e5-9baa4088b7de"]);
        assert_eq!(normalize_reference_value(&bare), bare);
        let marker = serde_json::json!([{ "uuid": "388293d0-bb7d-5468-91e5-9baa4088b7de" }]);
        assert_eq!(normalize_reference_value(&marker), marker);
    }

    fn ng(id: &str, parent: Option<&str>) -> StaticNodegroup {
        StaticNodegroup {
            nodegroupid: id.to_string(),
            cardinality: Some("1".to_string()),
            parentnodegroup_id: parent.map(String::from),
            legacygroupid: None,
            grouping_node_id: None,
            sourcebranch_graph_id: None,
        }
    }

    /// The defining property of the DFS-interval labels: a nodegroup is in X's
    /// subtree IFF its `pre` lies in `[pre_X, submax_X]`. This is exactly what
    /// makes "X and its children" a single contiguous range once tiles are sorted
    /// by `pre`. Tree:  A -> {B -> {D, E}, C}   and a separate root F.
    #[test]
    fn dfs_intervals_make_a_subtree_a_contiguous_range() {
        let ngs = vec![
            ng("A", None),
            ng("B", Some("A")),
            ng("C", Some("A")),
            ng("D", Some("B")),
            ng("E", Some("B")),
            ng("F", None),
        ];
        let iv = nodegroup_dfs_intervals(&ngs);

        // A's subtree is {A,B,C,D,E}; F is outside it.
        let (pre_a, submax_a) = iv["A"];
        let in_a = |n: &str| {
            let (p, _) = iv[n];
            p >= pre_a && p <= submax_a
        };
        for n in ["A", "B", "C", "D", "E"] {
            assert!(
                in_a(n),
                "{n} must fall in A's interval [{pre_a},{submax_a}]"
            );
        }
        assert!(!in_a("F"), "F is a separate root, not in A's subtree");

        // B's subtree is {B,D,E}; A and C are outside it.
        let (pre_b, submax_b) = iv["B"];
        let in_b = |n: &str| {
            let (p, _) = iv[n];
            p >= pre_b && p <= submax_b
        };
        for n in ["B", "D", "E"] {
            assert!(in_b(n), "{n} in B's subtree");
        }
        assert!(!in_b("A") && !in_b("C"), "A and C are not under B");

        // Leaves are point intervals.
        assert_eq!(iv["D"].0, iv["D"].1);
        assert_eq!(iv["F"].0, iv["F"].1);
    }

    /// The concept catalog projected from an in-memory `RdmCache`: a concept
    /// subtree is a contiguous `dfs_enter` range — what makes `DescendantOrSelfOf`
    /// a single DuckDB range read. Tree: root → { a → { a1 }, b }.
    #[test]
    fn concept_catalog_dfs_intervals_make_a_subtree_a_range() {
        use alizarin_core::rdm_cache::{RdmCache, RdmCollection, RdmConcept};
        fn c(id: &str, broader: &[&str], narrower: &[&str]) -> RdmConcept {
            RdmConcept {
                id: id.to_string(),
                // alizarin a130+ separated id/uri and made pref_label a BTreeMap.
                uri: None,
                sort_order: None,
                pref_label: std::collections::BTreeMap::new(),
                alt_labels: HashMap::new(),
                hidden_labels: HashMap::new(),
                broader: broader.iter().map(|s| s.to_string()).collect(),
                narrower: narrower.iter().map(|s| s.to_string()).collect(),
                scope_note: HashMap::new(),
                scope_notes: HashMap::new(),
                definitions: HashMap::new(),
            }
        }
        let mut coll = RdmCollection::new("c1".to_string());
        coll.add_concept(c("root", &[], &["a", "b"]));
        coll.add_concept(c("a", &["root"], &["a1"]));
        coll.add_concept(c("a1", &["a"], &[]));
        coll.add_concept(c("b", &["root"], &[]));
        let mut cache = RdmCache::new();
        cache.add_collection(coll);

        let (rows, _v2c) = build_concept_catalog(&cache);
        let iv: HashMap<String, (i64, i64)> = rows
            .iter()
            .map(|r| (r.concept_id.clone(), (r.dfs_enter, r.dfs_leave)))
            .collect();
        let inside = |anc: &str, d: &str| {
            let (e, l) = iv[anc];
            let (de, _) = iv[d];
            de >= e && de <= l
        };
        for d in ["root", "a", "a1", "b"] {
            assert!(inside("root", d), "{d} in root's subtree");
        }
        assert!(inside("a", "a1"), "a1 under a");
        assert!(
            !inside("a", "b") && !inside("a", "root"),
            "b/root not under a"
        );
        assert_eq!(iv["a1"].0, iv["a1"].1, "leaf is a point interval");
    }
}
