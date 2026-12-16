// SPDX-License-Identifier: AGPL-3.0-or-later
//! Native reader-side snapshot verification — the read gate that closes the
//! sign→verify loop.
//!
//! [`verify_snapshot`] recomputes a snapshot's `snapshot_id` from the files on
//! disk and checks it against the signed attestation. It lives in the format
//! crate (not the emitter) so a reader — `ros-madair-duck` natively, or the
//! emit CLI's `verify` — trusts a snapshot **without linking the writer**, and
//! so writer and reader share the ONE [`crate::snapshot_id`] derivation (a
//! signed id and a recomputed id cannot drift). It is native-only: a browser
//! reader verifies via [`crate::attest::verify_bundle`] over hashes it gathered
//! itself.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path};

use sha2::{Digest, Sha256};

use crate::attest::{
    check_head_bytes, check_head_with, slice_id, verify_slice_bundle, AttestationBundle, HeadCheck,
    HeadTrust, ManifestStatus, SignerKey, SliceSource, SourceTrust,
};
use crate::{hex, ArtifactEntry, DerivedManifest, Manifest};

/// Verification could not even read the snapshot's manifest — a malformed
/// snapshot, distinct from an *untrusted* one (which is a [`HeadTrust`] verdict).
#[derive(Debug)]
pub enum VerifyError {
    Io(std::io::Error),
    Json(serde_json::Error),
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VerifyError::Io(e) => write!(f, "cannot read snapshot manifest: {e}"),
            VerifyError::Json(e) => write!(f, "snapshot manifest/attestations did not parse: {e}"),
        }
    }
}

impl std::error::Error for VerifyError {}

impl From<std::io::Error> for VerifyError {
    fn from(e: std::io::Error) -> Self {
        VerifyError::Io(e)
    }
}

impl From<serde_json::Error> for VerifyError {
    fn from(e: serde_json::Error) -> Self {
        VerifyError::Json(e)
    }
}

/// Is `name` a DATA file — one the reader's globs would read rows from? Exactly:
/// a file whose extension is `parquet` (ASCII case-insensitive). Every store a
/// reader opens (`tiles_*`, `edges_*`, `redges_*`, `concepts_*`, `ordered_*`,
/// `grid_*`, `resources_*`, `concept_catalog`, `summary`) is a `*.parquet`, and
/// the reader picks them up by GLOB, so a `*.parquet` the manifest does not list
/// would be read without ever having been hashed.
pub fn is_data_file(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("parquet"))
}

/// How deep [`unlisted_data_files`] follows directories before giving up (a
/// partitioned head is 2 deep; this only stops a symlink loop).
const MAX_WALK_DEPTH: usize = 16;

/// The DATA files ([`is_data_file`]) under `dir` whose path, relative to `dir`
/// with `/` separators, is not in `listed` — sorted. The walk mirrors the
/// emitter's own (`hash_parquet_artifacts`): recursive, so the Hive-partitioned
/// layout `tiles_<g>/nodegroup_id=<ng>/data_0.parquet` is covered, and NOT
/// descending into dot-directories (the emitter never lists those either; no
/// reader glob reaches into one).
///
/// Everything that is not a `*.parquet` is ignored, deliberately: files that
/// legitimately sit beside a head without being listed are `manifest.json` and
/// `attestations.json` (derived from the listed files, so never listed), a
/// `graph.json` or `*.nodegroup_intervals.json` sidecar copied in after a
/// `sign_head` (a `seal_and_sign` DOES list `*.json` content, and then it is
/// hashed like any listed file), a slice's `source-manifest.json` /
/// `source-attestations.json`, and whatever an application keeps there — a
/// signing key, `summary.json` / `summary.bin`, `basemap.pmtiles`, `.region`.
pub fn unlisted_data_files(dir: &Path, listed: &HashSet<String>) -> std::io::Result<Vec<String>> {
    fn walk(
        root: &Path,
        dir: &Path,
        depth: usize,
        listed: &HashSet<String>,
        out: &mut Vec<String>,
    ) -> std::io::Result<()> {
        if depth > MAX_WALK_DEPTH {
            return Err(std::io::Error::other(format!(
                "directory tree under {} is deeper than {MAX_WALK_DEPTH} levels",
                root.display()
            )));
        }
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_dir() {
                if !name.starts_with('.') {
                    walk(root, &path, depth + 1, listed, out)?;
                }
                continue;
            }
            if !is_data_file(name) {
                continue;
            }
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            if !listed.contains(&rel) {
                out.push(rel);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, 0, listed, &mut out)?;
    out.sort();
    Ok(out)
}

/// A listed artifact path must stay inside the head: relative, no `..`.
pub(crate) fn path_stays_inside(rel: &str) -> bool {
    !rel.is_empty()
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Re-hash exactly the files `listed` names under `dir` (in the list's order —
/// emit sorted them, so the result matches byte-for-byte when untampered), then
/// refuse any DATA file the list does not name. `Err` is the `Failed` reason.
pub(crate) fn rehash_listed(
    dir: &Path,
    listed: &[ArtifactEntry],
) -> Result<Vec<ArtifactEntry>, String> {
    let mut recomputed = Vec::with_capacity(listed.len());
    for a in listed {
        if !path_stays_inside(&a.path) {
            return Err(format!(
                "artifact path {:?} points outside the snapshot directory",
                a.path
            ));
        }
        let bytes = fs::read(dir.join(&a.path))
            .map_err(|_| format!("artifact {} is missing (snapshot is incomplete)", a.path))?;
        recomputed.push(ArtifactEntry {
            path: a.path.clone(),
            bytes: bytes.len() as u64,
            sha256: hex(&Sha256::digest(&bytes)),
        });
    }
    let names: HashSet<String> = listed.iter().map(|a| a.path.clone()).collect();
    match unlisted_data_files(dir, &names) {
        Ok(extra) if extra.is_empty() => Ok(recomputed),
        Ok(extra) => Err(format!(
            "data file {} is not listed in the manifest ({} unlisted in all) — it was added \
             after the snapshot was signed",
            extra[0],
            extra.len()
        )),
        Err(e) => Err(format!("could not list the snapshot directory: {e}")),
    }
}

/// Verify an emitted snapshot against its own attestations, RECOMPUTING the
/// `snapshot_id` from the artifacts on disk — the read-side gate.
///
/// Three independent checks, in order:
///  1. **Integrity/self-consistency.** Re-hash every file the manifest lists and
///     re-derive the `snapshot_id` from those hashes plus the manifest (the exact
///     [`crate::snapshot_id`] derivation the emitter used). If a listed artifact is
///     missing or its bytes changed, the recomputed id moves off
///     `manifest.snapshot_id` → [`HeadTrust::Failed`] "altered".
///  2. **Nothing unlisted.** A DATA file ([`is_data_file`]: any `*.parquet`,
///     found by the recursive walk of [`unlisted_data_files`]) that the manifest
///     does not list → [`HeadTrust::Failed`], naming the file. The reader opens
///     stores by glob, so without this an added `tiles_evil.parquet` would be
///     read beside the signed files while every listed hash still matched.
///  3. **Authenticity.** With the manifest proven self-consistent, check the
///     attestation set over that id ([`crate::attest::verify_bundle`]).
///
/// No `attestations.json` → [`HeadTrust::Unsigned`], distinct from a tamper so a
/// UI can word the two differently — and returned BEFORE checks 1 and 2. An
/// unsigned head with unlisted (or altered) files therefore stays `Unsigned`, not
/// `Failed`, on purpose: with no signature the manifest is not evidence of
/// anything (whoever can add a file can equally rewrite the list), so "the files
/// disagree with the manifest" would be a claim of tampering this function
/// cannot support; and heads packaged before signing legitimately carry a stub
/// manifest with `artifacts: []`, every file of which is "unlisted". Refusing an
/// unsigned head is the job of the reader's [`crate::attest::TrustPolicy`], not
/// of a `Failed` verdict here. An `attestations.json` that exists but cannot be
/// read or parsed is `Failed` (a damaged signature is not "nobody signed").
///
/// Returns a three-state [`HeadTrust`] — Verified / Unsigned / Failed. A
/// [`VerifyError`] is reserved for "cannot read the manifest at all" (a malformed
/// snapshot, not an untrusted one). [`check_snapshot`] is the same judgement
/// returning the full [`HeadCheck`] (signer keys, the manifest that was judged).
pub fn verify_snapshot(dir: &Path) -> Result<HeadTrust, VerifyError> {
    let manifest_bytes = fs::read(dir.join("manifest.json"))?;
    // Keep the historical contract: an unparseable manifest is an error here.
    let _: Manifest = serde_json::from_slice(&manifest_bytes)?;
    Ok(check_with_manifest(dir, &manifest_bytes).trust)
}

/// [`verify_snapshot`], never failing: the full [`HeadCheck`] — trust state,
/// signer keys, and the parsed manifest that was judged. A missing or
/// unparseable `manifest.json` is reported in
/// [`HeadCheck::manifest_status`] (with `trust` = `Unsigned`: nothing was
/// checked) rather than as an error, so a reader can apply its
/// [`crate::attest::TrustPolicy`] to every case uniformly.
pub fn check_snapshot(dir: &Path) -> HeadCheck {
    match fs::read(dir.join("manifest.json")) {
        Ok(bytes) => check_with_manifest(dir, &bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            HeadCheck::without_manifest(ManifestStatus::Missing)
        }
        Err(e) => HeadCheck::without_manifest(ManifestStatus::Unreadable(format!(
            "manifest.json could not be read: {e}"
        ))),
    }
}

fn check_with_manifest(dir: &Path, manifest_bytes: &[u8]) -> HeadCheck {
    // Absent attestations.json = unsigned. Present but unreadable (permissions, a
    // directory in its place) is NOT absent: hand the judge bytes that cannot
    // parse, so it fails rather than downgrading to Unsigned.
    let att: Option<Vec<u8>> = match fs::read(dir.join("attestations.json")) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(Vec::new()),
    };
    check_head_with(
        manifest_bytes,
        att.as_deref(),
        "content does not match the manifest — this snapshot has been altered since it was signed",
        |m| rehash_listed(dir, &m.artifacts),
    )
}

// ---------------------------------------------------------------------------
// Offline slices
// ---------------------------------------------------------------------------

/// The result of judging an offline slice ([`check_slice`]).
#[derive(Debug, Clone)]
pub struct SliceCheck {
    /// The slice manifest that was judged.
    pub manifest: DerivedManifest,
    /// [`HeadTrust::Slice`], [`HeadTrust::Unsigned`] or [`HeadTrust::Failed`] —
    /// never `Verified`.
    pub trust: HeadTrust,
    /// [`slice_id`] of the manifest bytes judged.
    pub slice_id: String,
    /// Per layer (same order as `manifest.layers`): the source manifest carried
    /// as evidence, parsed — `None` if that source carried none. A reader takes
    /// the source's tier exclusions from here. Empty when `trust` is `Failed`.
    pub source_manifests: Vec<Option<Manifest>>,
}

/// Read `dir/manifest.json` as an offline-slice manifest. `Ok(None)` when there is
/// no such file or it is not a slice manifest (not JSON, or its `kind` is not
/// [`crate::SLICE_KIND`]) — i.e. `dir` is not a slice root. `Err` when it SAYS it
/// is a slice (`kind`) but does not parse as a [`DerivedManifest`]: a damaged
/// slice, which must not be mistaken for "not a slice".
pub fn read_slice_manifest(dir: &Path) -> Result<Option<(DerivedManifest, Vec<u8>)>, VerifyError> {
    let bytes = match fs::read(dir.join("manifest.json")) {
        Ok(b) => b,
        Err(_) => return Ok(None),
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Ok(None);
    };
    if value.get("kind").and_then(|k| k.as_str()) != Some(crate::SLICE_KIND) {
        return Ok(None);
    }
    let manifest: DerivedManifest = serde_json::from_value(value)?;
    Ok(Some((manifest, bytes)))
}

/// Verify an offline slice at `dir` (the slice ROOT: the directory holding the
/// [`DerivedManifest`] `manifest.json` and the `layer-<i>/` sub-directories).
///
/// Checks, all of which must hold whether or not the slice is signed:
///  1. **Every listed file.** Each file each layer lists is re-hashed and must
///     match its recorded `sha256` and length (a missing file fails too).
///  2. **Nothing unlisted.** No layer directory may hold a data file the manifest
///     does not list — the same rule as a head ([`unlisted_data_files`]: any
///     `*.parquet`, recursively, dot-directories skipped).
///  3. **The carried source evidence.** For each source the manifest records as
///     verified or unsigned, the copied `source-manifest.json` (+
///     `source-attestations.json`) must be among the layer's listed files and
///     must re-judge ([`check_head_bytes`]) to exactly what is recorded: the same
///     trust state, the same `snapshot_id`, the same signer keys.
///
/// Then the signature: no `attestations.json` at the root →
/// [`HeadTrust::Unsigned`]; otherwise a valid [`crate::attest::Role::Slice`]
/// attestation must bind the [`slice_id`] of the manifest bytes →
/// [`HeadTrust::Slice`] (`by` the signing device keys, `from` the sources).
/// Anything else is [`HeadTrust::Failed`] with the reason. It never returns
/// `Verified`: a publisher's signature covers a head, not a slice, and a
/// publisher-role attestation placed on a slice is refused.
///
/// See [`HeadTrust::Slice`] for what the state proves and what it does not. A
/// slice written before the source records and the signature existed has neither,
/// and is `Unsigned` at best.
///
/// `Err` only when `dir` holds no readable slice manifest at all.
pub fn verify_slice(dir: &Path) -> Result<HeadTrust, VerifyError> {
    Ok(check_slice(dir)?.trust)
}

/// [`verify_slice`], returning the full [`SliceCheck`].
pub fn check_slice(dir: &Path) -> Result<SliceCheck, VerifyError> {
    let Some((manifest, bytes)) = read_slice_manifest(dir)? else {
        return Err(VerifyError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{} holds no offline-slice manifest", dir.display()),
        )));
    };
    let id = slice_id(&bytes);
    let (trust, source_manifests) = match judge_slice(dir, &manifest, &id) {
        Ok(ok) => ok,
        Err(reason) => (HeadTrust::Failed { reason }, Vec::new()),
    };
    Ok(SliceCheck {
        manifest,
        trust,
        slice_id: id,
        source_manifests,
    })
}

fn judge_slice(
    dir: &Path,
    manifest: &DerivedManifest,
    id: &str,
) -> Result<(HeadTrust, Vec<Option<Manifest>>), String> {
    if manifest.derived_from.len() != manifest.layers.len() {
        return Err(format!(
            "slice manifest names {} source(s) for {} layer(s)",
            manifest.derived_from.len(),
            manifest.layers.len()
        ));
    }
    // 1 + 2: every listed file hashes; no unlisted data file in a layer dir.
    let mut seen_dirs: HashSet<&str> = HashSet::new();
    for layer in &manifest.layers {
        let one_component = Path::new(&layer.dir).components().count() == 1;
        if !path_stays_inside(&layer.dir) || !one_component {
            return Err(format!(
                "slice layer directory {:?} is not a plain sub-directory",
                layer.dir
            ));
        }
        if !seen_dirs.insert(layer.dir.as_str()) {
            return Err(format!(
                "slice layer directory {:?} is listed twice",
                layer.dir
            ));
        }
        let layer_dir = dir.join(&layer.dir);
        let rehashed = rehash_listed(&layer_dir, &layer.artifacts)
            .map_err(|why| format!("slice {}: {why}", layer.dir))?;
        for (listed, got) in layer.artifacts.iter().zip(&rehashed) {
            if listed.sha256 != got.sha256 || listed.bytes != got.bytes {
                return Err(format!(
                    "slice file {}/{} does not match the slice manifest — it has been altered \
                     since the slice was cut",
                    layer.dir, listed.path
                ));
            }
        }
    }
    // 3: the carried source evidence says what the manifest says it says.
    let mut from = Vec::with_capacity(manifest.derived_from.len());
    let mut source_manifests = Vec::with_capacity(manifest.derived_from.len());
    for (src, layer) in manifest.derived_from.iter().zip(&manifest.layers) {
        let (source, source_manifest) = judge_source(dir, src, layer)
            .map_err(|why| format!("slice source {} ({}): {why}", src.url, layer.dir))?;
        from.push(source);
        source_manifests.push(source_manifest);
    }
    // The device signature over the slice manifest.
    let bundle_bytes = match fs::read(dir.join("attestations.json")) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((HeadTrust::Unsigned, source_manifests))
        }
        Err(e) => return Err(format!("slice attestations.json could not be read: {e}")),
    };
    let bundle: AttestationBundle = serde_json::from_slice(&bundle_bytes)
        .map_err(|e| format!("slice attestations.json did not parse: {e}"))?;
    let by = verify_slice_bundle(&bundle, id)?;
    Ok((HeadTrust::Slice { by, from }, source_manifests))
}

/// Re-judge one source's carried evidence against what the slice records.
fn judge_source(
    dir: &Path,
    src: &crate::SourceSnapshot,
    layer: &crate::SliceLayer,
) -> Result<(SliceSource, Option<Manifest>), String> {
    let source = |trust: SourceTrust, signers: Vec<SignerKey>| SliceSource {
        url: src.url.clone(),
        snapshot_id: src.snapshot_id.clone(),
        trust,
        signers,
    };
    // An evidence file must be THIS layer's listed (so: hashed) file of that name.
    let evidence = |recorded: &Option<String>, name: &str| -> Result<Option<Vec<u8>>, String> {
        let Some(path) = recorded else {
            return Ok(None);
        };
        if *path != format!("{}/{name}", layer.dir) {
            return Err(format!(
                "evidence path {path:?} is not {}/{name}",
                layer.dir
            ));
        }
        if !layer.artifacts.iter().any(|a| a.path == name) {
            return Err(format!(
                "evidence file {path} is not among the layer's listed files"
            ));
        }
        fs::read(dir.join(&layer.dir).join(name))
            .map(Some)
            .map_err(|e| format!("evidence file {path} could not be read: {e}"))
    };
    let recorded = match src.trust.as_str() {
        crate::SOURCE_TRUST_VERIFIED => SourceTrust::Verified,
        crate::SOURCE_TRUST_UNSIGNED => SourceTrust::Unsigned,
        crate::SOURCE_TRUST_NO_MANIFEST => SourceTrust::NoManifest,
        crate::SOURCE_TRUST_SLICE => SourceTrust::Slice,
        "" => SourceTrust::Unrecorded,
        other => return Err(format!("unknown recorded trust state {other:?}")),
    };
    let manifest_bytes = evidence(&src.manifest_file, crate::SOURCE_MANIFEST_FILE)?;
    let attestation_bytes = evidence(&src.attestations_file, crate::SOURCE_ATTESTATIONS_FILE)?;
    match recorded {
        SourceTrust::NoManifest | SourceTrust::Slice | SourceTrust::Unrecorded => {
            if manifest_bytes.is_some() || attestation_bytes.is_some() || !src.signers.is_empty() {
                return Err(
                    "evidence or signers are recorded for a source that is not recorded as signed \
                     or unsigned"
                        .to_string(),
                );
            }
            Ok((source(recorded, Vec::new()), None))
        }
        SourceTrust::Verified | SourceTrust::Unsigned => {
            let Some(manifest_bytes) = manifest_bytes else {
                return Err("the source's manifest is not carried".to_string());
            };
            if recorded == SourceTrust::Verified && attestation_bytes.is_none() {
                return Err(
                    "recorded as verified but the source's attestations are not carried"
                        .to_string(),
                );
            }
            if recorded == SourceTrust::Unsigned && attestation_bytes.is_some() {
                return Err("recorded as unsigned but source attestations are carried".to_string());
            }
            let check = check_head_bytes(&manifest_bytes, attestation_bytes.as_deref());
            let Some(source_manifest) = check.manifest.clone() else {
                return Err("the carried source manifest does not parse".to_string());
            };
            match (&check.trust, recorded) {
                (HeadTrust::Verified { .. }, SourceTrust::Verified) => {}
                (HeadTrust::Unsigned, SourceTrust::Unsigned) => {}
                (HeadTrust::Failed { reason }, _) => {
                    return Err(format!(
                        "the carried source evidence does not verify — {reason}"
                    ))
                }
                (got, _) => {
                    return Err(format!(
                        "recorded as {:?} but the carried evidence is {got:?}",
                        src.trust
                    ))
                }
            }
            if check.snapshot_id != src.snapshot_id {
                return Err(format!(
                    "recorded snapshot id {} is not the carried source manifest's ({})",
                    src.snapshot_id, check.snapshot_id
                ));
            }
            let mut recorded_keys: Vec<SignerKey> = src
                .signers
                .iter()
                .map(|s| SignerKey::from_multibase(s))
                .collect::<Result<_, _>>()
                .map_err(|e| format!("a recorded signer key does not parse: {e}"))?;
            let mut actual = check.signers.clone();
            recorded_keys.sort();
            recorded_keys.dedup();
            actual.sort();
            if recorded_keys != actual {
                return Err(
                    "the recorded signer keys are not the keys that signed the carried source \
                     evidence"
                        .to_string(),
                );
            }
            Ok((source(recorded, check.signers), Some(source_manifest)))
        }
    }
}
