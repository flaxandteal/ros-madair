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
//! **The tier.** A row of a field group a tier of the stack excludes, or of a
//! record of a model one excludes, is not returned: a note or a time on a
//! withheld value is withheld with it.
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
    (listed && path.is_file()).then(|| LayerFactFiles { store: path.to_string_lossy().into_owned(), dir: dir.to_string_lossy().into_owned() })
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
}

impl DuckReader {
    /// Per layer of the stack (base = 0), whether it carries a
    /// `memory_facts.parquet` its manifest lists: what marks a layer as
    /// REMEMBERED rather than published.
    pub fn layer_has_facts(&self) -> Vec<bool> {
        self.fact_files.iter().map(Option::is_some).collect()
    }

    /// The remembered facts of layer `layer`, in `(resource, tile)` order,
    /// less what a tier of the stack excludes (module docs). Empty for a layer
    /// without the store.
    pub fn layer_facts(&self, layer: usize) -> Result<Vec<LayerFact>, DuckError> {
        let Some(files) = self.fact_files.get(layer).and_then(Option::as_ref) else {
            return Ok(Vec::new());
        };
        let has = |pattern: &str| -> bool {
            self.conn
                .query_row(&format!("SELECT count(*) FROM glob('{}/{pattern}')", sql_lit(&files.dir)), [], |r| r.get::<_, i64>(0))
                .unwrap_or(0)
                > 0
        };
        // A model's tiles are one file, or a tree partitioned by field group.
        let mut tile_sources: Vec<String> = Vec::new();
        for pattern in ["tiles_*.parquet", "tiles_*/*/*.parquet"] {
            if has(pattern) {
                tile_sources.push(format!(
                    "SELECT resource_id, tileid, data FROM read_parquet('{}/{pattern}', union_by_name = true)",
                    sql_lit(&files.dir)
                ));
            }
        }
        let tiles = if tile_sources.is_empty() {
            "SELECT NULL::VARCHAR AS resource_id, NULL::VARCHAR AS tileid, NULL::VARCHAR AS data WHERE false".to_string()
        } else {
            tile_sources.join(" UNION ALL ")
        };
        let entries = if has("resources_*.parquet") {
            format!("SELECT DISTINCT resource_id, graph_id FROM read_parquet('{}/resources_*.parquet', union_by_name = true)", sql_lit(&files.dir))
        } else {
            "SELECT NULL::VARCHAR AS resource_id, NULL::VARCHAR AS graph_id WHERE false".to_string()
        };
        let sql = format!(
            "SELECT f.resource_id, e.graph_id, f.tile_id, f.nodegroup_id, t.data, f.remembered_at, f.note, f.new_record, f.stands_in \
             FROM read_parquet('{}') f \
             LEFT JOIN ({tiles}) t ON t.resource_id = f.resource_id AND t.tileid = f.tile_id \
             LEFT JOIN ({entries}) e ON e.resource_id = f.resource_id \
             ORDER BY f.resource_id, f.tile_id",
            sql_lit(&files.store)
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(LayerFact {
                resource_id: r.get(0)?,
                graph_id: r.get(1)?,
                tile_id: r.get(2)?,
                nodegroup_id: r.get(3)?,
                data: r.get(4)?,
                at: r.get(5)?,
                note: r.get(6)?,
                new_record: r.get::<_, Option<bool>>(7)?.unwrap_or(false),
                stands_in: r.get::<_, Option<bool>>(8)?.unwrap_or(false),
            })
        })?;
        let excluded_models = self.excluded_models();
        let mut out = Vec::new();
        for row in rows {
            let row = row?;
            if self.excluded_nodegroups.contains(&row.nodegroup_id) || row.graph_id.as_ref().is_some_and(|g| excluded_models.contains(g)) {
                continue;
            }
            out.push(row);
        }
        Ok(out)
    }
}
