// SPDX-License-Identifier: AGPL-3.0-or-later
//! **The native full-text index** (`text_<graphid>.parquet`): the `Expr::Text`
//! leaf, ranked `search`, layers, the tier cut, signing, and offline slices.
//!
//! Self-contained: a two-model corpus (Note, Person) emitted via the real
//! engine with the index on; overlays and tiered heads emitted the same way.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::{
    export_offline_layers, verify_slice, verify_snapshot, DuckReader, HeadTrust, LayerSpec,
    SearchFilter, SearchOptions, TextFieldGap, TextGap,
};
use ros_madair_emit::{ClusterConfig, TextIndexConfig, TierFilter};
use ros_madair_handlers::default_registry;
use ros_madair_query::{ConceptOp, Expr, Measure, Query, TextField, TextMode};
use serde_json::{json, Value};

const G_N: &str = "a0000000-0000-4000-8000-0000000000a0";
const N_ROOT: &str = "a0000000-0000-4000-8000-0000000000a1";
const NG_BODY: &str = "a1000000-0000-4000-8000-00000000000a";
const N_BODY: &str = "a1000000-0000-4000-8000-00000000000b";
const NG_SECRET: &str = "a2000000-0000-4000-8000-00000000000a";
const N_SECRET: &str = "a2000000-0000-4000-8000-00000000000b";
const NG_KIND: &str = "a3000000-0000-4000-8000-00000000000a";
const N_KIND: &str = "a3000000-0000-4000-8000-00000000000b";
const NG_ABOUT: &str = "a4000000-0000-4000-8000-00000000000a";
const N_ABOUT: &str = "a4000000-0000-4000-8000-00000000000b";
const NG_GEO: &str = "a5000000-0000-4000-8000-00000000000a";
const N_GEO: &str = "a5000000-0000-4000-8000-00000000000b";

const G_P: &str = "c0000000-0000-4000-8000-0000000000a0";
const P_ROOT: &str = "c0000000-0000-4000-8000-0000000000a1";
const NG_PNAME: &str = "c1000000-0000-4000-8000-00000000000a";
const N_PNAME: &str = "c1000000-0000-4000-8000-00000000000b";

const K_A: &str = "dddd0000-0000-4000-8000-00000000000a";
const K_B: &str = "dddd0000-0000-4000-8000-00000000000b";

const N1: &str = "0a000000-0000-4000-8000-000000000001";
const N2: &str = "0a000000-0000-4000-8000-000000000002";
const N3: &str = "0a000000-0000-4000-8000-000000000003";
const N4: &str = "0a000000-0000-4000-8000-000000000004";
const P1: &str = "0c000000-0000-4000-8000-000000000001";
const P2: &str = "0c000000-0000-4000-8000-000000000002";

const BBOX: [f64; 4] = [-1.0, -1.0, 1.0, 1.0];

use crate::trust_fixture as fx;

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-text-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn node(g: &str, id: &str, ng: &str, alias: &str, dt: &str, collector: bool) -> Value {
    json!({"nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias, "datatype": dt,
           "graph_id": g, "istopnode": false, "is_collector": collector, "isrequired": false,
           "issearchable": true, "exportable": false, "sortorder": 0})
}
fn edge(g: &str, id: &str, f: &str, t: &str) -> Value {
    json!({"edgeid": id, "domainnode_id": f, "rangenode_id": t, "graph_id": g})
}
fn nodegroup(id: &str) -> Value {
    json!({"nodegroupid": id, "cardinality": "1", "parentnodegroup_id": null})
}

/// Note: `body` (string), `secret` (string, its own nodegroup), `kind` (concept),
/// `about` (→ Person), `place` (geometry).
fn note_graph() -> Value {
    let root = json!({"nodeid": N_ROOT, "name": "Note", "alias": "note",
                      "datatype": "semantic", "graph_id": G_N, "istopnode": true});
    let fields = [
        (NG_BODY, N_BODY, "body", "string"),
        (NG_SECRET, N_SECRET, "secret", "string"),
        (NG_KIND, N_KIND, "kind", "concept"),
        (NG_ABOUT, N_ABOUT, "about", "resource-instance-list"),
        (NG_GEO, N_GEO, "place", "geojson-feature-collection"),
    ];
    let mut nodes = vec![root.clone()];
    let mut edges = Vec::new();
    for (i, (ng, n, alias, dt)) in fields.iter().enumerate() {
        nodes.push(node(
            G_N,
            ng,
            ng,
            &format!("{alias}_group"),
            "semantic",
            true,
        ));
        nodes.push(node(G_N, n, ng, alias, dt, false));
        edges.push(edge(G_N, &format!("ne{i}a"), N_ROOT, ng));
        edges.push(edge(G_N, &format!("ne{i}b"), ng, n));
    }
    json!({"graph": [{
        "graphid": G_N, "name": "Note", "root": root, "nodes": nodes,
        "nodegroups": fields.iter().map(|f| nodegroup(f.0)).collect::<Vec<_>>(),
        "edges": edges,
    }]})
}

fn person_graph() -> Value {
    let root = json!({"nodeid": P_ROOT, "name": "Person", "alias": "person",
                      "datatype": "semantic", "graph_id": G_P, "istopnode": true});
    json!({"graph": [{
        "graphid": G_P, "name": "Person", "root": root.clone(),
        "nodes": [root,
            node(G_P, NG_PNAME, NG_PNAME, "pname_group", "semantic", true),
            node(G_P, N_PNAME, NG_PNAME, "pname", "string", false)],
        "nodegroups": [nodegroup(NG_PNAME)],
        "edges": [edge(G_P, "pe1", P_ROOT, NG_PNAME), edge(G_P, "pe2", NG_PNAME, N_PNAME)],
    }]})
}

fn graph_of(doc: Value) -> StaticGraph {
    let mut g: StaticGraph = serde_json::from_value(doc["graph"][0].clone()).unwrap();
    g.build_indices();
    g
}
fn note() -> StaticGraph {
    graph_of(note_graph())
}
fn person() -> StaticGraph {
    graph_of(person_graph())
}

fn localized(en: &str) -> Value {
    json!({"en": {"value": en, "direction": "ltr"}})
}

/// A resource with the given `(nodegroup, node, value)` tiles.
fn resource(
    g: &str,
    r: &str,
    name: &str,
    description: &str,
    tiles: &[(&str, &str, Value)],
) -> Value {
    let tiles: Vec<Value> = tiles
        .iter()
        .enumerate()
        .map(|(i, (ng, n, v))| {
            json!({"tileid": format!("{}{}", i + 1, &r[1..]),
                   "nodegroup_id": ng, "parenttile_id": null, "resourceinstance_id": r,
                   "sortorder": 0, "provisionaledits": null, "data": {*n: v}})
        })
        .collect();
    json!({"resourceinstance": {"resourceinstanceid": r, "graph_id": g, "name": name, "legacyid": null,
            "descriptors": {"en": {"name": name, "description": description, "map_popup": ""}}},
           "tiles": tiles})
}

fn point(lng: f64, lat: f64) -> Value {
    json!({"type": "FeatureCollection", "features": [
        {"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [lng, lat]}}]})
}

fn n1() -> Value {
    resource(
        G_N,
        N1,
        "Aonach Mór flood report",
        "Ríomhaire logs from the river",
        &[
            (
                NG_BODY,
                N_BODY,
                json!({
                "en": {"value": "The river burst its banks near the old mill", "direction": "ltr"},
                "ga": {"value": "Bhris an abhainn", "direction": "ltr"}}),
            ),
            (NG_SECRET, N_SECRET, localized("zebrafish keycode")),
            (NG_KIND, N_KIND, json!(K_A)),
            (NG_ABOUT, N_ABOUT, json!([{"resourceId": P1}])),
            (NG_GEO, N_GEO, point(0.0, 0.0)),
        ],
    )
}
fn n2() -> Value {
    resource(
        G_N,
        N2,
        "Mill inspection",
        "",
        &[
            (
                NG_BODY,
                N_BODY,
                localized("mill mill mill wheel inspection"),
            ),
            (NG_SECRET, N_SECRET, localized("quokka")),
            (NG_KIND, N_KIND, json!(K_B)),
            (NG_ABOUT, N_ABOUT, json!([{"resourceId": P2}])),
            (NG_GEO, N_GEO, point(0.001, 0.001)),
        ],
    )
}
fn n3() -> Value {
    resource(
        G_N,
        N3,
        "River survey",
        "",
        &[
            (
                NG_BODY,
                N_BODY,
                localized(
                    "A survey of the river and the mill race, with a great many other words \
                 about hedges, culverts, bridges, weirs, sluices and footpaths besides",
                ),
            ),
            (NG_KIND, N_KIND, json!(K_A)),
            (NG_ABOUT, N_ABOUT, json!([{"resourceId": P2}])),
        ],
    )
}
fn n4() -> Value {
    resource(
        G_N,
        N4,
        "சென்னை வெள்ளம்",
        "",
        &[
            (NG_BODY, N_BODY, localized("Chennai flood வெள்ளம் notes")),
            (NG_KIND, N_KIND, json!(K_B)),
        ],
    )
}
fn people() -> Vec<Value> {
    vec![
        resource(
            G_P,
            P1,
            "Máire Ní Bhriain",
            "",
            &[(NG_PNAME, N_PNAME, localized("Máire Ní Bhriain"))],
        ),
        resource(
            G_P,
            P2,
            "Miller Jones",
            "",
            &[(NG_PNAME, N_PNAME, localized("Miller Jones"))],
        ),
    ]
}

fn all_strings() -> Option<TextIndexConfig> {
    Some(TextIndexConfig {
        all_string_nodes: true,
        ..Default::default()
    })
}

/// Emit a head from `notes` + `people`; `text` = both models' index config.
fn emit(
    tag: &str,
    notes: Vec<Value>,
    people: Vec<Value>,
    text: Option<TextIndexConfig>,
    tier: Option<TierFilter>,
) -> PathBuf {
    let dir = scratch(&format!("{tag}-in"));
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    std::fs::write(
        dir.join("graphs").join("note.json"),
        note_graph().to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("graphs").join("person.json"),
        person_graph().to_string(),
    )
    .unwrap();
    for (name, resources) in [("note", notes), ("person", people)] {
        if resources.is_empty() {
            continue;
        }
        let rdir = dir.join("resources").join(name);
        std::fs::create_dir_all(&rdir).unwrap();
        std::fs::write(
            rdir.join("data.json"),
            json!({"business_data": {"resources": resources}}).to_string(),
        )
        .unwrap();
    }
    let cfg = ClusterConfig {
        text,
        ..Default::default()
    };
    let config: HashMap<String, ClusterConfig> =
        HashMap::from([(G_N.to_string(), cfg.clone()), (G_P.to_string(), cfg)]);
    let out = scratch(&format!("{tag}-out"));
    ros_madair_emit::emit_parquet_with_progress(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &config,
        tier.as_ref(),
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
    out
}

fn base(tag: &str) -> PathBuf {
    emit(
        tag,
        vec![n1(), n2(), n3(), n4()],
        people(),
        all_strings(),
        None,
    )
}

fn open(dirs: &[&Path]) -> DuckReader {
    DuckReader::open_layers(dirs).expect("open_layers")
}

fn text(q: &str) -> Expr {
    Expr::Text {
        query: q.into(),
        fields: vec![],
        mode: TextMode::Terms,
    }
}
fn prefix(q: &str) -> Expr {
    Expr::Text {
        query: q.into(),
        fields: vec![],
        mode: TextMode::Prefix,
    }
}
fn text_in(q: &str, fields: Vec<TextField>) -> Expr {
    Expr::Text {
        query: q.into(),
        fields,
        mode: TextMode::Terms,
    }
}

fn query(model: &str, expr: Expr) -> Query {
    Query {
        model: model.into(),
        r#where: Some(expr),
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}

/// Resolve `expr` on the Note model (Person available for hops).
fn notes(duck: &DuckReader, expr: Expr) -> Vec<String> {
    let (n, p) = (note(), person());
    duck.resolve_ids_linked(&query(G_N, expr), &n, &[&p], &default_registry())
        .expect("resolve")
}
fn persons(duck: &DuckReader, expr: Expr) -> Vec<String> {
    let (n, p) = (note(), person());
    duck.resolve_ids_linked(&query(G_P, expr), &p, &[&n], &default_registry())
        .expect("resolve")
}
fn ids(xs: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = xs.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}
fn err<T>(r: Result<T, ros_madair_duck::DuckError>) -> String {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => e.to_string(),
    }
}

/// Every `term` in every `text_*.parquet` of a head.
fn all_terms(head: &Path) -> HashSet<String> {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let mut out = HashSet::new();
    let glob = format!("{}/text_*.parquet", head.display());
    let n: i64 = conn
        .query_row(&format!("SELECT count(*) FROM glob('{glob}')"), [], |r| {
            r.get(0)
        })
        .unwrap();
    if n == 0 {
        return out;
    }
    let mut stmt = conn
        .prepare(&format!("SELECT DISTINCT term FROM read_parquet('{glob}')"))
        .unwrap();
    for t in stmt.query_map([], |r| r.get::<_, String>(0)).unwrap() {
        out.insert(t.unwrap());
    }
    out
}

fn top(duck: &DuckReader, q: &str, opts: &SearchOptions) -> Vec<String> {
    duck.search(q, opts)
        .expect("search")
        .hits
        .into_iter()
        .map(|h| h.resource_id)
        .collect()
}

// ---------------------------------------------------------------------------
// The set-valued leaf
// ---------------------------------------------------------------------------

#[test]
fn single_term_and_and_prefix() {
    let head = base("leaf");
    let duck = open(&[&head]);
    assert!(duck.has_text_index());
    assert!(duck.text_unindexed().is_empty());

    // One term, anywhere in the resource (descriptor or node).
    assert_eq!(notes(&duck, text("river")), ids(&[N1, N3]));
    // Folding: fada and case, both ways.
    assert_eq!(notes(&duck, text("riomhaire")), ids(&[N1]));
    assert_eq!(notes(&duck, text("RÍOMHAIRE")), ids(&[N1]));
    assert_eq!(notes(&duck, text("Mór")), ids(&[N1]));
    // Every language of a localised string is indexed.
    assert_eq!(notes(&duck, text("abhainn")), ids(&[N1]));
    // Tamil survives as whole words.
    assert_eq!(notes(&duck, text("வெள்ளம்")), ids(&[N4]));
    assert_eq!(notes(&duck, text("சென்னை")), ids(&[N4]));

    // AND across terms — and across fields of the resource.
    assert_eq!(notes(&duck, text("river mill")), ids(&[N1, N3]));
    assert_eq!(notes(&duck, text("flood banks")), ids(&[N1]));
    assert!(notes(&duck, text("river inspection")).is_empty());
    assert!(notes(&duck, text("nonesuch")).is_empty());

    // Prefix: only the LAST term, and only in prefix mode.
    assert!(notes(&duck, text("mil")).is_empty());
    assert_eq!(notes(&duck, prefix("mil")), ids(&[N1, N2, N3]));
    assert_eq!(notes(&duck, prefix("flood ri")), ids(&[N1]));
    assert!(
        notes(&duck, prefix("floo river")).is_empty(),
        "first term is whole-word"
    );
    assert_eq!(notes(&duck, prefix("வெள்")), ids(&[N4]));

    // Model scope: the same word in another model does not leak in.
    assert_eq!(persons(&duck, prefix("mil")), ids(&[P2]));
    assert!(notes(&duck, text("miller")).is_empty());
    assert_eq!(persons(&duck, text("maire bhriain")), ids(&[P1]));
}

#[test]
fn field_restriction() {
    let head = base("fields");
    let duck = open(&[&head]);
    assert_eq!(
        notes(&duck, text_in("river", vec![TextField::name()])),
        ids(&[N3])
    );
    assert_eq!(
        notes(&duck, text_in("river", vec![TextField::description()])),
        ids(&[N1])
    );
    assert_eq!(
        notes(&duck, text_in("river", vec!["body".into()])),
        ids(&[N1, N3])
    );
    assert_eq!(
        notes(
            &duck,
            text_in("river", vec![TextField::name(), TextField::description()])
        ),
        ids(&[N1, N3])
    );
    assert_eq!(
        notes(&duck, text_in("zebrafish", vec!["secret".into()])),
        ids(&[N1])
    );
    assert!(notes(&duck, text_in("zebrafish", vec!["body".into()])).is_empty());
    // With a restriction, every term must be found within the allowed fields.
    assert!(notes(&duck, text_in("flood banks", vec!["body".into()])).is_empty());

    let (n, p) = (note(), person());
    let reg = default_registry();
    // A non-string node, an unknown alias, an empty query: clear errors.
    let e = err(duck.resolve_ids_linked(
        &query(G_N, text_in("x", vec!["kind".into()])),
        &n,
        &[&p],
        &reg,
    ));
    assert!(e.contains("not a string field"), "{e}");
    let e = err(duck.resolve_ids_linked(
        &query(G_N, text_in("x", vec!["nope".into()])),
        &n,
        &[&p],
        &reg,
    ));
    assert!(e.contains("unknown path alias"), "{e}");
    let e = err(duck.resolve_ids_linked(&query(G_N, text("—!?")), &n, &[&p], &reg));
    assert!(e.contains("no searchable term"), "{e}");
    let e = err(duck.resolve_ids_linked(
        &query(G_N, Expr::OnTile(vec![text("river")])),
        &n,
        &[&p],
        &reg,
    ));
    assert!(e.contains("on_tile"), "{e}");
}

#[test]
fn text_composes_with_structured_filters_and_hops() {
    let head = base("compose");
    let duck = open(&[&head]);
    let kind = |k: &str| Expr::Concept {
        path: "kind".into(),
        op: ConceptOp::Is,
        value: k.into(),
    };
    // Text AND a concept filter.
    assert_eq!(
        notes(&duck, Expr::All(vec![text("mill"), kind(K_A)])),
        ids(&[N1, N3])
    );
    assert_eq!(
        notes(&duck, Expr::All(vec![text("mill"), kind(K_B)])),
        ids(&[N2])
    );
    assert_eq!(
        notes(&duck, Expr::All(vec![text("flood"), kind(K_B)])),
        ids(&[N4])
    );
    // Any / Not.
    assert_eq!(
        notes(&duck, Expr::Any(vec![text("wheel"), text("வெள்ளம்")])),
        ids(&[N2, N4])
    );
    assert_eq!(notes(&duck, Expr::Not(Box::new(text("mill")))), ids(&[N4]));
    assert_eq!(
        notes(
            &duck,
            Expr::All(vec![text("mill"), Expr::Not(Box::new(text("river")))])
        ),
        ids(&[N2])
    );
    // Inside a hop: notes about a person whose text matches (scope = Person).
    let about = |w: Expr| Expr::OnLink {
        path: "about".into(),
        model: G_P.into(),
        r#where: Box::new(w),
    };
    assert_eq!(notes(&duck, about(text("miller"))), ids(&[N2, N3]));
    assert_eq!(notes(&duck, about(prefix("mái"))), ids(&[N1]));
    assert_eq!(
        notes(&duck, Expr::All(vec![about(text("jones")), text("river")])),
        ids(&[N3])
    );
    // …and from the far side: people some flood note is about.
    let subject_of = |w: Expr| Expr::OnBacklink {
        path: "about".into(),
        model: G_N.into(),
        r#where: Box::new(w),
    };
    assert_eq!(persons(&duck, subject_of(text("flood"))), ids(&[P1]));
    assert_eq!(persons(&duck, subject_of(text("mill"))), ids(&[P1, P2]));
}

#[test]
fn a_reader_without_a_text_index_refuses_text_queries() {
    let head = emit("noindex", vec![n1(), n2()], people(), None, None);
    assert!(
        all_terms(&head).is_empty(),
        "index off writes no text store"
    );
    let duck = open(&[&head]);
    assert!(!duck.has_text_index());
    assert_eq!(
        duck.text_unindexed(),
        &[
            TextGap {
                layer: 0,
                store: G_N.into()
            },
            TextGap {
                layer: 0,
                store: G_P.into()
            }
        ]
    );
    let (n, p) = (note(), person());
    let e =
        err(duck.resolve_ids_linked(&query(G_N, text("river")), &n, &[&p], &default_registry()));
    assert!(e.contains("needs the native text index"), "{e}");
    // …also when the Text leaf is buried in a hop.
    let buried = Expr::OnLink {
        path: "about".into(),
        model: G_P.into(),
        r#where: Box::new(Expr::Not(Box::new(text("x")))),
    };
    let e = err(duck.resolve_ids_linked(&query(G_N, buried), &n, &[&p], &default_registry()));
    assert!(e.contains("needs the native text index"), "{e}");
    let e = err(duck.search("river", &SearchOptions::default()));
    assert!(e.contains("needs the native text index"), "{e}");
    // A query without a Text leaf is unaffected.
    assert_eq!(notes(&duck, Expr::All(vec![])), ids(&[N1, N2]));
}

#[test]
fn only_configured_fields_are_indexed() {
    // Descriptors only (the bare `--text-index`).
    let head = emit(
        "desc",
        vec![n1(), n2()],
        people(),
        Some(TextIndexConfig::default()),
        None,
    );
    let terms = all_terms(&head);
    assert!(terms.contains("aonach") && terms.contains("riomhaire"));
    assert!(!terms.contains("burst") && !terms.contains("zebrafish"));
    // Named fields (`--text-fields body`): body, not secret.
    let cfg = TextIndexConfig {
        fields: vec!["body".into(), "pname".into()],
        ..Default::default()
    };
    let head = emit("named", vec![n1(), n2()], people(), Some(cfg), None);
    let terms = all_terms(&head);
    assert!(terms.contains("burst") && terms.contains("abhainn") && terms.contains("jones"));
    assert!(!terms.contains("zebrafish") && !terms.contains("quokka"));
    let duck = open(&[&head]);
    assert_eq!(notes(&duck, text("burst")), ids(&[N1]));
    assert!(duck.text_unindexed().is_empty());
}

// ---------------------------------------------------------------------------
// A field the index does not cover
// ---------------------------------------------------------------------------

/// `body` and `pname` indexed, `secret` not (`--text-fields body,pname`).
fn body_only() -> Option<TextIndexConfig> {
    Some(TextIndexConfig {
        fields: vec!["body".into(), "pname".into()],
        ..Default::default()
    })
}

/// A request restricted to a field NO layer indexes is refused, naming the field
/// and listing what is indexed. It used to answer "no hits" / match nothing.
#[test]
fn a_field_that_is_not_indexed_is_refused_not_answered_with_nothing() {
    let head = emit(
        "unindexed",
        vec![n1(), n2(), n3(), n4()],
        people(),
        body_only(),
        None,
    );
    let duck = open(&[&head]);
    let (n, p) = (note(), person());
    let reg = default_registry();
    let refused = |e: &str| {
        assert!(
            e.contains("text search refused: 'secret' is not in the text index of any layer"),
            "{e}"
        );
        // What IS indexed, in the request's terms.
        assert!(
            e.contains(
                r#"Indexed: {"descriptor": "description"}, {"descriptor": "name"}, 'body'."#
            ),
            "{e}"
        );
        assert!(e.contains("--text-fields secret"), "{e}");
    };

    // Ranked search.
    let opts = |fields: Vec<TextField>| SearchOptions {
        fields,
        model: Some(&n),
        ..Default::default()
    };
    refused(&err(duck.search("zebrafish", &opts(vec!["secret".into()]))));
    // The indexed fields still answer, and completely.
    let answer = duck.search("river", &opts(vec!["body".into()])).unwrap();
    assert_eq!(answer.hits.len(), 2);
    assert!(answer.is_complete());
    // One indexed field among those named: answered, and the other reported.
    let answer = duck
        .search("river", &opts(vec!["body".into(), "secret".into()]))
        .unwrap();
    assert_eq!(answer.hits.len(), 2);
    assert_eq!(
        answer.unindexed_fields,
        vec![TextFieldGap {
            layer: 0,
            store: G_N.into(),
            field: "secret".into()
        }]
    );
    assert!(!answer.is_complete());

    // The filter leaf: refused, not "no rows" — also under `not`, where it would
    // have excluded nothing and returned every note.
    let q = |e: Expr| query(G_N, e);
    let secret = || text_in("zebrafish", vec!["secret".into()]);
    refused(&err(duck.resolve_ids_linked(&q(secret()), &n, &[&p], &reg)));
    refused(&err(duck.resolve_ids_linked(
        &q(Expr::Not(Box::new(secret()))),
        &n,
        &[&p],
        &reg,
    )));
    refused(&err(duck.count_records_linked(
        &q(secret()),
        &n,
        &[&p],
        &reg,
    )));
    refused(&err(duck.resolve_ids_linked(
        &q(Expr::All(vec![text("river"), secret()])),
        &n,
        &[&p],
        &reg,
    )));
    // As a search's structured filter, and under a facet.
    refused(&err(duck.search(
        "river",
        &SearchOptions {
            filter: Some(SearchFilter {
                query: &q(secret()),
                graph: &n,
                linked: &[&p],
                registry: &reg,
            }),
            ..Default::default()
        },
    )));
    refused(&err(duck.facet_counts_linked(
        &q(secret()),
        &n,
        &[&p],
        &reg,
        &[ros_madair_query::FacetSpec::Model],
    )));
    // Inside a hop the model in scope is the hop's: Person indexes `pname`.
    let hop = Expr::OnLink {
        path: "about".into(),
        model: G_P.into(),
        r#where: Box::new(text_in("miller", vec!["pname".into()])),
    };
    assert_eq!(notes(&duck, hop), ids(&[N2, N3]));
    // The gaps of a query that IS answered are there to ask for.
    let partial = q(text_in("river", vec!["body".into(), "secret".into()]));
    assert_eq!(
        notes(&duck, partial.r#where.clone().unwrap()),
        ids(&[N1, N3])
    );
    assert_eq!(
        duck.text_field_gaps(&partial, &n, &[&p], &Default::default())
            .unwrap(),
        vec![TextFieldGap {
            layer: 0,
            store: G_N.into(),
            field: "secret".into()
        }]
    );

    // "No such field" and "not a string field" stay their own errors.
    let e = err(duck.search("x", &opts(vec!["nope".into()])));
    assert!(e.contains("unknown field alias 'nope'"), "{e}");
    let e = err(duck.search("x", &opts(vec!["kind".into()])));
    assert!(e.contains("not a string field"), "{e}");
    let e = err(duck.resolve_ids_linked(&q(text_in("x", vec!["nope".into()])), &n, &[&p], &reg));
    assert!(e.contains("unknown path alias"), "{e}");
}

/// An INDEXED field that no resource has a value for is not "not indexed": the
/// store's footer lists what it indexes, so the answer is "no hits".
#[test]
fn an_indexed_field_with_no_values_answers_no_hits() {
    let mut bare = n2();
    let tiles: Vec<Value> = bare["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["nodegroup_id"] != NG_SECRET && t["nodegroup_id"] != NG_BODY)
        .cloned()
        .collect();
    bare["tiles"] = Value::Array(tiles);
    let head = emit("empty-field", vec![bare], people(), all_strings(), None);
    let duck = open(&[&head]);
    assert!(
        !duck.text_stats().fields.contains_key(N_SECRET),
        "the fixture: no posting for the field"
    );
    let n = note();
    let answer = duck
        .search(
            "zebrafish",
            &SearchOptions {
                fields: vec!["secret".into()],
                model: Some(&n),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(answer.hits.is_empty());
    assert!(answer.is_complete());
    assert!(notes(&duck, text_in("zebrafish", vec!["secret".into()])).is_empty());
}

/// Some layers index the field and some do not: answered, with the gap reported
/// per layer and field — as a layer with no text store at all is.
#[test]
fn a_field_only_some_layers_index_is_answered_with_the_gap_reported() {
    let head = base("part-base");
    // The overlay re-emits note 1's secret, but its index covers `body` only.
    let mut edited = n1();
    for t in edited["tiles"].as_array_mut().unwrap() {
        if t["nodegroup_id"] == NG_SECRET {
            t["data"][N_SECRET] = localized("quagga keycode");
        }
    }
    let over = emit("part-over", vec![edited], vec![], body_only(), None);
    let duck = open(&[&head, &over]);
    assert!(
        duck.text_unindexed().is_empty(),
        "both layers have a text store"
    );
    let n = note();
    let gap = vec![TextFieldGap {
        layer: 1,
        store: G_N.into(),
        field: "secret".into(),
    }];
    let search = |q: &str| {
        duck.search(
            q,
            &SearchOptions {
                fields: vec!["secret".into()],
                model: Some(&n),
                ..Default::default()
            },
        )
        .unwrap()
    };
    // The overlay's secret is not searchable, and it hides the base's.
    let answer = search("quagga");
    assert!(answer.hits.is_empty());
    assert_eq!(answer.unindexed_fields, gap);
    assert!(!answer.is_complete());
    assert!(
        search("zebrafish").hits.is_empty(),
        "the base's posting is hidden"
    );
    // The base still answers for what the overlay did not touch.
    let answer = search("quokka");
    assert_eq!(answer.hits.len(), 1);
    assert_eq!(answer.unindexed_fields, gap);
    // `body` is indexed in both layers: complete.
    let answer = duck
        .search(
            "river",
            &SearchOptions {
                fields: vec!["body".into()],
                model: Some(&n),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(answer.is_complete());
    // The filter leaf answers too; its gaps are there to ask for.
    let q = query(G_N, text_in("quokka", vec!["secret".into()]));
    assert_eq!(notes(&duck, q.r#where.clone().unwrap()).len(), 1);
    assert_eq!(
        duck.text_field_gaps(&q, &n, &[&person()], &Default::default())
            .unwrap(),
        gap
    );
}

/// Where a request is both out of the tier's scope and names a field the index
/// does not cover, it is `denied` — the tier's refusal, which says nothing of
/// what is indexed — never "not in the text index". A full head (whose index
/// covers `body` and `pname` only) under a tiered one that cuts the `secret`
/// field and the Person model.
#[test]
fn denied_wins_over_not_indexed_in_a_stack() {
    let full = emit(
        "deny-full",
        vec![n1(), n2(), n3(), n4()],
        people(),
        body_only(),
        None,
    );
    let tiered = emit(
        "deny-tier",
        vec![n1(), n2(), n3(), n4()],
        people(),
        body_only(),
        Some(tier(&[NG_SECRET], &[G_P])),
    );
    let duck = open(&[&full, &tiered]);
    let (n, p) = (note(), person());
    let reg = default_registry();
    let denied = |e: String| {
        assert!(e.contains("denied") && e.contains("out of scope"), "{e}");
        assert!(
            !e.contains("not in the text index") && !e.contains("Indexed:"),
            "{e}"
        );
    };
    // `secret` is not indexed AND its nodegroup is cut.
    denied(err(duck.search(
        "zebrafish",
        &SearchOptions {
            fields: vec!["secret".into()],
            model: Some(&n),
            ..Default::default()
        },
    )));
    denied(err(duck.resolve_ids_linked(
        &query(G_N, text_in("zebrafish", vec!["secret".into()])),
        &n,
        &[&p],
        &reg,
    )));
    // The Person model is cut; its `pname` is indexed, a made-up restriction to
    // the descriptor is not what the refusal is about either.
    denied(err(duck.search(
        "miller",
        &SearchOptions {
            fields: vec!["pname".into()],
            model: Some(&p),
            ..Default::default()
        },
    )));
    denied(err(duck.resolve_ids_linked(
        &query(G_P, text_in("miller", vec!["pname".into()])),
        &p,
        &[&n],
        &reg,
    )));
    // As a search's structured filter, and inside a hop of a kept model's query.
    let on_person = query(G_P, text_in("miller", vec!["pname".into()]));
    denied(err(duck.search(
        "river",
        &SearchOptions {
            filter: Some(SearchFilter {
                query: &on_person,
                graph: &p,
                linked: &[&n],
                registry: &reg,
            }),
            ..Default::default()
        },
    )));
    let hop = Expr::OnLink {
        path: "about".into(),
        model: G_P.into(),
        r#where: Box::new(text_in("miller", vec!["pname".into()])),
    };
    denied(err(duck.resolve_ids_linked(
        &query(G_N, hop),
        &n,
        &[&p],
        &reg,
    )));
    // What is in scope still answers, and an unrestricted search returns no
    // record of the cut model.
    assert_eq!(
        notes(&duck, text_in("river", vec!["body".into()])),
        ids(&[N1, N3])
    );
    let answer = duck.search("miller", &SearchOptions::default()).unwrap();
    assert!(
        answer.hits.iter().all(|h| h.graph_id == G_N),
        "{:?}",
        answer.hits
    );
}

// ---------------------------------------------------------------------------
// Ranked search
// ---------------------------------------------------------------------------

#[test]
fn ranked_search_orders_by_bm25_with_a_stable_tie_break() {
    let head = base("rank");
    let duck = open(&[&head]);
    let n = note();
    let answer = duck
        .search(
            "mill",
            &SearchOptions {
                model: Some(&n),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(answer.is_complete());
    let order: Vec<&str> = answer.hits.iter().map(|h| h.resource_id.as_str()).collect();
    // N2: "mill" in its 2-word name and 3× in a 5-word body. N1: once in a short
    // body. N3: once in a long body. Shorter field and higher tf rank higher.
    assert_eq!(order, vec![N2, N1, N3]);
    assert!(answer.hits.windows(2).all(|w| w[0].score >= w[1].score));
    assert!(answer
        .hits
        .iter()
        .all(|h| h.score > 0.0 && h.graph_id == G_N));
    // Deterministic: the same call returns the same hits and scores.
    assert_eq!(
        answer,
        duck.search(
            "mill",
            &SearchOptions {
                model: Some(&n),
                ..Default::default()
            }
        )
        .unwrap()
    );

    // No model: hits span models and say which.
    let answer = duck
        .search(
            "mil",
            &SearchOptions {
                prefix: true,
                ..Default::default()
            },
        )
        .unwrap();
    let got: HashSet<(&str, &str)> = answer
        .hits
        .iter()
        .map(|h| (h.resource_id.as_str(), h.graph_id.as_str()))
        .collect();
    assert_eq!(
        got,
        HashSet::from([(N1, G_N), (N2, G_N), (N3, G_N), (P2, G_P)])
    );

    // AND, limit, fields.
    assert_eq!(top(&duck, "river mill", &SearchOptions::default()).len(), 2);
    assert_eq!(
        top(
            &duck,
            "mill",
            &SearchOptions {
                limit: 1,
                model: Some(&n),
                ..Default::default()
            }
        ),
        vec![N2.to_string()]
    );
    assert_eq!(
        top(
            &duck,
            "river",
            &SearchOptions {
                fields: vec![TextField::name()],
                ..Default::default()
            }
        ),
        vec![N3.to_string()]
    );
    assert_eq!(
        top(
            &duck,
            "zebrafish",
            &SearchOptions {
                fields: vec!["secret".into()],
                model: Some(&n),
                ..Default::default()
            }
        ),
        vec![N1.to_string()]
    );
    assert!(top(&duck, "", &SearchOptions::default()).is_empty());
    assert!(top(&duck, "nonesuch", &SearchOptions::default()).is_empty());

    // Equal scores fall back to resource id: two identical notes.
    let twin = |r: &str| {
        resource(
            G_N,
            r,
            "Twin",
            "",
            &[(NG_BODY, N_BODY, localized("identical words"))],
        )
    };
    let head = emit(
        "ties",
        vec![twin(N2), twin(N1), twin(N3)],
        vec![],
        all_strings(),
        None,
    );
    let duck = open(&[&head]);
    let answer = duck.search("identical", &SearchOptions::default()).unwrap();
    assert_eq!(
        answer
            .hits
            .iter()
            .map(|h| h.resource_id.as_str())
            .collect::<Vec<_>>(),
        vec![N1, N2, N3]
    );
    assert!(answer.hits.windows(2).all(|w| w[0].score == w[1].score));
}

#[test]
fn ranked_search_with_a_structured_filter() {
    let head = base("rankfilter");
    let duck = open(&[&head]);
    let (n, p) = (note(), person());
    let reg = default_registry();
    let kind_a = query(
        G_N,
        Expr::Concept {
            path: "kind".into(),
            op: ConceptOp::Is,
            value: K_A.into(),
        },
    );
    let opts = SearchOptions {
        filter: Some(SearchFilter {
            query: &kind_a,
            graph: &n,
            linked: &[&p],
            registry: &reg,
        }),
        ..Default::default()
    };
    // "mill" matches N1, N2, N3; only N1 and N3 are kind A. N2 (the top hit
    // unfiltered) is gone, and the order of the rest is unchanged.
    assert_eq!(
        top(&duck, "mill", &opts),
        vec![N1.to_string(), N3.to_string()]
    );
    // A filter that is itself a hop.
    let about_miller = query(
        G_N,
        Expr::OnLink {
            path: "about".into(),
            model: G_P.into(),
            r#where: Box::new(text("miller")),
        },
    );
    let opts = SearchOptions {
        filter: Some(SearchFilter {
            query: &about_miller,
            graph: &n,
            linked: &[&p],
            registry: &reg,
        }),
        ..Default::default()
    };
    assert_eq!(top(&duck, "river", &opts), vec![N3.to_string()]);
}

// ---------------------------------------------------------------------------
// Layers
// ---------------------------------------------------------------------------

#[test]
fn an_overlay_that_edits_text_replaces_the_base_tokens() {
    let head = base("edit-base");
    // The overlay re-emits N1 with a new body (and its other tiles unchanged).
    let mut edited = n1();
    edited["tiles"][0]["data"][N_BODY] = localized("The canal froze over");
    let over = emit("edit-over", vec![edited], vec![], all_strings(), None);
    let duck = open(&[&head, &over]);
    assert!(duck.text_unindexed().is_empty());
    assert!(notes(&duck, text("burst")).is_empty(), "old token gone");
    assert!(
        notes(&duck, text("abhainn")).is_empty(),
        "old token (other language) gone"
    );
    assert_eq!(notes(&duck, text("canal")), ids(&[N1]), "new token found");
    // Untouched resources fall through to the base.
    assert_eq!(
        notes(&duck, text("river")),
        ids(&[N1, N3]),
        "N1 via its description still"
    );
    assert_eq!(notes(&duck, text("wheel")), ids(&[N2]));
    assert_eq!(
        top(&duck, "canal", &SearchOptions::default()),
        vec![N1.to_string()]
    );
    assert!(top(&duck, "burst", &SearchOptions::default()).is_empty());
    // The base alone still has the old token (the overlay did the hiding).
    assert_eq!(notes(&open(&[&head]), text("burst")), ids(&[N1]));
}

#[test]
fn an_overlay_that_clears_text_hides_the_base_tokens() {
    let head = base("clear-base");
    // N1 re-emitted with ONLY its body tile, now empty: the overlay has a tile
    // for (N1, body) but not one token for it.
    let cleared = resource(
        G_N,
        N1,
        "Aonach Mór flood report",
        "",
        &[(NG_BODY, N_BODY, Value::Null)],
    );
    let over = emit("clear-over", vec![cleared], vec![], all_strings(), None);
    let duck = open(&[&head, &over]);
    assert!(
        notes(&duck, text("burst")).is_empty(),
        "cleared field's token gone"
    );
    assert!(notes(&duck, text("banks")).is_empty());
    // The description was cleared too (the overlay re-emits the entry row).
    assert!(
        notes(&duck, text("riomhaire")).is_empty(),
        "cleared descriptor's token gone"
    );
    assert_eq!(notes(&duck, text("river")), ids(&[N3]));
    // The name is unchanged and still found — from the overlay's postings.
    assert_eq!(notes(&duck, text("aonach")), ids(&[N1]));
    // A nodegroup the overlay did NOT re-emit falls through per (resource, nodegroup).
    assert_eq!(notes(&duck, text("zebrafish")), ids(&[N1]));
}

#[test]
fn an_overlay_without_a_text_index_is_reported_not_silently_unsearchable() {
    let head = base("gap-base");
    let mut edited = n1();
    edited["tiles"][0]["data"][N_BODY] = localized("The canal froze over");
    // Same edit, but the overlay is emitted WITHOUT the index.
    let over = emit("gap-over", vec![edited], vec![], None, None);
    let duck = open(&[&head, &over]);
    assert!(duck.has_text_index());
    assert_eq!(
        duck.text_unindexed(),
        &[TextGap {
            layer: 1,
            store: G_N.into()
        }]
    );
    // The base's now-stale tokens are hidden even though the overlay offers none…
    assert!(notes(&duck, text("burst")).is_empty());
    assert!(
        notes(&duck, text("canal")).is_empty(),
        "the overlay's text is not indexed"
    );
    // …the rest of the base is searchable…
    assert_eq!(notes(&duck, text("river")), ids(&[N3]));
    // …and a search says its answer is not exhaustive.
    let answer = duck.search("canal", &SearchOptions::default()).unwrap();
    assert!(answer.hits.is_empty());
    assert!(!answer.is_complete());
    assert_eq!(
        answer.unindexed,
        vec![TextGap {
            layer: 1,
            store: G_N.into()
        }]
    );
    let answer = duck.search("river", &SearchOptions::default()).unwrap();
    assert_eq!(answer.hits.len(), 1);
    assert!(!answer.is_complete());
}

#[test]
fn layered_statistics_are_the_layers_added_up() {
    let head = base("stats-base");
    let over = emit("stats-over", vec![n1()], vec![], all_strings(), None);
    let one = open(&[&head]);
    let two = open(&[&head, &over]);
    assert_eq!(one.text_stats().docs, 6);
    // N1 is in both layers and is counted in both (documented upper bound).
    assert_eq!(two.text_stats().docs, 7);
    let body = |d: &DuckReader| d.text_stats().fields[N_BODY];
    assert_eq!(body(&one).docs, 4);
    assert_eq!(body(&two).docs, 5);
    assert!(body(&two).len > body(&one).len);
    // The match set is unaffected by the double count.
    assert_eq!(notes(&two, text("river")), notes(&one, text("river")));
}

// ---------------------------------------------------------------------------
// The tier cut (L0 absence)
// ---------------------------------------------------------------------------

fn tier(exclude_ngs: &[&str], exclude_models: &[&str]) -> TierFilter {
    TierFilter {
        name: "scoped".into(),
        exclude_nodegroups: exclude_ngs.iter().map(|s| s.to_string()).collect(),
        exclude_models: exclude_models.iter().map(|s| s.to_string()).collect(),
        include_resources: None,
    }
}

#[test]
fn a_tiered_head_carries_no_token_of_an_excluded_field() {
    let notes_in = || vec![n1(), n2(), n3(), n4()];
    // Control: the full head DOES carry the secret field's tokens.
    let full = emit("tier-full", notes_in(), people(), all_strings(), None);
    let terms = all_terms(&full);
    for t in ["zebrafish", "keycode", "quokka"] {
        assert!(terms.contains(t), "control: {t} is in the full head");
    }
    // Tiered: the secret nodegroup is cut. Its tokens are ABSENT from the store.
    let tiered = emit(
        "tier-cut",
        notes_in(),
        people(),
        all_strings(),
        Some(tier(&[NG_SECRET], &[])),
    );
    let terms = all_terms(&tiered);
    assert!(terms.contains("river"), "the kept fields are indexed");
    for t in ["zebrafish", "keycode", "quokka"] {
        assert!(
            !terms.contains(t),
            "{t} must be absent from the tiered text store"
        );
    }
    // …no posting of the nodegroup or the node at all…
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let rows: i64 = conn
        .query_row(
            &format!(
                "SELECT count(*) FROM read_parquet('{}/text_*.parquet') \
                 WHERE nodegroup_id = '{NG_SECRET}' OR node_id = '{N_SECRET}'",
                tiered.display()
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
    // …and not in the footer statistics either.
    let duck = open(&[&tiered]);
    assert!(!duck.text_stats().fields.contains_key(N_SECRET));
    assert!(open(&[&full]).text_stats().fields.contains_key(N_SECRET));
    // Not in the raw bytes of the tiered text store either. (Short strings survive
    // the stores' compression as literals — the control shows the full head's store
    // does contain the bytes — so this catches a token in ANY column or the footer.)
    let has_bytes = |head: &Path| {
        let bytes = std::fs::read(head.join(format!("text_{G_N}.parquet"))).unwrap();
        bytes.windows(9).any(|w| w == b"zebrafish")
    };
    assert!(
        has_bytes(&full),
        "control: the raw-byte probe sees the token in the full head"
    );
    assert!(
        !has_bytes(&tiered),
        "the tiered text store contains the excluded token's bytes"
    );
    // Behaviour: an unrestricted search finds nothing; naming the field is refused.
    assert!(notes(&duck, text("zebrafish")).is_empty());
    assert!(top(&duck, "zebrafish", &SearchOptions::default()).is_empty());
    let (n, p) = (note(), person());
    let e = err(duck.resolve_ids_linked(
        &query(G_N, text_in("zebrafish", vec!["secret".into()])),
        &n,
        &[&p],
        &default_registry(),
    ));
    assert!(e.contains("denied") && e.contains(NG_SECRET), "{e}");
    let e = err(duck.search(
        "zebrafish",
        &SearchOptions {
            fields: vec!["secret".into()],
            model: Some(&n),
            ..Default::default()
        },
    ));
    assert!(e.contains("denied"), "{e}");

    // A model the tier excludes has no text store, and its words are nowhere.
    let no_people = emit(
        "tier-model",
        notes_in(),
        people(),
        all_strings(),
        Some(tier(&[], &[G_P])),
    );
    assert!(!no_people.join(format!("text_{G_P}.parquet")).exists());
    let terms = all_terms(&no_people);
    assert!(!terms.contains("bhriain") && !terms.contains("miller") && !terms.contains("jones"));
}

#[test]
fn the_readers_excluded_nodegroups_apply_to_text_rows() {
    // A FULL base under a TIERED overlay: the base's store does hold the secret
    // tokens, but the stack's tier cut (the union over the layers) applies to the
    // text rows at query time, exactly as it does to the other predicates.
    let full = base("mixed-full");
    let tiered = emit(
        "mixed-tier",
        vec![n3()],
        vec![],
        all_strings(),
        Some(tier(&[NG_SECRET], &[])),
    );
    assert_eq!(
        notes(&open(&[&full]), text("zebrafish")),
        ids(&[N1]),
        "control"
    );
    let duck = open(&[&full, &tiered]);
    assert!(notes(&duck, text("zebrafish")).is_empty());
    assert!(notes(&duck, prefix("zeb")).is_empty());
    assert!(top(&duck, "quokka", &SearchOptions::default()).is_empty());
    assert_eq!(
        notes(&duck, text("burst")),
        ids(&[N1]),
        "kept fields still answer"
    );
}

// ---------------------------------------------------------------------------
// Integrity
// ---------------------------------------------------------------------------

#[test]
fn a_signed_head_with_the_index_verifies_and_a_tampered_text_store_is_refused() {
    let head = base("signed");
    let manifest: ros_madair_format::Manifest =
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        manifest.format_version,
        ros_madair_format::FORMAT_VERSION,
        "the index needs no format bump"
    );
    for g in [G_N, G_P] {
        let name = format!("text_{g}.parquet");
        assert!(
            manifest.artifacts.iter().any(|a| a.path == name),
            "{name} is listed (and so hashed) in the manifest"
        );
    }
    let key = scratch("signed-key").join("signing.key");
    ros_madair_emit::sign_head(&head, &key).expect("sign_head");
    assert!(matches!(
        verify_snapshot(&head).unwrap(),
        HeadTrust::Verified { .. }
    ));
    let duck = DuckReader::open_layers_with_policy(
        &[head.as_path()],
        &ros_madair_duck::TrustPolicy::strict_any_signer(),
    )
    .expect("a signed head with a text index opens under a strict policy");
    assert_eq!(notes(&duck, text("river")), ids(&[N1, N3]));
    drop(duck);

    // Tamper with the text store: flip one byte in the middle.
    let path = head.join(format!("text_{G_N}.parquet"));
    let mut bytes = std::fs::read(&path).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(
        verify_snapshot(&head).unwrap(),
        HeadTrust::Failed { .. }
    ));
    let e = err(DuckReader::open_layers(&[head.as_path()]));
    assert!(
        e.contains("altered") || e.contains("verif") || e.contains("refus"),
        "{e}"
    );
}

#[test]
fn an_unlisted_text_store_beside_a_signed_head_is_refused() {
    let head = base("unlisted");
    let key = scratch("unlisted-key").join("signing.key");
    ros_madair_emit::sign_head(&head, &key).expect("sign_head");
    let donor = emit("unlisted-donor", vec![n4()], vec![], all_strings(), None);
    std::fs::copy(
        donor.join(format!("text_{G_N}.parquet")),
        head.join("text_planted.parquet"),
    )
    .unwrap();
    assert!(matches!(
        verify_snapshot(&head).unwrap(),
        HeadTrust::Failed { .. }
    ));
    assert!(DuckReader::open_layers(&[head.as_path()]).is_err());
}

#[test]
fn a_store_built_with_another_tokeniser_is_refused_not_mismatched() {
    let head = base("tokeniser");
    // Rewrite one text store with a different tokeniser id in its footer (and
    // drop the manifest, so the integrity gate does not get there first).
    let path = head.join(format!("text_{G_N}.parquet"));
    let tmp = head.join("rewrite.tmp");
    let conn = duckdb::Connection::open_in_memory().unwrap();
    conn.execute_batch(&format!(
        "COPY (SELECT * FROM read_parquet('{}')) TO '{}' \
         (FORMAT PARQUET, KV_METADATA {{'rm.text.tokenizer': 'rm-stem-9', 'rm.text.stats': '{{\"docs\":0,\"fields\":{{}}}}'}});",
        path.display(),
        tmp.display()
    ))
    .unwrap();
    std::fs::rename(&tmp, &path).unwrap();
    std::fs::remove_file(head.join("manifest.json")).unwrap();
    let duck = open(&[&head]);
    let (n, p) = (note(), person());
    let e =
        err(duck.resolve_ids_linked(&query(G_N, text("river")), &n, &[&p], &default_registry()));
    assert!(e.contains("rm-stem-9") && e.contains("rm-fold-1"), "{e}");
    let e = err(duck.search("river", &SearchOptions::default()));
    assert!(e.contains("rm-stem-9"), "{e}");
    // Everything else about the head still works.
    assert_eq!(notes(&duck, Expr::All(vec![])), ids(&[N1, N2, N3, N4]));
}

// ---------------------------------------------------------------------------
// Offline slices
// ---------------------------------------------------------------------------

#[test]
fn an_offline_slice_stays_searchable_with_its_own_statistics() {
    let head = base("slice");
    let out = scratch("slice-out");
    let summary =
        export_offline_layers(&[LayerSpec::Local(head.clone())], BBOX, 100, 0, &out).unwrap();
    assert_eq!(summary.seed, 2, "N1 and N2 have geometry in the box");

    // The text store is one of the slice's listed, hashed files.
    let manifest: ros_madair_format::DerivedManifest =
        serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap();
    assert!(manifest.layers[0]
        .artifacts
        .iter()
        .any(|a| a.path == "text_slice.parquet"));
    assert_eq!(verify_slice(&out).unwrap(), HeadTrust::Unsigned);

    let slice = open(&[&out]);
    assert!(slice.has_text_index());
    assert!(slice.text_unindexed().is_empty());
    // Seeds are searchable by node text and by descriptor…
    assert_eq!(notes(&slice, text("burst")), ids(&[N1]));
    assert_eq!(notes(&slice, text("riomhaire")), ids(&[N1]));
    assert_eq!(notes(&slice, prefix("insp")), ids(&[N2]));
    // …so is the 1-hop (the people the seeds are about)…
    assert_eq!(persons(&slice, text("bhriain")), ids(&[P1]));
    // …and what is outside the slice is not there.
    assert!(notes(&slice, text("survey")).is_empty());
    assert!(notes(&slice, text("வெள்ளம்")).is_empty());
    let n = note();
    assert_eq!(
        top(
            &slice,
            "mill",
            &SearchOptions {
                model: Some(&n),
                ..Default::default()
            }
        ),
        vec![N2.to_string(), N1.to_string()]
    );

    // Statistics are the slice's own, not inherited from the head.
    let full = open(&[&head]);
    assert_eq!(full.text_stats().docs, 6);
    assert_eq!(slice.text_stats().docs, 4, "N1, N2, P1, P2");
    assert_eq!(slice.text_stats().fields[N_BODY].docs, 2);
    assert!(slice.text_stats().fields[N_BODY].len < full.text_stats().fields[N_BODY].len);

    // Tampering with the slice's text store is caught like any other slice file.
    let path = out.join("layer-0").join("text_slice.parquet");
    let mut bytes = std::fs::read(&path).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(
        verify_slice(&out).unwrap(),
        HeadTrust::Failed { .. }
    ));
    assert!(DuckReader::open_layers(&[out.as_path()]).is_err());
}

#[test]
fn a_slice_of_an_unindexed_head_says_it_is_unindexed() {
    let head = emit("slice-noindex", vec![n1(), n2()], people(), None, None);
    let out = scratch("slice-noindex-out");
    export_offline_layers(&[LayerSpec::Local(head)], BBOX, 100, 0, &out).unwrap();
    assert!(!out.join("layer-0").join("text_slice.parquet").exists());
    let slice = open(&[&out]);
    assert!(!slice.has_text_index());
    assert_eq!(
        slice.text_unindexed(),
        &[TextGap {
            layer: 0,
            store: "slice".into()
        }]
    );
}

// ---------------------------------------------------------------------------
// Remote (HTTP range reads)
// ---------------------------------------------------------------------------

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        if entry.path().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

#[test]
fn the_http_openers_compose_the_text_index_from_the_judged_manifests() {
    let root = scratch("http-root");
    copy_dir(&base("http-base"), &root.join("base"));
    let mut edited = n1();
    edited["tiles"][0]["data"][N_BODY] = localized("The canal froze over");
    copy_dir(
        &emit(
            "http-over",
            vec![edited.clone()],
            vec![],
            all_strings(),
            None,
        ),
        &root.join("over"),
    );
    copy_dir(
        &emit("http-bare", vec![edited], vec![], None, None),
        &root.join("bare"),
    );
    let server = fx::Server::start(&root);
    let url = |layer: &str| format!("{}/{layer}", server.url);

    // One remote head.
    let duck = DuckReader::open_http(&url("base")).expect("open_http");
    assert!(duck.has_text_index() && duck.text_unindexed().is_empty());
    assert_eq!(duck.text_stats().docs, 6);
    assert_eq!(notes(&duck, text("river")), ids(&[N1, N3]));
    assert_eq!(notes(&duck, prefix("riomh")), ids(&[N1]));
    let n = note();
    assert_eq!(
        top(
            &duck,
            "mill",
            &SearchOptions {
                model: Some(&n),
                ..Default::default()
            }
        ),
        vec![N2.to_string(), N1.to_string(), N3.to_string()]
    );

    // Layered: same shadowing as the local opener.
    let duck = DuckReader::open_http_layers(&[&url("base"), &url("over")]).expect("layers");
    assert!(duck.text_unindexed().is_empty());
    assert!(notes(&duck, text("burst")).is_empty());
    assert_eq!(notes(&duck, text("canal")), ids(&[N1]));
    assert_eq!(notes(&duck, text("wheel")), ids(&[N2]));

    // Layered over an overlay with no index: hidden, and reported.
    let duck = DuckReader::open_http_layers(&[&url("base"), &url("bare")]).expect("layers");
    assert_eq!(
        duck.text_unindexed(),
        &[TextGap {
            layer: 1,
            store: G_N.into()
        }]
    );
    assert!(notes(&duck, text("burst")).is_empty());
    assert!(notes(&duck, text("canal")).is_empty());
    assert_eq!(notes(&duck, text("river")), ids(&[N3]));
}
