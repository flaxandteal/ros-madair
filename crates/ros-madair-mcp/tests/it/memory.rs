// SPDX-License-Identifier: AGPL-3.0-or-later
//! `remember`: what it writes, what it refuses, how reads tell a remembered
//! value from the base's, that the tier holds for writes as for reads, and
//! that a server without a memory directory has no such tool.

use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::protocol::{handle_line, handle_line_mut};
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut, tool_list_for};
use serde_json::{json, Value};

use crate::fixture;
use crate::scene_world as world;
use world::*;

fn open_with(
    layers: &[&std::path::Path],
    graphs: &std::path::Path,
    policy: TrustPolicy,
) -> Session {
    Session::open(&Config {
        layers: layers.iter().map(|p| p.to_path_buf()).collect(),
        graphs: vec![graphs.to_path_buf()],
        policy,
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open")
}

/// The whole world with a fresh memory directory.
fn gm(tag: &str) -> (Session, std::path::PathBuf) {
    let (full, graphs) = full().clone();
    let mut s = open_with(&[&full], &graphs, TrustPolicy::permissive());
    let dir = fixture::scratch(tag);
    s.attach_memory(&dir, None).expect("attach");
    (s, dir)
}

/// A player's server (the full head under the player tier) with a memory.
fn player_with(dir: &std::path::Path) -> Session {
    let (full, graphs) = full().clone();
    let (tier, _) = player().clone();
    let mut s = open_with(&[&full, &tier], &graphs, TrustPolicy::permissive());
    s.attach_memory(dir, None).expect("attach");
    s
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn remember(s: &mut Session, args: Value) -> Value {
    call_mut(s, "remember", args.clone()).unwrap_or_else(|e| panic!("remember {args}: {e}"))
}

fn refused(s: &mut Session, args: Value) -> String {
    let before = journal_len(s);
    let e = match call_mut(s, "remember", args.clone()) {
        Err(e) => e,
        Ok(v) => panic!("remember {args}: answered {v}"),
    };
    assert_eq!(journal_len(s), before, "a refusal wrote something: {args}");
    e
}

fn journal_len(s: &Session) -> usize {
    let dir = s.memory.as_ref().unwrap().dir();
    std::fs::read_to_string(dir.join("journal.jsonl"))
        .map(|t| t.lines().count())
        .unwrap_or(0)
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

fn group<'a>(entity: &'a Value, key: &str, field: &str) -> &'a Value {
    entity[key]
        .as_array()
        .and_then(|a| a.iter().find(|g| g["field"] == field))
        .unwrap_or_else(|| panic!("no {key} group {field} in {entity}"))
}

fn ids(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    out.sort();
    out
}

#[test]
fn a_server_without_a_memory_directory_has_no_remember_tool() {
    let (full, graphs) = full().clone();
    let mut s = open_with(&[&full], &graphs, TrustPolicy::permissive());
    let list = tool_list_for(&s);
    let tools: Vec<&str> = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        ["overview", "query", "browse", "get", "find", "scene"]
    );
    assert!(
        !list.to_string().contains("remember"),
        "a read-only server does not mention it"
    );
    assert!(!ros_madair_mcp::tools::instructions_for(&s).contains("remember"));
    let e = call_mut(&mut s, "remember", json!({"facts": []})).unwrap_err();
    assert!(e.contains("read-only"), "{e}");
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "remember", "arguments": {"facts": [{"about": person(1), "set": {"epithet": "x"}}]}}})
    .to_string();
    for reply in [
        handle_line(&s, &line).unwrap(),
        handle_line_mut(&mut s, &line).unwrap(),
    ] {
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
        assert!(
            reply["error"]["message"]
                .as_str()
                .unwrap()
                .contains("unknown tool"),
            "{reply}"
        );
    }
    assert!(ok(&s, "overview", json!({})).get("memory").is_none());
    // With one, the tool is listed last and the read tools say how they mark.
    let (s, _) = gm("mem-list");
    let list = tool_list_for(&s);
    let tools = list["tools"].as_array().unwrap();
    assert_eq!(tools.last().unwrap()["name"], "remember");
    // …said once, on `remember` itself, not repeated on every read tool.
    let said = tools.last().unwrap()["description"].as_str().unwrap();
    assert!(
        said.contains("Every read marks what came from here \"remembered\""),
        "{said}"
    );
    assert!(
        said.contains("\"list\": true") && said.contains("your OWN earlier entries"),
        "{said}"
    );
    assert!(ros_madair_mcp::tools::instructions_for(&s).contains("cannot retract"));
}

/// One more participant of a base event: the base's participants stay, every
/// read sees the new one, and each read says which is whose.
#[test]
fn a_remembered_link_sits_beside_the_base_links_and_is_marked_everywhere() {
    let (mut s, _) = gm("mem-link");
    let before = ok(
        &s,
        "query",
        json!({"model": "event", "where": {"has_link": {"path": "participants", "target": person(2)}}}),
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": event(1), "set": {"participants": "Maera Tolland"}, "note": "Ysolde said so"}]}),
    );
    let tile = v["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        v["remembered"][0]["tiles"][0]["fields"],
        json!({"participants": {"id": person(3), "name": "Maera Tolland"}}),
        "{v}"
    );
    assert_eq!(
        v["remembered"][0]["name"], "The Burning of Cael Tower",
        "{v}"
    );
    assert_eq!(v["memory"]["facts"], 1, "{v}");
    assert!(
        v["memory"]["unsigned"]
            .as_str()
            .unwrap()
            .contains("not signed"),
        "{v}"
    );
    assert!(v["memory"]["ms"]["emit"].as_f64().unwrap() > 0.0, "{v}");
    // The base's links are all still there (a contributing layer adds).
    let after = ok(
        &s,
        "query",
        json!({"model": "event", "where": {"has_link": {"path": "participants", "target": person(2)}}}),
    );
    assert_eq!(ids(&after), ids(&before));
    assert!(ids(&after).contains(&event(1)));
    // …and the remembered one is found, marked as resting on a remembered fact.
    let q = ok(
        &s,
        "query",
        json!({"model": "event", "where": {"has_link": {"path": "participants", "target": person(3)}}}),
    );
    assert_eq!(ids(&q), [event(1), event(2)], "{q}");
    let row = |id: String| {
        q["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(row(event(1))["remembered"], "facts", "{q}");
    assert!(
        row(event(2)).get("remembered").is_none(),
        "the Moot is canon: {q}"
    );
    // `get`: the record's name is the base's (restated), all three participants, and the remembered one listed.
    let g = ok(&s, "get", json!({"id": event(1)}));
    assert_eq!(g["name"], "The Burning of Cael Tower", "{g}");
    let people = g["record"]["participants_group"].to_string();
    for p in [person(2), person(4), person(3)] {
        assert!(people.contains(&p), "{g}");
    }
    // Every remembered fact says when it was remembered (UTC).
    let mut marked = g["remembered"].clone();
    let at = marked["facts"][0]
        .as_object_mut()
        .unwrap()
        .remove("at")
        .unwrap_or_default();
    assert!(
        at.as_str()
            .is_some_and(|t| t.len() == 20 && t.ends_with('Z')),
        "{g}"
    );
    assert_eq!(
        marked,
        json!({"facts": [{"tile": tile, "fields": {"participants": {"id": person(3), "name": "Maera Tolland"}}, "note": "Ysolde said so"}]}),
        "{g}"
    );
    // `scene`, from both ends: the link is marked on the event and on Maera.
    let sc = ok(&s, "scene", json!({"about": [event(1)]}));
    let to = group(&sc["entities"][0], "links", "participants")["to"]
        .as_array()
        .unwrap();
    assert_eq!(to.len(), 3, "{sc}");
    let mark = |name: &str| {
        to.iter()
            .find(|t| t["name"] == name)
            .unwrap()
            .get("remembered")
            .cloned()
    };
    assert_eq!(mark("Maera Tolland"), Some(json!("link")), "{sc}");
    assert_eq!(mark("Brannoc Vale"), None, "{sc}");
    assert_eq!(
        sc["entities"][0]["remembered"]["facts"][0]["tile"],
        tile.as_str(),
        "{sc}"
    );
    let sc = ok(&s, "scene", json!({"about": "Maera Tolland"}));
    let from = group(&sc["entities"][0], "linked_from", "participants")["from"]
        .as_array()
        .unwrap();
    let burning = from
        .iter()
        .find(|t| t["name"] == "The Burning of Cael Tower")
        .unwrap_or_else(|| panic!("{sc}"));
    assert_eq!(burning["remembered"], "link", "{sc}");
    assert!(
        from.iter()
            .find(|t| t["name"] == "The Ferrymen's Moot")
            .unwrap()
            .get("remembered")
            .is_none(),
        "{sc}"
    );
    // The event's date is canon, so the timeline entry is not marked.
    let entry = sc["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["what"] == "The Burning of Cael Tower")
        .unwrap();
    assert!(entry.get("remembered").is_none(), "{sc}");
    assert!(
        sc["entities"][0].get("remembered").is_none(),
        "nothing was remembered ON Maera: {sc}"
    );
    // `find` marks the event too.
    let f = ok(&s, "find", json!({"name": "The Burning of Cael Tower"}));
    assert_eq!(
        (&f["status"], &f["candidates"][0]["remembered"]),
        (&json!("unique"), &json!("facts")),
        "{f}"
    );
    assert_eq!(ok(&s, "overview", json!({}))["memory"]["facts"], 1);
    // The same fact again is the same tile: nothing grows.
    let again = remember(
        &mut s,
        json!({"facts": [{"about": event(1), "set": {"participants": [person(3)]}}]}),
    );
    assert_eq!(again["remembered"][0]["tiles"][0]["tile"], tile.as_str());
    assert_eq!(again["memory"]["facts"], 1);
    // Forgetting it puts the view back to the base's; a base tile cannot be forgotten.
    let v = remember(&mut s, json!({"forget": [tile]}));
    assert_eq!(v["memory"]["facts"], 0, "{v}");
    let q = ok(
        &s,
        "query",
        json!({"model": "event", "where": {"has_link": {"path": "participants", "target": person(3)}}}),
    );
    assert_eq!(ids(&q), [event(2)], "{q}");
    assert!(ok(&s, "get", json!({"id": event(1)}))
        .get("remembered")
        .is_none());
    let base_tile = format!("30{}", &event(1)[2..]);
    let e = refused(&mut s, json!({"forget": [base_tile]}));
    assert!(
        e.contains("not a remembered fact") && e.contains("cannot be retracted"),
        "{e}"
    );
}

/// A new record, its fields in several groups, a link to a base record and a
/// date: found by name, on the timeline of what it links to, marked as a
/// remembered record; and all still there after the server is reopened.
#[test]
fn a_remembered_record_is_found_linked_dated_and_survives_a_restart() {
    let (mut s, dir) = gm("mem-new");
    let v = remember(
        &mut s,
        json!({"facts": [{
            "about": {"new": {"model": {"guess": "event"}, "name": "The Night Crossing", "description": "Told by the ferryman."}},
            "set": {"when": "0812-04", "took_place_at": "Marrow Ford", "participants": [person(4), "Dunmor Hale"], "kind": {"guess": "meeting"}, "account": "Three boats crossed without lamps."}
        }]}),
    );
    let new = &v["remembered"][0];
    assert_eq!(
        (&new["new_record"], &new["model"], &new["name"]),
        (&json!(true), &json!("Event"), &json!("The Night Crossing")),
        "{v}"
    );
    assert_eq!(
        new["tiles"].as_array().unwrap().len(),
        5,
        "one tile per field group: {v}"
    );
    let id = new["id"].as_str().unwrap().to_string();
    let check = |s: &Session| {
        let f = ok(s, "find", json!({"name": "the night crossing"}));
        assert_eq!(f["status"], "unique", "{f}");
        assert_eq!(
            (&f["candidates"][0]["id"], &f["candidates"][0]["remembered"]),
            (&json!(id), &json!("record")),
            "{f}"
        );
        // Text in a remembered field is searchable, and a date condition matches.
        let f = ok(
            s,
            "find",
            json!({"name": "boats without lamps", "model": "event"}),
        );
        assert_eq!(names(&f["candidates"]), ["The Night Crossing"], "{f}");
        let q = ok(
            s,
            "query",
            json!({"model": "event", "where": {"range": {"path": "when", "in": "0812"}}}),
        );
        assert_eq!(
            ids(&q),
            {
                let mut v = vec![event(2), event(6), id.clone()];
                v.sort();
                v
            },
            "{q}"
        );
        assert_eq!(
            q["results"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .unwrap()["remembered"],
            "record",
            "{q}"
        );
        // A concept facet counts it with the base's meetings.
        let q = ok(
            s,
            "query",
            json!({"model": "event", "where": {"concept": {"path": "kind", "value": {"guess": "meeting"}}}, "count_only": true}),
        );
        assert_eq!(q["count"], 4, "{q}");
        // On the ford's page: linked from it, on its timeline, both marked.
        let sc = ok(s, "scene", json!({"about": "Marrow Ford"}));
        let from = group(&sc["entities"][0], "linked_from", "took_place_at")["from"]
            .as_array()
            .unwrap();
        assert_eq!(
            from.iter().find(|t| t["id"] == id).unwrap()["remembered"],
            "link",
            "{sc}"
        );
        let entry = sc["timeline"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["what"] == "The Night Crossing")
            .unwrap_or_else(|| panic!("{sc}"));
        assert_eq!(
            (&entry["date"], &entry["remembered"]),
            (&json!("0812-04"), &json!(true)),
            "{sc}"
        );
        let skirmish = sc["timeline"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["what"] == "Skirmish at Marrow Ford")
            .unwrap();
        assert!(skirmish.get("remembered").is_none(), "{sc}");
        // Its own page says the record itself is remembered.
        let sc = ok(s, "scene", json!({"about": [id]}));
        let e = &sc["entities"][0];
        assert_eq!(e["remembered"]["record"], true, "{sc}");
        assert_eq!(e["description"], "Told by the ferryman.", "{sc}");
        assert_eq!(e["fields"]["kind"], "Meeting", "{sc}");
        assert_eq!(
            names(&group(e, "links", "participants")["to"]),
            ["Ysolde Marr", "Dunmor Hale"],
            "{sc}"
        );
        let mut memory = ok(s, "overview", json!({}))["memory"].clone();
        // The field list has its own test.
        assert!(
            memory.as_object_mut().unwrap().remove("fields").is_some(),
            "the field list is on unless turned off"
        );
        assert_eq!(
            memory,
            json!({"facts": 5, "records": 1,
            "note": "your own layer over the base (`remember`). The record counts above include what you remembered; answers mark it \"remembered\".",
            "writable": "every field of every model",
            "unsigned": "the memory layer is not signed (no --memory-key)"})
        );
    };
    check(&s);
    // A second record of that name is refused; the same call again is the same record.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "event", "name": "The Ferrymen's Moot"}}, "set": {"when": "0813"}}]}),
    );
    assert!(e.contains("already exists") && e.contains(&event(2)), "{e}");
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "event", "name": "the night crossing"}}, "set": {"when": "0812-04"}}]}),
    );
    assert_eq!(v["remembered"][0]["id"], id.as_str(), "{v}");
    assert_eq!(v["memory"]["facts"], 5, "{v}");
    // Restart: another server on the same base and the same directory. The
    // directory has one writer, so the first must be gone.
    let e = {
        let (full, graphs) = full().clone();
        let mut other = open_with(&[&full], &graphs, TrustPolicy::permissive());
        other.attach_memory(&dir, None).unwrap_err()
    };
    assert!(e.contains("in use by another server"), "{e}");
    drop(s);
    let (full, graphs) = full().clone();
    let mut s = open_with(&[&full], &graphs, TrustPolicy::permissive());
    s.attach_memory(&dir, None).expect("reattach");
    check(&s);
    // A crash between journal and switch: the overlay is rebuilt from the journal.
    drop(s);
    std::fs::remove_file(dir.join("current")).unwrap();
    let mut s = open_with(&[&full], &graphs, TrustPolicy::permissive());
    s.attach_memory(&dir, None).expect("repair");
    check(&s);
}

/// A single-valued field group: refused without "replace"; with it the
/// remembered value stands in for the base's, the group's other fields are
/// carried over, and forgetting brings the base's value back.
#[test]
fn a_single_valued_field_needs_replace_and_forgetting_restores_the_base() {
    let (head, graphs) = fixture::plain().clone();
    let mut s = open_with(&[&head], &graphs, TrustPolicy::permissive());
    s.attach_memory(&fixture::scratch("mem-single"), None)
        .unwrap();
    let b = fixture::building(2);
    let e = refused(
        &mut s,
        json!({"facts": [{"about": b, "set": {"role": "Gatehouse"}}]}),
    );
    assert!(
        e.contains("single-valued") && e.contains("\"replace\": true"),
        "{e}"
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": b, "set": {"role": "Gatehouse"}, "replace": true}]}),
    );
    let tile = v["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        v["remembered"][0]["tiles"][0]["carried_over"],
        json!(["floors", "keyholder"]),
        "{v}"
    );
    let g = ok(&s, "get", json!({"id": b}));
    assert_eq!(g["record"]["profile"]["role"], "Gatehouse", "{g}");
    assert_eq!(
        g["record"]["profile"]["floors"], 1,
        "the rest of the group is not blanked: {g}"
    );
    assert_eq!(
        g["remembered"]["facts"][0]["fields"],
        json!({"role": "Gatehouse"}),
        "{g}"
    );
    // A correction of one's own fact needs no "replace" of the base again…
    let v = remember(
        &mut s,
        json!({"facts": [{"about": b, "set": {"role": "Toll House", "floors": 2}, "replace": true}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["tile"],
        tile.as_str(),
        "one tile per single-valued group: {v}"
    );
    assert_eq!(v["memory"]["facts"], 1, "{v}");
    let g = ok(&s, "get", json!({"id": b}));
    assert_eq!(
        (
            &g["record"]["profile"]["role"],
            &g["record"]["profile"]["floors"]
        ),
        (&json!("Toll House"), &json!(2)),
        "{g}"
    );
    // …and forgetting it shows the base's own value again.
    remember(&mut s, json!({"forget": [tile]}));
    let g = ok(&s, "get", json!({"id": b}));
    assert_eq!(
        (
            &g["record"]["profile"]["role"],
            &g["record"]["profile"]["floors"]
        ),
        (&json!("Lodge"), &json!(1)),
        "{g}"
    );
    assert!(g.get("remembered").is_none(), "{g}");
    // A value of the wrong type for a number field is refused, not coerced.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": b, "set": {"floors": "two"}, "replace": true}]}),
    );
    assert!(e.contains("number field") && e.contains("\"two\""), "{e}");
}

/// "replaces" corrects one's own list-valued fact (it is forgotten in favour
/// of the new one). Naming an entry of the BASE puts the new value in its
/// place in the caller's view; forgetting that brings the base's back.
#[test]
fn replaces_swaps_a_remembered_fact_for_another() {
    let (mut s, _) = gm("mem-replaces");
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}}]}),
    );
    let tile = v["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        ok(&s, "find", json!({"name": "the Hammer"}))["candidates"][0]["match"],
        "alias"
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Anvil"}, "replaces": tile}]}),
    );
    assert_eq!(v["remembered"][0]["replaced"], json!([tile]), "{v}");
    assert_eq!(v["memory"]["facts"], 1, "{v}");
    assert_eq!(
        ok(&s, "find", json!({"name": "the Hammer"}))["status"],
        "unmatched"
    );
    let f = ok(&s, "find", json!({"name": "the Anvil"}));
    assert_eq!(
        (
            &f["status"],
            &f["candidates"][0]["id"],
            &f["candidates"][0]["remembered"]
        ),
        (&json!("unique"), &json!(person(3)), &json!("facts")),
        "{f}"
    );
    assert_eq!(
        ok(&s, "get", json!({"id": person(3)}))["name"],
        "Maera Tolland"
    );
    let base_tile = format!("10{}", &person(1)[2..]);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(1), "set": {"epithet": "Young Bran"}, "replaces": base_tile}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["tile"],
        base_tile.as_str(),
        "the base entry's own tile id: {v}"
    );
    assert!(
        v["remembered"][0]["tiles"][0]["stands_in_for"]
            .as_str()
            .unwrap()
            .contains("in your view only"),
        "{v}"
    );
    assert!(
        v["remembered"][0].get("replaced").is_none(),
        "nothing remembered was forgotten: {v}"
    );
    let said = |s: &Session, words: &str| {
        ids(&ok(
            s,
            "query",
            json!({"model": "person", "where": {"text": {"query": words}}}),
        ))
    };
    assert_eq!(
        said(&s, "Old Bran"),
        Vec::<String>::new(),
        "the base's entry is stood in for"
    );
    assert_eq!(said(&s, "Young Bran"), [person(1)]);
    assert_eq!(
        ok(&s, "find", json!({"name": "Young Bran"}))["candidates"][0]["id"],
        person(1).as_str()
    );
    remember(&mut s, json!({"forget": [base_tile]}));
    assert_eq!(
        said(&s, "Old Bran"),
        [person(1)],
        "forgetting it brings the base's back"
    );
    assert_eq!(said(&s, "Young Bran"), Vec::<String>::new());
    // An id that is no entry of the record is refused; so is REMOVING a base entry.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": person(1), "set": {"epithet": "Young Bran"}, "replaces": format!("10{}", &person(4)[2..])}]}),
    );
    assert!(e.contains("is not an entry of this record"), "{e}");
    let e = refused(&mut s, json!({"forget": [base_tile]}));
    assert!(
        e.contains("not a remembered fact") && e.contains("cannot be retracted"),
        "{e}"
    );
}

/// Everything is checked before anything is written, and a refusal says why.
#[test]
fn what_does_not_fit_the_models_or_the_vocabulary_is_refused_and_nothing_is_written() {
    let (mut s, _) = gm("mem-refuse");
    for (args, want) in [
        (
            json!({"facts": [{"about": event(1), "set": {"when": "the year of the flood"}}]}),
            "cannot be read as a date",
        ),
        (
            json!({"facts": [{"about": event(1), "set": {"when": 811.5}}]}),
            "cannot be read as a date",
        ),
        (
            json!({"facts": [{"about": event(1), "set": {"account": 7}}]}),
            "takes a non-empty string",
        ),
        (
            json!({"facts": [{"about": event(1), "set": {"participants": "Marrow Ford"}}]}),
            "links to Person records",
        ),
        (
            json!({"facts": [{"about": event(1), "set": {"participants": "Brannoc"}}]}),
            "is not one record",
        ),
        (
            json!({"facts": [{"about": event(1), "set": {"participants": "nobody at all"}}]}),
            "not a record these layers let you read",
        ),
        (
            json!({"facts": [{"about": "Brannoc", "set": {"epithet": "x"}}]}),
            "is not one record",
        ),
        (
            json!({"facts": [{"about": "nobody at all", "set": {"epithet": "x"}}]}),
            "no record 'nobody at all'",
        ),
        (
            json!({"facts": [{"about": event(1), "set": {}}]}),
            "\"set\" is empty",
        ),
        (
            json!({"facts": [{"about": {"new": {"model": "event", "name": "  "}}, "set": {"when": "0812"}}]}),
            "needs a name",
        ),
        (json!({}), "give \"facts\""),
        // One bad fact among good ones refuses the call whole.
        (
            json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}}, {"about": event(1), "set": {"when": "soon"}}]}),
            "facts[1]",
        ),
    ] {
        let e = refused(&mut s, args.clone());
        assert!(e.contains(want), "{args}: {e}");
    }
    // A term that is not in the field's vocabulary is REFUSED, naming the
    // nearest few terms it has (blind game set: it came back as a choice among
    // every term, an invitation to pick a wrong one).
    for value in [
        json!("Wedding"),
        json!({"guess": "Smuggling"}),
        json!(["Battle", "Wedding"]),
    ] {
        let args = json!({"facts": [{"about": event(1), "set": {"kind": value}}]});
        let e = refused(&mut s, args.clone());
        assert!(
            e.contains("is not a term of the vocabulary of 'kind' (3 terms)")
                && e.contains("Nothing was written"),
            "{args}: {e}"
        );
        assert!(
            e.contains("The nearest it has:") && e.contains(&concept(BATTLE)),
            "it names terms with their ids: {e}"
        );
        assert!(!e.contains("needs_choice"), "{e}");
    }
    #[allow(clippy::single_element_loop)]
    // A field that is not one stays a question, and nothing is written.
    for args in [json!({"facts": [{"about": event(1), "set": {"colour of the sky": "red"}}]})] {
        let before = journal_len(&s);
        let v = remember(&mut s, args.clone());
        assert_eq!(v["status"], "needs_choice", "{args}: {v}");
        assert!(
            v["next"].as_str().unwrap().contains("NOTHING WAS WRITTEN"),
            "{v}"
        );
        assert_eq!(journal_len(&s), before);
    }
    assert!(s.memory.as_ref().unwrap().facts().is_empty());
    // A dry run resolves and writes nothing.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": event(1), "set": {"kind": {"guess": "battle"}}}], "dry_run": true}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["fields"],
        json!({"kind": "Battle"}),
        "{v}"
    );
    assert_eq!(v["dry_run"], "nothing was written", "{v}");
    assert_eq!(journal_len(&s), 0);
}

/// The tier holds for writes: nothing lands in an excluded field or model, no
/// remembered fact names or links an excluded record, and no answer after a
/// write holds what the tier withholds.
#[test]
fn a_player_cannot_write_into_or_point_at_what_its_tier_excludes() {
    let dir = fixture::scratch("mem-tier");
    let mut s = player_with(&dir);
    let denied_model =
        format!("denied: model '{G_INFORMANT}' is out of scope for this tier (excluded model)");
    for (args, want) in [
        // The excluded field of a kept record.
        (
            json!({"facts": [{"about": person(2), "set": {"secret_notes": "seen at the ford"}}]}),
            "denied: 'secret_notes' is out of scope for this tier",
        ),
        // A record of the excluded model, by id; a new one of that model.
        (
            json!({"facts": [{"about": informant(1), "set": {"cover": "tinker"}}]}),
            denied_model.as_str(),
        ),
        (
            json!({"facts": [{"about": {"new": {"model": "informant", "name": "Grey Tam"}}, "set": {"cover": "tinker"}}]}),
            denied_model.as_str(),
        ),
        // A link to the excluded record, by its id and by its name.
        (
            json!({"facts": [{"about": person(2), "set": {"handler": informant(1)}}]}),
            "not a record these layers let you read",
        ),
        (
            json!({"facts": [{"about": person(2), "set": {"handler": "Sable Wren"}}]}),
            "not a record these layers let you read",
        ),
    ] {
        let e = refused(&mut s, args.clone());
        assert!(e.contains(want), "{args}: {e}");
        // The refusal names nothing of the excluded record but what the caller sent.
        assert!(
            !e.to_lowercase().contains("pedlar") && !e.to_lowercase().contains("saltpetre"),
            "{e}"
        );
    }
    // The wording for the excluded target is the wording for one that does not exist.
    let gone = refused(
        &mut s,
        json!({"facts": [{"about": person(2), "set": {"handler": "99999999-0000-4000-8000-000000000001"}}]}),
    );
    let hidden = refused(
        &mut s,
        json!({"facts": [{"about": person(2), "set": {"handler": informant(1)}}]}),
    );
    assert_eq!(
        gone.replace("99999999-0000-4000-8000-000000000001", "X"),
        hidden.replace(&informant(1), "X")
    );
    // A fact on the record that links to the excluded one: its name is restated
    // in the overlay, the link to the excluded target is not shown (it is cut),
    // and nothing withheld is in any answer or in the overlay's own files.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(1), "set": {"epithet": "the Landlord"}, "note": "what the ferrymen call him"}]}),
    );
    assert_eq!(v["remembered"][0]["name"], "Brannoc Reed", "{v}");
    let scan = |v: &Value| {
        let text = v.to_string().to_lowercase();
        for token in WITHHELD {
            assert!(!text.contains(token), "the answer holds '{token}': {v}");
        }
    };
    scan(&v);
    for (tool, args) in [
        (
            "scene",
            json!({"about": [person(1)], "hops": 2, "budget": 24000}),
        ),
        ("get", json!({"id": person(1)})),
        ("find", json!({"name": "the Landlord"})),
        (
            "query",
            json!({"model": "person", "facets": [{"link": {"field": "handler"}}]}),
        ),
        ("overview", json!({})),
    ] {
        scan(&ok(&s, tool, args));
    }
    let sc = ok(&s, "scene", json!({"about": "the Landlord"}));
    let e = &sc["entities"][0];
    assert_eq!(e["id"], person(1), "{sc}");
    // The link into the excluded model is cut, with the memory layer on top too.
    assert!(
        e["links"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["field"] != "handler"),
        "{sc}"
    );
    assert!(!sc.to_string().contains(&informant(1)), "{sc}");
    assert!(e["fields"].get("secret_notes").is_none(), "{sc}");
    // Both, in the order of their tiles; the remembered tile's id is of the
    // layer's own (random) namespace, so which comes first is not fixed.
    let mut epithets: Vec<&str> = e["fields"]["epithet"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    epithets.sort_unstable();
    assert_eq!(epithets, ["Old Bran", "the Landlord"], "{sc}");
    let layer = s.memory.as_ref().unwrap().layer().unwrap();
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(&layer).unwrap() {
        let p = entry.unwrap().path();
        if p.is_file() {
            bytes.extend(std::fs::read(&p).unwrap());
        }
    }
    bytes.extend(std::fs::read(dir.join("journal.jsonl")).unwrap());
    // What the overlay restates of the base record's entry row (its render
    // columns) is read through the tier, so it holds nothing withheld either.
    let restated = std::fs::read(dir.join("src").join("restate.json")).unwrap_or_default();
    bytes.extend(restated);
    let text = String::from_utf8_lossy(&bytes).to_lowercase();
    for token in WITHHELD {
        assert!(!text.contains(token), "the memory layer holds '{token}'");
    }
}

/// A key signs every generation; without one the layer is unsigned and the
/// server says so; and a policy that would not open the stack with the layer
/// on it refuses the WRITE, leaving nothing behind.
#[test]
fn the_memory_layer_is_signed_when_a_key_is_given_and_no_policy_is_weakened() {
    let (full, graphs) = full().clone();
    let trust = |s: &Session| -> Vec<String> {
        ok(s, "overview", json!({}))["source"]["layers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["trust"].as_str().unwrap().to_string())
            .collect()
    };
    // Signed.
    let dir = fixture::scratch("mem-signed");
    let key = dir.join("player.key");
    let mut s = open_with(&[&full], &graphs, TrustPolicy::permissive());
    s.attach_memory(&dir.join("memory"), Some(&key)).unwrap();
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}}]}),
    );
    assert!(
        v["memory"].get("unsigned").is_none() && v["memory"]["ms"].get("sign").is_some(),
        "{v}"
    );
    assert_eq!(trust(&s), ["unsigned", "verified"]);
    assert!(
        v["source"]["layers"][1]["signers"]
            .as_array()
            .is_some_and(|k| k.len() == 1),
        "{v}"
    );
    // Tampering with the signed overlay is refused at the next start.
    let layer = s.memory.as_ref().unwrap().layer().unwrap();
    drop(s);
    let victim = std::fs::read_dir(&layer)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("tiles_")
        })
        .unwrap();
    let mut bytes = std::fs::read(&victim).unwrap();
    let n = bytes.len() / 2;
    bytes[n] ^= 0xff;
    std::fs::write(&victim, bytes).unwrap();
    let mut s = open_with(&[&full], &graphs, TrustPolicy::permissive());
    let e = s
        .attach_memory(&dir.join("memory"), Some(&key))
        .unwrap_err();
    assert!(e.contains("does not open with the memory layer"), "{e}");
    // Unsigned, under the permissive policy: it opens, and says what it is.
    let (mut s, _) = gm("mem-unsigned");
    remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}}]}),
    );
    assert_eq!(trust(&s), ["unsigned", "unsigned"]);
    // A strict policy pinned to the publisher's key: an unsigned memory layer
    // would not open under it, and neither would one signed by a key that is
    // not pinned. Either way the WRITE is refused and nothing is left behind.
    let dir = fixture::scratch("mem-strict");
    let signed_base = fixture::scratch("mem-strict-base");
    for entry in std::fs::read_dir(&full).unwrap() {
        let p = entry.unwrap().path();
        std::fs::copy(&p, signed_base.join(p.file_name().unwrap())).unwrap();
    }
    ros_madair_emit::sign_head(&signed_base, &dir.join("publisher.key")).unwrap();
    let signer = |file: &str| {
        let id = ros_madair_emit::SigningIdentity::load_or_create(&dir.join(file)).unwrap();
        ros_madair_format::attest::SignerKey::from_multibase(&id.public_key_multibase()).unwrap()
    };
    let publisher_only = || TrustPolicy::strict([signer("publisher.key")]);
    for key in [None, Some(dir.join("player.key"))] {
        let mut s = open_with(&[&signed_base], &graphs, publisher_only());
        s.attach_memory(&dir.join("memory"), key.as_deref())
            .expect("an empty memory adds no layer");
        let e = refused(
            &mut s,
            json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}}]}),
        );
        assert!(
            e.contains("does not open with the memory layer") && e.contains("NOTHING WAS WRITTEN"),
            "{e}"
        );
        assert!(s.memory.as_ref().unwrap().facts().is_empty());
        assert_eq!(
            ok(&s, "find", json!({"name": "the Hammer"}))["status"],
            "unmatched",
            "the session still reads the base"
        );
        assert!(!dir.join("memory").join("current").exists());
        assert!(std::fs::read_dir(dir.join("memory")).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("gen-")));
    }
    // With the player's key pinned beside the publisher's, it opens, verified.
    let mut s = open_with(
        &[&signed_base],
        &graphs,
        TrustPolicy::strict([signer("publisher.key"), signer("player.key")]),
    );
    s.attach_memory(&dir.join("memory"), Some(&dir.join("player.key")))
        .unwrap();
    remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}}]}),
    );
    assert_eq!(trust(&s), ["verified", "verified"]);
    // On the wire the block goes out whole once, then as an id and the trust:
    // "verified" only when EVERY layer is.
    let line = |id: u32, tool: &str, args: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string()
    };
    let answer = |reply: Value| -> Value {
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let count = json!({"model": "person", "count_only": true});
    let first = answer(handle_line(&s, &line(1, "query", count.clone())).unwrap());
    assert_eq!(
        first["source"]["layers"].as_array().map(Vec::len),
        Some(2),
        "not yet sent in this session: {first}"
    );
    let v = answer(handle_line(&s, &line(2, "query", count.clone())).unwrap());
    assert_eq!(
        v["source"],
        json!({"id": first["source"]["id"], "trust": "verified"}),
        "{v}"
    );
    // A write restacks the layers: the block CHANGED, so the write's own
    // answer carries it whole again, under a new id; then brief.
    let w = answer(
        handle_line_mut(
            &mut s,
            &line(
                3,
                "remember",
                json!({"facts": [{"about": person(5), "set": {"epithet": "the Quiet"}}]}),
            ),
        )
        .unwrap(),
    );
    assert!(
        w["source"]["layers"].is_array() && w["source"]["id"] != first["source"]["id"],
        "{w}"
    );
    let v = answer(handle_line(&s, &line(4, "query", count.clone())).unwrap());
    assert_eq!(
        v["source"],
        json!({"id": w["source"]["id"], "trust": "verified"}),
        "{v}"
    );
    // A stack that is not all verified (an unsigned base under a signed
    // memory layer) is never abbreviated: every answer carries the block
    // whole, with the state of each layer.
    let dir = fixture::scratch("mem-wire-mixed");
    let mut s = open_with(&[&full], &graphs, TrustPolicy::permissive());
    s.attach_memory(&dir.join("memory"), Some(&dir.join("player.key")))
        .unwrap();
    remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}}]}),
    );
    for id in 1..4 {
        let v = answer(handle_line(&s, &line(id, "find", json!({"name": "the Hammer"}))).unwrap());
        let states: Vec<&str> = v["source"]["layers"]
            .as_array()
            .unwrap_or_else(|| panic!("{v}"))
            .iter()
            .map(|l| l["trust"].as_str().unwrap())
            .collect();
        assert_eq!(states, ["unsigned", "verified"], "{v}");
        assert!(v["source"].get("trust").is_none(), "{v}");
    }
}

/// Blind game set: all three players sent `"replace": true` for a move of
/// house; the field holds a list, the flag did nothing and the answer did not
/// mention it. On a list field it now replaces the layer's OWN earlier entries
/// and says, by field name, what it did and what it could not do.
#[test]
fn replace_on_a_list_field_replaces_ones_own_entries_and_says_what_it_did() {
    let (mut s, _) = gm("mem-replace-list");
    // (Sorted: remembered tiles have ids of the layer's own random namespace,
    // and the order of a link list follows the tiles'.)
    let homes = |s: &Session| {
        let mut h = names(
            &group(
                &ok(s, "scene", json!({"about": [person(4)]}))["entities"][0],
                "links",
                "lives_in",
            )["to"],
        );
        h.sort();
        h
    };
    assert_eq!(homes(&s), ["Marrow Ford"]);
    // The base's entry cannot be retracted: said, and the value is added.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(4), "set": {"lives_in": "Greywatch"}, "replace": true}]}),
    );
    let first = v["remembered"][0]["tiles"][0].clone();
    let said = first["replace"]
        .as_str()
        .unwrap_or_else(|| panic!("the flag is answered: {v}"));
    assert!(
        said.contains("NOT applied")
            && said.contains("'lives_in' holds a list")
            && said.contains("cannot be retracted"),
        "{said}"
    );
    assert!(v["remembered"][0].get("replaced").is_none(), "{v}");
    assert_eq!(homes(&s), ["Greywatch", "Marrow Ford"]);
    // A second move: one's own Greywatch goes, the base's Marrow Ford stays.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(4), "set": {"lives_in": "Hollowmere"}, "replace": true}]}),
    );
    let said = v["remembered"][0]["tiles"][0]["replace"].as_str().unwrap();
    assert!(
        said.contains("REMOVED your 1 earlier entry")
            && said.contains("lives_in: Greywatch")
            && said.contains("the base's 1 cannot be retracted"),
        "{said}"
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["removed"][0]["tile"], first["tile"],
        "{v}"
    );
    assert_eq!(
        v["remembered"][0]["replaced"],
        json!([first["tile"]]),
        "{v}"
    );
    assert_eq!(v["memory"]["facts"], 1, "{v}");
    assert_eq!(homes(&s), ["Hollowmere", "Marrow Ford"]);
    // Without the flag a list field gains the value, as before, and says nothing.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(4), "set": {"lives_in": "Cael Tower"}}]}),
    );
    assert!(
        v["remembered"][0]["tiles"][0].get("replace").is_none(),
        "{v}"
    );
    assert_eq!(homes(&s).len(), 3);
    // On a record with no entry at all, and on a new record: nothing to replace, said so.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"member_of": "The Ferrymen"}, "replace": true}]}),
    );
    assert!(
        v["remembered"][0]["tiles"][0]["replace"]
            .as_str()
            .unwrap()
            .starts_with("nothing to replace"),
        "{v}"
    );
    // A dry run says the same and writes nothing.
    let before = journal_len(&s);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(4), "set": {"lives_in": "Greywatch"}, "replace": true}], "dry_run": true}),
    );
    assert!(
        v["remembered"][0]["tiles"][0]["replace"]
            .as_str()
            .unwrap()
            .contains("REMOVED your 2 earlier entries"),
        "{v}"
    );
    assert_eq!(journal_len(&s), before);
    assert_eq!(homes(&s).len(), 3);
}

/// Blind game set R8: there was no way to see what the memory layer holds.
/// `"list": true` reads it back: own facts only, oldest first, with tile ids,
/// notes and dates, a page at a time, and it writes nothing.
#[test]
fn list_reads_back_what_was_remembered_a_page_at_a_time() {
    let (mut s, _) = gm("mem-listing");
    let v = remember(&mut s, json!({"list": true}));
    assert_eq!((&v["facts"], &v["total"]), (&json!([]), &json!(0)), "{v}");
    let a = remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}, "note": "Ysolde said so"}]}),
    );
    let b = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "event", "name": "The Night Crossing"}},
        "set": {"when": "0812-04", "took_place_at": "Marrow Ford"}}]}),
    );
    let before = journal_len(&s);
    let v = remember(&mut s, json!({"list": true}));
    let facts = v["facts"].as_array().unwrap();
    assert_eq!((facts.len(), &v["total"]), (3, &json!(3)), "{v}");
    assert!(v.get("more").is_none(), "{v}");
    // Oldest first; each with what `forget` takes, whose it is about, and when.
    assert_eq!(
        facts[0]["tile"], a["remembered"][0]["tiles"][0]["tile"],
        "{v}"
    );
    assert_eq!(
        facts[0]["about"],
        json!({"id": person(3), "name": "Maera Tolland", "model": "Person"}),
        "{v}"
    );
    assert_eq!(
        (&facts[0]["fields"], &facts[0]["note"]),
        (&json!({"epithet": "the Hammer"}), &json!("Ysolde said so")),
        "{v}"
    );
    let at = facts[0]["at"].as_str().unwrap();
    assert!(
        at.len() == 20
            && at.ends_with('Z')
            && at.as_bytes()[10] == b'T'
            && at > "2025-01-01T00:00:00Z",
        "an ISO date-time: {at}"
    );
    assert_eq!(facts[1]["about"]["new_record"], true, "{v}");
    assert_eq!(facts[1]["about"]["id"], b["remembered"][0]["id"], "{v}");
    let fields: Vec<Value> = facts[1..].iter().map(|f| f["fields"].clone()).collect();
    assert!(fields.contains(&json!({"when": "0812-04"})), "{v}");
    assert!(
        fields
            .iter()
            .any(|f| f["took_place_at"]["name"] == "Marrow Ford"),
        "{v}"
    );
    // Nothing of the base is listed, and nothing was written.
    assert!(!v["facts"].to_string().contains("Old Bran"), "{v}");
    assert_eq!(journal_len(&s), before);
    // Paged.
    let v = remember(&mut s, json!({"list": true, "limit": 2}));
    assert_eq!(
        (
            v["facts"].as_array().unwrap().len(),
            &v["more"],
            &v["next_offset"]
        ),
        (2, &json!(1), &json!(2)),
        "{v}"
    );
    let v = remember(&mut s, json!({"list": true, "limit": 2, "offset": 2}));
    assert_eq!(v["facts"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["facts"][0]["tile"], facts[2]["tile"], "{v}");
    assert!(v.get("more").is_none(), "{v}");
    assert_eq!(
        remember(&mut s, json!({"list": true, "offset": 9}))["facts"],
        json!([])
    );
    // A forgotten fact is gone from the list.
    remember(&mut s, json!({"forget": [facts[0]["tile"]]}));
    assert_eq!(remember(&mut s, json!({"list": true}))["total"], 2);
    // It is a read: not to be mixed with a write, and paging means nothing to a write.
    assert!(
        refused(&mut s, json!({"list": true, "forget": [facts[1]["tile"]]}))
            .contains("writes nothing")
    );
    assert!(refused(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "x"}}], "limit": 3})
    )
    .contains("page a \"list\""));
}

/// `missing` reads the layers as they compose: a value remembered on a base
/// record means the record is no longer missing it, and forgetting brings
/// that back; a player's tier refuses the field it excludes.
#[test]
fn missing_sees_remembered_values_and_respects_the_tier() {
    let (mut s, _) = gm("mem-missing");
    let missing = |s: &Session, field: &str| {
        ids(&ok(
            s,
            "query",
            json!({"model": "person", "where": {"missing": {"path": field}}}),
        ))
    };
    assert_eq!(missing(&s, "epithet"), [person(2), person(3), person(5)]);
    assert_eq!(missing(&s, "born"), [person(3), person(5)]);
    assert_eq!(missing(&s, "member_of"), [person(2), person(3), person(5)]);
    let v = remember(
        &mut s,
        json!({"facts": [
        {"about": person(3), "set": {"epithet": "the Hammer", "born": "0780", "member_of": "The Ferrymen"}}]}),
    );
    assert_eq!(missing(&s, "epithet"), [person(2), person(5)]);
    assert_eq!(missing(&s, "born"), [person(5)]);
    assert_eq!(missing(&s, "member_of"), [person(2), person(5)]);
    let tiles: Vec<Value> = v["remembered"][0]["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["tile"].clone())
        .collect();
    remember(&mut s, json!({"forget": tiles}));
    assert_eq!(missing(&s, "epithet"), [person(2), person(3), person(5)]);
    assert_eq!(missing(&s, "born"), [person(3), person(5)]);
    // An event with no kind (a term field) and a date that could not be
    // indexed: the record HAS a value there, whatever a date condition sees.
    let q = ok(
        &s,
        "query",
        json!({"model": "event", "where": {"missing": {"path": "kind"}}}),
    );
    assert_eq!(ids(&q), [event(6)], "{q}");
    let q = ok(
        &s,
        "query",
        json!({"model": "event", "count_only": true, "where": {"missing": {"path": "when"}}}),
    );
    assert_eq!(q["count"], 0, "'some night after rain' is a value: {q}");
    // The player: the excluded field is refused (not "everyone is missing it"),
    // and only one person shows as having no handler... which is also refused
    // nowhere: `handler` is kept, its target model is what is excluded.
    let mut p = player_with(&fixture::scratch("mem-missing-tier"));
    for kind in ["missing", "has_value"] {
        let e = call(&p, "query", json!({"model": "person", "count_only": true, "where": {kind: {"path": "secret_notes"}}})).unwrap_err();
        assert!(
            e.contains("denied: 'secret_notes' is out of scope for this tier"),
            "{e}"
        );
        assert!(!e.to_lowercase().contains("saltpetre"), "{e}");
    }
    assert_eq!(missing(&p, "epithet"), [person(2), person(3), person(5)]);
    remember(
        &mut p,
        json!({"facts": [{"about": person(5), "set": {"epithet": "the Quiet"}}]}),
    );
    assert_eq!(missing(&p, "epithet"), [person(2), person(3)]);
}

/// Over the protocol: listed, callable, and the same session reads its write.
#[test]
fn remember_over_the_protocol() {
    let (mut s, _) = gm("mem-proto");
    let line = |id: u32, tool: &str, args: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string()
    };
    let list = handle_line_mut(
        &mut s,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string(),
    )
    .unwrap();
    assert_eq!(
        list["result"]["tools"].as_array().unwrap().len(),
        7,
        "{list}"
    );
    let reply = handle_line_mut(
        &mut s,
        &line(
            2,
            "remember",
            json!({"facts": [{"about": place(5), "set": {"kind": "Inn"}}]}),
        ),
    )
    .unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let reply = handle_line_mut(&mut s, &line(3, "find", json!({"name": "the inn"}))).unwrap();
    let v: Value =
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        names(&v["candidates"]),
        ["The Gilded Eel", "Greywatch"],
        "{v}"
    );
    assert_eq!(v["candidates"][1]["remembered"], "facts", "{v}");
    let reply = handle_line_mut(
        &mut s,
        &line(
            4,
            "remember",
            json!({"facts": [{"about": place(5), "set": {"kind": 3}}]}),
        ),
    )
    .unwrap();
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    let init = handle_line_mut(
        &mut s,
        &json!({"jsonrpc": "2.0", "id": 5, "method": "initialize", "params": {}}).to_string(),
    )
    .unwrap();
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("REMEMBERS"),
        "{init}"
    );
}

/// `--memory-fields` (on unless turned off): `overview` lists every readable
/// model's fields with type, one or several, and what a link points at; a
/// tiered server lists no excluded model, no field of an excluded nodegroup,
/// and names no excluded model as a link's target.
#[test]
fn overview_lists_every_models_fields_and_the_tier_holds() {
    let (mut s, _) = gm("mem-fields");
    let v = ok(&s, "overview", json!({}));
    let fields = &v["memory"]["fields"];
    let models = fields["models"]
        .as_object()
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(
        models.keys().map(String::as_str).collect::<Vec<_>>(),
        ["Event", "Group", "Informant", "Person", "Place", "Rule"],
        "{fields}"
    );
    // Every field of the model: alias, type, `+` for a
    // group a record holds several of, and the target of a link.
    assert_eq!(
        models["Person"],
        "born date+; epithet text+; handler links+ > Informant; label text+; lives_in links+ > Place; member_of links+ > Group; role terms+; secret_notes text+",
        "{fields}"
    );
    assert_eq!(models["Event"], "account text+; kind terms+; label text+; participants links+ > Person; took_place_at links+ > Place; when date+", "{fields}");
    assert!(
        fields["how_to_read"]
            .as_str()
            .unwrap()
            .contains("\"replace\": true"),
        "{fields}"
    );
    // The instructions say where it is.
    assert!(ros_madair_mcp::tools::instructions_for(&s).contains("\"memory\".\"fields\""));
    println!(
        "field list, fixture world (6 models): {} bytes",
        fields.to_string().len()
    );
    // Turned off: not in `overview`, not in the instructions; the rest of the block stands.
    s.memory_fields = false;
    let off = ok(&s, "overview", json!({}));
    assert!(
        off["memory"].get("fields").is_none() && off["memory"]["writable"].is_string(),
        "{off}"
    );
    assert!(!ros_madair_mcp::tools::instructions_for(&s).contains("\"memory\".\"fields\""));
    drop(s);

    // A player's tier: no `Informant` model, no `secret_notes`.
    let p = player_with(&fixture::scratch("mem-fields-tier"));
    let v = ok(&p, "overview", json!({}));
    let fields = &v["memory"]["fields"];
    let models = fields["models"]
        .as_object()
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(
        models.keys().map(String::as_str).collect::<Vec<_>>(),
        ["Event", "Group", "Person", "Place", "Rule"],
        "{fields}"
    );
    // The link field stays (it is not in an excluded nodegroup) but its
    // target, an excluded model, is not named.
    assert_eq!(
        models["Person"], "born date+; epithet text+; handler links+; label text+; lives_in links+ > Place; member_of links+ > Group; role terms+",
        "{fields}"
    );
    let text = fields.to_string().to_lowercase();
    for withheld in [
        "informant",
        "secret",
        "cover",
        "watches",
        G_INFORMANT,
        "pedlar",
        "saltpetre",
    ] {
        assert!(
            !text.contains(&withheld.to_lowercase()),
            "the field list names '{withheld}': {fields}"
        );
    }
}

/// `--memory-text-cap` (EXPERIMENTAL; no cap unless given): free text over
/// the cap is refused, naming the cap and pointing at structured fields;
/// names keep their own, longer limit; what only NAMES an existing value is
/// not capped.
#[test]
fn the_text_cap_refuses_prose_and_spares_names() {
    let (mut s, _) = gm("mem-cap");
    let long = "A ruined tower above the ford, burned in the autumn of 0811.";
    // No cap unless asked for: prose is taken, and nothing mentions a cap.
    assert!(s.memory_text_cap.is_none());
    remember(
        &mut s,
        json!({"facts": [{"about": event(1), "set": {"account": long}, "note": "as the warden told it at the ford"}]}),
    );
    remember(
        &mut s,
        json!({"facts": [{"about": person(5), "set": {"epithet": "the Quiet One of Marrow Ford"}}]}),
    );
    assert!(ok(&s, "overview", json!({}))["memory"]
        .get("text_cap")
        .is_none());
    assert!(!ros_madair_mcp::tools::instructions_for(&s).contains("TEXT CAP"));

    s.memory_text_cap = Some(10);
    let cap = ok(&s, "overview", json!({}))["memory"]["text_cap"].clone();
    assert_eq!(
        (
            cap["experimental"].clone(),
            cap["free_text_chars"].clone(),
            cap["name_chars"].clone()
        ),
        (json!(true), json!(10), json!(60)),
        "{cap}"
    );
    let said = ros_madair_mcp::tools::instructions_for(&s);
    assert!(
        said.contains("EXPERIMENTAL TEXT CAP")
            && said.contains("longer than 10 characters")
            && said.contains("up to 60"),
        "{said}"
    );

    // A text field's value: refused with the cap and where to put it instead.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": person(2), "set": {"epithet": "the Warden of the Ford"}}]}),
    );
    assert!(
        e.contains("facts[0].set.epithet")
            && e.contains("22 characters of free text")
            && e.contains("at most 10"),
        "{e}"
    );
    assert!(
        e.contains("--memory-text-cap; experimental")
            && e.contains("STRUCTURED fields")
            && e.contains("\"memory\".\"fields\"")
            && e.contains("Nothing was written"),
        "{e}"
    );
    // At the cap exactly, counted in characters (not bytes) after trimming: taken.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(2), "set": {"epithet": "  Súil Ghéar "}, "note": "the smith"}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["fields"]["epithet"], "Súil Ghéar",
        "{v}"
    );
    // A note and a new record's description are free text too.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"born": "0780"}, "note": "Ysolde said so at the Moot"}]}),
    );
    assert!(
        e.contains("facts[0].note: the note is 26 characters of free text"),
        "{e}"
    );
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "event", "name": "The Night Crossing", "description": "Told by the ferryman."}}, "set": {"when": "0812-04"}}]}),
    );
    assert!(
        e.contains("facts[0].about.new.description") && e.contains("at most 10"),
        "{e}"
    );
    // One long fact refuses the whole call, as every refusal does.
    refused(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"born": "0780"}}, {"about": person(3), "set": {"epithet": "the Smith of Hollowmere"}}]}),
    );

    // A new record's NAME keeps the longer limit, and no more.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "event", "name": "The Night Crossing of the Marrow"}}, "set": {"when": "0812-04", "kind": "Meeting", "took_place_at": "Marrow Ford"}}]}),
    );
    assert_eq!(
        v["remembered"][0]["name"], "The Night Crossing of the Marrow",
        "{v}"
    );
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "event", "name": "The night the ferrymen crossed the Marrow in the rain and nobody saw them"}}, "set": {"when": "0812-04"}}]}),
    );
    assert!(
        e.contains("facts[0].about.new.name")
            && e.contains("73 characters")
            && e.contains("at most 60")
            && e.contains("--memory-name-cap"),
        "{e}"
    );
    s.memory_name_cap = 20;
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "event", "name": "The Second Night Crossing"}}, "set": {"when": "0812-05"}}]}),
    );
    assert!(e.contains("at most 20"), "{e}");
    s.memory_name_cap = 60;

    // Not capped: what names something that exists. A link target and a term
    // by a name longer than the cap, and the text that picks an entry.
    remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"lives_in": "The Gilded Eel", "member_of": "The Ferrymen"}}]}),
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": event(1), "entry": {"account": long}, "set": {"account": "Burned"}}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["fields"]["account"], "Burned",
        "{v}"
    );
    // The cap is on the write, not on what is already there: text written
    // before the cap is still read back.
    let listed = remember(&mut s, json!({"list": true}));
    assert!(
        listed.to_string().contains("the Quiet One of Marrow Ford"),
        "{listed}"
    );
}

/// How a name field is told from a note field under the text cap: by the
/// model's descriptor function where it has one, else by the alias `name`.
#[test]
fn a_name_field_is_the_descriptors_or_the_one_called_name() {
    use fixture::{model, F};
    let g = "c7000000-0000-4000-8000-0000000000a0";
    let doc = |with_function: bool| {
        let mut doc = model(
            g,
            "Thing",
            "E22_Human-Made_Object",
            &[
                F("name", "Name", "string", None, None, json!({})),
                F("title", "Title", "string", None, None, json!({})),
                F(
                    "description",
                    "Description",
                    "string",
                    None,
                    None,
                    json!({}),
                ),
                F("weight", "Weight", "number", None, None, json!({})),
            ],
        );
        if with_function {
            doc["graph"][0]["functions_x_graphs"] = json!([{"config": {"descriptor_types": {
                "name": {"nodegroup_id": fixture::ng(g, 2), "string_template": "<Title>"},
                "description": {"nodegroup_id": fixture::ng(g, 3), "string_template": "<Description>"}}},
                "function_id": "60000000-0000-0000-0000-000000000001", "graph_id": g, "id": "c7000000-0000-4000-8000-0000000000f1"}]);
        }
        let dir = fixture::scratch(if with_function {
            "name-field-fn"
        } else {
            "name-field"
        });
        std::fs::write(dir.join("thing.json"), doc.to_string()).unwrap();
        let graph = ros_madair_mcp::session::load_graphs(&[dir])
            .expect("graph")
            .remove(0);
        ros_madair_mcp::session::Model::from_graph(
            graph,
            &ros_madair_handlers::default_registry(),
            None,
            &[],
        )
    };
    let names = |m: &ros_madair_mcp::session::Model| -> Vec<String> {
        m.fields
            .iter()
            .filter(|f| ros_madair_mcp::memory::is_name_field(m, f))
            .map(|f| f.alias.clone())
            .collect()
    };
    // No descriptor function (the name arrives rendered in the data): the alias decides.
    assert_eq!(names(&doc(false)), ["name"]);
    // A descriptor function: the field its `name` template draws on, and only that.
    assert_eq!(names(&doc(true)), ["title"]);
}
