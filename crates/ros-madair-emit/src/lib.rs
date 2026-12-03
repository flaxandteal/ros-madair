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
//! (SKOS loading/normalization, the check that refuses a vocabulary file
//! alizarin would skip, and the concept closure), `geo` (bbox extraction), `parquet` (the tile-row + edge writer and
//! the concept catalogue), `labels` (`concept_labels.parquet`), `tiervocab` (the
//! tier cut of the vocabulary), `text` (the optional text index), `manifest`
//! (artifact hashing + snapshot id), and `attest` (build-time signing over the
//! manifest).
//!
//! # What a tiered head contains
//!
//! A tier ([`TierFilter`]) is absence: what it excludes is not written. The row
//! cut (`include_resources`, `exclude_models`) drops whole records; the field
//! cut (`exclude_nodegroups`) drops a nodegroup's tiles — and those of every
//! nodegroup below it — from every per-tile store, and from the text index.
//! The same cuts apply to:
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
//!   to `__cache` or `render_summary`;
//! - **the descriptors**: a name, description, map popup or slug whose template
//!   (in the model's descriptor function) draws on an excluded nodegroup is
//!   dropped for every resource of the model — from the entry table, the tile
//!   rows, the grid, the text index, and wherever it would be another record's
//!   link title. Dropped, not re-rendered. See the `tiercut` module;
//! - **links into an excluded model**: a kept link field holds no value whose
//!   target is known to be a record of a model in `exclude_models` — not in the
//!   tile `data`, the edge stores, the title cache or the relationship summary;
//!   a tile left with no value is dropped; `manifest.tier.links_cut` says so.
//!   See the `tiercut` module;
//! - **the nodegroup-interval sidecar** and `ng_order`: they list and number
//!   the remaining nodegroups only;
//! - **the model file**: the emitter writes none, and a publisher copies one
//!   into a head. [`tier_graph`] (CLI: `tier-graph`) gives the graph a tiered
//!   head may carry: no graph for an excluded model; for a kept one, without
//!   the excluded nodes, nodegroups, edges, cards, widgets, descriptor
//!   templates and functions, and without excluded models as link targets.
//!   Copying the SOURCE graph into a tiered head undoes the tier's cut of
//!   names. See the `tiergraph` module.
//!
//! What a tiered head still says about what it excludes:
//!
//! - `manifest.tier`: the tier's name, the excluded nodegroup ids (with their
//!   descendants) and the excluded model ids. Ids only. The reader needs the
//!   nodegroup ids to refuse a query on an excluded field when it is given the
//!   full graph, or when the head is stacked with a full one; it does not read
//!   the model ids (a consumer may, to say what is withheld);
//! - the id of a record dropped by `include_resources` where a KEPT link field
//!   points at it (in that tile's `data` and as `target_resource` in the edge
//!   stores): it is the kept field's value. NOT the id of a record of an
//!   excluded MODEL: a kept link field's values whose target is known to be one
//!   are cut (see the `tiercut` module, "Links into an excluded model", for the
//!   rule and for the one case it leaves: a target that is not a record of the
//!   input, under a field that declares no target models or a kept one);
//! - a descriptor the graph has no template for (hand-written in the business
//!   data), and a resource's `metadata`: kept as given, since nothing says
//!   which fields they came from.
//!
//! Overlay input: an optional `restate.json` in the data directory carries what
//! an overlay restates of the layers below it (a value id → concept id map for
//! concepts of a vocabulary the overlay does not carry, and a base record's
//! map pin and render columns); see the `restate` module.
//!
//! Remembered-layer input: an optional `memory_facts.json` in the data
//! directory becomes `memory_facts.parquet` in the head (when each remembered
//! tile was remembered, its writer's note, and the facts the layer has
//! retracted, with why); see the `facts` module and
//! [`ros_madair_format::MEMORY_FACTS_FILE`]. Additive: no FORMAT_VERSION bump,
//! and a data directory without the input emits byte-for-byte as before.
//!
//! Vocabulary input: SKOS XML and `SkosCollection` JSON, under
//! `reference_data/{concepts,collections,controlled_lists,staging}` or
//! `vocabularies/`, all through alizarin's SKOS loading (there is no second
//! loader). Both deliver preferred labels in every language, alternative labels
//! and the FIRST scope note per language. Not delivered, from either: hidden
//! labels (alizarin's `SkosConcept` carries them, its `RdmConcept` does not,
//! and the labels are written from the latter), a second scope note in one
//! language, `skos:definition`. A file alizarin's loader would skip with a
//! warning — unparseable XML, JSON that is not a `SkosCollection`, a
//! `SkosCollection` whose concepts carry `altLabels` / `hiddenLabels` /
//! `scopeNotes` in any shape but `{lang: [{id, value}]}`, and the retired
//! `RdmCollection` JSON form (`concepts` as a list) — FAILS the emit, naming the
//! file and the collection, instead of yielding a head without that vocabulary.

#[cfg(feature = "attest")]
mod attest;
mod closure;
mod facts;
mod geo;
mod input;
mod labels;
mod manifest;
pub mod memory;
mod parquet;
mod restate;
mod text;
mod tiercut;
mod tiergraph;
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
    compose_declaration, emit_parquet, emit_parquet_composing, emit_parquet_with_progress,
    write_model_parquet, ClusterConfig, ClusterDim,
    ParquetModelSummary, TierFilter,
};
pub use crate::memory::{EmitOutOfMemory, StageSettings};
pub use crate::facts::MEMORY_FACTS_INPUT;
pub use crate::restate::RESTATE_FILE;
pub use ros_madair_format::MEMORY_FACTS_FILE;
pub use crate::text::TextIndexConfig;
pub use crate::tiergraph::tier_graph;
pub use ros_madair_format::TERM_VECTORS_FILE;
