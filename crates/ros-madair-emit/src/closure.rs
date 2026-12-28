// SPDX-License-Identifier: AGPL-3.0-or-later
//! Concept closure (first-class artifact): SKOS loading/normalization,
//! the `Closure`/`ClosureEntry` types, and the DFS walk that builds the
//! closure from parsed collections.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use alizarin_core::skos::{SkosCollection, SkosConcept};
use alizarin_core::{load_collections_from_dir_reporting, CollectionLoad, PrebuildLoader};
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
///
/// A file alizarin could not read, or a label or note it had to drop, is an
/// error — see [`whole`].
pub(crate) fn load_collections(
    data_dir: &Path,
    base_uri: &str,
) -> Result<Vec<SkosCollection>, EmitError> {
    let mut collections: Vec<SkosCollection> = if data_dir.join("reference_data").is_dir() {
        whole(
            PrebuildLoader::new(data_dir)
                .and_then(|loader| loader.load_collections_reporting(base_uri))
                .map_err(|e| format!("loading reference_data SKOS: {e}"))?,
        )?
    } else {
        Vec::new()
    };
    let vocab_dir = data_dir.join("vocabularies");
    if vocab_dir.is_dir() {
        let extra = whole(
            load_collections_from_dir_reporting(vocab_dir.to_str().unwrap_or(""), base_uri)
                .map_err(|e| format!("loading vocabularies SKOS: {e}"))?,
        )?;
        let seen: HashSet<String> = collections.iter().map(|c| c.id.clone()).collect();
        collections.extend(extra.into_iter().filter(|c| !seen.contains(&c.id)));
    }
    normalize_collections(&mut collections);
    Ok(collections)
}

/// The collections of a load in which nothing went missing.
///
/// alizarin's loaders carry on past a vocabulary file they cannot read, and
/// past a concept's label or note in a shape they cannot read, and report both
/// (`CollectionLoad`, 2.0.0-alpha.165 on). Either would leave the head short
/// of a vocabulary, or of a label, with nothing in it to say so; so either is
/// an error here, naming the file and alizarin's reason.
fn whole(load: CollectionLoad) -> Result<Vec<SkosCollection>, EmitError> {
    if let Some((file, reason)) = load.skipped.first() {
        return Err(format!(
            "vocabulary file {}: {reason}. It would have been skipped, leaving the head \
             without its collections; fix or remove it. A vocabulary is SKOS XML, or \
             SkosCollection JSON (`concepts` as a map by id, nested `children`), or a list \
             of those.",
            file.display()
        )
        .into());
    }
    if let Some((file, _)) = load.dropped.first() {
        let fields: Vec<&str> = load
            .dropped
            .iter()
            .filter(|(f, _)| f == file)
            .map(|(_, field)| field.as_str())
            .collect();
        return Err(format!(
            "vocabulary file {}: {} cannot be read as labels or notes, and would have been \
             dropped; fix the file.",
            file.display(),
            fields.join("; ")
        )
        .into());
    }
    Ok(load.collections)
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
