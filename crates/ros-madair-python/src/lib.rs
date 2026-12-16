// SPDX-License-Identifier: AGPL-3.0-or-later
// pyo3's `#[pymethods]` expands each fallible method into module-level wrapper
// functions that add an `Into<PyErr>` on the return; when the body already yields
// `PyErr` those `.into()`s are useless, and clippy flags them (mis-spanned onto our
// return types). The wrappers live outside the `impl`, so an item-level allow does
// not reach them under `--all-targets` (the `lib test` build) — hence crate-level.
#![allow(clippy::useless_conversion)]
//! Python binding for the Rós Madair DuckDB + Parquet substrate.
//!
//! A [`Graph`] is the schema handle — parse the Arches resource-model export once
//! (megabytes; `build_indices` is paid at construction) and reuse it. A [`Reader`]
//! opens a Parquet snapshot and answers the `Query` IR against it, all through
//! `ros-madair-duck`:
//!
//! ```python
//! g = ros_madair.Graph(open("Group.json").read())
//! r = ros_madair.Reader("/path/to/snapshot")   # gated: version, integrity, tier
//! r = ros_madair.Reader([base, overlay])       # a stack, base first
//! ids  = r.resolve(ir_json, g)                     # matching resource ids
//! n    = r.count(ir_json, g)                       # COUNT(*)
//! tree = r.hydrate(uuid, g)                        # schema-shaped JSON tree
//! ```
//!
//! The graph is passed as a handle, not a graph id: two PyO3 cdylibs each link
//! their own `alizarin-core`, so a graph registered through `alizarin` would not
//! exist here. The manifest → registry logic is kept — pass `manifest_json` and
//! the query plans with the handler set the snapshot declares it was emitted with
//! (a `reference` field emitted WITHOUT the clm handler was never indexed, so a
//! compiler WITH it would silently return zero rows; with the manifest that raises
//! instead).
//!
//! This replaces the former head-SQL compiler binding (`compile → SQL`) and the
//! head/chunk hydration: both went with the v1 head engine. The substrate runs the
//! query itself (`Reader.resolve`), rather than handing back SQL for the caller to
//! run against a head.
//!
//! # What it covers, and what it does not (format 8)
//!
//! The surface is `Graph(json)`, `Reader(layers, pinned_signers=None)`,
//! `Reader.layer_trust()`, `Reader.resolve` / `count` (the whole `Query` IR as
//! JSON, so every leaf the compiler knows — `concept`, `range`, `before`,
//! `after`, `text`, `has_link`, `bbox`, `all` / `any` / `not`, … — is
//! reachable), `Reader.resource_tiles` and `Reader.hydrate`. Checked against
//! format 8 heads by `tests/smoke.py`.
//!
//! # The gate
//!
//! `Reader` opens through `DuckReader::open_layers_with_policy`, the gated
//! opener every other reader uses. `layers` is one directory or a list of them,
//! base first (an upper layer composes with the lower ones as its manifest
//! declares); an entry may be the root of an offline slice. Each layer is
//! judged once at open:
//!
//! - **FORMAT_VERSION**: a layer emitted at another format version is refused
//!   ("re-emit the snapshot"), not opened and failed later inside the SQL;
//! - **integrity**: for a SIGNED head (one with an `attestations.json`) every
//!   file the manifest lists is re-hashed, an unlisted data file is refused and
//!   the signature is checked: a head altered since it was signed does not
//!   open, under any policy. An UNSIGNED head is not judged for integrity (with
//!   no signature its manifest is evidence of nothing); it opens as
//!   `"unsigned"` under the default policy, and removing a head's signature
//!   therefore downgrades it to that — which is what the strict policy is for;
//! - **trust policy**: with `pinned_signers=None` the policy is the permissive
//!   default (only a proven tamper is fatal; unsigned and manifest-less
//!   directories open). With a list of public keys (`z6Mk…` multibase, as
//!   `ros-madair-emit pubkey` prints them) it is `TrustPolicy::strict`: every
//!   layer must be signed by one of them, and an unsigned layer, a layer with no
//!   manifest, and an offline slice are refused. An empty list refuses
//!   everything;
//! - **tiers**: the union of the layers' `manifest.tier` applies. A query on a
//!   field in an excluded nodegroup, or addressed to an excluded model, raises
//!   `ValueError` naming it (`denied: … out of scope for this tier`);
//!   `resource_tiles` / `hydrate` return no tile of an excluded nodegroup and
//!   refuse a record of an excluded model, also when a full layer of the stack
//!   holds it.
//!
//! `layer_trust()` reports what the open established, one entry per layer.
//!
//! ## What changed for a caller of the earlier, ungated `Reader(dir)`
//!
//! - A directory with no `tiles_*.parquet` in it, a format 7 head, and a signed
//!   head whose files do not match its manifest now raise at construction.
//! - A directory WITHOUT a `manifest.json` still opens under the default policy
//!   (ungated, as before; `layer_trust()` says `"manifest": "missing"`).
//! - **`bbox`**: unchanged in what it returns. The earlier reader tried to
//!   install and load DuckDB's `spatial` extension from the network at open
//!   and, where that worked, answered a `bbox` exactly (`ST_Intersects` on the
//!   geometry); where it did not, by the coarse overlap of bounding boxes — a
//!   superset — and refused a NEGATED `bbox`. `open_layers` never loads
//!   `spatial` (it makes no network call), which alone would have made every
//!   `bbox` coarse and every negated `bbox` an error. `Reader` therefore still
//!   makes the same best-effort attempt after the gated open
//!   (`DuckReader::load_spatial`), so a machine that answered exactly before
//!   answers exactly now, and an offline one answers coarse, as before.
//! - The stores beside the tiles are all registered (edges and reverse edges,
//!   concept and ordered stores, the entry table, the grid, the vocabulary
//!   labels, the text index, the relationship summary), not only the edges and
//!   the catalogue: a `grid_box` leaf, for one, now compiles.
//!
//! Not covered — none of it is a compile break, all of it is absent surface:
//!
//! - **Remote heads.** Local directories only (`open_http*` is not exposed).
//! - **Slice device pins.** A strict policy accepts no offline slice (there is
//!   no way to pin a device key from Python).
//! - **Dates.** `range` / `before` / `after` take day-number keys; there is no
//!   quantiser here (use alizarin's `quantize_edtf`) and no `date_coverage` /
//!   `date_qualifiers`.
//! - **Text.** A `text` filter works when the head has a text index, and a
//!   field the index does not cover is refused by name; ranked search
//!   (`DuckReader::search`) and the per-layer gap report are not exposed.
//! - **Cross-model queries.** `resolve` / `count` take ONE graph, so an
//!   `on_link` into another model, and a class-addressed query, fail to compile.
//! - **Facets, the relationship summary, vocabulary labels, term vectors.** Not
//!   exposed.

use std::path::PathBuf;
use std::sync::Arc;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use alizarin_core::extension_type_registry::ExtensionTypeRegistry;
use alizarin_core::graph::StaticGraph;
use ros_madair_duck::{
    DuckReader, HeadTrust, ManifestStatus, SignerKey, SpatialSource, TrustPolicy,
};
use ros_madair_handlers::HandlerDecl;
use ros_madair_query::Query;

/// The fallback registry: `ros_madair_handlers::default_registry` — the ONE
/// definition, shared with the emitter. Used only when the caller supplies no
/// manifest; with one, the registry is derived from its declared handler set.
fn registry() -> &'static ExtensionTypeRegistry {
    static REGISTRY: std::sync::OnceLock<ExtensionTypeRegistry> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(ros_madair_handlers::default_registry)
}

/// Rebuild the registry the snapshot was EMITTED with, from its manifest's
/// `handlers` block. Raises `ValueError` — naming the datatype — if the snapshot
/// declares a handler this build cannot provide, rather than planning a query over
/// an index that never contained those fields.
fn registry_from_manifest(manifest_json: &str) -> PyResult<ExtensionTypeRegistry> {
    let manifest: serde_json::Value = serde_json::from_str(manifest_json)
        .map_err(|e| PyValueError::new_err(format!("manifest JSON is not valid JSON: {e}")))?;
    let handlers = manifest.get("handlers").ok_or_else(|| {
        PyValueError::new_err(
            "manifest declares no `handlers`, so the registry the snapshot was emitted with \
cannot be derived from it — re-emit the snapshot, or omit manifest_json to use the default registry",
        )
    })?;
    let decls: Vec<HandlerDecl> = serde_json::from_value(handlers.clone()).map_err(|e| {
        PyValueError::new_err(format!(
            "manifest `handlers` is not a handler declaration list: {e}"
        ))
    })?;
    ros_madair_handlers::registry_from_declarations(&decls).map_err(PyValueError::new_err)
}

/// A parsed, indexed resource-model graph: the schema queries compile against and
/// resources hydrate into. Construct once from the Arches resource-model export
/// JSON (a bare graph object or a `{"graph":[...]}` export) and reuse it.
#[pyclass]
pub struct Graph {
    inner: Arc<StaticGraph>,
}

#[pymethods]
impl Graph {
    /// Parse and index an Arches resource-model export. Raises `ValueError` if the
    /// text is not JSON, or not a graph.
    #[new]
    fn new(graph_json: String) -> PyResult<Self> {
        let value: serde_json::Value = serde_json::from_str(&graph_json)
            .map_err(|e| PyValueError::new_err(format!("graph JSON is not valid JSON: {e}")))?;
        let value = match value.get("graph").and_then(|g| g.get(0)) {
            Some(g) => g.clone(),
            None => value,
        };
        let mut graph: StaticGraph = serde_json::from_value(value).map_err(|e| {
            PyValueError::new_err(format!("graph JSON is not an Arches graph: {e}"))
        })?;
        graph.build_indices();
        Ok(Graph {
            inner: Arc::new(graph),
        })
    }

    /// The graph's UUID.
    #[getter]
    fn graph_id(&self) -> String {
        self.inner.graph_id().to_string()
    }
}

/// A reader over one head or a stack of them, opened through the GATED opener
/// (`DuckReader::open_layers_with_policy`): format version, integrity, trust
/// policy and tier exclusions all apply — see the module docs. `unsendable`: it
/// holds a DuckDB connection, accessed from the calling thread.
#[pyclass(unsendable)]
pub struct Reader {
    inner: DuckReader,
}

impl Reader {
    fn resolve_registry(manifest_json: &Option<String>) -> PyResult<Option<ExtensionTypeRegistry>> {
        match manifest_json {
            Some(text) => Ok(Some(registry_from_manifest(text)?)),
            None => Ok(None),
        }
    }
}

/// `layers` as given from Python: one directory (`str` / `os.PathLike`) or a
/// list of them, base first.
fn layer_dirs(layers: &Bound<'_, PyAny>) -> PyResult<Vec<PathBuf>> {
    if let Ok(one) = layers.extract::<PathBuf>() {
        return Ok(vec![one]);
    }
    let dirs: Vec<PathBuf> = layers.extract().map_err(|_| {
        PyValueError::new_err(
            "layers must be a directory path or a list of directory paths (base first)",
        )
    })?;
    if dirs.is_empty() {
        return Err(PyValueError::new_err(
            "layers is an empty list: give at least one directory",
        ));
    }
    Ok(dirs)
}

#[pymethods]
impl Reader {
    /// Open `layers`: one head directory, or a list of them base first (an
    /// entry may be an offline slice's root). `pinned_signers=None` opens under
    /// the permissive policy; a list of `z6Mk…` public keys requires every
    /// layer to be signed by one of them. Raises `ValueError`, naming the layer
    /// and the reason, when a layer is of another format version, does not
    /// match its manifest, or is not accepted by the policy.
    #[new]
    #[pyo3(signature = (layers, pinned_signers=None))]
    fn new(layers: &Bound<'_, PyAny>, pinned_signers: Option<Vec<String>>) -> PyResult<Self> {
        let dirs = layer_dirs(layers)?;
        let policy = match pinned_signers {
            None => TrustPolicy::permissive(),
            Some(keys) => {
                let keys = keys
                    .iter()
                    .map(|k| {
                        SignerKey::from_multibase(k).map_err(|e| {
                            PyValueError::new_err(format!(
                                "pinned signer {k:?} is not a public key: {e}"
                            ))
                        })
                    })
                    .collect::<PyResult<Vec<_>>>()?;
                TrustPolicy::strict(keys)
            }
        };
        let refs: Vec<&std::path::Path> = dirs.iter().map(PathBuf::as_path).collect();
        let mut inner = DuckReader::open_layers_with_policy(&refs, &policy)
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        // The earlier (ungated) Reader loaded `spatial` best-effort; keep that,
        // so a `bbox` is answered as exactly as it was (module docs).
        inner.load_spatial(SpatialSource::Auto);
        Ok(Reader { inner })
    }

    /// What the open established about each layer, in stack order, as a JSON
    /// array of `{source, slice_root, trust, reason, manifest, snapshot_id,
    /// signers, signer_key_ids}`. `trust` is `"verified"`, `"unsigned"` or
    /// `"slice"` (a layer that failed never opens); `manifest` is `"present"`,
    /// `"missing"` or `"unreadable"` — when not present, NEITHER read gate was
    /// applied to that layer. `signers` are the `z6Mk…` keys whose signatures
    /// made the layer verified (for a slice: the device keys).
    fn layer_trust(&self) -> PyResult<String> {
        let layers: Vec<serde_json::Value> = self
            .inner
            .layer_trust()
            .iter()
            .map(|t| {
                let (trust, reason) = match &t.trust {
                    HeadTrust::Verified { .. } => ("verified", None),
                    HeadTrust::Unsigned => ("unsigned", None),
                    HeadTrust::Slice { .. } => ("slice", None),
                    HeadTrust::Failed { reason } => ("failed", Some(reason.clone())),
                };
                let (manifest, why) = match &t.manifest {
                    ManifestStatus::Present => ("present", None),
                    ManifestStatus::Missing => ("missing", None),
                    ManifestStatus::Unreadable(why) => ("unreadable", Some(why.clone())),
                };
                serde_json::json!({
                    "source": t.source,
                    "slice_root": t.slice_root,
                    "trust": trust,
                    "reason": reason.or(why),
                    "manifest": manifest,
                    "snapshot_id": t.snapshot_id,
                    "signers": t.signers.iter().map(|k| k.multibase()).collect::<Vec<_>>(),
                    "signer_key_ids": t.signer_key_ids(),
                })
            })
            .collect();
        serde_json::to_string(&layers)
            .map_err(|e| PyValueError::new_err(format!("serialize error: {e}")))
    }

    /// Resolve the query IR to the matching resource ids. `manifest_json`
    /// (optional) plans with the registry the snapshot declares (see module docs).
    #[pyo3(signature = (ir_json, graph, manifest_json=None))]
    fn resolve(
        &self,
        ir_json: String,
        graph: PyRef<Graph>,
        manifest_json: Option<String>,
    ) -> PyResult<Vec<String>> {
        let query: Query = serde_json::from_str(&ir_json)
            .map_err(|e| PyValueError::new_err(format!("invalid query IR: {e}")))?;
        let from_manifest = Self::resolve_registry(&manifest_json)?;
        let registry = from_manifest.as_ref().unwrap_or_else(|| registry());
        self.inner
            .resolve_ids(&query, &graph.inner, registry)
            .map_err(|e| PyValueError::new_err(e.to_string()))
    }

    /// Count the resources matching the query IR.
    #[pyo3(signature = (ir_json, graph, manifest_json=None))]
    fn count(
        &self,
        ir_json: String,
        graph: PyRef<Graph>,
        manifest_json: Option<String>,
    ) -> PyResult<usize> {
        let query: Query = serde_json::from_str(&ir_json)
            .map_err(|e| PyValueError::new_err(format!("invalid query IR: {e}")))?;
        let from_manifest = Self::resolve_registry(&manifest_json)?;
        let registry = from_manifest.as_ref().unwrap_or_else(|| registry());
        self.inner
            .count_records(&query, &graph.inner, registry)
            .map_err(|e| PyValueError::new_err(e.to_string()))
    }

    /// A resource's tiles as a JSON array of `StaticTile` — feed straight to
    /// `alizarin.build_tree_from_tiles`.
    fn resource_tiles(&self, uuid: String) -> PyResult<String> {
        let tiles = self
            .inner
            .resource_tiles(&uuid)
            .map_err(|e| PyValueError::new_err(format!("read error: {e}")))?;
        serde_json::to_string(&tiles)
            .map_err(|e| PyValueError::new_err(format!("serialize error: {e}")))
    }

    /// Hydrate a resource into a schema-shaped JSON tree. `languages` defaults to
    /// `["en"]`.
    #[pyo3(signature = (uuid, graph, languages=None))]
    fn hydrate(
        &self,
        uuid: String,
        graph: PyRef<Graph>,
        languages: Option<Vec<String>>,
    ) -> PyResult<String> {
        let langs: Vec<&str> = languages
            .as_ref()
            .map(|v| v.iter().map(String::as_str).collect())
            .unwrap_or_else(|| vec!["en"]);
        let tree = self
            .inner
            .hydrate(&uuid, &graph.inner, &langs)
            .map_err(|e| PyValueError::new_err(format!("hydrate error: {e}")))?;
        serde_json::to_string(&tree)
            .map_err(|e| PyValueError::new_err(format!("serialize error: {e}")))
    }
}

#[pymodule]
fn ros_madair(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Graph>()?;
    m.add_class::<Reader>()?;
    Ok(())
}
