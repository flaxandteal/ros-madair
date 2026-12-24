// SPDX-License-Identifier: AGPL-3.0-or-later
//! **The tier's link cut** (`ros_madair_emit`, module `tiercut`, "Links into an
//! excluded model"): a tier that excludes a model removes the VALUES of kept
//! link fields whose target is a record of that model — where the target's
//! model is known at emit — and nothing else.
//!
//! One Building model (kept) with every case, a Person model (excluded) and an
//! Org model (kept):
//!
//! | field                         | value                          | in the tiered head            |
//! |-------------------------------|--------------------------------|-------------------------------|
//! | `owners` (list, no declared   | Org, Person, a record not in   | Org and the unknown record    |
//! |  targets)                     | the input                      | stay; the Person goes         |
//! | `keeper` (declares Person     | a Person; a record not in the  | every value goes (the field   |
//! |  only: closed)                | input                          | is closed); its tiles too     |
//! | `contact` beside `note`       | a Person                       | `contact` null, `note` stays  |
//! | `contact` alone on a tile     | a Person                       | the tile is dropped           |
//! | `via`, on a tile with a child | a Person                       | the tile stays, empty         |
//!
//! Every file of the head is searched (raw bytes and decoded rows) for the
//! excluded records' ids, with the untiered head as the positive control.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use duckdb::Connection;
use ros_madair_emit::{ClusterConfig, TierFilter};
use ros_madair_handlers::default_registry;
use serde_json::{json, Value};

const G_BUILDING: &str = "e1000000-0000-4000-8000-000000000001";
const G_PERSON: &str = "e1000000-0000-4000-8000-000000000002";
const G_ORG: &str = "e1000000-0000-4000-8000-000000000003";
const ROOT_B: &str = "e1000000-0000-4000-8000-0000000000f1";
const ROOT_P: &str = "e1000000-0000-4000-8000-0000000000f2";
const ROOT_O: &str = "e1000000-0000-4000-8000-0000000000f3";

const NG_MAIN: &str = "e2000000-0000-4000-8000-0000000000a0";
const N_KIND: &str = "e2000000-0000-4000-8000-0000000000a1";
const N_OWNERS: &str = "e2000000-0000-4000-8000-0000000000a2";
const NG_KEEPER: &str = "e2000000-0000-4000-8000-0000000000b0";
const N_KEEPER: &str = "e2000000-0000-4000-8000-0000000000b1";
const NG_CONTACT: &str = "e2000000-0000-4000-8000-0000000000c0";
const N_CONTACT: &str = "e2000000-0000-4000-8000-0000000000c1";
const N_NOTE: &str = "e2000000-0000-4000-8000-0000000000c2";
const NG_PARENT: &str = "e2000000-0000-4000-8000-0000000000d0";
const N_VIA: &str = "e2000000-0000-4000-8000-0000000000d1";
const NG_CHILD: &str = "e2000000-0000-4000-8000-0000000000d5";
const N_CHILDVAL: &str = "e2000000-0000-4000-8000-0000000000d6";
const NG_PNAME: &str = "e2000000-0000-4000-8000-0000000000e0";
const N_PNAME: &str = "e2000000-0000-4000-8000-0000000000e1";
const NG_ONAME: &str = "e2000000-0000-4000-8000-0000000000e5";
const N_ONAME: &str = "e2000000-0000-4000-8000-0000000000e6";

const HALL: &str = "e3000000-0000-4000-8000-000000000001";
const BARN: &str = "e3000000-0000-4000-8000-000000000002";
const P1: &str = "e3000000-0000-4000-8000-000000000011";
const P2: &str = "e3000000-0000-4000-8000-000000000012";
const ORG: &str = "e3000000-0000-4000-8000-000000000021";
/// Not a record of the input: its model cannot be established.
const ELSEWHERE: &str = "e3000000-0000-4000-8000-0000000000ee";

const T_MAIN: &str = "e4000000-0000-4000-8000-000000000001";
const T_KEEPER: &str = "e4000000-0000-4000-8000-000000000002";
const T_CONTACT_ONLY: &str = "e4000000-0000-4000-8000-000000000003";
const T_CONTACT_NOTE: &str = "e4000000-0000-4000-8000-000000000004";
const T_PARENT: &str = "e4000000-0000-4000-8000-000000000005";
const T_CHILD: &str = "e4000000-0000-4000-8000-000000000006";
const T_BARN_MAIN: &str = "e4000000-0000-4000-8000-000000000007";
const T_BARN_KEEPER: &str = "e4000000-0000-4000-8000-000000000008";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-linkcut-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn building_graph() -> Value {
    let g = G_BUILDING;
    let node = |id: &str, ng: &str, name: &str, alias: &str, dt: &str, config: Value| {
        json!({"nodeid": id, "nodegroup_id": ng, "name": name, "alias": alias, "datatype": dt,
               "graph_id": g, "istopnode": false, "is_collector": id == ng, "isrequired": false,
               "issearchable": true, "exportable": false, "sortorder": 0, "config": config})
    };
    let edges: Vec<Value> = [
        (ROOT_B, NG_MAIN), (NG_MAIN, N_KIND), (NG_MAIN, N_OWNERS),
        (ROOT_B, NG_KEEPER), (NG_KEEPER, N_KEEPER),
        (ROOT_B, NG_CONTACT), (NG_CONTACT, N_CONTACT), (NG_CONTACT, N_NOTE),
        (ROOT_B, NG_PARENT), (NG_PARENT, N_VIA), (NG_PARENT, NG_CHILD), (NG_CHILD, N_CHILDVAL),
    ]
    .iter()
    .enumerate()
    .map(|(n, (from, to))| json!({"edgeid": format!("e{n}"), "domainnode_id": from, "rangenode_id": to, "graph_id": g}))
    .collect();
    let ng = |id: &str, card: &str, parent: Value| json!({"nodegroupid": id, "cardinality": card, "parentnodegroup_id": parent});
    let root = json!({"nodeid": ROOT_B, "name": "Building", "alias": "building",
                      "datatype": "semantic", "graph_id": g, "istopnode": true});
    json!({"graph": [{
        "graphid": g, "name": "Building", "root": root.clone(),
        "nodes": [root,
            node(NG_MAIN, NG_MAIN, "Main", "main", "semantic", json!({})),
            node(N_KIND, NG_MAIN, "Kind", "kind", "string", json!({})),
            node(N_OWNERS, NG_MAIN, "Owners", "owners", "resource-instance-list", json!({})),
            // A nodegroup whose only value-bearing field is the closed link.
            node(NG_KEEPER, NG_KEEPER, "Keepergroup", "keepergroup", "semantic", json!({})),
            node(N_KEEPER, NG_KEEPER, "Keeper", "keeper", "resource-instance",
                 json!({"graphs": [{"graphid": G_PERSON, "name": "Person"}]})),
            node(NG_CONTACT, NG_CONTACT, "Contacts", "contacts", "semantic", json!({})),
            node(N_CONTACT, NG_CONTACT, "Contact", "contact", "resource-instance",
                 json!({"graphs": [{"graphid": G_PERSON, "name": "Person"}, {"graphid": G_ORG, "name": "Org"}]})),
            node(N_NOTE, NG_CONTACT, "Note", "note", "string", json!({})),
            node(NG_PARENT, NG_PARENT, "Parent", "parent", "semantic", json!({})),
            node(N_VIA, NG_PARENT, "Via", "via", "resource-instance", json!({})),
            node(NG_CHILD, NG_CHILD, "Child", "child", "semantic", json!({})),
            node(N_CHILDVAL, NG_CHILD, "Childval", "childval", "string", json!({}))],
        "nodegroups": [ng(NG_MAIN, "1", Value::Null), ng(NG_KEEPER, "1", Value::Null),
                       ng(NG_CONTACT, "n", Value::Null), ng(NG_PARENT, "1", Value::Null),
                       ng(NG_CHILD, "n", json!(NG_PARENT))],
        "edges": edges,
        "functions_x_graphs": [
            {"id": "e8100000-0000-4000-8000-000000000001",
             "function_id": "60000000-0000-0000-0000-000000000001", "graph_id": g,
             "config": {"descriptor_types": {
                 "name": {"nodegroup_id": NG_MAIN, "string_template": "<Kind> of <Owners>"},
                 "description": {"nodegroup_id": NG_KEEPER, "string_template": "kept by <Keeper>"},
                 "slug": {"nodegroup_id": NG_MAIN, "string_template": "<Kind>"}}}}],
    }]})
}

fn simple_graph(g: &str, root: &str, name: &str, ng: &str, n: &str) -> Value {
    let r = json!({"nodeid": root, "name": name, "alias": name.to_lowercase(),
                   "datatype": "semantic", "graph_id": g, "istopnode": true});
    json!({"graph": [{
        "graphid": g, "name": name, "root": r.clone(),
        "nodes": [r,
            {"nodeid": ng, "nodegroup_id": ng, "name": "Names", "alias": "names", "datatype": "semantic",
             "graph_id": g, "istopnode": false, "is_collector": true, "isrequired": false,
             "issearchable": true, "exportable": false, "sortorder": 0},
            {"nodeid": n, "nodegroup_id": ng, "name": "Name", "alias": "name", "datatype": "string",
             "graph_id": g, "istopnode": false, "is_collector": false, "isrequired": false,
             "issearchable": true, "exportable": false, "sortorder": 0}],
        "nodegroups": [{"nodegroupid": ng, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": root, "rangenode_id": ng, "graph_id": g},
            {"edgeid": "e2", "domainnode_id": ng, "rangenode_id": n, "graph_id": g}],
    }]})
}

fn write_corpus(dir: &Path) {
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    for (file, graph) in [
        ("building.json", building_graph()),
        (
            "person.json",
            simple_graph(G_PERSON, ROOT_P, "Person", NG_PNAME, N_PNAME),
        ),
        (
            "org.json",
            simple_graph(G_ORG, ROOT_O, "Org", NG_ONAME, N_ONAME),
        ),
    ] {
        std::fs::write(
            dir.join("graphs").join(file),
            serde_json::to_vec(&graph).unwrap(),
        )
        .unwrap();
    }
    let text = |s: &str| json!({"en": {"value": s, "direction": "ltr"}});
    let tile = |id: &str, ng: &str, parent: Value, rid: &str, data: Value| {
        json!({"tileid": id, "nodegroup_id": ng, "parenttile_id": parent, "resourceinstance_id": rid,
               "sortorder": 0, "provisionaledits": null, "data": data})
    };
    let resource = |g: &str, id: &str, name: &str, description: &str, tiles: Vec<Value>| {
        json!({
            "resourceinstance": {"resourceinstanceid": id, "graph_id": g, "name": name, "legacyid": null,
                "descriptors": {"en": {"name": name, "description": description, "map_popup": ""}}},
            "tiles": tiles,
        })
    };
    let named = |g: &str, id: &str, name: &str, ng: &str, n: &str| {
        resource(
            g,
            id,
            name,
            "",
            vec![tile(
                &format!("e5{}", &id[2..]),
                ng,
                Value::Null,
                id,
                json!({n: text(name)}),
            )],
        )
    };
    let rdir = dir.join("resources").join("all");
    std::fs::create_dir_all(&rdir).unwrap();
    std::fs::write(
        rdir.join("all.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": [
            // The name is rendered from `owners`, which names a Person here.
            resource(G_BUILDING, HALL, "granary of Zqperson One", "kept by Zqperson Two", vec![
                tile(T_MAIN, NG_MAIN, Value::Null, HALL, json!({
                    N_KIND: text("granary"),
                    N_OWNERS: [{"resourceId": ORG}, {"resourceId": P1, "ontologyProperty": "x"},
                               {"resourceId": ELSEWHERE}]})),
                tile(T_KEEPER, NG_KEEPER, Value::Null, HALL, json!({N_KEEPER: [{"resourceId": P2}]})),
                tile(T_CONTACT_ONLY, NG_CONTACT, Value::Null, HALL, json!({N_CONTACT: [{"resourceId": P2}], N_NOTE: null})),
                tile(T_CONTACT_NOTE, NG_CONTACT, Value::Null, HALL, json!({N_CONTACT: [{"resourceId": P2}], N_NOTE: text("ring twice")})),
                tile(T_PARENT, NG_PARENT, Value::Null, HALL, json!({N_VIA: [{"resourceId": P1}]})),
                tile(T_CHILD, NG_CHILD, json!(T_PARENT), HALL, json!({N_CHILDVAL: text("below")})),
            ]),
            // No Person among its owners: its name stays. Its keeper is not a
            // record of the input, but the field is closed.
            resource(G_BUILDING, BARN, "barn of Zqorg", "kept by someone", vec![
                tile(T_BARN_MAIN, NG_MAIN, Value::Null, BARN, json!({N_KIND: text("barn"), N_OWNERS: [{"resourceId": ORG}]})),
                tile(T_BARN_KEEPER, NG_KEEPER, Value::Null, BARN, json!({N_KEEPER: [{"resourceId": ELSEWHERE}]})),
            ]),
            named(G_PERSON, P1, "Zqperson One", NG_PNAME, N_PNAME),
            named(G_PERSON, P2, "Zqperson Two", NG_PNAME, N_PNAME),
            named(G_ORG, ORG, "Zqorg", NG_ONAME, N_ONAME),
        ]}}))
        .unwrap(),
    )
    .unwrap();
}

fn tier() -> TierFilter {
    TierFilter {
        name: "public".into(),
        exclude_nodegroups: HashSet::new(),
        exclude_models: HashSet::from([G_PERSON.to_string()]),
        include_resources: None,
    }
}

fn emit(input: &Path, out: &Path, tier: Option<&TierFilter>) {
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &HashMap::<String, ClusterConfig>::new(),
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
}

fn heads(tag: &str) -> (PathBuf, PathBuf) {
    let input = scratch(&format!("{tag}-in"));
    write_corpus(&input);
    let full = scratch(&format!("{tag}-full"));
    emit(&input, &full, None);
    let tiered = scratch(&format!("{tag}-tiered"));
    emit(&input, &tiered, Some(&tier()));
    (full, tiered)
}

/// The files of a head whose raw bytes contain `token`, plus the Parquet files
/// in which a decoded row (cast to text) does (`<name> (decoded)`).
fn files_containing(head: &Path, token: &str) -> BTreeSet<String> {
    let conn = Connection::open_in_memory().unwrap();
    let mut hits = BTreeSet::new();
    for e in std::fs::read_dir(head).unwrap() {
        let f = e.unwrap().path();
        if f.is_dir() {
            continue;
        }
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&f).unwrap();
        if bytes.windows(token.len()).any(|w| w == token.as_bytes()) {
            hits.insert(name.clone());
        }
        if name.ends_with(".parquet") {
            let n: i64 = conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM read_parquet('{}') t WHERE contains(CAST(t AS VARCHAR), '{token}')",
                        f.display()
                    ),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            if n > 0 {
                hits.insert(format!("{name} (decoded)"));
            }
        }
    }
    hits
}

fn rows(head: &Path, file: &str, sql: &str) -> Vec<Vec<Option<String>>> {
    let conn = Connection::open_in_memory().unwrap();
    let sql = sql.replace(
        "{f}",
        &format!("read_parquet('{}')", head.join(file).display()),
    );
    let mut st = conn.prepare(&sql).unwrap();
    let mut out = Vec::new();
    let mut found = st.query([]).unwrap();
    while let Some(r) = found.next().unwrap() {
        let n = r.as_ref().column_count();
        out.push(
            (0..n)
                .map(|i| r.get::<_, Option<String>>(i).unwrap())
                .collect(),
        );
    }
    out
}

fn s(v: &str) -> Option<String> {
    Some(v.to_string())
}

#[test]
fn the_excluded_records_ids_are_in_no_file_of_the_tiered_head() {
    let (full, tiered) = heads("absent");
    for (what, token) in [
        (
            "a Person linked from a list beside permitted targets, and from a parent tile",
            P1,
        ),
        (
            "a Person linked from a closed field and from a mixed-target field",
            P2,
        ),
        ("a Person's name, as the cached title of a link", "Zqperson"),
    ] {
        assert!(
            !files_containing(&full, token).is_empty(),
            "control: {token} ({what}) is in the untiered head"
        );
        assert_eq!(files_containing(&tiered, token), BTreeSet::new(), "{what}");
    }
    // The excluded model's id is in the manifest's own declaration and nowhere
    // else; the marker says the links were cut.
    assert_eq!(
        files_containing(&tiered, G_PERSON),
        BTreeSet::from(["manifest.json".to_string()])
    );
    let manifest = |head: &Path| -> Value {
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap()
    };
    assert_eq!(manifest(&tiered)["tier"]["links_cut"], json!(true));
    assert_eq!(
        manifest(&tiered)["format_version"],
        manifest(&full)["format_version"]
    );
    // The nodegroup the closed field leaves empty has no tile and is not
    // listed: its id is nowhere in the head, the manifest included (it is not
    // one of the tier's `exclude_nodegroups`).
    assert!(!files_containing(&full, NG_KEEPER).is_empty(), "control");
    assert_eq!(files_containing(&tiered, NG_KEEPER), BTreeSet::new());
    assert_eq!(manifest(&tiered)["tier"]["exclude_nodegroups"], json!([]));
    assert!(manifest(&full).get("tier").is_none());
}

#[test]
fn permitted_and_unknown_targets_stay_and_emptied_tiles_go() {
    let (full, tiered) = heads("values");
    let tiles = format!("tiles_{G_BUILDING}.parquet");
    let data = |head: &Path, tile: &str| -> Option<Value> {
        rows(
            head,
            &tiles,
            &format!("SELECT data FROM {{f}} WHERE tileid = '{tile}'"),
        )
        .first()
        .map(|r| serde_json::from_str(r[0].as_deref().unwrap()).unwrap())
    };
    // A list with mixed targets keeps the permitted one and the one whose model
    // is unknown, in order.
    let main = data(&tiered, T_MAIN).expect("the tile stays");
    assert_eq!(
        main[N_OWNERS],
        json!([{"resourceId": ORG}, {"resourceId": ELSEWHERE}])
    );
    assert_eq!(main[N_KIND]["en"]["value"], "granary");
    assert_eq!(
        data(&full, T_MAIN).unwrap()[N_OWNERS]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    // The related-resource cache, when the emitter builds one for the tile,
    // names no cut target (`a_cache_the_input_carries_is_cut_too` covers a
    // cache the input brings).
    assert!(!main.to_string().contains("Zqperson"), "{main}");
    // A tile left with no value is dropped — also the closed field's tile whose
    // target is not a record of the input.
    for gone in [T_KEEPER, T_CONTACT_ONLY, T_BARN_KEEPER] {
        assert!(data(&full, gone).is_some(), "control: {gone}");
        assert_eq!(data(&tiered, gone), None, "{gone}");
    }
    // A tile left with another value keeps it; the link field is null.
    let note = data(&tiered, T_CONTACT_NOTE).expect("the tile stays");
    assert_eq!(note[N_CONTACT], Value::Null);
    assert_eq!(note[N_NOTE]["en"]["value"], "ring twice");
    // An emptied tile with a child stays, so the child keeps its parent.
    assert_eq!(
        data(&tiered, T_PARENT).expect("the parent stays")[N_VIA],
        Value::Null
    );
    assert_eq!(
        rows(
            &tiered,
            &tiles,
            &format!("SELECT parenttile_id FROM {{f}} WHERE tileid = '{T_CHILD}'")
        ),
        vec![vec![s(T_PARENT)]]
    );

    // The edge stores, both directions: the kept links only.
    let kept = vec![
        vec![s(HALL), s(N_OWNERS), s(ORG)],
        vec![s(HALL), s(N_OWNERS), s(ELSEWHERE)],
        vec![s(BARN), s(N_OWNERS), s(ORG)],
    ];
    for file in [
        format!("edges_{G_BUILDING}.parquet"),
        format!("redges_{G_BUILDING}.parquet"),
    ] {
        assert_eq!(
            rows(
                &tiered,
                &file,
                "SELECT src_resource, src_node, target_resource FROM {f} ORDER BY 1, 2, 3"
            ),
            kept,
            "{file}"
        );
        assert_eq!(
            rows(&full, &file, "SELECT count(*)::VARCHAR FROM {f}"),
            vec![vec![s("9")]],
            "{file}"
        );
    }
    // The relationship summary: one row per kept (field, target model) — the
    // Org, and the target outside the head — and none reaching Person.
    assert_eq!(
        rows(
            &tiered,
            "summary.parquet",
            "SELECT src_node, tgt_graph, edge_count::VARCHAR FROM {f} WHERE src_node IS NOT NULL ORDER BY 1, 2 NULLS LAST"
        ),
        vec![vec![s(N_OWNERS), s(G_ORG), s("2")], vec![s(N_OWNERS), None, s("1")]]
    );
}

#[test]
fn a_descriptor_rendered_from_a_cut_link_is_dropped() {
    let (full, tiered) = heads("descriptors");
    let entries = format!("resources_{G_BUILDING}.parquet");
    let q = "SELECT resource_id, descriptor, descriptor_description FROM {f} ORDER BY 1";
    assert_eq!(
        rows(&full, &entries, q),
        vec![
            vec![
                s(HALL),
                s("granary of Zqperson One"),
                s("kept by Zqperson Two")
            ],
            vec![s(BARN), s("barn of Zqorg"), s("kept by someone")],
        ]
    );
    // HALL's name template names `owners`, a value of which was cut from HALL:
    // the name goes. BARN's owners were all permitted: its name stays. The
    // description's template names the CLOSED field: dropped for every record.
    assert_eq!(
        rows(&tiered, &entries, q),
        vec![
            vec![s(HALL), None, None],
            vec![s(BARN), s("barn of Zqorg"), None]
        ]
    );
    assert_eq!(files_containing(&tiered, "kept by"), BTreeSet::new());
    assert_eq!(files_containing(&tiered, "granary of"), BTreeSet::new());
}

#[test]
fn a_cache_the_input_carries_is_cut_too() {
    // With the render cache off the emitter builds no cache, but writes one the
    // business data brought.
    let input = scratch("cache-in");
    write_corpus(&input);
    let path = input.join("resources").join("all").join("all.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    // As alizarin keeps a cache (alpha.160 on): a table of related resources by id.
    let entry = |id: &str, title: &str, kind: &str, graph: &str| {
        json!({"datatype": "resource-instance", "id": id, "title": title,
               "type": kind, "graphId": graph})
    };
    doc["business_data"]["resources"][0]["__cache"] = json!({"resources": {
        ORG: entry(ORG, "Zqorg", "Org", G_ORG),
        P1: entry(P1, "Zqperson One", "Person", G_PERSON),
        P2: entry(P2, "Zqperson Two", "Person", G_PERSON),
    }});
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    std::env::set_var("ROS_MADAIR_EMIT_RENDER_CACHE", "0");
    let full = scratch("cache-full");
    emit(&input, &full, None);
    let tiered = scratch("cache-tiered");
    emit(&input, &tiered, Some(&tier()));
    std::env::remove_var("ROS_MADAIR_EMIT_RENDER_CACHE");
    assert!(
        !files_containing(&full, "Zqperson One").is_empty(),
        "control"
    );
    for token in ["Zqperson", P1, P2] {
        assert_eq!(files_containing(&tiered, token), BTreeSet::new(), "{token}");
    }
    assert!(
        !files_containing(&tiered, "Zqorg").is_empty(),
        "the permitted title stays"
    );
}

#[test]
fn a_tier_without_excluded_models_is_not_touched_and_not_marked() {
    let input = scratch("nomodel-in");
    write_corpus(&input);
    let out = scratch("nomodel-out");
    emit(
        &input,
        &out,
        Some(&TierFilter {
            name: "fields".into(),
            exclude_nodegroups: HashSet::from([NG_CONTACT.to_string()]),
            exclude_models: HashSet::new(),
            include_resources: None,
        }),
    );
    let m: Value =
        serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap();
    assert!(m["tier"].get("links_cut").is_none(), "{}", m["tier"]);
    assert!(
        !files_containing(&out, P1).is_empty(),
        "links into kept models stay"
    );
}

#[test]
fn tier_graph_removes_a_closed_link_field_and_keeps_a_mixed_one() {
    let cut = ros_madair_emit::tier_graph(&building_graph(), &tier())
        .unwrap()
        .expect("a kept model");
    let g = &cut["graph"][0];
    let node_ids: Vec<&str> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n["nodeid"].as_str())
        .collect();
    // The closed field is gone, and with it its nodegroup, which it leaves
    // with nothing but its grouping node.
    assert!(
        !node_ids.contains(&N_KEEPER) && !node_ids.contains(&NG_KEEPER),
        "{node_ids:?}"
    );
    assert!(
        !g["edges"].to_string().contains(N_KEEPER) && !g["edges"].to_string().contains(NG_KEEPER)
    );
    let nodegroups: Vec<&str> = g["nodegroups"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n["nodegroupid"].as_str())
        .collect();
    assert_eq!(nodegroups, [NG_MAIN, NG_CONTACT, NG_PARENT, NG_CHILD]);
    // A field that also declares a kept model stays, without the excluded one.
    let contact = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["nodeid"] == N_CONTACT)
        .unwrap();
    assert_eq!(
        contact["config"]["graphs"],
        json!([{"graphid": G_ORG, "name": "Org"}])
    );
    // A field that declares nothing stays as it is.
    assert!(node_ids.contains(&N_OWNERS) && node_ids.contains(&N_VIA));
    // The descriptor template naming the closed field goes; the others stay
    // (the name's template names a field that is only cut value by value).
    let types = &g["functions_x_graphs"][0]["config"]["descriptor_types"];
    assert!(types.get("description").is_none(), "{types}");
    assert!(
        types.get("name").is_some() && types.get("slug").is_some(),
        "{types}"
    );
    assert!(!cut.to_string().contains(G_PERSON));
    // The excluded model has no graph at all.
    assert!(ros_madair_emit::tier_graph(
        &simple_graph(G_PERSON, ROOT_P, "Person", NG_PNAME, N_PNAME),
        &tier()
    )
    .unwrap()
    .is_none());
}
