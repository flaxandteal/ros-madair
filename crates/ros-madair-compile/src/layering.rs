// SPDX-License-Identifier: AGPL-3.0-or-later
//! The SQL that composes a STACK of heads into one set of views, shared by
//! every reader: `ros-madair-duck` runs it natively, `ros-madair-wasm` hands it
//! to duckdb-wasm. Nothing here executes SQL.
//!
//! # The rule
//!
//! Layers are ranked base first. Each layer declares how it composes with the
//! layers below it ([`LayerCompose`], from its manifest; absent = edit). A row
//! of layer `j` is in the composed view unless some HIGHER layer `k` hides it:
//!
//! - `k` an **edit** layer: it hides every row of a `(resource, nodegroup)`
//!   pair it holds a tile for (or, for a derived store, a row of the same
//!   store for);
//! - `k` a **contributing** layer: it hides the rows of a TILE it restates —
//!   the same `(resource, tile id)` — and, for a nodegroup it declares
//!   cardinality-1, the rows of the tile it supersedes: the pair, for a
//!   top-level nodegroup; the tile under the same parent tile, for a nested
//!   one (found by [`Stack::prepare_sql`], see below).
//!
//! Each higher layer hides by its own rule, independently, so a stack may mix
//! the two. [`hides`] is the ONE place a layer's mode becomes key sets — the
//! set form of [`LayerCompose::mode_for`]. A scheme that decides per
//! `(resource, nodegroup)` (a layer marking the pairs it restates) changes
//! those two functions and nothing that calls them.
//!
//! # The shape of the SQL
//!
//! No window over the base: each layer anti-joins the SMALL key sets of the
//! layers above it, so a layer keeps its own pushable filters
//! (`docs/design/facets.md`). A stack with no contributing layer produces
//! the statements the readers ran before the mode existed.
//!
//! # The nested cardinality-1 probe
//!
//! A derived store's row carries its tile id but not its tile's parent, so
//! "the lower tile under the same parent" cannot be anti-joined directly. When
//! (and only when) a contributing layer declares nested cardinality-1
//! nodegroups, [`Stack::prepare_sql`] returns statements that build the temp
//! table [`HIDDEN_TILES`] — the lower layers' tiles such a layer supersedes —
//! and every view of the stack anti-joins it by `(resource, tile id)`. Run them
//! BEFORE creating the views. The first statement reads only the contributing
//! layer; the second probes the lower layers' tile keys for those nodegroups
//! and reads nothing of them when the contributing layer holds no such tile.

use ros_madair_handlers::compose::{ComposeMode, LayerCompose};

use crate::sql_lit;

/// The temp table of lower-layer tiles hidden by a contributing layer's nested
/// cardinality-1 rule: `(layer INTEGER, resource_id VARCHAR, tile_id VARCHAR)`,
/// `layer` being the rank of the layer that HOLDS the hidden tile.
pub const HIDDEN_TILES: &str = "_rm_hidden_tiles";
const NESTED_KEYS: &str = "_rm_nested_keys";

/// One layer of a stack.
#[derive(Debug, Clone, Default)]
pub struct Layer {
    /// Precedence, base lowest. Unique within a stack.
    pub rank: usize,
    /// The layer's declaration (`manifest.compose`; absent = edit).
    pub compose: LayerCompose,
    /// Table-source expression over the layer's tiles (`read_parquet(…)`), if
    /// it has any.
    pub tiles: Option<String>,
}

/// A stack of layers, in any order (they are composed by `rank`).
#[derive(Debug, Clone, Default)]
pub struct Stack {
    layers: Vec<Layer>,
}

/// The column names a derived store uses for its tile's keys.
#[derive(Debug, Clone, Copy)]
pub struct StoreKeys<'a> {
    pub resource: &'a str,
    pub nodegroup: &'a str,
    /// The tile id column; `None` for a store (or one layer's file of it) that
    /// does not carry one.
    pub tile: Option<&'a str>,
}

/// The tile keys of the tile stores themselves.
pub const TILE_KEYS: StoreKeys<'static> = StoreKeys {
    resource: "resource_id",
    nodegroup: "nodegroup_id",
    tile: Some("tileid"),
};
/// `concept_index` and `ordered_index`.
pub const MELT_KEYS: StoreKeys<'static> = StoreKeys {
    resource: "resource_id",
    nodegroup: "nodegroup_id",
    tile: Some("tile_id"),
};
/// `edges` and `edges_rev`.
pub const EDGE_KEYS: StoreKeys<'static> = StoreKeys {
    resource: "src_resource",
    nodegroup: "src_nodegroup",
    tile: Some("src_tile"),
};

/// What one layer hides in the layers below it: `SELECT`s yielding
/// `(_rm_r, _rm_ng)` pairs, and `SELECT`s yielding `(_rm_r, _rm_t)` tiles.
#[derive(Debug, Default)]
pub struct Hides {
    pub pairs: Vec<String>,
    pub tiles: Vec<String>,
}

fn in_list(ids: &[String]) -> String {
    ids.iter()
        .map(|id| format!("'{}'", sql_lit(id)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// THE resolution of a layer's mode into what it hides below it — the set form
/// of [`LayerCompose::mode_for`]. `src` is a relation of the layer keyed by
/// `keys`: its tiles ([`TILE_KEYS`]), or its rows of a derived store (a layer
/// may hold derived rows without the tile: an edge-only overlay, a slice's
/// reference-grade resources).
///
/// The nested cardinality-1 rule is not here: it needs the lower layers' tiles
/// and is served from [`HIDDEN_TILES`].
pub fn hides(compose: &LayerCompose, src: &str, keys: StoreKeys<'_>) -> Hides {
    let (r, ng) = (keys.resource, keys.nodegroup);
    let mut out = Hides::default();
    // A per-pair scheme would emit BOTH forms here, each restricted to the
    // pairs it applies to. Today the layer's one mode covers every pair.
    match compose.mode {
        ComposeMode::Edit => {
            out.pairs
                .push(format!("SELECT {r} AS _rm_r, {ng} AS _rm_ng FROM {src}"));
        }
        ComposeMode::Contribute => {
            if let Some(tile) = keys.tile {
                out.tiles
                    .push(format!("SELECT {r} AS _rm_r, {tile} AS _rm_t FROM {src}"));
            } else {
                // No tile id to compose by: the layer's rows replace the pair.
                out.pairs
                    .push(format!("SELECT {r} AS _rm_r, {ng} AS _rm_ng FROM {src}"));
            }
            if keys.tile.is_some() && !compose.single_nodegroups.is_empty() {
                out.pairs.push(format!(
                    "SELECT {r} AS _rm_r, {ng} AS _rm_ng FROM {src} WHERE {ng} IN ({})",
                    in_list(&compose.single_nodegroups)
                ));
            }
        }
    }
    out
}

impl Stack {
    pub fn new(mut layers: Vec<Layer>) -> Self {
        layers.sort_by_key(|l| l.rank);
        Self { layers }
    }

    /// A stack of edit layers over per-layer tile sources — what a reader that
    /// knows no declarations composes.
    pub fn edit(tiles: &[(usize, String)]) -> Self {
        Self::new(
            tiles
                .iter()
                .map(|(rank, src)| Layer {
                    rank: *rank,
                    compose: LayerCompose::default(),
                    tiles: Some(src.clone()),
                })
                .collect(),
        )
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// Some layer above the lowest can contribute, so the tile-keyed form of
    /// the views is needed.
    pub fn any_contributing(&self) -> bool {
        self.layers.iter().skip(1).any(|l| l.compose.contributes())
    }

    /// Whether the views read [`HIDDEN_TILES`]: a contributing layer above the
    /// lowest declares nested cardinality-1 nodegroups and has tiles.
    pub fn uses_hidden_tiles(&self) -> bool {
        self.layers.iter().skip(1).any(|l| {
            l.compose.contributes()
                && !l.compose.single_nested_nodegroups.is_empty()
                && l.tiles.is_some()
        })
    }

    /// The statements that build [`HIDDEN_TILES`], to run in order BEFORE the
    /// views are created. Empty when the stack does not need it.
    pub fn prepare_sql(&self) -> Vec<String> {
        if !self.uses_hidden_tiles() {
            return Vec::new();
        }
        // 1. The nested cardinality-1 scopes the contributing layers hold
        //    (reads only those layers).
        let keys: Vec<String> = self
            .layers
            .iter()
            .skip(1)
            .filter(|l| l.compose.contributes() && !l.compose.single_nested_nodegroups.is_empty())
            .filter_map(|l| {
                let tiles = l.tiles.as_ref()?;
                Some(format!(
                    "SELECT DISTINCT {rank} AS layer, resource_id, nodegroup_id, parenttile_id, \
                            tileid \
                     FROM {tiles} WHERE nodegroup_id IN ({list})",
                    rank = l.rank,
                    list = in_list(&l.compose.single_nested_nodegroups)
                ))
            })
            .collect();
        let mut out = vec![format!(
            "CREATE OR REPLACE TEMP TABLE {NESTED_KEYS} AS {};",
            keys.join(" UNION ALL ")
        )];
        // 2. The lower layers' tiles in those scopes under another tile id. The
        //    `nodegroup_id IN (…)` literal lets a partitioned or
        //    nodegroup-ordered tile store prune; an empty key table reads none.
        let all_nested: std::collections::BTreeSet<&String> = self
            .layers
            .iter()
            .skip(1)
            .filter(|l| l.compose.contributes())
            .flat_map(|l| l.compose.single_nested_nodegroups.iter())
            .collect();
        let list = all_nested
            .iter()
            .map(|id| format!("'{}'", sql_lit(id)))
            .collect::<Vec<_>>()
            .join(", ");
        let probes: Vec<String> = self
            .layers
            .iter()
            .filter(|l| {
                self.layers
                    .iter()
                    .any(|k| k.rank > l.rank && k.compose.contributes())
            })
            .filter_map(|l| {
                let tiles = l.tiles.as_ref()?;
                Some(format!(
                    "SELECT DISTINCT {rank} AS layer, b.resource_id, b.tileid AS tile_id \
                     FROM {tiles} b JOIN {NESTED_KEYS} k \
                       ON k.resource_id = b.resource_id AND k.nodegroup_id = b.nodegroup_id \
                      AND k.parenttile_id IS NOT DISTINCT FROM b.parenttile_id \
                     WHERE b.nodegroup_id IN ({list}) AND k.layer > {rank} \
                       AND b.tileid IS DISTINCT FROM k.tileid",
                    rank = l.rank
                ))
            })
            .collect();
        out.push(if probes.is_empty() {
            format!(
                "CREATE OR REPLACE TEMP TABLE {HIDDEN_TILES} AS \
                 SELECT 0 AS layer, NULL::VARCHAR AS resource_id, NULL::VARCHAR AS tile_id \
                 WHERE false;"
            )
        } else {
            format!(
                "CREATE OR REPLACE TEMP TABLE {HIDDEN_TILES} AS {};",
                probes.join(" UNION ALL ")
            )
        });
        out.push(format!("DROP TABLE {NESTED_KEYS};"));
        out
    }

    /// What the layers above `rank` hide in a store keyed by `keys`, given the
    /// `(rank, source)` of the layers that hold the SAME store (`own`; empty
    /// for a store whose own keys never hide, like the text postings).
    pub(crate) fn hidden_above(
        &self,
        rank: usize,
        keys: StoreKeys<'_>,
        own: &[(usize, String)],
    ) -> Hides {
        let mut all = Hides::default();
        for (r, src) in own.iter().filter(|(r, _)| *r > rank) {
            let compose = self
                .layers
                .iter()
                .find(|l| l.rank == *r)
                .map(|l| l.compose.clone())
                .unwrap_or_default();
            let h = hides(&compose, src, keys);
            all.pairs.extend(h.pairs);
            all.tiles.extend(h.tiles);
        }
        for layer in self.layers.iter().filter(|l| l.rank > rank) {
            if let Some(tiles) = &layer.tiles {
                // The hiding layer's tiles always carry a tile id; the hidden
                // store may not, in which case it is hidden by pair.
                let by = StoreKeys {
                    tile: keys.tile.and(TILE_KEYS.tile),
                    ..TILE_KEYS
                };
                let h = hides(&layer.compose, tiles, by);
                all.pairs.extend(h.pairs);
                all.tiles.extend(h.tiles);
            }
        }
        if keys.tile.is_some()
            && self.uses_hidden_tiles()
            && self
                .layers
                .iter()
                .any(|l| l.rank > rank && l.compose.contributes())
        {
            all.tiles.push(format!(
                "SELECT resource_id AS _rm_r, tile_id AS _rm_t FROM {HIDDEN_TILES} \
                 WHERE layer = {rank}"
            ));
        }
        all
    }

    /// One layer's rows of a store minus what the layers above hide: the
    /// `FROM … [LEFT JOIN …] [WHERE …]` tail after `SELECT <cols>`, and the
    /// extra conditions (already `AND`-joinable). `alias` names the layer's
    /// rows.
    fn anti_join(&self, h: &Hides, keys: StoreKeys<'_>, alias: &str) -> (String, Vec<String>) {
        let mut joins = String::new();
        let mut conds = Vec::new();
        if !h.pairs.is_empty() {
            joins.push_str(&format!(
                " LEFT JOIN (SELECT DISTINCT _rm_r, _rm_ng FROM ({})) h \
                 ON h._rm_r = {alias}.{r} AND h._rm_ng = {alias}.{ng}",
                h.pairs.join(" UNION ALL "),
                r = keys.resource,
                ng = keys.nodegroup
            ));
            conds.push("h._rm_r IS NULL".to_string());
        }
        if let (false, Some(tile)) = (h.tiles.is_empty(), keys.tile) {
            joins.push_str(&format!(
                " LEFT JOIN (SELECT DISTINCT _rm_r, _rm_t FROM ({})) ht \
                 ON ht._rm_r = {alias}.{r} AND ht._rm_t = {alias}.{tile}",
                h.tiles.join(" UNION ALL "),
                r = keys.resource
            ));
            conds.push("ht._rm_r IS NULL".to_string());
        }
        (joins, conds)
    }

    /// The composed `tiles` view. With no contributing layer this is exactly
    /// [`shadow_set_union`] on `(resource_id, nodegroup_id)`.
    pub fn tiles_select(&self) -> String {
        let tiles: Vec<(usize, String)> = self
            .layers
            .iter()
            .filter_map(|l| Some((l.rank, l.tiles.clone()?)))
            .collect();
        if !self.any_contributing() {
            return shadow_set_union(&tiles, &["resource_id", "nodegroup_id"], "*");
        }
        tiles
            .iter()
            .map(|(rank, src)| {
                let h = self.hidden_above(*rank, TILE_KEYS, &[]);
                let (joins, conds) = self.anti_join(&h, TILE_KEYS, "base");
                if conds.is_empty() {
                    format!("SELECT * FROM {src} base")
                } else {
                    format!(
                        "SELECT base.* FROM {src} base{joins} WHERE {}",
                        conds.join(" AND ")
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("\nUNION ALL BY NAME\n")
    }

    /// A store DERIVED from tiles (`concept_index`, `ordered_index`, `edges`,
    /// `edges_rev`), composed: `layers` are the `(rank, source)` of the layers
    /// that hold it. A layer's row is hidden with the tile it came from, and by
    /// a higher layer's rows of the same store.
    ///
    /// Why the tile keys too: a derived store has a row only where the tile HAS
    /// a value. An overlay that re-emits a tile with the value cleared writes
    /// the tile but no derived row, so hiding on the store's own keys alone
    /// would leave the lower layer's stale row visible.
    ///
    /// The anti-join is a `LEFT JOIN (SELECT DISTINCT …) … IS NULL`, not a
    /// correlated `NOT EXISTS`: same rows, but one hash join built on the small
    /// higher-layer key set (`docs/design/facets.md`).
    pub fn derived_select(
        &self,
        layers: &[(usize, String)],
        keys: StoreKeys<'_>,
        cols: &str,
    ) -> String {
        let mut sorted = layers.to_vec();
        sorted.sort_by_key(|(r, _)| *r);
        sorted
            .iter()
            .map(|(rank, src)| {
                let h = self.hidden_above(*rank, keys, &sorted);
                let (joins, conds) = self.anti_join(&h, keys, "base");
                if conds.is_empty() {
                    // Exactly `shadow_set_union`'s text: a one-layer reader is unchanged.
                    format!("SELECT {cols} FROM {src} base")
                } else {
                    // `*` must not pick up the join's key columns.
                    let cols = if cols == "*" { "base.*" } else { cols };
                    format!(
                        "SELECT {cols} FROM {src} base{joins} WHERE {}",
                        conds.join(" AND ")
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("\nUNION ALL BY NAME\n")
    }
}

/// Compose layers keeping every row of the HIGHEST-ranked layer that carries
/// each `keys` tuple — the same winning-layer semantics as a
/// `max(_layer) OVER (PARTITION BY keys)` window, but WITHOUT a window over the
/// base. The composition of the stores keyed by RESOURCE alone (`resources`,
/// `grid`), whose topmost row wins whatever the layers' modes, and of the tiles
/// of a stack with no contributing layer.
///
/// Why not the window: a window partitioned by `keys` blocks predicate pushdown
/// for any filter that is NOT one of `keys` (pushing it would change which layer
/// wins per partition). So a selective cross-layer query — a spatial box, a
/// `Concept` semijoin, an `OnLink` target filter — full-scans the whole base to
/// resolve the window before filtering (measured ~50× on a selective edge
/// probe). Instead, each layer anti-joins only against the (small) set of keys
/// that HIGHER layers redefine: overlays are tiny, so the base's anti-join build
/// side is tiny AND the base keeps its own pushable filters. Equivalent output
/// (topmost layer per key wins, all its rows kept), pruning preserved.
///
/// `cols` is the projected column list; `keys` the shadow key columns. A single
/// layer yields a bare scan (no shadowing).
pub fn shadow_set_union(layers: &[(usize, String)], keys: &[&str], cols: &str) -> String {
    let mut sorted = layers.to_vec();
    sorted.sort_by_key(|(r, _)| *r);
    let key_proj = keys.join(", ");
    sorted
        .iter()
        .enumerate()
        .map(|(i, (_r, src))| {
            let higher = &sorted[i + 1..];
            if higher.is_empty() {
                format!("SELECT {cols} FROM {src} base")
            } else {
                let higher_keys = higher
                    .iter()
                    .map(|(_, g)| format!("SELECT {key_proj} FROM {g}"))
                    .collect::<Vec<_>>()
                    .join(" UNION ALL ");
                let on = keys
                    .iter()
                    .map(|k| format!("h.{k} = base.{k}"))
                    .collect::<Vec<_>>()
                    .join(" AND ");
                format!(
                    "SELECT {cols} FROM {src} base \
                     WHERE NOT EXISTS (SELECT 1 FROM ({higher_keys}) h WHERE {on})"
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\nUNION ALL BY NAME\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(rank: usize, mode: ComposeMode, single: &[&str], nested: &[&str]) -> Layer {
        Layer {
            rank,
            compose: LayerCompose {
                mode,
                single_nodegroups: single.iter().map(|s| s.to_string()).collect(),
                single_nested_nodegroups: nested.iter().map(|s| s.to_string()).collect(),
            },
            tiles: Some(format!("t{rank}")),
        }
    }

    #[test]
    fn an_edit_stack_is_the_statement_readers_always_ran() {
        let stack = Stack::edit(&[(0, "t0".into()), (1, "t1".into())]);
        assert!(!stack.any_contributing());
        assert!(stack.prepare_sql().is_empty());
        assert_eq!(
            stack.tiles_select(),
            shadow_set_union(
                &[(0, "t0".into()), (1, "t1".into())],
                &["resource_id", "nodegroup_id"],
                "*"
            )
        );
        let edges = stack.derived_select(&[(0, "e0".into()), (1, "e1".into())], EDGE_KEYS, "*");
        assert_eq!(
            edges,
            "SELECT base.* FROM e0 base \
             LEFT JOIN (SELECT DISTINCT _rm_r, _rm_ng FROM (\
             SELECT src_resource AS _rm_r, src_nodegroup AS _rm_ng FROM e1 UNION ALL \
             SELECT resource_id AS _rm_r, nodegroup_id AS _rm_ng FROM t1)) h \
             ON h._rm_r = base.src_resource AND h._rm_ng = base.src_nodegroup \
             WHERE h._rm_r IS NULL\nUNION ALL BY NAME\nSELECT * FROM e1 base"
        );
    }

    #[test]
    fn a_contributing_layer_hides_by_tile_and_by_its_single_nodegroups() {
        let stack = Stack::new(vec![
            layer(0, ComposeMode::Edit, &[], &[]),
            layer(1, ComposeMode::Contribute, &["one"], &[]),
        ]);
        assert!(stack.any_contributing());
        assert!(!stack.uses_hidden_tiles());
        let tiles = stack.tiles_select();
        assert!(
            tiles.contains("SELECT resource_id AS _rm_r, tileid AS _rm_t FROM t1"),
            "{tiles}"
        );
        assert!(
            tiles.contains("FROM t1 WHERE nodegroup_id IN ('one')"),
            "{tiles}"
        );
        assert!(!tiles.contains("OVER ("), "no window: {tiles}");
        // The base under an edit layer above a contributing one is hidden by both.
        let stack = Stack::new(vec![
            layer(0, ComposeMode::Edit, &[], &[]),
            layer(1, ComposeMode::Contribute, &[], &[]),
            layer(2, ComposeMode::Edit, &[], &[]),
        ]);
        let base = stack.tiles_select();
        let base = base.split("UNION ALL BY NAME").next().unwrap();
        assert!(
            base.contains("_rm_t FROM t1") && base.contains("_rm_ng FROM t2"),
            "{base}"
        );
    }

    #[test]
    fn nested_single_nodegroups_are_probed_once() {
        let stack = Stack::new(vec![
            layer(0, ComposeMode::Edit, &[], &[]),
            layer(1, ComposeMode::Contribute, &[], &["kid"]),
        ]);
        assert!(stack.uses_hidden_tiles());
        let prep = stack.prepare_sql();
        assert_eq!(prep.len(), 3);
        assert!(
            prep[0].contains("FROM t1 WHERE nodegroup_id IN ('kid')"),
            "{}",
            prep[0]
        );
        assert!(
            prep[1].contains("FROM t0 b JOIN _rm_nested_keys"),
            "{}",
            prep[1]
        );
        assert!(
            !prep[1].contains("FROM t1 b"),
            "the top layer hides nothing of itself"
        );
        assert!(stack.tiles_select().contains(HIDDEN_TILES));
        // A store with no tile id falls back to the pair.
        let keys = StoreKeys {
            tile: None,
            ..MELT_KEYS
        };
        let h = stack.hidden_above(0, keys, &[]);
        assert!(h.tiles.is_empty(), "{h:?}");
        assert_eq!(
            h.pairs,
            ["SELECT resource_id AS _rm_r, nodegroup_id AS _rm_ng FROM t1"]
        );
    }
}
