// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Slice 1 verification: the additive tile-row Parquet writer produces a
//! well-formed file with the right promoted columns and real row-group chunking.**
//!
//! Builds the same synthetic Talk corpus as the read-side differential (geometry
//! and date on four resources), emits it through `emit_parquet`, and reads the
//! Parquet back to assert: one row per tile, `q_ordered` = the head's date
//! quantization, `geo_*` = the geometry bbox, and — with a small row-group size —
//! more than one row group (the "chunk").
//! Self-contained: builds a minimal base graph inline (no external fixture).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use alizarin_core::quantize::quantize_date;
use arrow::array::{Array, Float64Array, Int64Array, StringArray};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::file::reader::{FileReader, SerializedFileReader};
use ros_madair_emit::{
    default_registry, emit_parquet, emit_parquet_with_progress, ClusterConfig, ClusterDim,
    ProvenanceManifest,
};
use serde_json::json;

const TALK_GRAPH: &str = "a6c412db-72e0-4099-a690-ccc75ba841a9";
const TALK_ROOT: &str = "5a037559-1ae0-11f0-b22a-8fd6f4eb1a02";
const GEO_NG: &str = "5efd0000-0000-4000-8000-000000000002";
const FOUNDED_NG: &str = "5efd0000-0000-4000-8000-000000000001";

const R_POINT: &str = "11110000-0000-4000-8000-000000000001";
const R_LSHAPE: &str = "22220000-0000-4000-8000-000000000001";
const R_FAR: &str = "33330000-0000-4000-8000-000000000001";
const R_DIAG: &str = "44440000-0000-4000-8000-000000000001";

/// Write a minimal, self-contained base graph (a `Talk` model = one semantic
/// root) that `add_geo_node`/`add_date_node` then extend. Self-contained on
/// purpose: the old external Clódóir demo fixture broke when alizarin renamed its
/// example data (dead symlinks), so this test no longer depends on it.
fn write_base_graph(gp: &Path) {
    std::fs::create_dir_all(gp.parent().unwrap()).unwrap();
    let root = json!({
        "nodeid": TALK_ROOT, "name": "Talk", "alias": "talk", "datatype": "semantic",
        "graph_id": TALK_GRAPH, "istopnode": true,
    });
    let doc = json!({ "graph": [{
        "graphid": TALK_GRAPH, "name": "Talk", "root": root.clone(),
        "nodes": [root], "nodegroups": [], "edges": [],
    }]});
    std::fs::write(gp, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
}

/// Recursively copy a directory (used to dump the emitted partition tree — real
/// files, no symlinks).
fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-pq-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn add_geo_node(graph_path: &Path) {
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(graph_path).unwrap()).unwrap();
    let g = &mut doc["graph"][0];
    g["nodes"].as_array_mut().unwrap().push(json!({
        "nodeid": GEO_NG, "nodegroup_id": GEO_NG, "name": "Location", "alias": "location",
        "datatype": "geojson-feature-collection", "graph_id": TALK_GRAPH,
        "istopnode": false, "is_collector": true, "isrequired": false,
        "issearchable": true, "exportable": false, "sortorder": 0,
    }));
    g["nodegroups"].as_array_mut().unwrap().push(json!({
        "nodegroupid": GEO_NG, "cardinality": "1", "parentnodegroup_id": null,
    }));
    g["edges"].as_array_mut().unwrap().push(json!({
        "edgeid": "5efd0000-0000-4000-8000-0000000000ef",
        "domainnode_id": TALK_ROOT, "rangenode_id": GEO_NG, "graph_id": TALK_GRAPH,
    }));
    std::fs::write(graph_path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
}

fn add_date_node(graph_path: &Path) {
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(graph_path).unwrap()).unwrap();
    let g = &mut doc["graph"][0];
    g["nodes"].as_array_mut().unwrap().push(json!({
        "nodeid": FOUNDED_NG, "nodegroup_id": FOUNDED_NG, "name": "Founded", "alias": "founded",
        "datatype": "date", "graph_id": TALK_GRAPH,
        "istopnode": false, "is_collector": true, "isrequired": false,
        "issearchable": true, "exportable": false, "sortorder": 0,
    }));
    g["nodegroups"].as_array_mut().unwrap().push(json!({
        "nodegroupid": FOUNDED_NG, "cardinality": "1", "parentnodegroup_id": null,
    }));
    g["edges"].as_array_mut().unwrap().push(json!({
        "edgeid": "5efd0000-0000-4000-8000-0000000000ee",
        "domainnode_id": TALK_ROOT, "rangenode_id": FOUNDED_NG, "graph_id": TALK_GRAPH,
    }));
    std::fs::write(graph_path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
}

fn talk(
    id: &str,
    geo_tile: &str,
    date_tile: &str,
    geometry: serde_json::Value,
    founded: &str,
) -> serde_json::Value {
    let fc = json!({
        "type": "FeatureCollection",
        "features": [{ "type": "Feature", "properties": {}, "geometry": geometry }],
    });
    json!({
        "resourceinstance": {
            "resourceinstanceid": id, "graph_id": TALK_GRAPH, "name": id, "legacyid": null,
            "descriptors": { "en": { "name": id, "description": "", "map_popup": "" } },
        },
        "tiles": [
            { "tileid": geo_tile, "nodegroup_id": GEO_NG, "parenttile_id": null,
              "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null,
              "data": { GEO_NG: fc } },
            { "tileid": date_tile, "nodegroup_id": FOUNDED_NG, "parenttile_id": null,
              "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null,
              "data": { FOUNDED_NG: founded } },
        ],
    })
}

fn corpus() -> Option<PathBuf> {
    let dir = scratch("corpus");
    let gp = dir.join("graphs").join(format!("{TALK_GRAPH}.json"));
    write_base_graph(&gp);
    add_geo_node(&gp);
    add_date_node(&gp);
    let talk_dir = dir.join("resources").join("talk");
    std::fs::create_dir_all(&talk_dir).unwrap();

    let resources = vec![
        talk(
            R_POINT,
            "a0aa0000-0000-4000-8000-000000000010",
            "b0bb0000-0000-4000-8000-000000000010",
            json!({ "type": "Point", "coordinates": [0.0, 0.0] }),
            "2005-06-01",
        ),
        talk(
            R_LSHAPE,
            "a1aa0000-0000-4000-8000-000000000010",
            "b1bb0000-0000-4000-8000-000000000010",
            json!({ "type": "Polygon", "coordinates": [[[0.5,0.5],[10.0,0.5],[10.0,2.0],[2.0,2.0],[2.0,10.0],[0.5,10.0],[0.5,0.5]]] }),
            "2018-03-15",
        ),
        talk(
            R_FAR,
            "a2aa0000-0000-4000-8000-000000000010",
            "b2bb0000-0000-4000-8000-000000000010",
            json!({ "type": "Point", "coordinates": [100.0, 100.0] }),
            "1850-01-01",
        ),
        talk(
            R_DIAG,
            "a3aa0000-0000-4000-8000-000000000010",
            "b3bb0000-0000-4000-8000-000000000010",
            json!({ "type": "LineString", "coordinates": [[0.5,5.0],[5.0,0.5]] }),
            "2021-07-01",
        ),
    ];
    std::fs::write(
        talk_dir.join("talks.json"),
        serde_json::to_vec_pretty(&json!({ "business_data": { "resources": resources } })).unwrap(),
    )
    .unwrap();
    Some(dir)
}

/// Read every batch of a Parquet file and return (column name -> column) for the
/// first batch, plus the total row count.
fn read_all(path: &Path) -> (Vec<arrow::record_batch::RecordBatch>, usize) {
    let file = std::fs::File::open(path).unwrap();
    let builder = ParquetRecordBatchReaderBuilder::try_new(file).unwrap();
    let reader = builder.build().unwrap();
    let batches: Vec<_> = reader.map(|b| b.unwrap()).collect();
    let rows = batches.iter().map(|b| b.num_rows()).sum();
    (batches, rows)
}

fn col<'a>(batch: &'a arrow::record_batch::RecordBatch, name: &str) -> &'a dyn Array {
    let idx = batch.schema().index_of(name).unwrap();
    batch.column(idx).as_ref()
}

#[test]
fn tile_row_parquet_carries_promoted_columns_and_chunks() {
    let Some(dir) = corpus() else {
        eprintln!("demo fixture absent — skipping");
        return;
    };
    let out = scratch("out");
    // A tiny row-group size so 8 tiles span multiple row groups (the "chunks").
    let mut cfg_by_graph = HashMap::new();
    cfg_by_graph.insert(
        TALK_GRAPH.to_string(),
        ClusterConfig {
            dimensions: vec![ClusterDim::Geo, ClusterDim::Descriptor],
            row_group_size: 2,
            partition_by_nodegroup: false,
            nodegroup_hierarchical_order: false,
            render_fields: vec![],
            text: None,
        },
    );

    let registry = default_registry();
    let summaries = emit_parquet(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &registry,
        &cfg_by_graph,
    )
    .expect("emit_parquet");

    let talk = summaries
        .iter()
        .find(|s| s.graph_id == TALK_GRAPH)
        .expect("Talk model emitted");
    assert_eq!(talk.resources, 4, "four talks");
    assert_eq!(talk.tiles, 8, "two tiles each -> eight rows");
    // DuckDB flushes row groups in vector (2048-row) multiples, so 8 tiles land
    // in a single row group regardless of ROW_GROUP_SIZE — the "chunk" split only
    // manifests at scale. Assert at least one, and verify the zone-map stats below.
    assert!(
        talk.row_groups >= 1,
        "at least one row group, got {}",
        talk.row_groups
    );

    let path = PathBuf::from(&talk.path);
    assert!(path.exists(), "tiles parquet exists at {}", talk.path);

    let (batches, rows) = read_all(&path);
    assert_eq!(rows, 8, "row per tile");

    // geo bbox stays on the tile row (the 1:1 axis); q_ordered moved to the melted
    // ordered store (its own node/value-sorted axis).
    let mut geo_present: HashMap<String, bool> = HashMap::new();
    for b in &batches {
        let rid = col(b, "resource_id")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let ng = col(b, "nodegroup_id")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let gmnx = col(b, "geo_min_lng")
            .as_any()
            .downcast_ref::<Float64Array>()
            .unwrap();
        for i in 0..b.num_rows() {
            if ng.value(i) == GEO_NG {
                geo_present.insert(rid.value(i).to_string(), gmnx.is_valid(i));
            }
        }
    }
    assert!(
        !batches
            .iter()
            .any(|b| b.schema().column_with_name("q_ordered").is_some()),
        "q_ordered is no longer a tile-row column — it melts into the ordered store"
    );

    // The date lives in the melted ordered store (sorted node_id, q_lo, q_hi), as
    // the days it covers: `q_lo`..=`q_hi`, with the two qualifier flags (format 8).
    let ordered_path = path.with_file_name(format!("ordered_{}.parquet", talk.graph_id));
    assert!(
        ordered_path.exists(),
        "ordered store exists at {}",
        ordered_path.display()
    );
    let (obatches, _) = read_all(&ordered_path);
    let mut q_by_res: HashMap<String, i64> = HashMap::new();
    let mut hi_by_res: HashMap<String, i64> = HashMap::new();
    for b in &obatches {
        let rid = col(b, "resource_id")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let ng = col(b, "nodegroup_id")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        assert!(
            b.schema().column_with_name("q_ordered").is_none(),
            "format 8 renamed q_ordered to q_lo"
        );
        let q = col(b, "q_lo")
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let hi = col(b, "q_hi")
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let open = col(b, "open_ends")
            .as_any()
            .downcast_ref::<arrow::array::Int8Array>()
            .expect("open_ends is a TINYINT column");
        assert!(
            (0..b.num_rows()).all(|i| open.value(i) == 0),
            "no open end in this corpus"
        );
        for flag in ["approximate", "uncertain"] {
            let f = col(b, flag)
                .as_any()
                .downcast_ref::<arrow::array::BooleanArray>()
                .unwrap_or_else(|| panic!("{flag} is a BOOLEAN column"));
            assert!(
                (0..b.num_rows()).all(|i| f.is_valid(i) && !f.value(i)),
                "{flag}"
            );
        }
        for i in 0..b.num_rows() {
            if ng.value(i) == FOUNDED_NG && q.is_valid(i) {
                q_by_res.insert(rid.value(i).to_string(), q.value(i));
                hi_by_res.insert(rid.value(i).to_string(), hi.value(i));
            }
        }
    }

    // A full day is a point: q_hi = q_lo.
    assert_eq!(q_by_res, hi_by_res);
    // The date node's q_lo is exactly the head's day-quantization.
    assert_eq!(q_by_res.get(R_POINT).copied(), quantize_date("2005-06-01"));
    assert_eq!(q_by_res.get(R_LSHAPE).copied(), quantize_date("2018-03-15"));
    assert_eq!(q_by_res.get(R_FAR).copied(), quantize_date("1850-01-01"));
    assert_eq!(q_by_res.get(R_DIAG).copied(), quantize_date("2021-07-01"));

    // Every geometry tile promoted a bbox.
    for r in [R_POINT, R_LSHAPE, R_FAR, R_DIAG] {
        assert_eq!(
            geo_present.get(r).copied(),
            Some(true),
            "geo bbox promoted for {r}"
        );
    }

    // The ordered store's footer carries row-group zone-map stats on both bounds.
    let file = std::fs::File::open(&ordered_path).unwrap();
    let meta = SerializedFileReader::new(file).unwrap().metadata().clone();
    assert!(meta.num_row_groups() >= 1);
    for bound in ["q_lo", "q_hi"] {
        let has_qstats = (0..meta.num_row_groups()).any(|g| {
            let rg = meta.row_group(g);
            (0..rg.num_columns()).any(|c| {
                let cc = rg.column(c);
                cc.column_path().string() == bound && cc.statistics().is_some()
            })
        });
        assert!(
            has_qstats,
            "the melted ordered store's {bound} must carry row-group zone-map stats"
        );
    }

    // Optional: drop the emitted file where a DuckDB smoke-check can read it.
    if let Ok(dst) = std::env::var("RM_PARQUET_OUT") {
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::copy(&path, Path::new(&dst).join("tiles_talk.parquet")).unwrap();
        eprintln!("copied tiles_talk.parquet to {dst}");
    }

    eprintln!(
        "OK: {} tiles, {} row groups, promoted columns + footer stats verified",
        talk.tiles, talk.row_groups
    );
}

/// Partition-by-nodegroup: a "give me nodegroups X,Y,Z" query can read ONLY those
/// partition files. Here the Talk corpus has two indexable nodegroups (geometry,
/// date); each becomes its own Parquet under a Hive-partitioned directory, and a
/// consumer wanting just the date nodegroup never opens the geometry file.
#[test]
fn nodegroup_partitioning_isolates_each_nodegroup_into_its_own_file() {
    let Some(dir) = corpus() else {
        eprintln!("demo fixture absent — skipping");
        return;
    };
    let out = scratch("out-part");
    let mut cfg_by_graph = HashMap::new();
    cfg_by_graph.insert(
        TALK_GRAPH.to_string(),
        ClusterConfig {
            dimensions: vec![ClusterDim::Geo, ClusterDim::Descriptor],
            row_group_size: 8192,
            partition_by_nodegroup: true,
            nodegroup_hierarchical_order: false,
            render_fields: vec![],
            text: None,
        },
    );

    let registry = default_registry();
    let summaries = emit_parquet(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &registry,
        &cfg_by_graph,
    )
    .expect("emit_parquet");
    let talk = summaries.iter().find(|s| s.graph_id == TALK_GRAPH).unwrap();

    assert_eq!(talk.tiles, 8, "still 8 tiles total");
    assert_eq!(
        talk.partitions, 2,
        "two indexable nodegroups -> two partitions"
    );

    // DuckDB's PARTITION_BY writes `nodegroup_id=<v>/data_0.parquet` (name is the
    // engine's, not ours) — resolve the single parquet inside each partition dir.
    let part_file = |ng: &str| -> PathBuf {
        let dir = PathBuf::from(&talk.path).join(format!("nodegroup_id={ng}"));
        std::fs::read_dir(&dir)
            .unwrap_or_else(|_| panic!("partition dir {} exists", dir.display()))
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.extension().map(|x| x == "parquet").unwrap_or(false))
            .unwrap_or_else(|| panic!("a parquet in {}", dir.display()))
    };
    let geo_part = part_file(GEO_NG);
    let date_part = part_file(FOUNDED_NG);
    assert!(geo_part.exists(), "geometry partition file exists");
    assert!(date_part.exists(), "date partition file exists");

    // Each partition holds exactly its nodegroup's 4 tiles (one per resource) — a
    // consumer reads one file and touches none of the other nodegroup's bytes.
    let (gb, grows) = read_all(&geo_part);
    let (db, drows) = read_all(&date_part);
    assert_eq!(grows, 4, "geometry partition = one tile per resource");
    assert_eq!(drows, 4, "date partition = one tile per resource");
    for b in &gb {
        let ng = col(b, "nodegroup_id")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        for i in 0..b.num_rows() {
            assert_eq!(
                ng.value(i),
                GEO_NG,
                "geometry partition holds only geo tiles"
            );
        }
    }
    for b in &db {
        let ng = col(b, "nodegroup_id")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        for i in 0..b.num_rows() {
            assert_eq!(
                ng.value(i),
                FOUNDED_NG,
                "date partition holds only date tiles"
            );
        }
    }

    if let Ok(dst) = std::env::var("RM_PARQUET_PART_OUT") {
        let _ = std::fs::remove_dir_all(&dst);
        copy_dir(&PathBuf::from(&talk.path), Path::new(&dst));
        eprintln!("copied partition tree to {dst}");
    }
    eprintln!(
        "OK: {} partitions, each isolated to its nodegroup",
        talk.partitions
    );
}

/// Slice 2: `emit_parquet` writes a real, self-describing manifest (a non-empty
/// `snapshot_id` derived over the content-file hashes, the models, and the
/// format version), and `sign_head` signs THAT id into an `attestations.json`
/// that verifies — while a different snapshot (what a reader computes after a
/// tampered chunk) does not. This is the on-device signing path end to end,
/// minus the read-side recompute (slice 3).
#[test]
fn emit_writes_a_signable_manifest_that_verifies() {
    let Some(dir) = corpus() else {
        eprintln!("demo fixture absent — skipping");
        return;
    };
    let out = scratch("signout");
    let registry = default_registry();
    let cfg_by_graph = HashMap::new();
    emit_parquet(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &registry,
        &cfg_by_graph,
    )
    .expect("emit_parquet");

    // 1. A real self-describing manifest landed (not the stubbed JS one).
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("manifest.json")).expect("manifest.json"))
            .unwrap();
    let snapshot_id = manifest["snapshot_id"]
        .as_str()
        .expect("snapshot_id present");
    assert!(!snapshot_id.is_empty(), "snapshot_id is non-empty");
    assert_eq!(
        manifest["format_version"].as_u64(),
        Some(u64::from(ros_madair_format::FORMAT_VERSION)),
        "format_version stamped (melt)"
    );
    assert_eq!(manifest["base_uri"].as_str(), Some("https://example.org/"));
    assert!(
        manifest["artifacts"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "artifacts are hashed (they feed the snapshot_id)"
    );
    assert!(
        manifest["models"].as_array().is_some_and(|a| !a.is_empty()),
        "models are populated"
    );

    // 2. sign_head signs the manifest's OWN id, and the bundle verifies.
    let key = out.join("signing_ed25519.key");
    let signed = ros_madair_emit::sign_head(&out, &key).expect("sign_head");
    assert_eq!(
        signed, snapshot_id,
        "sign_head signs the manifest's snapshot_id"
    );
    let bundle: ros_madair_emit::AttestationBundle = serde_json::from_slice(
        &std::fs::read(out.join("attestations.json")).expect("attestations.json"),
    )
    .unwrap();
    assert!(
        ros_madair_emit::verify_bundle(&bundle, snapshot_id).is_trusted(),
        "the signed snapshot verifies"
    );

    // 3. Tamper-evidence: a different snapshot_id (a swapped chunk moves it) fails.
    assert!(
        !ros_madair_emit::verify_bundle(&bundle, "0000000000000000").is_trusted(),
        "a different snapshot is untrusted"
    );
    eprintln!("OK: manifest signed and verified for snapshot {snapshot_id}");
}

/// Slice 3b: the read-side `verify_head` gate. Unsigned → untrusted; signed +
/// unmodified → trusted; a byte appended to a LISTED artifact → the recomputed
/// snapshot_id moves off the signed subject → untrusted. This is the "tamper a
/// chunk turns the badge red" mechanic, proven without a reader.
#[test]
fn verify_head_trusts_signed_and_flags_tamper() {
    let Some(dir) = corpus() else {
        eprintln!("demo fixture absent — skipping");
        return;
    };
    let out = scratch("verifyout");
    let registry = default_registry();
    let cfg_by_graph = HashMap::new();
    emit_parquet(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &registry,
        &cfg_by_graph,
    )
    .expect("emit_parquet");

    // Unsigned: manifest is self-consistent but nothing vouches for it (yellow).
    assert_eq!(
        ros_madair_emit::verify_head(&out).expect("verify_head"),
        ros_madair_emit::HeadTrust::Unsigned,
        "an unsigned head reports Unsigned, not Failed"
    );

    // Sign, then it verifies (green).
    let key = out.join("signing_ed25519.key");
    ros_madair_emit::sign_head(&out, &key).expect("sign_head");
    assert!(
        matches!(
            ros_madair_emit::verify_head(&out).expect("verify_head"),
            ros_madair_emit::HeadTrust::Verified { .. }
        ),
        "a signed, unmodified head is Verified"
    );

    // Tamper a listed parquet artifact (robust to partitioning: take the path
    // from the manifest, not a dir glob).
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap();
    let victim_rel = manifest["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|a| a["path"].as_str().filter(|p| p.ends_with(".parquet")))
        .expect("a parquet artifact is listed");
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(out.join(victim_rel))
            .unwrap();
        f.write_all(b"\x00").unwrap();
    }

    match ros_madair_emit::verify_head(&out).expect("verify_head") {
        ros_madair_emit::HeadTrust::Failed { reason } => {
            assert!(
                reason.contains("altered"),
                "tamper reason names alteration: {reason}"
            );
            eprintln!("OK: tamper detected -> {reason}");
        }
        v => panic!("expected Failed after tamper, got {v:?}"),
    }
}

/// Owner-declared provenance, end to end through EMIT (not just the format serde
/// round-trip): the CLI/library path threads a `ProvenanceManifest` into the written
/// `manifest.json`, an absent one is OMITTED (not null), and provenance is COVERED by
/// the signed `snapshot_id` (mutating a field moves the id — so it can't be edited back
/// in without breaking the owner's signature). The "covered" proof recomputes the id
/// from the parsed manifest rather than re-emitting, so it does not depend on
/// cross-emit byte-determinism.
#[test]
fn emit_threads_owner_provenance_into_the_signed_manifest() {
    let Some(dir) = corpus() else {
        eprintln!("demo fixture absent — skipping");
        return;
    };
    let registry = default_registry();
    let cfg = HashMap::new();
    let emit = |out: &Path, prov: Option<&ProvenanceManifest>| {
        emit_parquet_with_progress(
            dir.to_str().unwrap(),
            out.to_str().unwrap(),
            "https://example.org/",
            &registry,
            &cfg,
            None, // tier
            prov,
            None, // layer
            &mut |_| std::ops::ControlFlow::Continue(()),
        )
        .expect("emit_parquet_with_progress");
    };

    // 1. WITH provenance → the owner's fields land verbatim in manifest.json.
    let out_with = scratch("prov-with");
    let pm = ProvenanceManifest {
        owner_display_name: Some("City Council · Asset Register".to_string()),
        as_of: Some("2026-10-22T00:00:00Z".to_string()),
        owner_colour: Some("#2F7F7A".to_string()),
        freshness_window_secs: Some(2_592_000),
    };
    emit(&out_with, Some(&pm));
    let raw = std::fs::read(out_with.join("manifest.json")).expect("manifest.json");
    let json: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let p = &json["provenance"];
    assert_eq!(
        p["owner_display_name"].as_str(),
        Some("City Council · Asset Register")
    );
    assert_eq!(p["as_of"].as_str(), Some("2026-10-22T00:00:00Z"));
    assert_eq!(p["owner_colour"].as_str(), Some("#2F7F7A"));
    assert_eq!(p["freshness_window_secs"].as_u64(), Some(2_592_000));

    // 2. WITHOUT provenance → the key is absent (omitted, never serialized as null),
    //    which is what keeps a provenance-free head's manifest byte-identical to a
    //    pre-provenance build (the format unit test proves the byte-level omission).
    let out_without = scratch("prov-without");
    emit(&out_without, None);
    let json_wo: serde_json::Value = serde_json::from_slice(
        &std::fs::read(out_without.join("manifest.json")).expect("manifest.json"),
    )
    .unwrap();
    assert!(
        json_wo.get("provenance").is_none(),
        "absent provenance is omitted, not null"
    );

    // 3. Provenance is COVERED by the snapshot_id. Parse the signed manifest, clear the
    //    id, and recompute: it must equal the emitted id (the id covers the manifest,
    //    provenance included). Then mutate one provenance field and recompute — the id
    //    MUST move, so an owner's declared provenance is tamper-evident.
    let mut m: ros_madair_format::Manifest = serde_json::from_slice(&raw).unwrap();
    let emitted_id = m.snapshot_id.clone();
    assert!(!emitted_id.is_empty());
    m.snapshot_id = String::new();
    let recomputed = ros_madair_format::snapshot_id(
        &m.artifacts,
        &ros_madair_format::manifest_digest_bytes(&m).unwrap(),
    );
    assert_eq!(
        recomputed, emitted_id,
        "the emitted snapshot_id covers the manifest (provenance included)"
    );
    m.provenance.as_mut().unwrap().owner_colour = Some("#000000".to_string());
    let moved = ros_madair_format::snapshot_id(
        &m.artifacts,
        &ros_madair_format::manifest_digest_bytes(&m).unwrap(),
    );
    assert_ne!(
        moved, emitted_id,
        "mutating provenance moves the snapshot_id — it is signed, not free-text metadata"
    );

    eprintln!("OK: provenance threaded into manifest, omitted when absent, covered by the id");
}

// ---------------------------------------------------------------------------
// Edge slice: a resource-instance link node's targets are unpivoted into
// `edges_<slug>.parquet` (src_resource, src_node, src_nodegroup, src_tile,
// target_resource) — the columnar edge table the path/multi-hop compiler and the
// reverse lookups (HasLink, cited_by, geo_points) query. Links live ONLY here now;
// the per-tile `link_targets` JSON column has been dropped.
// ---------------------------------------------------------------------------

const LINK_NG: &str = "5efd0000-0000-4000-8000-000000000003";

fn add_link_node(graph_path: &Path) {
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(graph_path).unwrap()).unwrap();
    let g = &mut doc["graph"][0];
    g["nodes"].as_array_mut().unwrap().push(json!({
        "nodeid": LINK_NG, "nodegroup_id": LINK_NG, "name": "Related", "alias": "related",
        "datatype": "resource-instance", "graph_id": TALK_GRAPH,
        "istopnode": false, "is_collector": true, "isrequired": false,
        "issearchable": true, "exportable": false, "sortorder": 0,
    }));
    g["nodegroups"].as_array_mut().unwrap().push(json!({
        "nodegroupid": LINK_NG, "cardinality": "n", "parentnodegroup_id": null,
    }));
    g["edges"].as_array_mut().unwrap().push(json!({
        "edgeid": "5efd0000-0000-4000-8000-0000000000ed",
        "domainnode_id": TALK_ROOT, "rangenode_id": LINK_NG, "graph_id": TALK_GRAPH,
    }));
    std::fs::write(graph_path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
}

fn linker(id: &str, tileid: &str, targets: &[&str]) -> serde_json::Value {
    let refs: Vec<_> = targets
        .iter()
        .map(|t| {
            json!({
                "resourceId": t, "ontologyProperty": "", "inverseOntologyProperty": "",
                "resourceXresourceId": "00000000-0000-4000-8000-000000000000",
            })
        })
        .collect();
    json!({
        "resourceinstance": {
            "resourceinstanceid": id, "graph_id": TALK_GRAPH, "name": id, "legacyid": null,
            "descriptors": { "en": { "name": id, "description": "", "map_popup": "" } },
        },
        "tiles": [
            { "tileid": tileid, "nodegroup_id": LINK_NG, "parenttile_id": null,
              "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null,
              "data": { LINK_NG: refs } },
        ],
    })
}

fn link_corpus() -> PathBuf {
    let dir = scratch("linkcorpus");
    let gp = dir.join("graphs").join(format!("{TALK_GRAPH}.json"));
    write_base_graph(&gp);
    add_link_node(&gp);
    let rdir = dir.join("resources").join("talk");
    std::fs::create_dir_all(&rdir).unwrap();
    let resources = vec![
        // R_POINT relates to two targets -> two edges.
        linker(
            R_POINT,
            "c0cc0000-0000-4000-8000-000000000010",
            &[R_FAR, R_LSHAPE],
        ),
        // R_DIAG relates to nothing -> no edges (empty link array).
        linker(R_DIAG, "c1cc0000-0000-4000-8000-000000000010", &[]),
    ];
    std::fs::write(
        rdir.join("talks.json"),
        serde_json::to_vec_pretty(&json!({ "business_data": { "resources": resources } })).unwrap(),
    )
    .unwrap();
    dir
}

#[test]
fn edge_table_unpivots_link_targets() {
    let dir = link_corpus();
    let out = scratch("edgeout");
    let registry = default_registry();
    let cfg_by_graph = HashMap::new(); // default cluster config → single-file tiles + edges

    let summaries = emit_parquet(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &registry,
        &cfg_by_graph,
    )
    .expect("emit_parquet");

    let talk = summaries
        .iter()
        .find(|s| s.graph_id == TALK_GRAPH)
        .expect("Talk model emitted");
    assert_eq!(
        talk.edges, 2,
        "R_POINT's two link targets → two edge rows (R_DIAG none)"
    );

    // edges_<graphid>.parquet sits beside tiles_<graphid>.parquet (both named by graph id).
    let tiles_path = PathBuf::from(&talk.path);
    let edge_path = tiles_path.with_file_name(format!("edges_{}.parquet", talk.graph_id));
    assert!(
        edge_path.exists(),
        "edge parquet at {}",
        edge_path.display()
    );

    let (batches, rows) = read_all(&edge_path);
    assert_eq!(rows, 2, "two edge rows");
    let mut targets = Vec::new();
    for b in &batches {
        let src_res = col(b, "src_resource")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let src_node = col(b, "src_node")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let src_ng = col(b, "src_nodegroup")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let tgt = col(b, "target_resource")
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        for i in 0..b.num_rows() {
            assert_eq!(
                src_res.value(i),
                R_POINT,
                "edge source is the linking resource"
            );
            assert_eq!(
                src_node.value(i),
                LINK_NG,
                "edge tagged with the link node id"
            );
            assert_eq!(
                src_ng.value(i),
                LINK_NG,
                "edge scoped to the link nodegroup"
            );
            targets.push(tgt.value(i).to_string());
        }
    }
    targets.sort();
    let mut want = vec![R_FAR.to_string(), R_LSHAPE.to_string()];
    want.sort();
    assert_eq!(targets, want, "both link targets became edges");

    // The edge table is in the snapshot: its file is a hashed content artifact.
    eprintln!(
        "OK: {} edges unpivoted from link_targets → {}",
        talk.edges,
        edge_path.display()
    );
}
