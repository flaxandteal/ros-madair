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
//!   relationship rows are not loaded, a row REACHING it is loaded as reaching
//!   a model not in the layer, and a link field in an excluded NODEGROUP is not
//!   loaded either.
//!
//! The wording follows the nodegroup refusal: `denied: model '<graph id>' is
//! out of scope for this tier (excluded model)`.
//!
//! Not covered: lookups addressed by RESOURCE ID or by place rather than by
//! model (`render_summaries`, `resource_entries`, `descriptors`, `cited_by`,
//! `ids_in_bbox`, `neighbours`, `geo_points`) return what the layers hold, and
//! the free functions over bare directories (`hydrate_layers`, …) read no
//! manifest.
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
        ids.iter().map(|id| format!("'{}'", sql_lit(id))).collect::<Vec<_>>().join(", ")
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
    let mut ranks: Vec<usize> =
        names.flatten().filter_map(|n| n[LAYER_TILES.len()..].parse().ok()).collect();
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

impl DuckReader {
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
        let from = if self.is_layered() { RESOURCES_ALL } else { "resources" };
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
        let mut stmt = self.conn.prepare("SELECT graph_id, count(*) FROM resources GROUP BY graph_id")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?)))?;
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
    pub fn composed_link_counts(&self) -> Result<Option<Vec<(String, Option<String>, u64)>>, DuckError> {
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
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, i64>(2)?))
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
    pub fn composed_date_values(&self, nodegroup_id: &str, node_id: &str) -> Result<Option<(u64, u64)>, DuckError> {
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
            &format!("SELECT count(*) FROM ordered_index WHERE node_id = '{}'", sql_lit(node_id)),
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
                    let uppers = upper.iter().map(keys).collect::<Vec<_>>().join(" UNION ALL ");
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
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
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
