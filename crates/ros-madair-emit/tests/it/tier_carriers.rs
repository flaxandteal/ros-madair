// SPDX-License-Identifier: AGPL-3.0-or-later
//! **What else a tiered head could carry of what the tier excludes** — the
//! per-resource columns that are computed from a resource's tiles or its link
//! cache BESIDE the per-tile stores the field cut already covers:
//!
//! | column (file)                                   | source                          |
//! |-------------------------------------------------|---------------------------------|
//! | `render_fields` (`resources_*`, `grid_*`)       | the configured nodes' values    |
//! | `render_summary` (`resources_*`, `grid_*`)      | linked resources' titles        |
//! | `geo_descriptor`, grid cells, `cluster_key`     | the first geometry              |
//! | `__cache` in a tile's `data` (`tiles_*`)        | linked resources' titles        |
//!
//! Each is probed with a distinctive value on a node in an EXCLUDED nodegroup
//! (and, for the link titles, a target in an EXCLUDED model), by searching every
//! file of the head — raw bytes and decoded rows — with the untiered head as the
//! positive control.
//!
//! Also pinned: what a tiered head DOES still say about an excluded field (its
//! nodegroup id, in the manifest's own declaration and nowhere else) and about
//! an excluded model's record (nothing: a kept link to it is cut).
//!
//! The whole-head version of this — every name, label and id a tier excludes,
//! with the model graphs copied in — is `ros-madair-duck/tests/tier_absence.rs`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use duckdb::Connection;
use ros_madair_emit::{ClusterConfig, TierFilter};
use ros_madair_handlers::default_registry;
use serde_json::{json, Value};

const G_BUILDING: &str = "d1000000-0000-4000-8000-000000000001";
const G_PERSON: &str = "d1000000-0000-4000-8000-000000000002";
const ROOT_B: &str = "d1000000-0000-4000-8000-0000000000f1";
const ROOT_P: &str = "d1000000-0000-4000-8000-0000000000f2";
// Kept nodegroup: a text field and a link field.
const NG_OPEN: &str = "d2000000-0000-4000-8000-0000000000a0";
const N_KIND: &str = "d2000000-0000-4000-8000-0000000000a1";
const N_OWNER: &str = "d2000000-0000-4000-8000-0000000000a2";
// Excluded nodegroup: a text field (configured as a render field), the ONLY
// geometry, and a link field.
const NG_CLOSED: &str = "d2000000-0000-4000-8000-0000000000c0";
const N_KEYROLE: &str = "d2000000-0000-4000-8000-0000000000c1";
const N_SPOT: &str = "d2000000-0000-4000-8000-0000000000c2";
const N_KEYHOLDER: &str = "d2000000-0000-4000-8000-0000000000c3";
const NG_PNAME: &str = "d2000000-0000-4000-8000-0000000000e0";
const N_PNAME: &str = "d2000000-0000-4000-8000-0000000000e1";

const HALL: &str = "d3000000-0000-4000-8000-000000000001";
const QUENTIN: &str = "d3000000-0000-4000-8000-000000000011"; // linked from NG_CLOSED
const URSULA: &str = "d3000000-0000-4000-8000-000000000012"; // linked from NG_OPEN

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-tiercarry-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_corpus(dir: &Path) {
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    let node = |g: &str, id: &str, ng: &str, alias: &str, dt: &str| {
        json!({"nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias, "datatype": dt,
               "graph_id": g, "istopnode": false, "is_collector": id == ng, "isrequired": false,
               "issearchable": true, "exportable": false, "sortorder": 0})
    };
    let edge = |g: &str, n: usize, from: &str, to: &str| json!({"edgeid": format!("e{n}"), "domainnode_id": from, "rangenode_id": to, "graph_id": g});
    let ng = |id: &str| json!({"nodegroupid": id, "cardinality": "1", "parentnodegroup_id": null});
    let root_b = json!({"nodeid": ROOT_B, "name": "Building", "alias": "building",
                        "datatype": "semantic", "graph_id": G_BUILDING, "istopnode": true});
    let building = json!({"graph": [{
        "graphid": G_BUILDING, "name": "Building", "root": root_b.clone(),
        "nodes": [root_b,
            node(G_BUILDING, NG_OPEN, NG_OPEN, "open", "semantic"),
            node(G_BUILDING, N_KIND, NG_OPEN, "kind", "string"),
            node(G_BUILDING, N_OWNER, NG_OPEN, "owner", "resource-instance"),
            node(G_BUILDING, NG_CLOSED, NG_CLOSED, "closed", "semantic"),
            node(G_BUILDING, N_KEYROLE, NG_CLOSED, "keyrole", "string"),
            node(G_BUILDING, N_SPOT, NG_CLOSED, "spot", "geojson-feature-collection"),
            node(G_BUILDING, N_KEYHOLDER, NG_CLOSED, "keyholder", "resource-instance")],
        "nodegroups": [ng(NG_OPEN), ng(NG_CLOSED)],
        "edges": [
            edge(G_BUILDING, 1, ROOT_B, NG_OPEN), edge(G_BUILDING, 2, NG_OPEN, N_KIND),
            edge(G_BUILDING, 3, NG_OPEN, N_OWNER), edge(G_BUILDING, 4, ROOT_B, NG_CLOSED),
            edge(G_BUILDING, 5, NG_CLOSED, N_KEYROLE), edge(G_BUILDING, 6, NG_CLOSED, N_SPOT),
            edge(G_BUILDING, 7, NG_CLOSED, N_KEYHOLDER)],
    }]});
    let root_p = json!({"nodeid": ROOT_P, "name": "Person", "alias": "person",
                        "datatype": "semantic", "graph_id": G_PERSON, "istopnode": true});
    let person = json!({"graph": [{
        "graphid": G_PERSON, "name": "Person", "root": root_p.clone(),
        "nodes": [root_p,
            node(G_PERSON, NG_PNAME, NG_PNAME, "pname_group", "semantic"),
            node(G_PERSON, N_PNAME, NG_PNAME, "pname", "string")],
        "nodegroups": [ng(NG_PNAME)],
        "edges": [edge(G_PERSON, 1, ROOT_P, NG_PNAME), edge(G_PERSON, 2, NG_PNAME, N_PNAME)],
    }]});
    std::fs::write(
        dir.join("graphs").join("building.json"),
        serde_json::to_vec(&building).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("graphs").join("person.json"),
        serde_json::to_vec(&person).unwrap(),
    )
    .unwrap();

    let text = |s: &str| json!({"en": {"value": s, "direction": "ltr"}});
    let resource = |g: &str, id: &str, name: &str, tiles: Vec<(&str, Value)>| {
        let tiles: Vec<Value> = tiles
            .into_iter()
            .enumerate()
            .map(|(k, (ng, data))| {
                json!({"tileid": format!("d4{k}00000-0000-4000-8000-{}", &id[24..]),
                       "nodegroup_id": ng, "parenttile_id": null, "resourceinstance_id": id,
                       "sortorder": 0, "provisionaledits": null, "data": data})
            })
            .collect();
        json!({
            "resourceinstance": {"resourceinstanceid": id, "graph_id": g, "name": name,
                "legacyid": null,
                "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
            "tiles": tiles,
        })
    };
    let spot = json!({"type": "FeatureCollection", "features": [
        {"type": "Feature", "properties": {},
         "geometry": {"type": "Point", "coordinates": [12.345678, 45.678912]}}]});
    let rdir = dir.join("resources").join("all");
    std::fs::create_dir_all(&rdir).unwrap();
    std::fs::write(
        rdir.join("all.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": [
            resource(G_BUILDING, HALL, "Alpha Hall", vec![
                (NG_OPEN, json!({N_KIND: text("granary"), N_OWNER: [{"resourceId": URSULA}]})),
                (NG_CLOSED, json!({N_KEYROLE: text("zebrakeeper"), N_SPOT: spot,
                                   N_KEYHOLDER: [{"resourceId": QUENTIN}]})),
            ]),
            resource(G_PERSON, QUENTIN, "Quentin Zebedee", vec![(NG_PNAME, json!({N_PNAME: text("Quentin Zebedee")}))]),
            resource(G_PERSON, URSULA, "Ursula Yarrow", vec![(NG_PNAME, json!({N_PNAME: text("Ursula Yarrow")}))]),
        ]}}))
        .unwrap(),
    )
    .unwrap();
}

fn emit(input: &Path, out: &Path, tier: Option<&TierFilter>) {
    let cfg = ClusterConfig {
        render_fields: vec!["kind".into(), "keyrole".into()],
        nodegroup_hierarchical_order: true,
        ..Default::default()
    };
    let mut by_graph = HashMap::new();
    by_graph.insert(G_BUILDING.to_string(), cfg);
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &by_graph,
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
}

fn files_of(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_of(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// The files of a head whose raw bytes contain `token`, plus the Parquet files
/// in which a decoded row (cast to text) does (`<name> (decoded)`).
fn files_containing(head: &Path, token: &str) -> BTreeSet<String> {
    let mut files = Vec::new();
    files_of(head, &mut files);
    let conn = Connection::open_in_memory().unwrap();
    let mut hits = BTreeSet::new();
    for f in files {
        let name = f.strip_prefix(head).unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&f).unwrap();
        if bytes.windows(token.len()).any(|w| w == token.as_bytes()) {
            hits.insert(name.clone());
        }
        if name.ends_with(".parquet") {
            let n: i64 = conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM read_parquet('{}') t \
                         WHERE contains(CAST(t AS VARCHAR), '{token}')",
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

fn heads(tag: &str) -> (PathBuf, PathBuf) {
    let input = scratch(&format!("{tag}-in"));
    write_corpus(&input);
    let full = scratch(&format!("{tag}-full"));
    emit(&input, &full, None);
    let tiered = scratch(&format!("{tag}-tiered"));
    emit(
        &input,
        &tiered,
        Some(&TierFilter {
            name: "public".into(),
            exclude_nodegroups: HashSet::from([NG_CLOSED.to_string()]),
            exclude_models: HashSet::from([G_PERSON.to_string()]),
            include_resources: None,
        }),
    );
    (full, tiered)
}

fn column(head: &Path, file: &str, col: &str) -> Vec<Option<String>> {
    let conn = Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!(
            "SELECT CAST({col} AS VARCHAR) FROM read_parquet('{}')",
            head.join(file).display()
        ))
        .unwrap();
    st.query_map([], |r| r.get::<_, Option<String>>(0))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

/// Nothing computed from an excluded nodegroup's tiles, or from an excluded
/// model's records, is in the tiered head.
#[test]
fn per_resource_columns_carry_nothing_of_an_excluded_field_or_model() {
    let (full, tiered) = heads("cols");
    let mut found: Vec<String> = Vec::new();
    for (what, token) in [
        (
            "a render field configured on an excluded node",
            "zebrakeeper",
        ),
        (
            "the title of a record linked through an excluded field",
            "Quentin Zebedee",
        ),
        (
            "the title of an excluded model's record linked through a KEPT field",
            "Ursula Yarrow",
        ),
        (
            "a coordinate of a geometry in an excluded nodegroup",
            "12.345678",
        ),
        (
            "the id of a record linked only through an excluded field",
            QUENTIN,
        ),
        ("an excluded node's id", N_KEYROLE),
        ("an excluded node's id", N_SPOT),
        ("an excluded node's id", N_KEYHOLDER),
    ] {
        let control = files_containing(&full, token);
        // Raw bytes or decoded rows: the stores are compressed, so a string
        // that repeats need not be in the raw bytes even where it is stored.
        assert!(
            !control.is_empty(),
            "control: {token:?} ({what}) is in the untiered head"
        );
        let hits = files_containing(&tiered, token);
        if !hits.is_empty() {
            found.push(format!("{what}: {token:?} in {hits:?}"));
        }
    }
    assert!(
        found.is_empty(),
        "in the tiered head:\n{}",
        found.join("\n")
    );

    // What the kept fields give is still there.
    let resources = format!("resources_{G_BUILDING}.parquet");
    assert_eq!(
        column(&tiered, &resources, "render_fields"),
        vec![Some(r#"{"kind":"granary"}"#.to_string())]
    );
    assert_eq!(
        column(&full, &resources, "render_fields"),
        vec![Some(
            r#"{"keyrole":"zebrakeeper","kind":"granary"}"#.to_string()
        )]
    );
    // The only geometry is excluded: no representative point, and no grid row.
    assert_eq!(column(&tiered, &resources, "geo_descriptor"), vec![None]);
    assert!(column(&full, &resources, "geo_descriptor")[0].is_some());
    assert!(column(
        &tiered,
        &format!("grid_{G_BUILDING}.parquet"),
        "resource_id"
    )
    .is_empty());
    assert_eq!(
        column(&full, &format!("grid_{G_BUILDING}.parquet"), "resource_id").len(),
        1
    );
    // No title reaches the summary: one link is through an excluded field, the
    // other's target is a record of an excluded model.
    assert_eq!(column(&tiered, &resources, "render_summary"), vec![None]);
    let full_summary = column(&full, &resources, "render_summary")[0]
        .clone()
        .unwrap();
    assert!(full_summary.contains("Quentin Zebedee") && full_summary.contains("Ursula Yarrow"));
}

/// What a tiered head still states about what it excludes — pinned so that a
/// change is a decision:
///
/// - the excluded NODEGROUP id: in `manifest.tier` (the head's declaration of
///   its own scope) only. The `tiles_<graph>.nodegroup_intervals.json` sidecar
///   (written when `nodegroup_hierarchical_order` is on) lists and numbers the
///   REMAINING nodegroups, so it gives neither the id nor the count of the
///   excluded ones;
/// - the excluded MODEL id: in `manifest.tier`;
/// - the id of an excluded model's record that a KEPT link field points at:
///   NOWHERE. The link value is cut (`tests/tier_link_cut.rs` has the rule);
///   before that rule the id stayed in the kept tile's `data` and in the edge
///   stores.
#[test]
fn what_a_tiered_head_still_states_about_what_it_excludes() {
    let (_full, tiered) = heads("states");
    let sidecar = format!("tiles_{G_BUILDING}.nodegroup_intervals.json");
    assert_eq!(
        files_containing(&tiered, NG_CLOSED),
        BTreeSet::from(["manifest.json".to_string()])
    );
    let intervals = |head: &Path| -> Value {
        serde_json::from_slice(&std::fs::read(head.join(&sidecar)).unwrap()).unwrap()
    };
    assert_eq!(intervals(&tiered), json!({NG_OPEN: [0, 0]}));
    assert_eq!(
        intervals(&_full),
        json!({NG_OPEN: [0, 0], NG_CLOSED: [1, 1]})
    );
    assert_eq!(
        files_containing(&tiered, G_PERSON),
        BTreeSet::from(["manifest.json".to_string()])
    );
    // Control: the untiered head holds the link.
    let ursula = files_containing(&_full, URSULA);
    for f in [
        format!("edges_{G_BUILDING}.parquet"),
        format!("tiles_{G_BUILDING}.parquet"),
    ] {
        assert!(ursula.contains(&f), "{f}: {ursula:?}");
    }
    assert_eq!(files_containing(&tiered, URSULA), BTreeSet::new());
    assert!(files_containing(&tiered, "Ursula").is_empty());
    // The kept tile is still there with its other value.
    assert_eq!(
        column(
            &tiered,
            &format!("tiles_{G_BUILDING}.parquet"),
            "nodegroup_id"
        ),
        vec![Some(NG_OPEN.to_string())]
    );
    let m: Value =
        serde_json::from_slice(&std::fs::read(tiered.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["tier"]["links_cut"], json!(true));
}

/// The snapshot id of [`write_corpus`] emitted UNTIERED (render fields, a
/// geometry, links and their title cache all present) by the emitter at commit
/// b3b2ba5, the last before the cuts above reached the per-resource columns.
/// They must not change an untiered head by a byte.
///
/// Re-pinned at FORMAT_VERSION 8 with alizarin 2.0.0-alpha.153, which moves every
/// snapshot id, so this is NO LONGER the id of that older emitter's head and
/// the pin no longer proves byte-identity with it (its last such value was
/// `"112bf65c4b459cd3"`, format 7). Against the format 7 emitter the same input
/// differs in the manifest (`format_version`, the clm handler version), in the
/// `ordered_*.parquet` files (interval columns) and, where SKOS XML states
/// alternative labels or scope notes, in `concept_labels.parquet` (alizarin 153
/// delivers them): checked file by file on the concept-labels corpus when this
/// was taken. What the pin protects now: with the feature off, a later change
/// that moves this output has to be noticed and explained here.
// Re-taken for alizarin 2.0.0-alpha.154 (was `c8a566cbe254cd4e`): compared file by file with the head the
// alpha.153 build emitted, every data file is byte-identical; only the manifest's `handlers`
// (the provider version of `alizarin-clm-core`) and the `snapshot_id` made from it differ.
// Re-taken for alizarin 2.0.0-alpha.157 (was `fc84d1be8cdf6754`): compared file by file with the head the
// alpha.156 build emitted, every data file is byte-identical; only the manifest's `handlers`
// (the provider version of `alizarin-clm-core`) and the `snapshot_id` made from it differ.
// Re-taken for alizarin 2.0.0-alpha.158 (was `db3ddeab18d94ee9`): the manifest's `handlers` (the provider version of
// `alizarin-clm-core`) and the `snapshot_id` made from it moved, as at every alizarin bump. Checked on the Cairn
// world (124 files, with the text index) emitted by the alpha.157 and alpha.158 builds: every file is
// byte-identical bar `manifest.json`, which differs in those two values only. This fixture was not compared.
// Re-taken for the 0.1.0-alpha.35 version bump (was `6c2e7fcc7cdebba9`): the manifest's `handlers` also records this
// workspace's own handler crate version, so the id moves at every release. Same check, same corpus: the Cairn
// world emitted by the alpha.34-numbered 157 build and by this one differs in `manifest.json` only (the two
// handler versions and the `snapshot_id`).
const SNAPSHOT_UNTIERED_BEFORE_TIER_COLUMNS: &str = "4705d0faff98d0bd";

#[test]
fn untiered_bytes_are_unchanged() {
    let (full, tiered) = heads("pin");
    let id = |head: &Path| -> String {
        let m: Value =
            serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
        m["snapshot_id"].as_str().unwrap().to_string()
    };
    assert_eq!(id(&full), SNAPSHOT_UNTIERED_BEFORE_TIER_COLUMNS);
    assert_ne!(id(&tiered), id(&full));
}

/// Rewrite the Building graph of a corpus in place.
fn edit_building(input: &Path, edit: impl FnOnce(&mut Value)) {
    let file = input.join("graphs").join("building.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    edit(&mut doc["graph"][0]);
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
}

fn try_emit(input: &Path, tier: Option<&TierFilter>) -> Result<(), String> {
    let out = scratch("try-out");
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &HashMap::new(),
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn closed_tier() -> TierFilter {
    TierFilter {
        name: "public".into(),
        exclude_nodegroups: HashSet::from([NG_CLOSED.to_string()]),
        exclude_models: HashSet::new(),
        include_resources: None,
    }
}

/// A node whose handler refuses its config (a `duration` in weeks) would be in
/// the head with no index key: the emit refuses it by name. Cut by the tier,
/// the node is not in the head and is not checked.
#[test]
fn a_node_config_its_handler_refuses_is_refused_unless_the_tier_cuts_it() {
    const N_SPAN: &str = "d2000000-0000-4000-8000-0000000000c9";
    let input = scratch("badconfig-in");
    write_corpus(&input);
    edit_building(&input, |g| {
        g["nodes"].as_array_mut().unwrap().push(json!({
            "nodeid": N_SPAN, "nodegroup_id": NG_CLOSED, "name": "span", "alias": "span",
            "datatype": "duration", "config": {"unit": "week"}, "graph_id": G_BUILDING,
            "istopnode": false, "is_collector": false, "isrequired": false,
            "issearchable": true, "exportable": false, "sortorder": 0}));
        g["edges"].as_array_mut().unwrap().push(json!({
            "edgeid": "e8", "domainnode_id": NG_CLOSED, "rangenode_id": N_SPAN,
            "graph_id": G_BUILDING}));
    });
    let e = try_emit(&input, None).expect_err("refused");
    assert!(
        e.contains(G_BUILDING) && e.contains("span") && e.contains(N_SPAN),
        "names the model and the node: {e}"
    );
    assert!(e.contains("duration config is refused"), "{e}");
    try_emit(&input, Some(&closed_tier())).expect("the tier cuts the node");
}

/// linked-text's rendered text, STORED, holds ids and value copies inside a
/// string the tier's cuts do not look into: a tiered emit refuses the model.
/// Untiered there is nothing to cut, and `on_render` stores nothing.
#[test]
fn stored_rendered_text_is_refused_under_a_tier() {
    let declare = |mode: &str| {
        let input = scratch("rendered-in");
        write_corpus(&input);
        edit_building(&input, |g| {
            g["functions_x_graphs"] = json!([{
                "id": "d5000000-0000-4000-8000-000000000001",
                "function_id": "d5000000-0000-4000-8000-000000000002",
                "graph_id": G_BUILDING,
                "config": {"provider": "linked-text", "mode": mode}}]);
        });
        input
    };
    let stored = declare("stored");
    let e = try_emit(&stored, Some(&closed_tier())).expect_err("refused");
    assert!(
        e.contains(G_BUILDING) && e.contains("stored mode") && e.contains("'public'"),
        "{e}"
    );
    try_emit(&stored, None).expect("untiered");
    try_emit(&declare("on_render"), Some(&closed_tier())).expect("on_render");
}
