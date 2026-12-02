// SPDX-License-Identifier: AGPL-3.0-or-later
//! **The emit stage's memory settings** (`ros_madair_emit::memory`):
//!
//! - an emit that runs out of memory fails with ONE message naming the stage,
//!   the limit in force, the flag and env var that raise it, and the spill
//!   directory — not a raw DuckDB error;
//! - a failed emit leaves no `manifest.json` (not even the one a previous emit
//!   into the same directory wrote) and no stage directory;
//! - the head's bytes do not depend on the memory limit, the thread count or
//!   where the stage is put.
//!
//! Every test sets process env, so they serialize on `ENV_LOCK`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ros_madair_emit::memory::{MAX_TEMP_SIZE_ENV, MEMORY_LIMIT_ENV, TEMP_DIR_ENV, THREADS_ENV};
use ros_madair_emit::{EmitError, EmitOutOfMemory, ParquetModelSummary};
use ros_madair_handlers::default_registry;
use serde_json::json;
use sha2::{Digest, Sha256};

static ENV_LOCK: Mutex<()> = Mutex::new(());

const GRAPH: &str = "ee000000-0000-4000-8000-000000000001";
const ROOT: &str = "ee000000-1ae0-11f0-b22a-8fd6f4eb1a02";
const NG: &str = "ee0000a0-0000-4000-8000-00000000000a";
const LINK: &str = "ee0000b0-0000-4000-8000-00000000000b";
const NOTE: &str = "ee0000c0-0000-4000-8000-00000000000c";

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-memory-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rid(i: usize) -> String {
    format!("ee000000-0000-4000-8000-{i:012x}")
}

/// One model: a link list (3 targets per resource) and a string node holding
/// `note_bytes` of text, so the tile sort has rows of a chosen width.
fn write_corpus(tag: &str, n: usize, note_bytes: usize) -> PathBuf {
    let dir = scratch(tag);
    let gp = dir.join("graphs").join(format!("{GRAPH}.json"));
    std::fs::create_dir_all(gp.parent().unwrap()).unwrap();
    let root = json!({"nodeid": ROOT, "name": "Noted", "alias": "noted", "datatype": "semantic",
                      "graph_id": GRAPH, "istopnode": true});
    let node = |id: &str, alias: &str, dt: &str, collector: bool| {
        json!({"nodeid": id, "nodegroup_id": NG, "name": alias, "alias": alias, "datatype": dt,
               "graph_id": GRAPH, "istopnode": false, "is_collector": collector,
               "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0})
    };
    std::fs::write(
        &gp,
        serde_json::to_vec(&json!({"graph": [{
            "graphid": GRAPH, "name": "Noted", "root": root.clone(),
            "nodes": [root, node(NG, "rel", "semantic", true),
                      node(LINK, "related", "resource-instance-list", false),
                      node(NOTE, "note", "string", false)],
            "nodegroups": [{"nodegroupid": NG, "cardinality": "1", "parentnodegroup_id": null}],
            "edges": [
                {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": NG, "graph_id": GRAPH},
                {"edgeid": "e2", "domainnode_id": NG, "rangenode_id": LINK, "graph_id": GRAPH},
                {"edgeid": "e3", "domainnode_id": NG, "rangenode_id": NOTE, "graph_id": GRAPH}],
        }]}))
        .unwrap(),
    )
    .unwrap();

    let rdir = dir.join("resources").join("noted");
    std::fs::create_dir_all(&rdir).unwrap();
    let resources: Vec<serde_json::Value> = (0..n)
        .map(|i| {
            let r = rid(i);
            let targets: Vec<serde_json::Value> = [(i + 1) % n, (i + 7) % n, (i * 13 + 5) % n]
                .into_iter()
                .map(|t| json!({"resourceId": rid(t)}))
                .collect();
            // Text that does not compress to nothing: the row's width is real.
            let note: String = (0..note_bytes / 8)
                .map(|k| format!("{:07x} ", (i * 2654435761 + k * 40503) & 0xfff_ffff))
                .collect();
            json!({
                "resourceinstance": {"resourceinstanceid": r, "graph_id": GRAPH, "name": r,
                    "legacyid": null,
                    "descriptors": {"en": {"name": r, "description": "", "map_popup": ""}}},
                "tiles": [{"tileid": format!("ee0000d0-0000-4000-8000-{i:012x}"),
                           "nodegroup_id": NG, "parenttile_id": null,
                           "resourceinstance_id": r, "sortorder": 0, "provisionaledits": null,
                           "data": {LINK: targets, NOTE: {"en": {"value": note, "direction": "ltr"}}}}],
            })
        })
        .collect();
    std::fs::write(
        rdir.join("noted.json"),
        serde_json::to_vec(&json!({"business_data": {"resources": resources}})).unwrap(),
    )
    .unwrap();
    dir
}

fn emit(input: &Path, out: &Path) -> Result<Vec<ParquetModelSummary>, EmitError> {
    ros_madair_emit::emit_parquet(
        input.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &default_registry(),
        &HashMap::new(),
    )
}

fn clear_env() {
    for k in [
        MEMORY_LIMIT_ENV,
        THREADS_ENV,
        TEMP_DIR_ENV,
        MAX_TEMP_SIZE_ENV,
    ] {
        std::env::remove_var(k);
    }
}

fn snapshot_id(head: &Path) -> String {
    let m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(head.join("manifest.json")).unwrap()).unwrap();
    m["snapshot_id"].as_str().unwrap().to_string()
}

/// sha256 of every file under `dir`, keyed by relative path.
fn hash_tree(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        assert!(
            p.is_file(),
            "unexpected directory left in the head: {}",
            p.display()
        );
        let h = Sha256::digest(std::fs::read(&p).unwrap());
        out.insert(
            p.file_name().unwrap().to_string_lossy().into_owned(),
            format!("{h:x}"),
        );
    }
    out
}

/// A limit far below what the tile sort of 4000 wide rows needs. The emit must
/// fail as `EmitOutOfMemory`, in one line that says what to do, and leave
/// neither a manifest nor the stage behind — including the manifest of the
/// successful emit that was in the directory before.
#[test]
fn out_of_memory_is_one_actionable_message_and_leaves_no_head() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_env();
    let input = write_corpus("oom-in", 4000, 4096);
    let out = scratch("oom-out");

    // A good head first, signed, so the directory holds a manifest that verifies.
    emit(&input, &out).expect("emit at the default limit");
    let good = snapshot_id(&out);
    #[cfg(feature = "attest")]
    {
        let key = scratch("oom-key").join("signing.key");
        ros_madair_emit::seal_and_sign(&out, &key, None).expect("sign");
        assert!(matches!(
            ros_madair_emit::verify_head(&out),
            Ok(ros_madair_emit::HeadTrust::Verified { .. })
        ));
    }

    std::env::set_var(MEMORY_LIMIT_ENV, "6MB");
    let err = emit(&input, &out).expect_err("a 6MB limit cannot hold this sort");
    clear_env();

    let oom = err
        .downcast_ref::<EmitOutOfMemory>()
        .unwrap_or_else(|| panic!("not an EmitOutOfMemory: {err}"));
    assert_eq!(oom.memory_limit, "6MB");
    assert!(!oom.memory_limit_is_default);
    assert_eq!(
        oom.threads,
        Some(2),
        "a limit this small runs at the 2-thread floor"
    );
    assert!(!oom.temp_space_exhausted);
    let msg = err.to_string();
    assert!(!msg.contains('\n'), "one line: {msg}");
    for needle in [
        "out of memory writing the ",
        "DuckDB memory limit 6MB",
        "--memory-limit",
        MEMORY_LIMIT_ENV,
        "--temp-dir",
        TEMP_DIR_ENV,
        ".rmstage",
        "DuckDB said: ",
        " used)",
    ] {
        assert!(msg.contains(needle), "missing {needle:?} in: {msg}");
    }
    assert!(
        !msg.contains("Possible solutions"),
        "DuckDB's own advice leaked: {msg}"
    );

    assert!(
        !out.join("manifest.json").exists(),
        "a failed emit left a manifest ({good})"
    );
    assert!(!out.join("manifest.json.tmp").exists());
    assert!(
        !out.join(".rmstage").exists(),
        "a failed emit left its stage behind"
    );
    #[cfg(feature = "attest")]
    assert!(
        !matches!(
            ros_madair_emit::verify_head(&out),
            Ok(ros_madair_emit::HeadTrust::Verified { .. })
        ),
        "the directory still verifies after a failed emit"
    );
}

/// The same input at a tight limit (2 threads), at a roomy one with
/// many threads, and with the stage moved to another directory: one snapshot
/// id, the same bytes in every file, and nothing left in the temp dir.
#[test]
fn limit_threads_and_temp_dir_do_not_change_the_head() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_env();
    let input = write_corpus("same-in", 12_000, 1024);
    let base = scratch("same-out");

    std::env::set_var(MEMORY_LIMIT_ENV, "100MB");
    emit(&input, &base.join("tight")).expect("emit at 100MB");
    std::env::set_var(MEMORY_LIMIT_ENV, "2GB");
    std::env::set_var(THREADS_ENV, "8");
    emit(&input, &base.join("roomy")).expect("emit at 2GB, 8 threads");
    clear_env();
    let temp = scratch("same-temp");
    std::env::set_var(TEMP_DIR_ENV, &temp);
    std::env::set_var(MEMORY_LIMIT_ENV, "200MB");
    emit(&input, &base.join("moved")).expect("emit with a temp dir");
    clear_env();

    let tight = hash_tree(&base.join("tight"));
    assert_eq!(
        tight,
        hash_tree(&base.join("roomy")),
        "100MB/2 threads vs 2GB/8 threads"
    );
    assert_eq!(
        tight,
        hash_tree(&base.join("moved")),
        "stage beside the output vs in a temp dir"
    );
    assert_eq!(
        snapshot_id(&base.join("tight")),
        snapshot_id(&base.join("roomy"))
    );
    assert_eq!(
        std::fs::read_dir(&temp).unwrap().count(),
        0,
        "the stage was not removed from the temp dir"
    );
}

/// Spill space is a separate failure with its own advice: with the spill
/// capped at nothing, a sort that must spill says so.
#[test]
fn out_of_spill_space_says_so() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_env();
    let input = write_corpus("spill-in", 12_000, 1024);
    let out = scratch("spill-out");
    std::env::set_var(MEMORY_LIMIT_ENV, "48MB");
    std::env::set_var(MAX_TEMP_SIZE_ENV, "0MB");
    let err = emit(&input, &out).expect_err("no spill space");
    clear_env();
    let oom = err
        .downcast_ref::<EmitOutOfMemory>()
        .unwrap_or_else(|| panic!("not an EmitOutOfMemory: {err}"));
    assert!(oom.temp_space_exhausted, "{err}");
    let msg = err.to_string();
    for needle in [
        "out of spill space",
        "--temp-dir",
        "--max-temp-size",
        MAX_TEMP_SIZE_ENV,
    ] {
        assert!(msg.contains(needle), "missing {needle:?} in: {msg}");
    }
    assert!(!out.join("manifest.json").exists());
}

/// The CLI: a non-zero exit, the whole story on stderr, nothing that looks like
/// a head. And `--help` is help, an unknown flag is an error — neither is an
/// output directory (`emit <data> --help` used to create one named `--help`).
#[test]
fn the_cli_fails_loudly_and_knows_its_flags() {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_env();
    let emit_bin = env!("CARGO_BIN_EXE_ros-madair-emit");
    let input = write_corpus("cli-in", 4000, 4096);
    let out = scratch("cli-out");

    let run = std::process::Command::new(emit_bin)
        .arg(&input)
        .arg(&out)
        .args(["--memory-limit", "6MB"])
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("emit failed: out of memory writing the "),
        "{stderr}"
    );
    assert!(stderr.contains("--memory-limit SIZE"), "{stderr}");
    assert!(
        stderr.contains("holds no manifest.json and is not a usable head"),
        "{stderr}"
    );
    assert!(run.stdout.is_empty(), "a failed emit printed a summary");
    assert!(!out.join("manifest.json").exists());
    assert!(!out.join(".rmstage").exists());

    let help = std::process::Command::new(emit_bin)
        .arg("--help")
        .output()
        .unwrap();
    assert_eq!(help.status.code(), Some(0));
    let text = String::from_utf8_lossy(&help.stdout);
    for needle in [
        "--memory-limit SIZE",
        "--threads N",
        "--temp-dir DIR",
        MEMORY_LIMIT_ENV,
        TEMP_DIR_ENV,
    ] {
        assert!(
            text.contains(needle),
            "missing {needle:?} in --help: {text}"
        );
    }

    let cwd = scratch("cli-cwd");
    // `pubkey <path>` mints a key at a path that does not exist: `--help` there
    // must be help, not a private key in a file named `--help`.
    for sub in ["pubkey", "sign", "verify", "vectors", "tier-graph"] {
        let run = std::process::Command::new(emit_bin)
            .current_dir(&cwd)
            .args([sub, "--help"])
            .output()
            .unwrap();
        assert_eq!(run.status.code(), Some(0), "{sub} --help");
        assert_eq!(
            std::fs::read_dir(&cwd).unwrap().count(),
            0,
            "{sub} --help created a file"
        );
    }
    for flag in ["--help", "--no-such-flag"] {
        let run = std::process::Command::new(emit_bin)
            .current_dir(&cwd)
            .arg(&input)
            .arg(flag)
            .output()
            .unwrap();
        assert_ne!(
            run.status.code(),
            Some(1),
            "{flag} was taken as an output directory"
        );
        assert_eq!(
            std::fs::read_dir(&cwd).unwrap().count(),
            0,
            "{flag} created something"
        );
    }
}
