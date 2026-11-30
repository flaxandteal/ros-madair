// SPDX-License-Identifier: AGPL-3.0-or-later
//! Concept closure (first-class artifact): SKOS loading/normalization,
//! the `Closure`/`ClosureEntry` types, and the DFS walk that builds the
//! closure from parsed collections.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use alizarin_core::rdm_cache::{RdmCollection, RdmConcept};
use alizarin_core::skos::{SkosCollection, SkosConcept};
use alizarin_core::{load_collections_from_dir, PrebuildLoader};
use serde::Serialize;

use crate::EmitError;

#[derive(Serialize, Default)]
pub struct Closure {
    /// concept id -> entry
    pub concepts: BTreeMap<String, ClosureEntry>,
    /// pref-label value id -> concept id (tiles store value ids)
    pub value_map: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub struct ClosureEntry {
    pub label: String,
    pub collection_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// ancestors including self, root-first
    pub ancestors: Vec<String>,
}

pub(crate) fn label_of(concept: &SkosConcept) -> String {
    concept
        .pref_labels
        .get("en")
        .or_else(|| {
            // Deterministic fallback: lowest language key (the labels
            // map is a HashMap; .values().next() would be random and
            // leak into closure.json and the snapshot id).
            concept
                .pref_labels
                .iter()
                .min_by(|a, b| a.0.cmp(b.0))
                .map(|(_, v)| v)
        })
        .map(|v| v.value.clone())
        .unwrap_or_else(|| concept.id.clone())
}

/// Normalize parsed collections for determinism: the SKOS XML parser
/// assembles schemes and children via HashSet/HashMap, so collection
/// order (within one XML file) and sibling order (beyond sort_order
/// ties) are run-random. Sort collections by id and every children Vec
/// by (sort_order, id) recursively — this fixes closure.json, the
/// concept DFS interning order, and hence the snapshot id.
fn normalize_collections(collections: &mut Vec<SkosCollection>) {
    collections.sort_by(|a, b| a.id.cmp(&b.id));
    fn sort_children(concept: &mut SkosConcept) {
        if let Some(children) = concept.children.as_mut() {
            children.sort_by(|a, b| {
                a.sort_order
                    .unwrap_or(i32::MAX)
                    .cmp(&b.sort_order.unwrap_or(i32::MAX))
                    .then_with(|| a.id.cmp(&b.id))
            });
            for child in children.iter_mut() {
                sort_children(child);
            }
        }
    }
    for coll in collections {
        for concept in coll.concepts.values_mut() {
            sort_children(concept);
        }
        for concept in coll.all_concepts.values_mut() {
            sort_children(concept);
        }
    }
}

/// Load SKOS collections from the data dir and normalize them for
/// determinism. Prebuild layouts keep vocabularies under
/// reference_data/{concepts,collections,controlled_lists,staging}
/// (XML concept schemes + JSON collections) — PrebuildLoader handles
/// the subdirectory scan and XML-over-JSON dedup. The flat
/// vocabularies/ dir remains supported for the Clódóir layout.
pub(crate) fn load_collections(
    data_dir: &Path,
    base_uri: &str,
) -> Result<Vec<SkosCollection>, EmitError> {
    let mut collections: Vec<SkosCollection> = if data_dir.join("reference_data").is_dir() {
        PrebuildLoader::new(data_dir)
            .and_then(|loader| loader.load_collections(base_uri))
            .map_err(|e| format!("loading reference_data SKOS: {e}"))?
    } else {
        Vec::new()
    };
    let vocab_dir = data_dir.join("vocabularies");
    if vocab_dir.is_dir() {
        let extra = load_collections_from_dir(vocab_dir.to_str().unwrap_or(""), base_uri)
            .map_err(|e| format!("loading vocabularies SKOS: {e}"))?;
        let seen: HashSet<String> = collections.iter().map(|c| c.id.clone()).collect();
        collections.extend(extra.into_iter().filter(|c| !seen.contains(&c.id)));
    }
    normalize_collections(&mut collections);
    Ok(collections)
}

/// A collection's own label in one language, as the SKOS forms give it.
pub(crate) struct CollectionLabel {
    pub(crate) lang: String,
    /// The label's value id; empty when the source has none.
    pub(crate) value_id: String,
    pub(crate) text: String,
}

/// Each collection's preferred label per language, sorted by language (the
/// source map is a HashMap). `RdmCache` keeps one name per collection — the
/// English label, or the id — so `concept_labels.parquet` takes the languages
/// from here.
pub(crate) fn collection_labels(
    collections: &[SkosCollection],
) -> BTreeMap<String, Vec<CollectionLabel>> {
    collections
        .iter()
        .map(|c| {
            let mut labels: Vec<CollectionLabel> = c
                .pref_labels
                .iter()
                .map(|(lang, v)| CollectionLabel {
                    lang: lang.clone(),
                    value_id: v.id.clone(),
                    text: v.value.clone(),
                })
                .collect();
            labels.sort_by(|a, b| a.lang.cmp(&b.lang));
            (c.id.clone(), labels)
        })
        .collect()
}

/// The `*.json` files of the directories [`load_collections`] reads, in the
/// order it reads them (reference_data subdirectories, then `vocabularies/`),
/// sorted by path within each.
fn collection_json_files(data_dir: &Path) -> Result<Vec<PathBuf>, EmitError> {
    let reference_data = data_dir.join("reference_data");
    let mut dirs: Vec<PathBuf> = ["concepts", "collections", "controlled_lists", "staging"]
        .iter()
        .map(|d| reference_data.join(d))
        .collect();
    dirs.push(data_dir.join("vocabularies"));
    let mut files = Vec::new();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "json"))
            .collect();
        found.sort();
        files.extend(found);
    }
    Ok(files)
}

/// Rebuild a parsed `RdmCollection` with its hierarchy made consistent: every
/// `broader` link has its `narrower` inverse and the reverse, in id order, and a
/// link to a concept the collection does not hold is dropped. The catalogue walks
/// `narrower` down from the concepts with no `broader`, so a file that states the
/// hierarchy one way only would otherwise lose every concept below the top.
fn normalize_rdm_collection(coll: &RdmCollection) -> RdmCollection {
    let mut concepts: BTreeMap<String, RdmConcept> = coll
        .get_concept_ids()
        .into_iter()
        .filter_map(|id| coll.get_concept(id).map(|c| (id.clone(), c.clone())))
        .collect();
    let mut links: BTreeSet<(String, String)> = BTreeSet::new(); // (parent, child)
    for (id, c) in &concepts {
        for parent in &c.broader {
            if parent != id && concepts.contains_key(parent) {
                links.insert((parent.clone(), id.clone()));
            }
        }
        for child in &c.narrower {
            if child != id && concepts.contains_key(child) {
                links.insert((id.clone(), child.clone()));
            }
        }
    }
    for c in concepts.values_mut() {
        c.broader.clear();
        c.narrower.clear();
    }
    for (parent, child) in links {
        if let Some(p) = concepts.get_mut(&parent) {
            p.narrower.push(child.clone());
        }
        if let Some(c) = concepts.get_mut(&child) {
            c.broader.push(parent);
        }
    }
    let mut out = RdmCollection::new(coll.id.clone());
    out.name = coll.name.clone();
    for concept in concepts.into_values() {
        out.add_concept(concept);
    }
    out
}

/// Load the collections written in alizarin's **`RdmCollection` JSON form** —
/// `{"id", "name", "concepts": [{"id", "prefLabel", "altLabels", "scopeNote",
/// "broader", "narrower"}, …]}`, one object or an array of them — from the same
/// directories [`load_collections`] reads.
///
/// Why this exists: [`load_collections`] goes through alizarin's `SkosCollection`,
/// whose concept type has preferred labels only. Alternative labels and scope
/// notes therefore never reach the emitter by that route, from SKOS XML or from
/// `SkosCollection` JSON. `RdmConcept` does have both, and this is the form that
/// fills them. alizarin's SKOS loader rejects such a file (it warns and skips
/// it), so before this the emitter did not load it at all.
///
/// A file alizarin's loader DOES accept is left to it, untouched — nothing a head
/// already contained changes. A collection with no concepts, or with an id in
/// `taken` (already loaded by the SKOS route) or seen in an earlier file, is
/// skipped: first wins, as there. Sorted by id.
pub(crate) fn load_rdm_collections(
    data_dir: &Path,
    taken: &HashSet<String>,
) -> Result<Vec<RdmCollection>, EmitError> {
    let mut out: BTreeMap<String, RdmCollection> = BTreeMap::new();
    for file in collection_json_files(data_dir)? {
        let content = std::fs::read_to_string(&file)?;
        // Exactly alizarin's own test for "this is a SKOS collection file".
        if serde_json::from_str::<SkosCollection>(&content).is_ok()
            || serde_json::from_str::<Vec<SkosCollection>>(&content).is_ok()
        {
            continue;
        }
        let parsed: Vec<RdmCollection> =
            if let Ok(coll) = serde_json::from_str::<RdmCollection>(&content) {
                vec![coll]
            } else if let Ok(colls) = serde_json::from_str::<Vec<RdmCollection>>(&content) {
                colls
            } else {
                continue;
            };
        for coll in parsed {
            if coll.is_empty() || taken.contains(&coll.id) || out.contains_key(&coll.id) {
                continue;
            }
            eprintln!(
                "ros-madair-emit: {} loaded as an RdmCollection ({} concepts)",
                file.display(),
                coll.len()
            );
            out.insert(coll.id.clone(), normalize_rdm_collection(&coll));
        }
    }
    Ok(out.into_values().collect())
}

fn walk_concepts(
    closure: &mut Closure,
    collection_id: &str,
    concept: &SkosConcept,
    mut ancestors: Vec<String>,
) {
    ancestors.push(concept.id.clone());
    closure.concepts.insert(
        concept.id.clone(),
        ClosureEntry {
            label: label_of(concept),
            collection_id: collection_id.to_string(),
            parent: ancestors.len().checked_sub(2).map(|i| ancestors[i].clone()),
            ancestors: ancestors.clone(),
        },
    );
    // Map every pref-label value id (what concept tiles store) to the concept.
    for value in concept.pref_labels.values() {
        if !value.id.is_empty() {
            closure
                .value_map
                .insert(value.id.clone(), concept.id.clone());
        }
    }
    for child in concept.children.iter().flatten() {
        walk_concepts(closure, collection_id, child, ancestors.clone());
    }
}

pub fn build_closure(collections: &[SkosCollection]) -> Closure {
    let mut closure = Closure::default();
    for coll in collections {
        // The concept maps are HashMaps — sort top-level by id so the
        // walk (and hence which ancestor chain wins for poly-hierarchy
        // concepts, last-insert-wins) is deterministic, mirroring
        // preintern_concepts (P16; otherwise closure.json and the
        // snapshot id vary run to run).
        let mut top: Vec<&SkosConcept> = if !coll.concepts.is_empty() {
            coll.concepts.values().collect()
        } else {
            coll.all_concepts.values().collect()
        };
        top.sort_by(|a, b| a.id.cmp(&b.id));
        for concept in top {
            walk_concepts(&mut closure, &coll.id, concept, Vec::new());
        }
        // Standalone value ids declared at collection level.
        for (vid, val) in &coll.values {
            if !closure.value_map.contains_key(vid) && closure.concepts.contains_key(&val.id) {
                closure.value_map.insert(vid.clone(), val.id.clone());
            }
        }
    }
    closure
}
