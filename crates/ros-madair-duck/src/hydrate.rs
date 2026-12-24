// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tile-graph **hydration** — the part Parquet does not give: turn a set of
//! already-recovered `StaticTile`s into a schema-aware, label-resolved JSON tree.
//!
//! The `DuckReader` read path resolves a resource to its tiles out of the Parquet
//! `data` column and gathers concept labels from the catalog, then hands both to
//! [`hydrate_tiles_with_labels`], which renders the Arches tile graph through
//! alizarin's Display-mode tree builder. (This used to live in the now-deleted
//! `ros-madair-read` crate; it is alizarin tree-building, not DuckDB, but the
//! duck read path is its only consumer, so it lives here.)

use std::collections::HashMap;

use alizarin_core::graph::{GraphLookup, StaticResourceMetadata};
use alizarin_core::json_conversion::resource_tiles_to_tree_with_context;
use alizarin_core::type_serialization::{
    ExternalResolver, ResourceDisplayResolver, SerializationContext, SerializationOptions,
};
use alizarin_core::StaticTile;
use ros_madair_handlers::default_registry;

/// Hydrate tiles into a schema-aware **display** JSON tree with reference/concept
/// labels resolved, rendered against a language preference chain. Returns the
/// hydration error message as a `String` (the caller wraps it into `DuckError`).
///
/// `labels` is a `uuid -> label` map (the duck read path builds it from the
/// concept catalog). Rendering runs through alizarin's Display-mode tree builder:
/// `concept`/`concept-list` resolve via the built-in serializer, and `reference`
/// through the CLM handler in [`default_registry`] — both driven by the one
/// [`VocabResolver`]. Resolution happens inside the tree build; nothing
/// re-interprets the tree afterward.
///
/// The descriptor (the resource `name`) is re-derived from *these* tiles rather
/// than read from a stored copy — which is what makes composed views correct: a
/// caller that passes the merged tiles gets the merged descriptor.
///
/// `graph` must be the model these tiles belong to, with `build_indices()`
/// already called — the substrate does not carry the schema; the caller ships it.
///
/// The tiles are taken BY VALUE and handed on to alizarin's tree builder, which
/// would otherwise clone each one (about a tenth of a hydrate when alizarin
/// measured it). A caller that still needs its tiles clones them itself.
///
/// For `languages`, pass a single-element slice (e.g. `&["en"]`) for one language, or an ordered
/// chain (e.g. `&["gd", "ga", "en"]`) for controlled fallback; an empty slice
/// defaults to `en`.
pub fn hydrate_tiles_with_labels(
    tiles: Vec<StaticTile>,
    uuid: &str,
    graph: &impl GraphLookup,
    labels: &HashMap<String, String>,
    languages: &[&str],
) -> Result<serde_json::Value, String> {
    let metadata = build_metadata(uuid, graph, &tiles);
    let resolver = VocabResolver { labels };
    // Render-summary: resolve resource-instance link display names from the `__cache`
    // the emitter materialised into the `data` column (via alizarin's
    // `populate_caches`), so a related resource's title renders WITHOUT a second
    // query to fetch that target — the anti-N+1 the static substrate needs.
    let link_resolver = CacheResolver {
        titles: collect_cache_titles(&tiles, languages),
    };
    let registry = default_registry();
    // `options` carries mode + the language preference chain; `ctx` carries the
    // resolvers/registry. `resource_resolver` now resolves link titles from the
    // carried `__cache` (above). A flat label per concept, so the concept resolver
    // ignores language; the chain only selects among i18n string datatypes.
    let options = SerializationOptions::display_seq(languages.iter().copied());
    let ctx = SerializationContext {
        node_config: None,
        external_resolver: Some(&resolver),
        // concept_lookup threads emit-side concept identity; the hydration path
        // resolves concepts via `external_resolver`, so None.
        concept_lookup: None,
        resource_resolver: Some(&link_resolver),
        extension_registry: Some(&registry),
    };
    resource_tiles_to_tree_with_context(tiles, &metadata, graph, &options, &ctx)
}

/// Build the resource metadata (descriptor re-derived from *these* tiles) — see
/// [`hydrate_tiles_with_labels`] for why the descriptor is recomputed here rather
/// than read from a stored copy.
fn build_metadata(
    uuid: &str,
    graph: &impl GraphLookup,
    tiles: &[StaticTile],
) -> StaticResourceMetadata {
    let descriptors = graph.build_descriptors(tiles);
    StaticResourceMetadata {
        graph_id: graph.graph_id().to_string(),
        name: descriptors.name().unwrap_or_default().to_string(),
        descriptors,
        resourceinstanceid: uuid.to_string(),
        publication_id: None,
        principaluser_id: None,
        legacyid: None,
        graph_publication_id: None,
        createdtime: None,
        lastmodified: None,
        // alizarin 2.0 lifecycle fields: synthesized metadata carries no stored
        // state and no composed-layer conflict → initial state.
        resource_instance_lifecycle_state_id: None,
        lifecycle_state_conflict: Vec::new(),
    }
}

/// Resolves concept / reference list-item UUIDs to display labels from a flat
/// `uuid -> label` map. Language-agnostic: one label per concept, so the
/// collection and language arguments are ignored.
struct VocabResolver<'a> {
    labels: &'a HashMap<String, String>,
}

impl ExternalResolver for VocabResolver<'_> {
    fn resolve_concept(
        &self,
        _collection: &str,
        concept_id: &str,
        _language: &str,
    ) -> Option<String> {
        self.labels.get(concept_id).cloned()
    }
}

/// Resolves a linked resource's UUID to its display title from the `__cache`
/// slices the emitter carried in the tile `data`. This is what lets a
/// resource-instance render its target's name from the one `data` fetch, with no
/// query to load the target (the static-substrate anti-N+1).
struct CacheResolver {
    titles: HashMap<String, String>,
}

impl ResourceDisplayResolver for CacheResolver {
    fn resolve_resource_display(&self, resource_id: &str, _language: &str) -> Option<String> {
        self.titles.get(resource_id).cloned()
    }
}

/// Collect `resource_id -> title` from every tile's `__cache` slice (the reserved
/// key the emitter wrote into `data`), in either form a head carries it
/// (`ros_madair_handlers::linkcut::cache_entries`); a title falls back to the
/// entry's descriptor name, in the first of `languages`.
fn collect_cache_titles(tiles: &[StaticTile], languages: &[&str]) -> HashMap<String, String> {
    use ros_madair_handlers::linkcut::{cache_entries, entry_title, CACHE_KEY};
    let mut out = HashMap::new();
    for t in tiles {
        let Some(cache) = t.data.get(CACHE_KEY) else {
            continue;
        };
        for e in cache_entries(cache) {
            if let Some((id, title)) = entry_title(e, languages.first().copied()) {
                out.insert(id.to_string(), title);
            }
        }
    }
    out
}
