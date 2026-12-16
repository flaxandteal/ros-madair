// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Faceted counts** (`DuckReader::facet_counts*`): how a query's matching
//! resources break down by a concept field, an ordered field, a link field, or
//! by model.
//!
//! Every expectation is computed in Rust from the fixture table below (the data
//! as written, with an overlay applied field by field), never from the stores
//! the facet SQL reads. The ids a query matches come from `resolve_ids`.
//!
//! The corpus is emitted by the real emitter: Sites (period / built / height /
//! parish / secret), Wrecks (era) and Parishes (sites), with a hand-written
//! concept catalog:
//!
//! ```text
//! medieval [0,2] -> early [1,1], late [2,2]
//! post     [3,3]
//! prehist  [4,5] -> bronze [5,5]
//! ```

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use alizarin_core::graph::StaticGraph;
use ros_madair_compile::quantize_ordered;
use ros_madair_duck::{DuckReader, OntologyExpansion};
use ros_madair_handlers::{default_registry, quantize_number};
use ros_madair_query::{
    by_class, by_property, ConceptOp, Expr, FacetKey, FacetResult, FacetResults, FacetSpec,
    FieldRef, Measure, ModelRef, Query,
};
use serde_json::{json, Value};

use crate::trust_fixture;

const P_TYPE: &str = "http://example.org/onto#has_type";
const P_WITHIN: &str = "http://example.org/onto#falls_within";
const P_CONTAINS: &str = "http://example.org/onto#contains";
const E_SITE: &str = "http://example.org/onto#Site";

const G_SITE: &str = "a1000000-0000-4000-8000-0000000000a0";
const G_WRECK: &str = "a2000000-0000-4000-8000-0000000000a0";
const G_PARISH: &str = "a3000000-0000-4000-8000-0000000000a0";

// Field numbers (each field is its own nodegroup). 0 is every model's label.
const PERIOD: u8 = 1; // Site.period / Wreck.era — reference, P_TYPE
const BUILT: u8 = 2; // Site.built — date
const HEIGHT: u8 = 3; // Site.height — number
const PARISH: u8 = 4; // Site.parish — link to Parish, P_WITHIN
const SECRET: u8 = 5; // Site.secret — reference; the nodegroup a tier cuts
const DATED: u8 = 6; // Site.dated — edtf: years, intervals, open ends (format 8)
const PLACE: u8 = 7; // Site.place — geometry; only the slice test's head sets it
const SITES: u8 = 1; // Parish.sites — link to Site, P_CONTAINS

const MED: &str = "c0000000-0000-4000-8000-000000000001";
const EARLY: &str = "c0000000-0000-4000-8000-000000000002";
const LATE: &str = "c0000000-0000-4000-8000-000000000003";
const POST: &str = "c0000000-0000-4000-8000-000000000004";
const PREHIST: &str = "c0000000-0000-4000-8000-000000000005";
const BRONZE: &str = "c0000000-0000-4000-8000-000000000006";
/// A value the catalog does not list.
const ODD: &str = "c0000000-0000-4000-8000-0000000000ff";
const HUSH: &str = "c0000000-0000-4000-8000-0000000000ee";

/// (concept, dfs_enter, dfs_leave, label, parent).
const CATALOG: [(&str, i64, i64, &str, Option<&str>); 6] = [
    (MED, 0, 2, "Medieval", None),
    (EARLY, 1, 1, "Early medieval", Some(MED)),
    (LATE, 2, 2, "Late medieval", Some(MED)),
    (POST, 3, 3, "Post-medieval", None),
    (PREHIST, 4, 5, "Prehistoric", None),
    (BRONZE, 5, 5, "Bronze Age", Some(PREHIST)),
];

fn site(n: u8) -> String {
    format!("51000000-0000-4000-8000-0000000000{n:02}")
}
fn wreck(n: u8) -> String {
    format!("52000000-0000-4000-8000-0000000000{n:02}")
}
fn parish(n: u8) -> String {
    format!("53000000-0000-4000-8000-0000000000{n:02}")
}

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-facet-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ng(graph: &str, n: u8) -> String {
    format!("{}{n}00000-0000-4000-8000-00000000000a", &graph[..2])
}
fn nid(graph: &str, n: u8) -> String {
    format!("{}{n}00000-0000-4000-8000-00000000000b", &graph[..2])
}

/// A model: a root of `classes`, a `label` string (field 0) and
/// `(alias, datatype, parentproperty)` as fields 1.., each its own
/// cardinality-n nodegroup.
fn model(
    graph: &str,
    name: &str,
    classes: &[&str],
    fields: &[(&str, &str, Option<&str>)],
) -> Value {
    let root_id = format!("{}f00000-0000-4000-8000-0000000000a1", &graph[..2]);
    let root = json!({"nodeid": root_id, "name": name, "alias": name.to_lowercase(),
                      "datatype": "semantic", "graph_id": graph, "istopnode": true,
                      "ontologyclass": classes});
    let node = |id: String,
                group: String,
                alias: &str,
                dt: &str,
                collector: bool,
                prop: Option<&str>| {
        json!({"nodeid": id, "nodegroup_id": group, "name": alias, "alias": alias, "datatype": dt,
               "graph_id": graph, "istopnode": false, "is_collector": collector,
               "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0,
               "parentproperty": prop})
    };
    let (mut nodes, mut nodegroups, mut edges) = (vec![root], vec![], vec![]);
    let mut field = |n: u8, alias: &str, dt: &str, prop: Option<&str>| {
        nodes.push(node(
            ng(graph, n),
            ng(graph, n),
            &format!("{alias}_group"),
            "semantic",
            true,
            None,
        ));
        nodes.push(node(nid(graph, n), ng(graph, n), alias, dt, false, prop));
        nodegroups.push(json!({"nodegroupid": ng(graph, n), "cardinality": "n",
                               "parentnodegroup_id": null}));
        edges.push(
            json!({"edgeid": format!("{alias}-e1"), "domainnode_id": root_id,
                          "rangenode_id": ng(graph, n), "graph_id": graph}),
        );
        edges.push(
            json!({"edgeid": format!("{alias}-e2"), "domainnode_id": ng(graph, n),
                          "rangenode_id": nid(graph, n), "graph_id": graph}),
        );
    };
    field(0, "label", "string", None);
    for (i, (alias, dt, prop)) in fields.iter().enumerate() {
        field(i as u8 + 1, alias, dt, *prop);
    }
    json!({"graph": [{"graphid": graph, "name": name, "root": nodes[0].clone(),
                      "nodes": nodes, "nodegroups": nodegroups, "edges": edges}]})
}

fn graph_docs() -> Vec<(&'static str, Value)> {
    vec![
        (
            G_SITE,
            model(
                G_SITE,
                "Site",
                &[E_SITE],
                &[
                    ("period", "reference", Some(P_TYPE)),
                    ("built", "date", None),
                    ("height", "number", None),
                    ("parish", "resource-instance-list", Some(P_WITHIN)),
                    ("secret", "reference", None),
                    ("dated", "edtf", None),
                    ("place", "geojson-feature-collection", None),
                ],
            ),
        ),
        (
            G_WRECK,
            model(
                G_WRECK,
                "Wreck",
                &[E_SITE],
                &[("era", "reference", Some(P_TYPE))],
            ),
        ),
        (
            G_PARISH,
            model(
                G_PARISH,
                "Parish",
                &[],
                &[("sites", "resource-instance-list", Some(P_CONTAINS))],
            ),
        ),
    ]
}

struct Models {
    all: Vec<StaticGraph>,
}
impl Models {
    fn load() -> Self {
        Models {
            all: graph_docs()
                .into_iter()
                .map(|(_, v)| {
                    let mut g: StaticGraph = serde_json::from_value(v["graph"][0].clone()).unwrap();
                    g.build_indices();
                    g
                })
                .collect(),
        }
    }
    fn around(&self, scope: &str) -> (&StaticGraph, Vec<&StaticGraph>) {
        (
            self.all.iter().find(|g| g.graphid == scope).unwrap(),
            self.all.iter().filter(|g| g.graphid != scope).collect(),
        )
    }
}

// ---------------------------------------------------------------------------
// The fixture table: what is written, and the oracle read back from it
// ---------------------------------------------------------------------------

/// One resource as written to a layer: per field, the value of each of its tiles.
/// A field absent from `fields` has NO tile in that layer (in an overlay: the
/// base's tiles for it stay). A field present with an empty/null value is a tile
/// whose value was cleared.
#[derive(Clone, Debug)]
struct Rec {
    graph: &'static str,
    id: String,
    fields: BTreeMap<u8, Vec<Value>>,
}

fn rec(graph: &'static str, id: String, fields: &[(u8, Vec<Value>)]) -> Rec {
    Rec {
        graph,
        id,
        fields: fields.iter().cloned().collect(),
    }
}
fn refs(ids: &[&str]) -> Value {
    json!(ids)
}
fn links(ids: &[String]) -> Value {
    Value::Array(ids.iter().map(|t| json!({"resourceId": t})).collect())
}

/// The base layer.
///
/// | site | period (tiles)        | built        | height | parish     | dated (edtf, as written) |
/// |------|-----------------------|--------------|--------|------------|--------------------------|
/// | 1    | [early]               | 1100         | 3.5    | 1          | `1100` (the whole year)  |
/// | 2    | [early, late]         | 1450         | 10     | 1          | `1450/1510`              |
/// | 3    | [late], [post]        | 1480, 1700   |        | 1 and 2    | `../1200`, `1700-21`     |
/// | 4    | [post]                | 1750         | 12.25  | 2          | `1750~`                  |
/// | 5    | [medieval]            |              |        | (parish 2 `sites` -> 5) |             |
/// | 6    |                       | 1990         | 99     | 3          | `1990/..`                |
/// | 7    | [bronze]              | 800 BCE      |        |            | `[1100,1200]` (not read) |
/// | 8    | [odd], [odd]          |              |        |            |                          |
///
/// `built` holds full days (points); `dated` is there for values that SPAN
/// ordered-facet buckets.
fn base_recs() -> Vec<Rec> {
    vec![
        rec(
            G_SITE,
            site(1),
            &[
                (PERIOD, vec![refs(&[EARLY])]),
                (BUILT, vec![json!("1100-05-01")]),
                (HEIGHT, vec![json!(3.5)]),
                (PARISH, vec![links(&[parish(1)])]),
                (SECRET, vec![refs(&[HUSH])]),
                (DATED, vec![json!("1100")]),
            ],
        ),
        rec(
            G_SITE,
            site(2),
            &[
                (PERIOD, vec![refs(&[EARLY, LATE])]),
                (BUILT, vec![json!("1450-01-01")]),
                (HEIGHT, vec![json!(10.0)]),
                (PARISH, vec![links(&[parish(1)])]),
                (DATED, vec![json!("1450/1510")]),
            ],
        ),
        rec(
            G_SITE,
            site(3),
            &[
                (PERIOD, vec![refs(&[LATE]), refs(&[POST])]),
                (BUILT, vec![json!("1480-06-01"), json!("1700-01-01")]),
                (PARISH, vec![links(&[parish(1), parish(2)])]),
                (DATED, vec![json!("../1200"), json!("1700-21")]),
            ],
        ),
        rec(
            G_SITE,
            site(4),
            &[
                (PERIOD, vec![refs(&[POST])]),
                (BUILT, vec![json!("1750-03-03")]),
                (HEIGHT, vec![json!(12.25)]),
                (PARISH, vec![links(&[parish(2)])]),
                (DATED, vec![json!("1750~")]),
            ],
        ),
        rec(G_SITE, site(5), &[(PERIOD, vec![refs(&[MED])])]),
        rec(
            G_SITE,
            site(6),
            &[
                (BUILT, vec![json!("1990-01-01")]),
                (HEIGHT, vec![json!(99.0)]),
                (PARISH, vec![links(&[parish(3)])]),
                (DATED, vec![json!("1990/..")]),
            ],
        ),
        rec(
            G_SITE,
            site(7),
            &[
                (PERIOD, vec![refs(&[BRONZE])]),
                (BUILT, vec![json!("-0800-01-01")]),
                (DATED, vec![json!("[1100,1200]")]),
            ],
        ),
        rec(
            G_SITE,
            site(8),
            &[(PERIOD, vec![refs(&[ODD]), refs(&[ODD])])],
        ),
        rec(G_WRECK, wreck(1), &[(PERIOD, vec![refs(&[POST])])]),
        rec(G_WRECK, wreck(2), &[(PERIOD, vec![refs(&[EARLY])])]),
        rec(G_WRECK, wreck(3), &[]),
        rec(G_PARISH, parish(1), &[]),
        rec(G_PARISH, parish(2), &[(SITES, vec![links(&[site(5)])])]),
        rec(G_PARISH, parish(3), &[]),
    ]
}

/// The composed state of a layer stack, by the reader's rule: the topmost layer
/// that carries a (resource, field) replaces that field's tiles.
fn compose(layers: &[&[Rec]]) -> HashMap<String, Rec> {
    let mut out: HashMap<String, Rec> = HashMap::new();
    for layer in layers {
        for r in layer.iter() {
            let slot = out
                .entry(r.id.clone())
                .or_insert_with(|| rec(r.graph, r.id.clone(), &[]));
            for (field, tiles) in &r.fields {
                slot.fields.insert(*field, tiles.clone());
            }
        }
    }
    out
}

type Keys = BTreeSet<String>;

/// The concept / link-target ids a resource's `field` holds, over all its tiles.
fn id_values(state: &HashMap<String, Rec>, id: &str, field: u8) -> Keys {
    let mut out = Keys::new();
    for tile in state
        .get(id)
        .and_then(|r| r.fields.get(&field))
        .into_iter()
        .flatten()
    {
        for v in tile.as_array().into_iter().flatten() {
            match v {
                Value::String(s) => out.insert(s.clone()),
                other => out.insert(other["resourceId"].as_str().unwrap().to_string()),
            };
        }
    }
    out
}

/// The quantized keys of a resource's ordered `field`, quantized HERE with the
/// handlers' functions (dates: days from 1970; numbers: fixed-point, 6 places).
fn ordered_values(state: &HashMap<String, Rec>, id: &str, field: u8) -> Vec<i64> {
    state
        .get(id)
        .and_then(|r| r.fields.get(&field))
        .into_iter()
        .flatten()
        .filter_map(|tile| match tile {
            Value::String(s) => alizarin_core::quantize::quantize_date(s),
            Value::Number(n) => quantize_number(n.as_f64().unwrap(), 6),
            _ => None,
        })
        .collect()
}

/// `concept` and every ancestor of it in [`CATALOG`] (by parent pointer).
fn with_ancestors(concept: &str) -> Keys {
    let mut out = Keys::from([concept.to_string()]);
    let mut at = concept;
    while let Some(parent) = CATALOG.iter().find(|c| c.0 == at).and_then(|c| c.4) {
        out.insert(parent.to_string());
        at = parent;
    }
    out
}

/// What a facet over `ids` must return, given each resource's bucket keys:
/// `(buckets sorted count-desc/key-asc and cut at limit, bucket_count, missing)`.
fn expected(
    ids: &[String],
    keys_of: impl Fn(&str) -> Keys,
    keep: impl Fn(&str) -> bool,
    limit: Option<usize>,
) -> (Vec<(String, u64)>, u64, u64) {
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut missing = 0;
    for id in ids {
        let keys = keys_of(id);
        if keys.is_empty() {
            missing += 1;
        }
        for k in keys.into_iter().filter(|k| keep(k)) {
            *counts.entry(k).or_default() += 1;
        }
    }
    let mut buckets: Vec<(String, u64)> = counts.into_iter().collect();
    buckets.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let n = buckets.len() as u64;
    buckets.truncate(limit.unwrap_or(usize::MAX));
    (buckets, n, missing)
}

/// A facet result in the same shape as [`expected`].
fn got(r: &FacetResult) -> (Vec<(String, u64)>, u64, u64) {
    let buckets = r
        .buckets
        .iter()
        .map(|b| {
            let key = match &b.key {
                FacetKey::Concept(k) | FacetKey::Resource(k) | FacetKey::Model(k) => k.clone(),
                FacetKey::Range { .. } => panic!("range bucket in a keyed facet"),
            };
            (key, b.count)
        })
        .collect();
    (buckets, r.bucket_count, r.missing)
}

// ---------------------------------------------------------------------------
// Emitting heads
// ---------------------------------------------------------------------------

fn resource_json(r: &Rec) -> Value {
    let tile = |field: u8, i: usize, value: Value| {
        json!({
            "tileid": format!("{field}{i}{}", &r.id[2..]), "nodegroup_id": ng(r.graph, field),
            "parenttile_id": null, "resourceinstance_id": r.id, "sortorder": i,
            "provisionaledits": null, "data": {nid(r.graph, field): value}})
    };
    let mut tiles = vec![tile(
        0,
        0,
        json!({"en": {"value": r.id, "direction": "ltr"}}),
    )];
    for (field, values) in &r.fields {
        for (i, v) in values.iter().enumerate() {
            tiles.push(tile(*field, i, v.clone()));
        }
    }
    json!({"resourceinstance": {"resourceinstanceid": r.id, "graph_id": r.graph, "name": r.id,
            "legacyid": null,
            "descriptors": {"en": {"name": r.id, "description": "", "map_popup": ""}}},
           "tiles": tiles})
}

/// Emit `recs` as a head with the real emitter. With `catalog`, the hand-written
/// concept catalog is added beside it (the head is unsigned, so a file its
/// manifest does not list is tolerated by the open gate).
fn emit(
    tag: &str,
    recs: &[Rec],
    tier: Option<ros_madair_emit::TierFilter>,
    catalog: bool,
) -> PathBuf {
    emit_with(tag, recs, tier, catalog, &[])
}

/// [`emit`], plus `extra_sites`: Site resources written as given (so one can
/// have no tiles at all, which a [`Rec`] cannot say).
fn emit_with(
    tag: &str,
    recs: &[Rec],
    tier: Option<ros_madair_emit::TierFilter>,
    catalog: bool,
    extra_sites: &[Value],
) -> PathBuf {
    let dir = scratch(&format!("{tag}-in"));
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    for (g, v) in graph_docs() {
        std::fs::write(
            dir.join("graphs").join(format!("{g}.json")),
            serde_json::to_vec(&v).unwrap(),
        )
        .unwrap();
    }
    for (slug, graph) in [("site", G_SITE), ("wreck", G_WRECK), ("parish", G_PARISH)] {
        let mut rs: Vec<Value> = recs
            .iter()
            .filter(|r| r.graph == graph)
            .map(resource_json)
            .collect();
        if graph == G_SITE {
            rs.extend(extra_sites.iter().cloned());
        }
        if rs.is_empty() {
            continue;
        }
        let rdir = dir.join("resources").join(slug);
        std::fs::create_dir_all(&rdir).unwrap();
        std::fs::write(
            rdir.join("r.json"),
            serde_json::to_vec(&json!({"business_data": {"resources": rs}})).unwrap(),
        )
        .unwrap();
    }
    let out = scratch(&format!("{tag}-out"));
    ros_madair_emit::emit_parquet_with_progress(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &HashMap::new(),
        tier.as_ref(),
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
    if catalog {
        let rows = CATALOG
            .iter()
            .map(|(id, enter, leave, label, _)| {
                format!("('{id}',{enter},{leave},'{label}',[]::VARCHAR[])")
            })
            .collect::<Vec<_>>()
            .join(",");
        duckdb::Connection::open_in_memory()
            .unwrap()
            .execute_batch(&format!(
                "COPY (SELECT * FROM (VALUES {rows}) c(concept_id, dfs_enter, dfs_leave, label, value_ids)) \
                 TO '{}' (FORMAT PARQUET);",
                out.join("concept_catalog.parquet").display()
            ))
            .unwrap();
    }
    out
}

fn base_head() -> PathBuf {
    emit("base", &base_recs(), None, true)
}

// ---------------------------------------------------------------------------
// Running queries
// ---------------------------------------------------------------------------

fn query(model: impl Into<ModelRef>, w: Option<Expr>) -> Query {
    Query {
        model: model.into(),
        r#where: w,
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}

struct Run<'a> {
    duck: &'a DuckReader,
    models: Models,
    expansion: OntologyExpansion,
}
impl<'a> Run<'a> {
    fn new(duck: &'a DuckReader) -> Self {
        Run {
            duck,
            models: Models::load(),
            expansion: OntologyExpansion::default(),
        }
    }
    /// The matching ids, straight from `resolve_ids`.
    fn ids(&self, q: &Query) -> Vec<String> {
        let (root, linked) = self.models.around(G_SITE);
        self.duck
            .resolve_ids_linked_expanding(q, root, &linked, &default_registry(), &self.expansion)
            .expect("resolve")
    }
    fn try_facets(&self, q: &Query, specs: &[FacetSpec]) -> Result<FacetResults, String> {
        let (root, linked) = self.models.around(G_SITE);
        self.duck
            .facet_counts_linked_expanding(
                q,
                root,
                &linked,
                &default_registry(),
                &self.expansion,
                specs,
            )
            .map_err(|e| e.to_string())
    }
    /// The facets, with the total checked against `resolve_ids`.
    fn facets(&self, q: &Query, specs: &[FacetSpec]) -> FacetResults {
        let r = self.try_facets(q, specs).expect("facets");
        assert_eq!(
            r.total as usize,
            self.ids(q).len(),
            "total = the matching set"
        );
        assert_eq!(r.facets.len(), specs.len());
        r
    }
    fn facet(&self, q: &Query, spec: FacetSpec) -> FacetResult {
        self.facets(q, &[spec]).facets.remove(0)
    }
}

fn concept(field: impl Into<FieldRef>) -> FacetSpec {
    FacetSpec::Concept {
        field: field.into(),
        limit: None,
        rollup: false,
        under: None,
    }
}
fn link(field: impl Into<FieldRef>, limit: Option<u32>) -> FacetSpec {
    FacetSpec::Link {
        field: field.into(),
        limit,
    }
}

/// The dense range buckets a facet must return for `boundaries`.
fn expected_ranges(
    ids: &[String],
    values_of: impl Fn(&str) -> Vec<i64>,
    boundaries: &[i64],
) -> (Vec<u64>, u64) {
    let mut counts = vec![0u64; boundaries.len() + 1];
    let mut missing = 0;
    for id in ids {
        let values = values_of(id);
        if values.is_empty() {
            missing += 1;
        }
        let hit: BTreeSet<usize> = values
            .iter()
            .map(|v| boundaries.iter().filter(|b| **b <= *v).count())
            .collect();
        for k in hit {
            counts[k] += 1;
        }
    }
    (counts, missing)
}

/// The dense range buckets a facet over the DATED field must return: a value
/// counts in every bucket its `[lower, upper]` days overlap (an open start
/// from the first bucket, an open end to the last); a value that cannot be
/// read counts nowhere. Bounds are read HERE with the handlers' function.
fn expected_spans(
    ids: &[String],
    state: &HashMap<String, Rec>,
    boundaries: &[i64],
) -> (Vec<u64>, u64) {
    let bucket = |day: i64| boundaries.iter().filter(|b| **b <= day).count();
    let mut counts = vec![0u64; boundaries.len() + 1];
    let mut missing = 0;
    for id in ids {
        let mut hit: BTreeSet<usize> = BTreeSet::new();
        for tile in state
            .get(id)
            .and_then(|r| r.fields.get(&DATED))
            .into_iter()
            .flatten()
        {
            let Some(b) = tile
                .as_str()
                .and_then(|s| ros_madair_handlers::date_bounds("edtf", s))
            else {
                continue;
            };
            let lo = b.lower.map(bucket).unwrap_or(0);
            let hi = b.upper.map(bucket).unwrap_or(boundaries.len());
            hit.extend(lo..=hi);
        }
        if hit.is_empty() {
            missing += 1;
        }
        for k in hit {
            counts[k] += 1;
        }
    }
    (counts, missing)
}

/// The boundaries of the spanning facet in [`every_spec`]: mid-1100, 1200, 1500, 1800.
fn dated_boundaries() -> Vec<i64> {
    ["1100-07", "1200", "1500", "1800"]
        .iter()
        .map(|s| {
            ros_madair_handlers::date_bounds("edtf", s)
                .unwrap()
                .lower
                .unwrap()
        })
        .collect()
}

/// Check the spanning date facet of a plan-equality run against the fixture
/// table, and that it really spans (so the plans were compared on a facet
/// whose rows unnest into several buckets).
fn check_spanning(r: &FacetResult, ids: &[String], state: &HashMap<String, Rec>, what: &str) {
    let want = expected_spans(ids, state, &dated_boundaries());
    check_ranges(r, &dated_boundaries(), &want);
    assert_eq!(
        r.spans.as_deref(),
        Some("a dated value counts in every bucket it overlaps"),
        "{what}"
    );
    let with_value = ids.len() as u64 - want.1;
    assert!(
        want.0.iter().sum::<u64>() > with_value,
        "{what}: the fixture must have values that span buckets: {want:?}"
    );
}

fn check_ranges(r: &FacetResult, boundaries: &[i64], want: &(Vec<u64>, u64)) {
    assert_eq!(
        r.buckets.len(),
        boundaries.len() + 1,
        "every range is returned"
    );
    assert_eq!(r.bucket_count as usize, r.buckets.len());
    for (k, b) in r.buckets.iter().enumerate() {
        assert_eq!(
            b.key,
            FacetKey::Range {
                lo: k.checked_sub(1).map(|k| boundaries[k]),
                hi: boundaries.get(k).copied(),
            }
        );
    }
    let counts: Vec<u64> = r.buckets.iter().map(|b| b.count).collect();
    assert_eq!((counts, r.missing), *want);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn concept_facet_counts_distinct_resources_per_value() {
    let head = base_head();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let run = Run::new(&duck);
    let state = compose(&[&base_recs()]);
    let q = query(G_SITE, None);
    let ids = run.ids(&q);
    assert_eq!(ids.len(), 8);

    let r = run.facet(&q, concept("period"));
    let want = expected(&ids, |id| id_values(&state, id, PERIOD), |_| true, None);
    assert_eq!(got(&r), want);
    // Spelled out, so the table above is what is being checked:
    assert_eq!(
        want.0,
        vec![
            (EARLY.to_string(), 2), // sites 1, 2
            (LATE.to_string(), 2),  // sites 2, 3
            (POST.to_string(), 2),  // sites 3, 4
            (MED.to_string(), 1),   // site 5
            (BRONZE.to_string(), 1),
            (ODD.to_string(), 1), // site 8 holds it in two tiles: once
        ]
    );
    // Site 6 has no period. Sites 2 and 3 have two, so the buckets sum to more
    // than the resources that have a value.
    assert_eq!(r.missing, 1);
    let with_value = r.buckets.iter().map(|b| b.count).sum::<u64>();
    assert!(with_value > 8 - r.missing, "buckets overlap: {with_value}");
    // Labels come from the catalog; a value it does not list has none.
    for b in &r.buckets {
        let FacetKey::Concept(id) = &b.key else {
            panic!()
        };
        let label = CATALOG.iter().find(|c| c.0 == id).map(|c| c.3.to_string());
        assert_eq!(b.label, label, "label of {id}");
    }
}

/// `concept_labels.parquet` for a head: `(concept, lang, kind, text)` rows.
fn write_labels(head: &std::path::Path, rows: &[(&str, &str, &str, &str)]) {
    let values = rows
        .iter()
        .map(|(c, lang, kind, text)| format!("('{c}','col','{lang}','{kind}','{text}')"))
        .collect::<Vec<_>>()
        .join(",");
    duckdb::Connection::open_in_memory()
        .unwrap()
        .execute_batch(&format!(
            "COPY (SELECT * FROM (VALUES {values}) l(concept_id, collection_id, lang, kind, text)) \
             TO '{}' (FORMAT PARQUET);",
            head.join("concept_labels.parquet").display()
        ))
        .unwrap();
}

#[test]
fn concept_bucket_labels_follow_the_callers_languages() {
    let head = emit("label-langs", &base_recs(), None, true);
    write_labels(
        &head,
        &[
            (EARLY, "en", "pref", "Early medieval"),
            (EARLY, "ga", "pref", "An Mheánaois Luath"),
            (EARLY, "ga", "alt", "Luath-Mheánaoiseach"), // an alternative label is never the label
            (LATE, "en", "pref", "Late medieval"),
            (LATE, "de", "pref", "Spätmittelalter"),
            (POST, "ga-IE", "pref", "Iar-Mheánaoiseach"), // a regional tag answers its language
            (MED, "", "pref", "Meánaoiseach (gan teanga)"), // no language stated
                                                          // BRONZE: in the catalogue only. ODD: in neither.
        ],
    );
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    assert!(duck.has_concept_labels());
    let run = Run::new(&duck);
    let q = query(G_SITE, None);
    let (root, linked) = run.models.around(G_SITE);
    let in_langs = |langs: &[&str]| -> BTreeMap<String, Option<String>> {
        let r = duck
            .facet_counts_in_languages(
                &q,
                root,
                &linked,
                &default_registry(),
                &run.expansion,
                &[concept("period")],
                langs,
            )
            .expect("facets");
        r.facets[0]
            .buckets
            .iter()
            .map(|b| match &b.key {
                FacetKey::Concept(id) => (id.clone(), b.label.clone()),
                _ => panic!(),
            })
            .collect()
    };
    let label = |m: &BTreeMap<String, Option<String>>, id: &str| m[id].clone().unwrap_or_default();

    // The counts and keys are what the plain form gives, whatever the languages.
    let plain = run.facet(&q, concept("period"));
    let counted = |langs: &[&str]| {
        duck.facet_counts_in_languages(
            &q,
            root,
            &linked,
            &default_registry(),
            &run.expansion,
            &[concept("period")],
            langs,
        )
        .unwrap()
    };
    assert_eq!(got(&counted(&["ga"]).facets[0]), got(&plain));
    assert_eq!(
        counted(&[]).facets[0],
        plain,
        "no languages: the plain answer, labels and all"
    );

    let ga = in_langs(&["ga"]);
    assert_eq!(label(&ga, EARLY), "An Mheánaois Luath");
    assert_eq!(label(&ga, POST), "Iar-Mheánaoiseach");
    assert_eq!(label(&ga, LATE), "Late medieval", "no Irish label: English");
    assert_eq!(
        label(&ga, MED),
        "Meánaoiseach (gan teanga)",
        "only an untagged label: that one"
    );
    assert_eq!(
        label(&ga, BRONZE),
        "Bronze Age",
        "not in the labels view: the catalogue's"
    );
    assert_eq!(ga[ODD], None, "in neither: no label");

    let en = in_langs(&["en"]);
    assert_eq!(label(&en, EARLY), "Early medieval");
    assert_eq!(
        label(&en, POST),
        "Iar-Mheánaoiseach",
        "no English label: the lowest tag it has"
    );

    let de_ga = in_langs(&["de", "ga"]);
    assert_eq!(label(&de_ga, LATE), "Spätmittelalter");
    assert_eq!(
        label(&de_ga, EARLY),
        "An Mheánaois Luath",
        "no German: the next language asked"
    );
}

#[test]
fn the_hydration_label_map_follows_the_callers_languages() {
    let head = emit("label-map-langs", &base_recs(), None, true);
    write_labels(
        &head,
        &[
            (EARLY, "en", "pref", "Early medieval"),
            (EARLY, "ga", "pref", "An Mheánaois Luath"),
            (LATE, "en", "pref", "Late medieval"),
        ],
    );
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let plain = duck.concept_labels().unwrap();
    assert_eq!(plain[EARLY], "Early medieval");
    assert_eq!(
        duck.concept_labels_in(&[]).unwrap(),
        plain,
        "no languages: the catalogue's map"
    );
    let ga = duck.concept_labels_in(&["ga"]).unwrap();
    assert_eq!(ga[EARLY], "An Mheánaois Luath");
    assert_eq!(ga[LATE], "Late medieval", "no Irish label: English");
    assert_eq!(
        ga[BRONZE], "Bronze Age",
        "not in the labels view: the catalogue's label stays"
    );
    assert_eq!(ga.len(), plain.len(), "the same ids, relabelled");
    assert_eq!(
        duck.concept_labels_in(&["en"]).unwrap()[EARLY],
        "Early medieval"
    );
}

#[test]
fn rollup_counts_each_resource_once_per_ancestor() {
    let head = base_head();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let run = Run::new(&duck);
    let state = compose(&[&base_recs()]);
    let q = query(G_SITE, None);
    let ids = run.ids(&q);
    let rolled = |id: &str| -> Keys {
        id_values(&state, id, PERIOD)
            .iter()
            .flat_map(|c| with_ancestors(c))
            .collect()
    };

    let r = run.facet(
        &q,
        FacetSpec::Concept {
            field: "period".into(),
            limit: None,
            rollup: true,
            under: None,
        },
    );
    let want = expected(&ids, rolled, |_| true, None);
    assert_eq!(got(&r), want);
    let count = |c: &str| want.0.iter().find(|(k, _)| k == c).map(|(_, n)| *n);
    // Medieval: sites 1, 2 (early AND late: once), 3 (late), 5 (medieval itself).
    assert_eq!(count(MED), Some(4));
    assert_eq!(count(PREHIST), Some(1), "bronze rolls up to prehistoric");
    assert_eq!(
        count(ODD),
        Some(1),
        "a value outside the catalog is its own bucket"
    );
    assert_eq!(r.missing, 1, "rollup does not change who has a value");
}

#[test]
fn under_restricts_buckets_to_a_subtree() {
    let head = base_head();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let run = Run::new(&duck);
    let state = compose(&[&base_recs()]);
    let q = query(G_SITE, None);
    let ids = run.ids(&q);
    let in_med = |c: &str| with_ancestors(c).contains(MED);
    let spec = |rollup: bool, under: &str| FacetSpec::Concept {
        field: "period".into(),
        limit: None,
        rollup,
        under: Some(under.into()),
    };

    let r = run.facet(&q, spec(false, MED));
    let want = expected(&ids, |id| id_values(&state, id, PERIOD), in_med, None);
    assert_eq!(got(&r), want);
    let keys: Keys = want.0.iter().map(|(k, _)| k.clone()).collect();
    assert_eq!(
        keys,
        Keys::from([MED.to_string(), EARLY.to_string(), LATE.to_string()])
    );
    // `missing` is about the field, not the subtree: only site 6 has no period.
    assert_eq!(r.missing, 1);

    let r = run.facet(&q, spec(true, MED));
    let rolled = |id: &str| -> Keys {
        id_values(&state, id, PERIOD)
            .iter()
            .flat_map(|c| with_ancestors(c))
            .collect()
    };
    assert_eq!(got(&r), expected(&ids, rolled, in_med, None));
    assert_eq!(r.buckets[0].key, FacetKey::Concept(MED.into()));
    assert_eq!(r.buckets[0].count, 4);

    // A leaf: just itself.
    let r = run.facet(&q, spec(true, BRONZE));
    assert_eq!(got(&r).0, vec![(BRONZE.to_string(), 1)]);

    let err = run
        .try_facets(&q, &[spec(false, "no-such-concept")])
        .unwrap_err();
    assert!(err.contains("not in the concept catalog"), "{err}");
}

#[test]
fn top_n_is_deterministic_and_reports_how_many_buckets_there_are() {
    let head = base_head();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let run = Run::new(&duck);
    let state = compose(&[&base_recs()]);
    let q = query(G_SITE, None);
    let ids = run.ids(&q);
    for limit in [1usize, 2, 4, 50] {
        let r = run.facet(
            &q,
            FacetSpec::Concept {
                field: "period".into(),
                limit: Some(limit as u32),
                rollup: false,
                under: None,
            },
        );
        let want = expected(
            &ids,
            |id| id_values(&state, id, PERIOD),
            |_| true,
            Some(limit),
        );
        assert_eq!(got(&r), want, "limit {limit}");
        assert_eq!(
            r.bucket_count, 6,
            "all six values are counted before the cut"
        );
    }
    // Three values tie on 2: the two smallest ids win, in order.
    let r = run.facet(
        &q,
        FacetSpec::Concept {
            field: "period".into(),
            limit: Some(2),
            rollup: false,
            under: None,
        },
    );
    assert_eq!(
        got(&r).0,
        vec![(EARLY.to_string(), 2), (LATE.to_string(), 2)]
    );
}

#[test]
fn ordered_facet_counts_per_half_open_range() {
    let head = base_head();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let run = Run::new(&duck);
    let state = compose(&[&base_recs()]);
    let (site_graph, _) = run.models.around(G_SITE);
    let registry = default_registry();
    let q = query(G_SITE, None);
    let ids = run.ids(&q);

    // Dates: boundaries go through the field's own quantizer.
    let bounds: Vec<i64> = ["1066", "1500", "1750-03-03", "1900"]
        .iter()
        .map(|d| quantize_ordered(site_graph, "built", &registry, d).unwrap())
        .collect();
    let r = run.facet(
        &q,
        FacetSpec::Ordered {
            field: "built".into(),
            boundaries: bounds.clone(),
        },
    );
    let want = expected_ranges(&ids, |id| ordered_values(&state, id, BUILT), &bounds);
    check_ranges(&r, &bounds, &want);
    // < 1066: site 7 (800 BCE). [1066, 1500): 1, 2, 3. [1500, 1750-03-03): 3 again
    // (its 1700 tile). [1750-03-03, 1900): site 4, ON the boundary, so in the upper
    // range. >= 1900: site 6. Sites 5 and 8 have no date.
    assert_eq!(want, (vec![1, 3, 1, 1, 1], 2));

    // Numbers: fixed-point, same rule; 12.25 sits on a boundary.
    let bounds: Vec<i64> = ["5", "12.25"]
        .iter()
        .map(|d| quantize_ordered(site_graph, "height", &registry, d).unwrap())
        .collect();
    assert_eq!(bounds, vec![5_000_000, 12_250_000]);
    let r = run.facet(
        &q,
        FacetSpec::Ordered {
            field: "height".into(),
            boundaries: bounds.clone(),
        },
    );
    let want = expected_ranges(&ids, |id| ordered_values(&state, id, HEIGHT), &bounds);
    check_ranges(&r, &bounds, &want);
    assert_eq!(want, (vec![1, 1, 2], 4));
}

#[test]
fn link_facet_counts_per_target_resource() {
    let head = base_head();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let mut run = Run::new(&duck);
    let state = compose(&[&base_recs()]);
    let q = query(G_SITE, None);
    let ids = run.ids(&q);

    let want = expected(&ids, |id| id_values(&state, id, PARISH), |_| true, None);
    assert_eq!(got(&run.facet(&q, link("parish", None))), want);
    assert_eq!(
        want,
        (
            vec![(parish(1), 3), (parish(2), 2), (parish(3), 1)],
            3,
            3 // sites 5, 7, 8
        )
    );
    // The same field by its property.
    assert_eq!(got(&run.facet(&q, link(by_property(P_WITHIN), None))), want);
    // Top 1.
    let top = run.facet(&q, link("parish", Some(1)));
    assert_eq!(got(&top), (vec![(parish(1), 3)], 3, 3));
    assert!(
        top.buckets[0].label.is_none(),
        "a link bucket carries no label"
    );

    // With the inverse declared, `falls_within` is also Parish.sites read from the
    // site's end: parish 2 lists site 5, so site 5 now counts under parish 2.
    run.expansion
        .inverse_properties
        .insert(P_WITHIN.into(), P_CONTAINS.into());
    let want = expected(
        &ids,
        |id| {
            let mut keys = id_values(&state, id, PARISH);
            for p in [parish(1), parish(2), parish(3)] {
                if id_values(&state, &p, SITES).contains(id) {
                    keys.insert(p);
                }
            }
            keys
        },
        |_| true,
        None,
    );
    assert_eq!(got(&run.facet(&q, link(by_property(P_WITHIN), None))), want);
    assert_eq!(want.0, vec![(parish(1), 3), (parish(2), 3), (parish(3), 1)]);
    assert_eq!(want.2, 2);
}

#[test]
fn model_facet_and_property_fields_span_the_models_of_a_class() {
    let head = base_head();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let run = Run::new(&duck);
    let state = compose(&[&base_recs()]);
    let q = query(by_class(E_SITE), None);
    let ids = run.ids(&q);
    assert_eq!(ids.len(), 11, "8 sites + 3 wrecks");

    let r = run.facet(&q, FacetSpec::Model);
    let want = expected(
        &ids,
        |id| Keys::from([state[id].graph.to_string()]),
        |_| true,
        None,
    );
    assert_eq!(got(&r), want);
    assert_eq!(
        want,
        (
            vec![(G_SITE.to_string(), 8), (G_WRECK.to_string(), 3)],
            2,
            0
        )
    );

    // `has_type` is Site.period AND Wreck.era: one facet over both.
    let r = run.facet(&q, concept(by_property(P_TYPE)));
    let want = expected(&ids, |id| id_values(&state, id, PERIOD), |_| true, None);
    assert_eq!(got(&r), want);
    assert_eq!(want.0[0], (EARLY.to_string(), 3), "sites 1, 2 and wreck 2");
    assert_eq!(want.2, 2, "site 6 and wreck 3");

    // An alias only one model of the class has: the others contribute nothing
    // (and count as missing).
    let r = run.facet(&q, concept("period"));
    let want = expected(
        &ids,
        |id| {
            if state[id].graph == G_SITE {
                id_values(&state, id, PERIOD)
            } else {
                Keys::new()
            }
        },
        |_| true,
        None,
    );
    assert_eq!(got(&r), want);
    assert_eq!(r.missing, 4);
    // An alias none of them has is an error.
    assert!(run
        .try_facets(&q, &[concept("nope")])
        .unwrap_err()
        .contains("nope"));
}

#[test]
fn facets_follow_the_filter_and_share_one_base() {
    let head = base_head();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let run = Run::new(&duck);
    let state = compose(&[&base_recs()]);
    let (site_graph, _) = run.models.around(G_SITE);
    let bounds = vec![quantize_ordered(site_graph, "built", &default_registry(), "1500").unwrap()];
    let filters = vec![
        // In parish 1.
        Expr::HasLink {
            path: "parish".into(),
            target: Some(parish(1)),
        },
        // Medieval or below.
        Expr::Concept {
            path: "period".into(),
            op: ConceptOp::DescendantOrSelfOf,
            value: MED.into(),
        },
        // A hop: sites in a parish that lists some site (parish 2 lists site 5).
        Expr::OnLink {
            path: "parish".into(),
            model: G_PARISH.into(),
            r#where: Box::new(Expr::HasLink {
                path: "sites".into(),
                target: None,
            }),
        },
        // Nothing matches.
        Expr::Resource { ids: vec![] },
    ];
    for w in filters {
        let q = query(G_SITE, Some(w.clone()));
        let ids = run.ids(&q);
        let r = run.facets(
            &q,
            &[
                concept("period"),
                link("parish", None),
                FacetSpec::Ordered {
                    field: "built".into(),
                    boundaries: bounds.clone(),
                },
                FacetSpec::Model,
            ],
        );
        assert_eq!(
            got(&r.facets[0]),
            expected(&ids, |id| id_values(&state, id, PERIOD), |_| true, None),
            "period under {w:?}"
        );
        assert_eq!(
            got(&r.facets[1]),
            expected(&ids, |id| id_values(&state, id, PARISH), |_| true, None),
            "parish under {w:?}"
        );
        check_ranges(
            &r.facets[2],
            &bounds,
            &expected_ranges(&ids, |id| ordered_values(&state, id, BUILT), &bounds),
        );
        assert_eq!(
            got(&r.facets[3]),
            expected(
                &ids,
                |id| Keys::from([state[id].graph.to_string()]),
                |_| true,
                None
            )
        );
    }
    // The first filter, spelled out: sites 1, 2, 3.
    let q = query(
        G_SITE,
        Some(Expr::HasLink {
            path: "parish".into(),
            target: Some(parish(1)),
        }),
    );
    assert_eq!(run.ids(&q), vec![site(1), site(2), site(3)]);
    assert_eq!(
        got(&run.facet(&q, concept("period"))).0,
        vec![
            (EARLY.to_string(), 2),
            (LATE.to_string(), 2),
            (POST.to_string(), 1)
        ]
    );
    // No specs: just the total.
    assert_eq!(
        run.facets(&q, &[]),
        FacetResults {
            total: 3,
            facets: vec![]
        }
    );
}

/// The overlay cases. `overlay` replaces fields of base resources; the expected
/// counts come from [`compose`], and the FILTERS over the same fields are checked
/// too, since they read the same composed stores.
fn check_overlay(tag: &str, overlay: Vec<Rec>) {
    let base = base_head();
    let over = emit(tag, &overlay, None, false);
    let duck = DuckReader::open_layers(&[base.as_path(), over.as_path()]).unwrap();
    check_overlay_on(&duck, &overlay, true);
}

/// [`check_overlay`] on an already-open two-layer reader. `catalog` = the reader
/// has the concept catalog (the HTTP opener reads only manifest-listed files, so
/// the hand-written catalog is not there and the rollup facet is skipped).
fn check_overlay_on(duck: &DuckReader, overlay: &[Rec], catalog: bool) {
    let run = Run::new(duck);
    let base_recs = base_recs();
    let state = compose(&[&base_recs, overlay]);
    let (site_graph, _) = run.models.around(G_SITE);
    let q = query(G_SITE, None);
    let ids = run.ids(&q);
    assert_eq!(ids.len(), 8, "an overlay of existing sites adds none");

    // The tiles view is the ground truth the stores are derived from: it shows
    // each overlaid field as the overlay wrote it.
    for r in overlay {
        let tiles = duck.resource_tiles(&r.id).unwrap();
        for (field, values) in &r.fields {
            let mut seen: Vec<String> = tiles
                .iter()
                .filter(|t| t.nodegroup_id == ng(r.graph, *field))
                .map(|t| t.data[&nid(r.graph, *field)].to_string())
                .collect();
            let mut wrote: Vec<String> = values.iter().map(|v| v.to_string()).collect();
            seen.sort();
            wrote.sort();
            assert_eq!(seen, wrote, "tiles of {} field {field}", r.id);
        }
    }

    // Every disagreement with the composed state is collected, so a failure
    // shows all of them (facets AND filters), not the first.
    let mut wrong: Vec<String> = Vec::new();
    let mut check = |what: &str, got: String, want: String| {
        if got != want {
            wrong.push(format!("{what}:\n     got {got}\n    want {want}"));
        }
    };
    let bounds: Vec<i64> = ["1500", "1900"]
        .iter()
        .map(|d| quantize_ordered(site_graph, "built", &default_registry(), d).unwrap())
        .collect();
    let r = run.facets(
        &q,
        &[
            concept("period"),
            FacetSpec::Concept {
                field: "period".into(),
                limit: None,
                rollup: catalog,
                under: None,
            },
            FacetSpec::Ordered {
                field: "built".into(),
                boundaries: bounds.clone(),
            },
            link("parish", None),
        ],
    );
    let short = |s: String| s.replace("0000-0000-4000-8000-0000000000", "~");
    check(
        "period facet",
        short(format!("{:?}", got(&r.facets[0]))),
        short(format!(
            "{:?}",
            expected(&ids, |id| id_values(&state, id, PERIOD), |_| true, None)
        )),
    );
    let rolled = |id: &str| -> Keys {
        id_values(&state, id, PERIOD)
            .iter()
            .flat_map(|c| with_ancestors(c))
            .collect()
    };
    if catalog {
        check(
            "period facet, rollup",
            short(format!("{:?}", got(&r.facets[1]))),
            short(format!("{:?}", expected(&ids, rolled, |_| true, None))),
        );
    }
    let ranges: Vec<u64> = r.facets[2].buckets.iter().map(|b| b.count).collect();
    check(
        "built facet (<1500, 1500-1900, >=1900; missing)",
        format!("{:?}", (ranges, r.facets[2].missing)),
        format!(
            "{:?}",
            expected_ranges(&ids, |id| ordered_values(&state, id, BUILT), &bounds)
        ),
    );
    check(
        "parish facet",
        short(format!("{:?}", got(&r.facets[3]))),
        short(format!(
            "{:?}",
            expected(&ids, |id| id_values(&state, id, PARISH), |_| true, None)
        )),
    );

    // The filters over the same stores.
    let having = |f: &dyn Fn(&str) -> bool| -> Vec<String> {
        ids.iter().filter(|id| f(id)).cloned().collect()
    };
    for c in [EARLY, LATE, POST] {
        let w = Expr::Concept {
            path: "period".into(),
            op: ConceptOp::Is,
            value: c.into(),
        };
        check(
            &format!("filter: period is {}", short(c.to_string())),
            short(format!("{:?}", run.ids(&query(G_SITE, Some(w))))),
            short(format!(
                "{:?}",
                having(&|id| id_values(&state, id, PERIOD).contains(c))
            )),
        );
    }
    let w = Expr::Range {
        path: "built".into(),
        lo: i64::MIN,
        hi: i64::MAX,
    };
    check(
        "filter: has a built date",
        short(format!("{:?}", run.ids(&query(G_SITE, Some(w))))),
        short(format!(
            "{:?}",
            having(&|id| !ordered_values(&state, id, BUILT).is_empty())
        )),
    );
    let w = Expr::HasLink {
        path: "parish".into(),
        target: None,
    };
    check(
        "filter: has a parish",
        short(format!("{:?}", run.ids(&query(G_SITE, Some(w))))),
        short(format!(
            "{:?}",
            having(&|id| !id_values(&state, id, PARISH).is_empty())
        )),
    );
    let w = Expr::Backlink { target: parish(2) };
    check(
        "filter: links to parish 2 (reverse index)",
        short(format!(
            "{:?}",
            run.ids(&query(G_SITE, Some(Expr::All(vec![w, Expr::All(vec![])]))))
        )),
        short(format!(
            "{:?}",
            having(&|id| id_values(&state, id, PARISH).contains(&parish(2)))
        )),
    );
    assert!(
        wrong.is_empty(),
        "the composed stores disagree with the composed tiles:\n  {}",
        wrong.join("\n  ")
    );
}

/// An overlay that CHANGES values: site 1 early -> post, site 4's date and
/// parish replaced. Every store has a row for the re-emitted tile.
#[test]
fn an_overlay_that_changes_values_changes_the_counts() {
    check_overlay(
        "change",
        vec![
            rec(G_SITE, site(1), &[(PERIOD, vec![refs(&[POST])])]),
            rec(
                G_SITE,
                site(4),
                &[
                    (BUILT, vec![json!("1999-09-09")]),
                    (PARISH, vec![links(&[parish(3)])]),
                ],
            ),
            // A cardinality-n field re-emitted with fewer tiles.
            rec(G_SITE, site(3), &[(PERIOD, vec![refs(&[POST])])]),
        ],
    );
}

/// An overlay that CLEARS values, alongside one that changes a value (so the
/// overlay still has a concept store): site 2's period emptied, site 4's date
/// nulled and its parish link emptied. The re-emitted tiles exist in the
/// overlay's `tiles_*`, but its derived stores have NO row for them.
#[test]
fn an_overlay_that_clears_a_value_removes_it_from_the_counts() {
    check_overlay(
        "clear",
        vec![
            rec(G_SITE, site(1), &[(PERIOD, vec![refs(&[POST])])]),
            rec(G_SITE, site(2), &[(PERIOD, vec![refs(&[])])]),
            rec(
                G_SITE,
                site(4),
                &[(BUILT, vec![Value::Null]), (PARISH, vec![links(&[])])],
            ),
            rec(
                G_SITE,
                site(6),
                &[
                    (BUILT, vec![json!("1991-01-01")]),
                    (PARISH, vec![links(&[parish(1)])]),
                ],
            ),
        ],
    );
}

/// The same clears with nothing else in the overlay: its `concepts_*` /
/// `ordered_*` / `edges_*` files are then empty (the emitter still writes them).
#[test]
fn an_overlay_with_only_cleared_values_removes_them_from_the_counts() {
    check_overlay(
        "clear-only",
        vec![
            rec(G_SITE, site(2), &[(PERIOD, vec![refs(&[])])]),
            rec(
                G_SITE,
                site(4),
                &[(BUILT, vec![Value::Null]), (PARISH, vec![links(&[])])],
            ),
        ],
    );
}

/// The clearing overlay again, with both layers read over HTTP
/// (`open_http_layers` composes its views separately from `open_layers`).
/// Needs `python3` and DuckDB's `httpfs` extension:
/// `cargo test --release -p ros-madair-duck --test it facets:: -- --ignored`.
#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_an_overlay_that_clears_a_value_removes_it_from_the_counts() {
    let overlay = vec![
        rec(G_SITE, site(1), &[(PERIOD, vec![refs(&[POST])])]),
        rec(G_SITE, site(2), &[(PERIOD, vec![refs(&[])])]),
        rec(
            G_SITE,
            site(4),
            &[(BUILT, vec![Value::Null]), (PARISH, vec![links(&[])])],
        ),
    ];
    let base = trust_fixture::Server::start(&emit("http-base", &base_recs(), None, false));
    let over = trust_fixture::Server::start(&emit("http-over", &overlay, None, false));
    let duck = DuckReader::open_http_layers(&[base.url.as_str(), over.url.as_str()]).unwrap();
    check_overlay_on(&duck, &overlay, false);
}

#[test]
fn a_tier_excluded_field_cannot_be_faceted() {
    let out = emit(
        "tier",
        &base_recs(),
        Some(ros_madair_emit::TierFilter {
            name: "public".into(),
            exclude_nodegroups: HashSet::from([ng(G_SITE, SECRET)]),
            ..Default::default()
        }),
        false,
    );
    let duck = DuckReader::open_layers(&[out.as_path()]).unwrap();
    let run = Run::new(&duck);
    let q = query(G_SITE, None);
    let err = run
        .try_facets(&q, &[concept("secret")])
        .unwrap_err()
        .to_lowercase();
    assert!(
        err.contains("denied") && err.contains("out of scope"),
        "{err}"
    );
    // One denied facet refuses the whole request; the rest alone is fine.
    assert!(run
        .try_facets(&q, &[concept("period"), concept("secret")])
        .is_err());
    let state = compose(&[&base_recs()]);
    let ids = run.ids(&q);
    let r = run.facet(&q, concept("period"));
    assert_eq!(
        got(&r),
        expected(&ids, |id| id_values(&state, id, PERIOD), |_| true, None)
    );
    assert!(
        r.buckets.iter().all(|b| b.label.is_none()),
        "no catalog here: no labels"
    );
    // Rollup needs the catalog this head does not carry.
    let err = run
        .try_facets(
            &q,
            &[FacetSpec::Concept {
                field: "period".into(),
                limit: None,
                rollup: true,
                under: None,
            }],
        )
        .unwrap_err();
    assert!(err.contains("needs the concept catalog"), "{err}");

    // The untiered head answers the same facet.
    let full = base_head();
    let duck = DuckReader::open_layers(&[full.as_path()]).unwrap();
    let r = Run::new(&duck).facet(&q, concept("secret"));
    assert_eq!(got(&r), (vec![(HUSH.to_string(), 1)], 1, 7));
}

#[test]
fn a_head_without_the_store_is_an_error_not_empty_counts() {
    // The emitter writes every store file, empty or not. A head that LACKS them
    // (an older or hand-assembled one) is made here by deleting them, and the
    // manifest that lists them with it (the head then opens ungated).
    let recs: Vec<Rec> = (1..=3).map(|n| rec(G_SITE, site(n), &[])).collect();
    let out = emit("bare", &recs, None, false);
    std::fs::remove_file(out.join("manifest.json")).unwrap();
    for entry in std::fs::read_dir(&out).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if ["concepts_", "ordered_", "edges_", "redges_"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            std::fs::remove_file(&path).unwrap();
        }
    }
    let duck = DuckReader::open_layers(&[out.as_path()]).unwrap();
    let run = Run::new(&duck);
    let q = query(G_SITE, None);
    assert_eq!(run.ids(&q).len(), 3);
    for (spec, needle) in [
        (concept("period"), "concept store"),
        (
            FacetSpec::Ordered {
                field: "built".into(),
                boundaries: vec![0],
            },
            "ordered store",
        ),
        (link("parish", None), "edge table"),
    ] {
        let err = run.try_facets(&q, &[spec]).unwrap_err();
        assert!(err.contains(needle), "{err}");
    }
    // What it does carry still answers.
    let r = run.facet(&q, FacetSpec::Model);
    assert_eq!(got(&r), (vec![(G_SITE.to_string(), 3)], 1, 0));
}

// ---------------------------------------------------------------------------
// A query with no `where`: the shorter plans against the reference plan
// ---------------------------------------------------------------------------

/// Every facet kind, for the Site model.
fn every_spec() -> Vec<FacetSpec> {
    let (site_graph, _) = (Models::load().all.remove(0), ());
    let registry = default_registry();
    let day = |raw: &str| quantize_ordered(&site_graph, "built", &registry, raw).unwrap();
    vec![
        concept("period"),
        FacetSpec::Concept {
            field: "period".into(),
            limit: Some(3),
            rollup: true,
            under: None,
        },
        FacetSpec::Concept {
            field: "period".into(),
            limit: None,
            rollup: true,
            under: Some(MED.into()),
        },
        FacetSpec::Ordered {
            field: "built".into(),
            boundaries: vec![day("1200"), day("1500"), day("1800")],
        },
        FacetSpec::Ordered {
            field: "height".into(),
            boundaries: vec![quantize_number(10.0, 6).unwrap()],
        },
        link("parish", None),
        link("parish", Some(1)),
        // Forward (Site.parish) and inverse (Parish.sites read from the site's
        // end, with the inverse declared in `assert_plans_agree`).
        link(by_property(P_WITHIN), None),
        concept(by_property(P_TYPE)),
        FacetSpec::Model,
        // LAST, so the indices above are as they were: a date facet whose
        // values span buckets (`check_spanning`).
        FacetSpec::Ordered {
            field: "dated".into(),
            boundaries: dated_boundaries(),
        },
    ]
}

/// Whether the DEFAULT plan for `q` takes its base set from the entry table.
fn default_reads_entry_table(duck: &DuckReader, q: &Query, specs: &[FacetSpec]) -> bool {
    let models = Models::load();
    let (root, linked) = models.around(G_SITE);
    let mut expansion = OntologyExpansion::default();
    expansion
        .inverse_properties
        .insert(P_WITHIN.into(), P_CONTAINS.into());
    duck.facet_statement(q, root, &linked, &default_registry(), &expansion, specs)
        .expect("statement")
        .contains("_rm_base AS NOT MATERIALIZED (SELECT resource_id FROM resources WHERE")
}

/// The plans for `q`, which must agree: the default one (the entry table as the
/// base set where the stack is known to allow it, else the tiles; the semijoin
/// dropped when there is no `where`), the two overrides (base set forced to the
/// tiles, forced to the entry table), and the reference plan (the statement as
/// it was: base set from the query lowering, always semijoined).
fn assert_plans_agree(
    duck: &DuckReader,
    q: &Query,
    specs: &[FacetSpec],
    what: &str,
) -> FacetResults {
    let models = Models::load();
    let (root, linked) = models.around(G_SITE);
    let registry = default_registry();
    let mut expansion = OntologyExpansion::default();
    expansion
        .inverse_properties
        .insert(P_WITHIN.into(), P_CONTAINS.into());
    let reference = duck
        .facet_counts_reference_plan(q, root, &linked, &registry, &expansion, specs)
        .unwrap_or_else(|e| panic!("{what}: reference plan: {e}"));
    let default = duck
        .facet_counts_linked_expanding(q, root, &linked, &registry, &expansion, specs)
        .unwrap_or_else(|e| panic!("{what}: default plan: {e}"));
    let entry = duck
        .facet_counts_from_entry_table(q, root, &linked, &registry, &expansion, specs)
        .unwrap_or_else(|e| panic!("{what}: entry-table plan: {e}"));
    let tiles = duck
        .facet_counts_from_tiles(q, root, &linked, &registry, &expansion, specs)
        .unwrap_or_else(|e| panic!("{what}: tiles plan: {e}"));
    assert_eq!(default, reference, "{what}: default plan vs reference plan");
    assert_eq!(tiles, reference, "{what}: tiles plan vs reference plan");
    assert_eq!(
        entry, reference,
        "{what}: entry-table plan vs reference plan"
    );
    reference
}

/// [`assert_plans_agree`] without the forced entry-table plan, for a stack on
/// which that one is NOT expected to agree (the default must not have chosen it).
fn assert_default_agrees(
    duck: &DuckReader,
    q: &Query,
    specs: &[FacetSpec],
    what: &str,
) -> FacetResults {
    let models = Models::load();
    let (root, linked) = models.around(G_SITE);
    let registry = default_registry();
    let mut expansion = OntologyExpansion::default();
    expansion
        .inverse_properties
        .insert(P_WITHIN.into(), P_CONTAINS.into());
    let reference = duck
        .facet_counts_reference_plan(q, root, &linked, &registry, &expansion, specs)
        .unwrap_or_else(|e| panic!("{what}: reference plan: {e}"));
    let default = duck
        .facet_counts_linked_expanding(q, root, &linked, &registry, &expansion, specs)
        .unwrap_or_else(|e| panic!("{what}: default plan: {e}"));
    let tiles = duck
        .facet_counts_from_tiles(q, root, &linked, &registry, &expansion, specs)
        .unwrap_or_else(|e| panic!("{what}: tiles plan: {e}"));
    assert_eq!(default, reference, "{what}: default plan vs reference plan");
    assert_eq!(tiles, reference, "{what}: tiles plan vs reference plan");
    reference
}

/// The queries the plans are compared on: no `where` (the special case), an
/// empty `all` (the same), a class-addressed model, and two with a `where`
/// (which every plan lowers alike, so they must trivially agree).
fn plan_queries() -> Vec<(&'static str, Query)> {
    vec![
        ("no where", query(G_SITE, None)),
        ("empty all", query(G_SITE, Some(Expr::All(vec![])))),
        ("class, no where", query(by_class(E_SITE), None)),
        (
            "concept filter",
            query(
                G_SITE,
                Some(Expr::Concept {
                    path: "period".into(),
                    op: ConceptOp::DescendantOrSelfOf,
                    value: MED.into(),
                }),
            ),
        ),
        (
            "not",
            query(
                G_SITE,
                Some(Expr::Not(Box::new(Expr::HasLink {
                    path: "parish".into(),
                    target: None,
                }))),
            ),
        ),
    ]
}

#[test]
fn the_shorter_plans_answer_as_the_reference_plan_on_one_layer() {
    let head = base_head();
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let specs = every_spec();
    // A full head: the default takes the unfiltered base set from the entry table.
    assert_eq!(duck.entry_table_is_universe(), Ok(()));
    for (name, q) in plan_queries() {
        let unfiltered = matches!(name, "no where" | "empty all" | "class, no where");
        assert_eq!(
            default_reads_entry_table(&duck, &q, &specs),
            unfiltered,
            "{name}: the entry table is the base set exactly when there is no `where`"
        );
        let r = assert_plans_agree(&duck, &q, &specs, name);
        if name == "no where" {
            assert_eq!(r.total, 8);
            // The spanning date facet, against the fixture table: 1100 is in two
            // buckets, 1450/1510 in two, the open start in three (up to the end of
            // 1200), the open end in the last.
            let ids: Vec<String> = (1..=8).map(site).collect();
            let state = compose(&[&base_recs()]);
            check_spanning(r.facets.last().unwrap(), &ids, &state, "one layer");
            let counts: Vec<u64> = r
                .facets
                .last()
                .unwrap()
                .buckets
                .iter()
                .map(|b| b.count)
                .collect();
            assert_eq!(counts, vec![2, 2, 2, 3, 1]);
            assert_eq!(
                r.facets.last().unwrap().missing,
                3,
                "sites 5 and 8, and the unreadable set of site 7"
            );
        }
    }
}

/// A layered head whose overlay REMOVES a value (site 2's period, site 4's date
/// and parish), CHANGES one (site 1's period) and ADDS a resource (site 9, with
/// a period, a date and a parish; and wreck 4, for the class-addressed query).
/// The shorter plans read the composed stores without the base semijoin, so
/// this is where a row of a hidden tile, or a resource missing from the base
/// set, would show.
#[test]
fn the_shorter_plans_answer_as_the_reference_plan_under_an_overlay() {
    let overlay = vec![
        rec(G_SITE, site(1), &[(PERIOD, vec![refs(&[POST])])]),
        rec(G_SITE, site(2), &[(PERIOD, vec![refs(&[])])]),
        rec(
            G_SITE,
            site(4),
            &[
                (BUILT, vec![Value::Null]),
                (PARISH, vec![links(&[])]),
                // …and its dated value is cleared too.
                (DATED, vec![Value::Null]),
            ],
        ),
        // The open-ended value is closed (its NULL bound must be shadowed), and
        // the open-start one of site 3 is replaced by a set nothing reads.
        rec(G_SITE, site(6), &[(DATED, vec![json!("1990/2000")])]),
        rec(
            G_SITE,
            site(3),
            &[(DATED, vec![json!("[1100,1200]"), json!("1700-21")])],
        ),
        rec(
            G_SITE,
            site(9),
            &[
                (PERIOD, vec![refs(&[BRONZE])]),
                (BUILT, vec![json!("1300-01-01")]),
                (PARISH, vec![links(&[parish(3)])]),
                (DATED, vec![json!("1300/1600")]),
            ],
        ),
        rec(G_WRECK, wreck(4), &[(PERIOD, vec![refs(&[LATE])])]),
        // Parish 2 no longer contains site 5; parish 1 now contains site 9.
        rec(G_PARISH, parish(2), &[(SITES, vec![links(&[])])]),
        rec(G_PARISH, parish(1), &[(SITES, vec![links(&[site(9)])])]),
    ];
    let base = base_head();
    let over = emit("plans-over", &overlay, None, false);
    let duck = DuckReader::open_layers(&[base.as_path(), over.as_path()]).unwrap();
    let specs = every_spec();
    // Two full heads: still the entry table, composed across the layers (site 9
    // and wreck 4 are entry rows of the overlay only).
    assert_eq!(duck.entry_table_is_universe(), Ok(()));
    assert!(default_reads_entry_table(
        &duck,
        &query(G_SITE, None),
        &specs
    ));
    let mut unfiltered = None;
    for (name, q) in plan_queries() {
        let r = assert_plans_agree(&duck, &q, &specs, name);
        if name == "no where" {
            unfiltered = Some(r);
        }
    }
    // And the answer itself, against the fixture table (not only plan vs plan).
    let r = unfiltered.unwrap();
    let base_recs = base_recs();
    let state = compose(&[&base_recs, &overlay]);
    let run = Run::new(&duck);
    let ids = run.ids(&query(G_SITE, None));
    assert_eq!(ids.len(), 9, "the overlay adds site 9");
    assert_eq!(r.total, 9);
    assert_eq!(
        got(&r.facets[0]),
        expected(&ids, |id| id_values(&state, id, PERIOD), |_| true, None),
        "own-value periods"
    );
    assert_eq!(
        got(&r.facets[5]),
        expected(&ids, |id| id_values(&state, id, PARISH), |_| true, None),
        "parishes"
    );
    let period = got(&r.facets[0]).0;
    assert!(
        period.contains(&(BRONZE.to_string(), 2)),
        "site 9 is counted: {period:?}"
    );
    assert!(
        !period.iter().any(|(k, _)| k == EARLY),
        "site 1 changed and site 2 cleared: no early medieval left: {period:?}"
    );
    // The spanning date facet under the overlay: site 4's value cleared, site
    // 6's open end closed, site 3's open start gone, site 9's interval added.
    check_spanning(r.facets.last().unwrap(), &ids, &state, "overlay");
    let counts: Vec<u64> = r
        .facets
        .last()
        .unwrap()
        .buckets
        .iter()
        .map(|b| b.count)
        .collect();
    assert_eq!(counts, vec![1, 1, 2, 3, 1]);
}

/// The one way the entry-table plan differs: a resource the entry table lists
/// but that has NO TILE. The tiles-based plans (and `resolve_ids` /
/// `count_records`) do not see it; the entry-table plan counts it in `total`
/// and as `missing` a value. So the default does not choose the entry table
/// for this head — its entry table has one row more than its manifest counts
/// resources with tiles — and only the override shows the difference.
#[test]
fn the_entry_table_plan_counts_a_resource_with_no_tiles() {
    let bare = site(10);
    let head = emit_with(
        "tileless",
        &base_recs(),
        None,
        true,
        &[
            json!({"resourceinstance": {"resourceinstanceid": bare, "graph_id": G_SITE,
                 "name": "bare", "legacyid": null,
                 "descriptors": {"en": {"name": "bare", "description": "", "map_popup": ""}}},
                "tiles": []}),
        ],
    );
    let duck = DuckReader::open_layers(&[head.as_path()]).unwrap();
    let models = Models::load();
    let (root, linked) = models.around(G_SITE);
    let registry = default_registry();
    let expansion = OntologyExpansion::default();
    let q = query(G_SITE, None);
    let specs = [concept("period"), FacetSpec::Model];
    let why = duck.entry_table_is_universe().unwrap_err();
    // 8 + 1 sites, 3 wrecks, 3 parishes in the entry tables; 14 with tiles.
    assert!(
        why.contains("the entry table has 15 rows") && why.contains("14 resources with tiles"),
        "{why}"
    );
    assert!(!default_reads_entry_table(&duck, &q, &specs));
    let ids = duck
        .resolve_ids_linked_expanding(&q, root, &linked, &registry, &expansion)
        .unwrap();
    assert!(
        !ids.contains(&bare),
        "a resource with no tiles is not in the matching set"
    );
    assert_eq!(ids.len(), 8);

    let default = duck
        .facet_counts_linked_expanding(&q, root, &linked, &registry, &expansion, &specs)
        .unwrap();
    let reference = duck
        .facet_counts_reference_plan(&q, root, &linked, &registry, &expansion, &specs)
        .unwrap();
    assert_eq!(default, reference);
    assert_eq!(
        default.total, 8,
        "the default plan's total is the matching set"
    );

    let entry = duck
        .facet_counts_from_entry_table(&q, root, &linked, &registry, &expansion, &specs)
        .unwrap();
    assert_eq!(entry.total, 9, "the entry table has a row for it");
    assert_eq!(
        entry.facets[0].buckets, default.facets[0].buckets,
        "it has no value"
    );
    assert_eq!(entry.facets[0].missing, default.facets[0].missing + 1);
    assert_eq!(got(&entry.facets[1]), (vec![(G_SITE.to_string(), 9)], 1, 0));

    // With a `where`, the entry-table plan IS the default plan.
    let q = query(
        G_SITE,
        Some(Expr::Not(Box::new(Expr::HasLink {
            path: "parish".into(),
            target: None,
        }))),
    );
    assert_eq!(
        duck.facet_counts_from_entry_table(&q, root, &linked, &registry, &expansion, &specs)
            .unwrap(),
        duck.facet_counts_reference_plan(&q, root, &linked, &registry, &expansion, &specs)
            .unwrap()
    );
}

/// A FULL head under a TIERED one (the tier cuts the `secret` field and the
/// Wreck model). The shorter plans read the composed facet stores with no base
/// set to filter them, so this is where a row the stack excludes would be
/// counted if only the base join had been hiding it. It was not: the facet
/// stores are read by field, a facet over an excluded field is refused before
/// any store is read, and a query addressed to an excluded model is refused.
#[test]
fn the_shorter_plans_hold_over_a_full_head_under_a_tiered_one() {
    let full = base_head();
    let tiered = emit(
        "plans-tiered",
        &base_recs(),
        Some(ros_madair_emit::TierFilter {
            name: "public".into(),
            exclude_nodegroups: HashSet::from([ng(G_SITE, SECRET)]),
            exclude_models: HashSet::from([G_WRECK.to_string()]),
            ..Default::default()
        }),
        false,
    );
    let duck = DuckReader::open_layers(&[full.as_path(), tiered.as_path()]).unwrap();
    assert!(duck.excluded_nodegroups().contains(&ng(G_SITE, SECRET)));
    // One tiered layer in the stack: the default keeps the tile-based base set.
    let why = duck.entry_table_is_universe().unwrap_err();
    assert!(why.contains("layer 1 is a tiered head"), "{why}");
    assert!(!default_reads_entry_table(
        &duck,
        &query(G_SITE, None),
        &[concept("period")]
    ));
    let models = Models::load();
    let (root, linked) = models.around(G_SITE);
    let registry = default_registry();
    let expansion = OntologyExpansion::default();
    // Concept (own values, roll-up, under), ordered (date, number), link.
    let specs: Vec<FacetSpec> = every_spec()
        .into_iter()
        .filter(|s| !matches!(s, FacetSpec::Model))
        .collect();
    let state = compose(&[&base_recs()]);
    for (name, q) in plan_queries() {
        if name == "class, no where" {
            continue; // the class spans the excluded Wreck model: refused, below
        }
        let r = assert_plans_agree(&duck, &q, &specs, name);
        if name == "no where" {
            // The answer is the untiered one for the fields the tier keeps.
            let ids: Vec<String> = (1..=8).map(site).collect();
            assert_eq!(r.total, 8);
            assert_eq!(
                got(&r.facets[0]),
                expected(&ids, |id| id_values(&state, id, PERIOD), |_| true, None)
            );
            assert_eq!(
                got(&r.facets[5]),
                expected(&ids, |id| id_values(&state, id, PARISH), |_| true, None)
            );
            check_spanning(r.facets.last().unwrap(), &ids, &state, "full under tiered");
        }
    }
    // Every plan refuses the excluded field, an excluded model, and a class
    // that ranges over one — the full layer below still holds all three.
    type Plan = fn(
        &DuckReader,
        &Query,
        &StaticGraph,
        &[&StaticGraph],
        &alizarin_core::extension_type_registry::ExtensionTypeRegistry,
        &OntologyExpansion,
        &[FacetSpec],
    ) -> Result<FacetResults, ros_madair_duck::DuckError>;
    let plans: [(&str, Plan); 4] = [
        ("default", DuckReader::facet_counts_linked_expanding),
        ("tiles", DuckReader::facet_counts_from_tiles),
        ("entry table", DuckReader::facet_counts_from_entry_table),
        ("reference", DuckReader::facet_counts_reference_plan),
    ];
    let (wreck_graph, wreck_linked) = models.around(G_WRECK);
    for (plan, run) in plans {
        let e = run(
            &duck,
            &query(G_SITE, None),
            root,
            &linked,
            &registry,
            &expansion,
            &[concept("secret")],
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("denied") && e.contains("out of scope"),
            "{plan}: {e}"
        );
        let e = run(
            &duck,
            &query(G_WRECK, None),
            wreck_graph,
            &wreck_linked,
            &registry,
            &expansion,
            &[concept("era")],
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("denied") && e.contains("excluded model"),
            "{plan}: {e}"
        );
        let e = run(
            &duck,
            &query(by_class(E_SITE), None),
            root,
            &linked,
            &registry,
            &expansion,
            &[FacetSpec::Model],
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("denied") && e.contains("excluded model"),
            "{plan}: {e}"
        );
    }
    // The model facet of the kept model, under every plan.
    for (plan, run) in plans {
        let r = run(
            &duck,
            &query(G_SITE, None),
            root,
            &linked,
            &registry,
            &expansion,
            &[FacetSpec::Model],
        )
        .unwrap_or_else(|e| panic!("{plan}: {e}"));
        assert_eq!(
            got(&r.facets[0]),
            (vec![(G_SITE.to_string(), 8)], 1, 0),
            "{plan}"
        );
    }
}

/// A TIERED head on its own. A field cut can leave an entry row with no tile:
/// sites 5 and 8 have only a label and a period, so cutting both nodegroups
/// leaves them in the entry table and out of the tiles. The default keeps the
/// tile-based set for any tiered head. (The forced entry-table plan agrees here
/// only because the compiler ignores the flag under a field cut.)
#[test]
fn a_tiered_head_keeps_the_tile_based_total() {
    let tiered = emit(
        "tiered-alone",
        &base_recs(),
        Some(ros_madair_emit::TierFilter {
            name: "public".into(),
            exclude_nodegroups: HashSet::from([ng(G_SITE, 0), ng(G_SITE, PERIOD)]),
            ..Default::default()
        }),
        false,
    );
    let duck = DuckReader::open_layers(&[tiered.as_path()]).unwrap();
    let why = duck.entry_table_is_universe().unwrap_err();
    assert!(why.contains("layer 0 is a tiered head"), "{why}");
    let specs = [
        FacetSpec::Ordered {
            field: "height".into(),
            boundaries: vec![quantize_number(10.0, 6).unwrap()],
        },
        link("parish", None),
        FacetSpec::Model,
    ];
    let q = query(G_SITE, None);
    assert!(!default_reads_entry_table(&duck, &q, &specs));
    let r = assert_plans_agree(&duck, &q, &specs, "tiered alone");
    // Sites 5 and 8 had nothing but the cut fields; site 7 keeps `built`.
    let ids = Run::new(&duck).ids(&q);
    assert_eq!(ids.len(), 6, "{ids:?}");
    assert_eq!(
        r.total, 6,
        "the total is the matching set, not the entry rows"
    );
    assert_eq!(
        duck.entry_resource_ids().unwrap().len(),
        14,
        "every record has an entry row"
    );

    // A tier with a MODEL cut only (no field cut, so the compiler would honour
    // the flag): still tiered, still the tiles.
    let model_cut = emit(
        "tiered-model",
        &base_recs(),
        Some(ros_madair_emit::TierFilter {
            name: "no-wrecks".into(),
            exclude_models: HashSet::from([G_WRECK.to_string()]),
            ..Default::default()
        }),
        false,
    );
    let duck = DuckReader::open_layers(&[model_cut.as_path()]).unwrap();
    assert!(duck
        .entry_table_is_universe()
        .unwrap_err()
        .contains("tiered head"));
    assert!(!default_reads_entry_table(&duck, &q, &specs));
    assert_eq!(assert_plans_agree(&duck, &q, &specs, "model cut").total, 8);
    assert_eq!(
        duck.entry_resource_ids().unwrap().len(),
        11,
        "the wrecks have no entry row"
    );
}

/// An OFFLINE SLICE: its entry table also lists the reference-grade resources
/// (the 2-hop targets), which have no tiles. Seeded on site 4 (the only site
/// with a geometry): parish 2 comes in full grade (site 4 links to it), and
/// sites 3 and 5 as references (site 3 links to parish 2, parish 2 to site 5).
/// The default keeps the tile-based base set for a slice, so its total is the
/// matching set; the forced entry-table plan counts the two references.
#[test]
fn a_slice_keeps_the_tile_based_total() {
    use ros_madair_duck::{export_offline_layers, LayerSpec};
    let mut recs = base_recs();
    let at = |lng: f64, lat: f64| {
        json!({"type": "FeatureCollection", "features": [{"type": "Feature", "properties": {},
               "geometry": {"type": "Point", "coordinates": [lng, lat]}}]})
    };
    recs.iter_mut()
        .find(|r| r.id == site(4))
        .unwrap()
        .fields
        .insert(PLACE, vec![at(0.0, 0.0)]);
    let head = emit("slice-src", &recs, None, false);
    // The source is a full head: the entry table.
    let full = DuckReader::open_layers(&[head.as_path()]).unwrap();
    assert_eq!(full.entry_table_is_universe(), Ok(()));

    let out = scratch("slice-out");
    let cut = export_offline_layers(
        &[LayerSpec::Local(head.clone())],
        [-1.0, -1.0, 1.0, 1.0],
        100,
        100,
        &out,
    )
    .expect("export");
    assert_eq!(
        (cut.seed, cut.hop1, cut.refs),
        (1, 1, 2),
        "site 4; parish 2; sites 3 and 5"
    );

    let specs = [
        concept("period"),
        FacetSpec::Ordered {
            field: "height".into(),
            boundaries: vec![quantize_number(10.0, 6).unwrap()],
        },
        link("parish", None),
        link(by_property(P_WITHIN), None),
        FacetSpec::Model,
    ];
    let layer_dirs: Vec<&std::path::Path> = cut.layer_dirs.iter().map(|p| p.as_path()).collect();
    // Named by its root, and by its layer directory.
    for (how, dirs) in [("root", vec![out.as_path()]), ("layer dir", layer_dirs)] {
        let duck = DuckReader::open_layers(&dirs).unwrap();
        let why = duck.entry_table_is_universe().unwrap_err();
        assert!(why.contains("layer 0 is an offline slice"), "{how}: {why}");
        for (name, q) in plan_queries() {
            if name == "concept filter" {
                continue; // needs the catalog, which this head does not carry
            }
            assert!(
                !default_reads_entry_table(&duck, &q, &specs),
                "{how}: {name}"
            );
            let r = assert_default_agrees(&duck, &q, &specs, &format!("{how}: {name}"));
            if name == "no where" {
                assert_eq!(Run::new(&duck).ids(&q), vec![site(4)], "{how}");
                assert_eq!(r.total, 1, "{how}: site 4 is the one Site with tiles");
                assert_eq!(
                    got(&r.facets[4]),
                    (vec![(G_SITE.to_string(), 1)], 1, 0),
                    "{how}"
                );
                // What the default would have said from the entry table.
                let models = Models::load();
                let (root, linked) = models.around(G_SITE);
                let entry = duck
                    .facet_counts_from_entry_table(
                        &q,
                        root,
                        &linked,
                        &default_registry(),
                        &OntologyExpansion::default(),
                        &specs[..3],
                    )
                    .unwrap();
                assert_eq!(entry.total, 3, "{how}: site 4 and the two references");
            }
        }
    }

    // A full head UNDER the slice: one slice layer is enough to fall back.
    let duck = DuckReader::open_layers(&[head.as_path(), out.as_path()]).unwrap();
    let why = duck.entry_table_is_universe().unwrap_err();
    assert!(why.contains("layer 1 is an offline slice"), "{why}");
    let q = query(G_SITE, None);
    assert!(!default_reads_entry_table(&duck, &q, &specs));
    assert_eq!(
        assert_plans_agree(&duck, &q, &specs, "full under slice").total,
        8
    );
}

/// A reader opened from a bare glob read no manifest: the default is the
/// tile-based base set, and the entry table is there for the caller who knows.
#[test]
fn a_glob_opened_reader_keeps_the_tile_based_total() {
    let head = base_head();
    let glob = format!("{}/tiles_*.parquet", head.display());
    let duck = DuckReader::open_with(&glob, ros_madair_duck::SpatialSource::None).unwrap();
    let why = duck.entry_table_is_universe().unwrap_err();
    assert!(why.contains("no layer with a judged manifest"), "{why}");
    let specs = [concept("period"), FacetSpec::Model];
    let q = query(G_SITE, None);
    assert!(!default_reads_entry_table(&duck, &q, &specs));
    assert_eq!(assert_plans_agree(&duck, &q, &specs, "glob").total, 8);
}

/// The same rule over HTTP: a full head and a full overlay take the entry
/// table, a tiered layer in the stack does not, and every plan agrees with the
/// reference plan either way. Needs `python3` and DuckDB's `httpfs` extension:
/// `cargo test --release -p ros-madair-duck --test it facets:: -- --ignored`.
#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_the_default_base_set_follows_the_judged_manifests() {
    let overlay = vec![
        rec(G_SITE, site(2), &[(PERIOD, vec![refs(&[])])]),
        rec(G_SITE, site(9), &[(PERIOD, vec![refs(&[BRONZE])])]),
    ];
    let tier = ros_madair_emit::TierFilter {
        name: "public".into(),
        exclude_models: HashSet::from([G_WRECK.to_string()]),
        ..Default::default()
    };
    let base = trust_fixture::Server::start(&emit("http-u-base", &base_recs(), None, false));
    let over = trust_fixture::Server::start(&emit("http-u-over", &overlay, None, false));
    let tiered =
        trust_fixture::Server::start(&emit("http-u-tier", &base_recs(), Some(tier), false));
    let specs = [
        concept("period"),
        link("parish", None),
        link(by_property(P_WITHIN), None),
        FacetSpec::Model,
    ];
    let q = query(G_SITE, None);

    let one = DuckReader::open_http(&base.url).unwrap();
    assert_eq!(one.entry_table_is_universe(), Ok(()));
    assert!(default_reads_entry_table(&one, &q, &specs));
    assert_eq!(
        assert_plans_agree(&one, &q, &specs, "http, one head").total,
        8
    );

    let two = DuckReader::open_http_layers(&[base.url.as_str(), over.url.as_str()]).unwrap();
    assert_eq!(two.entry_table_is_universe(), Ok(()));
    assert!(default_reads_entry_table(&two, &q, &specs));
    assert_eq!(
        assert_plans_agree(&two, &q, &specs, "http, base + overlay").total,
        9
    );

    let alone = DuckReader::open_http(&tiered.url).unwrap();
    assert!(alone
        .entry_table_is_universe()
        .unwrap_err()
        .contains("layer 0 is a tiered head"));
    assert!(!default_reads_entry_table(&alone, &q, &specs));
    assert_eq!(
        assert_plans_agree(&alone, &q, &specs, "http, tiered").total,
        8
    );

    let stacked = DuckReader::open_http_layers(&[base.url.as_str(), tiered.url.as_str()]).unwrap();
    assert!(stacked
        .entry_table_is_universe()
        .unwrap_err()
        .contains("layer 1 is a tiered head"));
    assert!(!default_reads_entry_table(&stacked, &q, &specs));
    assert_eq!(
        assert_plans_agree(&stacked, &q, &specs, "http, full under tiered").total,
        8
    );
}
