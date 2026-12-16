// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reasons on retractions (`docs/design/schema-realignment.md`, stage 1): a
//! fact that is forgotten or replaced is kept as history with the writer's
//! `because`, readable by its owner (also after a restart) and by a reader of
//! the layer in a stack; it is in no query, facet, `find` or `scene`; a live
//! fact that replaced something carries one short marker; a new record whose
//! name a record of ANOTHER model has is refused; the tier holds for reasons
//! and for the refusal; and a layer emitted before all this still opens.

use std::path::{Path, PathBuf};

use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut, instructions_for, tool_list_for};
use serde_json::{json, Value};

use crate::fixture;
use crate::scene_world as world;
use world::*;

fn try_open(layers: &[&Path], graphs: &Path) -> Result<Session, String> {
    Session::open(&Config {
        layers: layers.iter().map(|p| p.to_path_buf()).collect(),
        graphs: vec![graphs.to_path_buf()],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
}

fn open(layers: &[&Path], graphs: &Path) -> Session {
    try_open(layers, graphs).expect("open")
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn remember(s: &mut Session, args: Value) -> Value {
    call_mut(s, "remember", args.clone()).unwrap_or_else(|e| panic!("remember {args}: {e}"))
}

fn refused(s: &mut Session, args: Value) -> String {
    match call_mut(s, "remember", args.clone()) {
        Err(e) => e,
        Ok(v) => panic!("remember {args} was not refused: {v}"),
    }
}

fn tile_of(answer: &Value) -> String {
    answer["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap_or_else(|| panic!("no tile in {answer}"))
        .to_string()
}

fn label_of(s: &Session, layer: usize) -> String {
    ok(s, "overview", json!({}))["source"]["layers"][layer]["layer"]
        .as_str()
        .unwrap()
        .to_string()
}

fn is_time(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|t| t.len() == 20 && t.ends_with('Z') && t.as_bytes()[10] == b'T')
}

fn ids(answer: &Value) -> Vec<String> {
    answer["results"]
        .as_array()
        .map(|r| {
            r.iter()
                .map(|x| x["id"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// One agent's memory layer over `base`, written by `calls` in order (a
/// `"$0"`, `"$1"`, … in a call stands for the first tile id the call of that
/// index answered with). Returns the emitted head and the memory directory;
/// the writing server is gone when this returns.
fn memory_layer(
    base: &[&Path],
    graphs: &Path,
    tag: &str,
    name: &str,
    calls: &[Value],
) -> (PathBuf, PathBuf) {
    let dir = fixture::scratch(tag);
    let memory = dir.join("memory");
    let mut s = open(base, graphs);
    s.attach_memory_named(&memory, Some(&dir.join("agent.key")), Some(name))
        .expect("attach");
    let mut tiles: Vec<String> = Vec::new();
    for call in calls {
        let mut text = call.to_string();
        for (i, t) in tiles.iter().enumerate() {
            text = text.replace(&format!("${i}"), t);
        }
        let answer = remember(&mut s, serde_json::from_str(&text).unwrap());
        tiles.push(
            answer["remembered"][0]["tiles"][0]["tile"]
                .as_str()
                .unwrap_or("-")
                .to_string(),
        );
    }
    let head = s
        .memory
        .as_ref()
        .unwrap()
        .layer()
        .expect("a layer with facts");
    (head, memory)
}

/// The store's rows, as `(tile, retracted_at IS NOT NULL, because, replaced_by, was)`.
#[allow(clippy::type_complexity)]
fn store_rows(head: &Path) -> Vec<(String, bool, Option<String>, Option<String>, Option<String>)> {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let sql = format!(
        "SELECT tile_id, retracted_at IS NOT NULL, because, replaced_by, was FROM read_parquet('{}') ORDER BY seq NULLS FIRST, tile_id",
        head.join(ros_madair_format::MEMORY_FACTS_FILE).display()
    );
    let mut stmt = conn.prepare(&sql).unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap();
    rows.map(|r| r.unwrap()).collect()
}

/// Forget and replace, with and without a reason: what the answer says, what
/// the journal keeps, what the owner reads, and that it is all there after
/// the server is started again.
#[test]
fn the_owner_forgets_and_replaces_with_and_without_a_reason_and_reads_the_history_after_a_restart()
{
    let (full, graphs) = full().clone();
    let dir = fixture::scratch("reasons-owner");
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&dir, None).unwrap();

    // REPLACE WITH A REASON: an entry of a list-valued field, by tile id.
    let hammer = tile_of(&remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}, "note": "heard at the forge"}]}),
    ));
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Anvil"}, "replaces": hammer, "because": "Ysolde says I misheard: it is the Anvil"}]}),
    );
    let anvil = tile_of(&v);
    assert_eq!(v["remembered"][0]["replaced"], json!([hammer]), "{v}");
    assert_eq!(
        v["remembered"][0]["because"], "Ysolde says I misheard: it is the Anvil",
        "the reason is said back: {v}"
    );
    assert!(v.get("no_reason").is_none(), "{v}");
    // FORGET WITH A REASON.
    let there = tile_of(&remember(
        &mut s,
        json!({"facts": [{"about": event(1), "set": {"participants": person(3)}}]}),
    ));
    let v = remember(
        &mut s,
        json!({"forget": [there], "because": "she was at the forge that night"}),
    );
    assert_eq!(v["forgotten"], json!([there]), "{v}");
    assert!(v.get("no_reason").is_none(), "{v}");
    // WITHOUT: both are done, and the answer asks for the reason next time.
    let a = tile_of(&remember(
        &mut s,
        json!({"facts": [{"about": person(5), "set": {"epithet": "Dun"}}]}),
    ));
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(5), "set": {"epithet": "Dunny"}, "replaces": a}]}),
    );
    let dunny = tile_of(&v);
    assert!(
        v["no_reason"].as_str().unwrap().contains("1 fact here was"),
        "{v}"
    );
    assert!(v["remembered"][0].get("because").is_none(), "{v}");
    let v = remember(&mut s, json!({"forget": [dunny]}));
    assert!(
        v["no_reason"].as_str().unwrap().contains("\"because\""),
        "{v}"
    );
    // A reason per tile, beside one for the rest.
    let b = tile_of(&remember(
        &mut s,
        json!({"facts": [{"about": person(5), "set": {"epithet": "the Quiet"}}]}),
    ));
    let c = tile_of(&remember(
        &mut s,
        json!({"facts": [{"about": person(5), "set": {"epithet": "the Loud"}}]}),
    ));
    let v = remember(
        &mut s,
        json!({"forget": [{"tile": b, "because": "that was his brother"}, c], "because": "a joke, not a name"}),
    );
    assert!(v.get("no_reason").is_none(), "{v}");

    // Refused or flagged: a reason with nothing to give it to.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": person(1), "set": {"epithet": "x"}}], "because": "why"}),
    );
    assert!(
        e.contains("forgets nothing") && e.contains("facts[n].because"),
        "{e}"
    );
    let e = refused(
        &mut s,
        json!({"forget": [anvil], "because": "x".repeat(201)}),
    );
    assert!(e.contains("at most 200"), "{e}");
    let e = refused(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Tongs"}, "replaces": anvil, "because": "y ".repeat(150)}]}),
    );
    assert!(
        e.contains("facts[0].because") && e.contains("at most 200"),
        "{e}"
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": person(2), "set": {"epithet": "the Tall"}, "because": "no earlier fact"}], "dry_run": true}),
    );
    assert!(
        v["remembered"][0]["because"]
            .as_str()
            .unwrap()
            .starts_with("NOT kept"),
        "{v}"
    );

    // THE JOURNAL keeps the reason with the time, on the forget line and on
    // the fact that replaced.
    let journal: Vec<Value> = std::fs::read_to_string(dir.join("journal.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let forgot = journal
        .iter()
        .find(|l| l["op"] == "forget" && l["tile_id"] == hammer.as_str())
        .expect("a forget line");
    assert_eq!(
        (&forgot["because"], &forgot["replaced_by"]),
        (
            &json!("Ysolde says I misheard: it is the Anvil"),
            &json!(anvil)
        ),
        "{forgot}"
    );
    assert!(forgot["at"].as_u64().unwrap() > 1_700_000_000, "{forgot}");
    assert_eq!(
        journal
            .iter()
            .find(|l| l["op"] == "fact" && l["tile_id"] == anvil.as_str())
            .unwrap()["because"],
        forgot["because"]
    );
    let plain = journal
        .iter()
        .find(|l| l["op"] == "forget" && l["tile_id"] == dunny.as_str())
        .unwrap();
    assert!(
        plain.get("because").is_none() && plain.get("replaced_by").is_none(),
        "{plain}"
    );

    let check = |s: &mut Session, when: &str| {
        // BY DEFAULT: the live fact says it replaced something and why; the
        // old value is nowhere.
        let g = ok(s, "get", json!({"id": person(3)}));
        let fact = &g["remembered"]["facts"][0];
        assert_eq!(
            (
                &fact["tile"],
                &fact["fields"]["epithet"],
                &fact["replaces_earlier"],
                &fact["because"]
            ),
            (
                &json!(anvil),
                &json!("the Anvil"),
                &json!(1),
                &json!("Ysolde says I misheard: it is the Anvil")
            ),
            "{when}: {g}"
        );
        assert!(
            is_time(&fact["at"]),
            "every remembered fact says when: {when}: {g}"
        );
        assert!(
            g["remembered"].get("history").is_none() && !g.to_string().contains("Hammer"),
            "{when}: {g}"
        );
        let sc = ok(s, "scene", json!({"about": [person(3), event(1)]}));
        assert_eq!(
            sc["entities"][0]["remembered"], g["remembered"],
            "{when}: {sc}"
        );
        assert!(!sc.to_string().contains("Hammer"), "{when}: {sc}");
        // ON REQUEST: what was believed, when, and why it went.
        let g = ok(s, "get", json!({"id": person(3), "history": true}));
        let h = g["remembered"]["history"]
            .as_array()
            .unwrap_or_else(|| panic!("{when}: {g}"));
        assert_eq!(h.len(), 1, "{when}: {g}");
        assert_eq!(
            (
                &h[0]["tile"],
                &h[0]["was"],
                &h[0]["note"],
                &h[0]["how"],
                &h[0]["replaced_by"],
                &h[0]["because"]
            ),
            (
                &json!(hammer),
                &json!({"epithet": "the Hammer"}),
                &json!("heard at the forge"),
                &json!("replaced"),
                &json!(anvil),
                &json!("Ysolde says I misheard: it is the Anvil")
            ),
            "{when}: {g}"
        );
        assert!(
            is_time(&h[0]["at"]) && is_time(&h[0]["retracted"]),
            "{when}: {g}"
        );
        // A record with nothing live remembered on it: its history alone, and only when asked.
        let g = ok(s, "get", json!({"id": event(1)}));
        assert!(g.get("remembered").is_none(), "{when}: {g}");
        let g = ok(s, "get", json!({"id": event(1), "history": true}));
        let h = &g["remembered"]["history"];
        assert_eq!(
            (
                &h[0]["how"],
                &h[0]["because"],
                &h[0]["was"]["participants"]["name"]
            ),
            (
                &json!("forgotten"),
                &json!("she was at the forge that night"),
                &json!("Maera Tolland")
            ),
            "{when}: {g}"
        );
        assert!(h[0].get("replaced_by").is_none(), "{when}: {g}");
        let sc = ok(s, "scene", json!({"about": [event(1)], "history": true}));
        assert_eq!(
            sc["entities"][0]["remembered"]["history"], *h,
            "{when}: {sc}"
        );
        // `list`: the live facts with the marker; the retracted ones on request.
        let l = remember(s, json!({"list": true}));
        assert_eq!(
            (&l["total"], &l["retracted"]),
            (&json!(1), &json!(6)),
            "{when}: {l}"
        );
        assert_eq!(
            (
                &l["facts"][0]["replaces_earlier"],
                &l["facts"][0]["because"]
            ),
            (&json!(1), &json!("Ysolde says I misheard: it is the Anvil")),
            "{when}: {l}"
        );
        let l = remember(s, json!({"list": true, "history": true}));
        let r = l["retracted"].as_array().unwrap();
        assert_eq!((l["total"].as_u64(), r.len()), (Some(6), 6), "{when}: {l}");
        assert_eq!(
            r.iter()
                .map(|x| x["how"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "replaced",
                "forgotten",
                "replaced",
                "forgotten",
                "forgotten",
                "forgotten"
            ],
            "{when}: {l}"
        );
        assert_eq!(
            (
                &r[0]["about"]["name"],
                &r[0]["about"]["model"],
                &r[0]["was"]
            ),
            (
                &json!("Maera Tolland"),
                &json!("Person"),
                &json!({"epithet": "the Hammer"})
            ),
            "{when}: {l}"
        );
        let reasons: Vec<Option<&str>> = r.iter().map(|x| x["because"].as_str()).collect();
        assert_eq!(
            reasons,
            [
                Some("Ysolde says I misheard: it is the Anvil"),
                Some("she was at the forge that night"),
                None,
                None,
                Some("that was his brother"),
                Some("a joke, not a name")
            ],
            "{when}: {l}"
        );
        let l = remember(
            s,
            json!({"list": true, "history": true, "limit": 2, "offset": 4}),
        );
        assert_eq!(
            (l["retracted"].as_array().unwrap().len(), &l["total"]),
            (2, &json!(6)),
            "{when}: {l}"
        );

        // A RETRACTED FACT IS IN NO QUERY, FACET, FIND OR SCENE.
        for words in ["hammer", "dunny", "quiet"] {
            let q = ok(
                s,
                "query",
                json!({"model": "person", "where": {"text": {"query": words}}}),
            );
            assert_eq!(q["count"], 0, "{when}: '{words}' {q}");
            let f = ok(s, "find", json!({"name": format!("the {words}")}));
            assert!(
                f["candidates"].as_array().is_none_or(|c| c
                    .iter()
                    .all(|c| c["id"] != person(3) && c["id"] != person(5))),
                "{when}: {f}"
            );
        }
        assert_eq!(
            ids(&ok(
                s,
                "query",
                json!({"model": "person", "where": {"text": {"query": "anvil"}}})
            )),
            [person(3)],
            "{when}: the live value is found"
        );
        let q = ok(
            s,
            "query",
            json!({"model": "event", "facets": [{"link": {"field": "participants"}}], "limit": 1}),
        );
        assert!(
            !q["facets"].to_string().contains(&person(3)) || facet_count(&q, &person(3)) == 1,
            "{when}: {q}"
        );
        let sc = ok(s, "scene", json!({"about": [event(1), person(5)]}));
        assert!(
            !sc.to_string().contains("Maera")
                && !sc.to_string().contains("Dunny")
                && !sc.to_string().contains("Quiet"),
            "{when}: {sc}"
        );
        assert!(
            ok(s, "get", json!({"id": person(5)}))
                .get("remembered")
                .is_none(),
            "{when}"
        );
    };
    check(&mut s, "same session");
    drop(s);
    // A fresh server on the same directory: the history is rebuilt from the journal.
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&dir, None).unwrap();
    check(&mut s, "after a restart");
    // The descriptions ask for the reason and say where the history is.
    let tools = tool_list_for(&s);
    let described = |name: &str| {
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap()
            .clone()
    };
    assert!(described("remember")["description"]
        .as_str()
        .unwrap()
        .contains("SAY WHY"));
    assert!(described("remember")["inputSchema"]["properties"]["because"].is_object());
    assert!(
        described("get")["inputSchema"]["properties"]["history"].is_object()
            && described("scene")["description"]
                .as_str()
                .unwrap()
                .contains("replaces_earlier")
    );
    assert!(instructions_for(&s).contains("say WHY"));
}

/// How many records a link facet counts for `target` (Maera is a participant
/// of the Moot in the base: one, and the forgotten Burning must not make two).
fn facet_count(q: &Value, target: &str) -> u64 {
    fn walk(v: &Value, target: &str) -> Option<u64> {
        match v {
            Value::Object(o) => {
                if o.values().any(|x| x.as_str() == Some(target)) {
                    return o
                        .get("count")
                        .and_then(Value::as_u64)
                        .or_else(|| o.get("records").and_then(Value::as_u64));
                }
                o.values().find_map(|x| walk(x, target))
            }
            Value::Array(a) => a.iter().find_map(|x| walk(x, target)),
            _ => None,
        }
    }
    walk(&q["facets"], target).unwrap_or(0)
}

/// A reader of base + that layer + another: the marker by default, the
/// history on request with the layer it is from, never a tile id, and the
/// retracted value in no query, facet, `find` or `scene`.
#[test]
fn a_reader_of_a_stack_sees_the_marker_and_on_request_what_another_layer_retracted_and_why() {
    let (full, graphs) = full().clone();
    let (ann, _) = memory_layer(
        &[&full],
        &graphs,
        "reasons-stack-ann",
        "Ann",
        &[
            json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}, "note": "heard at the forge"}]}),
            json!({"facts": [{"about": person(3), "set": {"epithet": "the Anvil"}, "replaces": "$0", "because": "Ysolde says I misheard"}]}),
            json!({"facts": [{"about": event(1), "set": {"participants": person(3)}, "note": "Alder said"}]}),
            json!({"forget": ["$2"], "because": "she was at the forge that night"}),
            json!({"facts": [{"about": {"new": {"model": "person", "name": "Sister Alda"}}, "set": {"epithet": "the novice"}}]}),
            json!({"facts": [{"about": "Sister Alda", "set": {"epithet": "the prioress"}, "replaces": "$4"}]}),
        ],
    );
    let (bo, _) = memory_layer(
        &[&full],
        &graphs,
        "reasons-stack-bo",
        "Bo",
        &[
            json!({"facts": [{"about": person(3), "set": {"lives_in": "Marrow Ford"}, "note": "Bo saw her there"}]}),
        ],
    );
    // On disk: three live rows, three retracted ones carrying what they said.
    let rows = store_rows(&ann);
    assert_eq!(rows.iter().filter(|r| !r.1).count(), 2, "{rows:?}");
    let gone: Vec<_> = rows.iter().filter(|r| r.1).collect();
    assert_eq!(gone.len(), 3, "{rows:?}");
    let said = |words: &str| {
        gone.iter()
            .find(|r| r.4.as_deref().unwrap().contains(words))
            .unwrap_or_else(|| panic!("{rows:?}"))
    };
    assert!(
        said("the Hammer").3.is_some()
            && said("the Hammer").2.as_deref() == Some("Ysolde says I misheard"),
        "{rows:?}"
    );
    assert!(
        said(&person(3)).3.is_none()
            && said(&person(3)).2.as_deref() == Some("she was at the forge that night"),
        "{rows:?}"
    );
    assert!(
        said("the novice").2.is_none() && said("the novice").3.is_some(),
        "no reason was given: {rows:?}"
    );
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(ann.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["format_version"], 8, "no version bump");
    assert!(
        manifest
            .as_object()
            .unwrap()
            .keys()
            .all(|k| !k.contains("retract") && !k.contains("history")),
        "no manifest key"
    );

    let s = open(&[&full, &ann, &bo], &graphs);
    let (la, lb) = (label_of(&s, 1), label_of(&s, 2));
    // By default: Ann's live fact says it replaced one, and why. No old value.
    let g = ok(&s, "get", json!({"id": person(3)}));
    let facts = g["remembered"]["facts"].as_array().unwrap();
    let anvil = facts
        .iter()
        .find(|f| f["layer"] == la.as_str())
        .unwrap_or_else(|| panic!("{g}"));
    assert_eq!(
        (
            &anvil["fields"],
            &anvil["replaces_earlier"],
            &anvil["because"]
        ),
        (
            &json!({"epithet": "the Anvil"}),
            &json!(1),
            &json!("Ysolde says I misheard")
        ),
        "{g}"
    );
    assert!(anvil.get("tile").is_none() && is_time(&anvil["at"]), "{g}");
    let other = facts.iter().find(|f| f["layer"] == lb.as_str()).unwrap();
    assert!(
        other.get("replaces_earlier").is_none()
            && other.get("because").is_none()
            && is_time(&other["at"]),
        "{g}"
    );
    assert!(
        g["remembered"].get("history").is_none() && !g.to_string().contains("Hammer"),
        "{g}"
    );
    // On request.
    let g = ok(&s, "get", json!({"id": person(3), "history": true}));
    let h = g["remembered"]["history"]
        .as_array()
        .unwrap_or_else(|| panic!("{g}"));
    assert_eq!(h.len(), 1, "{g}");
    assert_eq!(
        (
            &h[0]["was"],
            &h[0]["note"],
            &h[0]["how"],
            &h[0]["because"],
            &h[0]["layer"]
        ),
        (
            &json!({"epithet": "the Hammer"}),
            &json!("heard at the forge"),
            &json!("replaced"),
            &json!("Ysolde says I misheard"),
            &json!(la)
        ),
        "{g}"
    );
    assert!(
        is_time(&h[0]["at"])
            && is_time(&h[0]["retracted"])
            && h[0].get("tile").is_none()
            && h[0].get("replaced_by").is_none(),
        "{g}"
    );
    let sc = ok(&s, "scene", json!({"about": [person(3)], "history": true}));
    assert_eq!(
        sc["entities"][0]["remembered"]["history"], g["remembered"]["history"],
        "{sc}"
    );
    // A published record whose only remembered fact was forgotten: unmarked;
    // the history, with the link by name, only when asked.
    let g = ok(&s, "get", json!({"id": event(1)}));
    assert!(
        g.get("remembered").is_none() && !g["record"].to_string().contains(&person(3)),
        "{g}"
    );
    let g = ok(&s, "get", json!({"id": event(1), "history": true}));
    assert_eq!(
        g["remembered"]["history"][0]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "at" | "retracted"))
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect::<Vec<_>>(),
        [
            ("because", json!("she was at the forge that night")),
            ("how", json!("forgotten")),
            ("layer", json!(la)),
            ("note", json!("Alder said")),
            ("was", json!({"participants": "Maera Tolland"}))
        ],
        "{g}"
    );
    // A record the layer made: the replaced fact is listed (it is marked),
    // with no reason because none was given.
    let alda = ok(&s, "find", json!({"name": "Sister Alda"}))["candidates"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let g = ok(&s, "get", json!({"id": alda}));
    assert_eq!(g["remembered"]["facts"][0]["replaces_earlier"], 1, "{g}");
    assert!(
        g["remembered"]["facts"][0].get("because").is_none() && !g.to_string().contains("novice"),
        "{g}"
    );
    assert_eq!(
        ok(&s, "get", json!({"id": alda, "history": true}))["remembered"]["history"][0]["was"],
        json!({"epithet": "the novice"})
    );
    // Retracted values take part in nothing.
    for words in ["hammer", "novice"] {
        assert_eq!(
            ok(
                &s,
                "query",
                json!({"model": "person", "where": {"text": {"query": words}}})
            )["count"],
            0,
            "{words}"
        );
        let f = ok(&s, "find", json!({"name": format!("the {words}")}));
        assert!(
            f["candidates"].as_array().is_none_or(|c| c
                .iter()
                .all(|c| c["id"] != person(3) && c["id"] != alda.as_str())),
            "{f}"
        );
    }
    let q = ok(
        &s,
        "query",
        json!({"model": "event", "facets": [{"link": {"field": "participants"}}], "limit": 1}),
    );
    assert_eq!(
        facet_count(&q, &person(3)),
        1,
        "the Moot alone, not the forgotten Burning: {q}"
    );
    let sc = ok(&s, "scene", json!({"about": [event(1)], "hops": 2}));
    assert!(!sc.to_string().contains("Maera"), "{sc}");
    // The instructions and the tools say how to read it.
    assert!(instructions_for(&s).contains("replaces_earlier"));
    assert!(tool_list_for(&s)["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "get")
        .unwrap()["inputSchema"]["properties"]["history"]
        .is_object());
}

/// A single-valued field keeps its tile id when its value is replaced: the
/// earlier values are history under the same id, in order, in the owner's
/// view and in a stack; and a value that stands in for the BASE's carries its
/// reason though nothing of the layer's own was retracted.
#[test]
fn a_single_valued_field_replaced_twice_keeps_both_earlier_values_as_history() {
    let (head, graphs) = fixture::plain().clone();
    let b = fixture::building(2);
    let dir = fixture::scratch("reasons-single");
    let memory = dir.join("memory");
    let mut s = open(&[&head], &graphs);
    s.attach_memory_named(&memory, Some(&dir.join("k.key")), Some("Ann"))
        .unwrap();
    let v = remember(
        &mut s,
        json!({"facts": [{"about": b, "set": {"role": "Gatehouse"}, "replace": true, "because": "the base is out of date"}]}),
    );
    let tile = tile_of(&v);
    assert_eq!(
        v["remembered"][0]["because"], "the base is out of date",
        "standing in for the base's value is a replacement: {v}"
    );
    let g = ok(&s, "get", json!({"id": b}));
    assert_eq!(
        g["remembered"]["facts"][0]["because"], "the base is out of date",
        "{g}"
    );
    assert!(
        g["remembered"]["facts"][0]
            .get("replaces_earlier")
            .is_none(),
        "nothing of the layer's own was retracted: {g}"
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": b, "set": {"role": "Toll House"}, "replace": true, "because": "misread the sign"}]}),
    );
    assert_eq!(tile_of(&v), tile, "one tile, whatever it says");
    let v = remember(
        &mut s,
        json!({"facts": [{"about": b, "set": {"role": "Watch House"}, "replace": true}]}),
    );
    assert!(v["no_reason"].is_string(), "{v}");
    // Said again as it stands: nothing is retracted.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": b, "set": {"role": "Watch House"}, "replace": true}]}),
    );
    assert!(v.get("no_reason").is_none(), "{v}");
    let g = ok(&s, "get", json!({"id": b, "history": true}));
    assert_eq!(g["record"]["profile"]["role"], "Watch House", "{g}");
    assert_eq!(g["remembered"]["facts"][0]["replaces_earlier"], 2, "{g}");
    let h = g["remembered"]["history"].as_array().unwrap();
    assert_eq!(
        h.iter()
            .map(|x| (x["was"]["role"].as_str().unwrap(), x["because"].as_str()))
            .collect::<Vec<_>>(),
        [
            ("Gatehouse", Some("misread the sign")),
            ("Toll House", None)
        ],
        "{g}"
    );
    assert!(
        h.iter().all(|x| x["tile"] == tile.as_str()
            && x["replaced_by"] == tile.as_str()
            && x["how"] == "replaced"),
        "{g}"
    );
    let mine = s.memory.as_ref().unwrap().layer().unwrap();
    drop(s);
    let s = open(&[&head, &mine], &graphs);
    let g = ok(&s, "get", json!({"id": b, "history": true}));
    assert_eq!(g["record"]["profile"]["role"], "Watch House", "{g}");
    assert_eq!(g["remembered"]["facts"][0]["replaces_earlier"], 2, "{g}");
    assert_eq!(
        g["remembered"]["history"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["was"]["role"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Gatehouse", "Toll House"],
        "{g}"
    );
    let q = ok(
        &s,
        "query",
        json!({"model": "building", "where": {"text": {"query": "gatehouse"}}}),
    );
    assert_eq!(q["count"], 0, "{q}");
}

/// The tier. A layer written by someone who reads everything, read through a
/// player's tier: a reason on a withheld field's fact, on a withheld model's
/// record, on a link into a withheld model, or on a readable fact that
/// replaced a withheld one, is not shown on any tool, asked for or not.
#[test]
fn a_reason_on_what_a_tier_withholds_does_not_surface() {
    let (full, graphs) = full().clone();
    let (tier, _) = player().clone();
    let (head, _) = memory_layer(
        &[&full],
        &graphs,
        "reasons-tier",
        "Keeper",
        &[
            // A withheld field of a readable record: replaced, with a telling reason.
            json!({"facts": [{"about": person(2), "set": {"secret_notes": "hoards zanthium"}}]}),
            json!({"facts": [{"about": person(2), "set": {"secret_notes": "hoards quillon-salt"}, "replaces": "$0", "because": "REASON-ON-SECRET-FIELD zanthium"}]}),
            // A record of the withheld model: a fact forgotten with a reason.
            json!({"facts": [{"about": informant(1), "set": {"cover": "tinker"}}]}),
            json!({"forget": ["$2"], "because": "REASON-ON-WITHHELD-RECORD"}),
            // A link into the withheld model, forgotten with a reason.
            json!({"facts": [{"about": person(4), "set": {"handler": informant(1)}}]}),
            json!({"forget": ["$4"], "because": "REASON-ON-WITHHELD-LINK"}),
            // A readable fact that REPLACED a withheld one (another field group).
            json!({"facts": [{"about": person(4), "set": {"secret_notes": "owes the ostler"}}]}),
            json!({"facts": [{"about": person(4), "set": {"epithet": "the Debtor"}, "replaces": "$6", "because": "REASON-CROSSING-GROUPS ostler"}]}),
            // And a readable replacement with a readable reason, on the record that also has withheld history.
            json!({"facts": [{"about": person(2), "set": {"epithet": "the Tall"}}]}),
            json!({"facts": [{"about": person(2), "set": {"epithet": "the Taller"}, "replaces": "$8", "because": "he has grown"}]}),
            // The layer keeps a live fact on the informant, so the record is still in it.
            json!({"facts": [{"about": informant(1), "set": {"cover": "chapman"}}]}),
        ],
    );
    // Whoever reads everything sees all of it.
    let s = open(&[&full, &head], &graphs);
    let all = ok(&s, "get", json!({"id": person(4), "history": true}));
    assert!(
        all.to_string().contains("REASON-CROSSING-GROUPS")
            && all.to_string().contains("REASON-ON-WITHHELD-LINK"),
        "{all}"
    );
    drop(s);
    let s = open(&[&full, &tier, &head], &graphs);
    // The readable history is shown.
    let g = ok(&s, "get", json!({"id": person(2), "history": true}));
    let facts = g["remembered"]["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "{g}");
    assert_eq!(
        (
            &facts[0]["fields"],
            &facts[0]["replaces_earlier"],
            &facts[0]["because"]
        ),
        (
            &json!({"epithet": "the Taller"}),
            &json!(1),
            &json!("he has grown")
        ),
        "{g}"
    );
    let h = g["remembered"]["history"].as_array().unwrap();
    assert_eq!(h.len(), 1, "the secret field's history is not there: {g}");
    assert_eq!(h[0]["was"], json!({"epithet": "the Tall"}), "{g}");
    // The readable fact that replaced a withheld one: shown, without the reason or a count.
    let g4 = ok(&s, "get", json!({"id": person(4), "history": true}));
    let fact = &g4["remembered"]["facts"][0];
    assert_eq!(fact["fields"], json!({"epithet": "the Debtor"}), "{g4}");
    assert!(
        fact.get("because").is_none()
            && fact.get("replaces_earlier").is_none()
            && g4["remembered"].get("history").is_none(),
        "{g4}"
    );
    let answers = [
        g,
        g4,
        ok(&s, "get", json!({"id": person(2)})),
        ok(&s, "overview", json!({})),
        ok(&s, "query", json!({"model": "person", "limit": 50})),
        ok(
            &s,
            "scene",
            json!({"about": [person(2), person(4), person(1)], "hops": 2, "history": true}),
        ),
        ok(
            &s,
            "scene",
            json!({"about": [person(2), person(4), person(1)], "hops": 2}),
        ),
        ok(&s, "find", json!({"name": "REASON-ON-SECRET-FIELD"})),
        ok(&s, "find", json!({"name": "zanthium"})),
        json!(instructions_for(&s)),
        tool_list_for(&s),
    ];
    for a in &answers {
        let mut a = a.clone();
        if let Some(o) = a.as_object_mut() {
            o.remove("name");
        }
        let text = a.to_string().to_lowercase();
        for word in [
            "reason-on-",
            "reason-crossing",
            "zanthium",
            "quillon",
            "tinker",
            "chapman",
            "ostler",
        ] {
            assert!(
                !text.contains(word),
                "'{word}' through a player's tier: {a}"
            );
        }
        assert!(!text.contains(&informant(1)), "{a}");
    }
    // A reason is not searchable, even where it may be read.
    let f = ok(&s, "find", json!({"name": "he has grown"}));
    assert!(
        f["candidates"]
            .as_array()
            .is_none_or(|c| c.iter().all(|c| c["id"] != person(2))),
        "{f}"
    );
    assert_eq!(
        ok(
            &s,
            "query",
            json!({"model": "person", "where": {"text": {"query": "grown"}}})
        )["count"],
        0
    );
}

/// A new record whose name a record of ANOTHER model has is refused with the
/// candidates and what to do; `"separate": true` makes it; and a record the
/// tier withholds is neither a reason to refuse nor named.
#[test]
fn a_new_record_named_as_a_record_of_another_model_is_refused_unless_said_to_be_separate() {
    let (full, graphs) = full().clone();
    let dir = fixture::scratch("reasons-dup");
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&dir, None).unwrap();
    // The horse's head: filed as a person, then about to be filed again as a place.
    remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "person", "name": "The Horse-Headed Man"}}, "set": {"epithet": "watches the crossroads"}}]}),
    );
    let man = ok(&s, "find", json!({"name": "The Horse-Headed Man"}))["candidates"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let again = json!({"model": "place", "name": "the horse-headed  MAN"});
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": again}, "set": {"kind": "Inn"}}]}),
    );
    assert!(
        e.contains("ANOTHER model")
            && e.contains(&man)
            && e.contains("\"model\":\"Person\"")
            && e.contains("\"separate\": true")
            && e.contains("Nothing was written"),
        "{e}"
    );
    assert!(e.contains("by its id"), "it says how to go on: {e}");
    assert_eq!(
        remember(&mut s, json!({"list": true}))["total"],
        1,
        "nothing was written"
    );
    // A base record's name under another model: the same.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "person", "name": "Cael Tower"}}, "set": {"epithet": "x"}}], "dry_run": true}),
    );
    assert!(
        e.contains(&place(3)) && e.contains("\"model\":\"Place\""),
        "{e}"
    );
    // Two in one call.
    let e = refused(
        &mut s,
        json!({"facts": [
        {"about": {"new": {"model": "person", "name": "The Green Knight"}}, "set": {"epithet": "a"}},
        {"about": {"new": {"model": "place", "name": "The Green Knight"}}, "set": {"kind": "Inn"}}]}),
    );
    assert!(e.contains("facts[1]") && e.contains("in_this_call"), "{e}");
    // The override: a separate record, another id; both are found.
    let mut separate = again.clone();
    separate["separate"] = json!(true);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": separate}, "set": {"kind": "Inn"}}]}),
    );
    let sign = v["remembered"][0]["id"].as_str().unwrap().to_string();
    assert_ne!(sign, man);
    let f = ok(&s, "find", json!({"name": "The Horse-Headed Man"}));
    assert_eq!(
        f["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["exact"] == true)
            .count(),
        2,
        "{f}"
    );
    // Adding to a record of one's own by its "new" form is not a new record.
    remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "place", "name": "The Horse-Headed Man"}}, "set": {"within": "Hollowmere"}}]}),
    );
    // `allow_duplicate` is about the SAME model and does not lift this refusal.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "group", "name": "The Horse-Headed Man", "allow_duplicate": true}}, "set": {"founded": "0800"}}]}),
    );
    assert!(e.contains("ANOTHER model"), "{e}");
    // Within the model it is as it was.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "place", "name": "Cael Tower"}}, "set": {"kind": "Tower"}}]}),
    );
    assert!(
        e.contains("already exists") && e.contains("allow_duplicate"),
        "{e}"
    );
    drop(s);

    // THE TIER. "Sable Wren" is an Informant, a model the player's tier
    // withholds. Read whole, the name is taken; through the tier it is not a
    // reason to refuse, and the refusal that does come names nothing withheld.
    let dir = fixture::scratch("reasons-dup-full");
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&dir, None).unwrap();
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "person", "name": "Sable Wren"}}, "set": {"epithet": "x"}}]}),
    );
    assert!(e.contains(&informant(1)) && e.contains("Informant"), "{e}");
    drop(s);
    let (tier, _) = player().clone();
    let dir = fixture::scratch("reasons-dup-tier");
    let mut s = open(&[&full, &tier], &graphs);
    s.attach_memory(&dir, None).unwrap();
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "person", "name": "Sable Wren"}}, "set": {"epithet": "a pedlar I met"}}]}),
    );
    assert_eq!(v["remembered"][0]["new_record"], true, "{v}");
    assert!(
        !v.to_string().contains(&informant(1)) && !v.to_string().contains("Informant"),
        "{v}"
    );
    // And a name that IS taken by a readable record of another model, beside
    // the withheld one: only the readable one is named.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "place", "name": "Sable Wren"}}, "set": {"kind": "Inn"}}]}),
    );
    assert!(
        e.contains("ANOTHER model")
            && e.contains("\"model\":\"Person\"")
            && !e.contains(&informant(1))
            && !e.contains("Informant"),
        "{e}"
    );
}

/// On disk: the history is in the signed store (a tampered one is refused);
/// a layer whose store predates the history columns, and one with no store
/// at all, still open and read; a journal written before reasons existed
/// gives its history at the owner's next start; and a base-only server is as
/// it was.
#[test]
fn the_history_is_signed_with_the_layer_and_a_layer_emitted_before_it_still_opens() {
    let (full, graphs) = full().clone();
    let calls = [
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}, "note": "heard at the forge"}]}),
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Anvil"}, "replaces": "$0", "because": "Ysolde says I misheard"}]}),
    ];
    let (head, memory) = memory_layer(&[&full], &graphs, "reasons-disk", "Ann", &calls);
    assert!(matches!(
        ros_madair_emit::verify_head(&head).unwrap(),
        ros_madair_emit::HeadTrust::Verified { .. }
    ));
    let copy = |tag: &str| {
        let d = fixture::scratch(tag);
        for entry in std::fs::read_dir(&head).unwrap() {
            let p = entry.unwrap().path();
            std::fs::copy(&p, d.join(p.file_name().unwrap())).unwrap();
        }
        d
    };
    // Tampered: the reason rewritten in place, same length.
    let tampered = copy("reasons-disk-tampered");
    let victim = tampered.join(ros_madair_format::MEMORY_FACTS_FILE);
    let mut bytes = std::fs::read(&victim).unwrap();
    let needle = b"Ysolde says I misheard";
    let at = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("the reason is in the store as text");
    bytes[at..at + needle.len()].copy_from_slice(b"Nobody said a word, ok");
    std::fs::write(&victim, bytes).unwrap();
    assert!(matches!(
        ros_madair_emit::verify_head(&tampered).unwrap(),
        ros_madair_emit::HeadTrust::Failed { .. }
    ));
    let e = try_open(&[&full, &tampered], &graphs)
        .err()
        .expect("a tampered history must not open");
    assert!(e.contains("altered") || e.contains("does not match"), "{e}");

    // A store as it was BEFORE the history columns (the seven first columns,
    // live rows only), in an unsigned layer: it opens, the facts are marked,
    // there is no reason and no history.
    let dir = fixture::scratch("reasons-disk-old");
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&dir.join("memory"), None).unwrap();
    remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Anvil"}, "note": "heard at the forge"}]}),
    );
    let old = s.memory.as_ref().unwrap().layer().unwrap();
    drop(s);
    let store = old.join(ros_madair_format::MEMORY_FACTS_FILE);
    let rewritten = dir.join("old-store.parquet");
    duckdb::Connection::open_in_memory()
        .unwrap()
        .execute_batch(&format!(
            "COPY (SELECT resource_id, tile_id, nodegroup_id, remembered_at, note, new_record, stands_in FROM read_parquet('{}') WHERE retracted_at IS NULL) TO '{}' (FORMAT PARQUET);",
            store.display(),
            rewritten.display()
        ))
        .unwrap();
    std::fs::copy(&rewritten, &store).unwrap();
    let bytes = std::fs::read(&store).unwrap();
    let mut m: Value =
        serde_json::from_slice(&std::fs::read(old.join("manifest.json")).unwrap()).unwrap();
    for a in m["artifacts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|a| a["path"] == ros_madair_format::MEMORY_FACTS_FILE)
    {
        a["bytes"] = json!(bytes.len());
    }
    std::fs::write(
        old.join("manifest.json"),
        serde_json::to_vec_pretty(&m).unwrap(),
    )
    .unwrap();
    let s = open(&[&full, &old], &graphs);
    for history in [false, true] {
        let g = ok(&s, "get", json!({"id": person(3), "history": history}));
        let fact = &g["remembered"]["facts"][0];
        assert_eq!(
            (&fact["fields"], &fact["note"]),
            (
                &json!({"epithet": "the Anvil"}),
                &json!("heard at the forge")
            ),
            "{g}"
        );
        assert!(
            fact.get("because").is_none()
                && fact.get("replaces_earlier").is_none()
                && g["remembered"].get("history").is_none(),
            "{g}"
        );
    }
    drop(s);

    // A JOURNAL written before reasons existed (its forget line has no
    // reason and names no replacement): the owner's next start rebuilds the
    // history from it and re-emits the layer with it.
    let journal = memory.join("journal.jsonl");
    let lines: Vec<String> = std::fs::read_to_string(&journal)
        .unwrap()
        .lines()
        .map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            let o = v.as_object_mut().unwrap();
            o.remove("because");
            o.remove("replaced_by");
            v.to_string()
        })
        .collect();
    std::fs::write(&journal, lines.join("\n") + "\n").unwrap();
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&memory, Some(&memory.parent().unwrap().join("agent.key")))
        .unwrap();
    let now = s.memory.as_ref().unwrap().layer().unwrap();
    assert_ne!(
        now, head,
        "re-emitted: the journal no longer matches what was emitted"
    );
    let l = remember(&mut s, json!({"list": true, "history": true}));
    assert_eq!(
        (
            &l["total"],
            &l["retracted"][0]["was"],
            &l["retracted"][0]["how"]
        ),
        (
            &json!(1),
            &json!({"epithet": "the Hammer"}),
            &json!("forgotten")
        ),
        "{l}"
    );
    assert!(l["retracted"][0].get("because").is_none(), "{l}");
    drop(s);
    let s = open(&[&full, &now], &graphs);
    let g = ok(&s, "get", json!({"id": person(3), "history": true}));
    assert_eq!(
        g["remembered"]["history"][0]["was"],
        json!({"epithet": "the Hammer"}),
        "{g}"
    );
    drop(s);

    // BASE ONLY: nothing of this in any answer or in the tool list.
    let s = open(&[&full], &graphs);
    let tools = tool_list_for(&s).to_string();
    let text = [
        ok(&s, "get", json!({"id": person(3)})),
        ok(&s, "get", json!({"id": person(3), "history": true})),
        ok(&s, "scene", json!({"about": [person(3)], "history": true})),
    ]
    .iter()
    .map(|a| {
        let mut a = a.clone();
        a.as_object_mut().unwrap().remove("source");
        a.to_string()
    })
    .collect::<String>();
    for key in [
        "\"history\"",
        "replaces_earlier",
        "\"because\"",
        "\"remembered\"",
    ] {
        assert!(
            !text.contains(key) && !tools.contains(key) && !instructions_for(&s).contains(key),
            "{key} on a base-only server"
        );
    }
}
