// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reading the layers' `memory_facts.parquet`
//! ([`ros_madair_format::MEMORY_FACTS_FILE`]): what each REMEMBERED layer of
//! the stack says about its own facts (the tile, when it was remembered, the
//! writer's note), with the tile's own data from that layer.
//!
//! Nothing here composes: the rows of each layer are returned as that layer
//! holds them, whether or not a higher layer hides the tile. A caller that
//! shows them must itself decide what the composed view still shows.
//!
//! **Retracted facts.** The store also carries the facts a layer has
//! retracted (rows whose `retracted_at` is not NULL): what each said, when it
//! was retracted and why. They are history: they have no tile, so nothing
//! that answers a query reads them; [`DuckReader::layer_retracted`] returns
//! them and [`DuckReader::layer_facts`] never does. A store written before
//! those columns existed reads as one with no reasons and no history.
//!
//! **The tier.** A row of a field group a tier of the stack excludes, or of a
//! record of a model one excludes, is not returned: a note, a time or a reason
//! on a withheld value is withheld with it. That holds for retracted rows
//! too (a retracted row whose model cannot be told is not returned), and a
//! live fact's reason is withheld when what it replaced is. A live fact's
//! model is the one its layer filed its TILE under (the tile's file), so a
//! layer that files one record under two models has each fact judged by its
//! own (`crate::layers`, "A record filed under two models").
//!
//! The file is read only when the layer's judged manifest lists it, after the
//! open's verify gate like every other store: a store altered after the head
//! was sealed, or dropped into a sealed head unlisted, refuses the open. Only
//! local layers are read; a reader opened over HTTP or by a glob reports none,
//! and neither does a layer of an offline slice (the export does not carry the
//! store).

use std::path::Path;

use ros_madair_compile::sql_lit;
use ros_madair_format::MEMORY_FACTS_FILE;

use crate::{DuckError, DuckReader};

/// A layer directory's store and the glob of its tile files, when its
/// manifest (`manifest`: the bytes that were judged) lists the store.
pub(crate) fn in_dir(dir: &Path, manifest: Option<&[u8]>) -> Option<LayerFactFiles> {
    let listed = manifest
        .and_then(|bytes| serde_json::from_slice::<ros_madair_format::Manifest>(bytes).ok())
        .is_some_and(|m| m.artifacts.iter().any(|a| a.path == MEMORY_FACTS_FILE));
    let path = dir.join(MEMORY_FACTS_FILE);
    (listed && path.is_file()).then(|| LayerFactFiles {
        store: path.to_string_lossy().into_owned(),
        dir: dir.to_string_lossy().into_owned(),
    })
}

#[derive(Debug, Clone)]
pub(crate) struct LayerFactFiles {
    store: String,
    dir: String,
}

/// One remembered tile of one layer.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerFact {
    pub resource_id: String,
    /// The record's model, from the layer's own entry table.
    pub graph_id: Option<String>,
    pub tile_id: String,
    pub nodegroup_id: String,
    /// The tile's data (node id → value) as this layer's tile file has it; a
    /// JSON object as text. `None` if the layer's tile files do not hold the tile.
    pub data: Option<String>,
    /// Seconds since 1970 (UTC) when it was remembered.
    pub at: i64,
    pub note: Option<String>,
    /// The record exists only because this layer made it.
    pub new_record: bool,
    /// The tile carries the id of a lower layer's tile and stands in for it.
    pub stands_in: bool,
    /// Why it replaced what it replaced, in its writer's words.
    pub because: Option<String>,
}

/// One fact a layer has retracted (forgotten, or replaced by another): no
/// tile of the layer holds it any more.
#[derive(Debug, Clone, PartialEq)]
pub struct RetractedFact {
    pub resource_id: String,
    /// The record's model, as the row states it.
    pub graph_id: String,
    /// The tile id the fact had.
    pub tile_id: String,
    pub nodegroup_id: String,
    /// The data the tile held (node id → value); a JSON object as text.
    pub data: Option<String>,
    /// Seconds since 1970 (UTC) when it was remembered, and when retracted.
    pub at: i64,
    pub retracted_at: i64,
    pub note: Option<String>,
    pub new_record: bool,
    pub stands_in: bool,
    /// Why it was retracted, in its writer's words.
    pub because: Option<String>,
    /// The tile id of the fact that took its place; `None`: forgotten outright.
    pub replaced_by: Option<String>,
}

/// The columns of the store added with retraction (2026-12-03).
const ADDED: [&str; 6] = [
    "because",
    "retracted_at",
    "replaced_by",
    "graph_id",
    "was",
    "seq",
];

impl DuckReader {
    /// Per layer of the stack (base = 0), whether it carries a
    /// `memory_facts.parquet` its manifest lists: what marks a layer as
    /// REMEMBERED rather than published.
    pub fn layer_has_facts(&self) -> Vec<bool> {
        self.fact_files.iter().map(Option::is_some).collect()
    }

    /// The remembered (live) facts of layer `layer`, in `(resource, tile)`
    /// order, less what a tier of the stack excludes (module docs). Empty for
    /// a layer without the store.
    pub fn layer_facts(&self, layer: usize) -> Result<Vec<LayerFact>, DuckError> {
        Ok(self.layer_fact_rows(layer)?.0)
    }

    /// The facts layer `layer` has retracted, in the order it retracted them, less
    /// what a tier of the stack excludes (module docs). Empty for a layer
    /// without the store, or with a store written before it carried them.
    pub fn layer_retracted(&self, layer: usize) -> Result<Vec<RetractedFact>, DuckError> {
        Ok(self.layer_fact_rows(layer)?.1)
    }

    fn layer_fact_rows(
        &self,
        layer: usize,
    ) -> Result<(Vec<LayerFact>, Vec<RetractedFact>), DuckError> {
        let Some(files) = self.fact_files.get(layer).and_then(Option::as_ref) else {
            return Ok((Vec::new(), Vec::new()));
        };
        let has = |pattern: &str| -> bool {
            self.conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM glob('{}/{pattern}')",
                        sql_lit(&files.dir)
                    ),
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(0)
                > 0
        };
        // A model's tiles are one file, or a tree partitioned by field group.
        let mut tile_sources: Vec<String> = Vec::new();
        for pattern in ["tiles_*.parquet", "tiles_*/*/*.parquet"] {
            if has(pattern) {
                // `filename`: the model the layer FILED the tile under is the
                // `<graph id>` of its file (`tiles_<graph id>.parquet`, or the
                // partition directory `tiles_<graph id>/`).
                tile_sources.push(format!(
                    "SELECT resource_id, tileid, data, \
                            regexp_extract(filename, 'tiles_([0-9a-fA-F-]{{36}})', 1) AS filed \
                     FROM read_parquet('{}/{pattern}', union_by_name = true, filename = true)",
                    sql_lit(&files.dir)
                ));
            }
        }
        let tiles = if tile_sources.is_empty() {
            "SELECT NULL::VARCHAR AS resource_id, NULL::VARCHAR AS tileid, NULL::VARCHAR AS data, NULL::VARCHAR AS filed WHERE false".to_string()
        } else {
            tile_sources.join(" UNION ALL ")
        };
        let entries = if has("resources_*.parquet") {
            format!("SELECT DISTINCT resource_id, graph_id FROM read_parquet('{}/resources_*.parquet', union_by_name = true)", sql_lit(&files.dir))
        } else {
            "SELECT NULL::VARCHAR AS resource_id, NULL::VARCHAR AS graph_id WHERE false".to_string()
        };
        // A store written before retraction lacks the added columns: read as NULL.
        let columns: Vec<String> = {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT column_name FROM (DESCRIBE SELECT * FROM read_parquet('{}'))",
                sql_lit(&files.store)
            ))?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let added: Vec<String> = ADDED
            .iter()
            .map(|c| {
                let kind = if matches!(*c, "retracted_at" | "seq") {
                    "BIGINT"
                } else {
                    "VARCHAR"
                };
                if columns.iter().any(|have| have == c) {
                    format!("f.{c}")
                } else {
                    format!("NULL::{kind}")
                }
            })
            .collect();
        // A live fact's model is the one its LAYER FILED ITS TILE under (the
        // tile's file), where that can be told; else the layer's entry row for
        // the record. They are the same model unless the layer files the record
        // under two (`layers`, "A record filed under two models"): then the
        // entry table has two rows for it, and a fact goes with the row of its
        // own tile's model, not with both.
        let sql = format!(
            "SELECT f.resource_id, coalesce(nullif(t.filed, ''), e.graph_id) AS graph_id, f.tile_id, f.nodegroup_id, t.data, \
                    f.remembered_at, f.note, f.new_record, f.stands_in, \
                    {} AS because, {} AS retracted_at, {} AS replaced_by, {} AS row_graph, {} AS was, {} AS seq \
             FROM read_parquet('{}') f \
             LEFT JOIN ({tiles}) t ON t.resource_id = f.resource_id AND t.tileid = f.tile_id \
             LEFT JOIN ({entries}) e ON e.resource_id = f.resource_id \
             WHERE t.filed IS NULL OR t.filed = '' OR e.graph_id IS NULL OR e.graph_id = t.filed \
                OR NOT EXISTS (SELECT 1 FROM ({entries}) x WHERE x.resource_id = f.resource_id AND x.graph_id = t.filed) \
             ORDER BY seq NULLS FIRST, retracted_at, f.resource_id, f.tile_id",
            added[0],
            added[1],
            added[2],
            added[3],
            added[4],
            added[5],
            sql_lit(&files.store)
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok((
                LayerFact {
                    resource_id: r.get(0)?,
                    graph_id: r.get(1)?,
                    tile_id: r.get(2)?,
                    nodegroup_id: r.get(3)?,
                    data: r.get(4)?,
                    at: r.get(5)?,
                    note: r.get(6)?,
                    new_record: r.get::<_, Option<bool>>(7)?.unwrap_or(false),
                    stands_in: r.get::<_, Option<bool>>(8)?.unwrap_or(false),
                    because: r.get(9)?,
                },
                r.get::<_, Option<i64>>(10)?,
                r.get::<_, Option<String>>(11)?,
                r.get::<_, Option<String>>(12)?,
                r.get::<_, Option<String>>(13)?,
            ))
        })?;
        let excluded_models = self.excluded_models();
        let (mut live, mut retracted) = (Vec::new(), Vec::new());
        // The tiles whose reason is withheld: what they replaced is.
        let mut hushed: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        for row in rows {
            let (fact, retracted_at, replaced_by, row_graph, was) = row?;
            let Some(retracted_at) = retracted_at else {
                if self.excluded_nodegroups.contains(&fact.nodegroup_id)
                    || fact
                        .graph_id
                        .as_ref()
                        .is_some_and(|g| excluded_models.contains(g))
                {
                    continue;
                }
                live.push(fact);
                continue;
            };
            // The record's model: the row's own word, else the layer's entry
            // table; a retracted row whose model cannot be told is withheld.
            let graph = row_graph.or(fact.graph_id);
            let withheld = self.excluded_nodegroups.contains(&fact.nodegroup_id)
                || graph.as_ref().is_none_or(|g| excluded_models.contains(g));
            if withheld {
                if let Some(by) = replaced_by {
                    hushed.insert((fact.resource_id, by));
                }
                continue;
            }
            retracted.push(RetractedFact {
                resource_id: fact.resource_id,
                graph_id: graph.unwrap_or_default(),
                tile_id: fact.tile_id,
                nodegroup_id: fact.nodegroup_id,
                data: was,
                at: fact.at,
                retracted_at,
                note: fact.note,
                new_record: fact.new_record,
                stands_in: fact.stands_in,
                because: fact.because,
                replaced_by,
            });
        }
        for f in live.iter_mut().filter(|f| f.because.is_some()) {
            if hushed.contains(&(f.resource_id.clone(), f.tile_id.clone())) {
                f.because = None;
            }
        }
        live.sort_by(|a, b| (&a.resource_id, &a.tile_id).cmp(&(&b.resource_id, &b.tile_id)));
        Ok((live, retracted))
    }
}
