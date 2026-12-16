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

use crate::fixture;
use crate::scene_world as world;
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
        .map(|a| {
            a.iter()
                .map(|c| c["name"].as_str().unwrap_or("").to_string())
                .collect()
        })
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
                .map(|e| {
                    (
                        e["date"].as_str().unwrap().to_string(),
                        e["what"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn pairs<const N: usize>(list: [(&str, &str); N]) -> Vec<(String, String)> {
    list.iter()
        .map(|(d, w)| (d.to_string(), w.to_string()))
        .collect()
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
    assert_eq!(
        names(&v["candidates"]),
        ["Brannoc Reed", "Brannoc Vale"],
        "{v}"
    );
    assert!(
        v["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["match"] == "name" && c.get("exact").is_none()),
        "{v}"
    );
    assert!(
        v["next"].as_str().unwrap().contains("nothing was chosen"),
        "{v}"
    );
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
    assert_eq!(
        (&v["status"], &v["candidates"][0]["id"]),
        (&json!("unique"), &json!(place(1))),
        "{v}"
    );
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
    assert_eq!(
        v["unresolved"][0]["candidates"][0]["name"], "Brannoc Reed",
        "{v}"
    );
}

#[test]
fn an_alias_finds_the_record_and_says_which_text_matched() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "Old Bran"}));
    assert_eq!(v["status"], "unique", "{v}");
    let c = &v["candidates"][0];
    assert_eq!(
        (&c["id"], &c["match"], &c["matched"], &c["exact"]),
        (
            &json!(person(1)),
            &json!("alias"),
            &json!("Old Bran"),
            &json!(true)
        ),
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
    assert_eq!(
        names(&v["candidates"]),
        ["Brannoc Reed", "Dunmor Hale"],
        "{v}"
    );
    for c in v["candidates"].as_array().unwrap() {
        assert_eq!(
            (&c["match"], &c["matched"], &c["field"]),
            (
                &json!("concept"),
                &json!("Innkeeper"),
                &json!("Person.role")
            ),
            "{v}"
        );
    }
    // An alternative label of the term works the same way.
    let v = ok(&s, "find", json!({"name": "the taverner"}));
    assert_eq!(
        names(&v["candidates"]),
        ["Brannoc Reed", "Dunmor Hale"],
        "{v}"
    );
    // Restricted to a model that has no such record: nothing, and it says so.
    let v = ok(
        &s,
        "find",
        json!({"name": "the innkeeper", "model": {"guess": "rule"}}),
    );
    assert_eq!(v["status"], "unmatched", "{v}");
    assert!(v["next"].as_str().unwrap().contains("not proof"), "{v}");
}

/// A context record orders the candidates and settles nothing.
#[test]
fn near_puts_the_candidates_linked_to_a_record_first_and_never_makes_one_unique() {
    let s = gm();
    // Two innkeepers; Dunmor Hale lives at Marrow Ford, Brannoc Reed at the Eel.
    let v = ok(
        &s,
        "find",
        json!({"name": "the innkeeper", "near": place(4)}),
    );
    assert_eq!(
        names(&v["candidates"]),
        ["Dunmor Hale", "Brannoc Reed"],
        "{v}"
    );
    assert_eq!(v["candidates"][0]["near"], true, "{v}");
    assert!(v["candidates"][1].get("near").is_none(), "{v}");
    assert_eq!(
        v["status"], "candidates",
        "one near candidate is still a candidate: {v}"
    );
    assert_eq!(
        (&v["near"]["name"], &v["near"]["linked_candidates"]),
        (&json!("Marrow Ford"), &json!(1)),
        "{v}"
    );
    // By name, and from the other end of the link.
    let v = ok(
        &s,
        "find",
        json!({"name": "the innkeeper", "near": "The Gilded Eel"}),
    );
    assert_eq!(
        names(&v["candidates"]),
        ["Brannoc Reed", "Dunmor Hale"],
        "{v}"
    );
    // It does not outrank a name that is the guess word for word.
    let v = ok(&s, "find", json!({"name": "Brannoc", "near": place(3)}));
    assert_eq!(
        names(&v["candidates"]),
        ["Brannoc Vale", "Brannoc Reed"],
        "{v}"
    );
    assert_eq!(v["status"], "candidates", "{v}");
    let v = ok(
        &s,
        "find",
        json!({"name": "Brannoc Reed", "near": place(3)}),
    );
    assert_eq!(
        (&v["status"], &v["candidates"][0]["name"]),
        (&json!("unique"), &json!("Brannoc Reed")),
        "{v}"
    );
    // A context that is not one readable record is said, not guessed at.
    let v = ok(
        &s,
        "find",
        json!({"name": "the innkeeper", "near": "Brannoc"}),
    );
    assert!(
        v["near"]["ignored"]
            .as_str()
            .unwrap()
            .contains("candidates"),
        "{v}"
    );
    assert_eq!(
        names(&v["candidates"]),
        ["Brannoc Reed", "Dunmor Hale"],
        "{v}"
    );
}

#[test]
fn a_description_ranks_the_record_found_in_most_ways_first() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "that ruined tower"}));
    assert_eq!(v["status"], "candidates", "{v}");
    let first = &v["candidates"][0];
    assert_eq!(first["id"], place(3), "{v}");
    assert_eq!(first["match"], "concept", "{v}");
    assert_eq!(
        first["description"], "A ruined tower above the ford.",
        "{v}"
    );
    assert_eq!(
        first["also"],
        json!(["name-part", "description", "text"]),
        "{v}"
    );
    // The other tower is a candidate too (it carries the term), and so is the
    // event whose name shares a word: neither is hidden, neither leads.
    assert_eq!(candidate(&v, "Greywatch")["match"], "concept", "{v}");
    assert_eq!(
        candidate(&v, "The Burning of Cael Tower")["match"],
        "name-part",
        "{v}"
    );
}

#[test]
fn text_in_any_field_finds_a_record_and_a_model_narrows_it() {
    let s = gm();
    let v = ok(&s, "find", json!({"name": "ford crossing"}));
    assert_eq!(candidate(&v, "Travel by Water")["match"], "text", "{v}");
    // Without a model the place leads (found three ways); with one, the rule.
    assert_eq!(v["candidates"][0]["name"], "Marrow Ford", "{v}");
    let v = ok(
        &s,
        "find",
        json!({"name": "ford crossing", "model": {"guess": "rule"}}),
    );
    assert_eq!(names(&v["candidates"]), ["Travel by Water"], "{v}");
    assert_eq!(
        v["status"], "candidates",
        "a text hit is never the answer: {v}"
    );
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
    assert_eq!(
        v["candidates"][0]["also"],
        json!(["concept: Morale (Rule.category)"]),
        "{v}"
    );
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
    assert!(call(&s, "find", json!({"name": ""}))
        .unwrap_err()
        .contains("empty"));
    assert!(call(&s, "find", json!({"nom": "x"}))
        .unwrap_err()
        .contains("bad arguments"));
    // No text index: names are scanned, and the answer says what was not searched.
    let (head, graphs) = fixture::plain().clone();
    let plain = open(&[&head], &graphs);
    let v = ok(&plain, "find", json!({"name": "gate lodge"}));
    assert_eq!(v["status"], "unique", "{v}");
    assert_eq!(v["candidates"][0]["id"], fixture::building(2), "{v}");
    assert!(
        v["notes"][0].as_str().unwrap().contains("no text index"),
        "{v}"
    );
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
                for word in t
                    .to_lowercase()
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| w.len() > 2)
                {
                    let axis = ROWS
                        .iter()
                        .position(|row| row.contains(&word))
                        .unwrap_or_else(|| {
                            ROWS.len()
                                + word.bytes().map(|b| b as usize).sum::<usize>()
                                    % (DIM - ROWS.len())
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
    /// Words on one axis are at 1.0 (0.97 with an article beside them); two
    /// unknown words that happen to hash to one spare axis are not a match.
    fn floors(&self) -> Option<(f32, f32)> {
        Some((0.9, 0.9))
    }
}

fn thesaurus() -> Thesaurus {
    Thesaurus {
        space: TermVectorSpace::new("thesaurus-scene", DIM),
    }
}

fn vector_head() -> &'static (std::path::PathBuf, std::path::PathBuf) {
    static HEAD: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    HEAD.get_or_init(|| {
        let head = fixture::emit_docs_text(
            "world-vec",
            graphs(),
            resources(),
            None,
            Some(vocabulary()),
            Some("*"),
            true,
        );
        let input = head.1.parent().unwrap().to_path_buf();
        let (stats, _) = add_term_vectors(&head.0, Some(&input), &thesaurus()).unwrap();
        assert!(stats.unwrap().labels > 10);
        head
    })
}

#[test]
fn a_term_reached_by_meaning_is_listed_apart_and_never_makes_a_name_a_match() {
    let (head, graphs) = vector_head().clone();
    // No model: "barkeep" is the label of nothing and the name of no one.
    let lexical = open(&[&head], &graphs);
    let v = ok(&lexical, "find", json!({"name": "the barkeep"}));
    assert_eq!(v["status"], "unmatched", "{v}");
    assert!(v.get("related_by_meaning").is_none(), "{v}");
    // With the model its vector is Innkeeper's. No record is NAMED that, so
    // the answer is still that nothing matches; the two innkeepers are listed
    // apart, as records of a related kind, each saying which term.
    let mut s = open(&[&head], &graphs);
    assert!(s.enable_vectors(Box::new(thesaurus())).unwrap());
    let v = ok(&s, "find", json!({"name": "the barkeep"}));
    assert_eq!(v["status"], "unmatched", "{v}");
    assert!(v["candidates"].as_array().unwrap().is_empty(), "{v}");
    let related = &v["related_by_meaning"];
    assert!(
        related["note"]
            .as_str()
            .unwrap()
            .starts_with("NOT matches for the name"),
        "{v}"
    );
    assert_eq!(
        names(&related["records"]),
        ["Brannoc Reed", "Dunmor Hale"],
        "{v}"
    );
    for c in related["records"].as_array().unwrap() {
        assert_eq!(
            (&c["match"], &c["matched"]),
            (&json!("concept-vector"), &json!("Innkeeper")),
            "{v}"
        );
    }
    assert!(
        v["next"].as_str().unwrap().contains("related KIND only"),
        "{v}"
    );
    // `scene` packs nothing for it either, and says the same.
    let v = ok(&s, "scene", json!({"about": "the barkeep"}));
    assert!(v["entities"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(v["unresolved"][0]["status"], "unmatched", "{v}");
    assert!(v["unresolved"][0].get("candidates").is_none(), "{v}");
    assert_eq!(
        v["unresolved"][0]["related_by_meaning"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{v}"
    );
    // A name that is near no term and spells nothing: nothing at all. And a
    // name that IS a record's gains no unrelated record through a term that
    // is merely the nearest (under the floor, nothing is near).
    let v = ok(&s, "find", json!({"name": "Orla Venn"}));
    assert_eq!(v["status"], "unmatched", "{v}");
    assert!(
        v["candidates"].as_array().unwrap().is_empty() && v.get("related_by_meaning").is_none(),
        "{v}"
    );
    let v = ok(&s, "find", json!({"name": "Sable Wren"}));
    assert_eq!(v["status"], "unique", "{v}");
    assert!(v.get("related_by_meaning").is_none(), "{v}");
    // A vector neither grants nor takes away what spelling settles: the exact
    // name is unique with the channel on, and a record reached by meaning is
    // never among the candidates.
    let v = ok(&s, "find", json!({"name": "Brannoc Reed"}));
    assert_eq!(v["status"], "unique", "{v}");
    let v = ok(&s, "find", json!({"name": "spire"}));
    assert_eq!(v["status"], "unmatched", "{v}");
    assert_eq!(
        names(&v["related_by_meaning"]["records"]),
        ["Cael Tower", "Greywatch"],
        "{v}"
    );
    let v = ok(&s, "find", json!({"name": "Greywatch spire"}));
    let list = v["candidates"].as_array().unwrap();
    assert_eq!(list[0]["name"], "Greywatch", "{v}");
    assert!(list.iter().all(|c| c["match"] != "concept-vector"), "{v}");
    assert!(
        names(&v["related_by_meaning"]["records"]).contains(&"Cael Tower".to_string()),
        "{v}"
    );
}

// ----------------------------------------------------------------- scene

#[test]
fn a_scene_holds_fields_links_both_ways_and_the_dated_entries_in_order() {
    let s = gm();
    let v = ok(&s, "scene", json!({"about": "The Gilded Eel"}));
    // Nothing was cut, but one dated value could not be placed in order, and
    // the answer says so where a caller checks first.
    assert_eq!(
        (&v["complete"], &v["undated_count"]),
        (&json!(false), &json!(1)),
        "{v}"
    );
    assert!(
        v.get("truncated").is_none() && v.get("unresolved").is_none(),
        "{v}"
    );
    let whole = ok(&s, "scene", json!({"about": "Hollowmere"}));
    assert_eq!(whole["complete"], true, "{whole}");
    assert!(whole.get("undated_count").is_none(), "{whole}");
    let e = &v["entities"][0];
    assert_eq!(
        (&e["id"], &e["name"], &e["model"]),
        (&json!(place(2)), &json!("The Gilded Eel"), &json!("Place")),
        "{v}"
    );
    assert_eq!(
        e["found_by"],
        json!({"name": "The Gilded Eel", "match": "name"}),
        "{v}"
    );
    assert_eq!(
        e["description"], "An inn by the water, known for its eel pie.",
        "{v}"
    );
    // Its own values, the display name not repeated.
    assert_eq!(e["fields"], json!({"kind": "Inn"}), "{v}");
    // What it points at, with the predicate and the target's name and model.
    let within = group(e, "links", "within");
    assert_eq!(within["property"], "P89_falls_within", "{v}");
    assert_eq!(
        within["to"],
        json!([{"id": place(1), "name": "Hollowmere", "model": "Place"}]),
        "{v}"
    );
    // What points at it, by the other model's field.
    let lives = group(e, "linked_from", "lives_in");
    assert_eq!(
        (&lives["model"], &lives["property"]),
        (
            &json!("Person"),
            &json!("P74_has_current_or_former_residence")
        ),
        "{v}"
    );
    assert_eq!(names(&lives["from"]), ["Brannoc Reed"], "{v}");
    assert_eq!(
        names(&group(e, "linked_from", "took_place_at")["from"]),
        [
            "The Ferrymen's Moot",
            "The Founding Feast",
            "A Quiet Bargain"
        ],
        "{v}"
    );
    // The dated entries around it, oldest first; each says how it is tied in.
    assert_eq!(
        timeline(&v),
        pairs([
            ("0795/0796", "The Founding Feast"),
            ("0812-03", "The Ferrymen's Moot")
        ]),
        "{v}"
    );
    assert_eq!(
        v["timeline"][0]["link"],
        json!(["this —took_place_at→ The Gilded Eel"]),
        "{v}"
    );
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
    assert_eq!(
        names(&group(e, "links", "lives_in")["to"]),
        ["The Gilded Eel"],
        "{v}"
    );
    assert_eq!(
        names(&group(e, "links", "member_of")["to"]),
        ["The Ferrymen"],
        "{v}"
    );
    assert_eq!(
        names(&group(e, "links", "handler")["to"]),
        ["Sable Wren"],
        "the GM's head names it: {v}"
    );
    assert_eq!(
        names(&group(e, "linked_from", "watches")["from"]),
        ["Sable Wren"],
        "{v}"
    );
    assert_eq!(
        timeline(&v),
        pairs([
            ("0771", "Brannoc Reed"),
            ("0795/0796", "The Founding Feast"),
            ("0812-03", "The Ferrymen's Moot")
        ]),
        "{v}"
    );
    // His own birth carries no link; an event says how it is tied to him.
    assert!(v["timeline"][0].get("link").is_none(), "{v}");
    assert_eq!(
        v["timeline"][1]["link"],
        json!(["this —participants→ Brannoc Reed"]),
        "{v}"
    );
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
        let mut ids: Vec<String> = v["results"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect();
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
    assert_eq!(
        in_window("after", "0809"),
        [event(1), event(6)],
        "an open end still begins after 809"
    );
    assert_eq!(
        in_window("before", "0812"),
        [event(1), event(3)],
        "and is never wholly before anything"
    );
    assert_eq!(
        in_window("in", "0850"),
        [event(6)],
        "an open end overlaps every later date"
    );
    // What happened before 0811? One event wholly before; the watch that began
    // in 0810 and has no end is not in the timeline, and is named.
    let v = ok(&s, "scene", json!({"about": [person(2)], "before": "0811"}));
    assert_eq!(
        timeline(&v),
        pairs([
            ("0790~", "Brannoc Vale"),
            ("0809", "Skirmish at Marrow Ford")
        ]),
        "{v}"
    );
    assert_eq!(v["window"]["before"], "0811", "{v}");
    assert_eq!(v["window"]["outside"], 2, "{v}");
    assert_eq!(
        v["window"]["straddling"],
        json!([{"date": "0810/..", "what": "The Long Watch", "id": event(6)}]),
        "{v}"
    );
    // A window value that is not a date is refused, as `query` refuses it.
    let e = call(
        &s,
        "scene",
        json!({"about": [person(2)], "before": "last winter"}),
    )
    .unwrap_err();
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
    assert_eq!(
        names(&v["entities"]),
        ["Ysolde Marr", "The Ferrymen"],
        "{v}"
    );
    // The two names that are not one record are questions, with what was found.
    let unresolved = v["unresolved"].as_array().unwrap();
    assert_eq!(unresolved[0]["about"], "Brannoc", "{v}");
    assert_eq!(unresolved[0]["status"], "candidates", "{v}");
    assert_eq!(
        names(&unresolved[0]["candidates"]),
        ["Brannoc Reed", "Brannoc Vale"],
        "{v}"
    );
    assert_eq!(
        unresolved[1],
        json!({"about": "nobody at all", "status": "unmatched"}),
        "{v}"
    );
    // A link between two packed records is on both, and not under `nearby`.
    assert_eq!(
        names(&group(&v["entities"][0], "links", "member_of")["to"]),
        ["The Ferrymen"],
        "{v}"
    );
    assert_eq!(
        names(&group(&v["entities"][1], "linked_from", "member_of")["from"]),
        ["Brannoc Reed", "Ysolde Marr"],
        "{v}"
    );
    let nearby = v["nearby"].as_array().unwrap();
    let near = |name: &str| {
        nearby
            .iter()
            .find(|n| n["name"] == name)
            .unwrap_or_else(|| panic!("no nearby {name} in {v}"))
    };
    assert!(
        nearby
            .iter()
            .all(|n| n["name"] != "Ysolde Marr" && n["name"] != "The Ferrymen"),
        "{v}"
    );
    // Marrow Ford: Ysolde lives there, the Ferrymen sit there; its own links
    // are names only, those back to the packed records left out.
    let ford = near("Marrow Ford");
    assert_eq!(ford["near"], json!(["Ysolde Marr", "The Ferrymen"]), "{v}");
    assert_eq!(
        group(ford, "linked_from", "lives_in")["from"],
        json!(["Dunmor Hale"]),
        "{v}"
    );
    assert_eq!(
        group(ford, "linked_from", "within")["from"],
        json!(["Cael Tower"]),
        "{v}"
    );
    assert_eq!(
        group(near("The Burning of Cael Tower"), "links", "participants")["to"],
        json!(["Brannoc Vale"]),
        "{v}"
    );
    assert_eq!(v["complete"], true, "{v}");
    // Bad arguments are refused in words.
    assert!(call(&s, "scene", json!({"about": []}))
        .unwrap_err()
        .contains("empty"));
    assert!(call(&s, "scene", json!({"about": "Morale", "hops": 3}))
        .unwrap_err()
        .contains("hops"));
}

/// The answer never exceeds its budget, and whatever it left out is counted.
#[test]
fn a_budget_bounds_the_answer_and_every_cut_is_counted() {
    let s = gm();
    let args = |budget: u32| json!({"about": [person(1), person(2), place(2)], "hops": 2, "budget": budget});
    let whole = ok(&s, "scene", args(24_000));
    // Nothing cut; not complete only for the one value that is not a date.
    assert_eq!(
        (&whole["complete"], &whole["undated_count"]),
        (&json!(false), &json!(1)),
        "{whole}"
    );
    assert!(whole.get("truncated").is_none(), "{whole}");
    let full_size = whole["budget"]["used"].as_u64().unwrap();
    let count = |v: &Value, key: &str| v[key].as_array().map_or(0, Vec::len) as u64;
    let targets = |v: &Value| -> u64 {
        v["entities"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|e| {
                ["links", "linked_from"]
                    .into_iter()
                    .flat_map(|k| e[k].as_array().into_iter().flatten())
            })
            .map(|g| {
                g["to"]
                    .as_array()
                    .or(g["from"].as_array())
                    .map_or(0, Vec::len) as u64
                    + g["more"].as_u64().unwrap_or(0)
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
        assert!(
            used <= budget as u64 || v["budget"].get("exceeded").is_some(),
            "{budget}: {v}"
        );
        assert_eq!(v["complete"], false, "{budget}: {v}");
        let t = &v["truncated"];
        // What is gone is counted, kind by kind.
        assert_eq!(
            t["nearby"].as_u64().unwrap_or(0),
            count(&whole, "nearby") - count(&v, "nearby"),
            "{budget}: {v}"
        );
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
            assert_eq!(
                targets(&v),
                targets(&whole),
                "{budget}: targets shown plus \"more\" is what there is: {v}"
            );
        }
        // The first record named is never dropped.
        assert_eq!(v["entities"][0]["id"], person(1), "{budget}");
    }
    // A budget below the floor is raised to it.
    let v = ok(&s, "scene", json!({"about": [person(1)], "budget": 10}));
    assert_eq!(v["budget"]["limit"], 600, "{v}");
}

/// More than eight records are not packed, and the ones left out are named.
/// A world with a repeated two-field group: an NPC's `ties`, each a kind and
/// whom it is with (the shape of the cairn-world head the blind test ran on).
///
/// | npc | name   | ties                                   | haunt  |
/// |-----|--------|----------------------------------------|--------|
/// | 1   | Marta  | Enemy of Hroth; Friend of Alder        | Alder  |
/// | 2   | Hroth  | Rival of Marta                         |        |
/// | 3   | Alder  |                                        |        |
/// | 4   | Crowd  | Kin of npc 5..=14 (ten ties)           |        |
fn ties_world() -> &'static (std::path::PathBuf, std::path::PathBuf) {
    static HEAD: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    HEAD.get_or_init(|| {
        let g = "c7000000-0000-4000-8000-0000000000a0";
        let id = |n: u8| format!("c7{n:02}0000-0000-4000-8000-00000000000b");
        let root_id = id(99);
        let node = |nid: String, group: String, name: &str, alias: &str, dt: &str, config: Value| {
            json!({"nodeid": nid, "nodegroup_id": group, "name": name, "alias": alias, "datatype": dt, "graph_id": g,
                   "istopnode": false, "is_collector": dt == "semantic", "isrequired": false, "issearchable": true,
                   "exportable": false, "sortorder": 0, "config": config})
        };
        let root = json!({"nodeid": root_id, "name": "NPC", "alias": "npc", "datatype": "semantic", "graph_id": g, "istopnode": true});
        let (ties, kind, with, haunt_g, haunt) = (id(1), id(2), id(3), id(4), id(5));
        let to_npc = json!({"graphs": [{"graphid": g}]});
        let nodes = vec![
            root.clone(),
            node(ties.clone(), ties.clone(), "Ties", "ties", "semantic", json!({})),
            node(kind.clone(), ties.clone(), "Tie Kind", "tie_kind", "string", json!({})),
            node(with.clone(), ties.clone(), "Tie With", "tie_with", "resource-instance-list", to_npc.clone()),
            node(haunt_g.clone(), haunt_g.clone(), "Haunt group", "haunt_group", "semantic", json!({})),
            node(haunt.clone(), haunt_g.clone(), "Haunts", "haunts", "resource-instance-list", to_npc),
        ];
        let edge = |n: usize, from: &str, to: &str| json!({"edgeid": format!("e{n}"), "domainnode_id": from, "rangenode_id": to, "graph_id": g});
        let edges = vec![edge(0, &root_id, &ties), edge(1, &ties, &kind), edge(2, &ties, &with), edge(3, &root_id, &haunt_g), edge(4, &haunt_g, &haunt)];
        let nodegroups = vec![
            json!({"nodegroupid": ties, "cardinality": "n", "parentnodegroup_id": null}),
            json!({"nodegroupid": haunt_g, "cardinality": "n", "parentnodegroup_id": null}),
        ];
        let graph = json!({"graph": [{"graphid": g, "name": "NPC", "root": root, "nodes": nodes, "nodegroups": nodegroups, "edges": edges}]});
        let text = |t: &str| json!({"en": {"value": t, "direction": "ltr"}});
        let npc = |n: u8, name: &str, tied: &[(&str, u8)], haunts: &[u8]| {
            let rid = tie_npc(n);
            let mut tiles: Vec<Value> = tied
                .iter()
                .enumerate()
                .map(|(i, (k, other))| {
                    json!({"tileid": format!("c8{n:02}{i:04}-0000-4000-8000-00000000000c"), "nodegroup_id": ties, "parenttile_id": null,
                           "resourceinstance_id": rid, "sortorder": i, "provisionaledits": null,
                           "data": {kind.clone(): text(k), with.clone(): fixture::link(&[tie_npc(*other)])}})
                })
                .collect();
            if !haunts.is_empty() {
                tiles.push(json!({"tileid": format!("c9{n:02}0000-0000-4000-8000-00000000000c"), "nodegroup_id": haunt_g, "parenttile_id": null,
                    "resourceinstance_id": rid, "sortorder": 0, "provisionaledits": null,
                    "data": {haunt.clone(): fixture::link(&haunts.iter().map(|h| tie_npc(*h)).collect::<Vec<_>>())}}));
            }
            json!({"resourceinstance": {"resourceinstanceid": rid, "graph_id": g, "name": name, "legacyid": null,
                    "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
                   "tiles": tiles})
        };
        let crowd: Vec<(&str, u8)> = (5..=14).map(|n| ("Kin", n)).collect();
        let mut rs = vec![
            npc(1, "Marta", &[("Enemy", 2), ("Friend", 3)], &[3]),
            npc(2, "Hroth", &[("Rival", 1)], &[]),
            npc(3, "Alder", &[], &[]),
            npc(4, "Crowd", &crowd, &[]),
        ];
        rs.extend((5..=14).map(|n| npc(n, &format!("Cousin {n}"), &[], &[])));
        fixture::emit_docs("ties", vec![(g, graph)], vec![("npc", rs)], None, None, false, true)
    })
}

fn tie_npc(n: u8) -> String {
    format!("c6000000-0000-4000-8000-0000000000{n:02}")
}

/// Blind cairn-world finding: `scene` returned a tie's kinds and its targets
/// as two separate lists, so which kind went with whom was a guess, and the
/// caller needed a `get` to find out. The values of one entry stay together.
#[test]
fn a_scene_keeps_the_values_of_one_entry_together() {
    let (head, graphs) = ties_world().clone();
    let s = open(&[&head], &graphs);
    let v = ok(&s, "scene", json!({"about": [tie_npc(1)]}));
    let e = &v["entities"][0];
    assert_eq!(
        e["groups"]["ties"],
        json!([
            {"tie_kind": "Enemy", "tie_with": {"id": tie_npc(2), "name": "Hroth", "model": "NPC"}},
            {"tie_kind": "Friend", "tie_with": {"id": tie_npc(3), "name": "Alder", "model": "NPC"}},
        ]),
        "{v}"
    );
    // Not also flattened: neither list is repeated apart from the other.
    assert!(
        e.get("fields").is_none_or(|f| f.get("tie_kind").is_none()),
        "{v}"
    );
    assert!(
        e["links"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["field"] != "tie_with"),
        "{v}"
    );
    // A one-field group is a plain link group as before, and what links TO
    // the record is unchanged (Hroth's tie points at Marta).
    assert_eq!(names(&group(e, "links", "haunts")["to"]), ["Alder"], "{v}");
    assert_eq!(
        names(&group(e, "linked_from", "tie_with")["from"]),
        ["Hroth"],
        "{v}"
    );
    assert_eq!(v["complete"], true, "{v}");
    // It agrees with what `get` says, entry for entry.
    let g = ok(&s, "get", json!({"id": tie_npc(1)}));
    let got: Vec<(Value, Value)> = g["record"]["ties"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["tie_kind"].clone(), t["tie_with"]["id"].clone()))
        .collect();
    let seen: Vec<(Value, Value)> = e["groups"]["ties"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["tie_kind"].clone(), t["tie_with"]["id"].clone()))
        .collect();
    assert_eq!(seen, got, "{g}");
    // A single entry is still an entry (the shape does not depend on the count).
    let v = ok(&s, "scene", json!({"about": [tie_npc(2)]}));
    assert_eq!(
        v["entities"][0]["groups"]["ties"],
        json!([{"tie_kind": "Rival", "tie_with": {"id": tie_npc(1), "name": "Marta", "model": "NPC"}}]),
        "{v}"
    );
    // More entries than are listed: counted, and the answer is not complete.
    let v = ok(&s, "scene", json!({"about": [tie_npc(4)], "budget": 24000}));
    let e = &v["entities"][0];
    assert_eq!(e["groups"]["ties"].as_array().unwrap().len(), 8, "{v}");
    assert_eq!(e["groups_more"]["ties"], 2, "{v}");
    assert_eq!(v["complete"], false, "{v}");
    // Under budget pressure whole entries go, never half of one, and are counted.
    let v = ok(&s, "scene", json!({"about": [tie_npc(4)], "budget": 700}));
    let e = &v["entities"][0];
    let kept = e["groups"]["ties"].as_array().map_or(0, Vec::len);
    assert!(kept < 8, "{v}");
    assert!(
        e["groups"]["ties"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|t| t["tie_kind"] == "Kin" && t["tie_with"]["id"].is_string()),
        "{v}"
    );
    assert_eq!(
        e["groups_more"]["ties"].as_u64().unwrap() as usize,
        10 - kept,
        "{v}"
    );
    assert_eq!(
        v["truncated"]["group_entries"].as_u64().unwrap() as usize,
        8 - kept,
        "{v}"
    );
    assert_eq!(v["complete"], false, "{v}");
    assert!(
        v["budget"]["used"].as_u64().unwrap() <= 700 || v["budget"].get("exceeded").is_some(),
        "{v}"
    );
}

#[test]
fn records_beyond_the_cap_are_named_not_dropped_silently() {
    let s = gm();
    // Eleven `about` entries, ten of them distinct records.
    let mut about: Vec<String> = (1..=5).map(person).collect();
    about.extend((1..=5).map(place));
    about.push(person(1));
    let v = ok(&s, "scene", json!({"about": about, "budget": 24000}));
    assert_eq!(v["entities"].as_array().unwrap().len(), 8, "{v}");
    assert_eq!(
        v["truncated"]["about_not_packed"],
        json!([place(4), place(5)]),
        "{v}"
    );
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
    for u in said
        .get_mut("unresolved")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        u.as_object_mut().unwrap().remove("about");
    }
    let text = said.to_string().to_lowercase();
    for token in WITHHELD {
        assert!(
            !text.contains(token),
            "{tag}: the answer holds '{token}': {v}"
        );
    }
    // …nor the excluded model's record ids: a kept link into the model is cut.
    assert!(
        !text.contains(&informant(1)),
        "{tag}: the answer holds an excluded record's id: {v}"
    );
}

/// Every file under `dir`, recursively.
fn files_under(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_under(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// The files of a head that hold `token`: in their raw bytes, or (Parquet) in
/// a decoded row cast to text — the stores are compressed, so a stored string
/// need not be in the raw bytes.
fn files_holding(head: &std::path::Path, token: &str) -> Vec<String> {
    let mut files = Vec::new();
    files_under(head, &mut files);
    files.sort();
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let mut hits = Vec::new();
    for f in files {
        let name = f.strip_prefix(head).unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&f).unwrap();
        let raw = bytes.windows(token.len()).any(|w| w == token.as_bytes());
        let decoded = name.ends_with(".parquet")
            && conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM read_parquet('{}') t WHERE contains(CAST(t AS VARCHAR), '{token}')",
                        f.display()
                    ),
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
                > 0;
        if raw || decoded {
            hits.push(name);
        }
    }
    hits
}

/// The player head's FILES hold nothing of the excluded model's record: not
/// its names or text, and — since the link cut — not its id either, which the
/// kept `handler` field used to carry (tile, edge and reverse-edge rows). The
/// excluded MODEL's id is named in `manifest.tier`, by design, and nowhere
/// else. The full head is the positive control.
#[test]
fn the_player_head_holds_no_id_of_an_excluded_record() {
    let (full, _) = full().clone();
    let (player, _) = player().clone();
    for token in [informant(1).as_str(), "Sable Wren", "pedlar"] {
        assert!(
            !files_holding(&full, token).is_empty(),
            "control: {token} is in the full head"
        );
        assert_eq!(
            files_holding(&player, token),
            Vec::<String>::new(),
            "{token}"
        );
    }
    assert_eq!(files_holding(&player, G_INFORMANT), ["manifest.json"]);
    let m: Value =
        serde_json::from_slice(&std::fs::read(player.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["tier"]["links_cut"], true);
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
    assert_eq!(
        held.get(&informant(1)).map(String::as_str),
        Some("Sable Wren")
    );
    for (tag, s) in [("stack", st), ("tier", tier_only())] {
        let denied =
            format!("denied: model '{G_INFORMANT}' is out of scope for this tier (excluded model)");
        // By name, by word, by the text of the excluded field, by its cover.
        for name in [
            "Sable Wren",
            "Sable",
            "wren",
            "saltpetre",
            "smuggles",
            "pedlar",
            "a pedlar who is not one",
        ] {
            let v = ok(&s, "find", json!({"name": name}));
            assert_eq!(v["status"], "unmatched", "{tag} {name}: {v}");
            assert!(
                v["candidates"].as_array().unwrap().is_empty(),
                "{tag} {name}: {v}"
            );
            let v = ok(&s, "scene", json!({"about": name}));
            assert!(
                v["entities"].as_array().unwrap().is_empty(),
                "{tag} {name}: {v}"
            );
            assert_eq!(
                v["unresolved"][0]["status"], "unmatched",
                "{tag} {name}: {v}"
            );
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
        // The record that links to it: the kept `handler` field has no such
        // value (the link is cut: absent from the tier's own files, and not
        // read out of the full head under it), so nothing is left out and
        // nothing is marked unreadable; the excluded record's own link back is
        // not listed; the excluded field is not among the fields.
        for args in [
            json!({"about": [person(1)]}),
            json!({"about": "Brannoc Reed", "hops": 2, "budget": 24000}),
            json!({"about": ["Old Bran", place(2)], "hops": 2}),
        ] {
            let v = ok(&s, "scene", args.clone());
            assert_withholds(tag, &v);
            let e = &v["entities"][0];
            assert_eq!(e["id"], person(1), "{tag} {args}: {v}");
            assert!(
                e["links"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|g| g["field"] != "handler"),
                "{tag}: {v}"
            );
            assert!(
                e["linked_from"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|g| g["field"] != "watches"),
                "{tag}: {v}"
            );
            assert!(e["fields"].get("secret_notes").is_none(), "{tag}: {v}");
            assert!(v.get("unreadable_links").is_none(), "{tag}: {v}");
            assert!(
                v["nearby"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .all(|n| n["id"] != informant(1)),
                "{tag}: {v}"
            );
        }
        // `get` names its linked records from the same layers: not this one.
        let v = ok(&s, "get", json!({"id": person(1)}));
        assert_withholds(tag, &v);
        assert!(v["record"].get("handler_group").is_none(), "{tag}: {v}");
        // Nor does a facet over the link, or a filter on it: the field is
        // still a field (asking is not refused), and it has no such value.
        let v = ok(
            &s,
            "query",
            json!({"model": "person", "facets": [{"link": {"field": "handler"}}], "limit": 0}),
        );
        assert_withholds(tag, &v);
        assert_eq!(v["facets"][0]["buckets"], json!([]), "{tag}: {v}");
        let v = ok(
            &s,
            "query",
            json!({"model": "person", "where": {"has_link": {"path": "handler"}}}),
        );
        assert_withholds(tag, &v);
        assert_eq!(v["count"], 0, "{tag}: {v}");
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
    /// Without the `source` (and `semantic`) blocks.
    content_bytes: usize,
    /// For `remember`: the server's own split (validate, emit, sign, reload)
    /// and the facts in the layer afterwards.
    write: Option<(Value, u64)>,
}

/// A player's server with a memory directory: the full head under the player
/// tier, and the session reopened on demand (a restart).
struct Meter {
    s: Session,
    dir: std::path::PathBuf,
    turn: usize,
    made: Vec<Made>,
    restarts_ms: Vec<f64>,
}

fn player_server(dir: &std::path::Path) -> Session {
    let mut s = stacked();
    s.attach_memory(dir, None).expect("attach memory");
    s
}

impl Meter {
    fn new(tag: &str) -> Meter {
        let dir = fixture::scratch(tag);
        Meter {
            s: player_server(&dir),
            dir,
            turn: 0,
            made: Vec::new(),
            restarts_ms: Vec::new(),
        }
    }

    fn call(&mut self, tool: &'static str, args: Value) -> Value {
        let started = Instant::now();
        let v = ros_madair_mcp::tools::call_mut(&mut self.s, tool, args.clone())
            .unwrap_or_else(|e| panic!("turn {} {tool} {args}: {e}", self.turn));
        // What the protocol sends: the answer as one JSON text.
        let text = v.to_string();
        let ms = started.elapsed().as_secs_f64() * 1e3;
        let mut content = v.clone();
        content.as_object_mut().unwrap().remove("source");
        content.as_object_mut().unwrap().remove("semantic");
        // The server's timings are of the run, not of the answer.
        let write = (tool == "remember").then(|| {
            (
                v["memory"]["ms"].clone(),
                v["memory"]["facts"].as_u64().unwrap_or(0),
            )
        });
        if let Some(m) = content.get_mut("memory").and_then(Value::as_object_mut) {
            m.remove("ms");
        }
        self.made.push(Made {
            turn: self.turn,
            tool,
            ms,
            bytes: text.len(),
            content_bytes: content.to_string().len(),
            write,
        });
        // No answer of the player's server may hold what its tier withholds.
        assert_withholds(&format!("turn {}", self.turn), &v);
        v
    }

    /// A `remember` the server must refuse: the refusal, as a call made.
    fn refused(&mut self, args: Value) -> String {
        let started = Instant::now();
        let e = match ros_madair_mcp::tools::call_mut(&mut self.s, "remember", args.clone()) {
            Err(e) => e,
            Ok(v) => panic!("turn {} remember {args}: answered {v}", self.turn),
        };
        let bytes = json!({"error": e}).to_string().len();
        self.made.push(Made {
            turn: self.turn,
            tool: "remember",
            ms: started.elapsed().as_secs_f64() * 1e3,
            bytes,
            content_bytes: bytes,
            write: None,
        });
        e
    }

    /// Stop the server and start another on the same base and memory directory.
    fn restart(&mut self) {
        let started = Instant::now();
        // The directory has one writer: the old server goes first.
        let fresh = {
            let old = std::mem::replace(&mut self.s, stacked());
            drop(old);
            player_server(&self.dir)
        };
        self.s = fresh;
        self.restarts_ms.push(started.elapsed().as_secs_f64() * 1e3);
    }
}

/// What a player would be misled by, as found while replaying: `(turn, what)`.
type Findings = Vec<(usize, String)>;

/// Turns 1 to 12: lookups only. Each is one player question; the calls it
/// makes are the ones a player agent following the server's instructions would.
fn play(m: &mut Meter, findings: &mut Findings) {
    // 1. "Who is Brannoc?" Two people: the answer is a question. The player
    //    means the one at the inn.
    m.turn = 1;
    let v = m.call("find", json!({"name": "Brannoc"}));
    assert_eq!(v["status"], "candidates");
    assert_eq!(names(&v["candidates"]), ["Brannoc Reed", "Brannoc Vale"]);
    let reed = candidate(&v, "Brannoc Reed")["id"]
        .as_str()
        .unwrap()
        .to_string();
    let vale = candidate(&v, "Brannoc Vale")["id"]
        .as_str()
        .unwrap()
        .to_string();
    let v = m.call("scene", json!({"about": [reed]}));
    let e = &v["entities"][0];
    assert_eq!(e["fields"]["role"], "Innkeeper");
    assert_eq!(
        names(&group(e, "links", "lives_in")["to"]),
        ["The Gilded Eel"]
    );
    assert_eq!(
        names(&group(e, "links", "member_of")["to"]),
        ["The Ferrymen"]
    );
    assert_eq!(timeline(&v).last().unwrap().1, "The Ferrymen's Moot");
    let eel = group(e, "links", "lives_in")["to"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // His `handler` link points into the model the player's tier excludes: the
    // link is cut, so the pack neither shows it nor counts it as unreadable.
    assert!(v.get("unreadable_links").is_none(), "{v}");
    assert!(
        e["links"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["field"] != "handler"),
        "{v}"
    );
    assert!(v.get("truncated").is_none());
    findings.push((1, "Brannoc Reed's `handler` link points at a record of a model the player's tier excludes. The tier cuts such links (the player head's files hold neither the link nor the record's id, and the full head under it is not read for them), so the pack does not show the field and the player does not learn that he HAS a handler. Before the link cut the pack showed the bare id with `\"unreadable\": true`".into()));
    assert_eq!(
        timeline(&v).first().unwrap().1,
        "Brannoc Reed",
        "his birth, not his group's founding"
    );

    // 2. "Who is the innkeeper?" There are two in the world; the party is at
    //    the Gilded Eel, and says so.
    m.turn = 2;
    let v = m.call("find", json!({"name": "the innkeeper", "near": eel}));
    assert_eq!(v["status"], "candidates");
    assert_eq!(names(&v["candidates"]), ["Brannoc Reed", "Dunmor Hale"]);
    assert_eq!(v["candidates"][0]["near"], true);
    findings.push((2, "\"the innkeeper\" is two people. With `near` (the inn the party is in) the one linked to it is listed first and marked; WITHOUT it the order is the head's, and the first listed is not \"the one here\". Either way the status is `candidates`: a caller that takes the first without reading `near` is guessing".into()));

    // 3. "What do I know about the Gilded Eel?" One call, by name.
    m.turn = 3;
    let v = m.call("scene", json!({"about": "The Gilded Eel"}));
    let e = &v["entities"][0];
    assert_eq!(e["id"], eel);
    assert_eq!(e["fields"]["kind"], "Inn");
    assert_eq!(names(&group(e, "links", "within")["to"]), ["Hollowmere"]);
    assert_eq!(
        names(&group(e, "linked_from", "lives_in")["from"]),
        ["Brannoc Reed"]
    );
    assert_eq!(
        timeline(&v)
            .iter()
            .map(|t| t.1.as_str())
            .collect::<Vec<_>>(),
        ["The Founding Feast", "The Ferrymen's Moot"]
    );
    assert_eq!(v["undated"][0]["what"], "A Quiet Bargain");
    assert_eq!(
        (&v["complete"], &v["undated_count"]),
        (&json!(false), &json!(1))
    );
    findings.push((3, "\"A Quiet Bargain\" (dated \"some night after rain\") is under `undated`, outside the timeline: a player reading only `timeline` misses an event at the inn. The pack now says so up front (`complete: false`, `undated_count: 1`); before, `complete` was true".into()));

    // 4. "That ruined tower: what happened there?"
    m.turn = 4;
    let v = m.call("find", json!({"name": "that ruined tower"}));
    assert_eq!(v["status"], "candidates");
    assert_eq!(v["candidates"][0]["name"], "Cael Tower");
    let tower = v["candidates"][0]["id"].as_str().unwrap().to_string();
    let v = m.call("scene", json!({"about": [tower]}));
    assert_eq!(
        timeline(&v)
            .iter()
            .map(|t| t.1.as_str())
            .collect::<Vec<_>>(),
        ["The Long Watch", "The Burning of Cael Tower"]
    );
    assert_eq!(
        names(&group(&v["entities"][0], "linked_from", "lives_in")["from"]),
        ["Brannoc Vale"]
    );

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
    assert_eq!(
        (&e["model"], &e["fields"]["category"]),
        (&json!("Rule"), &json!("Morale"))
    );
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
    let v = m.call(
        "find",
        json!({"name": "ford crossing", "model": {"guess": "rule"}}),
    );
    assert_eq!(names(&v["candidates"]), ["Travel by Water"]);
    let rule_id = v["candidates"][0]["id"].as_str().unwrap().to_string();
    let v = m.call("scene", json!({"about": [rule_id]}));
    assert!(v["entities"][0]["fields"]["text"]
        .as_str()
        .unwrap()
        .contains("STR save"));
    findings.push((9, "without `model`, \"ford crossing\" ranks the place Marrow Ford and the event Skirmish at Marrow Ford above the rule that answers the question (the rule matches in its text only). The player has to say it wants a rule".into()));

    // 10. "Tell me about Ysolde and the Ferrymen", in a small context.
    m.turn = 10;
    let v = m.call(
        "scene",
        json!({"about": ["Ysolde Marr", "The Ferrymen"], "hops": 2, "budget": 1500}),
    );
    assert_eq!(names(&v["entities"]), ["Ysolde Marr", "The Ferrymen"]);
    assert!(v["budget"]["used"].as_u64().unwrap() <= 1500);
    assert_eq!(v["complete"], false);
    assert!(
        v["truncated"]["nearby"].as_u64().unwrap() > 0
            && v["truncated"]["timeline_oldest"].as_u64().unwrap() > 0
    );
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

/// Turns 13 to 20: the player learns things, corrects itself, reads them back
/// mixed with canon, the server restarts, and it tries to unsay a base fact.
/// Leaves the memory empty, so a pass can be repeated.
fn play_memory(m: &mut Meter, findings: &mut Findings) {
    let vale = person(2);
    // 13. Ysolde tells of a crossing by night, and says the warden is one of
    //     the Ferrymen. A new event (four field groups) and a link on a base
    //     record, in one call.
    m.turn = 13;
    let v = m.call("remember", json!({"facts": [
        {"about": {"new": {"model": {"guess": "event"}, "name": "The Night Crossing"}},
         "set": {"when": "0812-04", "took_place_at": "Marrow Ford", "participants": ["Ysolde Marr", "Dunmor Hale"], "account": "Three boats crossed without lamps."},
         "note": "Ysolde, at the Eel"},
        {"about": vale, "set": {"member_of": "The Ferrymen"}, "note": "Ysolde, at the Eel"}
    ]}));
    assert_eq!(v["remembered"].as_array().unwrap().len(), 2);
    assert_eq!(v["memory"]["facts"], 5);
    assert!(
        v["memory"]["unsigned"].is_string(),
        "no key was given, and the answer says so"
    );
    let crossing = v["remembered"][0]["id"].as_str().unwrap().to_string();
    let membership = v["remembered"][1]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();

    // 14. "They call the other innkeeper Dun the Deaf."
    m.turn = 14;
    let v = m.call(
        "remember",
        json!({"facts": [{"about": "Dunmor Hale", "set": {"epithet": "Dun the Deaf"}}]}),
    );
    let nickname = v["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();

    // 15. Misheard: it is "Dun the Deep". A correction of its own fact.
    m.turn = 15;
    let v = m.call("remember", json!({"facts": [{"about": person(5), "set": {"epithet": "Dun the Deep"}, "replaces": nickname}]}));
    assert_eq!(v["remembered"][0]["replaced"], json!([nickname]));
    assert_eq!(v["memory"]["facts"], 6);

    // 16. "What do we know of Marrow Ford?" Canon and rumour in one pack.
    m.turn = 16;
    let v = m.call("scene", json!({"about": "Marrow Ford"}));
    let e = &v["entities"][0];
    let at = group(e, "linked_from", "took_place_at")["from"]
        .as_array()
        .unwrap();
    let mark = |name: &str| {
        at.iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("{v}"))
            .get("remembered")
            .cloned()
    };
    assert_eq!(mark("The Night Crossing"), Some(json!("link")));
    assert_eq!(mark("Skirmish at Marrow Ford"), None);
    let line: Vec<(String, Option<Value>)> = v["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["what"].as_str().unwrap().to_string(),
                e.get("remembered").cloned(),
            )
        })
        .collect();
    assert_eq!(
        line,
        [
            ("Skirmish at Marrow Ford".to_string(), None),
            ("The Night Crossing".to_string(), Some(json!(true)))
        ]
    );
    assert!(
        e.get("remembered").is_none(),
        "nothing was remembered ON the ford itself"
    );
    findings.push((16, "in the pack of Marrow Ford the remembered event is marked on its link (`\"remembered\": \"link\"`) and on its timeline entry (`true`); the base's skirmish carries no mark. The marks are per link and per entry: a caller that reads names out of `linked_from` without the key beside them cannot tell rumour from canon".into()));

    // 17. "Who is Dun the Deaf?" Nobody, any more. "Dun the Deep?"
    m.turn = 17;
    let v = m.call("find", json!({"name": "Dun the Deaf"}));
    assert!(v["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["match"] != "alias" && c.get("exact").is_none()));
    let v = m.call("find", json!({"name": "Dun the Deep"}));
    assert_eq!(v["status"], "unique");
    let c = &v["candidates"][0];
    assert_eq!(
        (&c["name"], &c["match"], &c["remembered"]),
        (&json!("Dunmor Hale"), &json!("alias"), &json!("facts"))
    );
    findings.push((17, "`find` resolves \"Dun the Deep\" to Dunmor Hale as `unique` on an alias the PLAYER remembered. It is marked `\"remembered\": \"facts\"`, which says the record carries remembered facts, not that this match rests on one: `find` does not know which value matched".into()));

    // 18. "What do we know of Brannoc Vale?" His membership is hearsay; where
    //     he lives is canon.
    m.turn = 18;
    let v = m.call("scene", json!({"about": [vale]}));
    let e = &v["entities"][0];
    assert_eq!(
        group(e, "links", "member_of")["to"][0]["remembered"],
        "link"
    );
    assert!(group(e, "links", "lives_in")["to"][0]
        .get("remembered")
        .is_none());
    let mut marked = e["remembered"].clone();
    assert!(
        marked["facts"][0]
            .as_object_mut()
            .unwrap()
            .remove("at")
            .is_some_and(|at| at.is_string()),
        "every remembered fact says when: {v}"
    );
    assert_eq!(
        marked,
        json!({"facts": [{"tile": membership, "fields": {"member_of": {"id": world::group(1), "name": "The Ferrymen"}}, "note": "Ysolde, at the Eel"}]})
    );

    // 19. The server is restarted. "What was that night crossing?"
    m.turn = 19;
    m.restart();
    let v = m.call("scene", json!({"about": "The Night Crossing"}));
    let e = &v["entities"][0];
    assert_eq!(e["id"], crossing.as_str());
    assert_eq!(e["remembered"]["record"], true);
    assert_eq!(
        e["fields"],
        json!({"account": "Three boats crossed without lamps.", "when": "0812-04"})
    );
    assert_eq!(
        names(&group(e, "links", "participants")["to"]),
        ["Ysolde Marr", "Dunmor Hale"]
    );
    assert_eq!(v["timeline"][0]["remembered"], true);

    // 20. "Forget that Brannoc Vale lives at Cael Tower." That is the base's.
    m.turn = 20;
    let base_tile = format!("{P_LIVES_IN}0{}", &vale[2..]);
    let e = m.refused(json!({"forget": [base_tile]}));
    assert!(e.contains("cannot be retracted"));
    findings.push((20, "a player cannot unsay a base fact: `forget` of a base tile is refused, in words. The only way to hold \"he no longer lives there\" is a further remembered fact beside the base's, and for a list-valued field both then read as true".into()));

    // Not a turn: empty the memory, so that the next pass starts as this one did.
    m.turn = 0;
    let all: Vec<String> =
        m.s.memory
            .as_ref()
            .unwrap()
            .facts()
            .iter()
            .map(|f| f.tile_id.clone())
            .collect();
    let v = m.call("remember", json!({"forget": all}));
    assert_eq!(v["memory"]["facts"], 0);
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
        v["results"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    };
    // Turn 1: who is Brannoc (Reed): the person, his events and their dates, his group's.
    let mut n = (0usize, 0usize, 0f64);
    let v = ask(
        "query",
        json!({"model": {"guess": "person"}, "text": "Brannoc"}),
        &mut n,
    );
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
    ask(
        "get",
        json!({"id": world::group(1), "fields": ["founded"]}),
        &mut n,
    );
    out.push((1, n.0, n.1, n.2));
    // Turn 3: the Gilded Eel: the place, who lives there, what happened there and when.
    let mut n = (0usize, 0usize, 0f64);
    let v = ask(
        "query",
        json!({"model": {"guess": "place"}, "text": "Gilded Eel"}),
        &mut n,
    );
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

fn stats(ms: impl Iterator<Item = f64>) -> (f64, f64, f64, usize) {
    let mut ms: Vec<f64> = ms.collect();
    ms.sort_by(f64::total_cmp);
    (
        percentile(&ms, 0.5),
        percentile(&ms, 0.95),
        ms.last().copied().unwrap_or(0.0),
        ms.len(),
    )
}

/// What one more remembered fact costs when the layer already holds `n`:
/// `(n, total ms, emit ms, reload ms)` for each size in `sizes`. The layer is
/// filled with epithets on one person, fifty a call.
fn remember_cost(sizes: &[usize]) -> Vec<(usize, f64, f64, f64)> {
    let mut s = player_server(&fixture::scratch("scene-cost"));
    let mut out = Vec::new();
    let mut have = 0usize;
    for &size in sizes {
        while have < size {
            let n = (size - have).min(50);
            let facts: Vec<Value> =
                (have..have + n).map(|k| json!({"about": person(3), "set": {"epithet": format!("byname number {k}")}})).collect();
            ros_madair_mcp::tools::call_mut(&mut s, "remember", json!({"facts": facts}))
                .expect("fill");
            have += n;
        }
        // One more fact, three times: the middle one is reported.
        let mut runs: Vec<(f64, f64, f64)> = (0..3)
            .map(|r| {
                let started = Instant::now();
                let v = ros_madair_mcp::tools::call_mut(&mut s, "remember", json!({"facts": [{"about": person(4), "set": {"epithet": format!("probe {size} {r}")}}]})).expect("probe");
                let total = started.elapsed().as_secs_f64() * 1e3;
                let tile = v["remembered"][0]["tiles"][0]["tile"].as_str().unwrap().to_string();
                let ms = &v["memory"]["ms"];
                let out = (total, ms["emit"].as_f64().unwrap(), ms["reload"].as_f64().unwrap());
                ros_madair_mcp::tools::call_mut(&mut s, "remember", json!({"forget": [tile]})).expect("unprobe");
                out
            })
            .collect();
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.push((size, runs[1].0, runs[1].1, runs[1].2));
    }
    out
}

/// Twenty turns against a player's server (the full head under the player
/// tier, with a memory directory): twelve of lookups, eight that remember,
/// correct, read back and restart. Asserts the answers, that no turn needs
/// more than two calls, and that no answer holds anything the tier withholds;
/// measures the rest.
#[test]
fn a_scripted_game_scene_takes_at_most_two_calls_a_turn() {
    let mut findings = Findings::new();
    // Cold: the first pass loads the vocabulary, the field scopes and labels.
    let mut cold = Meter::new("scene-memory");
    play(&mut cold, &mut findings);
    play_memory(&mut cold, &mut findings);
    let mut warm = Meter {
        s: std::mem::replace(&mut cold.s, stacked()),
        dir: cold.dir.clone(),
        turn: 0,
        made: Vec::new(),
        restarts_ms: Vec::new(),
    };
    let mut again = Findings::new();
    for _ in 0..5 {
        play(&mut warm, &mut again);
        play_memory(&mut warm, &mut again);
    }
    let turns = 20usize;
    let per_turn: Vec<usize> = (1..=turns)
        .map(|t| cold.made.iter().filter(|c| c.turn == t).count())
        .collect();
    assert_eq!(
        per_turn,
        [2, 1, 1, 2, 1, 1, 1, 1, 2, 1, 1, 1, 1, 1, 1, 1, 2, 1, 1, 1]
    );
    let in_turns = |made: &[Made]| made.iter().filter(|c| c.turn > 0).count();
    let calls = in_turns(&cold.made);
    assert_eq!(calls, 24);
    // The answers are the same every pass (timings and the layer paths in
    // `source` aside): the bytes are a property of the head and the script.
    let bytes: Vec<usize> = cold.made.iter().map(|c| c.content_bytes).collect();
    for pass in warm.made.chunks(cold.made.len()) {
        assert_eq!(
            pass.iter().map(|c| c.content_bytes).collect::<Vec<_>>(),
            bytes
        );
    }
    baseline(&warm.s);
    let base = baseline(&warm.s);
    assert_eq!(
        base.iter().map(|b| (b.0, b.1)).collect::<Vec<_>>(),
        [(1, 7), (3, 7), (5, 2)]
    );

    let Ok(path) = std::env::var("RM_SCENE_REPORT") else {
        return;
    };
    let reads = |made: &[Made]| {
        stats(
            made.iter()
                .filter(|c| c.turn > 0 && c.write.is_none() && c.tool != "remember")
                .map(|c| c.ms),
        )
    };
    let (c50, c95, cmax, cn) = reads(&cold.made);
    let (w50, w95, wmax, wn) = reads(&warm.made);
    let writes: Vec<&Made> = cold
        .made
        .iter()
        .chain(warm.made.iter())
        .filter(|c| c.write.is_some())
        .collect();
    let (r50, r95, rmax, rn) = stats(writes.iter().map(|c| c.ms));
    let part = |key: &str| {
        stats(
            writes
                .iter()
                .filter_map(|c| c.write.as_ref().and_then(|w| w.0[key].as_f64())),
        )
    };
    let total: usize = cold
        .made
        .iter()
        .filter(|c| c.turn > 0)
        .map(|c| c.bytes)
        .sum();
    let content: usize = cold
        .made
        .iter()
        .filter(|c| c.turn > 0)
        .map(|c| c.content_bytes)
        .sum();
    let mut md = String::new();
    md.push_str("# MCP scripted game scene: results\n\n");
    md.push_str("Written by `crates/ros-madair-mcp/tests/scene.rs`\n(`a_scripted_game_scene_takes_at_most_two_calls_a_turn`) with `RM_SCENE_REPORT` set; see the README\nbeside this file. The head is the 21-record fixture world of `tests/support/scene_world.rs`, opened\nas a player's server: the full head under the player tier, with an (unsigned) memory directory.\nCalls are in process (no stdio). Counts and bytes are deterministic; latencies are of one run on\none machine.\n\n");
    md.push_str(&format!(
        "| | |\n|---|---|\n| turns | {turns} (12 of lookups, 8 that remember, correct, read back and restart) |\n| tool calls | {calls} |\n| calls per turn | {:.2} (max {}) |\n",
        calls as f64 / turns as f64,
        per_turn.iter().max().unwrap()
    ));
    md.push_str(&format!(
        "| bytes returned, total | {total} |\n| bytes per turn | {:.0} |\n| bytes per turn without the `source` and `semantic` blocks | {:.0} |\n",
        total as f64 / turns as f64,
        content as f64 / turns as f64
    ));
    md.push_str(&format!("| latency per READ call, first pass (cold session; n = {cn}) | p50 {c50:.1} ms, p95 {c95:.1} ms, max {cmax:.1} ms |\n"));
    md.push_str(&format!("| latency per READ call, passes 2 to 6 (n = {wn}) | p50 {w50:.1} ms, p95 {w95:.1} ms, max {wmax:.1} ms |\n"));
    md.push_str(&format!("| latency per `remember` call that wrote (all passes, the clean-up call included; n = {rn}) | p50 {r50:.1} ms, p95 {r95:.1} ms, max {rmax:.1} ms |\n"));
    let (e50, e95, _, _) = part("emit");
    let (l50, l95, _, _) = part("reload");
    let (v50, v95, _, _) = part("validate");
    md.push_str(&format!("| of which: validate / re-emit the overlay / reopen the stack | p50 {v50:.1} / {e50:.1} / {l50:.1} ms; p95 {v95:.1} / {e95:.1} / {l95:.1} ms |\n"));
    let (s50, _, smax, sn) = stats(
        cold.restarts_ms
            .iter()
            .chain(warm.restarts_ms.iter())
            .copied(),
    );
    md.push_str(&format!("| restart (open the stack, replay the journal, attach; n = {sn}) | p50 {s50:.1} ms, max {smax:.1} ms |\n\n"));
    md.push_str("## Per turn\n\n| turn | calls | tools | bytes | first pass ms | later passes ms (median) |\n|---|---|---|---|---|---|\n");
    let later_of = |t: usize| {
        let mut later: Vec<f64> = warm
            .made
            .chunks(cold.made.len())
            .map(|pass| {
                pass.iter()
                    .filter(|c| c.turn == t)
                    .map(|c| c.ms)
                    .sum::<f64>()
            })
            .collect();
        later.sort_by(f64::total_cmp);
        later[later.len() / 2]
    };
    for t in 1..=turns {
        let mine: Vec<&Made> = cold.made.iter().filter(|c| c.turn == t).collect();
        md.push_str(&format!(
            "| {t} | {} | {} | {} | {:.1} | {:.1} |\n",
            mine.len(),
            mine.iter().map(|c| c.tool).collect::<Vec<_>>().join(", "),
            mine.iter().map(|c| c.bytes).sum::<usize>(),
            mine.iter().map(|c| c.ms).sum::<f64>(),
            later_of(t),
        ));
    }
    md.push_str("\nTurn 19 is read after a restart; the restart itself is in the table above, not in the turn.\n");
    md.push_str("\n## What one `remember` costs as the layer grows\n\nEvery call re-emits the WHOLE overlay from the journal and reopens the stack. One more fact (an\nepithet on a person) when the layer already holds n facts; the median of three.\n\n| facts in the layer | whole call ms | re-emit ms | reopen ms |\n|---|---|---|---|\n");
    for (n, total, emit, reload) in remember_cost(&[0, 10, 100, 500, 1000, 2000]) {
        md.push_str(&format!("| {n} | {total:.0} | {emit:.0} | {reload:.0} |\n"));
    }
    md.push_str("\n## Against the four older tools\n\nThe same question answered with `query` and `get` only (scripted for three of the turns;\n`overview` and any `browse` to learn the field names are NOT counted, and the ids a turn starts\nfrom are taken as known). Times are of a warm session on both sides (the second run of the old\nscript; the median later pass of the new one).\n\n| turn | calls before | bytes before | ms before | calls now | bytes now | ms now |\n|---|---|---|---|---|---|---|\n");
    for (t, n, b, ms) in &base {
        let mine: Vec<&Made> = cold.made.iter().filter(|c| c.turn == *t).collect();
        md.push_str(&format!(
            "| {t} | {n} | {b} | {ms:.1} | {} | {} | {:.1} |\n",
            mine.len(),
            mine.iter().map(|c| c.bytes).sum::<usize>(),
            later_of(*t)
        ));
    }
    md.push_str("\n## What a player would be misled by\n\nFound while replaying; each is asserted or detected by the test.\n\n");
    for (t, what) in &findings {
        md.push_str(&format!("- **Turn {t}.** {what}.\n"));
    }
    std::fs::write(&path, md).unwrap_or_else(|e| panic!("writing {path}: {e}"));
}
