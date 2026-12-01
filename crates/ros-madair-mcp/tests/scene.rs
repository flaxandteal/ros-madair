// SPDX-License-Identifier: AGPL-3.0-or-later
//! `find` and `scene`, against a small game world (`support/scene_world.rs`):
//! what a name resolves to and what stays a question, what a scene pack holds
//! and how it says what it left out, that nothing a tier excludes is named,
//! and a **scripted game scene**: twelve turns of lookups a player agent would
//! make, with the calls, latency and bytes each needed.
//!
//! The scripted scene writes its measurements to `$RM_SCENE_REPORT` (a
//! markdown file) when that is set; `bench/mcp-scene/README.md` says how. The
//! assertions do not depend on the timings.

use std::time::Instant;

use ros_madair_duck::TrustPolicy;
use ros_madair_emit::vectors::add_term_vectors;
use ros_madair_format::term_vectors::{Embedder, TermVectorSpace};
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::call;
use serde_json::{json, Value};

#[path = "support/fixture.rs"]
mod fixture;
#[path = "support/scene_world.rs"]
mod world;
use world::*;

fn open(layers: &[&std::path::Path], graphs: &std::path::Path) -> Session {
    Session::open(&Config {
        layers: layers.iter().map(|p| p.to_path_buf()).collect(),
        graphs: vec![graphs.to_path_buf()],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open")
}

/// The whole world, nothing withheld.
fn gm() -> Session {
    let (full, graphs) = full().clone();
    open(&[&full], &graphs)
}

/// What a player's server holds: the full head with the player tier on top,
/// the hardest case for a leak (the lower layer still holds what is cut).
fn stacked() -> Session {
    let (full, graphs) = full().clone();
    let (player, _) = player().clone();
    open(&[&full, &player], &graphs)
}

/// The player tier alone.
fn tier_only() -> Session {
    let (player, graphs) = player().clone();
    open(&[&player], &graphs)
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .map(|a| a.iter().map(|c| c["name"].as_str().unwrap_or("").to_string()).collect())
        .unwrap_or_default()
}

fn candidate<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["candidates"]
        .as_array()
        .and_then(|a| a.iter().find(|c| c["name"] == name))
        .unwrap_or_else(|| panic!("no candidate {name} in {v}"))
}

fn timeline(v: &Value) -> Vec<(String, String)> {
    v["timeline"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| (e["date"].as_str().unwrap().to_string(), e["what"].as_str().unwrap().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn pairs<const N: usize>(list: [(&str, &str); N]) -> Vec<(String, String)> {
    list.iter().map(|(d, w)| (d.to_string(), w.to_string())).collect()
}

fn group<'a>(entity: &'a Value, key: &str, field: &str) -> &'a Value {
    entity[key]
        .as_array()
        .and_then(|a| a.iter().find(|g| g["field"] == field))
        .unwrap_or_else(|| panic!("no {key} group {field} in {entity}"))
}

// ------------------------------------------------------------------ find

#[test]
fn a_shared_first_name_is_two_candidates_and_a_full_name_is_unique() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "Brannoc"}));
    assert_eq!(v["status"], "candidates", "{v}");
    assert_eq!(names(&v["candidates"]), ["Brannoc Reed", "Brannoc Vale"], "{v}");
    assert!(v["candidates"].as_array().unwrap().iter().all(|c| c["match"] == "name" && c.get("exact").is_none()), "{v}");
    assert!(v["next"].as_str().unwrap().contains("nothing was chosen"), "{v}");
    // The full name, however it is cased, is that record and says so.
    for name in ["Brannoc Reed", "brannoc reed", "BRANNOC  REED."] {
        let v = ok(&s, "find", json!({"name": name}));
        assert_eq!(v["status"], "unique", "{name}: {v}");
        assert_eq!(v["candidates"][0]["id"], person(1), "{v}");
        assert_eq!(v["candidates"][0]["exact"], true, "{v}");
        assert_eq!(v["candidates"][0]["model"], "Person", "{v}");
    }
    // A bare string is the name.
    let v = ok(&s, "find", json!("Hollowmere"));
    assert_eq!((&v["status"], &v["candidates"][0]["id"]), (&json!("unique"), &json!(place(1))), "{v}");
}

#[test]
fn a_near_spelling_is_offered_and_never_taken() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "Branoc Reed"}));
    assert_eq!(v["status"], "candidates", "{v}");
    let c = candidate(&v, "Brannoc Reed");
    assert_eq!(c["match"], "name", "{v}");
    assert!(c.get("exact").is_none(), "{v}");
    // And `scene` does not pack it: the name comes back as a question.
    let v = ok(&s, "scene", json!({"about": "Branoc Reed"}));
    assert!(v["entities"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(v["unresolved"][0]["status"], "candidates", "{v}");
    assert_eq!(v["unresolved"][0]["candidates"][0]["name"], "Brannoc Reed", "{v}");
}

#[test]
fn an_alias_finds_the_record_and_says_which_text_matched() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "Old Bran"}));
    assert_eq!(v["status"], "unique", "{v}");
    let c = &v["candidates"][0];
    assert_eq!(
        (&c["id"], &c["match"], &c["matched"], &c["exact"]),
        (&json!(person(1)), &json!("alias"), &json!("Old Bran"), &json!(true)),
        "{v}"
    );
    // "the Eel" is Ysolde's epithet; "The Gilded Eel" only shares the word.
    let v = ok(&s, "find", json!({"name": "the Eel"}));
    assert_eq!(v["status"], "unique", "{v}");
    assert_eq!(v["candidates"][0]["id"], person(4), "{v}");
    assert_eq!(candidate(&v, "The Gilded Eel")["match"], "name-part", "{v}");
}

#[test]
fn a_role_lists_every_record_that_carries_the_term_and_picks_none() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "the innkeeper"}));
    assert_eq!(v["status"], "candidates", "{v}");
    assert_eq!(names(&v["candidates"]), ["Brannoc Reed", "Dunmor Hale"], "{v}");
    for c in v["candidates"].as_array().unwrap() {
        assert_eq!(
            (&c["match"], &c["matched"], &c["field"]),
            (&json!("concept"), &json!("Innkeeper"), &json!("Person.role")),
            "{v}"
        );
    }
    // An alternative label of the term works the same way.
    let v = ok(&s, "find", json!({"name": "the taverner"}));
    assert_eq!(names(&v["candidates"]), ["Brannoc Reed", "Dunmor Hale"], "{v}");
    // Restricted to a model that has no such record: nothing, and it says so.
    let v = ok(&s, "find", json!({"name": "the innkeeper", "model": {"guess": "rule"}}));
    assert_eq!(v["status"], "unmatched", "{v}");
    assert!(v["next"].as_str().unwrap().contains("not proof"), "{v}");
}

#[test]
fn a_description_ranks_the_record_found_in_most_ways_first() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "that ruined tower"}));
    assert_eq!(v["status"], "candidates", "{v}");
    let first = &v["candidates"][0];
    assert_eq!(first["id"], place(3), "{v}");
    assert_eq!(first["match"], "concept", "{v}");
    assert_eq!(first["description"], "A ruined tower above the ford.", "{v}");
    assert_eq!(first["also"], json!(["name-part", "description", "text"]), "{v}");
    // The other tower is a candidate too (it carries the term), and so is the
    // event whose name shares a word: neither is hidden, neither leads.
    assert_eq!(candidate(&v, "Greywatch")["match"], "concept", "{v}");
    assert_eq!(candidate(&v, "The Burning of Cael Tower")["match"], "name-part", "{v}");
}

#[test]
fn text_in_any_field_finds_a_record_and_a_model_narrows_it() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "ford crossing"}));
    assert_eq!(candidate(&v, "Travel by Water")["match"], "text", "{v}");
    // Without a model the place leads (found three ways); with one, the rule.
    assert_eq!(v["candidates"][0]["name"], "Marrow Ford", "{v}");
    let v = ok(&s, "find", json!({"name": "ford crossing", "model": {"guess": "rule"}}));
    assert_eq!(names(&v["candidates"]), ["Travel by Water"], "{v}");
    assert_eq!(v["status"], "candidates", "a text hit is never the answer: {v}");
}

#[test]
fn an_exact_name_stays_unique_beside_a_looser_term_and_not_beside_an_exact_one() {
    let s = gm();
    // "The Ferrymen" is a group; "Ferryman" (a role) is near, not the same word.
    let v = ok(&s, "find", json!({"name": "The Ferrymen"}));
    assert_eq!(v["status"], "unique", "{v}");
    assert_eq!(v["candidates"][0]["id"], group_id(), "{v}");
    assert_eq!(candidate(&v, "Ysolde Marr")["matched"], "Ferryman", "{v}");
    // "Morale" is a rule AND the category it carries: one record, so unique,
    // and it says both.
    let v = ok(&s, "find", json!({"name": "morale"}));
    assert_eq!(v["status"], "unique", "{v}");
    assert_eq!(v["candidates"][0]["also"], json!(["concept: Morale (Rule.category)"]), "{v}");
    // "Tower" is the kind of two places and the exact name of none.
    let v = ok(&s, "find", json!({"name": "tower"}));
    assert_eq!(v["status"], "candidates", "{v}");
}

fn group_id() -> String {
    world::group(1)
}

#[test]
fn nothing_found_says_so_and_a_head_without_a_text_index_scans_names() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "the dragon of the north"}));
    assert_eq!(v["status"], "unmatched", "{v}");
    assert!(v["candidates"].as_array().unwrap().is_empty(), "{v}");
    assert!(call(&s, "find", json!({"name": ""})).unwrap_err().contains("empty"));
    assert!(call(&s, "find", json!({"nom": "x"})).unwrap_err().contains("bad arguments"));
    // No text index: names are scanned, and the answer says what was not searched.
    let (head, graphs) = fixture::plain().clone();
    let plain = open(&[&head], &graphs);
    let v = ok(&plain, "find", json!({"name": "gate lodge"}));
    assert_eq!(v["status"], "unique", "{v}");
    assert_eq!(v["candidates"][0]["id"], fixture::building(2), "{v}");
    assert!(v["notes"][0].as_str().unwrap().contains("no text index"), "{v}");
    let v = ok(&plain, "find", json!({"name": "depot"}));
    assert_eq!(names(&v["candidates"]), ["Depot One"], "{v}");
    assert_eq!(v["status"], "candidates", "{v}");
}

// --------------------------------------------------------------- vectors

/// Words on one axis mean the same thing (as in `semantic.rs`).
struct Thesaurus {
    space: TermVectorSpace,
}

const ROWS: [&[&str]; 5] = [
    &["innkeeper", "taverner", "barkeep", "publican"],
    &["tower", "spire", "turret"],
    &["smith", "blacksmith", "farrier"],
    &["ferryman", "boatman"],
    &["morale", "courage", "nerve"],
];
const DIM: usize = 16;

impl Embedder for Thesaurus {
    fn space(&self) -> &TermVectorSpace {
        &self.space
    }
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = vec![0f32; DIM];
                for word in t.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2) {
                    let axis = ROWS.iter().position(|row| row.contains(&word)).unwrap_or_else(|| {
                        ROWS.len() + word.bytes().map(|b| b as usize).sum::<usize>() % (DIM - ROWS.len())
                    });
                    v[axis] += if axis < ROWS.len() { 1.0 } else { 0.25 };
                }
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if n > 0.0 {
                    v.iter_mut().for_each(|x| *x /= n);
                } else {
                    v[DIM - 1] = 1.0;
                }
                v
            })
            .collect())
    }
}

fn thesaurus() -> Thesaurus {
    Thesaurus { space: TermVectorSpace::new("thesaurus-scene", DIM) }
}

fn vector_head() -> &'static (std::path::PathBuf, std::path::PathBuf) {
    static HEAD: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> = std::sync::OnceLock::new();
    HEAD.get_or_init(|| {
        let head = fixture::emit_docs_text("world-vec", graphs(), resources(), None, Some(vocabulary()), Some("*"), true);
        let input = head.1.parent().unwrap().to_path_buf();
        let (stats, _) = add_term_vectors(&head.0, Some(&input), &thesaurus()).unwrap();
        assert!(stats.unwrap().labels > 10);
        head
    })
}

#[test]
fn a_term_reached_by_meaning_adds_candidates_and_never_settles_anything() {
    let (head, graphs) = vector_head().clone();
    // No model: "barkeep" is the label of nothing and the name of no one.
    let lexical = open(&[&head], &graphs);
    let v = ok(&lexical, "find", json!({"name": "the barkeep"}));
    assert_eq!(v["status"], "unmatched", "{v}");
    // With the model its vector is Innkeeper's: both innkeepers are offered,
    // each marked as found by meaning, and nothing is chosen.
    let mut s = open(&[&head], &graphs);
    assert!(s.enable_vectors(Box::new(thesaurus())).unwrap());
    let v = ok(&s, "find", json!({"name": "the barkeep"}));
    assert_eq!(v["status"], "candidates", "{v}");
    assert_eq!(names(&v["candidates"]), ["Brannoc Reed", "Dunmor Hale"], "{v}");
    for c in v["candidates"].as_array().unwrap() {
        assert_eq!((&c["match"], &c["matched"]), (&json!("concept-vector"), &json!("Innkeeper")), "{v}");
    }
    // `scene` packs nothing for it either.
    let v = ok(&s, "scene", json!({"about": "the barkeep"}));
    assert!(v["entities"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(v["unresolved"][0]["status"], "candidates", "{v}");
    // A vector neither grants nor takes away what spelling settles: the exact
    // name is unique with the channel on, and a candidate found by meaning
    // comes after every candidate found by spelling.
    let v = ok(&s, "find", json!({"name": "Brannoc Reed"}));
    assert_eq!(v["status"], "unique", "{v}");
    let v = ok(&s, "find", json!({"name": "spire"}));
    assert_eq!(v["status"], "candidates", "{v}");
    assert!(v["candidates"].as_array().unwrap().iter().all(|c| c["match"] == "concept-vector"), "{v}");
    assert_eq!(names(&v["candidates"]), ["Cael Tower", "Greywatch"], "{v}");
    let v = ok(&s, "find", json!({"name": "Greywatch spire"}));
    let list = v["candidates"].as_array().unwrap();
    assert_eq!(list[0]["name"], "Greywatch", "{v}");
    assert_ne!(list[0]["match"], "concept-vector", "{v}");
    assert_eq!(list.last().unwrap()["match"], "concept-vector", "{v}");
}

// ----------------------------------------------------------------- scene

#[test]
fn a_scene_holds_fields_links_both_ways_and_the_dated_entries_in_order() {
    let s = gm();
    let v = ok(&s, "scene", json!({"about": "The Gilded Eel"}));
    assert_eq!(v["complete"], true, "{v}");
    assert!(v.get("truncated").is_none() && v.get("unresolved").is_none(), "{v}");
    let e = &v["entities"][0];
    assert_eq!(
        (&e["id"], &e["name"], &e["model"]),
        (&json!(place(2)), &json!("The Gilded Eel"), &json!("Place")),
        "{v}"
    );
    assert_eq!(e["found_by"], json!({"name": "The Gilded Eel", "match": "name"}), "{v}");
    assert_eq!(e["description"], "An inn by the water, known for its eel pie.", "{v}");
    // Its own values, the display name not repeated.
    assert_eq!(e["fields"], json!({"kind": "Inn"}), "{v}");
    // What it points at, with the predicate and the target's name and model.
    let within = group(e, "links", "within");
    assert_eq!(within["property"], "P89_falls_within", "{v}");
    assert_eq!(within["to"], json!([{"id": place(1), "name": "Hollowmere", "model": "Place"}]), "{v}");
    // What points at it, by the other model's field.
    let lives = group(e, "linked_from", "lives_in");
    assert_eq!(
        (&lives["model"], &lives["property"]),
        (&json!("Person"), &json!("P74_has_current_or_former_residence")),
        "{v}"
    );
    assert_eq!(names(&lives["from"]), ["Brannoc Reed"], "{v}");
    assert_eq!(
        names(&group(e, "linked_from", "took_place_at")["from"]),
        ["The Ferrymen's Moot", "The Founding Feast", "A Quiet Bargain"],
        "{v}"
    );
    // The dated entries around it, oldest first; each says how it is tied in.
    assert_eq!(timeline(&v), pairs([("0795/0796", "The Founding Feast"), ("0812-03", "The Ferrymen's Moot")]), "{v}");
    assert_eq!(v["timeline"][0]["link"], json!(["this —took_place_at→ The Gilded Eel"]), "{v}");
    // The birth of the man who lives there is his date, not the inn's.
    assert_eq!(v["timeline_skipped_non_events"], 1, "{v}");
    // A value that is not a date is listed apart, not dropped and not ordered.
    assert_eq!(
        v["undated"],
        json!([{"value": "some night after rain", "what": "A Quiet Bargain", "id": event(5), "field": "when"}]),
        "{v}"
    );
    // By id, by a URL ending in the id, and as a bare string: the same record.
    for about in [
        json!({"about": place(2)}),
        json!({"about": [format!("https://example.org/resources/{}", place(2))]}),
        json!(place(2)),
    ] {
        let w = ok(&s, "scene", about);
        assert_eq!(w["entities"][0]["id"], place(2), "{w}");
        assert!(w["entities"][0].get("found_by").is_none(), "{w}");
    }
}

#[test]
fn a_person_scene_orders_their_own_dates_with_the_events_they_took_part_in() {
    let s = gm();
    let v = ok(&s, "scene", json!({"about": [person(1)]}));
    let e = &v["entities"][0];
    assert_eq!(
        e["fields"],
        json!({"born": "0771", "epithet": "Old Bran", "role": "Innkeeper", "secret_notes": "smuggles saltpetre"}),
        "{v}"
    );
    assert_eq!(names(&group(e, "links", "lives_in")["to"]), ["The Gilded Eel"], "{v}");
    assert_eq!(names(&group(e, "links", "member_of")["to"]), ["The Ferrymen"], "{v}");
    assert_eq!(names(&group(e, "links", "handler")["to"]), ["Sable Wren"], "the GM's head names it: {v}");
    assert_eq!(names(&group(e, "linked_from", "watches")["from"]), ["Sable Wren"], "{v}");
    assert_eq!(
        timeline(&v),
        pairs([("0771", "Brannoc Reed"), ("0795/0796", "The Founding Feast"), ("0812-03", "The Ferrymen's Moot")]),
        "{v}"
    );
    // His own birth carries no link; an event says how it is tied to him.
    assert!(v["timeline"][0].get("link").is_none(), "{v}");
    assert_eq!(v["timeline"][1]["link"], json!(["this —participants→ Brannoc Reed"]), "{v}");
    // The founding of the group he belongs to (0760~) is the group's date,
    // not something that happened to him: counted, not listed.
    assert_eq!(v["timeline_skipped_non_events"], 1, "{v}");
    // Asked about the group itself, it is there, and marked approximate.
    let g = ok(&s, "scene", json!({"about": "The Ferrymen"}));
    assert_eq!(timeline(&g), pairs([("0760~", "The Ferrymen")]), "{g}");
    assert_eq!(g["timeline"][0]["qualified"], json!(["approximate"]), "{g}");
}

/// A window on the timeline keeps exactly what `query` keeps for the same
/// condition on the same field, and names what reaches across the boundary.
#[test]
fn a_date_window_agrees_with_query_and_names_what_straddles_it() {
    let s = gm();
    let in_window = |key: &str, value: &str| -> Vec<String> {
        let v = ok(&s, "scene", json!({"about": [person(2)], key: value}));
        let mut ids: Vec<String> = v["timeline"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["model"] == "Event")
            .map(|e| e["id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    };
    let by_query = |key: &str, value: &str| -> Vec<String> {
        let cond = match key {
            "in" => json!({"range": {"path": "when", "in": value}}),
            k => json!({k: {"path": "when", "value": value}}),
        };
        let v = ok(
            &s,
            "query",
            json!({"model": "event", "where": {"all": [cond, {"has_link": {"path": "participants", "target": person(2)}}]}}),
        );
        let mut ids: Vec<String> =
            v["results"].as_array().into_iter().flatten().map(|r| r["id"].as_str().unwrap().to_string()).collect();
        ids.sort();
        ids
    };
    // Brannoc Vale: Skirmish 0809, Long Watch 0810/.., Burning 0811-10.
    for (key, value) in [
        ("before", "0811"),
        ("before", "0810"),
        ("before", "0809"),
        ("before", "0812"),
        ("before", "0811-11"),
        ("after", "0809"),
        ("after", "0810"),
        ("after", "0811-09"),
        ("after", "0811-10"),
        ("after", "0700"),
        ("in", "0811"),
        ("in", "0810"),
        ("in", "0809"),
        ("in", "0850"),
        ("in", "0811-10"),
        ("in", "0700"),
    ] {
        assert_eq!(in_window(key, value), by_query(key, value), "{key} {value}");
    }
    assert_eq!(in_window("before", "0811"), [event(3)]);
    assert_eq!(in_window("after", "0809"), [event(1), event(6)], "an open end still begins after 809");
    assert_eq!(in_window("before", "0812"), [event(1), event(3)], "and is never wholly before anything");
    assert_eq!(in_window("in", "0850"), [event(6)], "an open end overlaps every later date");
    // What happened before 0811? One event wholly before; the watch that began
    // in 0810 and has no end is not in the timeline, and is named.
    let v = ok(&s, "scene", json!({"about": [person(2)], "before": "0811"}));
    assert_eq!(timeline(&v), pairs([("0790~", "Brannoc Vale"), ("0809", "Skirmish at Marrow Ford")]), "{v}");
    assert_eq!(v["window"]["before"], "0811", "{v}");
    assert_eq!(v["window"]["outside"], 2, "{v}");
    assert_eq!(
        v["window"]["straddling"],
        json!([{"date": "0810/..", "what": "The Long Watch", "id": event(6)}]),
        "{v}"
    );
    // A window value that is not a date is refused, as `query` refuses it.
    let e = call(&s, "scene", json!({"about": [person(2)], "before": "last winter"})).unwrap_err();
    assert!(e.contains("\"before\""), "{e}");
}

#[test]
fn several_records_one_more_hop_and_names_that_do_not_resolve() {
    let s = gm();
    let v = ok(
        &s,
        "scene",
        json!({"about": ["Ysolde Marr", "The Ferrymen", "Brannoc", "nobody at all"], "hops": 2, "budget": 24000}),
    );
    assert_eq!(names(&v["entities"]), ["Ysolde Marr", "The Ferrymen"], "{v}");
    // The two names that are not one record are questions, with what was found.
    let unresolved = v["unresolved"].as_array().unwrap();
    assert_eq!(unresolved[0]["about"], "Brannoc", "{v}");
    assert_eq!(unresolved[0]["status"], "candidates", "{v}");
    assert_eq!(names(&unresolved[0]["candidates"]), ["Brannoc Reed", "Brannoc Vale"], "{v}");
    assert_eq!(unresolved[1], json!({"about": "nobody at all", "status": "unmatched"}), "{v}");
    // A link between two packed records is on both, and not under `nearby`.
    assert_eq!(names(&group(&v["entities"][0], "links", "member_of")["to"]), ["The Ferrymen"], "{v}");
    assert_eq!(
        names(&group(&v["entities"][1], "linked_from", "member_of")["from"]),
        ["Brannoc Reed", "Ysolde Marr"],
        "{v}"
    );
    let nearby = v["nearby"].as_array().unwrap();
    let near =
        |name: &str| nearby.iter().find(|n| n["name"] == name).unwrap_or_else(|| panic!("no nearby {name} in {v}"));
    assert!(nearby.iter().all(|n| n["name"] != "Ysolde Marr" && n["name"] != "The Ferrymen"), "{v}");
    // Marrow Ford: Ysolde lives there, the Ferrymen sit there; its own links
    // are names only, those back to the packed records left out.
    let ford = near("Marrow Ford");
    assert_eq!(ford["near"], json!(["Ysolde Marr", "The Ferrymen"]), "{v}");
    assert_eq!(group(ford, "linked_from", "lives_in")["from"], json!(["Dunmor Hale"]), "{v}");
    assert_eq!(group(ford, "linked_from", "within")["from"], json!(["Cael Tower"]), "{v}");
    assert_eq!(group(near("The Burning of Cael Tower"), "links", "participants")["to"], json!(["Brannoc Vale"]), "{v}");
    assert_eq!(v["complete"], true, "{v}");
    // Bad arguments are refused in words.
    assert!(call(&s, "scene", json!({"about": []})).unwrap_err().contains("empty"));
    assert!(call(&s, "scene", json!({"about": "Morale", "hops": 3})).unwrap_err().contains("hops"));
}

/// The answer never exceeds its budget, and whatever it left out is counted.
#[test]
fn a_budget_bounds_the_answer_and_every_cut_is_counted() {
    let s = gm();
    let args = |budget: u32| json!({"about": [person(1), person(2), place(2)], "hops": 2, "budget": budget});
    let whole = ok(&s, "scene", args(24_000));
    assert_eq!(whole["complete"], true, "{whole}");
    assert!(whole.get("truncated").is_none(), "{whole}");
    let full_size = whole["budget"]["used"].as_u64().unwrap();
    let count = |v: &Value, key: &str| v[key].as_array().map_or(0, Vec::len) as u64;
    let targets = |v: &Value| -> u64 {
        v["entities"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|e| ["links", "linked_from"].into_iter().flat_map(|k| e[k].as_array().into_iter().flatten()))
            .map(|g| {
                g["to"].as_array().or(g["from"].as_array()).map_or(0, Vec::len) as u64 + g["more"].as_u64().unwrap_or(0)
            })
            .sum()
    };
    for budget in [600u32, 800, 1200, 2000, 3000, 4500] {
        let v = ok(&s, "scene", args(budget));
        let used = v["budget"]["used"].as_u64().unwrap();
        // The count is of the answer as sent, without `source`.
        let mut sent = v.clone();
        sent.as_object_mut().unwrap().remove("source");
        assert_eq!(used, sent.to_string().chars().count() as u64, "{budget}");
        assert!((budget as u64) < full_size, "the case must need a cut");
        assert!(used <= budget as u64 || v["budget"].get("exceeded").is_some(), "{budget}: {v}");
        assert_eq!(v["complete"], false, "{budget}: {v}");
        let t = &v["truncated"];
        // What is gone is counted, kind by kind.
        assert_eq!(t["nearby"].as_u64().unwrap_or(0), count(&whole, "nearby") - count(&v, "nearby"), "{budget}: {v}");
        assert_eq!(
            t["timeline_oldest"].as_u64().unwrap_or(0),
            count(&whole, "timeline") - count(&v, "timeline"),
            "{budget}: {v}"
        );
        assert_eq!(
            t["entities"].as_u64().unwrap_or(0),
            count(&whole, "entities") - count(&v, "entities"),
            "{budget}: {v}"
        );
        // The newest dated entries are the ones kept.
        let (kept, all) = (timeline(&v), timeline(&whole));
        assert_eq!(kept[..], all[all.len() - kept.len()..], "{budget}");
        // A link group that lost targets says how many.
        if t.get("entities").is_none() {
            assert_eq!(targets(&v), targets(&whole), "{budget}: targets shown plus \"more\" is what there is: {v}");
        }
        // The first record named is never dropped.
        assert_eq!(v["entities"][0]["id"], person(1), "{budget}");
    }
    // A budget below the floor is raised to it.
    let v = ok(&s, "scene", json!({"about": [person(1)], "budget": 10}));
    assert_eq!(v["budget"]["limit"], 600, "{v}");
}

/// More than eight records are not packed, and the ones left out are named.
#[test]
fn records_beyond_the_cap_are_named_not_dropped_silently() {
    let s = gm();
    // Eleven `about` entries, ten of them distinct records.
    let mut about: Vec<String> = (1..=5).map(person).collect();
    about.extend((1..=5).map(place));
    about.push(person(1));
    let v = ok(&s, "scene", json!({"about": about, "budget": 24000}));
    assert_eq!(v["entities"].as_array().unwrap().len(), 8, "{v}");
    assert_eq!(v["truncated"]["about_not_packed"], json!([place(4), place(5)]), "{v}");
    assert_eq!(v["complete"], false, "{v}");
}

// ------------------------------------------------------------------ tier

/// No withheld word anywhere in an answer, the caller's own words echoed back
/// aside (`find`'s top-level "name", an unresolved entry's "about").
fn assert_withholds(tag: &str, v: &Value) {
    let mut said = v.clone();
    if said.get("candidates").is_some() {
        said.as_object_mut().unwrap().remove("name");
    }
    for u in said.get_mut("unresolved").and_then(Value::as_array_mut).into_iter().flatten() {
        u.as_object_mut().unwrap().remove("about");
    }
    let text = said.to_string().to_lowercase();
    for token in WITHHELD {
        assert!(!text.contains(token), "{tag}: the answer holds '{token}': {v}");
    }
}

/// Nothing of the excluded model or the excluded field is named by `find`,
/// `scene`, `get` or a link facet, on the tier alone and (the hard case) with
/// the full head under it. An absence scan of the answers themselves.
#[test]
fn a_players_tier_names_nothing_it_excludes_through_any_tool() {
    // The lower layer of the stack does hold the name: what follows is the
    // server's cut, not the data's.
    let st = stacked();
    let held = st.reader.descriptors(&[informant(1)]).unwrap();
    assert_eq!(held.get(&informant(1)).map(String::as_str), Some("Sable Wren"));
    for (tag, s) in [("stack", st), ("tier", tier_only())] {
        let denied = format!("denied: model '{G_INFORMANT}' is out of scope for this tier (excluded model)");
        // By name, by word, by the text of the excluded field, by its cover.
        for name in ["Sable Wren", "Sable", "wren", "saltpetre", "smuggles", "pedlar", "a pedlar who is not one"] {
            let v = ok(&s, "find", json!({"name": name}));
            assert_eq!(v["status"], "unmatched", "{tag} {name}: {v}");
            assert!(v["candidates"].as_array().unwrap().is_empty(), "{tag} {name}: {v}");
            let v = ok(&s, "scene", json!({"about": name}));
            assert!(v["entities"].as_array().unwrap().is_empty(), "{tag} {name}: {v}");
            assert_eq!(v["unresolved"][0]["status"], "unmatched", "{tag} {name}: {v}");
        }
        // Addressed to the model, or to its record by id: refused by name.
        let e = call(&s, "find", json!({"name": "Sable", "model": "informant"})).unwrap_err();
        assert!(e.contains(&denied), "{tag}: {e}");
        let v = ok(&s, "scene", json!({"about": [informant(1), person(3)]}));
        if tag == "stack" {
            assert_eq!(
                v["unresolved"],
                json!([{"about": informant(1), "status": "denied", "reason": denied}]),
                "{tag}: {v}"
            );
        } else {
            // The tier alone does not hold the record at all.
            assert_eq!(v["unresolved"][0]["status"], "unmatched", "{tag}: {v}");
        }
        assert_eq!(names(&v["entities"]), ["Maera Tolland"], "{tag}: {v}");
        assert_withholds(tag, &v);
        // The record that links to it: the link is there as an id marked
        // unreadable; the excluded record's own link back is not listed; the
        // excluded field is not among the fields.
        for args in [
            json!({"about": [person(1)]}),
            json!({"about": "Brannoc Reed", "hops": 2, "budget": 24000}),
            json!({"about": ["Old Bran", place(2)], "hops": 2}),
        ] {
            let v = ok(&s, "scene", args.clone());
            assert_withholds(tag, &v);
            let e = &v["entities"][0];
            assert_eq!(e["id"], person(1), "{tag} {args}: {v}");
            assert_eq!(
                group(e, "links", "handler")["to"],
                json!([{"id": informant(1), "unreadable": true}]),
                "{tag}: {v}"
            );
            assert!(e["linked_from"].as_array().unwrap().iter().all(|g| g["field"] != "watches"), "{tag}: {v}");
            assert!(e["fields"].get("secret_notes").is_none(), "{tag}: {v}");
            assert_eq!(v["complete"], false, "an unreadable link is something left out: {v}");
            assert_eq!(v["unreadable_links"], 1, "{tag}: {v}");
            assert!(v["nearby"].as_array().into_iter().flatten().all(|n| n["id"] != informant(1)), "{tag}: {v}");
        }
        // `get` names its linked records from the same layers: not this one.
        let v = ok(&s, "get", json!({"id": person(1)}));
        assert_withholds(tag, &v);
        assert_eq!(v["record"]["handler_group"][0]["handler"], json!({"id": informant(1)}), "{tag}: {v}");
        // Nor does a facet over the link.
        let v = ok(&s, "query", json!({"model": "person", "facets": [{"link": {"field": "handler"}}], "limit": 0}));
        assert_withholds(tag, &v);
        assert_eq!(v["facets"][0]["buckets"], json!([{"id": informant(1), "count": 1}]), "{tag}: {v}");
        // The overview names the model nowhere.
        assert_withholds(tag, &ok(&s, "overview", json!({})));
    }
}

// ------------------------------------------------- the scripted game scene

/// One metered tool call.
struct Made {
    turn: usize,
    tool: &'static str,
    ms: f64,
    bytes: usize,
    /// Without the constant `source` (and `semantic`) blocks.
    content_bytes: usize,
}

struct Meter<'a> {
    s: &'a Session,
    turn: usize,
    made: Vec<Made>,
}

impl Meter<'_> {
    fn call(&mut self, tool: &'static str, args: Value) -> Value {
        let started = Instant::now();
        let v = call(self.s, tool, args.clone()).unwrap_or_else(|e| panic!("turn {} {tool} {args}: {e}", self.turn));
        // What the protocol sends: the answer as one JSON text.
        let text = v.to_string();
        let ms = started.elapsed().as_secs_f64() * 1e3;
        let mut content = v.clone();
        content.as_object_mut().unwrap().remove("source");
        content.as_object_mut().unwrap().remove("semantic");
        self.made.push(Made { turn: self.turn, tool, ms, bytes: text.len(), content_bytes: content.to_string().len() });
        // No answer of the player's server may hold what its tier withholds.
        assert_withholds(&format!("turn {}", self.turn), &v);
        v
    }
}

/// What a player would be misled by, as found while replaying: `(turn, what)`.
type Findings = Vec<(usize, String)>;

/// The twelve turns. Each is one player question; the calls it makes are the
/// ones a player agent following the server's instructions would.
fn play(m: &mut Meter, findings: &mut Findings) {
    // 1. "Who is Brannoc?" Two people: the answer is a question. The player
    //    means the one at the inn.
    m.turn = 1;
    let v = m.call("find", json!({"name": "Brannoc"}));
    assert_eq!(v["status"], "candidates");
    assert_eq!(names(&v["candidates"]), ["Brannoc Reed", "Brannoc Vale"]);
    let reed = candidate(&v, "Brannoc Reed")["id"].as_str().unwrap().to_string();
    let vale = candidate(&v, "Brannoc Vale")["id"].as_str().unwrap().to_string();
    let v = m.call("scene", json!({"about": [reed]}));
    let e = &v["entities"][0];
    assert_eq!(e["fields"]["role"], "Innkeeper");
    assert_eq!(names(&group(e, "links", "lives_in")["to"]), ["The Gilded Eel"]);
    assert_eq!(names(&group(e, "links", "member_of")["to"]), ["The Ferrymen"]);
    assert_eq!(timeline(&v).last().unwrap().1, "The Ferrymen's Moot");
    let eel = group(e, "links", "lives_in")["to"][0]["id"].as_str().unwrap().to_string();
    // Not complete, though nothing was cut: one link target cannot be read.
    assert_eq!((&v["complete"], &v["unreadable_links"]), (&json!(false), &json!(1)));
    assert!(v.get("truncated").is_none());
    findings.push((1, "Brannoc Reed's `handler` link points at a record the player's tier does not hold: the pack shows the id with `\"unreadable\": true`, counts it in `unreadable_links` and sets `complete: false`. The player learns that he HAS a handler, which the tier leaves in the kept field by design (the head itself keeps that id); whether that is acceptable for a game is the publisher's call, not something the server can hide".into()));
    assert_eq!(timeline(&v).first().unwrap().1, "Brannoc Reed", "his birth, not his group's founding");

    // 2. "Who is the innkeeper?" There are two in the world.
    m.turn = 2;
    let v = m.call("find", json!({"name": "the innkeeper"}));
    assert_eq!(v["status"], "candidates");
    assert_eq!(names(&v["candidates"]), ["Brannoc Reed", "Dunmor Hale"]);
    findings.push((2, "\"the innkeeper\" lists every innkeeper in the world (two), not the one where the party is: `find` has no notion of the current place. The status is `candidates`, so nothing is chosen, but the first listed is not \"the one here\"".into()));

    // 3. "What do I know about the Gilded Eel?" One call, by name.
    m.turn = 3;
    let v = m.call("scene", json!({"about": "The Gilded Eel"}));
    let e = &v["entities"][0];
    assert_eq!(e["id"], eel);
    assert_eq!(e["fields"]["kind"], "Inn");
    assert_eq!(names(&group(e, "links", "within")["to"]), ["Hollowmere"]);
    assert_eq!(names(&group(e, "linked_from", "lives_in")["from"]), ["Brannoc Reed"]);
    assert_eq!(timeline(&v).iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), ["The Founding Feast", "The Ferrymen's Moot"]);
    assert_eq!(v["undated"][0]["what"], "A Quiet Bargain");
    assert_eq!(v["complete"], true);
    findings.push((3, "\"A Quiet Bargain\" (dated \"some night after rain\") is under `undated`, outside the timeline: a player reading only `timeline` misses an event at the inn. `complete` is true, since nothing was cut".into()));

    // 4. "That ruined tower: what happened there?"
    m.turn = 4;
    let v = m.call("find", json!({"name": "that ruined tower"}));
    assert_eq!(v["status"], "candidates");
    assert_eq!(v["candidates"][0]["name"], "Cael Tower");
    let tower = v["candidates"][0]["id"].as_str().unwrap().to_string();
    let v = m.call("scene", json!({"about": [tower]}));
    assert_eq!(timeline(&v).iter().map(|t| t.1.as_str()).collect::<Vec<_>>(), ["The Long Watch", "The Burning of Cael Tower"]);
    assert_eq!(names(&group(&v["entities"][0], "linked_from", "lives_in")["from"]), ["Brannoc Vale"]);

    // 5. "What happened to Brannoc Vale before 811?"
    m.turn = 5;
    let v = m.call("scene", json!({"about": [vale], "before": "0811"}));
    let events: Vec<&str> = v["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["model"] == "Event")
        .map(|e| e["what"].as_str().unwrap())
        .collect();
    assert_eq!(events, ["Skirmish at Marrow Ford"]);
    assert_eq!(v["window"]["straddling"][0]["what"], "The Long Watch");
    findings.push((5, "\"before 0811\" leaves The Long Watch (0810/.., no end) out of the timeline: it began before 811 but is not WHOLLY before it, exactly as `query` reads it. The pack names it under `window.straddling`; `query` alone answers one event and says nothing of the other".into()));

    // 6. "What happened at the Eel in 812?"
    m.turn = 6;
    let v = m.call("scene", json!({"about": [eel], "in": "0812"}));
    assert_eq!(timeline(&v), pairs([("0812-03", "The Ferrymen's Moot")]));
    assert_eq!(v["window"]["outside"], 1);

    // 7. "Do fleeing enemies get a save? What does the Morale rule say?"
    m.turn = 7;
    let v = m.call("scene", json!({"about": "Morale"}));
    let e = &v["entities"][0];
    assert_eq!((&e["model"], &e["fields"]["category"]), (&json!("Rule"), &json!("Morale")));
    assert_eq!(e["fields"]["text"], MORALE_TEXT);
    assert_eq!(v["complete"], true);

    // 8. "Who is 'Old Bran'?" An epithet.
    m.turn = 8;
    let v = m.call("find", json!({"name": "Old Bran"}));
    assert_eq!(v["status"], "unique");
    assert_eq!(
        (&v["candidates"][0]["name"], &v["candidates"][0]["match"]),
        (&json!("Brannoc Reed"), &json!("alias"))
    );

    // 9. "Is there a rule about crossing a ford?"
    m.turn = 9;
    let v = m.call("find", json!({"name": "ford crossing", "model": {"guess": "rule"}}));
    assert_eq!(names(&v["candidates"]), ["Travel by Water"]);
    let rule_id = v["candidates"][0]["id"].as_str().unwrap().to_string();
    let v = m.call("scene", json!({"about": [rule_id]}));
    assert!(v["entities"][0]["fields"]["text"].as_str().unwrap().contains("STR save"));
    findings.push((9, "without `model`, \"ford crossing\" ranks the place Marrow Ford and the event Skirmish at Marrow Ford above the rule that answers the question (the rule matches in its text only). The player has to say it wants a rule".into()));

    // 10. "Tell me about Ysolde and the Ferrymen", in a small context.
    m.turn = 10;
    let v = m.call("scene", json!({"about": ["Ysolde Marr", "The Ferrymen"], "hops": 2, "budget": 1500}));
    assert_eq!(names(&v["entities"]), ["Ysolde Marr", "The Ferrymen"]);
    assert!(v["budget"]["used"].as_u64().unwrap() <= 1500);
    assert_eq!(v["complete"], false);
    assert!(v["truncated"]["nearby"].as_u64().unwrap() > 0 && v["truncated"]["timeline_oldest"].as_u64().unwrap() > 0);
    if v["entities"][0].get("fields").is_none() {
        findings.push((10, format!("at 1500 characters for two records and two hops the pack keeps both records and their link fields but drops ALL of Ysolde's own fields (`fields_omitted`: {}) and most link targets. Every cut is counted, but a pack this tight tells a player almost nothing about her", v["entities"][0]["fields_omitted"])));
    }

    // 11. "Who is Sable Wren?" Not in the player's tier.
    m.turn = 11;
    let v = m.call("find", json!({"name": "Sable Wren"}));
    assert_eq!(v["status"], "unmatched");
    assert!(v["next"].as_str().unwrap().contains("not proof"));

    // 12. A name misheard: "Branoc Reed".
    m.turn = 12;
    let v = m.call("find", json!({"name": "Branoc Reed"}));
    assert_eq!(v["status"], "candidates");
    assert_eq!(v["candidates"][0]["name"], "Brannoc Reed");
}

/// Three of the questions answered with the four older tools only, as a
/// player agent would have had to: `(turn, calls, bytes, ms)`.
fn baseline(s: &Session) -> Vec<(usize, usize, usize, f64)> {
    let mut out = Vec::new();
    let ask = |tool: &str, args: Value, n: &mut (usize, usize, f64)| -> Value {
        let started = Instant::now();
        let v = ok(s, tool, args);
        n.1 += v.to_string().len();
        n.2 += started.elapsed().as_secs_f64() * 1e3;
        n.0 += 1;
        v
    };
    let ids = |v: &Value| -> Vec<String> {
        v["results"].as_array().into_iter().flatten().map(|r| r["id"].as_str().unwrap().to_string()).collect()
    };
    // Turn 1: who is Brannoc (Reed): the person, his events and their dates, his group's.
    let mut n = (0usize, 0usize, 0f64);
    let v = ask("query", json!({"model": {"guess": "person"}, "text": "Brannoc"}), &mut n);
    assert_eq!(v["count"], 2);
    let v = ask("get", json!({"id": person(1)}), &mut n);
    assert_eq!(v["record"]["role_group"][0]["role"], "Innkeeper");
    let v = ask(
        "query",
        json!({"model": {"guess": "event"}, "where": {"has_link": {"path": {"guess": "participants"}, "target": person(1)}}}),
        &mut n,
    );
    let events = ids(&v);
    assert_eq!(events.len(), 3);
    for e in &events {
        ask("get", json!({"id": e, "fields": ["when"]}), &mut n);
    }
    ask("get", json!({"id": world::group(1), "fields": ["founded"]}), &mut n);
    out.push((1, n.0, n.1, n.2));
    // Turn 3: the Gilded Eel: the place, who lives there, what happened there and when.
    let mut n = (0usize, 0usize, 0f64);
    let v = ask("query", json!({"model": {"guess": "place"}, "text": "Gilded Eel"}), &mut n);
    assert_eq!(ids(&v), [place(2)]);
    ask("get", json!({"id": place(2)}), &mut n);
    let v = ask(
        "query",
        json!({"model": {"guess": "person"}, "where": {"has_link": {"path": {"guess": "lives in"}, "target": place(2)}}}),
        &mut n,
    );
    assert_eq!(ids(&v), [person(1)]);
    let v = ask(
        "query",
        json!({"model": {"guess": "event"}, "where": {"has_link": {"path": {"guess": "took place at"}, "target": place(2)}}}),
        &mut n,
    );
    let events = ids(&v);
    assert_eq!(events.len(), 3);
    for e in &events {
        ask("get", json!({"id": e, "fields": ["when"]}), &mut n);
    }
    out.push((3, n.0, n.1, n.2));
    // Turn 5: Brannoc Vale before 811 (his id already known).
    let mut n = (0usize, 0usize, 0f64);
    let v = ask(
        "query",
        json!({"model": "event", "where": {"all": [{"before": {"path": "when", "value": "0811"}}, {"has_link": {"path": "participants", "target": person(2)}}]}}),
        &mut n,
    );
    assert_eq!(ids(&v), [event(3)]);
    ask("get", json!({"id": event(3), "fields": ["when"]}), &mut n);
    out.push((5, n.0, n.1, n.2));
    out
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (p * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

/// Twelve turns against the player's server (the full head under the player
/// tier). Asserts the answers, that no turn needs more than two calls, and
/// that no answer holds anything the tier withholds; measures the rest.
#[test]
fn a_scripted_game_scene_takes_at_most_two_calls_a_turn() {
    let s = stacked();
    let mut findings = Findings::new();
    // Cold: the first pass loads the vocabulary, the field scopes and labels.
    let mut cold = Meter { s: &s, turn: 0, made: Vec::new() };
    play(&mut cold, &mut findings);
    let mut warm = Meter { s: &s, turn: 0, made: Vec::new() };
    let mut again = Findings::new();
    for _ in 0..5 {
        play(&mut warm, &mut again);
    }
    let turns = 12usize;
    let per_turn: Vec<usize> = (1..=turns).map(|t| cold.made.iter().filter(|c| c.turn == t).count()).collect();
    assert_eq!(per_turn, [2, 1, 1, 2, 1, 1, 1, 1, 2, 1, 1, 1]);
    let calls = cold.made.len();
    assert_eq!(calls, 15);
    // The answers are the same every pass: the bytes are a property of the
    // head and the script, not of the run.
    let bytes: Vec<usize> = cold.made.iter().map(|c| c.bytes).collect();
    for pass in warm.made.chunks(calls) {
        assert_eq!(pass.iter().map(|c| c.bytes).collect::<Vec<_>>(), bytes);
    }
    baseline(&s);
    let base = baseline(&s);
    assert_eq!(base.iter().map(|b| (b.0, b.1)).collect::<Vec<_>>(), [(1, 7), (3, 7), (5, 2)]);

    let Ok(path) = std::env::var("RM_SCENE_REPORT") else { return };
    let stats = |made: &[Made]| {
        let mut ms: Vec<f64> = made.iter().map(|c| c.ms).collect();
        ms.sort_by(f64::total_cmp);
        (percentile(&ms, 0.5), percentile(&ms, 0.95), ms.last().copied().unwrap_or(0.0))
    };
    let (c50, c95, cmax) = stats(&cold.made);
    let (w50, w95, wmax) = stats(&warm.made);
    let total: usize = bytes.iter().sum();
    let content: usize = cold.made.iter().map(|c| c.content_bytes).sum();
    let mut md = String::new();
    md.push_str("# MCP scripted game scene: results\n\n");
    md.push_str("Written by `crates/ros-madair-mcp/tests/scene.rs`\n(`a_scripted_game_scene_takes_at_most_two_calls_a_turn`) with `RM_SCENE_REPORT` set; see the README\nbeside this file. The head is the 21-record fixture world of `tests/support/scene_world.rs`, opened\nas a stack: the full head under the player tier. Calls are in process (no stdio). Counts and bytes\nare deterministic; latencies are of one run on one machine.\n\n");
    md.push_str(&format!(
        "| | |\n|---|---|\n| turns | {turns} |\n| tool calls | {calls} |\n| calls per turn | {:.2} (max {}) |\n",
        calls as f64 / turns as f64,
        per_turn.iter().max().unwrap()
    ));
    md.push_str(&format!(
        "| bytes returned, total | {total} |\n| bytes per turn | {:.0} |\n| bytes per turn without the `source` and `semantic` blocks | {:.0} |\n",
        total as f64 / turns as f64,
        content as f64 / turns as f64
    ));
    md.push_str(&format!(
        "| latency per call, first pass (cold session; n = {}) | p50 {c50:.1} ms, p95 {c95:.1} ms, max {cmax:.1} ms |\n",
        cold.made.len()
    ));
    md.push_str(&format!(
        "| latency per call, passes 2 to 6 (n = {}) | p50 {w50:.1} ms, p95 {w95:.1} ms, max {wmax:.1} ms |\n\n",
        warm.made.len()
    ));
    md.push_str("## Per turn\n\n| turn | calls | tools | bytes | first pass ms | later passes ms (median) |\n|---|---|---|---|---|---|\n");
    for t in 1..=turns {
        let mine: Vec<&Made> = cold.made.iter().filter(|c| c.turn == t).collect();
        let mut later: Vec<f64> = warm
            .made
            .chunks(calls)
            .map(|pass| pass.iter().filter(|c| c.turn == t).map(|c| c.ms).sum::<f64>())
            .collect();
        later.sort_by(f64::total_cmp);
        md.push_str(&format!(
            "| {t} | {} | {} | {} | {:.1} | {:.1} |\n",
            mine.len(),
            mine.iter().map(|c| c.tool).collect::<Vec<_>>().join(", "),
            mine.iter().map(|c| c.bytes).sum::<usize>(),
            mine.iter().map(|c| c.ms).sum::<f64>(),
            later[later.len() / 2],
        ));
    }
    md.push_str("\n## Against the four older tools\n\nThe same question answered with `query` and `get` only (scripted for three of the twelve turns;\n`overview` and any `browse` to learn the field names are NOT counted, and the ids a turn starts\nfrom are taken as known). Times are of a warm session on both sides (the second run of the old\nscript; the median later pass of the new one).\n\n| turn | calls before | bytes before | ms before | calls now | bytes now | ms now |\n|---|---|---|---|---|---|---|\n");
    for (t, n, b, ms) in &base {
        let mine: Vec<&Made> = cold.made.iter().filter(|c| c.turn == *t).collect();
        let mut later: Vec<f64> = warm
            .made
            .chunks(calls)
            .map(|pass| pass.iter().filter(|c| c.turn == *t).map(|c| c.ms).sum::<f64>())
            .collect();
        later.sort_by(f64::total_cmp);
        md.push_str(&format!(
            "| {t} | {n} | {b} | {ms:.1} | {} | {} | {:.1} |\n",
            mine.len(),
            mine.iter().map(|c| c.bytes).sum::<usize>(),
            later[later.len() / 2]
        ));
    }
    md.push_str("\n## What a player would be misled by\n\nFound while replaying; each is asserted or detected by the test.\n\n");
    for (t, what) in &findings {
        md.push_str(&format!("- **Turn {t}.** {what}.\n"));
    }
    std::fs::write(&path, md).unwrap_or_else(|e| panic!("writing {path}: {e}"));
}
