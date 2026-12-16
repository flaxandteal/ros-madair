// SPDX-License-Identifier: AGPL-3.0-or-later
//! A remote head is judged before it is used, and a slice records what its
//! cutter verified.
//!
//! Three groups:
//!  * the PURE judgement over (manifest bytes, attestation bytes, policy) —
//!    [`judge_remote_head`] — in the normal suite, no server;
//!  * slice provenance from LOCAL sources — in the normal suite;
//!  * the same rules end to end over HTTP against the repo's Range server —
//!    `#[ignore]` (needs `python3` and DuckDB's `httpfs` extension):
//!
//! ```bash
//! cargo test --release -p ros-madair-duck --test it remote_trust:: -- --ignored
//! ```

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use ros_madair_duck::{
    export_offline_layers, export_offline_layers_with_policy, judge_remote_head, DuckReader,
    HeadTrust, LayerSpec, SignerKey, TrustPolicy,
};
use ros_madair_format::DerivedManifest;
use ros_madair_handlers::default_registry;
use ros_madair_query::{Measure, Query};

use crate::trust_fixture as fixture;
use fixture::*;

// ---- the pure judgement (no server) ---------------------------------------------------

#[test]
fn the_remote_judgement_accepts_a_signed_head_and_names_its_signer() {
    let (head, signer) = signed_head("j-ok", true);
    let (m, a) = bytes_of(&head);
    let check = judge_remote_head("h", &m, a.as_deref(), &TrustPolicy::default()).unwrap();
    assert!(matches!(check.trust, HeadTrust::Verified { .. }));
    assert_eq!(check.signers, vec![signer]);
    assert_eq!(check.snapshot_id, manifest_of(&head).snapshot_id);
    judge_remote_head("h", &m, a.as_deref(), &TrustPolicy::strict([signer])).unwrap();
}

#[test]
fn the_remote_judgement_refuses_an_altered_manifest() {
    let (head, _) = signed_head("j-altered", true);
    // The attack that matters most remotely: drop the tier's exclusions.
    edit_manifest(&head, |m| m.tier = None);
    let (m, a) = bytes_of(&head);
    let msg = err_of(judge_remote_head(
        "h",
        &m,
        a.as_deref(),
        &TrustPolicy::default(),
    ));
    assert!(msg.contains("altered"), "{msg}");

    // …or point a listed artifact somewhere else.
    let (head, _) = signed_head("j-altered2", false);
    edit_manifest(&head, |m| {
        m.artifacts[0].path = "tiles_other.parquet".into()
    });
    let (m, a) = bytes_of(&head);
    assert!(judge_remote_head("h", &m, a.as_deref(), &TrustPolicy::default()).is_err());
}

#[test]
fn the_remote_judgement_refuses_an_attestation_for_another_head() {
    let (head, _) = signed_head("j-swap-a", true);
    let (other, _) = signed_head("j-swap-b", false); // a different, validly signed head
    let (m, _) = bytes_of(&head);
    let (_, other_att) = bytes_of(&other);
    let msg = err_of(judge_remote_head(
        "h",
        &m,
        other_att.as_deref(),
        &TrustPolicy::default(),
    ));
    assert!(msg.contains("different head"), "{msg}");
}

#[test]
fn the_remote_judgement_applies_the_policy_to_unsigned_and_unpinned_heads() {
    let (head, signer) = signed_head("j-policy", true);
    let (m, a) = bytes_of(&head);
    // attestations.json removed: Unsigned — the default opens it, strict refuses.
    let check = judge_remote_head("h", &m, None, &TrustPolicy::default()).unwrap();
    assert_eq!(check.trust, HeadTrust::Unsigned);
    let msg = err_of(judge_remote_head(
        "h",
        &m,
        None,
        &TrustPolicy::strict([signer]),
    ));
    assert!(msg.contains("unsigned"), "{msg}");
    // Signed, but not by the pinned key.
    let (_, other) = signed_head("j-policy-other", false);
    let msg = err_of(judge_remote_head(
        "h",
        &m,
        a.as_deref(),
        &TrustPolicy::strict([other]),
    ));
    assert!(msg.contains("pinned"), "{msg}");
}

#[test]
fn the_remote_judgement_applies_the_exact_version_rule_and_needs_a_manifest() {
    let head = emit("j-version", false); // unsigned
    edit_manifest(&head, |m| m.format_version -= 1);
    let (m, _) = bytes_of(&head);
    let msg = err_of(judge_remote_head("h", &m, None, &TrustPolicy::default()));
    assert!(msg.contains("FORMAT_VERSION"), "{msg}");
    // Not a Manifest at all: refused whatever the policy allows locally.
    let msg = err_of(judge_remote_head(
        "h",
        b"{\"artifacts\":[]}",
        None,
        &TrustPolicy::permissive(),
    ));
    assert!(msg.contains("manifest"), "{msg}");
}

/// The stated limit: the bytes-only judgement cannot see a changed data file.
#[test]
fn the_remote_judgement_does_not_see_data_file_bytes() {
    let (head, _) = signed_head("j-limit", false);
    let tiles = fs::read_dir(&head)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("tiles_")
        })
        .unwrap();
    let mut b = fs::read(&tiles).unwrap();
    b.extend_from_slice(b"tampered");
    fs::write(&tiles, b).unwrap();
    let (m, a) = bytes_of(&head);
    // Remote judgement: still Verified (it never reads the file)…
    judge_remote_head("h", &m, a.as_deref(), &TrustPolicy::default()).unwrap();
    // …the LOCAL gate, which re-hashes, refuses.
    assert!(DuckReader::open_layers(&[head.as_path()]).is_err());
}

// ---- slice provenance from local sources (no server) -------------------------------------

fn slice_manifest(out: &Path) -> DerivedManifest {
    serde_json::from_slice(&fs::read(out.join("manifest.json")).unwrap()).unwrap()
}

/// Every file the slice lists is on disk with the listed hash.
fn assert_slice_files_hash(out: &Path, m: &DerivedManifest) {
    for layer in &m.layers {
        for a in &layer.artifacts {
            let bytes = fs::read(out.join(&layer.dir).join(&a.path)).unwrap();
            let got = ros_madair_format::ArtifactEntry::hashed(a.path.clone(), &bytes);
            assert_eq!(got.sha256, a.sha256, "{}/{}", layer.dir, a.path);
            assert_eq!(got.bytes, a.bytes);
        }
    }
}

fn assert_records_verified_source(out: &Path, source: &Path, label: &str, signer: SignerKey) {
    let m = slice_manifest(out);
    let src = &m.derived_from[0];
    assert_eq!(src.url, label);
    assert_eq!(src.trust, "verified");
    assert_eq!(src.snapshot_id, manifest_of(source).snapshot_id);
    assert_eq!(src.signer_key_ids, vec![signer.key_id()]);
    assert_eq!(src.signers, vec![signer.multibase()]);
    assert_eq!(
        src.manifest_file.as_deref(),
        Some("layer-0/source-manifest.json")
    );
    assert_eq!(
        src.attestations_file.as_deref(),
        Some("layer-0/source-attestations.json")
    );
    // The evidence is the source's exact bytes, listed and hashed like the rest.
    assert_eq!(
        fs::read(out.join("layer-0/source-manifest.json")).unwrap(),
        fs::read(source.join("manifest.json")).unwrap()
    );
    assert_eq!(
        fs::read(out.join("layer-0/source-attestations.json")).unwrap(),
        fs::read(source.join("attestations.json")).unwrap()
    );
    let listed: Vec<&str> = m.layers[0]
        .artifacts
        .iter()
        .map(|a| a.path.as_str())
        .collect();
    assert!(listed.contains(&"source-manifest.json"), "{listed:?}");
    assert!(listed.contains(&"source-attestations.json"), "{listed:?}");
    assert!(listed.contains(&"tiles_slice.parquet"), "{listed:?}");
    assert_slice_files_hash(out, &m);
    // And the carried evidence re-verifies on its own, to the recorded signer.
    let check = ros_madair_format::attest::check_head_bytes(
        &fs::read(out.join("layer-0/source-manifest.json")).unwrap(),
        Some(&fs::read(out.join("layer-0/source-attestations.json")).unwrap()),
    );
    assert!(matches!(check.trust, HeadTrust::Verified { .. }));
    assert_eq!(check.signers, vec![signer]);
    assert_eq!(check.snapshot_id, src.snapshot_id);
}

#[test]
fn a_cut_from_a_good_local_source_records_the_signer_and_carries_the_evidence() {
    let (head, signer) = signed_head("cut-ok", false);
    let out = scratch("cut-ok-slice");
    let summary = export_offline_layers_with_policy(
        &[LayerSpec::Local(head.clone())],
        BBOX,
        100,
        0,
        &out,
        &TrustPolicy::strict([signer]),
    )
    .expect("export");
    assert_eq!(summary.seed, 3);
    assert_records_verified_source(&out, &head, &head.to_string_lossy(), signer);
    // The slice still opens the way callers open it today.
    let dirs: Vec<&Path> = summary.layer_dirs.iter().map(|p| p.as_path()).collect();
    let duck = DuckReader::open_layers(&dirs).expect("the slice opens");
    assert_eq!(duck.entry_resource_ids().unwrap().len(), 3);
}

#[test]
fn a_cut_from_a_failing_local_source_is_refused_and_writes_nothing() {
    let (head, _) = signed_head("cut-bad", false);
    // Alter the signed manifest.
    edit_manifest(&head, |m| m.base_uri = "https://evil.example/".into());
    let out = scratch("cut-bad-slice");
    let msg = err_of(export_offline_layers(
        &[LayerSpec::Local(head)],
        BBOX,
        100,
        0,
        &out,
    ));
    assert!(msg.contains("verification failed"), "{msg}");
    assert_eq!(
        fs::read_dir(&out).unwrap().count(),
        0,
        "nothing was written"
    );
}

#[test]
fn an_unsigned_source_is_cut_by_default_recorded_as_unsigned_and_refused_under_strict() {
    let head = emit("cut-unsigned", false);
    let out = scratch("cut-unsigned-slice");
    export_offline_layers(&[LayerSpec::Local(head.clone())], BBOX, 100, 0, &out).expect("export");
    let m = slice_manifest(&out);
    let src = &m.derived_from[0];
    assert_eq!(src.trust, "unsigned");
    assert!(src.signers.is_empty() && src.signer_key_ids.is_empty());
    assert_eq!(src.snapshot_id, manifest_of(&head).snapshot_id);
    assert_eq!(
        src.manifest_file.as_deref(),
        Some("layer-0/source-manifest.json")
    );
    assert_eq!(src.attestations_file, None);
    assert!(!out.join("layer-0/source-attestations.json").exists());
    assert_slice_files_hash(&out, &m);

    let strict_out = scratch("cut-unsigned-strict");
    let msg = err_of(export_offline_layers_with_policy(
        &[LayerSpec::Local(head)],
        BBOX,
        100,
        0,
        &strict_out,
        &TrustPolicy::strict_any_signer(),
    ));
    assert!(msg.contains("unsigned"), "{msg}");
    assert_eq!(fs::read_dir(&strict_out).unwrap().count(), 0);
}

/// A slice manifest written before the verification fields existed still parses.
#[test]
fn a_slice_manifest_from_before_the_verification_fields_still_parses() {
    let old = r#"{"format_version":8,"kind":"offline-slice",
        "derived_from":[{"url":"https://x/y","snapshot_id":"deadbeefdeadbeef"}],
        "seed_limit":10,"hop2_ref_cap":0,
        "layers":[{"dir":"layer-0","artifacts":[]}]}"#;
    let m: DerivedManifest = serde_json::from_str(old).unwrap();
    assert_eq!(m.derived_from[0].trust, "");
    assert!(m.derived_from[0].signers.is_empty());
    assert_eq!(m.derived_from[0].manifest_file, None);
}

/// Re-exporting into the same directory leaves no file the new manifest does not list.
#[test]
fn a_re_export_clears_what_the_previous_one_left() {
    let (head, _) = signed_head("cut-again", false);
    let out = scratch("cut-again-slice");
    export_offline_layers(&[LayerSpec::Local(head.clone())], BBOX, 100, 0, &out).unwrap();
    fs::write(out.join("layer-0/edges_stale.parquet"), b"stale").unwrap();
    export_offline_layers(&[LayerSpec::Local(head)], BBOX, 100, 0, &out).unwrap();
    assert!(!out.join("layer-0/edges_stale.parquet").exists());
    let m = slice_manifest(&out);
    let listed: HashSet<String> = m.layers[0]
        .artifacts
        .iter()
        .map(|a| a.path.clone())
        .collect();
    let extra =
        ros_madair_format::verify::unlisted_data_files(&out.join("layer-0"), &listed).unwrap();
    assert!(extra.is_empty(), "{extra:?}");
}

// ---- HTTP (needs python3 + the httpfs extension; run with --ignored) --------------------

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_signed_remote_head_opens_reports_its_signer_and_reads_only_listed_files() {
    let (head, signer) = signed_head("h-ok", false);
    // A store the manifest does not list sits on the host beside the signed files.
    fs::copy(
        fs::read_dir(&head)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("tiles_")
            })
            .unwrap(),
        head.join("tiles_evil.parquet"),
    )
    .unwrap();
    let server = Server::start(&head);

    let duck = DuckReader::open_http(&server.url).expect("open_http");
    let trust = duck.layer_trust();
    assert_eq!(trust.len(), 1);
    assert_eq!(trust[0].source, server.url);
    assert!(matches!(trust[0].trust, HeadTrust::Verified { .. }));
    assert_eq!(trust[0].signers, vec![signer]);
    assert_eq!(trust[0].snapshot_id, manifest_of(&head).snapshot_id);
    assert_eq!(duck.entry_resource_ids().unwrap().len(), 3);
    assert_eq!(
        duck.count_tiles().unwrap(),
        6,
        "the unlisted file's rows are not read"
    );
    assert_eq!(server.requests("/tiles_evil.parquet"), 0, "never requested");
    // Each of the two small files is fetched whole, once.
    assert_eq!(server.gets("/manifest.json"), 1);
    assert_eq!(server.gets("/attestations.json"), 1);

    DuckReader::open_http_with_policy(&server.url, &TrustPolicy::strict([signer]))
        .expect("the pinned signer's head opens");
    let (_, other) = signed_head("h-ok-other", false);
    let msg = err_of(DuckReader::open_http_with_policy(
        &server.url,
        &TrustPolicy::strict([other]),
    ));
    assert!(msg.contains("pinned"), "{msg}");

    let layered =
        DuckReader::open_http_layers(&[server.url.as_str(), server.url.as_str()]).unwrap();
    assert_eq!(layered.layer_trust().len(), 2);
    assert_eq!(layered.layer_trust()[1].signers, vec![signer]);
}

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_remote_head_with_an_altered_manifest_is_refused() {
    let (head, _) = signed_head("h-altered", true);
    edit_manifest(&head, |m| m.tier = None); // drop the exclusions, keep the signature
    let server = Server::start(&head);
    let msg = err_of(DuckReader::open_http(&server.url));
    assert!(msg.contains("altered"), "{msg}");
    let msg = err_of(DuckReader::open_http_layers(&[server.url.as_str()]));
    assert!(msg.contains("altered"), "{msg}");
    assert_eq!(
        server.requests("/summary.parquet"),
        0,
        "refused before any data file is read"
    );
}

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_remote_head_with_a_mismatched_attestation_is_refused() {
    let (head, _) = signed_head("h-swap", true);
    let (other, _) = signed_head("h-swap-other", false);
    fs::copy(
        other.join("attestations.json"),
        head.join("attestations.json"),
    )
    .unwrap();
    let server = Server::start(&head);
    let msg = err_of(DuckReader::open_http(&server.url));
    assert!(msg.contains("different head"), "{msg}");
    assert!(DuckReader::open_http_layers(&[server.url.as_str()]).is_err());
}

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_remote_head_without_attestations_is_unsigned_by_default_and_refused_under_strict() {
    let (head, signer) = signed_head("h-stripped", false);
    fs::remove_file(head.join("attestations.json")).unwrap();
    let server = Server::start(&head);
    let duck =
        DuckReader::open_http(&server.url).expect("the default policy opens an unsigned head");
    assert_eq!(duck.layer_trust()[0].trust, HeadTrust::Unsigned);
    assert!(duck.layer_trust()[0].signers.is_empty());
    for policy in [
        TrustPolicy::strict([signer]),
        TrustPolicy::strict_any_signer(),
    ] {
        let msg = err_of(DuckReader::open_http_with_policy(&server.url, &policy));
        assert!(msg.contains("unsigned"), "{msg}");
        assert!(DuckReader::open_http_layers_with_policy(&[server.url.as_str()], &policy).is_err());
    }
}

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_remote_head_without_a_manifest_or_at_the_wrong_version_is_refused() {
    let head = emit("h-version", false);
    edit_manifest(&head, |m| m.format_version -= 1);
    let server = Server::start(&head);
    let msg = err_of(DuckReader::open_http(&server.url));
    assert!(msg.contains("FORMAT_VERSION"), "{msg}");
    drop(server);

    fs::remove_file(head.join("manifest.json")).unwrap();
    let server = Server::start(&head);
    let msg = err_of(DuckReader::open_http(&server.url));
    assert!(msg.contains("no manifest.json"), "{msg}");
}

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_tier_exclusions_are_enforced_as_they_are_locally() {
    let (head, _) = signed_head("h-tier", true);
    let graph = graph();
    // Locally: refused, with the tier-deny error.
    let local = err_of(
        DuckReader::open_layers(&[head.as_path()])
            .unwrap()
            .resolve_ids(&keyholder_query(), &graph, &default_registry()),
    );
    assert!(
        local.to_lowercase().contains("denied") && local.contains("out of scope"),
        "{local}"
    );

    let server = Server::start(&head);
    let single = DuckReader::open_http(&server.url).unwrap();
    let remote = err_of(single.resolve_ids(&keyholder_query(), &graph, &default_registry()));
    assert_eq!(remote, local, "the same refusal, word for word");
    let layered = DuckReader::open_http_layers(&[server.url.as_str()]).unwrap();
    let remote = err_of(layered.resolve_ids(&keyholder_query(), &graph, &default_registry()));
    assert_eq!(remote, local);
    // An in-scope query still answers.
    let all = Query {
        model: GRAPH.into(),
        r#where: None,
        measures: vec![Measure::SelectIds],
        limit: None,
    };
    assert_eq!(
        single
            .resolve_ids(&all, &graph, &default_registry())
            .unwrap()
            .len(),
        3
    );
}

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_cut_from_a_failing_remote_source_is_refused() {
    let (head, _) = signed_head("h-cut-bad", true);
    edit_manifest(&head, |m| m.tier = None);
    let server = Server::start(&head);
    let out = scratch("h-cut-bad-slice");
    let msg = err_of(export_offline_layers(
        &[LayerSpec::Http(server.url.clone())],
        BBOX,
        100,
        0,
        &out,
    ));
    assert!(msg.contains("altered"), "{msg}");
    assert_eq!(
        fs::read_dir(&out).unwrap().count(),
        0,
        "nothing was written"
    );

    // A good but unsigned source is refused under a strict policy.
    let unsigned = emit("h-cut-unsigned", false);
    let server = Server::start(&unsigned);
    let msg = err_of(export_offline_layers_with_policy(
        &[LayerSpec::Http(server.url.clone())],
        BBOX,
        100,
        0,
        &out,
        &TrustPolicy::strict_any_signer(),
    ));
    assert!(msg.contains("unsigned"), "{msg}");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
}

#[test]
#[ignore = "needs python3 and the httpfs extension; run explicitly with --ignored"]
fn http_a_cut_from_a_good_remote_source_records_the_signer_and_carries_the_evidence() {
    let (head, signer) = signed_head("h-cut-ok", false);
    let server = Server::start(&head);
    let out = scratch("h-cut-ok-slice");
    let summary = export_offline_layers_with_policy(
        &[LayerSpec::Http(server.url.clone())],
        BBOX,
        100,
        0,
        &out,
        &TrustPolicy::strict([signer]),
    )
    .expect("export");
    assert_eq!(summary.seed, 3);
    assert_records_verified_source(&out, &head, &server.url, signer);
    // The manifest and attestations were fetched once for the whole export — the
    // composed reader and the per-layer reader share the one judged copy.
    assert_eq!(server.gets("/manifest.json"), 1);
    assert_eq!(server.gets("/attestations.json"), 1);
    let dirs: Vec<&Path> = summary.layer_dirs.iter().map(|p| p.as_path()).collect();
    let duck = DuckReader::open_layers(&dirs).expect("the slice opens offline");
    assert_eq!(duck.entry_resource_ids().unwrap().len(), 3);
}

/// A host that cannot be reached is an ERROR, never "this head is unsigned" — even
/// when the URL itself contains "404".
#[test]
#[ignore = "needs the httpfs extension; run explicitly with --ignored"]
fn http_an_unreachable_host_is_an_error_not_an_unsigned_head() {
    // A port in 40400..40500 with nothing listening on it.
    let port = (40400u16..40500)
        .find(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok())
        .expect("a free port in 404xx");
    let url = format!("http://127.0.0.1:{port}");
    let msg = err_of(DuckReader::open_http(&url));
    assert!(msg.contains("could not fetch"), "{msg}");
    assert!(
        !msg.contains("no manifest.json"),
        "not misread as a 404: {msg}"
    );
}
