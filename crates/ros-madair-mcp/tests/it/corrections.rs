// SPDX-License-Identifier: AGPL-3.0-or-later
//! Three faults a long session exposed in `remember`
//! (`bench/mcp-scene/long-session/RESULTS.md`, "What the consolidation pass
//! did"; `docs/design/mcp-remember.md`, "Corrections: three faults"), each
//! reproduced with the call shape the transcripts show:
//!
//! 1. a description (or name) given when a record is MADE could not be
//!    replaced: the correction landed beside it, its reason was dropped and
//!    the first text stayed on top;
//! 2. `"replace": true` on a fact that also set a LIST field removed the
//!    layer's own earlier entries of that field, naming only a tile id;
//! 3. a `"because"` on a write that replaced nothing was not kept (mostly a
//!    consequence of 1).
//!
//! The world is shaped like the models of that session
//! (`support/notes_world.rs`).

use std::path::Path;

use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut, tool_list_for};
use serde_json::{json, Value};

use crate::fixture;
use crate::notes_world as world;
use world::*;

fn open(layers: &[&Path], graphs: &Path) -> Session {
    Session::open(&Config {
        layers: layers.iter().map(|p| p.to_path_buf()).collect(),
        graphs: vec![graphs.to_path_buf()],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open")
}

/// The full world with the memory directory `dir` attached.
fn server(dir: &Path) -> Session {
    let (head, graphs) = full().clone();
    let mut s = open(&[&head], &graphs);
    s.attach_memory(dir, None).expect("attach");
    s
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn remember(s: &mut Session, args: Value) -> Value {
    call_mut(s, "remember", args.clone()).unwrap_or_else(|e| panic!("remember {args}: {e}"))
}

fn journal_len(s: &Session) -> usize {
    std::fs::read_to_string(s.memory.as_ref().unwrap().dir().join("journal.jsonl"))
        .map(|t| t.lines().count())
        .unwrap_or(0)
}

/// The refusal of a call, having checked that it wrote nothing.
fn refused(s: &mut Session, args: Value) -> String {
    let before = journal_len(s);
    let e = match call_mut(s, "remember", args.clone()) {
        Err(e) => e,
        Ok(v) => panic!("remember {args} was not refused: {v}"),
    };
    assert_eq!(journal_len(s), before, "a refusal wrote something: {args}");
    e
}

fn id_of(v: &Value) -> String {
    v["remembered"][0]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no record in {v}"))
        .to_string()
}

/// The ids `find` gives for `name`.
fn found(s: &Session, name: &str) -> Vec<String> {
    let f = ok(s, "find", json!({"name": name}));
    f["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect()
}

/// The remembered fact of `get`'s answer that holds `field`.
fn fact_of<'a>(g: &'a Value, field: &str) -> &'a Value {
    g["remembered"]["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|f| f["fields"].get(field).is_some())
        .unwrap_or_else(|| panic!("no fact on '{field}' in {g}"))
}

const HEARSAY: &str =
    "HEARSAY: Sister Alda says Hroth set the fire; she saw antlers against the flames.";
const WITHDRAWN: &str =
    "WITHDRAWN: Sister Alda confessed she lied; Hroth was never at the village that night.";
const CONFIRMED: &str = "CONFIRMED by the ledger: the fire began in the lamp-oil store.";
const WHY: &str = "Alda confessed at the gibbet that she lied";

/// BUG 1, the description. The call shape of every run: a record made with
/// `"description"` in `"new"`, and later `"set": {"description": …},
/// "replace": true, "because": …` on it.
#[test]
fn a_description_given_when_a_record_is_made_is_replaced_like_any_other_value() {
    let dir = fixture::scratch("corr-description");
    let mut s = server(&dir);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "Document", "name": "Hearsay: Hroth set the fire", "description": HEARSAY}},
        "set": {"refers_to": ["Hroth", "Sister Alda"]}, "note": "said by Sister Alda"}]}),
    );
    let id = id_of(&v);
    assert_eq!(ok(&s, "get", json!({"id": id}))["description"], HEARSAY);
    assert_eq!(
        found(&s, "antlers against the flames"),
        std::slice::from_ref(&id),
        "the description of a made record is searched"
    );

    // A value is already there: as for any single-valued field, the caller
    // must say that it is to be replaced.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": id, "set": {"description": WITHDRAWN}}]}),
    );
    assert!(
        e.contains("single-valued") && e.contains("\"replace\": true"),
        "{e}"
    );
    // The correction.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "set": {"description": WITHDRAWN}, "replace": true, "because": WHY, "note": "scene 4"}]}),
    );
    let said = &v["remembered"][0];
    assert_eq!(
        said["because"], WHY,
        "the reason is kept and said back: {v}"
    );
    let tile = said["tiles"][0]["tile"].as_str().unwrap().to_string();
    let replace = said["tiles"][0]["replace"]
        .as_str()
        .unwrap_or_else(|| panic!("what was replaced is said: {v}"));
    assert!(
        !replace.contains("nothing to replace")
            && replace.contains("when the record was made")
            && replace.contains("history"),
        "{replace}"
    );
    assert!(
        v.get("no_reason").is_none() && v.get("reasons_not_kept").is_none(),
        "{v}"
    );

    let check = |s: &mut Session, when: &str, earlier: u64| {
        // The new value is the record's description, on top and in the field.
        let g = ok(s, "get", json!({"id": id}));
        assert_eq!(
            (
                &g["description"],
                &g["record"]["description_group"]["description"]
            ),
            (&json!(WITHDRAWN), &json!(WITHDRAWN)),
            "{when}: {g}"
        );
        assert!(
            !g.to_string().contains("antlers"),
            "{when}: the first text is in no default read: {g}"
        );
        let fact = fact_of(&g, "description");
        assert_eq!(
            (&fact["tile"], &fact["replaces_earlier"], &fact["because"]),
            (&json!(tile), &json!(earlier), &json!(WHY)),
            "{when}: {g}"
        );
        let sc = ok(s, "scene", json!({"about": [id]}));
        assert_eq!(sc["entities"][0]["description"], WITHDRAWN, "{when}: {sc}");
        assert!(!sc.to_string().contains("antlers"), "{when}: {sc}");
        // The old value is history, with the reason.
        let g = ok(s, "get", json!({"id": id, "history": true}));
        let h = g["remembered"]["history"]
            .as_array()
            .unwrap_or_else(|| panic!("{when}: {g}"));
        assert_eq!(
            (
                &h[0]["was"],
                &h[0]["how"],
                &h[0]["replaced_by"],
                &h[0]["because"]
            ),
            (
                &json!({"description": HEARSAY}),
                &json!("replaced"),
                &json!(tile),
                &json!(WHY)
            ),
            "{when}: {g}"
        );
        let l = remember(s, json!({"list": true, "history": true}));
        assert_eq!(
            l["retracted"][0]["was"]["description"], HEARSAY,
            "{when}: {l}"
        );
        // And it is found by nothing: the text index holds the live text only.
        assert!(found(s, "antlers against the flames").is_empty(), "{when}");
        assert_eq!(
            found(s, "confessed she lied"),
            std::slice::from_ref(&id),
            "{when}"
        );
        let q = ok(
            s,
            "query",
            json!({"model": "document", "where": {"text": {"query": "antlers"}}}),
        );
        assert_eq!(q["count"], 0, "{when}: {q}");
    };
    check(&mut s, "same session", 1);
    drop(s);
    let mut s = server(&dir);
    check(&mut s, "after a restart", 1);

    // A second correction is a correction of the first: both are history.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "set": {"description": CONFIRMED}, "replace": true, "because": "the ledger was read"}]}),
    );
    assert_eq!(v["remembered"][0]["because"], "the ledger was read", "{v}");
    let g = ok(&s, "get", json!({"id": id, "history": true}));
    assert_eq!(
        (
            &g["description"],
            &fact_of(&g, "description")["replaces_earlier"]
        ),
        (&json!(CONFIRMED), &json!(2)),
        "{g}"
    );
    let was: Vec<&Value> = g["remembered"]["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| &h["was"]["description"])
        .collect();
    assert_eq!(was, [&json!(HEARSAY), &json!(WITHDRAWN)], "{g}");

    // Said again as it stands (the flag is needed, as for any value that is
    // there), it replaces nothing, and the answer says so.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": id, "set": {"description": CONFIRMED}}]}),
    );
    assert!(
        e.contains("one you remembered")
            && e.contains("kept as history")
            && !e.contains("the base keeps its own"),
        "{e}"
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "set": {"description": CONFIRMED}, "replace": true}]}),
    );
    assert!(
        v["remembered"][0].get("replaced").is_none() && v.get("no_reason").is_none(),
        "{v}"
    );
    assert!(
        v["remembered"][0]["tiles"][0]["replace"]
            .as_str()
            .unwrap()
            .contains("already says exactly this"),
        "{v}"
    );
    assert_eq!(
        fact_of(&ok(&s, "get", json!({"id": id})), "description")["replaces_earlier"],
        2
    );

    // FORGET: the description is then gone from the record, not back to an
    // earlier text; the three texts are history.
    let v = remember(
        &mut s,
        json!({"forget": [tile], "because": "the ledger was a forgery"}),
    );
    assert_eq!(v["forgotten"], json!([tile]), "{v}");
    for when in ["same session", "after a restart"] {
        let g = ok(&s, "get", json!({"id": id, "history": true}));
        assert!(
            g.get("description").is_none() && g["record"].get("description_group").is_none(),
            "{when}: {g}"
        );
        assert_eq!(
            g["remembered"]["history"].as_array().unwrap().len(),
            3,
            "{when}: {g}"
        );
        assert_eq!(g["name"], "Hearsay: Hroth set the fire", "{when}: {g}");
        drop(s);
        s = server(&dir);
    }
}

/// BUG 1, what else can be given when a record is made: its NAME, and a
/// description given again in `"new"`.
#[test]
fn the_name_of_a_made_record_and_a_description_given_again_in_new_are_corrected_the_same_way() {
    let dir = fixture::scratch("corr-name");
    let mut s = server(&dir);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "NPC", "name": "Brother Osric", "description": "A monk met in the vault."}}, "set": {"epithet": "the Prior"}}]}),
    );
    let id = id_of(&v);
    // THE NAME. Refused without the flag; with it the record is renamed, in
    // one call with a later fact about the same record.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": id, "set": {"name": "Prior Osric"}}]}),
    );
    assert!(
        e.contains("single-valued") && e.contains("\"replace\": true"),
        "{e}"
    );
    let v = remember(
        &mut s,
        json!({"facts": [
        {"about": id, "set": {"name": "Prior Osric"}, "replace": true, "because": "he leads the Chapter now"},
        {"about": id, "set": {"epithet": "the Candle-bearer"}}]}),
    );
    assert_eq!(
        v["remembered"][0]["because"], "he leads the Chapter now",
        "{v}"
    );
    assert_eq!(
        (&v["remembered"][0]["name"], &v["remembered"][1]["name"]),
        (&json!("Prior Osric"), &json!("Prior Osric")),
        "{v}"
    );
    for when in ["same session", "after a restart"] {
        let g = ok(&s, "get", json!({"id": id, "history": true}));
        assert_eq!(
            (&g["name"], &g["description"]),
            (&json!("Prior Osric"), &json!("A monk met in the vault.")),
            "{when}: {g}"
        );
        let h = &g["remembered"]["history"];
        assert_eq!(
            (&h[0]["was"], &h[0]["because"]),
            (
                &json!({"name": "Brother Osric"}),
                &json!("he leads the Chapter now")
            ),
            "{when}: {g}"
        );
        assert_eq!(fact_of(&g, "name")["replaces_earlier"], 1, "{when}: {g}");
        let f = ok(&s, "find", json!({"name": "Prior Osric"}));
        assert_eq!(
            (&f["status"], &f["candidates"][0]["id"]),
            (&json!("unique"), &json!(id)),
            "{when}: {f}"
        );
        // The old name is no record's name any more ("Osric" still finds the record, as a word of its name).
        let f = ok(&s, "find", json!({"name": "Brother Osric"}));
        assert!(
            f["status"] != "unique"
                && f["candidates"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|c| c["name"] != "Brother Osric"),
            "{when}: {f}"
        );
        // The record is the one record under its new name: by name, and in the list.
        let l = remember(&mut s, json!({"list": true}));
        assert!(
            l["facts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["about"]["name"] == "Prior Osric"),
            "{when}: {l}"
        );
        drop(s);
        s = server(&dir);
    }
    let v = remember(
        &mut s,
        json!({"facts": [{"about": "Prior Osric", "set": {"epithet": "Osric of the Ossuary"}}]}),
    );
    assert_eq!(id_of(&v), id, "{v}");
    // Renamed onto a name another record has: done, and said (a name then picks neither).
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "set": {"name": "Hroth"}, "replace": true, "because": "the monk was Hroth all along"}]}),
    );
    assert_eq!(
        v["remembered"][0]["same_name"]["records"][0]["id"],
        npc(2),
        "{v}"
    );
    assert_eq!(
        ok(&s, "find", json!({"name": "Hroth"}))["status"],
        "candidates"
    );

    // A DESCRIPTION GIVEN AGAIN IN "new" is a correction of the first: it is
    // not put in its place without a word.
    let again = |description: &str, replace: bool| {
        let mut fact = json!({"about": {"new": {"model": "NPC", "name": "Brother Osric", "description": description}}, "set": {"epithet": "the Prior"}});
        if replace {
            fact["replace"] = json!(true);
            fact["because"] = json!("he was not met in the vault");
        }
        json!({"facts": [{"about": {"new": {"model": "Document", "name": "A note", "description": "first"}}, "set": {"status": "open"}}, fact]})
    };
    let dir = fixture::scratch("corr-new-again");
    let mut s = server(&dir);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "NPC", "name": "Brother Osric", "description": "A monk met in the vault."}}, "set": {"epithet": "the Prior"}}]}),
    );
    let id = id_of(&v);
    let e = refused(&mut s, again("A monk met on the road.", false));
    assert!(
        e.contains("facts[1]") && e.contains("single-valued") && e.contains("\"replace\": true"),
        "{e}"
    );
    // The same description again changes nothing and is no correction.
    let v = remember(&mut s, again("A monk met in the vault.", false));
    assert!(v.get("no_reason").is_none(), "{v}");
    assert!(
        ok(&s, "get", json!({"id": id, "history": true}))["remembered"]
            .get("history")
            .is_none()
    );
    let v = remember(
        &mut s,
        json!({"facts": [again("A monk met on the road.", true)["facts"][1].clone()]}),
    );
    assert_eq!(
        v["remembered"][0]["because"], "he was not met in the vault",
        "{v}"
    );
    let g = ok(&s, "get", json!({"id": id, "history": true}));
    assert_eq!(
        (&g["description"], &g["remembered"]["history"][0]["was"]),
        (
            &json!("A monk met on the road."),
            &json!({"description": "A monk met in the vault."})
        ),
        "{g}"
    );

    // TWO DIFFERENT descriptions (or names) for one new record in one fact:
    // neither is dropped in favour of the other.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "Document", "name": "The ledger", "description": "no such person"}}, "set": {"description": "no person of that name"}}]}),
    );
    assert!(e.contains("two descriptions"), "{e}");
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "Document", "name": "The ledger"}}, "set": {"name": "The lamp-oil ledger"}}]}),
    );
    assert!(e.contains("two names"), "{e}");
    // The same text twice is one description.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "Document", "name": "The ledger", "description": "a ledger"}}, "set": {"description": "a ledger", "name": "The ledger"}}]}),
    );
    let g = ok(&s, "get", json!({"id": id_of(&v)}));
    assert_eq!(
        (&g["name"], &g["description"]),
        (&json!("The ledger"), &json!("a ledger")),
        "{g}"
    );
    // A description first given LATER, by the field, is the record's description too.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "Document", "name": "The key"}}, "set": {"status": "found"}}]}),
    );
    let key = id_of(&v);
    remember(
        &mut s,
        json!({"facts": [{"about": key, "set": {"description": "Dug up under the gibbet."}}]}),
    );
    assert_eq!(
        ok(&s, "get", json!({"id": key}))["description"],
        "Dug up under the gibbet."
    );
}

/// BUG 1, a journal written BEFORE the fix: the description of a made record
/// is in its header only, a later description sits in a tile beside it and
/// its reason was never journalled. At the next start the tile's text is the
/// record's description and the first text is history (without a reason:
/// none was kept).
#[test]
fn a_journal_written_before_the_fix_reads_corrected_at_the_next_start() {
    let dir = fixture::scratch("corr-legacy");
    let mut s = server(&dir);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "Document", "name": "Hearsay: Hroth set the fire", "description": HEARSAY}}, "set": {"refers_to": "Hroth"}}]}),
    );
    let id = id_of(&v);
    drop(s);
    // The line the server wrote before the fix for
    // `"set": {"description": WITHDRAWN}, "replace": true, "because": …`: a
    // tile of the description field, the header as it was, no reason.
    let journal = dir.join("journal.jsonl");
    let first: Value = serde_json::from_str(
        std::fs::read_to_string(&journal)
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let layer: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("layer.json")).unwrap()).unwrap();
    let namespace = uuid::Uuid::parse_str(layer["namespace"].as_str().unwrap()).unwrap();
    let (ng, node) = (group(G_DOC, DESCRIPTION), node(G_DOC, DESCRIPTION, 1));
    let tile = uuid::Uuid::new_v5(&namespace, format!("{id}|{ng}").as_bytes()).to_string();
    let line = json!({"op": "fact", "tile_id": tile, "resource_id": id, "graph_id": G_DOC, "nodegroup_id": ng,
        "data": {node: {"en": {"value": WITHDRAWN, "direction": "ltr"}}}, "shown": {"description": WITHDRAWN},
        "header": first["header"], "note": "scene 4", "at": first["at"]});
    let mut text = std::fs::read_to_string(&journal).unwrap();
    text.push_str(&format!("{line}\n"));
    std::fs::write(&journal, text).unwrap();

    for when in ["first start", "second start"] {
        let s = server(&dir);
        let g = ok(&s, "get", json!({"id": id, "history": true}));
        assert_eq!(
            (
                &g["description"],
                &g["record"]["description_group"]["description"]
            ),
            (&json!(WITHDRAWN), &json!(WITHDRAWN)),
            "{when}: {g}"
        );
        let h = g["remembered"]["history"]
            .as_array()
            .unwrap_or_else(|| panic!("{when}: {g}"));
        assert_eq!(h.len(), 1, "{when}: {g}");
        assert_eq!(
            (&h[0]["was"], &h[0]["how"], &h[0]["replaced_by"]),
            (
                &json!({"description": HEARSAY}),
                &json!("replaced"),
                &json!(tile)
            ),
            "{when}: {g}"
        );
        assert!(
            h[0].get("because").is_none(),
            "{when}: no reason was journalled: {g}"
        );
        assert_eq!(
            fact_of(&g, "description")["replaces_earlier"],
            1,
            "{when}: {g}"
        );
        assert!(found(&s, "antlers against the flames").is_empty(), "{when}");
        // The journal is as it was: what is derived is derived at every start.
        assert_eq!(
            std::fs::read_to_string(&journal).unwrap().lines().count(),
            2,
            "{when}"
        );
    }
    // A correction made now is kept with its reason, and the first text stays in the history.
    let mut s = server(&dir);
    remember(
        &mut s,
        json!({"facts": [{"about": id, "set": {"description": CONFIRMED}, "replace": true, "because": "the ledger was read"}]}),
    );
    drop(s);
    let s = server(&dir);
    let g = ok(&s, "get", json!({"id": id, "history": true}));
    let h: Vec<(&Value, &Value)> = g["remembered"]["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (&h["was"]["description"], &h["because"]))
        .collect();
    assert_eq!(
        h,
        [
            (&json!(HEARSAY), &Value::Null),
            (&json!(WITHDRAWN), &json!("the ledger was read"))
        ],
        "{g}"
    );
    assert_eq!(g["description"], CONFIRMED, "{g}");
}

/// BUG 2. The call shape of both losses (run c3, consolidation passes 4 and
/// 7): one fact that corrects a single-valued field AND sets a list field,
/// with `"replace": true`. The flag applies to every field of the fact, so
/// the layer's earlier `refers_to` entry went. That is what the flag is
/// documented to do on a list field; the answer named the entry by its tile
/// id only. It now says what was removed and how to keep it.
#[test]
fn replace_on_a_list_field_says_what_it_removed_and_offers_the_one_entry_form() {
    let dir = fixture::scratch("corr-list");
    let mut s = server(&dir);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "Document", "name": "Rumour of the key", "description": "A key opens the vault."}},
        "set": {"refers_to": ["Sister Alda", "Old Marta"]}}]}),
    );
    let (id, first) = (
        id_of(&v),
        v["remembered"][0]["tiles"][0]["tile"]
            .as_str()
            .unwrap()
            .to_string(),
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "set": {"description": "The key is real.", "refers_to": ["Hroth"]}, "replace": true, "because": "the keeper confirmed it"}]}),
    );
    let said = &v["remembered"][0];
    assert_eq!(said["replaced"], json!([first]), "{v}");
    let t = said["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["fields"].get("refers_to").is_some())
        .unwrap();
    // What was removed, by name; how many; and the two ways not to lose it.
    let replace = t["replace"].as_str().unwrap();
    assert!(
        replace.contains("REMOVED your 1 earlier entry")
            && replace.contains("Sister Alda")
            && replace.contains("Old Marta"),
        "{replace}"
    );
    assert!(
        replace.contains("WITHOUT \"replace\"")
            && replace.contains("\"entry\"")
            && replace.contains("\"replaces\"")
            && replace.contains("EVERY field"),
        "{replace}"
    );
    assert_eq!(t["removed"][0]["tile"], json!(first), "{v}");
    let names: Vec<&str> = t["removed"][0]["fields"]["refers_to"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Sister Alda", "Old Marta"], "{v}");
    let top = v["removed"]
        .as_str()
        .unwrap_or_else(|| panic!("said once for the whole call too: {v}"));
    assert!(
        top.contains("1 earlier entry") && top.contains("\"replace\": true"),
        "{top}"
    );
    // The removed entry is history, with the reason.
    let g = ok(&s, "get", json!({"id": id, "history": true}));
    assert!(
        g["remembered"]["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["tile"] == json!(first) && h["because"] == "the keeper confirmed it"),
        "{g}"
    );

    // The one-entry form: named by what it says, the rest of the list kept.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "set": {"refers_to": ["Sister Alda", "Old Marta"]}}]}),
    );
    assert!(
        v.get("removed").is_none() && v["remembered"][0]["tiles"][0].get("replace").is_none(),
        "adding says nothing: {v}"
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "entry": {"refers_to": "Hroth"}, "set": {"refers_to": "Brother Alder"}, "because": "it was Alder, not Hroth"}]}),
    );
    assert!(v.get("removed").is_none(), "{v}");
    let links = |s: &Session| {
        // Each entry holds one link or a list of them.
        let g = ok(s, "get", json!({"id": id}));
        let mut names: Vec<String> = Vec::new();
        for entry in g["record"]["refers_to_group"]
            .as_array()
            .unwrap_or_else(|| panic!("{g}"))
        {
            match &entry["refers_to"] {
                Value::Array(a) => {
                    names.extend(a.iter().map(|x| x["name"].as_str().unwrap().to_string()))
                }
                one => names.push(one["name"].as_str().unwrap().to_string()),
            }
        }
        names.sort();
        names
    };
    assert_eq!(links(&s), ["Brother Alder", "Old Marta", "Sister Alda"]);

    // One entry may itself hold a list. A value set for it takes the place of
    // the WHOLE list: what the entry drops besides the item the caller named
    // is said ("no_longer_says"), here Old Marta.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "entry": {"refers_to": "Sister Alda"}, "set": {"refers_to": "Hroth"}, "because": "it was Hroth she named"}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["no_longer_says"],
        json!({"refers_to": {"id": npc(3), "name": "Old Marta"}}),
        "{v}"
    );
    assert_eq!(links(&s), ["Brother Alder", "Hroth"]);
    // Named by its tile id, the caller named none of what it held: all of it is said.
    let alder = ok(&s, "get", json!({"id": id}))["remembered"]["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["fields"]["refers_to"]["name"] == "Brother Alder")
        .unwrap()["tile"]
        .clone();
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "replaces": alder, "set": {"refers_to": "Sister Alda"}, "because": "it was Alda after all"}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["no_longer_says"]["refers_to"]["name"], "Brother Alder",
        "{v}"
    );
    // An entry of the BASE changed by naming the one link it holds drops nothing unsaid.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": doc(1), "entry": {"refers_to": "Old Marta"}, "set": {"refers_to": "Hroth"}, "because": "the stick was Hroth's"}]}),
    );
    assert!(
        v["remembered"][0]["tiles"][0]
            .get("no_longer_says")
            .is_none()
            && v["remembered"][0]["tiles"][0]
                .get("stands_in_for")
                .is_some(),
        "{v}"
    );

    // The tool's own description says what the flag does to a list.
    let tools = tool_list_for(&s);
    let described = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "remember")
        .unwrap()["description"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        described.contains("REMOVES")
            && described.contains("your OWN earlier entries")
            && described.contains("EVERY field"),
        "{described}"
    );
}

/// BUG 3. A reason is kept with a fact that replaces or retracts something
/// (`docs/design/mcp-remember.md`, "Retracting, and why"). With bug 1 fixed, a
/// correction of a made record's description IS such a fact (above). What is
/// left replaces nothing: the reason is not kept, and the answer says so once
/// for the call and per fact, telling a first statement from a restatement.
#[test]
fn a_reason_on_a_write_that_replaces_nothing_is_not_kept_and_the_answer_says_which_and_why() {
    let dir = fixture::scratch("corr-reason");
    let mut s = server(&dir);
    // A FIRST STATEMENT sent with "replace" and a reason (runs b1, c2, c3).
    let v = remember(
        &mut s,
        json!({"facts": [
        {"about": doc(1), "set": {"status": "found"}, "replace": true, "because": "Isolde dug it up"},
        {"about": npc(1), "set": {"epithet": "the Novice"}}]}),
    );
    let said = &v["remembered"][0];
    let because = said["because"].as_str().unwrap();
    assert!(
        because.starts_with("NOT kept")
            && because.contains("first")
            && because.contains("\"note\""),
        "{because}"
    );
    assert!(
        said["tiles"][0]["replace"]
            .as_str()
            .unwrap()
            .starts_with("nothing to replace"),
        "{v}"
    );
    let top = v["reasons_not_kept"]
        .as_str()
        .unwrap_or_else(|| panic!("said once for the whole call: {v}"));
    assert!(
        top.contains("1 fact") && top.contains("replaced nothing") && top.contains("facts[0]"),
        "{top}"
    );
    assert!(v["remembered"][1].get("because").is_none(), "{v}");
    // Nothing of it is stored: not on the fact, not in the journal.
    let g = ok(&s, "get", json!({"id": doc(1)}));
    assert!(fact_of(&g, "status").get("because").is_none(), "{g}");
    assert!(!std::fs::read_to_string(dir.join("journal.jsonl"))
        .unwrap()
        .contains("Isolde dug it up"));

    // THE SAME THING SAID AGAIN, the entry named (run c1, twice).
    remember(
        &mut s,
        json!({"facts": [{"about": npc(2), "set": {"tie_with": "Sister Alda", "tie_kind": "Sibling"}, "note": "her own word"}]}),
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": npc(2), "entry": {"tie_with": "Sister Alda"}, "set": {"tie_kind": "Sibling"}, "because": "a runner says so too", "note": "her own word, and a runner's"}]}),
    );
    let because = v["remembered"][0]["because"].as_str().unwrap();
    assert!(
        because.starts_with("NOT kept")
            && because.contains("again")
            && because.contains("\"note\""),
        "{because}"
    );
    assert!(
        v["remembered"][0]["tiles"][0]["replace"]
            .as_str()
            .unwrap()
            .contains("already says exactly this"),
        "{v}"
    );
    assert!(
        v["reasons_not_kept"].as_str().unwrap().contains("facts[0]"),
        "{v}"
    );
    // The note that came with it IS kept.
    assert_eq!(
        fact_of(&ok(&s, "get", json!({"id": npc(2)})), "tie_kind")["note"],
        "her own word, and a runner's"
    );

    // A CORRECTION keeps its reason, and says nothing of the kind.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": doc(1), "set": {"status": "lost"}, "replace": true, "because": "it fell in the mere"}]}),
    );
    assert_eq!(v["remembered"][0]["because"], "it fell in the mere", "{v}");
    assert!(v.get("reasons_not_kept").is_none(), "{v}");
    assert_eq!(
        fact_of(&ok(&s, "get", json!({"id": doc(1)})), "status")["because"],
        "it fell in the mere"
    );
}

/// Under a TIERED session (the experiment's runs were: the layer is emitted
/// under the stack's tier), a correction of a made record's description
/// reads the same, the history is in the emitted layer, and a reader of the
/// layer in a stack sees the marker, the reason and, on request, the old text.
#[test]
fn a_correction_under_a_tiered_session_is_kept_and_read_by_a_reader_of_the_stack() {
    let (head, graphs) = player().clone();
    let dir = fixture::scratch("corr-tier");
    let memory = dir.join("memory");
    let mut s = open(&[&head], &graphs);
    s.attach_memory_named(&memory, Some(&dir.join("wren.key")), Some("Wren"))
        .expect("attach");
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "Document", "name": "Hearsay: Hroth set the fire", "description": HEARSAY}}, "set": {"refers_to": "Hroth"}, "note": "said by Sister Alda"}]}),
    );
    let id = id_of(&v);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": id, "set": {"description": WITHDRAWN}, "replace": true, "because": WHY}]}),
    );
    assert_eq!(v["remembered"][0]["because"], WHY, "{v}");
    let g = ok(&s, "get", json!({"id": id}));
    assert_eq!(
        (
            &g["description"],
            &fact_of(&g, "description")["replaces_earlier"]
        ),
        (&json!(WITHDRAWN), &json!(1)),
        "{g}"
    );
    let layer = s.memory.as_ref().unwrap().layer().unwrap();
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(layer.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["tier"]["exclude_nodegroups"],
        json!([group(G_NPC, SECRET)]),
        "the layer declares the stack's tier: {manifest}"
    );
    // The withheld field stays unwritable, also as a correction.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": npc(2), "set": {"secret": "x"}, "replace": true, "because": "y"}]}),
    );
    assert!(!e.contains("skull"), "{e}");
    drop(s);
    // Another agent reads the head with Wren's layer on it.
    let reader = open(&[&head, &layer], &graphs);
    let g = ok(&reader, "get", json!({"id": id}));
    assert_eq!(g["description"], WITHDRAWN, "{g}");
    let fact = fact_of(&g, "description");
    assert_eq!(
        (&fact["replaces_earlier"], &fact["because"]),
        (&json!(1), &json!(WHY)),
        "{g}"
    );
    assert!(!g.to_string().contains("antlers"), "{g}");
    let g = ok(&reader, "get", json!({"id": id, "history": true}));
    let h = &g["remembered"]["history"];
    // (Another layer's text is shown cut short.)
    assert!(
        h[0]["was"]["description"]
            .as_str()
            .is_some_and(|d| d.starts_with("HEARSAY: Sister Alda says Hroth set the fire")),
        "{g}"
    );
    assert_eq!(
        (&h[0]["how"], &h[0]["because"]),
        (&json!("replaced"), &json!(WHY)),
        "{g}"
    );
}
