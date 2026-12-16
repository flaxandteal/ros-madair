// SPDX-License-Identifier: AGPL-3.0-or-later
//! **A concept that two collections share**: filters, facets and layers.
//!
//! The catalogue has a row per (collection, concept), so a shared concept has
//! two rows and two DFS intervals, one under each parent chain. Its position is
//! the SET of its intervals:
//!
//! - `descendant_or_self_of(X)` matches a record's concept C when ANY interval
//!   of C lies within ANY interval of X;
//! - a roll-up counts a resource once per ancestor, the ancestors of C being the
//!   concepts with an interval containing any interval of C;
//! - `under: X` keeps the concepts with an interval inside any interval of X.
//!
//! The base catalogue, hand-written the way `build_concept_catalog` numbers it
//! (one shared counter, collection after collection):
//!
//! ```text
//! collection 1:  grand [0,4] -> { metals [1,3] -> { gold [2,2], silver [3,3] }, wood [4,4] }
//! collection 2:  colours [5,8] -> { yellow [6,7] -> { gold [7,7] }, blue [8,8] }
//! ```
//!
//! `gold` is the shared concept. Records, on one concept-list field `topic`:
//!
//! | r1   | r2     | r3     | r4   | r5     | r6 (one tile) | r7    | r8  |
//! |------|--------|--------|------|--------|---------------|-------|-----|
//! | gold | silver | metals | wood | yellow | gold, blue    | grand | odd |
//!
//! (`odd` is a value the catalogue does not list.) Every expectation is computed
//! from the parent table [`PARENTS`] and the record table, never from intervals.
//! The same checks run on the single-layer reader (`open_with_catalog`: the
//! view is the file) and the layered one (`open_layers`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::DuckReader;
use ros_madair_handlers::default_registry;
use ros_madair_query::{ConceptOp, Expr, FacetKey, FacetSpec, Measure, Query};

const NG: &str = "5efd0000-0000-4000-8000-000000000099";

/// (concept, its parents). `gold` has one in each collection.
const PARENTS: [(&str, &[&str]); 10] = [
    ("grand", &[]),
    ("metals", &["grand"]),
    ("gold", &["metals", "yellow"]),
    ("silver", &["metals"]),
    ("wood", &["grand"]),
    ("colours", &[]),
    ("yellow", &["colours"]),
    ("blue", &["colours"]),
    // Only in the overlay catalogues below.
    ("bronze", &["metals"]),
    ("crystal", &["glass"]),
];

/// The base catalogue: (concept, dfs_enter, dfs_leave).
const BASE_CATALOGUE: [(&str, i64, i64); 9] = [
    ("grand", 0, 4),
    ("metals", 1, 3),
    ("gold", 2, 2),
    ("silver", 3, 3),
    ("wood", 4, 4),
    ("colours", 5, 8),
    ("yellow", 6, 7),
    ("gold", 7, 7),
    ("blue", 8, 8),
];

type Records = BTreeMap<&'static str, Vec<&'static str>>;

fn base_records() -> Records {
    [
        ("r1", vec!["gold"]),
        ("r2", vec!["silver"]),
        ("r3", vec!["metals"]),
        ("r4", vec!["wood"]),
        ("r5", vec!["yellow"]),
        ("r6", vec!["gold", "blue"]),
        ("r7", vec!["grand"]),
        ("r8", vec!["odd"]),
    ]
    .into_iter()
    .collect()
}

/// `concept` and everything above it, through every parent.
fn ancestors_or_self(concept: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut open = vec![concept.to_string()];
    while let Some(c) = open.pop() {
        if out.insert(c.clone()) {
            if let Some((_, ps)) = PARENTS.iter().find(|(id, _)| *id == c) {
                open.extend(ps.iter().map(|p| p.to_string()));
            }
        }
    }
    out
}

/// The records carrying `x` or anything below it.
fn expect_descendants(records: &Records, x: &str) -> Vec<String> {
    records
        .iter()
        .filter(|(_, vs)| vs.iter().any(|v| ancestors_or_self(v).contains(x)))
        .map(|(r, _)| r.to_string())
        .collect()
}

/// The bucket counts of a `topic` facet: distinct resources per key, rolled up
/// or not, restricted to the keys at or below `under`.
fn expect_facet(records: &Records, rollup: bool, under: Option<&str>) -> BTreeMap<String, u64> {
    let mut by_key: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for (r, vs) in records {
        for v in vs {
            let keys = if rollup {
                ancestors_or_self(v)
            } else {
                BTreeSet::from([v.to_string()])
            };
            for k in keys {
                by_key.entry(k).or_default().insert(r);
            }
        }
    }
    by_key
        .into_iter()
        .filter(|(k, _)| under.is_none_or(|u| ancestors_or_self(k).contains(u)))
        .map(|(k, rs)| (k, rs.len() as u64))
        .collect()
}

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("rm-shared-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn graph() -> StaticGraph {
    serde_json::from_value(serde_json::json!({
        "graphid": "g", "name": "G",
        "root": {"nodeid": "root", "name": "Root", "datatype": "semantic", "graph_id": "g"},
        "nodes": [
            {"nodeid": "root", "name": "Root", "datatype": "semantic", "graph_id": "g"},
            {"nodeid": NG, "name": "Topic", "alias": "topic", "datatype": "reference",
             "nodegroup_id": NG, "graph_id": "g", "is_collector": true},
        ],
        "nodegroups": [{"nodegroupid": NG, "cardinality": "n", "parentnodegroup_id": null}],
        "edges": [{"domainnode_id": "root", "rangenode_id": NG, "graph_id": "g"}],
    }))
    .unwrap()
}

fn label(concept: &str) -> String {
    let mut c = concept.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// Write a layer directory: one tile per record (all its values on it), the
/// melted concept store, and a catalogue when `catalogue` is given.
fn write_layer(tag: &str, records: &Records, catalogue: Option<&[(&str, i64, i64)]>) -> PathBuf {
    write_layer_labelled(tag, records, catalogue, &[])
}

/// [`write_layer`], with `relabel` overriding the label of some concepts.
fn write_layer_labelled(
    tag: &str,
    records: &Records,
    catalogue: Option<&[(&str, i64, i64)]>,
    relabel: &[(&str, &str)],
) -> PathBuf {
    let label = |c: &str| -> String {
        relabel
            .iter()
            .find(|(id, _)| *id == c)
            .map(|(_, l)| l.to_string())
            .unwrap_or_else(|| label(c))
    };
    let dir = scratch(tag);
    let con = duckdb::Connection::open_in_memory().unwrap();
    let tiles: Vec<String> = records
        .keys()
        .map(|r| format!("('{r}','{NG}','t-{r}')"))
        .collect();
    // A layer with no records is a catalogue-only layer: no tiles file.
    if !tiles.is_empty() {
        con.execute_batch(&format!(
            "COPY (SELECT * FROM (VALUES {}) t(resource_id, nodegroup_id, tileid)) TO '{}' (FORMAT PARQUET);",
            tiles.join(","),
            dir.join("tiles_g.parquet").display()
        ))
        .unwrap();
    }
    let melt: Vec<String> = records
        .iter()
        .flat_map(|(r, vs)| {
            vs.iter()
                .map(move |v| format!("('{r}','t-{r}','{NG}','{NG}','{v}')"))
        })
        .collect();
    if !melt.is_empty() {
        con.execute_batch(&format!(
            "COPY (SELECT * FROM (VALUES {}) ci(resource_id, tile_id, nodegroup_id, node_id, concept_id)) \
             TO '{}' (FORMAT PARQUET);",
            melt.join(","),
            dir.join("concepts_g.parquet").display()
        ))
        .unwrap();
    }
    if let Some(rows) = catalogue {
        let rows: Vec<String> = rows
            .iter()
            .map(|(c, e, l)| {
                format!(
                    "('{c}',{e}::BIGINT,{l}::BIGINT,'{}',[]::VARCHAR[])",
                    label(c)
                )
            })
            .collect();
        con.execute_batch(&format!(
            "COPY (SELECT * FROM (VALUES {}) c(concept_id, dfs_enter, dfs_leave, label, value_ids)) \
             TO '{}' (FORMAT PARQUET);",
            rows.join(","),
            dir.join("concept_catalog.parquet").display()
        ))
        .unwrap();
    }
    dir
}

fn concept(op: ConceptOp, v: &str) -> Expr {
    Expr::Concept {
        path: "topic".into(),
        op,
        value: v.into(),
    }
}
fn query(w: Option<Expr>) -> Query {
    Query {
        model: "g".into(),
        r#where: w,
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}
fn ids(reader: &DuckReader, w: Expr) -> Vec<String> {
    let mut r = reader
        .resolve_ids(&query(Some(w)), &graph(), &default_registry())
        .unwrap();
    r.sort();
    r
}
fn descendants(reader: &DuckReader, v: &str) -> Vec<String> {
    ids(reader, concept(ConceptOp::DescendantOrSelfOf, v))
}
/// (bucket counts, bucket labels) of a `topic` facet.
fn facet(
    reader: &DuckReader,
    rollup: bool,
    under: Option<&str>,
) -> (BTreeMap<String, u64>, BTreeMap<String, Option<String>>) {
    let spec = FacetSpec::Concept {
        field: "topic".into(),
        limit: None,
        rollup,
        under: under.map(str::to_string),
    };
    let res = reader
        .facet_counts(&query(None), &graph(), &default_registry(), &[spec])
        .unwrap();
    let mut counts = BTreeMap::new();
    let mut labels = BTreeMap::new();
    for b in &res.facets[0].buckets {
        let FacetKey::Concept(id) = &b.key else {
            panic!("not a concept key: {:?}", b.key)
        };
        assert!(
            counts.insert(id.clone(), b.count).is_none(),
            "bucket {id} listed twice"
        );
        labels.insert(id.clone(), b.label.clone());
    }
    (counts, labels)
}

/// Every check that holds for `records` under the base catalogue.
fn check(reader: &DuckReader, records: &Records, what: &str) {
    let set = |xs: &[&str]| -> Vec<String> { xs.iter().map(|s| s.to_string()).collect() };
    // `is`: exact membership, untouched by the catalogue.
    let carrying = |c: &str| -> Vec<String> {
        records
            .iter()
            .filter(|(_, vs)| vs.contains(&c))
            .map(|(r, _)| r.to_string())
            .collect()
    };
    for c in ["gold", "silver", "metals", "blue", "odd"] {
        assert_eq!(
            ids(reader, concept(ConceptOp::Is, c)),
            carrying(c),
            "{what}: is {c}"
        );
    }
    // The shared concept itself, each of its two parents, a grandparent in each
    // collection, single-interval concepts, and a value the catalogue lacks.
    for x in [
        "gold", "metals", "yellow", "grand", "colours", "silver", "wood", "blue", "odd", "nope",
    ] {
        let want = if x == "odd" || x == "nope" {
            vec![]
        } else {
            expect_descendants(records, x)
        };
        assert_eq!(
            descendants(reader, x),
            want,
            "{what}: descendant_or_self_of {x}"
        );
    }
    // The same set inside `on_tile` (the second place the compiler lowers it):
    // alone, and two conditions that only ONE tile satisfies together.
    for x in ["gold", "metals", "yellow", "grand"] {
        assert_eq!(
            ids(
                reader,
                Expr::OnTile(vec![concept(ConceptOp::DescendantOrSelfOf, x)])
            ),
            expect_descendants(records, x),
            "{what}: on_tile descendant_or_self_of {x}"
        );
    }
    let both: Vec<String> = records
        .iter()
        .filter(|(_, vs)| {
            vs.iter().any(|v| ancestors_or_self(v).contains("metals")) && vs.contains(&"blue")
        })
        .map(|(r, _)| r.to_string())
        .collect();
    assert_eq!(
        ids(
            reader,
            Expr::OnTile(vec![
                concept(ConceptOp::DescendantOrSelfOf, "metals"),
                concept(ConceptOp::Is, "blue"),
            ])
        ),
        both,
        "{what}: one tile below metals and blue"
    );
    // Facets: plain, rolled up, and under the shared concept, each parent and a
    // grandparent — with and without the roll-up.
    assert_eq!(
        facet(reader, false, None).0,
        expect_facet(records, false, None),
        "{what}: facet"
    );
    let (rolled, labels) = facet(reader, true, None);
    assert_eq!(rolled, expect_facet(records, true, None), "{what}: roll-up");
    for (id, l) in &labels {
        let want = (id != "odd").then(|| label(id));
        assert_eq!(*l, want, "{what}: the label of {id}");
    }
    for under in ["gold", "metals", "yellow", "grand", "colours", "silver"] {
        for rollup in [false, true] {
            assert_eq!(
                facet(reader, rollup, Some(under)).0,
                expect_facet(records, rollup, Some(under)),
                "{what}: facet under {under}, rollup {rollup}"
            );
        }
    }
    // Spelled out once, so the table-driven expectations are themselves checked
    // (base records only): gold's records count under BOTH parents, once each.
    if *records == base_records() {
        assert_eq!(descendants(reader, "gold"), set(&["r1", "r6"]));
        assert_eq!(
            descendants(reader, "metals"),
            set(&["r1", "r2", "r3", "r6"])
        );
        assert_eq!(descendants(reader, "yellow"), set(&["r1", "r5", "r6"]));
        assert_eq!(
            descendants(reader, "grand"),
            set(&["r1", "r2", "r3", "r4", "r6", "r7"])
        );
        assert_eq!(rolled["metals"], 4);
        assert_eq!(rolled["yellow"], 3);
        assert_eq!(rolled["grand"], 6);
        assert_eq!(rolled["colours"], 3, "r6 is gold AND blue: counted once");
        assert_eq!(rolled["gold"], 2);
        // `under: gold` is gold alone. A min/max over its two rows would span
        // [2,7] and let silver, wood, colours and yellow in.
        assert_eq!(
            facet(reader, true, Some("gold")).0,
            BTreeMap::from([("gold".to_string(), 2)])
        );
    }
}

fn open_single(dir: &Path) -> DuckReader {
    DuckReader::open_with_catalog(
        dir.join("tiles_g.parquet").to_str().unwrap(),
        dir.join("concept_catalog.parquet").to_str().unwrap(),
    )
    .unwrap()
}

#[test]
fn single_layer_a_shared_concept_is_below_both_parents() {
    let records = base_records();
    let dir = write_layer("single", &records, Some(&BASE_CATALOGUE));
    check(&open_single(&dir), &records, "single-layer");
}

#[test]
fn layered_a_shared_concept_is_below_both_parents() {
    let records = base_records();
    let dir = write_layer("layered", &records, Some(&BASE_CATALOGUE));
    let reader = DuckReader::open_layers(&[dir.as_path()]).unwrap();
    check(&reader, &records, "layered");
    // The view holds every row of the catalogue, the base layer's as written.
    let vocabulary = reader.vocabulary().unwrap();
    let mut rows: Vec<(String, i64, i64)> = vocabulary
        .intervals
        .iter()
        .map(|i| (i.concept_id.clone(), i.dfs_enter, i.dfs_leave))
        .collect();
    rows.sort_by_key(|r| r.1);
    let want: Vec<(String, i64, i64)> = BASE_CATALOGUE
        .iter()
        .map(|(c, e, l)| (c.to_string(), *e, *l))
        .collect();
    assert_eq!(rows, want);
    assert_eq!(
        reader.concept_label("gold").unwrap().as_deref(),
        Some("Gold")
    );
    assert_eq!(
        reader
            .concept_labels()
            .unwrap()
            .get("gold")
            .map(String::as_str),
        Some("Gold")
    );
}

/// An overlay with no catalogue re-tags records: r2 from silver to the shared
/// concept, r1 from the shared concept to wood, r5 cleared. The base catalogue
/// still places gold under both parents.
#[test]
fn an_overlay_that_retags_records_to_and_from_the_shared_concept() {
    let base = write_layer("retag-base", &base_records(), Some(&BASE_CATALOGUE));
    let changed: Records = [("r2", vec!["gold"]), ("r1", vec!["wood"]), ("r5", vec![])]
        .into_iter()
        .collect();
    let over = write_layer("retag-over", &changed, None);
    let mut records = base_records();
    records.extend(changed);
    let reader = DuckReader::open_layers(&[base.as_path(), over.as_path()]).unwrap();
    check(&reader, &records, "re-tag overlay");
    let set = |xs: &[&str]| -> Vec<String> { xs.iter().map(|s| s.to_string()).collect() };
    assert_eq!(descendants(&reader, "gold"), set(&["r2", "r6"]));
    assert_eq!(
        descendants(&reader, "yellow"),
        set(&["r2", "r6"]),
        "r2 is now below yellow too"
    );
    assert_eq!(descendants(&reader, "silver"), set(&[]));
}

/// **An overlay that ships a catalogue of its own — self-contained.** It
/// restates every collection (in another order, so every interval is
/// renumbered) and adds `bronze` under metals. The topmost layer listing a
/// concept supplies all of its rows; here that is the overlay for every
/// concept, so the whole hierarchy is the overlay's and everything is right.
#[test]
fn an_overlay_catalogue_that_restates_the_vocabulary_replaces_it() {
    let base = write_layer("full-base", &base_records(), Some(&BASE_CATALOGUE));
    // colours first this time, then grand; bronze is new.
    let overlay_catalogue = [
        ("colours", 0, 3),
        ("yellow", 1, 2),
        ("gold", 2, 2),
        ("blue", 3, 3),
        ("grand", 4, 9),
        ("metals", 5, 8),
        ("bronze", 6, 6),
        ("gold", 7, 7),
        ("silver", 8, 8),
        ("wood", 9, 9),
    ];
    let added: Records = [("r9", vec!["bronze"])].into_iter().collect();
    let over = write_layer("full-over", &added, Some(&overlay_catalogue));
    let mut records = base_records();
    records.extend(added);
    let reader = DuckReader::open_layers(&[base.as_path(), over.as_path()]).unwrap();
    check(&reader, &records, "restating overlay catalogue");
    assert!(descendants(&reader, "metals").contains(&"r9".to_string()));
    assert!(descendants(&reader, "grand").contains(&"r9".to_string()));
    // Every row comes from the overlay, in its band (above the base's numbers).
    let vocabulary = reader.vocabulary().unwrap();
    assert_eq!(vocabulary.intervals.len(), overlay_catalogue.len());
    assert!(vocabulary.intervals.iter().all(|i| i.dfs_enter > 1_000_000));
}

/// **An overlay catalogue that only adds.** A new collection, numbered from
/// zero as every catalogue is: `glass [0,1] -> crystal [1,1]`. Read raw, those
/// numbers fall inside the base's `grand [0,4]` and `metals [1,3]`, and crystal
/// would be a descendant of both by coincidence. Each layer's intervals are
/// kept in a band of their own, so it is not.
#[test]
fn an_overlay_catalogue_of_new_concepts_does_not_collide_with_the_base_numbering() {
    let base = write_layer("add-base", &base_records(), Some(&BASE_CATALOGUE));
    let added: Records = [("r9", vec!["crystal"])].into_iter().collect();
    let over = write_layer(
        "add-over",
        &added,
        Some(&[("glass", 0, 1), ("crystal", 1, 1)]),
    );
    let mut records = base_records();
    records.extend(added);
    let reader = DuckReader::open_layers(&[base.as_path(), over.as_path()]).unwrap();
    check(&reader, &records, "adding overlay catalogue");
    let set = |xs: &[&str]| -> Vec<String> { xs.iter().map(|s| s.to_string()).collect() };
    assert_eq!(descendants(&reader, "glass"), set(&["r9"]));
    assert_eq!(descendants(&reader, "crystal"), set(&["r9"]));
    assert!(!descendants(&reader, "grand").contains(&"r9".to_string()));
    assert!(!descendants(&reader, "metals").contains(&"r9".to_string()));
    assert_eq!(
        facet(&reader, true, Some("glass")).0,
        BTreeMap::from([("glass".to_string(), 1), ("crystal".to_string(), 1)])
    );
}

/// **An overlay catalogue that restates PART of the vocabulary: the limit.**
/// The overlay lists collection 2 only (`colours -> yellow -> gold`, `blue`),
/// renumbered from zero. The topmost layer listing a concept supplies ALL of
/// its rows, so gold's rows are now the overlay's one: its interval under
/// `metals`, which only the base stated, is gone with the base rows.
///
/// What happens, pinned as it is — a documented limitation, not the correct
/// answer: gold's records are found under yellow and colours and are MISSING
/// under metals and grand (the correct sets are in the comments). There is no
/// false match: the overlay's `blue [3,3]` and the base's `silver [3,3]` carry
/// the same raw numbers and stay unrelated. Hierarchy is not composed across
/// layers; an overlay catalogue must restate every collection its concepts
/// belong to (see `layered_concepts_select`).
#[test]
fn an_overlay_catalogue_that_restates_one_collection_drops_the_other_interval() {
    let records = base_records();
    let base = write_layer("part-base", &records, Some(&BASE_CATALOGUE));
    let over = write_layer(
        "part-over",
        &Records::new(),
        Some(&[
            ("colours", 0, 3),
            ("yellow", 1, 2),
            ("gold", 2, 2),
            ("blue", 3, 3),
        ]),
    );
    let reader = DuckReader::open_layers(&[base.as_path(), over.as_path()]).unwrap();
    let set = |xs: &[&str]| -> Vec<String> { xs.iter().map(|s| s.to_string()).collect() };
    // Right: the restated collection, and the concept itself.
    assert_eq!(descendants(&reader, "gold"), set(&["r1", "r6"]));
    assert_eq!(descendants(&reader, "yellow"), set(&["r1", "r5", "r6"]));
    assert_eq!(descendants(&reader, "colours"), set(&["r1", "r5", "r6"]));
    assert_eq!(descendants(&reader, "blue"), set(&["r6"]));
    // LIMIT: correct is r1 r2 r3 r6 — gold's records are lost under metals.
    assert_eq!(descendants(&reader, "metals"), set(&["r2", "r3"]));
    // LIMIT: correct is r1 r2 r3 r4 r6 r7.
    assert_eq!(
        descendants(&reader, "grand"),
        set(&["r2", "r3", "r4", "r7"])
    );
    // No false match from equal raw numbers in two layers.
    assert_eq!(descendants(&reader, "silver"), set(&["r2"]));
    assert_eq!(descendants(&reader, "wood"), set(&["r4"]));
    // The roll-up shows the same: gold counts under yellow and colours only.
    let (rolled, _) = facet(&reader, true, None);
    assert_eq!(rolled["yellow"], 3);
    assert_eq!(rolled["colours"], 3);
    assert_eq!(rolled["gold"], 2);
    assert_eq!(rolled["metals"], 2, "LIMIT: correct is 4");
    assert_eq!(rolled["grand"], 4, "LIMIT: correct is 6");
    // The view: gold has the overlay's single row; the base's two are replaced.
    let vocabulary = reader.vocabulary().unwrap();
    assert_eq!(
        vocabulary
            .intervals
            .iter()
            .filter(|i| i.concept_id == "gold")
            .count(),
        1
    );
}

/// **An overlay catalogue in the base's own numbering** (what a tiered head of
/// the same vocabulary is: a row-subset, intervals untouched). The two layers
/// form ONE band: a concept's rows are the union of the layers' rows, so gold
/// keeps the `[2,2]` position only the base lists, and stays below metals. The
/// overlay also corrects two labels; the topmost layer's label wins for the
/// concepts it lists, and the base's stands for the rest. Both orders.
#[test]
fn an_overlay_catalogue_in_the_same_numbering_is_unioned_and_its_labels_win() {
    let records = base_records();
    let base = write_layer("same-base", &records, Some(&BASE_CATALOGUE));
    // Collection 2 only, AS NUMBERED IN THE BASE; gold has one of its two rows.
    let over = write_layer_labelled(
        "same-over",
        &Records::new(),
        Some(&[
            ("colours", 5, 8),
            ("yellow", 6, 7),
            ("gold", 7, 7),
            ("blue", 8, 8),
        ]),
        &[("gold", "Aurum"), ("blue", "Azure")],
    );
    for (what, stack, top_is_overlay) in [
        ("overlay on top", [base.as_path(), over.as_path()], true),
        ("base on top", [over.as_path(), base.as_path()], false),
    ] {
        let reader = DuckReader::open_layers(&stack).unwrap();
        // Hierarchy: everything `check` asserts, but for the labels.
        for x in [
            "gold", "metals", "yellow", "grand", "colours", "silver", "wood", "blue",
        ] {
            assert_eq!(
                descendants(&reader, x),
                expect_descendants(&records, x),
                "{what}: {x}"
            );
        }
        let (rolled, labels) = facet(&reader, true, None);
        assert_eq!(
            rolled,
            expect_facet(&records, true, None),
            "{what}: roll-up"
        );
        for under in ["gold", "metals", "yellow", "grand"] {
            assert_eq!(
                facet(&reader, true, Some(under)).0,
                expect_facet(&records, true, Some(under)),
                "{what}: under {under}"
            );
        }
        // The view: the base's nine rows, each once, unshifted; gold has both.
        let vocabulary = reader.vocabulary().unwrap();
        let mut rows: Vec<(String, i64, i64)> = vocabulary
            .intervals
            .iter()
            .map(|i| (i.concept_id.clone(), i.dfs_enter, i.dfs_leave))
            .collect();
        rows.sort_by_key(|r| r.1);
        let want: Vec<(String, i64, i64)> = BASE_CATALOGUE
            .iter()
            .map(|(c, e, l)| (c.to_string(), *e, *l))
            .collect();
        assert_eq!(rows, want, "{what}");
        // Labels: the topmost layer that lists the concept decides, for every
        // row of it — including gold's `[2,2]` row, which only the base wrote.
        let (gold, blue) = if top_is_overlay {
            ("Aurum", "Azure")
        } else {
            ("Gold", "Blue")
        };
        assert_eq!(
            reader.concept_label("gold").unwrap().as_deref(),
            Some(gold),
            "{what}"
        );
        assert_eq!(
            reader.concept_label("blue").unwrap().as_deref(),
            Some(blue),
            "{what}"
        );
        assert_eq!(
            reader.concept_label("silver").unwrap().as_deref(),
            Some("Silver"),
            "{what}"
        );
        assert_eq!(
            labels["gold"].as_deref(),
            Some(gold),
            "{what}: the bucket label"
        );
        assert_eq!(labels["blue"].as_deref(), Some(blue), "{what}");
        assert_eq!(labels["metals"].as_deref(), Some("Metals"), "{what}");
        let map = reader.concept_labels().unwrap();
        assert_eq!(map.get("gold").map(String::as_str), Some(gold), "{what}");
        assert_eq!(map.get("wood").map(String::as_str), Some("Wood"), "{what}");
    }
}

/// Three layers: the base, a RENUMBERING overlay that restates everything, and
/// above it a layer in the BASE's numbering. The top layer joins the base's
/// band, and that band — its highest layer being the topmost — supplies the
/// concepts both bands list. Nothing is compared across the two numberings.
#[test]
fn a_same_numbering_layer_joins_its_band_across_a_renumbering_one() {
    let records = base_records();
    let base = write_layer("across-base", &records, Some(&BASE_CATALOGUE));
    let renumbered = write_layer(
        "across-renumbered",
        &Records::new(),
        Some(&[
            ("colours", 0, 3),
            ("yellow", 1, 2),
            ("gold", 2, 2),
            ("blue", 3, 3),
            ("grand", 4, 8),
            ("metals", 5, 7),
            ("gold", 6, 6),
            ("silver", 7, 7),
            ("wood", 8, 8),
        ]),
    );
    let top = write_layer(
        "across-top",
        &Records::new(),
        Some(&[("grand", 0, 4), ("wood", 4, 4)]),
    );
    let reader =
        DuckReader::open_layers(&[base.as_path(), renumbered.as_path(), top.as_path()]).unwrap();
    check(&reader, &records, "base, renumbered, base-numbered");
    // The reverse nesting: the renumbering layer on top wins outright.
    let reader =
        DuckReader::open_layers(&[base.as_path(), top.as_path(), renumbered.as_path()]).unwrap();
    check(&reader, &records, "base, base-numbered, renumbered");
}

/// A vocabulary where every concept has one interval behaves as it always did
/// (the same fixture as `tests/descendant.rs`, through both openers, with the
/// facets as well).
#[test]
fn single_interval_concepts_are_unchanged() {
    let records: Records = [
        ("r1", vec!["silver"]),
        ("r2", vec!["wood"]),
        ("r3", vec!["grand"]),
        ("r4", vec!["metals"]),
    ]
    .into_iter()
    .collect();
    let catalogue = [
        ("grand", 0, 3),
        ("metals", 1, 2),
        ("silver", 2, 2),
        ("wood", 3, 3),
    ];
    let dir = write_layer("plain", &records, Some(&catalogue));
    let set = |xs: &[&str]| -> Vec<String> { xs.iter().map(|s| s.to_string()).collect() };
    for (what, reader) in [
        ("single-layer", open_single(&dir)),
        (
            "layered",
            DuckReader::open_layers(&[dir.as_path()]).unwrap(),
        ),
    ] {
        assert_eq!(
            descendants(&reader, "grand"),
            set(&["r1", "r2", "r3", "r4"]),
            "{what}"
        );
        assert_eq!(descendants(&reader, "metals"), set(&["r1", "r4"]), "{what}");
        assert_eq!(descendants(&reader, "silver"), set(&["r1"]), "{what}");
        assert_eq!(descendants(&reader, "wood"), set(&["r2"]), "{what}");
        assert_eq!(
            facet(&reader, true, None).0,
            BTreeMap::from([
                ("grand".to_string(), 4),
                ("metals".to_string(), 2),
                ("silver".to_string(), 1),
                ("wood".to_string(), 1),
            ]),
            "{what}"
        );
        assert_eq!(
            facet(&reader, true, Some("metals")).0,
            BTreeMap::from([("metals".to_string(), 2), ("silver".to_string(), 1)]),
            "{what}"
        );
    }
}
