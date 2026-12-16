// SPDX-License-Identifier: AGPL-3.0-or-later
//! Concept closure (first-class artifact): SKOS loading/normalization,
//! the `Closure`/`ClosureEntry` types, and the DFS walk that builds the
//! closure from parsed collections.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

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
///
/// A file alizarin would skip (unparseable, or not a `SkosCollection`) is an
/// error here first — see [`check_collection_files`].
pub(crate) fn load_collections(
    data_dir: &Path,
    base_uri: &str,
) -> Result<Vec<SkosCollection>, EmitError> {
    check_collection_files(data_dir, base_uri)?;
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

/// The `*.xml` and `*.json` files of the directories [`load_collections`] reads
/// (the reference_data subdirectories, then `vocabularies/`; not recursive),
/// sorted by path within each directory.
fn collection_files(data_dir: &Path) -> Result<Vec<PathBuf>, EmitError> {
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
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "json" || x == "xml"))
            .collect();
        found.sort();
        files.extend(found);
    }
    Ok(files)
}

/// How to name a collection document that failed to load: its `id`, and its
/// English (else first, by language) preferred label or `name` when it has one.
fn describe_collection(doc: &serde_json::Value) -> String {
    let id = doc.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let label = doc
        .get("prefLabels")
        .and_then(|l| l.as_object())
        .and_then(|l| {
            l.get("en").or_else(|| {
                let mut langs: Vec<&String> = l.keys().collect();
                langs.sort();
                langs.first().and_then(|k| l.get(*k))
            })
        })
        .and_then(|v| {
            v.get("value")
                .and_then(|x| x.as_str())
                .or_else(|| v.as_str())
        })
        .or_else(|| doc.get("name").and_then(|v| v.as_str()));
    match (id, label) {
        ("", None) => "a collection with no `id`".to_string(),
        ("", Some(l)) => format!("collection \"{l}\" (no `id`)"),
        (id, None) => format!("collection {id}"),
        (id, Some(l)) => format!("collection {id} (\"{l}\")"),
    }
}

/// Refuse a vocabulary file alizarin's loader would SKIP.
///
/// `PrebuildLoader::load_collections` / `load_collections_from_dir` print a
/// warning and carry on when a file does not parse, so the emit succeeds with
/// that vocabulary missing: its concept fields then index nothing and its labels
/// are gone, with nothing in the head to say so. From alizarin 2.0.0-alpha.153
/// that includes a `SkosCollection` JSON file whose concepts carry `altLabels`,
/// `hiddenLabels` or `scopeNotes` in any shape but `{lang: [{id, value}]}`: one
/// such value rejects the whole collection. And since the emitter no longer has
/// a loader of its own for the `RdmCollection` JSON form (`{id, name, concepts:
/// [{id, prefLabel, altLabels, scopeNote, broader}]}`), a file in that form
/// would be skipped the same way.
///
/// So every file alizarin would be handed is tried here first, with alizarin's
/// own test, and a failure is an error that names the file, the collection and
/// the reason.
pub(crate) fn check_collection_files(data_dir: &Path, base_uri: &str) -> Result<(), EmitError> {
    for file in collection_files(data_dir)? {
        let content = std::fs::read_to_string(&file)?;
        if file.extension().is_some_and(|x| x == "xml") {
            if let Err(e) = alizarin_core::skos::parse_skos_to_collections(&content, base_uri) {
                return Err(format!(
                    "vocabulary file {}: not readable as SKOS XML ({e}). It would have been \
                     skipped, leaving the head without its collections; fix or remove it.",
                    file.display()
                )
                .into());
            }
            continue;
        }
        // Exactly alizarin's own test for "this is a SKOS collection file".
        if serde_json::from_str::<SkosCollection>(&content).is_ok()
            || serde_json::from_str::<Vec<SkosCollection>>(&content).is_ok()
        {
            continue;
        }
        let doc: serde_json::Value = serde_json::from_str(&content)
            .map_err(|e| format!("vocabulary file {}: not JSON ({e})", file.display()))?;
        // Each collection document in the file, to name the one that fails.
        let docs: Vec<&serde_json::Value> = match &doc {
            serde_json::Value::Array(a) => a.iter().collect(),
            other => vec![other],
        };
        for d in docs {
            let Err(why) = serde_json::from_value::<SkosCollection>(d.clone()) else {
                continue;
            };
            let what = describe_collection(d);
            // The retired form: `concepts` is a LIST (a SkosCollection's is a map by id).
            let rdm_form = d.get("concepts").is_some_and(|c| c.is_array())
                && serde_json::from_value::<alizarin_core::rdm_cache::RdmCollection>(d.clone())
                    .is_ok();
            let hint = if rdm_form {
                "It is in the RdmCollection JSON form (`concepts` as a list, with `prefLabel` / \
                 `altLabels` / `scopeNote` / `broader`), which the emitter no longer reads: write \
                 it as SKOS XML or as SkosCollection JSON (`concepts` as a map by id, nested \
                 `children`, `prefLabels: {lang: {id, value}}`, `altLabels` / `scopeNotes`: \
                 {lang: [{id, value}]})."
            } else {
                "A SkosCollection's concepts take `altLabels`, `hiddenLabels` and `scopeNotes` \
                 only as {lang: [{id, value}]}; any other shape rejects the whole collection."
            };
            return Err(format!(
                "vocabulary file {}: {what} is not a valid SkosCollection ({why}). {hint} It \
                 would have been skipped, leaving the head without this vocabulary; fix or \
                 remove the file.",
                file.display()
            )
            .into());
        }
        // Every element parses on its own, yet the file did not: not a
        // collection, nor a list of them.
        return Err(format!(
            "vocabulary file {}: neither a SkosCollection nor a list of them. It would have \
             been skipped; fix or remove it.",
            file.display()
        )
        .into());
    }
    Ok(())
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
