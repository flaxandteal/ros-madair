// SPDX-License-Identifier: AGPL-3.0-or-later
//! `remember`: the one write tool. A server started with a memory directory
//! (`--memory <dir>`) records facts a caller learns as tiles in a per-player
//! **contributing** overlay stacked over the base it was opened on; a server
//! started without one has no such tool and writes nothing.
//!
//! # The directory
//!
//! ```text
//! <dir>/layer.json       the layer's id namespace (made once) and, when one was
//!                        given (`--memory-name`), its display name
//! <dir>/journal.jsonl    one line per remembered or forgotten fact: THE source of truth
//! <dir>/src/             the emit input, rebuilt from the journal on every write
//! <dir>/gen-<n>/         the emitted overlay head (one generation kept)
//! <dir>/current          the name of the generation in use
//! <dir>/lock             held for the life of the process: one writer per directory
//! ```
//!
//! A write validates everything first, appends to the journal, re-emits the
//! WHOLE overlay from the journal (`ros_madair_emit::emit_parquet_composing`,
//! mode `contribute`, text index over every string field), signs it when a
//! key was given, switches `current`, and reopens the session's reader on
//! the new stack, so the call that remembered a fact is followed by reads
//! that see it. The head is derived: if the process dies between the journal
//! append and the switch, the next start re-emits.
//!
//! # What a memory layer can and cannot do
//!
//! It **adds**. A remembered tile of a list-valued field group sits beside
//! the base's tiles; a remembered tile of a single-valued field group stands
//! in for the base's (`"replace": true` is required to say so; on a
//! list-valued group the same flag REMOVES the layer's OWN earlier tiles of
//! that group on the record, for every group the fact sets, and the answer
//! says what went, by what each entry said (`"replace"`, `"removed"`),
//! including that the base's entries stay).
//!
//! It **changes one entry** of a list-valued group and leaves the rest:
//! `"entry": {field: value}` (what the entry says now) or `"replaces": tile
//! id` names it. If the entry is the layer's own it is forgotten in favour of
//! the new tile; if it is the BASE's, the new tile is written under the base
//! tile's own id, which is how a contributing layer replaces one tile
//! (`Fact::supersedes`). Either way the fields not set are carried over.
//! No tombstone and no change to the format is involved.
//!
//! It writes **nested** field groups: a nested tile needs a parent tile, which
//! is the record's only entry of the parent group, the one `"entry"` or
//! `"under"` names, the one the same fact writes, or a new empty one
//! (`Fact::scaffold`) made for the purpose and dropped when nothing sits
//! under it any more.
//!
//! It can **correct or forget its own facts** (`"replaces"`, `"forget"`: the
//! overlay is re-emitted without them; what was remembered under a forgotten
//! entry goes with it). It **cannot remove a base entry**: a contributing
//! layer removes nothing below it, and `forget` refuses a tile id that is not
//! its own, saying so.
//!
//! # Retracting, and why (2026-12-03)
//!
//! A fact that is forgotten or replaced is RETRACTED, not erased: it leaves
//! the live facts (so it is in no tile, no index, and no query, facet, `find`
//! or `scene` meets it) and stays as history ([`Retired`]): what it said,
//! when it was remembered, when it was retracted, what took its place, and
//! the writer's reason. The reason is `"because"`: beside `"forget"` (for
//! every tile of the call, or per tile as `{"tile", "because"}`), and in a
//! fact that replaces (`"replaces"`, `"replace"`, `"entry"`). It is optional;
//! the answer says so when a retraction came without one. At most
//! [`BECAUSE_CHARS`] characters; like a note it is free text, in no index.
//!
//! The journal keeps all of it (a `forget` line carries `because` and
//! `replaced_by`; a fact line carries the `because` it replaced with), so the
//! history is rebuilt at every start, also from a journal written before
//! reasons existed. It is emitted with the layer (`memory_facts.parquet`,
//! the retracted rows), so a reader of the layer in a stack has it too.
//! Reads show it on request (`"history": true` on `get`, `scene` and
//! `remember … "list"`); by default a live fact that replaced something
//! carries one short marker, `"replaces_earlier": N`, and its `"because"`
//! (see [`crate::stack::HISTORY_BY_DEFAULT`]).
//!
//! A `"because"` is the reason an EARLIER fact was wrong: on a fact that
//! replaces nothing it is not kept, and the answer says so, per fact and
//! once for the call (`"reasons_not_kept"`).
//!
//! # A made record's name and description (2026-12-04)
//!
//! `{"new": {"model", "name", "description"?}}` gives a record its name and
//! description: they are carried in each fact's [`Header`] and emitted as the
//! record's entry row. Where the model also has a FIELD for one of them
//! ([`record_field`]) the two are one thing. A fact that sets the field
//! states the record's name or description; what the record was made with is
//! the field's value until then, so setting the field to something else is a
//! replacement like any other (`"replace": true`, the earlier text kept as
//! history with the reason); and the header follows the field
//! ([`Session::settle_made`]), also for a journal written before this, in
//! which a correction sat beside the first text and never replaced it.
//!
//! # What is written, and in what form
//!
//! [`unwritable`] is the one statement of which datatypes are written;
//! `stored_value` turns a caller's value into the tile form, and is where
//! every check on a value is made:
//!
//! | datatype | tile form | checked |
//! |---|---|---|
//! | `string` | `{lang: {"value", "direction"}}` | non-empty |
//! | `number`, `boolean` | the JSON value | its JSON type |
//! | `date`, `edtf` | the string | `ros_madair_handlers::date_bounds` reads it |
//! | `reference` | a list of list-item ids | each in the field's vocabulary |
//! | `concept` | the id of the concept's preferred-label VALUE | in the field's vocabulary; exactly one |
//! | `concept-list` | a list of such value ids | each in the field's vocabulary |
//! | `resource-instance(-list)` | `[{"resourceId"}]` | readable, of a model the field allows |
//! | `geojson-feature-collection` | a FeatureCollection | `ros_madair_handlers::geojson::feature_collection` |
//!
//! A concept's value id is what Arches and alizarin store (alizarin's
//! `coerce_concept_value`); the concept store is keyed by concept id, and the
//! overlay carries no vocabulary to map one to the other, so the write hands
//! the emitter the mapping for the values it stored (`restate.json`, see
//! `ros_madair_emit`). The same file restates the base record's map pin and
//! render columns, which the overlay's entry row would otherwise blank.
//!
//! # Notes and times travel with the layer
//!
//! A fact's `note` and the time it was remembered are journalled, and since
//! 2026-12-03 also emitted: the write hands the emitter a `memory_facts.json`
//! beside the tiles, which becomes the head's `memory_facts.parquet`
//! ([`ros_madair_format::MEMORY_FACTS_FILE`]: listed and hashed in the
//! manifest, so signed with the rest). Anyone who reads the layer in a stack
//! therefore gets the note and the time with the value ([`crate::stack`]).
//! Notes are NOT searchable: they are in no text index. The layer's display
//! name goes into the manifest (`provenance.owner_display_name`).
//!
//! `"list": true` writes nothing: it pages through the layer's own facts
//! (tile id, record, fields, note, when), oldest first; with `"history":
//! true`, through the facts it has retracted instead.
//!
//! # The tier
//!
//! A fact is refused when its record is of an excluded model, when a field is
//! in an excluded nodegroup, or when a link target is not a record this stack
//! lets the caller read (whether it is absent or excluded is not said). A
//! name is taken, for the subject or for a link target, only when `find`
//! calls it `unique`, and `find` never names an excluded record.
//!
//! That is validation. The layer's FILES are held to the tier by the emitter:
//! a session whose stack declares a tier emits its layer UNDER that tier
//! ([`Session::stack_tier`]), so the head declares the same exclusions as the
//! stack it was written over and nothing under a withheld field group or
//! model is staged, whatever the journal says. A layer written over a FULL
//! base declares no tier and may hold anything its writer read: it is never
//! to be handed to a tiered reader as it is. [`Session::cut_memory`] makes
//! the copy that can be (`docs/design/memory-layer-tier.md`).
//!
//! # Rumour and canon
//!
//! Every read marks what came from here: see [`Memory::mark`] and the
//! `remembered` keys of `get`, `scene`, `find` and `query`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ros_madair_emit::{ClusterConfig, TextIndexConfig};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::entity::lookup;
use crate::fields::Want;
use crate::request::{FieldSlot, GuessSpec, Slot, ValueSlot};
use crate::resolve::Resolver;
use crate::session::Session;
use crate::slots::Pick;

/// Facts one call may carry.
pub const MAX_FACTS: usize = 50;
/// The longest display name a layer may declare (`--memory-name`).
pub const LAYER_NAME_CHARS: usize = 40;
/// The longest reason (`"because"`) a retraction or a replacement may carry.
/// A reason is a short sentence, not a place for prose; the limit holds
/// whether or not the experimental text cap is on, and the cap does not
/// apply to it.
pub const BECAUSE_CHARS: usize = 200;
/// The base URI the overlay is emitted under when no base layer states one.
const BASE_URI: &str = "https://example.org/";

/// The record a fact is about, as the overlay's entry row must state it (the
/// topmost entry row wins in a stack, so a layer that adds one tile to a base
/// record restates that record's name and description).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub name: Option<String>,
    pub description: Option<String>,
    /// The record exists only because it was remembered.
    pub created: bool,
    /// What else the entry row of a BASE record says, restated so that the
    /// record keeps it in the caller's view: its legacy id, its map pin
    /// (`geo_descriptor`) and its two render columns, each as the stack showed
    /// it before this layer touched the record. `None` for a remembered record
    /// (the emitter computes its row) and where the base has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geo_descriptor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_fields: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One remembered tile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub tile_id: String,
    pub resource_id: String,
    pub graph_id: String,
    pub nodegroup_id: String,
    /// The tile's data: node id → value, as a tile stores it.
    pub data: Map<String, Value>,
    /// The same, for showing: field alias → the value as it reads.
    pub shown: Map<String, Value>,
    pub header: Header,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Seconds since 1970 when it was remembered.
    pub at: u64,
    /// The entry this tile sits under, for a tile of a NESTED field group
    /// (`parenttile_id`): a tile of the base, or another fact of this layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_tile: Option<String>,
    /// The tile carries the id of a tile of a LOWER layer and so stands in
    /// for it (a contributing layer's tile replaces the tile of the same id
    /// below it). Forgetting it brings the lower tile back.
    #[serde(default, skip_serializing_if = "is_false")]
    pub supersedes: bool,
    /// A parent entry with no values of its own, made only so that a nested
    /// value had an entry to sit under. Not a fact: it is not listed, and it
    /// goes when the last fact under it does.
    #[serde(default, skip_serializing_if = "is_false")]
    pub scaffold: bool,
    /// The tile's place among the entries of its group: 0 for a tile of the
    /// layer's own, the base tile's for one that stands in for it (so the
    /// entry stays where it was in the list).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sortorder: i32,
    /// Why this fact replaced what it replaced (an earlier fact of the
    /// layer's own, or the value of a lower layer it stands in for), in the
    /// writer's words. `None`: it replaced nothing, or no reason was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<String>,
}

/// A fact the layer no longer holds: forgotten, or replaced by another. It is
/// history. Nothing emits it as a tile, so nothing that answers a query can
/// meet it; it is listed only where history is asked for.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Retired {
    pub fact: Fact,
    /// Seconds since 1970 when it was retracted.
    pub retracted_at: u64,
    /// The writer's reason, if one was given.
    pub because: Option<String>,
    /// The tile id of the fact that took its place (its own id when a
    /// single-valued field's value was replaced: the tile id of such a field
    /// does not depend on the value). `None`: forgotten outright.
    pub replaced_by: Option<String>,
}

impl Retired {
    /// The retracted fact as its OWNER reads it in a history: what it said
    /// (`was`), when it was remembered (`at`) and retracted, how (`replaced`
    /// by the fact `replaced_by`, or `forgotten`), and why.
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("tile".into(), json!(self.fact.tile_id));
        o.insert("was".into(), Value::Object(self.fact.shown.clone()));
        if let Some(n) = &self.fact.note {
            o.insert("note".into(), json!(n));
        }
        o.insert("at".into(), json!(iso_utc(self.fact.at)));
        o.insert("retracted".into(), json!(iso_utc(self.retracted_at)));
        match &self.replaced_by {
            Some(by) => {
                o.insert("how".into(), json!("replaced"));
                o.insert("replaced_by".into(), json!(by));
            }
            None => {
                o.insert("how".into(), json!("forgotten"));
            }
        }
        if let Some(b) = &self.because {
            o.insert("because".into(), json!(b));
        }
        Value::Object(o)
    }
}

/// A reason as it is kept: one line, trimmed; `None` when empty. Refused
/// when longer than [`BECAUSE_CHARS`].
pub(crate) fn reason(path: &str, text: Option<&String>) -> Result<Option<String>, String> {
    let Some(text) = text
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty())
    else {
        return Ok(None);
    };
    let n = text.chars().count();
    if n > BECAUSE_CHARS {
        return Err(format!(
            "{path}: the reason is {n} characters long and a \"because\" may be at most {BECAUSE_CHARS}: say in a sentence why the earlier fact was wrong (where you learnt the new one belongs in \"note\"). Nothing was written"
        ));
    }
    Ok(Some(text))
}

/// One tile to retract, as a write plans it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Forgotten {
    pub tile_id: String,
    pub because: Option<String>,
    pub replaced_by: Option<String>,
}

fn is_zero(n: &i32) -> bool {
    *n == 0
}

/// Drop every scaffold entry nothing sits under any more.
fn prune_scaffolds(facts: &mut Vec<Fact>) {
    loop {
        let before = facts.len();
        let parents: HashSet<String> = facts.iter().filter_map(|f| f.parent_tile.clone()).collect();
        facts.retain(|f| !f.scaffold || parents.contains(&f.tile_id));
        if facts.len() == before {
            return;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Line {
    Fact(Fact),
    Forget {
        tile_id: String,
        at: u64,
        /// Why, in the writer's words (absent in a journal written before
        /// reasons were kept, or when none was given).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        because: Option<String>,
        /// The tile id of the fact that took its place, when one did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replaced_by: Option<String>,
    },
    /// A branch of the library grafted into a model ([`crate::branch`]). It
    /// holds no value: it is the schema change the facts after it are filed
    /// under, replayed over the handed model graphs at every start.
    Graft(Graft),
    /// One node added to a model ([`crate::extend`]). Like a graft it holds no
    /// value and is replayed, in journal order with the grafts.
    Extend(Extend),
}

/// A change this layer made to a model: what is replayed over the handed
/// model graphs at every start, in journal order.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SchemaChange {
    Graft(Graft),
    Extend(Extend),
}

impl SchemaChange {
    /// The model it changes.
    pub fn graph_id(&self) -> &str {
        match self {
            SchemaChange::Graft(g) => &g.graph_id,
            SchemaChange::Extend(x) => &x.graph_id,
        }
    }
}

impl Line {
    /// The schema change a line is, if it is one: the one place the two kinds
    /// of line are told from the rest.
    fn schema(&self) -> Option<SchemaChange> {
        match self {
            Line::Graft(g) => Some(SchemaChange::Graft(g.clone())),
            Line::Extend(x) => Some(SchemaChange::Extend(x.clone())),
            Line::Fact(_) | Line::Forget { .. } => None,
        }
    }
}

/// One node `extend` added to a model, as the journal keeps it: the values it
/// replays from, and the ids it was given.
///
/// alizarin's `AddNode` derives the node id from the model's graph id and the
/// alias alone, and a field group the node owns has the node's id. The two
/// ids are journalled all the same: replay makes the node again and refuses
/// to attach the memory when the ids are not these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Extend {
    /// The host model.
    pub graph_id: String,
    /// The id of the node it is attached under (the model root, a field
    /// group, a grafted or an extended group), and its alias (for messages).
    pub at_node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_alias: Option<String>,
    pub alias: String,
    /// The field's label.
    pub name: String,
    /// The ontology class, in full.
    pub class: String,
    /// The ontology property from the parent node, in full.
    pub property: String,
    /// The alizarin datatype (`string`, `number`, `edtf`, `boolean`,
    /// `resource-instance`, `concept`, `concept-list`, `duration`,
    /// `relative-time`, `semantic`).
    pub datatype: String,
    /// Whether a record (or an entry of the parent group) holds several.
    #[serde(default, skip_serializing_if = "is_false")]
    pub many: bool,
    /// A link field: the graph ids of the models it may point at.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
    /// A term field (`concept`, `concept-list`): the id of the collection of
    /// the head its terms are taken from (the node's `rdmCollection`).
    /// Absent in older journals and on every other type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection: Option<String>,
    /// A `duration` or `relative-time` field: the node config it was made
    /// with (`unit`, and a relative-time's `epochDefault`). Absent on every
    /// other type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Value>,
    /// The ids alizarin gave: the node, and the field group it is in.
    pub node_id: String,
    pub nodegroup_id: String,
    /// Seconds since 1970 when it was added.
    pub at: u64,
    /// The publication id of each model this line leans on, as it was when
    /// the line was made (graph id → publication id): the host model and the
    /// models its links point at. `overview` reads it to say where the models
    /// have changed since (`crate::drift`). Absent in older journals.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models_as_made: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<String>,
}

/// One graft, as the journal keeps it: the values it replays from.
///
/// A graft is always made with no id suffix and no alias prefix, so these
/// values determine the grafted graph: two layers that journal the same
/// `(branch_graph_id, sha256, graph_id, at_node, property)` hold the same
/// field ids.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Graft {
    /// The branch's name, as the library offered it (for messages).
    pub branch: String,
    pub branch_graph_id: String,
    /// The branch's publication id (alizarin's origin mark on every grafted
    /// node). It does NOT change when the branch does: see `sha256`.
    pub publication: String,
    /// SHA-256 of the branch FILE as it was when grafted, in hex. Replay
    /// refuses a library whose file for this branch has other content.
    pub sha256: String,
    /// The host model.
    pub graph_id: String,
    /// The id of the node the branch is attached to (the model root, or a
    /// field group), and its alias (for messages).
    pub at_node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_alias: Option<String>,
    /// The ontology property on the edge from that node to the branch root.
    pub property: String,
    /// Seconds since 1970 when it was grafted.
    pub at: u64,
    /// The publication id of each model this line leans on, as it was when
    /// the line was made (graph id → publication id): the host model and the
    /// models its links point at. `overview` reads it to say where the models
    /// have changed since (`crate::drift`). Absent in older journals.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models_as_made: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<String>,
}

/// The grafts and extensions a journal names, in order. Other lines are not
/// parsed; a line that says it is one of the two and cannot be read is an error.
pub fn journal_schema(journal: &Path) -> Result<Vec<SchemaChange>, String> {
    let Ok(text) = fs::read_to_string(journal) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains("\"op\":\"graft\"") || l.contains("\"op\":\"extend\""))
    {
        match serde_json::from_str::<Line>(line) {
            Ok(line) => out.extend(line.schema()),
            Err(e) => return Err(format!("{} line {}: {e}", journal.display(), n + 1)),
        }
    }
    Ok(out)
}

/// Apply one journal line to the live facts, moving what it retracts to the
/// history. The one statement of what a line does: replay at start and a
/// write both go through it.
fn apply(facts: &mut Vec<Fact>, retired: &mut Vec<Retired>, line: Line) {
    match line {
        Line::Fact(f) => {
            if let Some(at) = facts.iter().position(|x| x.tile_id == f.tile_id) {
                let old = facts.remove(at);
                // The same tile id with other data: the value was replaced
                // (a single-valued field, or an entry standing in for a
                // base entry, set again). The same data is the same fact
                // restated (moved under another parent, or simply repeated).
                if !old.scaffold && old.data != f.data {
                    retired.push(Retired {
                        retracted_at: f.at,
                        because: f.because.clone(),
                        replaced_by: Some(f.tile_id.clone()),
                        fact: old,
                    });
                }
            }
            facts.push(f);
        }
        Line::Forget {
            tile_id,
            at,
            because,
            replaced_by,
        } => {
            if let Some(i) = facts.iter().position(|x| x.tile_id == tile_id) {
                let old = facts.remove(i);
                if !old.scaffold {
                    retired.push(Retired {
                        fact: old,
                        retracted_at: at,
                        because,
                        replaced_by,
                    });
                }
            }
        }
        // A graft or an extension holds no fact: `Memory::schema` keeps it.
        Line::Graft(_) | Line::Extend(_) => {}
    }
}

/// What the last write cost.
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteCost {
    pub emit_ms: f64,
    pub sign_ms: f64,
}

/// An attached memory directory.
pub struct Memory {
    dir: PathBuf,
    key: Option<PathBuf>,
    namespace: uuid::Uuid,
    /// The display name the layer declares (`layer.json`, `--memory-name`).
    name: Option<String>,
    /// The live facts (remembered and not forgotten), in journal order.
    facts: Vec<Fact>,
    /// The retracted facts, oldest retraction first: history, never emitted
    /// as tiles.
    retired: Vec<Retired>,
    /// The grafts and the extensions (`extend`), in journal order: what is
    /// replayed over the handed model graphs.
    schema: Vec<SchemaChange>,
    generation: u64,
    /// The tier the layer is emitted under: the exclusions of the stack the
    /// session reads through ([`Session::stack_tier`]). `None`: no layer of
    /// that stack declares a tier.
    tier: Option<ros_madair_emit::TierFilter>,
    _lock: fs::File,
}

/// A tier's exclusions as one line of text, in a stable order (for the
/// fingerprint of what a head was emitted from).
fn tier_text(tier: &ros_madair_emit::TierFilter) -> String {
    let sorted = |ids: &HashSet<String>| {
        let mut v: Vec<&str> = ids.iter().map(String::as_str).collect();
        v.sort();
        v.join(",")
    };
    format!(
        "{}|models={}|nodegroups={}",
        tier.name,
        sorted(&tier.exclude_models),
        sorted(&tier.exclude_nodegroups)
    )
}

/// What one emit of a layer is made from, besides the facts: see
/// [`Memory::emit_layer`].
struct EmitInput<'a> {
    graphs: &'a HashMap<String, Value>,
    languages: &'a [String],
    base_uri: &'a str,
    value_concepts: &'a BTreeMap<String, String>,
    /// The tier applied, if any.
    tier: Option<&'a ros_madair_emit::TierFilter>,
    /// Records the emit is only TOLD of, `(record id, graph id)`: targets of
    /// the tier's link cut that the facts do not themselves file. They are
    /// written as bare records of an excluded model, which the emitter reads
    /// for the cut and never emits.
    withheld_targets: &'a [(String, String)],
    key: Option<&'a Path>,
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn io(what: &str, path: &Path, e: std::io::Error) -> String {
    format!("memory: {what} {}: {e}", path.display())
}

impl Memory {
    /// Attach `dir` (made if absent), take its lock and replay its journal.
    pub fn open(dir: &Path, key: Option<&Path>) -> Result<Memory, String> {
        Memory::open_named(dir, key, None)
    }

    /// [`open`](Self::open), declaring the layer's display name: `name` is
    /// written to `layer.json` and goes into every head emitted from now on
    /// (`manifest.provenance.owner_display_name`), which is what a reader of
    /// a stack sees in the layer's label. `None` keeps the name the directory
    /// already declares, if any.
    pub fn open_named(
        dir: &Path,
        key: Option<&Path>,
        name: Option<&str>,
    ) -> Result<Memory, String> {
        fs::create_dir_all(dir).map_err(|e| io("cannot create", dir, e))?;
        let lock_path = dir.join("lock");
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(|e| io("cannot open", &lock_path, e))?;
        if lock.try_lock().is_err() {
            return Err(format!(
                "memory: {} is in use by another server (one writer per memory directory)",
                dir.display()
            ));
        }
        let layer_path = dir.join("layer.json");
        let given = match name.map(str::trim) {
            Some(n)
                if n.is_empty()
                    || n.chars().count() > LAYER_NAME_CHARS
                    || n.chars().any(char::is_control) =>
            {
                return Err(format!(
                    "memory: a layer name is 1 to {LAYER_NAME_CHARS} characters on one line"
                ));
            }
            other => other.map(String::from),
        };
        let (namespace, declared) = match fs::read_to_string(&layer_path) {
            Ok(text) => {
                let v = serde_json::from_str::<Value>(&text).ok();
                let ns = v
                    .as_ref()
                    .and_then(|v| {
                        v["namespace"]
                            .as_str()
                            .and_then(|n| uuid::Uuid::parse_str(n).ok())
                    })
                    .ok_or_else(|| {
                        format!("memory: {} is not a layer file", layer_path.display())
                    })?;
                (ns, v.and_then(|v| v["name"].as_str().map(String::from)))
            }
            Err(_) => {
                let seed = format!(
                    "{}|{}|{}",
                    dir.display(),
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_nanos())
                        .unwrap_or(0)
                );
                (
                    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, seed.as_bytes()),
                    None,
                )
            }
        };
        let name = given.or(declared.clone());
        if !layer_path.is_file() || name != declared {
            let mut layer = json!({"namespace": namespace.to_string(), "what": "a Rós Madair MCP memory layer"});
            if let Some(n) = &name {
                layer["name"] = json!(n);
            }
            fs::write(&layer_path, layer.to_string())
                .map_err(|e| io("cannot write", &layer_path, e))?;
        }
        let mut facts: Vec<Fact> = Vec::new();
        let mut retired: Vec<Retired> = Vec::new();
        let mut schema: Vec<SchemaChange> = Vec::new();
        let journal = dir.join("journal.jsonl");
        if let Ok(text) = fs::read_to_string(&journal) {
            for (n, line) in text
                .lines()
                .enumerate()
                .filter(|(_, l)| !l.trim().is_empty())
            {
                let line: Line = serde_json::from_str(line)
                    .map_err(|e| format!("memory: {} line {}: {e}", journal.display(), n + 1))?;
                schema.extend(line.schema());
                apply(&mut facts, &mut retired, line);
            }
        }
        prune_scaffolds(&mut facts);
        let generation = fs::read_to_string(dir.join("current"))
            .ok()
            .and_then(|g| g.trim().strip_prefix("gen-").and_then(|n| n.parse().ok()))
            .unwrap_or(0);
        Ok(Memory {
            dir: dir.to_path_buf(),
            key: key.map(Path::to_path_buf),
            namespace,
            name,
            facts,
            retired,
            schema,
            generation,
            tier: None,
            _lock: lock,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The display name the layer declares, if any.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn signed(&self) -> bool {
        self.key.is_some()
    }

    /// Every live tile of the layer, the scaffold entries included.
    pub fn facts(&self) -> &[Fact] {
        &self.facts
    }

    /// The facts as a caller counts them: no scaffold entries.
    pub fn told(&self) -> impl Iterator<Item = &Fact> {
        self.facts.iter().filter(|f| !f.scaffold)
    }

    /// The facts the layer has retracted (forgotten or replaced), oldest
    /// retraction first.
    pub fn retired(&self) -> &[Retired] {
        &self.retired
    }

    /// The branches this layer grafted into models, in journal order.
    pub fn grafts(&self) -> impl Iterator<Item = &Graft> {
        self.schema.iter().filter_map(|c| match c {
            SchemaChange::Graft(g) => Some(g),
            SchemaChange::Extend(_) => None,
        })
    }

    /// The grafts and the extensions of this layer, in journal order.
    pub fn schema(&self) -> &[SchemaChange] {
        &self.schema
    }

    /// The nodes this layer added to models with `extend`, in journal order.
    pub fn extensions(&self) -> impl Iterator<Item = &Extend> {
        self.schema.iter().filter_map(|c| match c {
            SchemaChange::Extend(x) => Some(x),
            SchemaChange::Graft(_) => None,
        })
    }

    /// How many earlier facts the live fact `tile_id` of record `id` took the
    /// place of, directly.
    pub fn replaced_by(&self, id: &str, tile_id: &str) -> usize {
        self.retired
            .iter()
            .filter(|r| r.fact.resource_id == id && r.replaced_by.as_deref() == Some(tile_id))
            .count()
    }

    /// The overlay head to stack on the base: `None` while nothing is remembered.
    pub fn layer(&self) -> Option<PathBuf> {
        (!self.facts.is_empty() && self.generation > 0)
            .then(|| self.dir.join(format!("gen-{}", self.generation)))
            .filter(|p| p.join("manifest.json").is_file())
    }

    /// Whether the emitted overlay is behind the journal (a crash between the
    /// two, or a first start on a copied journal).
    fn stale(&self) -> bool {
        self.facts.is_empty() != self.layer().is_none()
            // A head emitted before notes and times were carried in it.
            || self.layer().is_some_and(|l| !l.join(ros_madair_format::MEMORY_FACTS_FILE).is_file())
            || fs::read_to_string(self.dir.join("emitted")).ok().map(|s| s.trim().to_string())
                != Some(self.fingerprint())
    }

    /// What the emitted overlay was built from.
    fn fingerprint(&self) -> String {
        let mut text = serde_json::to_string(&self.facts).unwrap_or_default();
        // The declared name is in the head too (nothing added without one, so
        // an unnamed layer's fingerprint is what it was).
        if let Some(n) = &self.name {
            text.push_str("|name=");
            text.push_str(n);
        }
        // So is the history (nothing added while there is none).
        if !self.retired.is_empty() {
            text.push_str("|retired=");
            text.push_str(&serde_json::to_string(&self.retired).unwrap_or_default());
        }
        // And the grafts: the head is emitted from the grafted model graphs
        // (nothing added while there is none).
        let grafts: Vec<&Graft> = self.grafts().collect();
        if !grafts.is_empty() {
            text.push_str("|grafts=");
            text.push_str(&serde_json::to_string(&grafts).unwrap_or_default());
        }
        // And the extensions, with the grafts they are interleaved with
        // (nothing added while there is none, so a layer that only grafted
        // has the fingerprint it had).
        if self.extensions().next().is_some() {
            text.push_str("|schema=");
            text.push_str(&serde_json::to_string(&self.schema).unwrap_or_default());
        }
        // And the tier the head was emitted under (nothing added without one,
        // so an untiered layer's fingerprint is what it was): the same journal
        // under another tier is another head.
        if let Some(t) = &self.tier {
            text.push_str("|tier=");
            text.push_str(&tier_text(t));
        }
        uuid::Uuid::new_v5(&self.namespace, text.as_bytes()).to_string()
    }

    /// What a read says of record `id`: `"record"` when it exists only
    /// because it was remembered, `"facts"` when it is a base record with
    /// remembered facts on it, `None` when nothing here touches it.
    pub fn mark(&self, id: &str) -> Option<&'static str> {
        let mut any = false;
        for f in self.facts.iter().filter(|f| f.resource_id == id) {
            if f.header.created {
                return Some("record");
            }
            any = true;
        }
        any.then_some("facts")
    }

    /// The remembered facts on record `id`, as a read lists them: the tile id
    /// (what `forget` and `replaces` take), the fields, the note.
    pub fn facts_json(&self, id: &str) -> Vec<Value> {
        self.told()
            .filter(|f| f.resource_id == id)
            .map(|f| {
                let mut o = Map::new();
                o.insert("tile".into(), json!(f.tile_id));
                o.insert("fields".into(), Value::Object(f.shown.clone()));
                if f.supersedes {
                    o.insert(
                        "stands_in_for".into(),
                        json!("the base's entry of the same tile id"),
                    );
                }
                if let Some(n) = &f.note {
                    o.insert("note".into(), json!(n));
                }
                self.replaced_into(&mut o, f);
                Value::Object(o)
            })
            .collect()
    }

    /// The marker on a live fact that replaced something: how many earlier
    /// facts of the layer it took the place of (`"replaces_earlier"`: there
    /// is history to ask for), and the reason it was given (`"because"`).
    fn replaced_into(&self, o: &mut Map<String, Value>, f: &Fact) {
        let n = self.replaced_by(&f.resource_id, &f.tile_id);
        if n > 0 {
            o.insert("replaces_earlier".into(), json!(n));
        }
        if let Some(b) = &f.because {
            o.insert("because".into(), json!(b));
        }
    }

    /// The retracted facts on record `id`, as a read that asks for history
    /// lists them, oldest retraction first.
    pub fn history_json(&self, id: &str) -> Vec<(u64, Value)> {
        self.retired
            .iter()
            .filter(|r| r.fact.resource_id == id)
            .map(|r| (r.retracted_at, r.to_json()))
            .collect()
    }

    /// Whether a value of field `node_id` on record `id` was remembered.
    pub fn holds(&self, id: &str, node_id: &str) -> bool {
        self.facts
            .iter()
            .any(|f| f.resource_id == id && f.data.contains_key(node_id))
    }

    /// Whether the date `raw` of field `node_id` on record `id` was remembered
    /// (a record may hold several entries of one dated field, some the base's).
    pub fn dated(&self, id: &str, node_id: &str, raw: &str) -> bool {
        self.facts.iter().any(|f| {
            f.resource_id == id && f.data.get(node_id).is_some_and(|v| v.as_str() == Some(raw))
        })
    }

    /// Whether the link from `id` through `node_id` to `target` was remembered.
    pub fn links(&self, id: &str, node_id: &str, target: &str) -> bool {
        self.facts.iter().any(|f| {
            f.resource_id == id
                && f.data
                    .get(node_id)
                    .is_some_and(|v| v.to_string().contains(&format!("\"{target}\"")))
        })
    }

    /// The id of a tile of this layer. `parent`: the entry a nested tile
    /// sits under (a top-level tile's id is as it was before nesting was
    /// written, so an existing journal keeps its ids).
    fn tile_id(
        &self,
        resource: &str,
        nodegroup: &str,
        parent: Option<&str>,
        data: Option<&Map<String, Value>>,
    ) -> String {
        let mut key = match data {
            // A list-valued group: one tile per distinct value.
            Some(d) => format!("{resource}|{nodegroup}|{}", Value::Object(d.clone())),
            // A single-valued group: one tile (per parent entry), whatever it says.
            None => format!("{resource}|{nodegroup}"),
        };
        if let Some(p) = parent {
            key.push_str("|^");
            key.push_str(p);
        }
        uuid::Uuid::new_v5(&self.namespace, key.as_bytes()).to_string()
    }

    /// `ids`, and with each the layer's own tiles that sit under it and would
    /// be left without a parent: forgetting an entry forgets what was
    /// remembered beneath it. A tile that stands in for a base tile is not
    /// followed (the base's tile, of the same id, comes back under them).
    /// `kept`: tile ids this same write restates, which therefore stay.
    fn with_children(&self, ids: &[String], kept: &HashSet<&str>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in ids {
            if !out.contains(id) {
                out.push(id.clone());
            }
        }
        let mut at = 0;
        while at < out.len() {
            let parent = out[at].clone();
            at += 1;
            if self
                .facts
                .iter()
                .any(|f| f.tile_id == parent && f.supersedes)
            {
                continue;
            }
            for f in self
                .facts
                .iter()
                .filter(|f| f.parent_tile.as_deref() == Some(parent.as_str()))
            {
                if !out.contains(&f.tile_id) && !kept.contains(f.tile_id.as_str()) {
                    out.push(f.tile_id.clone());
                }
            }
        }
        out
    }

    fn record_id(&self, graph_id: &str, name: &str) -> String {
        let folded = ros_madair_handlers::text::tokenize(name).join(" ");
        uuid::Uuid::new_v5(&self.namespace, format!("{graph_id}/{folded}").as_bytes()).to_string()
    }

    /// The journal lines a write of `add` and `forget` makes: the
    /// retractions first, then the facts.
    fn lines(add: &[Fact], forget: &[Forgotten]) -> Vec<Line> {
        let at = now();
        forget
            .iter()
            .map(|f| Line::Forget {
                tile_id: f.tile_id.clone(),
                at,
                because: f.because.clone(),
                replaced_by: f.replaced_by.clone(),
            })
            .chain(add.iter().cloned().map(Line::Fact))
            .collect()
    }

    /// The live facts and the history as they would be after `lines`.
    fn after(&self, lines: &[Line]) -> (Vec<Fact>, Vec<Retired>) {
        let (mut facts, mut retired) = (self.facts.clone(), self.retired.clone());
        for line in lines {
            apply(&mut facts, &mut retired, line.clone());
        }
        prune_scaffolds(&mut facts);
        (facts, retired)
    }

    /// Emit (and sign) the overlay `facts` make, as the NEXT generation,
    /// without switching to it: nothing the server reads has changed yet.
    /// `None` = no facts, so no overlay. `graphs`: graph id → model graph.
    /// `value_concepts`: label value id → concept id for the concept values
    /// the facts store (the overlay carries no vocabulary of its own; see
    /// `ros_madair_emit`'s `restate.json`).
    ///
    /// `retired`: the history, emitted beside the facts as rows of the fact
    /// store and as nothing else. A layer with history and NO live fact has
    /// no overlay, so its history then lives in the journal alone.
    ///
    /// Emitted under the tier of the stack the session reads through
    /// ([`Session::stack_tier`]), when it has one: the head then declares the
    /// stack's exclusions and holds nothing under them.
    fn stage(
        &self,
        facts: &[Fact],
        retired: &[Retired],
        graphs: &HashMap<String, Value>,
        languages: &[String],
        base_uri: &str,
        value_concepts: &BTreeMap<String, String>,
    ) -> Result<(Option<PathBuf>, WriteCost), String> {
        if facts.is_empty() {
            return Ok((None, WriteCost::default()));
        }
        let out = self.dir.join(format!("gen-{}", self.generation + 1));
        let input = EmitInput {
            graphs,
            languages,
            base_uri,
            value_concepts,
            tier: self.tier.as_ref(),
            withheld_targets: &[],
            key: self.key.as_deref(),
        };
        let cost = self.emit_layer(&self.dir.join("src"), &out, facts, retired, &input)?;
        Ok((Some(out), cost))
    }

    /// Write the emit input for `facts` (and the history `retired`) to `src`,
    /// replacing what is there, emit it to `out` as a contributing head with
    /// this layer's name, and sign it when a key is given. `src` is left in
    /// place: the caller decides whether it is kept.
    fn emit_layer(
        &self,
        src: &Path,
        out: &Path,
        facts: &[Fact],
        retired: &[Retired],
        input: &EmitInput<'_>,
    ) -> Result<WriteCost, String> {
        let EmitInput {
            graphs,
            languages,
            base_uri,
            value_concepts,
            tier,
            withheld_targets,
            key,
        } = *input;
        let mut cost = WriteCost::default();
        let started = Instant::now();
        let _ = fs::remove_dir_all(src);
        fs::create_dir_all(src.join("graphs")).map_err(|e| io("cannot create", src, e))?;
        let lang = languages.first().map(String::as_str).unwrap_or("en");
        // graph id → record id → (header, tiles), in a stable order.
        let mut by_graph: BTreeMap<&str, BTreeMap<&str, (&Header, Vec<Value>)>> = BTreeMap::new();
        for f in facts {
            let record = by_graph
                .entry(&f.graph_id)
                .or_default()
                .entry(&f.resource_id)
                .or_insert((&f.header, Vec::new()));
            // The latest header is the one stated.
            record.0 = &f.header;
            record.1.push(json!({
                "tileid": f.tile_id, "nodegroup_id": f.nodegroup_id, "parenttile_id": f.parent_tile,
                "resourceinstance_id": f.resource_id, "sortorder": f.sortorder, "provisionaledits": null, "data": f.data,
            }));
        }
        // What the overlay restates of the base (the topmost entry row wins
        // whole): each touched base record's map pin and render columns, and
        // the concept each stored label value id stands for.
        let mut restated = Map::new();
        for (id, (header, _)) in by_graph.values().flatten() {
            let mut e = Map::new();
            for (key, value) in [
                ("geo_descriptor", &header.geo_descriptor),
                ("render_summary", &header.render_summary),
                ("render_fields", &header.render_fields),
            ] {
                if let Some(v) = value {
                    e.insert(key.into(), json!(v));
                }
            }
            if !header.created && !e.is_empty() {
                restated.insert(id.to_string(), Value::Object(e));
            }
        }
        if !restated.is_empty() || !value_concepts.is_empty() {
            let path = src.join(ros_madair_emit::RESTATE_FILE);
            fs::write(
                &path,
                json!({"value_concepts": value_concepts, "entries": restated}).to_string(),
            )
            .map_err(|e| io("cannot write", &path, e))?;
        }
        // When each fact was remembered and its note: emitted beside the
        // tiles (`memory_facts.parquet`), so a reader of the layer has them.
        let told: Vec<Value> = facts
            .iter()
            .filter(|f| !f.scaffold)
            .map(|f| {
                json!({"tile": f.tile_id, "resource": f.resource_id, "at": f.at, "note": f.note,
                       "new_record": f.header.created, "stands_in": f.supersedes, "because": f.because})
            })
            .collect();
        // What was retracted: what it said, when, why, and what took its place.
        let gone: Vec<Value> = retired
            .iter()
            .map(|r| {
                json!({"tile": r.fact.tile_id, "resource": r.fact.resource_id, "graph": r.fact.graph_id, "nodegroup": r.fact.nodegroup_id,
                       "at": r.fact.at, "note": r.fact.note, "new_record": r.fact.header.created, "stands_in": r.fact.supersedes,
                       "retracted_at": r.retracted_at, "because": r.because, "replaced_by": r.replaced_by, "data": r.fact.data})
            })
            .collect();
        let path = src.join(ros_madair_emit::MEMORY_FACTS_INPUT);
        fs::write(&path, json!({"facts": told, "retracted": gone}).to_string())
            .map_err(|e| io("cannot write", &path, e))?;
        let provenance = self
            .name
            .as_ref()
            .map(|n| ros_madair_format::ProvenanceManifest {
                owner_display_name: Some(n.clone()),
                ..Default::default()
            });
        let mut text_by_graph: HashMap<String, ClusterConfig> = HashMap::new();
        for (graph_id, records) in &by_graph {
            let graph = graphs
                .get(*graph_id)
                .ok_or_else(|| format!("memory: no model graph for {graph_id}"))?;
            let path = src.join("graphs").join(format!("{graph_id}.json"));
            fs::write(&path, json!({"graph": [graph]}).to_string())
                .map_err(|e| io("cannot write", &path, e))?;
            let resources: Vec<Value> = records
                .iter()
                .map(|(id, (header, tiles))| {
                    let name = header.name.clone().unwrap_or_default();
                    json!({
                        "resourceinstance": {
                            "resourceinstanceid": id, "graph_id": graph_id, "name": name, "legacyid": header.legacy_id,
                            "descriptors": {lang: {"name": name, "description": header.description.clone().unwrap_or_default(), "map_popup": ""}},
                        },
                        "tiles": tiles,
                    })
                })
                .collect();
            let rdir = src.join("resources").join(graph_id);
            fs::create_dir_all(&rdir).map_err(|e| io("cannot create", &rdir, e))?;
            let path = rdir.join("memory.json");
            fs::write(
                &path,
                json!({"business_data": {"resources": resources}}).to_string(),
            )
            .map_err(|e| io("cannot write", &path, e))?;
            text_by_graph.insert(
                graph_id.to_string(),
                ClusterConfig {
                    text: Some(TextIndexConfig {
                        all_string_nodes: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );
        }
        if !withheld_targets.is_empty() {
            // Read by the emitter's link cut (every record's id and model is
            // read before anything is written); a record of an excluded model
            // is never emitted.
            let stubs: Vec<Value> = withheld_targets
                .iter()
                .map(|(id, graph_id)| {
                    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": graph_id, "name": "", "legacyid": null,
                                               "descriptors": {lang: {"name": "", "description": "", "map_popup": ""}}},
                           "tiles": []})
                })
                .collect();
            let rdir = src.join("resources").join("withheld-link-targets");
            fs::create_dir_all(&rdir).map_err(|e| io("cannot create", &rdir, e))?;
            let path = rdir.join("targets.json");
            fs::write(
                &path,
                json!({"business_data": {"resources": stubs}}).to_string(),
            )
            .map_err(|e| io("cannot write", &path, e))?;
        }
        let _ = fs::remove_dir_all(out);
        ros_madair_emit::emit_parquet_composing(
            &src.to_string_lossy(),
            &out.to_string_lossy(),
            base_uri,
            &ros_madair_handlers::default_registry(),
            &text_by_graph,
            tier,
            provenance.as_ref(),
            None,
            ros_madair_format::ComposeMode::Contribute,
            &mut |_| std::ops::ControlFlow::Continue(()),
        )
        .map_err(|e| format!("memory: emitting the overlay: {e}"))?;
        cost.emit_ms = started.elapsed().as_secs_f64() * 1e3;
        if let Some(key) = key {
            let started = Instant::now();
            ros_madair_emit::sign_head(out, key)
                .map_err(|e| format!("memory: signing the overlay: {e}"))?;
            cost.sign_ms = started.elapsed().as_secs_f64() * 1e3;
        }
        Ok(cost)
    }

    /// Throw a staged generation away (the stack would not open with it).
    fn discard(&self, staged: Option<&Path>) {
        if let Some(dir) = staged {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// Make a staged generation the one in use: journal the change durably
    /// FIRST (the journal is the truth; the head is derived from it), then
    /// switch `current` and drop the generation it replaces.
    fn commit(
        &mut self,
        facts: Vec<Fact>,
        retired: Vec<Retired>,
        lines: &[Line],
        staged: Option<&Path>,
    ) -> Result<(), String> {
        if !lines.is_empty() {
            let path = self.dir.join("journal.jsonl");
            let mut file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|e| io("cannot open", &path, e))?;
            let mut text = String::new();
            for line in lines {
                text.push_str(&serde_json::to_string(line).unwrap());
                text.push('\n');
            }
            file.write_all(text.as_bytes())
                .and_then(|_| file.sync_all())
                .map_err(|e| io("cannot write", &path, e))?;
        }
        self.facts = facts;
        self.retired = retired;
        self.schema.extend(lines.iter().filter_map(Line::schema));
        let old = self.generation;
        match staged {
            Some(_) => {
                let tmp = self.dir.join("current.tmp");
                fs::write(&tmp, format!("gen-{}", old + 1))
                    .map_err(|e| io("cannot write", &tmp, e))?;
                fs::rename(&tmp, self.dir.join("current"))
                    .map_err(|e| io("cannot switch", &tmp, e))?;
                self.generation = old + 1;
            }
            None => {
                let _ = fs::remove_file(self.dir.join("current"));
            }
        }
        let _ = fs::write(self.dir.join("emitted"), self.fingerprint());
        if old > 0 {
            let _ = fs::remove_dir_all(self.dir.join(format!("gen-{old}")));
        }
        Ok(())
    }
}

// ------------------------------------------------------------- the request

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewRecord {
    pub model: crate::request::ModelSlot,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub allow_duplicate: bool,
    /// Make the record although a record of ANOTHER model has its name: the
    /// caller says they are different things.
    #[serde(default)]
    pub separate: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum About {
    New { new: NewRecord },
    Record(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FactIn {
    pub about: About,
    /// Field (alias or name) → value.
    pub set: Map<String, Value>,
    #[serde(default)]
    pub note: Option<String>,
    /// Required to set a single-valued field group the record already has.
    #[serde(default)]
    pub replace: bool,
    /// The entry this fact CHANGES, by tile id: a remembered tile (it is
    /// forgotten in favour of this fact) or an entry of the base (this fact
    /// then stands in for it). The entry's other fields are kept.
    #[serde(default)]
    pub replaces: Option<String>,
    /// The entry this fact changes, by what it says: field → value of the
    /// SAME field group, matching exactly one of the record's entries of it.
    #[serde(default)]
    pub entry: Option<Map<String, Value>>,
    /// For a field of a NESTED field group: the tile id of the parent entry
    /// to write under, or `"new"` for a new parent entry. Not needed when the
    /// record has one parent entry or none.
    #[serde(default)]
    pub under: Option<String>,
    /// Why this fact replaces what it replaces (`replaces`, `replace`,
    /// `entry`): kept with the retracted fact and shown with this one.
    #[serde(default)]
    pub because: Option<String>,
}

/// A remembered tile to forget: its id, or its id with the reason.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ForgetIn {
    Tile(String),
    Why(ForgetWhy),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgetWhy {
    pub tile: String,
    #[serde(default)]
    pub because: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RememberRequest {
    #[serde(default)]
    pub facts: Vec<FactIn>,
    /// Remembered tiles to forget.
    #[serde(default)]
    pub forget: Vec<ForgetIn>,
    /// Why the tiles in `forget` are retracted (one reason for all of them;
    /// a tile given as `{"tile", "because"}` has its own).
    #[serde(default)]
    pub because: Option<String>,
    /// `list`: page through the RETRACTED facts instead of the live ones.
    #[serde(default)]
    pub history: bool,
    #[serde(default)]
    pub dry_run: bool,
    /// Read back what the layer holds instead of writing: one page of facts.
    #[serde(default)]
    pub list: bool,
    /// `list`: facts per page (default [`LIST_PAGE`], at most [`MAX_FACTS`]).
    #[serde(default)]
    pub limit: Option<u32>,
    /// `list`: facts to skip.
    #[serde(default)]
    pub offset: Option<u32>,
}

/// Facts a `list` page holds when `limit` is not given.
pub const LIST_PAGE: usize = 20;
/// Terms a refusal of an out-of-vocabulary term names.
const NEAREST_NAMED: usize = 3;

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SSZ`.
pub(crate) fn iso_utc(at: u64) -> String {
    let (days, rest) = ((at / 86_400) as i64, at % 86_400);
    // Civil date from a day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// `remember` with `"list": true`: what the memory layer holds, the layer's
/// own facts only, in the order they were remembered, one page at a time.
fn list(s: &Session, req: &RememberRequest) -> Result<Value, String> {
    let mem = s.memory.as_ref().ok_or("no memory directory")?;
    if !req.facts.is_empty() || !req.forget.is_empty() || req.dry_run {
        return Err("remember: \"list\" reads what is remembered and writes nothing: give it without \"facts\", \"forget\" or \"dry_run\"".into());
    }
    if req.because.is_some() {
        return Err(
            "remember: \"because\" gives the reason for a \"forget\"; a \"list\" writes nothing"
                .into(),
        );
    }
    let limit = req
        .limit
        .map(|l| l as usize)
        .unwrap_or(LIST_PAGE)
        .clamp(1, MAX_FACTS);
    let offset = req.offset.unwrap_or(0) as usize;
    let about_of = |f: &Fact| {
        let mut about = Map::new();
        about.insert("id".into(), json!(f.resource_id));
        if let Some(n) = &f.header.name {
            about.insert("name".into(), json!(n));
        }
        about.insert(
            "model".into(),
            json!(s
                .model_index(&f.graph_id)
                .map(|m| s.models[m].name.clone())
                .unwrap_or_else(|| f.graph_id.clone())),
        );
        if f.header.created {
            about.insert("new_record".into(), json!(true));
        }
        Value::Object(about)
    };
    if req.history {
        // The retracted facts, oldest retraction first: what was believed,
        // what took its place and why. Read from the journal's replay, so a
        // record that is wholly gone is listed too.
        let total = mem.retired().len();
        let page: Vec<Value> = mem
            .retired()
            .iter()
            .skip(offset)
            .take(limit)
            .map(|r| {
                let mut o = r.to_json();
                o["about"] = about_of(&r.fact);
                o
            })
            .collect();
        let shown = offset.min(total) + page.len();
        let mut out = Map::new();
        out.insert("retracted".into(), Value::Array(page));
        out.insert("total".into(), json!(total));
        if total > shown {
            out.insert("more".into(), json!(total - shown));
            out.insert("next_offset".into(), json!(shown));
        }
        out.insert(
            "note".into(),
            json!("facts you remembered and later forgot or replaced, oldest retraction first: history, in no query. \"was\" is what the fact said, \"at\" when it was remembered, \"retracted\" when it was retracted (UTC), \"how\" whether it was replaced (by the fact \"replaced_by\") or forgotten, \"because\" the reason given. Without \"history\" the list is of your live facts."),
        );
        if let Some(own) = s.stack.own.filter(|_| s.labelled() || mem.name().is_some()) {
            out.insert("layer".into(), json!(s.layer_label(own)));
        }
        out.insert("source".into(), s.source(false));
        return Ok(Value::Object(out));
    }
    let total = mem.told().count();
    let page: Vec<Value> = mem
        .told()
        .skip(offset)
        .take(limit)
        .map(|f| {
            let mut o = Map::new();
            o.insert("tile".into(), json!(f.tile_id));
            o.insert("about".into(), about_of(f));
            o.insert("fields".into(), Value::Object(f.shown.clone()));
            if let Some(p) = &f.parent_tile {
                o.insert("under".into(), json!(p));
            }
            if f.supersedes {
                o.insert(
                    "stands_in_for".into(),
                    json!("the base's entry of the same tile id"),
                );
            }
            if let Some(n) = &f.note {
                o.insert("note".into(), json!(n));
            }
            o.insert("at".into(), json!(iso_utc(f.at)));
            mem.replaced_into(&mut o, f);
            Value::Object(o)
        })
        .collect();
    let shown = offset.min(total) + page.len();
    let mut out = Map::new();
    out.insert("facts".into(), Value::Array(page));
    out.insert("total".into(), json!(total));
    if !mem.retired().is_empty() {
        out.insert("retracted".into(), json!(mem.retired().len()));
    }
    if total > shown {
        out.insert("more".into(), json!(total - shown));
        out.insert("next_offset".into(), json!(shown));
    }
    out.insert(
        "note".into(),
        json!("your own remembered facts only, oldest first (none of the base's). \"tile\" is what \"forget\" and \"replaces\" take; \"at\" is when it was remembered (UTC). \"replaces_earlier\": the fact took the place of that many earlier ones (\"because\": why); \"retracted\": how many facts you have forgotten or replaced in all. \"list\": true with \"history\": true lists those, with what each said and why it went."),
    );
    // Whose facts these are, as every other layer's reader sees them named.
    if let Some(own) = s.stack.own.filter(|_| s.labelled() || mem.name().is_some()) {
        out.insert("layer".into(), json!(s.layer_label(own)));
    }
    if !mem.signed() {
        out.insert(
            "unsigned".into(),
            json!("the memory layer is not signed (no --memory-key)"),
        );
    }
    out.insert("source".into(), s.source(false));
    Ok(Value::Object(out))
}

/// A value that names something: a plain string, or a guess object.
fn value_slot(v: &Value) -> Option<ValueSlot> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(Slot::Exact(s.trim().to_string())),
        Value::Object(o) if o.contains_key("guess") => {
            serde_json::from_value::<GuessSpec>(v.clone())
                .ok()
                .map(Slot::Guess)
        }
        _ => None,
    }
}

/// The datatypes `remember` writes, as a refusal names them.
pub const WRITTEN: &str = "string, number, boolean, date, edtf, duration, relative-time, reference, concept, concept-list, record links (resource-instance, resource-instance-list) and geojson-feature-collection";

/// Why `remember` does not write a field of `datatype`; `None` when it does.
/// The one statement of what is writable: the writer refuses by it and
/// `browse` / `overview` report it, so a caller is not invited into a refusal.
pub fn unwritable(datatype: &str) -> Option<&'static str> {
    match datatype {
        "string" | "number" | "boolean" | "date" | "edtf" | "reference" | "concept" | "concept-list" | "resource-instance"
        | "resource-instance-list" | "geojson-feature-collection" | "duration" | "relative-time" => None,
        "semantic" => Some("a grouping node: it holds no value of its own (set the fields beneath it)"),
        "file-list" => Some("files are not kept in a memory layer"),
        "domain-value" | "domain-value-list" => Some("no head the writer was checked against stores a domain value, so its tile form is unverified"),
        _ => Some("no head the writer was checked against stores this datatype, so its tile form is unverified"),
    }
}

// ------------------------------------------- the field list and the text cap

/// The limit for a record's NAME while the text cap is on, unless
/// `--memory-name-cap` says otherwise.
pub const NAME_CAP: usize = 60;
/// Characters of a field's own description the field list carries.
const FIELD_NOTE_CHARS: usize = 48;
/// Target models of a link field the field list names before it writes `…`.
const FIELD_TARGETS: usize = 5;

/// Whether `field` of `model` holds the record's display NAME (as against a
/// note). Told two ways, in this order:
///
/// 1. the model's descriptor function says so: a function of the graph with
///    `descriptor_types.name` whose `string_template` has a `<Node Name>`
///    placeholder equal to the field's node name;
/// 2. the model has no such function (the name arrives already rendered in
///    the data, as in the Cairn models): the string field whose alias is
///    exactly `name`.
///
/// Only a `string` field can be one.
pub fn is_name_field(model: &crate::session::Model, field: &crate::session::Field) -> bool {
    if field.datatype != "string" {
        return false;
    }
    let mut templates = model
        .graph
        .functions_x_graphs
        .iter()
        .flatten()
        .filter_map(|f| {
            f.config
                .get("descriptor_types")?
                .get("name")?
                .get("string_template")?
                .as_str()
        })
        .peekable();
    if templates.peek().is_none() {
        return field.alias == "name";
    }
    templates.any(|t| {
        t.split('<')
            .skip(1)
            .filter_map(|rest| rest.split_once('>'))
            .any(|(name, _)| name == field.name)
    })
}

/// The field of `model` that holds, as ONE value, a record's NAME (`kind` =
/// `"name"`) or DESCRIPTION (`"description"`): the index into its fields.
///
/// A record made in a memory layer is given both in `"new"`, and they go to
/// its entry row (what `get` puts on top and `find` matches). Where the model
/// also has a FIELD for one of them, the two are one thing said twice: the
/// field's value is the record's name or description, and correcting one
/// corrects the other (see `plan_fact` and [`Session::settle_made`]).
///
/// Told as [`is_name_field`] tells a name field, and narrower: a `string`
/// field of a single-valued, top-level field group; where the model has a
/// descriptor function, the one whose template for `kind` is exactly
/// `<Node Name>` (a template that composes several fields has no ONE field);
/// where it has none, the field whose alias is exactly `kind`. `None`: the
/// model has no such field, and the name or description is on the entry row
/// only.
pub fn record_field(model: &crate::session::Model, kind: &str) -> Option<usize> {
    let one_value = |f: &crate::session::Field| {
        f.datatype == "string"
            && f.nodegroup
                .as_deref()
                .and_then(|ng| model.graph.get_nodegroup_by_id(ng))
                .is_some_and(|n| {
                    n.cardinality.as_deref() != Some("n")
                        && n.parentnodegroup_id.as_deref().is_none_or(str::is_empty)
                })
    };
    let templates: Vec<&str> = model
        .graph
        .functions_x_graphs
        .iter()
        .flatten()
        .filter_map(|f| {
            f.config
                .get("descriptor_types")?
                .get(kind)?
                .get("string_template")?
                .as_str()
        })
        .collect();
    match templates[..] {
        [] => model
            .fields
            .iter()
            .position(|f| f.alias == kind && one_value(f)),
        [template] => {
            let name = template.trim().strip_prefix('<')?.strip_suffix('>')?;
            if name.contains(['<', '>']) {
                return None;
            }
            model
                .fields
                .iter()
                .position(|f| f.name == name && one_value(f))
        }
        _ => None,
    }
}

/// A text as a `string` tile stores it, in the server's first language.
fn text_stored(s: &Session, text: &str) -> Value {
    let lang = s.languages.first().map(String::as_str).unwrap_or("en");
    json!({lang: {"value": text, "direction": "ltr"}})
}

/// The text a stored `string` value shows.
fn text_shown(s: &Session, v: &Value) -> Option<String> {
    let mut out = Vec::new();
    crate::entity::strings_in(v, &s.languages, &mut out);
    out.into_iter().next()
}

/// The EXPERIMENTAL text cap (`--memory-text-cap`), as `remember` applies it.
///
/// **Capped at `text`:** the value given in `"set"` for a `string` field that
/// is not a name field; a fact's `"note"`; a new record's `"description"`.
/// **Capped at `name`** (longer, so that names stay writable): a new record's
/// `"name"`, and the value of a name field ([`is_name_field`]).
/// **Not capped,** because they name something that exists and are not
/// stored as text: a value in `"entry"` (it picks an entry), a vocabulary
/// term or a record name given for a term or link field, a date, a tile id.
/// **Not covered:** strings inside a GeoJSON Feature's `properties`.
/// Lengths are counted in characters, after trimming.
#[derive(Debug, Clone, Copy)]
pub struct TextCap {
    pub text: usize,
    pub name: usize,
}

impl TextCap {
    pub fn of(s: &Session) -> Option<TextCap> {
        s.memory_text_cap.map(|text| TextCap {
            text,
            name: s.memory_name_cap.max(text),
        })
    }

    /// The refusal for `text` at `path` when it is over the cap for its kind
    /// (`what`: how the refusal calls the thing; `name`: whether it is a name).
    fn check(&self, path: &str, what: &str, text: &str, name: bool) -> Result<(), String> {
        let n = text.trim().chars().count();
        if name {
            return if n <= self.name {
                Ok(())
            } else {
                Err(format!(
                    "{path}: {what} is {n} characters long and a name may be at most {} here (--memory-name-cap; experimental). Give the record a short name and put the rest into its fields. Nothing was written",
                    self.name
                ))
            };
        }
        if n <= self.text {
            return Ok(());
        }
        Err(format!(
            "{path}: {what} is {n} characters of free text and this server takes at most {} (--memory-text-cap; experimental). Do not shorten the prose: put what it says into STRUCTURED fields instead (a date, a number, true/false, a vocabulary term, a link to a record; make a new record for a new person, place, thing or event and link it). `overview` lists every model's fields under \"memory\".\"fields\". A record's name may be up to {} characters. Nothing was written",
            self.text, self.name
        ))
    }

    pub fn to_json(self) -> Value {
        json!({
            "experimental": true,
            "free_text_chars": self.text,
            "name_chars": self.name,
            "note": "`remember` refuses longer text in a text field, a \"note\" or a new record's \"description\"; a record's name has the longer limit. Record what you learn in structured fields (dates, numbers, true/false, terms, links, new records)."
        })
    }
}

/// How the field list calls a datatype (its legend says so).
fn short_type(datatype: &str) -> &str {
    match datatype {
        "string" => "text",
        "boolean" => "bool",
        "edtf" => "date",
        "concept" => "term",
        "concept-list" | "reference" => "terms",
        "resource-instance" => "link",
        "resource-instance-list" => "links",
        "geojson-feature-collection" => "geo",
        other => other,
    }
}

/// Every readable model's fields, compactly, for `overview` on a server with
/// a memory directory (`--memory-fields`, on unless turned off): per field
/// its alias, datatype, whether the record holds one or several, whether
/// `remember` writes it, what a link points at, and the first words of the
/// model's own description of it.
///
/// **The tier:** a model some layer's tier excludes is not listed
/// (`Session::denied_model`), a field of an excluded nodegroup is not listed
/// (`Session::denied`), and an excluded model is not named as a link's target.
pub fn field_list(s: &Session) -> Value {
    let mut models = Map::new();
    for (m, model) in s.models.iter().enumerate() {
        if s.denied_model(m).is_some() {
            continue;
        }
        // Fields of one field group are shown together: set together they
        // make one entry.
        let mut groups: Vec<(String, Vec<&crate::session::Field>)> = Vec::new();
        for f in model
            .fields
            .iter()
            .filter(|f| f.datatype != "semantic" && s.denied(f).is_none())
        {
            let Some(ng) = f.nodegroup.clone() else {
                continue;
            };
            match groups.iter_mut().find(|g| g.0 == ng) {
                Some(g) => g.1.push(f),
                None => groups.push((ng, vec![f])),
            }
        }
        let one = |f: &crate::session::Field, many: bool| -> String {
            let mut text = format!("{} {}", f.reference, short_type(&f.datatype));
            if many {
                text.push('+');
            }
            if unwritable(&f.datatype).is_some() {
                text.push('!');
            }
            let targets: Vec<&str> = f
                .target_models
                .iter()
                .filter_map(|g| s.model_index(g))
                .filter(|i| s.denied_model(*i).is_none())
                .map(|i| s.models[i].name.as_str())
                .collect();
            if !targets.is_empty() {
                let shown = &targets[..targets.len().min(FIELD_TARGETS)];
                text.push_str(&format!(
                    " > {}{}",
                    shown.join("|"),
                    if shown.len() < targets.len() {
                        "|…"
                    } else {
                        ""
                    }
                ));
            }
            if let Some(d) = &f.description {
                let d = d.split_whitespace().collect::<Vec<_>>().join(" ");
                let cut: String = d.chars().take(FIELD_NOTE_CHARS).collect();
                text.push_str(&format!(
                    " ({cut}{})",
                    if cut.len() < d.len() { "…" } else { "" }
                ));
            }
            text
        };
        let mut parts: Vec<String> = Vec::new();
        for (ng, fields) in &groups {
            let many = model
                .graph
                .get_nodegroup_by_id(ng)
                .is_some_and(|n| n.cardinality.as_deref() == Some("n"));
            if let [f] = fields[..] {
                parts.push(one(f, many));
            } else {
                // The group's own name: its grouping node's alias, when it has one.
                let name = model
                    .fields
                    .iter()
                    .find(|f| f.node_id == *ng && f.datatype == "semantic")
                    .map(|f| f.reference.as_str())
                    .unwrap_or("");
                // Inside a named group the fields go by their bare aliases
                // where those are what `remember` takes.
                parts.push(format!(
                    "{name}{}{{{}}}",
                    if many { "+" } else { "" },
                    fields
                        .iter()
                        .map(|f| one(f, false))
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
        }
        models.insert(model.name.clone(), json!(parts.join("; ")));
    }
    json!({
        "how_to_read": "per model, the fields `remember` can set, as NAME TYPE. Types: text (string), number, bool, date, term / terms (one / several terms of the field's vocabulary: concept, concept-list), link / links (one / several records: resource-instance, -list; `> Model` says of which kind), geo (GeoJSON geometry). `+` after the type: a record holds SEVERAL of it, and setting it adds one beside the others; no `+`: it holds ONE, and setting it again needs \"replace\": true. `group+{…}`: fields of one entry, set together; with `+` a record holds several such entries. `!`: `remember` cannot write it. (words): the model's own description of the field. `browse` on a model says more.",
        "models": models,
    })
}

/// One fact, planned.
struct Planned {
    /// Its tiles.
    facts: Vec<Fact>,
    /// The remembered tiles it replaces.
    forget: Vec<Forgotten>,
    /// What the answer says of it.
    said: Value,
    /// It replaced something and gave no reason.
    no_reason: bool,
    /// It gave a reason and replaced nothing: the reason is not kept.
    reason_dropped: bool,
    /// Entries of the layer's own that `"replace": true` removed from a
    /// list-valued field.
    removed: usize,
}
/// One field group of a fact: `(nodegroup, node id → value, alias → shown)`.
type Group = (String, Map<String, Value>, Map<String, Value>);

struct Plan {
    facts: Vec<Fact>,
    forget: Vec<Forgotten>,
    /// What the answer says of each fact.
    said: Vec<Value>,
}

/// One entry (tile) of a record as the caller's view has it while a call is
/// planned: the composed stack's, with what this call has planned so far.
#[derive(Debug, Clone)]
struct Seen {
    id: String,
    nodegroup: String,
    parent: Option<String>,
    data: Map<String, Value>,
    /// A tile of this layer (remembered, or planned in this call).
    own: bool,
    /// …that stands in for a lower layer's tile of the same id.
    supersedes: bool,
    sortorder: i32,
}

/// The entries of record `id`: `existing` (the composed stack's tiles of it),
/// overlaid with the facts planned in this call.
fn entries_seen(
    mem: &Memory,
    id: &str,
    existing: &[alizarin_core::StaticTile],
    planned: &[&Fact],
) -> Vec<Seen> {
    let mut out: Vec<Seen> = existing
        .iter()
        .filter_map(|t| {
            let tid = t.tileid.clone()?;
            let mine = mem
                .facts
                .iter()
                .find(|f| f.tile_id == tid && f.resource_id == id);
            Some(Seen {
                id: tid,
                nodegroup: t.nodegroup_id.clone(),
                parent: t.parenttile_id.clone().filter(|p| !p.is_empty()),
                data: t
                    .data
                    .iter()
                    .filter(|(k, _)| k.as_str() != "__cache")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
                own: mine.is_some(),
                supersedes: mine.is_some_and(|f| f.supersedes),
                sortorder: t.sortorder.unwrap_or(0),
            })
        })
        .collect();
    for f in planned.iter().filter(|f| f.resource_id == id) {
        let seen = Seen {
            id: f.tile_id.clone(),
            nodegroup: f.nodegroup_id.clone(),
            parent: f.parent_tile.clone(),
            data: f.data.clone(),
            own: true,
            supersedes: f.supersedes,
            sortorder: f.sortorder,
        };
        match out.iter_mut().find(|t| t.id == seen.id) {
            Some(t) => *t = seen,
            None => out.push(seen),
        }
    }
    out
}

/// The record ids a stored link value names.
pub(crate) fn link_ids(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| link_ids(x, out)),
        Value::Object(o) => {
            if let Some(id) = o.get("resourceId").and_then(Value::as_str) {
                out.push(id.to_string());
            }
        }
        _ => {}
    }
}

/// The concepts a stored concept / reference value names.
fn concept_ids(s: &Session, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(id) => out.push(s.concept_of_value(id)),
        Value::Array(a) => a.iter().for_each(|x| concept_ids(s, x, out)),
        Value::Object(o) => {
            if let Some(id) = o.get("list_item_id").and_then(Value::as_str) {
                out.push(s.concept_of_value(id));
            }
        }
        _ => {}
    }
}

/// The texts of a stored string value, whatever their language.
fn string_texts(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(t) => out.push(t.trim().to_lowercase()),
        Value::Array(a) => a.iter().for_each(|x| string_texts(x, out)),
        Value::Object(o) => match o.get("value").and_then(Value::as_str) {
            Some(t) => out.push(t.trim().to_lowercase()),
            None => o.values().for_each(|x| string_texts(x, out)),
        },
        _ => {}
    }
}

/// Whether an entry's stored value of `field` says what `wanted` (a value in
/// stored form) says: every record or term `wanted` names is among the
/// entry's, a string is one of its texts, anything else is equal.
fn says(s: &Session, field: &crate::session::Field, wanted: &Value, have: &Value) -> bool {
    match field.datatype.as_str() {
        "resource-instance" | "resource-instance-list" => {
            let (mut w, mut h) = (Vec::new(), Vec::new());
            link_ids(wanted, &mut w);
            link_ids(have, &mut h);
            !w.is_empty() && w.iter().all(|x| h.contains(x))
        }
        "concept" | "concept-list" | "reference" => {
            let (mut w, mut h) = (Vec::new(), Vec::new());
            concept_ids(s, wanted, &mut w);
            concept_ids(s, have, &mut h);
            !w.is_empty() && w.iter().all(|x| h.contains(x))
        }
        "string" => {
            let (mut w, mut h) = (Vec::new(), Vec::new());
            string_texts(wanted, &mut w);
            string_texts(have, &mut h);
            !w.is_empty() && w.iter().all(|x| h.contains(x))
        }
        "number" => wanted.as_f64().is_some() && wanted.as_f64() == have.as_f64(),
        _ => wanted == have,
    }
}

/// A stored value as an answer shows it: a linked record by name, a term by
/// label, a string by its text, a geometry in a few words.
pub(crate) fn show(s: &Session, field: &crate::session::Field, v: &Value) -> Value {
    match field.datatype.as_str() {
        "resource-instance" | "resource-instance-list" => {
            let mut ids = Vec::new();
            link_ids(v, &mut ids);
            let entries = s.entries(&ids).unwrap_or_default();
            let mut named: Vec<Value> = ids
                .iter()
                .map(|id| match entries.get(id).and_then(|e| e.name.clone()) {
                    Some(name) => json!({"id": id, "name": name}),
                    None => json!({"id": id}),
                })
                .collect();
            if named.len() == 1 {
                named.remove(0)
            } else {
                Value::Array(named)
            }
        }
        "concept" | "concept-list" | "reference" => {
            let mut ids = Vec::new();
            concept_ids(s, v, &mut ids);
            let mut labels: Vec<Value> = ids
                .iter()
                .map(|id| {
                    json!(s
                        .vocab()
                        .ok()
                        .and_then(|voc| voc.label(id).map(String::from))
                        .unwrap_or_else(|| id.clone()))
                })
                .collect();
            if labels.len() == 1 {
                labels.remove(0)
            } else {
                Value::Array(labels)
            }
        }
        "string" => {
            let mut out = Vec::new();
            crate::entity::strings_in(v, &s.languages, &mut out);
            out.into_iter()
                .next()
                .map(Value::String)
                .unwrap_or_else(|| v.clone())
        }
        "geojson-feature-collection" => {
            ros_madair_handlers::geojson::summary(v).unwrap_or_else(|| v.clone())
        }
        // A length or a position in time, as its handler displays it.
        "duration" | "relative-time" => s
            .time_text(field, v)
            .map(Value::String)
            .unwrap_or_else(|| v.clone()),
        _ => v.clone(),
    }
}

/// Entries of one field group listed in a refusal, at most this many.
const ENTRIES_NAMED: usize = 8;

/// What the entry `t` says: field alias → the value as an answer shows it.
fn entry_fields(s: &Session, model: &crate::session::Model, t: &Seen) -> Map<String, Value> {
    let mut fields = Map::new();
    for field in model.fields.iter().filter(|f| {
        f.nodegroup.as_deref() == Some(t.nodegroup.as_str()) && f.datatype != "semantic"
    }) {
        if let Some(v) = t.data.get(&field.node_id).filter(|v| !v.is_null()) {
            if s.denied(field).is_none() {
                fields.insert(field.reference.clone(), show(s, field, v));
            }
        }
    }
    fields
}

/// Shown fields in a sentence: `refers_to: The Sunken Chapel, Old Marta`.
fn plainly(fields: &Map<String, Value>) -> String {
    fn words(v: &Value) -> String {
        match v {
            Value::String(t) => t.clone(),
            Value::Array(a) => a.iter().map(words).collect::<Vec<_>>().join(", "),
            Value::Object(o) => match o
                .get("name")
                .or_else(|| o.get("id"))
                .and_then(Value::as_str)
            {
                Some(name) => name.to_string(),
                None => v.to_string(),
            },
            other => other.to_string(),
        }
    }
    fields
        .iter()
        .map(|(k, v)| format!("{k}: {}", words(v)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the entry no longer names once `new` stands where `old` did, for the
/// fields of group `ng` that hold a LIST in one entry (several links or
/// terms): field alias → the values that went, as an answer shows them. A
/// value set for such a field takes the place of the whole list, so changing
/// one entry can drop items the caller did not mention. `named`: what the
/// caller picked the entry by (node id → stored value); those it named
/// itself, and they are not listed.
fn no_longer_said(
    s: &Session,
    model: &crate::session::Model,
    ng: &str,
    old: &Map<String, Value>,
    new: &Map<String, Value>,
    named: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = Map::new();
    for field in model
        .fields
        .iter()
        .filter(|f| f.nodegroup.as_deref() == Some(ng) && s.denied(f).is_none())
    {
        let keys = |v: &Value| {
            let mut ids = Vec::new();
            match field.datatype.as_str() {
                "resource-instance-list" => link_ids(v, &mut ids),
                _ => concept_ids(s, v, &mut ids),
            }
            ids
        };
        if !matches!(
            field.datatype.as_str(),
            "resource-instance-list" | "concept-list" | "reference"
        ) {
            continue;
        }
        let (Some(was), Some(now)) = (old.get(&field.node_id), new.get(&field.node_id)) else {
            continue;
        };
        let mut kept = keys(now);
        if let Some(n) = named.get(&field.node_id) {
            kept.extend(keys(n));
        }
        let gone: Vec<Value> = was
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| keys(item).iter().any(|k| !kept.contains(k)))
            .cloned()
            .collect();
        if !gone.is_empty() {
            out.insert(field.reference.clone(), show(s, field, &Value::Array(gone)));
        }
    }
    out
}

/// The entries `tiles` as a refusal lists them: tile id and what each says.
fn entries_said(s: &Session, model: &crate::session::Model, tiles: &[&Seen]) -> String {
    let mut list: Vec<Value> = tiles
        .iter()
        .take(ENTRIES_NAMED)
        .map(|t| json!({"tile": t.id, "fields": entry_fields(s, model, t)}))
        .collect();
    if tiles.len() > ENTRIES_NAMED {
        list.push(json!(format!("… (+{} more)", tiles.len() - ENTRIES_NAMED)));
    }
    Value::Array(list).to_string()
}

/// Resolve the terms `items` name in the vocabulary of field `(m, f)`: each
/// as `(concept id, label)`. `Ok(None)`: one is a tie between terms that do
/// match, which the caller must settle (it is in `resolver.log`). A term the
/// field's vocabulary does not hold is REFUSED, naming the nearest it has,
/// whether it came as a label, a guess or an id.
fn terms(
    s: &Session,
    resolver: &mut Resolver,
    m: usize,
    f: usize,
    items: &[&Value],
    path: &str,
    refuse: &dyn Fn(&str) -> String,
) -> Result<Option<Vec<(String, String)>>, String> {
    let field = &s.models[m].fields[f];
    let outside = |item: &Value, nearest: Vec<String>| -> Result<String, String> {
        let count = s
            .scope(&[(m, f)])
            .map(|sc| (0..sc.index.len()).filter(|&i| sc.in_scope(i)).count())
            .unwrap_or(0);
        Ok(format!(
            "{path}: {item} is not a term of the vocabulary of '{}' ({count} terms), and a term outside the vocabulary cannot be remembered. The nearest it has: {}. If one of those is what you mean, pass its id; if none is, say it in a text field or the note instead (`browse` with the model and this field lists every term). Nothing was written",
            field.reference,
            if nearest.is_empty() { "none".to_string() } else { nearest.join("; ") }
        ))
    };
    let mut out = Vec::new();
    let mut pending = false;
    for (n, item) in items.iter().enumerate() {
        let slot = value_slot(item).ok_or_else(|| {
            refuse("a term (its id, its label, or {\"guess\": …}), or a list of them")
        })?;
        match resolver.concept(&[(m, f)], &slot, &format!("{path}[{n}]"))? {
            Pick::Done(id) => {
                // An id is taken as given by the resolver (a read may name a
                // term no record uses); a WRITE must stay inside the field's
                // vocabulary.
                let scope = s.scope(&[(m, f)])?;
                if !scope.index.position(&id).is_some_and(|i| scope.in_scope(i)) {
                    let nearest: Vec<String> = (0..scope.index.len())
                        .filter(|&i| scope.in_scope(i))
                        .take(NEAREST_NAMED)
                        .map(|i| format!("{} ({})", scope.index.label(i), scope.index.item(i).id))
                        .collect();
                    return Err(outside(item, nearest)?);
                }
                out.push((id.clone(), s.vocab()?.label(&id).unwrap_or(&id).to_string()));
            }
            Pick::Pending => {
                // Not in the vocabulary at all: a refusal that names the
                // nearest few terms, not a choice among every term (which
                // invites picking a wrong one). A tie between terms that DO
                // match stays a choice.
                if resolver
                    .log
                    .pending
                    .last()
                    .is_some_and(|r| r.status == crate::slots::SlotStatus::Unmatched)
                {
                    let report = resolver.log.pending.pop().expect("just checked");
                    let nearest: Vec<String> = report
                        .candidates
                        .iter()
                        .take(NEAREST_NAMED)
                        .map(|c| {
                            if c.label.is_empty() || c.label == c.id {
                                c.id.clone()
                            } else {
                                format!("{} ({})", c.label, c.id)
                            }
                        })
                        .collect();
                    return Err(outside(item, nearest)?);
                }
                pending = true
            }
        }
    }
    if out.is_empty() && !pending {
        return Err(refuse("at least one term"));
    }
    Ok((!pending).then_some(out))
}

/// Check `value` against field `(m, f)` and turn it into the form a tile
/// stores: `(stored, as an answer shows it)`. `Err` is a refusal; `Ok(None)`
/// means a name in it needs the caller's choice (it is in `resolver.log`).
/// `so_far`: the facts planned earlier in this call (a link may name a
/// record made by one of them).
fn stored_value(
    s: &Session,
    m: usize,
    f: usize,
    value: &Value,
    path: &str,
    resolver: &mut Resolver,
    so_far: &[Fact],
) -> Result<Option<(Value, Value)>, String> {
    let field = &s.models[m].fields[f];
    let lang = s.languages.first().map(String::as_str).unwrap_or("en");
    let refuse = |want: &str| {
        format!(
            "{path}: '{}' is a {} field and takes {want}; got {value}",
            field.reference, field.datatype
        )
    };
    let list = |value: &'_ Value| -> Vec<Value> {
        match value {
            Value::Array(a) => a.clone(),
            one => vec![one.clone()],
        }
    };
    Ok(Some(match field.datatype.as_str() {
        "string" => match value.as_str().map(str::trim).filter(|t| !t.is_empty()) {
            Some(text) => (json!({lang: {"value": text, "direction": "ltr"}}), json!(text)),
            None => return Err(refuse("a non-empty string")),
        },
        "number" => match value {
            Value::Number(_) => (value.clone(), value.clone()),
            _ => return Err(refuse("a number")),
        },
        "boolean" => match value {
            Value::Bool(_) => (value.clone(), value.clone()),
            _ => return Err(refuse("true or false")),
        },
        "date" | "edtf" => {
            let raw = match value {
                Value::String(t) => t.trim().to_string(),
                Value::Number(n) if field.datatype == "edtf" || n.is_u64() => format!("{:0>4}", n.to_string()),
                _ => return Err(refuse("a date as a string")),
            };
            if ros_madair_handlers::date_bounds(&field.datatype, &raw).is_none() {
                return Err(format!(
                    "{path}: '{raw}' cannot be read as a date for '{}' ({}). A date that cannot be read would match no date condition and sit outside every timeline, so it is not stored",
                    field.reference,
                    ros_madair_handlers::unreadable_dates_why(&field.datatype)
                ));
            }
            (json!(raw), json!(raw))
        }
        // A length of time, or a position counted from the field's epoch: an
        // ISO 8601 duration, read by the field's own handler into whole
        // ticks of the field's unit.
        "duration" | "relative-time" => {
            let Some(raw) = value.as_str().map(str::trim).filter(|t| !t.is_empty()) else {
                return Err(refuse("an ISO 8601 duration as a string (P3D, PT8H30M, P1Y6M)"));
            };
            let config = s.node_config(&field.node_id);
            let coerced = match s.registry.coerce(&field.datatype, &json!(raw), config.as_ref()) {
                Ok(Some(c)) => c,
                Err(e) => return Err(format!("{path}: '{raw}' cannot be read for '{}' ({}): {e}. Nothing was written", field.reference, field.datatype)),
                Ok(None) => return Err(format!("{path}: this server has no handler for {} fields, so '{}' cannot be written", field.datatype, field.reference)),
            };
            if let Some(e) = &coerced.error {
                return Err(format!(
                    "{path}: '{raw}' cannot be read for '{}' ({}{}): {e}. It takes an ISO 8601 duration (P3D, PT8H30M, P1Y6M). Nothing was written",
                    field.reference,
                    field.datatype,
                    s.time_scale_said(field),
                ));
            }
            let shown = s.time_text(field, &coerced.tile_data).unwrap_or_else(|| raw.to_string());
            (coerced.tile_data, json!(shown))
        }
        "reference" => {
            let items = list(value);
            let Some(found) = terms(s, resolver, m, f, &items.iter().collect::<Vec<_>>(), path, &refuse)? else { return Ok(None) };
            let mut labels: Vec<Value> = found.iter().map(|(_, l)| json!(l)).collect();
            (Value::Array(found.iter().map(|(id, _)| json!(id)).collect()), if labels.len() == 1 { labels.remove(0) } else { Value::Array(labels) })
        }
        // A concept tile holds the id of the concept's preferred-label VALUE
        // (Arches; alizarin's `coerce_concept_value`): a bare id for
        // `concept`, a list of them for `concept-list`. Where the vocabulary
        // gives the concept no value id it is stored under its own id, which
        // the emitter and the label map both also accept.
        "concept" | "concept-list" => {
            let items = list(value);
            if field.datatype == "concept" && items.len() != 1 {
                return Err(refuse("ONE term (its id, its label, or {\"guess\": …})"));
            }
            let Some(found) = terms(s, resolver, m, f, &items.iter().collect::<Vec<_>>(), path, &refuse)? else { return Ok(None) };
            let mut values = Vec::new();
            for (id, _) in &found {
                values.push(json!(s.value_id_of(id)?.unwrap_or_else(|| id.clone())));
            }
            let mut labels: Vec<Value> = found.iter().map(|(_, l)| json!(l)).collect();
            if field.datatype == "concept" {
                (values.remove(0), labels.remove(0))
            } else {
                (Value::Array(values), if labels.len() == 1 { labels.remove(0) } else { Value::Array(labels) })
            }
        }
        "resource-instance" | "resource-instance-list" => {
            let items = list(value);
            if items.is_empty() || (field.datatype == "resource-instance" && items.len() > 1) {
                return Err(refuse(if field.datatype == "resource-instance" { "one record (its id or exact name)" } else { "a record or a list of records (ids or exact names)" }));
            }
            let (mut links, mut named) = (Vec::new(), Vec::new());
            for item in &items {
                let Some(text) = item.as_str().map(str::trim).filter(|t| !t.is_empty()) else {
                    return Err(refuse("a record's id or exact name"));
                };
                // A record of this same call (a new one named earlier in it).
                let target = match so_far.iter().find(|x| x.header.created && (x.resource_id == text || x.header.name.as_deref() == Some(text))) {
                    Some(new) => (new.resource_id.clone(), new.header.name.clone(), new.graph_id.clone()),
                    None => match crate::scene::subject_of(s, text)? {
                        Ok((tid, _)) => {
                            let e = s.entries(std::slice::from_ref(&tid))?;
                            let e = e.get(&tid).ok_or_else(|| format!("{path}: '{text}' is not a record these layers let you read"))?;
                            (tid, e.name.clone(), e.graph_id.clone())
                        }
                        // Absent, excluded or ambiguous: one wording for the
                        // first two, so a refusal is no oracle.
                        Err(why) if why["status"] == "candidates" => {
                            return Err(format!("{path}: '{text}' is not one record ({}): give the id. Nothing was written", why["candidates"]))
                        }
                        Err(_) => return Err(format!("{path}: '{text}' is not a record these layers let you read")),
                    },
                };
                if !field.target_models.is_empty() && !field.target_models.contains(&target.2) {
                    let want: Vec<String> = field.target_models.iter().map(|g| s.model_index(g).map(|i| s.models[i].name.clone()).unwrap_or_else(|| g.clone())).collect();
                    return Err(format!("{path}: '{}' links to {} records; '{text}' is not one", field.reference, want.join(" or ")));
                }
                named.push(json!({"id": target.0, "name": target.1}));
                links.push(json!({"resourceId": target.0}));
            }
            (Value::Array(links), if named.len() == 1 { named.remove(0) } else { Value::Array(named) })
        }
        // Checked and normalised by the one function any writer of a
        // geometry calls (`ros_madair_handlers::geojson::feature_collection`).
        "geojson-feature-collection" => {
            let parsed;
            let given: &Value = match value {
                // A geometry sent as JSON text is read as the JSON it is.
                Value::String(t) => match serde_json::from_str::<Value>(t) {
                    Ok(v) => {
                        parsed = v;
                        &parsed
                    }
                    Err(_) => return Err(refuse("a GeoJSON Geometry, Feature or FeatureCollection (an object)")),
                },
                other => other,
            };
            match ros_madair_handlers::geojson::feature_collection(given) {
                Ok((stored, extent)) => (stored, ros_madair_handlers::geojson::summary_of(&extent)),
                Err(why) => {
                    return Err(format!(
                        "{path}: '{}' takes a GeoJSON Geometry, Feature or FeatureCollection, and this one cannot be stored: {why}. Nothing was written",
                        field.reference
                    ))
                }
            }
        }
        other => {
            return Err(format!(
                "{path}: '{}' is a {other} field, which `remember` does not write: {}. It writes {WRITTEN}",
                field.reference,
                unwritable(other).unwrap_or("it holds no value")
            ))
        }
    }))
}

/// What a fact is planned against: the record, and the layer.
struct Target<'a> {
    s: &'a Session,
    mem: &'a Memory,
    m: usize,
    id: &'a str,
    header: &'a Header,
    note: Option<String>,
    at: &'a str,
}

impl Target<'_> {
    fn model(&self) -> &crate::session::Model {
        &self.s.models[self.m]
    }

    /// `(single-valued, parent field group)` of a field group.
    fn shape(&self, ng: &str) -> (bool, Option<String>) {
        let def = self.model().graph.get_nodegroup_by_id(ng);
        (
            def.is_none_or(|n| n.cardinality.as_deref() != Some("n")),
            def.and_then(|n| n.parentnodegroup_id.clone())
                .filter(|p| !p.is_empty()),
        )
    }

    /// What a field group is called: its grouping node's alias, else its fields'.
    fn group_name(&self, ng: &str) -> String {
        let model = self.model();
        match model.fields.iter().find(|f| f.node_id == ng) {
            Some(f) => f.reference.clone(),
            None => model
                .fields
                .iter()
                .filter(|f| f.nodegroup.as_deref() == Some(ng) && f.datatype != "semantic")
                .map(|f| f.reference.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        }
    }

    fn fact(
        &self,
        tile_id: String,
        ng: &str,
        parent: Option<String>,
        data: Map<String, Value>,
        shown: Map<String, Value>,
    ) -> Fact {
        Fact {
            tile_id,
            resource_id: self.id.to_string(),
            graph_id: self.model().graph_id.clone(),
            nodegroup_id: ng.to_string(),
            data,
            shown,
            header: self.header.clone(),
            note: self.note.clone(),
            at: now(),
            parent_tile: parent,
            supersedes: false,
            scaffold: false,
            sortorder: 0,
            because: None,
        }
    }

    /// The entry of field group `parent_ng` that a nested tile is written
    /// under: the one this same fact wrote, the one `under` names, the only
    /// one the record has, or a new empty one (a scaffold, pushed to `made`)
    /// when it has none or `under` is `"new"`. Several, and no `under`: a
    /// refusal that lists them.
    fn parent_entry(
        &self,
        parent_ng: &str,
        under: Option<&str>,
        seen: &[Seen],
        child: &Map<String, Value>,
        made: &mut Vec<Fact>,
    ) -> Result<String, String> {
        let at = self.at;
        if let Some(f) = made.iter().rev().find(|f| f.nodegroup_id == parent_ng) {
            return Ok(f.tile_id.clone());
        }
        let name = self.group_name(parent_ng);
        let key = match under {
            Some("new") => Some(child),
            Some(tile) => {
                return match seen.iter().find(|t| t.id == tile) {
                    Some(t) if t.nodegroup == parent_ng => Ok(t.id.clone()),
                    Some(t) => Err(format!(
                        "{at}: \"under\": {tile} is an entry of '{}', but the fields set here sit under an entry of '{name}'. Nothing was written",
                        self.group_name(&t.nodegroup)
                    )),
                    None => Err(format!("{at}: \"under\": {tile} is not an entry of this record (give the tile id of one of its '{name}' entries, or \"new\"). Nothing was written")),
                }
            }
            None => {
                let have: Vec<&Seen> = seen.iter().filter(|t| t.nodegroup == parent_ng).collect();
                match have[..] {
                    [one] => return Ok(one.id.clone()),
                    [] => None,
                    _ => {
                        return Err(format!(
                            "{at}: this record has {} '{name}' entries, and the fields set here sit under ONE of them. Say which with \"under\": TILE_ID, or \"under\": \"new\" for a new entry. They are: {}. Nothing was written",
                            have.len(),
                            entries_said(self.s, self.model(), &have)
                        ))
                    }
                }
            }
        };
        // A new, empty parent entry; its own parent first when it is nested too.
        let (single, grand) = self.shape(parent_ng);
        let above = match grand {
            Some(g) => Some(self.parent_entry(&g, None, seen, child, made)?),
            None => None,
        };
        if single
            && key.is_some()
            && seen
                .iter()
                .any(|t| t.nodegroup == parent_ng && t.parent == above)
        {
            return Err(format!("{at}: \"under\": \"new\": '{name}' is single-valued and this record already has its entry; leave \"under\" out to write under that one. Nothing was written"));
        }
        let keyed = key.cloned().unwrap_or_default();
        let tile_id = self.mem.tile_id(
            self.id,
            parent_ng,
            above.as_deref(),
            (!single).then_some(&keyed),
        );
        let mut fact = self.fact(tile_id.clone(), parent_ng, above, Map::new(), Map::new());
        fact.scaffold = true;
        fact.note = None;
        made.push(fact);
        Ok(tile_id)
    }
}

/// Validate one fact and turn it into tiles (one per field group it sets).
/// `Err` is a refusal; `Ok(None)` means a slot needs the caller's choice (it
/// is in `resolver.log`).
fn plan_fact(
    s: &Session,
    mem: &Memory,
    i: usize,
    fact: &FactIn,
    resolver: &mut Resolver,
    so_far: &[Fact],
) -> Result<Option<Planned>, String> {
    let at = format!("facts[{i}]");
    if fact.set.is_empty() {
        return Err(format!(
            "{at}: \"set\" is empty: give at least one field and its value"
        ));
    }
    // The experimental text cap: checked before anything is resolved.
    let cap = TextCap::of(s);
    if let (Some(cap), Some(note)) = (cap, &fact.note) {
        cap.check(&format!("{at}.note"), "the note", note, false)?;
    }
    // Why it replaces what it replaces, if it says.
    let why = reason(&format!("{at}.because"), fact.because.as_ref())?;
    // The record. `existed`: it was there before this fact (a base record,
    // or one this layer made earlier); `described`: the description `"new"`
    // gives it.
    let mut existed = true;
    let mut described: Option<String> = None;
    let (id, m, header, is_new) = match &fact.about {
        About::Record(about) => match crate::scene::subject_of(s, about)? {
            Ok((id, _)) => {
                let entry = s.entries(std::slice::from_ref(&id))?;
                let e = entry.get(&id).ok_or_else(|| format!("{at}: record '{id}' is not readable"))?;
                let m = e.model.ok_or_else(|| format!("{at}: the server has no graph for the record's model"))?;
                // What the layer already restates of this record stays as it
                // was captured (from the base, before the layer touched the
                // record); the name and description are read afresh.
                let header = match mem.facts.iter().chain(so_far.iter()).rev().find(|f| f.resource_id == id) {
                    // A record this layer made: its name and description are
                    // the layer's own, as last stated (an earlier fact of
                    // this call may have corrected one; the entry read here
                    // is from before the call).
                    Some(f) if f.header.created => f.header.clone(),
                    Some(f) => Header { name: e.name.clone(), description: e.description.clone(), ..f.header.clone() },
                    None => s.entry_header(&id, e)?,
                };
                (id, m, header, false)
            }
            Err(why) => {
                return Err(match why["status"].as_str() {
                    Some("denied") | Some("unreadable") => format!("{at}: {}", why["reason"].as_str().unwrap_or("refused")),
                    Some("unmatched") => format!("{at}: no record '{about}' (to remember a new one, give \"about\": {{\"new\": {{\"model\": …, \"name\": …}}}})"),
                    _ => format!("{at}: '{about}' is not one record ({}): give its id. Nothing was written", why["candidates"]),
                })
            }
        },
        About::New { new } => {
            let name = new.name.trim();
            if name.is_empty() {
                return Err(format!("{at}: a new record needs a name"));
            }
            if let Some(cap) = cap {
                cap.check(&format!("{at}.about.new.name"), "the new record's name", name, true)?;
                if let Some(d) = &new.description {
                    cap.check(&format!("{at}.about.new.description"), "the new record's description", d, false)?;
                }
            }
            let picked = crate::fields::resolve_model_with(&s.models, &new.model, &format!("{at}.about.new.model"), &s.params, &s.expansion, Some(&s.semantic), &mut resolver.log)
                .and_then(|p| s.refuse_excluded(p))?;
            let Pick::Done(model) = picked else { return Ok(None) };
            let [m] = model.models[..] else {
                return Err(format!("{at}: a new record needs ONE model; that class names several"));
            };
            let id = mem.record_id(&s.models[m].graph_id, name);
            let mine = mem.mark(&id).is_some() || so_far.iter().any(|f| f.resource_id == id);
            if !mine && !new.allow_duplicate {
                let found = lookup(s, &[name.to_string()], Some(&[m]), 5)?;
                let same: Vec<Value> = found.candidates.iter().filter(|c| c.exact && c.how <= crate::entity::How::Alias).map(|c| c.to_json(s)).collect();
                if !same.is_empty() {
                    return Err(format!(
                        "{at}: a {} named '{name}' already exists: {}. Remember facts about it by its id, or pass \"allow_duplicate\": true for another record of that name",
                        s.models[m].name,
                        Value::Array(same)
                    ));
                }
            }
            // The same name under ANOTHER model: the thing may already be on
            // file as another kind of thing, and a second record of it there
            // would be made without a word. `lookup` names only records the
            // tier lets the caller read, so the refusal reveals nothing more
            // than `find` would.
            if !mine && !new.separate {
                let folded = ros_madair_handlers::text::tokenize(name).join(" ");
                let mut other: Vec<Value> = lookup(s, &[name.to_string()], None, 5)?
                    .candidates
                    .iter()
                    .filter(|c| c.model != m && c.exact && c.how <= crate::entity::How::Alias)
                    .map(|c| c.to_json(s))
                    .collect();
                // And one made earlier in this same call.
                let mut seen: HashSet<&str> = HashSet::new();
                for f in so_far.iter().filter(|f| f.header.created && f.graph_id != s.models[m].graph_id && seen.insert(f.resource_id.as_str())) {
                    if ros_madair_handlers::text::tokenize(f.header.name.as_deref().unwrap_or_default()).join(" ") == folded {
                        let model = s.model_index(&f.graph_id).map(|i| s.models[i].name.clone()).unwrap_or_default();
                        other.push(json!({"id": f.resource_id, "name": f.header.name, "model": model, "in_this_call": true}));
                    }
                }
                if !other.is_empty() {
                    return Err(format!(
                        "{at}: '{name}' is already the name of a record of ANOTHER model: {}. If that is the thing you mean, do not make a second record of it: remember facts about the existing one by its id (it stays the kind of record it is; if it was filed as the wrong kind, say so in a fact or a note on it). If this {} is a DIFFERENT thing that shares the name, pass \"separate\": true beside \"model\" and \"name\". Nothing was written",
                        Value::Array(other),
                        s.models[m].name
                    ));
                }
            }
            let description = new.description.as_ref().map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
            existed = mine;
            described = description.clone();
            // A record remembered before keeps the name it has (the id folds
            // case and spacing; the name does not change with how it is typed
            // the second time) and its description: one given again here is a
            // CORRECTION of it, made below like any other, not put in its
            // place without a word.
            let header = match mem.facts.iter().chain(so_far.iter()).rev().find(|f| f.resource_id == id) {
                Some(f) => f.header.clone(),
                None => Header { name: Some(name.to_string()), description, created: true, legacy_id: None, geo_descriptor: None, render_summary: None, render_fields: None },
            };
            (id, m, header, true)
        }
    };
    let model = &s.models[m];
    // The fields, grouped by nodegroup: one tile each.
    let mut groups: Vec<Group> = Vec::new();
    let mut pending = false;
    for (key, value) in &fact.set {
        let slot: FieldSlot =
            serde_json::from_value(json!(key)).map_err(|e| format!("{at}.set: {e}"))?;
        let path = format!("{at}.set.{key}");
        let Pick::Done(pick) = resolver.field(&[m], &slot, Want::Any, &path)? else {
            pending = true;
            continue;
        };
        let (_, f) = pick.fields[0];
        let field = &model.fields[f];
        if let Some(refusal) = s.denied(field) {
            return Err(format!("{path}: {refusal}"));
        }
        let Some(ng) = field
            .nodegroup
            .clone()
            .filter(|_| field.datatype != "semantic")
        else {
            return Err(format!(
                "{path}: '{}' holds no value ({})",
                field.reference,
                unwritable("semantic").unwrap_or_default()
            ));
        };
        if let (Some(cap), "string", Some(text)) = (cap, field.datatype.as_str(), value.as_str()) {
            let name = is_name_field(model, field);
            cap.check(
                &path,
                &format!("the value for '{}'", field.reference),
                text,
                name,
            )?;
        }
        let Some((stored, shown)) = stored_value(s, m, f, value, &path, resolver, so_far)? else {
            pending = true;
            continue;
        };
        match groups.iter_mut().find(|g| g.0 == ng) {
            Some(g) => {
                g.1.insert(field.node_id.clone(), stored);
                g.2.insert(field.reference.clone(), shown);
            }
            None => {
                let (mut data, mut said) = (Map::new(), Map::new());
                data.insert(field.node_id.clone(), stored);
                said.insert(field.reference.clone(), shown);
                groups.push((ng, data, said));
            }
        }
    }
    // A record this layer MADE: the name and description it was given are
    // the values of the model's name and description fields, where it has
    // them ([`record_field`]). So a fact that sets one of those fields states
    // the record's name or description, and one given when the record was
    // made is an earlier VALUE of the field: replaced like any other, with
    // the flag, the reason and the history (below, where the tiles are made).
    let header_was = header.clone();
    let mut header = header;
    // What the answer says of a description that could not be kept.
    let mut description_said: Option<String> = None;
    // Other records that have the name this fact gives the record.
    let mut same_name: Vec<Value> = Vec::new();
    if header.created && !pending {
        let of = |kind: &str| {
            record_field(model, kind).filter(|f| s.denied(&model.fields[*f]).is_none())
        };
        let (name_field, description_field) = (of("name"), of("description"));
        let set_text = |groups: &[Group], f: usize| {
            groups
                .iter()
                .find_map(|g| g.1.get(&model.fields[f].node_id))
                .and_then(|v| text_shown(s, v))
        };
        if let Some(given) = &described {
            match description_field {
                Some(f) => match set_text(&groups, f) {
                    Some(set) if set != *given => {
                        return Err(format!(
                            "{at}: two descriptions were given for this record: one in \"new\" and another as '{}' in \"set\". They are one thing (the record's description): give it once. Nothing was written",
                            model.fields[f].reference
                        ))
                    }
                    Some(_) => {}
                    // Given again, and not what the record says: set as the
                    // field, so that it replaces as any value does.
                    None if existed && header.description.as_deref() != Some(given.as_str()) => {
                        let field = &model.fields[f];
                        let ng = field.nodegroup.clone().unwrap_or_default();
                        let (stored, shown) = (text_stored(s, given), json!(given));
                        match groups.iter_mut().find(|g| g.0 == ng) {
                            Some(g) => {
                                g.1.insert(field.node_id.clone(), stored);
                                g.2.insert(field.reference.clone(), shown);
                            }
                            None => {
                                let (mut data, mut said) = (Map::new(), Map::new());
                                data.insert(field.node_id.clone(), stored);
                                said.insert(field.reference.clone(), shown);
                                groups.push((ng, data, said));
                            }
                        }
                    }
                    None => {}
                },
                // The model has no field for it: the description is on the
                // entry row alone, and one given again takes its place there.
                // There is no field to file the earlier one under as history.
                None if existed && header.description.as_deref() != Some(given.as_str()) => {
                    if header.description.is_some() {
                        description_said = Some(format!(
                            "replaced: the description this record had is NOT kept as history (a {} has no description field to file it under); if it matters, say it in a note or a text field",
                            model.name
                        ));
                    }
                    header.description = Some(given.clone());
                }
                None => {}
            }
        }
        if let (false, Some(f)) = (existed, name_field) {
            if let Some(set) =
                set_text(&groups, f).filter(|set| Some(set.as_str()) != header.name.as_deref())
            {
                return Err(format!(
                    "{at}: two names were given for this record: '{}' in \"new\" and '{set}' as '{}' in \"set\". They are one thing (the record's name): give it once. Nothing was written",
                    header.name.as_deref().unwrap_or_default(),
                    model.fields[f].reference
                ));
            }
        }
        if let Some(set) = name_field.and_then(|f| set_text(&groups, f)) {
            // A record renamed onto a name another record has: nothing is
            // refused (two things may share a name), and it is said, since a
            // name then no longer picks either. `lookup` names only what the
            // tier lets the caller read.
            if existed && header.name.as_deref() != Some(set.as_str()) {
                same_name = lookup(s, std::slice::from_ref(&set), None, 5)?
                    .candidates
                    .iter()
                    .filter(|c| c.id != id && c.exact && c.how <= crate::entity::How::Alias)
                    .map(|c| c.to_json(s))
                    .collect();
            }
            header.name = Some(set);
        }
        if let Some(set) = description_field.and_then(|f| set_text(&groups, f)) {
            header.description = Some(set);
        }
    }
    // When the record was first remembered (for a value it was made with).
    let first_at = mem
        .facts
        .iter()
        .chain(so_far.iter())
        .chain(mem.retired.iter().map(|r| &r.fact))
        .filter(|f| f.resource_id == id)
        .map(|f| f.at)
        .min()
        .unwrap_or_else(now);
    let group_count = groups.len();
    let target = Target {
        s,
        mem,
        m,
        id: &id,
        header: &header,
        note: fact
            .note
            .as_ref()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
        at: &at,
    };
    let existing = if is_new {
        Vec::new()
    } else {
        s.reader.resource_tiles(&id).map_err(|e| e.to_string())?
    };
    let seen_now = |made: &[Fact]| {
        entries_seen(
            mem,
            &id,
            &existing,
            &so_far.iter().chain(made.iter()).collect::<Vec<_>>(),
        )
    };
    // The entry this fact CHANGES, when it names one: by tile id, or by what
    // the entry says.
    if fact.replaces.is_some() && fact.entry.is_some() {
        return Err(format!("{at}: give \"replaces\" (the entry's tile id) or \"entry\" (what the entry says), not both"));
    }
    let seen = seen_now(&[]);
    let mut changed: Option<Seen> = None;
    // What the caller picked the entry by: node id → stored value.
    let mut entry_named: Map<String, Value> = Map::new();
    if let Some(old) = &fact.replaces {
        changed = Some(match seen.iter().find(|t| t.id == *old) {
            Some(t) => t.clone(),
            None if mem.facts.iter().any(|f| f.tile_id == *old) => {
                return Err(format!("{at}: \"replaces\": tile {old} is a remembered fact about another record"))
            }
            None => {
                return Err(format!(
                    "{at}: \"replaces\": {old} is not an entry of this record: neither a fact remembered about it nor one of the base's entries of it that you can read. Nothing was written"
                ))
            }
        });
    }
    if let Some(wanted) = &fact.entry {
        if wanted.is_empty() {
            return Err(format!(
                "{at}: \"entry\" is empty: give a field of the entry and the value it has now"
            ));
        }
        let mut checks: Vec<(usize, Value)> = Vec::new();
        for (key, value) in wanted {
            let slot: FieldSlot =
                serde_json::from_value(json!(key)).map_err(|e| format!("{at}.entry: {e}"))?;
            let path = format!("{at}.entry.{key}");
            let Pick::Done(pick) = resolver.field(&[m], &slot, Want::Any, &path)? else {
                pending = true;
                continue;
            };
            let (_, f) = pick.fields[0];
            let field = &model.fields[f];
            if let Some(refusal) = s.denied(field) {
                return Err(format!("{path}: {refusal}"));
            }
            if field.datatype == "geojson-feature-collection"
                || field.nodegroup.is_none()
                || field.datatype == "semantic"
            {
                return Err(format!("{path}: an entry cannot be picked by '{}'; name another field of it, or give \"replaces\": TILE_ID", field.reference));
            }
            match stored_value(s, m, f, value, &path, resolver, so_far)? {
                Some((stored, _)) => checks.push((f, stored)),
                None => pending = true,
            }
        }
        if !pending {
            for (f, stored) in &checks {
                entry_named.insert(model.fields[*f].node_id.clone(), stored.clone());
            }
            let ng = model.fields[checks[0].0]
                .nodegroup
                .clone()
                .unwrap_or_default();
            if checks
                .iter()
                .any(|(f, _)| model.fields[*f].nodegroup.as_deref() != Some(ng.as_str()))
            {
                return Err(format!("{at}: \"entry\" names fields of different field groups; an entry is ONE group's (here '{}')", target.group_name(&ng)));
            }
            let of_group: Vec<&Seen> = seen.iter().filter(|t| t.nodegroup == ng).collect();
            let hits: Vec<&Seen> = of_group
                .iter()
                .copied()
                .filter(|t| {
                    checks.iter().all(|(f, want)| {
                        t.data
                            .get(&model.fields[*f].node_id)
                            .is_some_and(|have| says(s, &model.fields[*f], want, have))
                    })
                })
                .collect();
            changed = Some(match hits[..] {
                [one] => one.clone(),
                [] => {
                    return Err(format!(
                        "{at}: no '{}' entry of this record says {}. Its entries are: {}. To ADD an entry leave \"entry\" out. Nothing was written",
                        target.group_name(&ng),
                        Value::Object(wanted.clone()),
                        entries_said(s, model, &of_group)
                    ))
                }
                _ => {
                    return Err(format!(
                        "{at}: {} '{}' entries of this record say {}; name another field to tell them apart, or give \"replaces\": TILE_ID. They are: {}. Nothing was written",
                        hits.len(),
                        target.group_name(&ng),
                        Value::Object(wanted.clone()),
                        entries_said(s, model, &hits)
                    ))
                }
            });
        }
    }
    if pending {
        return Ok(None);
    }
    // Parents before the groups nested under them.
    let depth = |ng: &str| {
        let (mut n, mut at) = (0, ng.to_string());
        while let (_, Some(p)) = target.shape(&at) {
            n += 1;
            at = p;
            if n > 32 {
                break;
            }
        }
        n
    };
    groups.sort_by_key(|g| depth(&g.0));
    // Tiles, and what each does to what is already there.
    let mut forget: Vec<Forgotten> = Vec::new();
    let mut made: Vec<Fact> = Vec::new();
    let mut tiles = Vec::new();
    let mut change_applied = false;
    // Whether any tile of this fact took the place of something: an earlier
    // fact of the layer's own, or a value of a lower layer.
    let mut replaced_any = false;
    // Whether a tile of it says again exactly what was already there.
    let mut restated_any = false;
    // Entries of the layer's own that `"replace": true` removed from a list.
    let mut removed_any = 0usize;
    for (ng, data, shown) in groups {
        let (single, parent_ng) = target.shape(&ng);
        let seen = seen_now(&made);
        let hit = changed.as_ref().filter(|t| t.nodegroup == ng);
        // The entry named may also be the PARENT: "in the entry that says
        // this, set that nested field".
        let over = changed
            .as_ref()
            .filter(|t| parent_ng.as_deref() == Some(t.nodegroup.as_str()));
        change_applied |= hit.is_some() || over.is_some();
        let parent: Option<String> = match (&parent_ng, hit, over) {
            (None, _, _) => None,
            (Some(_), Some(t), _) => t.parent.clone(),
            (Some(_), None, Some(t)) => Some(t.id.clone()),
            (Some(p), None, None) => {
                Some(target.parent_entry(p, fact.under.as_deref(), &seen, &data, &mut made)?)
            }
        };
        let under_same = |t: &&Seen| t.nodegroup == ng && t.parent == parent;
        let names: Vec<&str> = shown.keys().map(String::as_str).collect();
        let names = names.join(", ");
        let (mut data, mut shown) = (data, shown);
        let mut carried: Vec<String> = Vec::new();
        let carry =
            |from: &Map<String, Value>,
             data: &mut Map<String, Value>,
             shown: Option<&mut Map<String, Value>>,
             carried: &mut Vec<String>| {
                let mut shown = shown;
                for field in model.fields.iter().filter(|f| {
                    f.nodegroup.as_deref() == Some(ng.as_str()) && f.datatype != "semantic"
                }) {
                    if let (false, Some(v)) =
                        (data.contains_key(&field.node_id), from.get(&field.node_id))
                    {
                        if !v.is_null() {
                            data.insert(field.node_id.clone(), v.clone());
                            carried.push(field.reference.clone());
                            if let Some(shown) = shown.as_deref_mut() {
                                shown.insert(field.reference.clone(), show(s, field, v));
                            }
                        }
                    }
                }
            };
        // What `"replace": true` did here, said by field name in the answer:
        // an instruction is honoured or flagged, never dropped.
        let mut replace_said: Option<String> = None;
        let mut stands_in: Option<String> = None;
        let mut supersedes = false;
        let mut sortorder = 0;
        let mut replaces_here = false;
        let mut restated_here = false;
        // The entries `"replace": true` removed from a list, as the answer lists them.
        let mut removed: Vec<Value> = Vec::new();
        // The entry this tile takes the place of, as it was.
        let mut stood: Option<Map<String, Value>> = None;
        let tile_id = match hit.filter(|_| !single) {
            // An entry of a list-valued group is CHANGED: the fields not set
            // here are kept as the entry has them.
            Some(old) => {
                carry(&old.data, &mut data, Some(&mut shown), &mut carried);
                stood = Some(old.data.clone());
                if old.own && !old.supersedes {
                    // One of the layer's own: forgotten in favour of this.
                    let new_id = mem.tile_id(&id, &ng, parent.as_deref(), Some(&data));
                    restated_here = new_id == old.id;
                    if new_id != old.id {
                        replaces_here = true;
                        forget.push(Forgotten {
                            tile_id: old.id.clone(),
                            because: why.clone(),
                            replaced_by: Some(new_id.clone()),
                        });
                        // What was remembered under it moves with it.
                        for child in mem
                            .facts
                            .iter()
                            .chain(so_far.iter())
                            .filter(|f| f.parent_tile.as_deref() == Some(old.id.as_str()))
                        {
                            made.push(Fact {
                                parent_tile: Some(new_id.clone()),
                                ..child.clone()
                            });
                        }
                    }
                    new_id
                } else {
                    // An entry of the base: a tile under the SAME id stands
                    // in for it (a contributing layer's tile replaces the
                    // tile of that id below it), and the group's other
                    // entries are untouched.
                    supersedes = true;
                    replaces_here = true;
                    sortorder = old.sortorder;
                    stands_in = Some(format!(
                        "the base's entry {}: yours is seen in its place, in your view only; forget this tile and the base's is back",
                        old.id
                    ));
                    old.id.clone()
                }
            }
            None => {
                let replace = fact.replace || hit.is_some();
                let tile_id = mem.tile_id(&id, &ng, parent.as_deref(), (!single).then_some(&data));
                if replace && !single {
                    // A list-valued group: the layer's OWN earlier entries of
                    // it on this record are replaced; the base's cannot be
                    // retracted (an entry that stands in for one of the
                    // base's is left as it is).
                    let gone: Vec<&Seen> = seen
                        .iter()
                        .filter(under_same)
                        .filter(|t| t.own && !t.supersedes && t.id != tile_id)
                        .collect();
                    let own: Vec<String> = gone.iter().map(|t| t.id.clone()).collect();
                    let base = seen
                        .iter()
                        .filter(under_same)
                        .filter(|t| !t.own || t.supersedes)
                        .count();
                    // A caller must never lose entries without being told
                    // which: what each removed entry said, and the two ways
                    // to keep them.
                    removed = gone
                        .iter()
                        .map(|t| json!({"tile": t.id, "fields": entry_fields(s, model, t)}))
                        .collect();
                    let mut what: Vec<String> = gone
                        .iter()
                        .take(ENTRIES_NAMED)
                        .map(|t| plainly(&entry_fields(s, model, t)))
                        .collect();
                    if gone.len() > ENTRIES_NAMED {
                        what.push(format!("… (+{} more)", gone.len() - ENTRIES_NAMED));
                    }
                    let lost = |o: usize, kept: String| {
                        format!(
                            "'{names}' holds a list, and \"replace\": true REMOVED your {o} earlier entr{} of it on this record ({}): only what this fact sets is left of yours{kept}. What was removed is kept as history and listed under \"removed\". If you meant to ADD to the list, remember it again WITHOUT \"replace\" (a list gains a value beside what is there); to change ONE entry and keep the others, name it with \"entry\": {{FIELD: the value it has now}} or \"replaces\": TILE_ID.{}",
                            if o == 1 { "y" } else { "ies" },
                            what.join("; "),
                            if group_count > 1 { " \"replace\": true applies to EVERY field a fact sets: to replace a single-valued field and add to a list, send them as two facts." } else { "" }
                        )
                    };
                    replace_said = Some(match (own.len(), base) {
                        (0, 0) => format!("nothing to replace: '{names}' holds a list and had no entry on this record; yours was added"),
                        (0, b) => format!("NOT applied: '{names}' holds a list, and the {b} entr{} already there {} the base's, which cannot be retracted; yours was added beside {}", if b == 1 { "y" } else { "ies" }, if b == 1 { "is" } else { "are" }, if b == 1 { "it" } else { "them" }),
                        (o, 0) => lost(o, String::new()),
                        (o, b) => lost(o, format!("; the base's {b} cannot be retracted and still stand{} beside it", if b == 1 { "s" } else { "" })),
                    });
                    for t in own {
                        if !forget.iter().any(|f| f.tile_id == t) {
                            replaces_here = true;
                            forget.push(Forgotten {
                                tile_id: t,
                                because: why.clone(),
                                replaced_by: Some(tile_id.clone()),
                            });
                        }
                    }
                }
                if single {
                    let held = seen.iter().find(under_same);
                    // The name or description the record was MADE with, where
                    // this group is the field for it and holds no tile yet:
                    // the value the field has (node id → stored, alias → shown).
                    let (mut made_with, mut made_shown) = (Map::new(), Map::new());
                    if held.is_none() && existed && header_was.created && parent.is_none() {
                        for (kind, was) in [
                            ("name", &header_was.name),
                            ("description", &header_was.description),
                        ] {
                            let field =
                                record_field(model, kind)
                                    .map(|f| &model.fields[f])
                                    .filter(|f| {
                                        f.nodegroup.as_deref() == Some(ng.as_str())
                                            && s.denied(f).is_none()
                                    });
                            if let (Some(field), Some(was)) =
                                (field, was.as_deref().filter(|w| !w.trim().is_empty()))
                            {
                                made_with.insert(field.node_id.clone(), text_stored(s, was));
                                made_shown.insert(field.reference.clone(), json!(was));
                            }
                        }
                    }
                    if let (Some(old), false) = (held, replace) {
                        // Whose value is there decides what replacing it means.
                        return Err(if old.own && !old.supersedes {
                            format!(
                                "{at}: [{names}] is single-valued and this record already has a value (one you remembered). Pass \"replace\": true to put yours in its place; the earlier one is then kept as history, and \"because\" says why it was wrong"
                            )
                        } else {
                            format!(
                                "{at}: [{names}] is single-valued and this record already has a value. Pass \"replace\": true to have the remembered value stand in for it in your view (the base keeps its own; forgetting the fact brings it back)"
                            )
                        });
                    }
                    match held {
                        // A single-valued group is one tile, and the
                        // remembered tile stands in for the whole of it: the
                        // group's other fields are carried over as they read
                        // now, so that correcting one does not blank the rest.
                        Some(old) => {
                            carry(&old.data, &mut data, None, &mut carried);
                            // Said again exactly as it stands, it replaces nothing.
                            replaces_here = old.data != data;
                            restated_here = !replaces_here;
                            stood = Some(old.data.clone());
                            // One of the layer's own under ANOTHER id (it was
                            // moved here with a parent entry that changed):
                            // nothing merges two tiles of one layer, so the
                            // old one is forgotten.
                            if old.own
                                && !old.supersedes
                                && old.id != tile_id
                                && !forget.iter().any(|f| f.tile_id == old.id)
                            {
                                forget.push(Forgotten {
                                    tile_id: old.id.clone(),
                                    because: why.clone(),
                                    replaced_by: Some(tile_id.clone()),
                                });
                            }
                        }
                        // A value the record was made with stands there.
                        None if !made_with.is_empty() => {
                            let differs = made_with.iter().any(|(node, was)| {
                                data.get(node)
                                    .is_some_and(|now| text_shown(s, now) != text_shown(s, was))
                            });
                            if differs {
                                if !replace {
                                    return Err(format!(
                                        "{at}: [{names}] is single-valued and this record already has a value (the one it was given when it was made). Pass \"replace\": true to put yours in its place; the earlier one is then kept as history, and \"because\" says why it was wrong"
                                    ));
                                }
                                // The earlier value as the fact it always
                                // was, journalled just before the one that
                                // takes its place: it is then retracted, and
                                // read as history, like any other.
                                let mut earlier = target.fact(
                                    tile_id.clone(),
                                    &ng,
                                    None,
                                    made_with.clone(),
                                    made_shown.clone(),
                                );
                                earlier.header = header_was.clone();
                                earlier.note = None;
                                earlier.at = first_at;
                                made.push(earlier);
                                replaces_here = true;
                                replace_said = Some(format!(
                                    "'{names}': the value given when the record was made is replaced by yours; it is kept as history (`get` with \"history\": true)"
                                ));
                            } else {
                                restated_here =
                                    made_with.keys().any(|node| data.contains_key(node));
                            }
                            carry(&made_with, &mut data, None, &mut carried);
                        }
                        None if fact.replace => {
                            replace_said = Some(format!(
                                "nothing to replace: '{names}' had no value on this record"
                            ))
                        }
                        None => {}
                    }
                }
                tile_id
            }
        };
        // Said again exactly as it stands, under an instruction to change it.
        if restated_here && replace_said.is_none() && (fact.replace || hit.is_some()) {
            replace_said = Some(format!(
                "nothing replaced: '{names}' already says exactly this on this record"
            ));
        }
        let gone_unsaid = stood
            .as_ref()
            .map(|was| no_longer_said(s, model, &ng, was, &data, &entry_named))
            .unwrap_or_default();
        // The grid (what `grid_box` reads) holds ONE footprint per record per
        // layer: a second geometry beside the first would leave one of them
        // out of it, so a record's geometry is replaced, not added to.
        let geometry = model.fields.iter().find(|f| {
            f.nodegroup.as_deref() == Some(ng.as_str())
                && f.datatype == "geojson-feature-collection"
                && data.contains_key(&f.node_id)
        });
        if let (Some(field), false) = (geometry, single) {
            let others: Vec<&Seen> = seen
                .iter()
                .filter(|t| {
                    t.nodegroup == ng
                        && t.id != tile_id
                        && !forget.iter().any(|f| f.tile_id == t.id)
                })
                .collect();
            if !others.is_empty() {
                return Err(format!(
                    "{at}: '{}' holds a list and this record already has {} entr{} of it; a second geometry cannot be added beside the first (only one footprint per record is indexed for the map grid). Change the one there: give \"replaces\": TILE_ID. {} there: {}. Nothing was written",
                    field.reference,
                    others.len(),
                    if others.len() == 1 { "y" } else { "ies" },
                    if others.len() == 1 { "It is" } else { "They are" },
                    entries_said(s, model, &others)
                ));
            }
        }
        let mut tile = json!({"tile": tile_id, "fields": shown});
        if let Some(p) = &parent {
            tile["under"] = json!(p);
            if made.iter().any(|f| f.scaffold && f.tile_id == *p) {
                tile["under_new_entry"] = json!(format!(
                    "'{}' had no entry to write under: an empty one was made",
                    target.group_name(parent_ng.as_deref().unwrap_or_default())
                ));
            }
        }
        if !carried.is_empty() {
            tile["carried_over"] = json!(carried);
        }
        if let Some(said) = replace_said {
            tile["replace"] = json!(said);
        }
        if let Some(said) = stands_in {
            tile["stands_in_for"] = json!(said);
        }
        if !removed.is_empty() {
            removed_any += removed.len();
            tile["removed"] = Value::Array(removed);
        }
        if !gone_unsaid.is_empty() {
            // The value set took the place of the whole list the entry held.
            tile["no_longer_says"] = Value::Object(gone_unsaid);
        }
        restated_any |= restated_here;
        tiles.push(tile);
        let mut planned = target.fact(tile_id, &ng, parent, data, shown);
        planned.supersedes = supersedes;
        planned.sortorder = sortorder;
        if replaces_here {
            replaced_any = true;
            planned.because = why.clone();
        }
        made.push(planned);
    }
    if let (Some(old), false) = (&changed, change_applied) {
        if fact.replaces.is_some() && old.own && !old.supersedes {
            // As it always was: a remembered fact of another field group is
            // forgotten in favour of this one.
            let stated: Vec<String> = tiles
                .iter()
                .filter_map(|t| t["tile"].as_str().map(String::from))
                .collect();
            forget.push(Forgotten {
                tile_id: old.id.clone(),
                because: why.clone(),
                replaced_by: stated.first().cloned(),
            });
            replaced_any = true;
            for f in made
                .iter_mut()
                .filter(|f| !f.scaffold && stated.contains(&f.tile_id))
            {
                f.because = why.clone();
            }
        } else {
            return Err(format!(
                "{at}: the entry to change is one of '{}', and \"set\" names no field of that group. Nothing was written",
                target.group_name(&old.nodegroup)
            ));
        }
    }
    if let Some(under) = fact.under.as_deref() {
        if changed.is_some() {
            return Err(format!("{at}: give \"under\" (the parent entry's tile id) or \"entry\" / \"replaces\" (the entry itself), not both. Nothing was written"));
        }
        if !made.iter().any(|f| f.parent_tile.is_some()) {
            return Err(format!("{at}: \"under\": {under} was given, but no field set here is in a nested field group. Nothing was written"));
        }
    }
    let mut said = Map::new();
    said.insert("id".into(), json!(id));
    if let Some(n) = &header.name {
        said.insert("name".into(), json!(n));
    }
    said.insert("model".into(), json!(model.name));
    if is_new {
        said.insert("new_record".into(), json!(true));
    }
    said.insert("tiles".into(), Value::Array(tiles));
    if !forget.is_empty() {
        said.insert(
            "replaced".into(),
            json!(forget
                .iter()
                .map(|f| f.tile_id.as_str())
                .collect::<Vec<_>>()),
        );
    }
    match (&why, replaced_any) {
        (Some(w), true) => {
            said.insert("because".into(), json!(w));
        }
        // An instruction is honoured or flagged, never dropped: a reason is
        // kept with a fact that replaces or retracts another, and this one
        // does neither. The answer says which of the two it was, so that a
        // caller can tell a correction that did not take from a first
        // statement.
        (Some(_), false) if restated_any => {
            said.insert("because".into(), json!("NOT kept: this fact says again exactly what was already there, so nothing was replaced and there is nothing to give a reason for. If it says where or how you learnt it, send it as \"note\""));
        }
        (Some(_), false) => {
            said.insert("because".into(), json!("NOT kept: nothing was replaced. This is a first statement or an addition, not a correction, and a \"because\" is the reason an EARLIER fact was wrong. If it says where or how you learnt it, send it as \"note\"; if you meant to correct an earlier fact, name it (\"replaces\": TILE_ID or \"entry\") and give the reason again"));
        }
        (None, _) => {}
    }
    if let Some(d) = description_said {
        said.insert("description".into(), json!(d));
    }
    if !same_name.is_empty() {
        said.insert(
            "same_name".into(),
            json!({"records": same_name, "note": "the record now has the name of these: a name alone no longer picks one of them, so use their ids. If it IS one of these, do not keep two records of one thing: remember what you know about the existing one and forget this one's facts"}),
        );
    }
    Ok(Some(Planned {
        facts: made,
        forget,
        said: Value::Object(said),
        no_reason: replaced_any && why.is_none(),
        reason_dropped: why.is_some() && !replaced_any,
        removed: removed_any,
    }))
}

/// The `remember` tool.
pub fn remember(s: &mut Session, req: &RememberRequest) -> Result<Value, String> {
    if s.memory.is_none() {
        return Err("this server has no memory directory (--memory): it is read-only".into());
    }
    if req.list {
        return list(s, req);
    }
    if req.limit.is_some() || req.offset.is_some() {
        return Err("remember: \"limit\" and \"offset\" page a \"list\": true; they mean nothing when writing".into());
    }
    if req.facts.is_empty() && req.forget.is_empty() {
        return Err("remember: give \"facts\" to remember, \"forget\" (tile ids of remembered facts), or \"list\": true to see what is remembered".into());
    }
    if req.facts.len() > MAX_FACTS {
        return Err(format!("remember: at most {MAX_FACTS} facts per call"));
    }
    let started = Instant::now();
    // Validate everything before anything is written.
    let plan = {
        let s: &Session = s;
        let mem = s.memory.as_ref().unwrap();
        let mut resolver = Resolver::new(s);
        let mut plan = Plan {
            facts: Vec::new(),
            forget: Vec::new(),
            said: Vec::new(),
        };
        // Why the tiles in "forget" go: one reason for the call, or one per tile.
        let call_why = reason("because", req.because.as_ref())?;
        if call_why.is_some() && req.forget.is_empty() {
            return Err("remember: \"because\" beside \"forget\" says why those facts are retracted, and this call forgets nothing. The reason for a fact that REPLACES another goes in that fact (facts[n].because). Nothing was written".into());
        }
        // Retractions that came without a reason: said in the answer.
        let mut unreasoned = 0usize;
        // Reasons that came with nothing to be the reason for (the facts'
        // indexes), and entries `"replace": true` removed from list fields:
        // both said once for the call, besides under each fact.
        let mut unkept: Vec<usize> = Vec::new();
        let mut removed = 0usize;
        for (n, item) in req.forget.iter().enumerate() {
            let (id, because) = match item {
                ForgetIn::Tile(id) => (id, call_why.clone()),
                ForgetIn::Why(w) => (
                    &w.tile,
                    reason(&format!("forget[{n}].because"), w.because.as_ref())?
                        .or_else(|| call_why.clone()),
                ),
            };
            if !mem.facts.iter().any(|f| f.tile_id == *id) {
                return Err(format!(
                    "forget: {id} is not a remembered fact. Only what was remembered here can be forgotten; a fact of the base cannot be retracted (remember a correcting note instead). Nothing was written"
                ));
            }
            unreasoned += because.is_none() as usize;
            plan.forget.push(Forgotten {
                tile_id: id.clone(),
                because,
                replaced_by: None,
            });
        }
        let mut pending = false;
        for (i, fact) in req.facts.iter().enumerate() {
            match plan_fact(s, mem, i, fact, &mut resolver, &plan.facts)? {
                Some(planned) => {
                    plan.facts.extend(planned.facts);
                    plan.forget.extend(planned.forget);
                    plan.said.push(planned.said);
                    unreasoned += planned.no_reason as usize;
                    removed += planned.removed;
                    if planned.reason_dropped {
                        unkept.push(i);
                    }
                }
                None => pending = true,
            }
        }
        if pending || !resolver.log.pending.is_empty() {
            let mut out = crate::tools::choices(s, &resolver.log);
            out["next"] = json!("NOTHING WAS WRITTEN. For each slot pick a candidate and call again with its id in place of the guess.");
            return Ok(out);
        }
        // Forgetting an entry forgets what was remembered beneath it.
        let kept: HashSet<&str> = plan.facts.iter().map(|f| f.tile_id.as_str()).collect();
        let named: Vec<String> = plan.forget.iter().map(|f| f.tile_id.clone()).collect();
        let all = mem.with_children(&named, &kept);
        let beneath: Vec<String> = all
            .iter()
            .filter(|id| !named.contains(id))
            .cloned()
            .collect();
        drop(kept);
        let mut full: Vec<Forgotten> = Vec::new();
        for id in &all {
            let mut asked = plan.forget.iter().filter(|f| f.tile_id == *id);
            // Named twice (forgotten and replaced in one call): the replacement is the fuller word.
            let picked = asked
                .clone()
                .find(|f| f.replaced_by.is_some())
                .or_else(|| asked.next())
                .cloned();
            full.push(picked.unwrap_or_else(|| {
                // It sat under an entry that goes: it goes for that entry's reason.
                let parent = mem
                    .facts
                    .iter()
                    .find(|f| f.tile_id == *id)
                    .and_then(|f| f.parent_tile.clone());
                let because = parent
                    .and_then(|p| full.iter().find(|f| f.tile_id == p))
                    .and_then(|f| f.because.clone());
                Forgotten {
                    tile_id: id.clone(),
                    because,
                    replaced_by: None,
                }
            }));
        }
        plan.forget = full;
        (plan, resolver.log, beneath, unreasoned, unkept, removed)
    };
    let (plan, log, beneath, unreasoned, unkept, removed) = plan;
    let mut out = Map::new();
    if !plan.said.is_empty() {
        out.insert("remembered".into(), Value::Array(plan.said));
    }
    if !plan.forget.is_empty() {
        out.insert(
            "forgotten".into(),
            json!(plan
                .forget
                .iter()
                .map(|f| f.tile_id.as_str())
                .collect::<Vec<_>>()),
        );
    }
    if unreasoned > 0 {
        out.insert(
            "no_reason".into(),
            json!(format!(
                "{unreasoned} fact{} here {} retracted or replaced without a \"because\". What was believed before is kept as history (`remember` {{\"list\": true, \"history\": true}}), but not WHY it changed. Next time say why in a sentence: \"because\" beside \"forget\", or inside the fact that replaces.",
                if unreasoned == 1 { "" } else { "s" },
                if unreasoned == 1 { "was" } else { "were" }
            )),
        );
    }
    if !unkept.is_empty() {
        out.insert(
            "reasons_not_kept".into(),
            json!(format!(
                "{} fact{} here ({}) gave a \"because\" and replaced nothing: a first statement, an addition, or the same thing said again. The reason was NOT kept: a \"because\" is kept only with a fact that replaces or retracts another. Where or how you learnt something goes in \"note\"; if you meant to correct an earlier fact, name it (\"replaces\": TILE_ID, \"entry\", or \"replace\": true on a single-valued field) and give the reason again.",
                unkept.len(),
                if unkept.len() == 1 { "" } else { "s" },
                unkept.iter().map(|i| format!("facts[{i}]")).collect::<Vec<_>>().join(", ")
            )),
        );
    }
    if removed > 0 {
        out.insert(
            "removed".into(),
            json!(format!(
                "{removed} earlier entr{} of yours {} REMOVED by \"replace\": true on a field that holds a list (see \"removed\" and \"replace\" under the facts for what each said). They are kept as history and are no longer in your layer. To add to a list leave \"replace\" out; to change one entry name it with \"entry\" or \"replaces\".",
                if removed == 1 { "y" } else { "ies" },
                if removed == 1 { "was" } else { "were" }
            )),
        );
    }
    if !beneath.is_empty() {
        out.insert(
            "forgotten_beneath".into(),
            json!(format!(
                "{} of those sat under an entry that was forgotten and went with it",
                beneath.len()
            )),
        );
    }
    if !log.resolved.is_empty() {
        out.insert("resolved_as".into(), Value::Array(log.resolved_json()));
    }
    if req.dry_run {
        out.insert("dry_run".into(), json!("nothing was written"));
        out.insert("source".into(), s.source(false));
        return Ok(Value::Object(out));
    }
    let validate_ms = started.elapsed().as_secs_f64() * 1e3;
    let (cost, reload_ms) = s.write_memory(plan.facts, &plan.forget)?;
    let mem = s.memory.as_ref().unwrap();
    let round = |x: f64| (x * 10.0).round() / 10.0;
    let mut m = json!({
        "facts": mem.told().count(),
        "ms": {"validate": round(validate_ms), "emit": round(cost.emit_ms), "reload": round(reload_ms)},
    });
    if mem.signed() {
        m["ms"]["sign"] = json!(round(cost.sign_ms));
    } else {
        m["unsigned"] = json!("the memory layer is not signed (no --memory-key): it opens only under a policy that accepts unsigned layers");
    }
    out.insert("memory".into(), m);
    out.insert(
        "note".into(),
        json!("remembered facts are yours, not the base's: reads mark them \"remembered\". `forget` takes the tile ids above (say why with \"because\"); a fact of the base cannot be retracted."),
    );
    out.insert("source".into(), s.source(false));
    Ok(Value::Object(out))
}

impl Session {
    /// Attach a memory directory: replay its journal, bring its overlay up to
    /// date (re-stating the names of the base records it touches from the
    /// base as it is NOW), and reopen the reader with the overlay on top.
    pub fn attach_memory(&mut self, dir: &Path, key: Option<&Path>) -> Result<(), String> {
        self.attach_memory_named(dir, key, None)
    }

    /// [`attach_memory`](Self::attach_memory), declaring the layer's display
    /// name ([`Memory::open_named`]).
    pub fn attach_memory_named(
        &mut self,
        dir: &Path,
        key: Option<&Path>,
        name: Option<&str>,
    ) -> Result<(), String> {
        let mut mem = Memory::open_named(dir, key, name)?;
        // The journal's grafts and extensions first, in journal order: the
        // facts after them are filed under the fields they add. One that
        // cannot be replayed exactly is the reason the memory is not attached
        // (see `crate::branch` and `crate::extend`).
        let schema = mem.schema.clone();
        self.replay_schema(&schema)?;
        // The reader is the base alone at this point: refresh what the
        // overlay restates of it.
        let touched: Vec<String> = mem
            .facts
            .iter()
            .filter(|f| !f.header.created)
            .map(|f| f.resource_id.clone())
            .collect();
        let now = self.entries(&touched)?;
        let mut orphaned: HashSet<String> = HashSet::new();
        let mut headers: HashMap<String, Header> = HashMap::new();
        for f in mem.facts.iter_mut().filter(|f| !f.header.created) {
            match now.get(&f.resource_id) {
                Some(e) => {
                    if !headers.contains_key(&f.resource_id) {
                        headers
                            .insert(f.resource_id.clone(), self.entry_header(&f.resource_id, e)?);
                    }
                    f.header = headers[&f.resource_id].clone();
                }
                None => {
                    orphaned.insert(f.resource_id.clone());
                }
            }
        }
        if !orphaned.is_empty() {
            eprintln!(
                "ros-madair-mcp: memory: {} record(s) with remembered facts are no longer in the base (or no longer readable); the facts are kept under the names last seen",
                orphaned.len()
            );
        }
        // The reader is still the base alone: the tier it declares is the
        // tier the layer is emitted under from now on. A head emitted under
        // another tier, or under none, is behind (the fingerprint says so).
        mem.tier = self.stack_tier();
        // The records this layer made: their names and descriptions follow
        // the fields that hold them (also in a journal written before they did).
        self.settle_made(&mut mem.facts, &mut mem.retired);
        let stale = mem.stale();
        self.memory = Some(mem);
        if stale {
            // Also the repair after a crash between journal and switch.
            self.write_memory(Vec::new(), &[])?;
            return Ok(());
        }
        let layer = self.memory.as_ref().and_then(|m| m.layer());
        let reader = self.open_with(layer.as_deref())?;
        self.install(reader, layer.as_deref());
        Ok(())
    }

    /// What the overlay must restate of record `id` (`e`: its entry as the
    /// stack shows it): the name and description, and the rest of its entry
    /// row (legacy id, map pin, render columns). The topmost entry row of a
    /// record wins WHOLE in a stack, so a layer that adds one tile to a base
    /// record states all of its row or the record loses the rest in this
    /// caller's view. Read through the stack the caller reads through: a tier
    /// has already cut from it what the caller may not see. To be called
    /// before the layer holds anything for the record (its own row would
    /// otherwise be what is read back).
    pub(crate) fn entry_header(
        &self,
        id: &str,
        e: &crate::session::Entry,
    ) -> Result<Header, String> {
        let ids = [id.to_string()];
        let legacy_id = self
            .reader
            .resource_entries(&ids)
            .map_err(|e| e.to_string())?
            .remove(id)
            .and_then(|row| row.1)
            .filter(|l| !l.is_empty());
        let (geo_descriptor, render_summary, render_fields) = match self
            .reader
            .render_summaries(&ids)
            .map_err(|e| e.to_string())?
            .remove(id)
        {
            Some((_, geo, summary, fields)) => (geo, summary, fields),
            None => (None, None, None),
        };
        Ok(Header {
            name: e.name.clone(),
            description: e.description.clone(),
            created: false,
            legacy_id,
            geo_descriptor,
            render_summary,
            render_fields,
        })
    }

    /// **A record this layer made says what its fields say.** The name and
    /// description given in `"new"` go to the record's entry row (each fact
    /// carries them in its header); where the model has a FIELD for one
    /// ([`record_field`]) the field's value is the same thing, and this is
    /// where the two are kept as one, for the live facts of every made record:
    ///
    /// - the name / description on the row is the field's live value. With
    ///   no live value: the name stays as last stated (a record keeps a
    ///   name); the description stays as it was made while the field never
    ///   held one, and is gone once a value of the field was retracted
    ///   (forgetting the description forgets it);
    /// - **a journal written before 2026-12-04** could not replace what a
    ///   record was made with: a later value of the field was written BESIDE
    ///   it and the row kept the first text (the fact's header still says the
    ///   first text, which is how it is told). The first text is then given
    ///   its place in the history: retracted when the field's first value was
    ///   remembered, replaced by it, with no reason (none was kept).
    ///
    /// Derived from the journal's replay and the models at every start and
    /// every write, never journalled: the same journal gives the same result.
    pub(crate) fn settle_made(&self, facts: &mut [Fact], retired: &mut Vec<Retired>) {
        let mut made: Vec<(String, String)> = facts
            .iter()
            .filter(|f| f.header.created)
            .map(|f| (f.resource_id.clone(), f.graph_id.clone()))
            .collect();
        made.sort();
        made.dedup();
        for (id, graph_id) in made {
            let Some(m) = self.model_index(&graph_id) else {
                continue;
            };
            let model = &self.models[m];
            let first_at = facts
                .iter()
                .chain(retired.iter().map(|r| &r.fact))
                .filter(|f| f.resource_id == id)
                .map(|f| f.at)
                .min()
                .unwrap_or(0);
            for is_name in [true, false] {
                let Some(field) = record_field(model, if is_name { "name" } else { "description" })
                    .map(|f| &model.fields[f])
                else {
                    continue;
                };
                let node = field.node_id.as_str();
                let text = |fact: &Fact| fact.data.get(node).and_then(|v| text_shown(self, v));
                let stated = |h: &Header| {
                    if is_name {
                        h.name.clone()
                    } else {
                        h.description.clone()
                    }
                };
                // What the record was made with, where a journal of before
                // the fix left it beside the field's value.
                let mut known: Vec<String> = retired
                    .iter()
                    .filter(|r| r.fact.resource_id == id)
                    .filter_map(|r| text(&r.fact))
                    .collect();
                let mut earlier: Vec<Retired> = Vec::new();
                {
                    let mut holders: Vec<&Fact> = retired
                        .iter()
                        .map(|r| &r.fact)
                        .chain(facts.iter())
                        .filter(|f| f.resource_id == id && f.data.contains_key(node))
                        .collect();
                    holders.sort_by_key(|f| f.at);
                    for held in holders {
                        let (Some(own), Some(was)) = (text(held), stated(&held.header)) else {
                            continue;
                        };
                        if was.trim().is_empty() || was.trim() == own.trim() || known.contains(&was)
                        {
                            continue;
                        }
                        known.push(was.clone());
                        let (mut data, mut shown) = (Map::new(), Map::new());
                        data.insert(node.to_string(), text_stored(self, &was));
                        shown.insert(field.reference.clone(), json!(was));
                        earlier.push(Retired {
                            fact: Fact {
                                data,
                                shown,
                                note: None,
                                because: None,
                                at: first_at,
                                supersedes: false,
                                scaffold: false,
                                ..held.clone()
                            },
                            retracted_at: held.at,
                            because: None,
                            replaced_by: Some(held.tile_id.clone()),
                        });
                    }
                }
                for r in earlier {
                    let at = retired
                        .iter()
                        .position(|x| x.retracted_at >= r.retracted_at)
                        .unwrap_or(retired.len());
                    retired.insert(at, r);
                }
                let live = facts
                    .iter()
                    .rev()
                    .filter(|f| f.resource_id == id)
                    .find_map(&text);
                let value = match live {
                    Some(text) => Some(text),
                    None if !is_name
                        && retired.iter().any(|r| {
                            r.fact.resource_id == id && r.fact.data.contains_key(node)
                        }) =>
                    {
                        None
                    }
                    None => continue,
                };
                for f in facts.iter_mut().filter(|f| f.resource_id == id) {
                    if is_name {
                        f.header.name = value.clone();
                    } else {
                        f.header.description = value.clone();
                    }
                }
            }
        }
    }

    /// The tier of the stack this session reads through, as an emit filter:
    /// every model and field group some layer's tier excludes (the reader's
    /// unions), under the name of the first layer that declares a tier.
    /// `None` when no layer declares one. A memory layer is emitted under it
    /// ([`Memory::stage`]), so what the layer's FILES hold is cut by the same
    /// machinery that cut the tiered head, and the layer declares the same
    /// exclusions. To be read while the reader is the base alone, or with the
    /// session's own layer on it (which declares the same).
    pub fn stack_tier(&self) -> Option<ros_madair_emit::TierFilter> {
        let exclude_models = self.reader.excluded_models();
        let exclude_nodegroups = self.reader.excluded_nodegroups().clone();
        if exclude_models.is_empty() && exclude_nodegroups.is_empty() {
            return None;
        }
        let name = self
            .reader
            .layer_trust()
            .iter()
            .filter_map(|t| serde_json::from_slice::<Value>(t.manifest_bytes()?).ok())
            .find_map(|m| m["tier"]["name"].as_str().map(String::from))
            .unwrap_or_else(|| "stack".to_string());
        Some(ros_madair_emit::TierFilter {
            name,
            exclude_nodegroups,
            exclude_models,
            include_resources: None,
        })
    }

    /// The concept each label value id stored in `facts` stands for: the
    /// overlay carries no vocabulary, so the emitter is told (see
    /// [`Memory::emit_layer`] and `ros_madair_emit`'s `restate.json`).
    fn value_concepts_of(&self, facts: &[Fact]) -> BTreeMap<String, String> {
        let mut value_concepts: BTreeMap<String, String> = BTreeMap::new();
        if let Ok(values) = self.concept_values() {
            fn ids<'v>(v: &'v Value, out: &mut Vec<&'v str>) {
                match v {
                    Value::String(id) => out.push(id),
                    Value::Array(a) => a.iter().for_each(|x| ids(x, out)),
                    _ => {}
                }
            }
            for f in facts {
                let mut held = Vec::new();
                f.data.values().for_each(|v| ids(v, &mut held));
                for id in held {
                    if let Some(concept) = values.concept_of.get(id) {
                        value_concepts.insert(id.to_string(), concept.clone());
                    }
                }
            }
        }
        value_concepts
    }

    /// **Cut this session's memory layer for a tier**: emit to `out` a head
    /// that can be handed to a reader under `tier`, holding nothing the tier
    /// withholds in ANY of its files. `out` is one head directory and nothing
    /// else: no journal, no emit input. The memory directory is not changed.
    /// See `docs/design/memory-layer-tier.md`.
    ///
    /// - `tier`: the exclusions, as a tiered head declares them
    ///   (`manifest.tier`). Those `below` declares are added.
    /// - `below`: the layers the copy will be read over (the recipient's
    ///   stack, e.g. the tiered head), or none. Given, each BASE record the
    ///   layer touches is restated as THAT stack shows it (name, description,
    ///   legacy id, pin, render columns), and a base record that stack does
    ///   not show under the same model is left out with every fact about it
    ///   (a tier's row cut is in no manifest; only the head shows it). Not
    ///   given, the name, description and legacy id are kept as this session
    ///   read them, less what the emitter's descriptor cut drops, and the pin
    ///   and render columns are NOT restated.
    /// - `key`: the key of whoever makes the cut. The copy is a NEW head with
    ///   its own snapshot id: the owner's signature over the layer says
    ///   nothing about it. Unsigned when `None`.
    ///
    /// What is cut, by the emitter's own tier machinery unless marked (here):
    /// every fact of an excluded model, and every record this layer made
    /// under one (here); every tile under an excluded field group or below
    /// one, with its fact, note and reason; every link value in a kept field
    /// whose target is a record of an excluded model, where "is" means: this
    /// layer files it under one, this session's stack does, or (the
    /// conservative reading, here) the target cannot be found at all; the
    /// note and reason of a fact a link was cut from (here: they may name the
    /// target); names and descriptions a model's descriptor template draws
    /// from an excluded field; the retracted facts that fail any of the same
    /// tests, whole. The head declares the exclusions (`manifest.tier`).
    ///
    /// What is NOT inspected: free text the owner wrote and the tier keeps (a
    /// text field's value, a record's name, a note, a reason). A sentence can
    /// say anything.
    pub fn cut_memory(
        &self,
        tier: &ros_madair_emit::TierFilter,
        below: &[PathBuf],
        out: &Path,
        key: Option<&Path>,
    ) -> Result<Value, String> {
        let mem = self.memory.as_ref().ok_or("no memory directory")?;
        if out.exists()
            && fs::read_dir(out)
                .map(|mut d| d.next().is_some())
                .unwrap_or(true)
        {
            return Err(format!("memory: {} exists and is not an empty directory: a cut is written to a new directory", out.display()));
        }
        let recipient = match below {
            [] => None,
            dirs => {
                let refs: Vec<&Path> = dirs.iter().map(PathBuf::as_path).collect();
                Some(
                    ros_madair_duck::DuckReader::open_layers_with_policy(&refs, self.policy())
                        .map_err(|e| {
                            format!("memory: the layers the cut is for do not open: {e}")
                        })?,
                )
            }
        };
        let mut tier = tier.clone();
        // A row cut is taken from `below`, never from a list: the emitter's
        // list would also drop the records this layer made.
        tier.include_resources = None;
        if let Some(r) = &recipient {
            tier.exclude_models.extend(r.excluded_models());
            tier.exclude_nodegroups
                .extend(r.excluded_nodegroups().iter().cloned());
            if tier.name.is_empty() {
                tier.name = r
                    .layer_trust()
                    .iter()
                    .filter_map(|t| serde_json::from_slice::<Value>(t.manifest_bytes()?).ok())
                    .find_map(|m| m["tier"]["name"].as_str().map(String::from))
                    .unwrap_or_default();
            }
        }
        if tier.exclude_models.is_empty() && tier.exclude_nodegroups.is_empty() {
            return Err("memory: no exclusions were given and the layers the cut is for declare none: there is no tier to cut for".into());
        }
        if tier.name.is_empty() {
            tier.name = "cut".into();
        }
        // The field cut as the emitter applies it: the listed groups and
        // every group below one.
        let mut groups = tier.exclude_nodegroups.clone();
        loop {
            let before = groups.len();
            for ng in self.models.iter().flat_map(|m| m.graph.nodegroups_slice()) {
                if ng
                    .parentnodegroup_id
                    .as_deref()
                    .is_some_and(|p| groups.contains(p))
                {
                    groups.insert(ng.nodegroupid.clone());
                }
            }
            if groups.len() == before {
                break;
            }
        }
        let held = mem.facts.len();
        let mut left_out: BTreeMap<&str, usize> = BTreeMap::new();
        // Records of an excluded model that the emitter's link cut must know
        // of: record id → the excluded model.
        let mut withheld: BTreeMap<String, String> = BTreeMap::new();
        let mut facts: Vec<Fact> = Vec::new();
        for f in &mem.facts {
            if tier.exclude_models.contains(&f.graph_id) {
                withheld.insert(f.resource_id.clone(), f.graph_id.clone());
                *left_out.entry("facts_of_a_withheld_model").or_default() += 1;
            } else if groups.contains(&f.nodegroup_id)
                || f.parent_tile.as_ref().is_some_and(|p| {
                    mem.facts
                        .iter()
                        .any(|x| &x.tile_id == p && groups.contains(&x.nodegroup_id))
                })
            {
                *left_out
                    .entry("facts_under_a_withheld_field_group")
                    .or_default() += 1;
            } else {
                facts.push(f.clone());
            }
        }
        let mut retired: Vec<Retired> = mem
            .retired
            .iter()
            .filter(|r| {
                !tier.exclude_models.contains(&r.fact.graph_id)
                    && !groups.contains(&r.fact.nodegroup_id)
            })
            .cloned()
            .collect();
        *left_out.entry("retracted_facts").or_default() += mem.retired.len() - retired.len();
        // The base records touched: restated as the recipient's stack shows
        // them, or left out where it does not show them.
        let base_ids: Vec<String> = {
            let mut ids: Vec<String> = facts
                .iter()
                .chain(retired.iter().map(|r| &r.fact))
                .filter(|f| !f.header.created)
                .map(|f| f.resource_id.clone())
                .collect();
            ids.sort();
            ids.dedup();
            ids
        };
        let mut headers: HashMap<String, Header> = HashMap::new();
        let mut not_shown: HashSet<String> = HashSet::new();
        match &recipient {
            Some(r) => {
                for chunk in base_ids.chunks(500) {
                    let mut rows = r.resource_entries(chunk).map_err(|e| e.to_string())?;
                    let mut renders = r.render_summaries(chunk).map_err(|e| e.to_string())?;
                    for id in chunk {
                        let filed = facts
                            .iter()
                            .chain(retired.iter().map(|r| &r.fact))
                            .find(|f| &f.resource_id == id)
                            .map(|f| f.graph_id.as_str());
                        match rows.remove(id) {
                            Some((graph_id, legacy_id, name, description))
                                if Some(graph_id.as_str()) == filed =>
                            {
                                let (geo_descriptor, render_summary, render_fields) =
                                    match renders.remove(id) {
                                        Some((_, geo, summary, fields)) => (geo, summary, fields),
                                        None => (None, None, None),
                                    };
                                headers.insert(
                                    id.clone(),
                                    Header {
                                        name,
                                        description,
                                        created: false,
                                        legacy_id: legacy_id.filter(|l| !l.is_empty()),
                                        geo_descriptor,
                                        render_summary,
                                        render_fields,
                                    },
                                );
                            }
                            _ => {
                                not_shown.insert(id.clone());
                            }
                        }
                    }
                }
            }
            None => {
                for f in facts
                    .iter()
                    .chain(retired.iter().map(|r| &r.fact))
                    .filter(|f| !f.header.created)
                {
                    headers.insert(
                        f.resource_id.clone(),
                        Header {
                            geo_descriptor: None,
                            render_summary: None,
                            render_fields: None,
                            ..f.header.clone()
                        },
                    );
                }
            }
        }
        let before = (facts.len(), retired.len());
        facts.retain(|f| !not_shown.contains(&f.resource_id));
        retired.retain(|r| !not_shown.contains(&r.fact.resource_id));
        *left_out
            .entry("facts_of_a_record_the_recipient_is_not_shown")
            .or_default() += before.0 - facts.len();
        *left_out.entry("retracted_facts").or_default() += before.1 - retired.len();
        for f in facts
            .iter_mut()
            .chain(retired.iter_mut().map(|r| &mut r.fact))
            .filter(|f| !f.header.created)
        {
            if let Some(h) = headers.get(&f.resource_id) {
                f.header = h.clone();
            }
        }
        // The link cut's targets. A record this layer makes under a kept
        // model is a target the recipient is being handed; every other target
        // is looked up in THIS session's stack, and one that is of an excluded
        // model, or that cannot be found, is cut.
        let made: HashSet<&str> = facts
            .iter()
            .filter(|f| f.header.created)
            .map(|f| f.resource_id.as_str())
            .collect();
        let links_of = |f: &Fact| -> Vec<String> {
            let mut out = Vec::new();
            if let Some(m) = self.model_index(&f.graph_id) {
                for (node_id, value) in &f.data {
                    if self.models[m].fields.iter().any(|x| {
                        &x.node_id == node_id && x.datatype.starts_with("resource-instance")
                    }) {
                        link_ids(value, &mut out);
                    }
                }
            }
            out
        };
        if !tier.exclude_models.is_empty() {
            let any_withheld = tier
                .exclude_models
                .iter()
                .min()
                .cloned()
                .unwrap_or_default();
            let mut targets: Vec<String> = facts
                .iter()
                .chain(retired.iter().map(|r| &r.fact))
                .flat_map(&links_of)
                .filter(|id| !made.contains(id.as_str()) && !withheld.contains_key(id))
                .collect();
            targets.sort();
            targets.dedup();
            for chunk in targets.chunks(500) {
                let rows = self
                    .reader
                    .resource_entries(chunk)
                    .map_err(|e| e.to_string())?;
                for id in chunk {
                    match rows.get(id) {
                        Some((graph_id, ..)) if !tier.exclude_models.contains(graph_id) => {}
                        Some((graph_id, ..)) => {
                            withheld.insert(id.clone(), graph_id.clone());
                        }
                        None => {
                            withheld.insert(id.clone(), any_withheld.clone());
                        }
                    }
                }
            }
        }
        // A fact a link is cut from loses its note and reason: either may
        // name the target.
        let mut links_cut = 0usize;
        for f in &mut facts {
            if links_of(f).iter().any(|id| withheld.contains_key(id)) {
                links_cut += 1;
                f.note = None;
                f.because = None;
            }
        }
        let kept_text = facts
            .iter()
            .filter(|f| f.note.is_some() || f.because.is_some())
            .count();
        let mut report = json!({
            "tier": {"name": tier.name, "exclude_models": tier.exclude_models.iter().collect::<std::collections::BTreeSet<_>>(),
                     "exclude_nodegroups": groups.iter().collect::<std::collections::BTreeSet<_>>()},
            "facts_held": held,
            "left_out": left_out.into_iter().filter(|(_, n)| *n > 0).collect::<BTreeMap<_, _>>(),
            "facts_a_link_was_cut_from": links_cut,
            "restated_from": if recipient.is_some() { "the layers the cut is for" } else { "nothing: no pin or render column is restated" },
            "signed": key.is_some(),
        });
        if kept_text > 0 {
            report["not_inspected"] = json!(format!(
                "{kept_text} kept fact(s) carry a note or a reason, and kept text fields and record names are the owner's own words: none of it was read. Read it before handing the copy on."
            ));
        }
        if facts.is_empty() {
            report["layer"] = Value::Null;
            report["nothing_left"] = json!("every fact was cut: there is no layer to hand on");
            return Ok(report);
        }
        let graphs: HashMap<String, Value> = self
            .models
            .iter()
            .filter(|m| !tier.exclude_models.contains(&m.graph_id))
            .map(|m| {
                (
                    m.graph_id.clone(),
                    serde_json::to_value(&m.graph).unwrap_or(Value::Null),
                )
            })
            .collect();
        let base_uri = self.base_uri().unwrap_or_else(|| BASE_URI.to_string());
        let value_concepts = self.value_concepts_of(&facts);
        let withheld: Vec<(String, String)> = withheld.into_iter().collect();
        let input = EmitInput {
            graphs: &graphs,
            languages: &self.languages,
            base_uri: &base_uri,
            value_concepts: &value_concepts,
            tier: Some(&tier),
            withheld_targets: &withheld,
            key,
        };
        // The emit input is written beside `out` and removed whatever happens:
        // it holds what the cut leaves out.
        let src = out.with_file_name(format!(
            ".{}.cut-input-{}",
            out.file_name().and_then(|n| n.to_str()).unwrap_or("cut"),
            std::process::id()
        ));
        let emitted = mem.emit_layer(&src, out, &facts, &retired, &input);
        let _ = fs::remove_dir_all(&src);
        if let Err(e) = emitted {
            let _ = fs::remove_dir_all(out);
            return Err(e);
        }
        let written = ros_madair_duck::DuckReader::open_layers(&[out])
            .and_then(|r| Ok((r.layer_facts(0)?.len(), r.layer_retracted(0)?.len())))
            .map_err(|e| format!("memory: the cut does not open: {e}"))?;
        report["layer"] = json!(out.display().to_string());
        report["facts_written"] = json!(written.0);
        report["retracted_facts_written"] = json!(written.1);
        Ok(report)
    }

    /// Re-emit the overlay with `add` and without `forget`, check that the
    /// stack OPENS with it under the server's policy, and only then journal
    /// the change and read through it. If the stack would not open (an
    /// unsigned overlay under a strict policy, a key that is not among the
    /// pinned signers) nothing is written and the session is as it was.
    /// Returns the cost and the milliseconds the reopen took.
    pub(crate) fn write_memory(
        &mut self,
        add: Vec<Fact>,
        forget: &[Forgotten],
    ) -> Result<(WriteCost, f64), String> {
        self.write_memory_changing(add, forget, None)
    }

    /// [`write_memory`](Self::write_memory), journalling `change` (a graft or
    /// an extension) first. The session's model must already BE the changed
    /// one (the overlay is emitted from the session's model graphs); the
    /// caller puts the old model back if this fails.
    pub(crate) fn write_memory_changing(
        &mut self,
        add: Vec<Fact>,
        forget: &[Forgotten],
        change: Option<SchemaChange>,
    ) -> Result<(WriteCost, f64), String> {
        let graphs: HashMap<String, Value> = self
            .models
            .iter()
            .enumerate()
            .filter(|(m, _)| self.denied_model(*m).is_none())
            .map(|(_, m)| {
                (
                    m.graph_id.clone(),
                    serde_json::to_value(&m.graph).unwrap_or(Value::Null),
                )
            })
            .collect();
        let base_uri = self.base_uri().unwrap_or_else(|| BASE_URI.to_string());
        let mem = self.memory.as_ref().ok_or("no memory directory")?;
        let mut lines = Memory::lines(&add, forget);
        match change {
            Some(SchemaChange::Graft(g)) => lines.insert(0, Line::Graft(g)),
            Some(SchemaChange::Extend(x)) => lines.insert(0, Line::Extend(x)),
            None => {}
        }
        let (mut facts, mut retired) = mem.after(&lines);
        self.settle_made(&mut facts, &mut retired);
        let value_concepts = self.value_concepts_of(&facts);
        let (staged, cost) = mem.stage(
            &facts,
            &retired,
            &graphs,
            &self.languages,
            &base_uri,
            &value_concepts,
        )?;
        let started = Instant::now();
        let reader = match self.open_with(staged.as_deref()) {
            Ok(r) => r,
            Err(e) => {
                mem.discard(staged.as_deref());
                return Err(format!("{e}. NOTHING WAS WRITTEN"));
            }
        };
        self.memory
            .as_mut()
            .unwrap()
            .commit(facts, retired, &lines, staged.as_deref())?;
        self.install(reader, staged.as_deref());
        Ok((cost, started.elapsed().as_secs_f64() * 1e3))
    }
}
