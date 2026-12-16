// SPDX-License-Identifier: AGPL-3.0-or-later
//! **A concept in two collections, one of which only an EXCLUDED field
//! declares.** A tiered head must not carry that collection's rows for the
//! concept: they say the collection exists, what it is called, and where the
//! concept sits in it (`ros-madair-emit`'s `tiervocab`).
//!
//! ```text
//! Periods (declared by `period`):          prehist -> { bronze }     medieval
//! Metals  (declared by `alloy`, EXCLUDED):  alloys  -> { bronze, brass }
//! Tags    (declared by no field;
//!          `tag` holds its values):         craft   -> { bronze }     nature
//! ```
//!
//! | site | period   | alloy  | tag    | tier X | tier Y |
//! |------|----------|--------|--------|--------|--------|
//! | 1    | bronze   | brass  | nature | yes    | yes    |
//! | 2    | medieval | bronze |        | yes    | yes    |
//! | 3    |          |        | bronze |        | yes    |
//!
//! Both tiers exclude the `alloy` nodegroup. In X, `bronze` is observed only
//! by `period`, which declares Periods: it keeps its Periods row and no other.
//! In Y, `tag` (which declares nothing) holds `bronze` too, and for such a
//! field the cut falls back to every collection that lists the concept: the
//! residual disclosure, pinned here as it is.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_emit::TierFilter;
use ros_madair_handlers::default_registry;
use ros_madair_query::{ConceptOp, Expr, FacetKey, FacetSpec, Measure, Query};
use serde_json::{json, Value};

use crate::skos_fixture;

const GRAPH: &str = "e1000000-0000-4000-8000-000000000001";
const ROOT: &str = "e1000000-0000-4000-8000-000000000002";
const NG_PERIOD: &str = "e1000000-0000-4000-8000-0000000000a1";
const N_PERIOD: &str = "e1000000-0000-4000-8000-0000000000a2";
const NG_TAG: &str = "e1000000-0000-4000-8000-0000000000b1";
const N_TAG: &str = "e1000000-0000-4000-8000-0000000000b2";
const NG_ALLOY: &str = "e1000000-0000-4000-8000-0000000000c1";
const N_ALLOY: &str = "e1000000-0000-4000-8000-0000000000c2";

const C_PERIODS: &str = "e2000000-0000-4000-8000-000000000001";
const C_TAGS: &str = "e2000000-0000-4000-8000-000000000002";
const C_METALS: &str = "e2000000-0000-4000-8000-000000000003";

const PREHIST: &str = "e3000000-0000-4000-8000-000000000004";
const BRONZE: &str = "e3000000-0000-4000-8000-000000000005";
const MED: &str = "e3000000-0000-4000-8000-000000000001";
const ALLOYS: &str = "e3000000-0000-4000-8000-000000000021";
const BRASS: &str = "e3000000-0000-4000-8000-000000000022";
const CRAFT: &str = "e3000000-0000-4000-8000-000000000017";
const NATURE: &str = "e3000000-0000-4000-8000-000000000011";

/// (collection, concept, label, parent). `BRONZE` is listed three times.
const VOCABULARY: [(&str, &str, &str, Option<&str>); 9] = [
    (C_PERIODS, PREHIST, "Prehistoric", None),
    (C_PERIODS, BRONZE, "Bronze", Some(PREHIST)),
    (C_PERIODS, MED, "Medieval", None),
    (C_METALS, ALLOYS, "Alloys", None),
    (C_METALS, BRONZE, "Bronze", Some(ALLOYS)),
    (C_METALS, BRASS, "Brass", Some(ALLOYS)),
    (C_TAGS, CRAFT, "Craft", None),
    (C_TAGS, BRONZE, "Bronze", Some(CRAFT)),
    (C_TAGS, NATURE, "Nature", None),
];
const METALS_NAME: &str = "Restricted metals register";

/// (site, period, alloy, tag).
#[allow(clippy::type_complexity)]
const SITES: [(usize, Option<&str>, Option<&str>, Option<&str>); 3] = [
    (1, Some(BRONZE), Some(BRASS), Some(NATURE)),
    (2, Some(MED), Some(BRONZE), None),
    (3, None, None, Some(BRONZE)),
];
const IN_X: [usize; 2] = [1, 2];
const IN_Y: [usize; 3] = [1, 2, 3];

fn site(n: usize) -> String {
    format!("e5000000-0000-4000-8000-{n:012x}")
}

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-tiershared-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn graph_doc() -> Value {
    let node = |id: &str, ng: &str, alias: &str, config: Value| {
        json!({"nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias,
               "datatype": "concept", "graph_id": GRAPH, "istopnode": false,
               "is_collector": true, "isrequired": false, "issearchable": true,
               "exportable": false, "sortorder": 0, "config": config})
    };
    let root = json!({"nodeid": ROOT, "name": "Site", "alias": "site", "datatype": "semantic",
                      "graph_id": GRAPH, "istopnode": true});
    json!({"graph": [{
        "graphid": GRAPH, "name": "Site", "root": root.clone(),
        "nodes": [root,
            node(N_PERIOD, NG_PERIOD, "period", json!({"rdmCollection": C_PERIODS})),
            node(N_TAG, NG_TAG, "tag", json!({})),
            node(N_ALLOY, NG_ALLOY, "alloy", json!({"rdmCollection": C_METALS}))],
        "nodegroups": [
            {"nodegroupid": NG_PERIOD, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_TAG, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_ALLOY, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": N_PERIOD, "graph_id": GRAPH},
            {"edgeid": "e2", "domainnode_id": ROOT, "rangenode_id": N_TAG, "graph_id": GRAPH},
            {"edgeid": "e3", "domainnode_id": ROOT, "rangenode_id": N_ALLOY, "graph_id": GRAPH}],
    }]})
}

fn graph() -> StaticGraph {
    let mut g: StaticGraph = serde_json::from_value(graph_doc()["graph"][0].clone()).unwrap();
    g.build_indices();
    g
}

/// The input: always the WHOLE vocabulary and every site; a tier does the cut.
fn write_input(dir: &Path) {
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    std::fs::write(
        dir.join("graphs").join("site.json"),
        serde_json::to_vec(&graph_doc()).unwrap(),
    )
    .unwrap();
    let cdir = dir.join("reference_data").join("collections");
    std::fs::create_dir_all(&cdir).unwrap();
    for (coll, name) in [
        (C_PERIODS, "Periods"),
        (C_TAGS, "Tags"),
        (C_METALS, METALS_NAME),
    ] {
        let concepts: Vec<Value> = VOCABULARY
            .iter()
            .filter(|v| v.0 == coll)
            .map(|(_, id, label, parent)| {
                json!({"id": id, "prefLabel": {"en": label},
                       "broader": parent.iter().collect::<Vec<_>>()})
            })
            .collect();
        std::fs::write(
            cdir.join(format!("{coll}.json")),
            serde_json::to_vec(&skos_fixture::skos_collection(
                &json!({"id": coll, "name": name, "concepts": concepts}),
            ))
            .unwrap(),
        )
        .unwrap();
    }
    let resources: Vec<Value> = SITES
        .iter()
        .map(|(n, period, alloy, tag)| {
            let id = site(*n);
            let tiles: Vec<Value> = [
                (NG_PERIOD, N_PERIOD, period),
                (NG_ALLOY, N_ALLOY, alloy),
                (NG_TAG, N_TAG, tag),
            ]
            .iter()
            .enumerate()
            .filter_map(|(k, (ng, node, value))| {
                value.map(|v| {
                    json!({"tileid": format!("e6{k}00000-0000-4000-8000-{n:012x}"),
                               "nodegroup_id": ng, "parenttile_id": null,
                               "resourceinstance_id": id, "sortorder": 0,
                               "provisionaledits": null, "data": {*node: v}})
                })
            })
            .collect();
            json!({
                "resourceinstance": {"resourceinstanceid": id, "graph_id": GRAPH,
                    "name": format!("Site {n}"), "legacyid": null,
                    "descriptors": {"en": {"name": format!("Site {n}"), "description": "",
                                           "map_popup": ""}}},
                "tiles": tiles,
            })
        })
        .collect();
    let rdir = dir.join("resources").join("site");
    std::fs::create_dir_all(&rdir).unwrap();
    std::fs::write(
        rdir.join("sites.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": resources}})).unwrap(),
    )
    .unwrap();
}

/// `include: None` = the untiered head of everything.
fn emit(tag: &str, include: Option<&[usize]>) -> PathBuf {
    let input = scratch(&format!("{tag}-in"));
    write_input(&input);
    let out = scratch(&format!("{tag}-out"));
    let tier = include.map(|sites| TierFilter {
        name: tag.into(),
        exclude_nodegroups: HashSet::from([NG_ALLOY.to_string()]),
        exclude_models: HashSet::new(),
        include_resources: Some(sites.iter().map(|n| site(*n)).collect()),
    });
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &std::collections::HashMap::new(),
        tier.as_ref(),
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
    out
}

/// The catalogue file's `(concept_id, dfs_enter, dfs_leave)`.
fn catalogue(head: &Path) -> BTreeSet<(String, i64, i64)> {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!(
            "SELECT concept_id, dfs_enter, dfs_leave FROM read_parquet('{}')",
            head.join("concept_catalog.parquet").display()
        ))
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

/// The labels file's `(collection_id, concept_id, kind, text)`.
fn labels(head: &Path) -> BTreeSet<(String, String, String, String)> {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!(
            "SELECT collection_id, concept_id, kind, text FROM read_parquet('{}')",
            head.join("concept_labels.parquet").display()
        ))
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

/// The `(collection, concept)` rows of the labels file that are concepts.
fn rows(head: &Path) -> BTreeSet<(String, String)> {
    labels(head)
        .into_iter()
        .filter(|l| l.2 != "collection")
        .map(|l| (l.0, l.1))
        .collect()
}

fn pairs(xs: &[(&str, &str)]) -> BTreeSet<(String, String)> {
    xs.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn ids(duck: &DuckReader, field: &str, op: ConceptOp, concept: &str) -> Vec<String> {
    let q = Query {
        model: GRAPH.into(),
        r#where: Some(Expr::Concept {
            path: field.into(),
            op,
            value: concept.into(),
        }),
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let mut v = duck
        .resolve_ids(&q, &graph(), &default_registry())
        .expect("resolve");
    v.sort();
    v
}

fn rollup(duck: &DuckReader, field: &str) -> BTreeSet<(String, Option<String>, u64)> {
    let q = Query {
        model: GRAPH.into(),
        r#where: None,
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let spec = FacetSpec::Concept {
        field: field.into(),
        limit: None,
        rollup: true,
        under: None,
    };
    let res = duck
        .facet_counts(&q, &graph(), &default_registry(), &[spec])
        .expect("facet");
    res.facets[0]
        .buckets
        .iter()
        .map(|b| {
            let FacetKey::Concept(id) = &b.key else {
                panic!("not a concept key")
            };
            (id.clone(), b.label.clone(), b.count)
        })
        .collect()
}

fn sites(ns: &[usize]) -> Vec<String> {
    ns.iter().map(|n| site(*n)).collect()
}

/// The point of the file. `bronze` is in Periods (kept), in Metals (declared
/// only by the excluded `alloy`) and in Tags (declared by nothing). Tier X's
/// records hold it on `period` alone, so the head has its Periods row and
/// nothing of Metals or Tags beyond what `tag` itself holds (`nature`).
#[test]
fn a_concept_keeps_no_row_in_a_collection_only_an_excluded_field_declares() {
    let (x, full) = (emit("cut-x", Some(&IN_X)), emit("cut-full", None));
    // Positive control: the untiered head has all of it.
    assert_eq!(rows(&full).len(), VOCABULARY.len());
    assert!(labels(&full)
        .iter()
        .any(|l| l.0 == C_METALS && l.2 == "collection" && l.3 == METALS_NAME));
    assert_eq!(catalogue(&full).iter().filter(|r| r.0 == BRONZE).count(), 3);

    assert_eq!(
        rows(&x),
        pairs(&[
            (C_PERIODS, PREHIST),
            (C_PERIODS, BRONZE),
            (C_PERIODS, MED),
            (C_TAGS, NATURE)
        ]),
        "Periods whole (declared); `nature` because `tag` holds it; nothing else"
    );
    let l = labels(&x);
    assert!(
        !l.iter().any(|r| r.0 == C_METALS),
        "no row of the excluded field's collection: {l:?}"
    );
    assert!(
        !l.iter()
            .any(|r| r.3 == METALS_NAME || r.3 == "Alloys" || r.3 == "Brass" || r.3 == "Craft"),
        "{l:?}"
    );
    assert!(
        !l.iter()
            .any(|r| r.1 == ALLOYS || r.1 == BRASS || r.1 == CRAFT),
        "{l:?}"
    );
    // The catalogue agrees: one row for bronze (of the full head's three), its
    // interval the full head's own (not renumbered), and no `alloys`.
    let (cx, cf) = (catalogue(&x), catalogue(&full));
    assert!(
        cx.is_subset(&cf),
        "row-subset of the full catalogue, same intervals"
    );
    assert_eq!(cx.iter().filter(|r| r.0 == BRONZE).count(), 1);
    let kept: BTreeSet<&str> = cx.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(kept, BTreeSet::from([PREHIST, BRONZE, MED, NATURE]));
    // And it is the Periods row that survived: bronze is still below prehist.
    let bronze = cx.iter().find(|r| r.0 == BRONZE).unwrap();
    let prehist = cx.iter().find(|r| r.0 == PREHIST).unwrap();
    assert!(
        prehist.1 < bronze.1 && bronze.2 <= prehist.2,
        "{bronze:?} within {prehist:?}"
    );
}

/// The fallback, pinned: a field that declares NO collection keeps, for each
/// concept its records hold, the concept's row and ancestors in EVERY
/// collection that lists it — the excluded field's collection included, since
/// nothing says which collection such a field draws from. Tier Y's `tag`
/// holds `bronze`.
#[test]
fn a_field_that_declares_nothing_still_keeps_its_values_in_every_collection() {
    let y = emit("fallback-y", Some(&IN_Y));
    assert_eq!(
        rows(&y),
        pairs(&[
            (C_PERIODS, PREHIST),
            (C_PERIODS, BRONZE),
            (C_PERIODS, MED),
            (C_TAGS, NATURE),
            (C_TAGS, CRAFT),
            (C_TAGS, BRONZE),
            (C_METALS, ALLOYS),
            (C_METALS, BRONZE)
        ]),
        "bronze and its ancestors in Tags AND in Metals; never `brass`"
    );
    // The residual disclosure, stated: the collection's own label comes with it.
    assert!(labels(&y)
        .iter()
        .any(|l| l.0 == C_METALS && l.2 == "collection" && l.3 == METALS_NAME));
}

/// What the tiered head answers alone: everything through the collections it
/// kept, as before; nothing through the one it no longer has.
#[test]
fn the_tiered_head_alone_answers_through_what_it_kept() {
    let (x, full) = (emit("alone-x", Some(&IN_X)), emit("alone-full", None));
    let t = DuckReader::open_layers(&[x.as_path()]).unwrap();
    assert_eq!(ids(&t, "period", ConceptOp::Is, BRONZE), sites(&[1]));
    assert_eq!(
        ids(&t, "period", ConceptOp::DescendantOrSelfOf, BRONZE),
        sites(&[1])
    );
    assert_eq!(
        ids(&t, "period", ConceptOp::DescendantOrSelfOf, PREHIST),
        sites(&[1])
    );
    assert_eq!(
        ids(&t, "period", ConceptOp::DescendantOrSelfOf, MED),
        sites(&[2])
    );
    assert_eq!(
        ids(&t, "tag", ConceptOp::DescendantOrSelfOf, NATURE),
        sites(&[1])
    );
    assert_eq!(
        rollup(&t, "period"),
        BTreeSet::from([
            (PREHIST.to_string(), Some("Prehistoric".to_string()), 1),
            (BRONZE.to_string(), Some("Bronze".to_string()), 1),
            (MED.to_string(), Some("Medieval".to_string()), 1),
        ])
    );
    // The full head reaches site 1 through Metals and through Tags (hierarchy
    // belongs to the vocabulary, not the field). The tiered head does not know
    // those collections hold bronze, and says nothing.
    let f = DuckReader::open_layers(&[full.as_path()]).unwrap();
    for broader in [ALLOYS, CRAFT] {
        assert_eq!(
            ids(&f, "period", ConceptOp::DescendantOrSelfOf, broader),
            sites(&[1])
        );
        assert!(ids(&t, "period", ConceptOp::DescendantOrSelfOf, broader).is_empty());
    }
    // The excluded field is refused, as before.
    let q = Query {
        model: GRAPH.into(),
        r#where: Some(Expr::Concept {
            path: "alloy".into(),
            op: ConceptOp::Is,
            value: BRASS.into(),
        }),
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let err = t
        .resolve_ids(&q, &graph(), &default_registry())
        .unwrap_err()
        .to_string()
        .to_lowercase();
    assert!(
        err.contains("denied") && err.contains("out of scope"),
        "{err}"
    );
}

/// Stacked with its full head (either order) the tiered head's fewer rows are
/// a subset of the full head's, in the same numbering: one band, the union of
/// the rows, and every answer is the full vocabulary's.
#[test]
fn stacked_with_its_full_head_every_answer_is_the_full_vocabularys() {
    let (x, y, full) = (
        emit("stack-x", Some(&IN_X)),
        emit("stack-y", Some(&IN_Y)),
        emit("stack-full", None),
    );
    let alone = DuckReader::open_layers(&[full.as_path()]).unwrap();
    let want_catalogue = catalogue(&full);
    for stack in [
        vec![full.as_path(), x.as_path()],
        vec![x.as_path(), full.as_path()],
        vec![full.as_path(), y.as_path()],
        vec![x.as_path(), full.as_path(), y.as_path()],
    ] {
        let duck = DuckReader::open_layers(&stack).unwrap();
        for field in ["period", "tag"] {
            for (_, concept, label, _) in VOCABULARY {
                for op in [ConceptOp::Is, ConceptOp::DescendantOrSelfOf] {
                    assert_eq!(
                        ids(&duck, field, op, concept),
                        ids(&alone, field, op, concept),
                        "{stack:?}: {field} {op:?} {label}"
                    );
                }
            }
            assert_eq!(
                rollup(&duck, field),
                rollup(&alone, field),
                "{stack:?}: roll-up of {field}"
            );
        }
        // Spot values from the tables, so the comparison is not empty against empty.
        assert_eq!(
            ids(&duck, "period", ConceptOp::DescendantOrSelfOf, ALLOYS),
            sites(&[1])
        );
        assert_eq!(
            ids(&duck, "period", ConceptOp::DescendantOrSelfOf, CRAFT),
            sites(&[1])
        );
        assert_eq!(
            ids(&duck, "tag", ConceptOp::DescendantOrSelfOf, PREHIST),
            sites(&[3])
        );
        assert_eq!(
            ids(&duck, "tag", ConceptOp::DescendantOrSelfOf, ALLOYS),
            sites(&[3])
        );
        // The composed catalogue is the full one: each row once.
        let got: Vec<(String, i64, i64)> = duck
            .vocabulary()
            .unwrap()
            .intervals
            .into_iter()
            .map(|i| (i.concept_id, i.dfs_enter, i.dfs_leave))
            .collect();
        assert_eq!(got.len(), want_catalogue.len(), "{stack:?}: {got:?}");
        assert_eq!(got.into_iter().collect::<BTreeSet<_>>(), want_catalogue);
    }
    // Two tiers without the full head: X's one bronze row and Y's three agree.
    for stack in [[x.as_path(), y.as_path()], [y.as_path(), x.as_path()]] {
        let duck = DuckReader::open_layers(&stack).unwrap();
        assert_eq!(
            ids(&duck, "period", ConceptOp::DescendantOrSelfOf, PREHIST),
            sites(&[1])
        );
        assert_eq!(
            ids(&duck, "period", ConceptOp::DescendantOrSelfOf, ALLOYS),
            sites(&[1])
        );
        assert_eq!(
            ids(&duck, "tag", ConceptOp::DescendantOrSelfOf, CRAFT),
            sites(&[3])
        );
        assert_eq!(
            ids(&duck, "tag", ConceptOp::DescendantOrSelfOf, PREHIST),
            sites(&[3])
        );
        let want: BTreeSet<(String, i64, i64)> =
            catalogue(&x).union(&catalogue(&y)).cloned().collect();
        let got: BTreeSet<(String, i64, i64)> = duck
            .vocabulary()
            .unwrap()
            .intervals
            .into_iter()
            .map(|i| (i.concept_id, i.dfs_enter, i.dfs_leave))
            .collect();
        assert_eq!(got, want);
    }
}
