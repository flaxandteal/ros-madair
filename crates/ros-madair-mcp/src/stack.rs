// SPDX-License-Identifier: AGPL-3.0-or-later
//! Whose word a value is: the layers of the stack by a short label, which of
//! them are REMEMBERED (an agent's memory) and which published, and, for each
//! remembered layer, the facts it holds with their times and notes.
//!
//! # Labels
//!
//! A layer is named by `NAME@KEY`: the display name its signed manifest
//! declares (`provenance.owner_display_name`; a memory layer's is set with
//! `--memory-name`), and the first eight characters of its signer's key id.
//! A layer with no declared name is `@KEY`; an unsigned one is `NAME@unsigned`
//! or `layer-<position>`. Two layers that would read alike get `#<position>`.
//! A label is never a directory path, and is made from nothing else: not from
//! a record, a field or a model.
//!
//! # Published or remembered
//!
//! A layer is remembered when its manifest lists a `memory_facts.parquet`
//! ([`ros_madair_format::MEMORY_FACTS_FILE`]), when it is this server's own
//! memory layer, or, for a layer emitted before that store existed, when its
//! directory sits in a memory directory (a `layer.json` beside it says so;
//! unsigned evidence, used only for the word in `overview`). Every other layer
//! is published.
//!
//! # What is marked
//!
//! Nothing on a record that comes wholly from published layers. A record, a
//! link, a date or a fact that a remembered layer supplies is marked
//! `"remembered"`, as it always was for the server's own memory layer, and,
//! when the stack holds a remembered layer OTHER than the server's own, also
//! with the `"layer"` it comes from. With the server's own layer alone the
//! marks are as they were: every mark is then that one layer's.
//!
//! Per-fact marks need the layer's fact store. A remembered layer emitted
//! before it existed is named in `overview`, which says its values are not
//! marked.
//!
//! # History: what a layer retracted
//!
//! A fact its layer forgot or replaced is in no tile, so no read meets it as
//! a value. It is kept as history (the layer's journal; for a layer read in a
//! stack, the retracted rows of its fact store) and shown only:
//!
//! - **on request**: `"history": true` on `get` and `scene` adds
//!   `remembered.history`, oldest retraction first: what each retracted fact
//!   said (`was`), when it was remembered (`at`) and retracted, whether it was
//!   `replaced` or `forgotten`, the writer's reason (`because`) and its layer;
//! - **by one marker on a live value**: a remembered fact that took the place
//!   of earlier ones says `"replaces_earlier": N`, and its `"because"` when
//!   its writer gave one, so a reader knows there is history to ask for.
//!
//! [`HISTORY_BY_DEFAULT`] is the one switch between "on request" and "shown
//! by default".
//!
//! A record that no layer of the stack holds any more (every fact of a
//! remembered record was forgotten) has nowhere to show its history in a
//! stack: its owner reads it with `remember {"list": true, "history": true}`.
//!
//! # The tier
//!
//! A fact of a field group or a model a tier of the stack excludes is dropped
//! when the facts are loaded (in the reader, and again here against the
//! models the server was given), so no mark, label, note, time or reason is
//! shown for a value the caller cannot read; a link target the caller cannot
//! read is left out of a fact's fields. The same cut is made on retracted
//! facts, and a live fact's reason is dropped when the fact it replaced is
//! one the caller cannot read. A reason's own words, like a note's, are free
//! text: nothing checks what an agent wrote in one on a readable field.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::session::Session;

/// Characters of a declared layer name kept in a label.
const NAME_CHARS: usize = 40;
/// Characters of a text value shown in another layer's fact (the whole value
/// is in the record itself).
const FACT_TEXT_CHARS: usize = 80;

/// Whether `get` and `scene` list a record's retracted facts
/// (`remembered.history`) when the call does not say. `false`: on request
/// (`"history": true`), with the short marker on a live value that replaced
/// something. Set it to `true` to show the history by default (`"history":
/// false` then turns it off for a call). The owner's open decision
/// (`docs/design/schema-realignment.md`, stage 1).
pub const HISTORY_BY_DEFAULT: bool = false;

/// One layer of the stack.
#[derive(Debug, Clone)]
pub struct LayerInfo {
    pub label: String,
    /// The display name the layer's manifest declares.
    pub name: Option<String>,
    pub remembered: bool,
    /// Whether its facts are known one by one (it carries the fact store, or
    /// it is this server's own memory layer).
    pub per_fact: bool,
}

/// A remembered fact of a layer other than this server's own.
#[derive(Debug, Clone)]
pub struct Held {
    pub layer: usize,
    pub tile_id: String,
    pub nodegroup_id: String,
    /// Node id → value, readable fields only.
    pub data: Map<String, Value>,
    pub at: u64,
    pub note: Option<String>,
    pub created: bool,
    pub stands_in: bool,
    /// Why it replaced what it replaced, in its writer's words.
    pub because: Option<String>,
}

/// A fact a layer other than this server's own has RETRACTED.
#[derive(Debug, Clone)]
pub struct Gone {
    pub layer: usize,
    pub tile_id: String,
    /// Node id → the value it held, readable fields only.
    pub data: Map<String, Value>,
    pub at: u64,
    pub retracted_at: u64,
    pub note: Option<String>,
    pub because: Option<String>,
    /// The tile that took its place; `None`: forgotten outright.
    pub replaced_by: Option<String>,
}

/// What the session knows of its stack's layers and their remembered facts.
#[derive(Debug, Default)]
pub struct Stack {
    pub layers: Vec<LayerInfo>,
    /// This server's own memory layer, when it is on the stack.
    pub own: Option<usize>,
    /// Record id → the other layers' facts on it, lower layers first.
    held: HashMap<String, Vec<Held>>,
    /// Record id → the facts the other layers retracted on it, oldest
    /// retraction first.
    gone: HashMap<String, Vec<Gone>>,
    /// Record id → the layers in which ANOTHER record of the same model and
    /// name was made (parallel records).
    parallel: HashMap<String, Vec<usize>>,
    /// Layer → (remembered facts, their field groups) that sit under field
    /// groups NO model graph in use has: values the layer holds and this
    /// reader cannot show (the layer was written under an extended model).
    unknown: BTreeMap<usize, (u64, std::collections::BTreeSet<String>)>,
    /// Whether `held` was read (it changes only when the models do).
    loaded: bool,
}

impl Stack {
    /// Per layer: how many of its remembered facts sit under field groups no
    /// model graph in use has, and those groups.
    pub fn unknown_groups(&self) -> &BTreeMap<usize, (u64, std::collections::BTreeSet<String>)> {
        &self.unknown
    }
}

/// A layer's declared name, made safe to repeat in every answer.
fn clean_name(raw: &str) -> Option<String> {
    let text: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let text: String = text.chars().take(NAME_CHARS).collect();
    (!text.is_empty()).then_some(text)
}

/// Whether `dir` is a generation of a memory directory (the fallback for a
/// layer emitted before the fact store).
fn in_memory_dir(dir: &str) -> bool {
    Path::new(dir)
        .parent()
        .map(|p| p.join("layer.json"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .is_some_and(|v| {
            v["namespace"].is_string()
                && v["what"]
                    .as_str()
                    .is_some_and(|w| w.contains("memory layer"))
        })
}

fn clip(text: &str) -> String {
    if text.chars().count() <= FACT_TEXT_CHARS {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(FACT_TEXT_CHARS).collect();
    cut.push('…');
    cut
}

impl Session {
    /// Work out the stack's layers and remembered facts afresh (at open, and
    /// whenever the reader is replaced). The other layers' facts are read once.
    pub(crate) fn restack(&mut self) {
        let previous = std::mem::take(&mut self.stack);
        let trust = self.reader.layer_trust();
        let has = self.reader.layer_has_facts();
        let own = (self.overlay_on && !trust.is_empty()).then(|| trust.len() - 1);
        let mut layers: Vec<LayerInfo> = trust
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let name = t
                    .manifest_bytes()
                    .and_then(|b| serde_json::from_slice::<Value>(b).ok())
                    .and_then(|m| {
                        m["provenance"]["owner_display_name"]
                            .as_str()
                            .and_then(clean_name)
                    });
                let key = t
                    .signer_key_ids()
                    .first()
                    .map(|k| k.chars().take(8).collect::<String>());
                let label = match (&name, key) {
                    (Some(n), Some(k)) => format!("{n}@{k}"),
                    (None, Some(k)) => format!("@{k}"),
                    (Some(n), None) => format!("{n}@unsigned"),
                    (None, None) => format!("layer-{i}"),
                };
                let stored = has.get(i).copied().unwrap_or(false);
                LayerInfo {
                    label,
                    name,
                    remembered: stored || own == Some(i) || in_memory_dir(&t.source),
                    per_fact: stored || own == Some(i),
                }
            })
            .collect();
        let labels: Vec<String> = layers.iter().map(|l| l.label.clone()).collect();
        for (i, layer) in layers.iter_mut().enumerate() {
            if labels.iter().filter(|l| **l == layer.label).count() > 1 {
                layer.label = format!("{}#{i}", layer.label);
            }
        }
        let (held, gone, unknown) = if previous.loaded {
            (previous.held, previous.gone, previous.unknown)
        } else {
            self.load_held(&has, own)
        };
        let mut stack = Stack {
            layers,
            own,
            held,
            gone,
            unknown,
            parallel: HashMap::new(),
            loaded: true,
        };
        stack.parallel = self.parallels(&stack);
        self.stack = stack;
    }

    /// The model graphs changed (a branch was grafted): what was read of the
    /// other layers' facts was cut to the OLD models' fields, so it is read
    /// again at the next [`restack`](Self::restack).
    pub(crate) fn models_changed(&mut self) {
        self.stack.loaded = false;
    }

    /// The remembered facts of every layer but this server's own, and the
    /// facts those layers retracted, less what the caller may not read; and
    /// per layer the facts under field groups no model graph in use has.
    #[allow(clippy::type_complexity)]
    fn load_held(
        &self,
        has: &[bool],
        own: Option<usize>,
    ) -> (
        HashMap<String, Vec<Held>>,
        HashMap<String, Vec<Gone>>,
        BTreeMap<usize, (u64, std::collections::BTreeSet<String>)>,
    ) {
        let mut rows = Vec::new();
        let mut retracted = Vec::new();
        for (i, _) in has
            .iter()
            .enumerate()
            .filter(|(i, h)| **h && own != Some(*i))
        {
            match self.reader.layer_facts(i) {
                Ok(facts) => rows.extend(facts.into_iter().map(|f| (i, f))),
                Err(e) => eprintln!("ros-madair-mcp: layer {i}: its remembered facts cannot be read ({e}); its values are not marked"),
            }
            match self.reader.layer_retracted(i) {
                Ok(facts) => retracted.extend(facts.into_iter().map(|f| (i, f))),
                Err(e) => eprintln!("ros-madair-mcp: layer {i}: its retracted facts cannot be read ({e}); its history is not shown"),
            }
        }
        let ids: Vec<String> = rows
            .iter()
            .map(|(_, f)| f.resource_id.clone())
            .chain(retracted.iter().map(|(_, f)| f.resource_id.clone()))
            .collect();
        let entries = self.entries(&ids).unwrap_or_default();
        // A live fact of a record the caller reads, under a field group its
        // model's graph does not have: the layer was written under a model
        // this server was not given (a grafted branch). It cannot be shown;
        // it is counted, so that `overview` can say so. (A fact of a field
        // group a TIER withholds never arrives here: the reader drops it.)
        let mut unknown: BTreeMap<usize, (u64, std::collections::BTreeSet<String>)> =
            BTreeMap::new();
        for (layer, f) in &rows {
            let Some(m) = entries
                .get(&f.resource_id)
                .and_then(|e| e.model)
                .filter(|m| self.denied_model(*m).is_none())
            else {
                continue;
            };
            if self.models[m]
                .graph
                .get_nodegroup_by_id(&f.nodegroup_id)
                .is_none()
                && !self.reader.excluded_nodegroups().contains(&f.nodegroup_id)
            {
                let e = unknown.entry(*layer).or_default();
                e.0 += 1;
                e.1.insert(f.nodegroup_id.clone());
            }
        }
        let is_link = |m: usize, node: &str| {
            self.models[m]
                .fields
                .iter()
                .any(|x| x.node_id == node && x.datatype.starts_with("resource-instance"))
        };
        // A fact's data cut to what the caller reads: the record must be one
        // the caller reads, of a model the server has; its fields the ones
        // the caller reads. Link targets are collected for the second pass.
        let mut targets: Vec<String> = Vec::new();
        let mut cut = |resource: &str, data: Option<&str>| -> Option<(usize, Map<String, Value>)> {
            let m = entries
                .get(resource)
                .and_then(|e| e.model)
                .filter(|m| self.denied_model(*m).is_none())?;
            let model = &self.models[m];
            let Some(Value::Object(all)) = data.and_then(|d| serde_json::from_str::<Value>(d).ok())
            else {
                return None;
            };
            let data: Map<String, Value> = all
                .into_iter()
                .filter(|(node, v)| {
                    !v.is_null()
                        && model
                            .fields
                            .iter()
                            .any(|x| x.node_id == *node && self.denied(x).is_none())
                })
                .collect();
            for (node, v) in &data {
                if is_link(m, node) {
                    crate::memory::link_ids(v, &mut targets);
                }
            }
            Some((m, data))
        };
        // The retracted facts whose every word is withheld here: the reason
        // of the live fact that replaced one is withheld with it.
        let mut hushed: HashSet<(usize, String, String)> = HashSet::new();
        let mut hush = |layer: usize, f: &ros_madair_duck::RetractedFact| {
            if let Some(by) = &f.replaced_by {
                hushed.insert((layer, f.resource_id.clone(), by.clone()));
            }
        };
        let kept: Vec<(usize, usize, ros_madair_duck::LayerFact, Map<String, Value>)> = rows
            .into_iter()
            .filter_map(|(layer, f)| {
                cut(&f.resource_id, f.data.as_deref()).map(|(m, data)| (layer, m, f, data))
            })
            .collect();
        let mut kept_gone: Vec<(
            usize,
            usize,
            ros_madair_duck::RetractedFact,
            Map<String, Value>,
        )> = Vec::new();
        for (layer, f) in retracted {
            match cut(&f.resource_id, f.data.as_deref()) {
                Some((m, data)) => kept_gone.push((layer, m, f, data)),
                None => hush(layer, &f),
            }
        }
        // Second pass: a link is kept only to records the caller reads (a
        // link into a withheld model says nothing here, not even that it is
        // there); a fact left with no field is no fact.
        let readable = self.entries(&targets).unwrap_or_default();
        // The reader's link cut, made here too: a target SOME layer files
        // under an excluded model is in no tile the reader returns, also when
        // another layer files it under a model the caller reads
        // (`docs/design/tier-cut-by-values.md`, links). A fact must not say
        // of a link what the record does not show. If the cut cannot be read,
        // no link is kept.
        let cut_targets = self.reader.withheld_link_targets(&targets).ok();
        let links_cut = |m: usize, data: &mut Map<String, Value>| {
            data.retain(|node, v| {
                if !is_link(m, node) {
                    return true;
                }
                let mut ids = Vec::new();
                crate::memory::link_ids(v, &mut ids);
                ids.iter().any(|id| {
                    cut_targets.as_ref().is_some_and(|cut| !cut.contains(id))
                        && readable.get(id).is_some_and(|e| {
                            e.model.is_some_and(|tm| self.denied_model(tm).is_none())
                        })
                })
            });
        };
        let mut gone: HashMap<String, Vec<Gone>> = HashMap::new();
        for (layer, m, f, mut data) in kept_gone {
            links_cut(m, &mut data);
            if data.is_empty() {
                hush(layer, &f);
                continue;
            }
            gone.entry(f.resource_id).or_default().push(Gone {
                layer,
                tile_id: f.tile_id,
                data,
                at: f.at.max(0) as u64,
                retracted_at: f.retracted_at.max(0) as u64,
                note: f.note.filter(|n| !n.trim().is_empty()),
                because: f.because.filter(|n| !n.trim().is_empty()),
                replaced_by: f.replaced_by,
            });
        }
        let mut held: HashMap<String, Vec<Held>> = HashMap::new();
        for (layer, m, f, mut data) in kept {
            links_cut(m, &mut data);
            if data.is_empty() {
                continue;
            }
            let because = f.because.filter(|b| {
                !b.trim().is_empty()
                    && !hushed.contains(&(layer, f.resource_id.clone(), f.tile_id.clone()))
            });
            held.entry(f.resource_id).or_default().push(Held {
                layer,
                tile_id: f.tile_id,
                nodegroup_id: f.nodegroup_id,
                data,
                at: f.at.max(0) as u64,
                note: f.note.filter(|n| !n.trim().is_empty()),
                created: f.new_record,
                stands_in: f.stands_in,
                because,
            });
        }
        for facts in held.values_mut() {
            facts.sort_by(|a, b| (a.layer, a.at, &a.tile_id).cmp(&(b.layer, b.at, &b.tile_id)));
        }
        // Oldest retraction first; within one second, a layer's own order
        // (the reader gives each layer's in the order it retracted them).
        for facts in gone.values_mut() {
            facts.sort_by_key(|f| f.retracted_at);
        }
        (held, gone, unknown)
    }

    /// Records made separately in several layers under one model and name.
    fn parallels(&self, stack: &Stack) -> HashMap<String, Vec<usize>> {
        // (model, folded name) → (record, layer)
        let mut made: BTreeMap<(String, String), Vec<(String, usize)>> = BTreeMap::new();
        let created: Vec<(&String, usize)> = stack
            .held
            .iter()
            .filter_map(|(id, facts)| facts.iter().find(|f| f.created).map(|f| (id, f.layer)))
            .collect();
        let ids: Vec<String> = created.iter().map(|(id, _)| (*id).clone()).collect();
        let entries = self.entries(&ids).unwrap_or_default();
        for (id, layer) in created {
            let Some(e) = entries.get(id) else { continue };
            let Some(name) = e.name.as_deref() else {
                continue;
            };
            let folded = ros_madair_handlers::text::tokenize(name).join(" ");
            if !folded.is_empty() {
                made.entry((e.graph_id.clone(), folded))
                    .or_default()
                    .push((id.clone(), layer));
            }
        }
        if let (Some(own), Some(mem)) = (stack.own, &self.memory) {
            let mut seen = HashSet::new();
            for f in mem
                .facts()
                .iter()
                .filter(|f| f.header.created && seen.insert(f.resource_id.clone()))
            {
                let folded = ros_madair_handlers::text::tokenize(
                    f.header.name.as_deref().unwrap_or_default(),
                )
                .join(" ");
                if !folded.is_empty() {
                    made.entry((f.graph_id.clone(), folded))
                        .or_default()
                        .push((f.resource_id.clone(), own));
                }
            }
        }
        let mut out = HashMap::new();
        for records in made.values().filter(|r| r.len() > 1) {
            for (id, layer) in records {
                let mut others: Vec<usize> = records
                    .iter()
                    .filter(|(other, _)| other != id)
                    .map(|(_, l)| *l)
                    .filter(|l| l != layer)
                    .collect();
                others.sort_unstable();
                others.dedup();
                if !others.is_empty() {
                    out.insert(id.clone(), others);
                }
            }
        }
        out
    }

    /// Whether marks name their layer: the stack holds a remembered layer
    /// other than this server's own.
    pub fn labelled(&self) -> bool {
        self.stack
            .layers
            .iter()
            .enumerate()
            .any(|(i, l)| l.remembered && l.per_fact && self.stack.own != Some(i))
    }

    pub fn layer_label(&self, layer: usize) -> &str {
        self.stack
            .layers
            .get(layer)
            .map(|l| l.label.as_str())
            .unwrap_or("?")
    }

    fn held(&self, id: &str) -> &[Held] {
        self.stack.held.get(id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// What a read says of record `id`: `"record"` when it exists only in
    /// remembered layers, `"facts"` when it is a published record carrying
    /// remembered facts, with the layers they are from (stack order); `None`
    /// when no remembered layer touches it.
    pub fn mark_of(&self, id: &str) -> Option<(&'static str, Vec<usize>)> {
        let own = self.memory.as_ref().and_then(|m| m.mark(id));
        let held = self.held(id);
        if own.is_none() && held.is_empty() {
            return None;
        }
        let mut layers: Vec<usize> = held.iter().map(|f| f.layer).collect();
        layers.extend(own.and(self.stack.own));
        layers.sort_unstable();
        layers.dedup();
        let record = own == Some("record") || held.iter().any(|f| f.created);
        Some((if record { "record" } else { "facts" }, layers))
    }

    /// `parallels`: also say which other layers made a record of the same name.
    fn layers_into(&self, o: &mut Map<String, Value>, id: &str, layers: &[usize], parallels: bool) {
        if !self.labelled() {
            return;
        }
        match layers {
            [one] => o.insert("layer".into(), json!(self.layer_label(*one))),
            many => o.insert(
                "layers".into(),
                json!(many
                    .iter()
                    .map(|l| self.layer_label(*l))
                    .collect::<Vec<_>>()),
            ),
        };
        if let Some(others) = self.stack.parallel.get(id).filter(|_| parallels) {
            o.insert(
                "also_new_in".into(),
                json!(others
                    .iter()
                    .map(|l| self.layer_label(*l))
                    .collect::<Vec<_>>()),
            );
        }
    }

    /// Mark a result row, a link's far end or a timeline entry:
    /// `"remembered"`, and in a stack of several memories the `"layer"` (or
    /// `"layers"`) it is from.
    pub fn mark_into(&self, o: &mut Map<String, Value>, id: &str) {
        if let Some((kind, layers)) = self.mark_of(id) {
            o.insert("remembered".into(), json!(kind));
            self.layers_into(o, id, &layers, false);
        }
    }

    /// [`mark_into`](Self::mark_into) for a `find` candidate: also
    /// `"also_new_in"`, the other layers that made a record of the same model
    /// and name, so parallel records are seen to be parallel.
    pub fn mark_candidate(&self, o: &mut Map<String, Value>, id: &str) {
        if let Some((kind, layers)) = self.mark_of(id) {
            o.insert("remembered".into(), json!(kind));
            self.layers_into(o, id, &layers, true);
        }
    }

    /// The topmost remembered layer that states the link `from —node→ to`.
    pub fn link_layer(&self, from: &str, node: &str, to: &str) -> Option<usize> {
        if self
            .memory
            .as_ref()
            .is_some_and(|m| m.links(from, node, to))
        {
            return self.stack.own.or(Some(usize::MAX));
        }
        let needle = format!("\"{to}\"");
        self.held(from)
            .iter()
            .rev()
            .find(|f| {
                f.data
                    .get(node)
                    .is_some_and(|v| v.to_string().contains(&needle))
            })
            .map(|f| f.layer)
    }

    /// The topmost remembered layer that gives the date `raw` for field `node` of `id`.
    pub fn date_layer(&self, id: &str, node: &str, raw: &str) -> Option<usize> {
        if self.memory.as_ref().is_some_and(|m| m.dated(id, node, raw)) {
            return self.stack.own.or(Some(usize::MAX));
        }
        self.held(id)
            .iter()
            .rev()
            .find(|f| f.data.get(node).is_some_and(|v| v.as_str() == Some(raw)))
            .map(|f| f.layer)
    }

    /// `"layer": LABEL` on a link or date mark, when marks name their layer.
    pub fn layer_into(&self, o: &mut Map<String, Value>, layer: usize) {
        if self.labelled() && layer != usize::MAX {
            o.insert("layer".into(), json!(self.layer_label(layer)));
        }
    }

    /// A fact of another layer as a read lists it: its readable fields by
    /// alias, long text cut short and a link by its target's name (the record
    /// shows both whole). `names`: the link targets the caller reads.
    fn held_fields(
        &self,
        model: &crate::session::Model,
        data: &Map<String, Value>,
        names: &HashMap<String, crate::session::Entry>,
    ) -> Map<String, Value> {
        let mut out = Map::new();
        for (node, v) in data {
            let Some(field) = model
                .fields
                .iter()
                .find(|x| x.node_id == *node && self.denied(x).is_none())
            else {
                continue;
            };
            let shown = match field.datatype.as_str() {
                "resource-instance" | "resource-instance-list" => {
                    // Only targets the caller reads.
                    let mut ids = Vec::new();
                    crate::memory::link_ids(v, &mut ids);
                    let mut named: Vec<Value> = ids
                        .iter()
                        .filter_map(|id| names.get(id).map(|e| (id, e)))
                        // By name: the record itself shows the link with its id.
                        .map(|(id, e)| match &e.name {
                            Some(name) => json!(name),
                            None => json!({"id": id}),
                        })
                        .collect();
                    match named.len() {
                        0 => continue,
                        1 => named.remove(0),
                        _ => Value::Array(named),
                    }
                }
                _ => match crate::memory::show(self, field, v) {
                    Value::String(text) => json!(clip(&text)),
                    other => other,
                },
            };
            out.insert(field.reference.clone(), shown);
        }
        out
    }

    /// What the remembered layers RETRACTED on record `id`, oldest retraction
    /// first: this server's own layer from its journal (with the tile ids),
    /// the other layers from their fact stores (cut to what the caller reads
    /// when they were loaded).
    fn history_of(&self, id: &str, model: &crate::session::Model) -> Vec<Value> {
        let labelled = self.labelled();
        let mut all: Vec<(u64, Value)> = self
            .memory
            .as_ref()
            .map(|m| m.history_json(id))
            .unwrap_or_default();
        if labelled {
            let own = self.stack.own.map(|l| self.layer_label(l)).unwrap_or("?");
            for (_, entry) in all.iter_mut() {
                entry["layer"] = json!(own);
            }
        }
        let gone = self.stack.gone.get(id).map(Vec::as_slice).unwrap_or(&[]);
        let mut targets = Vec::new();
        for f in gone {
            for (node, v) in &f.data {
                if model
                    .fields
                    .iter()
                    .any(|x| x.node_id == *node && x.datatype.starts_with("resource-instance"))
                {
                    crate::memory::link_ids(v, &mut targets);
                }
            }
        }
        let names = if targets.is_empty() {
            HashMap::new()
        } else {
            self.entries(&targets).unwrap_or_default()
        };
        for f in gone {
            let was = self.held_fields(model, &f.data, &names);
            if was.is_empty() {
                continue;
            }
            let mut o = Map::new();
            o.insert("was".into(), Value::Object(was));
            if let Some(n) = &f.note {
                o.insert("note".into(), json!(n));
            }
            o.insert("at".into(), json!(crate::memory::iso_utc(f.at)));
            o.insert(
                "retracted".into(),
                json!(crate::memory::iso_utc(f.retracted_at)),
            );
            o.insert(
                "how".into(),
                json!(if f.replaced_by.is_some() {
                    "replaced"
                } else {
                    "forgotten"
                }),
            );
            if let Some(b) = &f.because {
                o.insert("because".into(), json!(b));
            }
            o.insert("layer".into(), json!(self.layer_label(f.layer)));
            all.push((f.retracted_at, Value::Object(o)));
        }
        all.sort_by_key(|(at, _)| *at);
        all.into_iter().map(|(_, v)| v).collect()
    }

    /// What of record `id` is remembered, for `get` and `scene`. `visible`:
    /// the tile ids of the record as the stack composes it. `history`:
    /// whether the call asked for the retracted facts (`None`:
    /// [`HISTORY_BY_DEFAULT`]).
    ///
    /// `{"record"?: true, "layer"|"layers"?, "also_new_in"?, "at"?, "facts":
    /// […], "not_shown"?: […], "history"?: […]}`. `facts`: this server's own
    /// facts (tile id, fields, note); another layer's fact with its fields,
    /// `layer`, and `note` where it has one. Every listed fact says `at`, when
    /// it was remembered; a record one layer made, whose facts are not listed
    /// one by one, says it once for the record. A fact that took the place
    /// of earlier ones says `replaces_earlier` (how many) and `because` (the
    /// reason given). `not_shown`: facts another layer holds for the record
    /// that the stack does not show, because a higher layer's value stands in
    /// their place: the layer, the fields and the time, never the value.
    /// `history`, only when asked for: [`history_of`](Self::history_of).
    pub fn remembered_json(
        &self,
        id: &str,
        model: &crate::session::Model,
        visible: &HashSet<String>,
        history: Option<bool>,
    ) -> Option<Value> {
        let history = if history.unwrap_or(HISTORY_BY_DEFAULT) {
            self.history_of(id, model)
        } else {
            Vec::new()
        };
        let Some((kind, layers)) = self.mark_of(id) else {
            // Nothing live is remembered of the record: only its history, if asked.
            return (!history.is_empty()).then(|| json!({"history": history}));
        };
        let labelled = self.labelled();
        let held = self.held(id);
        let gone = self.stack.gone.get(id).map(Vec::as_slice).unwrap_or(&[]);
        let own: Vec<&crate::memory::Fact> = self
            .memory
            .iter()
            .flat_map(|m| m.told())
            .filter(|f| f.resource_id == id)
            .collect();
        let mut o = Map::new();
        if kind == "record" {
            o.insert("record".into(), json!(true));
        }
        self.layers_into(&mut o, id, &layers, true);
        // How many remembered facts hold each field: where a field is held
        // twice the facts are told apart by their times.
        let mut holders: HashMap<&str, usize> = HashMap::new();
        for node in own
            .iter()
            .flat_map(|f| f.data.keys())
            .chain(held.iter().flat_map(|f| f.data.keys()))
        {
            *holders.entry(node.as_str()).or_default() += 1;
        }
        let parallel = self.stack.parallel.contains_key(id);
        let dated = |data: &Map<String, Value>| {
            parallel
                || data
                    .keys()
                    .any(|n| holders.get(n.as_str()).copied().unwrap_or(0) > 1)
        };
        // A fact names its layer only where the record's facts are from several.
        let several = labelled && layers.len() > 1;
        let mut facts = self
            .memory
            .as_ref()
            .map(|m| m.facts_json(id))
            .unwrap_or_default();
        for (fact, f) in facts.iter_mut().zip(&own) {
            if several {
                fact["layer"] = json!(self.stack.own.map(|l| self.layer_label(l)).unwrap_or("?"));
            }
            fact["at"] = json!(crate::memory::iso_utc(f.at));
        }
        let own_tiles: HashSet<&str> = own.iter().map(|f| f.tile_id.as_str()).collect();
        let mut targets = Vec::new();
        for f in held {
            for (node, v) in &f.data {
                if model
                    .fields
                    .iter()
                    .any(|x| x.node_id == *node && x.datatype.starts_with("resource-instance"))
                {
                    crate::memory::link_ids(v, &mut targets);
                }
            }
        }
        let names = if targets.is_empty() {
            HashMap::new()
        } else {
            self.entries(&targets).unwrap_or_default()
        };
        let mut not_shown: Vec<Value> = Vec::new();
        // Where the other layers' facts start in `facts` (one's own are never merged).
        let merge_from = facts.len();
        // A record made in memory by one layer says so once; its facts are
        // then listed only where they add a note, a competing time, a
        // stand-in or a replacement, and the record says when it was made.
        let brief = kind == "record" && layers.len() == 1;
        let mut unlisted: Option<u64> = None;
        for (i, f) in held.iter().enumerate() {
            let fields = self.held_fields(model, &f.data, &names);
            if fields.is_empty() {
                continue;
            }
            let shown = visible.contains(&f.tile_id)
                && !own_tiles.contains(f.tile_id.as_str())
                && !held[i + 1..]
                    .iter()
                    .any(|above| above.layer > f.layer && above.tile_id == f.tile_id);
            let at = crate::memory::iso_utc(f.at);
            if !shown {
                not_shown.push(json!({"layer": self.layer_label(f.layer), "fields": fields.keys().collect::<Vec<_>>(), "at": at}));
                continue;
            }
            // What it took the place of in its own layer, and why.
            let replaced = gone
                .iter()
                .filter(|g| {
                    g.layer == f.layer && g.replaced_by.as_deref() == Some(f.tile_id.as_str())
                })
                .count();
            let marked = replaced > 0 || f.because.is_some();
            if brief && f.note.is_none() && !dated(&f.data) && !f.stands_in && !marked {
                unlisted = Some(unlisted.map_or(f.at, |t| t.min(f.at)));
                continue;
            }
            // Facts of one call (one layer, one note, one time) on different
            // fields are said once.
            let same = |x: &Value| {
                x.get("tile").is_none()
                    && x.get("replaces_earlier").is_none()
                    && x.get("because").is_none()
                    && x.get("stands_in_for").is_some() == f.stands_in
                    && x.get("note").and_then(Value::as_str) == f.note.as_deref()
                    && x.get("layer").and_then(Value::as_str)
                        == several.then(|| self.layer_label(f.layer))
                    && x["fields"]
                        .as_object()
                        .is_some_and(|have| fields.keys().all(|k| !have.contains_key(k)))
            };
            if !marked {
                if let Some(Value::Object(have)) = facts[merge_from..]
                    .iter_mut()
                    .rev()
                    .find(|x| x.get("held_at") == Some(&json!(f.at)) && same(x))
                    .map(|x| &mut x["fields"])
                {
                    have.extend(fields);
                    continue;
                }
            }
            let mut fact = Map::new();
            fact.insert("held_at".into(), json!(f.at));
            fact.insert("fields".into(), Value::Object(fields));
            if f.stands_in {
                fact.insert(
                    "stands_in_for".into(),
                    json!("a lower layer's entry of the same tile id"),
                );
            }
            if let Some(n) = &f.note {
                fact.insert("note".into(), json!(n));
            }
            if replaced > 0 {
                fact.insert("replaces_earlier".into(), json!(replaced));
            }
            if let Some(b) = &f.because {
                fact.insert("because".into(), json!(b));
            }
            if several {
                fact.insert("layer".into(), json!(self.layer_label(f.layer)));
            }
            fact.insert("at".into(), json!(at));
            facts.push(Value::Object(fact));
        }
        // The time a fact was held at served only to merge facts of one call.
        for fact in facts.iter_mut() {
            if let Some(o) = fact.as_object_mut() {
                o.remove("held_at");
            }
        }
        if let Some(at) = unlisted {
            o.insert("at".into(), json!(crate::memory::iso_utc(at)));
        }
        // With the server's own layer alone the list is always there, as it was.
        if !labelled || !facts.is_empty() {
            o.insert("facts".into(), Value::Array(facts));
        }
        if !not_shown.is_empty() {
            o.insert("not_shown".into(), Value::Array(not_shown));
        }
        if !history.is_empty() {
            o.insert("history".into(), Value::Array(history));
        }
        Some(Value::Object(o))
    }

    /// Per remembered layer other than this server's own, the facts read.
    pub fn held_counts(&self) -> HashMap<usize, usize> {
        let mut out = HashMap::new();
        for f in self.stack.held.values().flatten() {
            *out.entry(f.layer).or_default() += 1;
        }
        out
    }
}
