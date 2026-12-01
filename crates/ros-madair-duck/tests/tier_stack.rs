// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Stacks of heads cut from ONE vocabulary.** A tiered head's catalogue is a
//! row-subset of the full vocabulary's, with the ORIGINAL DFS intervals
//! (`ros-madair-emit`'s `tiervocab`). Several such heads layered together is
//! the normal deployment, and each keeps a different part of a collection. The
//! layered `concepts` view must compose them as one numbering: a concept one
//! head keeps is below an ancestor that only ANOTHER head's catalogue row
//! supplies the winning copy of.
//!
//! ```text
//! Periods (declared by `period`):  medieval -> { early, late }   prehist -> { bronze }
//! Tags    (declared by no field;   nature -> { flora -> { oak }, fauna }
//!          `tag` holds its values): craft -> { bronze }           (bronze is in BOTH)
//! ```
//!
//! | site | period   | tag    | head A | head B |
//! |------|----------|--------|--------|--------|
//! | 1    | early    | oak    | yes    |        |
//! | 2    | late     | fauna  |        | yes    |
//! | 3    | medieval | craft  |        | yes    |
//! | 4    | bronze   |        | yes    |        |
//! | 5    |          | bronze |        |        |
//! | 6    | prehist  | flora  |        | yes    |
//! | 7    |          | nature | yes    |        |
//!
//! Head A's Tags are `nature, flora, oak, craft, bronze` (no `fauna`); head B's
//! are `nature, flora, fauna, craft` (no `oak`, and no `bronze` under `craft`:
//! B keeps bronze's Periods row only, the collection being declared, so B has
//! ONE of bronze's two rows and A has both). FULL is every site, untiered.
//!
//! Every expectation is computed from the tables above, never from intervals.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_emit::TierFilter;
use ros_madair_handlers::default_registry;
use ros_madair_query::{ConceptOp, Expr, FacetKey, FacetSpec, Measure, Query};
use serde_json::{json, Value};

#[path = "support/trust_fixture.rs"]
mod trust_fixture;

const GRAPH: &str = "e1000000-0000-4000-8000-000000000001";
const ROOT: &str = "e1000000-0000-4000-8000-000000000002";
const NG_PERIOD: &str = "e1000000-0000-4000-8000-0000000000a1";
const N_PERIOD: &str = "e1000000-0000-4000-8000-0000000000a2";
const NG_TAG: &str = "e1000000-0000-4000-8000-0000000000b1";
const N_TAG: &str = "e1000000-0000-4000-8000-0000000000b2";

const C_PERIODS: &str = "e2000000-0000-4000-8000-000000000001";
const C_TAGS: &str = "e2000000-0000-4000-8000-000000000002";

const MED: &str = "e3000000-0000-4000-8000-000000000001";
const EARLY: &str = "e3000000-0000-4000-8000-000000000002";
const LATE: &str = "e3000000-0000-4000-8000-000000000003";
const PREHIST: &str = "e3000000-0000-4000-8000-000000000004";
const BRONZE: &str = "e3000000-0000-4000-8000-000000000005";
const NATURE: &str = "e3000000-0000-4000-8000-000000000011";
const FLORA: &str = "e3000000-0000-4000-8000-000000000012";
const OAK: &str = "e3000000-0000-4000-8000-000000000013";
const FAUNA: &str = "e3000000-0000-4000-8000-000000000014";
const CRAFT: &str = "e3000000-0000-4000-8000-000000000017";

/// (collection, concept, label, parent). `BRONZE` is listed twice.
const VOCABULARY: [(&str, &str, &str, Option<&str>); 11] = [
    (C_PERIODS, MED, "Medieval", None),
    (C_PERIODS, EARLY, "Early medieval", Some(MED)),
    (C_PERIODS, LATE, "Late medieval", Some(MED)),
    (C_PERIODS, PREHIST, "Prehistoric", None),
    (C_PERIODS, BRONZE, "Bronze", Some(PREHIST)),
    (C_TAGS, NATURE, "Nature", None),
    (C_TAGS, FLORA, "Flora", Some(NATURE)),
    (C_TAGS, OAK, "Oak", Some(FLORA)),
    (C_TAGS, FAUNA, "Fauna", Some(NATURE)),
    (C_TAGS, CRAFT, "Craft", None),
    (C_TAGS, BRONZE, "Bronze", Some(CRAFT)),
];
const CONCEPTS: [&str; 10] = [MED, EARLY, LATE, PREHIST, BRONZE, NATURE, FLORA, OAK, FAUNA, CRAFT];

/// (site, period, tag).
const SITES: [(usize, Option<&str>, Option<&str>); 7] = [
    (1, Some(EARLY), Some(OAK)),
    (2, Some(LATE), Some(FAUNA)),
    (3, Some(MED), Some(CRAFT)),
    (4, Some(BRONZE), None),
    (5, None, Some(BRONZE)),
    (6, Some(PREHIST), Some(FLORA)),
    (7, None, Some(NATURE)),
];
const ALL: [usize; 7] = [1, 2, 3, 4, 5, 6, 7];
const IN_A: [usize; 3] = [1, 4, 7];
const IN_B: [usize; 3] = [2, 3, 6];

fn site(n: usize) -> String {
    format!("e5000000-0000-4000-8000-{n:012x}")
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rm-tierstack-{tag}-{}", std::process::id()));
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
            node(N_TAG, NG_TAG, "tag", json!({}))],
        "nodegroups": [
            {"nodegroupid": NG_PERIOD, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_TAG, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": N_PERIOD, "graph_id": GRAPH},
            {"edgeid": "e2", "domainnode_id": ROOT, "rangenode_id": N_TAG, "graph_id": GRAPH}],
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
    std::fs::write(dir.join("graphs").join("site.json"), serde_json::to_vec(&graph_doc()).unwrap())
        .unwrap();
    let cdir = dir.join("reference_data").join("collections");
    std::fs::create_dir_all(&cdir).unwrap();
    for (coll, name) in [(C_PERIODS, "Periods"), (C_TAGS, "Tags")] {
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
            serde_json::to_vec(&json!({"id": coll, "name": name, "concepts": concepts})).unwrap(),
        )
        .unwrap();
    }
    let resources: Vec<Value> = SITES
        .iter()
        .map(|(n, period, tag)| {
            let id = site(*n);
            let tiles: Vec<Value> = [(NG_PERIOD, N_PERIOD, period), (NG_TAG, N_TAG, tag)]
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

fn emit(tag: &str, include: Option<&[usize]>) -> PathBuf {
    let input = scratch(&format!("{tag}-in"));
    write_input(&input);
    let out = scratch(&format!("{tag}-out"));
    let tier = include.map(|sites| TierFilter {
        name: tag.into(),
        exclude_nodegroups: HashSet::new(),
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

/// `(concept_id, dfs_enter, dfs_leave)` of a head's catalogue file.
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

/// `concept` and everything above it, through every collection that lists it.
fn ancestors_or_self(concept: &str) -> BTreeSet<&'static str> {
    let mut out = BTreeSet::new();
    let mut open: Vec<&str> = CONCEPTS.iter().copied().filter(|c| *c == concept).collect();
    while let Some(c) = open.pop() {
        if out.insert(c) {
            open.extend(VOCABULARY.iter().filter(|v| v.1 == c).filter_map(|v| v.3));
        }
    }
    out
}

fn value(s: &(usize, Option<&'static str>, Option<&'static str>), field: &str) -> Option<&'static str> {
    if field == "period" {
        s.1
    } else {
        s.2
    }
}

fn expect_ids(field: &str, sites: &[usize], keep: impl Fn(&str) -> bool) -> Vec<String> {
    let mut v: Vec<String> = SITES
        .iter()
        .filter(|s| sites.contains(&s.0))
        .filter(|s| value(s, field).is_some_and(&keep))
        .map(|s| site(s.0))
        .collect();
    v.sort();
    v
}

fn expect_rollup(field: &str, sites: &[usize], under: Option<&str>) -> BTreeMap<String, u64> {
    let mut by_key: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for s in SITES.iter().filter(|s| sites.contains(&s.0)) {
        if let Some(v) = value(s, field) {
            for k in ancestors_or_self(v) {
                by_key.entry(k).or_default().insert(s.0);
            }
        }
    }
    by_key
        .into_iter()
        .filter(|(k, _)| under.is_none_or(|u| ancestors_or_self(k).contains(u)))
        .map(|(k, v)| (k.to_string(), v.len() as u64))
        .collect()
}

fn query(w: Option<Expr>) -> Query {
    Query { model: GRAPH.into(), r#where: w, measures: vec![Measure::SelectIds], limit: None }
}

fn ids(duck: &DuckReader, field: &str, op: ConceptOp, concept: &str) -> Vec<String> {
    let q = query(Some(Expr::Concept { path: field.into(), op, value: concept.into() }));
    let mut v = duck.resolve_ids(&q, &graph(), &default_registry()).expect("resolve");
    v.sort();
    v
}

/// (counts, labels) of a rolled-up facet on `field`.
fn rollup(
    duck: &DuckReader,
    field: &str,
    under: Option<&str>,
) -> (BTreeMap<String, u64>, BTreeMap<String, Option<String>>) {
    let spec = FacetSpec::Concept {
        field: field.into(),
        limit: None,
        rollup: true,
        under: under.map(str::to_string),
    };
    let res = duck.facet_counts(&query(None), &graph(), &default_registry(), &[spec]).expect("facet");
    let mut counts = BTreeMap::new();
    let mut labels = BTreeMap::new();
    for b in &res.facets[0].buckets {
        let FacetKey::Concept(id) = &b.key else { panic!("not a concept key") };
        assert!(counts.insert(id.clone(), b.count).is_none(), "bucket {id} twice");
        labels.insert(id.clone(), b.label.clone());
    }
    (counts, labels)
}

/// Every check, for a stack whose composed records are `sites`.
fn check(what: &str, stack: &[&Path], sites: &[usize]) {
    check_reader(&DuckReader::open_layers(stack).unwrap(), what, stack, sites);
}

/// [`check`] on a reader already open over `stack` (however it was opened).
fn check_reader(duck: &DuckReader, what: &str, stack: &[&Path], sites: &[usize]) {
    for field in ["period", "tag"] {
        // `is`, and `descendant_or_self_of`, for EVERY concept: roots (medieval,
        // prehist, nature, craft), mids (flora), leaves (oak, fauna, early, late)
        // and the concept two collections share (bronze).
        for c in CONCEPTS {
            assert_eq!(
                ids(duck, field, ConceptOp::Is, c),
                expect_ids(field, sites, |v| v == c),
                "{what}: {field} is {c}"
            );
            assert_eq!(
                ids(duck, field, ConceptOp::DescendantOrSelfOf, c),
                expect_ids(field, sites, |v| ancestors_or_self(v).contains(c)),
                "{what}: {field} descendant_or_self_of {c}"
            );
        }
        let (counts, labels) = rollup(duck, field, None);
        assert_eq!(counts, expect_rollup(field, sites, None), "{what}: roll-up of {field}");
        for (id, label) in &labels {
            let want = VOCABULARY.iter().find(|v| v.1 == id).map(|v| v.2.to_string());
            assert_eq!(*label, want, "{what}: the label of {id}");
        }
        for under in [NATURE, FLORA, CRAFT, PREHIST, MED, BRONZE] {
            assert_eq!(
                rollup(duck, field, Some(under)).0,
                expect_rollup(field, sites, Some(under)),
                "{what}: roll-up of {field} under {under}"
            );
        }
    }
    // The composed catalogue view: the UNION of the layers' rows, each once, in
    // the numbering they were written with (one vocabulary, one numbering).
    let want: BTreeSet<(String, i64, i64)> = stack.iter().flat_map(|h| catalogue(h)).collect();
    let got: Vec<(String, i64, i64)> = duck
        .vocabulary()
        .unwrap()
        .intervals
        .into_iter()
        .map(|i| (i.concept_id, i.dfs_enter, i.dfs_leave))
        .collect();
    assert_eq!(got.len(), want.len(), "{what}: a row is listed once: {got:?}");
    assert_eq!(got.into_iter().collect::<BTreeSet<_>>(), want, "{what}: the view is the union");
    // And the labels view still names every concept the stack lists.
    let labelled: BTreeSet<String> =
        duck.vocabulary().unwrap().labels.into_iter().map(|l| l.concept_id).collect();
    for (c, _, _) in &want {
        assert!(labelled.contains(c), "{what}: {c} has a label row");
    }
}

fn union(a: &[usize], b: &[usize]) -> Vec<usize> {
    let mut v: Vec<usize> = a.iter().chain(b).copied().collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// What each head keeps, so the stacks below test what they claim to.
#[test]
fn the_two_tiers_keep_different_parts_of_one_collection() {
    let (a, b, full) = (emit("parts-a", Some(&IN_A)), emit("parts-b", Some(&IN_B)), emit("parts-full", None));
    let (ca, cb, cf) = (catalogue(&a), catalogue(&b), catalogue(&full));
    assert!(ca.is_subset(&cf) && cb.is_subset(&cf), "not renumbered: row-subsets of the full one");
    let has = |c: &BTreeSet<(String, i64, i64)>, id: &str| c.iter().filter(|r| r.0 == id).count();
    assert_eq!((has(&ca, OAK), has(&cb, OAK)), (1, 0));
    assert_eq!((has(&ca, FAUNA), has(&cb, FAUNA)), (0, 1));
    assert_eq!((has(&ca, NATURE), has(&cb, NATURE)), (1, 1), "the root is in both");
    assert_eq!((has(&ca, BRONZE), has(&cb, BRONZE), has(&cf, BRONZE)), (2, 1, 2));
}

/// Two tiered heads that share a collection partially, in both orders. The
/// root `nature` comes from whichever head is on top; `oak` is only in A and
/// `fauna` only in B, and both are below it.
#[test]
fn two_tiered_heads_of_one_vocabulary_compose_in_both_orders() {
    let (a, b) = (emit("two-a", Some(&IN_A)), emit("two-b", Some(&IN_B)));
    let sites = union(&IN_A, &IN_B);
    check("A under B", &[a.as_path(), b.as_path()], &sites);
    check("B under A", &[b.as_path(), a.as_path()], &sites);
}

/// A full head with a tiered head of the same vocabulary, in both orders.
#[test]
fn a_full_head_and_a_tiered_head_compose_in_both_orders() {
    let (a, b, full) = (emit("ft-a", Some(&IN_A)), emit("ft-b", Some(&IN_B)), emit("ft-full", None));
    check("full under A", &[full.as_path(), a.as_path()], &ALL);
    check("A under full", &[a.as_path(), full.as_path()], &ALL);
    check("full under B", &[full.as_path(), b.as_path()], &ALL);
    check("B under full", &[b.as_path(), full.as_path()], &ALL);
    check("A, full, B", &[a.as_path(), full.as_path(), b.as_path()], &ALL);
}

/// Each head alone is unchanged by any of this.
#[test]
fn each_head_alone() {
    let (a, b, full) = (emit("one-a", Some(&IN_A)), emit("one-b", Some(&IN_B)), emit("one-full", None));
    check("A", &[a.as_path()], &IN_A);
    check("B", &[b.as_path()], &IN_B);
    check("full", &[full.as_path()], &ALL);
}

/// The same stacks read over HTTP (`open_http_layers` composes the `concepts`
/// view by the same rule). Also prints what deciding the bands costs: the
/// requests for each layer's catalogue made by the open, for one layer (no
/// comparison is made) and for two.
/// Needs `python3` and DuckDB's `httpfs` extension:
/// `cargo test --release -p ros-madair-duck --test tier_stack -- --ignored --nocapture`.
#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_two_tiered_heads_of_one_vocabulary_compose() {
    let (a, b) = (emit("http-a", Some(&IN_A)), emit("http-b", Some(&IN_B)));
    let sites = union(&IN_A, &IN_B);
    let catalogue_requests = |s: &trust_fixture::Server| {
        (s.requests("/concept_catalog.parquet"), s.gets("/concept_catalog.parquet"))
    };
    {
        let one = trust_fixture::Server::start(&a);
        let t = std::time::Instant::now();
        let duck = DuckReader::open_http_layers(&[one.url.as_str()]).unwrap();
        eprintln!(
            "one layer:  open {:?}; catalogue (requests, GETs) at open {:?}",
            t.elapsed(),
            catalogue_requests(&one)
        );
        check_reader(&duck, "A over HTTP", &[a.as_path()], &IN_A);
    }
    for (what, lower, upper) in [("A under B", &a, &b), ("B under A", &b, &a)] {
        let (sl, su) = (trust_fixture::Server::start(lower), trust_fixture::Server::start(upper));
        let t = std::time::Instant::now();
        let duck = DuckReader::open_http_layers(&[sl.url.as_str(), su.url.as_str()]).unwrap();
        eprintln!(
            "{what}: open {:?}; catalogue (requests, GETs) at open: lower {:?}, upper {:?}",
            t.elapsed(),
            catalogue_requests(&sl),
            catalogue_requests(&su)
        );
        check_reader(&duck, &format!("{what} over HTTP"), &[lower.as_path(), upper.as_path()], &sites);
    }
}
