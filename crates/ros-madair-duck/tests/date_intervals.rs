// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Dated values as intervals, end to end** (FORMAT_VERSION 8;
//! `docs/design/date-intervals.md`): emit → `ordered_<graph>.parquet` with
//! `q_lo` / `q_hi` / `approximate` / `uncertain` → overlap `Range`, `Before` /
//! `After`, spanning ordered facets, layered shadowing, offline slices, the
//! manifest's `date_coverage` (what could not be indexed), and the version gate.
//!
//! Self-contained: one small model built inline, emitted with the real emitter.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_handlers::{date_bounds, default_registry, number_scale, quantize_number};
use ros_madair_query::{Expr, FacetKey, FacetSpec, Measure, Query};
use serde_json::{json, Value};

const GRAPH: &str = "da7e0000-0000-4000-8000-000000000001";
const ROOT: &str = "da7e0000-0000-4000-8000-0000000000ff";
// `event`: the dated value and a number, on one tile.
const NG_EVENT: &str = "da7e1111-0000-4000-8000-000000000001";
const N_DATED: &str = "da7e1111-0000-4000-8000-0000000000d1";
const N_HEIGHT: &str = "da7e1111-0000-4000-8000-0000000000d2";
// `place`: a point, so a slice can be cut by region.
const NG_PLACE: &str = "da7e2222-0000-4000-8000-000000000001";
// `sealed`: a second dated field, the one a tier withholds.
const NG_SEALED: &str = "da7e3333-0000-4000-8000-000000000001";
const N_SEALED: &str = "da7e3333-0000-4000-8000-0000000000d1";

fn rid(i: usize) -> String {
    format!("0000{i:04}-0000-4000-8000-000000000001")
}

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-dates-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn graph_doc() -> Value {
    let node = |id: &str, ng: &str, alias: &str, datatype: &str, collector: bool| {
        json!({
            "nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias,
            "datatype": datatype, "graph_id": GRAPH, "istopnode": false,
            "is_collector": collector, "isrequired": false, "issearchable": true,
            "exportable": false, "sortorder": 0,
        })
    };
    let edge = |n: usize, from: &str, to: &str| {
        json!({ "edgeid": format!("da7eeeee-0000-4000-8000-{n:012}"), "domainnode_id": from,
                "rangenode_id": to, "graph_id": GRAPH })
    };
    let root = json!({
        "nodeid": ROOT, "name": "Event", "alias": "event_root", "datatype": "semantic",
        "graph_id": GRAPH, "istopnode": true,
    });
    json!({ "graph": [{
        "graphid": GRAPH, "name": "Event", "root": root.clone(),
        "nodes": [
            root,
            node(NG_EVENT, NG_EVENT, "event", "semantic", true),
            node(N_DATED, NG_EVENT, "dated", "edtf", false),
            node(N_HEIGHT, NG_EVENT, "height", "number", false),
            node(NG_PLACE, NG_PLACE, "place", "geojson-feature-collection", true),
            node(NG_SEALED, NG_SEALED, "sealed_group", "semantic", true),
            node(N_SEALED, NG_SEALED, "sealed", "date", false),
        ],
        "nodegroups": [
            { "nodegroupid": NG_EVENT, "cardinality": "1", "parentnodegroup_id": null },
            { "nodegroupid": NG_PLACE, "cardinality": "1", "parentnodegroup_id": null },
            { "nodegroupid": NG_SEALED, "cardinality": "1", "parentnodegroup_id": null },
        ],
        "edges": [
            edge(1, ROOT, NG_EVENT), edge(2, NG_EVENT, N_DATED), edge(3, NG_EVENT, N_HEIGHT),
            edge(4, ROOT, NG_PLACE), edge(5, ROOT, NG_SEALED), edge(6, NG_SEALED, N_SEALED),
        ],
    }]})
}

fn graph() -> StaticGraph {
    let mut g: StaticGraph = serde_json::from_value(graph_doc()["graph"][0].clone()).unwrap();
    g.build_indices();
    g
}

/// One record: `dated` (None = the field is absent), a height, a point, and an
/// optional `sealed` date.
struct Rec {
    i: usize,
    dated: Option<&'static str>,
    height: f64,
    sealed: Option<&'static str>,
}

fn resource(r: &Rec) -> Value {
    let id = rid(r.i);
    let tile = |k: usize, ng: &str, data: Value| {
        json!({
            "tileid": format!("71e0{:04}-0000-4000-8000-{k:012}", r.i), "nodegroup_id": ng,
            "parenttile_id": null, "resourceinstance_id": id, "sortorder": 0,
            "provisionaledits": null, "data": data,
        })
    };
    let mut event = serde_json::Map::new();
    event.insert(N_HEIGHT.into(), json!(r.height));
    if let Some(d) = r.dated {
        event.insert(N_DATED.into(), json!(d));
    }
    let mut tiles = vec![
        tile(1, NG_EVENT, Value::Object(event)),
        tile(2, NG_PLACE, json!({ NG_PLACE: { "type": "FeatureCollection", "features": [{
            "type": "Feature", "properties": {},
            "geometry": { "type": "Point", "coordinates": [0.1 + r.i as f64 * 0.001, 0.1] } }] } })),
    ];
    if let Some(s) = r.sealed {
        tiles.push(tile(3, NG_SEALED, json!({ N_SEALED: s })));
    }
    json!({
        "resourceinstance": { "resourceinstanceid": id, "graph_id": GRAPH, "name": id, "legacyid": null,
            "descriptors": { "en": { "name": id, "description": "", "map_popup": "" } } },
        "tiles": tiles,
    })
}

fn emit(tag: &str, recs: &[Rec], tier: Option<ros_madair_emit::TierFilter>) -> PathBuf {
    let dir = scratch(&format!("{tag}-in"));
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    std::fs::write(
        dir.join("graphs").join(format!("{GRAPH}.json")),
        serde_json::to_vec_pretty(&graph_doc()).unwrap(),
    )
    .unwrap();
    let rdir = dir.join("resources").join("event");
    std::fs::create_dir_all(&rdir).unwrap();
    let resources: Vec<Value> = recs.iter().map(resource).collect();
    std::fs::write(
        rdir.join("events.json"),
        serde_json::to_vec(&json!({ "business_data": { "resources": resources } })).unwrap(),
    )
    .unwrap();
    let out = scratch(&format!("{tag}-head"));
    ros_madair_emit::emit_parquet_with_progress(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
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

// The base corpus. Indexes are stable names for the assertions below.
const YEAR: usize = 1; // 0812
const MONTH: usize = 2; // 0812-03
const DAY: usize = 3; // 0812-06-15
const BCE: usize = 4; // -0400
const ZERO: usize = 5; // 0000
const SEASON: usize = 6; // 0812-21         unreadable today
const APPROX: usize = 7; // 0812~           unreadable today
const INTERVAL: usize = 8; // 1850-01/1860  alizarin alpha.152 reads this as 1850
const QMONTH: usize = 9; // 2004-06~        alizarin alpha.152 reads this as 2004
const UNDATED: usize = 10;

fn base_recs() -> Vec<Rec> {
    let rec = |i, dated, height, sealed| Rec { i, dated, height, sealed };
    vec![
        rec(YEAR, Some("0812"), 1.0, Some("0700")),
        rec(MONTH, Some("0812-03"), 2.0, Some("0700?")),
        rec(DAY, Some("0812-06-15"), 3.0, Some("0701~")),
        rec(BCE, Some("-0400"), 4.0, None),
        rec(ZERO, Some("0000"), 5.0, None),
        rec(SEASON, Some("0812-21"), 6.0, None),
        rec(APPROX, Some("0812~"), 7.0, None),
        rec(INTERVAL, Some("1850-01/1860"), 8.0, None),
        rec(QMONTH, Some("2004-06~"), 9.0, None),
        rec(UNDATED, None, 10.0, None),
    ]
}

fn lower(s: &str) -> i64 {
    date_bounds(s).unwrap().lower.unwrap()
}
fn upper(s: &str) -> i64 {
    date_bounds(s).unwrap().upper.unwrap()
}
/// "from A to B": the first day of A to the last day of B.
fn between(path: &str, a: &str, b: &str) -> Expr {
    Expr::Range { path: path.into(), lo: lower(a), hi: upper(b) }
}
/// "in X": overlap with X's own days.
fn within(path: &str, x: &str) -> Expr {
    between(path, x, x)
}
fn before(path: &str, x: &str) -> Expr {
    Expr::Before { path: path.into(), key: lower(x) }
}
fn after(path: &str, x: &str) -> Expr {
    Expr::After { path: path.into(), key: upper(x) }
}

fn q(w: Option<Expr>) -> Query {
    Query { model: GRAPH.into(), r#where: w, measures: vec![Measure::SelectIds], limit: None }
}

fn ids(reader: &DuckReader, w: Expr) -> BTreeSet<String> {
    reader
        .resolve_ids(&q(Some(w)), &graph(), &default_registry())
        .unwrap()
        .into_iter()
        .collect()
}

fn set(xs: &[usize]) -> BTreeSet<String> {
    xs.iter().map(|i| rid(*i)).collect()
}

fn open(head: &Path) -> DuckReader {
    DuckReader::open_layers(&[head]).expect("open_layers")
}

/// Rows of an ordered store, read straight from the file.
fn ordered_rows(head: &Path) -> Vec<(String, String, Option<i64>, Option<i64>, bool, bool)> {
    let con = duckdb::Connection::open_in_memory().unwrap();
    let mut st = con
        .prepare(&format!(
            "SELECT resource_id, node_id, q_lo, q_hi, approximate, uncertain \
             FROM read_parquet('{}') ORDER BY ALL",
            head.join("ordered_*.parquet").display()
        ))
        .unwrap();
    let rows = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .unwrap();
    rows.map(|r| r.unwrap()).collect()
}

#[test]
fn the_store_holds_both_bounds_and_only_what_was_read() {
    let head = emit("store", &base_recs(), None);
    let rows = ordered_rows(&head);
    let dated: Vec<_> = rows.iter().filter(|r| r.1 == N_DATED).collect();
    // Five readable values; the season, the qualified ones and the interval are
    // NOT stored — including the two alizarin would have read as a bare year.
    let stored: BTreeSet<String> = dated.iter().map(|r| r.0.clone()).collect();
    assert_eq!(stored, set(&[YEAR, MONTH, DAY, BCE, ZERO]));
    let of = |i: usize| dated.iter().find(|r| r.0 == rid(i)).unwrap();
    assert_eq!((of(YEAR).2, of(YEAR).3), (Some(lower("0812-01-01")), Some(lower("0812-12-31"))));
    assert_eq!((of(MONTH).2, of(MONTH).3), (Some(lower("0812-03-01")), Some(lower("0812-03-31"))));
    assert_eq!(of(DAY).2, of(DAY).3);
    assert_eq!(of(ZERO).2, Some(-719_528));
    assert!(of(BCE).2.unwrap() < of(ZERO).2.unwrap());
    assert!(rows.iter().all(|r| !r.4 && !r.5), "no flag is set today");
    // A number is a point: q_lo = q_hi = the value, every record has one.
    let heights: Vec<_> = rows.iter().filter(|r| r.1 == N_HEIGHT).collect();
    assert_eq!(heights.len(), 10);
    let scale = number_scale(None);
    for h in &heights {
        assert_eq!(h.2, h.3);
    }
    assert!(heights.iter().any(|h| h.2 == quantize_number(7.0, scale)));
}

#[test]
fn a_date_range_is_an_overlap_test() {
    let head = emit("overlap", &base_recs(), None);
    let r = open(&head);
    // A record dated only "0812" matches "March to June 812"; so do the month
    // and the day inside it.
    assert_eq!(ids(&r, between("dated", "0812-03", "0812-06")), set(&[YEAR, MONTH, DAY]));
    // "0812-03" does not match "June 812".
    assert_eq!(ids(&r, within("dated", "0812-06")), set(&[YEAR, DAY]));
    assert_eq!(ids(&r, within("dated", "0812-03")), set(&[YEAR, MONTH]));
    // "in 812": the value's own bounds, so "from 0812 to 0812" is the whole year.
    assert_eq!(ids(&r, within("dated", "0812")), set(&[YEAR, MONTH, DAY]));
    assert_eq!(ids(&r, between("dated", "0812", "0812")), set(&[YEAR, MONTH, DAY]));
    // One day inside the year still finds the year.
    assert_eq!(ids(&r, within("dated", "0812-11-30")), set(&[YEAR]));
    // The edges are inclusive: the last day of 811 does not touch 812, the first
    // day of 812 does.
    assert_eq!(ids(&r, within("dated", "0811-12-31")), set(&[]));
    assert_eq!(ids(&r, within("dated", "0812-01-01")), set(&[YEAR]));
    assert_eq!(ids(&r, within("dated", "0812-12-31")), set(&[YEAR]));
    assert_eq!(ids(&r, within("dated", "0813-01-01")), set(&[]));
    // Year 0 and a year before it.
    assert_eq!(ids(&r, within("dated", "0000")), set(&[ZERO]));
    assert_eq!(ids(&r, between("dated", "-0500", "-0001")), set(&[BCE]));
    assert_eq!(ids(&r, between("dated", "-2000", "1000")), set(&[YEAR, MONTH, DAY, BCE, ZERO]));
    // The misread forms are not in the index under the year they start with.
    assert_eq!(ids(&r, within("dated", "1850")), set(&[]));
    assert_eq!(ids(&r, within("dated", "2004")), set(&[]));
    // Open-ended ranges (the MCP server's sentinels).
    let open_hi = Expr::Range { path: "dated".into(), lo: lower("0812-04"), hi: i64::MAX };
    assert_eq!(ids(&r, open_hi), set(&[YEAR, DAY]));
    let open_lo = Expr::Range { path: "dated".into(), lo: i64::MIN + 1, hi: upper("-0001") };
    assert_eq!(ids(&r, open_lo), set(&[BCE]));
    // The same leaf inside on_tile (tile-correlated with the number).
    let on_tile = Expr::OnTile(vec![
        within("dated", "0812-06"),
        Expr::Range {
            path: "height".into(),
            lo: quantize_number(3.0, number_scale(None)).unwrap(),
            hi: quantize_number(3.0, number_scale(None)).unwrap(),
        },
    ]);
    assert_eq!(ids(&r, on_tile), set(&[DAY]));
}

#[test]
fn before_and_after_mean_the_whole_value() {
    let head = emit("sides", &base_recs(), None);
    let r = open(&head);
    // Before June 812: ends before 1 June. March does; the year 812 does not
    // (it runs to December); the day in June does not.
    assert_eq!(ids(&r, before("dated", "0812-06")), set(&[MONTH, BCE, ZERO]));
    // Before 812: nothing dated in 812 at any precision.
    assert_eq!(ids(&r, before("dated", "0812")), set(&[BCE, ZERO]));
    // After March 812: begins after 31 March. The day in June does; the year
    // (it begins in January) and March itself do not.
    assert_eq!(ids(&r, after("dated", "0812-03")), set(&[DAY]));
    assert_eq!(ids(&r, after("dated", "-0400")), set(&[YEAR, MONTH, DAY, ZERO]));
    assert_eq!(ids(&r, after("dated", "0812")), set(&[]));
    // Strict: a value is neither before nor after itself.
    assert_eq!(ids(&r, before("dated", "0812-06-15")), set(&[MONTH, BCE, ZERO]));
    assert_eq!(ids(&r, after("dated", "0812-06-15")), set(&[]));
    // On a number they are plain < and >.
    let k = |v: f64| quantize_number(v, number_scale(None)).unwrap();
    assert_eq!(
        ids(&r, Expr::Before { path: "height".into(), key: k(3.0) }),
        set(&[YEAR, MONTH])
    );
    assert_eq!(
        ids(&r, Expr::After { path: "height".into(), key: k(8.0) }),
        set(&[QMONTH, UNDATED])
    );
    // Inside on_tile too.
    let on_tile = Expr::OnTile(vec![
        before("dated", "0812-06"),
        Expr::After { path: "height".into(), key: k(1.0) },
    ]);
    assert_eq!(ids(&r, on_tile), set(&[MONTH, BCE, ZERO]));
}

#[test]
fn numbers_keep_exact_range_semantics() {
    let head = emit("numbers", &base_recs(), None);
    let r = open(&head);
    let k = |v: f64| quantize_number(v, number_scale(None)).unwrap();
    let range = |lo: f64, hi: f64| Expr::Range { path: "height".into(), lo: k(lo), hi: k(hi) };
    assert_eq!(ids(&r, range(2.0, 4.0)), set(&[MONTH, DAY, BCE]));
    assert_eq!(ids(&r, range(2.5, 2.9)), set(&[]));
    assert_eq!(ids(&r, range(7.0, 7.0)), set(&[APPROX]));
}

#[test]
fn a_dated_value_counts_in_every_bucket_it_overlaps() {
    let head = emit("facet", &base_recs(), None);
    let r = open(&head);
    let g = graph();
    let reg = default_registry();
    let facet = |w: Option<Expr>, spec: FacetSpec| {
        let res = r.facet_counts(&q(w), &g, &reg, &[spec]).unwrap();
        (res.total, res.facets.into_iter().next().unwrap())
    };
    // Split 812 in half: (.., 0812-01), [0812-01, 0812-07), [0812-07, ..).
    let halves = FacetSpec::Ordered {
        field: "dated".into(),
        boundaries: vec![lower("0812-01"), lower("0812-07")],
    };
    let (total, f) = facet(None, halves.clone());
    assert_eq!(total, 10);
    let counts: Vec<u64> = f.buckets.iter().map(|b| b.count).collect();
    // before 812: BCE, ZERO. First half: YEAR, MONTH, DAY. Second half: YEAR.
    assert_eq!(counts, vec![2, 3, 1]);
    assert!(matches!(f.buckets[0].key, FacetKey::Range { lo: None, .. }));
    // The counts sum to 6 over 5 records with an indexed value; the facet says why.
    assert_eq!(counts.iter().sum::<u64>(), 6);
    assert_eq!(f.missing, 5, "the undated record and the four unindexed values");
    assert_eq!(f.spans.as_deref(), Some("a dated value counts in every bucket it overlaps"));
    // Within a base set: only the records that match.
    let (total, f) = facet(Some(within("dated", "0812-06")), halves);
    assert_eq!(total, 2);
    assert_eq!(f.buckets.iter().map(|b| b.count).collect::<Vec<_>>(), vec![0, 2, 1]);
    // A value spanning several whole buckets is in each of them.
    let months = FacetSpec::Ordered {
        field: "dated".into(),
        boundaries: (1..=12).map(|m| lower(&format!("0812-{m:02}"))).collect(),
    };
    let (_, f) = facet(None, months);
    let counts: Vec<u64> = f.buckets.iter().map(|b| b.count).collect();
    //            <812 Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec
    assert_eq!(counts, vec![2, 1, 1, 2, 1, 1, 2, 1, 1, 1, 1, 1, 1]);
    // A number facet is a partition, and says nothing about spans.
    let k = |v: f64| quantize_number(v, number_scale(None)).unwrap();
    let (_, f) = facet(
        None,
        FacetSpec::Ordered { field: "height".into(), boundaries: vec![k(3.0), k(8.0)] },
    );
    assert_eq!(f.buckets.iter().map(|b| b.count).collect::<Vec<_>>(), vec![2, 5, 3]);
    assert_eq!(f.missing, 0);
    assert_eq!(f.spans, None);
}

#[test]
fn what_was_not_indexed_is_counted_in_the_manifest_and_on_the_reader() {
    let head = emit("coverage", &base_recs(), None);
    let manifest: ros_madair_format::Manifest =
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.format_version, 8);
    let r = open(&head);
    assert_eq!(r.date_coverage(), manifest.date_coverage.as_slice());
    let dated = r.date_coverage_of(N_DATED).expect("dated has values");
    assert_eq!((dated.values, dated.unindexed), (9, 4));
    assert_eq!(dated.datatype, "edtf");
    assert_eq!(dated.nodegroup_id, NG_EVENT);
    assert_eq!(dated.examples, vec!["0812-21", "0812~", "1850-01/1860", "2004-06~"]);
    let sealed = r.date_coverage_of(N_SEALED).expect("sealed has values");
    assert_eq!((sealed.values, sealed.unindexed), (3, 2));
    assert_eq!(sealed.examples, vec!["0700?", "0701~"]);
    // A number field is not a dated field.
    assert!(r.date_coverage_of(N_HEIGHT).is_none());
    // The examples are capped, the smallest kept, whatever the ingest order.
    let many: Vec<Rec> = ["0809?", "0801?", "0807?", "0803?", "0805?", "0802?", "0808?", "0804?"]
        .into_iter()
        .enumerate()
        .map(|(i, d)| Rec { i: i + 1, dated: Some(d), height: 1.0, sealed: None })
        .collect();
    let capped = open(&emit("coverage-cap", &many, None));
    let c = capped.date_coverage_of(N_DATED).unwrap();
    assert_eq!((c.values, c.unindexed), (8, 8));
    assert_eq!(c.examples, vec!["0801?", "0802?", "0803?", "0804?", "0805?"]);
    // A head whose dates are all readable says so with a zero, not by absence.
    let clean = open(&emit(
        "coverage-clean",
        &[Rec { i: 1, dated: Some("0812"), height: 1.0, sealed: None }],
        None,
    ));
    let c = clean.date_coverage_of(N_DATED).unwrap();
    assert_eq!((c.values, c.unindexed, c.examples.len()), (1, 0, 0));
}

#[test]
fn a_tier_excluded_field_or_record_contributes_no_count_and_no_example() {
    let tier = ros_madair_emit::TierFilter {
        name: "public".into(),
        exclude_nodegroups: HashSet::from([NG_SEALED.to_string()]),
        exclude_models: HashSet::new(),
        // The row cut drops the record with the season and the one with "0812~".
        include_resources: Some(
            [YEAR, MONTH, DAY, BCE, ZERO, INTERVAL, QMONTH, UNDATED].iter().map(|i| rid(*i)).collect(),
        ),
    };
    let head = emit("tier", &base_recs(), Some(tier));
    let text = std::fs::read_to_string(head.join("manifest.json")).unwrap();
    // Nothing of the withheld field: not its node, not a value of it.
    for withheld in [N_SEALED, "0700?", "0701~", "0700"] {
        assert!(!text.contains(withheld), "the manifest must not carry {withheld}");
    }
    // Nothing of the withheld records either.
    for withheld in ["0812-21", "0812~"] {
        assert!(!text.contains(withheld), "the manifest must not carry {withheld}");
    }
    let r = open(&head);
    assert!(r.date_coverage_of(N_SEALED).is_none());
    let dated = r.date_coverage_of(N_DATED).unwrap();
    assert_eq!((dated.values, dated.unindexed), (7, 2));
    assert_eq!(dated.examples, vec!["1850-01/1860", "2004-06~"]);
    // And the ordered store has no row of the withheld field.
    assert!(ordered_rows(&head).iter().all(|row| row.1 != N_SEALED));

    // A tiered layer over an untiered one: the reader refuses the field, and does
    // not report the untiered layer's count of it either.
    let full = emit("tier-full", &base_recs(), None);
    let stacked = DuckReader::open_layers(&[full.as_path(), head.as_path()]).unwrap();
    assert!(stacked.date_coverage_of(N_SEALED).is_none());
    // Counts add up across layers (an upper bound: the tiered layer re-emits
    // records the base also has).
    let dated = stacked.date_coverage_of(N_DATED).unwrap();
    assert_eq!((dated.values, dated.unindexed), (9 + 7, 4 + 2));
}

#[test]
fn an_overlay_that_changes_a_date_shadows_both_bounds() {
    let base = emit("layer-base", &base_recs(), None);
    // The overlay re-emits three records: the year moves to 900, the month
    // becomes a form that cannot be read, and the day loses its date.
    let overlay = emit(
        "layer-over",
        &[
            Rec { i: YEAR, dated: Some("0900"), height: 1.0, sealed: None },
            Rec { i: MONTH, dated: Some("0812-03?"), height: 2.0, sealed: None },
            Rec { i: DAY, dated: None, height: 3.0, sealed: None },
        ],
        None,
    );
    let r = DuckReader::open_layers(&[base.as_path(), overlay.as_path()]).unwrap();
    // Neither bound of the base's "0812" is left: no day of 812 finds it.
    assert_eq!(ids(&r, within("dated", "0812")), set(&[]));
    assert_eq!(ids(&r, within("dated", "0812-01-01")), set(&[]));
    assert_eq!(ids(&r, within("dated", "0812-12-31")), set(&[]));
    assert_eq!(ids(&r, within("dated", "0900")), set(&[YEAR]));
    assert_eq!(ids(&r, within("dated", "0900-12-31")), set(&[YEAR]));
    // Before / after read the overlay's bounds, upper and lower.
    assert_eq!(ids(&r, after("dated", "0812")), set(&[YEAR]));
    assert_eq!(ids(&r, before("dated", "0900")), set(&[BCE, ZERO]));
    assert_eq!(ids(&r, before("dated", "0901")), set(&[YEAR, BCE, ZERO]));
    // The facet too: 812 is empty, 900 has the one record in both halves.
    let g = graph();
    let res = r
        .facet_counts(
            &q(None),
            &g,
            &default_registry(),
            &[FacetSpec::Ordered {
                field: "dated".into(),
                boundaries: vec![lower("0812"), lower("0813"), lower("0900"), lower("0900-07"), lower("0901")],
            }],
        )
        .unwrap();
    let counts: Vec<u64> = res.facets[0].buckets.iter().map(|b| b.count).collect();
    assert_eq!(counts, vec![2, 0, 0, 1, 1, 0]);
    // The base alone still answers as before.
    assert_eq!(ids(&open(&base), within("dated", "0812")), set(&[YEAR, MONTH, DAY]));
}

#[test]
fn an_offline_slice_carries_the_bounds() {
    use ros_madair_duck::{export_offline_layers, LayerSpec};
    let head = emit("slice", &base_recs(), None);
    let out = scratch("slice-out");
    let summary =
        export_offline_layers(&[LayerSpec::Local(head.clone())], [0.0, 0.0, 1.0, 1.0], 100, 0, &out)
            .expect("export");
    assert!(summary.seed >= 10, "every record is in the region");
    let slice = DuckReader::open_layers(&[out.as_path()]).expect("open the slice");
    assert_eq!(ids(&slice, between("dated", "0812-03", "0812-06")), set(&[YEAR, MONTH, DAY]));
    assert_eq!(ids(&slice, before("dated", "0812-06")), set(&[MONTH, BCE, ZERO]));
    assert_eq!(ids(&slice, after("dated", "0812-03")), set(&[DAY]));
    // The slice reports its source's coverage.
    let dated = slice.date_coverage_of(N_DATED).unwrap();
    assert_eq!((dated.values, dated.unindexed), (9, 4));
    // Column for column the same store.
    let layer = &summary.layer_dirs[0];
    assert_eq!(ordered_rows(layer), ordered_rows(&head));
}

/// Open (NULL) bounds are not written by today's emitter, but the store and the
/// compiler are built for them: rewrite two rows as open-ended and query.
#[test]
fn a_null_bound_is_open_on_its_side() {
    let head = emit("open-ends", &base_recs(), None);
    let dir = scratch("open-ends-glob");
    for entry in std::fs::read_dir(&head).unwrap() {
        let p = entry.unwrap().path();
        let name = p.file_name().unwrap().to_str().unwrap().to_string();
        if name.ends_with(".parquet") && !name.starts_with("ordered_") {
            std::fs::copy(&p, dir.join(&name)).unwrap();
        }
    }
    // BCE becomes "../-0400" (open start), DAY becomes "0812-06-15/.." (open end),
    // ZERO becomes open on both sides. Same sort as the emitter's.
    let con = duckdb::Connection::open_in_memory().unwrap();
    con.execute_batch(&format!(
        "COPY (SELECT resource_id, tile_id, nodegroup_id, node_id, \
           CASE WHEN node_id = '{N_DATED}' AND resource_id IN ('{bce}', '{zero}') THEN NULL ELSE q_lo END AS q_lo, \
           CASE WHEN node_id = '{N_DATED}' AND resource_id IN ('{day}', '{zero}') THEN NULL ELSE q_hi END AS q_hi, \
           approximate, uncertain FROM read_parquet('{src}') \
           ORDER BY node_id, q_lo, q_hi, resource_id) TO '{dst}' (FORMAT PARQUET)",
        bce = rid(BCE),
        zero = rid(ZERO),
        day = rid(DAY),
        src = head.join(format!("ordered_{GRAPH}.parquet")).display(),
        dst = dir.join(format!("ordered_{GRAPH}.parquet")).display(),
    ))
    .unwrap();
    let r = DuckReader::open(dir.join(format!("tiles_{GRAPH}.parquet")).to_str().unwrap()).unwrap();
    // An open start reaches back; an open end reaches forward; open both ways is everywhere.
    assert_eq!(ids(&r, within("dated", "-2000")), set(&[BCE, ZERO]));
    assert_eq!(ids(&r, within("dated", "1000")), set(&[DAY, ZERO]));
    assert_eq!(ids(&r, within("dated", "0812-03")), set(&[YEAR, MONTH, ZERO]));
    assert_eq!(ids(&r, within("dated", "0812-07")), set(&[YEAR, DAY, ZERO]));
    // ...but not past its closed side.
    assert_eq!(ids(&r, within("dated", "-0399")), set(&[ZERO]));
    assert_eq!(ids(&r, within("dated", "0812-06-14")), set(&[YEAR, ZERO]));
    // A value with an open end is not wholly before anything; with an open start,
    // not wholly after anything.
    assert_eq!(ids(&r, before("dated", "1000")), set(&[YEAR, MONTH, BCE]));
    assert_eq!(ids(&r, after("dated", "-2000")), set(&[YEAR, MONTH, DAY]));
    // Facet: an open start counts from the first bucket, an open end to the last.
    let res = r
        .facet_counts(
            &q(None),
            &graph(),
            &default_registry(),
            &[FacetSpec::Ordered {
                field: "dated".into(),
                boundaries: vec![lower("-0400"), lower("0812"), lower("0813")],
            }],
        )
        .unwrap();
    let counts: Vec<u64> = res.facets[0].buckets.iter().map(|b| b.count).collect();
    //   (.., -400): BCE, ZERO   [-400, 812): BCE, ZERO   [812, 813): YEAR, MONTH, DAY, ZERO   [813, ..): DAY, ZERO
    assert_eq!(counts, vec![2, 2, 4, 2]);
}

/// A sparse sample of the consumer's range (-2000 to 1000), through emit and back
/// out of a head: every value is found by its own bounds and by nothing else's,
/// checked against a brute-force overlap over the same bounds.
#[test]
fn years_minus_2000_to_1000_round_trip_through_a_head() {
    let years: [i64; 19] =
        [-2000, -1601, -1600, -1188, -401, -400, -188, -101, -100, -5, -4, -1, 0, 1, 4, 100, 400, 812, 1000];
    let year4 = |y: i64| format!("{}{:04}", if y < 0 { "-" } else { "" }, y.abs());
    let leap = |y: i64| y.rem_euclid(4) == 0 && (y.rem_euclid(100) != 0 || y.rem_euclid(400) == 0);
    // Per year: the year, its February, and the last day of that February.
    let mut values: Vec<String> = Vec::new();
    for y in years {
        let feb_last = if leap(y) { 29 } else { 28 };
        values.push(year4(y));
        values.push(format!("{}-02", year4(y)));
        values.push(format!("{}-02-{feb_last}", year4(y)));
    }
    let leaked: Vec<&'static str> = values.iter().map(|v| &*Box::leak(v.clone().into_boxed_str())).collect();
    let recs: Vec<Rec> = leaked
        .iter()
        .enumerate()
        .map(|(i, v)| Rec { i: i + 1, dated: Some(v), height: 0.0, sealed: None })
        .collect();
    let head = emit("matrix", &recs, None);
    let r = open(&head);
    assert_eq!(r.date_coverage_of(N_DATED).map(|c| (c.values, c.unindexed)), Some((57, 0)));

    // What the head stored is what the function says, monotonic and ordered.
    let stored = ordered_rows(&head);
    let bounds: Vec<(i64, i64)> = values.iter().map(|v| (lower(v), upper(v))).collect();
    for (i, v) in values.iter().enumerate() {
        let row = stored.iter().find(|row| row.0 == rid(i + 1) && row.1 == N_DATED).unwrap();
        assert_eq!((row.2, row.3), (Some(bounds[i].0), Some(bounds[i].1)), "{v}");
        assert!(bounds[i].1 >= bounds[i].0, "{v}");
    }
    for w in years.windows(2) {
        assert!(lower(&year4(w[0])) < lower(&year4(w[1])), "{} < {}", w[0], w[1]);
        assert!(upper(&year4(w[0])) < lower(&year4(w[1])), "{} ends before {}", w[0], w[1]);
    }

    let brute = |f: &dyn Fn(i64, i64) -> bool| -> BTreeSet<String> {
        bounds.iter().enumerate().filter(|(_, (lo, hi))| f(*lo, *hi)).map(|(i, _)| rid(i + 1)).collect()
    };
    for (i, v) in values.iter().enumerate() {
        let (lo, hi) = bounds[i];
        let got = ids(&r, within("dated", v));
        assert!(got.contains(&rid(i + 1)), "{v} is found by its own bounds");
        assert_eq!(got, brute(&|l, h| l <= hi && h >= lo), "in {v}");
        assert_eq!(ids(&r, before("dated", v)), brute(&|_, h| h < lo), "before {v}");
        assert_eq!(ids(&r, after("dated", v)), brute(&|l, _| l > hi), "after {v}");
        // The day before it starts and the day after it ends do not reach it.
        for edge in [lo - 1, hi + 1] {
            let got = ids(&r, Expr::Range { path: "dated".into(), lo: edge, hi: edge });
            assert!(!got.contains(&rid(i + 1)), "{v} is not on day {edge}");
        }
    }
}

#[test]
fn a_format_7_head_is_refused() {
    let head = emit("v7", &base_recs(), None);
    let path = head.join("manifest.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    m["format_version"] = json!(7);
    std::fs::write(&path, serde_json::to_vec(&m).unwrap()).unwrap();
    let err = DuckReader::open_layers(&[head.as_path()]).err().expect("refused").to_string();
    assert!(
        err.contains("snapshot FORMAT_VERSION 7 is not supported by this reader (expected 8); re-emit the snapshot"),
        "{err}"
    );
}
