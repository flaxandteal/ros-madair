// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a reader knows about its STACK beyond the composed views: the models a
//! tier excludes, each layer's own tile keys, and every layer's entry rows.
//!
//! All of it is kept ON THE CONNECTION (a temp table and a few views with
//! `_rm_` names), registered by the gated openers and read back here, so the
//! reader carries no further state of its own. A glob-opened reader registers
//! nothing and every accessor answers "none".
//!
//! # Excluded models
//!
//! `manifest.tier.exclude_models` of every layer, unioned — as
//! `exclude_nodegroups` always was. A tiered head simply lacks an excluded
//! model's records, so alone it answered a query on that model with an
//! unexplained empty; stacked with a full head it answered from the full
//! layer. Now anything ADDRESSED to an excluded model is refused, by name:
//!
//! - a query, count or facet whose model is excluded, or whose `OnLink` /
//!   `OnBacklink` hop names it (by id, or by a class one of the supplied
//!   models of which is excluded);
//! - a ranked search restricted to it; an unrestricted search drops its hits;
//! - `resource_tiles` / `hydrate` of one of its records, or with its graph;
//! - the relationship summary does not describe it: its model row and its
//!   relationship rows are not loaded, nor is a row REACHING it (links into an
//!   excluded model are cut, below), and a link field in an excluded NODEGROUP
//!   is not loaded either.
//!
//! The wording follows the nodegroup refusal: `denied: model '<graph id>' is
//! out of scope for this tier (excluded model)`.
//!
//! # Links into an excluded model
//!
//! A tiered head emitted under the link cut holds no link value whose target
//! was known to be a record of an excluded model
//! (`manifest.tier.links_cut`). A FULL layer stacked with it still does, and
//! so does a tiered head emitted before the rule. The layered openers apply
//! the same cut to what the stack composes, with no change to any file:
//!
//! - at open, the ids of every layer's records of an excluded model are read
//!   from the entry tables into a temp table ([`CUT_TARGETS`]). That is what
//!   "known" means here: the target is a record some layer of the stack holds
//!   under an excluded model. Empty (and nothing below is done) for a stack
//!   whose layers hold no such record — every single head, since a tiered head
//!   carries no record of a model it excludes;
//! - the composed `edges` / `edges_rev` views leave out every edge whose
//!   target is one of those ids, so nothing that reads them — `HasLink`,
//!   `HasValue` on a link field, `OnLink`, `OnBacklink`, `cited_by`,
//!   `links_to`, `neighbours`, the link facets,
//!   `composed_link_counts` — sees the link;
//! - `resource_tiles`, `resource_tiles_many` and `hydrate` remove those values
//!   from the tile `data` they return, with the target's `__cache` entry; a
//!   tile left with no value is not returned unless a returned tile is its
//!   child (the emitter's rule);
//! - `render_summaries` / `render_summary_of` drop those targets' titles;
//! - the relationship summary has no row reaching an excluded model.
//!
//! # A record filed under two models
//!
//! A layer FILES a record under a model by its entry row for it, and a head
//! keeps what it files under a model in that model's own files
//! (`<store>_<graph id>.parquet`). Layers normally agree on a record's model.
//! Where they do not, and a tier excludes one of the models, the record is
//! SPLIT: some layer files it under an excluded model and some layer under a
//! model the caller reads. The rule (`docs/design/tier-cut-by-values.md`,
//! decided 2026-12-03): **cut the excluded values, not the record.**
//!
//! - at open the split records are read into [`SPLIT`]: the cut targets above
//!   that also have an entry row under a model no tier excludes. One more read
//!   of the entry tables' key columns, and only for a stack that has cut
//!   targets at all (a full head under a tiered one);
//! - when there are any, each layer's source of every per-model store (tiles,
//!   edges, reverse edges, concept and ordered rows, grid, entry rows) is
//!   re-defined without what the layer files under an excluded model for a
//!   split record: the rows of those records in the files named for an
//!   excluded model and, for a layer whose files are not one per model (an
//!   offline slice), every row of the layer for a split record that its own
//!   entry row files under an excluded model. The composed views are built
//!   from those sources, so no read path meets the rows: the composed entry
//!   row is the topmost one under a model the caller reads, and the record is
//!   then an ordinary record of that model;
//! - text postings carry the model their layer filed the record under and are
//!   cut by it; a layer's remembered facts are cut by the layer's own entry
//!   rows (`facts`), as before;
//! - the link cut is unchanged: a split record IS a cut target, so no link to
//!   it is shown although the record is (PROVISIONAL, the conservative
//!   reading; [`DuckReader::withheld_link_targets`] lets a consumer make the
//!   same cut on links it gathers by another road).
//!
//! A record EVERY layer files under excluded models is not split, and nothing
//! above applies to it: it is refused, left out or cut as the sections above
//! say. A stack with no split record (every stack whose layers agree on each
//! record's model) is composed exactly as it was before this rule existed.
//!
//! This is a reader's cut over files that are all present: what is not shown
//! is still in what the reader was handed. It is honest reading, not
//! protection; only a tiered head, which does not hold the data, protects it.
//!
//! Not covered: SQL a caller runs itself over the `tiles`, `resources` or
//! `grid` views reads the layers' own `data` / `render_summary` text; and the
//! tile `data` edit recognises the core link shapes (a bare id, an object
//! carrying `resourceId`, a list of those) — an extension link datatype with
//! another shape loses its edges but keeps its tile value in a stack.
//!
//! Not covered: lookups addressed by RESOURCE ID or by place rather than by
//! model (`render_summaries`, `resource_entries`, `descriptors`, `cited_by`,
//! `ids_in_bbox`, `neighbours`, `geo_points`) return what the layers hold, and
//! the free functions over bare directories (`hydrate_layers`, …) read no
//! manifest.
//!
//! # A remembered layer that does not declare the stack's tier
//!
//! A remembered layer (the MCP server's `remember`: a head that lists
//! `memory_facts.parquet`) is written by a reader of some stack. Written over
//! a FULL base it can hold, in its own files, values a tier withholds: tiles
//! under a withheld field group, records of a withheld model, and entry-row
//! columns derived from either (the map pin, the render columns, a name). A
//! tier is absence, so such a layer must not be HANDED to a tiered reader; a
//! copy cut for the tier is (`docs/design/memory-layer-tier.md`). A layer
//! written under a tier, and a cut copy, DECLARE the tier's exclusions in
//! their own manifest, as a tiered head does.
//!
//! At open ([`tier_gaps`]): every remembered layer whose manifest does not
//! declare every model and field group that some OTHER layer of the stack
//! excludes is a [`TierGap`]. Under a policy with
//! `allow_untiered_memory` (the permissive default) the stack opens and
//! [`DuckReader::tier_gaps`] lists them; otherwise (`strict`,
//! `strict_any_signer`) the open is refused, naming the layer.
//!
//! What this is: a check of a DECLARATION. It catches the honest mistake
//! (a layer written over the full base, stacked on a tiered head as it is).
//! What it is not: it does not read the layer's files, so a layer that
//! declares the exclusions and holds withheld values anyway (hand-made, or
//! emitted by an emitter that does not cut) passes; a layer no manifest says
//! is remembered (no `memory_facts.parquet`, or no manifest at all) is not
//! judged; and no head records which base it was written over, so a layer
//! written over ANOTHER base with the same exclusions passes. By then the
//! files are in the reader's hands either way: this is honest reading, not
//! protection.
//!
//! # Multi-writer nodegroups
//!
//! Where two layers hold a tile for one `(resource, nodegroup)` pair, the
//! upper composes with the lower as it DECLARES (`manifest.compose`): an edit
//! layer (the default) replaces the lower one's tiles for the pair whole, a
//! contributing layer adds to them by tile
//! (`docs/design/layer-composition.md`, `ros_madair_compile::layering`). A
//! consumer whose rule is "each field group has one writer" can check it:
//! [`multi_writer_nodegroups`](DuckReader::multi_writer_nodegroups) lists the
//! nodegroups for which that happens, and
//! [`require_single_writer`](DuckReader::require_single_writer) makes any an
//! error.

use std::collections::{BTreeSet, HashMap, HashSet};

use alizarin_core::StaticGraph;
use duckdb::Connection;
use ros_madair_query::{Expr, ModelRef, OntologyExpansion, Query};

use crate::{sql_lit, DuckError, DuckReader};

const TIER_TABLE: &str = "_rm_tier";
const LAYER_TILES: &str = "_rm_layer_tiles_";
/// Every layer's entry rows, unshadowed (the composed `resources` view keeps
/// only the topmost row per resource).
pub(crate) const RESOURCES_ALL: &str = "_rm_resources_all";
const MULTI_WRITER_TABLE: &str = "_rm_multi_writer";
/// The ids of the stack's records of an excluded model: `(resource_id VARCHAR)`.
pub(crate) const CUT_TARGETS: &str = "_rm_cut_targets";
const EDGES_UNCUT: &str = "_rm_edges_uncut";
const EDGES_REV_UNCUT: &str = "_rm_edges_rev_uncut";

/// The records the stack files under BOTH an excluded model and a model the
/// caller reads (module docs, "A record filed under two models"):
/// `(resource_id VARCHAR)`. Absent when there is none.
pub(crate) const SPLIT: &str = "_rm_split";
/// One layer's split records that it files under an excluded model in an
/// entry file NOT named for that model (a slice's one entry file):
/// `(resource_id VARCHAR)`, suffixed with the layer's rank.
const LAYER_CUT: &str = "_rm_layer_cut_";
const TEXT_UNCUT: &str = "_rm_text_uncut";

/// Whether a (temp) table of this name is on the connection.
fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT count(*) > 0 FROM duckdb_tables() WHERE table_name = ?",
        [name],
        |r| r.get(0),
    )
    .unwrap_or(false)
}

/// Whether `file` (a path or URL) is the store `<prefix><graph id>.parquet` —
/// or lies in the partition directory `<prefix><graph id>/` — of one of
/// `models`: how a head files what it holds under a model.
pub(crate) fn filed_under(file: &str, prefix: &str, models: &HashSet<String>) -> bool {
    file.split(['/', '\\']).any(|part| {
        part.strip_prefix(prefix)
            .map(|rest| rest.strip_suffix(".parquet").unwrap_or(rest))
            .is_some_and(|stem| models.contains(stem))
    })
}

/// What the openers need to cut a stack BY FILING (module docs, "A record
/// filed under two models"): made by [`register_split`] only when the stack
/// holds a split record.
pub(crate) struct FilingCut {
    models: HashSet<String>,
    /// The excluded models as a SQL list.
    list: String,
}

impl FilingCut {
    /// One layer's source for the per-model store `prefix` (its files, by path
    /// or URL), without what the layer files under an excluded model for a
    /// split record. `key` is the store's resource column; `read` turns a file
    /// list into a table source. `None` = the layer is not touched (use the
    /// source the opener would have used).
    pub(crate) fn source(
        &self,
        conn: &Connection,
        rank: usize,
        files: &[String],
        prefix: &str,
        key: &str,
        read: &dyn Fn(&[String]) -> String,
    ) -> Option<String> {
        let (named, other): (Vec<String>, Vec<String>) = files
            .iter()
            .cloned()
            .partition(|f| filed_under(f, prefix, &self.models));
        let residual = format!("{LAYER_CUT}{rank}");
        let has_residual = table_exists(conn, &residual);
        if named.is_empty() && !has_residual {
            return None;
        }
        let mut arms = Vec::new();
        if !other.is_empty() {
            let src = read(&other);
            arms.push(match (has_residual, prefix) {
                (false, _) => format!("SELECT * FROM {src}"),
                // The entry store: only the rows that file a split record
                // under an excluded model go.
                (true, "resources_") => format!(
                    "SELECT * FROM {src} WHERE graph_id IS NULL OR graph_id NOT IN ({}) \
                     OR resource_id NOT IN (SELECT resource_id FROM {SPLIT})",
                    self.list
                ),
                (true, _) => format!(
                    "SELECT s.* FROM {src} s WHERE NOT EXISTS \
                     (SELECT 1 FROM {residual} c WHERE c.resource_id = s.{key})"
                ),
            });
        }
        if !named.is_empty() {
            arms.push(format!(
                "SELECT s.* FROM {} s WHERE NOT EXISTS \
                 (SELECT 1 FROM {SPLIT} c WHERE c.resource_id = s.{key})",
                read(&named)
            ));
        }
        Some(format!("({})", arms.join(" UNION ALL BY NAME ")))
    }

    /// Record, for layer `rank`, the split records it files under an excluded
    /// model in the entry files NOT named for one (`other`, as a table
    /// source): the layer's other stores are then read without their rows.
    pub(crate) fn register_residual(
        &self,
        conn: &Connection,
        rank: usize,
        other: &str,
    ) -> Result<(), DuckError> {
        conn.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {LAYER_CUT}{rank} AS \
             SELECT DISTINCT resource_id FROM {other} WHERE graph_id IN ({}) \
             AND resource_id IN (SELECT resource_id FROM {SPLIT});",
            self.list
        ))?;
        let n: i64 = conn.query_row(
            &format!("SELECT count(*) FROM {LAYER_CUT}{rank}"),
            [],
            |r| r.get(0),
        )?;
        if n == 0 {
            conn.execute_batch(&format!("DROP TABLE {LAYER_CUT}{rank};"))?;
        }
        Ok(())
    }

    /// The models of this cut.
    pub(crate) fn models(&self) -> &HashSet<String> {
        &self.models
    }

    /// Re-define the composed `text_index` view without the postings a layer
    /// files under an excluded model for a split record (a posting carries the
    /// model its layer filed the record under).
    pub(crate) fn cut_text(&self, conn: &Connection) -> Result<(), DuckError> {
        if !crate::view_exists(conn, "text_index")? {
            return Ok(());
        }
        conn.execute_batch(&format!(
            "ALTER VIEW text_index RENAME TO {TEXT_UNCUT}; \
             CREATE VIEW text_index AS SELECT t.* FROM {TEXT_UNCUT} t \
             WHERE t.graph_id IS NULL OR t.graph_id NOT IN ({}) \
                OR NOT EXISTS (SELECT 1 FROM {SPLIT} c WHERE c.resource_id = t.resource_id);",
            self.list
        ))?;
        Ok(())
    }
}

/// Build [`CUT_TARGETS`] from EVERY layer's entry rows as the layer holds them
/// (`entries`: per layer, its entry source), and from it [`SPLIT`]: the cut
/// targets that some layer also files under a model no tier excludes. Call
/// after [`register_tier`]. `None` when the stack has no split record — every
/// stack whose layers agree on each record's model — and then nothing about
/// the stack's sources changes.
pub(crate) fn register_split(
    conn: &Connection,
    entries: &[(usize, String)],
) -> Result<Option<FilingCut>, DuckError> {
    let Some(list) = registered_sql_list(conn, "model") else {
        return Ok(None);
    };
    if entries.is_empty() {
        return Ok(None);
    }
    let all = entries
        .iter()
        .map(|(_, src)| format!("SELECT resource_id, graph_id FROM {src}"))
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    conn.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {CUT_TARGETS} AS \
         SELECT DISTINCT resource_id FROM ({all}) WHERE graph_id IN ({list});"
    ))?;
    let n: i64 = conn.query_row(&format!("SELECT count(*) FROM {CUT_TARGETS}"), [], |r| {
        r.get(0)
    })?;
    if n == 0 {
        conn.execute_batch(&format!("DROP TABLE {CUT_TARGETS};"))?;
        return Ok(None);
    }
    conn.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {SPLIT} AS \
         SELECT DISTINCT e.resource_id FROM ({all}) e \
         WHERE e.graph_id NOT IN ({list}) \
           AND EXISTS (SELECT 1 FROM {CUT_TARGETS} c WHERE c.resource_id = e.resource_id);"
    ))?;
    let n: i64 = conn.query_row(&format!("SELECT count(*) FROM {SPLIT}"), [], |r| r.get(0))?;
    if n == 0 {
        conn.execute_batch(&format!("DROP TABLE {SPLIT};"))?;
        return Ok(None);
    }
    Ok(Some(FilingCut {
        models: registered(conn, "model"),
        list,
    }))
}

/// Apply the stack's link cut (module docs, "Links into an excluded model"):
/// re-define the edge views over [`CUT_TARGETS`], which [`register_split`]
/// built. Call with the composed `edges` / `edges_rev` views in place. Returns
/// whether there is anything to cut.
pub(crate) fn register_link_cut(conn: &Connection) -> Result<bool, DuckError> {
    if !table_exists(conn, CUT_TARGETS) {
        return Ok(false);
    }
    for (view, uncut) in [("edges", EDGES_UNCUT), ("edges_rev", EDGES_REV_UNCUT)] {
        if !crate::view_exists(conn, view)? {
            continue;
        }
        // The composed view keeps its definition under another name; the cut is
        // an anti-join on the small in-memory id table, so a filter on any edge
        // column still reaches each layer's scan.
        conn.execute_batch(&format!(
            "ALTER VIEW {view} RENAME TO {uncut}; \
             CREATE VIEW {view} AS SELECT e.* FROM {uncut} e \
             WHERE NOT EXISTS (SELECT 1 FROM {CUT_TARGETS} c WHERE c.resource_id = e.target_resource);"
        ))?;
    }
    Ok(true)
}

/// A REMEMBERED layer of the stack that does not declare every exclusion the
/// stack's other layers declare (see the module docs, "A remembered layer
/// that does not declare the stack's tier").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierGap {
    /// The remembered layer, as the caller named it (a path or a base URL).
    pub layer: String,
    /// Its place in the stack, base first.
    pub rank: usize,
    /// The models another layer's tier excludes and this layer's does not.
    pub models: Vec<String>,
    /// The field groups (nodegroups) another layer's tier excludes and this
    /// layer's does not.
    pub nodegroups: Vec<String>,
    /// The layers that declare them.
    pub declared_by: Vec<String>,
}

impl std::fmt::Display for TierGap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "layer {}: a remembered layer that does not declare the tier it is stacked with ({} model(s) [{}] and {} \
             field group(s) [{}] that {} withhold(s)). It was not written under this tier or cut for it, so its files \
             may hold what the tier withholds. Hand a tiered reader a copy cut for the tier \
             (`ros-madair-mcp --cut-memory-to`), not the layer",
            self.layer,
            self.models.len(),
            self.models.join(", "),
            self.nodegroups.len(),
            self.nodegroups.join(", "),
            self.declared_by.join(", "),
        )
    }
}

/// The remembered layers of a stack that do not declare what the other layers'
/// tiers exclude. `layers`: per layer, base first, its label and the manifest
/// that was judged for it (a slice layer: its carried SOURCE manifest); a layer
/// with no manifest declares nothing and is never taken for a remembered one.
///
/// A layer is REMEMBERED when its manifest lists
/// [`ros_madair_format::MEMORY_FACTS_FILE`]: every head the MCP server's
/// `remember` emits does. Nothing else on disk says so, and nothing on disk
/// says which base a remembered layer was written over.
pub(crate) fn tier_gaps(layers: &[(String, Option<&ros_madair_format::Manifest>)]) -> Vec<TierGap> {
    let declared = |m: Option<&ros_madair_format::Manifest>| -> (HashSet<String>, HashSet<String>) {
        match m.and_then(|m| m.tier.as_ref()) {
            Some(t) => (
                t.exclude_models.iter().cloned().collect(),
                t.exclude_nodegroups.iter().cloned().collect(),
            ),
            None => Default::default(),
        }
    };
    let mut out = Vec::new();
    for (rank, (label, manifest)) in layers.iter().enumerate() {
        let remembered = manifest.is_some_and(|m| {
            m.artifacts
                .iter()
                .any(|a| a.path == ros_madair_format::MEMORY_FACTS_FILE)
        });
        if !remembered {
            continue;
        }
        let (own_models, own_groups) = declared(*manifest);
        let (mut models, mut nodegroups, mut declared_by) =
            (BTreeSet::new(), BTreeSet::new(), Vec::new());
        for (other, (other_label, other_manifest)) in layers.iter().enumerate() {
            if other == rank {
                continue;
            }
            let (m, g) = declared(*other_manifest);
            let (m, g): (Vec<_>, Vec<_>) = (
                m.difference(&own_models).cloned().collect(),
                g.difference(&own_groups).cloned().collect(),
            );
            if !m.is_empty() || !g.is_empty() {
                declared_by.push(format!("layer {other_label}"));
                models.extend(m);
                nodegroups.extend(g);
            }
        }
        if !declared_by.is_empty() {
            out.push(TierGap {
                layer: label.clone(),
                rank,
                models: models.into_iter().collect(),
                nodegroups: nodegroups.into_iter().collect(),
                declared_by,
            });
        }
    }
    out
}

/// The policy's word on `gaps`: a refusal naming the first when it does not
/// accept one.
pub(crate) fn admit_tier_gaps(
    policy: &ros_madair_format::attest::TrustPolicy,
    gaps: &[TierGap],
) -> Result<(), DuckError> {
    match gaps.first() {
        Some(gap) if !policy.allow_untiered_memory => Err(DuckError::Compile(format!(
            "{gap} — the trust policy refuses a remembered layer that does not declare the stack's tier"
        ))),
        _ => Ok(()),
    }
}

/// The union of `manifest.tier.exclude_models` over `manifests`.
pub(crate) fn excluded_models_of<'a>(
    manifests: impl IntoIterator<Item = &'a ros_madair_format::Manifest>,
) -> HashSet<String> {
    manifests
        .into_iter()
        .filter_map(|m| m.tier.as_ref())
        .flat_map(|t| t.exclude_models.iter().cloned())
        .collect()
}

/// The same for a LOCAL stack, from what the opener already judged: each
/// head's manifest bytes (`trust`) and each slice's carried source manifests.
pub(crate) fn local_excluded_models<'a>(
    trust: &[crate::LayerTrust],
    slices: impl IntoIterator<Item = &'a ros_madair_format::verify::SliceCheck>,
) -> HashSet<String> {
    let heads: Vec<ros_madair_format::Manifest> = trust
        .iter()
        .filter_map(|t| serde_json::from_slice(t.manifest_bytes()?).ok())
        .collect();
    let mut out = excluded_models_of(&heads);
    for s in slices {
        out.extend(excluded_models_of(s.source_manifests.iter().flatten()));
    }
    out
}

/// Record the stack's tier exclusions on the connection. Call BEFORE the
/// relationship summaries are loaded (their load applies the cut).
pub(crate) fn register_tier(
    conn: &Connection,
    models: &HashSet<String>,
    nodegroups: &HashSet<String>,
) -> Result<(), DuckError> {
    conn.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {TIER_TABLE} (kind VARCHAR, id VARCHAR);"
    ))?;
    for (kind, ids) in [("model", models), ("nodegroup", nodegroups)] {
        for id in ids {
            conn.execute(
                &format!("INSERT INTO {TIER_TABLE} VALUES (?, ?)"),
                duckdb::params![kind, id],
            )?;
        }
    }
    Ok(())
}

/// The registered exclusions of one kind (`model` / `nodegroup`); empty when
/// nothing was registered.
pub(crate) fn registered(conn: &Connection, kind: &str) -> HashSet<String> {
    let Ok(mut stmt) = conn.prepare(&format!("SELECT id FROM {TIER_TABLE} WHERE kind = ?")) else {
        return HashSet::new();
    };
    let Ok(rows) = stmt.query_map([kind], |r| r.get::<_, String>(0)) else {
        return HashSet::new();
    };
    rows.flatten().collect()
}

/// A SQL list of the registered ids of `kind`, or `None` when there are none.
pub(crate) fn registered_sql_list(conn: &Connection, kind: &str) -> Option<String> {
    let ids: BTreeSet<String> = registered(conn, kind).into_iter().collect();
    (!ids.is_empty()).then(|| {
        ids.iter()
            .map(|id| format!("'{}'", sql_lit(id)))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// Record each layer's own tile keys and every layer's entry rows on the
/// connection: `tiles` / `resources` are the per-layer `(rank, source)` lists
/// the composed views were built from.
pub(crate) fn register_layers(
    conn: &Connection,
    tiles: &[(usize, String)],
    resources: &[(usize, String)],
) -> Result<(), DuckError> {
    for (rank, src) in tiles {
        conn.execute_batch(&format!(
            "CREATE VIEW {LAYER_TILES}{rank} AS SELECT * FROM {src};"
        ))?;
    }
    if !resources.is_empty() {
        let all = resources
            .iter()
            .map(|(_, src)| format!("SELECT * FROM {src}"))
            .collect::<Vec<_>>()
            .join(" UNION ALL BY NAME ");
        conn.execute_batch(&format!("CREATE VIEW {RESOURCES_ALL} AS {all};"))?;
    }
    Ok(())
}

/// The view over ONE layer's own tiles (unshadowed), by rank.
pub(crate) fn layer_tiles_view(rank: usize) -> String {
    format!("{LAYER_TILES}{rank}")
}

/// The ranks of the layers whose tiles were registered, ascending.
pub(crate) fn tile_ranks(conn: &Connection) -> Vec<usize> {
    let Ok(mut stmt) = conn.prepare(&format!(
        "SELECT view_name FROM duckdb_views() WHERE starts_with(view_name, '{LAYER_TILES}')"
    )) else {
        return Vec::new();
    };
    let Ok(names) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return Vec::new();
    };
    let mut ranks: Vec<usize> = names
        .flatten()
        .filter_map(|n| n[LAYER_TILES.len()..].parse().ok())
        .collect();
    ranks.sort_unstable();
    ranks
}

/// A nodegroup that more than one layer writes for the same resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiWriter {
    pub nodegroup_id: String,
    /// Resources for which more than one layer holds a tile of this nodegroup.
    pub resources: u64,
    /// The layers (stack indices, base = 0) that hold such tiles, ascending.
    pub layers: Vec<usize>,
}

fn denied_model(graph_id: &str) -> DuckError {
    DuckError::Compile(format!(
        "denied: model '{graph_id}' is out of scope for this tier (excluded model)"
    ))
}

/// Longest bare string looked up as a possible link target.
const MAX_TARGET_ID: usize = 255;

impl DuckReader {
    /// Which of `ids` are cut targets (records of an excluded model some layer
    /// holds). Empty when the stack has no link cut.
    pub(crate) fn cut_targets_among(&self, ids: &[&str]) -> Result<HashSet<String>, DuckError> {
        let mut out = HashSet::new();
        if !self.link_cut {
            return Ok(out);
        }
        let mut ids: Vec<&str> = ids
            .iter()
            .copied()
            .filter(|i| i.len() <= MAX_TARGET_ID)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        for chunk in ids.chunks(500) {
            let list = chunk
                .iter()
                .map(|i| format!("'{}'", sql_lit(i)))
                .collect::<Vec<_>>()
                .join(", ");
            let mut stmt = self.conn.prepare(&format!(
                "SELECT resource_id FROM {CUT_TARGETS} WHERE resource_id IN ({list})"
            ))?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            for row in rows {
                out.insert(row?);
            }
        }
        Ok(out)
    }

    /// Which of `ids` some layer of the stack files under a model a tier
    /// excludes: the targets of the stack's link cut (module docs, "Links into
    /// an excluded model"). A link to one of these is in no edge view and no
    /// tile this reader returns, WHETHER OR NOT another layer files the record
    /// under a model the caller reads. For a consumer that gathers link
    /// targets by another road (a fact store, a title cache) and must make the
    /// same cut. Empty when the stack has no link cut.
    pub fn withheld_link_targets(&self, ids: &[String]) -> Result<HashSet<String>, DuckError> {
        self.cut_targets_among(&ids.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// How many records the stack files under both an excluded model and a
    /// model the caller reads (module docs, "A record filed under two
    /// models"). 0 for every stack whose layers agree on each record's model.
    pub fn split_records(&self) -> Result<u64, DuckError> {
        if !table_exists(&self.conn, SPLIT) {
            return Ok(0);
        }
        let n: i64 = self
            .conn
            .query_row(&format!("SELECT count(*) FROM {SPLIT}"), [], |r| r.get(0))?;
        Ok(n.max(0) as u64)
    }

    /// The link cut over one record's tiles as read from the stack: the values
    /// naming a cut target go, with their cache entries, and so does a tile
    /// left with no value (unless a remaining tile is its child).
    pub(crate) fn cut_tile_links(
        &self,
        tiles: &mut Vec<alizarin_core::StaticTile>,
    ) -> Result<(), DuckError> {
        use ros_madair_handlers::linkcut::{self, LinkValueCut, CACHE_KEY};
        if !self.link_cut || tiles.is_empty() {
            return Ok(());
        }
        let mut candidates: Vec<&str> = Vec::new();
        for tile in tiles.iter() {
            for (key, value) in &tile.data {
                if key != CACHE_KEY {
                    candidates.extend(linkcut::link_targets(value));
                }
            }
        }
        let cut = self.cut_targets_among(&candidates)?;
        if cut.is_empty() {
            return Ok(());
        }
        let is_cut = |id: &str| cut.contains(id);
        let mut changed: Vec<usize> = Vec::new();
        for (i, tile) in tiles.iter_mut().enumerate() {
            let mut touched = false;
            for (key, value) in tile.data.iter_mut() {
                if key == CACHE_KEY {
                    linkcut::cut_cache_slice(value, &is_cut);
                    continue;
                }
                match linkcut::cut_link_value(value, &is_cut) {
                    LinkValueCut::Unchanged => {}
                    LinkValueCut::Kept(v) => {
                        *value = v;
                        touched = true;
                    }
                    LinkValueCut::Emptied => {
                        *value = serde_json::Value::Null;
                        touched = true;
                    }
                }
            }
            if touched {
                changed.push(i);
            }
        }
        // The tiles read are already past the field cut: all of them remain.
        linkcut::drop_emptied_tiles(tiles, &changed, &|_| true);
        Ok(())
    }

    /// A `render_summary` without the titles of cut targets.
    pub(crate) fn cut_render_summary(
        &self,
        summary: Option<String>,
    ) -> Result<Option<String>, DuckError> {
        let Some(text) = summary else {
            return Ok(None);
        };
        if !self.link_cut {
            return Ok(Some(text));
        }
        let ids: Vec<String> = match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Object(nodes)) => nodes
                .values()
                .filter_map(|v| v.as_array())
                .flatten()
                .filter_map(|e| e.get("id")?.as_str().map(str::to_string))
                .collect(),
            _ => return Ok(Some(text)),
        };
        let cut = self.cut_targets_among(&ids.iter().map(String::as_str).collect::<Vec<_>>())?;
        if cut.is_empty() {
            return Ok(Some(text));
        }
        Ok(ros_madair_handlers::linkcut::cut_render_summary(
            &text,
            &|id| cut.contains(id),
        ))
    }

    /// The remembered layers of the stack that do not declare every exclusion
    /// the other layers' tiers declare (the module docs, "A remembered layer
    /// that does not declare the stack's tier"). Empty for a stack with none,
    /// and for a glob-opened reader, which reads no manifest. A stack opened
    /// under a policy without `allow_untiered_memory` never has any: it was
    /// refused.
    pub fn tier_gaps(&self) -> &[TierGap] {
        &self.tier_gaps
    }

    /// The models some layer's tier excludes (`manifest.tier.exclude_models`,
    /// unioned over the stack). Anything addressed to one is refused; see the
    /// module docs. Empty for an untiered stack and for a glob-opened reader.
    pub fn excluded_models(&self) -> HashSet<String> {
        registered(&self.conn, "model")
    }

    /// Refuse `graph_id` if a tier of the stack excludes it.
    pub(crate) fn deny_model(&self, graph_id: &str) -> Result<(), DuckError> {
        if self.excluded_models().contains(graph_id) {
            return Err(denied_model(graph_id));
        }
        Ok(())
    }

    /// Refuse a query addressed to an excluded model: its own model, or the
    /// model of any hop in its filter. `graphs` are the models supplied to the
    /// compiler (a class reference ranges over those).
    pub(crate) fn deny_excluded_models(
        &self,
        query: &Query,
        graph: &StaticGraph,
        graphs: &[&StaticGraph],
        expansion: &OntologyExpansion,
    ) -> Result<(), DuckError> {
        let excluded = self.excluded_models();
        if excluded.is_empty() {
            return Ok(());
        }
        let check = |model: &ModelRef, id_default: Option<&str>| -> Result<(), DuckError> {
            match model {
                ModelRef::Id(id) => {
                    let id = id_default.unwrap_or(id.as_str());
                    if excluded.contains(id) {
                        return Err(denied_model(id));
                    }
                }
                ModelRef::Class(class) => {
                    for g in graphs {
                        if excluded.contains(g.graphid.as_str())
                            && ros_madair_handlers::ontology::model_classes(g)
                                .iter()
                                .any(|stored| expansion.class_matches(class, stored))
                        {
                            return Err(denied_model(&g.graphid));
                        }
                    }
                }
            }
            Ok(())
        };
        // The top-level model addressed by id is the caller's `graph`.
        check(&query.model, Some(graph.graphid.as_str()))?;
        #[allow(clippy::type_complexity)]
        fn walk(
            e: &Expr,
            check: &dyn Fn(&ModelRef, Option<&str>) -> Result<(), DuckError>,
        ) -> Result<(), DuckError> {
            match e {
                Expr::All(cs) | Expr::Any(cs) | Expr::OnTile(cs) => {
                    cs.iter().try_for_each(|c| walk(c, check))
                }
                Expr::Not(inner) => walk(inner, check),
                Expr::OnLink { model, r#where, .. } | Expr::OnBacklink { model, r#where, .. } => {
                    check(model, None)?;
                    walk(r#where, check)
                }
                _ => Ok(()),
            }
        }
        match &query.r#where {
            Some(e) => walk(e, &check),
            None => Ok(()),
        }
    }

    /// Whether this reader composes more than one layer with the per-layer
    /// sources registered (the gated layered openers).
    fn is_layered(&self) -> bool {
        self.layer_trust.len() > 1
    }

    /// Where a resource's tiles are: the `cluster_key` of EVERY layer's entry
    /// row for it (a layer writes its tiles under the key it computed from its
    /// own descriptor name and geometry, so the topmost entry's key finds only
    /// that layer's tiles). One key for a single head — the composed entry row,
    /// as before. Empty = no layer has the resource. Refuses a resource of an
    /// excluded model.
    pub(crate) fn tile_locator(&self, uuid: &str) -> Result<Vec<u64>, DuckError> {
        let from = if self.is_layered() {
            RESOURCES_ALL
        } else {
            "resources"
        };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT DISTINCT cluster_key, graph_id FROM {from} WHERE resource_id = ?"
        ))?;
        let rows = stmt.query_map([uuid], |r| {
            Ok((r.get::<_, Option<u64>>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        let mut keys: Vec<u64> = Vec::new();
        let mut graphs: Vec<String> = Vec::new();
        for row in rows {
            let (key, graph) = row?;
            if let Some(k) = key {
                if !keys.contains(&k) {
                    keys.push(k);
                }
            }
            graphs.extend(graph);
        }
        if !graphs.is_empty() {
            let excluded = self.excluded_models();
            if let Some(g) = graphs.iter().find(|g| excluded.contains(g.as_str())) {
                return Err(denied_model(g));
            }
        }
        keys.sort_unstable();
        Ok(keys)
    }

    /// Whether more than one layer is stacked (the gated layered openers).
    pub fn layer_count(&self) -> usize {
        self.layer_trust.len()
    }

    /// Records per model as the stack COMPOSES them: each record once, however
    /// many layers hold it (`graph_id → count`, from the composed entry table).
    /// The per-layer summaries ([`models`](Self::models)) add a record up once
    /// per layer that holds it. `None` when no layer carries an entry table.
    /// Models a tier of the stack excludes are left out.
    pub fn composed_model_counts(&self) -> Result<Option<HashMap<String, u64>>, DuckError> {
        if !self.has_resources {
            return Ok(None);
        }
        let excluded = self.excluded_models();
        let mut stmt = self
            .conn
            .prepare("SELECT graph_id, count(*) FROM resources GROUP BY graph_id")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (graph, n) = row?;
            if let Some(g) = graph.filter(|g| !excluded.contains(g)) {
                out.insert(g, n.max(0) as u64);
            }
        }
        Ok(Some(out))
    }

    /// Links per `(link field, target model)` as the stack COMPOSES them:
    /// `(src_node, target graph, edge rows)` over the composed `edges` view,
    /// the target's model read from the composed entry table. A target that is
    /// in no layer's entry table, or whose model a tier of the stack excludes,
    /// has `None` for its graph (as an external target has in the summary).
    /// The per-layer summaries ([`relationships`](Self::relationships)) count a
    /// link once per layer that holds it. `None` when the stack has no edge
    /// table or no entry table. Reads the edge key columns in full: for an
    /// overview, not for a hot path.
    #[allow(clippy::type_complexity)]
    pub fn composed_link_counts(
        &self,
    ) -> Result<Option<Vec<(String, Option<String>, u64)>>, DuckError> {
        if !self.has_edges || !self.has_resources {
            return Ok(None);
        }
        let excluded = self.excluded_models();
        let mut stmt = self.conn.prepare(
            "SELECT e.src_node, r.graph_id, count(*) FROM edges e \
             LEFT JOIN resources r ON r.resource_id = e.target_resource \
             GROUP BY e.src_node, r.graph_id ORDER BY e.src_node, r.graph_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out: Vec<(String, Option<String>, u64)> = Vec::new();
        for row in rows {
            let (node, graph, n) = row?;
            let graph = graph.filter(|g| !excluded.contains(g));
            match out.iter_mut().find(|x| x.0 == node && x.1 == graph) {
                Some(x) => x.2 += n.max(0) as u64,
                None => out.push((node, graph, n.max(0) as u64)),
            }
        }
        Ok(Some(out))
    }

    /// A dated field's values as the stack COMPOSES them: `(values, indexed)`:
    /// the tiles of `nodegroup_id` that hold a value at `node_id`, and that
    /// node's rows in the composed ordered store. `values - indexed` is what no
    /// date condition can match. [`date_coverage`](Self::date_coverage) is the
    /// manifests added up, which counts a value once per layer that holds it.
    /// `None` when there is no ordered store. Scans the nodegroup's tile rows:
    /// for an overview, not for a hot path. The caller checks the tier (a
    /// field of an excluded nodegroup or model must not be asked about).
    pub fn composed_date_values(
        &self,
        nodegroup_id: &str,
        node_id: &str,
    ) -> Result<Option<(u64, u64)>, DuckError> {
        if !self.has_ordered {
            return Ok(None);
        }
        let values: i64 = self.conn.query_row(
            &format!(
                "SELECT count(*) FROM tiles WHERE nodegroup_id = '{}' AND {}",
                sql_lit(nodegroup_id),
                ros_madair_compile::has_value_predicate("", node_id)
            ),
            [],
            |r| r.get(0),
        )?;
        let indexed: i64 = self.conn.query_row(
            &format!(
                "SELECT count(*) FROM ordered_index WHERE node_id = '{}'",
                sql_lit(node_id)
            ),
            [],
            |r| r.get(0),
        )?;
        Ok(Some((values.max(0) as u64, indexed.max(0) as u64)))
    }

    /// The nodegroups that more than one layer writes for the same resource,
    /// by nodegroup id: for how many resources, and which layers. Empty for a
    /// single head, and for a stack in which every `(resource, nodegroup)` has
    /// one writer.
    ///
    /// Computed on the first call and kept for the reader's life: it reads the
    /// `(resource_id, nodegroup_id)` columns of every layer above the base in
    /// full, and probes the base with them. Nothing is read at open.
    pub fn multi_writer_nodegroups(&self) -> Result<Vec<MultiWriter>, DuckError> {
        if !self.is_layered() {
            return Ok(Vec::new());
        }
        let cached: bool = self
            .conn
            .query_row(
                &format!(
                    "SELECT count(*) > 0 FROM duckdb_tables() WHERE table_name = '{MULTI_WRITER_TABLE}'"
                ),
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);
        if !cached {
            let ranks = tile_ranks(&self.conn);
            let sql = match ranks.as_slice() {
                [] | [_] => format!(
                    "CREATE TEMP TABLE {MULTI_WRITER_TABLE} AS \
                     SELECT NULL::VARCHAR AS nodegroup_id, 0::BIGINT AS resources, \
                            []::BIGINT[] AS layers WHERE false;"
                ),
                [lowest, upper @ ..] => {
                    let keys = |rank: &usize| {
                        format!(
                            "SELECT DISTINCT resource_id, nodegroup_id, {rank} AS layer \
                             FROM {LAYER_TILES}{rank}"
                        )
                    };
                    let uppers = upper
                        .iter()
                        .map(keys)
                        .collect::<Vec<_>>()
                        .join(" UNION ALL ");
                    // The lowest layer (typically the large base) is only probed
                    // with the keys the layers above it hold.
                    format!(
                        "CREATE TEMP TABLE {MULTI_WRITER_TABLE} AS \
                         WITH up AS ({uppers}), \
                         k AS (SELECT * FROM up UNION ALL \
                               SELECT * FROM ({low}) b WHERE EXISTS (\
                                 SELECT 1 FROM up WHERE up.resource_id = b.resource_id \
                                   AND up.nodegroup_id = b.nodegroup_id)), \
                         m AS (SELECT resource_id, nodegroup_id, list(layer) AS layers FROM k \
                               GROUP BY resource_id, nodegroup_id HAVING count(*) > 1) \
                         SELECT nodegroup_id, count(*)::BIGINT AS resources, \
                                list_sort(list_distinct(flatten(list(layers))))::BIGINT[] AS layers \
                         FROM m GROUP BY nodegroup_id;",
                        low = keys(lowest)
                    )
                }
            };
            self.conn.execute_batch(&sql)?;
        }
        let mut stmt = self.conn.prepare(&format!(
            "SELECT nodegroup_id, resources, to_json(layers)::VARCHAR \
             FROM {MULTI_WRITER_TABLE} ORDER BY nodegroup_id"
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (nodegroup_id, resources, layers) = row?;
            out.push(MultiWriter {
                nodegroup_id,
                resources: resources.max(0) as u64,
                layers: serde_json::from_str(&layers).unwrap_or_default(),
            });
        }
        Ok(out)
    }

    /// This reader, or an error if any nodegroup has more than one writer
    /// ([`multi_writer_nodegroups`](Self::multi_writer_nodegroups)): the rule
    /// "each field group has one writer" as an open-time gate. Off unless
    /// called — `DuckReader::open_layers(dirs)?.require_single_writer()?`.
    pub fn require_single_writer(self) -> Result<Self, DuckError> {
        let found = self.multi_writer_nodegroups()?;
        if found.is_empty() {
            return Ok(self);
        }
        let list = found
            .iter()
            .map(|m| {
                format!(
                    "nodegroup '{}' ({} resource{}, layers {:?})",
                    m.nodegroup_id,
                    m.resources,
                    if m.resources == 1 { "" } else { "s" },
                    m.layers
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        Err(DuckError::Compile(format!(
            "open_layers: more than one layer writes the same nodegroup of a resource \
             (an edit layer replaces the lower one's tiles whole; a contributing \
             layer adds to them by tile): {list}"
        )))
    }
}
