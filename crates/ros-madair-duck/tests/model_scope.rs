// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Model scoping of the vacuous / negated lowerings (AUDIT G4).**
//!
//! The composed `tiles` view spans every model in a head. `where: None`, `All([])`
//! and `Not(x)` used to lower to `SELECT DISTINCT resource_id FROM tiles [EXCEPT …]`
//! and so ranged over EVERY model: `Not(HasLink(keyholder))` on Building returned
//! the Buildings without a keyholder PLUS every Person. They must range over the
//! model in scope only — `Query.model` at the top, the hop's `model` inside an
//! `OnLink`/`OnBacklink` `where` — and stay correct through `open_layers` with an
//! overlay.
//!
//! Also here, because it is defined by the same scope: the resource-identity leaf
//! `Resource { ids }` (AUDIT G1) — the listed ids themselves, within the model.
//!
//! Self-contained: a two-model corpus (Building, Person) emitted via the real
//! engine, plus an overlay emitted the same way.

use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_handlers::default_registry;
use ros_madair_query::{Expr, Measure, Query};
use serde_json::{json, Value};

const G_B: &str = "b0000000-0000-4000-8000-0000000000a0";
const B_ROOT: &str = "b0000000-0000-4000-8000-0000000000a1";
const NG_BNAME: &str = "b1000000-0000-4000-8000-00000000000a";
const N_BNAME: &str = "b1000000-0000-4000-8000-00000000000b";
const NG_KEY: &str = "b2000000-0000-4000-8000-00000000000a";
const N_KEY: &str = "b2000000-0000-4000-8000-00000000000b";

const G_P: &str = "c0000000-0000-4000-8000-0000000000a0";
const P_ROOT: &str = "c0000000-0000-4000-8000-0000000000a1";
const NG_PNAME: &str = "c1000000-0000-4000-8000-00000000000a";
const N_PNAME: &str = "c1000000-0000-4000-8000-00000000000b";
const NG_CARER: &str = "c2000000-0000-4000-8000-00000000000a";
const N_CARER: &str = "c2000000-0000-4000-8000-00000000000b";
const NG_LIVES: &str = "c3000000-0000-4000-8000-00000000000a";
const N_LIVES: &str = "c3000000-0000-4000-8000-00000000000b";

const B1: &str = "0b000000-0000-4000-8000-000000000001";
const B2: &str = "0b000000-0000-4000-8000-000000000002";
const B3: &str = "0b000000-0000-4000-8000-000000000003";
const P1: &str = "0c000000-0000-4000-8000-000000000001";
const P2: &str = "0c000000-0000-4000-8000-000000000002";
const P3: &str = "0c000000-0000-4000-8000-000000000003";
const P4: &str = "0c000000-0000-4000-8000-000000000004";
const P5: &str = "0c000000-0000-4000-8000-000000000005";
const P6: &str = "0c000000-0000-4000-8000-000000000006";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-scope-{tag}-{}-{n}", std::process::id()));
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

/// Building: `bname` (string), `keyholder` (→ Person).
fn building_graph() -> Value {
    let root = json!({"nodeid": B_ROOT, "name": "Building", "alias": "building",
                      "datatype": "semantic", "graph_id": G_B, "istopnode": true});
    json!({"graph": [{
        "graphid": G_B, "name": "Building", "root": root.clone(),
        "nodes": [root,
            node(G_B, NG_BNAME, NG_BNAME, "bname_group", "semantic", true),
            node(G_B, N_BNAME, NG_BNAME, "bname", "string", false),
            node(G_B, NG_KEY, NG_KEY, "keyholder_group", "semantic", true),
            node(G_B, N_KEY, NG_KEY, "keyholder", "resource-instance-list", false)],
        "nodegroups": [nodegroup(NG_BNAME), nodegroup(NG_KEY)],
        "edges": [edge(G_B, "be1", B_ROOT, NG_BNAME), edge(G_B, "be2", NG_BNAME, N_BNAME),
                  edge(G_B, "be3", B_ROOT, NG_KEY), edge(G_B, "be4", NG_KEY, N_KEY)],
    }]})
}

/// Person: `pname` (string), `carer` (→ Person), `lives_at` (→ Building).
fn person_graph() -> Value {
    let root = json!({"nodeid": P_ROOT, "name": "Person", "alias": "person",
                      "datatype": "semantic", "graph_id": G_P, "istopnode": true});
    json!({"graph": [{
        "graphid": G_P, "name": "Person", "root": root.clone(),
        "nodes": [root,
            node(G_P, NG_PNAME, NG_PNAME, "pname_group", "semantic", true),
            node(G_P, N_PNAME, NG_PNAME, "pname", "string", false),
            node(G_P, NG_CARER, NG_CARER, "carer_group", "semantic", true),
            node(G_P, N_CARER, NG_CARER, "carer", "resource-instance-list", false),
            node(G_P, NG_LIVES, NG_LIVES, "lives_at_group", "semantic", true),
            node(G_P, N_LIVES, NG_LIVES, "lives_at", "resource-instance-list", false)],
        "nodegroups": [nodegroup(NG_PNAME), nodegroup(NG_CARER), nodegroup(NG_LIVES)],
        "edges": [edge(G_P, "pe1", P_ROOT, NG_PNAME), edge(G_P, "pe2", NG_PNAME, N_PNAME),
                  edge(G_P, "pe3", P_ROOT, NG_CARER), edge(G_P, "pe4", NG_CARER, N_CARER),
                  edge(G_P, "pe5", P_ROOT, NG_LIVES), edge(G_P, "pe6", NG_LIVES, N_LIVES)],
    }]})
}

/// One resource of graph `g`: a name tile, plus one link tile per `(nodegroup,
/// node, target)`. Tile ids are the resource id with its first hex digit replaced
/// by the tile's ordinal, so they are unique across the corpus.
fn resource(
    g: &str,
    r: &str,
    name_ng: &str,
    name_node: &str,
    links: &[(&str, &str, &str)],
) -> Value {
    let mut tiles = vec![json!({
        "tileid": format!("1{}", &r[1..]),
        "nodegroup_id": name_ng, "parenttile_id": null, "resourceinstance_id": r,
        "sortorder": 0, "provisionaledits": null,
        "data": {name_node: {"en": {"value": r, "direction": "ltr"}}}})];
    for (i, (ng, n, tgt)) in links.iter().enumerate() {
        tiles.push(json!({
            "tileid": format!("{}{}", i + 2, &r[1..]),
            "nodegroup_id": ng, "parenttile_id": null, "resourceinstance_id": r,
            "sortorder": 0, "provisionaledits": null,
            "data": {*n: [{"resourceId": tgt}]}}));
    }
    json!({"resourceinstance": {"resourceinstanceid": r, "graph_id": g, "name": r, "legacyid": null,
            "descriptors": {"en": {"name": r, "description": "", "map_popup": ""}}}, "tiles": tiles})
}
fn building(r: &str, keyholders: &[&str]) -> Value {
    let links: Vec<(&str, &str, &str)> = keyholders.iter().map(|k| (NG_KEY, N_KEY, *k)).collect();
    resource(G_B, r, NG_BNAME, N_BNAME, &links)
}
fn person(r: &str, carer: Option<&str>, lives_at: Option<&str>) -> Value {
    let mut links = Vec::new();
    if let Some(c) = carer {
        links.push((NG_CARER, N_CARER, c));
    }
    if let Some(b) = lives_at {
        links.push((NG_LIVES, N_LIVES, b));
    }
    resource(G_P, r, NG_PNAME, N_PNAME, &links)
}

/// Emit a head holding `buildings` + `persons` (both graphs always present).
fn emit(tag: &str, buildings: Vec<Value>, persons: Vec<Value>) -> PathBuf {
    let dir = scratch(&format!("{tag}-in"));
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    for (g, v) in [(G_B, building_graph()), (G_P, person_graph())] {
        std::fs::write(
            dir.join("graphs").join(format!("{g}.json")),
            serde_json::to_vec(&v).unwrap(),
        )
        .unwrap();
    }
    for (slug, rs) in [("building", buildings), ("person", persons)] {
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
    ros_madair_emit::emit_parquet(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &std::collections::HashMap::new(),
    )
    .expect("emit");
    out
}

fn graphs() -> (StaticGraph, StaticGraph) {
    let g = |v: Value| -> StaticGraph {
        let mut g: StaticGraph = serde_json::from_value(v["graph"][0].clone()).unwrap();
        g.build_indices();
        g
    };
    (g(building_graph()), g(person_graph()))
}

/// The base head: B1 (keyholder P1), B2 (no keyholder); the carer chain
/// P1 → P2 → P3 → P4; P1 lives at B2; P5 is unlinked.
fn base() -> PathBuf {
    emit(
        "base",
        vec![building(B1, &[P1]), building(B2, &[])],
        vec![
            person(P1, Some(P2), Some(B2)),
            person(P2, Some(P3), None),
            person(P3, Some(P4), None),
            person(P4, None, None),
            person(P5, None, None),
        ],
    )
}

fn q(model: &str, w: Option<Expr>) -> Query {
    Query {
        model: model.into(),
        r#where: w,
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}
fn set(xs: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = xs.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}
fn no_keyholder() -> Expr {
    Expr::Not(Box::new(Expr::HasLink {
        path: "keyholder".into(),
        target: None,
    }))
}

/// Resolve `w` on Building (`on_building`) or Person, with the other model linked.
fn ids(duck: &DuckReader, on_building: bool, w: Option<Expr>) -> Vec<String> {
    let (bg, pg) = graphs();
    let registry = default_registry();
    let (root, other, model) = if on_building {
        (&bg, &pg, G_B)
    } else {
        (&pg, &bg, G_P)
    };
    let query = q(model, w);
    let mut v = duck
        .resolve_ids_linked(&query, root, &[other], &registry)
        .unwrap();
    v.sort();
    assert_eq!(
        duck.count_records_linked(&query, root, &[other], &registry)
            .unwrap(),
        v.len(),
        "count_records agrees with resolve_ids"
    );
    v
}

fn open_glob(dir: &Path) -> DuckReader {
    DuckReader::open(dir.join("tiles_*.parquet").to_str().unwrap()).expect("open")
}

/// The G4 repro: `Not(HasLink(keyholder))` on Building is the Buildings without a
/// keyholder — not those plus every resource of every other model.
#[test]
fn not_all_and_none_range_over_the_query_model_only() {
    let head = base();
    let duck = open_glob(&head);

    assert_eq!(
        ids(&duck, true, Some(no_keyholder())),
        set(&[B2]),
        "Not(HasLink(keyholder)) on Building returns Buildings only (no Persons)"
    );
    assert_eq!(
        ids(&duck, true, Some(Expr::All(vec![]))),
        set(&[B1, B2]),
        "All([]) = every Building, not every resource"
    );
    assert_eq!(
        ids(&duck, true, None),
        set(&[B1, B2]),
        "where: None = every Building"
    );
    assert_eq!(
        ids(&duck, false, None),
        set(&[P1, P2, P3, P4, P5]),
        "where: None = every Person"
    );
    // The complement is taken WITHIN the model, so x ∪ Not(x) is the model.
    assert_eq!(
        ids(
            &duck,
            false,
            Some(Expr::Any(vec![
                Expr::HasLink {
                    path: "carer".into(),
                    target: None
                },
                Expr::Not(Box::new(Expr::HasLink {
                    path: "carer".into(),
                    target: None
                })),
            ]))
        ),
        set(&[P1, P2, P3, P4, P5]),
    );
}

/// Inside a hop's `where` the model in scope is the hop's `model`, for both hop
/// directions.
#[test]
fn hop_where_is_scoped_to_the_hop_model() {
    let head = base();
    let duck = open_glob(&head);

    // Persons living at a Building with no keyholder: P1 (at B2). Unscoped, the
    // inner Not also held every Person, which is harmless only by accident.
    assert_eq!(
        ids(
            &duck,
            false,
            Some(Expr::OnLink {
                path: "lives_at".into(),
                model: G_B.into(),
                r#where: Box::new(no_keyholder()),
            })
        ),
        set(&[P1]),
    );
    // Persons who are keyholder of ANY Building (reverse hop over All([])): P1.
    assert_eq!(
        ids(
            &duck,
            false,
            Some(Expr::OnBacklink {
                path: "keyholder".into(),
                model: G_B.into(),
                r#where: Box::new(Expr::All(vec![])),
            })
        ),
        set(&[P1]),
    );
    // Persons cared for by a Person who has no carer link of their own: nobody
    // cares-for from P4/P5, so the reverse hop over Not(HasLink(carer)) is empty;
    // over HasLink(carer) it is the chain's targets.
    assert_eq!(
        ids(
            &duck,
            false,
            Some(Expr::OnBacklink {
                path: "carer".into(),
                model: G_P.into(),
                r#where: Box::new(Expr::Not(Box::new(Expr::HasLink {
                    path: "carer".into(),
                    target: None
                }))),
            })
        ),
        Vec::<String>::new(),
    );
}

/// The untyped `Backlink` is deliberately NOT model-scoped (G5): it answers "what
/// references this resource, of any model". `Not(Backlink)` is scoped, and
/// intersecting with `All([])` restricts the referrers to the model.
#[test]
fn untyped_backlink_stays_unscoped() {
    let head = base();
    let duck = open_glob(&head);
    let to_p1 = || Expr::Backlink { target: P1.into() };

    // B1 —keyholder→ P1. Asked on Person, the Building still comes back.
    assert_eq!(ids(&duck, false, Some(to_p1())), set(&[B1]));
    assert_eq!(ids(&duck, true, Some(to_p1())), set(&[B1]));
    // Restricted to the model in scope.
    assert_eq!(
        ids(
            &duck,
            false,
            Some(Expr::All(vec![to_p1(), Expr::All(vec![])]))
        ),
        Vec::<String>::new(),
        "no PERSON references P1"
    );
    assert_eq!(
        ids(
            &duck,
            true,
            Some(Expr::All(vec![to_p1(), Expr::All(vec![])]))
        ),
        set(&[B1]),
    );
    // The negation's universe is the model in scope.
    assert_eq!(
        ids(&duck, true, Some(Expr::Not(Box::new(to_p1())))),
        set(&[B2]),
        "Buildings that do not reference P1"
    );
}

/// Through `open_layers` with an overlay the scoped universe is the COMPOSED
/// model: an overlay tile that gives B2 a keyholder takes it out of the negation,
/// a Building added by the overlay joins it, and a Person added by the overlay
/// stays out of a Building query.
#[test]
fn model_scope_composes_with_an_overlay() {
    let head = base();
    let overlay = emit(
        "over",
        // B2 re-emitted WITH a keyholder; B3 new, without one.
        vec![building(B2, &[P2]), building(B3, &[])],
        // P6 new.
        vec![person(P6, None, None)],
    );
    let base_only = DuckReader::open_layers(&[head.as_path()]).expect("open base");
    let layered =
        DuckReader::open_layers(&[head.as_path(), overlay.as_path()]).expect("open layered");

    assert_eq!(ids(&base_only, true, Some(no_keyholder())), set(&[B2]));
    assert_eq!(
        ids(&layered, true, Some(no_keyholder())),
        set(&[B3]),
        "overlay: B2 gained a keyholder (out), B3 is new (in), no Person leaks in"
    );
    assert_eq!(ids(&layered, true, None), set(&[B1, B2, B3]));
    assert_eq!(
        ids(&layered, true, Some(Expr::All(vec![]))),
        set(&[B1, B2, B3])
    );
    assert_eq!(
        ids(&layered, false, None),
        set(&[P1, P2, P3, P4, P5, P6]),
        "the Person universe picks up the overlay's P6 and no Building"
    );
    // A hop whose inner universe lives partly in the overlay: Persons who are
    // keyholder of any Building = P1 (base edge) + P2 (overlay edge).
    assert_eq!(
        ids(
            &layered,
            false,
            Some(Expr::OnBacklink {
                path: "keyholder".into(),
                model: G_B.into(),
                r#where: Box::new(Expr::All(vec![])),
            })
        ),
        set(&[P1, P2]),
    );
    // Untyped backlink to P2 crosses models and layers: P1 (carer, base) and B2
    // (keyholder, overlay); scoped to Building it is B2 alone.
    let to_p2 = || Expr::Backlink { target: P2.into() };
    assert_eq!(ids(&layered, true, Some(to_p2())), set(&[B2, P1]));
    assert_eq!(
        ids(
            &layered,
            true,
            Some(Expr::All(vec![to_p2(), Expr::All(vec![])]))
        ),
        set(&[B2]),
    );
}

/// The resource-identity leaf (AUDIT G1): `Resource { ids }` selects those ids
/// THEMSELVES, intersected with the model in scope — the anchor a forward walk
/// from a known resource needs, and the way to say "other than this one".
#[test]
fn resource_leaf_selects_the_ids_within_the_model() {
    let head = base();
    let duck = open_glob(&head);
    let res = |xs: &[&str]| Expr::Resource {
        ids: xs.iter().map(|s| s.to_string()).collect(),
    };
    const ABSENT: &str = "0d000000-0000-4000-8000-0000000000dd";

    // The ids themselves; an id of another model or one the head lacks drops out.
    assert_eq!(ids(&duck, true, Some(res(&[B1, P1, ABSENT]))), set(&[B1]));
    assert_eq!(ids(&duck, false, Some(res(&[B1, P1, ABSENT]))), set(&[P1]));
    assert_eq!(ids(&duck, false, Some(res(&[P2, P1, P2]))), set(&[P1, P2]));
    assert_eq!(ids(&duck, true, Some(res(&[]))), Vec::<String>::new());
    // Exact, so it negates — within the model.
    assert_eq!(
        ids(&duck, true, Some(Expr::Not(Box::new(res(&[B1]))))),
        set(&[B2])
    );

    // Forward from a seed: who P1's carer link points at (P2) — the seed is the
    // hop's SOURCE, which no other leaf can name.
    let step = |inner: Expr| Expr::OnBacklink {
        path: "carer".into(),
        model: G_P.into(),
        r#where: Box::new(inner),
    };
    assert_eq!(ids(&duck, false, Some(step(res(&[P1])))), set(&[P2]));
    // Scope follows the hop: the seed is resolved as a BUILDING here, so a Person
    // id anchors nothing and the Building's keyholder comes back.
    let keyholders_of = |seed: Expr| Expr::OnBacklink {
        path: "keyholder".into(),
        model: G_B.into(),
        r#where: Box::new(seed),
    };
    assert_eq!(
        ids(&duck, false, Some(keyholders_of(res(&[B1])))),
        set(&[P1])
    );
    assert_eq!(
        ids(&duck, false, Some(keyholders_of(res(&[P1])))),
        Vec::<String>::new(),
        "a Person id is not a Building"
    );
    // The Q1 shape, IR-native: everything within 3 carer steps of P1, P1 excluded.
    let walk = Expr::All(vec![
        Expr::Any(vec![
            step(res(&[P1])),
            step(step(res(&[P1]))),
            step(step(step(res(&[P1])))),
        ]),
        Expr::Not(Box::new(res(&[P1]))),
    ]);
    assert_eq!(ids(&duck, false, Some(walk)), set(&[P2, P3, P4]));

    // Layered: an id whose only tiles are in the overlay resolves; scope still holds.
    let overlay = emit(
        "over-res",
        vec![building(B3, &[P2])],
        vec![person(P6, None, None)],
    );
    let layered =
        DuckReader::open_layers(&[head.as_path(), overlay.as_path()]).expect("open layered");
    assert_eq!(
        ids(&layered, true, Some(res(&[B1, B3, P6]))),
        set(&[B1, B3])
    );
    assert_eq!(
        ids(&layered, false, Some(keyholders_of(res(&[B3])))),
        set(&[P2]),
        "seed and its edge both live in the overlay"
    );
}

/// `Not` beside a typed positive inside an `All` is a RELATIVE complement
/// (`P EXCEPT N`, no scan of the model): it removes N from the positive siblings'
/// result and does not by itself re-check model membership. That only shows when
/// the link data breaks its declared target model, pinned down here on purpose:
/// P7's `carer` link (Person → Person by the schema) points at a BUILDING.
#[test]
fn not_beside_a_typed_positive_does_not_recheck_model_membership() {
    const P7: &str = "0c000000-0000-4000-8000-000000000007";
    let head = emit(
        "xmodel",
        vec![building(B1, &[P1]), building(B2, &[])],
        vec![
            person(P1, Some(P2), Some(B2)),
            person(P2, None, None),
            person(P5, None, None),
            // The off-schema link: a Person's carer that is a Building.
            person(P7, Some(B1), None),
        ],
    );
    let res = |xs: &[&str]| Expr::Resource {
        ids: xs.iter().map(|s| s.to_string()).collect(),
    };
    let not = |e: Expr| Expr::Not(Box::new(e));
    let cared_for_by = |seed: &str| Expr::OnBacklink {
        path: "carer".into(),
        model: G_P.into(),
        r#where: Box::new(res(&[seed])),
    };

    for duck in [
        open_glob(&head),
        DuckReader::open_layers(&[head.as_path()]).expect("open_layers"),
    ] {
        // The reverse hop alone has always returned its targets as the data has
        // them — here a Building, on a Person query.
        assert_eq!(ids(&duck, false, Some(cared_for_by(P7))), set(&[B1]));
        // With a Not sibling the answer is that same set minus N: B1 stays. (The
        // universe lowering used to intersect it away.)
        assert_eq!(
            ids(
                &duck,
                false,
                Some(Expr::All(vec![cared_for_by(P7), not(res(&[P5]))]))
            ),
            set(&[B1]),
            "relative complement: consistent with the hop alone"
        );
        // Re-checking membership is explicit: intersect with the model.
        assert_eq!(
            ids(
                &duck,
                false,
                Some(Expr::All(vec![
                    cared_for_by(P7),
                    Expr::All(vec![]),
                    not(res(&[P5]))
                ]))
            ),
            Vec::<String>::new(),
            "All([]) as a positive sibling restricts to Persons"
        );
        // Well-typed data is unaffected: P1's carer target is P2, minus nothing /
        // minus itself.
        assert_eq!(
            ids(
                &duck,
                false,
                Some(Expr::All(vec![cared_for_by(P1), not(res(&[P5]))]))
            ),
            set(&[P2])
        );
        assert_eq!(
            ids(
                &duck,
                false,
                Some(Expr::All(vec![cared_for_by(P1), not(res(&[P2]))]))
            ),
            Vec::<String>::new()
        );
        // An UNTYPED positive keeps the universe lowering: referrers of P1 are B1
        // (keyholder); beside a Not they are restricted to the query's model.
        let to_p1 = || Expr::Backlink { target: P1.into() };
        assert_eq!(
            ids(
                &duck,
                false,
                Some(Expr::All(vec![to_p1(), not(res(&[P5]))]))
            ),
            Vec::<String>::new(),
            "All([Backlink, Not]) on Person: no Person references P1"
        );
        assert_eq!(
            ids(&duck, true, Some(Expr::All(vec![to_p1(), not(res(&[B2]))]))),
            set(&[B1])
        );
        // Only Nots: still the complement within the model.
        assert_eq!(
            ids(
                &duck,
                false,
                Some(Expr::All(vec![not(res(&[P1])), not(res(&[P2]))]))
            ),
            set(&[P5, P7])
        );
    }
}

/// The other case where the relative complement differs from the old universe
/// lowering, on a REAL offline slice (`excise`): a hop target that is a
/// reference-grade resource. The slice names it (`resources` row) and keeps the
/// edge to it, but carries none of its tiles, so it is outside the model's
/// universe. `OnBacklink` alone has always returned it; beside a `Not` it now
/// still does; `All([])` as a positive sibling is how to filter it out again.
#[test]
fn not_beside_a_hop_keeps_a_reference_grade_target_in_an_offline_slice() {
    let head = base();
    let full = open_glob(&head);
    // Full grade: B1, B2, P1. Reference grade: P2 — P1's carer target (the 2-hop).
    let slice = scratch("slice");
    let own = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    full.excise(&own(&[B1, B2, P1]), &own(&[P2]), None, &slice, "slice")
        .expect("excise");

    let res = |xs: &[&str]| Expr::Resource {
        ids: xs.iter().map(|s| s.to_string()).collect(),
    };
    let not = |e: Expr| Expr::Not(Box::new(e));
    let cared_for_by_p1 = || Expr::OnBacklink {
        path: "carer".into(),
        model: G_P.into(),
        r#where: Box::new(res(&[P1])),
    };

    for duck in [
        open_glob(&slice),
        DuckReader::open_layers(&[slice.as_path()]).expect("open_layers slice"),
    ] {
        // P2 really is reference grade here: named, but with no tiles.
        let mut tiled = duck.tile_resource_ids().unwrap();
        tiled.sort();
        assert_eq!(tiled, set(&[B1, B2, P1]));
        assert!(duck.entry_resource_ids().unwrap().contains(&P2.to_string()));
        assert_eq!(
            ids(&duck, false, None),
            set(&[P1]),
            "the Person universe of the slice is its tiled Persons"
        );

        // 1. The hop alone returns the reference-grade target.
        assert_eq!(ids(&duck, false, Some(cared_for_by_p1())), set(&[P2]));
        // 2. Beside a Not that does not name it, it is still returned (the old
        //    `INTERSECT (universe EXCEPT N)` dropped it for having no tiles).
        assert_eq!(
            ids(
                &duck,
                false,
                Some(Expr::All(vec![cared_for_by_p1(), not(res(&[P1]))]))
            ),
            set(&[P2]),
            "relative complement keeps a reference-grade hop target"
        );
        //    …and N still removes what it matches: "has no carer link" is true of
        //    every tiled Person but P1, and says nothing of P2, whose own edges the
        //    slice does not carry — so subtracting HasLink(carer) leaves P2 too.
        assert_eq!(
            ids(
                &duck,
                false,
                Some(Expr::All(vec![
                    cared_for_by_p1(),
                    not(Expr::HasLink {
                        path: "carer".into(),
                        target: None
                    })
                ]))
            ),
            set(&[P2])
        );
        // 3. `All([])` as a positive sibling restores model-membership filtering.
        assert_eq!(
            ids(
                &duck,
                false,
                Some(Expr::All(vec![
                    cared_for_by_p1(),
                    Expr::All(vec![]),
                    not(res(&[P1]))
                ]))
            ),
            Vec::<String>::new(),
            "All([]) restricts to resources the slice carries tiles for"
        );
    }
}
