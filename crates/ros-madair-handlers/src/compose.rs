// SPDX-License-Identifier: AGPL-3.0-or-later
//! How a stacked head composes with the layers below it: the declaration a
//! head's manifest carries (`compose`), the one function that resolves it for a
//! `(resource, nodegroup)` pair, and the in-memory composition of one
//! resource's tiles. The SQL form of the same rule is
//! `ros_madair_compile::layering`. Re-exported by `ros-madair-format`.
//!
//! PROVISIONAL: see `docs/design/layer-composition.md`.

use serde::{Deserialize, Serialize};

/// How a layer's tiles combine with the tiles of the layers below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComposeMode {
    /// The layer REPLACES: where it holds any tile for a
    /// `(resource_id, nodegroup_id)` pair, every lower layer's tiles for that
    /// pair are hidden. The only way a stack removes an entry. The default.
    #[default]
    Edit,
    /// The layer ADDS, by tile, as alizarin's `compose_resource_across_layers`
    /// does: its tiles are unioned with the layers below; a tile with the same
    /// tile id as a lower one replaces it; a cardinality-1 nodegroup keeps only
    /// the topmost tile per `(nodegroup, parent tile)`.
    Contribute,
}

/// What a tile's nodegroup means for composition under
/// [`ComposeMode::Contribute`] — see [`LayerCompose::scope_of`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposeScope {
    /// Cardinality-n: tiles with distinct ids all survive.
    Many,
    /// Cardinality-1 with no parent nodegroup: one tile per resource.
    Single,
    /// Cardinality-1 under a parent nodegroup: one tile per parent tile.
    SingleNested,
}

/// A head's declaration of how it composes when stacked (`manifest.compose`).
///
/// A contributing layer must tell the reader which nodegroups are
/// cardinality-1, because the reader composes a stack without a graph: the
/// emitter writes them here from the graphs it emitted with. A nodegroup in
/// neither list is treated as cardinality-n.
///
/// PROVISIONAL. The mode is per layer. The owner's reservation is that the need
/// may be per `(resource, nodegroup)`; every reader therefore asks
/// [`mode_for`](Self::mode_for) rather than reading `mode`, so a scheme that
/// marks individual pairs can answer there without the callers changing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LayerCompose {
    pub mode: ComposeMode,
    /// Cardinality-1 nodegroups with no parent nodegroup, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub single_nodegroups: Vec<String>,
    /// Cardinality-1 nodegroups that have a parent nodegroup, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub single_nested_nodegroups: Vec<String>,
}

impl LayerCompose {
    /// The declaration of a head whose manifest says nothing: `Edit`.
    pub fn edit() -> Self {
        Self::default()
    }

    /// THE resolution of the mode: how this layer composes its tiles of
    /// `nodegroup_id` for `resource_id` with the layers below. Today the answer
    /// is the layer's one mode whatever the pair; the arguments are the seam for
    /// a per-pair scheme (a layer marking the pairs it restates). The SQL the
    /// readers build is the set form of this function
    /// (`ros_madair_compile::layering::hides`); the two must be changed together.
    pub fn mode_for(&self, _resource_id: &str, _nodegroup_id: &str) -> ComposeMode {
        self.mode
    }

    /// Whether [`mode_for`](Self::mode_for) can answer `Contribute` for any pair.
    pub fn contributes(&self) -> bool {
        self.mode == ComposeMode::Contribute
    }

    /// The composition scope of `nodegroup_id` as this layer declared it.
    pub fn scope_of(&self, nodegroup_id: &str) -> ComposeScope {
        if self.single_nodegroups.iter().any(|n| n == nodegroup_id) {
            ComposeScope::Single
        } else if self
            .single_nested_nodegroups
            .iter()
            .any(|n| n == nodegroup_id)
        {
            ComposeScope::SingleNested
        } else {
            ComposeScope::Many
        }
    }
}

/// One tile as layer composition sees it: its keys, and whatever the caller
/// carries along.
#[derive(Debug, Clone)]
pub struct ComposeTile<T> {
    pub nodegroup_id: String,
    pub tile_id: Option<String>,
    pub parent_tile_id: Option<String>,
    pub tile: T,
}

/// The key of a cardinality-1 scope: a top-level nodegroup is one scope per
/// resource whatever parent its tiles name (the SQL form keys it on the pair);
/// a nested one is a scope per parent tile id. The two cannot collide: the
/// nested key carries a marker.
fn scope_key<T>(scope: ComposeScope, t: &ComposeTile<T>) -> (String, Option<String>) {
    match scope {
        ComposeScope::SingleNested => (
            t.nodegroup_id.clone(),
            Some(format!("p:{}", t.parent_tile_id.as_deref().unwrap_or(""))),
        ),
        _ => (t.nodegroup_id.clone(), None),
    }
}

/// Compose ONE resource's tiles across a stack, in memory: the same rule the
/// layered views apply in SQL, for the callers that hold tiles rather than
/// views (`hydrate_layers`, `DuckReader::resource_tiles`).
///
/// `layers` is base first: each layer's declaration and its tiles of the
/// resource. A tile of layer `j` is hidden when some higher layer `k`:
///
/// - is an EDIT layer for the pair and holds any tile of the tile's nodegroup;
/// - is a CONTRIBUTING layer for the pair and holds a tile with the same tile
///   id, or — the nodegroup being cardinality-1 by `k`'s declaration — a tile
///   of the same nodegroup under the same parent tile id.
///
/// A surviving tile whose parent was hidden by a contributing layer's
/// cardinality-1 rule is re-parented onto the tile that replaced it (alizarin's
/// `unify_cardinality_one_tiles`). Returned topmost layer first, each layer's
/// tiles in the order given.
pub fn compose_resource_tiles<T>(
    resource_id: &str,
    layers: Vec<(&LayerCompose, Vec<ComposeTile<T>>)>,
) -> Vec<ComposeTile<T>> {
    use std::collections::{HashMap, HashSet};
    // What each layer hides below it.
    struct Hides {
        pairs: HashSet<String>,
        tiles: HashSet<String>,
        // (nodegroup, parent tile) -> the tile id holding the scope.
        scopes: HashMap<(String, Option<String>), Option<String>>,
    }
    let hides: Vec<Hides> = layers
        .iter()
        .map(|(decl, tiles)| {
            let mut h = Hides {
                pairs: HashSet::new(),
                tiles: HashSet::new(),
                scopes: HashMap::new(),
            };
            for t in tiles {
                match decl.mode_for(resource_id, &t.nodegroup_id) {
                    ComposeMode::Edit => {
                        h.pairs.insert(t.nodegroup_id.clone());
                    }
                    ComposeMode::Contribute => {
                        if let Some(id) = &t.tile_id {
                            h.tiles.insert(id.clone());
                        }
                        match decl.scope_of(&t.nodegroup_id) {
                            ComposeScope::Many => {}
                            scope => {
                                h.scopes
                                    .entry(scope_key(scope, t))
                                    .or_insert_with(|| t.tile_id.clone());
                            }
                        }
                    }
                }
            }
            h
        })
        .collect();
    let mut redirect: HashMap<String, String> = HashMap::new();
    let mut out: Vec<ComposeTile<T>> = Vec::new();
    let mut kept: Vec<Vec<ComposeTile<T>>> = Vec::with_capacity(layers.len());
    for (j, (_, tiles)) in layers.into_iter().enumerate() {
        let mut keep = Vec::new();
        'tile: for t in tiles {
            // Topmost hiding layer first, so a redirect names the topmost holder.
            for h in hides[j + 1..].iter().rev() {
                if h.pairs.contains(&t.nodegroup_id) {
                    continue 'tile;
                }
                if t.tile_id.as_ref().is_some_and(|id| h.tiles.contains(id)) {
                    continue 'tile;
                }
                // The scope is read as the HIDING layer declared it; both of a
                // nodegroup's possible keys are tried.
                let holder = [ComposeScope::Single, ComposeScope::SingleNested]
                    .into_iter()
                    .find_map(|scope| h.scopes.get(&scope_key(scope, &t)));
                if let Some(holder) = holder {
                    if let (Some(old), Some(new)) = (&t.tile_id, holder) {
                        redirect.insert(old.clone(), new.clone());
                    }
                    continue 'tile;
                }
            }
            keep.push(t);
        }
        kept.push(keep);
    }
    for keep in kept.into_iter().rev() {
        out.extend(keep);
    }
    for t in &mut out {
        // Follow a chain (the replacing tile may itself have been superseded),
        // bounded by the number of layers.
        for _ in 0..hides.len() {
            match t.parent_tile_id.as_ref().and_then(|p| redirect.get(p)) {
                Some(new) if Some(new) != t.parent_tile_id.as_ref() => {
                    t.parent_tile_id = Some(new.clone());
                }
                _ => break,
            }
        }
    }
    out
}
