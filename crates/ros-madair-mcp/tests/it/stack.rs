// SPDX-License-Identifier: AGPL-3.0-or-later
//! A stack of several agents' memory layers, read by someone who wrote none
//! of them: every remembered value says which layer it is from, a layer is
//! named by a label and not by a path, records made in parallel are flagged,
//! notes and times travel with the layer, the tier holds for labels, notes
//! and times, and a base-only or single-memory read is as it was.

use std::path::{Path, PathBuf};

use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut, instructions_for, tool_list_for};
use serde_json::{json, Value};

use crate::fixture;
use crate::scene_world as world;
use world::*;

fn open(layers: &[&Path], graphs: &Path) -> Session {
    try_open(layers, graphs).expect("open")
}

fn try_open(layers: &[&Path], graphs: &Path) -> Result<Session, String> {
    Session::open(&Config {
        layers: layers.iter().map(|p| p.to_path_buf()).collect(),
        graphs: vec![graphs.to_path_buf()],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn remember(s: &mut Session, args: Value) -> Value {
    call_mut(s, "remember", args.clone()).unwrap_or_else(|e| panic!("remember {args}: {e}"))
}

/// One agent's memory layer over `base`: its own scratch directory, signed
/// with its own key when `signed`, named `name`, holding `calls`. Returns the
/// emitted head (what another server is given as `--layer`) and the memory
/// directory. The writing server is gone when this returns.
fn memory_layer(
    base: &[&Path],
    graphs: &Path,
    tag: &str,
    name: Option<&str>,
    signed: bool,
    calls: &[Value],
) -> (PathBuf, PathBuf) {
    let dir = fixture::scratch(tag);
    let key = dir.join("agent.key");
    let memory = dir.join("memory");
    let mut s = open(base, graphs);
    s.attach_memory_named(&memory, signed.then_some(key.as_path()), name)
        .expect("attach");
    for call in calls {
        remember(&mut s, call.clone());
    }
    let head = s
        .memory
        .as_ref()
        .unwrap()
        .layer()
        .expect("a layer with facts");
    (head, memory)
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

/// What each of three agents remembered of the scene world: the same new
/// person under the same name, one more participant of a base event (with
/// where they learnt it), and a new dated event of their own.
fn three_layers(tag: &str) -> (Vec<PathBuf>, PathBuf) {
    let (full, graphs) = full().clone();
    let facts = |who: &str, participant: String, year: &str| {
        vec![
            json!({"facts": [{"about": {"new": {"model": "person", "name": "Sister Alda"}}, "set": {"epithet": format!("the novice ({who})"), "lives_in": "Hollowmere"}, "note": format!("{who} met her")}]}),
            json!({"facts": [{"about": event(1), "set": {"participants": participant}, "note": format!("{who}: Alder said")}]}),
            json!({"facts": [{"about": {"new": {"model": "event", "name": format!("{who}'s Vigil")}}, "set": {"when": year, "took_place_at": "Marrow Ford"}}]}),
        ]
    };
    let heads = [
        ("Ann", person(3), "0813"),
        ("Bo", person(5), "0814"),
        ("Cy", person(1), "0815"),
    ]
    .iter()
    .map(|(who, p, year)| {
        memory_layer(
            &[&full],
            &graphs,
            &format!("{tag}-{who}"),
            Some(who),
            true,
            &facts(who, p.clone(), year),
        )
        .0
    })
    .collect();
    (heads, graphs)
}

#[test]
fn every_remembered_value_in_a_stack_of_three_says_which_layer_it_is_from() {
    let (full, _) = full().clone();
    let (heads, graphs) = three_layers("stack-three");
    let s = open(&[&full, &heads[0], &heads[1], &heads[2]], &graphs);
    // `overview`: four layers by label, kind, signer and trust; no path anywhere.
    let o = ok(&s, "overview", json!({}));
    let layers = o["source"]["layers"].as_array().unwrap();
    assert_eq!(
        layers
            .iter()
            .map(|l| l["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["published", "remembered", "remembered", "remembered"],
        "{o}"
    );
    assert_eq!(
        layers
            .iter()
            .map(|l| l["trust"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["unsigned", "verified", "verified", "verified"],
        "{o}"
    );
    let labels: Vec<String> = layers
        .iter()
        .map(|l| l["layer"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(labels[0], "layer-0", "an unsigned, unnamed base: {o}");
    for (label, (who, layer)) in labels[1..]
        .iter()
        .zip(["Ann", "Bo", "Cy"].iter().zip(&layers[1..]))
    {
        let key = layer["signers"][0].as_str().unwrap();
        assert_eq!(*label, format!("{who}@{}", &key[..8]), "NAME@KEY: {o}");
        assert_eq!(layer["name"], *who, "{o}");
        assert!(layer.get("dir").is_none(), "{o}");
    }
    let (ann, bo, cy) = (labels[1].as_str(), labels[2].as_str(), labels[3].as_str());
    for answer in [
        &o,
        &ok(&s, "get", json!({"id": event(1)})),
        &ok(&s, "find", json!({"name": "Sister Alda"})),
    ] {
        let text = answer.to_string();
        assert!(
            !text.contains("stack-three")
                && !text.contains(&std::env::temp_dir().display().to_string()),
            "a directory path: {text}"
        );
    }
    // The instructions and the read tools say how to read the marks.
    assert!(instructions_for(&s).contains("WHOSE WORD IT IS"));
    let tools = tool_list_for(&s);
    let described = |name: &str| {
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap()["description"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert!(described("get").contains("not_shown") && described("find").contains("also_new_in"));
    assert!(
        !tools.to_string().contains("\"remember\""),
        "a stack given with --layer is read only"
    );

    // PARALLEL RECORDS: three Sister Aldas, each from its layer, each saying
    // the other two exist.
    let f = ok(&s, "find", json!({"name": "Sister Alda"}));
    let aldas: Vec<&Value> = f["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["name"] == "Sister Alda")
        .collect();
    assert_eq!(aldas.len(), 3, "{f}");
    let mut seen: Vec<&str> = aldas.iter().map(|c| c["layer"].as_str().unwrap()).collect();
    seen.sort();
    assert_eq!(seen, [ann, bo, cy], "{f}");
    for c in &aldas {
        assert_eq!(c["remembered"], "record", "{f}");
        let others: Vec<&str> = c["also_new_in"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap())
            .collect();
        let expected: Vec<&str> = [ann, bo, cy]
            .into_iter()
            .filter(|l| *l != c["layer"])
            .collect();
        assert_eq!(others, expected, "{f}");
    }
    // `query`: who is not in the published world is said row by row.
    let q = ok(&s, "query", json!({"model": "person", "limit": 50}));
    let rows = q["results"].as_array().unwrap();
    assert_eq!(rows.len(), 8, "five published people and three Aldas: {q}");
    for r in rows {
        match r["name"].as_str().unwrap() {
            "Sister Alda" => assert!(
                r["remembered"] == "record"
                    && r["layer"].is_string()
                    && r.get("also_new_in").is_none(),
                "{q}"
            ),
            _ => assert!(
                r.get("remembered").is_none() && r.get("layer").is_none(),
                "a published person is not marked: {q}"
            ),
        }
    }
    // One Alda's own page: whose record, who else made one, and each fact
    // dated because parallel copies compete.
    let alda = aldas.iter().find(|c| c["layer"] == bo).unwrap()["id"]
        .as_str()
        .unwrap();
    let g = ok(&s, "get", json!({"id": alda}));
    let r = &g["remembered"];
    assert_eq!(
        (&r["record"], &r["layer"], &r["also_new_in"]),
        (&json!(true), &json!(bo), &json!([ann, cy])),
        "{g}"
    );
    // Two fields of one call (one note, one time) are one entry; the link by name.
    assert_eq!(r["facts"].as_array().unwrap().len(), 1, "{g}");
    let fact = &r["facts"][0];
    assert_eq!(
        (&fact["fields"], &fact["note"]),
        (
            &json!({"epithet": "the novice (Bo)", "lives_in": "Hollowmere"}),
            &json!("Bo met her")
        ),
        "{g}"
    );
    assert!(is_time(&fact["at"]), "{g}");
    assert!(
        fact.get("tile").is_none() && fact.get("layer").is_none() && fact.get("held_at").is_none(),
        "one layer's record names its layer once: {g}"
    );

    // A PUBLISHED record three layers added to: each added participant is
    // attributed to its layer, with the note; the published ones are not.
    let g = ok(&s, "get", json!({"id": event(1)}));
    let r = &g["remembered"];
    assert!(r.get("record").is_none(), "{g}");
    assert_eq!(r["layers"], json!([ann, bo, cy]), "{g}");
    let facts = r["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 3, "{g}");
    for (who, label, target) in [
        ("Ann", ann, person(3)),
        ("Bo", bo, person(5)),
        ("Cy", cy, person(1)),
    ] {
        let fact = facts
            .iter()
            .find(|f| f["layer"] == label)
            .unwrap_or_else(|| panic!("{g}"));
        let name = ok(&s, "get", json!({"id": target}))["name"].clone();
        assert_eq!(
            fact["fields"]["participants"], name,
            "a link by its target's name: {g}"
        );
        assert_eq!(fact["note"], format!("{who}: Alder said"), "{g}");
        // Three facts give `participants`: each says when.
        assert!(is_time(&fact["at"]), "{g}");
    }
    assert!(
        r.get("not_shown").is_none(),
        "a list-valued field shows every layer's entry: {g}"
    );
    // `scene`: the same on the record, and on each link.
    let sc = ok(&s, "scene", json!({"about": [event(1)]}));
    let e = &sc["entities"][0];
    assert_eq!(e["remembered"], g["remembered"], "{sc}");
    let to = e["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["field"] == "participants")
        .unwrap()["to"]
        .as_array()
        .unwrap();
    let of = |name: &str| {
        to.iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("{sc}"))
    };
    assert_eq!(
        (
            &of("Maera Tolland")["remembered"],
            &of("Maera Tolland")["layer"]
        ),
        (&json!("link"), &json!(ann)),
        "{sc}"
    );
    assert_eq!(
        (
            &of("Dunmor Hale")["remembered"],
            &of("Dunmor Hale")["layer"]
        ),
        (&json!("link"), &json!(bo)),
        "{sc}"
    );
    assert_eq!(
        (
            &of("Brannoc Reed")["remembered"],
            &of("Brannoc Reed")["layer"]
        ),
        (&json!("link"), &json!(cy)),
        "{sc}"
    );
    assert!(
        of("Brannoc Vale").get("remembered").is_none() && of("Brannoc Vale").get("layer").is_none(),
        "published: {sc}"
    );
    // From the other end, and on the timeline: a remembered event at the ford.
    let sc = ok(&s, "scene", json!({"about": "Marrow Ford"}));
    let from = sc["entities"][0]["linked_from"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["field"] == "took_place_at")
        .unwrap()["from"]
        .as_array()
        .unwrap();
    let vigil = from
        .iter()
        .find(|t| t["name"] == "Bo's Vigil")
        .unwrap_or_else(|| panic!("{sc}"));
    assert_eq!(
        (&vigil["remembered"], &vigil["layer"]),
        (&json!("link"), &json!(bo)),
        "{sc}"
    );
    let entry = sc["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["what"] == "Cy's Vigil")
        .unwrap_or_else(|| panic!("{sc}"));
    assert_eq!(
        (&entry["date"], &entry["remembered"], &entry["layer"]),
        (&json!("0815"), &json!(true), &json!(cy)),
        "{sc}"
    );
    let skirmish = sc["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["what"] == "Skirmish at Marrow Ford")
        .unwrap();
    assert!(
        skirmish.get("remembered").is_none() && skirmish.get("layer").is_none(),
        "{sc}"
    );
    assert!(
        sc["entities"][0].get("remembered").is_none(),
        "nothing was remembered ON the ford: {sc}"
    );
}

/// A single-valued field three layers each set: the stack shows one value
/// (the topmost layer's, as before); the answer now says whose it is, and that
/// two other layers hold one too, with when each was remembered. Not their
/// values: how such a field should compose is not decided here.
#[test]
fn a_single_valued_field_set_by_three_layers_says_whose_is_shown_and_who_else_holds_one() {
    let (head, graphs) = fixture::plain().clone();
    let b = fixture::building(2);
    let heads: Vec<PathBuf> = [("Ann", "Gatehouse"), ("Bo", "Toll House"), ("Cy", "Watch House")]
        .iter()
        .map(|(who, role)| {
            let call = json!({"facts": [{"about": b, "set": {"role": role}, "replace": true, "note": format!("{who} saw the sign")}]});
            memory_layer(&[&head], &graphs, &format!("stack-single-{who}"), Some(who), true, &[call]).0
        })
        .collect();
    let s = open(&[&head, &heads[0], &heads[1], &heads[2]], &graphs);
    let (ann, bo, cy) = (label_of(&s, 1), label_of(&s, 2), label_of(&s, 3));
    let g = ok(&s, "get", json!({"id": b}));
    assert_eq!(
        g["record"]["profile"]["role"], "Watch House",
        "the topmost layer's: {g}"
    );
    let r = &g["remembered"];
    assert_eq!(r["layers"], json!([ann, bo, cy]), "{g}");
    let facts = r["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "{g}");
    assert_eq!(
        (
            &facts[0]["layer"],
            &facts[0]["note"],
            &facts[0]["fields"]["role"]
        ),
        (&json!(cy), &json!("Cy saw the sign"), &json!("Watch House")),
        "{g}"
    );
    assert!(is_time(&facts[0]["at"]), "three facts give the field: {g}");
    let hidden = r["not_shown"].as_array().unwrap();
    assert_eq!(
        hidden
            .iter()
            .map(|h| h["layer"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [ann.as_str(), bo.as_str()],
        "{g}"
    );
    for h in hidden {
        assert!(
            h["fields"].as_array().unwrap().contains(&json!("role")) && is_time(&h["at"]),
            "{g}"
        );
    }
    let text = g.to_string();
    assert!(
        !text.contains("Gatehouse")
            && !text.contains("Toll House")
            && !text.contains("Ann saw")
            && !text.contains("Bo saw"),
        "a hidden value or its note: {g}"
    );
    // The other order: another layer's value is shown.
    let s = open(&[&head, &heads[2], &heads[1], &heads[0]], &graphs);
    let g = ok(&s, "get", json!({"id": b}));
    assert_eq!(g["record"]["profile"]["role"], "Gatehouse", "{g}");
    assert_eq!(g["remembered"]["facts"][0]["layer"], label_of(&s, 3), "{g}");
    assert_eq!(
        g["remembered"]["not_shown"].as_array().unwrap().len(),
        2,
        "{g}"
    );
}

/// What did NOT change: a base-only read has no mark anywhere, and a server
/// with its own memory layer alone marks as it did. What did: `source` names
/// a layer by label and kind, the directory only under `--full-source`; and
/// every listed fact says when it was remembered.
#[test]
fn a_base_only_read_and_a_single_memory_read_are_as_they_were() {
    let (full, graphs) = full().clone();
    let s = open(&[&full], &graphs);
    let answers = [
        ok(&s, "get", json!({"id": event(1)})),
        ok(&s, "scene", json!({"about": [event(1)]})),
        ok(&s, "find", json!({"name": "Brannoc"})),
        ok(&s, "query", json!({"model": "person"})),
    ];
    let layers_of = |a: &Value| -> Value {
        // The snapshot id aside, which is the head's own.
        let mut layers = a["source"]["layers"].clone();
        for l in layers.as_array_mut().unwrap() {
            l.as_object_mut().unwrap().remove("snapshot");
        }
        layers
    };
    for a in &answers {
        assert_eq!(
            layers_of(a),
            json!([{"layer": "layer-0", "kind": "published", "trust": "unsigned"}]),
            "{a}"
        );
        let mut body = a.clone();
        body.as_object_mut().unwrap().remove("source");
        let text = body.to_string();
        for key in [
            "\"remembered\"",
            "\"layer\"",
            "\"layers\"",
            "\"also_new_in\"",
            "\"not_shown\"",
            "\"at\"",
        ] {
            assert!(!text.contains(key), "{key} in a base-only answer: {text}");
        }
    }
    assert!(
        !instructions_for(&s).contains("WHOSE WORD")
            && !tool_list_for(&s).to_string().contains("not_shown")
    );
    s.wire.full.set(true);
    let o = ok(&s, "overview", json!({}));
    assert_eq!(
        o["source"]["layers"][0]["dir"],
        full.display().to_string(),
        "--full-source gives the directory: {o}"
    );
    drop(s);

    // The server's own memory layer alone: the marks carry no layer.
    let dir = fixture::scratch("stack-own");
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&dir, None).unwrap();
    let v = remember(
        &mut s,
        json!({"facts": [{"about": event(1), "set": {"participants": person(3)}, "note": "Ysolde said so"}]}),
    );
    let tile = v["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    let g = ok(&s, "get", json!({"id": event(1)}));
    // (Since stage 1 of the schema realignment every listed fact says when.)
    let mut marked = g["remembered"].clone();
    assert!(
        marked["facts"][0]
            .as_object_mut()
            .unwrap()
            .remove("at")
            .is_some_and(|at| is_time(&at)),
        "{g}"
    );
    assert_eq!(
        marked,
        json!({"facts": [{"tile": tile, "fields": {"participants": {"id": person(3), "name": "Maera Tolland"}}, "note": "Ysolde said so"}]}),
        "{g}"
    );
    let q = ok(&s, "query", json!({"model": "event"}));
    let row = q["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == event(1))
        .unwrap();
    assert_eq!(
        row,
        &json!({"id": event(1), "name": "The Burning of Cael Tower", "remembered": "facts"}),
        "{q}"
    );
    assert!(!instructions_for(&s).contains("WHOSE WORD"));
    let o = ok(&s, "overview", json!({}));
    assert_eq!(
        layers_of(&o),
        json!([{"layer": "layer-0", "kind": "published", "trust": "unsigned"}, {"layer": "layer-1", "kind": "remembered", "trust": "unsigned"}]),
        "{o}"
    );
    let l = remember(&mut s, json!({"list": true}));
    assert!(l.get("layer").is_none(), "an unnamed layer read alone: {l}");
    // A second fact on the same field: now each says when.
    remember(
        &mut s,
        json!({"facts": [{"about": event(1), "set": {"participants": person(5)}}]}),
    );
    let g = ok(&s, "get", json!({"id": event(1)}));
    let facts = g["remembered"]["facts"].as_array().unwrap();
    assert!(
        facts.len() == 2
            && facts
                .iter()
                .all(|f| is_time(&f["at"]) && f.get("layer").is_none()),
        "{g}"
    );
}

/// A layer's name: declared once, kept in the directory, signed into the
/// head, and nothing but a short single line.
#[test]
fn a_layer_declares_its_name_and_the_label_is_made_of_nothing_else() {
    let (full, graphs) = full().clone();
    let dir = fixture::scratch("stack-name");
    let memory = dir.join("memory-of-a-very-telling-directory-name");
    let key = dir.join("k.key");
    for bad in ["", "   ", "two\nlines", &"x".repeat(41)] {
        let mut s = open(&[&full], &graphs);
        let e = s
            .attach_memory_named(&dir.join("bad"), None, Some(bad))
            .unwrap_err();
        assert!(e.contains("layer name"), "{bad:?}: {e}");
    }
    let mut s = open(&[&full], &graphs);
    s.attach_memory_named(&memory, Some(&key), Some("Wren"))
        .unwrap();
    remember(
        &mut s,
        json!({"facts": [{"about": person(3), "set": {"epithet": "the Hammer"}}]}),
    );
    let label = label_of(&s, 1);
    assert!(
        label.starts_with("Wren@") && label.len() == "Wren@".len() + 8,
        "{label}"
    );
    assert_eq!(
        remember(&mut s, json!({"list": true}))["layer"],
        label.as_str()
    );
    let head = s.memory.as_ref().unwrap().layer().unwrap();
    drop(s);
    // The name is in the signed manifest, and the head verifies.
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["provenance"]["owner_display_name"], "Wren");
    assert!(matches!(
        ros_madair_emit::verify_head(&head).unwrap(),
        ros_madair_emit::HeadTrust::Verified { .. }
    ));
    // Reattached without a name it keeps the one it declared; read by someone
    // else it is the same label, and the telling directory is not in it.
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&memory, Some(&key)).unwrap();
    assert_eq!(label_of(&s, 1), label);
    drop(s);
    let s = open(&[&full, &head], &graphs);
    assert_eq!(label_of(&s, 1), label);
    let o = ok(&s, "overview", json!({})).to_string();
    assert!(!o.contains("telling"), "{o}");
    // Two layers that would read alike are told apart by position.
    let s = open(&[&full, &full], &graphs);
    assert_eq!(
        (label_of(&s, 0), label_of(&s, 1)),
        ("layer-0".to_string(), "layer-1".to_string())
    );
}

/// The tier. A layer written by someone who reads EVERYTHING, read through a
/// player's tier: a fact on a withheld field, on a withheld model's record,
/// or a link into a withheld model gives no mark, no label, no note and no
/// time, on any tool.
#[test]
fn labels_notes_and_times_show_nothing_of_what_a_tier_withholds() {
    let (full, graphs) = full().clone();
    let (tier, _) = player().clone();
    let (head, _) = memory_layer(
        &[&full],
        &graphs,
        "stack-tier",
        Some("Keeper"),
        true,
        &[
            // A withheld field of a readable record, with a telling note.
            json!({"facts": [{"about": person(2), "set": {"secret_notes": "hoards zanthium"}, "note": "NOTE-ON-SECRET-FIELD zanthium"}]}),
            // A link from a readable record into the withheld model.
            json!({"facts": [{"about": person(4), "set": {"handler": informant(1)}, "note": "NOTE-ON-WITHHELD-LINK"}]}),
            // A fact on a record of the withheld model, and a new record of it.
            json!({"facts": [{"about": informant(1), "set": {"cover": "tinker"}, "note": "NOTE-ON-WITHHELD-RECORD"}]}),
            json!({"facts": [{"about": {"new": {"model": "informant", "name": "Grey Moth"}}, "set": {"cover": "ostler"}, "note": "NOTE-ON-NEW-WITHHELD"}]}),
            // And one fact the player may read, on a record that also has a withheld one.
            json!({"facts": [{"about": person(2), "set": {"epithet": "the Tall"}, "note": "seen at the quillon"}]}),
        ],
    );
    let s = open(&[&full, &tier, &head], &graphs);
    let keeper = label_of(&s, 2);
    assert!(keeper.starts_with("Keeper@"), "{keeper}");
    // The readable fact is attributed, with its note; nothing else is on the record.
    let g = ok(&s, "get", json!({"id": person(2)}));
    assert_eq!(g["remembered"]["layer"], keeper.as_str(), "{g}");
    let facts = g["remembered"]["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1, "{g}");
    assert_eq!(
        (&facts[0]["fields"], &facts[0]["note"]),
        (
            &json!({"epithet": "the Tall"}),
            &json!("seen at the quillon")
        ),
        "{g}"
    );
    assert!(
        is_time(&facts[0]["at"]),
        "every listed fact says when, so a time betrays no second, withheld fact: {g}"
    );
    assert!(g["remembered"].get("not_shown").is_none(), "{g}");
    // A record whose only remembered fact is withheld carries no mark at all.
    let g4 = ok(&s, "get", json!({"id": person(4)}));
    assert!(g4.get("remembered").is_none(), "{g4}");
    let q = ok(&s, "query", json!({"model": "person", "limit": 50}));
    let row = |id: String| {
        q["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()
            .clone()
    };
    assert!(
        row(person(4)).get("remembered").is_none() && row(person(4)).get("layer").is_none(),
        "{q}"
    );
    assert_eq!(row(person(2))["layer"], keeper.as_str(), "{q}");
    // Nothing of the withheld facts in any answer.
    let answers = [
        ok(&s, "overview", json!({})),
        g,
        g4,
        q,
        ok(
            &s,
            "scene",
            json!({"about": [person(2), person(4), person(1)], "hops": 2}),
        ),
        ok(&s, "find", json!({"name": "Grey Moth"})),
        ok(&s, "find", json!({"name": "Ysolde Marr"})),
        ok(&s, "find", json!({"name": "zanthium"})),
        ok(&s, "find", json!({"name": "NOTE-ON-SECRET-FIELD"})),
        json!(instructions_for(&s)),
        tool_list_for(&s),
    ];
    for a in &answers {
        // Less the caller's own words, which a `find` answer repeats.
        let mut a = a.clone();
        if let Some(o) = a.as_object_mut() {
            o.remove("name");
        }
        let text = a.to_string().to_lowercase();
        for word in [
            "note-on-",
            "zanthium",
            "tinker",
            "ostler",
            "grey moth",
            "sable",
            "pedlar",
            "saltpetre",
        ] {
            assert!(
                !text.contains(word),
                "'{word}' through a player's tier: {a}"
            );
        }
        assert!(!text.contains(&informant(1)), "{a}");
    }
    let f = ok(&s, "find", json!({"name": "Grey Moth"}));
    assert!(
        f["candidates"].as_array().is_none_or(|c| c
            .iter()
            .all(|c| c["name"] != "Grey Moth" && c["model"] != "Informant")),
        "{f}"
    );
    // A note is not searchable, even where it may be read.
    let f = ok(&s, "find", json!({"name": "seen at the quillon"}));
    assert!(
        f["candidates"]
            .as_array()
            .is_none_or(|c| c.iter().all(|c| c["id"] != person(2))),
        "{f}"
    );
    let q = ok(
        &s,
        "query",
        json!({"model": "person", "where": {"text": {"query": "quillon"}}}),
    );
    assert_eq!(q["count"], 0, "{q}");
}

/// The store on disk: listed and hashed in the manifest, so a signed layer
/// with an altered, removed or planted store does not open; a head without
/// the store opens and reads as before; and a memory directory whose head
/// predates the store is re-emitted with it at its owner's next start.
#[test]
fn the_fact_store_is_signed_with_the_layer_and_a_layer_without_it_still_opens() {
    let (full, graphs) = full().clone();
    let call = json!({"facts": [{"about": event(1), "set": {"participants": person(3)}, "note": "Ysolde said so"}]});
    let (head, _) = memory_layer(
        &[&full],
        &graphs,
        "stack-store",
        Some("Ann"),
        true,
        std::slice::from_ref(&call),
    );
    let store = head.join(ros_madair_format::MEMORY_FACTS_FILE);
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["format_version"],
        ros_madair_format::FORMAT_VERSION,
        "no version bump"
    );
    assert_eq!(ros_madair_format::FORMAT_VERSION, 8);
    let listed = manifest["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["path"] == ros_madair_format::MEMORY_FACTS_FILE)
        .expect("listed");
    assert_eq!(listed["bytes"], std::fs::metadata(&store).unwrap().len());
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
    // Altered: one byte of a note's store.
    let tampered = copy("stack-store-tampered");
    let victim = tampered.join(ros_madair_format::MEMORY_FACTS_FILE);
    let mut bytes = std::fs::read(&victim).unwrap();
    let n = bytes.len() / 2;
    bytes[n] ^= 0xff;
    std::fs::write(&victim, bytes).unwrap();
    assert!(matches!(
        ros_madair_emit::verify_head(&tampered).unwrap(),
        ros_madair_emit::HeadTrust::Failed { .. }
    ));
    let e = try_open(&[&full, &tampered], &graphs)
        .err()
        .expect("a tampered store must not open");
    assert!(e.contains("altered") || e.contains("does not match"), "{e}");
    // Removed.
    let removed = copy("stack-store-removed");
    std::fs::remove_file(removed.join(ros_madair_format::MEMORY_FACTS_FILE)).unwrap();
    assert!(
        try_open(&[&full, &removed], &graphs).is_err(),
        "a signed layer missing a listed store must not open"
    );
    // Planted: another layer's store dropped into a signed head that lists none.
    let plain = {
        let d = fixture::scratch("stack-store-plain");
        for entry in std::fs::read_dir(&full).unwrap() {
            let p = entry.unwrap().path();
            std::fs::copy(&p, d.join(p.file_name().unwrap())).unwrap();
        }
        ros_madair_emit::sign_head(&d, &d.join("publisher.key")).unwrap();
        d
    };
    let s = open(&[&plain], &graphs);
    assert_eq!(
        ok(&s, "overview", json!({}))["source"]["layers"][0]["kind"],
        "published"
    );
    drop(s);
    std::fs::copy(&store, plain.join(ros_madair_format::MEMORY_FACTS_FILE)).unwrap();
    let e = try_open(&[&plain], &graphs)
        .err()
        .expect("an unlisted store in a signed head must not open");
    assert!(e.contains("not listed"), "{e}");

    // A memory layer WITHOUT the store (as every layer emitted before it):
    // it opens, composes and reads as before, is called remembered because of
    // where it sits, and says that its values are not marked one by one.
    let dir = fixture::scratch("stack-store-old");
    let memory = dir.join("memory");
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&memory, None).unwrap();
    remember(&mut s, call.clone());
    let old = s.memory.as_ref().unwrap().layer().unwrap();
    drop(s);
    std::fs::remove_file(old.join(ros_madair_format::MEMORY_FACTS_FILE)).unwrap();
    let mut m: Value =
        serde_json::from_slice(&std::fs::read(old.join("manifest.json")).unwrap()).unwrap();
    m["artifacts"]
        .as_array_mut()
        .unwrap()
        .retain(|a| a["path"] != ros_madair_format::MEMORY_FACTS_FILE);
    std::fs::write(
        old.join("manifest.json"),
        serde_json::to_vec_pretty(&m).unwrap(),
    )
    .unwrap();
    let s = open(&[&full, &old], &graphs);
    let o = ok(&s, "overview", json!({}));
    let layer = &o["source"]["layers"][1];
    assert_eq!(layer["kind"], "remembered", "{o}");
    assert!(
        layer["facts_not_marked"]
            .as_str()
            .unwrap()
            .contains("not marked"),
        "{o}"
    );
    let g = ok(&s, "get", json!({"id": event(1)}));
    assert!(
        g["record"].to_string().contains(&person(3)),
        "the layer's value is read: {g}"
    );
    assert!(g.get("remembered").is_none(), "but not marked: {g}");
    drop(s);
    // Its owner's next start re-emits it with the store.
    let mut s = open(&[&full], &graphs);
    s.attach_memory(&memory, None).unwrap();
    let now = s.memory.as_ref().unwrap().layer().unwrap();
    assert_ne!(now, old, "a new generation");
    assert!(now.join(ros_madair_format::MEMORY_FACTS_FILE).is_file());
    drop(s);
    let s = open(&[&full, &now], &graphs);
    let g = ok(&s, "get", json!({"id": event(1)}));
    assert_eq!(g["remembered"]["facts"][0]["note"], "Ysolde said so", "{g}");
    assert!(ok(&s, "overview", json!({}))["source"]["layers"][1]
        .get("facts_not_marked")
        .is_none());
}

/// The server's own memory layer above two others (a party stack): its own
/// facts keep their tile ids, and every mark now names its layer, its own
/// included.
#[test]
fn ones_own_layer_above_others_names_itself_too() {
    let (full, graphs) = full().clone();
    let (heads, _) = three_layers("stack-own-above");
    let dir = fixture::scratch("stack-own-above-me");
    let mut s = open(&[&full, &heads[0], &heads[1]], &graphs);
    s.attach_memory_named(&dir.join("memory"), Some(&dir.join("me.key")), Some("Me"))
        .unwrap();
    let v = remember(
        &mut s,
        json!({"facts": [{"about": event(1), "set": {"participants": person(1)}, "note": "I saw him there"}]}),
    );
    let tile = v["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap()
        .to_string();
    let (ann, bo, me) = (label_of(&s, 1), label_of(&s, 2), label_of(&s, 3));
    assert!(me.starts_with("Me@"), "{me}");
    let g = ok(&s, "get", json!({"id": event(1)}));
    assert_eq!(g["remembered"]["layers"], json!([ann, bo, me]), "{g}");
    let facts = g["remembered"]["facts"].as_array().unwrap();
    let mine = facts
        .iter()
        .find(|f| f["layer"] == me.as_str())
        .unwrap_or_else(|| panic!("{g}"));
    assert_eq!(
        (&mine["tile"], &mine["note"]),
        (&json!(tile), &json!("I saw him there")),
        "{g}"
    );
    assert!(
        facts
            .iter()
            .filter(|f| f["layer"] != me.as_str())
            .all(|f| f.get("tile").is_none()),
        "only one's own facts can be forgotten: {g}"
    );
    assert_eq!(
        remember(&mut s, json!({"list": true}))["layer"],
        me.as_str()
    );
    // A fourth Sister Alda of one's own is flagged with the other two.
    remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "person", "name": "Sister Alda", "allow_duplicate": true}}, "set": {"epithet": "mine"}}]}),
    );
    let f = ok(&s, "find", json!({"name": "Sister Alda"}));
    let own = f["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["layer"] == me.as_str())
        .unwrap_or_else(|| panic!("{f}"));
    assert_eq!(own["also_new_in"], json!([ann, bo]), "{f}");
}
