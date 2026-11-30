// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a **term resolver** needs from a reader beyond the query calls: the
//! vocabulary as rows (labels and DFS intervals), the tier's field cut, and a
//! paged form of `resolve_ids`. Nothing here changes what a head stores or how
//! a query compiles.
//!
//! # Labels: one loader, two sources
//!
//! [`DuckReader::vocabulary`] is the single place labels are read:
//!
//! - when the reader has a **`concept_labels`** view
//!   (`concept_id, collection_id, lang, kind, text`; `kind` one of `pref`,
//!   `alt`, `hidden`, `note`, or `collection` for a row naming a collection),
//!   it is used: every label in every language, scope notes, and which
//!   collection a concept belongs to ([`LabelSource::LabelsView`]);
//! - otherwise the **`concepts`** catalogue view gives what it has: one label
//!   per concept, no language, no collection, no notes
//!   ([`LabelSource::Catalogue`]).
//!
//! Hierarchy always comes from the catalogue's intervals (the labels view does
//! not carry it).

use std::collections::HashSet;

use alizarin_core::extension_type_registry::ExtensionTypeRegistry;
use alizarin_core::graph::StaticGraph;
use ros_madair_query::{OntologyExpansion, Query};

use crate::{DuckError, DuckReader};

/// Where [`Vocabulary::labels`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelSource {
    /// The `concept_labels` view: all labels, languages, notes, collections.
    LabelsView,
    /// The `concepts` catalogue view: one label per concept, nothing else.
    Catalogue,
    /// The reader has neither (a head with no vocabulary).
    None,
}

/// One label (or scope note, or collection name) of the vocabulary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptLabel {
    /// The concept; for `kind == "collection"`, the collection's own id.
    pub concept_id: String,
    /// The collection the concept is listed in. `None` from the catalogue.
    pub collection_id: Option<String>,
    /// `None` from the catalogue.
    pub lang: Option<String>,
    /// `pref`, `alt`, `hidden`, `note` or `collection`. The catalogue gives `pref`.
    pub kind: String,
    pub text: String,
}

/// One catalogue row: a concept's DFS interval. A subtree is a contiguous
/// `dfs_enter` range, so `a` is an ancestor-or-self of `c` exactly when
/// `a.dfs_enter <= c.dfs_enter <= a.dfs_leave`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptInterval {
    pub concept_id: String,
    pub dfs_enter: i64,
    pub dfs_leave: i64,
}

/// The vocabulary a reader carries, as rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vocabulary {
    pub source: LabelSource,
    /// Ordered by `dfs_enter`. Empty without a catalogue.
    pub intervals: Vec<ConceptInterval>,
    pub labels: Vec<ConceptLabel>,
}

impl Vocabulary {
    /// Whether the labels say which collection a concept belongs to (needed
    /// for a field's DECLARED vocabulary scope).
    pub fn has_collections(&self) -> bool {
        self.source == LabelSource::LabelsView
            && self.labels.iter().any(|l| l.collection_id.is_some())
    }

    /// Whether any scope note is present (needed to match a description).
    pub fn has_notes(&self) -> bool {
        self.labels.iter().any(|l| l.kind == "note")
    }
}

impl DuckReader {
    /// Whether a concept catalogue (`concept_catalog.parquet`, the `concepts`
    /// view) is attached: labels, and the intervals `descendant_or_self_of`
    /// and a roll-up facet need.
    pub fn has_concept_catalog(&self) -> bool {
        self.has_catalog
    }

    /// Whether the melted concept store (`concepts_*.parquet`, the
    /// `concept_index` view) is present: what any concept filter or facet reads.
    pub fn has_concept_store(&self) -> bool {
        self.has_concept_index
    }

    /// Whether the reader exposes a `concept_labels` view (see the module docs).
    pub fn has_concept_labels_view(&self) -> bool {
        self.conn
            .query_row(
                "SELECT count(*) FROM information_schema.tables \
                 WHERE lower(table_name) = 'concept_labels'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    /// The tier's field cut: the nodegroups a layer's manifest excluded at emit.
    /// A query naming a field in one of them is refused by the compiler
    /// ("denied: … out of scope for this tier"); a resolver uses this to refuse
    /// the same way BEFORE offering such a field as a candidate. Empty for an
    /// untiered reader.
    pub fn excluded_nodegroups(&self) -> &HashSet<String> {
        &self.excluded_nodegroups
    }

    /// The vocabulary as rows: intervals from the catalogue, labels from the
    /// `concept_labels` view when there is one and from the catalogue otherwise.
    pub fn vocabulary(&self) -> Result<Vocabulary, DuckError> {
        let mut intervals = Vec::new();
        if self.has_catalog {
            let mut stmt = self.conn.prepare(
                "SELECT concept_id, dfs_enter, dfs_leave FROM concepts ORDER BY dfs_enter, concept_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(ConceptInterval {
                    concept_id: r.get(0)?,
                    dfs_enter: r.get(1)?,
                    dfs_leave: r.get(2)?,
                })
            })?;
            for row in rows {
                intervals.push(row?);
            }
        }
        let mut labels = Vec::new();
        let source = if self.has_concept_labels_view() {
            let mut stmt = self.conn.prepare(
                "SELECT concept_id, collection_id, lang, kind, text FROM concept_labels \
                 WHERE concept_id IS NOT NULL AND text IS NOT NULL AND text <> '' \
                 ORDER BY concept_id, kind, lang, text",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(ConceptLabel {
                    concept_id: r.get(0)?,
                    collection_id: r.get::<_, Option<String>>(1)?.filter(|c| !c.is_empty()),
                    lang: r.get::<_, Option<String>>(2)?.filter(|c| !c.is_empty()),
                    kind: r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "pref".into()),
                    text: r.get(4)?,
                })
            })?;
            for row in rows {
                labels.push(row?);
            }
            LabelSource::LabelsView
        } else if self.has_catalog {
            let mut stmt = self.conn.prepare(
                "SELECT DISTINCT concept_id, label FROM concepts \
                 WHERE label IS NOT NULL AND label <> '' ORDER BY concept_id, label",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(ConceptLabel {
                    concept_id: r.get(0)?,
                    collection_id: None,
                    lang: None,
                    kind: "pref".into(),
                    text: r.get(1)?,
                })
            })?;
            for row in rows {
                labels.push(row?);
            }
            LabelSource::Catalogue
        } else {
            LabelSource::None
        };
        Ok(Vocabulary {
            source,
            intervals,
            labels,
        })
    }

    /// One page of [`resolve_ids_linked_expanding`](Self::resolve_ids_linked_expanding):
    /// the matching resource ids in ascending order, `limit` of them from
    /// `offset`. The same compile; only the rows returned are cut, in SQL.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_page(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<String>, DuckError> {
        let mut graphs: Vec<&StaticGraph> = Vec::with_capacity(1 + linked.len());
        graphs.push(graph);
        graphs.extend_from_slice(linked);
        let sql = format!(
            "SELECT resource_id FROM ({}) t ORDER BY resource_id LIMIT {limit} OFFSET {offset}",
            self.matching_ids_select(query, graph, &graphs, registry, expansion)?
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// [`count_records_linked`](Self::count_records_linked) with caller-supplied
    /// sub-property / sub-class lists.
    pub fn count_records_linked_expanding(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
    ) -> Result<usize, DuckError> {
        let mut graphs: Vec<&StaticGraph> = Vec::with_capacity(1 + linked.len());
        graphs.push(graph);
        graphs.extend_from_slice(linked);
        let sql = format!(
            "SELECT COUNT(*) FROM ({}) t",
            self.matching_ids_select(query, graph, &graphs, registry, expansion)?
        );
        let n: i64 = self.conn.query_row(&sql, [], |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("rm-vocab-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A reader over a hand-written catalogue: root [0,2] -> a [1,1], b [2,2].
    fn reader(tag: &str) -> DuckReader {
        let dir = scratch(tag);
        let tiles = dir.join("tiles_g.parquet");
        let cat = dir.join("concept_catalog.parquet");
        duckdb::Connection::open_in_memory()
            .unwrap()
            .execute_batch(&format!(
                "COPY (SELECT 'r1' AS resource_id, 'ng' AS nodegroup_id) TO '{}' (FORMAT PARQUET); \
                 COPY (SELECT * FROM (VALUES ('root',0,2,'Root',[]::VARCHAR[]),('a',1,1,'A',[]::VARCHAR[]),\
                 ('b',2,2,'B',[]::VARCHAR[])) c(concept_id, dfs_enter, dfs_leave, label, value_ids)) \
                 TO '{}' (FORMAT PARQUET);",
                tiles.display(),
                cat.display()
            ))
            .unwrap();
        DuckReader::open_with_catalog(tiles.to_str().unwrap(), cat.to_str().unwrap()).unwrap()
    }

    #[test]
    fn without_a_labels_view_the_catalogue_is_the_source() {
        let r = reader("cat");
        assert!(r.has_concept_catalog());
        assert!(!r.has_concept_labels_view());
        let v = r.vocabulary().unwrap();
        assert_eq!(v.source, LabelSource::Catalogue);
        assert_eq!(v.intervals.len(), 3);
        assert_eq!(v.intervals[0].concept_id, "root");
        assert_eq!(v.labels.len(), 3);
        assert!(v.labels.iter().all(|l| l.kind == "pref" && l.collection_id.is_none() && l.lang.is_none()));
        assert!(!v.has_collections() && !v.has_notes());
    }

    /// The labels view does not exist on this branch; a view of the agreed
    /// shape is created by hand to show the loader switches to it.
    #[test]
    fn a_concept_labels_view_is_used_when_the_reader_has_one() {
        let r = reader("view");
        r.conn
            .execute_batch(
                "CREATE VIEW concept_labels AS SELECT * FROM (VALUES \
                 ('coll','coll','en','collection','Letters'),\
                 ('a','coll','en','pref','A'),('a','coll','ga','pref','Á'),\
                 ('a','coll','en','alt','Alpha'),('a','coll','en','note','The first letter.'),\
                 ('b','coll','en','pref','B')) \
                 t(concept_id, collection_id, lang, kind, text);",
            )
            .unwrap();
        assert!(r.has_concept_labels_view());
        let v = r.vocabulary().unwrap();
        assert_eq!(v.source, LabelSource::LabelsView);
        assert_eq!(v.intervals.len(), 3, "hierarchy still comes from the catalogue");
        assert_eq!(v.labels.len(), 6);
        assert!(v.has_collections() && v.has_notes());
        let a: Vec<(&str, Option<&str>, &str)> = v
            .labels
            .iter()
            .filter(|l| l.concept_id == "a")
            .map(|l| (l.kind.as_str(), l.lang.as_deref(), l.text.as_str()))
            .collect();
        assert!(a.contains(&("alt", Some("en"), "Alpha")) && a.contains(&("pref", Some("ga"), "Á")));
    }
}
