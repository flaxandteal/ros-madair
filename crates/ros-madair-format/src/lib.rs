// SPDX-License-Identifier: AGPL-3.0-or-later
//! The Rós Madair static-artifact **format** — the types that describe what a
//! snapshot *is* (the manifest contract) plus the attestation **verify** types,
//! shared by the one writer (`ros-madair-emit`) and every reader (a native
//! verifier in `ros-madair-duck`, a browser WASM consumer).
//!
//! # Why this crate exists
//!
//! [`Manifest`] used to live inside the emitter, serialize-only, so a reader
//! could not use it — it had to hand-mirror the wire shape. A hand-mirrored copy
//! of a wire format is a silent-drift machine: the emitter changes a field, the
//! mirror does not, and the reader deserializes nonsense. So the contract is its
//! own crate now, with `Serialize + Deserialize` on everything.
//!
//! Alongside it (behind the `attest` feature) sit the attestation **verify**
//! types — the half a *reader* uses to check that a snapshot's `snapshot_id` was
//! signed by a trusted actor. Signing (private keys) is native, in
//! `ros-madair-emit`.
//!
//! # WASM
//!
//! Browser deployments **query and verify, never emit**. This crate is held to
//! `wasm32-unknown-unknown` (handler declarations + serde + verify-only
//! ed25519; no rusqlite, no `std::fs`) so a browser can parse a manifest and
//! verify its attestation without linking the emitter's bundled writer. Anything
//! needing the filesystem, DuckDB, or SQLite belongs in `ros-madair-duck` or
//! `ros-madair-emit` (both native), not here.

use ros_madair_handlers::HandlerDecl;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Snapshot attestations (authenticity over `snapshot_id`) — DSSE/in-toto types
/// and the WASM-safe verify policy. Behind the `attest` feature so it is an
/// opt-in extension, not a crypto tax on render/parse-only consumers. Signing
/// (native key generation) is in `ros-madair-emit`; this is the verify half.
#[cfg(feature = "attest")]
pub mod attest;

/// Native reader-side snapshot verification (recompute the id from files on disk,
/// then check the attestation). Held out of the wasm build — it reads the
/// filesystem; a browser reader verifies via [`attest::verify_bundle`] over
/// hashes it gathered itself. Used by both `ros-madair-emit`'s CLI and
/// `ros-madair-duck`'s read path, so the two agree on what "trusted" means.
#[cfg(all(not(target_arch = "wasm32"), feature = "attest"))]
pub mod verify;

/// The optional term-vector side file (`terms_vectors.parquet`): its layout, the
/// footer metadata that names its vector space, the string key, the
/// quantisation, and the [`term_vectors::Embedder`] contract a supplier
/// implements. Additive and opt-in; no `FORMAT_VERSION` bump.
pub mod term_vectors;
pub use term_vectors::TERM_VECTORS_FILE;

/// The on-disk FORMAT version (P17), stamped into every artifact and gated by
/// every reader. Bump it whenever the head schema, the chunk framing, or the
/// manifest shape changes in a way an older reader would MISread rather than
/// fail to parse — the hazard the msgpack named-map chunks make silent (a
/// dropped/renamed field decodes cleanly to a default).
///
/// The manifest carries it in [`Manifest::format_version`], and a reader that
/// finds a version it does not implement REFUSES the snapshot, so an
/// emitter/reader skew is a loud, actionable error (re-emit) instead of a wrong
/// answer. `1` is the first frozen version — the format as it stands now.
///
/// `2` (alpha.16): the melt. The per-tile `concept_ids` JSON array and single
/// `q_ordered` column are gone from the tile row; concepts and dates now live in
/// melted `concepts_<slug>.parquet` / `ordered_<slug>.parquet` axis stores. A v1
/// reader would find no `concept_ids`/`q_ordered` columns and mis-answer every
/// facet/range query — exactly the silent-misread hazard this gates.
// v3 adds the additive `resources_<graphid>.parquet` entry table (per-resource
// slug/descriptor/render-summary spine) and `grid_<graphid>.parquet` spatial
// cell edge. A v2 reader would simply not know them; a reader that lowers a
// `GridBox` or reads a render summary needs v3, so the version gates it.
// v4 adds a `geo_descriptor` column (a geojson `Point` — the resource's
// representative location descriptor) to the grid edge, so a spatial result draws
// its pins off the cell-pruned scan without reading the tiles. Additive, but a v4
// reader expects the column; the version gates it.
// v5 adds a `value_ids` column (List<Utf8>) to `concept_catalog.parquet`: the
// prefLabel VALUE ids each concept owns. A tile stores the VALUE id (Arches:
// `concept.id != prefLabels.en.id`), while the catalog is keyed on the concept id,
// so without this bridge hydrate cannot resolve a reference/concept tile to its
// label and the raw UUID leaks. A v5 reader's `concept_labels` unnests it; the
// version gates it. (The edge `predicate` column + EDTF `q_lo/q_hi` + the
// entry-table reconcile remain pending and will share the next bump — not four.)
// v7 adds `summary.parquet` to every head: the ontology-keyed relationship summary
// (one row per link field x observed target model, with edge/endpoint counts and
// degree maxima, plus one row per model the head declares — see [`SUMMARY_FILE`]).
// It is an ordinary artifact: listed in the manifest and covered by the
// `snapshot_id`, so a tampered summary fails verify. No existing file changes, but
// a v7 reader answers existence/count questions from it; the version gates it so
// "no row" from a v7 head means "no such relationship", not "an older emitter that
// never wrote the file".
// v8 gives the ordered store (`ordered_<graphid>.parquet`) an upper bound and two
// qualifier flags: `q_ordered` is gone, replaced by `q_lo`, `q_hi` (BIGINT,
// nullable = open end), `approximate`, `uncertain` (BOOLEAN) and `open_ends` (TINYINT). A `date` / `edtf`
// value is the days it covers (a bare year is 1 January to 31 December, INCLUSIVE),
// not its first day; a `number` holds `q_lo = q_hi = value`. A range predicate on a
// dated field is therefore an OVERLAP test (`q_lo <= hi AND q_hi >= lo`, a NULL
// bound open), and a dated value counts in every facet bucket it overlaps. A v7
// reader would fail on the missing `q_ordered`; a v8 reader of a v7 head would
// find no `q_hi` — and, worse, hand-written SQL that still said `q_ordered BETWEEN`
// against a renamed-in-place column would silently answer with first-day
// semantics. The rename makes that a "no such column" and the version makes it a
// refusal at open. The manifest also gains the additive `date_coverage` (what
// could not be indexed; see [`DateCoverage`]). `docs/design/date-intervals.md`;
// consumers: `docs/consumer-handoff-format8.md`. (This is the "EDTF `q_lo/q_hi`"
// the v5 note above deferred; the edge `predicate` column and the entry-table
// reconcile are still pending.)
pub const FORMAT_VERSION: u32 = 8;

/// The ordered store's columns (`ordered_<graphid>.parquet`, the `ordered_index`
/// view), FORMAT_VERSION 8. One row per (tile, ordered node, value), sorted
/// `(node_id, open_ends, q_lo, q_hi, resource_id, tile_id, nodegroup_id)`.
///
/// | column | type | meaning |
/// |---|---|---|
/// | `resource_id`, `tile_id`, `nodegroup_id`, `node_id` | VARCHAR | where the value is |
/// | `q_lo` | BIGINT | `date`/`edtf`: first day the value can mean (days from 1970-01-01); `number`: the value, fixed-point. NULL = open or unknown start (`../0812`, `/0812`) |
/// | `q_hi` | BIGINT | `date`/`edtf`: last day the value can mean, INCLUSIVE; `number`: equal to `q_lo`. NULL = open or unknown end (`0812/..`, `0812/`) |
/// | `approximate` | BOOLEAN | an `edtf` value marked approximate (`~`, `%`); false for a `date` or a `number` |
/// | `uncertain` | BOOLEAN | an `edtf` value marked uncertain (`?`, `%`); false for a `date` or a `number` |
/// | `open_ends` | TINYINT | which bound is NULL: 0 none, 1 `q_lo`, 2 `q_hi`, 3 both. Redundant, and there for its row-group min/max: it leads the sort, so a node's open rows are together and `open_ends > 0` finds their row groups, which `IS NULL` cannot |
pub const ORDERED_LOWER: &str = "q_lo";
/// The ordered store's upper-bound column; see [`ORDERED_LOWER`].
pub const ORDERED_UPPER: &str = "q_hi";

/// The relationship summary's file name inside a head (and inside each layer dir
/// of an offline slice). One file, two kinds of row, told apart by `src_node`:
///
/// - a **relationship row** (`src_node` NOT NULL): one per (link field, observed
///   target model) with at least one edge in the head;
/// - a **model row** (`src_node` NULL): one per model the head DECLARES — every
///   graph it was emitted with (minus tier-excluded models), including a model
///   with no resources and no edges here. It carries only `src_graph`,
///   `src_model_class` and `resource_count`; every other column is NULL. It exists
///   so a model's classes can be unioned across layers even from a layer that
///   merely extends the model.
///
/// | column | type | meaning |
/// |---|---|---|
/// | `src_graph` | VARCHAR | graph id of the model (of the linking resources, on a relationship row) |
/// | `src_model_class` | VARCHAR[] | that model's root class(es); `[]` if unannotated |
/// | `src_node`, `src_nodegroup` | VARCHAR | the link field — the edge files' band key; NULL on a model row |
/// | `domain_class` | VARCHAR[] | class(es) of the field's parent node; `[]` if none |
/// | `property` | VARCHAR | the field's first ontology property; NULL if none |
/// | `properties` | VARCHAR[] | every property the field carries; `[]` if none |
/// | `range_class` | VARCHAR[] | class(es) declared on the field's own node; `[]` if none |
/// | `tgt_graph` | VARCHAR | model actually reached; NULL = target not in this layer |
/// | `tgt_model_class` | VARCHAR[] | its root class(es); `[]` = in this layer but unannotated; NULL iff `tgt_graph` is NULL |
/// | `edge_count`, `src_count`, `tgt_count` | BIGINT | edge rows, distinct sources, distinct targets |
/// | `max_out`, `max_in` | BIGINT | largest out-degree of a source / in-degree of a target within the row |
/// | `resource_count` | BIGINT | model rows only: distinct resources of the model in this head (0 allowed); NULL on a relationship row |
pub const SUMMARY_FILE: &str = "summary.parquet";

/// The vocabulary detail beside the concept catalogue (`concept_labels.parquet`):
/// which collection each concept belongs to, every label in every language, and
/// scope notes. ADDITIVE and optional: written beside `concept_catalog.parquet`
/// (on by default, `ROS_MADAIR_EMIT_CONCEPT_LABELS=0` omits it), listed in the
/// manifest and covered by the `snapshot_id` like any other artifact, and NOT a
/// FORMAT_VERSION bump — a reader that does not know the file never opens it
/// (no store glob matches the name) and answers exactly as before.
///
/// One row per (collection, concept, language, kind, text), sorted by
/// `collection_id`, then that collection's own label rows, then `concept_id`,
/// kind (in the order below), `lang`, `text`:
///
/// | column | type | meaning |
/// |---|---|---|
/// | `concept_id` | VARCHAR | the concept; on a `collection` row, the collection id |
/// | `collection_id` | VARCHAR | the collection this row belongs to |
/// | `lang` | VARCHAR | language tag as the source gave it; `''` = none stated |
/// | `kind` | VARCHAR | one of [`CONCEPT_LABEL_KINDS`] |
/// | `text` | VARCHAR | the label / note; `''` only on the placeholder row of a concept with no label at all |
/// | `value_id` | VARCHAR | the label's value id where the source has one (what a tile stores for a `pref` label); else NULL |
/// | `parent_id` | VARCHAR | the concept's parent IN THIS COLLECTION, in the catalogue's tree (first visit wins on a poly-hierarchy, as for the DFS intervals); NULL for a top concept and on `collection` rows |
/// | `depth` | INTEGER | 0 for a top concept; NULL on `collection` rows |
///
/// A concept in two collections has rows under each, so membership is
/// `SELECT DISTINCT collection_id, concept_id … WHERE kind <> 'collection'`.
/// Every concept of the head's catalogue has at least one row (a concept with no
/// label gets one `pref` row with empty `lang` and `text`), and no concept
/// appears that the catalogue does not carry.
pub const CONCEPT_LABELS_FILE: &str = "concept_labels.parquet";

/// `memory_facts.parquet`: what a REMEMBERED layer says about its own facts
/// besides their values: one row per remembered tile, with the time it was
/// remembered and the note its writer gave (where they learnt it); and one
/// row per RETRACTED fact (a fact the layer once held and has since forgotten
/// or replaced), with what it said, when it was retracted and why.
///
/// | column | type | |
/// |---|---|---|
/// | `resource_id` | VARCHAR | the record the fact is about |
/// | `tile_id` | VARCHAR | the tile, as `tiles_*.parquet` has it (a retracted row: the id it had) |
/// | `nodegroup_id` | VARCHAR | the tile's field group (a live row: copied from the tile) |
/// | `remembered_at` | BIGINT | seconds since 1970 (UTC) when it was remembered |
/// | `note` | VARCHAR, NULL | the writer's note; free text |
/// | `new_record` | BOOLEAN | the record exists only because this layer made it |
/// | `stands_in` | BOOLEAN | the tile carries the id of a lower layer's tile and stands in for it |
/// | `because` | VARCHAR, NULL | a live row: why it replaced what it replaced; a retracted row: why it was retracted. Free text |
/// | `retracted_at` | BIGINT, NULL | NULL = a live row. Else seconds since 1970 (UTC) when the fact was retracted |
/// | `replaced_by` | VARCHAR, NULL | retracted rows: the tile id of the fact that took its place; NULL = forgotten outright |
/// | `graph_id` | VARCHAR, NULL | retracted rows: the record's model (the head may no longer hold the record) |
/// | `was` | VARCHAR, NULL | retracted rows: the tile's data when it was retracted (node id → value), JSON text |
/// | `seq` | BIGINT, NULL | retracted rows: its place in the layer's order of retraction, from 0 (times are whole seconds and can tie) |
///
/// Sorted by `(resource_id, tile_id, seq NULLS FIRST)`. A retracted
/// row has NO tile in the head: it is history, in no index, and no query,
/// facet or text search meets it. A `(resource_id, tile_id)` may have one live
/// row and several retracted ones (a single-valued field keeps its tile id
/// when its value is replaced). The last six columns were added on
/// 2026-12-03 (the store was unreleased); a store without them reads as one
/// with no reasons and no history.
///
/// OPTIONAL and additive: written only
/// when the emit's data directory carries a `memory_facts.json` (the MCP
/// `remember` tool writes one), holding live rows only for tiles the head
/// itself holds, and retracted rows only when the emit applies no tier; a head
/// without the file reads exactly as before, and a base head
/// never has one. It is a `*.parquet` in the head directory, so the manifest
/// lists and hashes it and the signed `snapshot_id` covers it like every other
/// store. No reader opens it by a glob (`tiles_*`, `text_*`, …), so a reader
/// built before it existed ignores it. Its presence is also what marks a
/// layer as REMEMBERED rather than published. No `FORMAT_VERSION` bump.
///
/// Not indexed: a note or a reason is not in the text index and no query
/// matches on it.
pub const MEMORY_FACTS_FILE: &str = "memory_facts.parquet";

/// The `kind` values of [`CONCEPT_LABELS_FILE`], in sort order: the collection's
/// own label (one row per language), then a concept's preferred, alternative and
/// hidden labels and its scope note.
pub const CONCEPT_LABEL_KINDS: [&str; 5] = ["collection", "pref", "alt", "hidden", "note"];

/// The optional native full-text store (`text_<graphid>.parquet`): its schema,
/// its footer metadata keys and the ONE tokeniser the emitter and every reader
/// share. Defined in `ros-madair-handlers` (the crate the query compiler also
/// depends on) and re-exported here as part of the format. Additive and opt-in:
/// a head without it is unchanged, so it needs no `FORMAT_VERSION` bump.
pub use ros_madair_handlers::text;

/// How a stacked head composes with the layers below it — the manifest's
/// `compose` declaration and the in-memory composition. Defined in
/// `ros-madair-handlers` so the query compiler (and through it the browser)
/// shares it.
pub use ros_madair_handlers::compose::{
    compose_resource_tiles, ComposeMode, ComposeScope, ComposeTile, LayerCompose,
};

// ---------------------------------------------------------------------------
// Snapshot id derivation (the ONE copy — writer and reader both call it)
// ---------------------------------------------------------------------------

/// Lowercase hex of a digest.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// The canonical bytes of a manifest **for hashing**: compact JSON with
/// `snapshot_id` empty, and therefore omitted (the field is
/// `skip_serializing_if = "String::is_empty"`).
///
/// This is how the obvious self-reference resolves — the id must cover the
/// manifest, and the manifest must carry the id — hash the manifest *minus the
/// id*. Deterministic: struct field order is fixed and `fields` is a BTreeMap.
pub fn manifest_digest_bytes(manifest: &Manifest) -> Result<Vec<u8>, serde_json::Error> {
    debug_assert!(
        manifest.snapshot_id.is_empty(),
        "hash the manifest BEFORE setting the id it is being hashed to produce"
    );
    serde_json::to_vec(manifest)
}

/// The snapshot id: a hash over the hashes of every artifact — **including the
/// manifest** (id-excluded, see [`manifest_digest_bytes`]) — truncated to 16 hex.
///
/// The manifest is hashed like any other artifact so `snapshot_id` is a digest of
/// the *deployment* (handler set, tier definition, models), not merely the data:
/// two deployments that answer queries differently cannot claim the same id.
pub fn snapshot_id(artifacts: &[ArtifactEntry], manifest_bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    for entry in artifacts {
        hasher.update(entry.sha256.as_bytes());
    }
    hasher.update(hex(&Sha256::digest(manifest_bytes)).as_bytes());
    hex(&hasher.finalize())[..16].to_string()
}

/// `manifest.json` — the layout/compatibility contract of one snapshot.
///
/// # The version field (P17)
///
/// An earlier iteration REMOVED the version field, deliberately: the old
/// `manifest_version`/`min_client_version` pair was written and never read, and
/// a version field nothing checks is worse than none — it advertises a
/// discipline that does not exist. The objection was never "no versions", it was
/// "no DISHONEST versions", and specifically that versioning one artifact of four
/// (manifest, but not the head schema, chunks, or closure) is ceremony.
///
/// [`format_version`](Self::format_version) answers that objection instead of
/// dodging it: it is READ — `ros-madair-duck`'s `open_layers` refuses a layer
/// whose version it does not implement (`format_version != FORMAT_VERSION`),
/// before it touches a single column. It exists because the format is now stable
/// enough to ship, and the specific hazard it closes is real: a dropped or
/// renamed Parquet column would otherwise surface as a cryptic "no such column"
/// (or worse, decode to a default) deep in a query. The version turns that into a
/// loud, actionable error at open time (re-emit).
///
/// (`snapshot_id` still moves on any format change — the digest covers the
/// manifest — but the id only tells you two snapshots DIFFER, not that a reader
/// cannot READ one. The version is the thing a reader checks.)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    /// The snapshot digest (hex, 16 chars).
    ///
    /// Serialization skips this field when empty, which is *load-bearing*: the
    /// emitter hashes the manifest **with the id excluded** (this field left
    /// empty) to resolve the self-reference — the id covers the manifest, and
    /// the manifest carries the id. See `ros_madair_emit`'s
    /// `manifest_digest_bytes`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub snapshot_id: String,
    /// The on-disk [`FORMAT_VERSION`] this snapshot was emitted at (P17). A
    /// reader refuses a version it does not implement rather than misreading
    /// drifted fields. `#[serde(default)]` so a pre-P17 manifest deserializes to
    /// `0` — which no reader implements, so it is caught, not silently trusted.
    #[serde(default)]
    pub format_version: u32,
    pub base_uri: String,
    /// Present when this artifact graph was emitted as a named tier
    /// (M1.5): records the tier name and what was excluded, so the M2
    /// compiler can check tier permissions from the manifest alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<TierManifest>,
    /// Owner-declared provenance & currency metadata (M-prov), present when the
    /// emitter was given it. See [`ProvenanceManifest`]. Optional and skipped
    /// when absent, so a head emitted without it hashes — and therefore
    /// `snapshot_id`s — exactly as before (purely additive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<ProvenanceManifest>,
    /// Split-layers pairing (spike): present when this snapshot is one half of an
    /// owner's open/closed pair. See [`LayerPairing`]. Additive and skipped when
    /// absent, so an undivided snapshot hashes exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<LayerPairing>,
    /// The extension-type handlers this artifact was emitted with (I6). The
    /// query side rebuilds its registry from these rather than assuming a
    /// default: a registry mismatch is otherwise silent — a field that was
    /// never indexed (handler absent at emit) still compiles to valid SQL for
    /// a compiler that has the handler, and returns zero rows.
    pub handlers: Vec<HandlerDecl>,
    pub models: Vec<ModelManifest>,
    pub artifacts: Vec<ArtifactEntry>,
    pub budgets: Budgets,
    /// What the emitter could and could not put in the ordered store for each
    /// `date` / `edtf` field that had values (FORMAT_VERSION 8). Additive: absent
    /// (and skipped in serialization) for a head with no dated values. See
    /// [`DateCoverage`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub date_coverage: Vec<DateCoverage>,
    /// How this head composes with the layers BELOW it when it is stacked
    /// ([`LayerCompose`]). Absent = [`ComposeMode::Edit`], the rule every head
    /// had before the field existed; absent is also skipped in serialization, so
    /// such a head's manifest bytes and `snapshot_id` are unchanged. Covered by
    /// the `snapshot_id` like every manifest field. PROVISIONAL
    /// (`docs/design/layer-composition.md`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compose: Option<LayerCompose>,
}

impl Manifest {
    /// How this head composes when stacked (absent = edit).
    pub fn compose_decl(&self) -> LayerCompose {
        self.compose.clone().unwrap_or_default()
    }
}

/// One `date` / `edtf` field's coverage in the ordered store: how many values the
/// emitter saw and how many it could not read into bounds
/// (`ros_madair_handlers::date_bounds` returned `None`: for an `edtf` field the
/// forms alizarin does not read — sets, seasons 25 to 41, long years, qualifiers
/// inside a date; for a `date` field anything but a plain date). An unindexed
/// value is still in the tile's `data` and hydrates as written; it just cannot
/// match a range predicate or count in an ordered facet.
///
/// It also says how many of the INDEXED values are qualified or open-ended, so a
/// reader knows whether the `approximate` / `uncertain` columns and NULL bounds
/// of this field are ever set without scanning for them.
///
/// Counted AFTER the tier's row and field cuts: a field or a record the tier
/// excludes contributes no count and no example, so this says nothing about what
/// was withheld. Sorted by `(graph_id, node_id)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DateCoverage {
    pub graph_id: String,
    pub node_id: String,
    /// The field's nodegroup, so a reader composing layers can drop the entry of
    /// a field that ANOTHER layer's tier excludes.
    pub nodegroup_id: String,
    /// `"date"` or `"edtf"`.
    pub datatype: String,
    /// Non-null values of the field in this head.
    pub values: u64,
    /// How many of those are NOT in the ordered store.
    pub unindexed: u64,
    /// Up to [`DATE_COVERAGE_EXAMPLES`] distinct unindexed values (the
    /// lexicographically smallest, each cut to 64 characters), so a publisher
    /// can see what kind of value is being missed. Empty when `unindexed` is 0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<String>,
    /// Indexed values marked approximate (`~`, `%`): rows with `approximate` set.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub approximate: u64,
    /// Indexed values marked uncertain (`?`, `%`): rows with `uncertain` set.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub uncertain: u64,
    /// Indexed values with an open or unknown end: rows with a NULL `q_lo` or `q_hi`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub open_ended: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// How many example values a [`DateCoverage`] carries at most.
pub const DATE_COVERAGE_EXAMPLES: usize = 5;

impl Manifest {
    /// The model whose graph id is `graph_id`, if this snapshot carries it.
    /// Readers use it to pick the right spine table on a multi-model head.
    pub fn model_for_graph(&self, graph_id: &str) -> Option<&ModelManifest> {
        self.models.iter().find(|m| m.graph_id == graph_id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TierManifest {
    pub name: String,
    #[serde(default)]
    pub exclude_nodegroups: Vec<String>,
    #[serde(default)]
    pub exclude_models: Vec<String>,
    /// The emitter cut the LINKS INTO the excluded models: a kept link field
    /// holds no value whose target was known, at emit, to be a record of a
    /// model in `exclude_models` — the target was a record of the emitter's
    /// input, or every target model the field declares is excluded. Their ids
    /// are then in no store of the head. A link whose target's model could not
    /// be established (a record outside the input, under a field that declares
    /// no target models or a kept one) is NOT cut.
    ///
    /// Absent (`false`) on a head emitted before the rule, which may still
    /// hold such ids in kept link fields: re-emit it. Additive: a reader that
    /// ignores the marker is as safe as one that reads it, the data being
    /// absent. Written only for a tier that excludes a model.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub links_cut: bool,
}

/// Owner-declared provenance & currency metadata for one emitted head.
///
/// This is **presentation and policy**, NOT cryptographic identity: the
/// attestation's signing key is what *proves* who emitted a head; these fields
/// are the human-facing label, data-currency, recognition colour, and refresh
/// cadence a reader shows *beside* that proof. A reviewer-register UI shows the
/// key fingerprint; a field-register UI shows `owner_display_name`.
///
/// **Why this earns a manifest field when per-field layout did not** (see
/// [`ModelManifest`]): these are **not derivable** from the schema — they are
/// facts only the owner knows, declared at emit. And they are **domain-agnostic**:
/// every slice has an owner, a currency date, a display colour, and a refresh
/// cadence — a Goidelic-dictionary slice exactly as much as a building slice. RM
/// stores and compares them; it names no domain default (the "ageing after 6h"
/// threshold is the *owner's* policy expressed in `freshness_window_secs`, never
/// RM's).
///
/// All four are caller-provided at emit (flags/config), never wall-clock — so the
/// manifest, and therefore `snapshot_id`, stays reproducible for identical input.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProvenanceManifest {
    /// Human-readable owner/source name for the field-register trust UI, e.g.
    /// `"City Council · Asset Register"`. The attestation carries the signer;
    /// this is the label shown next to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_display_name: Option<String>,
    /// The data's currency: when the OWNER asserts this content was valid — NOT
    /// the build time (owner-provided, so deterministic and meaningful). RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    /// Owner-declared recognition colour (hex, e.g. `"#2F7F7A"`) for the per-fact
    /// provenance swatch. A recognition aid only — never the sole carrier of
    /// identity (always paired with the name in the UI).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_colour: Option<String>,
    /// Owner-declared freshness window, in seconds: past `as_of + window` a reader
    /// SHOULD present the slice as "ageing". The number is the owner's policy; RM
    /// only stores and compares it, and names no domain default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freshness_window_secs: Option<u64>,
}

/// **Split-layers pairing (spike, split-layers handoff §7).** Declares that this
/// snapshot is one half of an owner's **open/closed layer pair** for one model.
///
/// # Why a manifest field (same test the others pass)
///
/// Like [`ProvenanceManifest`], this is **not derivable** from the schema and is
/// **domain-agnostic**: whether a model's sensitive values are declassified, how
/// they're distributed, and who may open them are facts only the *owner* declares
/// at emit. RM stores and compares them; it names no domain default.
///
/// # Independent signatures come for free
///
/// An open layer and a closed layer are **two separate snapshots** (two dirs, two
/// `manifest.json`s), composed at read by `ros-madair-duck`'s `open_layers`. Each
/// already gets its own [`snapshot_id`] over its own bytes, independently
/// attested by `emit sign`. This field only names the *pairing*; it needs no new
/// signing machinery. Because it lives in the manifest, it is covered by the
/// snapshot digest — a closed layer that lies about its own existence level or
/// grants changes its id and fails verify.
///
/// Additive: `Option`, skipped when absent, so a pre-split snapshot hashes — and
/// `snapshot_id`s — exactly as before. A reader that predates split-layers parses
/// the manifest fine and simply sees `layer = None` (one undivided layer, today's
/// behaviour). The FORMAT_VERSION gate belongs with the *full* feature (a reader
/// that can't perform openings must refuse a `closed` layer rather than show a
/// lock it can't open) — not with this metadata, which an older reader safely
/// ignores.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerPairing {
    /// Which half of the pair this snapshot is.
    pub role: LayerRole,
    /// The owner that published both halves — pairs an `open` with its `closed`.
    /// Matches [`ProvenanceManifest::owner_display_name`]'s owner in practice.
    pub owner_id: String,
    /// The model this pair covers, e.g. `"keyholders"`. An owner may publish
    /// several pairs; this disambiguates which closed layer an open layer's
    /// locked fields open.
    pub model: String,
    /// Closed-layer policy. `None` on an `open` layer. On a `closed` layer it
    /// carries everything the UI generates its strings from (§5: no hard-coded
    /// owner/role/count), and everything a reader enforces before offering to
    /// open (D1/D3/D4/D6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<ClosedPolicy>,
}

/// Which half of an open/closed pair a snapshot is (split-layers §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerRole {
    /// Readable by default: schema plus whatever the owner declassified.
    Open,
    /// Owner-signed sensitive values; opened via a grant. Encrypted at rest when
    /// distributed `on_phone`.
    Closed,
}

/// What a `closed` layer reveals and who may open it (split-layers §7, D1/D3/D4/D6).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClosedPolicy {
    /// What the *open* layer reveals about this closed layer (D1). `Values` is not
    /// a variant: declassified values live in the open layer instead, so a closed
    /// layer is always `Schema` or `Existence`.
    pub existence: ExistenceLevel,
    /// Where this closed layer lives (D6). The UI states it before the officer
    /// goes out; RM must never default an owner to `on_phone` (§8.7).
    pub distribution: Distribution,
    /// How long one opening lasts (D3). 30 min for the pilot.
    pub window_secs: u64,
    /// Roles that open this layer immediately, including offline (D4). Empty ⇒
    /// request-only.
    #[serde(default)]
    pub grants: Vec<String>,
    /// If present, roles not in `grants` may request an opening; absent ⇒ no
    /// requests accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestPolicy>,
    /// Owner-required friction on EVERY opening of this layer (board 07): a reason
    /// and/or a press-and-hold, even for a granted role. The vulnerable-person
    /// (help-register) case; absent ⇒ a granted role opens with no friction (board
    /// 12). The purposes offered are [`RequestPolicy::reasons`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction: Option<Friction>,
}

/// Existence level (D1): what the open layer says about the closed layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExistenceLevel {
    /// The kind of record exists; nothing per-subject. "Not shared" — the whole
    /// section is absent in the UI (state 3). Emit withholds counts.
    Schema,
    /// The open layer publishes a per-subject COUNT ("this building has 2"), set
    /// by the owner, never derived from the closed layer (§8.1).
    Existence,
}

/// Closed-layer distribution (D6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Distribution {
    /// Bundled encrypted on the phone; opens with no signal.
    OnPhone,
    /// Stays with its owner; fetched (and verified) when opened.
    NeedsSignal,
}

/// Request policy for roles without a standing grant (split-layers §13 / D4).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestPolicy {
    /// Human label for who approves, e.g. `"their duty officer"`.
    pub approver_label: String,
    /// The reason options the request sheet offers (§5 board 13).
    pub reasons: Vec<String>,
    /// Owner-required friction (board 07): require a reason and/or a press-and-hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction: Option<Friction>,
}

/// Owner-required friction on an opening (split-layers board 07).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct Friction {
    #[serde(default)]
    pub reason: bool,
    #[serde(default)]
    pub hold: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelManifest {
    pub slug: String,
    pub graph_id: String,
    pub spine_table: String,
    pub resource_count: usize,
    // NO per-field layout map. A field's storage/class is a pure function of its
    // datatype (concept → concept_tags, link → coarse, everything else →
    // detail-only), computed identically by emit and reader from `graph.json`
    // via `datatype_index_spec`. Materializing it here was a verbatim copy of
    // the graph plus a derivable value — I6 ("layout derivable from the schema")
    // in fact, not just in principle. If a corpus ever needs to index a strict
    // SUBSET of its concept fields, that is a pruned search graph (prune_graph),
    // not a per-field flag.
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactEntry {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

impl ArtifactEntry {
    /// Hash file CONTENT into an entry (a `path` label + byte length + sha256). No
    /// filesystem here — the caller reads the bytes, so this stays `wasm32`-clean.
    pub fn hashed(path: String, content: &[u8]) -> Self {
        ArtifactEntry {
            path,
            bytes: content.len() as u64,
            sha256: hex(&Sha256::digest(content)),
        }
    }
}

// ---------------------------------------------------------------------------
// Derived-slice provenance (an OFFLINE slice carved from signed snapshots)
// ---------------------------------------------------------------------------

/// Provenance of a DERIVED offline slice: which snapshots it was carved from, how
/// (the seed region + hop policy), what the cutter VERIFIED about each source at
/// cut time, and the slice's OWN artifact hashes.
///
/// "Derived" here means only "carved from other snapshots" and names this wire
/// type; it is NOT the publisher role [`attest::Role::Derived`] (a packager
/// vouching for a whole head), and a verified slice's trust state is
/// [`attest::HeadTrust::Slice`], signed in the [`attest::Role::Slice`] role.
///
/// # What a slice records, and what that is worth
///
/// For each source ([`SourceSnapshot`]) the cutter records the trust state it
/// established under its [`attest::TrustPolicy`] at cut time (it refuses to cut
/// from a source the policy rejects), the keys that signed the source, and the
/// source's `snapshot_id`; and it copies the source's `manifest.json` and
/// `attestations.json` — the exact bytes it judged — into the slice as
/// `layer-<i>/source-manifest.json` / `source-attestations.json`, listed and
/// hashed in [`SliceLayer::artifacts`] like every other slice file.
///
/// So from a slice ALONE a reader ([`verify::verify_slice`]) can:
///  * re-hash the slice's files against this manifest and refuse unlisted data
///    files (internal consistency);
///  * re-check the carried source manifest + attestations
///    ([`attest::check_head_bytes`]): that the publisher's key really signed a
///    manifest with that `snapshot_id`, and that the recorded signer is the one
///    in the evidence.
///
/// What a slice does NOT prove:
///  * **that its rows come from that source.** The slice's files are new Parquet
///    written by the cutter; nothing ties their bytes to the source's hashes.
///    The publisher's signature covers the source manifest, never the slice. (A
///    cryptographic subset proof needs per-row-group commitments in the source
///    manifest — not built.)
///  * **who cut it, or that the record is honest — unless the slice is signed.**
///    This manifest carries no signature of its own. UNSIGNED, anyone who can
///    write the directory can rewrite the files, their hashes and the recorded
///    trust together; the carried evidence then stops one specific lie — naming a
///    signer who never signed such a manifest — and no other. SIGNED by the
///    cutting device (a detached `attestations.json` at the slice root over
///    [`attest::slice_id`] of this file's bytes, in the slice role), the slice
///    verifies as [`attest::HeadTrust::Slice`]: the device key vouches that it
///    cut these files and that they are unaltered — which is still the device's
///    word, not the publisher's, for the rows themselves.
///  * for a source read over HTTP, that the source's DATA FILES matched its
///    manifest (range reads never compare file bytes with the manifest's hashes).
///
/// # Compatibility
///
/// The verification fields are additive and `#[serde(default)]`: a slice written
/// before they existed still parses (its sources then record no trust — `trust`
/// is empty), and an older reader ignores the new keys. `FORMAT_VERSION` is
/// unchanged.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DerivedManifest {
    pub format_version: u32,
    /// Discriminator — `"offline-slice"`.
    pub kind: String,
    /// The source snapshots this slice was carved from (base-first, one per layer).
    pub derived_from: Vec<SourceSnapshot>,
    /// The seed region `[min_lng, min_lat, max_lng, max_lat]`, if spatially seeded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<[f64; 4]>,
    /// The spatial-seed cap and the 2-hop reference cap used (`0` = no edge expansion).
    pub seed_limit: u64,
    pub hop2_ref_cap: u64,
    /// The slice's own per-layer sub-dirs and the hashes of the files written there.
    pub layers: Vec<SliceLayer>,
}

/// The `kind` discriminator of a [`DerivedManifest`].
pub const SLICE_KIND: &str = "offline-slice";
/// The name a source's `manifest.json` is copied under inside its slice layer dir.
/// (Not `manifest.json`: a layer dir must not look like a head to a reader.)
pub const SOURCE_MANIFEST_FILE: &str = "source-manifest.json";
/// The name a source's `attestations.json` is copied under inside its slice layer dir.
pub const SOURCE_ATTESTATIONS_FILE: &str = "source-attestations.json";

/// [`SourceSnapshot::trust`]: the source verified — manifest self-consistent (and,
/// for a local source, every file re-hashed) and signed by [`SourceSnapshot::signers`].
pub const SOURCE_TRUST_VERIFIED: &str = "verified";
/// [`SourceSnapshot::trust`]: the source had a manifest but no attestations.
pub const SOURCE_TRUST_UNSIGNED: &str = "unsigned";
/// [`SourceSnapshot::trust`]: the (local) source had no readable manifest; nothing was checked.
pub const SOURCE_TRUST_NO_MANIFEST: &str = "no-manifest";
/// [`SourceSnapshot::trust`]: the (local) source was itself an offline slice.
pub const SOURCE_TRUST_SLICE: &str = "slice";

/// One source snapshot a slice descends from, with what the cutter verified about
/// it AT CUT TIME (see [`DerivedManifest`] for what that does and does not prove).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceSnapshot {
    /// The source as the cutter named it: a public base URL or a local directory.
    pub url: String,
    /// The source manifest's `snapshot_id`, taken from the manifest that was
    /// JUDGED (not re-read separately). When `trust` is `"verified"` it is the id
    /// the publisher's signature binds; otherwise it is only the manifest's claim.
    pub snapshot_id: String,
    /// What the cutter established: [`SOURCE_TRUST_VERIFIED`],
    /// [`SOURCE_TRUST_UNSIGNED`] or [`SOURCE_TRUST_NO_MANIFEST`]. Empty in a slice
    /// written before this field existed (nothing recorded). Never "failed": a
    /// failing source is refused, not cut.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub trust: String,
    /// The source signers' advisory key ids (16 hex) — for display.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signer_key_ids: Vec<String>,
    /// The source signers' full public keys, `sec:publicKeyMultibase` (`z6Mk…`) —
    /// what a pin is compared against.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signers: Vec<String>,
    /// The copied source `manifest.json`, as a path relative to the slice root
    /// (`layer-<i>/source-manifest.json`); `None` if the source had none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_file: Option<String>,
    /// The copied source `attestations.json` (`layer-<i>/source-attestations.json`);
    /// `None` if the source was unsigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestations_file: Option<String>,
}

/// One layer of a slice on disk: the sub-dir and the hashes of the files written
/// there — the excised stores and the carried source evidence files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceLayer {
    pub dir: String,
    pub artifacts: Vec<ArtifactEntry>,
    /// How the source this layer was cut from composes with the layers below
    /// it ([`LayerCompose`]), copied from the source's manifest so the slice
    /// stacks as its sources did even where no source manifest was carried.
    /// Absent = edit. Covered by the slice id (it is in the slice manifest).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compose: Option<LayerCompose>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Budgets {
    pub max_result_rows: u32,
    pub max_group_count: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `snapshot_id` is skipped when empty — this is what lets the emitter
    /// hash the manifest without the id it is about to compute.
    #[test]
    fn manifest_omits_empty_snapshot_id() {
        let manifest = Manifest {
            snapshot_id: String::new(),
            format_version: FORMAT_VERSION,
            base_uri: "https://example.org/".to_string(),
            tier: None,
            provenance: None,
            layer: None,
            handlers: vec![],
            models: vec![],
            artifacts: vec![],
            budgets: Budgets {
                max_result_rows: 1000,
                max_group_count: 500,
            },
            date_coverage: Vec::new(),
            compose: None,
        };
        let json = serde_json::to_string(&manifest).unwrap();
        assert!(!json.contains("snapshot_id"), "{json}");
        // …and a manifest carrying an id round-trips (a reader must parse it).
        let with_id = Manifest {
            snapshot_id: "deadbeefdeadbeef".to_string(),
            ..manifest
        };
        let json = serde_json::to_string(&with_id).unwrap();
        let parsed: Manifest = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.snapshot_id, "deadbeefdeadbeef");
    }

    /// Provenance is additive: `None` is skipped (so an undeclared head hashes
    /// exactly as a pre-provenance one would), and a declared block round-trips.
    #[test]
    fn provenance_is_additive_and_round_trips() {
        let base = Manifest {
            snapshot_id: String::new(),
            format_version: FORMAT_VERSION,
            base_uri: "https://example.org/".to_string(),
            tier: None,
            provenance: None,
            layer: None,
            handlers: vec![],
            models: vec![],
            artifacts: vec![],
            budgets: Budgets {
                max_result_rows: 1000,
                max_group_count: 500,
            },
            date_coverage: Vec::new(),
            compose: None,
        };
        // None → the key never appears, so the manifest bytes (and snapshot_id)
        // are identical to a build that predates the field.
        let json = serde_json::to_string(&base).unwrap();
        assert!(!json.contains("provenance"), "{json}");

        let declared = Manifest {
            provenance: Some(ProvenanceManifest {
                owner_display_name: Some("City Council · Asset Register".to_string()),
                as_of: Some("2026-10-22T00:00:00Z".to_string()),
                owner_colour: Some("#2F7F7A".to_string()),
                freshness_window_secs: Some(2_592_000),
            }),
            ..base
        };
        let parsed: Manifest =
            serde_json::from_str(&serde_json::to_string(&declared).unwrap()).unwrap();
        let p = parsed.provenance.expect("provenance present");
        assert_eq!(
            p.owner_display_name.as_deref(),
            Some("City Council · Asset Register")
        );
        assert_eq!(p.freshness_window_secs, Some(2_592_000));
        // A pre-provenance reader (deserializing JSON lacking the key) gets None.
        let legacy: Manifest =
            serde_json::from_str(r#"{"format_version":3,"base_uri":"x","handlers":[],"models":[],"artifacts":[],"budgets":{"max_result_rows":1,"max_group_count":1}}"#)
                .unwrap();
        assert!(legacy.provenance.is_none());
    }

    /// **Spike 1 / handoff §11 Q1: the format expresses an open/closed pair with
    /// independent signatures.** An `open` and a `closed` manifest carry the SAME
    /// (owner, model) pairing but different roles; the pairing lives in the
    /// manifest bytes, so each produces its OWN `snapshot_id` over its OWN bytes —
    /// which is exactly what `emit sign` attests per layer. And the field is
    /// additive: an undivided manifest (`layer: None`) never emits the key, so its
    /// id is byte-identical to a pre-split build.
    #[test]
    fn layer_pairing_open_closed_independent_ids() {
        fn base() -> Manifest {
            Manifest {
                snapshot_id: String::new(),
                format_version: FORMAT_VERSION,
                base_uri: "https://example.org/".to_string(),
                tier: None,
                provenance: None,
                layer: None,
                handlers: vec![],
                models: vec![],
                artifacts: vec![],
                budgets: Budgets {
                    max_result_rows: 1000,
                    max_group_count: 500,
                },
                date_coverage: Vec::new(),
                compose: None,
            }
        }
        // Each layer's id is a digest over its artifact hashes + its own manifest.
        // Here both halves happen to carry the same artifact list, isolating the
        // variable under test: the pairing is what makes the ids differ.
        let artifacts = vec![ArtifactEntry {
            path: "tiles_x.parquet".into(),
            bytes: 1,
            sha256: "aa".repeat(32),
        }];
        let id_of = |m: &Manifest| {
            let bytes = manifest_digest_bytes(m).unwrap();
            snapshot_id(&artifacts, &bytes)
        };

        // Additive: an undivided manifest never serializes `layer`, so its bytes
        // (and id) are identical to a pre-split build.
        let undivided = base();
        assert!(!serde_json::to_string(&undivided)
            .unwrap()
            .contains("\"layer\""));

        let open = Manifest {
            layer: Some(LayerPairing {
                role: LayerRole::Open,
                owner_id: "relief-network".into(),
                model: "keyholders".into(),
                closed: None,
            }),
            ..base()
        };
        let closed = Manifest {
            layer: Some(LayerPairing {
                role: LayerRole::Closed,
                owner_id: "relief-network".into(),
                model: "keyholders".into(),
                closed: Some(ClosedPolicy {
                    existence: ExistenceLevel::Existence,
                    distribution: Distribution::OnPhone,
                    window_secs: 1800,
                    grants: vec!["field-officer-ward-4".into()],
                    request: Some(RequestPolicy {
                        approver_label: "their duty officer".into(),
                        reasons: vec!["active rescue".into(), "welfare check".into()],
                        friction: Some(Friction {
                            reason: true,
                            hold: false,
                        }),
                    }),
                    friction: Some(Friction {
                        reason: true,
                        hold: true,
                    }),
                }),
            }),
            ..base()
        };

        let (undivided_id, open_id, closed_id) = (id_of(&undivided), id_of(&open), id_of(&closed));
        // Three snapshots over the SAME artifacts, three distinct ids — the pairing
        // is covered by the signature, so a closed layer can't lie about its policy.
        assert_ne!(
            open_id, closed_id,
            "open and closed halves are independently signed"
        );
        assert_ne!(
            open_id, undivided_id,
            "a paired open layer differs from an undivided one"
        );
        assert_ne!(closed_id, undivided_id);

        // The closed policy round-trips — the UI generates its strings from this.
        let parsed: Manifest =
            serde_json::from_str(&serde_json::to_string(&closed).unwrap()).unwrap();
        let p = parsed
            .layer
            .expect("pairing")
            .closed
            .expect("closed policy");
        assert_eq!(p.existence, ExistenceLevel::Existence);
        assert_eq!(p.distribution, Distribution::OnPhone);
        assert_eq!(p.window_secs, 1800);
        assert_eq!(p.grants, vec!["field-officer-ward-4".to_string()]);
        assert_eq!(p.request.unwrap().approver_label, "their duty officer");

        // A closed layer that flips its existence level to hide that it withheld a
        // count changes its bytes, hence its id, hence fails verify against the
        // signed id — existence-leak policy is tamper-evident, not advisory.
        let mut tampered = closed.clone();
        if let Some(l) = tampered.layer.as_mut() {
            if let Some(c) = l.closed.as_mut() {
                c.existence = ExistenceLevel::Schema;
            }
        }
        assert_ne!(
            id_of(&tampered),
            closed_id,
            "altering the policy moves the id"
        );
    }
}
