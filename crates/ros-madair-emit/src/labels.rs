// SPDX-License-Identifier: AGPL-3.0-or-later
//! `concept_labels.parquet` — the vocabulary detail the concept catalogue drops:
//! which collection a concept belongs to, every label in every language, and
//! scope notes. Schema and sort: [`ros_madair_format::CONCEPT_LABELS_FILE`].
//!
//! The rows are DERIVED FROM THE CATALOGUE ROWS, one catalogue row (a concept as
//! reached in one collection) at a time. That is what makes the file follow the
//! catalogue exactly: a concept the catalogue does not carry has no row here,
//! whatever the reason it is absent — unreachable from a top concept, or cut
//! from a TIERED head's catalogue because no remaining field uses it (the rows
//! handed to this module are then the tier's kept set; see [`crate::tiervocab`]).
//! A collection's own label row is written only when the collection has a row
//! in that catalogue.
//!
//! What it can carry is what reaches the emitter, and everything reaches it
//! through alizarin's SKOS loading and its `RdmCache`. Preferred labels come
//! from the cache in every language. Alternative labels and scope notes are
//! read from `RdmConcept::alt_labels` / `scope_note`, which alizarin fills from
//! a `SkosConcept` (2.0.0-alpha.153 on): every alternative label, and the first
//! scope note per language. `RdmConcept` has no field for hidden labels, so the
//! emitter writes no `hidden` row — the kind exists for layers that add them
//! (see `docs/alizarin-handoff-edtf-skos.md`, section 9).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

use alizarin_core::rdm_cache::RdmCache;
use arrow::array::{Int32Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;

use crate::closure::CollectionLabel;
use crate::parquet::ConceptCatalogRow;
use crate::EmitError;

/// Rows per row group. Small on purpose: the file is sorted by `collection_id`,
/// and the common read is one collection's rows, so a head with many small
/// vocabularies should prune to the group(s) holding the one asked for.
const ROW_GROUP_SIZE: usize = 8192;

/// Whether to write the file at all: on unless `ROS_MADAIR_EMIT_CONCEPT_LABELS`
/// (CLI `--no-concept-labels`) says off. With it off the head is byte-identical
/// to one emitted before the file existed.
pub(crate) fn enabled() -> bool {
    !matches!(
        std::env::var("ROS_MADAIR_EMIT_CONCEPT_LABELS")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "0" | "false" | "off" | "no"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LabelRow {
    pub(crate) collection_id: String,
    pub(crate) concept_id: String,
    pub(crate) lang: String,
    /// One of [`ros_madair_format::CONCEPT_LABEL_KINDS`].
    pub(crate) kind: &'static str,
    pub(crate) text: String,
    pub(crate) value_id: Option<String>,
    pub(crate) parent_id: Option<String>,
    pub(crate) depth: Option<i32>,
}

fn kind_rank(kind: &str) -> usize {
    ros_madair_format::CONCEPT_LABEL_KINDS
        .iter()
        .position(|k| *k == kind)
        .unwrap_or(usize::MAX)
}

/// A value id worth writing: not empty, and not the placeholder alizarin gives a
/// label it has not indexed yet.
fn real_id(id: &str) -> Option<String> {
    (!id.is_empty() && id != "__pending__").then(|| id.to_string())
}

/// Project the catalogue rows into label rows, sorted and de-duplicated.
/// `collection_labels` supplies each collection's own label per language (the
/// SKOS forms have that; the `RdmCache` keeps one name only).
pub(crate) fn build_concept_labels(
    cache: &RdmCache,
    catalog: &[ConceptCatalogRow],
    collection_labels: &BTreeMap<String, Vec<CollectionLabel>>,
) -> Vec<LabelRow> {
    let mut rows: Vec<LabelRow> = Vec::new();
    let mut collections_seen: Vec<&str> = Vec::new();
    for c in catalog {
        let Some(coll) = cache.get_collection(&c.collection_id) else {
            continue;
        };
        let Some(concept) = coll.get_concept(&c.concept_id) else {
            continue;
        };
        if collections_seen.last() != Some(&c.collection_id.as_str())
            && !collections_seen.contains(&c.collection_id.as_str())
        {
            collections_seen.push(&c.collection_id);
        }
        let row = |lang: &str, kind: &'static str, text: &str, value_id: Option<String>| LabelRow {
            collection_id: c.collection_id.clone(),
            concept_id: c.concept_id.clone(),
            lang: lang.to_string(),
            kind,
            text: text.to_string(),
            value_id,
            parent_id: c.parent_id.clone(),
            depth: Some(c.depth),
        };
        let before = rows.len();
        for (lang, value) in &concept.pref_label {
            if !value.value.is_empty() {
                rows.push(row(lang, "pref", &value.value, real_id(&value.id)));
            }
        }
        for (lang, alts) in &concept.alt_labels {
            for alt in alts {
                if !alt.is_empty() {
                    rows.push(row(lang, "alt", alt, None));
                }
            }
        }
        for (lang, note) in &concept.scope_note {
            if !note.is_empty() {
                rows.push(row(lang, "note", note, None));
            }
        }
        if rows.len() == before {
            // No label of any kind: one placeholder so the concept's membership of
            // this collection is still a row.
            rows.push(row("", "pref", "", None));
        }
    }
    // Each collection that has at least one catalogue row: its own label(s).
    for cid in collections_seen {
        let row = |lang: &str, text: &str, value_id: Option<String>| LabelRow {
            collection_id: cid.to_string(),
            concept_id: cid.to_string(),
            lang: lang.to_string(),
            kind: "collection",
            text: text.to_string(),
            value_id,
            parent_id: None,
            depth: None,
        };
        let before = rows.len();
        for l in collection_labels.get(cid).into_iter().flatten() {
            if !l.text.is_empty() {
                rows.push(row(&l.lang, &l.text, real_id(&l.value_id)));
            }
        }
        if rows.len() == before {
            // No per-language label reached us: the cache's single name (no
            // language stated), or failing that the id.
            let name = cache
                .get_collection(cid)
                .and_then(|c| c.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| cid.to_string());
            rows.push(row("", &name, None));
        }
    }
    // `alt_labels` / `scope_note` are HashMaps and the catalogue is DFS-ordered:
    // the sort below is what makes the file deterministic, and is the file's order.
    rows.sort_by(|a, b| {
        a.collection_id
            .cmp(&b.collection_id)
            .then_with(|| (a.kind != "collection").cmp(&(b.kind != "collection")))
            .then_with(|| a.concept_id.cmp(&b.concept_id))
            .then_with(|| kind_rank(a.kind).cmp(&kind_rank(b.kind)))
            .then_with(|| a.lang.cmp(&b.lang))
            .then_with(|| a.text.cmp(&b.text))
            .then_with(|| a.value_id.cmp(&b.value_id))
    });
    // One row per (collection, concept, language, kind, text).
    let mut seen: HashSet<(String, String, String, &'static str, String)> = HashSet::new();
    rows.retain(|r| {
        seen.insert((
            r.collection_id.clone(),
            r.concept_id.clone(),
            r.lang.clone(),
            r.kind,
            r.text.clone(),
        ))
    });
    rows
}

/// Write `rows` (already in file order) to `path`. Returns the row count.
pub(crate) fn write_concept_labels(rows: &[LabelRow], path: &Path) -> Result<usize, EmitError> {
    let schema = Arc::new(Schema::new(vec![
        Field::new("concept_id", DataType::Utf8, false),
        Field::new("collection_id", DataType::Utf8, false),
        Field::new("lang", DataType::Utf8, false),
        Field::new("kind", DataType::Utf8, false),
        Field::new("text", DataType::Utf8, false),
        Field::new("value_id", DataType::Utf8, true),
        Field::new("parent_id", DataType::Utf8, true),
        Field::new("depth", DataType::Int32, true),
    ]));
    let batch = RecordBatch::try_new(
        schema.clone(),
        vec![
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.concept_id.as_str()),
            )),
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.collection_id.as_str()),
            )),
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.lang.as_str()),
            )),
            Arc::new(StringArray::from_iter_values(rows.iter().map(|r| r.kind))),
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.text.as_str()),
            )),
            Arc::new(StringArray::from_iter(
                rows.iter().map(|r| r.value_id.as_deref()),
            )),
            Arc::new(StringArray::from_iter(
                rows.iter().map(|r| r.parent_id.as_deref()),
            )),
            Arc::new(Int32Array::from_iter(rows.iter().map(|r| r.depth))),
        ],
    )?;
    // zstd: scope notes are prose and the ids repeat down the sort. Measured on
    // the 5,563-concept AAT extract: 0.68 MB against 1.76 MB uncompressed. Fixed
    // level, for stable bytes.
    let props = WriterProperties::builder()
        .set_max_row_group_size(ROW_GROUP_SIZE)
        .set_compression(Compression::ZSTD(ZstdLevel::try_new(3)?))
        .build();
    let file = fs::File::create(path)?;
    let mut writer = ArrowWriter::try_new(file, schema, Some(props))?;
    writer.write(&batch)?;
    writer.close()?;
    Ok(rows.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alizarin_core::rdm_cache::{RdmCollection, RdmConcept, RdmValue};
    use std::collections::HashMap;

    fn concept(id: &str, broader: &[&str], narrower: &[&str]) -> RdmConcept {
        let mut pref_label = BTreeMap::new();
        pref_label.insert(
            "en".to_string(),
            RdmValue::new(format!("v-{id}"), id.to_uppercase()),
        );
        RdmConcept {
            id: id.to_string(),
            uri: None,
            pref_label,
            alt_labels: HashMap::new(),
            broader: broader.iter().map(|s| s.to_string()).collect(),
            narrower: narrower.iter().map(|s| s.to_string()).collect(),
            scope_note: HashMap::new(),
            sort_order: None,
        }
    }

    /// Two collections sharing a subtree; a poly-hierarchy concept; a concept no
    /// top concept reaches. The label rows follow the catalogue row for row.
    #[test]
    fn rows_follow_the_catalogue_and_carry_its_tree() {
        let mut c1 = RdmCollection::with_name("c1".into(), "One".into());
        c1.add_concept(concept("root", &[], &["a", "b"]));
        c1.add_concept(concept("a", &["root"], &["x"]));
        c1.add_concept(concept("b", &["root"], &["x"]));
        // x has two parents; the DFS reaches it under `a` first.
        let mut x = concept("x", &["a", "b"], &[]);
        x.alt_labels
            .insert("en".into(), vec!["ex".into(), "ex".into(), "".into()]);
        x.alt_labels.insert("ga".into(), vec!["eacs".into()]);
        x.scope_note.insert("en".into(), "The letter.".into());
        c1.add_concept(x);
        // Has a parent that never lists it: unreachable, so not in the catalogue.
        c1.add_concept(concept("orphan", &["root"], &[]));
        let mut c2 = RdmCollection::new("c2".into());
        c2.add_concept(concept("x", &[], &[]));
        let mut nolabel = concept("nolabel", &[], &[]);
        nolabel.pref_label.clear();
        c2.add_concept(nolabel);
        let mut cache = RdmCache::new();
        cache.add_collection(c1);
        cache.add_collection(c2);

        let (catalog, _) = crate::parquet::build_concept_catalog(&cache);
        let mut labels = BTreeMap::new();
        labels.insert(
            "c1".to_string(),
            vec![
                CollectionLabel {
                    lang: "en".into(),
                    value_id: String::new(),
                    text: "One".into(),
                },
                CollectionLabel {
                    lang: "ga".into(),
                    value_id: "v-c1-ga".into(),
                    text: "A hAon".into(),
                },
            ],
        );
        let rows = build_concept_labels(&cache, &catalog, &labels);

        // Membership = the catalogue's (collection, concept) rows, exactly.
        let members = |rows: &[LabelRow]| -> Vec<(String, String)> {
            let mut m: Vec<_> = rows
                .iter()
                .filter(|r| r.kind != "collection")
                .map(|r| (r.collection_id.clone(), r.concept_id.clone()))
                .collect();
            m.dedup();
            m
        };
        let mut cat: Vec<_> = catalog
            .iter()
            .map(|c| (c.collection_id.clone(), c.concept_id.clone()))
            .collect();
        cat.sort();
        assert_eq!(members(&rows), cat);
        assert!(!rows.iter().any(|r| r.concept_id == "orphan"));

        let get = |coll: &str, concept: &str| -> Vec<&LabelRow> {
            rows.iter()
                .filter(|r| r.collection_id == coll && r.concept_id == concept)
                .collect()
        };
        let x1 = get("c1", "x");
        assert_eq!(
            x1.iter()
                .map(|r| (r.kind, r.lang.as_str(), r.text.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("pref", "en", "X"),
                ("alt", "en", "ex"),
                ("alt", "ga", "eacs"),
                ("note", "en", "The letter."),
            ],
            "sorted by kind then language; the duplicate and the empty alt are gone"
        );
        assert!(x1.iter().all(|r| r.parent_id.as_deref() == Some("a")));
        assert!(x1.iter().all(|r| r.depth == Some(2)));
        assert_eq!(x1[0].value_id.as_deref(), Some("v-x"));
        assert_eq!(x1[1].value_id, None);
        let x2 = get("c2", "x");
        assert_eq!(x2.len(), 1, "c2's x has no alt labels of its own");
        assert_eq!((x2[0].parent_id.as_deref(), x2[0].depth), (None, Some(0)));

        // A concept with no label still has its membership row.
        let bare = get("c2", "nolabel");
        assert_eq!(bare.len(), 1);
        assert_eq!((bare[0].kind, bare[0].lang.as_str(), bare[0].text.as_str()), ("pref", "", ""));

        // Collection rows lead each collection's block.
        assert_eq!(
            (rows[0].kind, rows[0].lang.as_str(), rows[0].text.as_str()),
            ("collection", "en", "One")
        );
        assert_eq!((rows[1].kind, rows[1].value_id.as_deref()), ("collection", Some("v-c1-ga")));
        let c2_rows = get("c2", "c2");
        assert_eq!(c2_rows.len(), 1);
        assert_eq!(
            (c2_rows[0].lang.as_str(), c2_rows[0].text.as_str(), c2_rows[0].depth),
            ("", "c2", None),
            "no label known: the id, no language"
        );
        let mut sorted = rows.clone();
        sorted.sort_by(|a, b| {
            (&a.collection_id, a.kind != "collection", &a.concept_id).cmp(&(
                &b.collection_id,
                b.kind != "collection",
                &b.concept_id,
            ))
        });
        assert_eq!(
            sorted, rows,
            "file order is (collection, collection rows first, concept)"
        );
    }
}
