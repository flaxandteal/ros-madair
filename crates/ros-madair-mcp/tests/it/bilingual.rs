// SPDX-License-Identifier: AGPL-3.0-or-later
//! One head whose strings, vocabulary and model name are written in English
//! AND Irish: what the server's `--lang` selects, and what it cannot.
//!
//! ```text
//! Person / Duine   epithet (string), role (Roles / Róil)
//!   1  label {en "Brannoc Reed", ga "Brannoc Ó Riada"}  epithet {en "Old Bran", ga "Sean-Bhran"}  role Innkeeper / Óstóir
//! ```
//! The record's display name has ONE slot in a head (docs/design/bilingual.md):
//! here it is given the Irish.

use std::path::PathBuf;
use std::sync::OnceLock;

use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::call;
use serde_json::{json, Value};

use crate::fixture;

use fixture::{emit_docs_text, model, ng, nid, F};

const G: &str = "e5000000-0000-4000-8000-0000000000a0";
const C_ROLES: &str = "f5000000-0000-4000-8000-000000000001";
const INNKEEPER: &str = "f5000000-0000-4000-8000-0000000000c1";
const P1: &str = "75000000-0000-4000-8000-000000000001";

fn both(en: &str, ga: &str) -> Value {
    json!({"en": {"value": en, "direction": "ltr"}, "ga": {"value": ga, "direction": "ltr"}})
}

fn head() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| {
        let mut graph = model(G, "Person", "E21_Person", &[
            F("epithet", "Also Known As", "string", None, None, json!({})),
            F("role", "Role", "reference", None, None, json!({"controlledList": C_ROLES})),
        ]);
        graph["graph"][0]["name"] = json!({"en": "Person", "ga": "Duine"});
        let vocab = json!([{"id": C_ROLES, "name": "Roles", "concepts": [
            {"id": INNKEEPER, "prefLabel": {"en": "Innkeeper", "ga": "Óstóir"}},
        ]}]);
        let tile = |field: u8, value: Value| {
            json!({"tileid": format!("{field}0{}", &P1[2..]), "nodegroup_id": ng(G, field), "parenttile_id": null,
                   "resourceinstance_id": P1, "sortorder": 0, "provisionaledits": null, "data": {nid(G, field): value}})
        };
        let person = json!({"resourceinstance": {"resourceinstanceid": P1, "graph_id": G, "name": "Brannoc Ó Riada", "legacyid": null,
                "descriptors": {"ga": {"name": "Brannoc Ó Riada", "description": "", "map_popup": ""}}},
            "tiles": [tile(0, both("Brannoc Reed", "Brannoc Ó Riada")), tile(1, both("Old Bran", "Sean-Bhran")), tile(2, json!([INNKEEPER]))]});
        emit_docs_text("bilingual", vec![(G, graph)], vec![("person", vec![person])], None, Some(vocab), Some("*"), true)
    })
}

fn open(lang: &str) -> Session {
    Session::open(&Config {
        layers: vec![head().0.clone()],
        graphs: vec![head().1.clone()],
        policy: TrustPolicy::permissive(),
        languages: vec![lang.into()],
        expansion: Default::default(),
    })
    .expect("open")
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

#[test]
fn a_model_named_in_two_languages_has_one_name_per_language_and_one_slug() {
    // Opened repeatedly: the name must not depend on the order a map was read in.
    for _ in 0..12 {
        for (lang, name) in [("ga", "Duine"), ("en", "Person"), ("gd", "Person")] {
            let s = open(lang);
            let m = &ok(&s, "overview", json!({}))["models"][0];
            assert_eq!(m["name"], name, "--lang {lang}: {m}");
            // The slug is the manifest's (made from the English name) whatever the language.
            assert_eq!(m["slug"], "person", "{m}");
        }
    }
    // Either language's name, and the slug, name the model.
    let s = open("ga");
    for by in ["Duine", "person"] {
        let v = ok(&s, "query", json!({"model": by}));
        assert_eq!(v["count"], 1, "model {by}: {v}");
    }
}

#[test]
fn a_records_strings_and_concept_values_follow_the_language() {
    for (lang, epithet, label, role) in [
        ("ga", "Sean-Bhran", "Brannoc Ó Riada", "Óstóir"),
        ("en", "Old Bran", "Brannoc Reed", "Innkeeper"),
    ] {
        let s = open(lang);
        let v = ok(&s, "get", json!({"id": P1}));
        let rec = &v["record"];
        assert_eq!(
            rec["epithet_group"][0]["epithet"], epithet,
            "--lang {lang}: {v}"
        );
        assert_eq!(rec["label_group"][0]["label"], label, "{v}");
        // The concept value reads as `browse` labels the same concept.
        assert_eq!(rec["role_group"][0]["role"], role, "{v}");
        let b = ok(&s, "browse", json!({"model": "person", "field": "role"}));
        assert_eq!(b["top"][0]["label"], role, "{b}");
        // The display name is the head's one string, whatever the language.
        assert_eq!(v["name"], "Brannoc Ó Riada", "{v}");
    }
}
