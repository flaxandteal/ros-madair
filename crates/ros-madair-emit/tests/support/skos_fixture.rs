// SPDX-License-Identifier: AGPL-3.0-or-later
//! Test fixtures: write a vocabulary as the `SkosCollection` JSON alizarin's
//! loader reads, from the flat description the tests state it in.
//!
//! The emitter used to read that flat description itself (alizarin's
//! `RdmCollection` JSON form, through a loader of its own). That loader is
//! retired: every vocabulary now reaches the emitter through alizarin's SKOS
//! loading. So the fixtures keep their compact statement —
//!
//! ```text
//! {"id", "name", "concepts": [{"id", "prefLabel": {lang: "text" | {id, value}},
//!                              "altLabels": {lang: ["text"]}, "scopeNote": {lang: "text"},
//!                              "broader": [id], "narrower": [id]}]}
//! ```
//!
//! — and this turns it into the file a data directory must hold:
//! `{"id", "prefLabels": {"en": {id, value}}, "concepts": {<top id>: {"id",
//! "prefLabels": {lang: {id, value}}, "altLabels": {lang: [{id, value}]},
//! "scopeNotes": {lang: [{id, value}]}, "children": [...]}}}`.
//!
//! What the conversion does, which is what a hand-written file would have to:
//! - the hierarchy is NESTED: a concept is a child of each concept it names in
//!   `broader` (or that names it in `narrower`), and is written once under each
//!   of them; a link to a concept the collection does not hold is dropped;
//! - a preferred label given as bare text gets the value id alizarin derives
//!   for it (`RdmValue::generate_id`), so every label has an id of its own;
//! - `name` becomes the collection's ENGLISH preferred label (a `SkosCollection`
//!   has no label without a language).
//!
//! Included by path from `ros-madair-duck` and `ros-madair-mcp` tests too, so
//! there is one copy.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use alizarin_core::rdm_cache::RdmValue;
use serde_json::{json, Map, Value};

/// The `SkosCollection` JSON for a flat description (see the module docs).
pub fn skos_collection(flat: &Value) -> Value {
    let id = flat["id"].as_str().expect("collection id");
    let concepts: BTreeMap<&str, &Value> = flat["concepts"]
        .as_array()
        .expect("concepts: a list")
        .iter()
        .map(|c| (c["id"].as_str().expect("concept id"), c))
        .collect();
    // (parent, child), from either statement of the link.
    let mut links: BTreeSet<(&str, &str)> = BTreeSet::new();
    let ids = |c: &'_ Value, key: &str| -> Vec<String> {
        c[key]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    for (cid, c) in &concepts {
        for parent in ids(c, "broader") {
            if let Some((p, _)) = concepts.get_key_value(parent.as_str()) {
                if p != cid {
                    links.insert((p, cid));
                }
            }
        }
        for child in ids(c, "narrower") {
            if let Some((k, _)) = concepts.get_key_value(child.as_str()) {
                if k != cid {
                    links.insert((cid, k));
                }
            }
        }
    }
    let has_parent: BTreeSet<&str> = links.iter().map(|(_, c)| *c).collect();
    fn nested(
        cid: &str,
        concepts: &BTreeMap<&str, &Value>,
        links: &BTreeSet<(&str, &str)>,
        path: &mut Vec<String>,
    ) -> Value {
        let c = concepts[cid];
        let mut pref = Map::new();
        for (lang, v) in c["prefLabel"].as_object().into_iter().flatten() {
            let entry = match v {
                Value::String(text) => {
                    json!({"id": RdmValue::generate_id(cid, text, lang), "value": text})
                }
                with_id => with_id.clone(),
            };
            pref.insert(lang.clone(), entry);
        }
        let mut out = json!({"id": cid, "prefLabels": pref, "source": null, "sortOrder": null});
        let mut alts = Map::new();
        for (lang, list) in c["altLabels"].as_object().into_iter().flatten() {
            let values: Vec<Value> = list
                .as_array()
                .into_iter()
                .flatten()
                .map(|t| json!({"id": "", "value": t}))
                .collect();
            alts.insert(lang.clone(), Value::Array(values));
        }
        if !alts.is_empty() {
            out["altLabels"] = Value::Object(alts);
        }
        let mut notes = Map::new();
        for (lang, text) in c["scopeNote"].as_object().into_iter().flatten() {
            notes.insert(lang.clone(), json!([{"id": "", "value": text}]));
        }
        if !notes.is_empty() {
            out["scopeNotes"] = Value::Object(notes);
        }
        path.push(cid.to_string());
        let kids: Vec<&str> = links
            .iter()
            .filter(|(p, k)| *p == cid && !path.iter().any(|seen| seen == k))
            .map(|(_, k)| *k)
            .collect();
        let children: Vec<Value> = kids
            .into_iter()
            .map(|k| nested(k, concepts, links, path))
            .collect();
        path.pop();
        out["children"] = if children.is_empty() {
            Value::Null
        } else {
            Value::Array(children)
        };
        out
    }
    let mut tops = Map::new();
    for cid in concepts.keys().filter(|c| !has_parent.contains(*c)) {
        tops.insert(
            cid.to_string(),
            nested(cid, &concepts, &links, &mut Vec::new()),
        );
    }
    let mut out = json!({"id": id, "concepts": tops});
    out["prefLabels"] = match flat["name"].as_str() {
        Some(name) => json!({"en": {"id": "", "value": name}}),
        None => json!({}),
    };
    out
}
