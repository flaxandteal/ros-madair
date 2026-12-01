// SPDX-License-Identifier: AGPL-3.0-or-later
//! The emitter: compiles alizarin-governed graphs + business data + SKOS
//! vocabularies into the DuckDB+Parquet substrate —
//!
//!   tiles_<slug>.parquet   — one row per tile; promoted typed columns
//!                            (concept_id / q_lo, q_hi / geo_*) whose row-group
//!                            min/max stats are the zone-map; a `data` JSON
//!                            column carries the hydration payload
//!   edges_<slug>.parquet   — one row per link target (the columnar edge table
//!                            the path/`OnLink` compiler semijoins)
//!   concept_catalog.parquet — concept DFS intervals (hierarchy = a range join).
//!                            The whole vocabulary in an untiered head; in a
//!                            TIERED head only what the tier's remaining fields
//!                            use, with the same interval numbers (see below)
//!   concept_labels.parquet — the vocabulary detail the catalogue drops, written
//!                            beside it (on by default; `--no-concept-labels` /
//!                            `ROS_MADAIR_EMIT_CONCEPT_LABELS=0` omits it): one
//!                            row per (collection, concept, language, kind,
//!                            text) — collection membership, preferred /
//!                            alternative labels in every language, scope
//!                            notes, the parent and depth in that collection —
//!                            sorted by collection then concept. Additive: no
//!                            FORMAT_VERSION bump, and the catalogue's bytes do
//!                            not change (see the `labels` module)
//!   summary.parquet        — the ontology-keyed relationship summary: one row
//!                            per (link field, observed target model) with
//!                            counts, read at open (FORMAT_VERSION 7)
//!   text_<slug>.parquet    — OPTIONAL (off unless asked for): the native
//!                            full-text index, one posting per term × resource
//!                            × field, sorted by term (see the `text` module)
//!   manifest.json          — the layout / FORMAT_VERSION contract; its
//!                            `snapshot_id` is the digest signing attests over
//!
//! Deterministic: no timestamps; the snapshot id is a hash of the artifact
//! hashes plus the (id-excluded) manifest. By default the substrate indexes
//! concepts, ordered scalars, geometry and links, not text — full-text search
//! is then a sidecar (Pagefind, an app's FTS5). The native text index is the
//! opt-in alternative ([`TextIndexConfig`]): a sidecar is not signed with the
//! head, not layered, and cannot be combined with a structured filter.
//!
//! Module layout: `input` (data-layout detection and loading), `closure`
//! (SKOS loading/normalization, the `RdmCollection`-JSON loader and the concept
//! closure), `geo` (bbox extraction), `parquet` (the tile-row + edge writer and
//! the concept catalogue), `labels` (`concept_labels.parquet`), `tiervocab` (the
//! tier cut of the vocabulary), `text` (the optional text index), `manifest`
//! (artifact hashing + snapshot id), and `attest` (build-time signing over the
//! manifest).
//!
//! # What a tiered head contains
//!
//! A tier ([`TierFilter`]) is absence: what it excludes is not written. The row
//! cut (`include_resources`, `exclude_models`) drops whole records; the field
//! cut (`exclude_nodegroups`) drops a nodegroup's tiles from every per-tile
//! store, and from the text index. The same cuts apply to:
//!
//! - **the vocabulary** (`concept_catalog.parquet`, `concept_labels.parquet`):
//!   kept are (a) every collection a remaining field declares
//!   (`config.rdmCollection` / `config.controlledList`), whole, and (b) every
//!   concept the tier's own concept store holds under a remaining field that
//!   declares no collection, with its ancestors, in each collection it sits
//!   in. A collection only excluded fields or models use, or that no field
//!   uses, is absent unless (b) reaches a concept in it. Surviving
//!   rows keep the DFS numbers of the full vocabulary. See the `tiervocab`
//!   module for the rule and for what (b) still carries;
//! - **the per-resource columns**: `render_fields`, `render_summary`, the
//!   representative point, the grid cells and the cluster key read no tile of an
//!   excluded nodegroup; a linked record the row cut drops contributes no title
//!   to `__cache` or `render_summary`.
//!
//! Not cut, because the emitter is handed them ready-made: a record's
//! `descriptors` (a name or description template may draw on an excluded
//! field), and the id of a dropped record that a KEPT link field points at. The
//! excluded nodegroup and model ids are stated in `manifest.tier`, and every
//! nodegroup id of a model is in its `nodegroup_intervals` sidecar when that is
//! written. The emitter writes no graph file; one copied into a head afterwards
//! describes every node of the model.
//!
//! Vocabulary input forms, and what each delivers: SKOS XML and `SkosCollection`
//! JSON (under `reference_data/{concepts,collections,controlled_lists,staging}`
//! or `vocabularies/`) deliver preferred labels only — alizarin's `SkosConcept`
//! has no field for anything else. A JSON file in alizarin's `RdmCollection`
//! form (`{id, name, concepts: [{id, prefLabel, altLabels, scopeNote, broader,
//! narrower}]}`) in the same directories also delivers alternative labels and
//! scope notes. No form delivers hidden labels.

#[cfg(feature = "attest")]
mod attest;
mod closure;
mod geo;
mod input;
mod labels;
mod manifest;
mod parquet;
mod text;
mod tiervocab;
pub mod vectors;

#[cfg(feature = "attest")]
pub use attest::{seal_and_sign, sign_head, sign_slice, verify_head, SigningIdentity};
pub use closure::{build_closure, Closure, ClosureEntry};
#[cfg(feature = "attest")]
pub use ros_madair_format::attest::{
    attributions, ed25519_to_multibase, multibase_to_ed25519, verify_bundle, AttestationBundle,
    Attribution, HeadTrust, Role, Verdict,
};
/// The artifact FORMAT types (manifest contract + chunk-tile wire shape) live
/// in `ros-madair-format` — WASM-buildable, so a browser/Tauri READER can parse
/// what this crate writes without linking the emitter (and without a
/// hand-mirrored copy of the wire format, which is how they drift). Re-exported
/// here so existing callers keep working.
pub use ros_madair_format::{
    ArtifactEntry, Budgets, Manifest, ModelManifest, ProvenanceManifest, TierManifest,
};

pub type EmitError = Box<dyn std::error::Error>;

/// A progress signal from a running emit, delivered to the `on_progress` sink of
/// [`emit_parquet_with_progress`]. **Side-effect-only** — observing progress does not
/// change the artifact, so the snapshot id is identical whether or not anything
/// is listening.
///
/// NOTE: progress does NOT reflect peak memory. Over a single large prebuild file
/// the input parse dominates RSS and happens up front (before streaming ticks);
/// this reports *work done*, not *memory used*. See `HANDOFF-streaming-build.md`.
#[derive(Debug, Clone)]
pub enum EmitProgress {
    /// A named phase began: `"loading"`, `"interning"`, `"streaming"`,
    /// `"finalizing"`.
    Phase(&'static str),
    /// `done` of `total` resources streamed. `total` is known after the interning
    /// pass; fired at a coarse cadence (~100 ticks over the run), not per resource.
    Streaming { done: usize, total: usize },
}

/// The emitter's extension-type registry. Defined ONCE, in
/// `ros-madair-handlers`, which the query side (and any WASM consumer) uses
/// too: an emitter registry that disagreed with the query-side registry does
/// not error, it silently returns zero rows (see that crate's docs). Re-exported
/// here so existing callers keep working.
pub use ros_madair_handlers::default_registry;

// Slice 1 of the DuckDB+Parquet substrate: the additive tile-row Parquet writer.
// `crate::` disambiguates the local module from the extern `parquet` crate.
pub use crate::parquet::{
    emit_parquet, emit_parquet_with_progress, write_model_parquet, ClusterConfig, ClusterDim,
    ParquetModelSummary, TierFilter,
};
pub use crate::text::TextIndexConfig;
pub use ros_madair_format::TERM_VECTORS_FILE;
