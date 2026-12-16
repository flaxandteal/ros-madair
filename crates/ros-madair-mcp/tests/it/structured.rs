// SPDX-License-Identifier: AGPL-3.0-or-later
//! `remember`'s structured writes, against a head that stores them
//! (`support/structured_world.rs`): concepts and concept lists, one entry of
//! a list-valued field group changed without losing the others, field groups
//! nested under an entry, geometry, and what the overlay restates of a base
//! record's entry row. Each with its refusals.

use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut, instructions_for, tool_list_for};
use serde_json::{json, Value};

use crate::fixture;
use crate::structured_world as world;
use world::*;

fn open_plain() -> Session {
    let (head, graphs) = head().clone();
    Session::open(&Config {
        layers: vec![head],
        graphs: vec![graphs],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open")
}

/// The world with a fresh memory directory (a unique one per call).
fn open(tag: &str) -> (Session, std::path::PathBuf) {
    let mut s = open_plain();
    let dir = fixture::scratch(tag);
    s.attach_memory(&dir, None).expect("attach");
    (s, dir)
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn remember(s: &mut Session, args: Value) -> Value {
    let v =
        call_mut(s, "remember", args.clone()).unwrap_or_else(|e| panic!("remember {args}: {e}"));
    assert!(
        v.get("remembered").is_some() || v.get("forgotten").is_some(),
        "remember {args}: {v}"
    );
    v
}

fn journal_len(s: &Session) -> usize {
    let dir = s.memory.as_ref().unwrap().dir();
    std::fs::read_to_string(dir.join("journal.jsonl"))
        .map(|t| t.lines().count())
        .unwrap_or(0)
}

/// The refusal of a call, having checked that it wrote nothing.
fn refused(s: &mut Session, args: Value) -> String {
    let before = journal_len(s);
    let e = match call_mut(s, "remember", args.clone()) {
        Err(e) => e,
        Ok(v) => panic!("remember {args}: answered {v}"),
    };
    assert_eq!(journal_len(s), before, "a refusal wrote something: {args}");
    e
}

fn tile_of(v: &Value) -> String {
    v["remembered"][0]["tiles"][0]["tile"]
        .as_str()
        .unwrap_or_else(|| panic!("no tile in {v}"))
        .to_string()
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

fn found(s: &Session, model: &str, cond: Value) -> Vec<String> {
    ids(&ok(s, "query", json!({"model": model, "where": cond})))
}

/// The buckets of a concept facet with own values only: label → records.
fn facet(s: &Session, model: &str, field: &str) -> Vec<(String, u64)> {
    let v = ok(
        s,
        "query",
        json!({"model": model, "count_only": true, "facets": [{"concept": {"field": field, "rollup": false}}]}),
    );
    let mut out: Vec<(String, u64)> = v["facets"][0]["buckets"]
        .as_array()
        .unwrap_or_else(|| panic!("no buckets in {v}"))
        .iter()
        .map(|b| {
            (
                b["label"].as_str().unwrap().to_string(),
                b["count"].as_u64().unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

fn bucket(buckets: &[(String, u64)], label: &str) -> u64 {
    buckets
        .iter()
        .find(|(l, _)| l == label)
        .map(|(_, n)| *n)
        .unwrap_or(0)
}

/// The stored tiles of a record's field group, as the composed stack has them.
fn stored(s: &Session, record: &str, graph: &str, group_n: u8) -> Vec<alizarin_core::StaticTile> {
    s.reader
        .resource_tiles(record)
        .unwrap()
        .into_iter()
        .filter(|t| t.nodegroup_id == group(graph, group_n))
        .collect()
}

/// A record's ties as `get` shows them: `(with, kind, since)`, sorted.
fn ties(s: &Session, record: &str) -> Vec<(String, String, String)> {
    let g = ok(s, "get", json!({"id": record}));
    let mut out: Vec<(String, String, String)> = g["record"]["ties"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            (
                t["tie_with"]["name"].as_str().unwrap_or("").to_string(),
                t["tie_kind"].as_str().unwrap_or("").to_string(),
                t["tie_since_group"]["tie_since"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            )
        })
        .collect();
    out.sort();
    out
}

fn tie(with: &str, kind: &str, since: &str) -> (String, String, String) {
    (with.to_string(), kind.to_string(), since.to_string())
}

fn bbox(lng: f64, lat: f64) -> Value {
    json!({"path": "geometry", "min_lng": lng - 0.5, "min_lat": lat - 0.5, "max_lng": lng + 0.5, "max_lat": lat + 0.5})
}

/// A box small enough for the grid (a `grid_box` names its cells).
fn cells(lng: f64, lat: f64) -> Value {
    json!({"path": "geometry", "min_lng": lng - 0.02, "min_lat": lat - 0.02, "max_lng": lng + 0.02, "max_lat": lat + 0.02})
}

// ------------------------------------------------------------------ concepts

/// A remembered concept is stored as alizarin stores one (the id of the
/// concept's preferred-label VALUE), is indexed by the emitter under the
/// CONCEPT, and so reads like a base value in `get`, `scene`, `find`, filters
/// (the term, a broader term), facets and `browse`.
#[test]
fn a_concept_is_stored_as_its_label_value_id_and_reads_like_a_base_value() {
    let (mut s, dir) = open("st-concept");
    let p = G_PLACE;
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "kind", "value": concept(RUIN)}})
        ),
        Vec::<String>::new()
    );
    // A single-valued concept the record already has: `replace`, by label.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": place(3), "set": {"kind": "Ruin"}}]}),
    );
    assert!(
        e.contains("single-valued") && e.contains("\"replace\": true"),
        "{e}"
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": place(3), "set": {"kind": "Ruin"}, "replace": true, "note": "it burned"}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["fields"],
        json!({"kind": "Ruin"}),
        "{v}"
    );
    // The tile form: ONE tile of the group, holding the label's value id as a
    // bare string — not the concept id, not a list.
    let tiles = stored(&s, &place(3), p, KIND);
    assert_eq!(
        tiles.len(),
        1,
        "the remembered tile stands in for the base's: {tiles:?}"
    );
    let held = &tiles[0].data[&node(p, KIND, 1)];
    assert_eq!(held, &json!(value(RUIN)));
    // What alizarin makes of that form, checked against the vocabulary: it
    // accepts it and leaves it as it is (a concept id it would turn INTO this
    // value id; an id of another collection it would refuse).
    let collections: Vec<alizarin_core::skos::SkosCollection> =
        serde_json::from_value(skos()).unwrap();
    let sources = alizarin_core::label_resolution::ConceptSources::new(None, Some(&collections));
    let config = json!({"rdmCollection": C_KINDS});
    let check = |datatype: &str, v: &Value, config: &Value| {
        alizarin_core::type_coercion::coerce_value_with_concepts(
            datatype,
            v,
            Some(config),
            None,
            Some(&sources),
        )
    };
    let read = check("concept", held, &config);
    assert!(!read.is_error(), "{:?}", read.error);
    assert_eq!(&read.tile_data, held);
    assert_eq!(
        check("concept", &json!(concept(RUIN)), &config).tile_data,
        json!(value(RUIN)),
        "alizarin's own form for the concept"
    );
    assert!(
        check("concept", &json!(value(FRIEND)), &config).is_error(),
        "a value of another collection"
    );
    // What the emitter indexes from it: the key is the stored value id, and
    // the head's concept store holds the CONCEPT for it.
    let spec =
        alizarin_core::datatype_index::datatype_index_spec("concept", held, Some(&config), None);
    assert_eq!(spec.keys, [value(RUIN)]);
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "kind", "op": "is", "value": concept(RUIN)}})
        ),
        [place(3)]
    );
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "kind", "value": {"guess": "ruin"}}})
        ),
        [place(3)]
    );
    // …and the old kind is gone from every read.
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "kind", "op": "is", "value": concept(TOWER)}})
        ),
        Vec::<String>::new()
    );
    let kinds = facet(&s, "place", "kind");
    assert_eq!(
        (bucket(&kinds, "Ruin"), bucket(&kinds, "Tower")),
        (1, 0),
        "{kinds:?}"
    );
    let g = ok(&s, "get", json!({"id": place(3)}));
    assert_eq!(g["record"]["kind_group"]["kind"], "Ruin", "{g}");
    assert_eq!(
        g["remembered"]["facts"][0]["fields"],
        json!({"kind": "Ruin"}),
        "{g}"
    );
    assert_eq!(g["remembered"]["facts"][0]["note"], "it burned", "{g}");
    let sc = ok(&s, "scene", json!({"about": place(3)}));
    assert_eq!(sc["entities"][0]["fields"]["kind"], "Ruin", "{sc}");
    assert!(
        !sc["entities"][0]["fields"].to_string().contains("Tower\""),
        "{sc}"
    );
    // `find` reaches the record through the remembered term.
    let f = ok(&s, "find", json!({"name": "ruin"}));
    assert!(f.to_string().contains(&place(3)), "{f}");
    // `browse` counts it in the field's vocabulary.
    let b = ok(&s, "browse", json!({"model": "place", "field": "kind"}));
    let ruin = b["top"]
        .as_array()
        .unwrap_or_else(|| panic!("{b}"))
        .iter()
        .find(|c| c["label"] == "Ruin")
        .unwrap_or_else(|| panic!("{b}"));
    assert_eq!(ruin["records"], 1, "{b}");

    // Broader and narrower: a narrower term is found under its broader one.
    remember(
        &mut s,
        json!({"facts": [{"about": place(3), "set": {"kind": concept(VILLAGE)}, "replace": true}]}),
    );
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "kind", "value": concept(SETTLEMENT)}})
        ),
        [place(1), place(3)]
    );
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "kind", "op": "is", "value": concept(SETTLEMENT)}})
        ),
        Vec::<String>::new()
    );
    let rolled = ok(
        &s,
        "query",
        json!({"model": "place", "count_only": true, "facets": [{"concept": {"field": "kind"}}]}),
    );
    let settlement = rolled["facets"][0]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["label"] == "Settlement")
        .unwrap();
    assert_eq!(settlement["count"], 2, "{rolled}");
    let under = ok(
        &s,
        "browse",
        json!({"model": "place", "field": "kind", "concept": concept(SETTLEMENT)}),
    );
    assert_eq!(under["narrower"][0]["label"], "Village", "{under}");
    assert_eq!(under["narrower"][0]["records"], 2, "{under}");

    // A new record with a concept and a concept list.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "place", "name": "The Drowned Chapel"}},
        "set": {"kind": {"guess": "ruin"}, "tags": ["Haunted", concept(DAMP)]}}]}),
    );
    let chapel = v["remembered"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "tags", "value": concept(HAUNTED)}})
        ),
        std::slice::from_ref(&chapel)
    );
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "kind", "value": concept(RUIN)}})
        ),
        std::slice::from_ref(&chapel)
    );

    // It survives a restart: the journal is the truth and the head is derived.
    drop(s);
    let mut s = open_plain();
    s.attach_memory(&dir, None).unwrap();
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "kind", "value": concept(SETTLEMENT)}})
        ),
        [place(1), place(3)]
    );
    assert_eq!(
        ok(&s, "get", json!({"id": chapel}))["record"]["kind_group"]["kind"],
        "Ruin"
    );
}

/// A concept list gains an entry beside the base's; the stored form is a list
/// of value ids.
#[test]
fn a_concept_list_is_a_list_of_value_ids_and_adds_to_the_base() {
    let (mut s, _) = open("st-conceptlist");
    let p = G_PLACE;
    let v = remember(
        &mut s,
        json!({"facts": [{"about": place(1), "set": {"tags": ["Haunted", {"guess": "fortified"}]}}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["fields"],
        json!({"tags": ["Haunted", "Fortified"]}),
        "{v}"
    );
    let mut held: Vec<Value> = stored(&s, &place(1), p, TAGS)
        .iter()
        .map(|t| t.data[&node(p, TAGS, 1)].clone())
        .collect();
    held.sort_by_key(|v| v.as_array().map_or(0, Vec::len));
    assert_eq!(
        held,
        [
            json!([value(DAMP)]),
            json!([value(HAUNTED), value(FORTIFIED)])
        ],
        "the base's tile and the remembered one"
    );
    let collections: Vec<alizarin_core::skos::SkosCollection> =
        serde_json::from_value(skos()).unwrap();
    let sources = alizarin_core::label_resolution::ConceptSources::new(None, Some(&collections));
    let read = alizarin_core::type_coercion::coerce_value_with_concepts(
        "concept-list",
        &held[1],
        Some(&json!({"rdmCollection": C_TAGS})),
        None,
        Some(&sources),
    );
    assert!(!read.is_error(), "{:?}", read.error);
    assert_eq!(read.tile_data, held[1]);
    for tag in [DAMP, HAUNTED] {
        assert_eq!(
            found(
                &s,
                "place",
                json!({"concept": {"path": "tags", "op": "is", "value": concept(tag)}})
            ),
            [place(1)]
        );
    }
    assert_eq!(
        found(
            &s,
            "place",
            json!({"concept": {"path": "tags", "value": concept(FORTIFIED)}})
        ),
        [place(1), place(3)]
    );
    let tags = facet(&s, "place", "tags");
    assert_eq!(
        (
            bucket(&tags, "Damp"),
            bucket(&tags, "Haunted"),
            bucket(&tags, "Fortified")
        ),
        (1, 1, 2),
        "{tags:?}"
    );
    let g = ok(&s, "get", json!({"id": place(1)}));
    let shown = g["record"]["tags_group"].to_string();
    assert!(
        shown.contains("Damp") && shown.contains("Haunted") && shown.contains("Fortified"),
        "{g}"
    );
    let sc = ok(&s, "scene", json!({"about": place(1)}));
    let said = sc["entities"][0]["fields"]["tags"].to_string();
    assert!(
        said.contains("Damp") && said.contains("Haunted") && said.contains("Fortified"),
        "{sc}"
    );
}

#[test]
fn a_concept_outside_the_fields_vocabulary_is_refused_however_it_is_named() {
    let (mut s, _) = open("st-concept-refuse");
    for (set, want) in [
        // No such label.
        (
            json!({"kind": "Cathedral"}),
            "is not a term of the vocabulary of 'kind' (6 terms)",
        ),
        (
            json!({"kind": {"guess": "cathedral"}}),
            "is not a term of the vocabulary of 'kind' (6 terms)",
        ),
        // A real term, of ANOTHER field's vocabulary, by id: an id is not a pass.
        (
            json!({"kind": concept(FRIEND)}),
            "is not a term of the vocabulary of 'kind' (6 terms)",
        ),
        // An id nothing knows.
        (
            json!({"kind": "e7000000-0000-4000-8000-000000000001"}),
            "is not a term of the vocabulary of 'kind'",
        ),
        // One term on a `concept` field; a list is for `concept-list`.
        (json!({"kind": ["Ruin", "Tower"]}), "takes ONE term"),
        (json!({"kind": 7}), "takes a term"),
        (
            json!({"tags": ["Damp", "Cathedral"]}),
            "is not a term of the vocabulary of 'tags' (3 terms)",
        ),
        (json!({"tags": []}), "at least one term"),
    ] {
        let args = json!({"facts": [{"about": place(3), "set": set, "replace": true}]});
        let e = refused(&mut s, args.clone());
        assert!(e.contains(want), "{args}: {e}");
    }
    let e = refused(
        &mut s,
        json!({"facts": [{"about": place(3), "set": {"kind": "Cathedral"}, "replace": true}]}),
    );
    assert!(
        e.contains("The nearest it has:") && e.contains("Nothing was written"),
        "{e}"
    );
    assert!(s.memory.as_ref().unwrap().facts().is_empty());
}

// ---------------------------------------------------------------------- ties

/// The motivating case. An NPC's ties are entries of ONE list-valued field
/// group (who, and what kind). A tie is added; then one tie's kind is flipped
/// from friend to enemy. The other ties survive, the entry's other field and
/// the value nested under it survive, and the old kind is gone from `get`,
/// `scene`, the facets and the filters. Forgetting the flip brings canon back.
#[test]
fn one_tie_changes_kind_and_the_other_ties_survive() {
    let (mut s, dir) = open("st-ties");
    let alder = npc(1);
    assert_eq!(
        ties(&s, &alder),
        [tie("Hroth", "Rival", ""), tie("Marta", "Friend", "0800")]
    );
    let friend_of_marta = json!({"on_tile": [{"has_link": {"path": "tie_with", "target": npc(2)}}, {"concept": {"path": "tie_kind", "op": "is", "value": concept(FRIEND)}}]});
    let enemy_of_marta = json!({"on_tile": [{"has_link": {"path": "tie_with", "target": npc(2)}}, {"concept": {"path": "tie_kind", "op": "is", "value": concept(ENEMY)}}]});
    assert_eq!(
        found(&s, "npc", friend_of_marta.clone()),
        std::slice::from_ref(&alder)
    );

    // (a) A new tie: two fields of one group make one entry, beside the base's.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": alder, "set": {"tie_with": "Ysolde", "tie_kind": "Ally"}}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"].as_array().unwrap().len(),
        1,
        "one entry, not one per field: {v}"
    );
    assert_eq!(
        ties(&s, &alder),
        [
            tie("Hroth", "Rival", ""),
            tie("Marta", "Friend", "0800"),
            tie("Ysolde", "Ally", "")
        ]
    );

    // (b) The flip, naming the entry by what it says.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": alder, "entry": {"tie_with": "Marta"}, "set": {"tie_kind": "Enemy"}, "note": "she sold him to the Wardens"}]}),
    );
    let said = &v["remembered"][0]["tiles"][0];
    let base_tile = tile(G_NPC, TIES, 1, &alder);
    assert_eq!(
        said["tile"],
        base_tile.as_str(),
        "the base entry's own tile id, which is how one tile is replaced: {v}"
    );
    assert_eq!(said["carried_over"], json!(["tie_with"]), "{v}");
    assert_eq!(
        said["fields"],
        json!({"tie_kind": "Enemy", "tie_with": {"id": npc(2), "name": "Marta"}}),
        "{v}"
    );
    assert!(
        said["stands_in_for"].as_str().unwrap().contains(&base_tile),
        "{v}"
    );
    assert!(
        v["remembered"][0].get("replaced").is_none(),
        "nothing of the layer's own was forgotten: {v}"
    );

    // The other ties, the entry's other field and its nested date survive.
    assert_eq!(
        ties(&s, &alder),
        [
            tie("Hroth", "Rival", ""),
            tie("Marta", "Enemy", "0800"),
            tie("Ysolde", "Ally", "")
        ]
    );
    assert_eq!(
        stored(&s, &alder, G_NPC, TIES).len(),
        3,
        "three tiles: the base's two (one stood in for) and the new one"
    );
    let stand_in_tile = stored(&s, &alder, G_NPC, TIES)
        .into_iter()
        .find(|t| t.tileid.as_deref() == Some(base_tile.as_str()))
        .unwrap();
    assert_eq!(
        stand_in_tile.sortorder,
        Some(1),
        "it keeps the base entry's place in the list"
    );
    // The old kind is gone: get, scene, facets, filters.
    let g = ok(&s, "get", json!({"id": alder}));
    assert!(!g["record"].to_string().contains("Friend"), "{g}");
    let stand_in = g["remembered"]["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["tile"] == base_tile.as_str())
        .unwrap();
    assert_eq!(
        stand_in["stands_in_for"], "the base's entry of the same tile id",
        "{g}"
    );
    assert_eq!(stand_in["note"], "she sold him to the Wardens", "{g}");
    let sc = ok(&s, "scene", json!({"about": alder}));
    let entity = &sc["entities"][0];
    assert!(
        !entity["fields"].to_string().contains("Friend")
            && !entity["groups"].to_string().contains("Friend"),
        "{sc}"
    );
    let shown = entity.to_string();
    assert!(
        shown.contains("Enemy") && shown.contains("Rival") && shown.contains("Ally"),
        "{sc}"
    );
    let kinds = facet(&s, "npc", "tie_kind");
    // Marta's OWN tie to Alder is still Friend: another record, untouched.
    assert_eq!(
        (
            bucket(&kinds, "Friend"),
            bucket(&kinds, "Enemy"),
            bucket(&kinds, "Rival"),
            bucket(&kinds, "Ally")
        ),
        (1, 1, 1, 1),
        "{kinds:?}"
    );
    assert_eq!(
        found(
            &s,
            "npc",
            json!({"concept": {"path": "tie_kind", "op": "is", "value": concept(FRIEND)}})
        ),
        [npc(2)]
    );
    assert_eq!(
        found(&s, "npc", friend_of_marta.clone()),
        Vec::<String>::new()
    );
    assert_eq!(
        found(&s, "npc", enemy_of_marta.clone()),
        std::slice::from_ref(&alder)
    );
    // The roll-up moves with it: Enemy now has the flipped tie AND the Rival beneath it.
    assert_eq!(
        found(
            &s,
            "npc",
            json!({"concept": {"path": "tie_kind", "value": concept(ALLY)}})
        ),
        [alder.clone(), npc(2)],
        "Alder by Ysolde, Marta by her own Friend"
    );
    assert_eq!(
        found(
            &s,
            "npc",
            json!({"concept": {"path": "tie_kind", "value": concept(ENEMY)}})
        ),
        std::slice::from_ref(&alder)
    );
    // The links are as they were.
    for other in [npc(2), npc(3), npc(4)] {
        assert_eq!(
            found(
                &s,
                "npc",
                json!({"has_link": {"path": "tie_with", "target": other}})
            ),
            std::slice::from_ref(&alder)
        );
    }
    assert_eq!(
        ok(
            &s,
            "query",
            json!({"model": "npc", "where": {"range": {"path": "tie_since", "in": "0800"}}})
        )["count"],
        1
    );

    // A restart reads the same.
    drop(s);
    let mut s = open_plain();
    s.attach_memory(&dir, None).unwrap();
    assert_eq!(
        ties(&s, &alder),
        [
            tie("Hroth", "Rival", ""),
            tie("Marta", "Enemy", "0800"),
            tie("Ysolde", "Ally", "")
        ]
    );
    assert_eq!(
        found(&s, "npc", enemy_of_marta.clone()),
        std::slice::from_ref(&alder)
    );

    // Changing it again changes the same tile (still one stand-in).
    let v = remember(
        &mut s,
        json!({"facts": [{"about": alder, "entry": {"tie_with": "Marta"}, "set": {"tie_kind": "Rival"}}]}),
    );
    assert_eq!(tile_of(&v), base_tile);
    assert_eq!(
        ties(&s, &alder),
        [
            tie("Hroth", "Rival", ""),
            tie("Marta", "Rival", "0800"),
            tie("Ysolde", "Ally", "")
        ]
    );
    // By tile id too (an application knows the id), here the layer's own entry.
    let own = s
        .memory
        .as_ref()
        .unwrap()
        .facts()
        .iter()
        .find(|f| !f.supersedes)
        .unwrap()
        .tile_id
        .clone();
    let v = remember(
        &mut s,
        json!({"facts": [{"about": alder, "replaces": own, "set": {"tie_kind": "Friend"}}]}),
    );
    assert_eq!(
        v["remembered"][0]["replaced"],
        json!([own]),
        "one's own entry is forgotten in favour of the new one: {v}"
    );
    assert_eq!(
        ties(&s, &alder),
        [
            tie("Hroth", "Rival", ""),
            tie("Marta", "Rival", "0800"),
            tie("Ysolde", "Friend", "")
        ]
    );
    // Forgetting the stand-in brings the base's entry back, whole.
    let v = remember(&mut s, json!({"forget": [base_tile]}));
    assert_eq!(v["forgotten"], json!([base_tile]), "{v}");
    assert_eq!(
        ties(&s, &alder),
        [
            tie("Hroth", "Rival", ""),
            tie("Marta", "Friend", "0800"),
            tie("Ysolde", "Friend", "")
        ]
    );
    assert_eq!(
        found(&s, "npc", friend_of_marta),
        std::slice::from_ref(&alder)
    );
}

#[test]
fn an_entry_that_cannot_be_told_apart_or_found_is_refused_listing_the_entries() {
    let (mut s, _) = open("st-entry-refuse");
    let alder = npc(1);
    // No entry says so: the answer lists what the entries are, with tile ids.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": alder, "entry": {"tie_with": "Ysolde"}, "set": {"tie_kind": "Enemy"}}]}),
    );
    assert!(
        e.contains("no 'ties' entry of this record says")
            && e.contains("Marta")
            && e.contains("Hroth"),
        "{e}"
    );
    assert!(
        e.contains(&tile(G_NPC, TIES, 1, &alder))
            && e.contains("To ADD an entry leave \"entry\" out"),
        "{e}"
    );
    // Two entries say so.
    remember(
        &mut s,
        json!({"facts": [{"about": alder, "set": {"tie_with": "Ysolde", "tie_kind": "Rival"}}]}),
    );
    let e = refused(
        &mut s,
        json!({"facts": [{"about": alder, "entry": {"tie_kind": "Rival"}, "set": {"tie_kind": "Enemy"}}]}),
    );
    assert!(
        e.contains("2 'ties' entries of this record say")
            && e.contains("Hroth")
            && e.contains("Ysolde")
            && !e.contains("Marta"),
        "{e}"
    );
    // …and a second field tells them apart.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": alder, "entry": {"tie_kind": "Rival", "tie_with": npc(3)}, "set": {"tie_kind": "Enemy"}}]}),
    );
    assert_eq!(tile_of(&v), tile(G_NPC, TIES, 2, &alder));
    for (fact, want) in [
        (
            json!({"about": alder, "entry": {"tie_with": "Marta"}, "replaces": tile(G_NPC, TIES, 1, &alder), "set": {"tie_kind": "Enemy"}}),
            "not both",
        ),
        (
            json!({"about": alder, "entry": {}, "set": {"tie_kind": "Enemy"}}),
            "\"entry\" is empty",
        ),
        (
            json!({"about": alder, "entry": {"tie_with": "Marta", "standing": "Trusted"}, "set": {"tie_kind": "Enemy"}}),
            "different field groups",
        ),
        // The entry is a tie; the field set is not a tie's.
        (
            json!({"about": alder, "entry": {"tie_with": "Marta"}, "set": {"standing": "Shunned"}, "replace": true}),
            "\"set\" names no field of that group",
        ),
        (
            json!({"about": alder, "replaces": "00000000-0000-4000-8000-00000000dead", "set": {"tie_kind": "Enemy"}}),
            "is not an entry of this record",
        ),
        // Another record's entry.
        (
            json!({"about": alder, "replaces": tile(G_NPC, TIES, 1, &npc(2)), "set": {"tie_kind": "Enemy"}}),
            "is not an entry of this record",
        ),
        (
            json!({"about": alder, "entry": {"tie_with": "Nobody"}, "set": {"tie_kind": "Enemy"}}),
            "not a record these layers let you read",
        ),
        // A link field takes one record here.
        (
            json!({"about": alder, "set": {"tie_with": ["Marta", "Hroth"], "tie_kind": "Enemy"}}),
            "one record",
        ),
    ] {
        let e = refused(&mut s, json!({"facts": [fact.clone()]}));
        assert!(e.contains(want), "{fact}: {e}");
    }
    // A base entry cannot be REMOVED, only changed.
    let e = refused(&mut s, json!({"forget": [tile(G_NPC, TIES, 1, &alder)]}));
    assert!(
        e.contains("not a remembered fact") && e.contains("cannot be retracted"),
        "{e}"
    );
}

// -------------------------------------------------------------------- nested

/// A value of a field group NESTED under another needs a parent entry: the
/// record's only one, the one named, the one the same fact makes, or a new
/// empty one.
#[test]
fn a_nested_value_is_written_under_a_parent_entry_found_or_made() {
    let (mut s, _) = open("st-nested");
    let (alder, marta, ysolde) = (npc(1), npc(2), npc(4));
    // ONE parent entry on the record: written under it, no questions.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": marta, "set": {"tie_since": "0790"}}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["under"],
        tile(G_NPC, TIES, 1, &marta).as_str(),
        "{v}"
    );
    assert_eq!(ties(&s, &marta), [tie("Brother Alder", "Friend", "0790")]);
    let held = &stored(&s, &marta, G_NPC, TIE_SINCE)[0];
    assert_eq!(
        held.parenttile_id.as_deref(),
        Some(tile(G_NPC, TIES, 1, &marta).as_str())
    );
    assert_eq!(
        ok(
            &s,
            "query",
            json!({"model": "npc", "where": {"range": {"path": "tie_since", "in": "0790"}}})
        )["results"][0]["id"],
        marta.as_str()
    );
    let sc = ok(&s, "scene", json!({"about": marta}));
    let dated = sc["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["date"] == "0790")
        .unwrap_or_else(|| panic!("{sc}"));
    assert_eq!(dated["remembered"], true, "{sc}");

    // SEVERAL parent entries: a refusal that lists them, with their tile ids.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": alder, "set": {"tie_note": "they quarrelled at the ford"}}]}),
    );
    assert!(
        e.contains("this record has 2 'ties' entries") && e.contains("\"under\": TILE_ID"),
        "{e}"
    );
    assert!(
        e.contains("Marta") && e.contains("Hroth") && e.contains(&tile(G_NPC, TIES, 2, &alder)),
        "{e}"
    );
    // Named by tile id…
    let v = remember(
        &mut s,
        json!({"facts": [{"about": alder, "under": tile(G_NPC, TIES, 2, &alder), "set": {"tie_note": "they quarrelled at the ford"}}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["under"],
        tile(G_NPC, TIES, 2, &alder).as_str(),
        "{v}"
    );
    // …or by what the parent entry says.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": alder, "entry": {"tie_with": "Marta"}, "set": {"tie_note": "she kept his secret"}}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["under"],
        tile(G_NPC, TIES, 1, &alder).as_str(),
        "{v}"
    );
    let g = ok(&s, "get", json!({"id": alder}));
    let entries = g["record"]["ties"].as_array().unwrap();
    let of = |name: &str| {
        entries
            .iter()
            .find(|t| t["tie_with"]["name"] == name)
            .unwrap_or_else(|| panic!("{g}"))
    };
    assert!(
        of("Hroth")
            .to_string()
            .contains("they quarrelled at the ford"),
        "{g}"
    );
    assert!(
        of("Marta").to_string().contains("she kept his secret")
            && !of("Marta").to_string().contains("quarrelled"),
        "{g}"
    );
    assert_eq!(
        of("Marta")["tie_since_group"]["tie_since"],
        "0800",
        "the base's nested value is still there: {g}"
    );
    assert_eq!(
        found(&s, "npc", json!({"text": {"query": "quarrelled"}})),
        std::slice::from_ref(&alder)
    );

    // A single-valued nested group is single PER PARENT: Marta's tie has a
    // date (replace needed), Hroth's has none.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": alder, "entry": {"tie_with": "Marta"}, "set": {"tie_since": "0801"}}]}),
    );
    assert!(
        e.contains("single-valued") && e.contains("\"replace\": true"),
        "{e}"
    );
    remember(
        &mut s,
        json!({"facts": [{"about": alder, "entry": {"tie_with": "Hroth"}, "set": {"tie_since": "0805"}}]}),
    );
    remember(
        &mut s,
        json!({"facts": [{"about": alder, "entry": {"tie_with": "Marta"}, "set": {"tie_since": "0801"}, "replace": true}]}),
    );
    assert_eq!(
        ties(&s, &alder),
        [
            tie("Hroth", "Rival", "0805"),
            tie("Marta", "Friend", "0801")
        ]
    );
    assert_eq!(
        ok(
            &s,
            "query",
            json!({"model": "npc", "where": {"range": {"path": "tie_since", "in": "0800"}}})
        )["count"],
        0,
        "the base's date under that tie is stood in for"
    );

    // The parent and the nested value in ONE fact: the child sits under the new entry.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": alder, "set": {"tie_with": "Ysolde", "tie_kind": "Ally", "tie_since": "0812", "tie_note": "met on the road"}}]}),
    );
    let made = v["remembered"][0]["tiles"].as_array().unwrap();
    assert_eq!(made.len(), 3, "{v}");
    assert!(
        made[1]["under"] == made[0]["tile"] && made[2]["under"] == made[0]["tile"],
        "{v}"
    );
    assert_eq!(
        ties(&s, &alder),
        [
            tie("Hroth", "Rival", "0805"),
            tie("Marta", "Friend", "0801"),
            tie("Ysolde", "Ally", "0812")
        ]
    );
    // Forgetting the entry forgets what was remembered under it.
    let parent = made[0]["tile"].as_str().unwrap().to_string();
    let v = remember(&mut s, json!({"forget": [parent]}));
    assert_eq!(v["forgotten"].as_array().unwrap().len(), 3, "{v}");
    assert!(
        v["forgotten_beneath"]
            .as_str()
            .unwrap()
            .starts_with("2 of those"),
        "{v}"
    );
    assert_eq!(
        ties(&s, &alder),
        [
            tie("Hroth", "Rival", "0805"),
            tie("Marta", "Friend", "0801")
        ]
    );

    // NO parent entry: an empty one is made, said, and not counted as a fact…
    let v = remember(
        &mut s,
        json!({"facts": [{"about": ysolde, "set": {"tie_note": "keeps to herself"}}]}),
    );
    let note = tile_of(&v);
    assert!(
        v["remembered"][0]["tiles"][0]["under_new_entry"]
            .as_str()
            .unwrap()
            .contains("'ties' had no entry"),
        "{v}"
    );
    let before = v["memory"]["facts"].as_u64().unwrap();
    assert_eq!(stored(&s, &ysolde, G_NPC, TIES).len(), 1);
    let g = ok(&s, "get", json!({"id": ysolde}));
    assert!(
        g["record"]["ties"].to_string().contains("keeps to herself"),
        "{g}"
    );
    assert_eq!(
        g["remembered"]["facts"].as_array().unwrap().len(),
        1,
        "the empty parent is not listed as a fact: {g}"
    );
    // …a second nested value goes under it (it is now the record's one entry)…
    let v = remember(
        &mut s,
        json!({"facts": [{"about": ysolde, "set": {"tie_since": "0810"}}]}),
    );
    assert_eq!(v["memory"]["facts"], before + 1, "{v}");
    assert!(
        v["remembered"][0]["tiles"][0]
            .get("under_new_entry")
            .is_none(),
        "{v}"
    );
    assert_eq!(stored(&s, &ysolde, G_NPC, TIES).len(), 1);
    // …"under": "new" makes another…
    let v = remember(
        &mut s,
        json!({"facts": [{"about": ysolde, "under": "new", "set": {"tie_note": "a second tie, nothing known of it"}}]}),
    );
    let second = tile_of(&v);
    assert_eq!(stored(&s, &ysolde, G_NPC, TIES).len(), 2);
    // …and each goes when the last thing under it does.
    remember(&mut s, json!({"forget": [second]}));
    assert_eq!(stored(&s, &ysolde, G_NPC, TIES).len(), 1);
    let since = s
        .memory
        .as_ref()
        .unwrap()
        .facts()
        .iter()
        .find(|f| f.resource_id == ysolde && f.shown.contains_key("tie_since"))
        .unwrap()
        .tile_id
        .clone();
    remember(&mut s, json!({"forget": [note, since]}));
    assert!(stored(&s, &ysolde, G_NPC, TIES).is_empty());
    assert!(
        !s.memory
            .as_ref()
            .unwrap()
            .facts()
            .iter()
            .any(|f| f.resource_id == ysolde),
        "the scaffold went with them"
    );
    assert!(ok(&s, "get", json!({"id": ysolde}))
        .get("remembered")
        .is_none());

    for (fact, want) in [
        (
            json!({"about": alder, "under": "00000000-0000-4000-8000-00000000dead", "set": {"tie_note": "x"}}),
            "is not an entry of this record",
        ),
        // An entry, but not of the group these fields sit under.
        (
            json!({"about": alder, "under": tile(G_NPC, STANDING, 1, &alder), "set": {"tie_note": "x"}}),
            "is an entry of 'standing",
        ),
        (
            json!({"about": alder, "under": tile(G_NPC, TIES, 1, &alder), "set": {"standing": "Shunned"}, "replace": true}),
            "no field set here is in a nested field group",
        ),
        (
            json!({"about": alder, "under": "new", "entry": {"tie_with": "Marta"}, "set": {"tie_note": "x"}}),
            "not both",
        ),
    ] {
        let e = refused(&mut s, json!({"facts": [fact.clone()]}));
        assert!(e.contains(want), "{fact}: {e}");
    }
}

/// One's own entry is changed (it gets a new tile id): what was remembered
/// under it moves with it, and a nested single value set again afterwards is
/// still ONE tile under that entry.
#[test]
fn what_was_remembered_under_an_entry_moves_with_it_when_the_entry_changes() {
    let (mut s, _) = open("st-reparent");
    let ysolde = npc(4);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": ysolde, "set": {"tie_with": "Hroth", "tie_kind": "Rival", "tie_since": "0810", "tie_note": "over a debt"}}]}),
    );
    let first = tile_of(&v);
    let v = remember(
        &mut s,
        json!({"facts": [{"about": ysolde, "entry": {"tie_with": "Hroth"}, "set": {"tie_kind": "Enemy"}}]}),
    );
    let second = tile_of(&v);
    assert_ne!(first, second, "{v}");
    assert_eq!(v["remembered"][0]["replaced"], json!([first]), "{v}");
    assert_eq!(ties(&s, &ysolde), [tie("Hroth", "Enemy", "0810")]);
    assert!(ok(&s, "get", json!({"id": ysolde}))["record"]["ties"]
        .to_string()
        .contains("over a debt"));
    for nested in [TIE_SINCE, TIE_NOTES] {
        let held = stored(&s, &ysolde, G_NPC, nested);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].parenttile_id.as_deref(), Some(second.as_str()));
    }
    remember(
        &mut s,
        json!({"facts": [{"about": ysolde, "set": {"tie_since": "0811"}, "replace": true}]}),
    );
    assert_eq!(
        stored(&s, &ysolde, G_NPC, TIE_SINCE).len(),
        1,
        "one date under the tie, not two"
    );
    assert_eq!(ties(&s, &ysolde), [tie("Hroth", "Enemy", "0811")]);
    assert_eq!(
        ok(
            &s,
            "query",
            json!({"model": "npc", "where": {"range": {"path": "tie_since", "in": "0810"}}})
        )["count"],
        0
    );
}

// ------------------------------------------------------------------ geometry

/// The bug this fixes: the topmost entry row of a record wins whole, so a base
/// Place that gained ANY remembered fact lost its map pin and render fields in
/// the caller's view. The overlay now restates them.
#[test]
fn a_base_record_with_a_remembered_fact_keeps_its_geometry_and_render_columns() {
    let (mut s, dir) = open("st-restate");
    let row = |s: &Session, id: &str| {
        s.reader
            .render_summaries(&[id.to_string()])
            .unwrap()
            .remove(id)
            .unwrap()
    };
    let legacy = |s: &Session, id: &str| {
        s.reader
            .resource_entries(&[id.to_string()])
            .unwrap()
            .remove(id)
            .unwrap()
            .1
    };
    let before = row(&s, &place(1));
    assert_eq!(
        before.1.as_deref(),
        Some(r#"{"type":"Point","coordinates":[10.1,50.05]}"#),
        "the base's pin"
    );
    assert_eq!(
        before.3.as_deref(),
        Some(r#"{"status":"Burned"}"#),
        "the base's render field"
    );
    let in_box = json!({"bbox": bbox(10.1, 50.05)});
    let in_grid = json!({"grid_box": cells(10.1, 50.05)});
    assert_eq!(found(&s, "place", in_box.clone()), [place(1)]);
    assert_eq!(found(&s, "place", in_grid.clone()), [place(1)]);

    // A fact that has nothing to do with geometry.
    remember(
        &mut s,
        json!({"facts": [{"about": place(1), "set": {"tags": "Haunted"}}]}),
    );
    assert_eq!(
        row(&s, &place(1)),
        before,
        "name, pin, render summary and render fields are as the base has them"
    );
    assert_eq!(legacy(&s, &place(1)).as_deref(), Some("hollowmere"));
    assert_eq!(found(&s, "place", in_box.clone()), [place(1)]);
    assert_eq!(found(&s, "place", in_grid.clone()), [place(1)]);
    let g = ok(&s, "get", json!({"id": place(1)}));
    assert_eq!(
        g["record"]["geometry_group"]["geometry"],
        hollowmere_polygon(),
        "{g}"
    );
    let sc = ok(&s, "scene", json!({"about": place(1)}));
    assert_eq!(
        sc["entities"][0]["fields"]["geometry"],
        json!({"geometry": "Polygon", "features": 1, "positions": 5, "bbox": [10.0, 50.0, 10.2, 50.1]}),
        "{sc}"
    );
    // What the overlay itself says of the record (the row that wins): read
    // from the overlay head alone.
    let layer = s.memory.as_ref().unwrap().layer().unwrap();
    let alone = ros_madair_duck::DuckReader::open_layers_with_policy(
        &[layer.as_path()],
        &TrustPolicy::permissive(),
    )
    .unwrap();
    assert_eq!(
        alone
            .render_summaries(&[place(1)])
            .unwrap()
            .remove(&place(1))
            .unwrap(),
        before
    );

    // A record with NO geometry in the base has none restated.
    remember(
        &mut s,
        json!({"facts": [{"about": place(3), "set": {"status": "Ruined"}}]}),
    );
    assert_eq!(row(&s, &place(3)).1, None);
    // After a restart the restated row is re-read from the base, and is the same.
    drop(alone);
    drop(s);
    let mut s = open_plain();
    s.attach_memory(&dir, None).unwrap();
    assert_eq!(row(&s, &place(1)), before);
    assert_eq!(found(&s, "place", in_grid), [place(1)]);
    // Forgetting everything leaves the base as it was.
    let all: Vec<String> = s
        .memory
        .as_ref()
        .unwrap()
        .facts()
        .iter()
        .map(|f| f.tile_id.clone())
        .collect();
    remember(&mut s, json!({"forget": all}));
    assert_eq!(row(&s, &place(1)), before);
    assert_eq!(found(&s, "place", in_box), [place(1)]);
}

/// A geometry is given as GeoJSON (a Geometry, a Feature or a
/// FeatureCollection), stored as a FeatureCollection, shown by `get` and
/// `scene`, and answers both spatial conditions.
#[test]
fn a_remembered_geometry_is_stored_shown_and_found() {
    let (mut s, dir) = open("st-geometry");
    let p = G_PLACE;
    let pin = |s: &Session, id: &str| {
        s.reader
            .render_summaries(&[id.to_string()])
            .unwrap()
            .remove(id)
            .unwrap()
            .1
    };
    // A record that had none: a bare Point.
    let at_tower = json!({"bbox": bbox(12.0, 52.0)});
    assert_eq!(found(&s, "place", at_tower.clone()), Vec::<String>::new());
    let v = remember(
        &mut s,
        json!({"facts": [{"about": place(3), "set": {"geometry": {"type": "Point", "coordinates": [12.0, 52.0]}}, "note": "paced out from the ford"}]}),
    );
    assert_eq!(
        v["remembered"][0]["tiles"][0]["fields"]["geometry"],
        json!({"geometry": "Point", "features": 1, "positions": 1, "bbox": [12.0, 52.0, 12.0, 52.0]}),
        "{v}"
    );
    let fc = json!({"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [12.0, 52.0]}}]});
    assert_eq!(
        stored(&s, &place(3), p, GEOMETRY)[0].data[&node(p, GEOMETRY, 1)],
        fc
    );
    // alizarin reads that form as a geometry value, unchanged.
    let read = alizarin_core::type_coercion::coerce_value_with_concepts(
        "geojson-feature-collection",
        &fc,
        None,
        None,
        None,
    );
    assert!(!read.is_error(), "{:?}", read.error);
    assert_eq!(read.tile_data, fc);
    assert_eq!(
        ok(&s, "get", json!({"id": place(3)}))["record"]["geometry_group"]["geometry"],
        fc
    );
    let sc = ok(&s, "scene", json!({"about": place(3)}));
    assert_eq!(
        sc["entities"][0]["fields"]["geometry"]["bbox"],
        json!([12.0, 52.0, 12.0, 52.0]),
        "{sc}"
    );
    assert_eq!(
        sc["entities"][0]["remembered"]["facts"][0]["fields"]["geometry"]["geometry"], "Point",
        "{sc}"
    );
    assert_eq!(found(&s, "place", at_tower.clone()), [place(3)]);
    assert_eq!(
        found(&s, "place", json!({"grid_box": cells(12.0, 52.0)})),
        [place(3)]
    );
    assert_eq!(
        pin(&s, &place(3)).as_deref(),
        Some(r#"{"type":"Point","coordinates":[12,52]}"#),
        "the map pin is the remembered point"
    );
    assert_eq!(
        found(&s, "place", json!({"has_value": {"path": "geometry"}})),
        [place(1), place(2), place(3)]
    );

    // A record that had one: replaced (single-valued), as a Feature holding a polygon.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": place(1), "set": {"geometry": {"type": "Point", "coordinates": [20.0, 40.0]}}}]}),
    );
    assert!(
        e.contains("single-valued") && e.contains("\"replace\": true"),
        "{e}"
    );
    let moved = json!({"type": "Feature", "properties": {"surveyed": "0812"}, "geometry":
        {"type": "Polygon", "coordinates": [[[20.0, 40.0], [20.4, 40.0], [20.4, 40.2], [20.0, 40.2], [20.0, 40.0]]]}});
    remember(
        &mut s,
        json!({"facts": [{"about": place(1), "set": {"geometry": moved}, "replace": true}]}),
    );
    for (cond, near) in [("bbox", bbox as fn(f64, f64) -> Value), ("grid_box", cells)] {
        assert_eq!(
            found(&s, "place", json!({cond: near(20.2, 40.1)})),
            [place(1)],
            "{cond}: found where it now is"
        );
        assert_eq!(
            found(&s, "place", json!({cond: near(10.1, 50.05)})),
            Vec::<String>::new(),
            "{cond}: not where the base had it"
        );
    }
    assert_eq!(
        pin(&s, &place(1)).as_deref(),
        Some(r#"{"type":"Point","coordinates":[20.2,40.1]}"#)
    );
    let g = ok(&s, "get", json!({"id": place(1)}));
    assert_eq!(
        g["record"]["geometry_group"]["geometry"]["features"][0], moved,
        "{g}"
    );
    // A new record with a geometry, sent as JSON text.
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "place", "name": "The Gibbet Stone"}},
        "set": {"geometry": "{\"type\": \"Point\", \"coordinates\": [30.5, 45.5]}", "kind": "Ruin"}}]}),
    );
    let stone = v["remembered"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        found(&s, "place", json!({"bbox": bbox(30.5, 45.5)})),
        std::slice::from_ref(&stone)
    );
    assert_eq!(
        found(&s, "place", json!({"grid_box": cells(30.5, 45.5)})),
        std::slice::from_ref(&stone)
    );

    // After a restart, and after forgetting: the base's geometry is back.
    drop(s);
    let mut s = open_plain();
    s.attach_memory(&dir, None).unwrap();
    assert_eq!(
        found(&s, "place", json!({"grid_box": cells(20.2, 40.1)})),
        [place(1)]
    );
    let mine = s
        .memory
        .as_ref()
        .unwrap()
        .facts()
        .iter()
        .find(|f| f.resource_id == place(1))
        .unwrap()
        .tile_id
        .clone();
    remember(&mut s, json!({"forget": [mine]}));
    for (cond, near) in [("bbox", bbox as fn(f64, f64) -> Value), ("grid_box", cells)] {
        assert_eq!(
            found(&s, "place", json!({cond: near(10.1, 50.05)})),
            [place(1)],
            "{cond}"
        );
        assert_eq!(
            found(&s, "place", json!({cond: near(20.2, 40.1)})),
            Vec::<String>::new(),
            "{cond}"
        );
    }
    assert_eq!(
        pin(&s, &place(1)).as_deref(),
        Some(r#"{"type":"Point","coordinates":[10.1,50.05]}"#)
    );
}

#[test]
fn a_geometry_that_is_not_well_formed_is_refused_by_name() {
    let (mut s, _) = open("st-geometry-refuse");
    let many: Vec<Value> = (0..=ros_madair_handlers::geojson::MAX_POSITIONS)
        .map(|i| json!([(i % 300) as f64 / 10.0, 5.0]))
        .collect();
    for (geometry, want) in [
        (
            json!("somewhere north of the ford"),
            "takes a GeoJSON Geometry, Feature or FeatureCollection",
        ),
        (json!([12.0, 52.0]), "must be a GeoJSON object"),
        (
            json!({"type": "Circle", "coordinates": [12.0, 52.0]}),
            "not a GeoJSON geometry type",
        ),
        (
            json!({"type": "Point", "coordinates": [52.0, 112.0]}),
            "latitude in -90..90",
        ),
        (
            json!({"type": "Point", "coordinates": [12.0, null]}),
            "not a finite number",
        ),
        (
            json!({"type": "Polygon", "coordinates": [[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]]}),
            "the ring is not closed",
        ),
        (
            json!({"type": "LineString", "coordinates": [[0.0, 0.0]]}),
            "at least 2 positions",
        ),
        (
            json!({"type": "FeatureCollection", "features": []}),
            "no features",
        ),
        (
            json!({"type": "Feature", "properties": {}, "geometry": null}),
            "no geometry",
        ),
        (
            json!({"type": "LineString", "coordinates": many}),
            "more than 20000 positions",
        ),
    ] {
        let args = json!({"facts": [{"about": place(3), "set": {"geometry": geometry}}]});
        let e = refused(&mut s, args.clone());
        assert!(
            e.contains(want) && e.contains("'geometry'"),
            "{want}: {}",
            e.chars().take(400).collect::<String>()
        );
    }
    // A list-valued geometry field: a second geometry beside the first is
    // refused (one footprint per record is indexed for the grid); the one
    // there is changed instead.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": place(2), "set": {"markers": {"type": "Point", "coordinates": [11.2, 51.2]}}}]}),
    );
    assert!(
        e.contains("a second geometry cannot be added")
            && e.contains(&tile(G_PLACE, MARKERS, 1, &place(2))),
        "{e}"
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": place(2), "replaces": tile(G_PLACE, MARKERS, 1, &place(2)), "set": {"markers": {"type": "Point", "coordinates": [11.2, 51.2]}}}]}),
    );
    assert!(
        v["remembered"][0]["tiles"][0]["stands_in_for"].is_string(),
        "{v}"
    );
    assert_eq!(stored(&s, &place(2), G_PLACE, MARKERS).len(), 1);
    // An entry is not picked by its geometry.
    let e = refused(
        &mut s,
        json!({"facts": [{"about": place(2), "entry": {"markers": {"type": "Point", "coordinates": [11.2, 51.2]}}, "set": {"markers": {"type": "Point", "coordinates": [11.3, 51.3]}}}]}),
    );
    assert!(e.contains("cannot be picked by 'markers'"), "{e}");
}

// --------------------------------------------------------------- writability

/// What cannot be written is refused by name, and `browse`, `overview` and
/// `browse … describe` say so beforehand, per field; a server with no memory
/// says nothing of writing at all.
#[test]
fn what_is_not_writable_is_refused_by_name_and_marked_where_fields_are_listed() {
    let (mut s, _) = open("st-writable");
    let e = refused(
        &mut s,
        json!({"facts": [{"about": place(1), "set": {"photo": "eel.png"}}]}),
    );
    assert!(e.contains("'photo' is a file-list field, which `remember` does not write: files are not kept in a memory layer"), "{e}");
    assert!(
        e.contains("concept, concept-list") && e.contains("geojson-feature-collection"),
        "it says what IS written: {e}"
    );

    let b = ok(&s, "browse", json!({"model": "place"}));
    let fields = b["fields"].as_array().unwrap();
    let marked: Vec<&str> = fields
        .iter()
        .filter(|f| f.get("writable").is_some())
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        marked,
        ["photo"],
        "only what would be refused is marked: {b}"
    );
    let photo = fields.iter().find(|f| f["id"] == "photo").unwrap();
    assert_eq!(
        (&photo["writable"], &photo["not_writable_because"]),
        (
            &json!(false),
            &json!("files are not kept in a memory layer")
        ),
        "{b}"
    );
    assert!(
        b["remember"]
            .as_str()
            .unwrap()
            .contains("except one marked \"writable\": false"),
        "{b}"
    );
    // Every field `browse` does not mark is in fact accepted.
    for (field, value) in [
        ("kind", json!("Ruin")),
        ("tags", json!("Damp")),
        (
            "geometry",
            json!({"type": "Point", "coordinates": [1.0, 2.0]}),
        ),
        (
            "markers",
            json!({"type": "Point", "coordinates": [1.0, 2.0]}),
        ),
        ("status", json!("Gone")),
        ("label", json!("Old Cael")),
    ] {
        assert!(!marked.contains(&field));
        let v = call_mut(&mut s, "remember", json!({"facts": [{"about": place(3), "set": {field: value}, "replace": true}], "dry_run": true}))
            .unwrap_or_else(|e| panic!("{field}: {e}"));
        assert_eq!(v["dry_run"], "nothing was written", "{field}: {v}");
    }
    let npcs = ok(&s, "browse", json!({"model": "npc"}));
    assert!(
        npcs["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f.get("writable").is_none()),
        "{npcs}"
    );
    let since = npcs["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "tie_since")
        .unwrap();
    assert_eq!(
        since["path"], "ties.tie_since_group.tie_since",
        "the path shows the nesting: {npcs}"
    );

    let o = ok(&s, "overview", json!({}));
    assert_eq!(
        o["memory"]["writable"]["every_field_except"],
        json!(["Place.photo (file-list)"]),
        "{o}"
    );
    let d = ok(&s, "browse", json!({"model": "place", "describe": "photo"}));
    let hit = d["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "photo")
        .unwrap_or_else(|| panic!("{d}"));
    assert_eq!(hit["writable"], false, "{d}");
    assert!(
        d["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["id"] != "photo")
            .all(|f| f.get("writable").is_none()),
        "{d}"
    );

    // The tool's own words name what is accepted.
    let list = tool_list_for(&s);
    let tool = list["tools"].as_array().unwrap().last().unwrap();
    let said = tool["description"].as_str().unwrap();
    for word in [
        "vocabulary term",
        "GeoJSON",
        "\"entry\"",
        "\"under\"",
        "stands_in_for",
        "NESTED",
    ] {
        assert!(said.contains(word), "{word}: {said}");
    }
    let props = &tool["inputSchema"]["properties"]["facts"]["items"]["properties"];
    for key in [
        "about", "set", "note", "replace", "replaces", "entry", "under",
    ] {
        assert!(props.get(key).is_some(), "{key}: {props}");
    }
    let told = instructions_for(&s);
    assert!(
        told.contains("as the TERM, not as prose")
            && told.contains("geometry (GeoJSON)")
            && told.contains("\"entry\""),
        "{told}"
    );

    // Read-only: nothing anywhere speaks of writing.
    let ro = open_plain();
    let b = ok(&ro, "browse", json!({"model": "place"}));
    assert!(
        b.get("remember").is_none() && !b.to_string().contains("writable"),
        "{b}"
    );
    assert!(ok(&ro, "overview", json!({})).get("memory").is_none());
    assert!(!ok(
        &ro,
        "browse",
        json!({"model": "place", "describe": "photo"})
    )
    .to_string()
    .contains("writable"));
}

/// A remembered date beside a base date of the same field: only the one
/// that was remembered is marked on the timeline.
#[test]
fn a_remembered_date_beside_a_base_date_is_the_only_one_marked() {
    let (mut s, _) = open("st-dated");
    remember(
        &mut s,
        json!({"facts": [{"about": npc(1), "entry": {"tie_with": "Hroth"}, "set": {"tie_since": "0805"}}]}),
    );
    let sc = ok(&s, "scene", json!({"about": npc(1)}));
    let timeline = sc["timeline"].as_array().unwrap();
    let at = |date: &str| {
        timeline
            .iter()
            .find(|t| t["date"] == date)
            .unwrap_or_else(|| panic!("{sc}"))
    };
    assert_eq!(at("0805")["remembered"], true, "{sc}");
    assert!(
        at("0800").get("remembered").is_none(),
        "the base's date under the other tie is the base's: {sc}"
    );
}
