// SPDX-License-Identifier: AGPL-3.0-or-later
//! The local read gate beyond "a listed file changed": files the manifest does
//! not list, and the reader's [`TrustPolicy`] (unsigned / pinned signer / missing
//! manifest), plus what the reader reports about what it opened.

use std::fs;
use std::path::{Path, PathBuf};

use ros_madair_duck::{verify_snapshot, DuckReader, ManifestStatus, SignerKey, TrustPolicy};
use ros_madair_format::attest::HeadTrust;

fn scratch(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("rm-duck-trust-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// One tiny tiles parquet at `path` (the columns `open_layers` needs).
fn write_tiles(path: &Path, resource: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let con = duckdb::Connection::open_in_memory().unwrap();
    con.execute_batch(&format!(
        "COPY (SELECT * FROM (VALUES \
            ('{resource}','ng1','t-{resource}',NULL,0,'{{}}','Alpha',NULL,NULL,NULL,NULL,NULL,NULL)\
         ) t(resource_id, nodegroup_id, tileid, parenttile_id, sortorder, data, \
            descriptor_name, concept_ids, q_ordered, geo_min_lng, geo_max_lng, \
            geo_min_lat, geo_max_lat)) TO '{}' (FORMAT PARQUET)",
        path.display()
    ))
    .unwrap();
}

fn minimal_snapshot(tag: &str) -> PathBuf {
    let dir = scratch(tag);
    write_tiles(&dir.join("tiles_test.parquet"), "r1");
    dir
}

/// Sign `dir` with a key kept OUTSIDE it; returns the signer's public key.
fn sign(dir: &Path, key_tag: &str) -> SignerKey {
    let key = scratch(key_tag).join("signing.key");
    ros_madair_emit::seal_and_sign(dir, &key, None).expect("sign");
    let id = ros_madair_emit::SigningIdentity::load_or_create(&key).unwrap();
    SignerKey::from_multibase(&id.public_key_multibase()).unwrap()
}

fn failed_reason(dir: &Path) -> String {
    match verify_snapshot(dir).expect("verify reads the manifest") {
        HeadTrust::Failed { reason } => reason,
        other => panic!("expected Failed, got {other:?}"),
    }
}

fn refusal(r: Result<DuckReader, ros_madair_duck::DuckError>) -> String {
    match r {
        Ok(_) => panic!("the open must be refused"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn an_unlisted_top_level_data_file_in_a_signed_head_is_refused() {
    let dir = minimal_snapshot("unlisted-top");
    sign(&dir, "k");
    // Every LISTED file is untouched; a new store the reader's glob would pick up
    // is dropped beside them.
    write_tiles(&dir.join("tiles_evil.parquet"), "evil");

    let reason = failed_reason(&dir);
    assert!(
        reason.contains("tiles_evil.parquet"),
        "names the file: {reason}"
    );
    assert!(reason.contains("not listed"), "{reason}");
    let msg = refusal(DuckReader::open_layers(&[dir.as_path()]));
    assert!(msg.contains("tiles_evil.parquet"), "{msg}");
}

#[test]
fn an_unlisted_data_file_in_a_partition_directory_is_refused() {
    let dir = minimal_snapshot("unlisted-part");
    // The Hive-partitioned layout `--partition-by-nodegroup` writes.
    write_tiles(&dir.join("tiles_big/nodegroup_id=ng1/data_0.parquet"), "p1");
    sign(&dir, "k");
    // The listed partition file is covered and the head verifies…
    let manifest: ros_madair_format::Manifest =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    assert!(manifest
        .artifacts
        .iter()
        .any(|a| a.path == "tiles_big/nodegroup_id=ng1/data_0.parquet"));
    assert!(matches!(
        verify_snapshot(&dir).unwrap(),
        HeadTrust::Verified { .. }
    ));
    // …and a partition added afterwards is refused, by its relative path.
    write_tiles(&dir.join("tiles_big/nodegroup_id=ng2/data_0.parquet"), "p2");
    let reason = failed_reason(&dir);
    assert!(
        reason.contains("tiles_big/nodegroup_id=ng2/data_0.parquet"),
        "{reason}"
    );
    assert!(DuckReader::open_layers(&[dir.as_path()]).is_err());
}

/// What may sit beside a signed head without being listed: anything that is not
/// a `*.parquet`, and anything under a dot-directory.
#[test]
fn unlisted_non_data_files_do_not_fail_a_signed_head() {
    let dir = minimal_snapshot("allowed");
    sign(&dir, "k");
    fs::write(dir.join("graph.json"), b"{}").unwrap();
    fs::write(dir.join("summary.bin"), b"x").unwrap();
    fs::write(dir.join("signing.key"), b"x").unwrap();
    fs::write(dir.join("basemap.pmtiles"), b"x").unwrap();
    write_tiles(&dir.join(".scratch/tiles_tmp.parquet"), "tmp");
    assert!(matches!(
        verify_snapshot(&dir).unwrap(),
        HeadTrust::Verified { .. }
    ));
    DuckReader::open_layers(&[dir.as_path()]).expect("still opens");
    // The extension test is case-insensitive.
    fs::copy(dir.join("tiles_test.parquet"), dir.join("tiles_x.PARQUET")).unwrap();
    assert!(failed_reason(&dir).contains("tiles_x.PARQUET"));
}

/// With no signature the manifest is evidence of nothing, so a mismatch between
/// it and the directory is not a tamper verdict: the head stays `Unsigned`.
#[test]
fn an_unsigned_head_with_unlisted_files_stays_unsigned() {
    let dir = minimal_snapshot("unsigned-unlisted");
    sign(&dir, "k");
    fs::remove_file(dir.join("attestations.json")).unwrap();
    write_tiles(&dir.join("tiles_extra.parquet"), "extra");
    assert_eq!(verify_snapshot(&dir).unwrap(), HeadTrust::Unsigned);
    DuckReader::open_layers(&[dir.as_path()]).expect("unsigned opens by default");
    assert!(DuckReader::open_layers_with_policy(
        &[dir.as_path()],
        &TrustPolicy::strict_any_signer()
    )
    .is_err());
}

#[test]
fn a_stripped_signature_opens_by_default_and_is_refused_under_strict() {
    let dir = minimal_snapshot("stripped");
    let key = sign(&dir, "k");
    fs::remove_file(dir.join("attestations.json")).unwrap();

    let duck = DuckReader::open_layers(&[dir.as_path()]).expect("default policy opens it");
    assert_eq!(duck.layer_trust()[0].trust, HeadTrust::Unsigned);

    for policy in [TrustPolicy::strict([key]), TrustPolicy::strict_any_signer()] {
        let msg = refusal(DuckReader::open_layers_with_policy(
            &[dir.as_path()],
            &policy,
        ));
        assert!(msg.contains("unsigned"), "{msg}");
    }
}

/// A signature file that is present but damaged is not "unsigned".
#[test]
fn a_damaged_signature_file_is_failed_not_unsigned() {
    let dir = minimal_snapshot("damaged-att");
    sign(&dir, "k");
    fs::write(dir.join("attestations.json"), b"{ not json").unwrap();
    assert!(failed_reason(&dir).contains("attestations.json"));
    assert!(DuckReader::open_layers(&[dir.as_path()]).is_err());
}

#[test]
fn a_head_signed_by_a_non_pinned_key_is_refused_and_the_right_pin_accepts() {
    let dir = minimal_snapshot("pin");
    let signer = sign(&dir, "publisher");
    // Someone else's key (a real one, just not this head's signer).
    let other_dir = minimal_snapshot("pin-other");
    let other = sign(&other_dir, "attacker");
    assert_ne!(signer, other);

    let msg = refusal(DuckReader::open_layers_with_policy(
        &[dir.as_path()],
        &TrustPolicy::strict([other]),
    ));
    assert!(msg.contains("pinned"), "{msg}");
    assert!(
        msg.contains(&signer.key_id()),
        "names the actual signer: {msg}"
    );

    let duck =
        DuckReader::open_layers_with_policy(&[dir.as_path()], &TrustPolicy::strict([signer]))
            .expect("the pinned signer's head opens");
    assert_eq!(duck.layer_trust()[0].signers, vec![signer]);
    // A pin set containing the signer among others is fine too.
    DuckReader::open_layers_with_policy(&[dir.as_path()], &TrustPolicy::strict([other, signer]))
        .expect("one pinned signer is enough");
    // An empty pin set accepts nothing.
    assert!(
        DuckReader::open_layers_with_policy(&[dir.as_path()], &TrustPolicy::strict([])).is_err()
    );

    // The re-sign attack: alter the data, re-seal with the attacker's key. It is
    // a perfectly VALID signed head — only the pin tells it from the publisher's.
    write_tiles(&dir.join("tiles_test.parquet"), "forged");
    let attacker_key = scratch("attacker2").join("signing.key");
    ros_madair_emit::seal_and_sign(&dir, &attacker_key, None).unwrap();
    assert!(matches!(
        verify_snapshot(&dir).unwrap(),
        HeadTrust::Verified { .. }
    ));
    DuckReader::open_layers(&[dir.as_path()]).expect("trust-on-first-use accepts a re-sign");
    assert!(
        DuckReader::open_layers_with_policy(&[dir.as_path()], &TrustPolicy::strict([signer]))
            .is_err(),
        "the pin refuses a head re-signed by another key"
    );
}

#[test]
fn a_missing_or_unparseable_manifest_is_refused_under_strict() {
    // No manifest at all.
    let dir = minimal_snapshot("no-manifest");
    let duck = DuckReader::open_layers(&[dir.as_path()]).expect("default policy opens it");
    assert_eq!(duck.layer_trust()[0].manifest, ManifestStatus::Missing);
    let msg = refusal(DuckReader::open_layers_with_policy(
        &[dir.as_path()],
        &TrustPolicy::strict_any_signer(),
    ));
    assert!(msg.contains("manifest"), "{msg}");

    // A manifest that does not parse: today's default still opens it ungated…
    let dir = minimal_snapshot("bad-manifest");
    let key = sign(&dir, "k");
    fs::write(dir.join("manifest.json"), b"{ truncated").unwrap();
    let duck = DuckReader::open_layers(&[dir.as_path()]).expect("default policy opens it");
    assert!(matches!(
        duck.layer_trust()[0].manifest,
        ManifestStatus::Unreadable(_)
    ));
    // …and strict refuses it.
    let msg = refusal(DuckReader::open_layers_with_policy(
        &[dir.as_path()],
        &TrustPolicy::strict([key]),
    ));
    assert!(msg.contains("manifest.json is unreadable"), "{msg}");
}

#[test]
fn layer_trust_reports_each_layer_of_a_stack() {
    let base = minimal_snapshot("stack-base");
    let signer = sign(&base, "publisher");
    let overlay = scratch("stack-overlay");
    write_tiles(&overlay.join("tiles_overlay.parquet"), "r2"); // a raw, manifest-less build

    let duck = DuckReader::open_layers(&[base.as_path(), overlay.as_path()]).expect("open");
    let trust = duck.layer_trust();
    assert_eq!(trust.len(), 2, "one entry per layer, in stack order");

    assert_eq!(trust[0].source, base.display().to_string());
    assert!(matches!(
        trust[0].trust,
        HeadTrust::Verified { authored: 1, .. }
    ));
    assert_eq!(trust[0].manifest, ManifestStatus::Present);
    assert_eq!(trust[0].signers, vec![signer]);
    assert_eq!(trust[0].signer_key_ids(), vec![signer.key_id()]);
    let manifest: ros_madair_format::Manifest =
        serde_json::from_slice(&fs::read(base.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(trust[0].snapshot_id, manifest.snapshot_id);

    assert_eq!(trust[1].source, overlay.display().to_string());
    assert_eq!(trust[1].trust, HeadTrust::Unsigned);
    assert_eq!(trust[1].manifest, ManifestStatus::Missing);
    assert!(trust[1].signers.is_empty());
    assert!(trust[1].snapshot_id.is_empty());

    // The glob opener checks nothing and says so by reporting nothing.
    let glob = DuckReader::open(base.join("tiles_test.parquet").to_str().unwrap()).unwrap();
    assert!(glob.layer_trust().is_empty());
}
