// SPDX-License-Identifier: AGPL-3.0-or-later
//! The wire form of a query that may contain **guesses**.
//!
//! It is the typed IR's JSON ([`ros_madair_query::Query`] / `Expr`) with one
//! change: wherever a model, a field path or a concept value appears, a
//! [`GuessSpec`] object may stand in for the exact reference.
//!
//! ```json
//! { "model": {"guess": "monument"},
//!   "where": {"concept": {
//!       "path":  {"guess": "construction material", "property": "P45"},
//!       "value": {"guess": ["gold", "aurum"], "under": "metals"} }} }
//! ```
//!
//! An exact reference is written exactly as the IR writes it — a plain string
//! (graph id / slug / alias / concept id) or `{"class": …}` / `{"property": …}`
//! — and is never fuzzy-matched when it resolves as written.

use ros_madair_query::{FieldRef, ModelRef, TextField, TextMode};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// One string or several: a guess and the caller's alternative names for the
/// same thing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    /// The non-blank entries, in order.
    pub fn to_vec(&self) -> Vec<String> {
        let all: Vec<String> = match self {
            OneOrMany::One(s) => vec![s.clone()],
            OneOrMany::Many(v) => v.clone(),
        };
        all.into_iter().filter(|s| !s.trim().is_empty()).collect()
    }
}

/// What a guess's text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GuessKind {
    /// A name (the default): matched against labels.
    #[default]
    Name,
    /// A description ("the precious yellow metal"): matched against scope
    /// notes, never against labels. The caller says so; it is not inferred.
    Description,
}

/// A guessed reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuessSpec {
    /// The name, or several alternative names for the ONE thing meant. Each is
    /// scored separately; a candidate keeps its best.
    pub guess: OneOrMany,
    /// What it falls under: free text or a path `a > b`; alternatives allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under: Option<OneOrMany>,
    #[serde(default, skip_serializing_if = "is_name")]
    pub kind: GuessKind,
    /// Field slots: an ontology property. Strong EVIDENCE, not a filter (most
    /// models leave it unrecorded on most fields).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property: Option<String>,
    /// An ontology class the candidate MUST carry: on a model slot the model's
    /// root class; on a field slot the field's own node class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// Field slots: a class the field's PARENT node must carry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain_class: Option<String>,
}

fn is_name(k: &GuessKind) -> bool {
    *k == GuessKind::Name
}

impl GuessSpec {
    pub fn names(&self) -> Vec<String> {
        self.guess.to_vec()
    }
    pub fn hints(&self) -> Vec<String> {
        self.under
            .as_ref()
            .map(OneOrMany::to_vec)
            .unwrap_or_default()
    }
    /// A plain string that did not resolve as an exact reference, read as a guess.
    pub fn from_plain(text: &str) -> Self {
        GuessSpec {
            guess: OneOrMany::One(text.to_string()),
            under: None,
            kind: GuessKind::Name,
            property: None,
            class: None,
            domain_class: None,
        }
    }
}

/// A slot: the exact reference the IR takes, or a guess.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Slot<T> {
    Exact(T),
    Guess(GuessSpec),
}

/// A model: a string (graph id, slug or name), `{"class": IRI}`, or a guess.
pub type ModelSlot = Slot<ModelRef>;
/// A field: a string (alias, optionally dotted), `{"property": IRI}`, or a guess.
pub type FieldSlot = Slot<FieldRef>;
/// A concept: its id, or a guess.
pub type ValueSlot = Slot<String>;

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for Slot<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if v.get("guess").is_some() {
            return serde_json::from_value(v)
                .map(Slot::Guess)
                .map_err(|e| D::Error::custom(format!("bad guess: {e}")));
        }
        serde_json::from_value::<T>(v.clone())
            .map(Slot::Exact)
            .map_err(|_| {
                D::Error::custom(format!(
                "expected an exact reference (a string, or the IR's one-key object) or a guess \
                 {{\"guess\": \"name\" | [\"name\", \"other name\"], \"under\": …}}; got {v}"
            ))
            })
    }
}

/// `is` / `descendant_or_self_of` (also accepted: `descendant_or_self`, `under`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConceptOpIn {
    Is,
    #[serde(alias = "descendant_or_self", alias = "under")]
    DescendantOrSelfOf,
}

/// A range endpoint: a quantised key (integer, as the IR takes) is `lo`/`hi`;
/// a human value (`"1850"`, `"1850-06-01"`, `12.5`) is `from`/`to`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Scalar {
    Text(String),
    Number(serde_json::Number),
}

impl Scalar {
    pub fn raw(&self) -> String {
        match self {
            Scalar::Text(s) => s.clone(),
            Scalar::Number(n) => n.to_string(),
        }
    }
}

/// The filter tree: [`ros_madair_query::Expr`] with slots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GExpr {
    All(Vec<GExpr>),
    Any(Vec<GExpr>),
    Not(Box<GExpr>),
    Concept {
        path: FieldSlot,
        /// Default: `descendant_or_self_of` when the head has a concept
        /// catalogue (a term includes its narrower terms), else `is`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        op: Option<ConceptOpIn>,
        value: ValueSlot,
    },
    HasLink {
        path: FieldSlot,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    /// The record holds a value on the field `path`, whatever its type.
    HasValue {
        path: FieldSlot,
    },
    /// The record holds NO value on the field `path`: `not has_value`.
    Missing {
        path: FieldSlot,
    },
    Range {
        path: FieldSlot,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lo: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hi: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Scalar>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<Scalar>,
        /// One value standing for both ends: `"in": "0812"` is from the first
        /// day of 812 to its last. On a number it is equality.
        #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
        within: Option<Scalar>,
    },
    /// The field's value lies wholly before `value` (a date: it ends before
    /// `value` begins; a number: it is smaller).
    Before {
        path: FieldSlot,
        value: Scalar,
    },
    /// The field's value lies wholly after `value` (a date: it begins after
    /// `value` ends; a number: it is larger).
    After {
        path: FieldSlot,
        value: Scalar,
    },
    Bbox {
        path: FieldSlot,
        min_lng: f64,
        min_lat: f64,
        max_lng: f64,
        max_lat: f64,
    },
    GridBox {
        path: FieldSlot,
        min_lng: f64,
        min_lat: f64,
        max_lng: f64,
        max_lat: f64,
    },
    /// Records whose `path` link points at a record of `model` matching `where`.
    /// `model` may be left out when the field reaches only one model.
    OnLink {
        path: FieldSlot,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<ModelSlot>,
        #[serde(rename = "where")]
        r#where: Box<GExpr>,
    },
    /// Records that a record of `model` matching `where` links TO through its
    /// field `path` (a field of `model`).
    OnBacklink {
        path: FieldSlot,
        model: ModelSlot,
        #[serde(rename = "where")]
        r#where: Box<GExpr>,
    },
    OnTile(Vec<GExpr>),
    Backlink {
        target: String,
    },
    Resource {
        ids: Vec<String>,
    },
    Text {
        /// The words (all must occur), or several alternative wordings: a
        /// record matches when ANY of them does.
        query: OneOrMany,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<TextField>,
        #[serde(default, skip_serializing_if = "TextMode::is_default")]
        mode: TextMode,
    },
}

/// A facet request: [`ros_madair_query::FacetSpec`] with slots and human
/// boundaries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GFacet {
    Concept {
        field: FieldSlot,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// Count a record toward every broader concept too. Default true when
        /// the head has a concept catalogue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rollup: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        under: Option<ValueSlot>,
    },
    Ordered {
        field: FieldSlot,
        /// Ascending bucket boundaries: dates (`"1800"`, `"1850-06-01"`) or
        /// numbers, or already-quantised integers.
        boundaries: Vec<Scalar>,
    },
    Link {
        field: FieldSlot,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    Model,
}

/// The `query` tool's arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryRequest {
    pub model: ModelSlot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#where: Option<GExpr>,
    /// Shorthand for a `text` condition ANDed with `where`; a list gives
    /// alternative wordings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<OneOrMany>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facets: Vec<GFacet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
    #[serde(default)]
    pub count_only: bool,
}

/// The `browse` tool's arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowseRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<FieldSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concept: Option<ValueSlot>,
    /// Free text: list what is NEAREST this description instead of walking a
    /// level. With `model` and `field`, that field's vocabulary; with `model`,
    /// its fields; alone, the whole vocabulary and every model's fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub describe: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
}

/// The `get` tool's arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GetRequest {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldSlot>,
    /// Also list what the remembered layers RETRACTED on the record
    /// (`remembered.history`). Absent: [`crate::stack::HISTORY_BY_DEFAULT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_references_parse_as_the_ir_writes_them() {
        let q: QueryRequest = serde_json::from_value(json!({
            "model": "site",
            "where": {"all": [
                {"concept": {"path": "period", "op": "is", "value": "c-1"}},
                {"on_link": {"path": {"property": "http://x/p"}, "model": {"class": "http://x/C"},
                             "where": {"resource": {"ids": ["r1"]}}}}
            ]}
        }))
        .unwrap();
        assert_eq!(q.model, Slot::Exact(ModelRef::Id("site".into())));
        let Some(GExpr::All(parts)) = &q.r#where else {
            panic!()
        };
        assert!(
            matches!(&parts[0], GExpr::Concept { path: Slot::Exact(FieldRef::Alias(a)), op: Some(ConceptOpIn::Is), value: Slot::Exact(v) } if a == "period" && v == "c-1")
        );
        assert!(matches!(
            &parts[1],
            GExpr::OnLink {
                path: Slot::Exact(FieldRef::Property(_)),
                model: Some(Slot::Exact(ModelRef::Class(_))),
                ..
            }
        ));
    }

    #[test]
    fn guesses_parse_with_alternatives_and_evidence() {
        let q: QueryRequest = serde_json::from_value(json!({
            "model": {"guess": "monument", "class": "E22"},
            "where": {"concept": {
                "path": {"guess": "construction material", "property": "P45_consists_of"},
                "op": "descendant_or_self",
                "value": {"guess": ["quicksilver", "mercury"], "under": ["metals", "elements"]}}}
        }))
        .unwrap();
        let Slot::Guess(m) = &q.model else { panic!() };
        assert_eq!(m.names(), ["monument"]);
        assert_eq!(m.class.as_deref(), Some("E22"));
        let Some(GExpr::Concept {
            path: Slot::Guess(p),
            op,
            value: Slot::Guess(v),
        }) = &q.r#where
        else {
            panic!()
        };
        assert_eq!(p.property.as_deref(), Some("P45_consists_of"));
        assert_eq!(*op, Some(ConceptOpIn::DescendantOrSelfOf));
        assert_eq!(v.names(), ["quicksilver", "mercury"]);
        assert_eq!(v.hints(), ["metals", "elements"]);
    }

    #[test]
    fn a_malformed_slot_says_what_is_accepted() {
        let e =
            serde_json::from_value::<QueryRequest>(json!({"model": {"gess": "x"}})).unwrap_err();
        assert!(e.to_string().contains("expected an exact reference"), "{e}");
        let e =
            serde_json::from_value::<QueryRequest>(json!({"model": {"guess": "x", "unde": "y"}}))
                .unwrap_err();
        assert!(e.to_string().contains("unknown field `unde`"), "{e}");
        let e =
            serde_json::from_value::<QueryRequest>(json!({"model": "m", "where": {"concpt": {}}}))
                .unwrap_err();
        assert!(e.to_string().contains("unknown variant"), "{e}");
    }
}
