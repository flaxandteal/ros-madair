// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Addressing fields by ontology property and models by ontology class.**
//!
//! The engine keys everything by model node, so a query normally has to know each
//! model's alias for "the same" relationship. The graphs the reader is handed
//! already carry the ontology annotations (a link node's `parentproperty`, a
//! model root's `ontologyclass`), so the compiler can expand
//! `{"property": P}` / `{"class": C}` over them at compile time — no format or
//! emitter change. Here: Event and Survey both record who carried the work out
//! (CIDOC P14) under DIFFERENT aliases (`carried_out_by`, `surveyor`), targeting
//! Persons and Organisations.
//!
//! Self-contained: a four-model corpus emitted via the real engine, plus an
//! overlay emitted the same way.

use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::{DuckReader, OntologyExpansion};
use ros_madair_handlers::default_registry;
use ros_madair_query::{by_class, by_property, Expr, FieldRef, Measure, ModelRef, Query};
use serde_json::{json, Value};

const P14: &str = "http://www.cidoc-crm.org/cidoc-crm/P14_carried_out_by";
const ASSISTED: &str = "https://example.org/onto#assisted_by";
const P107I: &str = "http://www.cidoc-crm.org/cidoc-crm/P107i_is_current_or_former_member_of";
const P14I: &str = "http://www.cidoc-crm.org/cidoc-crm/P14i_performed";
const P107: &str = "http://www.cidoc-crm.org/cidoc-crm/P107_has_current_or_former_member";
const E5: &str = "http://www.cidoc-crm.org/cidoc-crm/E5_Event";
const E7: &str = "http://www.cidoc-crm.org/cidoc-crm/E7_Activity";
const E21: &str = "http://www.cidoc-crm.org/cidoc-crm/E21_Person";
const E39: &str = "http://www.cidoc-crm.org/cidoc-crm/E39_Actor";
const E74: &str = "http://www.cidoc-crm.org/cidoc-crm/E74_Group";

const G_EVENT: &str = "e0000000-0000-4000-8000-0000000000a0";
const G_SURVEY: &str = "50000000-0000-4000-8000-0000000000a0";
const G_PERSON: &str = "c0000000-0000-4000-8000-0000000000a0";
const G_ORG: &str = "a0000000-0000-4000-8000-0000000000a0";

const EV1: &str = "0e000000-0000-4000-8000-000000000001";
const EV2: &str = "0e000000-0000-4000-8000-000000000002";
const S1: &str = "05000000-0000-4000-8000-000000000001";
const S2: &str = "05000000-0000-4000-8000-000000000002";
const S3: &str = "05000000-0000-4000-8000-000000000003";
const P1: &str = "0c000000-0000-4000-8000-000000000001";
const P2: &str = "0c000000-0000-4000-8000-000000000002";
const P3: &str = "0c000000-0000-4000-8000-000000000003";
const P4: &str = "0c000000-0000-4000-8000-000000000004";
const O1: &str = "0a000000-0000-4000-8000-000000000001";
const O2: &str = "0a000000-0000-4000-8000-000000000002";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-onto-{tag}-{}-{n}", std::process::id()));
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
/// `(alias, parentproperty)` as fields 1.. — each its own nodegroup.
fn model(graph: &str, name: &str, classes: &[&str], links: &[(&str, &str)]) -> Value {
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
    let mut nodes = vec![root];
    let mut nodegroups = vec![];
    let mut edges = vec![];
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
        nodegroups.push(json!({"nodegroupid": ng(graph, n), "cardinality": "1",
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
    for (i, (alias, prop)) in links.iter().enumerate() {
        field(i as u8 + 1, alias, "resource-instance-list", Some(prop));
    }
    json!({"graph": [{"graphid": graph, "name": name, "root": nodes[0].clone(),
                      "nodes": nodes, "nodegroups": nodegroups, "edges": edges}]})
}

fn event_graph() -> Value {
    // Typed under two classes: an Event that is also an Activity.
    model(G_EVENT, "Event", &[E5, E7], &[("carried_out_by", P14)])
}
fn survey_graph() -> Value {
    model(
        G_SURVEY,
        "Survey",
        &[E7],
        &[("surveyor", P14), ("assistant", ASSISTED)],
    )
}
fn person_graph() -> Value {
    let mut g = model(G_PERSON, "Person", &[E21], &[("member_of", P107I)]);
    // `member_of` declares its target model and, Arches-style, the INVERSE
    // property of the relation in its own config — no caller map needed for it.
    for node in g["graph"][0]["nodes"].as_array_mut().unwrap() {
        if node["alias"] == "member_of" {
            node["config"] = json!({"graphs": [{"graphid": G_ORG, "ontologyProperty": "",
                                               "inverseOntologyProperty": P107}]});
        }
    }
    g
}
fn org_graph() -> Value {
    model(G_ORG, "Organisation", &[E74], &[])
}

/// A resource: its label tile plus one link tile per `(field number, target)`.
fn resource(graph: &str, r: &str, links: &[(u8, &str)]) -> Value {
    let mut tiles = vec![json!({
        "tileid": format!("1{}", &r[1..]), "nodegroup_id": ng(graph, 0), "parenttile_id": null,
        "resourceinstance_id": r, "sortorder": 0, "provisionaledits": null,
        "data": {nid(graph, 0): {"en": {"value": r, "direction": "ltr"}}}})];
    for (i, (field, target)) in links.iter().enumerate() {
        tiles.push(json!({
            "tileid": format!("{}{}", i + 2, &r[1..]), "nodegroup_id": ng(graph, *field),
            "parenttile_id": null, "resourceinstance_id": r, "sortorder": 0,
            "provisionaledits": null,
            "data": {nid(graph, *field): [{"resourceId": target}]}}));
    }
    json!({"resourceinstance": {"resourceinstanceid": r, "graph_id": graph, "name": r, "legacyid": null,
            "descriptors": {"en": {"name": r, "description": "", "map_popup": ""}}}, "tiles": tiles})
}

/// Emit a head from `(model slug, resources)`; all four graphs are always present.
fn emit(tag: &str, data: Vec<(&str, Vec<Value>)>) -> PathBuf {
    let dir = scratch(&format!("{tag}-in"));
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    for (g, v) in [
        (G_EVENT, event_graph()),
        (G_SURVEY, survey_graph()),
        (G_PERSON, person_graph()),
        (G_ORG, org_graph()),
    ] {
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

/// EV1 carried out by P1, EV2 by O1. S1 surveyed by P2 and assisted by P3; S2
/// surveyed by O1. P1 is a member of O2. P4 and O2 did nothing.
fn base() -> PathBuf {
    emit(
        "base",
        vec![
            (
                "event",
                vec![
                    resource(G_EVENT, EV1, &[(1, P1)]),
                    resource(G_EVENT, EV2, &[(1, O1)]),
                ],
            ),
            (
                "survey",
                vec![
                    resource(G_SURVEY, S1, &[(1, P2), (2, P3)]),
                    resource(G_SURVEY, S2, &[(1, O1)]),
                ],
            ),
            (
                "person",
                vec![
                    resource(G_PERSON, P1, &[(1, O2)]),
                    resource(G_PERSON, P2, &[]),
                    resource(G_PERSON, P3, &[]),
                    resource(G_PERSON, P4, &[]),
                ],
            ),
            (
                "org",
                vec![resource(G_ORG, O1, &[]), resource(G_ORG, O2, &[])],
            ),
        ],
    )
}

struct Models {
    all: Vec<StaticGraph>,
}
impl Models {
    fn load() -> Self {
        let g = |v: Value| -> StaticGraph {
            let mut g: StaticGraph = serde_json::from_value(v["graph"][0].clone()).unwrap();
            g.build_indices();
            g
        };
        Models {
            all: vec![
                g(event_graph()),
                g(survey_graph()),
                g(person_graph()),
                g(org_graph()),
            ],
        }
    }
    /// `(the model `scope`, every other model)`.
    fn around(&self, scope: &str) -> (&StaticGraph, Vec<&StaticGraph>) {
        let root = self.all.iter().find(|g| g.graphid == scope).unwrap();
        (
            root,
            self.all.iter().filter(|g| g.graphid != scope).collect(),
        )
    }
}

fn set(xs: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = xs.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

/// Resolve `w` with `scope` as the graph in hand and `model` as `Query.model`.
fn run(
    duck: &DuckReader,
    scope: &str,
    model: impl Into<ModelRef>,
    w: Option<Expr>,
    expansion: &OntologyExpansion,
) -> Result<Vec<String>, String> {
    let models = Models::load();
    let (root, linked) = models.around(scope);
    let query = Query {
        model: model.into(),
        r#where: w,
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    let mut v = duck
        .resolve_ids_linked_expanding(&query, root, &linked, &default_registry(), expansion)
        .map_err(|e| e.to_string())?;
    v.sort();
    Ok(v)
}
/// Exact matching, the query's model = `scope`; also checks `count_records`.
fn ids(duck: &DuckReader, scope: &str, w: Expr) -> Vec<String> {
    let v = run(
        duck,
        scope,
        scope,
        Some(w.clone()),
        &OntologyExpansion::default(),
    )
    .unwrap();
    let models = Models::load();
    let (root, linked) = models.around(scope);
    let query = Query {
        model: scope.into(),
        r#where: Some(w),
        measures: vec![Measure::CountRecords],
        limit: None,
    };
    assert_eq!(
        duck.count_records_linked(&query, root, &linked, &default_registry())
            .unwrap(),
        v.len()
    );
    v
}

fn open_glob(dir: &Path) -> DuckReader {
    DuckReader::open(dir.join("tiles_*.parquet").to_str().unwrap()).expect("open")
}
fn everything() -> Box<Expr> {
    Box::new(Expr::All(vec![]))
}
/// "is the `path` target of a `model` record" (any such record).
fn done_by(path: impl Into<FieldRef>, model: impl Into<ModelRef>) -> Expr {
    Expr::OnBacklink {
        path: path.into(),
        model: model.into(),
        r#where: everything(),
    }
}
/// "its `path` link points at a `model` record" (any such record).
fn points_at(path: impl Into<FieldRef>, model: impl Into<ModelRef>) -> Expr {
    Expr::OnLink {
        path: path.into(),
        model: model.into(),
        r#where: everything(),
    }
}
/// Restrict a hop's targets to the model in scope (a multi-target field reaches
/// Organisations too; see the relative-complement notes in the compiler).
fn in_model(e: Expr) -> Expr {
    Expr::All(vec![e, Expr::All(vec![])])
}

/// One property, two aliases: a hop by property is the union over both models'
/// fields, and equals what the alias-by-alias query returns.
#[test]
fn a_hop_by_property_unions_the_fields_that_carry_it() {
    let head = base();
    let duck = open_glob(&head);

    // By alias, a caller must know each model's name for the field.
    assert_eq!(
        ids(
            &duck,
            G_PERSON,
            in_model(done_by("carried_out_by", G_EVENT))
        ),
        set(&[P1])
    );
    assert_eq!(
        ids(&duck, G_PERSON, in_model(done_by("surveyor", G_SURVEY))),
        set(&[P2])
    );
    // By property + class: every Activity model, whatever it calls the field.
    assert_eq!(
        ids(
            &duck,
            G_PERSON,
            in_model(done_by(by_property(P14), by_class(E7)))
        ),
        set(&[P1, P2]),
        "Persons who carried out an Event or a Survey"
    );
    // The same hop asked of Organisation: O1, through both models.
    assert_eq!(
        ids(
            &duck,
            G_ORG,
            in_model(done_by(by_property(P14), by_class(E7)))
        ),
        set(&[O1])
    );
    // The hop alone returns the targets as the data has them, of either model.
    assert_eq!(
        ids(&duck, G_PERSON, done_by(by_property(P14), by_class(E7))),
        set(&[O1, P1, P2])
    );
    // Property with a NAMED model, and a class naming ONE model (E5 is Event only).
    assert_eq!(
        ids(
            &duck,
            G_PERSON,
            in_model(done_by(by_property(P14), G_SURVEY))
        ),
        set(&[P2])
    );
    assert_eq!(
        ids(
            &duck,
            G_PERSON,
            in_model(done_by(by_property(P14), by_class(E5)))
        ),
        set(&[P1])
    );
    // A leaf by property.
    assert_eq!(
        ids(
            &duck,
            G_SURVEY,
            Expr::HasLink {
                path: by_property(P14),
                target: Some(O1.into())
            }
        ),
        set(&[S2])
    );
    // Nested: Organisations with a member who carried out any activity (P1 → O2).
    assert_eq!(
        ids(
            &duck,
            G_ORG,
            Expr::OnBacklink {
                path: by_property(P107I),
                model: by_class(E21),
                r#where: Box::new(done_by(by_property(P14), by_class(E7))),
            }
        ),
        set(&[O2])
    );
}

/// Property + class on a FORWARD hop restricts to the models of that class.
#[test]
fn a_hop_by_property_and_class_restricts_to_the_matching_model() {
    let head = base();
    let duck = open_glob(&head);
    let p14 = by_property(P14);

    assert_eq!(
        ids(&duck, G_SURVEY, points_at(&p14, by_class(E21))),
        set(&[S1]),
        "Surveys carried out by a Person"
    );
    assert_eq!(
        ids(&duck, G_SURVEY, points_at(&p14, by_class(E74))),
        set(&[S2]),
        "Surveys carried out by an Organisation"
    );
    assert_eq!(
        ids(&duck, G_EVENT, points_at(&p14, by_class(E21))),
        set(&[EV1])
    );
    assert_eq!(
        ids(&duck, G_EVENT, points_at(&p14, by_class(E74))),
        set(&[EV2])
    );
    // …and composes: Events carried out by a member of some Organisation.
    assert_eq!(
        ids(
            &duck,
            G_EVENT,
            Expr::OnLink {
                path: p14.clone(),
                model: by_class(E21),
                r#where: Box::new(Expr::HasLink {
                    path: by_property(P107I),
                    target: None
                }),
            }
        ),
        set(&[EV1])
    );
    // Beside a Not it is a relative complement, like any typed positive.
    assert_eq!(
        ids(
            &duck,
            G_EVENT,
            Expr::All(vec![
                Expr::HasLink {
                    path: p14,
                    target: None
                },
                Expr::Not(Box::new(Expr::Resource {
                    ids: vec![EV1.into()]
                })),
            ])
        ),
        set(&[EV2])
    );
}

/// The sub-property / sub-class seam: nothing is inferred, the caller's lists are
/// taken as given.
#[test]
fn caller_supplied_sub_properties_and_sub_classes_widen_the_match() {
    let head = base();
    let duck = open_glob(&head);
    let exact = OntologyExpansion::default();
    let mut wide = OntologyExpansion::default();
    wide.sub_properties
        .insert(P14.into(), vec![ASSISTED.into()]);
    wide.sub_classes
        .insert(E39.into(), vec![E21.into(), E74.into()]);

    let who = in_model(done_by(by_property(P14), by_class(E7)));
    assert_eq!(
        run(&duck, G_PERSON, G_PERSON, Some(who.clone()), &exact).unwrap(),
        set(&[P1, P2])
    );
    assert_eq!(
        run(&duck, G_PERSON, G_PERSON, Some(who), &wide).unwrap(),
        set(&[P1, P2, P3]),
        "with `assisted_by` listed under P14, the assistant counts"
    );

    // E39_Actor is not a class any model stores.
    let by_actor = points_at(by_property(P14), by_class(E39));
    let err = run(&duck, G_SURVEY, G_SURVEY, Some(by_actor.clone()), &exact).unwrap_err();
    assert!(
        err.contains(&format!("no supplied model has class '{E39}'")),
        "{err}"
    );
    assert_eq!(
        run(&duck, G_SURVEY, G_SURVEY, Some(by_actor), &wide).unwrap(),
        set(&[S1, S2]),
        "with Person and Group listed under Actor, both surveys"
    );
}

/// `Query.model` by class: the results span the models of the class.
#[test]
fn a_class_addressed_query_spans_models() {
    let head = base();
    let duck = open_glob(&head);
    let exact = OntologyExpansion::default();
    let activity = by_class(E7);

    // Whichever graph the caller happens to hold, the class decides.
    for scope in [G_EVENT, G_ORG] {
        assert_eq!(
            run(&duck, scope, &activity, None, &exact).unwrap(),
            set(&[EV1, EV2, S1, S2]),
            "every Activity, of either model"
        );
        assert_eq!(
            run(
                &duck,
                scope,
                &activity,
                Some(points_at(by_property(P14), by_class(E21))),
                &exact
            )
            .unwrap(),
            set(&[EV1, S1]),
            "Activities carried out by a Person"
        );
    }
    assert_eq!(
        run(&duck, G_EVENT, by_class(E5), None, &exact).unwrap(),
        set(&[EV1, EV2])
    );
    // Not is taken within each model, then unioned.
    assert_eq!(
        run(
            &duck,
            G_EVENT,
            &activity,
            Some(Expr::Not(Box::new(Expr::HasLink {
                path: by_property(P14),
                target: Some(O1.into())
            }))),
            &exact
        )
        .unwrap(),
        set(&[EV1, S1])
    );
}

/// Errors name the model and list what it does carry.
#[test]
fn errors_list_what_the_models_carry() {
    let head = base();
    let duck = open_glob(&head);
    let exact = OntologyExpansion::default();
    let err = |scope: &str, w: Expr| run(&duck, scope, scope, Some(w), &exact).unwrap_err();

    let e = err(
        G_SURVEY,
        Expr::HasLink {
            path: by_property(P107I),
            target: None,
        },
    );
    assert!(
        e.contains(&format!(
            "no link field of model 'Survey' ({G_SURVEY}) carries property '{P107I}'; its link \
             fields carry: surveyor: {P14}, assistant: {ASSISTED}"
        )),
        "{e}"
    );
    let e = err(G_SURVEY, points_at("surveyor", by_class("ex:Nothing")));
    assert!(
        e.contains("no supplied model has class 'ex:Nothing'; the supplied models are: ")
            && e.contains(&format!("'Event' ({G_EVENT}): {E5} | {E7}"))
            && e.contains(&format!("'Organisation' ({G_ORG}): {E74}")),
        "{e}"
    );
    // The unknown-alias error is what it always was.
    let e = err(
        G_SURVEY,
        Expr::HasLink {
            path: "nope".into(),
            target: None,
        },
    );
    assert!(e.contains("unknown path alias 'nope'"), "{e}");
}

/// Through `open_layers` with an overlay: the expansion is over the same composed
/// views, so an overlay's edges and resources take part.
#[test]
fn ontology_addressing_composes_with_an_overlay() {
    let head = base();
    let overlay = emit(
        "over",
        vec![
            // S3 is new and surveyed by P4; EV1 is re-emitted, now carried out by O1.
            ("survey", vec![resource(G_SURVEY, S3, &[(1, P4)])]),
            ("event", vec![resource(G_EVENT, EV1, &[(1, O1)])]),
        ],
    );
    let base_only = DuckReader::open_layers(&[head.as_path()]).expect("open base");
    let layered =
        DuckReader::open_layers(&[head.as_path(), overlay.as_path()]).expect("open layered");
    let who = || in_model(done_by(by_property(P14), by_class(E7)));

    assert_eq!(ids(&base_only, G_PERSON, who()), set(&[P1, P2]));
    assert_eq!(
        ids(&layered, G_PERSON, who()),
        set(&[P2, P4]),
        "overlay: P4 surveyed S3 (in); EV1's P1 link was replaced by O1 (out)"
    );
    assert_eq!(
        ids(
            &layered,
            G_EVENT,
            points_at(by_property(P14), by_class(E74))
        ),
        set(&[EV1, EV2])
    );
    assert_eq!(
        run(
            &layered,
            G_PERSON,
            by_class(E7),
            Some(points_at(by_property(P14), by_class(E21))),
            &OntologyExpansion::default()
        )
        .unwrap(),
        set(&[S1, S3]),
        "class-addressed query over the composed head"
    );
}

/// The caller's inverse knowledge: P14 ↔ P14i (written one way, read both).
fn p14_inverse() -> OntologyExpansion {
    let mut x = OntologyExpansion::default();
    x.inverse_properties.insert(P14.into(), P14I.into());
    x
}
fn res(xs: &[&str]) -> Expr {
    Expr::Resource {
        ids: xs.iter().map(|s| s.to_string()).collect(),
    }
}

/// A link addressed from its far side by the inverse property returns exactly
/// what the hand-written opposite-direction alias query returns — for each of
/// the three link predicates.
#[test]
fn an_inverse_property_addresses_the_link_from_the_far_side() {
    let head = base();
    let duck = open_glob(&head);
    let x = p14_inverse();
    let exact = OntologyExpansion::default();
    let q = |scope: &str, w: Expr| run(&duck, scope, scope, Some(w), &x).unwrap();
    let hand = |scope: &str, w: Expr| run(&duck, scope, scope, Some(w), &exact).unwrap();
    fn back(path: impl Into<FieldRef>, model: impl Into<ModelRef>, w: Expr) -> Expr {
        Expr::OnBacklink {
            path: path.into(),
            model: model.into(),
            r#where: Box::new(w),
        }
    }
    fn fwd(path: impl Into<FieldRef>, model: impl Into<ModelRef>, w: Expr) -> Expr {
        Expr::OnLink {
            path: path.into(),
            model: model.into(),
            r#where: Box::new(w),
        }
    }
    let all = || Expr::All(vec![]);
    let p14i = by_property(P14I);

    // --- HasLink: "performed something" -----------------------------------
    let performed = Expr::HasLink {
        path: p14i.clone(),
        target: None,
    };
    let by_hand = Expr::Any(vec![
        back("carried_out_by", G_EVENT, all()),
        back("surveyor", G_SURVEY, all()),
    ]);
    assert_eq!(q(G_PERSON, performed.clone()), hand(G_PERSON, by_hand));
    // Like the reverse hop it IS, it returns the links' targets as the data has
    // them — these fields also reach Organisations; `All([])` restricts.
    assert_eq!(q(G_PERSON, performed.clone()), set(&[O1, P1, P2]));
    assert_eq!(q(G_PERSON, in_model(performed.clone())), set(&[P1, P2]));
    assert_eq!(q(G_ORG, in_model(performed.clone())), set(&[O1]));
    // With a target: "this —P14i→ S1" is "S1 —P14→ this".
    let performed_s1 = Expr::HasLink {
        path: p14i.clone(),
        target: Some(S1.into()),
    };
    assert_eq!(
        q(G_PERSON, performed_s1.clone()),
        hand(
            G_PERSON,
            Expr::Any(vec![
                back("carried_out_by", G_EVENT, res(&[S1])),
                back("surveyor", G_SURVEY, res(&[S1])),
            ])
        )
    );
    assert_eq!(q(G_PERSON, performed_s1), set(&[P2]));

    // --- OnLink: "performed a <model> matching W" -------------------------
    let these = || res(&[EV1, S1, S2]);
    assert_eq!(
        q(G_PERSON, fwd(&p14i, G_SURVEY, these())),
        hand(G_PERSON, back("surveyor", G_SURVEY, these()))
    );
    assert_eq!(q(G_PERSON, fwd(&p14i, G_SURVEY, these())), set(&[O1, P2]));
    assert_eq!(
        q(G_PERSON, fwd(&p14i, by_class(E7), these())),
        hand(
            G_PERSON,
            Expr::Any(vec![
                back("carried_out_by", G_EVENT, these()),
                back("surveyor", G_SURVEY, these()),
            ])
        )
    );
    assert_eq!(
        q(G_PERSON, in_model(fwd(&p14i, by_class(E7), these()))),
        set(&[P1, P2])
    );

    // --- OnBacklink: "is what a <model> matching W performed" --------------
    assert_eq!(
        q(G_SURVEY, back(&p14i, G_PERSON, res(&[P2]))),
        hand(G_SURVEY, fwd("surveyor", G_PERSON, res(&[P2])))
    );
    assert_eq!(q(G_SURVEY, back(&p14i, G_PERSON, res(&[P2]))), set(&[S1]));
    let members = || Expr::HasLink {
        path: "member_of".into(),
        target: None,
    };
    assert_eq!(
        q(G_EVENT, back(&p14i, by_class(E21), members())),
        hand(G_EVENT, fwd("carried_out_by", G_PERSON, members()))
    );
    assert_eq!(
        q(G_EVENT, back(&p14i, by_class(E21), members())),
        set(&[EV1])
    );

    // Without the map the inverse name resolves to nothing — no guessing — and
    // the error says what the model can be reached by.
    let err = run(&duck, G_PERSON, G_PERSON, Some(performed), &exact).unwrap_err();
    assert!(err.contains(&format!("carries property '{P14I}'")), "{err}");
    assert!(
        err.contains("as an inverse it is reachable by: (nothing)"),
        "{err}"
    );
    let err = run(
        &duck,
        G_PERSON,
        G_PERSON,
        Some(Expr::HasLink {
            path: by_property(ASSISTED),
            target: None,
        }),
        &x,
    )
    .unwrap_err();
    assert!(
        err.contains(&format!("{P14I} (via 'Event'.carried_out_by)"))
            && err.contains(&format!("{P14I} (via 'Survey'.surveyor)")),
        "{err}"
    );
}

/// An inverse declared in the field's own config needs no caller map; and a
/// property that matches both forward and inversely is the union of the two.
#[test]
fn config_declared_inverse_and_forward_inverse_union() {
    let head = base();
    let duck = open_glob(&head);
    let exact = OntologyExpansion::default();
    let q =
        |scope: &str, w: Expr, x: &OntologyExpansion| run(&duck, scope, scope, Some(w), x).unwrap();

    // Person.member_of (P107i) declares P107 as its inverse toward Organisation.
    let has_member = Expr::HasLink {
        path: by_property(P107),
        target: None,
    };
    assert_eq!(
        q(G_ORG, has_member.clone(), &exact),
        q(
            G_ORG,
            Expr::OnBacklink {
                path: "member_of".into(),
                model: G_PERSON.into(),
                r#where: everything(),
            },
            &exact
        )
    );
    assert_eq!(
        q(G_ORG, has_member, &exact),
        set(&[O2]),
        "P1 is a member of O2"
    );
    assert_eq!(
        q(
            G_ORG,
            Expr::OnLink {
                path: by_property(P107),
                model: by_class(E21),
                r#where: Box::new(res(&[P1, P2])),
            },
            &exact
        ),
        set(&[O2]),
        "Organisations with P1 or P2 as a member"
    );
    // The declaration is per target model: toward Person it is not an inverse.
    assert!(run(
        &duck,
        G_PERSON,
        G_PERSON,
        Some(Expr::HasLink {
            path: by_property(P107),
            target: None
        }),
        &exact
    )
    .is_err());

    // Union: a (contrived) map making P107i ALSO the inverse of P14. On Person,
    // P107i is then its own `member_of` field (P1) plus being the P14 target of
    // an Event or Survey (P1, P2, and O1 as the data has it).
    let mut both = OntologyExpansion::default();
    both.inverse_properties.insert(P14.into(), P107I.into());
    let p107i = Expr::HasLink {
        path: by_property(P107I),
        target: None,
    };
    assert_eq!(
        q(G_PERSON, p107i.clone(), &exact),
        set(&[P1]),
        "forward only"
    );
    assert_eq!(
        q(G_PERSON, p107i, &both),
        set(&[O1, P1, P2]),
        "forward ∪ inverse"
    );
}

/// Inverse addressing through `open_layers` with an overlay.
#[test]
fn inverse_addressing_composes_with_an_overlay() {
    let head = base();
    let overlay = emit(
        "over-inv",
        vec![
            ("survey", vec![resource(G_SURVEY, S3, &[(1, P4)])]),
            ("event", vec![resource(G_EVENT, EV1, &[(1, O1)])]),
        ],
    );
    let base_only = DuckReader::open_layers(&[head.as_path()]).expect("open base");
    let layered =
        DuckReader::open_layers(&[head.as_path(), overlay.as_path()]).expect("open layered");
    let x = p14_inverse();
    let performed = || {
        in_model(Expr::HasLink {
            path: by_property(P14I),
            target: None,
        })
    };
    assert_eq!(
        run(&base_only, G_PERSON, G_PERSON, Some(performed()), &x).unwrap(),
        set(&[P1, P2])
    );
    assert_eq!(
        run(&layered, G_PERSON, G_PERSON, Some(performed()), &x).unwrap(),
        set(&[P2, P4]),
        "overlay: P4 surveyed S3 (in); EV1 is now carried out by O1, not P1 (out)"
    );
    // The reverse-hop form over the composed head: what did P4 perform?
    assert_eq!(
        run(
            &layered,
            G_SURVEY,
            G_SURVEY,
            Some(Expr::OnBacklink {
                path: by_property(P14I),
                model: by_class(E21),
                r#where: Box::new(res(&[P4])),
            }),
            &x
        )
        .unwrap(),
        set(&[S3])
    );
}
