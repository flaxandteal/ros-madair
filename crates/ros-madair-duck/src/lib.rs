// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Slice 2 of the DuckDB+Parquet substrate: the shared structured read path.**
//!
//! Compiles the Rós Madair [`Query`] IR — the SAME typed query the head-SQL
//! compiler takes — to DuckDB SQL over the tile-row Parquet that
//! `ros-madair-emit`'s `parquet` module writes. One IR, two compilers: the head
//! path and this one answer the same queries, so a consumer picks a backend
//! without rewriting its queries.
//!
//! The headline difference from the head path: **spatial is exact here.** The
//! head returned a bbox-overlap SUPERSET and left the exact intersection to an
//! unimplemented client step; this coarse-prunes on the promoted `geo_*` columns
//! (the zone-map) and then runs `ST_Intersects` on the geometry parsed out of the
//! tile `data` blob — the fine step, actually done.
//!
//! Slice-2 scope (called out, not hidden):
//!   - `Concept` supports `Is` (exact) always, and `DescendantOrSelfOf` when a
//!     concept catalog is attached (`open_with_catalog`) — a DFS-interval range
//!     read over the catalog projected from `RdmCache`. Works for `concept` AND
//!     `reference` (shared `ConceptHierarchical` class).
//!   - `HasLink`/`cited_by`/`geo_points` are EXACT, over the columnar edge table
//!     (`edges_<slug>.parquet`, one row per link target) — per node via `src_node`
//!     (globally unique), so membership is precise even when a nodegroup holds >1
//!     link node (the head was coarse here). The old per-tile `link_targets` JSON
//!     column is dropped: hydration reads `data`, and links live only in `edges`.
//!   - `path` resolves a bare alias OR a dot-qualified path walked from the root
//!     (e.g. `address.location`), so a hop can reach a link node nested under
//!     within-resource nodegroups.
//!   - `concept_ids` promotes EVERY concept id in a tile as a JSON array (a
//!     concept-list node, or two CONCEPT nodes in one nodegroup, both contribute),
//!     so a `Concept` filter is membership (`json_contains`), not equality. Node-
//!     level distinction within a nodegroup is still coarse (the filter keys on the
//!     nodegroup, matching any of its concepts) — the same node-vs-nodegroup
//!     granularity the head had.

use std::collections::HashMap;
use std::path::Path;

use alizarin_core::extension_type_registry::ExtensionTypeRegistry;
use alizarin_core::graph::StaticGraph;
use alizarin_core::StaticTile;
use duckdb::Connection;
use ros_madair_compile::layering::{shadow_set_union, EDGE_KEYS, MELT_KEYS};
use ros_madair_compile::{compile_query_expanding, sql_lit, CompileError};
pub use ros_madair_query::OntologyExpansion;
use ros_madair_query::Query;

mod facet;
mod hydrate;
pub use hydrate::hydrate_tiles_with_labels;

mod text;
pub use text::{
    SearchAnswer, SearchFilter, SearchHit, SearchOptions, TextFieldGap, TextGap, BM25_B, BM25_K1,
};

mod vocab;
pub use vocab::{ConceptInterval, LabelSource, VocabLabel, Vocabulary};

mod facts;
pub use facts::{LayerFact, RetractedFact};
mod term_vectors;
pub use term_vectors::{LayerVectorStatus, LayerVectors, TermVectorLoad, TermVectors};

mod summary;
// The stack beyond the composed views: excluded models, per-layer tile keys.
mod around;
pub use around::{IncomingLink, IncomingLinks};
mod layers;
pub use layers::{MultiWriter, TierGap};
pub use summary::{
    FanStats, FieldBand, ModelSummary, PathShape, Reach, ShapeStep, SummaryAnswer, SummaryRow,
};

/// The ONE place a reader's DuckDB connection is created and configured — every
/// opener (local glob, layered, HTTP) goes through it, so the settings below hold
/// for every [`DuckReader`].
fn new_connection() -> Result<Connection, DuckError> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch(&format!(
        "SET parquet_metadata_cache = {DEFAULT_PARQUET_METADATA_CACHE}; \
         SET threads = {};",
        default_threads()
    ))?;
    Ok(conn)
}

/// Apply the spatial-extension source to a fresh connection. Best-effort for the
/// online path (a non-spatial query still works if it fails); for the offline
/// path it disables autoinstall so a missing local binary is a loud error, not a
/// silent network fetch.
fn configure_spatial(conn: &Connection, spatial: &SpatialSource) {
    match spatial {
        SpatialSource::None => {}
        SpatialSource::Auto => {
            let _ = conn.execute_batch("INSTALL spatial; LOAD spatial;");
        }
        SpatialSource::OfflineDir(dir) => {
            let _ = conn.execute_batch(&format!(
                "SET autoinstall_known_extensions=false; \
                 SET extension_directory='{}'; \
                 LOAD spatial;",
                sql_lit(&dir.display().to_string())
            ));
        }
    }
}

/// Load the `httpfs` extension so `read_parquet('https://…')` range-reads a
/// remote Parquet (reads the footer, then only the row groups the zone-map keeps)
/// instead of pulling the whole file. This is the native analogue of the
/// browser's `INSTALL httpfs; LOAD httpfs;` (duckdb-wasm) — it is what lets the
/// full corpus live on R2/S3/any-Range-CDN and a reader pull a slice.
///
/// `httpfs` is a RUNTIME extension (not a cargo feature, no libduckdb rebuild).
/// `Auto` installs it over the network (dev/online); `OfflineDir` loads the
/// bundled per-platform binary with autoinstall off (the on-device path, exactly
/// like spatial). Public `https://` objects (e.g. R2 custom-domain) need NO S3
/// credentials — plain HTTP Range. Errors propagate: without httpfs an `https`
/// read cannot work, so a failed load must be loud, not a later cryptic bind error.
fn configure_httpfs(conn: &Connection, source: &SpatialSource) -> Result<(), DuckError> {
    match source {
        SpatialSource::None => Ok(()),
        SpatialSource::Auto => {
            // Remote heads: metadata cache off (see DEFAULT_PARQUET_METADATA_CACHE).
            conn.execute_batch("INSTALL httpfs; LOAD httpfs; SET parquet_metadata_cache = false;")?;
            Ok(())
        }
        SpatialSource::OfflineDir(dir) => {
            conn.execute_batch(&format!(
                "SET autoinstall_known_extensions=false; \
                 SET extension_directory='{}'; \
                 LOAD httpfs; SET parquet_metadata_cache = false;",
                sql_lit(&dir.display().to_string())
            ))?;
            Ok(())
        }
    }
}

/// Register a view over an explicit list of Parquet URLs (or local paths), unioned
/// by name so several models coexist in one view. `hive` adds Hive partitioning so
/// a partitioned `tiles_<g>/nodegroup_id=…/` set recovers the `nodegroup_id` column.
/// Returns `false` (view NOT created) when `urls` is empty — the caller's `has_*`
/// flag — so a snapshot missing a store opens without it.
fn create_url_view(
    conn: &Connection,
    name: &str,
    urls: &[String],
    hive: bool,
) -> Result<bool, DuckError> {
    if urls.is_empty() {
        return Ok(false);
    }
    let list = urls
        .iter()
        .map(|u| format!("'{}'", sql_lit(u)))
        .collect::<Vec<_>>()
        .join(", ");
    let opts = if hive {
        ", hive_partitioning=true, union_by_name=true"
    } else {
        ", union_by_name=true"
    };
    conn.execute_batch(&format!(
        "CREATE VIEW {name} AS SELECT * FROM read_parquet([{list}]{opts});"
    ))?;
    Ok(true)
}

/// Whether a view of this name is registered on the connection — so [`DuckReader::excise`]
/// COPYs only the stores a snapshot actually carries.
fn view_exists(conn: &Connection, name: &str) -> Result<bool, DuckError> {
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM duckdb_views() WHERE view_name = ?",
        [name],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// Register the `concept_labels` view over the layers' `concept_labels.parquet`
/// files (`layers[i]` = layer `i`'s file(s), base first; empty = that layer has
/// none), composed by the rule in [`ros_madair_compile::concept_labels`].
/// Returns `false` (no view) when no layer has one.
fn register_concept_labels(conn: &Connection, layers: &[Vec<String>]) -> Result<bool, DuckError> {
    match ros_madair_compile::concept_labels::concept_labels_select(layers) {
        Some(select) => {
            conn.execute_batch(&format!("CREATE VIEW concept_labels AS {select};"))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// A layer directory's `concept_labels.parquet`, as the one-element (or empty)
/// file list [`register_concept_labels`] takes.
fn labels_in_dir(dir: &Path) -> Vec<String> {
    let path = dir.join(ros_madair_format::CONCEPT_LABELS_FILE);
    if path.is_file() {
        vec![path.display().to_string()]
    } else {
        Vec::new()
    }
}

/// Whether the spatial extension loaded (ST_Intersects available) — the switch
/// between the exact and coarse-only `Bbox` paths. Shared by the http openers.
fn probe_spatial(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT count(*) > 0 FROM duckdb_functions() WHERE lower(function_name) = 'st_intersects'",
        [],
        |r| r.get(0),
    )
    .unwrap_or(false)
}

/// The per-store URL lists of ONE remote snapshot (layer), grouped from its manifest.
struct LayerStores {
    tiles: Vec<String>,
    edges: Vec<String>,
    redges: Vec<String>,
    concepts: Vec<String>,
    ordered: Vec<String>,
    grid: Vec<String>,
    resources: Vec<String>,
    catalog: Vec<String>,
    /// The vocabulary detail (`concept_labels.parquet`), if the manifest lists it.
    labels: Vec<String>,
    /// The relationship summary (`summary.parquet`), if the manifest lists one.
    summary: Option<String>,
}

/// The FORMAT_VERSION gate, shared by every opener that reads a manifest
/// ([`DuckReader::open_layers`], [`DuckReader::open_http`],
/// [`DuckReader::open_http_layers`]): a layer is read only if its manifest's
/// `format_version` is EXACTLY the one this reader implements. `layer` names it in
/// the error (a directory or a base URL). A manifest with no `format_version`
/// parses as `0`, which no reader implements, so it is refused like any other
/// mismatch — a loud, actionable error (re-emit) instead of a silently wrong or
/// empty answer from a since-changed layout.
fn check_format_version(layer: &str, found: u32) -> Result<(), DuckError> {
    if found != ros_madair_format::FORMAT_VERSION {
        return Err(DuckError::Compile(format!(
            "layer {layer}: snapshot FORMAT_VERSION {found} is not supported by this \
             reader (expected {}); re-emit the snapshot",
            ros_madair_format::FORMAT_VERSION
        )));
    }
    Ok(())
}

/// Group a manifest's artifact paths into per-store URL lists under `base_url`.
/// Pure: the list comes from the [`ros_madair_format::Manifest`] the caller has
/// ALREADY judged ([`judge_remote_head`]), never from a second read of the remote
/// file. Shared by [`DuckReader::open_http`] (one snapshot) and
/// [`DuckReader::open_http_layers`] (compose several).
fn layer_stores(base_url: &str, manifest: &ros_madair_format::Manifest) -> LayerStores {
    let base = base_url.trim_end_matches('/');
    let mut s = LayerStores {
        tiles: vec![],
        edges: vec![],
        redges: vec![],
        concepts: vec![],
        ordered: vec![],
        grid: vec![],
        resources: vec![],
        catalog: vec![],
        labels: vec![],
        summary: None,
    };
    // Order matters: `redges_`/`concept_catalog` before the `edges_`/`concepts_`
    // prefixes they could be confused with.
    for f in manifest.artifacts.iter().map(|a| a.path.as_str()) {
        // A head lists JSON beside its stores (`tiles_<g>.nodegroup_intervals.json`,
        // a sealed-in graph): only Parquet is a store.
        if !f.ends_with(".parquet") {
            continue;
        }
        let url = format!("{base}/{f}");
        if f.starts_with("tiles_") {
            s.tiles.push(url);
        } else if f.starts_with("redges_") {
            s.redges.push(url);
        } else if f.starts_with("edges_") {
            s.edges.push(url);
        } else if f == ros_madair_format::CONCEPT_LABELS_FILE {
            s.labels.push(url);
        } else if f.starts_with("concept_catalog") {
            s.catalog.push(url);
        } else if f.starts_with("concepts_") {
            s.concepts.push(url);
        } else if f.starts_with("ordered_") {
            s.ordered.push(url);
        } else if f.starts_with("grid_") {
            s.grid.push(url);
        } else if f.starts_with("resources_") {
            s.resources.push(url);
        } else if f == ros_madair_format::SUMMARY_FILE {
            s.summary = Some(url);
        }
    }
    s
}

/// Fetch one small remote file WHOLE through duckdb's httpfs (`read_blob` — no
/// extra HTTP client). `Ok(None)` only for a definite "not there" (HTTP 404);
/// every other failure is an error, so an unreachable or erroring host can never
/// be mistaken for "this head has no such file".
fn fetch_whole(conn: &Connection, url: &str) -> Result<Option<Vec<u8>>, DuckError> {
    match conn.query_row(
        &format!("SELECT content FROM read_blob('{}')", sql_lit(url)),
        [],
        |r| r.get::<_, Vec<u8>>(0),
    ) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if is_http_not_found(&e.to_string(), url) => Ok(None),
        Err(e) => Err(DuckError::Compile(format!("could not fetch {url}: {e}"))),
    }
}

/// Does a DuckDB httpfs error say the object does not exist (HTTP 404)? httpfs
/// words it `HTTP Error: HTTP GET error on '<url>' (HTTP 404 Not Found)`. The URL
/// is removed before matching, so a URL that happens to contain "404" (a port, a
/// path) cannot turn some OTHER failure — connection refused, a 403, a 500 — into
/// "not there", which for `attestations.json` would mean "unsigned".
fn is_http_not_found(message: &str, url: &str) -> bool {
    message.replace(url, "").contains("HTTP 404")
}

/// Judge a REMOTE head from the bytes of its `manifest.json` and (if it has one)
/// its `attestations.json`, and apply both read gates — the pure decision behind
/// the HTTP openers, with no I/O, so it can be tested (and reused) without a
/// server. In order:
///
///  1. the manifest must parse as the real [`ros_madair_format::Manifest`] type —
///     a remote head is opened from its artifact LIST, so unlike a local directory
///     it cannot be opened without one, whatever the policy says;
///  2. the exact FORMAT_VERSION rule;
///  3. [`ros_madair_format::attest::check_head_bytes`] — the same judgement the
///     local path runs, minus re-hashing the data files: no attestations →
///     `Unsigned`; otherwise the manifest's `snapshot_id` must equal the id
///     re-derived from the manifest itself (its listed artifact hashes + its own
///     id-less digest), and a valid signature must bind that id;
///  4. `policy` over the result (`Failed` is always refused).
///
/// `attestations = None` must mean the host answered **HTTP 404** for
/// `attestations.json`, and nothing else: the HTTP openers treat every other
/// failure to fetch it — a 403, a 5xx, an unreachable host — as an ERROR, never
/// as "unsigned". Deliberately strict: a host must not be able to hide a
/// signature (and so downgrade a signed head to one the default policy opens) by
/// answering 403. The cost is that an unsigned head on a store that answers 403
/// for a missing object (S3 without list permission) does not open.
///
/// See [`DuckReader::open_http`] for what this does and does not defend against.
pub fn judge_remote_head(
    label: &str,
    manifest_bytes: &[u8],
    attestations: Option<&[u8]>,
    policy: &TrustPolicy,
) -> Result<ros_madair_format::attest::HeadCheck, DuckError> {
    let check = ros_madair_format::attest::check_head_bytes(manifest_bytes, attestations);
    if let ManifestStatus::Unreadable(why) = &check.manifest_status {
        return Err(DuckError::Compile(format!(
            "layer {label}: {why} — a remote head cannot be opened without its manifest"
        )));
    }
    gate_head(label, &check, policy)?;
    Ok(check)
}

/// One remote head, fetched ONCE and judged: every later step (the store URL
/// lists, the tier exclusions, the trust record, a slice's evidence files) reads
/// from this, never from the network again.
struct RemoteHead {
    base: String,
    manifest: ros_madair_format::Manifest,
    trust: LayerTrust,
}

/// Fetch `manifest.json` and `attestations.json` of the head at `base_url` (each
/// exactly once, whole) and run [`judge_remote_head`] over them.
fn fetch_remote_head(
    conn: &Connection,
    base_url: &str,
    policy: &TrustPolicy,
) -> Result<RemoteHead, DuckError> {
    let base = base_url.trim_end_matches('/').to_string();
    let manifest_bytes = fetch_whole(conn, &format!("{base}/manifest.json"))?.ok_or_else(|| {
        DuckError::Compile(format!(
            "layer {base}: no manifest.json (HTTP 404) — a remote head cannot be opened without \
             its manifest"
        ))
    })?;
    let attestations = fetch_whole(conn, &format!("{base}/attestations.json"))?;
    let check = judge_remote_head(&base, &manifest_bytes, attestations.as_deref(), policy)?;
    let trust = LayerTrust::of(base_url.to_string(), &check);
    let manifest = check
        .manifest
        .expect("judge_remote_head refuses a head without a parsed manifest");
    Ok(RemoteHead {
        base,
        manifest,
        trust,
    })
}

/// A fresh in-memory connection set up for remote reads: httpfs loaded (loudly),
/// spatial best-effort. Returns the connection and whether spatial loaded.
fn http_connection() -> Result<(Connection, bool), DuckError> {
    let conn = new_connection()?;
    configure_httpfs(&conn, &SpatialSource::Auto)?;
    // GridBox (the spatial seed) prunes on the grid's `cell` zone-map and needs
    // no spatial extension; only a Bbox fine-step would. Load it best-effort so
    // an exact Bbox still works online, but never fail the open on it.
    let _ = conn.execute_batch("INSTALL spatial; LOAD spatial;");
    let spatial = probe_spatial(&conn);
    Ok((conn, spatial))
}

/// The union of the layers' `manifest.tier.exclude_nodegroups` (fail-closed: a
/// field ANY layer scoped out is refused) — the same rule for local and remote.
fn tier_exclusions<'a>(
    manifests: impl IntoIterator<Item = &'a ros_madair_format::Manifest>,
) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    for m in manifests {
        if let Some(t) = &m.tier {
            out.extend(t.exclude_nodegroups.iter().cloned());
        }
    }
    out
}

/// The layers' `manifest.date_coverage` as one list: per `(graph, node)` the
/// counts are SUMMED over the layers and the examples merged (the smallest
/// [`ros_madair_format::DATE_COVERAGE_EXAMPLES`] kept). A field in a nodegroup
/// any layer's tier excludes, or of a model any layer's tier excludes, is left
/// out, like every other answer about it: a full head under a tiered one must
/// not report (with example values) what the stack refuses to be asked about.
fn merged_date_coverage<'a>(
    manifests: impl IntoIterator<Item = &'a ros_madair_format::Manifest>,
    excluded_nodegroups: &std::collections::HashSet<String>,
) -> Vec<ros_madair_format::DateCoverage> {
    let manifests: Vec<&ros_madair_format::Manifest> = manifests.into_iter().collect();
    let excluded_models = layers::excluded_models_of(manifests.iter().copied());
    let mut by_field: std::collections::BTreeMap<
        (String, String),
        ros_madair_format::DateCoverage,
    > = std::collections::BTreeMap::new();
    for c in manifests.iter().flat_map(|m| m.date_coverage.iter()) {
        if excluded_nodegroups.contains(&c.nodegroup_id) || excluded_models.contains(&c.graph_id) {
            continue;
        }
        match by_field.entry((c.graph_id.clone(), c.node_id.clone())) {
            std::collections::btree_map::Entry::Vacant(v) => {
                v.insert(c.clone());
            }
            std::collections::btree_map::Entry::Occupied(mut o) => {
                let merged = o.get_mut();
                merged.values += c.values;
                merged.unindexed += c.unindexed;
                merged.approximate += c.approximate;
                merged.uncertain += c.uncertain;
                merged.open_ended += c.open_ended;
                merged.examples.extend(c.examples.iter().cloned());
                merged.examples.sort();
                merged.examples.dedup();
                merged
                    .examples
                    .truncate(ros_madair_format::DATE_COVERAGE_EXAMPLES);
            }
        }
    }
    by_field.into_values().collect()
}

/// Whether a new [`DuckReader`] turns on DuckDB's Parquet metadata cache
/// (`SET parquet_metadata_cache`); switch it per reader with
/// [`DuckReader::set_parquet_metadata_cache`].
///
/// **What it buys.** DuckDB keeps each Parquet file's footer (schema, row-group
/// offsets, min/max statistics) per reader and stops re-parsing it on every
/// query. Benchmarks on local Parquet at 10M edges show multi-hop walks roughly
/// halve.
///
/// **What it validates on** (DuckDB 1.5.6: `ParquetFileMetadataCache::IsValid` →
/// `ExternalFileCache::IsValid`, `src/storage/external_file_cache.cpp`). Each time
/// a file is opened for a query its *version tag* is compared with the cached
/// one. For a local file the tag is `(st_dev, st_ino, st_size, st_mtime in whole
/// seconds)` (`GetPosixVersionTag`, `src/common/local_file_system.cpp`); for a
/// remote file it is whatever the file system reports (httpfs: the ETag), and
/// only when neither side has a tag does it fall back to the last-modified time,
/// trusted only once it is more than 10 s old. File CONTENT is never consulted.
///
/// **The known unsafe corner.** A head rewritten under a live reader with the
/// same inode, the same size and the same mtime second has an unchanged tag, and
/// the reader then prunes on the OLD statistics — a lookup can miss rows that are
/// there (`tests/metadata_cache.rs`). An ordinary re-emit (remove the directory,
/// write new files) is seen correctly, since the files are new inodes; the unsafe
/// case needs an in-place overwrite, or a filesystem that reuses the inode
/// number, AND an equal size AND the same second. Over HTTP there is nothing here
/// that shows a head replaced under the same URL is always detected (it depends
/// on the server sending a changing ETag), so the HTTP openers leave it off too.
///
/// **Why it is nevertheless ON by default for local openers.** (1) The same corner
/// already affects a reader with this cache OFF, through DuckDB's external file
/// cache (on by default, same tag), so turning this on does not widen the
/// exposure; and it roughly halves multi-hop walks at 10M edges
/// (`bench/multihop/results/spike-1.5.6/`). (2) Both caches live in one reader's
/// DuckDB instance, so a reader opened after a rewrite is always correct.
/// **An app that re-emits a head in place must re-open its reader afterwards**;
/// re-opening is the only invalidation there is (DuckDB exposes none per file).
/// The HTTP openers switch it OFF again (`configure_httpfs`), for the reason above.
pub const DEFAULT_PARQUET_METADATA_CACHE: bool = true;

/// The most worker threads a new [`DuckReader`] uses by default: every opener sets
/// DuckDB to `min(available cores, DEFAULT_MAX_THREADS)` (see [`default_threads`]).
///
/// DuckDB's own default is one thread per core. On a 20-thread laptop CPU the
/// multi-hop benchmarks show intermittent stalls of about 400 ms at 20 threads
/// that never occur at 4, and medians about 25% better with the count capped; the
/// reader's queries are selective and gain little from more. Results never depend
/// on the thread count. [`DuckReader::set_threads`] overrides it in either
/// direction (including above this cap).
pub const DEFAULT_MAX_THREADS: usize = 8;

/// The thread count a new [`DuckReader`] starts with:
/// `min(available cores, DEFAULT_MAX_THREADS)`, at least 1.
pub fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, DEFAULT_MAX_THREADS)
}

/// Why a DuckDB read failed.
#[derive(Debug)]
pub enum DuckError {
    /// The underlying DuckDB engine errored (open, SQL, extension load).
    Duck(duckdb::Error),
    /// The query could not be compiled to DuckDB SQL (typed/schema error).
    Compile(String),
}

impl std::fmt::Display for DuckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DuckError::Duck(e) => write!(f, "duckdb: {e}"),
            DuckError::Compile(m) => write!(f, "compile: {m}"),
        }
    }
}
impl std::error::Error for DuckError {}
impl From<duckdb::Error> for DuckError {
    fn from(e: duckdb::Error) -> Self {
        DuckError::Duck(e)
    }
}
impl From<CompileError> for DuckError {
    fn from(e: CompileError) -> Self {
        DuckError::Compile(e.0)
    }
}

/// Verify a snapshot directory's signed content: recompute its `snapshot_id` from
/// the files on disk and check it against the attestation. Returns the
/// three-state [`ros_madair_format::attest::HeadTrust`] — Verified / Unsigned /
/// Failed — for a caller that wants to inspect trust explicitly. [`DuckReader::open_layers`]
/// runs the same judgement and refuses a `Failed` (tampered) layer; what else it
/// refuses is its [`TrustPolicy`] (by default `Unsigned` and unsigned local builds
/// proceed). The verify implementation lives in `ros-madair-format`
/// (shared with the emitter's signing), so a signed id and a recomputed id
/// cannot drift.
pub fn verify_snapshot(dir: &Path) -> Result<ros_madair_format::attest::HeadTrust, DuckError> {
    ros_madair_format::verify::verify_snapshot(dir).map_err(|e| DuckError::Compile(e.to_string()))
}

pub use ros_madair_format::attest::{
    HeadTrust, ManifestStatus, SignerKey, SliceSigner, SliceSource, SourceTrust, TrustPolicy,
};

/// Verify an offline slice at its ROOT directory (the one holding the slice's
/// `manifest.json` and its `layer-<i>/` sub-directories): `Slice` (signed by
/// the device that cut it), `Unsigned`, or `Failed` — never `Verified`. See
/// [`ros_madair_format::verify::verify_slice`]. [`DuckReader::open_layers`] runs
/// the same judgement when handed a slice.
pub fn verify_slice(dir: &Path) -> Result<HeadTrust, DuckError> {
    ros_madair_format::verify::verify_slice(dir).map_err(|e| DuckError::Compile(e.to_string()))
}

/// What the reader established about ONE layer when it opened it — the record
/// behind [`DuckReader::layer_trust`], so an application shows the trust of what
/// was ACTUALLY opened instead of verifying a second time (and possibly a
/// different set of bytes).
#[derive(Debug, Clone)]
pub struct LayerTrust {
    /// The layer as the caller named it: a directory path or a base URL. (A slice
    /// opened by its root is reported as one entry per `layer-<i>` directory.)
    pub source: String,
    /// `Some(slice root)` when this layer is a layer of an OFFLINE SLICE; `trust`
    /// is then the whole slice's state (`Slice` or `Unsigned`), `snapshot_id` its
    /// slice id and `signers` the device keys — never a publisher's.
    pub slice_root: Option<String>,
    /// Verified / Unsigned / Slice. (A `Failed` layer never opens, so a reader
    /// never reports one.) A layer with no readable manifest reports `Unsigned`
    /// with [`manifest`](Self::manifest) saying why nothing was checked.
    /// `Slice` is reported for slice layers only, and `Verified` never is.
    pub trust: HeadTrust,
    /// Whether the layer had a readable `manifest.json`. When it did not, NEITHER
    /// read gate (format version, integrity) was applied to it.
    pub manifest: ManifestStatus,
    /// The manifest's `snapshot_id` (`""` without a manifest). For `Verified` it
    /// is the id the signature binds; for `Unsigned` it is only the manifest's claim.
    pub snapshot_id: String,
    /// The keys whose signatures made the layer `Verified` (empty otherwise).
    pub signers: Vec<SignerKey>,
    manifest_bytes: Option<Vec<u8>>,
    attestations_bytes: Option<Vec<u8>>,
}

impl LayerTrust {
    /// The exact `manifest.json` bytes that were judged (`None` without a
    /// readable manifest) — what an offline slice carries as evidence.
    pub fn manifest_bytes(&self) -> Option<&[u8]> {
        self.manifest_bytes.as_deref()
    }

    /// The exact `attestations.json` bytes that were judged (`None` if unsigned).
    pub fn attestations_bytes(&self) -> Option<&[u8]> {
        self.attestations_bytes.as_deref()
    }

    /// The signers' advisory key ids (first 16 hex of sha256(public key)).
    pub fn signer_key_ids(&self) -> Vec<String> {
        self.signers.iter().map(|k| k.key_id()).collect()
    }

    fn of(source: String, check: &ros_madair_format::attest::HeadCheck) -> Self {
        LayerTrust {
            source,
            slice_root: None,
            trust: check.trust.clone(),
            manifest: check.manifest_status.clone(),
            snapshot_id: check.snapshot_id.clone(),
            signers: check.signers.clone(),
            manifest_bytes: check.manifest_bytes.clone(),
            attestations_bytes: check.attestations_bytes.clone(),
        }
    }
}

/// How a directory handed to [`DuckReader::open_layers`] relates to an offline slice.
enum SliceRef {
    /// It IS a slice root (its `manifest.json` is a slice manifest).
    Root,
    /// It is the layer directory `name` of the slice rooted at `root`.
    Layer {
        root: std::path::PathBuf,
        name: String,
    },
    NotASlice,
}

fn slice_ref(dir: &Path) -> Result<SliceRef, DuckError> {
    use ros_madair_format::verify::read_slice_manifest;
    let damaged = |root: &Path, e: ros_madair_format::verify::VerifyError| {
        DuckError::Compile(format!(
            "layer {}: the offline-slice manifest in {} is damaged — {e}",
            dir.display(),
            root.display()
        ))
    };
    if read_slice_manifest(dir)
        .map_err(|e| damaged(dir, e))?
        .is_some()
    {
        return Ok(SliceRef::Root);
    }
    // A slice's `layer-<i>` directory has no manifest of its own: the slice
    // manifest that covers it is its parent's.
    let full = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let (Some(parent), Some(name)) = (full.parent(), full.file_name().and_then(|n| n.to_str()))
    else {
        return Ok(SliceRef::NotASlice);
    };
    let own_manifest = dir.join("manifest.json").exists();
    match read_slice_manifest(parent) {
        Ok(Some((m, _))) if m.layers.iter().any(|l| l.dir == name) => Ok(SliceRef::Layer {
            root: parent.to_path_buf(),
            name: name.to_string(),
        }),
        // Inside a slice root, but not one of its layers. With a manifest of its
        // own it is judged as a head on its own merits; without one it would open
        // ungated from inside a slice that says nothing about it — refuse.
        Ok(Some(_)) if !own_manifest => Err(DuckError::Compile(format!(
            "layer {}: this directory is inside the offline slice at {} but that slice's \
             manifest does not list it",
            dir.display(),
            parent.display()
        ))),
        Err(e) if !own_manifest => Err(damaged(parent, e)),
        _ => Ok(SliceRef::NotASlice),
    }
}

/// Both read gates for an offline slice, judged as a whole at its root: the exact
/// FORMAT_VERSION rule on the slice manifest, then `verify_slice` under the policy.
fn gate_slice(
    root: &Path,
    policy: &TrustPolicy,
) -> Result<ros_madair_format::verify::SliceCheck, DuckError> {
    let label = root.display().to_string();
    let check = ros_madair_format::verify::check_slice(root)
        .map_err(|e| DuckError::Compile(format!("slice {label}: {e}")))?;
    check_format_version(&label, check.manifest.format_version)?;
    policy
        .admit(&ManifestStatus::Present, &check.trust, &[])
        .map_err(|why| DuckError::Compile(format!("slice {label}: {why}")))?;
    Ok(check)
}

/// Both read gates for one judged head, in order: the format version (when there
/// is a manifest to read it from), then the caller's [`TrustPolicy`] over the
/// trust state. Shared by the local and the HTTP openers.
fn gate_head(
    label: &str,
    check: &ros_madair_format::attest::HeadCheck,
    policy: &TrustPolicy,
) -> Result<(), DuckError> {
    if let Some(m) = &check.manifest {
        check_format_version(label, m.format_version)?;
    }
    check
        .admit(policy)
        .map_err(|why| DuckError::Compile(format!("layer {label}: {why}")))
}

/// A DuckDB connection with a `tiles` view over one model's Parquet, and
/// optionally a `concepts` view over the DFS-ordered concept catalog.
pub struct DuckReader {
    conn: Connection,
    has_catalog: bool,
    /// Whether a `concept_labels` view is registered (a layer's
    /// `concept_labels.parquet`): collection membership, every label in every
    /// language, scope notes. See [`has_concept_labels`](Self::has_concept_labels).
    has_concept_labels: bool,
    /// Per layer of the stack, its `terms_vectors.parquet` if it has one (local
    /// layers only). Read on demand by [`term_vectors`](Self::term_vectors).
    term_vector_files: Vec<Option<String>>,
    /// Per layer of the stack, its `memory_facts.parquet` when its manifest
    /// lists one (local layers only). Read on demand by
    /// [`layer_facts`](Self::layer_facts).
    fact_files: Vec<Option<facts::LayerFactFiles>>,
    /// The remembered layers that do not declare the stack's tier
    /// ([`tier_gaps`](Self::tier_gaps)); filled by the layered openers.
    tier_gaps: Vec<layers::TierGap>,
    /// Whether an `edges` view is registered (sibling `edges_*.parquet` next to
    /// the tiles glob) — drives `Expr::OnLink` path predicates. Absent for a head
    /// with no links; an OnLink then errors rather than mis-compiling.
    has_edges: bool,
    /// Whether a `concept_index` view is registered (sibling `concepts_*.parquet`) —
    /// drives `Expr::Concept` (node-scoped membership semijoin + DFS-catalog range join).
    /// Absent for a head with no concept fields; a Concept then errors rather than
    /// mis-compiling.
    has_concept_index: bool,
    /// Whether an `ordered_index` view is registered (sibling `ordered_*.parquet`) —
    /// drives `Expr::Range`. Absent for a head with no date/number fields; a Range
    /// then errors.
    has_ordered: bool,
    /// Whether a `grid` view is registered (sibling `grid_*.parquet`) — drives
    /// `Expr::GridBox` (the cell-sorted spatial prune). Absent for a head with no geo
    /// resources; a GridBox then errors rather than mis-compiling.
    has_grid: bool,
    /// Whether a `resources` view is registered (sibling `resources_*.parquet`, the
    /// per-resource entry table). Drives [`render_summaries`](Self::render_summaries)
    /// and the tile locator in [`resource_tiles`](Self::resource_tiles). Always carried
    /// by a head with resources (one row per resource, with `cluster_key`).
    has_resources: bool,
    /// Whether the `spatial` extension actually loaded (ST_Intersects available).
    /// Drives the `Expr::Bbox` fine step: present -> exact ST_Intersects; absent
    /// (mobile - no android spatial binary) -> coarse-only bbox-overlap. See the
    /// README "Platform limitation: the exact spatial fine step is DESKTOP-ONLY".
    spatial: bool,
    /// The tier's field cut, from the top layer's `manifest.tier.exclude_nodegroups`
    /// (L1 audited deny). A query predicate whose path resolves into one of these is
    /// REFUSED at compile time with a typed "denied — out of scope" error instead of a
    /// silent-empty scan. Empty for a single-head/untiered reader (no manifest read).
    excluded_nodegroups: std::collections::HashSet<String>,
    /// Every layer's relationship summary (`summary.parquet`), loaded at open — what
    /// [`relationships`](Self::relationships), [`can_reach`](Self::can_reach),
    /// [`fan_out`](Self::fan_out) / [`fan_in`](Self::fan_in) and
    /// [`fields_for`](Self::fields_for) answer from, with no edge reads. A layer
    /// without the file makes those answers "unknown", never "none".
    summary: summary::LayerSummaries,
    /// The native text index across the layers (the `text_index` view, which
    /// layers lack one, the BM25 statistics) — see the `text` module.
    text: text::TextState,
    /// One entry per layer, in stack order, for the GATED openers
    /// ([`open_layers`](Self::open_layers) and the HTTP openers); empty for the
    /// glob openers, which check nothing. See [`layer_trust`](Self::layer_trust).
    layer_trust: Vec<LayerTrust>,
    /// How each layer composes with those below it, in stack order (one entry
    /// per layer; empty for the glob openers, which read no manifest).
    layer_compose: Vec<ros_madair_format::LayerCompose>,
    /// See [`date_coverage`](Self::date_coverage).
    date_coverage: Vec<ros_madair_format::DateCoverage>,
    /// Per layer, what decides whether an unfiltered facet takes its base set
    /// from the entry table — see
    /// [`entry_table_is_universe`](Self::entry_table_is_universe). Empty for the
    /// glob openers (no manifest read: never).
    entry_universe: facet::EntryUniverse,
    /// Whether the stack's link cut has anything to cut (`layers`, "Links into
    /// an excluded model"): some layer holds records of a model a tier of the
    /// stack excludes. Never for a single head or a glob-opened reader.
    link_cut: bool,
}

/// Where DuckDB's spatial extension comes from. `json` is statically bundled
/// (cargo feature) so it needs no source; `parquet` reading is core. Spatial is
/// the one extension that cannot be cargo-bundled.
pub enum SpatialSource<'a> {
    /// Best-effort network `INSTALL spatial` (dev / online).
    Auto,
    /// **Offline**: load `spatial.duckdb_extension` from a local
    /// `extension_directory` (`<dir>/<version>/<platform>/spatial.duckdb_extension`)
    /// with autoinstall disabled — no network. This is the on-device / mobile
    /// path: the app ships the platform's spatial binary and points here.
    OfflineDir(&'a Path),
    /// Skip spatial — no ST_Intersects. A *bare* `Bbox` then compiles to the
    /// coarse bbox-overlap SUPERSET (recall-tolerant, the mobile path); a
    /// *negated* `Bbox` is refused at compile time, since you cannot soundly
    /// complement a superset (see `first_coarse_path` / the `Not` arm).
    None,
}

impl DuckReader {
    /// Open a reader over a Parquet path/glob (a single `tiles_<slug>.parquet`,
    /// or a Hive-partitioned glob), installing spatial over the network if
    /// needed. For offline/on-device use [`open_offline`](Self::open_offline).
    ///
    /// **No gate.** This takes a bare file glob and reads no manifest, so it
    /// applies NEITHER the FORMAT_VERSION check NOR any integrity/signature check
    /// (the same holds for [`open_with`](Self::open_with) and
    /// [`open_offline`](Self::open_offline)). It is for fixtures and single-file
    /// use; open a real head with [`open_layers`](Self::open_layers), which gates
    /// both.
    /// No tier exclusions are applied either, and [`layer_trust`](Self::layer_trust)
    /// is empty.
    pub fn open(parquet_glob: &str) -> Result<Self, DuckError> {
        Self::open_with(parquet_glob, SpatialSource::Auto)
    }

    /// Open for **offline** use: json is bundled (compiled in), and spatial loads
    /// from `extension_dir` with no network. Parquet reading is core. This is the
    /// deployment path for a bundled app. Like [`open`](Self::open), it reads no
    /// manifest: no FORMAT_VERSION gate, no integrity check.
    pub fn open_offline(parquet_glob: &str, extension_dir: &Path) -> Result<Self, DuckError> {
        Self::open_with(parquet_glob, SpatialSource::OfflineDir(extension_dir))
    }

    /// Open with an explicit spatial source. Like [`open`](Self::open), it reads
    /// no manifest: no FORMAT_VERSION gate, no integrity check — fixtures and
    /// single-file use.
    pub fn open_with(parquet_glob: &str, spatial: SpatialSource) -> Result<Self, DuckError> {
        let conn = new_connection()?;
        // json_extract* are available with NO INSTALL — the `json` cargo feature
        // statically links the JSON extension into libduckdb. parquet is core.
        configure_spatial(&conn, &spatial);
        // configure_spatial is best-effort (Auto needs network; OfflineDir needs a
        // platform binary; None never loads), so DETECT whether it took rather than
        // trust the source: probe for the ST_Intersects function. This is the switch
        // between the exact and coarse-only Bbox paths.
        let spatial: bool = conn
            .query_row(
                "SELECT count(*) > 0 FROM duckdb_functions() \
                 WHERE lower(function_name) = 'st_intersects'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);
        conn.execute_batch(&format!(
            "CREATE VIEW tiles AS SELECT * FROM read_parquet('{}');",
            sql_lit(parquet_glob)
        ))?;
        // Edge table (Expr::OnLink): the sibling edges_*.parquet next to the tiles
        // glob. Best-effort — a tiles-only snapshot (a pre-edge-slice artifact, a
        // hand-built fixture, a partial/governed export) still OPENS; only an
        // OnLink query then errors, with a typed message. This keeps "openable"
        // independent of "has edges" and fails late (on use), not early (at open).
        let edge_glob = parquet_glob.replace("tiles_", "edges_");
        let has_edges = edge_glob != parquet_glob
            && conn
                .execute_batch(&format!(
                    "CREATE VIEW edges AS SELECT * FROM read_parquet('{}');",
                    sql_lit(&edge_glob)
                ))
                .is_ok();
        // Reverse edge index (the sibling redges_*.parquet, the SAME edge rows sorted
        // target-first): registered as `edges_rev` so a TARGET-anchored probe — an
        // untyped reverse lookup or a shared-neighbour self-join — can zone-map prune
        // on target_resource instead of scanning the src-sorted `edges`. Best-effort,
        // like the others: a pre-reverse-index snapshot still OPENS without it. Named
        // `redges_` on disk so this glob cannot also match the forward `edges_*`.
        let edge_rev_glob = parquet_glob.replace("tiles_", "redges_");
        let has_edges_rev = edge_rev_glob != parquet_glob
            && conn
                .execute_batch(&format!(
                    "CREATE VIEW edges_rev AS SELECT * FROM read_parquet('{}');",
                    sql_lit(&edge_rev_glob)
                ))
                .is_ok();
        let _ = has_edges_rev; // wired into the compiler's direction choice in a follow-on
                               // Melted concept / ordered axis stores (the siblings concepts_*.parquet /
                               // ordered_*.parquet next to the tiles glob), same best-effort registration as
                               // edges: a head with no concept/date/number fields still OPENS; only a
                               // Concept/Range query then errors typed. concept_index is the node/value-sorted
                               // membership store (distinct from
                               // the DFS-interval `concepts` catalog view registered by with_catalog).
        let concept_glob = parquet_glob.replace("tiles_", "concepts_");
        let has_concept_index = concept_glob != parquet_glob
            && conn
                .execute_batch(&format!(
                    "CREATE VIEW concept_index AS SELECT * FROM read_parquet('{}');",
                    sql_lit(&concept_glob)
                ))
                .is_ok();
        let ordered_glob = parquet_glob.replace("tiles_", "ordered_");
        let has_ordered = ordered_glob != parquet_glob
            && conn
                .execute_batch(&format!(
                    "CREATE VIEW ordered_index AS SELECT * FROM read_parquet('{}');",
                    sql_lit(&ordered_glob)
                ))
                .is_ok();
        // Grid-cell spatial edge (Expr::GridBox): the sibling grid_*.parquet,
        // (cell, resource_id, descriptor, geo_descriptor, render_summary) sorted by cell.
        // Best-effort like the others — a head with no geo resources still OPENS; a
        // GridBox then errors typed.
        let grid_glob = parquet_glob.replace("tiles_", "grid_");
        let has_grid = grid_glob != parquet_glob
            && conn
                .execute_batch(&format!(
                    "CREATE VIEW grid AS SELECT * FROM read_parquet('{}');",
                    sql_lit(&grid_glob)
                ))
                .is_ok();
        // Entry table (resources_*.parquet): one row per resource (slug/model/name
        // spine + render_summary), for render/list/backlink reads. Best-effort.
        let resources_glob = parquet_glob.replace("tiles_", "resources_");
        let has_resources = resources_glob != parquet_glob
            && conn
                .execute_batch(&format!(
                    "CREATE VIEW resources AS SELECT * FROM read_parquet('{}');",
                    sql_lit(&resources_glob)
                ))
                .is_ok();
        // Relationship summary: `summary.parquet` in the head dir the tiles glob
        // names. It describes the WHOLE head (every model), even when the glob picks
        // one model's tiles. Absent (a pre-v7 head, a hand-built fixture) = unknown.
        let summary =
            summary::LayerSummaries::load(&conn, &[summary::beside_tiles_glob(parquet_glob)])?;
        let text = text::TextState::register(
            &conn,
            &[text::LayerText::beside_glob(&conn, parquet_glob)],
            &std::collections::HashSet::new(),
        )?;
        Ok(Self {
            conn,
            has_catalog: false,
            // Registered with the catalogue it sits beside (`with_catalog`).
            has_concept_labels: false,
            term_vector_files: Vec::new(),
            fact_files: Vec::new(),
            tier_gaps: Vec::new(),
            has_edges,
            has_concept_index,
            has_ordered,
            has_grid,
            has_resources,
            spatial,
            // Single-head reader: no manifest, so no tier (L1 is a layered/signed-head
            // feature). An untiered reader never refuses on scope.
            excluded_nodegroups: std::collections::HashSet::new(),
            summary,
            text,
            layer_trust: Vec::new(),
            layer_compose: Vec::new(),
            date_coverage: Vec::new(),
            entry_universe: facet::EntryUniverse::default(),
            link_cut: false,
        })
    }

    /// Open a reader over a REMOTE snapshot served from a Range-honouring host
    /// (R2 / S3 / any CDN), driven by its `manifest.json`. This is the "serve the
    /// whole corpus from the CDN, pull only a slice" path: `httpfs` range-reads, and
    /// the manifest's artifact list is enumerated into explicit `read_parquet([...])`
    /// file lists — necessary because httpfs CANNOT expand a glob over plain HTTP
    /// (R2 has no directory listing), so the Hive-partitioned
    /// `tiles_<g>/…/data_0.parquet` partitions are named explicitly
    /// (`hive_partitioning=true` recovers the `nodegroup_id` column). Every model in
    /// the snapshot unions into one set of views (resource/node ids are globally
    /// unique), so a cross-model hop resolves.
    ///
    /// # What is checked before anything is read
    ///
    /// `manifest.json` and `attestations.json` are fetched WHOLE, once each
    /// (through duckdb's httpfs — no extra HTTP client), and judged by
    /// [`judge_remote_head`]: the manifest must parse as a real `Manifest`, match
    /// this reader's FORMAT_VERSION exactly, be self-consistent (its `snapshot_id`
    /// re-derives from its own content) and — if there is an `attestations.json` —
    /// carry a valid signature over that id. The default [`TrustPolicy`] is the
    /// same as [`open_layers`](Self::open_layers)': a `Failed` head is refused, an
    /// `Unsigned` one (no `attestations.json`, HTTP 404) opens; use
    /// [`open_http_with_policy`](Self::open_http_with_policy) to require a pinned
    /// signer. Only the artifacts THAT manifest lists are read, and its access-tier
    /// exclusions are enforced exactly as locally (a query into an excluded field
    /// is refused, not answered empty). The result is in
    /// [`layer_trust`](Self::layer_trust).
    ///
    /// # What this does NOT prove
    ///
    /// Under range reads the bytes of a data file are not compared with the
    /// manifest's hash. So this defends against a wrong, stale, unsigned or
    /// re-signed head and against dropped tier exclusions; it does NOT defend
    /// against a host serving altered data files beside a valid manifest. What is
    /// verified here is a signed MANIFEST, not the data — word any UI accordingly.
    /// Only an HTTP 404 for `attestations.json` reads as "unsigned". Any other
    /// failure to fetch it (403, 5xx, unreachable) is an error: a host must not be
    /// able to hide a signature by answering 403.
    pub fn open_http(base_url: &str) -> Result<Self, DuckError> {
        Self::open_http_with_policy(base_url, &TrustPolicy::default())
    }

    /// [`open_http`](Self::open_http) under an explicit [`TrustPolicy`]
    /// (`allow_missing_manifest` has no effect here: a remote head is never opened
    /// without a parseable manifest).
    pub fn open_http_with_policy(base_url: &str, policy: &TrustPolicy) -> Result<Self, DuckError> {
        let (conn, spatial) = http_connection()?;
        let head = fetch_remote_head(&conn, base_url, policy)?;
        Self::from_remote_head(conn, spatial, &head)
    }

    /// Build the single-snapshot reader over an ALREADY judged remote head.
    fn from_remote_head(
        conn: Connection,
        spatial: bool,
        head: &RemoteHead,
    ) -> Result<Self, DuckError> {
        let s = layer_stores(&head.base, &head.manifest);
        if !create_url_view(&conn, "tiles", &s.tiles, true)? {
            return Err(DuckError::Compile(format!(
                "open_http: manifest at {}/manifest.json listed no tiles_* artifacts",
                head.base
            )));
        }
        let has_edges = create_url_view(&conn, "edges", &s.edges, false)?;
        let _ = create_url_view(&conn, "edges_rev", &s.redges, false)?;
        let has_concept_index = create_url_view(&conn, "concept_index", &s.concepts, false)?;
        let has_ordered = create_url_view(&conn, "ordered_index", &s.ordered, false)?;
        let has_grid = create_url_view(&conn, "grid", &s.grid, false)?;
        let has_resources = create_url_view(&conn, "resources", &s.resources, false)?;
        let has_catalog = create_url_view(&conn, "concepts", &s.catalog, false)?;
        // The vocabulary detail, only if the judged manifest lists it.
        let has_concept_labels = register_concept_labels(&conn, std::slice::from_ref(&s.labels))?;
        // Relationship summary: ONE small file, fetched here at open (httpfs reads
        // its footer and its single row group), so existence / count / planning
        // questions cost no further requests. Only if the manifest lists it.
        let excluded_nodegroups = tier_exclusions([&head.manifest]);
        let date_coverage = merged_date_coverage([&head.manifest], &excluded_nodegroups);
        layers::register_tier(
            &conn,
            &layers::excluded_models_of([&head.manifest]),
            &excluded_nodegroups,
        )?;
        let summary = summary::LayerSummaries::load(&conn, std::slice::from_ref(&s.summary))?;
        let text = text::TextState::register(
            &conn,
            &[text::LayerText::remote(&head.base, &head.manifest)],
            &excluded_nodegroups,
        )?;

        Ok(Self {
            conn,
            has_catalog,
            has_concept_labels,
            term_vector_files: Vec::new(),
            fact_files: Vec::new(),
            tier_gaps: Vec::new(),
            has_edges,
            has_concept_index,
            has_ordered,
            has_grid,
            has_resources,
            spatial,
            // The remote tier's field cut, from the judged manifest (L1).
            excluded_nodegroups,
            summary,
            text,
            layer_trust: vec![head.trust.clone()],
            layer_compose: vec![head.manifest.compose_decl()],
            date_coverage,
            entry_universe: facet::EntryUniverse::of(vec![facet::EntryLayerSource {
                entry_table: (!s.resources.is_empty()).then(|| url_src(&s.resources, false)),
                ..facet::EntryLayerSource::head(Some(&head.manifest))
            }]),
            // A single head holds no record of a model its own tier excludes.
            link_cut: false,
        })
    }

    /// Open a reader over SEVERAL remote layer snapshots (base-first), composed with
    /// overlay precedence — the HTTP analogue of [`open_layers`](Self::open_layers),
    /// reusing the exact same `shadow_set_union`/`ranked_union` composition, only with
    /// URL-list sources instead of local globs. Used to resolve an offline slice's
    /// closure over EXACTLY the chosen alizarin layers: a hop crosses layers (the
    /// composed views union them), so a seed building in the base layer reaches a
    /// keyholder in an overlay. Each layer's RAW rows are excised separately (re-open
    /// with [`open_http`](Self::open_http)), so the exported slice re-composes
    /// dynamically offline rather than being flattened.
    ///
    /// Every layer passes the checks described on [`open_http`](Self::open_http)
    /// before anything is read (manifest + attestations fetched once each, exact
    /// FORMAT_VERSION, self-consistent manifest, signature, default policy: refuse
    /// `Failed`, allow `Unsigned`), and the tier exclusions are the UNION over the
    /// layers, as in `open_layers`. The same limit applies: under range reads the
    /// bytes of a data file are not compared with the manifest's hash, so this
    /// defends against a wrong, stale, unsigned or re-signed head and against
    /// dropped tier exclusions, not against a host serving altered data files
    /// beside a valid manifest.
    pub fn open_http_layers(base_urls: &[&str]) -> Result<Self, DuckError> {
        Self::open_http_layers_with_policy(base_urls, &TrustPolicy::default())
    }

    /// [`open_http_layers`](Self::open_http_layers) under an explicit [`TrustPolicy`],
    /// applied to every layer.
    pub fn open_http_layers_with_policy(
        base_urls: &[&str],
        policy: &TrustPolicy,
    ) -> Result<Self, DuckError> {
        if base_urls.is_empty() {
            return Err(DuckError::Compile("open_http_layers: no layers".into()));
        }
        let (conn, spatial) = http_connection()?;
        let heads = base_urls
            .iter()
            .map(|base| fetch_remote_head(&conn, base, policy))
            .collect::<Result<Vec<_>, _>>()?;
        layers::admit_tier_gaps(
            policy,
            &layers::tier_gaps(
                &heads
                    .iter()
                    .map(|h| (h.trust.source.clone(), Some(&h.manifest)))
                    .collect::<Vec<_>>(),
            ),
        )?;
        Self::from_remote_heads(conn, spatial, &heads)
    }

    /// Build the composed reader over ALREADY judged remote heads (base-first).
    fn from_remote_heads(
        conn: Connection,
        spatial: bool,
        heads: &[RemoteHead],
    ) -> Result<Self, DuckError> {
        // Per store, the (rank, source-expr) of each layer that carries it.
        let (mut tiles, mut edges, mut redges) = (Vec::new(), Vec::new(), Vec::new());
        let (mut concepts, mut ordered, mut grid) = (Vec::new(), Vec::new(), Vec::new());
        let (mut resources, mut catalog) = (Vec::new(), Vec::new());
        // Per layer (ALL of them, in order), its summary file — `None` = unknown.
        let mut summaries: Vec<Option<String>> = Vec::new();
        // Per layer (ALL of them, in order), its labels file(s) — empty = none.
        let mut labels: Vec<Vec<String>> = Vec::new();
        // The models the stack's tiers exclude, and from every layer's entry
        // rows as held the link cut's targets and whether any record is filed
        // under both an excluded model and one the caller reads (`layers`, "A
        // record filed under two models"; `None` = no source below changes). A
        // remote layer is a head: its files are one per model.
        let excluded_nodegroups = tier_exclusions(heads.iter().map(|h| &h.manifest));
        layers::register_tier(
            &conn,
            &layers::excluded_models_of(heads.iter().map(|h| &h.manifest)),
            &excluded_nodegroups,
        )?;
        let entries_as_held: Vec<(usize, String)> = heads
            .iter()
            .enumerate()
            .filter_map(|(i, head)| {
                let s = layer_stores(&head.base, &head.manifest);
                (!s.resources.is_empty()).then(|| (i, url_src(&s.resources, false)))
            })
            .collect();
        let filing = layers::register_split(&conn, &entries_as_held)?;
        let src = |rank: usize, urls: &[String], prefix: &str, hive: bool| -> String {
            let key = if prefix.contains("edges_") {
                "src_resource"
            } else {
                "resource_id"
            };
            filing
                .as_ref()
                .and_then(|cut| {
                    cut.source(&conn, rank, urls, prefix, key, &|u: &[String]| {
                        url_src(u, hive)
                    })
                })
                .unwrap_or_else(|| url_src(urls, hive))
        };
        for (i, head) in heads.iter().enumerate() {
            let s = layer_stores(&head.base, &head.manifest);
            summaries.push(s.summary.clone());
            labels.push(s.labels.clone());
            if !s.tiles.is_empty() {
                tiles.push((i, src(i, &s.tiles, "tiles_", true)));
            }
            if !s.edges.is_empty() {
                edges.push((i, src(i, &s.edges, "edges_", false)));
            }
            if !s.redges.is_empty() {
                redges.push((i, src(i, &s.redges, "redges_", false)));
            }
            if !s.concepts.is_empty() {
                concepts.push((i, src(i, &s.concepts, "concepts_", false)));
            }
            if !s.ordered.is_empty() {
                ordered.push((i, src(i, &s.ordered, "ordered_", false)));
            }
            if !s.grid.is_empty() {
                grid.push((i, src(i, &s.grid, "grid_", false)));
            }
            if !s.resources.is_empty() {
                resources.push((i, src(i, &s.resources, "resources_", false)));
            }
            if !s.catalog.is_empty() {
                catalog.push((i, url_src(&s.catalog, false)));
            }
        }
        if tiles.is_empty() {
            return Err(DuckError::Compile(
                "open_http_layers: no tiles_* in any layer".into(),
            ));
        }
        // The stack: each layer's declared mode (`manifest.compose`) over its tiles.
        let stack = layer_stack(
            &heads
                .iter()
                .map(|h| h.manifest.compose_decl())
                .collect::<Vec<_>>(),
            &tiles,
        );
        for statement in stack.prepare_sql() {
            conn.execute_batch(&statement)?;
        }
        conn.execute_batch(&format!("CREATE VIEW tiles AS {};", stack.tiles_select()))?;
        // Projections are `*` (not explicit column lists): the composition only needs
        // the KEY columns to exist, and `*` + `UNION ALL BY NAME` tolerates schema
        // differences between layers, filling absent columns with NULL rather than
        // binding-erroring. (The composed reader is used to resolve the closure —
        // tiles+edges — so a looser projection on the other stores costs nothing.)
        let has_edges = !edges.is_empty();
        if has_edges {
            conn.execute_batch(&format!(
                "CREATE VIEW edges AS {};",
                stack.derived_select(&edges, EDGE_KEYS, "*")
            ))?;
        }
        if !redges.is_empty() {
            conn.execute_batch(&format!(
                "CREATE VIEW edges_rev AS {};",
                stack.derived_select(&redges, EDGE_KEYS, "*")
            ))?;
        }
        let has_catalog = !catalog.is_empty();
        if has_catalog {
            register_layered_concepts(&conn, &catalog)?;
        }
        let has_concept_labels = register_concept_labels(&conn, &labels)?;
        let has_concept_index = !concepts.is_empty();
        if has_concept_index {
            conn.execute_batch(&format!(
                "CREATE VIEW concept_index AS {};",
                stack.derived_select(&concepts, MELT_KEYS, "*")
            ))?;
        }
        let has_ordered = !ordered.is_empty();
        if has_ordered {
            conn.execute_batch(&format!(
                "CREATE VIEW ordered_index AS {};",
                stack.derived_select(&ordered, MELT_KEYS, "*")
            ))?;
        }
        let has_grid = !grid.is_empty();
        if has_grid {
            conn.execute_batch(&format!(
                "CREATE VIEW grid AS {};",
                shadow_set_union(&grid, &["resource_id"], "*")
            ))?;
        }
        let has_resources = !resources.is_empty();
        if has_resources {
            conn.execute_batch(&format!(
                "CREATE VIEW resources AS {};",
                shadow_set_union(&resources, &["resource_id"], "*")
            ))?;
        }

        layers::register_layers(&conn, &tiles, &resources)?;
        let link_cut = layers::register_link_cut(&conn)?;
        let summary = summary::LayerSummaries::load(&conn, &summaries)?;
        let text = text::TextState::register(
            &conn,
            &heads
                .iter()
                .enumerate()
                .map(|(i, h)| {
                    let layer = text::LayerText::remote(&h.base, &h.manifest);
                    match &filing {
                        Some(_) => layer.shadowing_by(
                            tiles.iter().find(|(r, _)| *r == i).map(|(_, s)| s.clone()),
                            resources
                                .iter()
                                .find(|(r, _)| *r == i)
                                .map(|(_, s)| s.clone()),
                        ),
                        None => layer,
                    }
                })
                .collect::<Vec<_>>(),
            &excluded_nodegroups,
        )?;
        if let Some(cut) = &filing {
            cut.cut_text(&conn)?;
        }
        Ok(Self {
            conn,
            has_catalog,
            has_concept_labels,
            term_vector_files: Vec::new(),
            fact_files: Vec::new(),
            tier_gaps: layers::tier_gaps(
                &heads
                    .iter()
                    .map(|h| (h.trust.source.clone(), Some(&h.manifest)))
                    .collect::<Vec<_>>(),
            ),
            has_edges,
            has_concept_index,
            has_ordered,
            has_grid,
            has_resources,
            spatial,
            // The union of the remote tiers' field cuts, from the judged manifests.
            date_coverage: merged_date_coverage(
                heads.iter().map(|h| &h.manifest),
                &excluded_nodegroups,
            ),
            excluded_nodegroups,
            summary,
            text,
            layer_trust: heads.iter().map(|h| h.trust.clone()).collect(),
            entry_universe: facet::EntryUniverse::of(
                heads
                    .iter()
                    .enumerate()
                    .map(|(i, h)| facet::EntryLayerSource {
                        // As held: the manifest counts those rows.
                        entry_table: entries_as_held
                            .iter()
                            .find(|(rank, _)| *rank == i)
                            .map(|(_, src)| src.clone()),
                        ..facet::EntryLayerSource::head(Some(&h.manifest))
                    })
                    .collect(),
            ),
            layer_compose: heads.iter().map(|h| h.manifest.compose_decl()).collect(),
            link_cut,
        })
    }

    /// Build the local directory of a SLICE of this (typically remote) snapshot,
    /// named so [`open`](Self::open) re-reads it OFFLINE (`tiles_<stem>.parquet`,
    /// `edges_<stem>.parquet`, …). Two grades of membership:
    ///
    /// - **`closure`** (the seed + queryable hops) is **full grade**: tiles, concepts,
    ///   ordered, grid, resources — hydratable and queryable offline.
    /// - **`ref_only`** (e.g. the 2-hop targets) is **reference grade**: only the
    ///   `resources`/`grid` entry rows (id, descriptor, render_summary, geo point) and
    ///   the `edges` that connect to them — so offline you can *name, link and locate*
    ///   a reference, but not open or query it. NOT its tiles/concepts/ordered.
    ///
    /// Edge rows are kept only when BOTH endpoints are present (in `closure ∪ ref_only`),
    /// so the slice has no edges dangling to resources it does not carry. `geo_bbox`
    /// (`[min_lng, min_lat, max_lng, max_lat]`), when given, additionally prunes the
    /// tile read on the `geo_*` zone-map — non-geo tiles (NULL geo, e.g. a keyholder)
    /// are always kept — so excising the spatial seed touches a few row groups, not the
    /// whole backdrop. Returns the written file paths. (The derived-provenance manifest
    /// is layered on by [`export_offline`].)
    ///
    /// The slice also gets its own `summary.parquet`, RECOMPUTED from the slice's edge
    /// and resource files (never the source head's summary copied) — provided this
    /// reader has a summary for every layer to take the ontology annotations from;
    /// otherwise none is written and the slice's summary reads as "unknown".
    pub fn excise(
        &self,
        closure: &[String],
        ref_only: &[String],
        geo_bbox: Option<[f64; 4]>,
        out_dir: &Path,
        stem: &str,
    ) -> Result<Vec<std::path::PathBuf>, DuckError> {
        std::fs::create_dir_all(out_dir)
            .map_err(|e| DuckError::Compile(format!("excise: mkdir {}: {e}", out_dir.display())))?;
        // _closure = full grade; _all = closure ∪ ref_only = everything the slice names.
        self.conn.execute_batch(
            "CREATE OR REPLACE TEMP TABLE _closure(id VARCHAR); \
             CREATE OR REPLACE TEMP TABLE _all(id VARCHAR);",
        )?;
        {
            let mut app = self.conn.appender("_closure")?;
            for id in closure {
                app.append_row([id.as_str()])?;
            }
            app.flush()?;
        }
        {
            let mut app = self.conn.appender("_all")?;
            for id in closure.iter().chain(ref_only.iter()) {
                app.append_row([id.as_str()])?;
            }
            app.flush()?;
        }
        let in_closure = "resource_id IN (SELECT id FROM _closure)";
        let in_all = "resource_id IN (SELECT id FROM _all)";
        let geo = match geo_bbox {
            Some([minx, miny, maxx, maxy]) => format!(
                " AND (geo_min_lng IS NULL OR NOT(geo_max_lng < {minx} OR geo_min_lng > {maxx} \
                 OR geo_max_lat < {miny} OR geo_min_lat > {maxy}))"
            ),
            None => String::new(),
        };
        // Edges: both endpoints present (no dangling references out of the slice).
        let edge_filter = "src_resource IN (SELECT id FROM _all) \
                           AND target_resource IN (SELECT id FROM _all)";
        // (view, output basename, row filter). Full-grade stores filter on _closure;
        // the entry/edge stores filter on _all so a reference is named, linkable, located.
        let plan: [(&str, String, String); 7] = [
            (
                "tiles",
                format!("tiles_{stem}.parquet"),
                format!("{in_closure}{geo}"),
            ),
            (
                "edges",
                format!("edges_{stem}.parquet"),
                edge_filter.to_string(),
            ),
            (
                "edges_rev",
                format!("redges_{stem}.parquet"),
                edge_filter.to_string(),
            ),
            (
                "concept_index",
                format!("concepts_{stem}.parquet"),
                in_closure.to_string(),
            ),
            (
                "ordered_index",
                format!("ordered_{stem}.parquet"),
                in_closure.to_string(),
            ),
            ("grid", format!("grid_{stem}.parquet"), in_all.to_string()),
            (
                "resources",
                format!("resources_{stem}.parquet"),
                in_all.to_string(),
            ),
        ];
        let mut written = Vec::new();
        for (view, fname, filter) in plan {
            if !view_exists(&self.conn, view)? {
                continue;
            }
            let path = out_dir.join(&fname);
            self.conn.execute_batch(&format!(
                "COPY (SELECT * FROM {view} WHERE {filter}) TO '{}' (FORMAT PARQUET);",
                sql_lit(&path.display().to_string())
            ))?;
            written.push(path);
        }
        // The text index for the slice's resources (if this reader has one), so the
        // slice stays searchable offline — its statistics recomputed for the slice.
        written.extend(self.excise_text(out_dir, stem)?);
        // The slice's OWN relationship summary, recomputed from the edge and resource
        // files just written (it must describe the slice, not the head it was carved
        // from: a slice keeps a fraction of the edges, and a target outside it is no
        // longer "in this layer"). The counts come from those files; the ontology
        // annotations, which the slice's files do not carry, come from this reader's
        // loaded summary. So it is written only when this reader HAS a summary for
        // every layer — otherwise the slice gets none and reads as "unknown", which
        // is the truth, rather than a summary with invented (empty) annotations.
        if self.summary.complete() {
            let slice_src = |fname: String| -> Option<String> {
                let path = out_dir.join(fname);
                written
                    .contains(&path)
                    .then(|| format!("read_parquet('{}')", sql_lit(&path.display().to_string())))
            };
            let edges_src = slice_src(format!("edges_{stem}.parquet"));
            let resources_src = slice_src(format!("resources_{stem}.parquet"));
            let path = out_dir.join(ros_madair_format::SUMMARY_FILE);
            self.conn.execute_batch(&format!(
                "COPY ({}) TO '{}' (FORMAT PARQUET);",
                summary::recompute_sql(edges_src.as_deref(), resources_src.as_deref()),
                sql_lit(&path.display().to_string())
            ))?;
            written.push(path);
        }
        Ok(written)
    }

    // -----------------------------------------------------------------------
    // The relationship summary (`summary.parquet`, FORMAT_VERSION 7). Everything
    // below answers from the rows loaded at open: NO edge file is read.
    //
    // Layered readers: rows are the per-layer summaries concatenated, each tagged
    // with its layer index. Counts add across layers and are UPPER BOUNDS once an
    // overlay overrides a field group of a lower layer's resource (the lower
    // layer's row still counts the shadowed edges). If any layer has no summary,
    // every call says so (`SummaryAnswer::Unknown` / `Reach::Unknown`) instead of
    // answering "none". See the `summary` module docs for the full rules.
    // -----------------------------------------------------------------------

    /// The summary rows — (link field, observed target model) with counts — whose
    /// annotations match every filter given: `src_class` against the source
    /// model's root class(es), `property` against the field's properties,
    /// `tgt_class` against the reached model's root class(es). `None` = no filter.
    /// Exact string match; see [`relationships_expanding`](Self::relationships_expanding)
    /// for sub-classes / sub-properties.
    ///
    /// This is the aggregation unit ("how are people related to places here, and
    /// how many"): sum `edge_count` over the rows. A filter matches what a model
    /// STATES, so a row that states nothing in that column — an unannotated model
    /// or field, or an external target (`tgt_graph == None`), whose class is not
    /// known to this layer — is left out by it; ask with that filter `None` to see
    /// such rows. For "could this exist at all", use [`can_reach`](Self::can_reach).
    pub fn relationships(
        &self,
        src_class: Option<&str>,
        property: Option<&str>,
        tgt_class: Option<&str>,
    ) -> SummaryAnswer<Vec<SummaryRow>> {
        self.relationships_expanding(
            src_class,
            property,
            tgt_class,
            &OntologyExpansion::default(),
        )
    }

    /// [`relationships`](Self::relationships), also matching what `expansion` lists
    /// as sub-classes / sub-properties of the references given (the compiler's
    /// convention: exact match plus the caller's map; nothing inferred).
    pub fn relationships_expanding(
        &self,
        src_class: Option<&str>,
        property: Option<&str>,
        tgt_class: Option<&str>,
        expansion: &OntologyExpansion,
    ) -> SummaryAnswer<Vec<SummaryRow>> {
        self.summary
            .relationships(src_class, property, tgt_class, expansion)
    }

    /// Whether a path of forward link hops shaped like `shape` can have any
    /// instance in this reader's layers. [`Reach::No`] is exact — some step has no
    /// row in any layer — and is never returned falsely: every layer is consulted,
    /// a step whose target is external to its layer counts as reachable (and as
    /// possibly continuing from any model), an unannotated model or field cannot
    /// rule a class / property out, and a layer without a summary turns a would-be
    /// "no" into [`Reach::Unknown`]. [`Reach::Yes`] means "not ruled out".
    pub fn can_reach(&self, shape: &PathShape) -> Reach {
        self.can_reach_expanding(shape, &OntologyExpansion::default())
    }

    /// [`can_reach`](Self::can_reach) with sub-class / sub-property expansion.
    pub fn can_reach_expanding(&self, shape: &PathShape, expansion: &OntologyExpansion) -> Reach {
        self.summary.can_reach(shape, expansion)
    }

    /// Out-degree statistics of the link field `src_node` (a node id): edges,
    /// sources, and a bound on the edges leaving any one source — for hop
    /// ordering. `Known(None)` = no layer has a row for the field (it has no
    /// edges). Counts are upper bounds under overlays; see [`FanStats`].
    pub fn fan_out(&self, src_node: &str) -> SummaryAnswer<Option<FanStats>> {
        self.summary.fan_out(src_node)
    }

    /// In-degree statistics of the link field `src_node`: edges, targets, and a
    /// bound on the edges entering any one target through it (the fan-out of a
    /// BACKLINK hop over the field).
    pub fn fan_in(&self, src_node: &str) -> SummaryAnswer<Option<FanStats>> {
        self.summary.fan_in(src_node)
    }

    /// The link fields — `(src_graph, src_node, src_nodegroup)` bands — that carry
    /// `property` (on a model of `class`, if given) AND have data in some layer:
    /// what a property/class-addressed hop expands to, minus the empty branches.
    /// Matches stored annotations, like [`relationships`](Self::relationships).
    pub fn fields_for(&self, property: &str, class: Option<&str>) -> SummaryAnswer<Vec<FieldBand>> {
        self.fields_for_expanding(property, class, &OntologyExpansion::default())
    }

    /// [`fields_for`](Self::fields_for) with sub-class / sub-property expansion.
    pub fn fields_for_expanding(
        &self,
        property: &str,
        class: Option<&str>,
        expansion: &OntologyExpansion,
    ) -> SummaryAnswer<Vec<FieldBand>> {
        self.summary.fields_for(property, class, expansion)
    }

    /// The models the layers DECLARE — every model a layer was emitted with,
    /// whether or not it has resources or link edges there — of `class` if given
    /// (`None` = all), ordered by graph id. Each carries its root classes UNIONED
    /// across layers (the same union every class match in the summary calls uses)
    /// and its per-layer resource counts; their sum
    /// ([`ModelSummary::resource_count`]) is exact for one layer and an upper bound
    /// under overlays, like the other counts. Same Known / Unknown convention.
    pub fn models(&self, class: Option<&str>) -> SummaryAnswer<Vec<ModelSummary>> {
        self.models_expanding(class, &OntologyExpansion::default())
    }

    /// [`models`](Self::models) with sub-class expansion.
    pub fn models_expanding(
        &self,
        class: Option<&str>,
        expansion: &OntologyExpansion,
    ) -> SummaryAnswer<Vec<ModelSummary>> {
        self.summary.models(class, expansion)
    }

    /// The layers (by index, base = 0) that carry no readable `summary.parquet` —
    /// empty when every summary answer is complete.
    pub fn summary_unknown_layers(&self) -> &[usize] {
        self.summary.unknown_layers()
    }

    /// Seed helper: distinct resource ids whose tile geometry overlaps `bbox`
    /// (`[min_lng, min_lat, max_lng, max_lat]`), zone-map-pruned, up to `limit`.
    pub fn ids_in_bbox(&self, bbox: [f64; 4], limit: usize) -> Result<Vec<String>, DuckError> {
        let [minx, miny, maxx, maxy] = bbox;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT DISTINCT resource_id FROM tiles \
             WHERE geo_min_lng IS NOT NULL \
               AND NOT(geo_max_lng < {minx} OR geo_min_lng > {maxx} \
                       OR geo_max_lat < {miny} OR geo_min_lat > {maxy}) \
             ORDER BY resource_id LIMIT {limit}"
        ))?;
        let ids = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// One-hop neighbours of `ids` over the edge table, BOTH directions (resources
    /// that reference them — e.g. a keyholder → building — and resources they
    /// reference). The first hop of an offline slice's closure.
    pub fn neighbours(&self, ids: &[String]) -> Result<Vec<String>, DuckError> {
        if ids.is_empty() || !self.has_edges {
            return Ok(Vec::new());
        }
        let list = ids
            .iter()
            .map(|u| format!("'{}'", sql_lit(u)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut stmt = self.conn.prepare(&format!(
            "SELECT DISTINCT src_resource AS id FROM edges WHERE target_resource IN ({list}) \
             UNION \
             SELECT DISTINCT target_resource AS id FROM edges WHERE src_resource IN ({list})"
        ))?;
        let out = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        Ok(out)
    }

    /// A representative geo point `(lng, lat)` from the corpus (the first tile with
    /// geometry) — for picking a demo AO without knowing the extent up front.
    pub fn sample_point(&self) -> Result<Option<(f64, f64)>, DuckError> {
        match self.conn.query_row(
            "SELECT geo_min_lng, geo_min_lat FROM tiles WHERE geo_min_lng IS NOT NULL LIMIT 1",
            [],
            |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)),
        ) {
            Ok(p) => Ok(Some(p)),
            Err(duckdb::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Turn DuckDB's Parquet metadata cache on or off for this reader
    /// (`SET parquet_metadata_cache`). See [`DEFAULT_PARQUET_METADATA_CACHE`] for
    /// what it buys, what it validates on, and why it is off by default. Applies to
    /// subsequent queries; turning it off stops the cache being consulted (entries
    /// already cached are not freed until the reader is dropped).
    pub fn set_parquet_metadata_cache(&self, on: bool) -> Result<(), DuckError> {
        self.conn
            .execute_batch(&format!("SET parquet_metadata_cache = {on};"))?;
        Ok(())
    }

    /// Whether this reader's Parquet metadata cache is on.
    pub fn parquet_metadata_cache(&self) -> Result<bool, DuckError> {
        Ok(self.conn.query_row(
            "SELECT current_setting('parquet_metadata_cache')::BOOLEAN",
            [],
            |r| r.get(0),
        )?)
    }

    /// Limit this reader's DuckDB instance to `n` worker threads (`SET threads`).
    ///
    /// Every `open*` starts at [`default_threads`] — `min(available cores,`
    /// [`DEFAULT_MAX_THREADS`]`)`, not DuckDB's one-per-core. This overrides it in
    /// either direction: lower on a constrained device or for reproducible range-read
    /// counts (small, selective queries are often no faster — and over `open_http*`
    /// fetch more bytes — at a high count), or higher than the cap for a scan-heavy
    /// workload. A tuning knob only: results never depend on it. `n == 0` is rejected
    /// by DuckDB. Applies to subsequent queries on this reader.
    pub fn set_threads(&self, n: usize) -> Result<(), DuckError> {
        self.conn.execute_batch(&format!("SET threads = {n};"))?;
        Ok(())
    }

    /// The worker-thread count this reader's DuckDB instance is currently using:
    /// [`default_threads`] until [`set_threads`](Self::set_threads) changes it.
    pub fn threads(&self) -> Result<usize, DuckError> {
        let n: i64 = self
            .conn
            .query_row("SELECT current_setting('threads')::BIGINT", [], |r| {
                r.get(0)
            })?;
        Ok(n.max(0) as usize)
    }

    /// Row count of the `tiles` view (whole snapshot, or a slice). Test/diagnostic.
    pub fn count_tiles(&self) -> Result<usize, DuckError> {
        let n: i64 = self
            .conn
            .query_row("SELECT count(*) FROM tiles", [], |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }

    /// Distinct resource ids that have TILES (full/hydratable grade). Test/diagnostic.
    pub fn tile_resource_ids(&self) -> Result<Vec<String>, DuckError> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT resource_id FROM tiles")?;
        let ids = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// Resource ids present in the `resources` entry table (named/linkable — the
    /// grade a reference reaches even without tiles). Empty if no entry store.
    pub fn entry_resource_ids(&self) -> Result<Vec<String>, DuckError> {
        if !self.has_resources {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare("SELECT resource_id FROM resources")?;
        let ids = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// Raw hydration `data` JSON blobs of a resource's tiles (includes the alizarin
    /// `__cache` of its directly-linked resources). Diagnostic — used to confirm the
    /// cache gives the 2-hop display for free.
    pub fn resource_data_blobs(&self, id: &str) -> Result<Vec<String>, DuckError> {
        let mut stmt = self
            .conn
            .prepare("SELECT data FROM tiles WHERE resource_id = ?")?;
        let v = stmt
            .query_map([id], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Read ONE node's geojson value (e.g. the footprint FeatureCollection) from the tile
    /// `data` for a set of resources — the VIEWPORT-FETCH path for real footprints at scale.
    /// For large corpora the polygon is NOT promoted onto the grid (that would bloat it to
    /// hundreds of MB); it stays in `data`, and the map fetches just the visible buildings'
    /// footprints with this one batched scan (`resource_id IN (...)`). Returns
    /// `{resource_id: node_json}` (only resources whose tile carries the node).
    pub fn node_geoms(
        &self,
        ids: &[String],
        node_id: &str,
    ) -> Result<std::collections::HashMap<String, String>, DuckError> {
        use std::collections::HashMap;
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let in_list = ids
            .iter()
            .map(|i| format!("'{}'", sql_lit(i)))
            .collect::<Vec<_>>()
            .join(",");
        let path = format!("$.\"{}\"", node_id);
        let sql = format!(
            "SELECT resource_id, json_extract(data, '{p}') AS g FROM tiles \
             WHERE resource_id IN ({ids}) AND json_extract(data, '{p}') IS NOT NULL",
            p = path,
            ids = in_list
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = HashMap::new();
        for row in rows {
            let (id, g) = row?;
            out.insert(id, g);
        }
        Ok(out)
    }

    /// Read the `snapshot_id` a REMOTE snapshot's `manifest.json` CLAIMS, over httpfs
    /// on this reader's connection. `None` if unreadable/absent. This is a fresh,
    /// UNVERIFIED read (no signature or consistency check, and not necessarily the
    /// manifest this reader was opened from): for the id that was actually judged at
    /// open, use [`layer_trust`](Self::layer_trust). The slice export no longer uses it.
    pub fn read_remote_snapshot_id(&self, base_url: &str) -> Option<String> {
        let url = format!("{}/manifest.json", base_url.trim_end_matches('/'));
        self.conn
            .query_row(
                &format!(
                    "SELECT snapshot_id FROM read_json_auto('{}')",
                    sql_lit(&url)
                ),
                [],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .filter(|s| !s.is_empty())
    }

    /// A resource's `render_summary` from the grid edge (the card summary, which embeds
    /// its linked-resource summary). Best-effort: `None` if absent OR the store/column
    /// is missing (older-schema corpora keep render_summary on `grid`, not `resources`).
    /// Diagnostic.
    pub fn render_summary_of(&self, id: &str) -> Result<Option<String>, DuckError> {
        if !self.has_grid {
            return Ok(None);
        }
        let summary = self
            .conn
            .query_row(
                "SELECT render_summary FROM grid WHERE resource_id = ? LIMIT 1",
                [id],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten();
        self.cut_render_summary(summary)
    }

    /// Attach a concept catalog (the `concept_catalog.parquet` projected from
    /// `RdmCache`), enabling `DescendantOrSelfOf` — a subtree range read
    /// (`dfs_enter BETWEEN pre_X AND submax_X`, for each row of X: a concept
    /// two collections share has a row in each, and the view is the file as
    /// written), zone-map-pruned to the subtree.
    /// A `concept_labels.parquet` beside a catalogue file is registered with it
    /// (the `concept_labels` view).
    pub fn with_catalog(mut self, catalog_glob: &str) -> Result<Self, DuckError> {
        self.conn.execute_batch(&format!(
            "CREATE VIEW concepts AS SELECT * FROM read_parquet('{}');",
            sql_lit(catalog_glob)
        ))?;
        self.has_catalog = true;
        // The vocabulary detail beside it: `concept_labels.parquet` in the same
        // directory as a catalogue FILE (not a glob or a URL — those cannot be
        // probed for a sibling here). Like every glob opener, unchecked.
        if !self.has_concept_labels {
            if let Some(dir) = Path::new(catalog_glob)
                .parent()
                .filter(|_| Path::new(catalog_glob).is_file())
            {
                self.has_concept_labels =
                    register_concept_labels(&self.conn, &[labels_in_dir(dir)])?;
            }
        }
        Ok(self)
    }

    /// Convenience: [`open`](Self::open) + [`with_catalog`](Self::with_catalog).
    pub fn open_with_catalog(parquet_glob: &str, catalog_glob: &str) -> Result<Self, DuckError> {
        Self::open(parquet_glob)?.with_catalog(catalog_glob)
    }

    /// Open a LAYERED reader over `dirs` (base first, topmost last): the `tiles`,
    /// `edges`, and `concepts` views are the layers COMPOSED with overlay
    /// precedence, so `resolve_ids`/`count_records` — and, crucially, an OnLink
    /// hop — see the merged state, and a hop can cross layers (an edge in one
    /// layer semijoins a target tile in another, because the composed views union
    /// them). The compiler is unchanged; only the views it targets are composed.
    ///
    /// Precedence is keyed per `(resource_id, nodegroup_id)` for tiles /
    /// `(src_resource, src_nodegroup)` for edges — the topmost layer that carries
    /// that tile wins, and everything it does not touch falls through to the base.
    /// (This is the cardinality-1 rule; cardinality-n tile merge — as
    /// `hydrate_layers` does — is a refinement.)
    ///
    /// Each layer passes two read gates first — the exact FORMAT_VERSION rule and
    /// integrity ([`ros_madair_format::verify::check_snapshot`]) — under the
    /// PERMISSIVE default [`TrustPolicy`]: only a proven tamper (`Failed`) is
    /// refused; an unsigned layer opens, and a directory with no readable manifest
    /// opens with neither gate applied. Use
    /// [`open_layers_with_policy`](Self::open_layers_with_policy) with
    /// [`TrustPolicy::strict`] to require pinned signatures.
    ///
    /// # Offline slices
    ///
    /// An entry of `dirs` may be an OFFLINE SLICE, named either way:
    ///  * its ROOT (the directory holding the slice's `manifest.json`) — it takes
    ///    the place of its `layer-<i>` directories, in order. This is the way to
    ///    open a slice;
    ///  * one of its `layer-<i>` directories (what
    ///    [`ExportSummary::layer_dirs`] holds) — recognised by the slice manifest
    ///    in its PARENT directory.
    ///    Either way the WHOLE slice is judged once
    ///    ([`ros_madair_format::verify::verify_slice`]: every listed file re-hashed,
    ///    no unlisted data file, the carried source evidence, the device signature)
    ///    and passes the same two gates: the exact FORMAT_VERSION rule on the slice
    ///    manifest, and the policy — by default `Failed` is refused and a `Slice`
    ///    or unsigned slice opens. Its layers inherit the tier exclusions of the
    ///    source manifests the slice carries. A directory inside a slice root that
    ///    the slice manifest does not list (and that has no manifest of its own) is
    ///    refused. A `layer-<i>` directory MOVED out of its slice root is no longer
    ///    recognisable as part of a slice: it is then a directory with no manifest,
    ///    which the default policy opens ungated and a strict policy refuses.
    pub fn open_layers(dirs: &[&Path]) -> Result<Self, DuckError> {
        Self::open_layers_with_policy(dirs, &TrustPolicy::default())
    }

    /// [`open_layers`](Self::open_layers) under an explicit [`TrustPolicy`]. Every
    /// layer is judged ONCE (`check_snapshot`: re-hash the listed files, refuse an
    /// unlisted data file, check the signature); the manifest that was judged is
    /// the one the version rule and the tier exclusions are read from; and the
    /// result is kept for [`layer_trust`](Self::layer_trust). A layer the policy
    /// does not accept refuses the whole open, naming the layer and the reason.
    pub fn open_layers_with_policy(
        dirs: &[&Path],
        policy: &TrustPolicy,
    ) -> Result<Self, DuckError> {
        if dirs.is_empty() {
            return Err(DuckError::Compile("open_layers: no layers".into()));
        }
        // Two read-side gates per layer (`gate_head`):
        //  1. FORMAT_VERSION. Refuse a layer emitted at a version this reader does
        //     not implement. A layer with no manifest (a raw local glob) cannot be
        //     gated — whether it may open at all is `policy.allow_missing_manifest`.
        //  2. Trust. `Failed` (altered since signing, an unlisted data file, a bad
        //     signature) is always fatal; `Unsigned`, an unpinned signer and a
        //     missing/unparseable manifest are the policy's call.
        // The tier field cut (L1): the UNION of every layer's
        // `manifest.tier.exclude_nodegroups`. Union is fail-closed — if ANY layer in
        // the stack scoped a field out, a query touching it is refused; the insurer
        // window composes its tiered head with only a non-sensitive basemap, so the
        // union IS the insurer head's exclusions.
        let mut excluded_nodegroups: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let mut layer_trust: Vec<LayerTrust> = Vec::with_capacity(dirs.len());
        // Each layer's composition declaration, in stack order.
        let mut layer_compose: Vec<ros_madair_format::LayerCompose> = Vec::new();
        // Each layer's manifest (a slice layer: its SOURCE's), for `date_coverage`.
        let mut layer_manifests: Vec<ros_madair_format::Manifest> = Vec::new();
        // Per entry of `stack`, the manifest judged for it (a slice layer: its
        // carried source manifest), for the remembered-layer tier check.
        let mut guard_manifests: Vec<Option<ros_madair_format::Manifest>> = Vec::new();
        // The directories actually read, in stack order: a head is itself; a slice
        // ROOT expands to its `layer-<i>` directories.
        let mut stack: Vec<std::path::PathBuf> = Vec::with_capacity(dirs.len());
        // Per entry of `stack`: what its manifest says about its entry table.
        let mut entry_layers: Vec<facet::EntryLayerSource> = Vec::with_capacity(dirs.len());
        // Each slice is judged ONCE, as a whole, however many of its layers are named.
        let mut slices: HashMap<std::path::PathBuf, ros_madair_format::verify::SliceCheck> =
            HashMap::new();
        for dir in dirs {
            // (slice root, [(layer name, directory to read)]) when `dir` is a slice.
            let (root, wanted): (std::path::PathBuf, Option<String>) = match slice_ref(dir)? {
                SliceRef::Root => (dir.to_path_buf(), None),
                SliceRef::Layer { root, name } => (root, Some(name)),
                SliceRef::NotASlice => {
                    let label = dir.display().to_string();
                    let check = ros_madair_format::verify::check_snapshot(dir);
                    gate_head(&label, &check, policy)?;
                    if let Some(t) = check.manifest.as_ref().and_then(|m| m.tier.as_ref()) {
                        excluded_nodegroups.extend(t.exclude_nodegroups.iter().cloned());
                    }
                    layer_compose.push(
                        check
                            .manifest
                            .as_ref()
                            .map(|m| m.compose_decl())
                            .unwrap_or_default(),
                    );
                    layer_manifests.extend(check.manifest.clone());
                    guard_manifests.push(check.manifest.clone());
                    entry_layers.push(facet::EntryLayerSource::head(check.manifest.as_ref()));
                    layer_trust.push(LayerTrust::of(label, &check));
                    stack.push(dir.to_path_buf());
                    continue;
                }
            };
            if !slices.contains_key(&root) {
                slices.insert(root.clone(), gate_slice(&root, policy)?);
            }
            let check = &slices[&root];
            let by = match &check.trust {
                HeadTrust::Slice { by, .. } => by.clone(),
                _ => Vec::new(),
            };
            for (i, layer) in check.manifest.layers.iter().enumerate() {
                let path = match &wanted {
                    Some(name) if *name != layer.dir => continue,
                    Some(_) => dir.to_path_buf(),
                    None => root.join(&layer.dir),
                };
                // The tier cut of the source this layer was carved from, taken from
                // the carried (and just re-verified) source manifest: a slice of a
                // tiered head refuses the excluded fields exactly as the head does.
                if let Some(t) = check
                    .source_manifests
                    .get(i)
                    .and_then(|m| m.as_ref())
                    .and_then(|m| m.tier.as_ref())
                {
                    excluded_nodegroups.extend(t.exclude_nodegroups.iter().cloned());
                }
                // How the layer composes: what the slice recorded for it, else its
                // carried source manifest's declaration, else edit.
                layer_compose.push(layer.compose.clone().unwrap_or_else(|| {
                    check
                        .source_manifests
                        .get(i)
                        .and_then(|m| m.as_ref())
                        .map(|m| m.compose_decl())
                        .unwrap_or_default()
                }));
                layer_manifests.extend(check.source_manifests.get(i).and_then(|m| m.clone()));
                guard_manifests.push(check.source_manifests.get(i).and_then(|m| m.clone()));
                layer_trust.push(LayerTrust {
                    source: path.display().to_string(),
                    slice_root: Some(root.display().to_string()),
                    trust: check.trust.clone(),
                    manifest: ManifestStatus::Present,
                    snapshot_id: check.slice_id.clone(),
                    signers: by.clone(),
                    manifest_bytes: None,
                    attestations_bytes: None,
                });
                entry_layers.push(facet::EntryLayerSource::slice());
                stack.push(path);
            }
        }
        // A remembered layer that does not declare the stack's tier (`layers`):
        // refused or reported, as the policy says. Before anything is read.
        let tier_gaps = layers::tier_gaps(
            &layer_trust
                .iter()
                .map(|t| t.source.clone())
                .zip(guard_manifests.iter().map(Option::as_ref))
                .collect::<Vec<_>>(),
        );
        layers::admit_tier_gaps(policy, &tier_gaps)?;
        let stack: Vec<&Path> = stack.iter().map(|p| p.as_path()).collect();
        let dirs: &[&Path] = &stack;
        let conn = new_connection()?;
        // Match the hydration layer path: no network. A Bbox then compiles coarse.
        configure_spatial(&conn, &SpatialSource::None);
        let spatial: bool = conn
            .query_row(
                "SELECT count(*) > 0 FROM duckdb_functions() \
                 WHERE lower(function_name) = 'st_intersects'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);

        // The stack's own bookkeeping (`layers`), first the models its tiers
        // exclude: before the summaries load, and before the sources are listed.
        layers::register_tier(
            &conn,
            &layers::local_excluded_models(&layer_trust, slices.values()),
            &excluded_nodegroups,
        )?;
        // Every layer's entry rows as the layer holds them. From them: the
        // targets of the link cut, and whether any record is filed under both
        // an excluded model and one the caller reads (`layers`, "A record filed
        // under two models"). `None` for every stack whose layers agree on each
        // record's model: the sources below are then the plain globs.
        let entries_as_held = layers_with(&conn, dirs, "resources_*.parquet");
        let filing = layers::register_split(&conn, &entries_as_held)?;
        if let Some(cut) = &filing {
            // A layer whose entry rows are not in one file per model (a slice).
            for (rank, dir) in dirs.iter().enumerate() {
                let other: Vec<String> =
                    glob_files(&conn, &format!("{}/resources_*.parquet", dir.display()))
                        .into_iter()
                        .filter(|f| !layers::filed_under(f, "resources_", cut.models()))
                        .collect();
                if !other.is_empty() {
                    cut.register_residual(&conn, rank, &file_src(&other))?;
                }
            }
        }
        let layers_with = |conn: &Connection, dirs: &[&Path], pattern: &str| {
            let plain = layers_with(conn, dirs, pattern);
            let Some(cut) = &filing else { return plain };
            // Only the per-model stores are filed by model.
            let Some(prefix) = pattern.strip_suffix("*.parquet") else {
                return plain;
            };
            let key = if prefix.contains("edges_") {
                "src_resource"
            } else {
                "resource_id"
            };
            plain
                .into_iter()
                .map(|(rank, src)| {
                    let files = glob_files(conn, &format!("{}/{}", dirs[rank].display(), pattern));
                    (
                        rank,
                        cut.source(conn, rank, &files, prefix, key, &file_src)
                            .unwrap_or(src),
                    )
                })
                .collect::<Vec<_>>()
        };
        // Tiles (required): topmost tile per (resource_id, nodegroup_id).
        let tile_layers = layers_with(&conn, dirs, "tiles_*.parquet");
        if tile_layers.is_empty() {
            return Err(DuckError::Compile(
                "open_layers: no tiles_*.parquet in any layer".into(),
            ));
        }
        // Same shadow-set composition as the stores, so a filter that is NOT the
        // dedup key — above all a SPATIAL box on the promoted geo_* columns — pushes
        // into each layer's scan and prunes on the row-group bbox zone-maps, instead
        // of the old `row_number() OVER (PARTITION BY resource_id, nodegroup_id)`
        // window forcing a full tile scan to resolve the dedup. The switch also fixes
        // that window's one-row-per-(resource,nodegroup) semantics: shadow-set keeps
        // ALL tiles of the winning layer, correct for a cardinality-n nodegroup (the
        // old form silently dropped all but one of its tiles).
        //
        // Each layer hides what is below it as it DECLARES (`manifest.compose`):
        // an edit layer by `(resource, nodegroup)`, a contributing layer by tile
        // (`ros_madair_compile::layering`). A stack of edit layers is the
        // statement described above.
        let stack = layer_stack(&layer_compose, &tile_layers);
        for statement in stack.prepare_sql() {
            conn.execute_batch(&statement)?;
        }
        conn.execute_batch(&format!("CREATE VIEW tiles AS {};", stack.tiles_select()))?;

        // Edges (optional): keep ALL edges from the winning layer per
        // (src_resource, src_nodegroup) — an overlay that re-links a tile replaces
        // that tile's whole edge set, not one row.
        let edge_layers = layers_with(&conn, dirs, "edges_*.parquet");
        let has_edges = !edge_layers.is_empty();
        if has_edges {
            conn.execute_batch(&format!(
                "CREATE VIEW edges AS {};",
                // `*` (not an explicit list) so the composition tolerates schema drift
                // between a layer's snapshot version and this reader — above all an
                // offline SLICE carved from an older-schema corpus. Composition keys on
                // column NAMES, downstream reads by name, so `*` is equivalent for a
                // current head and strictly more tolerant for an old one.
                stack.derived_select(&edge_layers, EDGE_KEYS, "*")
            ))?;
        }
        // Reverse edge index across layers (the sibling redges_*.parquet), so an
        // untyped `Backlink` prunes on target across a base+overlay composition.
        // Same winning-layer shadow-set as edges; named redges_ so the edges_*
        // glob above can't swallow it.
        let rev_layers = layers_with(&conn, dirs, "redges_*.parquet");
        if !rev_layers.is_empty() {
            conn.execute_batch(&format!(
                "CREATE VIEW edges_rev AS {};",
                stack.derived_select(&rev_layers, EDGE_KEYS, "*")
            ))?;
        }

        // Concept catalog (optional): union the DFS-interval catalogs, the topmost
        // layer that lists a concept supplying ALL of its rows — see
        // `layered_concepts_select`. (The `concepts` view is the interval catalog —
        // distinct from the melted `concept_index` store composed below.)
        let cat_layers = layers_with(&conn, dirs, "concept_catalog.parquet");
        let has_catalog = !cat_layers.is_empty();
        if has_catalog {
            register_layered_concepts(&conn, &cat_layers)?;
        }

        // The vocabulary detail (optional, per layer): `concept_labels.parquet`,
        // composed by its own rule — replace per (collection, concept, language,
        // kind) for the single-valued kinds, union for alternative and hidden
        // labels (`ros_madair_compile::concept_labels`). Read after the verify gate
        // above, like every other store.
        let has_concept_labels = register_concept_labels(
            &conn,
            &dirs.iter().map(|d| labels_in_dir(d)).collect::<Vec<_>>(),
        )?;

        // Melted concept / ordered stores (optional): same winning-layer rule as edges —
        // the topmost layer that carries a (resource, nodegroup) replaces its whole melt
        // set, so a re-emitted tile in an overlay supersedes the base's node rows.
        let concept_layers = layers_with(&conn, dirs, "concepts_*.parquet");
        let has_concept_index = !concept_layers.is_empty();
        if has_concept_index {
            conn.execute_batch(&format!(
                "CREATE VIEW concept_index AS {};",
                stack.derived_select(&concept_layers, MELT_KEYS, "*")
            ))?;
        }
        let ordered_layers = layers_with(&conn, dirs, "ordered_*.parquet");
        let has_ordered = !ordered_layers.is_empty();
        if has_ordered {
            conn.execute_batch(&format!(
                "CREATE VIEW ordered_index AS {};",
                stack.derived_select(&ordered_layers, MELT_KEYS, "*")
            ))?;
        }
        // Grid edge across layers: a resource's cell is a whole-resource fact (one
        // row), so the shadow key is `resource_id` alone — the topmost layer that
        // carries the resource supersedes its cell (an overlay that moves/re-geocodes
        // a resource replaces its grid row).
        let grid_layers = layers_with(&conn, dirs, "grid_*.parquet");
        let has_grid = !grid_layers.is_empty();
        if has_grid {
            conn.execute_batch(&format!(
                "CREATE VIEW grid AS {};",
                shadow_set_union(&grid_layers, &["resource_id"], "*")
            ))?;
        }
        // Entry table across layers: one row per resource, so the shadow key is
        // `resource_id` — the topmost layer's row wins (an overlay that re-titles a
        // resource supersedes the base entry).
        let resource_layers = layers_with(&conn, dirs, "resources_*.parquet");
        let has_resources = !resource_layers.is_empty();
        if has_resources {
            conn.execute_batch(&format!(
                "CREATE VIEW resources AS {};",
                shadow_set_union(&resource_layers, &["resource_id"], "*")
            ))?;
        }

        // The stack's own bookkeeping (`layers`): each layer's tile keys, every
        // layer's entry rows. Before the summaries load.
        layers::register_layers(&conn, &tile_layers, &resource_layers)?;
        // The link cut of a tiered stack: before the summaries load and before
        // anything reads the edge views.
        let link_cut = layers::register_link_cut(&conn)?;
        // Relationship summaries: one per layer, concatenated with the layer index
        // (never merged). Loaded AFTER the verify gate above, so a signed layer's
        // summary is only ever read once its bytes have been checked against the
        // manifest. A layer dir without the file is "unknown" for every summary call.
        let summary = summary::LayerSummaries::load(
            &conn,
            &dirs.iter().map(|d| summary::in_dir(d)).collect::<Vec<_>>(),
        )?;
        // The native text index (optional, per layer), composed with the same
        // precedence — shadowed against the higher layers' tiles/resources keys.
        let text = text::TextState::register(
            &conn,
            &dirs
                .iter()
                .zip(&layer_compose)
                .enumerate()
                .map(|(rank, (d, c))| {
                    let layer = text::LayerText::local(&conn, d).composing(c.clone());
                    // A stack cut by filing shadows by the sources it composes.
                    match &filing {
                        Some(_) => layer.shadowing_by(
                            tile_layers
                                .iter()
                                .find(|(r, _)| *r == rank)
                                .map(|(_, s)| s.clone()),
                            resource_layers
                                .iter()
                                .find(|(r, _)| *r == rank)
                                .map(|(_, s)| s.clone()),
                        ),
                        None => layer,
                    }
                })
                .collect::<Vec<_>>(),
            &excluded_nodegroups,
        )?;
        if let Some(cut) = &filing {
            cut.cut_text(&conn)?;
        }
        Ok(Self {
            conn,
            has_catalog,
            has_concept_labels,
            term_vector_files: dirs.iter().map(|d| term_vectors::in_dir(d)).collect(),
            fact_files: dirs
                .iter()
                .zip(&layer_trust)
                .map(|(d, t)| {
                    if t.slice_root.is_some() {
                        None
                    } else {
                        facts::in_dir(d, t.manifest_bytes())
                    }
                })
                .collect(),
            tier_gaps,
            has_edges,
            has_concept_index,
            has_ordered,
            has_grid,
            has_resources,
            spatial,
            date_coverage: merged_date_coverage(&layer_manifests, &excluded_nodegroups),
            excluded_nodegroups,
            summary,
            text,
            layer_trust,
            entry_universe: {
                // Each layer's entry table AS HELD: its manifest counts those rows.
                for (rank, src) in &entries_as_held {
                    entry_layers[*rank].entry_table = Some(src.clone());
                }
                for (rank, layer) in entry_layers.iter_mut().enumerate() {
                    layer.has_stores = [
                        &tile_layers,
                        &edge_layers,
                        &rev_layers,
                        &concept_layers,
                        &ordered_layers,
                        &resource_layers,
                    ]
                    .iter()
                    .any(|stores| stores.iter().any(|(r, _)| *r == rank));
                }
                facet::EntryUniverse::of(entry_layers)
            },
            layer_compose,
            link_cut,
        })
    }

    /// Load DuckDB's `spatial` extension into this OPEN reader, from `source`,
    /// and return whether `ST_Intersects` is now available. The layered openers
    /// load no extension (no network call at open), so a `Bbox` on a reader
    /// they return compiles to the coarse bounding-box overlap — a superset —
    /// and a negated `Bbox` is refused; after a successful load both are
    /// answered exactly, as the glob openers answer them. Best-effort, like
    /// [`open_with`](Self::open_with): `Auto` needs the network (or an
    /// already-installed extension), `OfflineDir` a local binary, and a failed
    /// load leaves the reader as it was (`false`).
    pub fn load_spatial(&mut self, source: SpatialSource) -> bool {
        configure_spatial(&self.conn, &source);
        self.spatial = probe_spatial(&self.conn);
        self.spatial
    }

    /// Whether some layer above the base is a contributing one, so a
    /// per-record tile read composes layer by layer.
    pub(crate) fn composes_by_tile(&self) -> bool {
        self.layer_compose.iter().skip(1).any(|c| c.contributes())
    }

    /// How each layer composes with the layers below it, one entry per layer in
    /// stack order (base first): its manifest's `compose` declaration, edit when
    /// it declares nothing (`docs/design/layer-composition.md`; PROVISIONAL).
    /// Empty for the glob openers, which read no manifest. The base's own entry
    /// is recorded but has nothing below it to apply to.
    pub fn layer_compose(&self) -> &[ros_madair_format::LayerCompose] {
        &self.layer_compose
    }

    /// What was established about each layer at open, one entry per layer in stack
    /// order (base first) — trust state, signer keys / key ids, the `snapshot_id`,
    /// and whether there was a manifest to check at all. Filled by the GATED
    /// openers ([`open_layers`](Self::open_layers) and the HTTP openers, with or
    /// without an explicit policy). EMPTY for the glob openers
    /// ([`open`](Self::open), [`open_with`](Self::open_with),
    /// [`open_offline`](Self::open_offline)): they apply no gate, so there is
    /// nothing to report — an empty slice means "unchecked", never "trusted".
    pub fn layer_trust(&self) -> &[LayerTrust] {
        &self.layer_trust
    }

    /// What the emitter could not put in the ordered store, per `date` / `edtf`
    /// field that has values: how many values there are and how many of them no
    /// range predicate or ordered facet can see (`unindexed`), with a few
    /// examples; and how many of the indexed ones are marked approximate or
    /// uncertain, or have an open end. What is unindexed is what alizarin does
    /// not read: see `ros_madair_handlers::date_bounds`.
    ///
    /// From the layers' manifests, so it costs no read. What it is and is not:
    ///
    /// - counts are SUMMED over the layers as each was emitted: a record an
    ///   overlay re-emits is counted in both, so on a layered reader these are
    ///   upper bounds, exact on a single head;
    /// - an offline slice reports its SOURCE head's counts (the slice holds a
    ///   subset of those records);
    /// - a field in a nodegroup, or of a model, that any layer's tier excludes
    ///   has no entry (also when a full layer of the stack counted it); a tiered
    ///   emit never counted it in the first place;
    /// - empty for the glob openers ([`open`](Self::open) and friends), which
    ///   read no manifest: empty there means "unknown", not "everything indexed".
    pub fn date_coverage(&self) -> &[ros_madair_format::DateCoverage] {
        &self.date_coverage
    }

    /// Which of `ids` have, on the dated field `node_id`, a value marked
    /// approximate and/or uncertain: `id → (approximate, uncertain)`, only for
    /// the records where at least one is set. A record with several values on
    /// the field is marked if ANY of them is. One small read of the ordered
    /// store; consult [`date_coverage_of`](Self::date_coverage_of) first to skip
    /// it for a field with no qualified value.
    ///
    /// Tier: a field in a nodegroup some layer's tier excludes answers nothing,
    /// and neither does a record of an excluded model — also when a full layer
    /// of the stack still holds the rows (the composed `ordered_index` does).
    pub fn date_qualifiers(
        &self,
        node_id: &str,
        ids: &[String],
    ) -> Result<HashMap<String, (bool, bool)>, DuckError> {
        if !self.has_ordered || ids.is_empty() {
            return Ok(HashMap::new());
        }
        let list: Vec<String> = ids.iter().map(|i| format!("'{}'", sql_lit(i))).collect();
        let mut tier_cut = String::new();
        if !self.excluded_nodegroups.is_empty() {
            let ngs: Vec<String> = self
                .excluded_nodegroups
                .iter()
                .map(|n| format!("'{}'", sql_lit(n)))
                .collect();
            tier_cut.push_str(&format!(" AND nodegroup_id NOT IN ({})", ngs.join(", ")));
        }
        let excluded_models = self.excluded_models();
        if !excluded_models.is_empty() {
            // Which model a record is of is only in the entry table.
            if !self.has_resources {
                return Ok(HashMap::new());
            }
            let models: Vec<String> = excluded_models
                .iter()
                .map(|m| format!("'{}'", sql_lit(m)))
                .collect();
            // Every layer's entry rows where the reader is layered (the composed
            // view keeps the topmost row only), else the one entry table.
            let entries = if view_exists(&self.conn, layers::RESOURCES_ALL)? {
                layers::RESOURCES_ALL
            } else {
                "resources"
            };
            tier_cut.push_str(&format!(
                " AND resource_id NOT IN (SELECT resource_id FROM {entries} WHERE graph_id IN ({}))",
                models.join(", ")
            ));
        }
        let sql = format!(
            "SELECT resource_id, bool_or(approximate), bool_or(uncertain) FROM ordered_index \
             WHERE node_id = '{}' AND resource_id IN ({}) AND (approximate OR uncertain){tier_cut} \
             GROUP BY resource_id",
            sql_lit(node_id),
            list.join(", ")
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get::<_, bool>(1)?, r.get::<_, bool>(2)?),
            ))
        })?;
        rows.collect::<Result<HashMap<_, _>, _>>()
            .map_err(Into::into)
    }

    /// [`date_coverage`](Self::date_coverage) for one field, if it has an entry.
    pub fn date_coverage_of(&self, node_id: &str) -> Option<&ros_madair_format::DateCoverage> {
        self.date_coverage.iter().find(|c| c.node_id == node_id)
    }

    /// Whether the `concept_labels` view is registered — some layer carries a
    /// `concept_labels.parquet`. The view is
    /// `concept_labels(concept_id, collection_id, lang, kind, text, value_id,
    /// parent_id, depth)`: one row per (collection, concept, language, kind,
    /// text), `kind` one of `pref` / `alt` / `hidden` / `note`, or `collection`
    /// for a collection's own label (then `concept_id` is the collection id). See
    /// [`ros_madair_format::CONCEPT_LABELS_FILE`] for the columns and
    /// [`ros_madair_compile::concept_labels`] for how layers compose. `false` for
    /// a head emitted without the file (an older emitter, or the switch off):
    /// then there is no view, and [`collections`](Self::collections) /
    /// [`collection_labels`](Self::collection_labels) return nothing.
    ///
    /// Not to be confused with [`concept_labels`](Self::concept_labels), the
    /// older id → display-label map read from the catalogue.
    pub fn has_concept_labels(&self) -> bool {
        self.has_concept_labels
    }

    /// The collections the labels view knows: id, a display label (English if
    /// there is one, else the lowest language tag) and the number of concepts.
    /// Sorted by id. Empty without the view.
    pub fn collections(&self) -> Result<Vec<CollectionInfo>, DuckError> {
        if !self.has_concept_labels {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT collection_id, \
                    arg_min(text, (lang <> 'en', lang)) FILTER (WHERE kind = 'collection'), \
                    count(DISTINCT concept_id) FILTER (WHERE kind <> 'collection') \
             FROM concept_labels GROUP BY collection_id ORDER BY collection_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CollectionInfo {
                id: r.get(0)?,
                label: r.get(1)?,
                concepts: r.get::<_, i64>(2)? as usize,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Every row of one collection — its own label rows first, then its concepts
    /// in id order, each concept's rows by kind (`pref`, `alt`, `hidden`, `note`),
    /// language and text. This is the read the file is sorted for: one
    /// collection's rows are contiguous. Empty without the view, or for an
    /// unknown collection.
    pub fn collection_labels(&self, collection_id: &str) -> Result<Vec<ConceptLabel>, DuckError> {
        if !self.has_concept_labels {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT concept_id, collection_id, lang, kind, text, value_id, parent_id, depth \
             FROM concept_labels WHERE collection_id = ?1 \
             ORDER BY kind <> 'collection', concept_id, \
                      list_position(['collection', 'pref', 'alt', 'hidden', 'note'], kind), \
                      lang, text",
        )?;
        let rows = stmt.query_map([collection_id], |r| {
            Ok(ConceptLabel {
                concept_id: r.get(0)?,
                collection_id: r.get(1)?,
                lang: r.get(2)?,
                kind: r.get(3)?,
                text: r.get(4)?,
                value_id: r.get(5)?,
                parent_id: r.get(6)?,
                depth: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The label for a concept id, from the catalog (unblocks `v2_closure`-style
    /// display). `None` if no catalog is attached or the concept is unknown.
    /// A concept with several catalogue rows (one per collection it belongs to)
    /// has the same label on each as emitted; should they differ, the least
    /// label is returned — the choice a facet bucket's label makes too.
    pub fn concept_label(&self, concept_id: &str) -> Result<Option<String>, DuckError> {
        if !self.has_catalog {
            return Ok(None);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT min(label) FROM concepts WHERE concept_id = ?1")?;
        let mut rows = stmt.query_map([concept_id], |r| r.get::<_, Option<String>>(0))?;
        match rows.next() {
            Some(r) => Ok(r?),
            None => Ok(None),
        }
    }

    /// Per-resource descriptor (display name) for a set of resource ids, read from
    /// the promoted `descriptor_name` tile column. The Parquet counterpart of the
    /// sqlite head's `spine.display_name` join (Gréasán `v2_descriptors`): a flat
    /// column read instead of a spine⨝dict join. Ids with no non-empty descriptor
    /// are simply absent from the map.
    pub fn descriptors(&self, uris: &[String]) -> Result<HashMap<String, String>, DuckError> {
        let mut out = HashMap::new();
        if uris.is_empty() {
            return Ok(out);
        }
        let placeholders = std::iter::repeat_n("?", uris.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT resource_id, descriptor_name FROM tiles \
             WHERE descriptor_name IS NOT NULL AND descriptor_name <> '' \
             AND resource_id IN ({placeholders})"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(duckdb::params_from_iter(uris.iter()), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (id, name) = row?;
            out.entry(id).or_insert(name);
        }
        Ok(out)
    }

    /// Per-resource render summary for a set of resource ids — the compact
    /// `{nodeId:[{id,title}]}` related-title blob (e.g. the linked site → ward) emit
    /// carried on the grid edge, PLUS the resource's own descriptor and its
    /// `geo_descriptor` (a geojson `Point`, v4). The render header without a tile
    /// fetch — descriptor for the chip, geo_descriptor for the map pin, summary
    /// for the card — read from the per-resource ENTRY table (one row per resource,
    /// geo or not), so a NON-spatial corpus (a dictionary) gets its render_fields too.
    /// Tuple order `(descriptor, geo_descriptor, render_summary, render_fields)`.
    /// Empty without a resources view; `geo_descriptor` is `None` for a non-geo resource.
    /// (A spatial result reads these columns for free from the cell-pruned `GridBox`
    /// scan over the grid, which carries the SAME columns inline; this by-id method is
    /// the universal, geometry-free path for non-spatial renders + native/python callers.)
    #[allow(clippy::type_complexity)] // (descriptor, geo_descriptor, render_summary, render_fields) by id
    pub fn render_summaries(
        &self,
        uris: &[String],
    ) -> Result<
        HashMap<
            String,
            (
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
            ),
        >,
        DuckError,
    > {
        let mut out = HashMap::new();
        if uris.is_empty() || !self.has_resources {
            return Ok(out);
        }
        let placeholders = std::iter::repeat_n("?", uris.len())
            .collect::<Vec<_>>()
            .join(",");
        // Read from the ENTRY table (one row per resource, geo or not) — so a NON-spatial
        // corpus gets its render_fields too. The grid still carries the same columns inline for
        // the cell-pruned spatial scan; this by-id path is the universal, geometry-free one.
        let sql = format!(
            "SELECT resource_id, descriptor, geo_descriptor, render_summary, render_fields FROM resources \
             WHERE resource_id IN ({placeholders})"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(duckdb::params_from_iter(uris.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in rows {
            let (id, descriptor, geo_descriptor, summary, fields) = row?;
            // The stack's link cut: no title of a record of an excluded model.
            let summary = self.cut_render_summary(summary)?;
            out.entry(id)
                .or_insert((descriptor, geo_descriptor, summary, fields));
        }
        Ok(out)
    }

    /// Entry-table rows for a set of resource ids: `(graph_id, legacyid, descriptor,
    /// description)` read from the per-resource `resources` view — the slug/model-scoping/
    /// name/GLOSS spine a consumer lists, counts, slug-backlinks, and FTS-indexes on.
    /// `description` is the resource's gloss (carried non-spatially, for a dictionary's
    /// definition search). Small (no hydration `data`), sorted by `resource_id` so an
    /// id-probe prunes. Empty for a head with no `resources` view.
    #[allow(clippy::type_complexity)] // (graph_id, legacyid, descriptor, description) by id
    pub fn resource_entries(
        &self,
        uris: &[String],
    ) -> Result<HashMap<String, (String, Option<String>, Option<String>, Option<String>)>, DuckError>
    {
        let mut out = HashMap::new();
        if uris.is_empty() || !self.has_resources {
            return Ok(out);
        }
        let placeholders = std::iter::repeat_n("?", uris.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT resource_id, graph_id, legacyid, descriptor, descriptor_description FROM resources \
             WHERE resource_id IN ({placeholders})"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(duckdb::params_from_iter(uris.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in rows {
            let (id, graph_id, legacyid, descriptor, description) = row?;
            out.entry(id)
                .or_insert((graph_id, legacyid, descriptor, description));
        }
        Ok(out)
    }

    /// [`concept_labels`](Self::concept_labels) with each label in the caller's
    /// `languages`, best first: where the labels view
    /// ([`has_concept_labels`](Self::has_concept_labels)) has a preferred label
    /// for the concept, the first of those languages it has one in (then
    /// English, then its lowest tag) replaces the catalogue's one label, under
    /// the concept id and under every value id the catalogue lists for it. A
    /// concept the view does not list keeps the catalogue's label. With no
    /// languages, or no view, this is `concept_labels()`.
    pub fn concept_labels_in(
        &self,
        languages: &[&str],
    ) -> Result<HashMap<String, String>, DuckError> {
        let mut out = self.concept_labels()?;
        if languages.is_empty() || !self.has_concept_labels {
            return Ok(out);
        }
        let preferred = ros_madair_compile::concept_labels::preferred_labels_select(languages);
        let sql = if self.has_catalog {
            format!(
                "WITH p AS ({preferred}) \
                 SELECT concept_id AS id, label FROM p \
                 UNION ALL \
                 SELECT v.id, p.label FROM (SELECT concept_id, unnest(value_ids) AS id FROM concepts \
                 WHERE value_ids IS NOT NULL) v JOIN p ON p.concept_id = v.concept_id"
            )
        } else {
            format!("SELECT concept_id AS id, label FROM ({preferred})")
        };
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        for row in rows {
            if let (id, Some(label)) = row? {
                if !label.is_empty() {
                    out.insert(id, label);
                }
            }
        }
        Ok(out)
    }

    /// All `(id, label)` from the catalog — the bulk id→label dump (Gréasán
    /// `v2_closure`, and the native hydrate label map), keyed by BOTH the concept id
    /// AND every prefLabel VALUE id that concept owns (`value_ids`). A tile stores the
    /// VALUE id (Arches: `concept.id != prefLabels.en.id`), so a value-id-keyed entry
    /// is what lets hydrate resolve a tile's reference to its label — without it the
    /// raw value-id leaks (the v5 fix). Empty without a catalog attached.
    pub fn concept_labels(&self) -> Result<HashMap<String, String>, DuckError> {
        let mut out = HashMap::new();
        if !self.has_catalog {
            return Ok(out);
        }
        // Concept-id -> label AND value-id -> label (unnest the per-concept value_ids),
        // so the map resolves whichever identity a tile happens to carry.
        // A concept has a row per collection it belongs to; the rows are folded
        // to one label per id (the least, as `concept_label` and a facet bucket
        // choose), so the map does not depend on the order rows arrive in.
        let mut stmt = self.conn.prepare(
            "SELECT id, min(label) FROM (\
             SELECT concept_id AS id, label FROM concepts WHERE label IS NOT NULL AND label <> '' \
             UNION ALL \
             SELECT unnest(value_ids) AS id, label FROM concepts \
             WHERE value_ids IS NOT NULL AND label IS NOT NULL AND label <> '') GROUP BY id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (id, label) = row?;
            out.insert(id, label);
        }
        Ok(out)
    }

    /// Reverse-link geo lookup (Gréasán `v2_geo_points`, MapView): every resource
    /// that links to `target` through node `node_id`, with its descriptor + point
    /// (`geo_min_lat`/`geo_min_lng`). Node-precise via the edge table (`src_node`).
    /// The link and the geometry live on different tiles of the same
    /// resource, so self-join on `resource_id`.
    pub fn geo_points(
        &self,
        node_id: &str,
        target: &str,
    ) -> Result<Vec<(String, String, f64, f64)>, DuckError> {
        if !self.has_edges {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT e.src_resource, any_value(g.descriptor_name), \
                    any_value(g.geo_min_lat), any_value(g.geo_min_lng) \
             FROM edges e \
             JOIN tiles g ON g.resource_id = e.src_resource AND g.geo_min_lat IS NOT NULL \
             WHERE e.src_node = '{}' AND e.target_resource = '{}' \
             GROUP BY e.src_resource",
            sql_lit(node_id),
            sql_lit(target)
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, f64>(2)?,
                r.get::<_, f64>(3)?,
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Reverse-link lookup returning just the citer ids: every resource that links
    /// to `target` through node `node_id` (a reverse scan of the edge table).
    /// Reverse traversal over the edge table — the retired SQLite `Layers::cited_by`
    /// counterpart, now over Parquet (used for
    /// Logainm placenames via the place graph's `element_entry` node, cognates via
    /// `cognate_entry_id`, external examples via `headword_entry`).
    pub fn cited_by(&self, node_id: &str, target: &str) -> Result<Vec<String>, DuckError> {
        if !self.has_edges {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT DISTINCT src_resource FROM edges \
             WHERE src_node = '{}' AND target_resource = '{}'",
            sql_lit(node_id),
            sql_lit(target)
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Reconstruct a resource's tiles from the Parquet `data` column - the
    /// hydration tile source, replacing the msgpack chunk read. The `data` column
    /// is the tile's `{node_id: value}` JSON; the other columns give the tile
    /// tree structure (nodegroup, tileid, parent, sortorder).
    pub fn resource_tiles(&self, uuid: &str) -> Result<Vec<StaticTile>, DuckError> {
        // Tile locator, as TWO pruned reads. Tiles are sorted by (cluster_key, resource_id),
        // so a bare `resource_id = ?` can't skip row groups — ids scatter across every
        // cluster-key group (the N^1.2–1.4 on entry pages).
        //   Step 1: look the resource's cluster_key up in the resource_id-sorted entry table
        //           (prunes on resource_id).
        //   Step 2: BIND that key as a literal constant into the tile scan. A bound constant
        //           is what lets DuckDB's parquet reader skip row groups by the cluster_key
        //           zone-map; a scalar subquery (`cluster_key = (SELECT …)`) is NOT reliably
        //           pushed into row-group pruning on bundled DuckDB, which would leave this
        //           correct but still O(N) — the silent regression the scale harness exists
        //           to catch. `resource_id = ?` is then the exact within-cell filter.
        // Empty if the resource is absent from the entry table (not an error).
        //
        // LAYERED: each layer wrote its tiles under the key IT computed, so the
        // locator is one key per layer holding the resource (`tile_locator`) and
        // step 2 reads `cluster_key IN (…)` — constants again, so each key prunes
        // as the one did. A single head, and a stack whose layers agree on the
        // key, take the one-key statement below unchanged.
        let keys = self.tile_locator(uuid)?;
        let (cluster_key, key_filter) = match keys.as_slice() {
            [] => return Ok(Vec::new()),
            [one] => (*one, "cluster_key = ?".to_string()),
            [first, rest @ ..] => (
                *first,
                format!(
                    "cluster_key IN (?, {})",
                    rest.iter()
                        .map(u64::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ),
        };
        // A nodegroup some layer's tier excludes is not read out of a layer that
        // still holds it (a full head under a tiered one): the same union of
        // exclusions a query on the field is refused by.
        let field_cut = match self.excluded_nodegroups.is_empty() {
            true => String::new(),
            false => format!(
                " AND nodegroup_id NOT IN ({})",
                self.excluded_nodegroups
                    .iter()
                    .map(|ng| format!("'{}'", sql_lit(ng)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        // A stack with a contributing layer is read LAYER BY LAYER and composed
        // here, by the rule the `tiles` view applies in SQL
        // (`ros_madair_format::compose_resource_tiles`): the same tiles survive,
        // and a tile whose parent a contributing layer superseded is re-parented
        // onto the tile that replaced it, which a view of rows cannot do.
        let ranks = layers::tile_ranks(&self.conn);
        let by_layer = self.composes_by_tile() && ranks.len() > 1;
        // One arm per source, each with the pruning filter on its own scan. The
        // key is bound once (`$1`) and the resource id once (`$2`).
        let key_filter = key_filter.replace('?', "$1");
        let arm = |layer: usize, from: &str| {
            format!(
                "SELECT {layer} AS layer, nodegroup_id, tileid, parenttile_id, sortorder, data \
                 FROM {from} WHERE {key_filter} AND resource_id = $2{field_cut}"
            )
        };
        let sql = match by_layer {
            false => arm(0, "tiles"),
            true => ranks
                .iter()
                .map(|rank| arm(*rank, &layers::layer_tiles_view(*rank)))
                .collect::<Vec<_>>()
                .join(" UNION ALL "),
        };
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(duckdb::params![cluster_key, uuid], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<i32>>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        let mut tiles: Vec<(usize, StaticTile)> = Vec::new();
        for row in rows {
            let (layer, nodegroup_id, tileid, parenttile_id, sortorder, data_json) = row?;
            let data = serde_json::from_str(&data_json)
                .map_err(|e| DuckError::Compile(format!("tile data JSON: {e}")))?;
            tiles.push((
                layer.max(0) as usize,
                StaticTile {
                    data,
                    nodegroup_id,
                    resourceinstance_id: uuid.to_string(),
                    tileid,
                    parenttile_id,
                    provisionaledits: None,
                    sortorder,
                },
            ));
        }
        if !by_layer {
            let mut tiles: Vec<StaticTile> = tiles.into_iter().map(|(_, t)| t).collect();
            // The stack's link cut (`layers`): no value naming a record of an
            // excluded model, whichever layer the tile came from.
            self.cut_tile_links(&mut tiles)?;
            return Ok(tiles);
        }
        let edit = ros_madair_format::LayerCompose::default();
        let mut stack: Vec<(&ros_madair_format::LayerCompose, Vec<StaticTile>)> = ranks
            .iter()
            .map(|rank| (self.layer_compose.get(*rank).unwrap_or(&edit), Vec::new()))
            .collect();
        for (layer, tile) in tiles {
            if let Some(i) = ranks.iter().position(|r| *r == layer) {
                stack[i].1.push(tile);
            }
        }
        let mut tiles = compose_static_tiles(uuid, stack);
        self.cut_tile_links(&mut tiles)?;
        Ok(tiles)
    }

    /// Hydrate a resource to a display JSON tree from Parquet: tiles from the
    /// `data` column ([`resource_tiles`]) + concept labels from the catalog, fed
    /// to the crate's storage-agnostic [`hydrate_tiles_with_labels`] (the tile→tree
    /// half of hydration). The catalog must be attached for labels.
    pub fn hydrate(
        &self,
        uuid: &str,
        graph: &StaticGraph,
        languages: &[&str],
    ) -> Result<serde_json::Value, DuckError> {
        self.deny_model(&graph.graphid)?;
        let tiles = self.resource_tiles(uuid)?;
        let labels = self.concept_labels()?;
        hydrate_tiles_with_labels(tiles, uuid, graph, &labels, languages)
            .map_err(|e| DuckError::Compile(format!("hydrate: {e}")))
    }

    /// Resolve a query to the sorted set of matching resource ids.
    pub fn resolve_ids(
        &self,
        query: &Query,
        graph: &StaticGraph,
        registry: &ExtensionTypeRegistry,
    ) -> Result<Vec<String>, DuckError> {
        self.resolve_ids_linked(query, graph, &[], registry)
    }

    /// Resolve with ADDITIONAL linked models available for cross-model OnLink hops.
    /// `graph` is the query's model; `linked` are the other models an OnLink `where`
    /// may target. Their tiles/edges must be in this reader's views — open over a
    /// glob (or [`open_layers`](Self::open_layers)) spanning every model the query
    /// traverses (nodegroup/node ids are globally unique, so one `tiles`/`edges`
    /// view holding several models is unambiguous).
    pub fn resolve_ids_linked(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
    ) -> Result<Vec<String>, DuckError> {
        self.resolve_ids_linked_expanding(
            query,
            graph,
            linked,
            registry,
            &OntologyExpansion::default(),
        )
    }

    /// [`resolve_ids_linked`](Self::resolve_ids_linked) with caller-supplied
    /// sub-property / sub-class lists for ontology-addressed paths and models
    /// (`{"property": …}` / `{"class": …}`): a reference to P then also matches
    /// what `expansion` lists under P. Nothing is inferred; the default (what
    /// every other entry point uses) is exact matching.
    ///
    /// For a query whose `model` is a class, pass every candidate model in
    /// `graph` + `linked`; the result spans the models of that class.
    pub fn resolve_ids_linked_expanding(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
    ) -> Result<Vec<String>, DuckError> {
        let mut graphs: Vec<&StaticGraph> = Vec::with_capacity(1 + linked.len());
        graphs.push(graph);
        graphs.extend_from_slice(linked);
        let sql = format!(
            "SELECT resource_id FROM ({}) t ORDER BY resource_id",
            self.matching_ids_select(query, graph, &graphs, registry, expansion)?
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut ids = Vec::new();
        for r in rows {
            ids.push(r?);
        }
        Ok(ids)
    }

    /// Count the matching resources (the `CountRecords` measure): the same
    /// Expr→SQL compile as `resolve_ids`, wrapped in `COUNT(*)`.
    pub fn count_records(
        &self,
        query: &Query,
        graph: &StaticGraph,
        registry: &ExtensionTypeRegistry,
    ) -> Result<usize, DuckError> {
        self.count_records_linked(query, graph, &[], registry)
    }

    /// [`count_records`](Self::count_records) with additional linked models for
    /// cross-model OnLink hops (see [`resolve_ids_linked`](Self::resolve_ids_linked)).
    pub fn count_records_linked(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
    ) -> Result<usize, DuckError> {
        let mut graphs: Vec<&StaticGraph> = Vec::with_capacity(1 + linked.len());
        graphs.push(graph);
        graphs.extend_from_slice(linked);
        let sql = format!(
            "SELECT COUNT(*) FROM ({}) t",
            self.matching_ids_select(
                query,
                graph,
                &graphs,
                registry,
                &OntologyExpansion::default()
            )?
        );
        let n: i64 = self.conn.query_row(&sql, [], |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }

    /// The `SELECT DISTINCT resource_id` subquery for a query's WHERE - shared by
    /// `resolve_ids` and `count_records` so both measures compile the IR identically.
    fn matching_ids_select(
        &self,
        query: &Query,
        graph: &StaticGraph,
        graphs: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
    ) -> Result<String, DuckError> {
        // A model some layer's tier excludes is refused, as an excluded field is.
        self.deny_excluded_models(query, graph, graphs, expansion)?;
        // An `Expr::Text` needs the text index (and one built with this tokeniser).
        self.require_text_for(query, graph, graphs, expansion)?;
        Ok(compile_query_expanding(
            query,
            graph,
            graphs,
            registry,
            self.has_catalog,
            self.has_edges,
            self.has_concept_index,
            self.has_ordered,
            self.has_grid,
            self.spatial,
            &self.excluded_nodegroups,
            expansion,
        )?)
    }
}

/// One collection, as [`DuckReader::collections`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionInfo {
    pub id: String,
    /// English if the collection has an English label, else the label under the
    /// lowest language tag; `None` if no layer states one.
    pub label: Option<String>,
    /// Distinct concepts with a row under this collection.
    pub concepts: usize,
}

/// One row of the `concept_labels` view
/// ([`ros_madair_format::CONCEPT_LABELS_FILE`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptLabel {
    pub concept_id: String,
    pub collection_id: String,
    pub lang: String,
    /// `pref`, `alt`, `hidden`, `note`, or `collection`.
    pub kind: String,
    pub text: String,
    pub value_id: Option<String>,
    /// The parent in this collection; `None` for a top concept, a `collection`
    /// row, or where no layer states the tree.
    pub parent_id: Option<String>,
    pub depth: Option<i32>,
}

/// The outcome of an [`export_offline`]: where the per-layer slice landed and how big
/// each membership grade turned out — so the caller can report (and notice a capped
/// 2-hop) rather than guess.
pub struct ExportSummary {
    /// Per-layer slice dirs (base-first). [`DuckReader::open_layers`] accepts these,
    /// or — simpler — the slice ROOT (the export's `out_dir`) in their place; either
    /// way the whole slice is verified at open.
    pub layer_dirs: Vec<std::path::PathBuf>,
    /// The derived-provenance manifest written at the slice root (`<out>/manifest.json`):
    /// which snapshots it was carved from + the slice's own artifact hashes.
    pub manifest: std::path::PathBuf,
    /// Seed resources (the region).
    pub seed: usize,
    /// Full-grade 1-hop resources (queryable offline).
    pub hop1: usize,
    /// Reference-grade 2-hop resources actually written (after any cap).
    pub refs: usize,
    /// Whether the 2-hop was CAPPED (the raw reference set was larger than `hop2_ref_cap`).
    /// A `true` here is the hub-fan-out signal — the 2-hop reached a high-degree entity.
    pub refs_capped: bool,
    /// The slice's identity ([`ros_madair_format::attest::slice_id`] of its manifest).
    pub slice_id: String,
    /// Whether the slice manifest was signed (`<out>/attestations.json` written).
    pub signed: bool,
}

/// A chosen layer for an offline export: a REMOTE snapshot base URL (R2/S3, read via
/// httpfs) or a LOCAL snapshot dir (an already-provisioned head — the ON-DEVICE path,
/// no httpfs). An export's layers must be all-remote OR all-local (not mixed).
pub enum LayerSpec {
    Http(String),
    Local(std::path::PathBuf),
}

/// The chosen layers, opened for an export: the COMPOSED reader that resolves the
/// closure (cross-layer hops), plus one RAW reader per layer to excise from. Every
/// source is judged against `policy` exactly once per reader it backs — a remote
/// head's manifest and attestations are fetched once and both the composed and
/// the per-layer reader are built from that one judged copy.
fn open_specs(
    layers: &[LayerSpec],
    policy: &TrustPolicy,
) -> Result<(DuckReader, Vec<DuckReader>), DuckError> {
    let all_http = layers.iter().all(|l| matches!(l, LayerSpec::Http(_)));
    let all_local = layers.iter().all(|l| matches!(l, LayerSpec::Local(_)));
    if all_http {
        let (conn, spatial) = http_connection()?;
        let mut heads = Vec::with_capacity(layers.len());
        for l in layers {
            if let LayerSpec::Http(u) = l {
                heads.push(fetch_remote_head(&conn, u, policy)?);
            }
        }
        layers::admit_tier_gaps(
            policy,
            &layers::tier_gaps(
                &heads
                    .iter()
                    .map(|h| (h.trust.source.clone(), Some(&h.manifest)))
                    .collect::<Vec<_>>(),
            ),
        )?;
        let composed = DuckReader::from_remote_heads(conn, spatial, &heads)?;
        let mut each = Vec::with_capacity(heads.len());
        for head in &heads {
            let (conn, spatial) = http_connection()?;
            each.push(DuckReader::from_remote_head(conn, spatial, head)?);
        }
        Ok((composed, each))
    } else if all_local {
        let dirs: Vec<&Path> = layers
            .iter()
            .filter_map(|l| match l {
                LayerSpec::Local(p) => Some(p.as_path()),
                _ => None,
            })
            .collect();
        let composed = DuckReader::open_layers_with_policy(&dirs, policy)?;
        let mut each = Vec::with_capacity(dirs.len());
        for dir in &dirs {
            each.push(DuckReader::open_layers_with_policy(
                std::slice::from_ref(dir),
                policy,
            )?);
        }
        Ok((composed, each))
    } else {
        Err(DuckError::Compile(
            "export: layers must be all-remote or all-local (mixed not supported)".into(),
        ))
    }
}

/// Turn what a layer's reader established at open into the slice's record of that
/// source, plus the evidence files to carry: `(file name, bytes)`.
#[allow(clippy::type_complexity)]
fn source_record<'a>(
    trust: &'a LayerTrust,
    layer_dir: &str,
) -> Result<
    (
        ros_madair_format::SourceSnapshot,
        Vec<(&'static str, &'a [u8])>,
    ),
    DuckError,
> {
    use ros_madair_format as fmt;
    if trust.slice_root.is_some() {
        // A slice cut from a slice: record that and nothing more — the source
        // slice's own provenance (its sources, its device key) is not carried.
        return Ok((
            fmt::SourceSnapshot {
                url: trust.source.clone(),
                snapshot_id: trust.snapshot_id.clone(),
                trust: fmt::SOURCE_TRUST_SLICE.to_string(),
                signer_key_ids: Vec::new(),
                signers: Vec::new(),
                manifest_file: None,
                attestations_file: None,
            },
            Vec::new(),
        ));
    }
    let state = match (&trust.manifest, &trust.trust) {
        (_, HeadTrust::Slice { .. }) => fmt::SOURCE_TRUST_SLICE, // (slice_root is set; unreachable)
        (_, HeadTrust::Failed { reason }) => {
            // Unreachable through the openers (every policy refuses `Failed`), but a
            // slice must never be cut from one whatever happens upstream.
            return Err(DuckError::Compile(format!(
                "export: source {} failed verification — {reason}",
                trust.source
            )));
        }
        (ManifestStatus::Present, HeadTrust::Verified { .. }) => fmt::SOURCE_TRUST_VERIFIED,
        (ManifestStatus::Present, HeadTrust::Unsigned) => fmt::SOURCE_TRUST_UNSIGNED,
        (_, _) => fmt::SOURCE_TRUST_NO_MANIFEST,
    };
    let mut evidence = Vec::new();
    let mut manifest_file = None;
    let mut attestations_file = None;
    if let Some(bytes) = trust.manifest_bytes() {
        evidence.push((fmt::SOURCE_MANIFEST_FILE, bytes));
        manifest_file = Some(format!("{layer_dir}/{}", fmt::SOURCE_MANIFEST_FILE));
        if let Some(bytes) = trust.attestations_bytes() {
            evidence.push((fmt::SOURCE_ATTESTATIONS_FILE, bytes));
            attestations_file = Some(format!("{layer_dir}/{}", fmt::SOURCE_ATTESTATIONS_FILE));
        }
    }
    Ok((
        fmt::SourceSnapshot {
            url: trust.source.clone(),
            snapshot_id: trust.snapshot_id.clone(),
            trust: state.to_string(),
            signer_key_ids: trust.signer_key_ids(),
            signers: trust.signers.iter().map(|k| k.multibase()).collect(),
            manifest_file,
            attestations_file,
        },
        evidence,
    ))
}

/// Remove what a PREVIOUS export left in a slice layer dir — its `*.parquet`
/// stores and carried source evidence — so the directory holds exactly what this
/// export lists. (A store the new slice does not carry would otherwise linger,
/// unlisted, where the reader's globs still find it.)
fn clear_slice_layer_dir(dir: &Path) -> Result<(), DuckError> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(()); // not there yet
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let ours = ros_madair_format::verify::is_data_file(name)
            || name == ros_madair_format::SOURCE_MANIFEST_FILE
            || name == ros_madair_format::SOURCE_ATTESTATIONS_FILE;
        if ours && path.is_file() {
            std::fs::remove_file(&path).map_err(|e| {
                DuckError::Compile(format!("export: clear stale {}: {e}", path.display()))
            })?;
        }
    }
    Ok(())
}

/// Export a self-contained OFFLINE slice from the chosen alizarin [`LayerSpec`]s — REMOTE
/// (R2 over httpfs) or LOCAL (already-provisioned heads, no httpfs, the ON-DEVICE path).
/// A region around a point (`bbox`), the queryable 1-hop, and OPTIONALLY the 2-hop as
/// linkable references. The closure is resolved over the COMPOSED layers (a hop crosses
/// layers), then each layer's RAW rows are excised into its own `layer-<i>/` sub-dir — so
/// [`DuckReader::open_layers`] re-composes the slice DYNAMICALLY offline rather than
/// flattening it (keeping the open/closed boundary). Writes a derived-provenance manifest.
///
/// Sources are judged under the default (permissive) [`TrustPolicy`] — a source that
/// FAILS verification is refused, an unsigned one is cut and recorded as unsigned; see
/// [`export_offline_layers_with_policy`] to require signed/pinned sources, and
/// [`ros_madair_format::DerivedManifest`] for what the slice records and proves.
///
/// `hop2_ref_cap` DEFAULT `0` (recommended): the 2-hop rides free as DISPLAY in the
/// full-grade 1-hop tiles' `__cache` (cache-ON heads) — no edge expansion, no fan-out.
/// `> 0` opts into reference-grade 2-hop ENTITIES via a `neighbours(hop1)` expansion,
/// which **fans out through a hub** — the cap bounds it and [`ExportSummary::refs_capped`]
/// reports when it bit.
pub fn export_offline_layers(
    layers: &[LayerSpec],
    bbox: [f64; 4],
    seed_limit: usize,
    hop2_ref_cap: usize,
    out_dir: &Path,
) -> Result<ExportSummary, DuckError> {
    export_offline_layers_with_policy(
        layers,
        bbox,
        seed_limit,
        hop2_ref_cap,
        out_dir,
        &TrustPolicy::default(),
    )
}

/// [`export_offline_layers`] under an explicit [`TrustPolicy`], applied to every
/// source BEFORE anything is cut: a source the policy does not accept (always:
/// one that fails verification) refuses the whole export and nothing is written.
///
/// For each source the slice then records what was verified — trust state, signer
/// keys, and the `snapshot_id` of the manifest that was judged — and carries that
/// manifest and its attestations as `layer-<i>/source-manifest.json` /
/// `source-attestations.json`, listed and hashed with the layer's other files. A
/// remote source's manifest and attestations are fetched once; the reader the rows
/// are excised from is built from that same judged copy. Files a previous export
/// left in a `layer-<i>/` dir (`*.parquet`, the evidence files) are removed first.
///
/// The slice manifest is NOT signed by this function (the slice then verifies as
/// `Unsigned` at best); use [`export_offline_layers_signed`] to sign it with the
/// device key. See [`ros_madair_format::DerivedManifest`] for exactly what a slice
/// does and does not prove.
pub fn export_offline_layers_with_policy(
    layers: &[LayerSpec],
    bbox: [f64; 4],
    seed_limit: usize,
    hop2_ref_cap: usize,
    out_dir: &Path,
    policy: &TrustPolicy,
) -> Result<ExportSummary, DuckError> {
    export_impl(
        layers,
        bbox,
        seed_limit,
        hop2_ref_cap,
        out_dir,
        policy,
        None,
    )
}

/// [`export_offline_layers_with_policy`], then SIGN the slice: `signer` (the
/// device identity — `ros_madair_emit::SigningIdentity` implements
/// [`SliceSigner`]) signs the slice manifest's
/// [`slice_id`](ros_madair_format::attest::slice_id) in the distinct slice role
/// and the bundle is written to `<out_dir>/attestations.json`. The slice then
/// verifies as [`HeadTrust::Slice`] by that key — never as `Verified`; see that
/// state for what it proves. (An already-written unsigned slice can equally be
/// signed in place with `ros_madair_emit::sign_slice`.)
pub fn export_offline_layers_signed(
    layers: &[LayerSpec],
    bbox: [f64; 4],
    seed_limit: usize,
    hop2_ref_cap: usize,
    out_dir: &Path,
    policy: &TrustPolicy,
    signer: &dyn SliceSigner,
) -> Result<ExportSummary, DuckError> {
    export_impl(
        layers,
        bbox,
        seed_limit,
        hop2_ref_cap,
        out_dir,
        policy,
        Some(signer),
    )
}

fn export_impl(
    layers: &[LayerSpec],
    bbox: [f64; 4],
    seed_limit: usize,
    hop2_ref_cap: usize,
    out_dir: &Path,
    policy: &TrustPolicy,
    signer: Option<&dyn SliceSigner>,
) -> Result<ExportSummary, DuckError> {
    if layers.is_empty() {
        return Err(DuckError::Compile("export_offline: no layers".into()));
    }
    // 1. judge + open the chosen layers, and resolve the closure (cross-layer hops).
    let (composed, each) = open_specs(layers, policy)?;
    let seed = composed.ids_in_bbox(bbox, seed_limit)?;
    let hop1 = composed.neighbours(&seed)?;
    let mut closure: Vec<String> = seed.iter().chain(hop1.iter()).cloned().collect();
    closure.sort();
    closure.dedup();
    let (refs, refs_capped): (Vec<String>, bool) = if hop2_ref_cap > 0 {
        let full: std::collections::HashSet<&String> = closure.iter().collect();
        let mut r: Vec<String> = composed
            .neighbours(&hop1)?
            .into_iter()
            .filter(|id| !full.contains(id))
            .collect();
        r.sort();
        r.dedup();
        let capped = r.len() > hop2_ref_cap;
        r.truncate(hop2_ref_cap);
        (r, capped)
    } else {
        (Vec::new(), false)
    };
    // 2. excise each layer's RAW rows into its own sub-dir; collect hashes + provenance.
    let mut layer_dirs = Vec::new();
    let mut slice_layers = Vec::new();
    let mut derived_from = Vec::new();
    for (i, layer) in each.iter().enumerate() {
        let dir_name = format!("layer-{i}");
        let dir = out_dir.join(&dir_name);
        let trust = layer.layer_trust().first().ok_or_else(|| {
            DuckError::Compile("export: a source layer was opened without a trust record".into())
        })?;
        let (source, evidence) = source_record(trust, &dir_name)?;
        clear_slice_layer_dir(&dir)?;
        let mut written = layer.excise(&closure, &refs, Some(bbox), &dir, "slice")?;
        for (name, bytes) in evidence {
            let path = dir.join(name);
            std::fs::write(&path, bytes)
                .map_err(|e| DuckError::Compile(format!("write {}: {e}", path.display())))?;
            written.push(path);
        }
        let mut artifacts = Vec::new();
        for p in &written {
            let bytes = std::fs::read(p)
                .map_err(|e| DuckError::Compile(format!("hash {}: {e}", p.display())))?;
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            artifacts.push(ros_madair_format::ArtifactEntry::hashed(name, &bytes));
        }
        slice_layers.push(ros_madair_format::SliceLayer {
            dir: dir_name,
            artifacts,
            // The source's mode travels with the slice (absent = edit).
            compose: layer
                .layer_compose
                .first()
                .filter(|c| **c != ros_madair_format::LayerCompose::default())
                .cloned(),
        });
        derived_from.push(source);
        layer_dirs.push(dir);
    }
    // 3. the derived-provenance manifest at the slice root, signed if a signer was given.
    let manifest = ros_madair_format::DerivedManifest {
        format_version: ros_madair_format::FORMAT_VERSION,
        kind: ros_madair_format::SLICE_KIND.to_string(),
        derived_from,
        region: Some(bbox),
        seed_limit: seed_limit as u64,
        hop2_ref_cap: hop2_ref_cap as u64,
        layers: slice_layers,
    };
    let manifest_path = out_dir.join("manifest.json");
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| DuckError::Compile(format!("serialize slice manifest: {e}")))?;
    std::fs::write(&manifest_path, &json)
        .map_err(|e| DuckError::Compile(format!("write slice manifest: {e}")))?;
    // The signature binds the EXACT bytes just written. Without a signer, a
    // signature left by a previous export into this directory is removed — it is
    // for a different manifest and would make this slice fail verification.
    let slice_id = ros_madair_format::attest::slice_id(json.as_bytes());
    let attestations_path = out_dir.join("attestations.json");
    match signer {
        Some(signer) => {
            let bundle = signer
                .sign_slice(&slice_id, "offline-slice")
                .map_err(|e| DuckError::Compile(format!("sign slice: {e}")))?;
            let bytes = serde_json::to_vec_pretty(&bundle)
                .map_err(|e| DuckError::Compile(format!("serialize slice attestations: {e}")))?;
            std::fs::write(&attestations_path, bytes)
                .map_err(|e| DuckError::Compile(format!("write slice attestations: {e}")))?;
        }
        None => {
            if attestations_path.exists() {
                std::fs::remove_file(&attestations_path).map_err(|e| {
                    DuckError::Compile(format!("remove stale slice attestations: {e}"))
                })?;
            }
        }
    }
    Ok(ExportSummary {
        layer_dirs,
        manifest: manifest_path,
        seed: seed.len(),
        hop1: hop1.len(),
        refs: refs.len(),
        refs_capped,
        slice_id,
        signed: signer.is_some(),
    })
}

/// [`export_offline_layers`] over REMOTE (R2) layer base URLs — the desktop/browser path.
/// Export a self-contained OFFLINE slice of a remote, LAYERED corpus:
/// `export_offline(layers, bbox, seed_limit, hop2_ref_cap, out)` — a region around a
/// point (`bbox`), the queryable 1-hop, and OPTIONALLY the 2-hop as linkable references,
/// from ONLY the chosen `layer_urls`. The closure is resolved over the COMPOSED layers
/// (so a hop crosses layers — a seed building in the base reaches a keyholder in an
/// overlay), then each layer's RAW rows are excised into its own `layer-<i>/` sub-dir —
/// so [`DuckReader::open_layers`] re-composes the slice DYNAMICALLY offline rather than
/// flattening it (which would collapse the open/closed boundary).
///
/// **`hop2_ref_cap` — the 2-hop policy. The DEFAULT is `0`**, and it is the recommended
/// one: the 2-hop then comes for free as DISPLAY from the alizarin `__cache` /
/// `render_summary` already embedded in the full-grade 1-hop tiles — no edge expansion,
/// no fan-out. **This requires the corpus to have been emitted with `populate_caches`**;
/// a cache-light corpus (e.g. the current R2 `aonach763k`) carries no linked-resource
/// cache, so `0` yields no 2-hop — re-emit with caches to get it.
///
/// `hop2_ref_cap > 0` is the OPT-IN for a 2-hop you can independently tap-through /
/// map offline (reference-grade entities, not just cached display). It does a real
/// `neighbours(hop1)` expansion, which **fans out through a hub** (a shared Ward / org /
/// insurer the 1-hop links to) to tens of thousands — the cap bounds it and
/// [`ExportSummary::refs_capped`] reports when it bit (rather than silently truncating).
/// A high-degree hub should really be EXCLUDED from this expansion, not just capped.
pub fn export_offline(
    layer_urls: &[&str],
    bbox: [f64; 4],
    seed_limit: usize,
    hop2_ref_cap: usize,
    out_dir: &Path,
) -> Result<ExportSummary, DuckError> {
    let specs: Vec<LayerSpec> = layer_urls
        .iter()
        .map(|u| LayerSpec::Http(u.to_string()))
        .collect();
    export_offline_layers(&specs, bbox, seed_limit, hop2_ref_cap, out_dir)
}

/// A `read_parquet()` table-source over a LOCAL glob — the per-layer source the
/// composition helpers (`shadow_set_union`/`ranked_union`) interpolate as `FROM {src}`.
fn local_src(glob: &str) -> String {
    format!("read_parquet('{}')", sql_lit(glob))
}

/// A `read_parquet([...])` table-source over an explicit URL list (a REMOTE layer):
/// httpfs cannot glob plain HTTP, so the partition/model files are named explicitly.
/// `hive` recovers `nodegroup_id` for the partitioned tiles; `union_by_name` lets a
/// layer's several model files coexist in one source.
fn url_src(urls: &[String], hive: bool) -> String {
    let list = urls
        .iter()
        .map(|u| format!("'{}'", sql_lit(u)))
        .collect::<Vec<_>>()
        .join(", ");
    let opts = if hive {
        ", hive_partitioning=true, union_by_name=true"
    } else {
        ", union_by_name=true"
    };
    format!("read_parquet([{list}]{opts})")
}

/// Union per-layer sources tagged with their precedence rank `_layer` (base-first,
/// higher wins). Used for the DFS-interval concept catalog, where the winner is
/// picked by a `QUALIFY row_number() … ORDER BY _layer DESC` window.
fn ranked_union(layers: &[(usize, String)]) -> String {
    layers
        .iter()
        .map(|(i, src)| format!("SELECT *, {i} AS _layer FROM {src}"))
        .collect::<Vec<_>>()
        .join("\nUNION ALL BY NAME\n")
}

/// The width of one band of DFS numbers in the layered `concepts` view (see
/// [`layered_concepts_select`]): a band's intervals are shifted by
/// `lowest layer index of the band * CATALOG_LAYER_STRIDE`. Far above any
/// catalogue's row count.
const CATALOG_LAYER_STRIDE: i64 = 1 << 40;

/// One layer's place in the composed catalogue: the band it belongs to, named
/// by the band's lowest and highest layer index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CatalogBand {
    lo: usize,
    hi: usize,
}

/// Group the catalogue layers into **bands**: sets of layers whose catalogues
/// share ONE numbering of DFS intervals. Returned in the order of `layers`.
///
/// A catalogue's intervals mean something only beside others of the same
/// numbering. Layers cut from one vocabulary share it — a tiered head's
/// catalogue is a row-subset of the full vocabulary's, intervals untouched
/// (`ros-madair-emit`'s `tiervocab`), and a stack of such heads is the normal
/// deployment — and must compose as one: a concept only head A lists is below a
/// root both heads list, whichever head's copy of the root is on top. Layers
/// that number differently (an overlay that restates the vocabulary its own
/// way, or lists only concepts of its own) must NOT be compared, or a concept
/// is "contained" by coincidence of two counters.
///
/// The catalogue file does not say which numbering it uses, so it is decided
/// here, at open, by comparing the files. Two layers **agree** when they list
/// at least one concept in common and, for EVERY concept in common, one
/// layer's set of `(dfs_enter, dfs_leave)` rows is a subset of the other's (a
/// tier may keep fewer of a shared concept's rows than the full head). They
/// **conflict** when some concept in common fails that. With no concept in
/// common they are neither. Bottom-up, a layer joins the most recent band in
/// which it agrees with at least one layer and conflicts with none; otherwise
/// it starts a band.
///
/// Why "no concept in common" may stay apart: an emitter-written catalogue
/// carries every kept concept's ancestors itself, so two layers that share no
/// concept have no containment between them to lose.
///
/// The limit: agreement is observed, not declared. Two unrelated numberings
/// that happen to give every concept they share identical intervals are taken
/// for one — possible when they share very few concepts (one top-level concept
/// numbered `[0,0]` in both, say). A fingerprint of the numbering written by
/// the emitter would decide it outright; it would also change every head's
/// catalogue bytes.
///
/// `staged` is a relation holding every layer's rows with its `_layer` (see
/// [`register_layered_concepts`], which only calls this for two or more
/// catalogue layers).
fn catalog_bands(
    conn: &Connection,
    order: &[usize],
    staged: &str,
) -> Result<HashMap<usize, CatalogBand>, DuckError> {
    // Per pair of layers with a concept in common: for how many of the
    // concepts they share neither row set contains the other.
    let sql = format!(
        "WITH r AS (SELECT DISTINCT _layer, concept_id, dfs_enter, dfs_leave FROM {staged}), \
         n AS (SELECT _layer, concept_id, count(*) AS n FROM r GROUP BY ALL), \
         pc AS (SELECT a._layer AS i, b._layer AS j, a.concept_id, a.n AS ni, b.n AS nj \
                FROM n a JOIN n b ON a.concept_id = b.concept_id AND a._layer < b._layer), \
         m AS (SELECT a._layer AS i, b._layer AS j, a.concept_id, count(*) AS k \
               FROM r a JOIN r b ON a.concept_id = b.concept_id AND a.dfs_enter = b.dfs_enter \
                AND a.dfs_leave = b.dfs_leave AND a._layer < b._layer GROUP BY ALL) \
         SELECT pc.i, pc.j, \
                count(*) FILTER (WHERE coalesce(m.k, 0) < least(pc.ni, pc.nj)) AS conflicts \
         FROM pc LEFT JOIN m ON m.i = pc.i AND m.j = pc.j AND m.concept_id = pc.concept_id \
         GROUP BY pc.i, pc.j"
    );
    // (lower, higher) -> whether a pair with a concept in common conflicts.
    let mut pairs: HashMap<(usize, usize), bool> = HashMap::new();
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (i, j, conflicts) = row?;
        pairs.insert((i as usize, j as usize), conflicts > 0);
    }
    Ok(order
        .iter()
        .copied()
        .zip(group_catalog_bands(order, &pairs))
        .collect())
}

/// The grouping rule of [`catalog_bands`], on its own: `order` is the layer
/// indices ascending, `pairs` says for each pair with a concept in common
/// whether it conflicts. Returns each layer's band, in `order`.
fn group_catalog_bands(order: &[usize], pairs: &HashMap<(usize, usize), bool>) -> Vec<CatalogBand> {
    let mut bands: Vec<Vec<usize>> = Vec::new();
    for &layer in order {
        let joined = bands.iter().rposition(|band| {
            let rel = |m: &usize| pairs.get(&(*m, layer)).copied();
            band.iter().any(|m| rel(m) == Some(false)) && !band.iter().any(|m| rel(m) == Some(true))
        });
        match joined {
            Some(b) => bands[b].push(layer),
            None => bands.push(vec![layer]),
        }
    }
    order
        .iter()
        .map(|layer| {
            let band = bands
                .iter()
                .find(|b| b.contains(layer))
                .expect("every layer is in a band");
            CatalogBand {
                lo: band[0],
                hi: *band.last().expect("non-empty"),
            }
        })
        .collect()
}

/// Register the layered `concepts` relation: the concept catalogues of the
/// layers that carry one, composed. `layers` is `(layer index, source)` for
/// each such layer.
///
/// **Within a band** ([`catalog_bands`]: layers of one numbering) a concept's
/// rows are the UNION of the band's layers' rows for it, each
/// `(dfs_enter, dfs_leave)` once — a concept that two collections share has a
/// row in each, and a tiered head may hold only some of them. The row kept for
/// an interval (its `value_ids`) is the topmost layer's; the `label` on every
/// row of the concept is the topmost layer's that lists the concept, so a later
/// layer correcting a label wins.
///
/// **Between bands** the topmost wins per `concept_id`, with its whole row
/// set: the band whose highest layer is higher supplies ALL of the concept's
/// rows (and its label), and a lower band's rows for it are dropped.
///
/// **Numberings do not mix.** Each band's intervals are shifted into a range
/// of their own (`+ lowest layer of the band * CATALOG_LAYER_STRIDE`; a band
/// that includes the base layer is unshifted): containment holds only between
/// rows of one band, with no change to the SQL that tests it, and the order
/// within a band is kept.
///
/// **The limit this leaves.** Hierarchy across bands is not composed. If an
/// overlay's catalogue restates a concept under its own numbering but not the
/// concept's ancestors, that concept is no longer below the base's ancestors
/// (a miss, never a false match); if it restates a shared concept in only one
/// of its collections, the other collection's interval is gone with the base
/// rows it replaced. A renumbering overlay catalogue is safe when it is
/// self-contained for what it restates — whole collections, with every
/// collection its concepts belong to — or lists only concepts the base does not
/// have. A labels-only overlay (`concept_labels.parquet`, no catalogue) never
/// touches this relation. `tests/shared_concepts.rs` and `tests/tier_stack.rs`
/// pin each case.
///
/// **A view for one catalogue, a table for several.** With ONE catalogue layer
/// (the common case) nothing is compared and nothing is read at open:
/// `concepts` is a view of that file, as it always was. With several, the
/// catalogues have to be read to decide the bands, so they are read once, in
/// full, and the composed result is kept as a temporary table: a query then
/// reads the composed rows instead of re-reading and re-composing every layer's
/// file each time it names `concepts`. The catalogue is small (a row per
/// concept per collection) and a reader's files do not change under it. Called
/// after the layers are verified, like every other read of them.
fn register_layered_concepts(
    conn: &Connection,
    layers: &[(usize, String)],
) -> Result<(), DuckError> {
    if let [(layer, src)] = layers {
        conn.execute_batch(&format!(
            "CREATE VIEW concepts AS {};",
            layered_concepts_select(
                &format!(
                    "(SELECT *, {layer} AS _layer, {layer} AS _lo, {layer} AS _hi FROM {src})"
                ),
                false
            )
        ))?;
        return Ok(());
    }
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE _rm_catalog_layers AS \
         SELECT concept_id, dfs_enter, dfs_leave, label, value_ids, _layer FROM ({});",
        ranked_union(layers)
    ))?;
    let mut order: Vec<usize> = layers.iter().map(|(rank, _)| *rank).collect();
    order.sort_unstable();
    let bands = catalog_bands(conn, &order, "_rm_catalog_layers")?;
    let case = |pick: fn(&CatalogBand) -> usize| {
        let arms: String = order
            .iter()
            .map(|l| format!(" WHEN {l} THEN {}", pick(&bands[l])))
            .collect();
        format!("CASE _layer{arms} END")
    };
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE concepts AS SELECT * FROM ({}) ORDER BY dfs_enter, concept_id; \
         DROP TABLE _rm_catalog_layers;",
        layered_concepts_select(
            &format!(
                "(SELECT *, {} AS _lo, {} AS _hi FROM _rm_catalog_layers)",
                case(|b| b.lo),
                case(|b| b.hi)
            ),
            bands.values().any(|b| b.lo != b.hi)
        )
    ))?;
    Ok(())
}

/// The composing `SELECT` of [`register_layered_concepts`] over `rows`: every
/// layer's catalogue rows with `_layer` and its band's `_lo` / `_hi`. `shared`
/// says some band holds more than one layer.
///
/// **Why `rank()`.** It keeps every row tied on the top band, where the
/// `row_number()` this replaces kept one. The equivalent
/// `max(…) OVER (PARTITION BY concept_id)` comparison gives the same rows but,
/// in a VIEW, a worse plan for whatever joins it: measured on a 5,563-concept
/// catalogue, a roll-up facet took ~4x longer (the planner no longer treats
/// the view as filtered), while `rank() … = 1` plans as `row_number() … = 1`
/// did. The union's two further windows are only written when a band needs
/// them, and then only run once, at open.
fn layered_concepts_select(rows: &str, shared: bool) -> String {
    let shifted = format!(
        "dfs_enter + _lo * {CATALOG_LAYER_STRIDE} AS dfs_enter, \
         dfs_leave + _lo * {CATALOG_LAYER_STRIDE} AS dfs_leave"
    );
    let top_band = "rank() OVER (PARTITION BY concept_id ORDER BY _hi DESC) = 1";
    if !shared {
        return format!(
            "SELECT concept_id, {shifted}, label, value_ids FROM {rows} QUALIFY {top_band}"
        );
    }
    format!(
        "SELECT concept_id, {shifted}, \
                first_value(label) OVER (PARTITION BY concept_id, _hi ORDER BY _layer DESC, label) AS label, \
                value_ids FROM {rows} \
         QUALIFY {top_band} \
             AND row_number() OVER (PARTITION BY concept_id, _hi, dfs_enter, dfs_leave \
                                    ORDER BY _layer DESC) = 1"
    )
}

/// Open a layer dir as a `DuckReader` (tiles glob + optional concept catalog).
/// For a per-layer filename pattern, the `(rank, source)` of the layers that
/// actually contain matching files — so the composed view never `read_parquet`s
/// a zero-match glob (which errors at bind). Rank = the layer's index in `dirs`;
/// source is the `read_parquet('glob')` expression the composition interpolates.
fn layers_with(conn: &Connection, dirs: &[&Path], pattern: &str) -> Vec<(usize, String)> {
    dirs.iter()
        .enumerate()
        .filter_map(|(i, d)| {
            let glob = format!("{}/{}", d.display(), pattern);
            let n: i64 = conn
                .query_row(
                    &format!("SELECT count(*) FROM glob('{}')", sql_lit(&glob)),
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            (n > 0).then_some((i, local_src(&glob)))
        })
        .collect()
}

/// The files a glob matches, sorted.
fn glob_files(conn: &Connection, glob: &str) -> Vec<String> {
    conn.prepare(&format!(
        "SELECT file FROM glob('{}') ORDER BY file",
        sql_lit(glob)
    ))
    .and_then(|mut stmt| {
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect()
    })
    .unwrap_or_default()
}

/// A `read_parquet([...])` table-source over an explicit list of LOCAL files
/// (a layer's files of one store, less some of them).
fn file_src(files: &[String]) -> String {
    format!(
        "read_parquet([{}], union_by_name=true)",
        files
            .iter()
            .map(|f| format!("'{}'", sql_lit(f)))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// The composition stack of a reader: each layer's declaration (`compose`, in
/// stack order; a missing entry = edit) over the `(rank, source)` of the layers
/// that have tiles.
fn layer_stack(
    compose: &[ros_madair_format::LayerCompose],
    tiles: &[(usize, String)],
) -> ros_madair_compile::layering::Stack {
    let n = compose
        .len()
        .max(tiles.iter().map(|(r, _)| r + 1).max().unwrap_or(0));
    ros_madair_compile::layering::Stack::new(
        (0..n)
            .map(|rank| ros_madair_compile::layering::Layer {
                rank,
                compose: compose.get(rank).cloned().unwrap_or_default(),
                tiles: tiles
                    .iter()
                    .find(|(r, _)| *r == rank)
                    .map(|(_, src)| src.clone()),
            })
            .collect(),
    )
}

/// [`shadow_set_union`] for a store DERIVED from tiles in a stack of EDIT
/// layers (the tests' name for it).
#[cfg(test)]
fn shadow_set_union_under(
    layers: &[(usize, String)],
    keys: &[&str; 2],
    cols: &str,
    tiles: &[(usize, String)],
) -> String {
    ros_madair_compile::layering::Stack::edit(tiles).derived_select(
        layers,
        ros_madair_compile::layering::StoreKeys {
            resource: keys[0],
            nodegroup: keys[1],
            tile: None,
        },
        cols,
    )
}

fn open_layer(dir: &Path) -> Result<DuckReader, DuckError> {
    let glob = format!("{}/tiles_*.parquet", dir.display());
    let mut duck = DuckReader::open_with(&glob, SpatialSource::None)?;
    let catalog = dir.join("concept_catalog.parquet");
    if catalog.is_file() {
        duck = duck.with_catalog(&catalog.to_string_lossy())?;
    }
    // The one layer's declaration, for `hydrate_layers` to compose by.
    duck.layer_compose = vec![dir_compose(dir)];
    Ok(duck)
}

/// Run `f` against a layer's `DuckReader`, opened ONCE and pooled for reuse across
/// hydrates. Opening a DuckDB per layer was the dominant per-entry cost (~75ms each,
/// and every layer is opened on every entry open); a resource's tiles are a query,
/// not a reason to re-open. `resource_tiles`/`concept_labels` take `&self`, so one
/// pooled reader serves every query.
///
/// The pool is **per-dir locked**: the GLOBAL lock is held only to get-or-insert the
/// per-dir slot (O(1), no I/O), then released; the slow `open_layer` and the query
/// closure `f` run under the slot's **own** lock. So queries on *different* layers run
/// fully concurrently, and a cold open (or a mass prewarm) blocks only its own dir —
/// not every other read process-wide. Same-dir calls still serialize, which is required
/// (`duckdb::Connection` is `Send` but `!Sync`).
fn with_layer<T>(
    dir: &Path,
    f: impl FnOnce(&DuckReader) -> Result<T, DuckError>,
) -> Result<T, DuckError> {
    use std::sync::{Arc, Mutex, OnceLock};
    type Slot = Arc<Mutex<Option<DuckReader>>>;
    static POOL: OnceLock<Mutex<HashMap<std::path::PathBuf, Slot>>> = OnceLock::new();
    // Global lock: get-or-insert this dir's slot, then drop the lock immediately.
    let slot: Slot = {
        let mut pool = POOL
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .expect("layer reader pool poisoned");
        pool.entry(dir.to_path_buf()).or_default().clone()
    };
    // Per-dir lock: open (if cold) and query here. On open failure the slot stays
    // `None`, so the next call retries rather than caching a broken reader.
    let mut guard = slot.lock().expect("layer reader slot poisoned");
    if guard.is_none() {
        *guard = Some(open_layer(dir)?);
    }
    f(guard.as_ref().expect("just opened"))
}

/// The merged concept-label map for a layer set, cached. Concept labels are stable
/// for a given set of installed layers (they do not change per resource), and
/// reading every layer's full `concept_catalog.parquet` on every hydrate was ~half
/// the per-entry cost. Build once per dir set (base-first fold, topmost wins), then
/// reuse. Keyed by the dir set; a layer install/uninstall changes the set and
/// rebuilds.
fn cached_concept_labels(
    dirs: &[&Path],
) -> Result<std::sync::Arc<HashMap<String, String>>, DuckError> {
    use std::sync::{Arc, Mutex, OnceLock};
    // Dir-set key → the merged, shared concept-label map for that layer set.
    type ConceptLabelCache = HashMap<String, Arc<HashMap<String, String>>>;
    static CACHE: OnceLock<Mutex<ConceptLabelCache>> = OnceLock::new();
    let key = dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    {
        let cache = CACHE
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .expect("concept-label cache poisoned");
        if let Some(l) = cache.get(&key) {
            return Ok(l.clone());
        }
    }
    let mut labels = HashMap::new();
    for dir in dirs {
        labels.extend(with_layer(dir, |r| r.concept_labels())?);
    }
    let arc = Arc::new(labels);
    CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .expect("concept-label cache poisoned")
        .insert(key, arc.clone());
    Ok(arc)
}

/// Pre-open + pool every layer's `DuckReader` and build the concept-label cache,
/// so the FIRST hydrate does not pay the ~75ms/layer DuckDB open cost. Call once
/// after the layer set is known (ideally off the UI thread). Idempotent: a warmed
/// layer is skipped by the pool. Errors on individual layers are swallowed - a bad
/// layer just isn't pre-warmed and pays its open on first use.
pub fn prewarm(dirs: &[&Path]) {
    for dir in dirs {
        let _ = with_layer(dir, |_| Ok(()));
    }
    let _ = cached_concept_labels(dirs);
}

/// `cited_by` across a layer set: every resource (in any layer) that links to
/// `target` through node `node_id`, unioned + deduped. Pooled reader reuse. The
/// parquet counterpart of the app's sqlite `Layers::cited_by` path.
pub fn cited_by(dirs: &[&Path], node_id: &str, target: &str) -> Result<Vec<String>, DuckError> {
    let mut ids = Vec::new();
    for dir in dirs {
        ids.append(&mut with_layer(dir, |r| r.cited_by(node_id, target))?);
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// `descriptors` across a layer set (pooled reader reuse), first-wins per uri to
/// match the app's `v2_descriptors` composition (base-first order, earliest layer
/// keeps the name). The pooled counterpart of iterating `DuckReader::open_with`
/// per dir + calling the `descriptors` method - so the enrichment path (cognate /
/// example / placename display names) reuses the warm pool instead of cold-opening
/// every layer on every entry.
pub fn descriptors(dirs: &[&Path], uris: &[String]) -> Result<HashMap<String, String>, DuckError> {
    let mut out: HashMap<String, String> = HashMap::new();
    for dir in dirs {
        for (uri, name) in with_layer(dir, |r| r.descriptors(uris))? {
            out.entry(uri).or_insert(name);
        }
    }
    Ok(out)
}

/// The merged concept-label map for a layer set (pooled + cached) - the public
/// entry point for the app's `v2_closure`. It hits the SAME reader pool and label
/// cache the hydrate path warms, so after `prewarm` it is a cache hit rather than a
/// fresh per-layer `concept_catalog.parquet` read (which was ~2s cold across the
/// full stack). Base-first fold, topmost label wins - as the sqlite insert did.
pub fn concept_labels(dirs: &[&Path]) -> Result<HashMap<String, String>, DuckError> {
    Ok((*cached_concept_labels(dirs)?).clone())
}

/// Multi-layer composed hydration from Parquet. Gathers a resource's tiles from
/// every layer that has it, composes them by each layer's DECLARED mode
/// (`manifest.compose`, read from the layer directory — or, for a slice's
/// `layer-<i>` directory, from the slice manifest beside it; none = edit), folds
/// concept labels base-first (topmost label wins on overwrite), and hydrates.
/// `dirs` is base-first (the app's composition order).
///
/// The composition is [`ros_madair_format::compose_resource_tiles`], the rule
/// the layered query views apply, so this tree and a query over
/// `DuckReader::open_layers(dirs)` agree. A CONTRIBUTING layer composes as
/// alizarin's `compose_resource_across_layers` does, by the cardinalities its
/// manifest records — not `graph`'s.
///
/// **Changed behaviour.** This function used to compose EVERY stack with
/// alizarin's `merge_resources` + `unify_cardinality_one_tiles`, so a stack of
/// undeclared (edit) layers rendered a cardinality-n list as the union of the
/// layers while every query saw only the topmost layer's tiles. It now renders
/// what the queries see. A consumer that wants the union declares the upper
/// layer contributing (`--compose contribute`).
pub fn hydrate_layers(
    dirs: &[&Path],
    uuid: &str,
    graph: &alizarin_core::LayeredGraph,
    languages: &[&str],
    layer_ids: Option<&[String]>,
    registry: &alizarin_core::FunctionsRegistry,
) -> Result<serde_json::Value, DuckError> {
    // Perf instrumentation: RM_HYDRATE_PERF=1 logs per-phase timings to stderr
    // (RustStdoutStderr in logcat). Zero cost when unset.
    let perf = std::env::var_os("RM_HYDRATE_PERF").is_some();
    let t0 = std::time::Instant::now();
    macro_rules! mark {
        ($label:expr) => {
            if perf {
                eprintln!(
                    "[perf] hydrate {:<8} {:>5}ms",
                    $label,
                    t0.elapsed().as_millis()
                );
            }
        };
    }

    // Tiles: topmost first (rev of base-first `dirs`). Capture, in the SAME pass,
    // which layers actually carried tiles for this resource - that IS the
    // membership set the compute-tiles hook needs, so we never re-open + re-query
    // the layers just to test membership.
    let mut stack: Vec<(ros_madair_format::LayerCompose, Vec<StaticTile>)> = Vec::new();
    let mut present_ids: Vec<&str> = Vec::new();
    for (i, dir) in dirs.iter().enumerate() {
        let (tiles, compose) = with_layer(dir, |r| {
            Ok((
                r.resource_tiles(uuid)?,
                r.layer_compose.first().cloned().unwrap_or_default(),
            ))
        })?;
        if tiles.is_empty() {
            continue;
        }
        if let Some(ids) = layer_ids {
            if let Some(id) = ids.get(i) {
                present_ids.push(id.as_str());
            }
        }
        stack.push((compose, tiles));
    }
    if stack.is_empty() {
        return Err(DuckError::Compile(format!("resource {uuid} in no layer")));
    }
    mark!("gather");
    // Compose by each layer's DECLARED mode (`manifest.compose`; none = edit):
    // the rule the layered query views apply, so the tree rendered here and a
    // query over the same stack see the same tiles. (This function used to
    // compose every stack as alizarin does, whatever the views did.)
    let mut tiles = compose_static_tiles(
        uuid,
        stack
            .iter_mut()
            .map(|(c, t)| (&*c, std::mem::take(t)))
            .collect(),
    );
    // The order alizarin's `merge_resources` gave: by nodegroup, then sort
    // order; a stable sort, so the topmost layer's tile comes first on a tie.
    tiles.sort_by(|a, b| {
        a.nodegroup_id.cmp(&b.nodegroup_id).then(
            a.sortorder
                .unwrap_or(i32::MAX)
                .cmp(&b.sortorder.unwrap_or(i32::MAX)),
        )
    });
    mark!("compose");
    if perf {
        let mut ng: HashMap<&str, usize> = HashMap::new();
        for t in &tiles {
            *ng.entry(t.nodegroup_id.as_str()).or_default() += 1;
        }
        eprintln!("[perf] pre-derive tiles={} by_ng={ng:?}", tiles.len());
    }

    // Compute-tiles hook: run any compute-tiles functions declared on the graph.
    // Membership (`present_ids`) came free from the gather above.
    if layer_ids.is_some() {
        let is_member = |layer_id: &str| -> bool { present_ids.contains(&layer_id) };
        // Resolve each graph-declared Derive function's provider from `registry`
        // by UUID and merge its JIT tiles in (attested wins; see
        // alizarin_core::apply_derive_functions). An empty registry is a no-op.
        //
        // fxgs are NOT base-only: a computed layer carries its compute-tiles
        // declaration on its OWN graph. `graph` is the caller's composed
        // LayeredGraph (one layer or many - internal to it); its
        // `functions_x_graphs()` unions across layers, so an overlay's fxg (and
        // any nodes it adds) are visible while the base provides the shared
        // nodegroups. `&LayeredGraph` coerces to the `&dyn GraphLookup` this takes.
        alizarin_core::apply_derive_functions(&mut tiles, graph, uuid, &is_member, registry);
    }
    mark!("derive");
    if perf {
        let mut ng: HashMap<&str, usize> = HashMap::new();
        for t in &tiles {
            *ng.entry(t.nodegroup_id.as_str()).or_default() += 1;
        }
        eprintln!("[perf] post-derive tiles={} by_ng={ng:?}", tiles.len());
    }

    // Labels: cached per layer set (base-first fold, topmost wins) - see
    // cached_concept_labels. Was ~half the per-entry cost (a full catalog read of
    // every layer, every hydrate); now built once per installed-layer set.
    let labels = cached_concept_labels(dirs)?;
    mark!("labels");
    let out = hydrate_tiles_with_labels(tiles, uuid, graph, &labels, languages)
        .map_err(|e| DuckError::Compile(format!("hydrate: {e}")));
    mark!("tree");
    out
}

/// Compose one resource's tiles across a stack (base first) by each layer's
/// declaration: [`ros_madair_format::compose_resource_tiles`] over
/// `StaticTile`s. Topmost layer's tiles first.
fn compose_static_tiles(
    uuid: &str,
    layers: Vec<(&ros_madair_format::LayerCompose, Vec<StaticTile>)>,
) -> Vec<StaticTile> {
    use ros_madair_format::ComposeTile;
    let layers = layers
        .into_iter()
        .map(|(compose, tiles)| {
            let tiles = tiles
                .into_iter()
                .map(|t| ComposeTile {
                    nodegroup_id: t.nodegroup_id.clone(),
                    tile_id: t.tileid.clone(),
                    parent_tile_id: t.parenttile_id.clone(),
                    tile: t,
                })
                .collect();
            (compose, tiles)
        })
        .collect();
    ros_madair_format::compose_resource_tiles(uuid, layers)
        .into_iter()
        .map(|c| {
            let mut t = c.tile;
            t.parenttile_id = c.parent_tile_id;
            t
        })
        .collect()
}

/// The composition declaration of a layer DIRECTORY, for the readers that open
/// one ungated (`hydrate_layers`): its own `manifest.json`; for a slice's
/// `layer-<i>` directory, what the slice manifest beside it records for that
/// layer, else the carried `source-manifest.json`. Edit when nothing says.
fn dir_compose(dir: &Path) -> ros_madair_format::LayerCompose {
    let head = |path: &Path| -> Option<ros_madair_format::Manifest> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    };
    if let Some(m) = head(&dir.join("manifest.json")) {
        return m.compose_decl();
    }
    let recorded = (|| {
        let root = dir.parent()?;
        let name = dir.file_name()?.to_str()?;
        let (slice, _) = ros_madair_format::verify::read_slice_manifest(root).ok()??;
        slice.layers.into_iter().find(|l| l.dir == name)?.compose
    })();
    recorded
        .or_else(|| head(&dir.join("source-manifest.json")).map(|m| m.compose_decl()))
        .unwrap_or_default()
}

/// Build a tiles-only `StaticResource` for merging.
#[allow(dead_code)]
fn as_resource(
    uuid: &str,
    graph: &dyn alizarin_core::GraphLookup,
    tiles: Vec<StaticTile>,
) -> alizarin_core::graph::StaticResource {
    use alizarin_core::graph::{StaticResource, StaticResourceMetadata};
    StaticResource {
        resourceinstance: StaticResourceMetadata {
            descriptors: Default::default(),
            graph_id: graph.graph_id().to_string(),
            name: String::new(),
            resourceinstanceid: uuid.to_string(),
            publication_id: None,
            principaluser_id: None,
            legacyid: None,
            graph_publication_id: None,
            createdtime: None,
            lastmodified: None,
            // alizarin 2.0 lifecycle fields: no stored state, no conflict → initial.
            resource_instance_lifecycle_state_id: None,
            lifecycle_state_conflict: Vec::new(),
        },
        tiles: Some(tiles),
        metadata: Default::default(),
        cache: None,
        scopes: None,
        tiles_loaded: Some(true),
    }
}

/// One-shot convenience: open, resolve, done.
pub fn resolve_ids(
    parquet_glob: &str,
    query: &Query,
    graph: &StaticGraph,
    registry: &ExtensionTypeRegistry,
) -> Result<Vec<String>, DuckError> {
    DuckReader::open(parquet_glob)?.resolve_ids(query, graph, registry)
}

#[cfg(test)]
mod shadow_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// The band grouping rule: agreement joins, a conflict keeps apart, and no
    /// concept in common is neither.
    #[test]
    fn catalogue_layers_group_into_bands_by_agreement() {
        let band = |lo, hi| CatalogBand { lo, hi };
        let group = |order: &[usize], pairs: &[((usize, usize), bool)]| {
            group_catalog_bands(order, &pairs.iter().copied().collect())
        };
        // Two tiers of one vocabulary: one band.
        assert_eq!(group(&[0, 1], &[((0, 1), false)]), [band(0, 1), band(0, 1)]);
        // A renumbering overlay conflicts; an overlay of new concepts shares nothing.
        assert_eq!(group(&[0, 1], &[((0, 1), true)]), [band(0, 0), band(1, 1)]);
        assert_eq!(group(&[0, 1], &[]), [band(0, 0), band(1, 1)]);
        // Sparse layer indices (a layer between has no catalogue) keep their own.
        assert_eq!(group(&[0, 2], &[((0, 2), false)]), [band(0, 2), band(0, 2)]);
        // A, a renumbering X, then B of A's vocabulary: B joins A across X.
        assert_eq!(
            group(
                &[0, 1, 2],
                &[((0, 1), true), ((0, 2), false), ((1, 2), true)]
            ),
            [band(0, 2), band(1, 1), band(0, 2)]
        );
        // Agreeing with one member is not enough if it conflicts with another.
        assert_eq!(
            group(
                &[0, 1, 2],
                &[((0, 1), false), ((0, 2), false), ((1, 2), true)]
            ),
            [band(0, 1), band(0, 1), band(2, 2)]
        );
        // Chained agreement through a middle layer (0 and 2 share nothing).
        assert_eq!(
            group(&[0, 1, 2], &[((0, 1), false), ((1, 2), false)]),
            [band(0, 2), band(0, 2), band(0, 2)]
        );
    }

    /// The one FORMAT_VERSION rule every manifest-reading opener applies: exact
    /// match; older, newer, and absent (0) are all refused, naming the layer.
    #[test]
    fn format_version_gate_is_exact_match() {
        let current = ros_madair_format::FORMAT_VERSION;
        assert!(check_format_version("somewhere", current).is_ok());
        for other in [0, current - 1, current + 1] {
            let err = check_format_version("https://example.org/head", other)
                .expect_err("a different version is refused")
                .to_string();
            assert!(err.contains("layer https://example.org/head"), "{err}");
            assert!(
                err.contains(&format!("FORMAT_VERSION {other} is not supported")),
                "{err}"
            );
            assert!(err.contains(&format!("(expected {current})")), "{err}");
        }
    }

    #[test]
    fn duckdb_links_and_runs() {
        let conn = Connection::open_in_memory().unwrap();
        let v: i64 = conn.query_row("SELECT 1 + 41", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 42);
    }

    /// The layer-pushdown guard: `shadow_set_union` must let a selective filter
    /// PRUNE the base scan, where the old `max(_layer) OVER (PARTITION BY …)`
    /// window forced a full base scan. Builds a large base + tiny overlay, composes
    /// the edges view both ways, and compares the largest scan cardinality each
    /// plan reaches (via EXPLAIN ANALYZE). If a window is ever reintroduced this
    /// fails loudly. Also checks the generated SQL carries no window and the exact
    /// same result set as the window form.
    #[test]
    fn shadow_set_union_prunes_where_the_window_scanned() {
        const BASE: i64 = 50_000;
        const DOMAIN: i64 = 50; // target filter ~ BASE/DOMAIN rows
        let dir = std::env::temp_dir().join(format!("rm-shadow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("edges_base.parquet");
        let overlay = dir.join("edges_overlay.parquet");
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(&format!(
            "COPY (SELECT ('r'||i)::VARCHAR AS src_resource, 'works_at' AS src_node, \
                   'ng' AS src_nodegroup, ('tl'||i)::VARCHAR AS src_tile, \
                   ('t'||lpad((i%{DOMAIN})::VARCHAR,4,'0')) AS target_resource \
             FROM range({BASE}) t(i) ORDER BY target_resource, src_resource) \
             TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE 2048);",
            base.display()
        ))
        .unwrap();
        conn.execute_batch(&format!(
            "COPY (SELECT ('o'||i)::VARCHAR AS src_resource, 'works_at' AS src_node, \
                   'ng' AS src_nodegroup, ('ot'||i)::VARCHAR AS src_tile, 't0000' AS target_resource \
             FROM range(10) t(i)) TO '{}' (FORMAT PARQUET, ROW_GROUP_SIZE 2048);",
            overlay.display()
        ))
        .unwrap();

        let layers = vec![
            (0usize, local_src(&base.display().to_string())),
            (1usize, local_src(&overlay.display().to_string())),
        ];
        let cols = "src_resource, src_node, src_nodegroup, src_tile, target_resource";
        let shadow_sql = shadow_set_union(&layers, &["src_resource", "src_nodegroup"], cols);
        assert!(
            !shadow_sql.to_uppercase().contains("OVER ("),
            "no window in the shadow-set form"
        );
        assert!(
            shadow_sql.contains("NOT EXISTS"),
            "base layer anti-joins the overlay's keys"
        );

        // The old window composition, for the pruning comparison.
        let window_sql = format!(
            "SELECT {cols} FROM (SELECT *, max(_layer) OVER (PARTITION BY src_resource, src_nodegroup) \
             AS _win FROM (SELECT *, 0 AS _layer FROM read_parquet('{}') UNION ALL BY NAME \
             SELECT *, 1 AS _layer FROM read_parquet('{}'))) WHERE _layer = _win",
            base.display(),
            overlay.display()
        );

        // Largest scan cardinality any operator in the plan reaches.
        let max_rows = |view_sql: &str| -> i64 {
            conn.execute_batch("DROP VIEW IF EXISTS e;").ok();
            conn.execute_batch(&format!("CREATE VIEW e AS {view_sql};"))
                .unwrap();
            let plan: String = conn
                .query_row(
                    "EXPLAIN ANALYZE SELECT count(*) FROM e WHERE target_resource = 't0000'",
                    [],
                    |r| r.get::<_, String>(1),
                )
                .unwrap();
            plan.split_whitespace()
                .filter_map(|tok| {
                    let digits: String = tok.chars().filter(|c| c.is_ascii_digit()).collect();
                    (!digits.is_empty() && tok.chars().all(|c| c.is_ascii_digit() || c == ','))
                        .then(|| digits.parse::<i64>().ok())
                        .flatten()
                })
                .max()
                .unwrap_or(0)
        };
        let shadow_max = max_rows(&shadow_sql);
        let window_max = max_rows(&window_sql);
        eprintln!("max scan cardinality — shadow: {shadow_max}, window: {window_max}");
        assert!(
            shadow_max * 3 < window_max,
            "shadow-set must prune the base (shadow {shadow_max} vs window {window_max})"
        );
        assert!(
            shadow_max < BASE,
            "shadow-set did not full-scan the base ({shadow_max})"
        );

        // And the composition still returns the SAME rows as the window form.
        let count = |view_sql: &str| -> i64 {
            conn.execute_batch("DROP VIEW IF EXISTS e;").ok();
            conn.execute_batch(&format!("CREATE VIEW e AS {view_sql};"))
                .unwrap();
            conn.query_row("SELECT count(*) FROM e", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(
            count(&shadow_sql),
            count(&window_sql),
            "shadow-set == window result set"
        );
    }

    /// OFFLINE guarantee for JSON: `json_extract` works with autoinstall DISABLED
    /// and no `INSTALL`/`LOAD` — proving the `json` extension is statically
    /// compiled in (the `json` cargo feature), not fetched from the network. This
    /// is the function the `Bbox`/`data`-blob path relies on.
    #[test]
    fn json_is_bundled_no_network() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "SET autoinstall_known_extensions=false; SET autoload_known_extensions=false;",
        )
        .unwrap();
        let v: i64 = conn
            .query_row(
                "SELECT json_extract('{\"a\": 42}', '$.a')::BIGINT",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, 42, "json_extract must work with no network install");
    }

    /// OFFLINE seam for spatial: with autoinstall DISABLED and `extension_directory`
    /// pointed at a local dir holding `spatial.duckdb_extension`, `LOAD spatial`
    /// succeeds from disk — no network. Skips if this dev box has no cached
    /// extension (CI / a device ships its own per-platform binary).
    #[test]
    fn spatial_loads_offline_from_local_dir() {
        let Some(home) = std::env::var_os("HOME") else {
            eprintln!("no HOME — skipping");
            return;
        };
        let ext_dir = Path::new(&home).join(".duckdb").join("extensions");
        // The layout is <dir>/<version>/<platform>/spatial.duckdb_extension.
        let has_any = std::fs::read_dir(&ext_dir).ok().is_some_and(|rd| {
            rd.filter_map(|e| e.ok()).any(|v| {
                v.path()
                    .join("linux_amd64")
                    .join("spatial.duckdb_extension")
                    .exists()
            })
        });
        if !has_any {
            eprintln!("no cached spatial extension — skipping offline spatial test");
            return;
        }
        let conn = Connection::open_in_memory().unwrap();
        configure_spatial(&conn, &SpatialSource::OfflineDir(&ext_dir));
        // If spatial loaded from disk, a spatial function resolves.
        let area: f64 = conn
            .query_row(
                "SELECT ST_Area(ST_GeomFromText('POLYGON((0 0, 2 0, 2 2, 0 2, 0 0))'))",
                [],
                |r| r.get(0),
            )
            .expect("spatial loaded offline from the local extension_directory");
        assert_eq!(area, 4.0);
    }

    /// Only a real 404 status is "not there"; "404" inside the URL is not.
    #[test]
    fn only_an_http_404_status_reads_as_not_found() {
        let url = "http://127.0.0.1:40404/attestations.json";
        let not_found = format!("HTTP Error: HTTP GET error on '{url}' (HTTP 404 Not Found)");
        assert!(is_http_not_found(&not_found, url));
        for other in [
            format!("IO Error: Could not establish connection error for HTTP GET to '{url}'"),
            format!("HTTP Error: HTTP GET error on '{url}' (HTTP 403 Forbidden)"),
            format!("HTTP Error: HTTP GET error on '{url}' (HTTP 500 Internal Server Error)"),
            format!("IO Error: Connection error for HTTP HEAD to '{url}'"),
        ] {
            assert!(!is_http_not_found(&other, url), "{other}");
        }
        // A URL built to look like the status does not count either.
        let sly = "http://h/x(HTTP 404 Not Found)/attestations.json";
        assert!(!is_http_not_found(
            &format!("HTTP Error: HTTP GET error on '{sly}' (HTTP 500 Internal Server Error)"),
            sly
        ));
    }
}
