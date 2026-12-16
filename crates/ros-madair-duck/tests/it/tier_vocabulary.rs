// SPDX-License-Identifier: AGPL-3.0-or-later
//! **A tiered head's vocabulary, read.** The emitter cuts a tiered head's
//! concept catalogue and labels to what the tier's remaining fields use
//! (`ros-madair-emit`'s `tiervocab`), WITHOUT renumbering the DFS intervals.
//! Here: that the cut changes no answer the tier could give —
//!
//! - `descendant_or_self_of` over every concept of the vocabulary, on each kept
//!   field, and a roll-up facet on each kept field, answer on the tiered head
//!   exactly as on an UNTIERED head of the tier's records (same vocabulary, so
//!   the full catalogue);
//! - a signed tiered head verifies, and its cut catalogue is under the signature;
//! - what the composed vocabulary is when a tiered head is layered with a full
//!   one (the publisher's choice): the union, i.e. the full vocabulary.
//!
//! ```text
//! Periods (declared by `period`):  medieval -> { early, late }   prehist -> { bronze }   post
//! Tags    (declared by no field;   nature -> { flora -> { oak }, fauna }
//!          `tag` holds its values): mineral -> { quartz }         craft
//! Hush    (declared by `secret`):  hush -> { whisper }
//! ```
//!
//! | site | period   | tag    | secret  | in the tier |
//! |------|----------|--------|---------|-------------|
//! | 1    | early    | oak    | hush    | yes         |
//! | 2    | late     | fauna  |         | yes         |
//! | 3    | medieval | craft  | whisper | yes         |
//! | 4    | bronze   |        |         | yes         |
//! | 5    | post     | quartz |         | no          |
//! | 6    |          | craft  |         | yes         |
//!
//! The tier excludes the `secret` nodegroup and site 5. So Hush is absent from
//! the tiered head, Periods is whole (`post` included, though no kept record
//! has it), and Tags keeps what the kept records hold plus ancestors — not
//! `mineral` / `quartz`.
//!
//! No concept here is in two collections, and each stack here has one head
//! holding a whole collection: `tier_stack.rs` covers a concept in two
//! collections and heads that each keep PART of one.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::{verify_snapshot, DuckReader, HeadTrust, TrustPolicy};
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
const NG_SECRET: &str = "e1000000-0000-4000-8000-0000000000c1";
const N_SECRET: &str = "e1000000-0000-4000-8000-0000000000c2";

const C_PERIODS: &str = "e2000000-0000-4000-8000-000000000001";
const C_TAGS: &str = "e2000000-0000-4000-8000-000000000002";
const C_HUSH: &str = "e2000000-0000-4000-8000-000000000003";

const MED: &str = "e3000000-0000-4000-8000-000000000001";
const EARLY: &str = "e3000000-0000-4000-8000-000000000002";
const LATE: &str = "e3000000-0000-4000-8000-000000000003";
const PREHIST: &str = "e3000000-0000-4000-8000-000000000004";
const BRONZE: &str = "e3000000-0000-4000-8000-000000000005";
const POST: &str = "e3000000-0000-4000-8000-000000000006";
const NATURE: &str = "e3000000-0000-4000-8000-000000000011";
const FLORA: &str = "e3000000-0000-4000-8000-000000000012";
const OAK: &str = "e3000000-0000-4000-8000-000000000013";
const FAUNA: &str = "e3000000-0000-4000-8000-000000000014";
const MINERAL: &str = "e3000000-0000-4000-8000-000000000015";
const QUARTZ: &str = "e3000000-0000-4000-8000-000000000016";
const CRAFT: &str = "e3000000-0000-4000-8000-000000000017";
const HUSH: &str = "e3000000-0000-4000-8000-000000000021";
const WHISPER: &str = "e3000000-0000-4000-8000-000000000022";

/// (collection, concept, label, parent).
const VOCABULARY: [(&str, &str, &str, Option<&str>); 15] = [
    (C_PERIODS, MED, "Medieval", None),
    (C_PERIODS, EARLY, "Early medieval", Some(MED)),
    (C_PERIODS, LATE, "Late medieval", Some(MED)),
    (C_PERIODS, PREHIST, "Prehistoric", None),
    (C_PERIODS, BRONZE, "Bronze Age", Some(PREHIST)),
    (C_PERIODS, POST, "Post-medieval", None),
    (C_TAGS, NATURE, "Nature", None),
    (C_TAGS, FLORA, "Flora", Some(NATURE)),
    (C_TAGS, OAK, "Oak", Some(FLORA)),
    (C_TAGS, FAUNA, "Fauna", Some(NATURE)),
    (C_TAGS, MINERAL, "Mineral", None),
    (C_TAGS, QUARTZ, "Quartz", Some(MINERAL)),
    (C_TAGS, CRAFT, "Craft", None),
    (C_HUSH, HUSH, "Hush", None),
    (C_HUSH, WHISPER, "Whisper", Some(HUSH)),
];

fn site(n: usize) -> String {
    format!("e5000000-0000-4000-8000-{n:012x}")
}

/// (site, period, tag, secret).
#[allow(clippy::type_complexity)]
const SITES: [(usize, Option<&str>, Option<&str>, Option<&str>); 6] = [
    (1, Some(EARLY), Some(OAK), Some(HUSH)),
    (2, Some(LATE), Some(FAUNA), None),
    (3, Some(MED), Some(CRAFT), Some(WHISPER)),
    (4, Some(BRONZE), None, None),
    (5, Some(POST), Some(QUARTZ), None),
    (6, None, Some(CRAFT), None),
];
const IN_TIER: [usize; 5] = [1, 2, 3, 4, 6];

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-tiervocab-{tag}-{}-{n}", std::process::id()));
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
            node(N_SECRET, NG_SECRET, "secret", json!({"rdmCollection": C_HUSH}))],
        "nodegroups": [
            {"nodegroupid": NG_PERIOD, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_TAG, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_SECRET, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": N_PERIOD, "graph_id": GRAPH},
            {"edgeid": "e2", "domainnode_id": ROOT, "rangenode_id": N_TAG, "graph_id": GRAPH},
            {"edgeid": "e3", "domainnode_id": ROOT, "rangenode_id": N_SECRET, "graph_id": GRAPH}],
    }]})
}

fn graph() -> StaticGraph {
    let mut g: StaticGraph = serde_json::from_value(graph_doc()["graph"][0].clone()).unwrap();
    g.build_indices();
    g
}

/// The input: the model, the three collections (stated flat, written as
/// `SkosCollection` JSON by `skos_fixture`) and the listed sites.
fn write_input(dir: &Path, sites: &[usize]) {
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
        (C_HUSH, "Hush list"),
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
        .filter(|s| sites.contains(&s.0))
        .map(|(n, period, tag, secret)| {
            let id = site(*n);
            let tiles: Vec<Value> = [
                (NG_PERIOD, N_PERIOD, period),
                (NG_TAG, N_TAG, tag),
                (NG_SECRET, N_SECRET, secret),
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

fn emit(tag: &str, sites: &[usize], tier: Option<&TierFilter>) -> PathBuf {
    let input = scratch(&format!("{tag}-in"));
    write_input(&input, sites);
    let out = scratch(&format!("{tag}-out"));
    ros_madair_emit::emit_parquet_with_progress(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "http://example.org/",
        &default_registry(),
        &std::collections::HashMap::new(),
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
    out
}

fn the_tier() -> TierFilter {
    TierFilter {
        name: "public".into(),
        exclude_nodegroups: HashSet::from([NG_SECRET.to_string()]),
        exclude_models: HashSet::new(),
        include_resources: Some(IN_TIER.iter().map(|n| site(*n)).collect()),
    }
}

/// The tiered head; an UNTIERED head of the tier's records (the full
/// vocabulary, restricted to what the tier carries); the untiered head of
/// everything.
fn heads(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let all: Vec<usize> = SITES.iter().map(|s| s.0).collect();
    (
        emit(&format!("{tag}-tiered"), &all, Some(&the_tier())),
        emit(&format!("{tag}-restricted"), &IN_TIER, None),
        emit(&format!("{tag}-full"), &all, None),
    )
}

/// `(concept_id, dfs_enter, dfs_leave, label)` of a head's catalogue file.
fn catalogue(head: &Path) -> BTreeSet<(String, i64, i64, String)> {
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let mut st = conn
        .prepare(&format!(
            "SELECT concept_id, dfs_enter, dfs_leave, label FROM read_parquet('{}')",
            head.join("concept_catalog.parquet").display()
        ))
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(|x| x.unwrap())
        .collect()
}

fn descendant_of(field: &str, concept: &str) -> Query {
    Query {
        model: GRAPH.into(),
        r#where: Some(Expr::Concept {
            path: field.into(),
            op: ConceptOp::DescendantOrSelfOf,
            value: concept.into(),
        }),
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}

fn ids(duck: &DuckReader, q: &Query) -> Vec<String> {
    let mut v = duck
        .resolve_ids(q, &graph(), &default_registry())
        .expect("resolve");
    v.sort();
    v
}

/// The expected answer, from the fixture tables alone.
fn expected(field: &str, concept: &str, sites: &[usize]) -> Vec<String> {
    let under = |mut c: &str| loop {
        if c == concept {
            return true;
        }
        match VOCABULARY.iter().find(|v| v.1 == c).and_then(|v| v.3) {
            Some(p) => c = p,
            None => return false,
        }
    };
    let mut v: Vec<String> = SITES
        .iter()
        .filter(|s| sites.contains(&s.0))
        .filter(|s| {
            let value = if field == "period" { s.1 } else { s.2 };
            value.is_some_and(under)
        })
        .map(|s| site(s.0))
        .collect();
    v.sort();
    v
}

/// What the cut removed, and that the survivors were not renumbered.
#[test]
fn the_tiered_catalogue_is_the_full_one_minus_the_unused_rows() {
    let (tiered, restricted, full) = heads("cat");
    let (t, r, f) = (catalogue(&tiered), catalogue(&restricted), catalogue(&full));
    assert_eq!(
        r, f,
        "an untiered head's catalogue is the vocabulary, whatever the records"
    );
    assert_eq!(f.len(), VOCABULARY.len());
    assert!(
        t.is_subset(&f),
        "every tiered row is a full row: same interval, same label"
    );
    let kept: BTreeSet<&str> = t.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        kept,
        BTreeSet::from([MED, EARLY, LATE, PREHIST, BRONZE, POST, NATURE, FLORA, OAK, FAUNA, CRAFT]),
        "Periods whole (declared); Tags observed + ancestors; Hush, mineral and quartz gone"
    );
    // Numbered over the full vocabulary: the survivors' intervals have gaps.
    let enters: Vec<i64> = t
        .iter()
        .map(|r| r.1)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(
        enters.windows(2).any(|w| w[1] - w[0] > 1),
        "the cut leaves gaps in dfs_enter (no renumbering): {enters:?}"
    );
}

/// `descendant_or_self_of`, for EVERY concept of the vocabulary (kept or cut) on
/// each kept field: the tiered head answers as the untiered head of the same
/// records does, and both as the fixture says.
#[test]
fn hierarchy_filters_answer_as_on_the_full_vocabulary() {
    let (tiered, restricted, full) = heads("desc");
    let t = DuckReader::open_layers(&[tiered.as_path()]).unwrap();
    let r = DuckReader::open_layers(&[restricted.as_path()]).unwrap();
    let f = DuckReader::open_layers(&[full.as_path()]).unwrap();
    let all: Vec<usize> = SITES.iter().map(|s| s.0).collect();
    let mut nonempty = 0;
    for field in ["period", "tag"] {
        for (_, concept, label, _) in VOCABULARY {
            let q = descendant_of(field, concept);
            let want = expected(field, concept, &IN_TIER);
            assert_eq!(
                ids(&r, &q),
                want,
                "untiered, tier's records: {field} under {label}"
            );
            assert_eq!(ids(&t, &q), want, "tiered: {field} under {label}");
            // And the full head, cut down to the tier's records afterwards.
            let in_tier: HashSet<String> = IN_TIER.iter().map(|n| site(*n)).collect();
            let from_full: Vec<String> = ids(&f, &q)
                .into_iter()
                .filter(|id| in_tier.contains(id))
                .collect();
            assert_eq!(from_full, want, "full head ∩ tier: {field} under {label}");
            assert_eq!(ids(&f, &q), expected(field, concept, &all));
            nonempty += usize::from(!want.is_empty());
        }
    }
    assert_eq!(nonempty, 10, "the comparison is not all empty sets");
    // Spot values: medieval reaches its children's records; a concept the tier
    // cut (quartz: only site 5 has it) is simply not found.
    assert_eq!(
        ids(&t, &descendant_of("period", MED)),
        vec![site(1), site(2), site(3)]
    );
    assert_eq!(
        ids(&t, &descendant_of("tag", NATURE)),
        vec![site(1), site(2)]
    );
    assert!(ids(&t, &descendant_of("tag", QUARTZ)).is_empty());
    assert_eq!(ids(&f, &descendant_of("tag", MINERAL)), vec![site(5)]);
}

fn rollup(field: &str, under: Option<&str>) -> FacetSpec {
    FacetSpec::Concept {
        field: field.into(),
        limit: None,
        rollup: true,
        under: under.map(Into::into),
    }
}

/// A roll-up facet on each kept field (and under a subtree): the same buckets,
/// labels, counts and `missing` as the untiered head of the same records.
#[test]
fn rollup_facets_answer_as_on_the_full_vocabulary() {
    let (tiered, restricted, _full) = heads("roll");
    let t = DuckReader::open_layers(&[tiered.as_path()]).unwrap();
    let r = DuckReader::open_layers(&[restricted.as_path()]).unwrap();
    let q = Query {
        model: GRAPH.into(),
        r#where: None,
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let specs = [
        rollup("period", None),
        rollup("tag", None),
        rollup("period", Some(MED)),
        rollup("tag", Some(NATURE)),
    ];
    let g = graph();
    let got_t = t
        .facet_counts(&q, &g, &default_registry(), &specs)
        .expect("tiered facets");
    let got_r = r
        .facet_counts(&q, &g, &default_registry(), &specs)
        .expect("untiered facets");
    assert_eq!(got_t, got_r);
    assert_eq!(got_t.total, 5);

    // And against the fixture: period, rolled up.
    let buckets: Vec<(String, Option<String>, u64)> = got_t.facets[0]
        .buckets
        .iter()
        .map(|b| {
            let FacetKey::Concept(id) = &b.key else {
                panic!("a concept facet key is a concept: {:?}", b.key)
            };
            (id.clone(), b.label.clone(), b.count)
        })
        .collect();
    let mut want: Vec<(String, Option<String>, u64)> = [
        (MED, "Medieval", 3),
        (EARLY, "Early medieval", 1),
        (LATE, "Late medieval", 1),
        (PREHIST, "Prehistoric", 1),
        (BRONZE, "Bronze Age", 1),
    ]
    .iter()
    .map(|(id, label, n)| (id.to_string(), Some(label.to_string()), *n))
    .collect();
    want.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    assert_eq!(buckets, want);
    assert_eq!(got_t.facets[0].missing, 1, "site 6 has no period");
    // The excluded field is refused on the tiered head, as before.
    let err = t
        .facet_counts(&q, &g, &default_registry(), &[rollup("secret", None)])
        .unwrap_err()
        .to_string()
        .to_lowercase();
    assert!(
        err.contains("denied") && err.contains("out of scope"),
        "{err}"
    );
}

/// A signed tiered head verifies, opens under a strict policy and answers; its
/// cut catalogue and labels are listed in the manifest, so altering either is
/// refused.
#[test]
fn a_signed_tiered_head_verifies() {
    let (tiered, _restricted, _full) = heads("sign");
    let manifest: ros_madair_format::Manifest =
        serde_json::from_slice(&std::fs::read(tiered.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.tier.as_ref().unwrap().name, "public");
    for name in ["concept_catalog.parquet", "concept_labels.parquet"] {
        assert!(
            manifest.artifacts.iter().any(|a| a.path == name),
            "{name} is listed"
        );
    }
    let key = scratch("sign-key").join("signing.key");
    ros_madair_emit::sign_head(&tiered, &key).expect("sign_head");
    assert!(matches!(
        verify_snapshot(&tiered).unwrap(),
        HeadTrust::Verified { .. }
    ));
    let duck =
        DuckReader::open_layers_with_policy(&[tiered.as_path()], &TrustPolicy::strict_any_signer())
            .expect("a signed tiered head opens under a strict policy");
    assert_eq!(
        ids(&duck, &descendant_of("period", MED)),
        vec![site(1), site(2), site(3)]
    );
    drop(duck);

    for name in ["concept_catalog.parquet", "concept_labels.parquet"] {
        let path = tiered.join(name);
        let original = std::fs::read(&path).unwrap();
        let mut altered = original.clone();
        let mid = altered.len() / 2;
        altered[mid] ^= 0x01;
        std::fs::write(&path, &altered).unwrap();
        assert!(
            matches!(verify_snapshot(&tiered).unwrap(), HeadTrust::Failed { .. }),
            "{name} altered"
        );
        std::fs::write(&path, &original).unwrap();
    }
    assert!(matches!(
        verify_snapshot(&tiered).unwrap(),
        HeadTrust::Verified { .. }
    ));
}

/// **Layering a tiered head with a full one** is the publisher's choice, and
/// the reader adds nothing of its own: the composed vocabulary is the UNION of
/// the layers' files. Alone, the tiered head's vocabulary is its own cut one.
/// With a full head anywhere in the stack, the composed `concepts` and
/// `concept_labels` views hold the full vocabulary — the excluded field's
/// collection included — because the FULL layer's files hold it. The tier's
/// field cut still applies to queries (the union of the layers' exclusions).
#[test]
fn a_mixed_stack_composes_the_union_of_the_layers_vocabularies() {
    let (tiered, _restricted, full) = heads("mixed");
    let concepts = |duck: &DuckReader| -> BTreeSet<String> {
        duck.vocabulary()
            .unwrap()
            .intervals
            .into_iter()
            .map(|i| i.concept_id)
            .collect()
    };
    let labelled = |duck: &DuckReader| -> BTreeSet<String> {
        duck.vocabulary()
            .unwrap()
            .labels
            .into_iter()
            .map(|l| l.concept_id)
            .collect()
    };
    let everything: BTreeSet<String> = VOCABULARY.iter().map(|v| v.1.to_string()).collect();

    let alone = DuckReader::open_layers(&[tiered.as_path()]).unwrap();
    let own = concepts(&alone);
    assert_eq!(own.len(), 11);
    for cut in [HUSH, WHISPER, MINERAL, QUARTZ] {
        assert!(!own.contains(cut) && !labelled(&alone).contains(cut));
    }
    assert!(
        !labelled(&alone).contains(C_HUSH),
        "nor the collection's own row"
    );

    for stack in [
        [full.as_path(), tiered.as_path()],
        [tiered.as_path(), full.as_path()],
    ] {
        let duck = DuckReader::open_layers(&stack).unwrap();
        assert_eq!(
            concepts(&duck),
            everything,
            "the full layer's catalogue is in the union"
        );
        assert!(labelled(&duck).contains(WHISPER) && labelled(&duck).contains(C_HUSH));
        // Same intervals in both layers (the tiered head was not renumbered), so
        // whichever layer's row wins, a hierarchy filter answers.
        assert_eq!(
            ids(&duck, &descendant_of("period", MED)),
            vec![site(1), site(2), site(3)]
        );
        // The tier's exclusion is the union over the layers: still refused.
        let err = duck
            .resolve_ids(
                &descendant_of("secret", HUSH),
                &graph(),
                &default_registry(),
            )
            .unwrap_err()
            .to_string()
            .to_lowercase();
        assert!(
            err.contains("denied") && err.contains("out of scope"),
            "{err}"
        );
    }
}
