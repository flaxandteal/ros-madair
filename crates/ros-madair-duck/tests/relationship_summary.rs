// SPDX-License-Identifier: AGPL-3.0-or-later
//! **The ontology-keyed relationship summary** (`summary.parquet`, FORMAT_VERSION 7).
//!
//! Every head carries one row per (link field, observed target model) with the
//! field's ontology triple and counts; `DuckReader` loads it at open and answers
//! `relationships` / `can_reach` / `fan_out` / `fan_in` / `fields_for` from it
//! without reading an edge. Each test here emits a small multi-model head through
//! the real emitter and checks the summary against the equivalent FULL query —
//! SQL over the head's edge and resource files, and the engine's own
//! property/class-addressed queries.
//!
//! The corpus: Event and Survey both record who carried the work out (CIDOC P14)
//! under different aliases, targeting Persons and Organisations; Survey also has
//! an `assistant`; a Person is a `member_of` an Organisation.

use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::{
    DuckReader, FanStats, FieldBand, ModelSummary, OntologyExpansion, PathShape, Reach, ShapeStep,
    SummaryAnswer, SummaryRow,
};
use ros_madair_handlers::default_registry;
use ros_madair_query::{by_class, by_property, Expr, FieldRef, Measure, ModelRef, Query};
use serde_json::{json, Value};

const P14: &str = "http://www.cidoc-crm.org/cidoc-crm/P14_carried_out_by";
const P11: &str = "http://www.cidoc-crm.org/cidoc-crm/P11_had_participant";
const ASSISTED: &str = "https://example.org/onto#assisted_by";
const P107I: &str = "http://www.cidoc-crm.org/cidoc-crm/P107i_is_current_or_former_member_of";
const E5: &str = "http://www.cidoc-crm.org/cidoc-crm/E5_Event";
const E7: &str = "http://www.cidoc-crm.org/cidoc-crm/E7_Activity";
const E13: &str = "http://www.cidoc-crm.org/cidoc-crm/E13_Attribute_Assignment";
const E21: &str = "http://www.cidoc-crm.org/cidoc-crm/E21_Person";
const E39: &str = "http://www.cidoc-crm.org/cidoc-crm/E39_Actor";
const E74: &str = "http://www.cidoc-crm.org/cidoc-crm/E74_Group";

const G_EVENT: &str = "e0000000-0000-4000-8000-0000000000a0";
const G_SURVEY: &str = "50000000-0000-4000-8000-0000000000a0";
const G_PERSON: &str = "c0000000-0000-4000-8000-0000000000a0";
const G_ORG: &str = "a0000000-0000-4000-8000-0000000000a0";

const EV1: &str = "0e000000-0000-4000-8000-000000000001";
const EV2: &str = "0e000000-0000-4000-8000-000000000002";
const EV3: &str = "0e000000-0000-4000-8000-000000000003";
const S1: &str = "05000000-0000-4000-8000-000000000001";
const S2: &str = "05000000-0000-4000-8000-000000000002";
const S3: &str = "05000000-0000-4000-8000-000000000003";
const P1: &str = "0c000000-0000-4000-8000-000000000001";
const P2: &str = "0c000000-0000-4000-8000-000000000002";
const P3: &str = "0c000000-0000-4000-8000-000000000003";
const P4: &str = "0c000000-0000-4000-8000-000000000004";
const O1: &str = "0a000000-0000-4000-8000-000000000001";
const O2: &str = "0a000000-0000-4000-8000-000000000002";
/// A resource id no head here carries: a link to it is an EXTERNAL target.
const GHOST: &str = "0f000000-0000-4000-8000-00000000dead";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-summary-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Node / nodegroup ids of a model's field: `<graph prefix><n>…`.
fn ng(graph: &str, n: u8) -> String {
    format!("{}{n}00000-0000-4000-8000-00000000000a", &graph[..2])
}
fn nid(graph: &str, n: u8) -> String {
    format!("{}{n}00000-0000-4000-8000-00000000000b", &graph[..2])
}

/// A model: root of `classes`, a `label` string field (field 0), and link fields
/// `(alias, property)` as fields 1.. — each its own nodegroup. When `annotated`,
/// a link field's group node (its parent, the DOMAIN of its triple) is an `E13`
/// and the link node itself (the RANGE) an `E39`; otherwise the model carries no
/// ontology annotation at all.
fn model(graph: &str, name: &str, classes: &[&str], links: &[(&str, Option<&str>)]) -> Value {
    let annotated = !classes.is_empty();
    let root_id = format!("{}f00000-0000-4000-8000-0000000000a1", &graph[..2]);
    let mut root = json!({"nodeid": root_id, "name": name, "alias": name.to_lowercase(),
                          "datatype": "semantic", "graph_id": graph, "istopnode": true});
    if annotated {
        root["ontologyclass"] = json!(classes);
    }
    let node = |id: String,
                group: String,
                alias: &str,
                dt: &str,
                collector: bool,
                prop: Option<&str>,
                class: Option<&str>| {
        let mut n = json!({"nodeid": id, "nodegroup_id": group, "name": alias, "alias": alias,
               "datatype": dt, "graph_id": graph, "istopnode": false, "is_collector": collector,
               "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0,
               "parentproperty": prop});
        if let Some(class) = class {
            n["ontologyclass"] = json!([class]);
        }
        n
    };
    let mut nodes = vec![root];
    let mut nodegroups = vec![];
    let mut edges = vec![];
    let mut field = |n: u8, alias: &str, dt: &str, prop: Option<&str>, link: bool| {
        let (domain, range) = if link && annotated {
            (Some(E13), Some(E39))
        } else {
            (None, None)
        };
        nodes.push(node(
            ng(graph, n),
            ng(graph, n),
            &format!("{alias}_group"),
            "semantic",
            true,
            None,
            domain,
        ));
        nodes.push(node(
            nid(graph, n),
            ng(graph, n),
            alias,
            dt,
            false,
            prop,
            range,
        ));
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
    field(0, "label", "string", None, false);
    for (i, (alias, prop)) in links.iter().enumerate() {
        field(i as u8 + 1, alias, "resource-instance-list", *prop, true);
    }
    json!({"graph": [{"graphid": graph, "name": name, "root": nodes[0].clone(),
                      "nodes": nodes, "nodegroups": nodegroups, "edges": edges}]})
}

/// The four models, annotated or (the benchmark corpus's situation) not at all.
fn graphs(annotated: bool) -> Vec<(&'static str, Value)> {
    let c = |classes: &'static [&'static str]| -> &'static [&'static str] {
        if annotated {
            classes
        } else {
            &[]
        }
    };
    let p = |property: &'static str| annotated.then_some(property);
    vec![
        (
            G_EVENT,
            // Typed under two classes: an Event that is also an Activity.
            model(
                G_EVENT,
                "Event",
                c(&[E5, E7]),
                &[("carried_out_by", p(P14))],
            ),
        ),
        (
            G_SURVEY,
            model(
                G_SURVEY,
                "Survey",
                c(&[E7]),
                &[("surveyor", p(P14)), ("assistant", p(ASSISTED))],
            ),
        ),
        (
            G_PERSON,
            model(G_PERSON, "Person", c(&[E21]), &[("member_of", p(P107I))]),
        ),
        (G_ORG, model(G_ORG, "Organisation", c(&[E74]), &[])),
    ]
}

/// A resource: its label tile plus one link tile per `(field number, targets)`.
fn resource(graph: &str, r: &str, links: &[(u8, &[&str])]) -> Value {
    let mut tiles = vec![json!({
        "tileid": format!("1{}", &r[1..]), "nodegroup_id": ng(graph, 0), "parenttile_id": null,
        "resourceinstance_id": r, "sortorder": 0, "provisionaledits": null,
        "data": {nid(graph, 0): {"en": {"value": r, "direction": "ltr"}}}})];
    for (i, (field, targets)) in links.iter().enumerate() {
        let refs: Vec<Value> = targets.iter().map(|t| json!({"resourceId": t})).collect();
        tiles.push(json!({
            "tileid": format!("{}{}", i + 2, &r[1..]), "nodegroup_id": ng(graph, *field),
            "parenttile_id": null, "resourceinstance_id": r, "sortorder": 0,
            "provisionaledits": null,
            "data": {nid(graph, *field): refs}}));
    }
    json!({"resourceinstance": {"resourceinstanceid": r, "graph_id": graph, "name": r, "legacyid": null,
            "descriptors": {"en": {"name": r, "description": "", "map_popup": ""}}}, "tiles": tiles})
}

/// Emit a head from `(model slug, resources)` over the given graphs.
fn emit_with(tag: &str, graphs: Vec<(&str, Value)>, data: Vec<(&str, Vec<Value>)>) -> PathBuf {
    emit_tiered(tag, graphs, data, None)
}
/// As [`emit_with`], optionally through a tier (field / row / model cut).
fn emit_tiered(
    tag: &str,
    graphs: Vec<(&str, Value)>,
    data: Vec<(&str, Vec<Value>)>,
    tier: Option<&ros_madair_emit::TierFilter>,
) -> PathBuf {
    let dir = scratch(&format!("{tag}-in"));
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    for (g, v) in graphs {
        std::fs::write(
            dir.join("graphs").join(format!("{g}.json")),
            serde_json::to_vec(&v).unwrap(),
        )
        .unwrap();
    }
    for (slug, rs) in data {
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
        &std::collections::HashMap::new(),
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    )
    .expect("emit");
    out
}
fn emit(tag: &str, data: Vec<(&str, Vec<Value>)>) -> PathBuf {
    emit_with(tag, graphs(true), data)
}

/// The base corpus.
///
/// - EV1 carried out by P1; EV2 by O1; EV3 by a resource this head does not carry.
/// - S1 surveyed by P2 and P3 (one tile, two targets); S2 by O1 and by P2.
/// - P1 and P2 are members of O2. P3, P4, O1 link nowhere.
/// - Nobody has an `assistant`.
fn base_data() -> Vec<(&'static str, Vec<Value>)> {
    vec![
        (
            "event",
            vec![
                resource(G_EVENT, EV1, &[(1, &[P1])]),
                resource(G_EVENT, EV2, &[(1, &[O1])]),
                resource(G_EVENT, EV3, &[(1, &[GHOST])]),
            ],
        ),
        (
            "survey",
            vec![
                resource(G_SURVEY, S1, &[(1, &[P2, P3])]),
                resource(G_SURVEY, S2, &[(1, &[O1, P2])]),
            ],
        ),
        (
            "person",
            vec![
                resource(G_PERSON, P1, &[(1, &[O2])]),
                resource(G_PERSON, P2, &[(1, &[O2])]),
                resource(G_PERSON, P3, &[]),
                resource(G_PERSON, P4, &[]),
            ],
        ),
        (
            "org",
            vec![resource(G_ORG, O1, &[]), resource(G_ORG, O2, &[])],
        ),
    ]
}
fn base() -> PathBuf {
    emit("base", base_data())
}

// ---- the full queries the summary is checked against ------------------------

/// A plain DuckDB connection (no reader) over nothing — for SQL straight over a
/// head's files.
fn sql() -> duckdb::Connection {
    duckdb::Connection::open_in_memory().unwrap()
}

/// What a summary says about one (field, target model), reduced to the columns a
/// full query can recompute: `(src_node, tgt_graph, edge_count, src_count,
/// tgt_count, max_out, max_in)`.
type Counts = (String, Option<String>, u64, u64, u64, u64, u64);

fn counts_of(rows: &[SummaryRow]) -> Vec<Counts> {
    let mut v: Vec<Counts> = rows
        .iter()
        .map(|r| {
            (
                r.src_node.clone(),
                r.tgt_graph.clone(),
                r.edge_count,
                r.src_count,
                r.tgt_count,
                r.max_out,
                r.max_in,
            )
        })
        .collect();
    v.sort();
    v
}

/// The same figures by FULL query over the edge and resource files matched by
/// `edges` / `resources` globs: every edge row read, each target looked up.
fn counts_by_full_query(edges: &str, resources: &str) -> Vec<Counts> {
    let con = sql();
    let mut stmt = con
        .prepare(&format!(
            "WITH e AS (
               SELECT e.src_node, e.src_resource, e.target_resource, r.graph_id AS tgt_graph
               FROM read_parquet('{edges}') e
               LEFT JOIN read_parquet('{resources}') r ON r.resource_id = e.target_resource)
             SELECT src_node, tgt_graph, count(*), count(DISTINCT src_resource),
                    count(DISTINCT target_resource),
                    (SELECT max(n) FROM (SELECT count(*) AS n FROM e x
                       WHERE x.src_node = e.src_node
                         AND x.tgt_graph IS NOT DISTINCT FROM e.tgt_graph
                       GROUP BY x.src_resource)),
                    (SELECT max(n) FROM (SELECT count(*) AS n FROM e x
                       WHERE x.src_node = e.src_node
                         AND x.tgt_graph IS NOT DISTINCT FROM e.tgt_graph
                       GROUP BY x.target_resource))
             FROM e GROUP BY src_node, tgt_graph"
        ))
        .unwrap();
    let mut v: Vec<Counts> = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, i64>(2)? as u64,
                r.get::<_, i64>(3)? as u64,
                r.get::<_, i64>(4)? as u64,
                r.get::<_, i64>(5)? as u64,
                r.get::<_, i64>(6)? as u64,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    v.sort();
    v
}
/// `(graph id, resources)` by FULL query over a head's resource files.
fn resources_by_model(dir: &Path) -> Vec<(String, u64)> {
    let con = sql();
    let mut stmt = con
        .prepare(&format!(
            "SELECT graph_id, count(DISTINCT resource_id) FROM read_parquet('{}')
             GROUP BY graph_id ORDER BY graph_id",
            dir.join("resources_*.parquet").display()
        ))
        .unwrap();
    let rows = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    rows
}
/// `(graph id, summed resource count)` of the models that have resources.
fn populated(models: &[ModelSummary]) -> Vec<(String, u64)> {
    models
        .iter()
        .filter(|m| m.resource_count() > 0)
        .map(|m| (m.graph_id.clone(), m.resource_count()))
        .collect()
}
fn model_of<'a>(models: &'a [ModelSummary], graph: &str) -> &'a ModelSummary {
    models
        .iter()
        .find(|m| m.graph_id == graph)
        .unwrap_or_else(|| panic!("no model row for {graph}"))
}
fn head_counts(dir: &Path) -> Vec<Counts> {
    counts_by_full_query(
        dir.join("edges_*.parquet").to_str().unwrap(),
        dir.join("resources_*.parquet").to_str().unwrap(),
    )
}

/// One scalar by SQL over a head's edge files joined to its resource files
/// (`e` = edges, `s` / `t` = the source's / target's resource row).
fn edge_scalar(dir: &Path, select: &str, filter: &str) -> u64 {
    let n: i64 = sql()
        .query_row(
            &format!(
                "SELECT {select} FROM read_parquet('{e}') e
                 JOIN read_parquet('{r}') s ON s.resource_id = e.src_resource
                 LEFT JOIN read_parquet('{r}') t ON t.resource_id = e.target_resource
                 WHERE {filter}",
                e = dir.join("edges_*.parquet").display(),
                r = dir.join("resources_*.parquet").display(),
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    n as u64
}

fn load_graphs(annotated: bool) -> Vec<StaticGraph> {
    graphs(annotated)
        .into_iter()
        .map(|(_, v)| {
            let mut g: StaticGraph = serde_json::from_value(v["graph"][0].clone()).unwrap();
            g.build_indices();
            g
        })
        .collect()
}

/// The engine's answer: ids of `model` (a graph id or `by_class`) matching `w`,
/// with `scope` as the graph in hand.
fn engine_ids(duck: &DuckReader, scope: &str, model: impl Into<ModelRef>, w: Expr) -> Vec<String> {
    let all = load_graphs(true);
    let root = all.iter().find(|g| g.graphid == scope).unwrap();
    let linked: Vec<&StaticGraph> = all.iter().filter(|g| g.graphid != scope).collect();
    let query = Query {
        model: model.into(),
        r#where: Some(w),
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let mut v = duck
        .resolve_ids_linked_expanding(
            &query,
            root,
            &linked,
            &default_registry(),
            &OntologyExpansion::default(),
        )
        .expect("engine query");
    v.sort();
    v
}
fn everything() -> Box<Expr> {
    Box::new(Expr::All(vec![]))
}
/// "its `path` link points at a `model` record matching `w`".
fn on_link(path: impl Into<FieldRef>, model: impl Into<ModelRef>, w: Box<Expr>) -> Expr {
    Expr::OnLink {
        path: path.into(),
        model: model.into(),
        r#where: w,
    }
}

fn known<T>(answer: SummaryAnswer<T>) -> T {
    match answer {
        SummaryAnswer::Known(v) => v,
        SummaryAnswer::Unknown { .. } => panic!("expected a complete summary answer"),
    }
}
fn open_glob(dir: &Path) -> DuckReader {
    DuckReader::open(dir.join("tiles_*.parquet").to_str().unwrap()).expect("open")
}
fn open_layers(dirs: &[&Path]) -> DuckReader {
    DuckReader::open_layers(dirs).expect("open_layers")
}
fn shape(start: Option<&str>, steps: &[ShapeStep]) -> PathShape {
    PathShape {
        start_class: start.map(str::to_string),
        steps: steps.to_vec(),
    }
}
fn strs(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| s.to_string()).collect()
}
fn row<'a>(rows: &'a [SummaryRow], src_node: &str, tgt_graph: Option<&str>) -> &'a SummaryRow {
    rows.iter()
        .find(|r| r.src_node == src_node && r.tgt_graph.as_deref() == tgt_graph)
        .unwrap_or_else(|| panic!("no summary row for {src_node} -> {tgt_graph:?}"))
}

// ---- emit ---------------------------------------------------------------------

/// The head carries `summary.parquet`, the manifest lists it with its hash like
/// any other artifact, and its rows are the full edge query's answer — with the
/// ontology triple the models declare.
#[test]
fn the_head_carries_a_summary_that_matches_its_edges() {
    let head = base();

    let manifest: ros_madair_format::Manifest =
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.format_version, 8);
    assert_eq!(ros_madair_format::FORMAT_VERSION, 8);
    let listed = manifest
        .artifacts
        .iter()
        .find(|a| a.path == "summary.parquet")
        .expect("summary.parquet is a listed artifact");
    let bytes = std::fs::read(head.join("summary.parquet")).unwrap();
    let hashed = ros_madair_format::ArtifactEntry::hashed("summary.parquet".into(), &bytes);
    assert_eq!(
        (listed.bytes, &listed.sha256),
        (hashed.bytes, &hashed.sha256),
        "listed with its own size and sha256"
    );

    for duck in [open_glob(&head), open_layers(&[head.as_path()])] {
        assert!(duck.summary_unknown_layers().is_empty());
        let rows = known(duck.relationships(None, None, None));
        // Six (field, target model) pairs: carried_out_by -> Person / Org /
        // external, surveyor -> Person / Org, member_of -> Org. No assistant row.
        assert_eq!(rows.len(), 6);
        assert_eq!(counts_of(&rows), head_counts(&head));
        assert!(rows.iter().all(|r| r.layer == 0));

        // surveyor -> Person: S1 -> {P2, P3}, S2 -> {P2}.
        let r = row(&rows, &nid(G_SURVEY, 1), Some(G_PERSON));
        assert_eq!(r.src_graph, G_SURVEY);
        assert_eq!(r.src_nodegroup, ng(G_SURVEY, 1));
        assert_eq!(r.src_model_class, strs(&[E7]));
        assert_eq!(
            r.domain_class,
            strs(&[E13]),
            "the field's PARENT node, not the root"
        );
        assert_eq!(r.property.as_deref(), Some(P14));
        assert_eq!(r.properties, strs(&[P14]));
        assert_eq!(r.range_class, strs(&[E39]), "the field's own node");
        assert_eq!(
            r.tgt_model_class,
            strs(&[E21]),
            "observed, narrower than the range"
        );
        assert_eq!(
            (r.edge_count, r.src_count, r.tgt_count, r.max_out, r.max_in),
            (3, 2, 2, 2, 2)
        );

        // A two-class model keeps both; an external target has no graph or class.
        let ext = row(&rows, &nid(G_EVENT, 1), None);
        assert_eq!(ext.src_model_class, strs(&[E5, E7]));
        assert!(ext.is_external() && ext.tgt_model_class.is_empty());
        assert_eq!((ext.edge_count, ext.src_count, ext.tgt_count), (1, 1, 1));
    }

    // On disk: an external target is NULL / NULL, never an empty class list.
    let (ext_null, in_layer_null): (i64, i64) = sql()
        .query_row(
            &format!(
                "SELECT count(*) FILTER (tgt_graph IS NULL AND tgt_model_class IS NULL),
                        count(*) FILTER (tgt_graph IS NOT NULL AND tgt_model_class IS NULL)
                 FROM read_parquet('{}') WHERE src_node IS NOT NULL",
                head.join("summary.parquet").display()
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((ext_null, in_layer_null), (1, 0));
}

/// Emitting the same input twice writes the same summary bytes (it is inside the
/// snapshot id, so it must be reproducible).
#[test]
fn the_summary_is_deterministic() {
    let (a, b) = (emit("det-a", base_data()), emit("det-b", base_data()));
    assert_eq!(
        std::fs::read(a.join("summary.parquet")).unwrap(),
        std::fs::read(b.join("summary.parquet")).unwrap()
    );
}

/// A head with no link edges still carries a valid, empty summary — so "no
/// relationships" is a KNOWN answer, distinct from a head with no summary.
#[test]
fn a_head_with_no_link_edges_gets_an_empty_summary() {
    let head = emit(
        "nolinks",
        vec![(
            "org",
            vec![resource(G_ORG, O1, &[]), resource(G_ORG, O2, &[])],
        )],
    );
    let (rows, columns): (i64, i64) = sql()
        .query_row(
            &format!(
                "SELECT (SELECT count(*) FROM read_parquet('{p}')),
                        (SELECT count(*) FROM (DESCRIBE SELECT * FROM read_parquet('{p}')))",
                p = head.join("summary.parquet").display()
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    // No relationship rows; one model row per declared model (all four graphs
    // were supplied, only Organisation has resources); the full 16-column schema.
    assert_eq!((rows, columns), (4, 16));

    let duck = open_layers(&[head.as_path()]);
    assert_eq!(
        duck.relationships(None, None, None),
        SummaryAnswer::Known(vec![])
    );
    assert_eq!(duck.can_reach(&shape(None, &[ShapeStep::any()])), Reach::No);
    assert_eq!(duck.fan_out(&nid(G_PERSON, 1)), SummaryAnswer::Known(None));
    let models = known(duck.models(None));
    assert_eq!(models.len(), 4);
    assert_eq!(populated(&models), [(G_ORG.to_string(), 2)]);
    assert_eq!(model_of(&models, G_PERSON).resource_counts, [(0, 0)]);
}

/// Model rows: every model the head declares, with its classes and resource
/// count — and no relationship-facing call ever returns one.
#[test]
fn models_are_declared_with_or_without_edges() {
    let head = base();
    let duck = open_layers(&[head.as_path()]);
    let models = known(duck.models(None));
    let ids: Vec<&str> = models.iter().map(|m| m.graph_id.as_str()).collect();
    assert_eq!(
        ids,
        [G_SURVEY, G_ORG, G_PERSON, G_EVENT],
        "ordered by graph id"
    );
    // Resource counts are the full query over the resource files.
    assert_eq!(populated(&models), resources_by_model(&head));
    assert_eq!(
        model_of(&models, G_ORG).classes,
        strs(&[E74]),
        "no edges leave an Org"
    );
    assert_eq!(model_of(&models, G_EVENT).classes, strs(&[E5, E7]));
    assert_eq!(model_of(&models, G_EVENT).resource_counts, [(0, 3)]);

    // By class, exact and through the caller's expansion map.
    let of = |models: Vec<ModelSummary>| -> Vec<String> {
        models.into_iter().map(|m| m.graph_id).collect()
    };
    assert_eq!(of(known(duck.models(Some(E7)))), [G_SURVEY, G_EVENT]);
    assert!(known(duck.models(Some(E39))).is_empty());
    let mut x = OntologyExpansion::default();
    x.sub_classes
        .insert(E39.into(), vec![E21.into(), E74.into()]);
    assert_eq!(
        of(known(duck.models_expanding(Some(E39), &x))),
        [G_ORG, G_PERSON]
    );

    // On disk a model row has NULL in every relationship column; the reader's
    // relationship calls see none of them.
    let (model_rows, clean): (i64, i64) = sql()
        .query_row(
            &format!(
                "SELECT count(*) FILTER (src_node IS NULL),
                        count(*) FILTER (src_node IS NULL AND src_nodegroup IS NULL
                          AND domain_class IS NULL AND property IS NULL AND properties IS NULL
                          AND range_class IS NULL AND tgt_graph IS NULL
                          AND tgt_model_class IS NULL AND edge_count IS NULL
                          AND src_count IS NULL AND tgt_count IS NULL AND max_out IS NULL
                          AND max_in IS NULL AND resource_count IS NOT NULL)
                 FROM read_parquet('{}')",
                head.join("summary.parquet").display()
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((model_rows, clean), (4, 4));
    let rows = known(duck.relationships(None, None, None));
    assert_eq!(rows.len(), 6);
    assert!(rows
        .iter()
        .all(|r| !r.src_node.is_empty() && r.edge_count > 0));
    assert!(known(duck.relationships(Some(E74), None, None)).is_empty());
    assert_eq!(duck.fan_out(""), SummaryAnswer::Known(None));
    assert_eq!(duck.fan_in(""), SummaryAnswer::Known(None));
}

/// The tier cut reaches the summary: a withheld field group has no row, a
/// withheld resource is not counted (as a source, a target, or a resource), and a
/// model excluded wholesale is not declared.
#[test]
fn a_tiered_head_summarises_only_what_it_carries() {
    let everyone = [EV1, EV2, EV3, S1, S2, P1, P3, P4, O1, O2]; // not P2
    let tier = ros_madair_emit::TierFilter {
        name: "cut".into(),
        exclude_nodegroups: [ng(G_SURVEY, 1)].into_iter().collect(),
        exclude_models: Default::default(),
        include_resources: Some(everyone.iter().map(|s| s.to_string()).collect()),
    };
    let head = emit_tiered("tier", graphs(true), base_data(), Some(&tier));
    let duck = open_layers(&[head.as_path()]);
    let rows = known(duck.relationships(None, None, None));
    // The summary is the full query over the files the tiered head carries.
    assert_eq!(counts_of(&rows), head_counts(&head));
    // The surveyor group was withheld: no row, no band, no fan statistics.
    assert!(rows.iter().all(|r| r.src_node != nid(G_SURVEY, 1)));
    assert!(rows.iter().all(|r| r.src_graph != G_SURVEY));
    assert_eq!(
        known(duck.fields_for(P14, None)).len(),
        1,
        "only Event's field"
    );
    assert_eq!(duck.fan_out(&nid(G_SURVEY, 1)), SummaryAnswer::Known(None));
    // P2 was withheld: member_of counts P1 -> O2 only.
    let member = row(&rows, &nid(G_PERSON, 1), Some(G_ORG));
    assert_eq!(
        (member.edge_count, member.src_count, member.tgt_count),
        (1, 1, 1)
    );
    // Resource counts exclude the cut; Survey is still declared (it has resources).
    let models = known(duck.models(None));
    assert_eq!(populated(&models), resources_by_model(&head));
    assert_eq!(model_of(&models, G_PERSON).resource_counts, [(0, 3)]);
    assert_eq!(model_of(&models, G_SURVEY).resource_counts, [(0, 2)]);

    // A model excluded wholesale is not declared, and the links INTO it are cut
    // (their targets are records of the input, so their model is known): no
    // row reaches it, named or as "not in this head". A target that really is
    // outside the head keeps its external row.
    let tier = ros_madair_emit::TierFilter {
        name: "no-orgs".into(),
        exclude_nodegroups: Default::default(),
        exclude_models: [G_ORG.to_string()].into_iter().collect(),
        include_resources: None,
    };
    let head = emit_tiered("tier-model", graphs(true), base_data(), Some(&tier));
    let duck = open_layers(&[head.as_path()]);
    let models = known(duck.models(None));
    assert!(models.iter().all(|m| m.graph_id != G_ORG));
    assert_eq!(models.len(), 3);
    let rows = known(duck.relationships(None, None, None));
    assert_eq!(counts_of(&rows), head_counts(&head));
    assert!(rows.iter().all(|r| r.tgt_graph.as_deref() != Some(G_ORG)));
    assert!(
        rows.iter().all(|r| r.src_node != nid(G_PERSON, 1)),
        "member_of -> Org only: {rows:?}"
    );
    let untiered = known(open_layers(&[base().as_path()]).relationships(None, None, None));
    let outside = row(&rows, &nid(G_EVENT, 1), None);
    assert!(outside.is_external());
    assert_eq!(
        outside.edge_count,
        row(&untiered, &nid(G_EVENT, 1), None).edge_count
    );
}

// ---- reader calls vs the full query ---------------------------------------------

#[test]
fn relationships_agree_with_the_full_query() {
    let head = base();
    let duck = open_layers(&[head.as_path()]);

    // "How are activities related to people here" via P14: both models' fields.
    let rows = known(duck.relationships(Some(E7), Some(P14), Some(E21)));
    let fields: Vec<&str> = rows.iter().map(|r| r.src_node.as_str()).collect();
    assert_eq!(fields, [nid(G_SURVEY, 1), nid(G_EVENT, 1)]);
    let p14_fields = format!("('{}', '{}')", nid(G_EVENT, 1), nid(G_SURVEY, 1));
    assert_eq!(
        rows.iter().map(|r| r.edge_count).sum::<u64>(),
        edge_scalar(
            &head,
            "count(*)",
            &format!("e.src_node IN {p14_fields} AND t.graph_id = '{G_PERSON}'")
        )
    );
    // ... and with the engine's own property/class-addressed query: the sources.
    let engine = engine_ids(
        &duck,
        G_SURVEY,
        by_class(E7),
        on_link(by_property(P14), by_class(E21), everything()),
    );
    assert_eq!(engine, [S1, S2, EV1]);
    assert_eq!(
        rows.iter().map(|r| r.src_count).sum::<u64>(),
        engine.len() as u64
    );

    // Each filter alone, against SQL over the edges.
    let total = |rows: Vec<SummaryRow>| rows.iter().map(|r| r.edge_count).sum::<u64>();
    assert_eq!(
        total(known(duck.relationships(Some(E5), None, None))),
        edge_scalar(&head, "count(*)", &format!("s.graph_id = '{G_EVENT}'"))
    );
    assert_eq!(
        total(known(duck.relationships(None, Some(P107I), None))),
        edge_scalar(
            &head,
            "count(*)",
            &format!("e.src_node = '{}'", nid(G_PERSON, 1))
        )
    );
    assert_eq!(
        total(known(duck.relationships(None, None, Some(E74)))),
        edge_scalar(&head, "count(*)", &format!("t.graph_id = '{G_ORG}'"))
    );
    // Everything: the edge files' row count, external edge included.
    assert_eq!(
        total(known(duck.relationships(None, None, None))),
        edge_scalar(&head, "count(*)", "true")
    );
    // A class nothing has, and a property with no edges, are KNOWN to be empty.
    assert_eq!(
        duck.relationships(Some(E74), None, None),
        SummaryAnswer::Known(vec![])
    );
    assert_eq!(
        duck.relationships(None, Some(ASSISTED), None),
        SummaryAnswer::Known(vec![])
    );

    // Expansion: the caller's map, as in the compiler. P11 has no field of its
    // own; listing P14 under it matches P14's fields. Likewise E39 over E21 / E74.
    assert!(known(duck.relationships(None, Some(P11), None)).is_empty());
    let mut x = OntologyExpansion::default();
    x.sub_properties.insert(P11.into(), vec![P14.into()]);
    x.sub_classes
        .insert(E39.into(), vec![E21.into(), E74.into()]);
    assert_eq!(
        total(known(duck.relationships_expanding(
            None,
            Some(P11),
            Some(E39),
            &x
        ))),
        edge_scalar(
            &head,
            "count(*)",
            &format!("e.src_node IN {p14_fields} AND t.graph_id IS NOT NULL")
        )
    );
}

#[test]
fn fields_for_lists_the_bands_with_data() {
    let head = base();
    let duck = open_layers(&[head.as_path()]);
    let band = |graph: &str| FieldBand {
        src_graph: graph.into(),
        src_node: nid(graph, 1),
        src_nodegroup: ng(graph, 1),
    };
    // P14: both models' fields — the distinct bands the full edge scan finds.
    let got = known(duck.fields_for(P14, None));
    assert_eq!(got, [band(G_SURVEY), band(G_EVENT)]);
    let con = sql();
    let mut stmt = con
        .prepare(&format!(
            "SELECT DISTINCT src_node FROM read_parquet('{}') WHERE src_node IN ('{}', '{}')
             ORDER BY 1",
            head.join("edges_*.parquet").display(),
            nid(G_EVENT, 1),
            nid(G_SURVEY, 1)
        ))
        .unwrap();
    let scanned: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        got.iter().map(|b| b.src_node.clone()).collect::<Vec<_>>(),
        scanned
    );
    // Scoped to a class: only Event is an E5.
    assert_eq!(known(duck.fields_for(P14, Some(E5))), [band(G_EVENT)]);
    // `assistant` carries ASSISTED in the model but has no edges: dropped.
    assert!(known(duck.fields_for(ASSISTED, None)).is_empty());
}

#[test]
fn fan_out_and_fan_in_agree_with_the_full_query() {
    let head = base();
    let duck = open_layers(&[head.as_path()]);
    for field in [nid(G_EVENT, 1), nid(G_SURVEY, 1), nid(G_PERSON, 1)] {
        let of = |select: &str| edge_scalar(&head, select, &format!("e.src_node = '{field}'"));
        let max_degree = |by: &str| -> u64 {
            let n: i64 = sql()
                .query_row(
                    &format!(
                        "SELECT max(n) FROM (SELECT count(*) AS n FROM read_parquet('{}')
                         WHERE src_node = '{field}' GROUP BY {by})",
                        head.join("edges_*.parquet").display()
                    ),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            n as u64
        };
        let out = known(duck.fan_out(&field)).expect("the field has edges");
        assert_eq!(out.edge_count, of("count(*)"));
        // Sources are counted once per target model they reach, so the summed
        // count bounds the distinct count from above; the degree bound holds.
        assert!(out.endpoint_count >= of("count(DISTINCT e.src_resource)"));
        assert!(out.max >= max_degree("src_resource"));

        let inn = known(duck.fan_in(&field)).expect("the field has edges");
        assert_eq!(inn.edge_count, of("count(*)"));
        // A target is in exactly one row of a single layer: exact.
        assert_eq!(inn.endpoint_count, of("count(DISTINCT e.target_resource)"));
        assert_eq!(inn.max, max_degree("target_resource"));
    }
    // member_of has one row (-> Org), so its statistics are exact: P1, P2 -> O2.
    assert_eq!(
        known(duck.fan_out(&nid(G_PERSON, 1))),
        Some(FanStats {
            edge_count: 2,
            endpoint_count: 2,
            max: 1
        })
    );
    let inn = known(duck.fan_in(&nid(G_PERSON, 1))).unwrap();
    assert_eq!((inn.endpoint_count, inn.max, inn.mean()), (1, 2, 2.0));
    // surveyor: S2 reaches a Person AND an Org, so it is counted in both rows.
    let out = known(duck.fan_out(&nid(G_SURVEY, 1))).unwrap();
    assert_eq!((out.edge_count, out.endpoint_count, out.max), (4, 3, 3));
    // A field with no edges, and a node that is not a field at all.
    assert_eq!(duck.fan_out(&nid(G_SURVEY, 2)), SummaryAnswer::Known(None));
    assert_eq!(duck.fan_in("no-such-node"), SummaryAnswer::Known(None));
}

#[test]
fn can_reach_agrees_with_the_full_query() {
    let head = base();
    let duck = open_layers(&[head.as_path()]);
    // The full query for a two-hop shape: activities whose P14 actor is a Person
    // who is a member of a Group.
    let two_hop = |last_class: &str| {
        engine_ids(
            &duck,
            G_SURVEY,
            by_class(E7),
            on_link(
                by_property(P14),
                by_class(E21),
                Box::new(on_link(
                    by_property(P107I),
                    by_class(last_class),
                    everything(),
                )),
            ),
        )
    };

    // Reachable, and the full query finds instances.
    let yes = shape(
        Some(E7),
        &[ShapeStep::new(P14, E21), ShapeStep::new(P107I, E74)],
    );
    assert_eq!(duck.can_reach(&yes), Reach::Yes);
    assert_eq!(two_hop(E74), [S1, S2, EV1]);

    // member_of only ever reaches Organisations: no row, and no instance.
    let no = shape(
        Some(E7),
        &[ShapeStep::new(P14, E21), ShapeStep::new(P107I, E21)],
    );
    assert_eq!(duck.can_reach(&no), Reach::No);
    assert!(engine_ids(
        &duck,
        G_PERSON,
        G_PERSON,
        on_link(by_property(P107I), by_class(E21), everything())
    )
    .is_empty());

    // A declared field with no edges (assistant): no row, no instance.
    assert_eq!(
        duck.can_reach(&shape(None, &[ShapeStep::by_property(ASSISTED)])),
        Reach::No
    );
    assert!(engine_ids(
        &duck,
        G_SURVEY,
        G_SURVEY,
        Expr::HasLink {
            path: by_property(ASSISTED),
            target: None,
        }
    )
    .is_empty());

    // Steps chain through the models actually reached: Org has no link fields, so
    // nothing continues past it — though each step alone has rows.
    assert_eq!(
        duck.can_reach(&shape(
            Some(E21),
            &[ShapeStep::by_property(P107I), ShapeStep::any()]
        )),
        Reach::No
    );
    // The start class constrains the first hop: an Organisation starts nothing.
    assert_eq!(
        duck.can_reach(&shape(Some(E74), &[ShapeStep::any()])),
        Reach::No
    );
    assert_eq!(duck.can_reach(&shape(Some(E74), &[])), Reach::Yes);

    // An EXTERNAL target counts as reachable, of any class, and may continue
    // anywhere: EV3's actor is not in this head, so an E5 "carried out by an
    // E74 that is a member of something" cannot be ruled out from the summary —
    // even though, in this single head, the full query finds none.
    let via_external = shape(
        Some(E5),
        &[ShapeStep::new(P14, E21), ShapeStep::by_property(P107I)],
    );
    assert_eq!(duck.can_reach(&via_external), Reach::Yes);

    // Expansion, as for relationships: no field states P11, so without the map
    // it is an exact no (an external TARGET does not excuse the property).
    assert_eq!(
        duck.can_reach(&shape(None, &[ShapeStep::new(P11, E39)])),
        Reach::No
    );
    let strict = shape(Some(E21), &[ShapeStep::new(P11, E39)]);
    assert_eq!(duck.can_reach(&strict), Reach::No);
    let mut x = OntologyExpansion::default();
    x.sub_properties.insert(P11.into(), vec![P107I.into()]);
    x.sub_classes.insert(E39.into(), vec![E74.into()]);
    assert_eq!(duck.can_reach_expanding(&strict, &x), Reach::Yes);
}

// ---- layered composition --------------------------------------------------------

/// An overlay that re-links S1's surveyor tile (to O2 instead of P2 and P3) and
/// adds S3, assisted by P1 — a Person the overlay itself does not carry.
fn overlay() -> PathBuf {
    emit(
        "overlay",
        vec![(
            "survey",
            vec![
                resource(G_SURVEY, S1, &[(1, &[O2])]),
                resource(G_SURVEY, S3, &[(2, &[P1])]),
            ],
        )],
    )
}

#[test]
fn layers_concatenate_and_counts_are_upper_bounds() {
    let (b, o) = (base(), overlay());
    let duck = open_layers(&[b.as_path(), o.as_path()]);
    assert!(duck.summary_unknown_layers().is_empty());

    // Rule 1: the per-layer summaries, concatenated, each row tagged with its layer.
    let rows = known(duck.relationships(None, None, None));
    let of_layer = |layer: usize| -> Vec<SummaryRow> {
        rows.iter().filter(|r| r.layer == layer).cloned().collect()
    };
    assert_eq!(counts_of(&of_layer(0)), head_counts(&b));
    assert_eq!(counts_of(&of_layer(1)), head_counts(&o));
    assert_eq!(rows.len(), 6 + 2);
    // The overlay's two targets are not resources of the overlay: external THERE.
    assert!(of_layer(1).iter().all(|r| r.is_external()));

    // Rule 2: counts add across layers and are UPPER bounds. The overlay shadows
    // S1's base surveyor edges (S1 -> P2, P3), but the base row still counts them.
    let surveyor_to_person = known(duck.relationships(Some(E7), Some(P14), Some(E21)));
    let summed_sources: u64 = surveyor_to_person.iter().map(|r| r.src_count).sum();
    let actual = engine_ids(
        &duck,
        G_SURVEY,
        by_class(E7),
        on_link(by_property(P14), by_class(E21), everything()),
    );
    assert_eq!(actual, [S2, EV1], "S1 now points at an Organisation");
    assert_eq!(summed_sources, 3);
    assert!(
        summed_sources > actual.len() as u64,
        "an upper bound, not exact"
    );

    let out = known(duck.fan_out(&nid(G_SURVEY, 1))).unwrap();
    // Composed truth: S1 -> O2; S2 -> O1, P2. The summed rows say 4 + 1.
    let composed_edges = engine_ids(
        &duck,
        G_SURVEY,
        G_SURVEY,
        Expr::HasLink {
            path: "surveyor".into(),
            target: None,
        },
    );
    assert_eq!(composed_edges, [S1, S2]);
    assert_eq!(out.edge_count, 5);
    assert!(out.edge_count >= 3 && out.endpoint_count >= composed_edges.len() as u64);
    assert!(out.max >= 2);
}

#[test]
fn can_reach_consults_every_layer_and_never_says_a_false_no() {
    let (b, o) = (base(), overlay());
    let assisted_by_member = shape(
        Some(E7),
        &[ShapeStep::new(ASSISTED, E21), ShapeStep::new(P107I, E74)],
    );
    let instances = |duck: &DuckReader| {
        engine_ids(
            duck,
            G_SURVEY,
            G_SURVEY,
            on_link(
                by_property(ASSISTED),
                by_class(E21),
                Box::new(on_link(by_property(P107I), by_class(E74), everything())),
            ),
        )
    };

    // The base alone: nobody is assisted. Exact no; the full query agrees.
    let base_only = open_layers(&[b.as_path()]);
    assert_eq!(base_only.can_reach(&assisted_by_member), Reach::No);
    assert!(instances(&base_only).is_empty());

    // Stacked: the ONLY `assistant` row is the overlay's, and its target (P1) is
    // external to the overlay — class unknown there. The path continues in the
    // base (P1 member_of O2). A reader that asked only the base, required the
    // overlay row's class to be stated, or did not continue past an external
    // target, would answer "no"; the full query finds S3.
    let stacked = open_layers(&[b.as_path(), o.as_path()]);
    assert_eq!(instances(&stacked), [S3]);
    assert_eq!(stacked.can_reach(&assisted_by_member), Reach::Yes);
    // What no layer has is still an exact no.
    assert_eq!(
        stacked.can_reach(&shape(Some(E74), &[ShapeStep::any()])),
        Reach::No
    );

    // A layer WITHOUT a summary: unknown, never none.
    let bare = scratch("overlay-nosummary");
    for entry in std::fs::read_dir(&o).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        // No manifest either: this is a pre-summary layer, not a damaged v7 one.
        if path.is_file() && name != "summary.parquet" && name != "manifest.json" {
            std::fs::copy(&path, bare.join(&name)).unwrap();
        }
    }
    let partial = open_layers(&[b.as_path(), bare.as_path()]);
    assert_eq!(partial.summary_unknown_layers(), [1]);
    assert_eq!(instances(&partial), [S3], "the data is all still there");
    assert_eq!(
        partial.can_reach(&assisted_by_member),
        Reach::Unknown,
        "the base has no assistant row, but the unsummarised layer might"
    );
    assert_eq!(
        partial.can_reach(&shape(Some(E74), &[ShapeStep::any()])),
        Reach::Unknown
    );
    // What the summarised layers already show is still a yes.
    assert_eq!(
        partial.can_reach(&shape(Some(E7), &[ShapeStep::new(P14, E21)])),
        Reach::Yes
    );
    match partial.relationships(None, Some(ASSISTED), None) {
        SummaryAnswer::Unknown { partial } => assert!(partial.is_empty()),
        SummaryAnswer::Known(_) => panic!("a layer has no summary: this cannot be Known"),
    }
    match partial.relationships(None, None, None) {
        SummaryAnswer::Unknown { partial } => assert_eq!(counts_of(&partial), head_counts(&b)),
        SummaryAnswer::Known(_) => panic!("a layer has no summary: this cannot be Known"),
    }
    assert!(!partial.fan_out(&nid(G_SURVEY, 2)).is_known());
    assert!(!partial.fields_for(ASSISTED, None).is_known());

    // The same for a single head opened by glob.
    let alone = open_glob(&bare);
    assert_eq!(alone.summary_unknown_layers(), [0]);
    assert_eq!(alone.can_reach(&assisted_by_member), Reach::Unknown);
    assert_eq!(
        alone.relationships(None, None, None),
        SummaryAnswer::Unknown { partial: vec![] }
    );
}

/// A model's classes are unioned across layers at open — including from a layer
/// that declares the model but has no edge (and no resource) touching it.
///
/// Base: Person is an E21. Overlay: emitted with a Person model that is ALSO an
/// E39, but carrying only an Organisation — so no relationship row of the overlay
/// mentions Person. Without the overlay's model row the union would miss E39 and
/// `can_reach` would answer a false "no" for a shape that needs it.
#[test]
fn a_class_only_one_layer_declares_is_unioned_at_open() {
    // No EV3: every base target is in the base, so nothing is "external" and the
    // answers below rest on the class union alone.
    let closed: Vec<(&str, Vec<Value>)> = base_data()
        .into_iter()
        .map(|(slug, rs)| match slug {
            "event" => (slug, rs.into_iter().take(2).collect()),
            _ => (slug, rs),
        })
        .collect();
    let b = emit("union-base", closed);
    let extended: Vec<(&str, Value)> = graphs(true)
        .into_iter()
        .map(|(g, v)| match g {
            G_PERSON => (
                g,
                model(
                    G_PERSON,
                    "Person",
                    &[E21, E39],
                    &[("member_of", Some(P107I))],
                ),
            ),
            _ => (g, v),
        })
        .collect();
    let o = emit_with(
        "union-overlay",
        extended,
        vec![("org", vec![resource(G_ORG, O1, &[])])],
    );
    // The overlay has no relationship row at all, only model rows.
    let overlay_only = open_layers(&[o.as_path()]);
    assert!(known(overlay_only.relationships(None, None, None)).is_empty());
    assert_eq!(
        model_of(&known(overlay_only.models(None)), G_PERSON).resource_counts,
        [(0, 0)]
    );

    let to_an_actor = shape(Some(E7), &[ShapeStep::new(P14, E39)]);
    let actors_in_a_group = shape(
        Some(E7),
        &[ShapeStep::new(P14, E39), ShapeStep::new(P107I, E74)],
    );
    // The base alone states Person = [E21]: an exact no.
    let base_only = open_layers(&[b.as_path()]);
    assert_eq!(base_only.can_reach(&to_an_actor), Reach::No);
    assert_eq!(
        model_of(&known(base_only.models(None)), G_PERSON).classes,
        strs(&[E21])
    );

    // Stacked: Person is [E21, E39], on the model AND on every row that names it.
    let stacked = open_layers(&[b.as_path(), o.as_path()]);
    let models = known(stacked.models(None));
    let person = model_of(&models, G_PERSON);
    assert_eq!(person.classes, strs(&[E21, E39]));
    assert_eq!(person.resource_counts, [(0, 4), (1, 0)]);
    assert_eq!(person.resource_count(), 4);
    // Organisation is in both layers (O1 twice): the sum is an upper bound.
    let org = model_of(&models, G_ORG);
    assert_eq!(org.resource_counts, [(0, 2), (1, 1)]);
    assert!(
        org.resource_count() > 2,
        "2 distinct Organisations in the stack"
    );
    assert_eq!(
        known(stacked.models(Some(E39)))
            .iter()
            .map(|m| m.graph_id.as_str())
            .collect::<Vec<_>>(),
        [G_PERSON]
    );
    let rows = known(stacked.relationships(None, None, None));
    assert_eq!(
        row(&rows, &nid(G_SURVEY, 1), Some(G_PERSON)).tgt_model_class,
        strs(&[E21, E39])
    );
    assert_eq!(
        row(&rows, &nid(G_PERSON, 1), Some(G_ORG)).src_model_class,
        strs(&[E21, E39])
    );
    assert_eq!(
        known(stacked.relationships(None, Some(P14), Some(E39))).len(),
        2
    );
    // ...so the shape that needs the overlay's class is NOT ruled out.
    assert_eq!(stacked.can_reach(&to_an_actor), Reach::Yes);
    assert_eq!(stacked.can_reach(&actors_in_a_group), Reach::Yes);
    assert_eq!(
        stacked.can_reach(&shape(Some(E39), &[ShapeStep::new(P107I, E74)])),
        Reach::Yes
    );
    // And what the union still does not contain stays an exact no.
    assert_eq!(
        stacked.can_reach(&shape(Some(E7), &[ShapeStep::new(P14, E5)])),
        Reach::No
    );
}

// ---- unannotated models ---------------------------------------------------------

/// Models with no ontology annotation at all (the benchmark corpus): rows are
/// still emitted, keyed by field, with empty class lists and no property.
#[test]
fn unannotated_models_still_get_rows_keyed_by_field() {
    let head = emit_with("bare", graphs(false), base_data());
    let duck = open_layers(&[head.as_path()]);
    let rows = known(duck.relationships(None, None, None));
    assert_eq!(rows.len(), 6);
    assert_eq!(counts_of(&rows), head_counts(&head));
    for r in &rows {
        assert!(r.src_model_class.is_empty() && r.tgt_model_class.is_empty());
        assert!(r.domain_class.is_empty() && r.range_class.is_empty());
        assert!(r.property.is_none() && r.properties.is_empty());
        assert!(!r.src_graph.is_empty() && !r.src_node.is_empty() && !r.src_nodegroup.is_empty());
    }
    // On disk: empty lists (not NULL) for what the head knows, NULL property, and
    // the in-layer-but-classless target is `[]` where the external one is NULL.
    let (empty_lists, null_property, classless, external): (i64, i64, i64, i64) = sql()
        .query_row(
            &format!(
                "SELECT count(*) FILTER (src_model_class = [] AND domain_class = []
                                         AND properties = [] AND range_class = []),
                        count(*) FILTER (property IS NULL),
                        count(*) FILTER (tgt_graph IS NOT NULL AND tgt_model_class = []),
                        count(*) FILTER (tgt_graph IS NULL AND tgt_model_class IS NULL)
                 FROM read_parquet('{}') WHERE src_node IS NOT NULL",
                head.join("summary.parquet").display()
            ),
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (empty_lists, null_property, classless, external),
        (6, 6, 5, 1)
    );

    // Field-keyed calls work exactly as before.
    let out = known(duck.fan_out(&nid(G_SURVEY, 1))).unwrap();
    assert_eq!((out.edge_count, out.max), (4, 3));
    // A class / property filter matches what is STATED: nothing is.
    assert!(known(duck.relationships(Some(E7), None, None)).is_empty());
    assert!(known(duck.fields_for(P14, None)).is_empty());
    // can_reach cannot rule a class or property out on a model that states none...
    assert_eq!(
        duck.can_reach(&shape(Some(E7), &[ShapeStep::new(P14, E21)])),
        Reach::Yes
    );
    // ...but the structure still prunes: a hop out of an Organisation (reached
    // only via member_of; it has no link fields) has no row.
    let three = shape(
        None,
        &[ShapeStep::any(), ShapeStep::any(), ShapeStep::any()],
    );
    assert_eq!(duck.can_reach(&three), Reach::Yes, "EV3's external target");
    let head = emit_with(
        "bare-closed",
        graphs(false),
        base_data()
            .into_iter()
            .map(|(slug, rs)| match slug {
                // Without EV3 (the external link) every target is in the head.
                "event" => (slug, rs.into_iter().take(2).collect()),
                _ => (slug, rs),
            })
            .collect(),
    );
    let duck = open_layers(&[head.as_path()]);
    assert_eq!(duck.can_reach(&three), Reach::No);
    assert_eq!(
        duck.can_reach(&shape(None, &[ShapeStep::any(), ShapeStep::any()])),
        Reach::Yes
    );
}

// ---- offline slices ---------------------------------------------------------------

/// `excise` recomputes the summary from the slice's own files; it is not the
/// head's summary copied.
#[test]
fn a_slice_recomputes_its_summary_from_its_own_contents() {
    let head = base();
    let source = open_layers(&[head.as_path()]);
    // S1 and S2 in full, P2 in full, O1 by reference; P3 and O2 are left out.
    let slice = scratch("slice");
    let written = source
        .excise(&strs(&[S1, S2, P2]), &strs(&[O1]), None, &slice, "slice")
        .expect("excise");
    assert!(
        written.contains(&slice.join("summary.parquet")),
        "the slice's summary is one of its written (and so hashed) files"
    );

    let duck = open_layers(&[slice.as_path()]);
    let rows = known(duck.relationships(None, None, None));
    // The recomputed summary IS the full query over the slice's own files.
    let from_slice_files = counts_by_full_query(
        slice.join("edges_slice.parquet").to_str().unwrap(),
        slice.join("resources_slice.parquet").to_str().unwrap(),
    );
    assert_eq!(counts_of(&rows), from_slice_files);
    // Kept edges: S1 -> P2, S2 -> P2, S2 -> O1 (S1 -> P3 and P2 -> O2 dangle).
    assert_eq!(
        counts_of(&rows),
        [
            (nid(G_SURVEY, 1), Some(G_ORG.to_string()), 1, 1, 1, 1, 1),
            (nid(G_SURVEY, 1), Some(G_PERSON.to_string()), 2, 2, 1, 1, 2),
        ]
    );
    // It differs from the head's — which a copy would not.
    let head_rows = known(source.relationships(None, None, None));
    assert_ne!(counts_of(&rows), counts_of(&head_rows));
    assert_ne!(
        std::fs::read(slice.join("summary.parquet")).unwrap(),
        std::fs::read(head.join("summary.parquet")).unwrap()
    );
    // The annotations come through from the source head.
    let r = row(&rows, &nid(G_SURVEY, 1), Some(G_PERSON));
    assert_eq!(r.src_graph, G_SURVEY);
    assert_eq!(r.src_nodegroup, ng(G_SURVEY, 1));
    assert_eq!(r.src_model_class, strs(&[E7]));
    assert_eq!(r.domain_class, strs(&[E13]));
    assert_eq!(r.properties, strs(&[P14]));
    assert_eq!(r.range_class, strs(&[E39]));
    assert_eq!(r.tgt_model_class, strs(&[E21]));
    // Model rows: every model the source declares keeps its classes; the
    // resource counts are the slice's own (full query over its resource file).
    let models = known(duck.models(None));
    assert_eq!(models.len(), 4);
    assert_eq!(
        populated(&models),
        [
            (G_SURVEY.to_string(), 2),
            (G_ORG.to_string(), 1),
            (G_PERSON.to_string(), 1)
        ]
    );
    assert_eq!(populated(&models), resources_by_model(&slice));
    assert_eq!(model_of(&models, G_EVENT).resource_counts, [(0, 0)]);
    assert_eq!(model_of(&models, G_EVENT).classes, strs(&[E5, E7]));
    assert_ne!(populated(&models), populated(&known(source.models(None))));
    // And the calls answer for the SLICE: membership is gone from it.
    assert_eq!(
        duck.can_reach(&shape(None, &[ShapeStep::by_property(P107I)])),
        Reach::No
    );
    assert_eq!(
        source.can_reach(&shape(None, &[ShapeStep::by_property(P107I)])),
        Reach::Yes
    );

    // A source with NO summary cannot supply annotations: its slice gets none,
    // and reads as unknown — not as a summary with invented empty annotations.
    let bare = scratch("slice-src-nosummary");
    for entry in std::fs::read_dir(&head).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        if path.is_file() && name != "summary.parquet" && name != "manifest.json" {
            std::fs::copy(&path, bare.join(&name)).unwrap();
        }
    }
    let slice2 = scratch("slice2");
    let written = open_layers(&[bare.as_path()])
        .excise(&strs(&[S1, S2, P2]), &[], None, &slice2, "slice")
        .expect("excise");
    assert!(!slice2.join("summary.parquet").exists());
    assert!(!written.iter().any(|p| p.ends_with("summary.parquet")));
    assert_eq!(
        open_layers(&[slice2.as_path()]).can_reach(&shape(None, &[ShapeStep::any()])),
        Reach::Unknown
    );
}

// ---- signing ------------------------------------------------------------------------

/// The signature covers `summary.parquet` exactly as it covers the other files:
/// altering it — here to a perfectly valid Parquet with different counts — makes
/// verification fail and `open_layers` refuse the head.
#[test]
fn a_tampered_summary_refuses_the_head() {
    use ros_madair_format::attest::HeadTrust;
    let head = base();
    let key = scratch("key").join("signing.key");
    ros_madair_emit::sign_head(&head, &key).expect("sign");
    assert!(matches!(
        ros_madair_duck::verify_snapshot(&head).unwrap(),
        HeadTrust::Verified { .. }
    ));
    let duck = DuckReader::open_layers(&[head.as_path()]).expect("a verified head opens");
    assert_eq!(known(duck.relationships(None, None, None)).len(), 6);
    drop(duck);

    // Hide a relationship: drop the member_of row, keep the schema.
    let summary = head.join("summary.parquet");
    let forged = head.join("forged.tmp");
    sql()
        .execute_batch(&format!(
            "COPY (SELECT * FROM read_parquet('{}') WHERE src_node IS DISTINCT FROM '{}')
             TO '{}' (FORMAT PARQUET);",
            summary.display(),
            nid(G_PERSON, 1),
            forged.display()
        ))
        .unwrap();
    std::fs::rename(&forged, &summary).unwrap();

    match ros_madair_duck::verify_snapshot(&head).unwrap() {
        HeadTrust::Failed { .. } => {}
        other => panic!("expected Failed after altering summary.parquet, got {other:?}"),
    }
    let err = DuckReader::open_layers(&[head.as_path()])
        .err()
        .expect("open_layers must refuse a head whose summary was altered");
    assert!(err.to_string().contains("verification failed"), "{err}");

    // Removing it outright is refused too (a listed artifact is missing).
    std::fs::remove_file(&summary).unwrap();
    assert!(matches!(
        ros_madair_duck::verify_snapshot(&head).unwrap(),
        HeadTrust::Failed { .. }
    ));
    assert!(DuckReader::open_layers(&[head.as_path()]).is_err());
}

// ---- HTTP (needs python3 + the httpfs extension; run with --ignored) --------------------

/// `open_http` loads the summary with the head: one small file, fetched at open,
/// after which the summary calls make no request at all.
///
/// Ignored by default: it needs `python3` (the repo's Range server) and DuckDB's
/// `httpfs` extension (a network install on first use, then cached).
#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn the_summary_loads_over_http_at_open() {
    let head = base();
    with_range_server(&head, |url, log| {
        let mut opened = None;
        for _ in 0..50 {
            match DuckReader::open_http(url) {
                Ok(duck) => {
                    opened = Some(duck);
                    break;
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
            }
        }
        let duck = opened.expect("open_http");
        let requests = |log: &Path| -> Vec<Value> {
            std::fs::read_to_string(log)
                .unwrap_or_default()
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(|r| r["path"].as_str() == Some("/summary.parquet"))
                .collect()
        };
        let at_open = requests(log);
        assert!(!at_open.is_empty(), "the summary is fetched at open");
        let total_requests = |log: &Path| -> usize {
            std::fs::read_to_string(log)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let total_at_open = total_requests(log);

        assert!(duck.summary_unknown_layers().is_empty());
        let rows = known(duck.relationships(None, None, None));
        assert_eq!(counts_of(&rows), head_counts(&head));
        assert_eq!(
            duck.can_reach(&shape(None, &[ShapeStep::by_property(ASSISTED)])),
            Reach::No
        );
        assert!(known(duck.fan_out(&nid(G_SURVEY, 1))).is_some());

        assert_eq!(
            total_requests(log),
            total_at_open,
            "the summary calls made no request at all (no edge file, nothing)"
        );
        let bytes: u64 = at_open.iter().filter_map(|r| r["bytes"].as_u64()).sum();
        eprintln!(
            "summary over http: {} request(s), {bytes} body bytes, file is {} bytes",
            at_open.len(),
            std::fs::metadata(head.join("summary.parquet"))
                .unwrap()
                .len()
        );

        // The layered HTTP reader loads one per layer.
        let layered = DuckReader::open_http_layers(&[url, url]).expect("layers");
        let rows = known(layered.relationships(None, None, None));
        assert_eq!(rows.iter().filter(|r| r.layer == 1).count(), 6);
        assert_eq!(rows.len(), 12);
    });
}

/// The HTTP openers apply the same exact-match FORMAT_VERSION gate as
/// `open_layers`: a remote head whose manifest says another version is refused —
/// alone, as the base of a stack, and as an overlay — naming the URL and both
/// versions; a current head opens.
#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn the_http_openers_refuse_another_format_version() {
    let head = base();
    let root = scratch("http-versions");
    for (name, version) in [("v7", 7), ("v8", 8), ("v0", 0)] {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for entry in std::fs::read_dir(&head).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                std::fs::copy(&path, dir.join(path.file_name().unwrap())).unwrap();
            }
        }
        let manifest = dir.join("manifest.json");
        let mut m: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        if version == 0 {
            m.as_object_mut().unwrap().remove("format_version");
        } else {
            m["format_version"] = json!(version);
        }
        std::fs::write(&manifest, serde_json::to_vec(&m).unwrap()).unwrap();
    }
    assert_eq!(ros_madair_format::FORMAT_VERSION, 8);
    with_range_server(&root, |url, _log| {
        let (v7, v8, v0) = (
            format!("{url}/v7"),
            format!("{url}/v8"),
            format!("{url}/v0"),
        );
        let refused =
            |r: Result<DuckReader, ros_madair_duck::DuckError>, layer: &str, found: u32| {
                let err = r
                    .err()
                    .expect("another format version is refused")
                    .to_string();
                assert!(err.contains(&format!("layer {layer}")), "{err}");
                assert!(
                    err.contains(&format!("FORMAT_VERSION {found} is not supported")),
                    "{err}"
                );
                assert!(err.contains("(expected 8)"), "{err}");
            };
        // The current version opens (retry while the server comes up).
        let mut opened = None;
        for _ in 0..50 {
            match DuckReader::open_http(&v8) {
                Ok(duck) => {
                    opened = Some(duck);
                    break;
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
            }
        }
        let duck = opened.expect("a version 8 head opens over http");
        assert_eq!(known(duck.relationships(None, None, None)).len(), 6);
        DuckReader::open_http_layers(&[v8.as_str(), v8.as_str()]).expect("a v8 stack opens");

        refused(DuckReader::open_http(&v7), &v7, 7);
        refused(DuckReader::open_http(&v0), &v0, 0);
        refused(
            DuckReader::open_http_layers(&[v7.as_str(), v8.as_str()]),
            &v7,
            7,
        );
        refused(
            DuckReader::open_http_layers(&[v8.as_str(), v7.as_str()]),
            &v7,
            7,
        );
        // ...and so is an export that would pull a slice from it.
        let out = scratch("http-versions-export");
        let export =
            ros_madair_duck::export_offline(&[v7.as_str()], [-1.0, -1.0, 1.0, 1.0], 10, 0, &out);
        assert!(
            export.is_err(),
            "export_offline over an old remote head is refused"
        );
    });
}

/// Serve `dir` with the repo's Range-capable logging server for the duration of
/// `f(base url, request log)`.
fn with_range_server(dir: &Path, f: impl FnOnce(&str, &Path) + std::panic::UnwindSafe) {
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let log = scratch("http-log").join("requests.jsonl");
    let port = 20000 + (std::process::id() % 20000) as u16 + NEXT.fetch_add(1, Ordering::Relaxed);
    let server =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/multihop/range_log_server.py");
    let mut child = Command::new("python3")
        .arg(&server)
        .arg(port.to_string())
        .arg(dir)
        .arg(&log)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the range server");
    let url = format!("http://127.0.0.1:{port}");
    let result = std::panic::catch_unwind(|| f(&url, &log));
    let _ = child.kill();
    let _ = child.wait();
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

// ---- size and emit cost (run with --ignored --nocapture) ----------------------------

/// Not an assertion of behaviour: reports `summary.parquet`'s size and the time
/// the emitter spent writing it, on a head large enough to time
/// (`ROS_MADAIR_EMIT_TIMINGS` makes the emitter print the summary step's time).
#[test]
#[ignore = "size/timing report; run explicitly with --ignored --nocapture"]
fn report_summary_size_and_emit_time() {
    const SOURCES: usize = 60_000;
    const PEOPLE: usize = 20_000;
    const ORGS: usize = 2_000;
    let id = |prefix: &str, i: usize| format!("{prefix}000000-0000-4000-8000-{i:012x}");
    let mut events = Vec::with_capacity(SOURCES);
    let mut surveys = Vec::with_capacity(SOURCES);
    for i in 0..SOURCES {
        let (p1, p2) = (id("0c", i % PEOPLE), id("0c", (i * 7 + 1) % PEOPLE));
        let org = id("0a", i % ORGS);
        events.push(resource(
            G_EVENT,
            &id("0e", i),
            &[(1, &[p1.as_str(), org.as_str()])],
        ));
        surveys.push(resource(
            G_SURVEY,
            &id("05", i),
            &[(1, &[p1.as_str(), p2.as_str()]), (2, &[p2.as_str()])],
        ));
    }
    let people: Vec<Value> = (0..PEOPLE)
        .map(|i| {
            let org = id("0a", i % ORGS);
            resource(G_PERSON, &id("0c", i), &[(1, &[org.as_str()])])
        })
        .collect();
    let orgs: Vec<Value> = (0..ORGS)
        .map(|i| resource(G_ORG, &id("0a", i), &[]))
        .collect();

    std::env::set_var("ROS_MADAIR_EMIT_TIMINGS", "1");
    let started = std::time::Instant::now();
    let head = emit(
        "report",
        vec![
            ("event", events),
            ("survey", surveys),
            ("person", people),
            ("org", orgs),
        ],
    );
    let emit_secs = started.elapsed().as_secs_f64();
    let edges: i64 = sql()
        .query_row(
            &format!(
                "SELECT count(*) FROM read_parquet('{}')",
                head.join("edges_*.parquet").display()
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    let duck = open_layers(&[head.as_path()]);
    let rows = known(duck.relationships(None, None, None));
    assert_eq!(counts_of(&rows), head_counts(&head));
    eprintln!(
        "report: {edges} edges, {} resources; whole emit (incl. writing the input JSON) \
         {emit_secs:.2}s; summary.parquet {} bytes, {} rows",
        SOURCES * 2 + PEOPLE + ORGS,
        std::fs::metadata(head.join("summary.parquet"))
            .unwrap()
            .len(),
        rows.len()
    );
}
