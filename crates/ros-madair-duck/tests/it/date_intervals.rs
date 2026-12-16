// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Dated values as intervals, end to end** (FORMAT_VERSION 8;
//! `docs/design/date-intervals.md`): emit → `ordered_<graph>.parquet` with
//! `q_lo` / `q_hi` / `approximate` / `uncertain` → overlap `Range`, `Before` /
//! `After`, spanning ordered facets, layered shadowing, offline slices, the
//! manifest's `date_coverage` (what could not be indexed), and the version gate.
//! The `dated` field is `edtf`, read by alizarin's `quantize_edtf` (2.0.0-alpha.153).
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
    format!("{i:08}-0000-4000-8000-000000000001")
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
            "tileid": format!("71e{:05}-0000-4000-8000-{k:012}", r.i), "nodegroup_id": ng,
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
        tile(
            2,
            NG_PLACE,
            json!({ NG_PLACE: { "type": "FeatureCollection", "features": [{
            "type": "Feature", "properties": {},
            "geometry": { "type": "Point", "coordinates": [0.1 + r.i as f64 * 0.001, 0.1] } }] } }),
        ),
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
// The base corpus. Indexes are stable names for the assertions below.
const YEAR: usize = 1; // 0812
const MONTH: usize = 2; // 0812-03
const DAY: usize = 3; // 0812-06-15
const BCE: usize = 4; // -0400
const ZERO: usize = 5; // 0000
const SEASON: usize = 6; // 0812-21         spring: March to May 812
const APPROX: usize = 7; // 0812~           the year, marked approximate
const INTERVAL: usize = 8; // 1850-01/1860  January 1850 to the end of 1860
const QMONTH: usize = 9; // 2004-06~        June 2004, marked approximate
const UNDATED: usize = 10;
const OPEN_START: usize = 11; // ../-1000   up to the end of -1000
const OPEN_END: usize = 12; // 0900/..      from the start of 900
const SET: usize = 13; // [0812,0813]       not read by alizarin
const LONG_YEAR: usize = 14; // Y12000      not read by alizarin
/// Every record with an indexed `dated` value.
const INDEXED: [usize; 11] = [
    YEAR, MONTH, DAY, BCE, ZERO, SEASON, APPROX, INTERVAL, QMONTH, OPEN_START, OPEN_END,
];

fn base_recs() -> Vec<Rec> {
    let rec = |i, dated, sealed| Rec {
        i,
        dated,
        height: i as f64,
        sealed,
    };
    vec![
        rec(YEAR, Some("0812"), Some("0700")),
        // `sealed` is a `date` field: EDTF qualifiers are not read there.
        rec(MONTH, Some("0812-03"), Some("0700?")),
        rec(DAY, Some("0812-06-15"), Some("0701~")),
        rec(BCE, Some("-0400"), None),
        rec(ZERO, Some("0000"), None),
        rec(SEASON, Some("0812-21"), None),
        rec(APPROX, Some("0812~"), None),
        rec(INTERVAL, Some("1850-01/1860"), None),
        rec(QMONTH, Some("2004-06~"), None),
        rec(UNDATED, None, None),
        rec(OPEN_START, Some("../-1000"), None),
        rec(OPEN_END, Some("0900/.."), None),
        rec(SET, Some("[0812,0813]"), None),
        rec(LONG_YEAR, Some("Y12000"), None),
    ]
}
fn lower(s: &str) -> i64 {
    date_bounds("edtf", s).unwrap().lower.unwrap()
}
fn upper(s: &str) -> i64 {
    date_bounds("edtf", s).unwrap().upper.unwrap()
}
/// "from A to B": the first day of A to the last day of B.
fn between(path: &str, a: &str, b: &str) -> Expr {
    Expr::Range {
        path: path.into(),
        lo: lower(a),
        hi: upper(b),
    }
}
/// "in X": overlap with X's own days.
fn within(path: &str, x: &str) -> Expr {
    between(path, x, x)
}
fn before(path: &str, x: &str) -> Expr {
    Expr::Before {
        path: path.into(),
        key: lower(x),
    }
}
fn after(path: &str, x: &str) -> Expr {
    Expr::After {
        path: path.into(),
        key: upper(x),
    }
}

fn q(w: Option<Expr>) -> Query {
    Query {
        model: GRAPH.into(),
        r#where: w,
        measures: vec![Measure::SelectIds],
        limit: None,
    }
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
#[allow(clippy::type_complexity)]
fn ordered_rows(head: &Path) -> Vec<(String, String, Option<i64>, Option<i64>, bool, bool)> {
    let con = duckdb::Connection::open_in_memory().unwrap();
    // `open_ends` says exactly which bound is NULL, on every row.
    let wrong: i64 = con
        .query_row(
            &format!(
                "SELECT count(*) FROM read_parquet('{}') \
                 WHERE open_ends IS DISTINCT FROM (q_lo IS NULL)::INTEGER + 2 * (q_hi IS NULL)::INTEGER",
                head.join("ordered_*.parquet").display()
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(wrong, 0, "open_ends must mirror the NULL bounds");
    let mut st = con
        .prepare(&format!(
            "SELECT resource_id, node_id, q_lo, q_hi, approximate, uncertain \
             FROM read_parquet('{}') ORDER BY ALL",
            head.join("ordered_*.parquet").display()
        ))
        .unwrap();
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })
        .unwrap();
    rows.map(|r| r.unwrap()).collect()
}

#[test]
fn the_store_holds_both_bounds_the_flags_and_only_what_was_read() {
    let head = emit("store", &base_recs(), None);
    let rows = ordered_rows(&head);
    let dated: Vec<_> = rows.iter().filter(|r| r.1 == N_DATED).collect();
    let stored: BTreeSet<String> = dated.iter().map(|r| r.0.clone()).collect();
    assert_eq!(
        stored,
        set(&INDEXED),
        "the set and the long year are not stored"
    );
    let of = |i: usize| dated.iter().find(|r| r.0 == rid(i)).unwrap();
    assert_eq!(
        (of(YEAR).2, of(YEAR).3),
        (Some(lower("0812-01-01")), Some(lower("0812-12-31")))
    );
    assert_eq!(
        (of(MONTH).2, of(MONTH).3),
        (Some(lower("0812-03-01")), Some(lower("0812-03-31")))
    );
    assert_eq!(of(DAY).2, of(DAY).3);
    assert_eq!(of(ZERO).2, Some(-719_528));
    assert!(of(BCE).2.unwrap() < of(ZERO).2.unwrap());
    assert_eq!(
        (of(SEASON).2, of(SEASON).3),
        (Some(lower("0812-03-01")), Some(lower("0812-05-31")))
    );
    // The interval is its whole span, not the year it starts with.
    assert_eq!(
        (of(INTERVAL).2, of(INTERVAL).3),
        (Some(lower("1850-01-01")), Some(lower("1860-12-31")))
    );
    assert_eq!(
        (of(QMONTH).2, of(QMONTH).3),
        (Some(lower("2004-06-01")), Some(lower("2004-06-30")))
    );
    // An open end is a NULL bound.
    assert_eq!(
        (of(OPEN_START).2, of(OPEN_START).3),
        (None, Some(lower("-1000-12-31")))
    );
    assert_eq!(
        (of(OPEN_END).2, of(OPEN_END).3),
        (Some(lower("0900-01-01")), None)
    );
    // Qualifiers are flags; the bounds are as written.
    assert_eq!((of(APPROX).2, of(APPROX).3), (of(YEAR).2, of(YEAR).3));
    for r in &dated {
        let approximate = r.0 == rid(APPROX) || r.0 == rid(QMONTH);
        assert_eq!((r.4, r.5), (approximate, false), "{}", r.0);
    }
    // A `date` field does not read a qualified value at all.
    let sealed: Vec<_> = rows.iter().filter(|r| r.1 == N_SEALED).collect();
    assert_eq!(sealed.len(), 1);
    assert_eq!(
        (sealed[0].0.clone(), sealed[0].4, sealed[0].5),
        (rid(YEAR), false, false)
    );
    // A number is a point: q_lo = q_hi = the value, every record has one, no flag.
    let heights: Vec<_> = rows.iter().filter(|r| r.1 == N_HEIGHT).collect();
    assert_eq!(heights.len(), 14);
    let scale = number_scale(None);
    for h in &heights {
        assert_eq!(h.2, h.3);
        assert!(h.2.is_some() && !h.4 && !h.5);
    }
    assert!(heights.iter().any(|h| h.2 == quantize_number(7.0, scale)));
}

#[test]
fn a_date_range_is_an_overlap_test() {
    let head = emit("overlap", &base_recs(), None);
    let r = open(&head);
    // A record dated only "0812" matches "March to June 812"; so do the month,
    // the day, the spring and the approximate year.
    assert_eq!(
        ids(&r, between("dated", "0812-03", "0812-06")),
        set(&[YEAR, MONTH, DAY, SEASON, APPROX])
    );
    // "0812-03" does not match "June 812"; nor does the spring (it ends in May).
    assert_eq!(
        ids(&r, within("dated", "0812-06")),
        set(&[YEAR, DAY, APPROX])
    );
    assert_eq!(
        ids(&r, within("dated", "0812-03")),
        set(&[YEAR, MONTH, SEASON, APPROX])
    );
    // "in 812": the value's own bounds, so "from 0812 to 0812" is the whole year.
    assert_eq!(
        ids(&r, within("dated", "0812")),
        set(&[YEAR, MONTH, DAY, SEASON, APPROX])
    );
    assert_eq!(
        ids(&r, between("dated", "0812", "0812")),
        set(&[YEAR, MONTH, DAY, SEASON, APPROX])
    );
    // One day inside the year still finds the year.
    assert_eq!(ids(&r, within("dated", "0812-11-30")), set(&[YEAR, APPROX]));
    // The edges are inclusive: the last day of 811 does not touch 812, the first
    // day of 812 does.
    assert_eq!(ids(&r, within("dated", "0811-12-31")), set(&[]));
    assert_eq!(ids(&r, within("dated", "0812-01-01")), set(&[YEAR, APPROX]));
    assert_eq!(ids(&r, within("dated", "0812-12-31")), set(&[YEAR, APPROX]));
    assert_eq!(ids(&r, within("dated", "0813-01-01")), set(&[]));
    // Year 0 and a year before it.
    assert_eq!(ids(&r, within("dated", "0000")), set(&[ZERO]));
    assert_eq!(ids(&r, between("dated", "-0500", "-0001")), set(&[BCE]));
    // An interval is found anywhere inside it, and not outside. (The value open
    // from 900 on is in every range after 900.)
    assert_eq!(ids(&r, within("dated", "1850")), set(&[INTERVAL, OPEN_END]));
    assert_eq!(
        ids(&r, within("dated", "1855-07-01")),
        set(&[INTERVAL, OPEN_END])
    );
    assert_eq!(
        ids(&r, within("dated", "1860-12-31")),
        set(&[INTERVAL, OPEN_END])
    );
    assert_eq!(ids(&r, within("dated", "1849")), set(&[OPEN_END]));
    assert_eq!(ids(&r, within("dated", "1861")), set(&[OPEN_END]));
    // A qualified month is its month, not its year.
    assert_eq!(ids(&r, within("dated", "2004")), set(&[QMONTH, OPEN_END]));
    assert_eq!(ids(&r, within("dated", "2004-07")), set(&[OPEN_END]));
    // An open start reaches back without limit, and stops at its closed end.
    assert_eq!(ids(&r, within("dated", "-1900")), set(&[OPEN_START]));
    assert_eq!(ids(&r, within("dated", "-1000-12-31")), set(&[OPEN_START]));
    assert_eq!(ids(&r, within("dated", "-0999")), set(&[]));
    // An open end reaches forward without limit, and starts at its closed end.
    assert_eq!(ids(&r, within("dated", "0950")), set(&[OPEN_END]));
    assert_eq!(ids(&r, within("dated", "3000")), set(&[OPEN_END]));
    assert_eq!(ids(&r, within("dated", "0899")), set(&[]));
    assert_eq!(
        ids(&r, between("dated", "-2000", "1000")),
        set(&[YEAR, MONTH, DAY, BCE, ZERO, SEASON, APPROX, OPEN_START, OPEN_END])
    );
    // Open-ended ranges (the MCP server's sentinels).
    let open_hi = Expr::Range {
        path: "dated".into(),
        lo: lower("0812-04"),
        hi: i64::MAX,
    };
    assert_eq!(
        ids(&r, open_hi),
        set(&[YEAR, DAY, SEASON, APPROX, INTERVAL, QMONTH, OPEN_END])
    );
    let open_lo = Expr::Range {
        path: "dated".into(),
        lo: i64::MIN + 1,
        hi: upper("-0001"),
    };
    assert_eq!(ids(&r, open_lo), set(&[BCE, OPEN_START]));
    let everything = Expr::Range {
        path: "dated".into(),
        lo: i64::MIN + 1,
        hi: i64::MAX,
    };
    assert_eq!(ids(&r, everything), set(&INDEXED));
    // The same leaf inside on_tile (tile-correlated with the number).
    let k = |v: f64| quantize_number(v, number_scale(None)).unwrap();
    let on_tile = Expr::OnTile(vec![
        within("dated", "0812-06"),
        Expr::Range {
            path: "height".into(),
            lo: k(3.0),
            hi: k(3.0),
        },
    ]);
    assert_eq!(ids(&r, on_tile), set(&[DAY]));
    let on_tile = Expr::OnTile(vec![
        within("dated", "-1900"),
        Expr::Range {
            path: "height".into(),
            lo: k(11.0),
            hi: k(11.0),
        },
    ]);
    assert_eq!(ids(&r, on_tile), set(&[OPEN_START]));
}

#[test]
fn before_and_after_mean_the_whole_value() {
    let head = emit("sides", &base_recs(), None);
    let r = open(&head);
    // Before June 812: ends before 1 June. March and the spring do; the year 812
    // does not (it runs to December); the day in June does not; an open END never does.
    assert_eq!(
        ids(&r, before("dated", "0812-06")),
        set(&[MONTH, BCE, ZERO, SEASON, OPEN_START])
    );
    // Before 812: nothing dated in 812 at any precision.
    assert_eq!(
        ids(&r, before("dated", "0812")),
        set(&[BCE, ZERO, OPEN_START])
    );
    // After March 812: begins after 31 March. The day in June does; the year
    // (it begins in January), March itself and the spring do not; an open START never does.
    assert_eq!(
        ids(&r, after("dated", "0812-03")),
        set(&[DAY, INTERVAL, QMONTH, OPEN_END])
    );
    assert_eq!(
        ids(&r, after("dated", "-0400")),
        set(&[YEAR, MONTH, DAY, ZERO, SEASON, APPROX, INTERVAL, QMONTH, OPEN_END])
    );
    assert_eq!(
        ids(&r, after("dated", "0812")),
        set(&[INTERVAL, QMONTH, OPEN_END])
    );
    // Strict: a value is neither before nor after itself.
    assert_eq!(
        ids(&r, before("dated", "0812-06-15")),
        set(&[MONTH, BCE, ZERO, SEASON, OPEN_START])
    );
    assert_eq!(
        ids(&r, after("dated", "0812-06-15")),
        set(&[INTERVAL, QMONTH, OPEN_END])
    );
    // An open end is not before even the far future; an open start not after the far past.
    assert!(!ids(&r, before("dated", "9000")).contains(&rid(OPEN_END)));
    assert!(!ids(&r, after("dated", "-9000")).contains(&rid(OPEN_START)));
    // On a number they are plain < and >.
    let k = |v: f64| quantize_number(v, number_scale(None)).unwrap();
    assert_eq!(
        ids(
            &r,
            Expr::Before {
                path: "height".into(),
                key: k(3.0)
            }
        ),
        set(&[YEAR, MONTH])
    );
    assert_eq!(
        ids(
            &r,
            Expr::After {
                path: "height".into(),
                key: k(10.0)
            }
        ),
        set(&[OPEN_START, OPEN_END, SET, LONG_YEAR])
    );
    // Inside on_tile too.
    let on_tile = Expr::OnTile(vec![
        before("dated", "0812-06"),
        Expr::After {
            path: "height".into(),
            key: k(1.0),
        },
    ]);
    assert_eq!(
        ids(&r, on_tile),
        set(&[MONTH, BCE, ZERO, SEASON, OPEN_START])
    );
}

#[test]
fn numbers_keep_exact_range_semantics() {
    let head = emit("numbers", &base_recs(), None);
    let r = open(&head);
    let k = |v: f64| quantize_number(v, number_scale(None)).unwrap();
    let range = |lo: f64, hi: f64| Expr::Range {
        path: "height".into(),
        lo: k(lo),
        hi: k(hi),
    };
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
    assert_eq!(total, 14);
    let counts: Vec<u64> = f.buckets.iter().map(|b| b.count).collect();
    // before 812: BCE, ZERO, OPEN_START (an open start is in the first bucket).
    // First half: YEAR, MONTH, DAY, SEASON, APPROX.
    // Second half and on: YEAR, APPROX, INTERVAL, QMONTH, OPEN_END.
    assert_eq!(counts, vec![3, 5, 5]);
    assert!(matches!(f.buckets[0].key, FacetKey::Range { lo: None, .. }));
    // The counts sum to 13 over 11 records with an indexed value; the facet says why.
    assert_eq!(counts.iter().sum::<u64>(), 13);
    assert_eq!(
        f.missing, 3,
        "the undated record and the two unindexed values"
    );
    assert_eq!(
        f.spans.as_deref(),
        Some("a dated value counts in every bucket it overlaps")
    );
    // Within a base set: only the records that match.
    let (total, f) = facet(Some(within("dated", "0812-06")), halves);
    assert_eq!(total, 3);
    assert_eq!(
        f.buckets.iter().map(|b| b.count).collect::<Vec<_>>(),
        vec![0, 3, 2]
    );
    // A value spanning several whole buckets is in each of them; an open end
    // runs to the last bucket.
    let months = FacetSpec::Ordered {
        field: "dated".into(),
        boundaries: (1..=12).map(|m| lower(&format!("0812-{m:02}"))).collect(),
    };
    let (_, f) = facet(None, months);
    let counts: Vec<u64> = f.buckets.iter().map(|b| b.count).collect();
    //            <812 Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec..
    assert_eq!(counts, vec![3, 2, 2, 4, 3, 3, 3, 2, 2, 2, 2, 2, 5]);
    // An interval is in every bucket it crosses; an open start in every bucket up to its end.
    let (_, f) = facet(
        None,
        FacetSpec::Ordered {
            field: "dated".into(),
            boundaries: vec![
                lower("-1500"),
                lower("-0500"),
                lower("1850"),
                lower("1855"),
                lower("1900"),
            ],
        },
    );
    let counts: Vec<u64> = f.buckets.iter().map(|b| b.count).collect();
    //  (.., -1500): OPEN_START      [-1500, -500): OPEN_START     [-500, 1850): BCE ZERO + five of 812 + OPEN_END
    //  [1850, 1855): INTERVAL OPEN_END   [1855, 1900): INTERVAL OPEN_END   [1900, ..): QMONTH OPEN_END
    assert_eq!(counts, vec![1, 1, 8, 2, 2, 2]);
    // A number facet is a partition, and says nothing about spans.
    let k = |v: f64| quantize_number(v, number_scale(None)).unwrap();
    let (_, f) = facet(
        None,
        FacetSpec::Ordered {
            field: "height".into(),
            boundaries: vec![k(3.0), k(8.0)],
        },
    );
    assert_eq!(
        f.buckets.iter().map(|b| b.count).collect::<Vec<_>>(),
        vec![2, 5, 7]
    );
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
    assert_eq!((dated.values, dated.unindexed), (13, 2));
    assert_eq!(dated.datatype, "edtf");
    assert_eq!(dated.nodegroup_id, NG_EVENT);
    assert_eq!(dated.examples, vec!["Y12000", "[0812,0813]"]);
    // What IS indexed: two approximate values, two with an open end.
    assert_eq!(
        (dated.approximate, dated.uncertain, dated.open_ended),
        (2, 0, 2)
    );
    // The `date` field reads plain dates only.
    let sealed = r.date_coverage_of(N_SEALED).expect("sealed has values");
    assert_eq!((sealed.values, sealed.unindexed), (3, 2));
    assert_eq!(sealed.datatype, "date");
    assert_eq!(sealed.examples, vec!["0700?", "0701~"]);
    assert_eq!(
        (sealed.approximate, sealed.uncertain, sealed.open_ended),
        (0, 0, 0)
    );
    // A number field is not a dated field.
    assert!(r.date_coverage_of(N_HEIGHT).is_none());
    // Which records carry a qualified value.
    let all: Vec<String> = (1..=14).map(rid).collect();
    let marks = r.date_qualifiers(N_DATED, &all).unwrap();
    assert_eq!(marks.len(), 2);
    assert_eq!(marks[&rid(APPROX)], (true, false));
    assert_eq!(marks[&rid(QMONTH)], (true, false));
    assert!(r.date_qualifiers(N_SEALED, &all).unwrap().is_empty());
    // The examples are capped, the smallest kept, whatever the ingest order.
    let many: Vec<Rec> = [
        "{0809}", "{0801}", "{0807}", "{0803}", "{0805}", "{0802}", "{0808}", "{0804}",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, d)| Rec {
        i: i + 1,
        dated: Some(d),
        height: 1.0,
        sealed: None,
    })
    .collect();
    let capped = open(&emit("coverage-cap", &many, None));
    let c = capped.date_coverage_of(N_DATED).unwrap();
    assert_eq!((c.values, c.unindexed), (8, 8));
    assert_eq!(
        c.examples,
        vec!["{0801}", "{0802}", "{0803}", "{0804}", "{0805}"]
    );
    // A head whose dates are all readable says so with a zero, not by absence.
    let clean = open(&emit(
        "coverage-clean",
        &[
            Rec {
                i: 1,
                dated: Some("0812?"),
                height: 1.0,
                sealed: None,
            },
            Rec {
                i: 2,
                dated: Some("0812%"),
                height: 1.0,
                sealed: None,
            },
        ],
        None,
    ));
    let c = clean.date_coverage_of(N_DATED).unwrap();
    assert_eq!((c.values, c.unindexed, c.examples.len()), (2, 0, 0));
    assert_eq!((c.approximate, c.uncertain, c.open_ended), (1, 2, 0));
    let marks = clean.date_qualifiers(N_DATED, &[rid(1), rid(2)]).unwrap();
    assert_eq!(
        (marks[&rid(1)], marks[&rid(2)]),
        ((false, true), (true, true))
    );
}

#[test]
fn a_tier_excluded_field_or_record_contributes_no_count_and_no_example() {
    let tier = ros_madair_emit::TierFilter {
        name: "public".into(),
        exclude_nodegroups: HashSet::from([NG_SEALED.to_string()]),
        exclude_models: HashSet::new(),
        // The row cut drops the record with the long year and the one with "0812~".
        include_resources: Some(
            (1..=14)
                .filter(|i| *i != LONG_YEAR && *i != APPROX)
                .map(rid)
                .collect(),
        ),
    };
    let head = emit("tier", &base_recs(), Some(tier));
    let text = std::fs::read_to_string(head.join("manifest.json")).unwrap();
    // Nothing of the withheld field: not its node, not a value of it.
    for withheld in [N_SEALED, "0700?", "0701~", "0700"] {
        assert!(
            !text.contains(withheld),
            "the manifest must not carry {withheld}"
        );
    }
    // Nothing of the withheld records either.
    assert!(
        !text.contains("Y12000"),
        "the manifest must not carry a withheld record's value"
    );
    let r = open(&head);
    assert!(r.date_coverage_of(N_SEALED).is_none());
    let dated = r.date_coverage_of(N_DATED).unwrap();
    assert_eq!((dated.values, dated.unindexed), (11, 1));
    assert_eq!(dated.examples, vec!["[0812,0813]"]);
    assert_eq!(
        dated.approximate, 1,
        "the withheld approximate year is not counted"
    );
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
    assert_eq!(
        (dated.values, dated.unindexed, dated.approximate),
        (13 + 11, 2 + 1, 2 + 1)
    );
    assert_eq!(dated.examples, vec!["Y12000", "[0812,0813]"]);
}

#[test]
fn an_overlay_that_changes_a_date_shadows_both_bounds() {
    let base = emit("layer-base", &base_recs(), None);
    // The overlay re-emits four records: the year moves to 900, the month
    // becomes a form that cannot be read, the day loses its date, and the
    // open-ended value is closed.
    let overlay = emit(
        "layer-over",
        &[
            Rec {
                i: YEAR,
                dated: Some("0900"),
                height: 1.0,
                sealed: None,
            },
            Rec {
                i: MONTH,
                dated: Some("[0812]"),
                height: 2.0,
                sealed: None,
            },
            Rec {
                i: DAY,
                dated: None,
                height: 3.0,
                sealed: None,
            },
            Rec {
                i: OPEN_END,
                dated: Some("0900/0910"),
                height: 12.0,
                sealed: None,
            },
        ],
        None,
    );
    let r = DuckReader::open_layers(&[base.as_path(), overlay.as_path()]).unwrap();
    // Neither bound of the base's "0812" is left: no day of 812 finds it.
    assert_eq!(ids(&r, within("dated", "0812")), set(&[SEASON, APPROX]));
    assert_eq!(ids(&r, within("dated", "0812-01-01")), set(&[APPROX]));
    assert_eq!(ids(&r, within("dated", "0812-12-31")), set(&[APPROX]));
    assert_eq!(ids(&r, within("dated", "0900")), set(&[YEAR, OPEN_END]));
    assert_eq!(
        ids(&r, within("dated", "0900-12-31")),
        set(&[YEAR, OPEN_END])
    );
    // The base's NULL upper bound is shadowed by the overlay's closed one.
    assert_eq!(ids(&r, within("dated", "1000")), set(&[]));
    assert_eq!(ids(&r, within("dated", "0910")), set(&[OPEN_END]));
    assert_eq!(ids(&open(&base), within("dated", "1000")), set(&[OPEN_END]));
    // Before / after read the overlay's bounds, upper and lower.
    assert_eq!(
        ids(&r, after("dated", "0812")),
        set(&[YEAR, INTERVAL, QMONTH, OPEN_END])
    );
    assert_eq!(
        ids(&r, before("dated", "0900")),
        set(&[BCE, ZERO, SEASON, APPROX, OPEN_START])
    );
    assert_eq!(
        ids(&r, before("dated", "0901")),
        set(&[YEAR, BCE, ZERO, SEASON, APPROX, OPEN_START])
    );
    assert_eq!(
        ids(&r, before("dated", "0911")),
        set(&[YEAR, BCE, ZERO, SEASON, APPROX, OPEN_START, OPEN_END])
    );
    // The facet too.
    let g = graph();
    let res = r
        .facet_counts(
            &q(None),
            &g,
            &default_registry(),
            &[FacetSpec::Ordered {
                field: "dated".into(),
                boundaries: vec![
                    lower("0812"),
                    lower("0813"),
                    lower("0900"),
                    lower("0900-07"),
                    lower("0901"),
                    lower("0911"),
                ],
            }],
        )
        .unwrap();
    let counts: Vec<u64> = res.facets[0].buckets.iter().map(|b| b.count).collect();
    //  <812: BCE ZERO OPEN_START   812: SEASON APPROX   813..899: none   900 H1: YEAR OPEN_END
    //  900 H2: YEAR OPEN_END   901..910: OPEN_END   911..: INTERVAL QMONTH
    assert_eq!(counts, vec![3, 2, 0, 2, 2, 1, 2]);
    // The base alone still answers as before.
    assert_eq!(
        ids(&open(&base), within("dated", "0812")),
        set(&[YEAR, MONTH, DAY, SEASON, APPROX])
    );
}

#[test]
fn an_offline_slice_carries_the_bounds() {
    use ros_madair_duck::{export_offline_layers, LayerSpec};
    let head = emit("slice", &base_recs(), None);
    let out = scratch("slice-out");
    let summary = export_offline_layers(
        &[LayerSpec::Local(head.clone())],
        [0.0, 0.0, 1.0, 1.0],
        100,
        0,
        &out,
    )
    .expect("export");
    assert!(summary.seed >= 14, "every record is in the region");
    let slice = DuckReader::open_layers(&[out.as_path()]).expect("open the slice");
    assert_eq!(
        ids(&slice, between("dated", "0812-03", "0812-06")),
        set(&[YEAR, MONTH, DAY, SEASON, APPROX])
    );
    assert_eq!(
        ids(&slice, before("dated", "0812-06")),
        set(&[MONTH, BCE, ZERO, SEASON, OPEN_START])
    );
    assert_eq!(
        ids(&slice, after("dated", "0812-03")),
        set(&[DAY, INTERVAL, QMONTH, OPEN_END])
    );
    assert_eq!(ids(&slice, within("dated", "-1900")), set(&[OPEN_START]));
    // The slice reports its source's coverage.
    let dated = slice.date_coverage_of(N_DATED).unwrap();
    assert_eq!((dated.values, dated.unindexed), (13, 2));
    // Column for column the same store, NULLs and flags included.
    let layer = &summary.layer_dirs[0];
    assert_eq!(ordered_rows(layer), ordered_rows(&head));
}

/// Open ends across row groups. A node's open rows sort after its closed ones,
/// so an open-START row sits in the node's LAST row group, whose `q_lo` min/max
/// describe late dates only: a min/max test for an early range would skip that
/// row group. The compiler fetches open-bound rows by their own branch, found
/// by `open_ends > 0`. 20,000 values is three row groups of 8192.
#[test]
fn an_open_bound_is_not_pruned_away_by_the_row_group_statistics() {
    let n = 20_000usize;
    let year4 = |y: i64| format!("{}{:04}", if y < 0 { "-" } else { "" }, y.abs());
    let mut values: Vec<String> = (0..n)
        .map(|i| year4(-2000 + (i as i64 * 3000) / n as i64))
        .collect();
    // A handful of open values, scattered through the ingest order.
    for (i, v) in [
        (17, "../-1950"),
        (5_003, "0990/.."),
        (9_999, "../0500"),
        (15_000, "0100/.."),
        (19_998, "../-1999"),
    ] {
        values[i] = v.to_string();
    }
    let leaked: Vec<&'static str> = values
        .iter()
        .map(|v| &*Box::leak(v.clone().into_boxed_str()))
        .collect();
    let recs: Vec<Rec> = leaked
        .iter()
        .enumerate()
        .map(|(i, v)| Rec {
            i: i + 1,
            dated: Some(v),
            height: 0.0,
            sealed: None,
        })
        .collect();
    let head = emit("open-rowgroups", &recs, None);
    // The layout this test is about: several row groups, the NULL lower bounds
    // all in the last one, which otherwise holds the latest dates.
    let con = duckdb::Connection::open_in_memory().unwrap();
    let file = head.join(format!("ordered_{GRAPH}.parquet"));
    let groups: Vec<(i64, i64, Option<i64>)> = con
        .prepare(&format!(
            "SELECT row_group_id, stats_null_count, CAST(stats_min AS BIGINT) FROM parquet_metadata('{}') \
             WHERE path_in_schema = 'q_lo' ORDER BY 1",
            file.display()
        ))
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    // (the `height` node's rows share the file; the dated node's row groups come first or last,
    // either way there is more than one with dated rows and exactly one holding the NULLs)
    assert!(groups.len() >= 3, "{groups:?}");
    let with_nulls: Vec<_> = groups.iter().filter(|g| g.1 > 0).collect();
    assert_eq!(with_nulls.len(), 1, "{groups:?}");
    assert_eq!(with_nulls[0].1, 3, "three open starts");
    // ...and `open_ends` is what finds that row group: its maximum is above 0 there only.
    let open_groups: Vec<i64> = con
        .prepare(&format!(
            "SELECT row_group_id FROM parquet_metadata('{}') \
             WHERE path_in_schema = 'open_ends' AND CAST(stats_max AS INTEGER) > 0 ORDER BY 1",
            file.display()
        ))
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(open_groups, vec![with_nulls[0].0], "{groups:?}");
    assert!(
        with_nulls[0].2.unwrap() > lower("-1900"),
        "the row group holding the open starts has a q_lo minimum after the range queried below: {groups:?}"
    );

    let r = open(&head);
    let bounds: Vec<(Option<i64>, Option<i64>)> = values
        .iter()
        .map(|v| {
            let b = date_bounds("edtf", v).unwrap();
            (b.lower, b.upper)
        })
        .collect();
    let brute = |lo: i64, hi: i64| -> BTreeSet<String> {
        bounds
            .iter()
            .enumerate()
            .filter(|(_, (l, h))| l.is_none_or(|l| l <= hi) && h.is_none_or(|h| h >= lo))
            .map(|(i, _)| rid(i + 1))
            .collect()
    };
    for (a, b) in [
        ("-1999", "-1999"),
        ("-1960", "-1955"),
        ("-1900", "-1900"),
        ("0000", "0010"),
        ("0499", "0501"),
        ("0995", "0999"),
        ("-2000", "1000"),
    ] {
        let got = ids(&r, between("dated", a, b));
        assert_eq!(got, brute(lower(a), upper(b)), "{a}..{b}");
    }
    // The open starts are found by a range far before the row group they sit in...
    let early = ids(&r, within("dated", "-1999"));
    for i in [17, 9_999, 19_998] {
        assert!(
            early.contains(&rid(i + 1)),
            "open start {} matches -1999",
            values[i]
        );
    }
    // ...and the open ends by a range far after theirs.
    let late = ids(&r, within("dated", "0999"));
    for i in [5_003, 15_000] {
        assert!(
            late.contains(&rid(i + 1)),
            "open end {} matches 0999",
            values[i]
        );
    }
    assert!(!late.contains(&rid(17 + 1)));
    // Before / after never match across an open side.
    let b = ids(&r, before("dated", "1000"));
    assert!(
        b.contains(&rid(17 + 1)) && !b.contains(&rid(5_003 + 1)) && !b.contains(&rid(15_000 + 1))
    );
    let a = ids(&r, after("dated", "-2000"));
    assert!(
        a.contains(&rid(5_003 + 1)) && !a.contains(&rid(17 + 1)) && !a.contains(&rid(9_999 + 1))
    );
}

/// A sparse sample of the consumer's range (-2000 to 1000), in every kind of
/// form, through emit and back out of a head: each value is found by its own
/// bounds, and every answer equals a brute-force test over the same bounds.
#[test]
fn years_minus_2000_to_1000_round_trip_through_a_head() {
    let years: [i64; 19] = [
        -2000, -1601, -1600, -1188, -401, -400, -188, -101, -100, -5, -4, -1, 0, 1, 4, 100, 400,
        812, 1000,
    ];
    let year4 = |y: i64| format!("{}{:04}", if y < 0 { "-" } else { "" }, y.abs());
    let leap = |y: i64| y.rem_euclid(4) == 0 && (y.rem_euclid(100) != 0 || y.rem_euclid(400) == 0);
    let mut values: Vec<String> = Vec::new();
    for y in years {
        let ys = year4(y);
        let feb_last = if leap(y) { 29 } else { 28 };
        values.extend([
            ys.clone(),
            format!("{ys}-02"),
            format!("{ys}-02-{feb_last}"),
            format!("{ys}-24"),                  // winter, into the next February
            format!("{ys}~"),                    // approximate
            format!("{ys}-06?"),                 // an uncertain month
            format!("{ys}-XX"),                  // unspecified month
            format!("{}X", &ys[..ys.len() - 1]), // the decade
            format!("{ys}/{}", year4(y + 7)),
            format!("{ys}-11/{}", year4(y + 1)),
            format!("../{ys}"),
            format!("{ys}/.."),
        ]);
    }
    let leaked: Vec<&'static str> = values
        .iter()
        .map(|v| &*Box::leak(v.clone().into_boxed_str()))
        .collect();
    let recs: Vec<Rec> = leaked
        .iter()
        .enumerate()
        .map(|(i, v)| Rec {
            i: i + 1,
            dated: Some(v),
            height: 0.0,
            sealed: None,
        })
        .collect();
    let head = emit("matrix", &recs, None);
    let r = open(&head);
    let total = values.len() as u64;
    let c = r.date_coverage_of(N_DATED).unwrap();
    assert_eq!((c.values, c.unindexed), (total, 0));
    assert_eq!((c.approximate, c.uncertain, c.open_ended), (19, 19, 38));

    // What the head stored is what the function says.
    let stored = ordered_rows(&head);
    let bounds: Vec<(Option<i64>, Option<i64>)> = values
        .iter()
        .map(|v| {
            let b = date_bounds("edtf", v).unwrap();
            (b.lower, b.upper)
        })
        .collect();
    for (i, v) in values.iter().enumerate() {
        let row = stored
            .iter()
            .find(|row| row.0 == rid(i + 1) && row.1 == N_DATED)
            .unwrap();
        assert_eq!((row.2, row.3), bounds[i], "{v}");
        assert_eq!((row.4, row.5), (v.contains('~'), v.contains('?')), "{v}");
        if let (Some(lo), Some(hi)) = bounds[i] {
            assert!(hi >= lo, "{v}");
        }
    }
    for w in years.windows(2) {
        assert!(
            lower(&year4(w[0])) < lower(&year4(w[1])),
            "{} < {}",
            w[0],
            w[1]
        );
        assert!(
            upper(&year4(w[0])) < lower(&year4(w[1])),
            "{} ends before {}",
            w[0],
            w[1]
        );
    }

    let brute = |f: &dyn Fn(Option<i64>, Option<i64>) -> bool| -> BTreeSet<String> {
        bounds
            .iter()
            .enumerate()
            .filter(|(_, (lo, hi))| f(*lo, *hi))
            .map(|(i, _)| rid(i + 1))
            .collect()
    };
    for (i, v) in values.iter().enumerate() {
        // The value as a query: an open end of it is an open end of the range.
        let (lo, hi) = (
            bounds[i].0.unwrap_or(i64::MIN + 1),
            bounds[i].1.unwrap_or(i64::MAX),
        );
        let got = ids(
            &r,
            Expr::Range {
                path: "dated".into(),
                lo,
                hi,
            },
        );
        assert!(got.contains(&rid(i + 1)), "{v} is found by its own bounds");
        assert_eq!(
            got,
            brute(&|l, h| l.is_none_or(|l| l <= hi) && h.is_none_or(|h| h >= lo)),
            "in {v}"
        );
        assert_eq!(
            ids(
                &r,
                Expr::Before {
                    path: "dated".into(),
                    key: lo
                }
            ),
            brute(&|_, h| h.is_some_and(|h| h < lo)),
            "before {v}"
        );
        assert_eq!(
            ids(
                &r,
                Expr::After {
                    path: "dated".into(),
                    key: hi
                }
            ),
            brute(&|l, _| l.is_some_and(|l| l > hi)),
            "after {v}"
        );
        // The day before it starts and the day after it ends do not reach it.
        for edge in [bounds[i].0.map(|l| l - 1), bounds[i].1.map(|h| h + 1)]
            .into_iter()
            .flatten()
        {
            let got = ids(
                &r,
                Expr::Range {
                    path: "dated".into(),
                    lo: edge,
                    hi: edge,
                },
            );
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
    let err = DuckReader::open_layers(&[head.as_path()])
        .err()
        .expect("refused")
        .to_string();
    assert!(
        err.contains("snapshot FORMAT_VERSION 7 is not supported by this reader (expected 8); re-emit the snapshot"),
        "{err}"
    );
}
