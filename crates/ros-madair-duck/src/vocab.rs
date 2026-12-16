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
//! - when the reader has the **`concept_labels`** view
//!   ([`DuckReader::has_concept_labels`]; `kind` one of `pref`, `alt`,
//!   `hidden`, `note`, or `collection` for a row naming a collection), it is
//!   used: every label in every language, scope notes, which collection a
//!   concept belongs to and its parent there ([`LabelSource::LabelsView`]). A
//!   concept with no label has one `pref` row with empty text: it is kept (it
//!   is membership) with the empty text;
//! - otherwise the **`concepts`** catalogue view gives what it has: one label
//!   per concept, no language, no collection, no notes
//!   ([`LabelSource::Catalogue`]).
//!
//! Hierarchy comes from the catalogue's intervals. A concept in two
//! collections has a catalogue row, and an interval, in each: every row is
//! returned ([`Vocabulary::intervals`] is rows, not concepts), from the layered
//! view as from a single file. The labels view states the same thing its own
//! way, as each concept's parent PER COLLECTION (`parent_id`).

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
pub struct VocabLabel {
    /// The concept; for `kind == "collection"`, the collection's own id.
    pub concept_id: String,
    /// The collection the concept is listed in. `None` from the catalogue.
    pub collection_id: Option<String>,
    /// `None` from the catalogue.
    pub lang: Option<String>,
    /// `pref`, `alt`, `hidden`, `note` or `collection`. The catalogue gives `pref`.
    pub kind: String,
    /// May be empty from the labels view (a concept with no label: membership only).
    pub text: String,
    /// The concept's parent in `collection_id`, when the labels view states it.
    pub parent_id: Option<String>,
}

/// One catalogue row: ONE DFS interval of a concept. A subtree is a contiguous
/// `dfs_enter` range, so row `a` is an ancestor-or-self of row `c` exactly when
/// `a.dfs_enter <= c.dfs_enter <= a.dfs_leave`. A concept that several
/// collections share has a row in each, so a concept's position is the SET of
/// its rows: `a` is an ancestor-or-self of `c` when that holds for ANY row of
/// each. In a layered reader each layer's intervals lie in a band of their own
/// (the base's are as written), so rows of different layers never contain each
/// other.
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
    /// Every catalogue row, ordered by `dfs_enter`: several per concept when
    /// collections share it. Empty without a catalogue.
    pub intervals: Vec<ConceptInterval>,
    pub labels: Vec<VocabLabel>,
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

    /// The tier's field cut: the nodegroups a layer's manifest excluded at emit.
    /// A query naming a field in one of them is refused by the compiler
    /// ("denied: … out of scope for this tier"); a resolver uses this to refuse
    /// the same way BEFORE offering such a field as a candidate. Empty for an
    /// untiered reader.
    pub fn excluded_nodegroups(&self) -> &HashSet<String> {
        &self.excluded_nodegroups
    }

    /// The language tags the `concept_labels` view records for labels (`pref`,
    /// `alt`, `hidden`), with how many label rows carry each; `''` (none
    /// stated) is left out. One grouped read of one column. Empty without the
    /// view: a head whose labels come from the catalogue alone states no
    /// language for them.
    pub fn label_languages(&self) -> Result<Vec<(String, u64)>, DuckError> {
        if !self.has_concept_labels {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT lang, count(*) FROM concept_labels \
             WHERE kind IN ('pref', 'alt', 'hidden') AND lang <> '' AND text <> '' \
             GROUP BY lang ORDER BY lang",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The `data` JSON of the first `limit` tiles of one nodegroup, as the
    /// composed `tiles` view yields them: a cheap SAMPLE (no order, no count),
    /// for looking at what a field's values are like (which languages its
    /// strings are tagged with). Nothing for a nodegroup a tier excluded.
    pub fn tile_data_sample(
        &self,
        nodegroup_id: &str,
        limit: usize,
    ) -> Result<Vec<String>, DuckError> {
        if self.excluded_nodegroups.contains(nodegroup_id) {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(&format!(
            "SELECT data FROM tiles WHERE nodegroup_id = ? LIMIT {limit}"
        ))?;
        let rows = stmt.query_map([nodegroup_id], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The value ids a `concept` / `concept-list` tile may store for each
    /// concept: `(concept_id, language tag if known, value_id)`. A tile of those
    /// datatypes holds the id of a preferred-label VALUE, not of the concept
    /// (Arches; alizarin's `coerce_concept_value`), so a writer needs this to
    /// store a concept, and a reader to tell which concept a stored value is.
    ///
    /// From the `concept_labels` view where it has preferred labels with a value
    /// id (the language is then known), and from the catalogue's `value_ids`
    /// for any value id the view did not give (language unknown). Empty for a
    /// head with neither, and for a vocabulary whose labels carry no value ids
    /// (a `reference` list): such a concept is stored under its own id.
    pub fn concept_value_ids(&self) -> Result<Vec<(String, Option<String>, String)>, DuckError> {
        let mut out: Vec<(String, Option<String>, String)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        if self.has_concept_labels() {
            let mut stmt = self.conn.prepare(
                "SELECT DISTINCT concept_id, lang, value_id FROM concept_labels \
                 WHERE kind = 'pref' AND concept_id IS NOT NULL AND value_id IS NOT NULL AND value_id <> '' \
                 ORDER BY concept_id, lang, value_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?.filter(|l| !l.is_empty()),
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let row = row?;
                seen.insert(row.2.clone());
                out.push(row);
            }
        }
        if self.has_catalog {
            let mut stmt = self.conn.prepare(
                "SELECT DISTINCT concept_id, unnest(value_ids) AS value_id FROM concepts \
                 WHERE value_ids IS NOT NULL ORDER BY concept_id, value_id",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?;
            for row in rows {
                if let (concept, Some(value)) = row? {
                    if !value.is_empty() && seen.insert(value.clone()) {
                        out.push((concept, None, value));
                    }
                }
            }
        }
        Ok(out)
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
        let source = if self.has_concept_labels() {
            let mut stmt = self.conn.prepare(
                "SELECT concept_id, collection_id, lang, kind, text, parent_id FROM concept_labels \
                 WHERE concept_id IS NOT NULL \
                 ORDER BY concept_id, collection_id, kind, lang, text",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(VocabLabel {
                    concept_id: r.get(0)?,
                    collection_id: r.get::<_, Option<String>>(1)?.filter(|c| !c.is_empty()),
                    lang: r.get::<_, Option<String>>(2)?.filter(|c| !c.is_empty()),
                    kind: r
                        .get::<_, Option<String>>(3)?
                        .unwrap_or_else(|| "pref".into()),
                    text: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    parent_id: r.get::<_, Option<String>>(5)?.filter(|c| !c.is_empty()),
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
                Ok(VocabLabel {
                    concept_id: r.get(0)?,
                    collection_id: None,
                    lang: None,
                    kind: "pref".into(),
                    text: r.get(1)?,
                    parent_id: None,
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
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("rm-vocab-{tag}-{}-{n}", std::process::id()));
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
        assert!(!r.has_concept_labels());
        let v = r.vocabulary().unwrap();
        assert_eq!(v.source, LabelSource::Catalogue);
        assert_eq!(v.intervals.len(), 3);
        assert_eq!(v.intervals[0].concept_id, "root");
        assert_eq!(v.labels.len(), 3);
        assert!(v.labels.iter().all(|l| l.kind == "pref"
            && l.collection_id.is_none()
            && l.lang.is_none()
            && l.parent_id.is_none()));
        assert!(!v.has_collections() && !v.has_notes());
    }
}
