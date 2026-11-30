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

use crate::attest::{check_head_with, HeadCheck, HeadTrust, ManifestStatus};
use crate::{hex, ArtifactEntry, Manifest};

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
pub(crate) fn rehash_listed(dir: &Path, listed: &[ArtifactEntry]) -> Result<Vec<ArtifactEntry>, String> {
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
