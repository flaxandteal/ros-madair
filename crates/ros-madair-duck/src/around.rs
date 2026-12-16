// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reads addressed by RESOURCE that apply the stack's tier themselves: who
//! links to a record, and which records a name fragment names.
//!
//! The older by-id lookups (`descriptors`, `cited_by`, `neighbours`, …) return
//! what the layers hold and leave the tier to the caller (`crate::layers`,
//! "Not covered"). The two here do not: a row whose source field is in an
//! excluded nodegroup, or whose record belongs to an excluded model, is not
//! returned, also when a full layer of the stack still holds it.

use std::collections::HashMap;

use alizarin_core::StaticTile;

use crate::layers::RESOURCES_ALL;
use crate::{sql_lit, DuckError, DuckReader};

/// One link INTO a record: `src_resource` (of model `src_graph`) points at
/// `target_resource` through its field `src_node`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncomingLink {
    pub target_resource: String,
    pub src_resource: String,
    pub src_graph: String,
    pub src_node: String,
}

/// The answer of [`DuckReader::links_to`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IncomingLinks {
    /// Ordered by target, then source field, then source record.
    pub links: Vec<IncomingLink>,
    /// `false` when the read stopped at its row cap: `links` is then a prefix
    /// of what exists and any count made from it is a lower bound.
    pub complete: bool,
}

impl DuckReader {
    fn has_view(&self, name: &str) -> bool {
        self.conn
            .query_row(
                "SELECT count(*) FROM duckdb_views() WHERE view_name = ? AND NOT internal",
                [name],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    /// Every link pointing AT one of `targets`, from any field of any model,
    /// with the source record's model. A probe of the reverse edge store
    /// (sorted by target, so it prunes); the forward store when a head has no
    /// reverse one. At most `cap` edge rows are read.
    ///
    /// Tier: a link held by a field in an excluded nodegroup is not returned,
    /// nor one from a record of an excluded model, nor one from a record with
    /// no entry row (its model is then unknown, so it cannot be cleared).
    pub fn links_to(&self, targets: &[String], cap: usize) -> Result<IncomingLinks, DuckError> {
        if targets.is_empty() || !self.has_edges || !self.has_resources {
            return Ok(IncomingLinks {
                links: Vec::new(),
                complete: true,
            });
        }
        let view = if self.has_view("edges_rev") {
            "edges_rev"
        } else {
            "edges"
        };
        let list = targets
            .iter()
            .map(|t| format!("'{}'", sql_lit(t)))
            .collect::<Vec<_>>()
            .join(", ");
        let field_cut = match self.excluded_nodegroups.is_empty() {
            true => String::new(),
            false => format!(
                " AND src_nodegroup NOT IN ({})",
                self.excluded_nodegroups
                    .iter()
                    .map(|ng| format!("'{}'", sql_lit(ng)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT DISTINCT target_resource, src_node, src_resource FROM {view} \
             WHERE target_resource IN ({list}){field_cut} \
             ORDER BY target_resource, src_node, src_resource LIMIT {}",
            cap.saturating_add(1)
        ))?;
        let mut rows: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let complete = rows.len() <= cap;
        rows.truncate(cap);
        let mut sources: Vec<String> = rows.iter().map(|r| r.2.clone()).collect();
        sources.sort();
        sources.dedup();
        let mut graph_of: HashMap<String, String> = HashMap::new();
        for chunk in sources.chunks(500) {
            for (id, entry) in self.resource_entries(chunk)? {
                graph_of.insert(id, entry.0);
            }
        }
        let excluded = self.excluded_models();
        let links = rows
            .into_iter()
            .filter_map(|(target_resource, src_node, src_resource)| {
                let src_graph = graph_of.get(&src_resource)?.clone();
                (!excluded.contains(&src_graph)).then_some(IncomingLink {
                    target_resource,
                    src_resource,
                    src_graph,
                    src_node,
                })
            })
            .collect();
        Ok(IncomingLinks { links, complete })
    }

    /// [`resource_tiles`](Self::resource_tiles) for several records in TWO
    /// statements instead of two each: every layer's locator rows for the ids
    /// (the entry table, pruned on `resource_id`), then one tile scan bound to
    /// those cluster keys. The answer has an entry for every id some layer
    /// holds tiles for.
    ///
    /// Tier: tiles of an excluded nodegroup are not read, as there. A record
    /// of an excluded model is LEFT OUT of the answer rather than refused, so
    /// one such id among many does not fail the read: the caller cannot tell
    /// it from an id no layer has.
    pub fn resource_tiles_many(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, Vec<StaticTile>>, DuckError> {
        let mut out: HashMap<String, Vec<StaticTile>> = HashMap::new();
        if ids.is_empty() || !self.has_resources {
            return Ok(out);
        }
        let from = if self.layer_trust.len() > 1 && self.has_view(RESOURCES_ALL) {
            RESOURCES_ALL
        } else {
            "resources"
        };
        let list = |ids: &[&String]| {
            ids.iter()
                .map(|u| format!("'{}'", sql_lit(u)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let all: Vec<&String> = ids.iter().collect();
        let excluded = self.excluded_models();
        let mut keys: Vec<u64> = Vec::new();
        let mut denied: Vec<String> = Vec::new();
        let mut held: Vec<String> = Vec::new();
        {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT DISTINCT resource_id, cluster_key, graph_id FROM {from} WHERE resource_id IN ({})",
                list(&all)
            ))?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<u64>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?;
            for row in rows {
                let (id, key, graph) = row?;
                if graph.is_some_and(|g| excluded.contains(&g)) {
                    denied.push(id);
                    continue;
                }
                if let Some(k) = key {
                    if !keys.contains(&k) {
                        keys.push(k);
                    }
                }
                if !held.contains(&id) {
                    held.push(id);
                }
            }
        }
        // A record any layer files under an excluded model is not read at all.
        held.retain(|id| !denied.contains(id));
        if held.is_empty() || keys.is_empty() {
            return Ok(out);
        }
        // A stack with a CONTRIBUTING layer is composed per record, layer by
        // layer (`resource_tiles`): the composed `tiles` view holds the right
        // tiles, but a child of a tile such a layer superseded has to be
        // re-parented, which only the in-memory composition does. One read per
        // record instead of one for all; an edit stack takes the batch below.
        if self.composes_by_tile() {
            for id in &held {
                let mut tiles = self.resource_tiles(id)?;
                if tiles.is_empty() {
                    continue;
                }
                tiles.sort_by(|a, b| {
                    (&a.nodegroup_id, a.sortorder, &a.tileid).cmp(&(
                        &b.nodegroup_id,
                        b.sortorder,
                        &b.tileid,
                    ))
                });
                out.insert(id.clone(), tiles);
            }
            return Ok(out);
        }
        keys.sort_unstable();
        let field_cut = match self.excluded_nodegroups.is_empty() {
            true => String::new(),
            false => format!(
                " AND nodegroup_id NOT IN ({})",
                self.excluded_nodegroups
                    .iter()
                    .map(|ng| format!("'{}'", sql_lit(ng)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        let held_refs: Vec<&String> = held.iter().collect();
        let mut stmt =
            self.conn.prepare(&format!(
            "SELECT resource_id, nodegroup_id, tileid, parenttile_id, sortorder, data FROM tiles \
             WHERE cluster_key IN ({}) AND resource_id IN ({}){field_cut} \
             ORDER BY resource_id, nodegroup_id, sortorder, tileid",
            keys.iter().map(u64::to_string).collect::<Vec<_>>().join(", "),
            list(&held_refs)
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<i32>>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        for row in rows {
            let (resource_id, nodegroup_id, tileid, parenttile_id, sortorder, data_json) = row?;
            let data = serde_json::from_str(&data_json)
                .map_err(|e| DuckError::Compile(format!("tile data JSON: {e}")))?;
            out.entry(resource_id.clone())
                .or_default()
                .push(StaticTile {
                    data,
                    nodegroup_id,
                    resourceinstance_id: resource_id,
                    tileid,
                    parenttile_id,
                    provisionaledits: None,
                    sortorder,
                });
        }
        // The stack's link cut, record by record (`crate::layers`).
        for tiles in out.values_mut() {
            self.cut_tile_links(tiles)?;
        }
        out.retain(|_, tiles| !tiles.is_empty());
        Ok(out)
    }

    /// The records whose display name contains every one of `tokens` (folded
    /// tokens, as `ros_madair_handlers::text::tokenize` gives them), as
    /// `(resource_id, graph_id, name)`, shortest name first. A SCAN of the
    /// entry table's name column: for a head with no text index, where it is
    /// the only way to find a record by name. Records of an excluded model are
    /// not returned.
    pub fn resources_named(
        &self,
        tokens: &[String],
        limit: usize,
    ) -> Result<Vec<(String, String, String)>, DuckError> {
        if tokens.is_empty() || !self.has_resources {
            return Ok(Vec::new());
        }
        let conds = tokens
            .iter()
            .map(|t| {
                format!(
                    "contains(lower(strip_accents(descriptor)), '{}')",
                    sql_lit(t)
                )
            })
            .collect::<Vec<_>>()
            .join(" AND ");
        let excluded = self.excluded_models();
        let model_cut = match excluded.is_empty() {
            true => String::new(),
            false => {
                let mut ids: Vec<&String> = excluded.iter().collect();
                ids.sort();
                format!(
                    " AND graph_id NOT IN ({})",
                    ids.iter()
                        .map(|g| format!("'{}'", sql_lit(g)))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT resource_id, graph_id, descriptor FROM resources \
             WHERE descriptor IS NOT NULL AND descriptor <> '' AND {conds}{model_cut} \
             ORDER BY length(descriptor), resource_id LIMIT {limit}"
        ))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }
}
