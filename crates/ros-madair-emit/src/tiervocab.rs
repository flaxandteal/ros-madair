// SPDX-License-Identifier: AGPL-3.0-or-later
//! The tier cut of the VOCABULARY: which rows of the concept catalogue (and so
//! of `concept_labels.parquet`, which is derived from them row for row) a
//! tiered head carries.
//!
//! A tier is absence: a field or model the tier excludes contributes no row to
//! any store. Until this module the vocabulary was the exception — a tiered
//! head carried the whole catalogue, and with it the labels, alternative labels
//! and scope notes of a collection only an excluded field used. An UNTIERED
//! head is not touched by anything here: its catalogue is the whole cache, as
//! it always was, byte for byte.
//!
//! # The kept set
//!
//! A field REMAINS in the tier when its model is not in `exclude_models` and
//! its nodegroup is not in the applied `exclude_nodegroups` (the listed
//! nodegroups with every nodegroup below them — the same test the tile cut
//! applies). A catalogue row — one concept as reached in one
//! collection — is kept when either holds:
//!
//! - **(a) declared**: its collection is declared by a remaining field, as
//!   `config.rdmCollection` or `config.controlledList`
//!   ([`declared_collections`]). The whole collection is kept, used or not: a
//!   remaining field's pick-list is that field's schema.
//! - **(b) observed by a field with no pick-list**: its concept occurs in the
//!   tier's own melted concept store (what the staged rows hold AFTER the row
//!   and field cuts) under a remaining field that declares NO collection the
//!   vocabulary holds ([`open_observations`]), or is an ancestor, in the row's
//!   collection, of one that does. Nothing says which collection such a field
//!   draws from, so the concept keeps its row — and its chain of ancestors —
//!   in EVERY collection that lists it.
//!
//! Everything else is dropped. In particular a concept that a remaining field
//! WITH a pick-list holds keeps its rows in the collections remaining fields
//! declare (rule (a), which keeps those whole) and in no other: if it also
//! sits in a collection that only an excluded field declares, or that no field
//! declares, that row and its ancestors there are not carried. (Before, any
//! observed concept kept its rows in every collection, which told a tier's
//! reader that the other collection exists, what it is called, and where the
//! concept sits in it.)
//!
//! Two consequences, stated plainly:
//!
//! - **What (b) still carries (the residual disclosure).** If a concept held by
//!   a remaining field that declares no collection ALSO sits in a collection
//!   only an excluded field declares, that concept's rows in that collection
//!   (its labels there, and its ancestors there) and the collection's own
//!   label row are in the tiered head. The rest of that collection is not.
//!   Giving the field a collection closes it.
//! - **What the tier alone no longer answers.** Hierarchy belongs to the
//!   vocabulary, not the field: on the full head, `period` under `alloys`
//!   finds a record whose period is `bronze` when Metals lists bronze under
//!   alloys. A tiered head that dropped bronze's Metals row finds nothing
//!   there, and its roll-up has no `alloys` bucket. Through the collections it
//!   kept it answers as the full head does. Stacked with the full head it
//!   answers as the full head (the rows compose; see "Not renumbered").
//!
//! A remaining field whose pick-list is in the vocabulary but whose records
//! hold a concept from OUTSIDE every collection remaining fields declare gets
//! no row for that concept (the value is still in the concept store; it has no
//! label and no place in a hierarchy). A field whose declared collection the
//! vocabulary does not hold at all has no pick-list here and falls under (b).
//!
//! # Not renumbered
//!
//! Surviving rows keep the `dfs_enter` / `dfs_leave` they were given over the
//! whole vocabulary. Gaps are harmless — an interval still contains exactly
//! its kept descendants — and a tiered head stays consistent with a full head
//! of the same vocabulary when the two are layered: the tiered head's rows for
//! a concept are a subset of the full head's, which is what the reader's
//! layered `concepts` view takes for one numbering.
//!
//! # `value_ids`
//!
//! A catalogue row lists every label value id of its concept, from every
//! collection. In a tiered head a value id that only a DROPPED collection's
//! row would have contributed is removed from the list. A concept kept under
//! (b) keeps every row and so every value id.

use std::collections::{HashMap, HashSet};

use alizarin_core::graph::StaticNode;
use alizarin_core::rdm_cache::RdmCache;

use crate::input::LoadedModel;
use crate::parquet::{ConceptCatalogRow, TierFilter};

/// The collection(s) a node declares: `config.rdmCollection` (alizarin's
/// [`node_collection_id`](alizarin_core::label_resolution::node_collection_id))
/// and `config.controlledList` (the controlled-list reference datatype).
fn node_collections(node: &StaticNode) -> impl Iterator<Item = &str> {
    let controlled = node
        .config
        .get("controlledList")
        .and_then(|v| v.as_str())
        .filter(|id| !id.is_empty());
    alizarin_core::label_resolution::node_collection_id(node)
        .into_iter()
        .chain(controlled)
}

/// Every collection id declared by a field that remains in `tier`: a node of a
/// model the tier does not exclude, in a nodegroup the tier does not exclude.
/// Any datatype — a node that names a collection uses it.
pub(crate) fn declared_collections(models: &[LoadedModel], tier: &TierFilter) -> HashSet<String> {
    let mut out = HashSet::new();
    for m in models {
        if tier.exclude_models.contains(m.graph.graphid.as_str()) {
            continue;
        }
        for node in m.graph.nodes_slice() {
            if node
                .nodegroup_id
                .as_deref()
                .is_some_and(|ng| tier.exclude_nodegroups.contains(ng))
            {
                continue;
            }
            out.extend(node_collections(node).map(str::to_string));
        }
    }
    out
}

/// The concepts held, in the tier's staged concept store, by a remaining field
/// that declares NO collection the vocabulary holds: rule (b) of the module
/// docs. `staged` is the distinct `(model slug, node id, concept id)` of the
/// store, which is already past the row and field cuts; `known` says whether a
/// collection id is in the vocabulary. A row whose model or node cannot be
/// found is treated as such a field (nothing is known of its pick-list).
pub(crate) fn open_observations(
    models: &[LoadedModel],
    staged: &[(String, String, String)],
    known: &dyn Fn(&str) -> bool,
) -> HashSet<String> {
    // (slug, node id) -> whether the node has a pick-list here.
    let mut has_list: HashMap<(&str, &str), bool> = HashMap::new();
    let mut out = HashSet::new();
    for (slug, node_id, concept) in staged {
        let listed = *has_list
            .entry((slug.as_str(), node_id.as_str()))
            .or_insert_with(|| {
                models
                    .iter()
                    .filter(|m| m.slug == *slug)
                    .flat_map(|m| m.graph.nodes_slice())
                    .find(|n| n.nodeid == *node_id)
                    .is_some_and(|n| node_collections(n).any(known))
            });
        if !listed {
            out.insert(concept.clone());
        }
    }
    out
}

/// Cut the full catalogue to the tier's kept set (module docs). `declared` is
/// [`declared_collections`]; `open` is [`open_observations`]: the concepts
/// that keep their rows and ancestors in every collection. Order and DFS
/// numbers of the surviving rows are unchanged.
pub(crate) fn cut_catalog(
    mut rows: Vec<ConceptCatalogRow>,
    cache: &RdmCache,
    declared: &HashSet<String>,
    open: &HashSet<String>,
) -> Vec<ConceptCatalogRow> {
    // (collection, concept) -> the row's parent in that collection's tree.
    let parent: HashMap<(&str, &str), Option<&str>> = rows
        .iter()
        .map(|r| {
            (
                (r.collection_id.as_str(), r.concept_id.as_str()),
                r.parent_id.as_deref(),
            )
        })
        .collect();
    let mut kept: HashSet<(String, String)> = HashSet::new();
    for r in &rows {
        if declared.contains(&r.collection_id) {
            kept.insert((r.collection_id.clone(), r.concept_id.clone()));
        } else if open.contains(&r.concept_id) {
            // The row and its chain of parents in this collection. Stops early
            // where a chain joins one already kept.
            let coll = r.collection_id.as_str();
            let mut at = Some(r.concept_id.as_str());
            while let Some(id) = at {
                if !kept.insert((coll.to_string(), id.to_string())) {
                    break;
                }
                at = parent.get(&(coll, id)).copied().flatten();
            }
        }
    }
    drop(parent);
    rows.retain(|r| kept.contains(&(r.collection_id.clone(), r.concept_id.clone())));

    // value_ids: keep those a KEPT row's collection states for the concept.
    let mut kept_collections: HashMap<&str, Vec<&str>> = HashMap::new();
    for (coll, concept) in &kept {
        kept_collections
            .entry(concept.as_str())
            .or_default()
            .push(coll.as_str());
    }
    for r in &mut rows {
        let colls = kept_collections
            .get(r.concept_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        r.value_ids.retain(|vid| {
            colls.iter().any(|coll| {
                cache
                    .get_collection(coll)
                    .and_then(|c| c.get_concept_id_for_value(vid))
                    == Some(r.concept_id.as_str())
            })
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use alizarin_core::rdm_cache::{RdmCollection, RdmConcept, RdmValue};
    use std::collections::BTreeMap;

    fn concept(coll: &str, id: &str, broader: &[&str], narrower: &[&str]) -> RdmConcept {
        let mut pref_label = BTreeMap::new();
        pref_label.insert(
            "en".to_string(),
            RdmValue::new(format!("v-{coll}-{id}"), id.to_uppercase()),
        );
        RdmConcept {
            id: id.to_string(),
            uri: None,
            pref_label,
            alt_labels: HashMap::new(),
            hidden_labels: HashMap::new(),
            broader: broader.iter().map(|s| s.to_string()).collect(),
            narrower: narrower.iter().map(|s| s.to_string()).collect(),
            scope_note: HashMap::new(),
            scope_notes: HashMap::new(),
            definitions: HashMap::new(),
            sort_order: None,
        }
    }

    fn set(xs: &[&str]) -> HashSet<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    /// ```text
    /// c1: root -> { a -> { x }, b }        c2: other -> { x }, lone        c3: z
    /// ```
    fn cache() -> RdmCache {
        let mut c1 = RdmCollection::new("c1".into());
        c1.add_concept(concept("c1", "root", &[], &["a", "b"]));
        c1.add_concept(concept("c1", "a", &["root"], &["x"]));
        c1.add_concept(concept("c1", "b", &["root"], &[]));
        c1.add_concept(concept("c1", "x", &["a"], &[]));
        let mut c2 = RdmCollection::new("c2".into());
        c2.add_concept(concept("c2", "other", &[], &["x"]));
        c2.add_concept(concept("c2", "x", &["other"], &[]));
        c2.add_concept(concept("c2", "lone", &[], &[]));
        let mut c3 = RdmCollection::new("c3".into());
        c3.add_concept(concept("c3", "z", &[], &[]));
        let mut cache = RdmCache::new();
        cache.add_collection(c1);
        cache.add_collection(c2);
        cache.add_collection(c3);
        cache
    }

    type Shape = Vec<(String, String, i64, i64, Vec<String>)>;
    fn shape(rows: &[ConceptCatalogRow]) -> Shape {
        rows.iter()
            .map(|r| {
                (
                    r.collection_id.clone(),
                    r.concept_id.clone(),
                    r.dfs_enter,
                    r.dfs_leave,
                    r.value_ids.clone(),
                )
            })
            .collect()
    }
    fn pairs(rows: &[ConceptCatalogRow]) -> Vec<(String, String)> {
        let mut p: Vec<_> = rows
            .iter()
            .map(|r| (r.collection_id.clone(), r.concept_id.clone()))
            .collect();
        p.sort();
        p
    }
    fn p(xs: &[(&str, &str)]) -> Vec<(String, String)> {
        xs.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn declared_is_whole_observed_is_the_concept_and_its_ancestors() {
        let cache = cache();
        let full = || crate::parquet::build_concept_catalog(&cache).0;
        let full_shape = shape(&full());

        // Nothing declared, nothing observed: nothing kept.
        assert!(cut_catalog(full(), &cache, &set(&[]), &set(&[])).is_empty());

        // c1 declared: all of c1 and nothing else. `x` is not observed, so its
        // value ids are c1's only.
        let rows = cut_catalog(full(), &cache, &set(&["c1"]), &set(&[]));
        assert_eq!(
            pairs(&rows),
            p(&[("c1", "a"), ("c1", "b"), ("c1", "root"), ("c1", "x")])
        );
        let x = rows.iter().find(|r| r.concept_id == "x").unwrap();
        assert_eq!(x.value_ids, vec!["v-c1-x".to_string()]);
        let full_x = full_shape
            .iter()
            .find(|r| r.0 == "c1" && r.1 == "x")
            .unwrap();
        assert_eq!(full_x.4, vec!["v-c1-x".to_string(), "v-c2-x".to_string()]);
        // Not renumbered: every surviving row has the full catalogue's interval.
        for r in shape(&rows) {
            let f = full_shape
                .iter()
                .find(|f| f.0 == r.0 && f.1 == r.1)
                .unwrap();
            assert_eq!((r.2, r.3), (f.2, f.3));
        }

        // c1 declared, and `x` held only by fields WITH a pick-list (so not
        // open): exactly c1. x's c2 row and `other` above it are not kept, and
        // x's value ids are c1's.
        let rows = cut_catalog(full(), &cache, &set(&["c1"]), &set(&[]));
        assert!(!pairs(&rows).iter().any(|(c, _)| c == "c2"));
        // c1 declared and `x` ALSO held by a field with no pick-list: the
        // fallback adds x and its ancestors in c2, with c2's value id.
        let rows = cut_catalog(full(), &cache, &set(&["c1"]), &set(&["x"]));
        assert_eq!(
            pairs(&rows),
            p(&[
                ("c1", "a"),
                ("c1", "b"),
                ("c1", "root"),
                ("c1", "x"),
                ("c2", "other"),
                ("c2", "x")
            ])
        );
        for r in rows.iter().filter(|r| r.concept_id == "x") {
            assert_eq!(
                r.value_ids,
                vec!["v-c1-x".to_string(), "v-c2-x".to_string()]
            );
        }

        // Nothing declared, `x` open: x and its ancestors in BOTH collections;
        // not `b`, not `lone`, not c3. It keeps every row, so every value id.
        let rows = cut_catalog(full(), &cache, &set(&[]), &set(&["x", "not-in-any"]));
        assert_eq!(
            pairs(&rows),
            p(&[
                ("c1", "a"),
                ("c1", "root"),
                ("c1", "x"),
                ("c2", "other"),
                ("c2", "x")
            ])
        );
        for r in rows.iter().filter(|r| r.concept_id == "x") {
            assert_eq!(
                r.value_ids,
                vec!["v-c1-x".to_string(), "v-c2-x".to_string()]
            );
        }

        // Both: c2 whole, plus `b` and its ancestor in c1.
        let rows = cut_catalog(full(), &cache, &set(&["c2", "absent"]), &set(&["b"]));
        assert_eq!(
            pairs(&rows),
            p(&[
                ("c1", "b"),
                ("c1", "root"),
                ("c2", "lone"),
                ("c2", "other"),
                ("c2", "x")
            ])
        );

        // Everything declared = the full catalogue, value ids included.
        let rows = cut_catalog(full(), &cache, &set(&["c1", "c2", "c3"]), &set(&[]));
        assert_eq!(shape(&rows), full_shape);
    }
}
