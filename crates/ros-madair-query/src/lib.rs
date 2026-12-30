// SPDX-License-Identifier: AGPL-3.0-or-later
//! The typed, schema-validated query **IR** — and the authoring surface around
//! it.
//!
//! A serde-typed intermediate representation for record-selection queries
//! ([`Query`]/[`Expr`]: `Concept`/`Range`/`Bbox`/`HasLink`/`OnLink`/`OnTile`,
//! combined with `All`/`Any`/`Not`), validated against a [`StaticGraph`] (aliases
//! → nodes, datatype → predicate family). This crate is **backend-agnostic**: it
//! defines the IR and the tools to author and inspect it; `ros-madair-duck`
//! compiles the IR to DuckDB SQL over the Parquet substrate. (The v1 head-SQL
//! compiler that used to live here has been deleted along with the head engine.)
//!
//! What remains here besides the IR types:
//!
//! - [`PathResolver`] — resolve a dotted alias path (`address.location`) to its
//!   node, with repairable `UnknownPath` errors that name the closest siblings.
//! - [`ModelCatalog`] — a compact, serializable description of every queryable
//!   path in a model (path → which [`NodePredicate`] to build), the discovery
//!   surface a natural-language → IR layer (a skill / MCP) reads.
//! - [`explain`] — render a [`Query`] back to English, so a caller can VERIFY an
//!   NL → IR translation (notably the `OnTile` "single record" vs `All`
//!   "independent facts" distinction) before running it.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use alizarin_core::extension_type_registry::{ExtensionTypeRegistry, IndexClass};
use alizarin_core::graph::{StaticGraph, StaticNode};
use ros_madair_handlers::ontology;

pub mod facet;
pub use facet::{FacetBucket, FacetKey, FacetResult, FacetResults, FacetSpec};

/// Default row cap for `select_ids` when the query carries no `limit`
/// (mirrors the emitted manifest's default `max_result_rows` budget).
pub const DEFAULT_SELECT_LIMIT: u32 = 1000;

mod text;
pub use text::{uses_text, Descriptor, TextField, TextMode};

// ---------------------------------------------------------------------------
// IR types
// ---------------------------------------------------------------------------

/// A record-selection query against one model's head tables.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Query {
    /// Model reference: the emitted slug (e.g. `"group"`), the graph
    /// UUID, or the graph's display name (a plain JSON string) — or a CLASS
    /// reference (`{"class": "<IRI>"}`), which selects every supplied model of
    /// that ontology class, so the results span models. See [`ModelRef`].
    pub model: ModelRef,
    /// Filter tree; `None` selects every record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#where: Option<Expr>,
    /// What to compute; one SQL statement is compiled per measure.
    pub measures: Vec<Measure>,
    /// Row cap for `select_ids` (defaults to [`DEFAULT_SELECT_LIMIT`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// Boolean filter tree.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Expr {
    /// Conjunction; `all: []` is vacuously true.
    All(Vec<Expr>),
    /// Disjunction; `any: []` is vacuously false.
    Any(Vec<Expr>),
    /// Negation. Rejected over coarse (`has_link`) subtrees — see module docs.
    Not(Box<Expr>),
    /// Concept-valued node predicate. `path` is a node alias (optionally
    /// dot-qualified, e.g. `"basic_info.name"`); `value` is the concept
    /// id (URI/UUID) as interned in `dict`.
    Concept {
        path: String,
        op: ConceptOp,
        value: String,
    },
    /// Resource-link predicate on a `resource-instance(-list)` node.
    /// `target` (a resource UUID) narrows to links plausibly pointing at
    /// that resource; `None` means "has any link on this node".
    /// Always compiles coarse (chunk-granularity) — see module docs.
    ///
    /// `path` may instead address the field by ONTOLOGY PROPERTY (see
    /// [`FieldRef`]; JSON `"path": {"property": "<IRI>"}`): every link field of
    /// the model that carries that property, whatever its alias.
    HasLink {
        path: FieldRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    /// PRESENCE predicate: resources that hold a value on the field `path` (any
    /// datatype). `Not(HasValue)` is "has no value": the complement within the
    /// model in scope. A value is whatever the record's tile stores at the node,
    /// other than JSON `null`, an empty string, an empty list or an empty object.
    /// Exact (negatable); no format change: it reads the stores a head already
    /// has (the melted concept store for a concept field, the edge table for a
    /// link field, the tile rows otherwise). JSON: `{"has_value": {"path": "colour"}}`.
    HasValue { path: String },
    /// Ordered-scalar RANGE predicate on an `Ordered` node (date / edtf / number).
    /// `lo`/`hi` are the QUANTIZED endpoints (inclusive) — the caller quantizes raw
    /// values into the head's key space with the SAME function the emitter used
    /// (`ros_madair_handlers::date_bounds` / `quantize_number`), exactly as a
    /// Concept filter names an interned concept id, not a label. Exact, not coarse.
    ///
    /// - On a `number` field: the value lies in `[lo, hi]`.
    /// - On a `date` / `edtf` field (FORMAT_VERSION 8): the value's days OVERLAP
    ///   `[lo, hi]` — `lower <= hi AND upper >= lo`, an open (NULL) bound of the
    ///   value matching on its side. A record dated `0812` (the whole year)
    ///   matches "March to June 812". `lo` is the LOWER bound of the range's
    ///   first value and `hi` the UPPER bound of its last, so "from 0812 to
    ///   0812" covers the year; "in 812" is the range `[lower(0812), upper(0812)]`.
    Range { path: String, lo: i64, hi: i64 },
    /// The value lies WHOLLY BEFORE `key` on an `Ordered` node: its upper bound
    /// is `< key`. For "before X" on a dated field `key` is X's LOWER bound (so
    /// a record dated `0812` is not before `0812-06`); on a `number` field it is
    /// plain `value < key`. A value with an open upper bound is never before
    /// anything.
    Before { path: String, key: i64 },
    /// The value lies WHOLLY AFTER `key`: its lower bound is `> key`. For "after
    /// X" on a dated field `key` is X's UPPER bound; on a `number` field it is
    /// `value > key`. A value with an open lower bound is never after anything.
    After { path: String, key: i64 },
    /// Spatial bounding-box OVERLAP predicate on a `SpatialBbox` node (geometry,
    /// A8.2). The four fields are the query box's corners in the same lng/lat
    /// space the emitter stored. Selects resources whose geometry's bbox overlaps
    /// the query box — a strict SUPERSET of true `sfIntersects`, so it always
    /// compiles `coarse: true`: the head answers the candidate set (no false
    /// negatives) and the client verifies exact intersection on hydrated tiles,
    /// exactly the residual contract `has_link` already uses.
    Bbox {
        path: String,
        min_lng: f64,
        min_lat: f64,
        max_lng: f64,
        max_lat: f64,
    },
    /// Spatial prune via the grid-cell edge (`grid_<graphid>.parquet`). Like
    /// [`Expr::Bbox`] it selects resources near the query box, but it lowers to a
    /// `cell IN (cells_in_box(...))` semijoin over the cell-sorted grid edge —
    /// reading only the overlapping cells' row groups — instead of scanning the
    /// `tiles` view's promoted `geo_*` columns (which, once tiles are partitioned
    /// by nodegroup, cannot zone-map-prune the geo-less partitions). It is a
    /// cell-granular SUPERSET (a resource in a box-edge cell can fall just outside
    /// the exact box, ~cell-size slop), so like `Bbox` it compiles coarse and
    /// cannot be soundly negated; refine exactly client-side if needed. The
    /// in-substrate spatial prune — no R-tree download, no `tiles` scan.
    /// Substrate-only (`ros-madair-duck`/`-compile`).
    GridBox {
        path: String,
        min_lng: f64,
        min_lat: f64,
        max_lng: f64,
        max_lat: f64,
    },
    /// Cross-resource PATH predicate: resources whose `path` link points at a
    /// resource (of `model`) that matches `where`. `path` is a
    /// `resource-instance(-list)` node alias (dot-qualified to reach it through
    /// within-resource nodegroups); `model` names the TARGET model the inner
    /// predicate is evaluated against — the link node's config does not carry the
    /// target, so the hop declares it. Nestable: a `where` that is itself an
    /// `OnLink` is a multi-hop chain. Substrate-only — it lowers to an edge-table
    /// semijoin (`ros-madair-duck`), not head SQL.
    ///
    /// Both ends may be addressed through the ontology instead of per-model names:
    /// `path` by PROPERTY (`{"property": "<IRI>"}`, see [`FieldRef`]) — every link
    /// field of the model in scope carrying it — and `model` by CLASS
    /// (`{"class": "<IRI>"}`, see [`ModelRef`]) — every supplied model of that
    /// class. Together: "follow property P to anything of class C, whatever each
    /// model calls the field". The hop is then the union over the matching
    /// (field, model) pairs.
    OnLink {
        path: FieldRef,
        model: ModelRef,
        #[serde(rename = "where")]
        r#where: Box<Expr>,
    },
    /// Same-TILE correlation: every child must be satisfied by ONE tile (one
    /// nodegroup instance) of the resource — not merely somewhere in the resource
    /// (that is `All`). "built by Lanyon between 1860–1900" is
    /// `OnTile([date ∈ range, architect → …Lanyon])`: the SAME construction event
    /// must carry both, so a resource whose 1855 build was Lanyon's and whose
    /// 1870 restoration was another's does NOT match. Children must resolve to a
    /// single nodegroup (a tile belongs to one nodegroup); mixing nodegroups is a
    /// typed error. Substrate-only — it lowers to a single-tile predicate with any
    /// link/hop child joined on `edges.src_tile` (`ros-madair-duck`), which the
    /// head schema cannot express.
    OnTile(Vec<Expr>),
    /// Reverse PATH predicate: resources that link TO `target` through ANY
    /// predicate (untyped backlinks — "what references this resource"). The
    /// complement of a typed `OnLink` hop: `OnLink` walks a resource's own links
    /// forward; `Backlink` finds every resource pointing AT a given one, across
    /// all relationships. Substrate-only — it lowers to a semijoin over the
    /// REVERSE edge index (`redges_*.parquet` → the `edges_rev` view), sorted
    /// `(target_resource, src_node)` so this target-anchored lookup zone-map
    /// prunes (the src-first forward `edges` table could not). EXACT (negatable).
    Backlink { target: String },
    /// Typed REVERSE hop — the mirror of [`Expr::OnLink`]. `OnLink` walks a
    /// resource's OWN links forward; `OnBacklink` selects resources of THIS model
    /// that are the TARGET of a `path` edge whose SOURCE (of `model`) matches
    /// `where`. It answers "buildings whose keyholder works for an NGO" with the
    /// BUILDING as the result: `path` = the source model's link alias
    /// (`keyholder_for`), `model` = the SOURCE model (`Person`), `where` = a
    /// predicate over that source. Lowers to the forward edge-table semijoin read
    /// from the target side — keep each `target_resource` whose `src_resource` is in
    /// the inner set. Substrate-only; exact (the semijoin is not a coarse superset).
    ///
    /// As with [`Expr::OnLink`], `path` may be a PROPERTY and `model` a CLASS
    /// reference; here both describe the SOURCE side, so the hop is the union over
    /// every source model of the class and every link field of it carrying the
    /// property.
    OnBacklink {
        path: FieldRef,
        model: ModelRef,
        #[serde(rename = "where")]
        r#where: Box<Expr>,
    },
    /// Resource-IDENTITY leaf: the listed resources THEMSELVES — those of `ids`
    /// that are resources of the model in scope (`Query.model` at the top, the
    /// hop's `model` inside an `OnLink`/`OnBacklink` `where`); an id of another
    /// model, or one the head does not carry, selects nothing. Every other leaf
    /// that names a resource id ([`Expr::HasLink`]'s and [`Expr::Backlink`]'s
    /// `target`) selects that resource's REFERRERS, so without this there is no
    /// way to anchor a walk that starts AT a known resource and goes forward —
    /// `OnBacklink { path: p, model: M, where: Resource { ids: [seed] } }` is
    /// "what the seed links to through `p`" — nor to say "other than this one"
    /// (`Not(Resource { ids: [seed] })`). `ids: []` selects nothing. Exact
    /// (negatable). Substrate-only (`ros-madair-duck`/`-compile`). JSON:
    /// `{"resource": {"ids": ["…"]}}`.
    Resource { ids: Vec<String> },
    /// Full-text match over the head's native text index (the optional
    /// `text_<graphid>.parquet` store): resources of the model in scope in which
    /// EVERY term of `query` occurs. `query` is split with the same tokeniser the
    /// index was built with (diacritics and case folded; no stemming, no stop
    /// words), so `"Aonach Mór"` is the two terms `aonach`, `mor`. The terms may
    /// occur in different fields of the resource.
    ///
    /// `fields` restricts the match to those fields (empty = every indexed field:
    /// the resource descriptors `name`/`description` and whichever string nodes
    /// the head was emitted with). `mode: prefix` lets the LAST term match any
    /// token starting with it (as-you-type). A set-valued leaf like any other: it
    /// composes under `All`/`Any`/`Not` and inside a hop's `where`. No ranking
    /// here — a ranked search is the reader's `search` call. Not supported:
    /// phrases/proximity, stemming, fuzzy matching; not accepted inside `on_tile`.
    /// A reader with no text index refuses the query. See [`TextField`].
    Text {
        query: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<TextField>,
        #[serde(default, skip_serializing_if = "TextMode::is_default")]
        mode: TextMode,
    },
}

// ---------------------------------------------------------------------------
// Ontology addressing: a field by property, a model by class
// ---------------------------------------------------------------------------

/// How a link `path` (`HasLink` / `OnLink` / `OnBacklink`) names its field.
///
/// - **`Alias`** — the model's own node alias (optionally dot-qualified). JSON: a
///   plain string, `"path": "keyholder"`.
/// - **`Property`** — an ontology property IRI/CURIE, matched against the
///   annotations the model itself carries; it stands for EVERY link field
///   addressable by that property (forward, or as a declared inverse). JSON:
///   `"path": {"property": "<IRI>"}`.
///
/// `From<&str>` / `From<String>` build the `Alias` form, so `path: "keyholder".into()`
/// reads as it always did.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FieldRef {
    Alias(String),
    Property(String),
}

/// How a query (`Query.model`) or a hop (`OnLink.model` / `OnBacklink.model`)
/// names a model: the model itself (`Id` — a plain JSON string, as always: the
/// graph id for a hop; id, slug or display name for a query, as the caller
/// resolves it) or an
/// ontology `Class` — every supplied model whose class matches. JSON:
/// `"model": {"class": "<IRI>"}`.
///
/// `From<&str>` / `From<String>` build the `Id` form, and an `Id` compares equal
/// to the `str` / `String` it holds (a `Class` to none), so code that looks a
/// model up by id reads as it did when the field was a string.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ModelRef {
    Id(String),
    Class(String),
}

impl FieldRef {
    /// A property-addressed path.
    pub fn property(property: impl Into<String>) -> Self {
        FieldRef::Property(property.into())
    }
    /// The alias, if this names the field by alias.
    pub fn as_alias(&self) -> Option<&str> {
        match self {
            FieldRef::Alias(alias) => Some(alias),
            FieldRef::Property(_) => None,
        }
    }
}

impl ModelRef {
    /// A class-addressed model.
    pub fn class(class: impl Into<String>) -> Self {
        ModelRef::Class(class.into())
    }
    /// The graph id (or slug/name, before a caller resolves it), if this names
    /// one model.
    pub fn as_id(&self) -> Option<&str> {
        match self {
            ModelRef::Id(id) => Some(id),
            ModelRef::Class(_) => None,
        }
    }
}

impl From<&str> for FieldRef {
    fn from(alias: &str) -> Self {
        FieldRef::Alias(alias.to_string())
    }
}
impl From<String> for FieldRef {
    fn from(alias: String) -> Self {
        FieldRef::Alias(alias)
    }
}
impl From<&String> for FieldRef {
    fn from(alias: &String) -> Self {
        FieldRef::Alias(alias.clone())
    }
}
impl From<&FieldRef> for FieldRef {
    fn from(path: &FieldRef) -> Self {
        path.clone()
    }
}
impl From<&ModelRef> for ModelRef {
    fn from(model: &ModelRef) -> Self {
        model.clone()
    }
}
impl From<&str> for ModelRef {
    fn from(id: &str) -> Self {
        ModelRef::Id(id.to_string())
    }
}
impl From<String> for ModelRef {
    fn from(id: String) -> Self {
        ModelRef::Id(id)
    }
}
impl From<&String> for ModelRef {
    fn from(id: &String) -> Self {
        ModelRef::Id(id.clone())
    }
}

/// The alias as written; a property as `property:<IRI>`.
impl fmt::Display for FieldRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldRef::Alias(alias) => f.write_str(alias),
            FieldRef::Property(property) => write!(f, "property:{property}"),
        }
    }
}
/// The id as written; a class as `class:<IRI>`.
impl fmt::Display for ModelRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelRef::Id(id) => f.write_str(id),
            ModelRef::Class(class) => write!(f, "class:{class}"),
        }
    }
}

/// Wire form shared by the two references: a plain string, or a one-key object.
macro_rules! ref_serde {
    ($ty:ident, $plain:ident, $tagged:ident, $key:literal) => {
        impl Serialize for $ty {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeMap;
                match self {
                    $ty::$plain(v) => s.serialize_str(v),
                    $ty::$tagged(v) => {
                        let mut map = s.serialize_map(Some(1))?;
                        map.serialize_entry($key, v)?;
                        map.end()
                    }
                }
            }
        }
        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                #[derive(Deserialize)]
                #[serde(untagged)]
                enum Wire {
                    Plain(String),
                    Tagged {
                        #[serde(rename = $key)]
                        value: String,
                    },
                }
                Ok(match Wire::deserialize(d)? {
                    Wire::Plain(v) => $ty::$plain(v),
                    Wire::Tagged { value } => $ty::$tagged(value),
                })
            }
        }
    };
}
ref_serde!(FieldRef, Alias, Property, "property");
ref_serde!(ModelRef, Id, Class, "class");

/// A property-addressed link path — shorthand for [`FieldRef::Property`].
pub fn by_property(property: &str) -> FieldRef {
    FieldRef::Property(property.to_string())
}

/// A class-addressed hop model — shorthand for [`ModelRef::Class`].
pub fn by_class(class: &str) -> ModelRef {
    ModelRef::Class(class.to_string())
}

impl PartialEq<str> for ModelRef {
    fn eq(&self, other: &str) -> bool {
        self.as_id() == Some(other)
    }
}
impl PartialEq<&str> for ModelRef {
    fn eq(&self, other: &&str) -> bool {
        self.as_id() == Some(*other)
    }
}
impl PartialEq<String> for ModelRef {
    fn eq(&self, other: &String) -> bool {
        self.as_id() == Some(other.as_str())
    }
}
impl PartialEq<ModelRef> for String {
    fn eq(&self, other: &ModelRef) -> bool {
        other == self
    }
}
impl PartialEq<ModelRef> for str {
    fn eq(&self, other: &ModelRef) -> bool {
        other == self
    }
}

/// Caller-supplied sub-property / sub-class knowledge — the ONLY ontology
/// reasoning there is. Matching a property or class reference against a model's
/// annotations is exact on the string as stored; with an expansion, a reference
/// to `P` also matches everything listed under `P` here. Nothing is inferred and
/// no ontology is loaded: the lists are taken as given and are NOT closed
/// transitively (list every descendant you mean). The default is empty — exact
/// matching only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OntologyExpansion {
    /// property → the properties that also count as it (its sub-properties).
    pub sub_properties: HashMap<String, Vec<String>>,
    /// class → the classes that also count as it (its sub-classes).
    pub sub_classes: HashMap<String, Vec<String>>,
    /// property → its INVERSE property (`P → Q`: "x P y" is "y Q x"). Read in BOTH
    /// directions — listing `P → Q` also makes P the inverse of Q — so a link
    /// field carrying P can be addressed from its target's side as Q, and one
    /// carrying Q as P. This (and a field's own non-empty
    /// `config.graphs[].inverseOntologyProperty`) is the only source of inverses:
    /// no built-in ontology knowledge, no guessing from names like `P14i_…`.
    pub inverse_properties: HashMap<String, String>,
}

impl OntologyExpansion {
    /// Does a field annotated `stored` satisfy a reference to property `wanted`?
    pub fn property_matches(&self, wanted: &str, stored: &str) -> bool {
        wanted == stored
            || self
                .sub_properties
                .get(wanted)
                .is_some_and(|subs| subs.iter().any(|s| s == stored))
    }
    /// The properties this expansion declares as the inverse of `property`, from
    /// either side of an `inverse_properties` entry (deduplicated, sorted).
    pub fn inverses_of(&self, property: &str) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        if let Some(q) = self.inverse_properties.get(property) {
            out.push(q.as_str());
        }
        for (p, q) in &self.inverse_properties {
            if q == property && !out.contains(&p.as_str()) {
                out.push(p.as_str());
            }
        }
        out.sort_unstable();
        out
    }
    /// Does a model annotated `stored` satisfy a reference to class `wanted`?
    pub fn class_matches(&self, wanted: &str, stored: &str) -> bool {
        wanted == stored
            || self
                .sub_classes
                .get(wanted)
                .is_some_and(|subs| subs.iter().any(|s| s == stored))
    }
}

// ---- what a graph carries -------------------------------------------------
//
// The annotation readers themselves live in `ros_madair_handlers::ontology` — the
// one home shared with the compiler and the emitter. Only what needs the caller's
// [`OntologyExpansion`] is defined here.

/// The inverse properties under which a link field can be addressed FROM ITS
/// TARGET'S SIDE, when the target is model `toward` (`None` = toward any model):
///
/// - what the field declares in its own config for `toward`
///   ([`ontology::link_declared_inverses`]);
/// - for every forward property of the field ([`ontology::link_properties`]), what
///   `expansion.inverse_properties` gives as its inverse (either direction) —
///   provided the field can target `toward` at all
///   ([`ontology::link_can_target`]).
///
/// Deduplicated, in that order. Nothing is inferred beyond these two sources.
pub fn link_inverse_properties(
    graph: &StaticGraph,
    node: &StaticNode,
    toward: Option<&str>,
    expansion: &OntologyExpansion,
) -> Vec<String> {
    let mut out = ontology::link_declared_inverses(node, toward);
    if toward.is_none_or(|t| ontology::link_can_target(node, t)) {
        for forward in ontology::link_properties(graph, node) {
            for inverse in expansion.inverses_of(&forward) {
                if !out.iter().any(|x| x == inverse) {
                    out.push(inverse.to_string());
                }
            }
        }
    }
    out
}

/// Operators for [`Expr::Concept`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConceptOp {
    /// Exact concept match.
    Is,
    /// The tagged concept is the named concept or any descendant of it
    /// (DFS-interval `BETWEEN`).
    DescendantOrSelfOf,
}

/// What a compiled statement computes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// `SELECT COUNT(*)` over matching records.
    CountRecords,
    /// `SELECT` the matching resource UUIDs (via `dict`), `LIMIT`ed.
    SelectIds,
}

// ---------------------------------------------------------------------------
// Errors (M2.2: typed and repairable)
// ---------------------------------------------------------------------------

/// Validation/compilation errors. Serializable so agents/clients can
/// repair queries mechanically; every variant names what *would* work.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QueryError {
    /// `Query.model` does not name this graph.
    ModelMismatch {
        requested: String,
        /// The identifiers that would have matched: slug, graph id, name.
        expected: Vec<String>,
    },
    /// A path component matched no node alias. `siblings` names up to
    /// three valid aliases at the failing position (closest first).
    UnknownPath {
        path: String,
        /// The specific component that failed to resolve.
        component: String,
        siblings: Vec<String>,
    },
    /// The node exists but its datatype is not head-indexed: strings,
    /// numbers, dates, semantic nodes, geometry, … live only in the body
    /// chunks. Such predicates are post-filter only (M2.4 residual).
    NotHeadIndexed { path: String, datatype: String },
    /// The node exists and is head-indexed, but under a different
    /// predicate family (e.g. `concept` op on a resource-instance node).
    DatatypeMismatch {
        path: String,
        datatype: String,
        /// Datatype family the predicate requires.
        expected: String,
    },
    /// `Not` wrapping a coarse (`has_link`) subtree would silently drop
    /// records (over-approximation negated = under-approximation).
    NegatedCoarsePredicate { path: String },
    /// `measures` was empty — nothing to compile.
    EmptyMeasures,
    /// A layered operation was handed no layers. Over zero layers the answer is
    /// not 0, it is a caller bug.
    NoLayers,
    /// The IR uses a capability the target backend does not implement. Retained
    /// as a typed, serializable signal for backends/validators that need it.
    Unsupported { feature: String },
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QueryError::ModelMismatch {
                requested,
                expected,
            } => write!(
                f,
                "model '{}' does not match this graph (expected one of: {})",
                requested,
                expected.join(", ")
            ),
            QueryError::UnknownPath {
                path,
                component,
                siblings,
            } => {
                write!(f, "unknown alias '{}' in path '{}'", component, path)?;
                if !siblings.is_empty() {
                    write!(f, "; did you mean one of: {}?", siblings.join(", "))?;
                }
                Ok(())
            }
            QueryError::NotHeadIndexed { path, datatype } => write!(
                f,
                "path '{}' has datatype '{}': not head-indexed; post-filter only",
                path, datatype
            ),
            QueryError::DatatypeMismatch {
                path,
                datatype,
                expected,
            } => write!(
                f,
                "path '{}' has datatype '{}' but this predicate requires a {} datatype",
                path, datatype, expected
            ),
            QueryError::NegatedCoarsePredicate { path } => write!(
                f,
                "cannot negate coarse link predicate on '{}': \
                 chunk-level link summaries over-approximate, so NOT would \
                 drop matching records; evaluate the negation post-hydration",
                path
            ),
            QueryError::EmptyMeasures => write!(f, "query has no measures; nothing to compile"),
            QueryError::NoLayers => write!(
                f,
                "layered count over zero layers: pass the layer schemas, base first"
            ),
            QueryError::Unsupported { feature } => {
                write!(f, "feature not supported by this backend: {feature}")
            }
        }
    }
}

impl std::error::Error for QueryError {}

/// A model's name in the caller's languages: the graph `name` in the first of
/// `languages` it is written in (a tag answers for its subtags), else English,
/// else its lowest language tag. With no languages that is the emitter's rule
/// for the manifest slug. Never `StaticGraph::display_name`: for a name written
/// in several languages that returns whichever key the map yielded first when
/// the graph was read, which differs from one process to the next.
pub fn graph_name_in(graph: &StaticGraph, languages: &[&str]) -> String {
    let t = &graph.name.translations;
    let under = |want: &str| {
        let mut hits: Vec<(&String, &String)> = t
            .iter()
            .filter(|(k, _)| k.as_str() == want || k.starts_with(&format!("{want}-")))
            .collect();
        hits.sort();
        hits.first().map(|(_, v)| (*v).clone())
    };
    languages
        .iter()
        .find_map(|l| under(l))
        .or_else(|| under("en"))
        .or_else(|| {
            let mut all: Vec<(&String, &String)> = t.iter().collect();
            all.sort();
            all.first().map(|(_, v)| (*v).clone())
        })
        .unwrap_or_default()
}

/// Slug derivation matching `ros-madair-emit` (lowercase, runs of
/// non-alphanumerics collapsed to single hyphens, trimmed).
fn emit_slug(name: &str) -> String {
    let mut s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    s.trim_matches('-').to_string()
}

// ---------------------------------------------------------------------------
// Path resolution (M2.2: alias → node UUID, with repairable errors)
// ---------------------------------------------------------------------------

struct PathResolver<'g> {
    graph: &'g StaticGraph,
    /// domain node id -> child node ids (built from edges; independent of
    /// whether `build_indices` ran).
    children: HashMap<&'g str, Vec<&'g str>>,
    nodes_by_id: HashMap<&'g str, &'g StaticNode>,
}

impl<'g> PathResolver<'g> {
    fn new(graph: &'g StaticGraph) -> Self {
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for edge in graph.edges_slice() {
            children
                .entry(edge.domainnode_id.as_str())
                .or_default()
                .push(edge.rangenode_id.as_str());
        }
        let nodes_by_id = graph
            .nodes_slice()
            .iter()
            .map(|n| (n.nodeid.as_str(), n))
            .collect();
        Self {
            graph,
            children,
            nodes_by_id,
        }
    }

    /// Resolve a path (bare alias, or dot-separated aliases walked from
    /// the root) to its node.
    fn resolve(&self, path: &str) -> Result<&'g StaticNode, QueryError> {
        let components: Vec<&str> = path.split('.').collect();
        if components.len() == 1 {
            // Bare alias: global lookup; suggestions ranked over every alias.
            let alias = components[0];
            return self.graph.find_node_by_alias(alias).ok_or_else(|| {
                let all: Vec<&str> = self
                    .graph
                    .nodes_slice()
                    .iter()
                    .filter_map(|n| n.alias.as_deref())
                    .collect();
                QueryError::UnknownPath {
                    path: path.to_string(),
                    component: alias.to_string(),
                    siblings: closest(alias, &all),
                }
            });
        }

        // Dotted path: walk the schema tree from the root by alias.
        let mut current: &StaticNode = self.graph.get_root();
        for component in &components {
            let child_ids = self
                .children
                .get(current.nodeid.as_str())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let child_nodes: Vec<&StaticNode> = child_ids
                .iter()
                .filter_map(|id| self.nodes_by_id.get(id).copied())
                .collect();
            match child_nodes
                .iter()
                .find(|n| n.alias.as_deref() == Some(*component))
            {
                Some(node) => current = node,
                None => {
                    let sibling_aliases: Vec<&str> = child_nodes
                        .iter()
                        .filter_map(|n| n.alias.as_deref())
                        .collect();
                    return Err(QueryError::UnknownPath {
                        path: path.to_string(),
                        component: (*component).to_string(),
                        siblings: closest(component, &sibling_aliases),
                    });
                }
            }
        }
        Ok(current)
    }
}

/// Rank `candidates` by edit distance to `target` (ties alphabetical)
/// and return up to three.
fn closest(target: &str, candidates: &[&str]) -> Vec<String> {
    let mut ranked: Vec<(&str, usize)> = candidates
        .iter()
        .map(|c| (*c, levenshtein(target, c)))
        .collect();
    ranked.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)));
    ranked.dedup_by(|a, b| a.0 == b.0);
    ranked
        .into_iter()
        .take(3)
        .map(|(c, _)| c.to_string())
        .collect()
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

// ---------------------------------------------------------------------------
// Datatype families (matching ros-madair-emit's head-indexing rules)
// ---------------------------------------------------------------------------

/// A node's config as a JSON object (the wire shape `datatype_index_spec`
/// and extension handlers expect), or `None` when the node has no config.
/// Mirrors the emitter's `head::node_config_value` — it lets a handler
/// (e.g. the CLM reference handler) resolve its own collection; the
/// compiler never inspects config keys directly.
fn node_config_value(node: &StaticNode) -> Option<serde_json::Value> {
    if node.config.is_empty() {
        return None;
    }
    Some(serde_json::Value::Object(
        node.config
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    ))
}

// ---------------------------------------------------------------------------
// Model catalog (discovery surface for an LLM / MCP translation layer)
// ---------------------------------------------------------------------------

/// Which IR predicate a node answers — the discovery hint a caller needs to know
/// *which* [`Expr`] to build for a path, without trial-and-error.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodePredicate {
    /// concept / concept-list / domain-value / (ext) reference → [`Expr::Concept`].
    Concept,
    /// date / ordered scalar → [`Expr::Range`].
    Range,
    /// geometry → [`Expr::Bbox`].
    Bbox,
    /// resource-instance(-list) → [`Expr::HasLink`], and [`Expr::OnLink`] for a
    /// cross-model hop (whose inner predicate can nest an [`Expr::OnTile`]).
    Link,
    /// Not substrate-indexed — available only in the hydrated tile (post-filter).
    Detail,
}

/// One queryable path in a model: enough for a caller to form a predicate against
/// it without loading the whole graph.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PathDescriptor {
    /// Dotted alias path from the root (e.g. `"construction.founded"`); also usable
    /// bare (`"founded"`) when the alias is unambiguous.
    pub path: String,
    /// The leaf alias.
    pub alias: String,
    /// The Arches datatype.
    pub datatype: String,
    /// Which IR predicate this node answers.
    pub predicate: NodePredicate,
    /// The node's nodegroup id — the correlation unit for [`Expr::OnTile`]: two
    /// paths sharing a `nodegroup` can be co-required on one tile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodegroup: Option<String>,
    /// For a `Link` node: the permitted target **model** graph-ids it may point at,
    /// from the node's `graphs` schema config, so an [`Expr::OnLink`] hop's `model`
    /// can be discovered. This is schema-level (which models a hop *may* reach), NOT
    /// the retired per-tile `link_targets` column (actual target resources, now the
    /// edge table). Empty when the model does not declare them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_models: Vec<String>,
    /// The node's own ontology class(es) (`ontologyclass`). For a link field this
    /// is the class the model gives the thing linked to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    /// The ontology property on the schema edge into this node (`parentproperty`,
    /// else the edge's `ontologyproperty`). For a `Link` node this is the property
    /// a `{"property": …}` path addresses it by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property: Option<String>,
    /// For a `Link` node: the class(es) of its parent node — the DOMAIN of
    /// `property` (`ontology::link_domain_classes`, as the relationship summary
    /// records it).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domain_classes: Vec<String>,
    /// For a `Link` node: any further properties it can be addressed by — the
    /// non-empty `config.graphs[].ontologyProperty` values other than `property`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relation_properties: Vec<String>,
    /// For a `Link` node: the inverse properties its own config declares
    /// (non-empty `config.graphs[].inverseOntologyProperty`) — the names it can be
    /// addressed by from the TARGET model's side with no caller-supplied map.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inverse_properties: Vec<String>,
}

/// A compact, serializable description of every queryable path in one model — the
/// discovery surface for a natural-language → IR translation layer (e.g. Clódóir's
/// skill / MCP). Build it once per model; hold it or transmit it as JSON. It
/// answers "what can I filter on, and with which predicate?" so a caller forms a
/// valid query without holding the whole graph or guessing datatypes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelCatalog {
    /// The emitted slug (a valid [`Query::model`]).
    pub model: String,
    /// The graph UUID.
    pub graph_id: String,
    /// The display name.
    pub name: String,
    /// The model's ontology class(es) — its root node's `ontologyclass`; what a
    /// class-addressed `model` (`{"class": …}`) is matched against. Empty (and
    /// omitted from JSON) when the model is not typed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    /// Every aliased path, sorted by path for a stable surface.
    pub paths: Vec<PathDescriptor>,
}

impl ModelCatalog {
    /// Build the catalog for `graph`. Pass the extension registry to classify
    /// extension datatypes (e.g. CLM `reference` → `Concept`); with `None`, only
    /// core datatypes classify and extension nodes read as `Detail` — the same
    /// registry discipline `ros-madair-duck`'s compiler follows.
    pub fn build(graph: &StaticGraph, registry: Option<&ExtensionTypeRegistry>) -> Self {
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for e in graph.edges_slice() {
            children
                .entry(e.domainnode_id.as_str())
                .or_default()
                .push(e.rangenode_id.as_str());
        }
        let by_id: HashMap<&str, &StaticNode> = graph
            .nodes_slice()
            .iter()
            .map(|n| (n.nodeid.as_str(), n))
            .collect();

        let root = graph.get_root();
        let mut paths = Vec::new();
        // DFS from root; `path` is the node's dotted path ("" for the root, which is
        // not itself a queryable component). An aliasless intermediate node is
        // transparent — it contributes no path component and is not emitted.
        let mut stack: Vec<(&StaticNode, String)> = vec![(root, String::new())];
        while let Some((node, path)) = stack.pop() {
            // A transient node (alizarin's `@` alias: a display artifact such as
            // a linked-text's rendered form) never holds data, so it is not a
            // field of the model.
            if node.is_transient() {
                continue;
            }
            if node.alias.is_some() && !path.is_empty() {
                let predicate = predicate_of(node, registry);
                let is_link = predicate == NodePredicate::Link;
                // Read through `handlers::ontology`, as the compiler and the
                // relationship summary do: `property` + `relation_properties` is
                // exactly `link_properties`, classes are the same lists.
                let property = ontology::property_into(graph, node);
                paths.push(PathDescriptor {
                    path: path.clone(),
                    alias: node.alias.clone().unwrap_or_default(),
                    datatype: node.datatype.clone(),
                    predicate,
                    nodegroup: node.nodegroup_id.clone(),
                    target_models: target_models_of(node),
                    classes: ontology::node_classes(node),
                    domain_classes: if is_link {
                        ontology::link_domain_classes(graph, node)
                    } else {
                        Vec::new()
                    },
                    relation_properties: if is_link {
                        ontology::link_properties(graph, node)
                            .into_iter()
                            .filter(|p| Some(p) != property.as_ref())
                            .collect()
                    } else {
                        Vec::new()
                    },
                    inverse_properties: if is_link {
                        ontology::link_declared_inverses(node, None)
                    } else {
                        Vec::new()
                    },
                    property,
                });
            }
            for cid in children
                .get(node.nodeid.as_str())
                .map(Vec::as_slice)
                .unwrap_or(&[])
            {
                let Some(child) = by_id.get(cid).copied() else {
                    continue;
                };
                let child_path = match child.alias.as_deref() {
                    Some(a) if path.is_empty() => a.to_string(),
                    Some(a) => format!("{path}.{a}"),
                    None => path.clone(),
                };
                stack.push((child, child_path));
            }
        }
        paths.sort_by(|a, b| a.path.cmp(&b.path));

        let name = graph_name_in(graph, &[]);
        ModelCatalog {
            model: emit_slug(&name),
            graph_id: graph.graph_id().to_string(),
            name,
            classes: ontology::model_classes(graph),
            paths,
        }
    }

    /// Rank paths by closeness to `term` (exact, then substring, then edit distance
    /// over both the alias and the dotted path), returning up to `limit`. A typo /
    /// prefix aid — synonym reasoning ("builder" → "architect") is the caller's job,
    /// over [`paths`](Self::paths) as the vocabulary.
    pub fn search(&self, term: &str, limit: usize) -> Vec<&PathDescriptor> {
        let t = term.to_lowercase();
        let mut scored: Vec<(&PathDescriptor, usize)> = self
            .paths
            .iter()
            .map(|p| {
                let a = p.alias.to_lowercase();
                let path = p.path.to_lowercase();
                let score = if a == t || path == t {
                    0
                } else if a.contains(&t) || path.contains(&t) {
                    1
                } else {
                    2 + levenshtein(&t, &a).min(levenshtein(&t, &path))
                };
                (p, score)
            })
            .collect();
        scored.sort_by(|x, y| x.1.cmp(&y.1).then_with(|| x.0.path.cmp(&y.0.path)));
        scored.into_iter().take(limit).map(|(p, _)| p).collect()
    }
}

/// Map a node's index class to the IR predicate it answers.
fn predicate_of(node: &StaticNode, registry: Option<&ExtensionTypeRegistry>) -> NodePredicate {
    match ros_madair_handlers::node_index_class(
        &node.datatype,
        node_config_value(node).as_ref(),
        registry,
    ) {
        IndexClass::ConceptHierarchical { .. } => NodePredicate::Concept,
        IndexClass::Ordered => NodePredicate::Range,
        IndexClass::SpatialBbox => NodePredicate::Bbox,
        IndexClass::Link => NodePredicate::Link,
        IndexClass::DetailOnly => NodePredicate::Detail,
    }
}

/// The permitted target model graph-ids of a resource-instance node, from its
/// `graphs` config (the Arches convention). Empty when absent — the hop's `model`
/// then has to be supplied explicitly.
fn target_models_of(node: &StaticNode) -> Vec<String> {
    ontology::link_declared_targets(node)
        .into_iter()
        .map(String::from)
        .collect()
}

// ---------------------------------------------------------------------------
// Explain (IR → English, for verifying a NL → IR translation)
// ---------------------------------------------------------------------------

/// Render a query back to English prose so a caller — or an LLM/skill — can VERIFY
/// a natural-language → IR translation before running it. The distinction it exists
/// to surface: `OnTile` reads as "a single <nodegroup> record where …" (correlated),
/// while `All` reads as a plain conjunction (independent across the resource) — the
/// tell that catches a "built by Lanyon in 1860" which silently became two separate
/// facts.
///
/// Values render as-is (concept/resource ids, quantized range endpoints); structure,
/// not labels, is what catches a mistranslation. A caller holding a label map can
/// substitute human labels afterward.
pub fn explain(query: &Query, graph: &StaticGraph) -> String {
    let resolver = PathResolver::new(graph);
    let verb = match (
        query.measures.contains(&Measure::CountRecords),
        query.measures.contains(&Measure::SelectIds),
    ) {
        (true, true) => "Count and list",
        (true, false) => "Count",
        _ => "List",
    };
    let clause = match &query.r#where {
        Some(e) => format!("where {}", explain_expr(e, &resolver, graph)),
        None => "(no filter)".to_string(),
    };
    match &query.model {
        ModelRef::Id(model) => format!("{verb} '{model}' records {clause}."),
        ModelRef::Class(class) => format!("{verb} records of class '{class}' {clause}."),
    }
}

fn explain_expr(expr: &Expr, resolver: &PathResolver, graph: &StaticGraph) -> String {
    match expr {
        Expr::All(cs) if cs.is_empty() => "anything".to_string(),
        Expr::Any(cs) if cs.is_empty() => "nothing".to_string(),
        Expr::All(cs) => explain_join(cs, " and ", resolver, graph),
        Expr::Any(cs) => explain_join(cs, " or ", resolver, graph),
        Expr::Not(inner) => format!("not ({})", explain_expr(inner, resolver, graph)),
        Expr::Concept { path, op, value } => match op {
            ConceptOp::Is => format!("{path} is {value}"),
            ConceptOp::DescendantOrSelfOf => format!("{path} is {value} or a narrower concept"),
        },
        Expr::Range { path, lo, hi } => format!("{path} is between {lo} and {hi} (quantized)"),
        Expr::Before { path, key } => format!("{path} is wholly before {key} (quantized)"),
        Expr::After { path, key } => format!("{path} is wholly after {key} (quantized)"),
        Expr::Bbox {
            path,
            min_lng,
            min_lat,
            max_lng,
            max_lat,
        } => {
            format!("{path} lies within ({min_lng}, {min_lat})–({max_lng}, {max_lat})")
        }
        Expr::GridBox {
            path,
            min_lng,
            min_lat,
            max_lng,
            max_lat,
        } => {
            format!("{path} lies in a grid cell overlapping ({min_lng}, {min_lat})–({max_lng}, {max_lat})")
        }
        Expr::HasValue { path } => format!("{path} has a value"),
        Expr::HasLink { path, target } => {
            let path = explain_field(path);
            match target {
                Some(t) => format!("{path} links to {t}"),
                None => format!("{path} has any link"),
            }
        }
        Expr::OnLink {
            path,
            model,
            r#where,
        } => format!(
            "{} points to {} where {}",
            explain_field(path),
            explain_model(model),
            explain_expr(r#where, resolver, graph)
        ),
        Expr::OnTile(cs) => format!(
            "a single {} record where {}",
            tile_group_name(cs, resolver, graph),
            explain_join(cs, " and ", resolver, graph)
        ),
        Expr::Backlink { target } => format!("links to {target} (through any relationship)"),
        Expr::OnBacklink {
            path,
            model,
            r#where,
        } => format!(
            "is the {} target of {} where {}",
            match path {
                FieldRef::Alias(alias) => format!("'{alias}'"),
                FieldRef::Property(property) => format!("property '{property}'"),
            },
            explain_model(model),
            explain_expr(r#where, resolver, graph)
        ),
        Expr::Resource { ids } => match ids.as_slice() {
            [] => "is one of no resources (nothing)".to_string(),
            [id] => format!("is the resource {id}"),
            many => format!("is one of the resources {}", many.join(", ")),
        },
        Expr::Text {
            query,
            fields,
            mode,
        } => format!(
            "{} contains {} '{query}'",
            match fields.as_slice() {
                [] => "its text".to_string(),
                fs => fs
                    .iter()
                    .map(|f| f.to_string())
                    .collect::<Vec<_>>()
                    .join(" or "),
            },
            match mode {
                TextMode::Terms => "every word of",
                TextMode::Prefix => "every word (the last as a prefix) of",
            }
        ),
    }
}

/// A link path in English: the alias as written, or the property it stands for.
fn explain_field(path: &FieldRef) -> String {
    match path {
        FieldRef::Alias(alias) => alias.to_string(),
        FieldRef::Property(property) => format!("any link field with property '{property}'"),
    }
}

/// A hop's far-side model in English.
fn explain_model(model: &ModelRef) -> String {
    match model {
        ModelRef::Id(model) => format!("a '{model}' record"),
        ModelRef::Class(class) => format!("a record of class '{class}'"),
    }
}

/// Join child clauses, parenthesizing each when there is more than one.
fn explain_join(
    children: &[Expr],
    sep: &str,
    resolver: &PathResolver,
    graph: &StaticGraph,
) -> String {
    if children.len() == 1 {
        return explain_expr(&children[0], resolver, graph);
    }
    children
        .iter()
        .map(|c| format!("({})", explain_expr(c, resolver, graph)))
        .collect::<Vec<_>>()
        .join(sep)
}

/// A human name for the nodegroup an `OnTile`'s children share — the collector
/// node's alias, else the nodegroup id, else "record". Best-effort (explain never
/// errors); the compiler is what enforces a single nodegroup.
fn tile_group_name(children: &[Expr], resolver: &PathResolver, graph: &StaticGraph) -> String {
    for c in children {
        if let Some(ng) = explain_leaf_ng(c, resolver) {
            if let Some(node) = graph.get_node_by_id(&ng) {
                return node.alias.clone().unwrap_or(ng);
            }
            return ng;
        }
    }
    "record".to_string()
}

fn explain_leaf_ng(expr: &Expr, resolver: &PathResolver) -> Option<String> {
    match expr {
        Expr::Concept { path, .. }
        | Expr::HasValue { path }
        | Expr::Range { path, .. }
        | Expr::Before { path, .. }
        | Expr::After { path, .. }
        | Expr::Bbox { path, .. }
        | Expr::GridBox { path, .. } => resolver
            .resolve(path)
            .ok()
            .and_then(|n| n.nodegroup_id.clone()),
        // A link names its field by alias (a property has no single nodegroup).
        Expr::HasLink { path, .. } | Expr::OnLink { path, .. } => path
            .as_alias()
            .and_then(|alias| resolver.resolve(alias).ok())
            .and_then(|n| n.nodegroup_id.clone()),
        Expr::All(cs) | Expr::Any(cs) | Expr::OnTile(cs) => {
            cs.iter().find_map(|c| explain_leaf_ng(c, resolver))
        }
        Expr::Not(inner) => explain_leaf_ng(inner, resolver),
        // Backlink / OnBacklink are not node-scoped in THIS model (no local
        // path/nodegroup) — they cannot be an OnTile leaf, so contribute no nodegroup.
        Expr::Backlink { .. } | Expr::OnBacklink { .. } => None,
        // A resource-identity leaf names resources, not a node: no nodegroup either.
        Expr::Resource { .. } => None,
        // Text matches across a resource's fields; it is not a tile-level leaf.
        Expr::Text { .. } => None,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_graph_name_in_several_languages_is_chosen_by_rule_not_by_map_order() {
        let graph = |name: serde_json::Value| -> StaticGraph {
            serde_json::from_value(serde_json::json!({
                "graphid": "g", "name": name,
                "root": {"nodeid": "r", "name": "R", "datatype": "semantic", "graph_id": "g"},
                "nodes": [{"nodeid": "r", "name": "R", "datatype": "semantic", "graph_id": "g"}],
                "nodegroups": [], "edges": [],
            }))
            .unwrap()
        };
        // Read many times: the map's iteration order differs, the answer must not.
        for _ in 0..32 {
            let g = graph(
                serde_json::json!({"ga": "Duine", "en": "Person", "ga-IE": "Duine (IE)", "de": "Person (de)"}),
            );
            assert_eq!(graph_name_in(&g, &[]), "Person", "no preference: English");
            assert_eq!(
                graph_name_in(&g, &["ga"]),
                "Duine",
                "the exact tag before a regional one"
            );
            assert_eq!(
                graph_name_in(&g, &["gd", "de"]),
                "Person (de)",
                "the first language it has"
            );
            assert_eq!(
                graph_name_in(&g, &["gd"]),
                "Person",
                "none of them: English"
            );
            let no_english = graph(serde_json::json!({"ga": "Duine", "de": "Mensch"}));
            assert_eq!(
                graph_name_in(&no_english, &[]),
                "Mensch",
                "no English: the lowest tag"
            );
            assert_eq!(
                graph_name_in(&no_english, &["ga-IE"]),
                "Mensch",
                "a regional tag does not take its parent's"
            );
        }
        assert_eq!(
            graph_name_in(&graph(serde_json::json!("Plain")), &["ga"]),
            "Plain"
        );
    }
    use std::fs;
    use std::path::PathBuf;

    /// A minimal inline model exercising the three promoted predicate kinds plus a
    /// resource-instance link with a declared target — the discovery surface a skill
    /// reads. Same graph shape the duck integration tests deserialize.
    fn catalog_graph() -> StaticGraph {
        const G: &str = "aaaaaaaa-0000-4000-8000-000000000000";
        const ROOT: &str = "00000000-0000-4000-8000-000000000000";
        const KIND: &str = "11111111-0000-4000-8000-000000000000";
        const FOUNDED: &str = "22222222-0000-4000-8000-000000000000";
        const MAKER: &str = "33333333-0000-4000-8000-000000000000";
        const TARGET: &str = "99999999-0000-4000-8000-000000000000";
        let root = serde_json::json!({
            "nodeid": ROOT, "name": "Thing", "alias": "thing", "datatype": "semantic",
            "graph_id": G, "istopnode": true,
        });
        let node = |id: &str, alias: &str, dt: &str, cfg: serde_json::Value| {
            serde_json::json!({
                "nodeid": id, "nodegroup_id": id, "name": alias, "alias": alias, "datatype": dt,
                "graph_id": G, "istopnode": false, "is_collector": true, "config": cfg,
            })
        };
        let edge = |from: &str, to: &str| serde_json::json!({ "edgeid": to, "domainnode_id": from, "rangenode_id": to, "graph_id": G });
        let doc = serde_json::json!({ "graph": [{
            "graphid": G, "name": "Thing", "root": root.clone(),
            "nodes": [
                root,
                node(KIND, "kind", "concept", serde_json::json!({})),
                node(FOUNDED, "founded", "date", serde_json::json!({})),
                node(MAKER, "maker", "resource-instance-list",
                     serde_json::json!({ "graphs": [{ "graphid": TARGET }] })),
            ],
            "nodegroups": [
                { "nodegroupid": KIND, "cardinality": "1", "parentnodegroup_id": null },
                { "nodegroupid": FOUNDED, "cardinality": "1", "parentnodegroup_id": null },
                { "nodegroupid": MAKER, "cardinality": "1", "parentnodegroup_id": null },
            ],
            "edges": [ edge(ROOT, KIND), edge(ROOT, FOUNDED), edge(ROOT, MAKER) ],
        }]});
        let mut g: StaticGraph = serde_json::from_value(doc["graph"][0].clone()).unwrap();
        g.build_indices();
        g
    }

    #[test]
    fn catalog_describes_predicates_and_target_models() {
        let cat = ModelCatalog::build(&catalog_graph(), None);
        let by_alias = |a: &str| {
            cat.paths
                .iter()
                .find(|p| p.alias == a)
                .expect("path present")
        };

        // Each node advertises which IR predicate to build against it.
        assert_eq!(by_alias("kind").predicate, NodePredicate::Concept);
        assert_eq!(by_alias("founded").predicate, NodePredicate::Range);
        let maker = by_alias("maker");
        assert_eq!(maker.predicate, NodePredicate::Link);
        // The on_link target model is discovered from the node's `graphs` config.
        assert_eq!(
            maker.target_models,
            vec!["99999999-0000-4000-8000-000000000000".to_string()]
        );

        // The root (semantic, aliased "thing") is not itself a queryable component.
        assert!(cat.paths.iter().all(|p| p.alias != "thing"));

        // Fuzzy search tolerates a typo and ranks the intended alias first.
        assert_eq!(cat.search("foundde", 3)[0].alias, "founded");

        // Serializes as a compact snake_case surface for an MCP call.
        let json = serde_json::to_string(&cat).unwrap();
        assert!(
            json.contains("\"predicate\":\"link\""),
            "predicate hint present: {json}"
        );
    }

    #[test]
    fn catalog_exposes_ontology_terms() {
        const E22: &str = "http://www.cidoc-crm.org/cidoc-crm/E22_Human-Made_Object";
        const E12: &str = "http://www.cidoc-crm.org/cidoc-crm/E12_Production";
        const E39: &str = "http://www.cidoc-crm.org/cidoc-crm/E39_Actor";
        const E52: &str = "http://www.cidoc-crm.org/cidoc-crm/E52_Time-Span";
        const P108I: &str = "http://www.cidoc-crm.org/cidoc-crm/P108i_was_produced_by";
        const P14: &str = "http://www.cidoc-crm.org/cidoc-crm/P14_carried_out_by";
        const P14I: &str = "http://www.cidoc-crm.org/cidoc-crm/P14i_performed";
        const P4: &str = "http://www.cidoc-crm.org/cidoc-crm/P4_has_time-span";
        const P52: &str = "http://www.cidoc-crm.org/cidoc-crm/P52_has_current_owner";
        // Thing(E22) ─P108i→ production(E12) ─P14→ maker(E39, link → Person, inverse P14i)
        //                                    └P4→ made(E52, date)
        // Thing ─(edge property P52)→ owner(link, no parentproperty, no config)
        let doc = serde_json::json!({
            "graphid": "g", "name": "Thing",
            "root": {"nodeid": "root", "name": "Thing", "alias": "thing", "datatype": "semantic",
                     "graph_id": "g", "istopnode": true, "ontologyclass": [E22]},
            "nodes": [
                {"nodeid": "root", "name": "Thing", "alias": "thing", "datatype": "semantic",
                 "graph_id": "g", "istopnode": true, "ontologyclass": E22},
                {"nodeid": "prod", "name": "Production", "alias": "production",
                 "datatype": "semantic", "nodegroup_id": "prod", "graph_id": "g",
                 "is_collector": true, "ontologyclass": E12, "parentproperty": P108I},
                {"nodeid": "maker", "name": "Maker", "alias": "maker",
                 "datatype": "resource-instance-list", "nodegroup_id": "prod", "graph_id": "g",
                 "ontologyclass": E39, "parentproperty": P14,
                 "config": {"graphs": [{"graphid": "person", "ontologyProperty": "",
                                        "inverseOntologyProperty": P14I}]}},
                {"nodeid": "made", "name": "Made", "alias": "made", "datatype": "date",
                 "nodegroup_id": "prod", "graph_id": "g", "ontologyclass": E52,
                 "parentproperty": P4},
                {"nodeid": "owner", "name": "Owner", "alias": "owner",
                 "datatype": "resource-instance", "nodegroup_id": "owner", "graph_id": "g",
                 "is_collector": true},
            ],
            "nodegroups": [
                {"nodegroupid": "prod", "cardinality": "n", "parentnodegroup_id": null},
                {"nodegroupid": "owner", "cardinality": "1", "parentnodegroup_id": null},
            ],
            "edges": [
                {"domainnode_id": "root", "rangenode_id": "prod", "graph_id": "g"},
                {"domainnode_id": "prod", "rangenode_id": "maker", "graph_id": "g"},
                {"domainnode_id": "prod", "rangenode_id": "made", "graph_id": "g"},
                {"domainnode_id": "root", "rangenode_id": "owner", "graph_id": "g",
                 "ontologyproperty": P52},
            ],
        });
        let mut g: StaticGraph = serde_json::from_value(doc).unwrap();
        g.build_indices();
        let cat = ModelCatalog::build(&g, None);
        let s = |x: &str| vec![x.to_string()];
        assert_eq!(cat.classes, s(E22), "the model's class is its root's");
        let by_alias = |a: &str| cat.paths.iter().find(|p| p.alias == a).expect("path");

        let maker = by_alias("maker");
        assert_eq!(maker.property.as_deref(), Some(P14));
        assert_eq!(maker.classes, s(E39));
        assert_eq!(
            maker.domain_classes,
            s(E12),
            "domain = the parent node's class"
        );
        assert_eq!(maker.target_models, s("person"));
        assert_eq!(
            maker.inverse_properties,
            s(P14I),
            "declared in config.graphs"
        );
        assert!(maker.relation_properties.is_empty());

        // The property may live on the edge only; a field off the root has the
        // MODEL's classes as its domain.
        let owner = by_alias("owner");
        assert_eq!(owner.property.as_deref(), Some(P52));
        assert_eq!(owner.domain_classes, s(E22));
        assert!(owner.classes.is_empty() && owner.inverse_properties.is_empty());

        // Every field carries class + property; the link-only terms stay off others.
        let made = by_alias("made");
        assert_eq!(
            (made.property.as_deref(), &made.classes),
            (Some(P4), &s(E52))
        );
        assert!(made.domain_classes.is_empty());
        assert_eq!(by_alias("production").property.as_deref(), Some(P108I));

        // Additive on the wire: the new keys appear only when populated, and a
        // catalogue written before they existed still reads.
        let json = serde_json::to_value(&cat).unwrap();
        assert_eq!(json["classes"], serde_json::json!([E22]));
        let untyped = serde_json::to_value(ModelCatalog::build(&catalog_graph(), None)).unwrap();
        assert!(untyped.get("classes").is_none(), "{untyped}");
        for path in untyped["paths"].as_array().unwrap() {
            for key in [
                "classes",
                "property",
                "domain_classes",
                "relation_properties",
                "inverse_properties",
            ] {
                assert!(path.get(key).is_none(), "{key} omitted when empty: {path}");
            }
        }
        let old: ModelCatalog = serde_json::from_str(
            r#"{"model":"thing","graph_id":"g","name":"Thing","paths":[
                {"path":"kind","alias":"kind","datatype":"concept","predicate":"concept"}]}"#,
        )
        .unwrap();
        assert!(old.classes.is_empty() && old.paths[0].property.is_none());

        // The inverse map is read in both directions.
        let mut x = OntologyExpansion::default();
        x.inverse_properties.insert(P14.into(), P14I.into());
        assert_eq!(x.inverses_of(P14), vec![P14I]);
        assert_eq!(x.inverses_of(P14I), vec![P14]);
        assert!(x.inverses_of(P4).is_empty());
        assert_eq!(
            link_inverse_properties(&g, g.find_node_by_alias("maker").unwrap(), Some("org"), &x),
            Vec::<String>::new(),
            "maker declares only `person` as a target"
        );
    }

    #[test]
    fn explain_surfaces_on_tile_vs_all_distinction() {
        let g = catalog_graph();
        let founded = Expr::Range {
            path: "founded".into(),
            lo: 100,
            hi: 200,
        };
        let maker = Expr::HasLink {
            path: "maker".into(),
            target: Some("x".into()),
        };
        let q = |w: Expr| Query {
            model: "thing".into(),
            r#where: Some(w),
            measures: vec![Measure::CountRecords],
            limit: None,
        };

        // `All`: a plain conjunction — must NOT read as one record.
        let all = explain(&q(Expr::All(vec![founded.clone(), maker.clone()])), &g);
        assert!(all.contains("founded is between 100 and 200"), "{all}");
        assert!(all.contains("maker links to x"), "{all}");
        assert!(
            !all.contains("a single"),
            "All must not read as one record: {all}"
        );

        // `OnTile`: the same-record tell that catches the mistranslation.
        let on_tile = explain(&q(Expr::OnTile(vec![founded, maker])), &g);
        assert!(
            on_tile.contains("a single"),
            "OnTile must read as one record: {on_tile}"
        );
        assert!(on_tile.contains("record where"), "{on_tile}");

        // Concept descendant renders the hierarchy hint.
        let c = explain(
            &q(Expr::Concept {
                path: "kind".into(),
                op: ConceptOp::DescendantOrSelfOf,
                value: "z".into(),
            }),
            &g,
        );
        assert!(c.contains("kind is z or a narrower concept"), "{c}");

        // The verb reflects the measure.
        assert!(all.starts_with("Count 'thing' records where"), "{all}");
    }

    const CONCEPT_ID: &str = "d8c60bf4-e786-11e6-905a-b756ec83dad5";

    #[test]
    fn on_link_serde_roundtrips() {
        // The binding/human layer emits this; it round-trips as `on_link` with the
        // inner predicate under `where`, and nests for multi-hop.
        let ir = Expr::OnLink {
            path: "location".into(),
            model: "Place".into(),
            r#where: Box::new(Expr::Bbox {
                path: "geospatial_coordinates".to_string(),
                min_lng: 0.0,
                min_lat: 0.0,
                max_lng: 1.0,
                max_lat: 1.0,
            }),
        };
        let json = serde_json::to_string(&ir).unwrap();
        assert!(json.contains("\"on_link\""), "tagged snake_case: {json}");
        assert!(
            json.contains("\"where\""),
            "inner serialized as `where`: {json}"
        );
        let back: Expr = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ir, "round-trips");
    }

    #[test]
    fn resource_serde_roundtrips_and_explains() {
        // The resource-identity leaf: `{"resource": {"ids": [...]}}`, usable as a
        // hop's `where` (the forward-from-seed anchor) and under `not`.
        let ir: Expr = serde_json::from_str(
            r#"{"all": [
                {"on_backlink": {"path": "see_also", "model": "Lemma",
                                 "where": {"resource": {"ids": ["seed-1"]}}}},
                {"not": {"resource": {"ids": ["seed-1", "seed-2"]}}}
            ]}"#,
        )
        .unwrap();
        let seed = |ids: &[&str]| Expr::Resource {
            ids: ids.iter().map(|s| s.to_string()).collect(),
        };
        assert_eq!(
            ir,
            Expr::All(vec![
                Expr::OnBacklink {
                    path: "see_also".into(),
                    model: "Lemma".into(),
                    r#where: Box::new(seed(&["seed-1"])),
                },
                Expr::Not(Box::new(seed(&["seed-1", "seed-2"]))),
            ])
        );
        let json = serde_json::to_string(&seed(&["seed-1"])).unwrap();
        assert_eq!(json, r#"{"resource":{"ids":["seed-1"]}}"#);
        assert_eq!(
            serde_json::from_str::<Expr>(&json).unwrap(),
            seed(&["seed-1"])
        );

        let g = catalog_graph();
        let text = explain(
            &Query {
                model: "thing".into(),
                r#where: Some(ir),
                measures: vec![Measure::SelectIds],
                limit: None,
            },
            &g,
        );
        assert!(text.contains("is the resource seed-1"), "{text}");
        assert!(
            text.contains("not (is one of the resources seed-1, seed-2)"),
            "{text}"
        );
    }

    #[test]
    fn property_and_class_references_roundtrip_and_explain() {
        const P14: &str = "http://www.cidoc-crm.org/cidoc-crm/P14_carried_out_by";
        const E39: &str = "http://www.cidoc-crm.org/cidoc-crm/E39_Actor";
        let json = format!(
            r#"{{"model": {{"class": "{E39}"}},
                "where": {{"all": [
                    {{"on_link": {{"path": {{"property": "{P14}"}},
                                   "model": {{"class": "{E39}"}},
                                   "where": {{"has_link": {{"path": {{"property": "{P14}"}}}}}}}}}},
                    {{"on_backlink": {{"path": {{"property": "{P14}"}}, "model": "Person",
                                       "where": {{"has_link": {{"path": "maker"}}}}}}}}
                ]}},
                "measures": ["select_ids"]}}"#
        );
        let q: Query = serde_json::from_str(&json).unwrap();
        assert_eq!(q.model, ModelRef::class(E39));
        let by_p = Expr::HasLink {
            path: by_property(P14),
            target: None,
        };
        assert_eq!(
            q.r#where,
            Some(Expr::All(vec![
                Expr::OnLink {
                    path: by_property(P14),
                    model: by_class(E39),
                    r#where: Box::new(by_p),
                },
                Expr::OnBacklink {
                    path: by_property(P14),
                    model: "Person".into(),
                    r#where: Box::new(Expr::HasLink {
                        path: "maker".into(),
                        target: None,
                    }),
                },
            ]))
        );
        // Written back as the object form; the alias form stays a plain string.
        let out = serde_json::to_value(&q).unwrap();
        assert_eq!(out["model"], serde_json::json!({ "class": E39 }));
        let hop = &out["where"]["all"][0]["on_link"];
        assert_eq!(hop["path"], serde_json::json!({ "property": P14 }));
        assert_eq!(hop["model"], serde_json::json!({ "class": E39 }));
        let back = &out["where"]["all"][1]["on_backlink"];
        assert_eq!(back["model"], serde_json::json!("Person"));
        assert_eq!(
            back["where"]["has_link"]["path"],
            serde_json::json!("maker")
        );
        assert_eq!(serde_json::from_value::<Query>(out).unwrap(), q);
        // A plain string is always an ALIAS — there is no in-band prefix form.
        let s: Expr =
            serde_json::from_str(&format!(r#"{{"has_link": {{"path": "property:{P14}"}}}}"#))
                .unwrap();
        assert_eq!(
            s,
            Expr::HasLink {
                path: FieldRef::Alias(format!("property:{P14}")),
                target: None
            }
        );
        assert_eq!(by_property(P14).as_alias(), None);
        assert_eq!(FieldRef::from("maker").as_alias(), Some("maker"));
        assert_eq!(by_class(E39).as_id(), None);
        assert_eq!(ModelRef::from("Person").as_id(), Some("Person"));

        let text = explain(&q, &catalog_graph());
        assert!(
            text.starts_with(&format!("List records of class '{E39}' where")),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "any link field with property '{P14}' points to a record of class '{E39}' where"
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "is the property '{P14}' target of a 'Person' record where"
            )),
            "{text}"
        );

        // The expansion seam: exact by default, plus what the caller lists.
        let mut x = OntologyExpansion::default();
        assert!(x.property_matches("P14", "P14") && !x.property_matches("P14", "P14.1"));
        x.sub_properties.insert("P14".into(), vec!["P14.1".into()]);
        x.sub_classes.insert("E39".into(), vec!["E21".into()]);
        assert!(x.property_matches("P14", "P14.1") && !x.property_matches("P14.1", "P14"));
        assert!(x.class_matches("E39", "E21") && !x.class_matches("E21", "E39"));
    }

    #[test]
    fn grid_box_serde_roundtrips() {
        // The browser emits this as `grid_box`; it must round-trip so the wasm
        // compiler lowers it to the grid-cell semijoin.
        let ir = Expr::GridBox {
            path: "footprint".to_string(),
            min_lng: 80.2,
            min_lat: 13.0,
            max_lng: 80.3,
            max_lat: 13.1,
        };
        let json = serde_json::to_string(&ir).unwrap();
        assert!(json.contains("\"grid_box\""), "tagged snake_case: {json}");
        let back: Expr = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ir, "round-trips");
    }

    #[test]
    fn ir_round_trips_through_serde_json() {
        let json = serde_json::json!({
            "model": "group",
            "where": {
                "all": [
                    {"concept": {"path": "group_type",
                                  "op": "descendant_or_self_of",
                                  "value": CONCEPT_ID}},
                    {"has_link": {"path": "members"}}
                ]
            },
            "measures": ["count_records", "select_ids"],
            "limit": 10
        });
        let query: Query = serde_json::from_value(json.clone()).expect("IR deserializes");
        assert_eq!(
            query.measures,
            vec![Measure::CountRecords, Measure::SelectIds]
        );
        match query.r#where.as_ref().unwrap() {
            Expr::All(exprs) => {
                assert!(matches!(
                    &exprs[0],
                    Expr::Concept {
                        op: ConceptOp::DescendantOrSelfOf,
                        ..
                    }
                ));
                assert!(matches!(&exprs[1], Expr::HasLink { target: None, .. }));
            }
            other => panic!("expected All, got {other:?}"),
        }
        let back = serde_json::to_value(&query).expect("IR serializes");
        assert_eq!(back, json);

        // Errors serialize with a machine-readable kind tag.
        let err_val = serde_json::to_value(QueryError::NotHeadIndexed {
            path: "name".to_string(),
            datatype: "string".to_string(),
        })
        .unwrap();
        assert_eq!(err_val["kind"], "not_head_indexed");
        assert_eq!(err_val["datatype"], "string");
    }

    // --- Extension-datatype routing (proves the capability seam) ---------

    use alizarin_core::extension_type_registry::{
        ExtensionError, ExtensionTypeHandler, HandlerCapabilities, IndexSpec,
    };
    use std::sync::Arc;

    /// A handler that claims *any* value of its registered datatype as
    /// concept-hierarchical. Core knows nothing of this datatype; only the
    /// registry makes it concept-classified.
    struct MockConceptHandler;
    impl ExtensionTypeHandler for MockConceptHandler {
        fn capabilities(&self) -> HandlerCapabilities {
            HandlerCapabilities {
                can_index: true,
                ..Default::default()
            }
        }
        fn index_spec(
            &self,
            _tile_data: &serde_json::Value,
            _config: Option<&serde_json::Value>,
        ) -> Result<Option<IndexSpec>, ExtensionError> {
            Ok(Some(IndexSpec {
                class: IndexClass::ConceptHierarchical { collection: None },
                keys: Vec::new(),
            }))
        }
    }

    /// Load the Group graph but rewrite `group_type`'s datatype to a name
    /// core has never heard of, so its classification is decided purely by
    /// whether a registry claims it.
    fn load_group_graph_with_mock_datatype() -> StaticGraph {
        let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let test_file = crate_root.join("tests/data/models/Group.json");
        let json_str = fs::read_to_string(&test_file).expect("Failed to read Group.json");
        let mut json: serde_json::Value =
            serde_json::from_str(&json_str).expect("Failed to parse Group.json");
        for node in json["graph"][0]["nodes"].as_array_mut().unwrap() {
            if node["alias"] == serde_json::json!("group_type") {
                node["datatype"] = serde_json::json!("mock-concept");
            }
        }
        let graph_data = json["graph"][0].clone();
        let mut graph: StaticGraph =
            serde_json::from_value(graph_data).expect("Failed to deserialize StaticGraph");
        graph.build_indices();
        graph
    }

    #[test]
    fn extension_datatype_classified_only_through_registry() {
        // `mock-concept` is invisible to core's built-in fallback (DetailOnly), so
        // the catalog marks it detail-only with no registry — proving core names no
        // extension datatype. The predicate family IS the classification the head
        // backend used to gate on; now it drives IR authoring.
        let graph = load_group_graph_with_mock_datatype();
        let by_alias = |cat: &ModelCatalog, a: &str| {
            cat.paths
                .iter()
                .find(|p| p.alias == a)
                .expect("group_type path present")
                .predicate
        };
        assert_eq!(
            by_alias(&ModelCatalog::build(&graph, None), "group_type"),
            NodePredicate::Detail,
            "no registry: extension datatype is not indexed"
        );

        // With a registry whose handler claims `mock-concept` as
        // concept-hierarchical, the very same node classifies as a Concept
        // predicate: it became queryable through the seam, not through core.
        let mut registry = ExtensionTypeRegistry::new();
        registry.register("mock-concept", Arc::new(MockConceptHandler));
        assert_eq!(
            by_alias(&ModelCatalog::build(&graph, Some(&registry)), "group_type"),
            NodePredicate::Concept,
            "registry makes the extension datatype concept-classified"
        );
    }
}
