// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Faceted counts**: the request ([`FacetSpec`]) and answer ([`FacetResults`])
//! types for "how do the resources matching this [`Query`](crate::Query) break
//! down by X". Backend-agnostic like the rest of the IR: `ros-madair-compile`
//! lowers a spec to SQL, `ros-madair-duck` (native) or the browser runs it.
//!
//! # Semantics (the same for every kind)
//!
//! - A bucket's `count` is the number of DISTINCT MATCHING RESOURCES that carry
//!   that value. A resource with two values of the field counts once in each of
//!   the two buckets, so the buckets may sum to MORE than `total`; a resource with
//!   the same value in two tiles still counts once in that bucket.
//! - `missing` is the number of matching resources with NO value at all for the
//!   facet (`total − resources with at least one value`). It is unaffected by a
//!   `limit` or an `under` restriction.
//! - `total` is the size of the matching set, the number `count_records` gives.
//!
//! JSON form (serde, `snake_case`, externally tagged like [`Expr`](crate::Expr)):
//!
//! ```json
//! {"concept": {"field": "period", "limit": 10, "rollup": true, "under": "<concept id>"}}
//! {"ordered": {"field": "construction_date", "boundaries": [-25567, -7305, 10957]}}
//! {"link":    {"field": {"property": "<IRI>"}, "limit": 10}}
//! "model"
//! ```

use serde::{Deserialize, Serialize};

use crate::FieldRef;

/// One facet to compute over a query's matching resources.
///
/// A `field` is a [`FieldRef`]: the model's own alias (optionally dot-qualified),
/// or `{"property": "<IRI>"}` — every field of the right kind carrying that
/// ontology property, in every model the query ranges over. When the query's
/// model is a class reference, an alias is looked up in each model of the class
/// (models without it contribute nothing; none having it is an error).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FacetSpec {
    /// Count per concept value of a concept / reference field.
    Concept {
        field: FieldRef,
        /// Keep only the `limit` largest buckets (count descending, then concept
        /// id ascending — deterministic under ties). `None` = all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// Each resource also counts toward every ANCESTOR of its concept (once
        /// per ancestor, however many of its values lie under it). Needs the
        /// concept catalog. A value the catalog does not list is its own bucket.
        #[serde(default, skip_serializing_if = "is_false")]
        rollup: bool,
        /// Only buckets for this concept and its descendants (its DFS interval,
        /// the concept itself included). Needs the concept catalog.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        under: Option<String>,
    },
    /// Count per range of an ordered (date / number) field.
    ///
    /// `boundaries` are QUANTIZED keys in the field's key space, strictly
    /// ascending — the same integers [`Expr::Range`](crate::Expr::Range) takes
    /// (days from 1970-01-01 for a date, fixed-point for a number). `n`
    /// boundaries give `n + 1` buckets, always all returned, in order:
    /// `(-inf, b0)`, `[b0, b1)`, …, `[b(n-1), +inf)`. A boundary is the first
    /// key of the bucket above it: for a date, the LOWER bound of the value
    /// that starts the bucket.
    ///
    /// On a `date` / `edtf` field a value counts in EVERY bucket its
    /// `[lower, upper]` days overlap (a record dated `0812` counts in both
    /// halves of a facet split at `0812-07`), so the counts can sum to more
    /// than the number of records; [`FacetResult::spans`] says so. On a
    /// `number` field a value is in exactly one bucket.
    Ordered {
        field: FieldRef,
        boundaries: Vec<i64>,
    },
    /// Count per TARGET RESOURCE of a link field ("by parish").
    Link {
        field: FieldRef,
        /// As for `Concept`: count descending, then resource id ascending.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// Count per model (graph id) — for a class-addressed query spanning models.
    Model,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// What a bucket counts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FacetKey {
    /// A concept id.
    Concept(String),
    /// A half-open range of quantized keys `[lo, hi)`; `None` = unbounded.
    Range { lo: Option<i64>, hi: Option<i64> },
    /// A target resource id.
    Resource(String),
    /// A graph id.
    Model(String),
}

/// One bucket of a facet.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FacetBucket {
    pub key: FacetKey,
    /// The concept's label from the concept catalog, when the reader has one and
    /// it lists the concept. `None` for every other kind (name a resource with
    /// the reader's descriptor lookup).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Distinct matching resources in this bucket.
    pub count: u64,
}

/// The answer for one [`FacetSpec`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FacetResult {
    /// For `Concept` / `Link` / `Model`: count descending, then key ascending,
    /// cut at `limit`. For `Ordered`: every bucket, in boundary order.
    pub buckets: Vec<FacetBucket>,
    /// How many buckets there are before `limit` is applied (so a caller can say
    /// "and 37 more"). Equals `buckets.len()` when nothing was cut.
    pub bucket_count: u64,
    /// Matching resources with no value for the facet.
    pub missing: u64,
    /// Set on an `Ordered` facet over a `date` / `edtf` field: a note that a
    /// dated value counts in every bucket its days overlap, so the bucket
    /// counts are not a partition of the records. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spans: Option<String>,
}

/// The text of [`FacetResult::spans`].
pub const FACET_SPANS_NOTE: &str = "a dated value counts in every bucket it overlaps";

/// The answer for a whole request: the matching-set size and one
/// [`FacetResult`] per spec, in request order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FacetResults {
    pub total: u64,
    pub facets: Vec<FacetResult>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_round_trip_through_json() {
        let specs = vec![
            FacetSpec::Concept {
                field: "period".into(),
                limit: Some(10),
                rollup: true,
                under: Some("c-1".into()),
            },
            FacetSpec::Ordered {
                field: FieldRef::property("http://example.org/date"),
                boundaries: vec![-10, 0, 10],
            },
            FacetSpec::Link {
                field: "parish".into(),
                limit: None,
            },
            FacetSpec::Model,
        ];
        let text = serde_json::to_string(&specs).unwrap();
        assert_eq!(
            serde_json::from_str::<Vec<FacetSpec>>(&text).unwrap(),
            specs
        );
    }

    #[test]
    fn the_short_json_forms_parse() {
        let spec: FacetSpec = serde_json::from_str(r#"{"concept": {"field": "period"}}"#).unwrap();
        assert_eq!(
            spec,
            FacetSpec::Concept {
                field: "period".into(),
                limit: None,
                rollup: false,
                under: None
            }
        );
        let spec: FacetSpec =
            serde_json::from_str(r#"{"link": {"field": {"property": "p:P1"}, "limit": 3}}"#)
                .unwrap();
        assert_eq!(
            spec,
            FacetSpec::Link {
                field: FieldRef::property("p:P1"),
                limit: Some(3)
            }
        );
        assert_eq!(
            serde_json::from_str::<FacetSpec>(r#""model""#).unwrap(),
            FacetSpec::Model
        );
    }
}
