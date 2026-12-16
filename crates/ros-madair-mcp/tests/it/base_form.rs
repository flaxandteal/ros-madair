// SPDX-License-Identifier: AGPL-3.0-or-later
//! The base-form hint and the small language-aware resolver fixes
//! (`ros_madair_mcp::lang`), against a head whose strings and labels are
//! tagged `ga` and, as the control, the English game world.
//!
//! ```text
//! Duine (person)  epithet (string), role (Roles)
//!   1 Seán Mór            role Gabha
//!   2 Sean Mor            role Fear faire          (differs from 1 by accents only)
//!   3 Brannoc Ó Giolcaigh role Féar, epithet "an Eascann"
//!   4 Nuala Bhán          role Fear
//! Áit (place)
//!   1 An Eascann Órga     "Teach tábhairne cois uisce i mBaile an Chuain."
//!   2 Na Farantóirí       "Lucht na mbád ar an abhainn."
//!   3 An t-Oileán         "Oileán beag i lár an locha."
//! Roles: Gabha; An Fear Faire; Fear; Féar   (the last two differ by an accent)
//! ```
//!
//! The Irish here is test data for spelling behaviour, not reviewed prose.

use std::path::PathBuf;
use std::sync::OnceLock;

use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::lang::{HintMode, FIND_NOTE, QUERY_NOTE, SCENE_NOTE, UNMATCHED_NOTE};
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, instructions_for, tool_list_for};
use serde_json::{json, Value};

use crate::fixture;
use crate::scene_world as world;

use fixture::{emit_docs_text, model, ng, nid, F};

const G_DUINE: &str = "e1000000-0000-4000-8000-0000000000a0";
const G_AIT: &str = "e2000000-0000-4000-8000-0000000000a0";
const C_ROLES: &str = "f1000000-0000-4000-8000-000000000001";

fn concept(n: u8) -> String {
    format!("f0000000-0000-4000-8000-0000000000{n:02}")
}
const GABHA: u8 = 1;
const FEAR_FAIRE: u8 = 2;
const FEAR: u8 = 3;
const FEAR_GRASS: u8 = 4;

fn duine(n: u8) -> String {
    format!("71000000-0000-4000-8000-0000000000{n:02}")
}
fn ait(n: u8) -> String {
    format!("72000000-0000-4000-8000-0000000000{n:02}")
}

fn text(t: &str) -> Value {
    json!({"ga": {"value": t, "direction": "ltr"}})
}

fn resource(graph: &str, id: &str, name: &str, description: &str, fields: &[(u8, Value)]) -> Value {
    let tile = |field: u8, value: Value| {
        json!({"tileid": format!("{field}0{}", &id[2..]), "nodegroup_id": ng(graph, field), "parenttile_id": null,
               "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null, "data": {nid(graph, field): value}})
    };
    let mut tiles = vec![tile(0, text(name))];
    for (field, v) in fields {
        tiles.push(tile(*field, v.clone()));
    }
    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": graph, "name": name, "legacyid": null,
            "descriptors": {"ga": {"name": name, "description": description, "map_popup": ""}}},
           "tiles": tiles})
}

fn head() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| {
        let graphs = vec![
            (G_DUINE, model(G_DUINE, "Duine", "E21_Person", &[
                F("epithet", "Leasainm", "string", None, None, json!({})),
                F("role", "Ról", "reference", None, None, json!({"controlledList": C_ROLES})),
            ])),
            (G_AIT, model(G_AIT, "Áit", "E53_Place", &[])),
        ];
        let c = |n: u8, label: &str| json!({"id": concept(n), "prefLabel": {"ga": label}});
        let vocab = json!([{"id": C_ROLES, "name": "Róil", "concepts": [
            c(GABHA, "Gabha"), c(FEAR_FAIRE, "An Fear Faire"), c(FEAR, "Fear"), c(FEAR_GRASS, "Féar"),
        ]}]);
        let role = |n: u8| json!([concept(n)]);
        let resources = vec![
            ("duine", vec![
                resource(G_DUINE, &duine(1), "Seán Mór", "", &[(2, role(GABHA))]),
                resource(G_DUINE, &duine(2), "Sean Mor", "", &[(2, role(FEAR_FAIRE))]),
                resource(G_DUINE, &duine(3), "Brannoc Ó Giolcaigh", "", &[(1, text("an Eascann")), (2, role(FEAR_GRASS))]),
                resource(G_DUINE, &duine(4), "Nuala Bhán", "", &[(2, role(FEAR))]),
            ]),
            ("ait", vec![
                resource(G_AIT, &ait(1), "An Eascann Órga", "Teach tábhairne cois uisce i mBaile an Chuain.", &[]),
                resource(G_AIT, &ait(2), "Na Farantóirí", "Lucht na mbád ar an abhainn.", &[]),
                resource(G_AIT, &ait(3), "An t-Oileán", "Oileán beag i lár an locha.", &[]),
            ]),
        ];
        emit_docs_text("base-form-ga", graphs, resources, None, Some(vocab), Some("*"), true)
    })
}

fn open_at(head: &(PathBuf, PathBuf), mode: HintMode) -> Session {
    let mut s = Session::open(&Config {
        layers: vec![head.0.clone()],
        graphs: vec![head.1.clone()],
        policy: TrustPolicy::permissive(),
        languages: vec!["ga".into()],
        expansion: Default::default(),
    })
    .expect("open");
    s.hint_mode = mode;
    s
}

fn irish() -> Session {
    open_at(head(), HintMode::Auto)
}

fn english() -> Session {
    open_at(world::full(), HintMode::Auto)
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn ids(v: &Value) -> Vec<String> {
    v["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect()
}

fn description(list: &Value, tool: &str) -> String {
    list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == tool)
        .unwrap()["description"]
        .as_str()
        .unwrap()
        .to_string()
}

// ------------------------------------------------------------------ the hint

#[test]
fn the_languages_are_read_from_the_label_store_and_a_sample_of_strings() {
    let s = irish();
    let p = s.lang_profile();
    assert_eq!(p.labels.get("ga"), Some(&4), "{p:?}");
    assert!(p.strings.get("ga").is_some_and(|n| *n >= 7), "{p:?}");
    assert!(
        !p.labels.contains_key("en") && !p.strings.contains_key("en"),
        "{p:?}"
    );
    assert_eq!(s.base_form_hint(), Some(vec!["ga".to_string()]));
    assert!(s.irish());

    let e = english();
    let p = e.lang_profile();
    assert!(
        p.labels.get("en").is_some_and(|n| *n > 0) && p.strings.get("en").is_some_and(|n| *n > 0),
        "{p:?}"
    );
    assert_eq!(e.base_form_hint(), None);
    assert!(!e.irish());
}

#[test]
fn the_hint_shows_on_an_irish_head_and_not_on_an_english_one() {
    let s = irish();
    let text = instructions_for(&s);
    assert!(
        text.contains("dictionary form")
            && text.contains("Irish")
            && text.contains("no initial mutation"),
        "{text}"
    );
    let tools = tool_list_for(&s);
    assert!(description(&tools, "find").ends_with(FIND_NOTE));
    assert!(description(&tools, "query").ends_with(QUERY_NOTE));
    let scene = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "scene")
        .unwrap();
    assert!(scene["inputSchema"]["properties"]["about"]["description"]
        .as_str()
        .unwrap()
        .ends_with(SCENE_NOTE));
    // `overview` says what the decision was made on.
    let overview = ok(&s, "overview", json!({}));
    assert_eq!(overview["languages"]["base_form_hint"], json!(["ga"]));
    assert_eq!(overview["languages"]["labels"]["ga"], 4);

    let e = english();
    let text = instructions_for(&e);
    assert!(!text.contains("dictionary form"), "{text}");
    let tools = tool_list_for(&e);
    assert!(
        !description(&tools, "find").contains("inflect")
            && !description(&tools, "query").contains("inflect")
    );
    assert!(ok(&e, "overview", json!({})).get("languages").is_none());
}

#[test]
fn the_flag_overrides_what_the_head_says() {
    let off = open_at(head(), HintMode::Off);
    assert!(!instructions_for(&off).contains("dictionary form"));
    assert!(!description(&tool_list_for(&off), "find").contains("inflect"));
    assert!(ok(&off, "find", json!({"name": "Bhrannoic"}))
        .get("base_form")
        .is_none());

    let on = open_at(world::full(), HintMode::On);
    let text = instructions_for(&on);
    // Forced on over a head with no language that asks for it: no language named.
    assert!(
        text.contains("dictionary form")
            && text.contains("in a language")
            && !text.contains("mutation"),
        "{text}"
    );
    assert!(description(&tool_list_for(&on), "find").ends_with(FIND_NOTE));
}

#[test]
fn the_added_bytes_are_small() {
    let (on, off) = (irish(), open_at(head(), HintMode::Off));
    let instructions = instructions_for(&on).len() - instructions_for(&off).len();
    let tools = tool_list_for(&on).to_string().len() - tool_list_for(&off).to_string().len();
    assert!(
        instructions < 700,
        "instructions grew by {instructions} bytes"
    );
    assert!(tools < 250, "the tool list grew by {tools} bytes");
    assert!(UNMATCHED_NOTE.len() < 200);
}

#[test]
fn an_answer_that_found_nothing_by_name_says_to_send_the_dictionary_form() {
    let s = irish();
    // A lenited genitive: nothing is called that.
    let miss = ok(&s, "find", json!({"name": "Bhrannoic"}));
    assert_eq!(miss["status"], "unmatched", "{miss}");
    assert_eq!(miss["base_form"], UNMATCHED_NOTE);
    // Found by name: no note.
    let hit = ok(&s, "find", json!({"name": "Brannoc Ó Giolcaigh"}));
    assert_eq!(hit["status"], "unique", "{hit}");
    assert!(hit.get("base_form").is_none());
    // An unmatched term guess.
    let q = ok(
        &s,
        "query",
        json!({"model": "Duine", "where": {"concept": {"path": "role", "value": {"guess": "gaibhne"}}}}),
    );
    assert_eq!(q["status"], "needs_choice", "{q}");
    assert_eq!(q["base_form"], UNMATCHED_NOTE);
    // A text query that matched nothing.
    let t = ok(&s, "query", json!({"model": "Áit", "text": "bhád"}));
    assert_eq!(t["count"], 0, "{t}");
    assert_eq!(t["base_form"], UNMATCHED_NOTE);
    // `scene` on a name that is not one.
    let sc = ok(&s, "scene", json!({"about": "Bhrannoic"}));
    assert_eq!(sc["unresolved"][0]["base_form"], UNMATCHED_NOTE, "{sc}");
    // None of it on the English world.
    let e = english();
    assert!(ok(&e, "find", json!({"name": "Zzyzx"}))
        .get("base_form")
        .is_none());
    assert!(ok(&e, "query", json!({"model": "Place", "text": "zzyzx"}))
        .get("base_form")
        .is_none());
}

#[test]
fn a_list_of_forms_finds_the_record_and_says_which_form_was_used() {
    let s = irish();
    let v = ok(
        &s,
        "find",
        json!({"name": ["Bhrannoic Uí Ghiolcaigh", "Brannoc Ó Giolcaigh"]}),
    );
    assert_eq!(v["status"], "unique", "{v}");
    assert_eq!(ids(&v)[0], duine(3));
    assert_eq!(v["used"], "Brannoc Ó Giolcaigh");
    // A guess: the slot says which name was used.
    let q = ok(
        &s,
        "query",
        json!({"model": "Duine", "where": {"concept": {"path": "role", "value": {"guess": ["gaibhne", "gabha"]}}}}),
    );
    assert_eq!(q["count"], 1, "{q}");
    let slot = &q["resolved_as"]["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["slot"].as_str().unwrap().ends_with("value"))
        .unwrap()
        .clone();
    assert_eq!(slot["used"], "gabha", "{slot}");
}

#[test]
fn a_text_query_takes_alternative_wordings() {
    let s = irish();
    // "mbád" is the stored (eclipsed) form here, "bád" the dictionary form:
    // either order, the list matches where any entry does.
    for words in [json!(["bád", "mbád"]), json!(["mbád", "bád"])] {
        let v = ok(&s, "query", json!({"model": "Áit", "text": words}));
        assert_eq!(v["count"], 1, "{v}");
        assert_eq!(v["results"][0]["id"], ait(2));
    }
    let v = ok(
        &s,
        "query",
        json!({"model": "Áit", "where": {"text": {"query": ["bád", "locha"]}}}),
    );
    assert_eq!(v["count"], 1, "{v}");
    assert_eq!(v["results"][0]["id"], ait(3));
    // One string is as before: every word.
    let v = ok(&s, "query", json!({"model": "Áit", "text": "oileán locha"}));
    assert_eq!(v["count"], 1, "{v}");
    assert!(call(&s, "query", json!({"model": "Áit", "text": []})).is_err());
}

// ------------------------------------------------------------------ articles

#[test]
fn a_leading_irish_article_is_set_aside_as_the_is() {
    let s = irish();
    for (said, id) in [
        ("Eascann Órga", ait(1)),
        ("an Eascann Órga", ait(1)),
        ("Farantóirí", ait(2)),
        ("na Farantóirí", ait(2)),
        ("Oileán", ait(3)),
        ("an t-Oileán", ait(3)),
    ] {
        let v = ok(&s, "find", json!({"name": said}));
        assert_eq!(v["status"], "unique", "{said}: {v}");
        assert_eq!(ids(&v)[0], id, "{said}");
        assert_eq!(v["candidates"][0]["exact"], true, "{said}");
    }
    // An alias with its article, asked for without.
    let v = ok(&s, "find", json!({"name": "Eascann"}));
    assert_eq!(ids(&v)[0], duine(3), "{v}");
    assert_eq!(v["candidates"][0]["match"], "alias", "{v}");
    // A term whose label leads with the article resolves without it, and the
    // label shown is still the stored one.
    let q = ok(
        &s,
        "query",
        json!({"model": "Duine", "where": {"concept": {"path": "role", "value": {"guess": "fear faire"}}}}),
    );
    assert_eq!(q["count"], 1, "{q}");
    assert_eq!(q["results"][0]["id"], duine(2));
    let slot = q["resolved_as"]["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == concept(FEAR_FAIRE).as_str())
        .unwrap()
        .clone();
    assert_eq!(slot["label"], "An Fear Faire", "{slot}");
}

#[test]
fn na_is_not_an_article_on_a_head_that_is_not_irish() {
    // "Na" leading a name is only set aside where the head is Irish; the
    // English world keeps its behaviour ("the" aside, nothing else).
    let e = english();
    let v = ok(&e, "find", json!({"name": "Gilded Eel"}));
    assert_eq!(v["status"], "unique", "{v}");
    let v = ok(&e, "find", json!({"name": "na Gilded Eel"}));
    assert_ne!(v["status"], "unique", "{v}");
}

// ------------------------------------------------------------------- accents

#[test]
fn an_accented_name_prefers_the_record_written_with_the_accents() {
    let s = irish();
    let v = ok(&s, "find", json!({"name": "Seán Mór"}));
    assert_eq!(v["status"], "unique", "{v}");
    assert_eq!(ids(&v)[0], duine(1));
    // The other is still listed, and the answer says why one was taken.
    assert!(ids(&v).contains(&duine(2)), "{v}");
    assert!(v["notes"].to_string().contains("different accents"), "{v}");
    // `scene` takes it too, since `find` calls it unique.
    let sc = ok(&s, "scene", json!({"about": "Seán Mór"}));
    assert_eq!(sc["entities"][0]["id"], duine(1), "{sc}");
}

#[test]
fn alternative_names_that_are_different_records_stay_a_choice() {
    // "Eascann Órga" is the inn; "Eascann" is the person known as "an
    // Eascann". Two names, two records: the accent in one of them settles
    // nothing (a blind participant sent exactly this list).
    let s = irish();
    let v = ok(&s, "find", json!({"name": ["Eascann Órga", "Eascann"]}));
    assert_eq!(v["status"], "candidates", "{v}");
    let found = ids(&v);
    assert!(found.contains(&ait(1)) && found.contains(&duine(3)), "{v}");
    assert!(!v.to_string().contains("different accents"), "{v}");
}

#[test]
fn a_name_without_accents_reports_both_records() {
    let s = irish();
    let v = ok(&s, "find", json!({"name": "Sean Mor"}));
    assert_eq!(v["status"], "candidates", "{v}");
    let found = ids(&v);
    assert!(
        found.contains(&duine(1)) && found.contains(&duine(2)),
        "{v}"
    );
    // And `scene` packs neither.
    let sc = ok(&s, "scene", json!({"about": "Sean Mor"}));
    assert_eq!(sc["unresolved"][0]["status"], "candidates", "{sc}");
}

#[test]
fn a_name_only_one_record_has_is_unique_with_or_without_accents() {
    let s = irish();
    for said in ["Nuala Bhán", "Nuala Bhan", "nuala bhán"] {
        let v = ok(&s, "find", json!({"name": said}));
        assert_eq!(v["status"], "unique", "{said}: {v}");
        assert_eq!(ids(&v)[0], duine(4));
    }
}

#[test]
fn an_accented_term_prefers_the_term_written_with_the_accent() {
    let s = irish();
    let guess = |g: &str| {
        ok(
            &s,
            "query",
            json!({"model": "Duine", "where": {"concept": {"path": "role", "value": {"guess": g}, "op": "is"}}}),
        )
    };
    // "Féar" (grass) and "Fear" (man) are one token to the tokeniser.
    let v = guess("Féar");
    assert_eq!(v["count"], 1, "{v}");
    assert_eq!(v["results"][0]["id"], duine(3));
    assert!(
        v["notes"]
            .to_string()
            .contains("differ from this one only by accents"),
        "{v}"
    );
    // Without the accent: both, as a choice.
    let v = guess("Fear");
    assert_eq!(v["status"], "needs_choice", "{v}");
    let offered: Vec<&str> = v["needs_choice"][0]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(
        offered.contains(&concept(FEAR).as_str())
            && offered.contains(&concept(FEAR_GRASS).as_str()),
        "{v}"
    );
}
