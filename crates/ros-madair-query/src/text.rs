// SPDX-License-Identifier: AGPL-3.0-or-later
//! The IR types of the full-text leaf, [`crate::Expr::Text`].
//!
//! Wire form (consistent with the other leaves — `snake_case` tag, optional
//! members omitted):
//!
//! ```json
//! {"text": {"query": "aonach mor"}}
//! {"text": {"query": "aonach mo", "mode": "prefix"}}
//! {"text": {"query": "mor", "fields": [{"descriptor": "name"}, "notes"]}}
//! ```
//!
//! A field is a plain string — a node alias or dot-qualified path of the model
//! in scope, exactly as `Concept`/`Range` name theirs — or the one-key object
//! `{"descriptor": "name" | "description"}` for a resource descriptor. The
//! object form exists because `name` is also a very common node alias.

use serde::{Deserialize, Serialize};

/// How the query text's terms are matched.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextMode {
    /// Every term must occur, as a whole token.
    #[default]
    Terms,
    /// As [`Terms`](Self::Terms), but the LAST term matches any token that starts
    /// with it (as-you-type).
    Prefix,
}

impl TextMode {
    /// For `skip_serializing_if`: the default mode is left off the wire.
    pub fn is_default(&self) -> bool {
        *self == TextMode::Terms
    }
}

/// One of the two resource descriptors the text index covers.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Descriptor {
    Name,
    Description,
}

/// A field a [`crate::Expr::Text`] is restricted to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextField {
    /// A string node of the model in scope: its alias, or a dot-qualified path.
    Path(String),
    /// A resource descriptor.
    Descriptor(Descriptor),
}

impl TextField {
    /// The resource descriptor `name`.
    pub fn name() -> Self {
        TextField::Descriptor(Descriptor::Name)
    }
    /// The resource descriptor `description`.
    pub fn description() -> Self {
        TextField::Descriptor(Descriptor::Description)
    }
}

impl From<&str> for TextField {
    fn from(path: &str) -> Self {
        TextField::Path(path.to_string())
    }
}

impl From<String> for TextField {
    fn from(path: String) -> Self {
        TextField::Path(path)
    }
}

impl std::fmt::Display for TextField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TextField::Path(p) => f.write_str(p),
            TextField::Descriptor(Descriptor::Name) => f.write_str("the resource name"),
            TextField::Descriptor(Descriptor::Description) => {
                f.write_str("the resource description")
            }
        }
    }
}

impl Serialize for TextField {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        match self {
            TextField::Path(p) => s.serialize_str(p),
            TextField::Descriptor(d) => {
                let mut map = s.serialize_map(Some(1))?;
                map.serialize_entry("descriptor", d)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for TextField {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Plain(String),
            Tagged { descriptor: Descriptor },
        }
        Ok(match Wire::deserialize(d)? {
            Wire::Plain(p) => TextField::Path(p),
            Wire::Tagged { descriptor } => TextField::Descriptor(descriptor),
        })
    }
}

/// Whether `expr` contains a [`crate::Expr::Text`] leaf anywhere (including
/// inside a hop's `where`). A reader uses it to refuse a text query up front
/// when it has no usable text index, instead of failing on a missing view.
pub fn uses_text(expr: &crate::Expr) -> bool {
    use crate::Expr;
    match expr {
        Expr::Text { .. } => true,
        Expr::All(cs) | Expr::Any(cs) | Expr::OnTile(cs) => cs.iter().any(uses_text),
        Expr::Not(inner) => uses_text(inner),
        Expr::OnLink { r#where, .. } | Expr::OnBacklink { r#where, .. } => uses_text(r#where),
        Expr::Concept { .. }
        | Expr::HasValue { .. }
        | Expr::HasLink { .. }
        | Expr::Range { .. }
        | Expr::Before { .. }
        | Expr::After { .. }
        | Expr::Bbox { .. }
        | Expr::GridBox { .. }
        | Expr::Backlink { .. }
        | Expr::Resource { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Expr;
    use serde_json::json;

    #[test]
    fn text_leaf_wire_form_round_trips() {
        let plain = Expr::Text {
            query: "aonach mor".into(),
            fields: vec![],
            mode: TextMode::Terms,
        };
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            json!({"text": {"query": "aonach mor"}})
        );
        let full = Expr::Text {
            query: "mo".into(),
            fields: vec![TextField::name(), "notes".into(), TextField::description()],
            mode: TextMode::Prefix,
        };
        let wire = json!({"text": {
            "query": "mo",
            "fields": [{"descriptor": "name"}, "notes", {"descriptor": "description"}],
            "mode": "prefix"}});
        assert_eq!(serde_json::to_value(&full).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Expr>(wire).unwrap(), full);
        assert_eq!(
            serde_json::from_value::<Expr>(json!({"text": {"query": "aonach mor"}})).unwrap(),
            plain
        );
        // An unknown descriptor is an error, not a silently-accepted path.
        assert!(serde_json::from_value::<Expr>(
            json!({"text": {"query": "x", "fields": [{"descriptor": "popup"}]}})
        )
        .is_err());
    }

    #[test]
    fn uses_text_sees_through_composition() {
        let t = Expr::Text {
            query: "x".into(),
            fields: vec![],
            mode: TextMode::Terms,
        };
        assert!(uses_text(&t));
        assert!(uses_text(&Expr::All(vec![
            Expr::Resource { ids: vec![] },
            Expr::Not(Box::new(Expr::OnLink {
                path: "p".into(),
                model: "m".into(),
                r#where: Box::new(t.clone()),
            })),
        ])));
        assert!(!uses_text(&Expr::All(vec![Expr::Backlink {
            target: "t".into()
        }])));
    }
}
