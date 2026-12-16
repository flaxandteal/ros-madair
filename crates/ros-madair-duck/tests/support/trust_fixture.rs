// SPDX-License-Identifier: AGPL-3.0-or-later
//! Shared fixture for the trust tests (`remote_trust`, `slice_trust`): a small
//! three-building head (optionally tiered), signing helpers, and the repo's
//! Range server. Included with `#[path]`, so not every test uses every item.
#![allow(dead_code)]

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use alizarin_core::graph::StaticGraph;
use ros_madair_duck::SignerKey;
use ros_madair_format::Manifest;
use ros_madair_handlers::default_registry;
use ros_madair_query::{ConceptOp, Expr, Measure, Query};
use serde_json::json;

pub const GRAPH: &str = "b0000000-0000-4000-8000-000000000001";
pub const ROOT: &str = "b0000000-0000-4000-8000-000000000002";
pub const NG_PROFILE: &str = "b0000000-0000-4000-8000-0000000000a1"; // geo — KEPT
pub const FOOTPRINT: &str = "b0000000-0000-4000-8000-0000000000a2";
pub const NG_CONTACT: &str = "b0000000-0000-4000-8000-0000000000c1"; // keyholder — EXCLUDED
pub const CONTACT_ROLE: &str = "b0000000-0000-4000-8000-0000000000c2";
pub const B1: &str = "11110000-0000-4000-8000-000000000001";
pub const B2: &str = "22220000-0000-4000-8000-000000000002";
pub const B3: &str = "33330000-0000-4000-8000-000000000003";
pub const KEYHOLDER: &str = "dddd0000-0000-4000-8000-000000000001";
/// A box around all three buildings.
pub const BBOX: [f64; 4] = [-1.0, -1.0, 1.0, 1.0];

pub fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-remote-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn write_graph(gp: &Path) {
    fs::create_dir_all(gp.parent().unwrap()).unwrap();
    let root = json!({"nodeid": ROOT, "name": "Building", "alias": "building", "datatype": "semantic",
                      "graph_id": GRAPH, "istopnode": true});
    let footprint = json!({"nodeid": FOOTPRINT, "nodegroup_id": NG_PROFILE, "name": "footprint", "alias": "footprint",
        "datatype": "geojson-feature-collection", "graph_id": GRAPH, "istopnode": false,
        "is_collector": true, "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0});
    let contact = json!({"nodeid": CONTACT_ROLE, "nodegroup_id": NG_CONTACT, "name": "keyholder", "alias": "keyholder",
        "datatype": "concept", "graph_id": GRAPH, "istopnode": false,
        "is_collector": true, "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0});
    let doc = json!({"graph": [{
        "graphid": GRAPH, "name": "Building", "root": root.clone(),
        "nodes": [root, footprint, contact],
        "nodegroups": [
            {"nodegroupid": NG_PROFILE, "cardinality": "1", "parentnodegroup_id": null},
            {"nodegroupid": NG_CONTACT, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": NG_PROFILE, "graph_id": GRAPH},
            {"edgeid": "e2", "domainnode_id": NG_PROFILE, "rangenode_id": FOOTPRINT, "graph_id": GRAPH},
            {"edgeid": "e3", "domainnode_id": ROOT, "rangenode_id": NG_CONTACT, "graph_id": GRAPH},
            {"edgeid": "e4", "domainnode_id": NG_CONTACT, "rangenode_id": CONTACT_ROLE, "graph_id": GRAPH}],
    }]});
    fs::write(gp, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
}

pub fn building(id: &str, name: &str, lng: f64, lat: f64) -> serde_json::Value {
    let fc = json!({"type": "FeatureCollection", "features": [
        {"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [lng, lat]}}]});
    json!({
        "resourceinstance": {"resourceinstanceid": id, "graph_id": GRAPH, "name": name, "legacyid": format!("legacy-{name}"),
            "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
        "tiles": [
            {"tileid": format!("{}0000-0000-4000-8000-0000000000f1", &id[..4]),
             "nodegroup_id": NG_PROFILE, "parenttile_id": null, "resourceinstance_id": id,
             "sortorder": 0, "provisionaledits": null, "data": {FOOTPRINT: fc}},
            {"tileid": format!("{}0000-0000-4000-8000-0000000000f2", &id[..4]),
             "nodegroup_id": NG_CONTACT, "parenttile_id": null, "resourceinstance_id": id,
             "sortorder": 0, "provisionaledits": null, "data": {CONTACT_ROLE: KEYHOLDER}},
        ],
    })
}

/// Emit the three-building head; `tiered` scopes the contact nodegroup out (the
/// insurer tier). The emitter writes a sealed manifest; nothing is signed yet.
pub fn emit(tag: &str, tiered: bool) -> PathBuf {
    let dir = scratch(&format!("{tag}-in"));
    write_graph(&dir.join("graphs").join(format!("{GRAPH}.json")));
    let rdir = dir.join("resources").join("building");
    fs::create_dir_all(&rdir).unwrap();
    let resources = vec![
        building(B1, "One", 0.0, 0.0),
        building(B2, "Two", 0.001, 0.001),
        building(B3, "Three", 0.002, 0.002),
    ];
    fs::write(
        rdir.join("buildings.json"),
        serde_json::to_vec_pretty(&json!({ "business_data": { "resources": resources } })).unwrap(),
    )
    .unwrap();
    let tier = tiered.then(|| ros_madair_emit::TierFilter {
        name: "insurer-book".into(),
        exclude_nodegroups: HashSet::from([NG_CONTACT.to_string()]),
        exclude_models: HashSet::new(),
        include_resources: None,
    });
    let out = scratch(&format!("{tag}-out"));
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

/// Sign an emitted head in place with a key kept outside it; returns the signer.
pub fn sign(head: &Path, key_tag: &str) -> SignerKey {
    let key = scratch(key_tag).join("signing.key");
    ros_madair_emit::sign_head(head, &key).expect("sign_head");
    let id = ros_madair_emit::SigningIdentity::load_or_create(&key).unwrap();
    SignerKey::from_multibase(&id.public_key_multibase()).unwrap()
}

pub fn signed_head(tag: &str, tiered: bool) -> (PathBuf, SignerKey) {
    let head = emit(tag, tiered);
    let signer = sign(&head, &format!("{tag}-key"));
    (head, signer)
}

pub fn graph() -> StaticGraph {
    let gp = scratch("g").join(format!("{GRAPH}.json"));
    write_graph(&gp);
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&gp).unwrap()).unwrap();
    serde_json::from_value(raw["graph"][0].clone()).unwrap()
}

pub fn keyholder_query() -> Query {
    Query {
        model: GRAPH.into(),
        r#where: Some(Expr::Concept {
            path: "keyholder".into(),
            op: ConceptOp::Is,
            value: KEYHOLDER.into(),
        }),
        measures: vec![Measure::SelectIds],
        limit: None,
    }
}

pub fn manifest_of(dir: &Path) -> Manifest {
    serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap()
}

/// Rewrite a head's manifest.json through `edit` (leaving its signature alone).
pub fn edit_manifest(dir: &Path, edit: impl FnOnce(&mut Manifest)) {
    let mut m = manifest_of(dir);
    edit(&mut m);
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&m).unwrap(),
    )
    .unwrap();
}

pub fn err_of<T>(r: Result<T, ros_madair_duck::DuckError>) -> String {
    match r {
        Ok(_) => panic!("must be refused"),
        Err(e) => e.to_string(),
    }
}

pub fn bytes_of(dir: &Path) -> (Vec<u8>, Option<Vec<u8>>) {
    (
        fs::read(dir.join("manifest.json")).unwrap(),
        fs::read(dir.join("attestations.json")).ok(),
    )
}

/// The repo's Range server over `dir`, killed on drop.
pub struct Server {
    child: std::process::Child,
    pub url: String,
    log: PathBuf,
}

impl Server {
    pub fn start(dir: &Path) -> Server {
        use std::process::{Command, Stdio};
        // A free port: bind 0, read it back, release it for the server.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let log = scratch("http-log").join("requests.jsonl");
        let server =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/multihop/range_log_server.py");
        let child = Command::new("python3")
            .arg(&server)
            .arg(port.to_string())
            .arg(dir)
            .arg(&log)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn the range server");
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Server {
            child,
            url: format!("http://127.0.0.1:{port}"),
            log,
        }
    }

    /// How many requests the server has logged for `path` (GET or HEAD).
    pub fn requests(&self, path: &str) -> usize {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|r| r["path"].as_str() == Some(path))
            .count()
    }

    /// GET requests only (a whole-file fetch is one GET, possibly after a HEAD).
    pub fn gets(&self, path: &str) -> usize {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|r| r["path"].as_str() == Some(path) && r["method"].as_str() == Some("GET"))
            .count()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
