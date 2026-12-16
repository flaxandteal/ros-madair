// SPDX-License-Identifier: AGPL-3.0-or-later
//! Offline slices are verifiable: a slice signed by the device that cut it comes
//! back `Slice` (never `Verified`), any change to it is `Failed`, and
//! `open_layers` gates a slice however it is named.
//!
//! Local sources throughout; one `#[ignore]`d HTTP-sourced variant at the end
//! (needs `python3` and DuckDB's `httpfs` extension):
//!
//! ```bash
//! cargo test --release -p ros-madair-duck --test it slice_trust:: -- --ignored
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use ros_madair_duck::{
    export_offline_layers, export_offline_layers_signed, verify_slice, verify_snapshot, DuckReader,
    ExportSummary, HeadTrust, LayerSpec, SignerKey, SliceSource, SourceTrust, TrustPolicy,
};
use ros_madair_emit::SigningIdentity;
use ros_madair_format::DerivedManifest;
use ros_madair_handlers::default_registry;

use crate::trust_fixture as fixture;
use fixture::*;

/// A device identity (its key file lives outside any slice).
fn device(tag: &str) -> (SigningIdentity, SignerKey, PathBuf) {
    let path = scratch(tag).join("device.key");
    let id = SigningIdentity::load_or_create(&path).unwrap();
    let key = SignerKey::from_multibase(&id.public_key_multibase()).unwrap();
    (id, key, path)
}

struct Cut {
    head: PathBuf,
    publisher: SignerKey,
    device: SignerKey,
    device_id: SigningIdentity,
    out: PathBuf,
    summary: ExportSummary,
}

/// A slice of a signed (optionally tiered) local head, signed by a device key.
fn signed_cut(tag: &str, tiered: bool) -> Cut {
    let (head, publisher) = signed_head(tag, tiered);
    let (device_id, device, _) = device(&format!("{tag}-device"));
    let out = scratch(&format!("{tag}-slice"));
    let summary = export_offline_layers_signed(
        &[LayerSpec::Local(head.clone())],
        BBOX,
        100,
        0,
        &out,
        &TrustPolicy::default(),
        &device_id,
    )
    .expect("export");
    Cut {
        head,
        publisher,
        device,
        device_id,
        out,
        summary,
    }
}

fn slice_manifest(out: &Path) -> DerivedManifest {
    serde_json::from_slice(&fs::read(out.join("manifest.json")).unwrap()).unwrap()
}

fn write_slice_manifest(out: &Path, m: &DerivedManifest) {
    fs::write(
        out.join("manifest.json"),
        serde_json::to_string_pretty(m).unwrap(),
    )
    .unwrap();
}

fn failed(out: &Path) -> String {
    match verify_slice(out).expect("a slice manifest is there") {
        HeadTrust::Failed { reason } => reason,
        other => panic!("expected Failed, got {other:?}"),
    }
}

/// `Failed`, and refused by the open whichever way the slice is named.
fn assert_refused(cut: &Cut, needle: &str) {
    let reason = failed(&cut.out);
    assert!(reason.contains(needle), "expected {needle:?} in: {reason}");
    let msg = err_of(DuckReader::open_layers(&[cut.out.as_path()]));
    assert!(msg.contains(needle), "{msg}");
    let layer_dirs: Vec<&Path> = cut.summary.layer_dirs.iter().map(|p| p.as_path()).collect();
    let msg = err_of(DuckReader::open_layers(&layer_dirs));
    assert!(msg.contains(needle), "by layer dir: {msg}");
}

#[test]
fn a_signed_slice_of_a_signed_head_reports_slice_with_the_right_keys_and_opens() {
    let cut = signed_cut("ok", false);
    assert!(cut.summary.signed);
    assert_ne!(cut.device, cut.publisher);

    let trust = verify_slice(&cut.out).unwrap();
    let expected = HeadTrust::Slice {
        by: vec![cut.device],
        from: vec![SliceSource {
            url: cut.head.to_string_lossy().into_owned(),
            snapshot_id: manifest_of(&cut.head).snapshot_id,
            trust: SourceTrust::Verified,
            signers: vec![cut.publisher],
        }],
    };
    assert_eq!(trust, expected);

    // Opened by its ROOT…
    let duck = DuckReader::open_layers(&[cut.out.as_path()]).expect("opens by root");
    assert_eq!(duck.entry_resource_ids().unwrap().len(), 3);
    let lt = duck.layer_trust();
    assert_eq!(lt.len(), 1);
    assert_eq!(lt[0].trust, expected);
    assert_eq!(lt[0].slice_root.as_deref(), Some(cut.out.to_str().unwrap()));
    assert_eq!(lt[0].source, cut.out.join("layer-0").display().to_string());
    assert_eq!(
        lt[0].signers,
        vec![cut.device],
        "the DEVICE key, not the publisher's"
    );
    assert_eq!(lt[0].snapshot_id, cut.summary.slice_id);
    // …or by its layer dirs: the same gate, the same report.
    let layer_dirs: Vec<&Path> = cut.summary.layer_dirs.iter().map(|p| p.as_path()).collect();
    let duck = DuckReader::open_layers(&layer_dirs).expect("opens by layer dir");
    assert_eq!(duck.layer_trust()[0].trust, expected);
    assert_eq!(duck.entry_resource_ids().unwrap().len(), 3);

    // Strict, with both pins.
    let strict = TrustPolicy::strict([cut.publisher]).with_pinned_devices([cut.device]);
    DuckReader::open_layers_with_policy(&[cut.out.as_path()], &strict).expect("strict accepts it");
    DuckReader::open_layers_with_policy(&layer_dirs, &strict).expect("strict, by layer dir");
    DuckReader::open_layers_with_policy(&[cut.out.as_path()], &TrustPolicy::strict_any_signer())
        .expect("signed slice of a signed source");
}

#[test]
fn altering_a_slice_file_is_failed_and_refused() {
    let cut = signed_cut("alter-file", false);
    let tiles = cut.out.join("layer-0/tiles_slice.parquet");
    let mut b = fs::read(&tiles).unwrap();
    b.extend_from_slice(b"tampered");
    fs::write(&tiles, b).unwrap();
    assert_refused(&cut, "tiles_slice.parquet");

    // A listed file that has gone missing fails too.
    let cut = signed_cut("missing-file", false);
    fs::remove_file(cut.out.join("layer-0/tiles_slice.parquet")).unwrap();
    assert_refused(&cut, "missing");
}

#[test]
fn an_unlisted_data_file_in_a_slice_is_failed_and_refused() {
    let cut = signed_cut("unlisted", false);
    fs::copy(
        cut.out.join("layer-0/tiles_slice.parquet"),
        cut.out.join("layer-0/tiles_evil.parquet"),
    )
    .unwrap();
    assert_refused(&cut, "tiles_evil.parquet");
}

#[test]
fn altering_the_slice_manifest_is_failed_and_refused() {
    // Any edit at all — here the recorded region — moves the slice id off the signature.
    let cut = signed_cut("alter-manifest", false);
    let mut m = slice_manifest(&cut.out);
    m.region = Some([0.0, 0.0, 9.0, 9.0]);
    write_slice_manifest(&cut.out, &m);
    assert_refused(&cut, "altered");

    // Re-pointing the record at a different publisher key: caught twice over —
    // by the evidence (unsigned or not) and by the signature.
    let cut = signed_cut("alter-manifest-signer", false);
    let (_, other, _) = device("some-other-key");
    let mut m = slice_manifest(&cut.out);
    m.derived_from[0].signers = vec![other.multibase()];
    m.derived_from[0].signer_key_ids = vec![other.key_id()];
    write_slice_manifest(&cut.out, &m);
    assert_refused(&cut, "recorded signer keys");

    // Even reformatting it is an alteration: the id is over the exact bytes.
    let cut = signed_cut("alter-manifest-ws", false);
    let m = slice_manifest(&cut.out);
    fs::write(
        cut.out.join("manifest.json"),
        serde_json::to_string(&m).unwrap(),
    )
    .unwrap();
    assert_refused(&cut, "altered");
}

#[test]
fn swapping_the_carried_source_attestation_is_failed_and_refused() {
    // A different, validly signed head's attestations in place of the source's.
    let (other_head, _) = signed_head("swap-other", true);
    let other_att = fs::read(other_head.join("attestations.json")).unwrap();

    // 1. Just swap the file: its hash no longer matches the slice manifest.
    let cut = signed_cut("swap", false);
    fs::write(cut.out.join("layer-0/source-attestations.json"), &other_att).unwrap();
    assert_refused(&cut, "source-attestations.json");

    // 2. Swap it AND fix up the listed hash, on a slice with no signature to
    //    break: the evidence itself no longer verifies against the recorded source.
    let cut = signed_cut("swap-fixed", false);
    fs::remove_file(cut.out.join("attestations.json")).unwrap();
    fs::write(cut.out.join("layer-0/source-attestations.json"), &other_att).unwrap();
    let mut m = slice_manifest(&cut.out);
    for a in &mut m.layers[0].artifacts {
        if a.path == "source-attestations.json" {
            *a = ros_madair_format::ArtifactEntry::hashed(a.path.clone(), &other_att);
        }
    }
    write_slice_manifest(&cut.out, &m);
    assert_refused(&cut, "does not verify");

    // 3. Dropping the evidence while still claiming "verified".
    let cut = signed_cut("swap-dropped", false);
    fs::remove_file(cut.out.join("attestations.json")).unwrap();
    let mut m = slice_manifest(&cut.out);
    m.derived_from[0].attestations_file = None;
    write_slice_manifest(&cut.out, &m);
    assert_refused(&cut, "not carried");
}

#[test]
fn an_unsigned_slice_opens_by_default_and_is_refused_under_strict() {
    let (head, publisher) = signed_head("unsigned-slice", false);
    let out = scratch("unsigned-slice-out");
    let summary = export_offline_layers(&[LayerSpec::Local(head)], BBOX, 100, 0, &out).unwrap();
    assert!(!summary.signed);
    assert!(!out.join("attestations.json").exists());
    assert_eq!(verify_slice(&out).unwrap(), HeadTrust::Unsigned);

    let duck = DuckReader::open_layers(&[out.as_path()]).expect("default policy opens it");
    assert_eq!(duck.layer_trust()[0].trust, HeadTrust::Unsigned);
    assert!(duck.layer_trust()[0].slice_root.is_some());
    assert!(duck.layer_trust()[0].signers.is_empty());

    let (_, some_device, _) = device("unsigned-slice-dev");
    for policy in [
        TrustPolicy::strict_any_signer(),
        TrustPolicy::strict([publisher]).with_pinned_devices([some_device]),
    ] {
        let msg = err_of(DuckReader::open_layers_with_policy(
            &[out.as_path()],
            &policy,
        ));
        assert!(msg.contains("unsigned"), "{msg}");
        let dirs: Vec<&Path> = summary.layer_dirs.iter().map(|p| p.as_path()).collect();
        assert!(DuckReader::open_layers_with_policy(&dirs, &policy).is_err());
    }
    // Unsigned does not mean unchecked: its files are still hashed.
    fs::write(out.join("layer-0/tiles_evil.parquet"), b"x").unwrap();
    assert!(matches!(
        verify_slice(&out).unwrap(),
        HeadTrust::Failed { .. }
    ));
    assert!(DuckReader::open_layers(&[out.as_path()]).is_err());
}

#[test]
fn strict_requires_a_pinned_device_key_and_pinned_source_signers() {
    let cut = signed_cut("pins", false);
    let (_, other, _) = device("pins-other");
    let open = |p: &TrustPolicy| DuckReader::open_layers_with_policy(&[cut.out.as_path()], p);

    // No device pinned at all: strict accepts no slice.
    let msg = err_of(open(&TrustPolicy::strict([cut.publisher])));
    assert!(msg.contains("pinned device"), "{msg}");
    // Signed by a device key that is not pinned.
    let msg = err_of(open(
        &TrustPolicy::strict([cut.publisher]).with_pinned_devices([other]),
    ));
    assert!(
        msg.contains("pinned device") && msg.contains(&cut.device.key_id()),
        "{msg}"
    );
    // Right device, but the source was signed by a publisher key that is not pinned.
    let msg = err_of(open(
        &TrustPolicy::strict([other]).with_pinned_devices([cut.device]),
    ));
    assert!(
        msg.contains("pinned signer") && msg.contains(&cut.publisher.key_id()),
        "{msg}"
    );
    // The device key is not a publisher key and vice versa.
    assert!(open(&TrustPolicy::strict([cut.device]).with_pinned_devices([cut.publisher])).is_err());
    // Both right.
    open(&TrustPolicy::strict([cut.publisher]).with_pinned_devices([cut.device]))
        .expect("accepted");

    // A signed slice of an UNSIGNED source: `Slice`, but strict wants signed sources.
    let unsigned_head = emit("pins-unsigned-src", false);
    let (dev_id, dev, _) = device("pins-dev2");
    let out = scratch("pins-unsigned-src-slice");
    export_offline_layers_signed(
        &[LayerSpec::Local(unsigned_head)],
        BBOX,
        100,
        0,
        &out,
        &TrustPolicy::default(),
        &dev_id,
    )
    .unwrap();
    match verify_slice(&out).unwrap() {
        HeadTrust::Slice { by, from } => {
            assert_eq!(by, vec![dev]);
            assert_eq!(from[0].trust, SourceTrust::Unsigned);
            assert!(from[0].signers.is_empty());
        }
        other => panic!("{other:?}"),
    }
    DuckReader::open_layers(&[out.as_path()]).expect("default opens it");
    let msg = err_of(DuckReader::open_layers_with_policy(
        &[out.as_path()],
        &TrustPolicy::strict_any_signer(),
    ));
    assert!(msg.contains("unsigned when the slice was cut"), "{msg}");
}

/// No arrangement of signatures makes a slice `Verified`, and a slice signature
/// never makes a head `Verified`.
#[test]
fn a_slice_can_never_report_verified() {
    let never_verified = |out: &Path, what: &str| {
        let trust = verify_slice(out).unwrap();
        assert!(
            !matches!(trust, HeadTrust::Verified { .. }),
            "{what}: {trust:?}"
        );
        trust
    };
    let cut = signed_cut("never", false);
    never_verified(&cut.out, "as cut");

    // The publisher's own (valid) attestation over the source head, put on the slice.
    fs::copy(
        cut.head.join("attestations.json"),
        cut.out.join("attestations.json"),
    )
    .unwrap();
    assert!(matches!(
        never_verified(&cut.out, "publisher att"),
        HeadTrust::Failed { .. }
    ));

    // A publisher-ROLE attestation made over the slice id itself (as if it were a
    // snapshot id), by the device key and by anyone else.
    let id = cut.summary.slice_id.clone();
    let bundle = cut.device_id.attest_snapshot(&id, "x", None).unwrap();
    fs::write(
        cut.out.join("attestations.json"),
        serde_json::to_vec(&bundle).unwrap(),
    )
    .unwrap();
    let reason = match never_verified(&cut.out, "authored over slice id") {
        HeadTrust::Failed { reason } => reason,
        other => panic!("{other:?}"),
    };
    assert!(
        reason.contains("cannot vouch for an offline slice"),
        "{reason}"
    );
    assert!(DuckReader::open_layers(&[cut.out.as_path()]).is_err());

    // The head verifier does not accept a slice root as a head at all.
    assert!(verify_snapshot(&cut.out).is_err());

    // The reverse: a slice-role attestation over a head's snapshot id does not
    // make the head Verified.
    let (head, _) = signed_head("never-head", false);
    let snapshot_id = manifest_of(&head).snapshot_id;
    let bundle = cut.device_id.attest_slice(&snapshot_id, "x").unwrap();
    fs::write(
        head.join("attestations.json"),
        serde_json::to_vec(&bundle).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        verify_snapshot(&head).unwrap(),
        HeadTrust::Failed { .. }
    ));
    assert!(DuckReader::open_layers(&[head.as_path()]).is_err());

    // And every layer a reader reports for a slice is Slice or Unsigned.
    let cut = signed_cut("never-report", false);
    let duck = DuckReader::open_layers(&[cut.out.as_path()]).unwrap();
    assert!(duck
        .layer_trust()
        .iter()
        .all(|l| matches!(l.trust, HeadTrust::Slice { .. })));
}

#[test]
fn layer_trust_reports_a_stack_mixing_a_head_and_a_slice() {
    let cut = signed_cut("mix", false);
    let (head, head_signer) = signed_head("mix-head", false);

    let duck = DuckReader::open_layers(&[head.as_path(), cut.out.as_path()]).expect("open");
    let lt = duck.layer_trust();
    assert_eq!(lt.len(), 2);
    assert!(matches!(lt[0].trust, HeadTrust::Verified { .. }));
    assert_eq!(lt[0].slice_root, None);
    assert_eq!(lt[0].signers, vec![head_signer]);
    assert_eq!(lt[0].snapshot_id, manifest_of(&head).snapshot_id);
    match &lt[1].trust {
        HeadTrust::Slice { by, from } => {
            assert_eq!(by, &vec![cut.device]);
            assert_eq!(from[0].signers, vec![cut.publisher]);
            assert_eq!(from[0].signer_key_ids(), vec![cut.publisher.key_id()]);
        }
        other => panic!("{other:?}"),
    }
    assert!(lt[1].slice_root.is_some());
    assert_eq!(lt[1].signers, vec![cut.device]);

    // One strict policy over the mixed stack: the head by its publisher pin, the
    // slice by the device pin AND its source's publisher pin.
    let policy =
        TrustPolicy::strict([head_signer, cut.publisher]).with_pinned_devices([cut.device]);
    DuckReader::open_layers_with_policy(&[head.as_path(), cut.out.as_path()], &policy).expect("ok");
    let policy = TrustPolicy::strict([head_signer]).with_pinned_devices([cut.device]);
    assert!(
        DuckReader::open_layers_with_policy(&[head.as_path(), cut.out.as_path()], &policy).is_err()
    );
}

#[test]
fn an_unsigned_slice_can_be_signed_in_place() {
    let (head, publisher) = signed_head("in-place", false);
    let out = scratch("in-place-slice");
    export_offline_layers(&[LayerSpec::Local(head)], BBOX, 100, 0, &out).unwrap();
    let (_, dev, key_path) = device("in-place-dev");
    let id = ros_madair_emit::sign_slice(&out, &key_path).expect("sign_slice");
    match verify_slice(&out).unwrap() {
        HeadTrust::Slice { by, from } => {
            assert_eq!(by, vec![dev]);
            assert_eq!(from[0].signers, vec![publisher]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        DuckReader::open_layers(&[out.as_path()])
            .unwrap()
            .layer_trust()[0]
            .snapshot_id,
        id
    );
    // Re-exporting WITHOUT a signer removes the now-stale signature.
    let (head2, _) = signed_head("in-place-2", false);
    export_offline_layers(&[LayerSpec::Local(head2)], BBOX, 100, 0, &out).unwrap();
    assert_eq!(verify_slice(&out).unwrap(), HeadTrust::Unsigned);
}

/// A slice of a tiered head keeps refusing the excluded fields, from the source
/// manifest it carries.
#[test]
fn a_slice_inherits_its_source_tier_exclusions() {
    let cut = signed_cut("tier", true);
    let graph = graph();
    let head_refusal = err_of(
        DuckReader::open_layers(&[cut.head.as_path()])
            .unwrap()
            .resolve_ids(&keyholder_query(), &graph, &default_registry()),
    );
    assert!(head_refusal.contains("out of scope"), "{head_refusal}");
    for dirs in [
        vec![cut.out.as_path()],
        vec![cut.summary.layer_dirs[0].as_path()],
    ] {
        let duck = DuckReader::open_layers(&dirs).unwrap();
        let slice_refusal =
            err_of(duck.resolve_ids(&keyholder_query(), &graph, &default_registry()));
        assert_eq!(slice_refusal, head_refusal);
    }
}

/// A slice written before the source records and the signature existed still
/// parses and opens — as `Unsigned` at best.
#[test]
fn a_slice_from_before_these_fields_is_unsigned_at_best() {
    let cut = signed_cut("old", false);
    fs::remove_file(cut.out.join("attestations.json")).unwrap();
    for f in ["source-manifest.json", "source-attestations.json"] {
        fs::remove_file(cut.out.join("layer-0").join(f)).unwrap();
    }
    let mut m = slice_manifest(&cut.out);
    m.layers[0]
        .artifacts
        .retain(|a| !a.path.starts_with("source-"));
    let src = &mut m.derived_from[0];
    src.trust.clear();
    src.signers.clear();
    src.signer_key_ids.clear();
    src.manifest_file = None;
    src.attestations_file = None;
    write_slice_manifest(&cut.out, &m);
    let text = fs::read_to_string(cut.out.join("manifest.json")).unwrap();
    assert!(
        !text.contains("trust") && !text.contains("signers"),
        "the old shape: {text}"
    );

    assert_eq!(verify_slice(&cut.out).unwrap(), HeadTrust::Unsigned);
    DuckReader::open_layers(&[cut.out.as_path()]).expect("opens under the default policy");
    assert!(DuckReader::open_layers_with_policy(
        &[cut.out.as_path()],
        &TrustPolicy::strict_any_signer()
    )
    .is_err());
    // Signing such a slice makes it `Slice` from an UNRECORDED source — which a
    // strict policy still refuses.
    let (_, dev, key_path) = device("old-dev");
    ros_madair_emit::sign_slice(&cut.out, &key_path).unwrap();
    match verify_slice(&cut.out).unwrap() {
        HeadTrust::Slice { by, from } => {
            assert_eq!(by, vec![dev]);
            assert_eq!(from[0].trust, SourceTrust::Unrecorded);
        }
        other => panic!("{other:?}"),
    }
    assert!(DuckReader::open_layers_with_policy(
        &[cut.out.as_path()],
        &TrustPolicy::strict_any_signer()
    )
    .is_err());
}

#[test]
fn the_format_version_rule_applies_to_a_slice() {
    let (head, _) = signed_head("version", false);
    let out = scratch("version-slice");
    let summary = export_offline_layers(&[LayerSpec::Local(head)], BBOX, 100, 0, &out).unwrap();
    let mut m = slice_manifest(&out);
    m.format_version -= 1;
    write_slice_manifest(&out, &m);
    let msg = err_of(DuckReader::open_layers(&[out.as_path()]));
    assert!(msg.contains("FORMAT_VERSION"), "{msg}");
    let msg = err_of(DuckReader::open_layers(&[summary.layer_dirs[0].as_path()]));
    assert!(msg.contains("FORMAT_VERSION"), "{msg}");
}

#[test]
fn a_directory_inside_a_slice_that_the_slice_does_not_list_is_refused() {
    let cut = signed_cut("stray", false);
    let stray = cut.out.join("layer-9");
    fs::create_dir_all(&stray).unwrap();
    fs::copy(
        cut.out.join("layer-0/tiles_slice.parquet"),
        stray.join("tiles_slice.parquet"),
    )
    .unwrap();
    let msg = err_of(DuckReader::open_layers(&[stray.as_path()]));
    assert!(msg.contains("does not list it"), "{msg}");
    // The slice itself is untouched by it (the stray dir is not one of its layers).
    assert!(matches!(
        verify_slice(&cut.out).unwrap(),
        HeadTrust::Slice { .. }
    ));
}

/// A slice cut from a slice records exactly that; a strict policy refuses it.
#[test]
fn a_slice_cut_from_a_slice_records_that_its_source_was_a_slice() {
    let cut = signed_cut("recut", false);
    let (dev_id, _, _) = device("recut-dev");
    let out = scratch("recut-slice");
    export_offline_layers_signed(
        &[LayerSpec::Local(cut.out.clone())],
        BBOX,
        100,
        0,
        &out,
        &TrustPolicy::default(),
        &dev_id,
    )
    .expect("export from a slice");
    match verify_slice(&out).unwrap() {
        HeadTrust::Slice { from, .. } => {
            assert_eq!(from[0].trust, SourceTrust::Slice);
            assert_eq!(from[0].snapshot_id, cut.summary.slice_id);
        }
        other => panic!("{other:?}"),
    }
    DuckReader::open_layers(&[out.as_path()]).expect("default opens it");
    assert!(DuckReader::open_layers_with_policy(
        &[out.as_path()],
        &TrustPolicy::strict_any_signer()
    )
    .is_err());
}

// ---- HTTP-sourced (needs python3 + the httpfs extension; run with --ignored) ------------

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_signed_slice_of_a_signed_remote_head_reports_slice_and_opens() {
    let (head, publisher) = signed_head("http", true);
    let server = Server::start(&head);
    let (device_id, dev, _) = device("http-dev");
    let out = scratch("http-slice");
    let summary = export_offline_layers_signed(
        &[LayerSpec::Http(server.url.clone())],
        BBOX,
        100,
        0,
        &out,
        &TrustPolicy::strict([publisher]),
        &device_id,
    )
    .expect("export over http");
    let url = server.url.clone();
    drop(server); // everything below is offline

    assert_eq!(
        verify_slice(&out).unwrap(),
        HeadTrust::Slice {
            by: vec![dev],
            from: vec![SliceSource {
                url,
                snapshot_id: manifest_of(&head).snapshot_id,
                trust: SourceTrust::Verified,
                signers: vec![publisher],
            }],
        }
    );
    let strict = TrustPolicy::strict([publisher]).with_pinned_devices([dev]);
    let duck =
        DuckReader::open_layers_with_policy(&[out.as_path()], &strict).expect("opens offline");
    assert_eq!(duck.entry_resource_ids().unwrap().len(), 3);
    assert_eq!(summary.seed, 3);
    // The remote tier's cut came along with the carried source manifest.
    let refusal = err_of(duck.resolve_ids(&keyholder_query(), &graph(), &default_registry()));
    assert!(refusal.contains("out of scope"), "{refusal}");

    // Tamper after the fact: refused.
    fs::write(out.join("layer-0/tiles_evil.parquet"), b"x").unwrap();
    assert!(DuckReader::open_layers(&[out.as_path()]).is_err());
}
