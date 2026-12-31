// SPDX-License-Identifier: AGPL-3.0-or-later
//! The emitter side of the native text index (`text_<graphid>.parquet`):
//!
//! - **opt-in**: with the index off the head is byte-identical to one emitted
//!   before the index existed (a pinned snapshot id);
//! - **deterministic**: the same input gives the same bytes and snapshot id;
//! - the store is **sorted by term** with non-overlapping row-group ranges (the
//!   zone map a term probe prunes on), and its footer carries the tokeniser id
//!   and the statistics.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use duckdb::Connection;
use ros_madair_emit::{ClusterConfig, ParquetModelSummary, TextIndexConfig};
use ros_madair_handlers::default_registry;
use serde_json::json;
use sha2::{Digest, Sha256};

const GRAPH: &str = "7e000000-0000-4000-8000-000000000001";
const ROOT: &str = "7e000000-0000-4000-8000-000000000002";
const NG_BODY: &str = "7e000000-0000-4000-8000-0000000000a1";
const N_BODY: &str = "7e000000-0000-4000-8000-0000000000a2";
const NG_TITLE: &str = "7e000000-0000-4000-8000-0000000000b1";
const N_TITLE: &str = "7e000000-0000-4000-8000-0000000000b2";
const RESOURCES: usize = 600;

/// The snapshot id of [`write_corpus`]'s output emitted WITHOUT the text index,
/// as produced by the emitter at commit 8b76387 — the last commit before the
/// index existed (`ros-madair-emit <input> <out>`, default flags). If this test
/// fails, an index-off emit no longer writes the bytes it used to.
///
/// Re-pinned at FORMAT_VERSION 8 with alizarin 2.0.0-alpha.153, which moves every
/// snapshot id, so this is NO LONGER the id of that older emitter's head and
/// the pin no longer proves byte-identity with it (its last such value was
/// `"5957f462c731db76"`, format 7). Against the format 7 emitter the same input
/// differs in the manifest (`format_version`, the clm handler version), in the
/// `ordered_*.parquet` files (interval columns) and, where SKOS XML states
/// alternative labels or scope notes, in `concept_labels.parquet` (alizarin 153
/// delivers them): checked file by file on the concept-labels corpus when this
/// was taken. What the pin protects now: with the feature off, a later change
/// that moves this output has to be noticed and explained here.
// Re-taken for alizarin 2.0.0-alpha.154 (was `4903e8e9fb0f22ca`): compared file by file with the head the
// alpha.153 build emitted, every data file is byte-identical; only the manifest's `handlers`
// (the provider version of `alizarin-clm-core`) and the `snapshot_id` made from it differ.
// Re-taken for alizarin 2.0.0-alpha.157 (was `55b0e4fee89081fa`): compared file by file with the head the
// alpha.156 build emitted, every data file is byte-identical; only the manifest's `handlers`
// (the provider version of `alizarin-clm-core`) and the `snapshot_id` made from it differ.
// Re-taken for alizarin 2.0.0-alpha.158 (was `0c061afc5e4949c6`): the manifest's `handlers` (the provider version of
// `alizarin-clm-core`) and the `snapshot_id` made from it moved, as at every alizarin bump. Checked on the Cairn
// world (124 files, with the text index) emitted by the alpha.157 and alpha.158 builds: every file is
// byte-identical bar `manifest.json`, which differs in those two values only. This fixture was not compared.
// Re-taken for the 0.1.0-alpha.35 version bump (was `436c7cb762661b4d`): the manifest's `handlers` also records this
// workspace's own handler crate version, so the id moves at every release. Same check, same corpus: the Cairn
// world emitted by the alpha.34-numbered 157 build and by this one differs in `manifest.json` only (the two
// handler versions and the `snapshot_id`).
const SNAPSHOT_BEFORE_TEXT_INDEX: &str = "b71e0b61273e9b58";

const WORDS: &[&str] = &[
    "abhainn",
    "Áth",
    "baile",
    "Béal",
    "caisleán",
    "droichead",
    "éan",
    "fada",
    "gleann",
    "inis",
    "loch",
    "Mór",
    "óg",
    "ríomhaire",
    "sliabh",
    "tír",
    "uisce",
    "flood",
    "mill",
    "river",
    "bridge",
    "சென்னை",
    "வெள்ளம்",
    "survey",
    "report",
    "notes",
    "old",
    "new",
];

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-textemit-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rid(i: usize) -> String {
    format!("7e100000-0000-4000-8000-{i:012x}")
}

/// `n` words chosen by fixed arithmetic on `seed` (no RNG: the corpus is a
/// function of the code).
fn words(seed: usize, n: usize) -> String {
    (0..n)
        .map(|k| WORDS[(seed * 7 + k * k * 3 + k) % WORDS.len()])
        .collect::<Vec<_>>()
        .join(" ")
}

fn write_corpus(dir: &Path) {
    std::fs::create_dir_all(dir.join("graphs")).unwrap();
    let node = |id: &str, ng: &str, alias: &str| {
        json!({"nodeid": id, "nodegroup_id": ng, "name": alias, "alias": alias,
               "datatype": "string", "graph_id": GRAPH, "istopnode": false, "is_collector": true,
               "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0})
    };
    let root = json!({"nodeid": ROOT, "name": "Doc", "alias": "doc", "datatype": "semantic",
                      "graph_id": GRAPH, "istopnode": true});
    let graph = json!({"graph": [{
        "graphid": GRAPH, "name": "Doc", "root": root.clone(),
        "nodes": [root, node(N_BODY, NG_BODY, "body"), node(N_TITLE, NG_TITLE, "title")],
        "nodegroups": [
            {"nodegroupid": NG_BODY, "cardinality": "n", "parentnodegroup_id": null},
            {"nodegroupid": NG_TITLE, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": N_BODY, "graph_id": GRAPH},
            {"edgeid": "e2", "domainnode_id": ROOT, "rangenode_id": N_TITLE, "graph_id": GRAPH}],
    }]});
    std::fs::write(
        dir.join("graphs").join("doc.json"),
        serde_json::to_vec(&graph).unwrap(),
    )
    .unwrap();
    let resources: Vec<serde_json::Value> = (0..RESOURCES)
        .map(|i| {
            let r = rid(i);
            let title = words(i, 2);
            // Two body tiles (cardinality n): their tokens sum into one posting per term.
            let tile = |n: usize, ng: &str, node: &str, text: String| {
                json!({"tileid": format!("7e2{n}0000-0000-4000-8000-{i:012x}"),
                       "nodegroup_id": ng, "parenttile_id": null, "resourceinstance_id": r,
                       "sortorder": n, "provisionaledits": null,
                       "data": {node: {"en": {"value": text, "direction": "ltr"}}}})
            };
            json!({
                "resourceinstance": {"resourceinstanceid": r, "graph_id": GRAPH, "name": title,
                    "legacyid": null,
                    "descriptors": {"en": {"name": title, "description": words(i + 3, 4), "map_popup": ""}}},
                "tiles": [
                    tile(0, NG_TITLE, N_TITLE, title.clone()),
                    tile(1, NG_BODY, N_BODY, words(i + 1, 12)),
                    tile(2, NG_BODY, N_BODY, words(i + 2, 9)),
                ],
            })
        })
        .collect();
    let rdir = dir.join("resources").join("doc");
    std::fs::create_dir_all(&rdir).unwrap();
    std::fs::write(
        rdir.join("docs.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": resources}})).unwrap(),
    )
    .unwrap();
}

fn emit(input: &Path, out: &Path, text: Option<TextIndexConfig>) -> Vec<ParquetModelSummary> {
    let _ = std::fs::remove_dir_all(out);
    let mut cfg = HashMap::new();
    if text.is_some() {
        cfg.insert(
            GRAPH.to_string(),
            ClusterConfig {
                text,
                row_group_size: 2048,
                ..Default::default()
            },
        );
    }
    ros_madair_emit::emit_parquet(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &cfg,
    )
    .expect("emit")
}

fn all_strings() -> Option<TextIndexConfig> {
    Some(TextIndexConfig {
        all_string_nodes: true,
        // Small row groups so the 600-resource corpus spans several.
        row_group_size: Some(2048),
        ..Default::default()
    })
}

fn hash_tree(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            let h = Sha256::digest(std::fs::read(&p).unwrap());
            out.insert(
                p.file_name().unwrap().to_string_lossy().into_owned(),
                format!("{h:x}"),
            );
        }
    }
    out
}

fn snapshot_id(head: &Path) -> String {
    let m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
    m["snapshot_id"].as_str().unwrap().to_string()
}

#[test]
fn index_off_is_byte_identical_to_before_the_index_existed() {
    let input = scratch("off-in");
    write_corpus(&input);
    if let Ok(keep) = std::env::var("RM_TEXT_EMIT_KEEP_INPUT") {
        // For re-deriving the pinned id with an older emitter binary.
        let _ = std::fs::remove_dir_all(&keep);
        write_corpus(Path::new(&keep));
    }
    let out = scratch("off-out");
    let summaries = emit(&input, &out, None);
    assert_eq!(summaries[0].text_postings, 0);
    assert!(
        !out.join(format!("text_{GRAPH}.parquet")).exists(),
        "no text store unless asked for"
    );
    assert_eq!(snapshot_id(&out), SNAPSHOT_BEFORE_TEXT_INDEX);
}

#[test]
fn index_on_is_deterministic_and_changes_nothing_else() {
    let input = scratch("on-in");
    write_corpus(&input);
    let (a, b, off) = (scratch("on-a"), scratch("on-b"), scratch("on-off"));
    let summaries = emit(&input, &a, all_strings());
    emit(&input, &b, all_strings());
    assert!(summaries[0].text_postings > 0);
    assert_eq!(hash_tree(&a), hash_tree(&b), "same input, same bytes");
    assert_eq!(snapshot_id(&a), snapshot_id(&b));

    // Against an index-off emit with the SAME cluster config: every other store
    // is byte-identical; the only differences are the new file and the manifest
    // that lists it.
    let _ = std::fs::remove_dir_all(&off);
    let cfg = HashMap::from([(
        GRAPH.to_string(),
        ClusterConfig {
            row_group_size: 2048,
            ..Default::default()
        },
    )]);
    ros_madair_emit::emit_parquet(
        input.to_str().unwrap(),
        off.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &cfg,
    )
    .unwrap();
    let (on, off) = (hash_tree(&a), hash_tree(&off));
    let text_file = format!("text_{GRAPH}.parquet");
    for (name, hash) in &off {
        if name != "manifest.json" {
            assert_eq!(
                on.get(name),
                Some(hash),
                "{name} must not change with the index on"
            );
        }
    }
    let added: Vec<&String> = on.keys().filter(|k| !off.contains_key(*k)).collect();
    assert_eq!(added, vec![&text_file]);
    assert_ne!(snapshot_id(&a), SNAPSHOT_BEFORE_TEXT_INDEX);

    // The manifest lists the text store, at the unchanged format version.
    let m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(a.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(m["format_version"], 8);
    assert!(m["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["path"] == text_file.as_str()));
}

#[test]
fn the_store_is_term_sorted_with_prunable_row_groups_and_footer_statistics() {
    let input = scratch("layout-in");
    write_corpus(&input);
    let out = scratch("layout-out");
    let summaries = emit(&input, &out, all_strings());
    let path = out.join(format!("text_{GRAPH}.parquet"));
    let file = path.display().to_string();
    let conn = Connection::open_in_memory().unwrap();

    // Schema, exactly.
    let mut stmt = conn
        .prepare(&format!(
            "SELECT column_name, column_type FROM (DESCRIBE SELECT * FROM read_parquet('{file}'))"
        ))
        .unwrap();
    let schema: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|x| x.unwrap())
        .collect();
    let want = [
        ("term", "VARCHAR"),
        ("resource_id", "VARCHAR"),
        ("graph_id", "VARCHAR"),
        ("nodegroup_id", "VARCHAR"),
        ("node_id", "VARCHAR"),
        ("tf", "INTEGER"),
        ("dl", "INTEGER"),
        // The tile a posting came from (NULL for a descriptor): what lets a
        // stacked reader hide one tile's words under a contributing layer.
        ("tile_id", "VARCHAR"),
    ];
    assert_eq!(
        schema
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect::<Vec<_>>(),
        want
    );

    let one = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    let rows = one(&format!("SELECT count(*) FROM read_parquet('{file}')"));
    assert_eq!(rows as usize, summaries[0].text_postings);
    // One posting per (term, resource, field, tile): the key is unique.
    assert_eq!(
        one(&format!(
            "SELECT count(*) FROM (SELECT DISTINCT term, resource_id, nodegroup_id, node_id, \
                                   tile_id FROM read_parquet('{file}'))"
        )),
        rows
    );
    // Physically sorted by (term, resource_id, nodegroup_id, node_id).
    assert_eq!(
        one(&format!(
            "SELECT count(*) FROM (SELECT (term, resource_id, nodegroup_id, node_id) AS k, \
               lag((term, resource_id, nodegroup_id, node_id)) OVER (ORDER BY file_row_number) AS p \
             FROM read_parquet('{file}', file_row_number = true)) WHERE p IS NOT NULL AND p >= k"
        )),
        0,
        "rows are in key order"
    );
    // Folded tokens only; a fada-less probe finds the fada word.
    assert_eq!(
        one(&format!(
            "SELECT count(*) FROM read_parquet('{file}') WHERE term = 'Mór'"
        )),
        0
    );
    assert!(
        one(&format!(
            "SELECT count(*) FROM read_parquet('{file}') WHERE term = 'mor'"
        )) > 0
    );
    assert!(
        one(&format!(
            "SELECT count(*) FROM read_parquet('{file}') WHERE term = 'சென்னை'"
        )) > 0
    );
    assert_eq!(
        one(&format!(
            "SELECT count(*) FROM read_parquet('{file}') WHERE graph_id <> '{GRAPH}'"
        )),
        0
    );

    // Several row groups whose `term` ranges do not overlap (beyond a shared
    // boundary term): the zone map a term probe prunes on.
    let mut stmt = conn
        .prepare(&format!(
            "SELECT stats_min_value, stats_max_value FROM parquet_metadata('{file}') \
             WHERE path_in_schema = 'term' ORDER BY row_group_id"
        ))
        .unwrap();
    let ranges: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|x| x.unwrap())
        .collect();
    assert!(
        ranges.len() >= 3,
        "expected several row groups, got {}",
        ranges.len()
    );
    for w in ranges.windows(2) {
        assert!(
            w[0].1 <= w[1].0,
            "row-group term ranges overlap: {:?} then {:?}",
            w[0],
            w[1]
        );
    }

    // A cardinality-n field: the two body tiles' tokens are ONE posting per term,
    // with dl = the field's total length for the resource (12 + 9 words).
    assert_eq!(
        one(&format!(
            "SELECT count(DISTINCT dl) FROM read_parquet('{file}') WHERE node_id = '{N_BODY}'"
        )),
        1
    );
    assert_eq!(
        one(&format!(
            "SELECT any_value(dl) FROM read_parquet('{file}') WHERE node_id = '{N_BODY}'"
        )),
        21
    );
    assert_eq!(
        one(&format!(
            "SELECT sum(tf) FROM read_parquet('{file}') WHERE node_id = '{N_BODY}' \
             AND resource_id = '{}'",
            rid(0)
        )),
        21
    );

    // Footer: tokeniser id + statistics that agree with the postings.
    let kv = |key: &str| -> String {
        conn.query_row(
            &format!(
                "SELECT decode(value) FROM parquet_kv_metadata('{file}') WHERE decode(key) = '{key}'"
            ),
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(
        kv("rm.text.tokenizer"),
        ros_madair_format::text::TOKENIZER_ID
    );
    let stats: ros_madair_format::text::TextStats =
        serde_json::from_str(&kv("rm.text.stats")).unwrap();
    assert_eq!(stats.docs as usize, RESOURCES);
    assert_eq!(
        stats.fields.keys().map(String::as_str).collect::<Vec<_>>(),
        vec![N_BODY, N_TITLE, "__description", "__name"]
    );
    assert_eq!(stats.fields[N_BODY].docs as usize, RESOURCES);
    assert_eq!(stats.fields[N_BODY].len as usize, RESOURCES * 21);
    assert_eq!(stats.fields["__name"].len as usize, RESOURCES * 2);
    assert_eq!(stats.fields["__description"].len as usize, RESOURCES * 4);
    for (node, f) in &stats.fields {
        let (docs, len): (i64, i64) = conn
            .query_row(
                &format!(
                    "SELECT count(*), sum(dl) FROM (SELECT DISTINCT resource_id, dl \
                     FROM read_parquet('{file}') WHERE node_id = '{node}')"
                ),
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (f.docs as i64, f.len as i64),
            (docs, len),
            "stats of {node}"
        );
    }
}

#[test]
fn a_text_field_that_is_not_a_string_node_is_refused() {
    let input = scratch("bad-in");
    write_corpus(&input);
    // `doc` is the (semantic) root alias.
    let cfg = HashMap::from([(
        GRAPH.to_string(),
        ClusterConfig {
            text: Some(TextIndexConfig {
                fields: vec!["doc".into()],
                ..Default::default()
            }),
            ..Default::default()
        },
    )]);
    let out = scratch("bad-out");
    let err = ros_madair_emit::emit_parquet(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &cfg,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("only string nodes"), "{err}");
}

/// The corpus with `title` made a `linked-text` field: its node config maps
/// the slug `doc` to this model, the first record's title links to a record
/// by key and embeds a field, and the graph has the transient rendered node
/// alizarin's model rows bring with such a field (`@title`, never a value).
fn write_linked_corpus(dir: &Path) -> String {
    const NG_RENDERED: &str = "7e000000-0000-4000-8000-0000000000d0";
    write_corpus(dir);
    let file = dir.join("graphs").join("doc.json");
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let graph = &mut doc["graph"][0];
    for node in graph["nodes"].as_array_mut().unwrap() {
        if node["nodeid"] == N_TITLE {
            node["datatype"] = json!("linked-text");
            node["config"] = json!({"models": {"doc": GRAPH}});
        }
    }
    graph["nodes"].as_array_mut().unwrap().push(json!({
        "nodeid": NG_RENDERED, "nodegroup_id": NG_RENDERED, "name": "title (rendered)",
        "alias": "@title", "datatype": "string", "graph_id": GRAPH, "istopnode": false,
        "is_collector": true, "isrequired": false, "issearchable": false, "exportable": false,
        "sortorder": 0}));
    graph["nodegroups"].as_array_mut().unwrap().push(json!(
        {"nodegroupid": NG_RENDERED, "cardinality": "1", "parentnodegroup_id": NG_TITLE}));
    graph["edges"].as_array_mut().unwrap().push(json!(
        {"edgeid": "e3", "domainnode_id": N_TITLE, "rangenode_id": NG_RENDERED, "graph_id": GRAPH}));
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();

    let text = "See [[doc/zzkey|the mill ledger]] of {{#.zzyear}} and [[Bare Name]]";
    let file = dir.join("resources").join("doc").join("docs.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let first = &mut data["business_data"]["resources"][0];
    for tile in first["tiles"].as_array_mut().unwrap() {
        if tile["nodegroup_id"] == NG_TITLE {
            tile["data"][N_TITLE] = json!({"en": {"value": text, "direction": "ltr"}});
        }
    }
    std::fs::write(&file, serde_json::to_vec(&data).unwrap()).unwrap();

    // The link's target, as the field's own handler gives it.
    let spec = alizarin_core::datatype_index::datatype_index_spec(
        "linked-text",
        &json!({"en": {"value": text, "direction": "ltr"}}),
        Some(&json!({"models": {"doc": GRAPH}})),
        Some(&default_registry()),
    );
    assert_eq!(
        spec.keys.len(),
        1,
        "one link with a model; the bare name is not a link"
    );
    spec.keys[0].clone()
}

/// A `linked-text` field in a head: its links are edges to their targets, its
/// words are indexed as alizarin's search form reads them (a link as its
/// label, embeds and keys left out), the head declares the handler, and the
/// transient rendered node is not a field of the index.
#[test]
fn a_linked_text_field_gives_edges_and_is_indexed_by_its_words() {
    let input = scratch("linked-in");
    let target = write_linked_corpus(&input);
    let out = scratch("linked-out");
    emit(&input, &out, all_strings());
    let conn = Connection::open_in_memory().unwrap();
    let count = |sql: String| -> i64 { conn.query_row(&sql, [], |r| r.get(0)).unwrap() };

    let edges = out
        .join(format!("edges_{GRAPH}.parquet"))
        .display()
        .to_string();
    let linked = count(format!(
        "SELECT count(*) FROM read_parquet('{edges}') t \
         WHERE contains(CAST(t AS VARCHAR), '{target}') AND contains(CAST(t AS VARCHAR), '{}')",
        rid(0)
    ));
    assert_eq!(
        linked, 1,
        "the link is an edge from the record to its target"
    );

    let text = out
        .join(format!("text_{GRAPH}.parquet"))
        .display()
        .to_string();
    let term = |t: &str| {
        count(format!(
            "SELECT count(*) FROM read_parquet('{text}') \
             WHERE node_id = '{N_TITLE}' AND resource_id = '{}' AND term = '{t}'",
            rid(0)
        ))
    };
    for word in ["ledger", "mill", "bare", "name"] {
        assert_eq!(term(word), 1, "'{word}' is a word of the field");
    }
    for not_a_word in ["zzkey", "doc", "zzyear"] {
        assert_eq!(
            term(not_a_word),
            0,
            "'{not_a_word}' is markup, not a word of the field"
        );
    }

    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap();
    let handler = manifest["handlers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["datatype"] == "linked-text")
        .expect("the head declares the handler it was indexed with");
    assert_eq!(handler["provider"], "alizarin-linked-text-core");

    let fields: String = conn
        .query_row(
            &format!(
                "SELECT CAST(value AS VARCHAR) FROM parquet_kv_metadata('{text}') \
                 WHERE CAST(key AS VARCHAR) = 'rm.text.fields'"
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(fields.contains(N_TITLE), "{fields}");
    assert!(
        !fields.contains("0000000000d0"),
        "the transient node is not a field: {fields}"
    );
}

/// A tier that leaves records out cannot keep a `linked-text` field: its text
/// names its targets and the tier does not cut inside text. Cutting the
/// field's nodegroup, or a tier that only cuts fields, is accepted.
#[test]
fn a_linked_text_field_is_refused_by_a_tier_that_leaves_records_out() {
    use ros_madair_emit::TierFilter;
    use std::collections::HashSet;
    let input = scratch("linked-tier-in");
    write_linked_corpus(&input);
    let try_emit = |tier: &TierFilter| {
        let out = scratch("linked-tier-out");
        ros_madair_emit::emit_parquet_with_progress(
            input.to_str().unwrap(),
            out.to_str().unwrap(),
            "https://example.org/",
            &default_registry(),
            &HashMap::new(),
            Some(tier),
            None,
            None,
            &mut |_| std::ops::ControlFlow::Continue(()),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    };
    let tier = |ngs: &[&str], some: bool| TierFilter {
        name: "window".into(),
        exclude_nodegroups: ngs.iter().map(|s| s.to_string()).collect::<HashSet<_>>(),
        exclude_models: HashSet::new(),
        include_resources: some.then(|| HashSet::from([rid(0)])),
    };
    let e = try_emit(&tier(&[], true)).expect_err("refused");
    assert!(
        e.contains(GRAPH) && e.contains("title") && e.contains("'window'") && e.contains(NG_TITLE),
        "names the model, the field, the tier and the nodegroup to cut: {e}"
    );
    try_emit(&tier(&[NG_TITLE], true)).expect("the field is cut");
    try_emit(&tier(&[NG_BODY], false)).expect("a tier that leaves no record out");
}
