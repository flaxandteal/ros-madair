// SPDX-License-Identifier: AGPL-3.0-or-later
//! `scene`: one bounded bundle about a few records, for dropping into a
//! caller's context in place of a `find`, a `get` and a `query` per record.
//!
//! Given record ids, or names (resolved as `find` resolves them: only a
//! `unique` name is taken, anything else comes back under `unresolved` with
//! its candidates), the answer holds, per record:
//!
//! - `fields`: its own values, by field alias, links left out;
//! - `groups`: the entries of a list-valued field group that has two or more
//!   value fields (a tie: its kind and whom it is with), one object per
//!   entry, so that what one tile holds stays together. Such a group's fields
//!   and links are NOT also listed flat. See [`paired_groups`];
//! - `links`: what it points at, grouped by field, each target `{id, name, model}`;
//! - `linked_from`: what points at it, grouped by the other model's field;
//!
//! and across them a `timeline`: every dated value of those records, and of
//! the EVENTS one link away (records of a model whose root class is a
//! CIDOC-CRM temporal entity, see [`is_happening`]; the dates of other linked
//! records, a resident's birth or a group's founding, are those records' own
//! and are only counted, in `timeline_skipped_non_events`; where no model
//! carries such a class, every linked record's dates are listed), oldest
//! first, optionally cut to a window
//! (`before` / `after` / `in`, read exactly as `query` reads them: a date is
//! the days it covers; before = it ends before the value begins, after = it
//! begins after the value ends, in = it overlaps). `"hops": 2` adds `nearby`:
//! the records one link away, each with its own links.
//!
//! **Bounded, and it says where.** The answer (without `source`) is cut to
//! `budget` characters. What is cut goes in this order: `nearby` records, the
//! OLDEST timeline entries (down to three), candidates of unresolved names
//! beyond two, link targets beyond two per group, entries of a paired group
//! beyond two (whole entries, counted in `groups_more`), long text, the rest of the
//! timeline, fields, the remaining link targets, whole records. Every cut is counted in `truncated`, a shortened list says
//! `more`, and `complete` is `false` whenever anything at all was left out or
//! could not be read.
//!
//! **Tier.** A record of an excluded model is refused by name under
//! `unresolved`, is never named as a link target (the link shows its id and
//! `"unreadable": true`, as the head itself holds no more than the id), and is
//! never listed under `linked_from`, `nearby` or the timeline. Fields in an
//! excluded nodegroup are absent, as from `get`.

use std::collections::{HashMap, HashSet};

use alizarin_core::StaticTile;
use ros_madair_handlers::date_bounds;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::entity::{lookup, LookupStatus};
use crate::fields::filter_of;
use crate::request::{OneOrMany, Scalar};
use crate::session::{Entry, Field, Model, Session};

/// The answer's size in characters when `budget` is not given; the least and
/// the most it may be set to.
pub const DEFAULT_BUDGET: usize = 6_000;
pub const MIN_BUDGET: usize = 600;
pub const MAX_BUDGET: usize = 24_000;
/// Records one call packs.
pub const MAX_ENTITIES: usize = 8;
/// Targets listed per link group before any budget cut.
pub const MAX_TARGETS: usize = 8;
/// Edge rows read to find what links to the records.
pub const INCOMING_CAP: usize = 2_000;
/// Neighbouring records read for their dates.
pub const MAX_DATED_READS: usize = 40;
/// Neighbouring records listed under `nearby` (`"hops": 2`).
pub const MAX_NEARBY: usize = 12;
/// Characters of one text value before any budget cut.
const VALUE_CHARS: usize = 400;
/// What long text is cut to under budget pressure.
const SHORT_CHARS: usize = 120;
/// Entries reaching across a window's boundary that are named.
const STRADDLING_SHOWN: usize = 5;
/// Candidates shown for a name that did not resolve.
const UNRESOLVED_SHOWN: usize = 5;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneRequest {
    /// Record ids or names; one or a list.
    pub about: OneOrMany,
    #[serde(default)]
    pub budget: Option<u32>,
    #[serde(default)]
    pub hops: Option<u8>,
    #[serde(default)]
    pub before: Option<Scalar>,
    #[serde(default)]
    pub after: Option<Scalar>,
    #[serde(default, rename = "in")]
    pub within: Option<Scalar>,
    /// Also list what the remembered layers RETRACTED on each record
    /// (`remembered.history`). Absent: [`crate::stack::HISTORY_BY_DEFAULT`].
    #[serde(default)]
    pub history: Option<bool>,
}

fn chars(v: &Value) -> usize {
    v.to_string().chars().count()
}

fn clip(text: &str, max: usize) -> (String, bool) {
    let n = text.chars().count();
    if n <= max {
        (text.to_string(), false)
    } else {
        (
            format!(
                "{}… (+{} characters)",
                text.chars().take(max).collect::<String>(),
                n - max
            ),
            true,
        )
    }
}

/// A hydrated value, small enough to list: scalars as they are, long text
/// clipped, lists capped, anything nested as clipped JSON.
fn compact(v: &Value, clipped: &mut usize) -> Value {
    match v {
        Value::String(text) => {
            let (text, cut) = clip(text, VALUE_CHARS);
            *clipped += cut as usize;
            json!(text)
        }
        Value::Array(a) if a.iter().all(|x| !x.is_object() && !x.is_array()) => {
            let mut out: Vec<Value> = a.iter().take(12).map(|x| compact(x, clipped)).collect();
            if a.len() > 12 {
                out.push(json!(format!("… (+{} more)", a.len() - 12)));
                *clipped += 1;
            }
            Value::Array(out)
        }
        Value::Array(_) | Value::Object(_) => {
            let (text, cut) = clip(&v.to_string(), VALUE_CHARS);
            *clipped += cut as usize;
            json!(text)
        }
        other => other.clone(),
    }
}

/// The record's own values out of its hydrated tree: `(alias, values)` in
/// tree order, link fields left out and a geometry said in a few words (its
/// kind, how much of it there is, its bounding box): `get` has the coordinates.
fn flatten(v: &Value, model: &Model, out: &mut Vec<(String, Vec<Value>)>, clipped: &mut usize) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                match model
                    .fields
                    .iter()
                    .find(|f| f.alias == *k && f.datatype != "semantic")
                {
                    Some(f) if filter_of(f) == "link" => {}
                    Some(f) if filter_of(f) == "bbox" => {
                        if let Some(summary) = ros_madair_handlers::geojson::summary(x) {
                            match out.iter_mut().find(|(alias, _)| alias == k) {
                                Some((_, have)) => have.push(summary),
                                None => out.push((k.clone(), vec![summary])),
                            }
                        }
                    }
                    Some(_) => {
                        let value = compact(x, clipped);
                        let values = match value {
                            Value::Array(a) => a,
                            Value::Null => continue,
                            one => vec![one],
                        };
                        match out.iter_mut().find(|(alias, _)| alias == k) {
                            Some((_, have)) => have.extend(values),
                            None => out.push((k.clone(), values)),
                        }
                    }
                    None => flatten(x, model, out, clipped),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| flatten(x, model, out, clipped)),
        _ => {}
    }
}

/// CIDOC-CRM's temporal entities: E2 and every class beneath it (CRM 7.1).
const CRM_TEMPORAL: [&str; 31] = [
    "E2", "E3", "E4", "E5", "E6", "E7", "E8", "E9", "E10", "E11", "E12", "E13", "E14", "E15",
    "E16", "E17", "E63", "E64", "E65", "E66", "E67", "E68", "E69", "E79", "E80", "E81", "E83",
    "E85", "E86", "E87", "E96",
];
/// The same idea in vocabularies that have no such codes (`schema:Event`).
const HAPPENING_NAMES: [&str; 4] = ["Event", "Activity", "Action", "Period"];
const CRM_E2: &str = "http://www.cidoc-crm.org/cidoc-crm/E2_Temporal_Entity";

/// Whether a model's records are things that HAPPEN (an event, an activity, a
/// period), going by its root class: one of CIDOC-CRM's temporal entities, a
/// class so named elsewhere, or a class the caller's sub-class lists place
/// under `E2_Temporal_Entity`. The date of such a record linked to X is
/// something that happened to X; the date of any other linked record (a
/// resident's birth, a group's founding) is that record's own.
fn is_happening(s: &Session, model: usize) -> bool {
    s.models[model].classes.iter().any(|stored| {
        CRM_TEMPORAL
            .iter()
            .chain(HAPPENING_NAMES.iter())
            .any(|c| ros_madair_resolve::onto::term_matches(c, stored))
            || s.expansion.class_matches(CRM_E2, stored)
    })
}

/// The local name of a field's first ontology property, if it has one.
fn property_of(field: &Field) -> Option<String> {
    field
        .properties
        .first()
        .map(|p| ros_madair_resolve::onto::local_name(p).to_string())
}

/// One record being packed.
struct Subject {
    id: String,
    model: usize,
    tiles: Vec<StaticTile>,
    /// How a NAME became this record: the name given and what matched.
    found_by: Option<Value>,
}

/// A dated value somewhere in the scene.
struct Fact {
    lower: Option<i64>,
    upper: Option<i64>,
    raw: String,
    id: String,
    model: usize,
    field: String,
    node_id: String,
    qualified: Vec<&'static str>,
    /// How this record is linked with the packed ones, one line per link
    /// (empty for a packed record's own dates).
    with: Vec<String>,
}

/// A record as a link shows it. One that cannot be named (not in these
/// layers, or out of scope for the tier) is its id alone, marked.
fn target_json(s: &Session, id: &str, entries: &HashMap<String, Entry>) -> Value {
    match entries.get(id) {
        Some(e) => {
            let mut o = Map::new();
            o.insert("id".into(), json!(id));
            if let Some(n) = &e.name {
                o.insert("name".into(), json!(n));
            }
            o.insert(
                "model".into(),
                json!(e
                    .model
                    .map(|m| s.models[m].name.clone())
                    .unwrap_or_else(|| e.graph_id.clone())),
            );
            Value::Object(o)
        }
        None => json!({"id": id, "unreadable": true}),
    }
}

fn name_or_id(id: &str, entries: &HashMap<String, Entry>) -> String {
    entries
        .get(id)
        .and_then(|e| e.name.clone())
        .unwrap_or_else(|| id.to_string())
}

/// `{.., "to"|"from": [first MAX_TARGETS], "more": n}` for one link group.
fn group_json(mut head: Map<String, Value>, key: &str, targets: Vec<Value>) -> Value {
    let more = targets.len().saturating_sub(MAX_TARGETS);
    head.insert(
        key.into(),
        Value::Array(targets.into_iter().take(MAX_TARGETS).collect()),
    );
    if more > 0 {
        head.insert("more".into(), json!(more));
    }
    Value::Object(head)
}

/// What each link field of the record points at, in schema order.
fn outgoing(s: &Session, model: &Model, tiles: &[StaticTile]) -> Vec<(usize, Vec<String>)> {
    let (by_alias, _) = crate::tools::links_of(model, tiles);
    model
        .fields
        .iter()
        .enumerate()
        .filter(|(_, f)| filter_of(f) == "link" && s.denied(f).is_none())
        .filter_map(|(i, f)| {
            let ids = by_alias.get(&f.alias).filter(|ids| !ids.is_empty())?;
            Some((i, ids.clone()))
        })
        .collect()
}

/// The dated values of one record's tiles, per date field.
#[allow(clippy::too_many_arguments)]
fn facts_of(
    s: &Session,
    id: &str,
    model: usize,
    tiles: &[StaticTile],
    with: &[String],
    facts: &mut Vec<Fact>,
    undated: &mut Vec<Value>,
    entries: &HashMap<String, Entry>,
) {
    for field in s.models[model]
        .fields
        .iter()
        .filter(|f| matches!(f.datatype.as_str(), "date" | "edtf"))
    {
        if s.denied(field).is_some() {
            continue;
        }
        for t in tiles {
            let mut raws = Vec::new();
            if let Some(v) = t.data.get(&field.node_id) {
                crate::entity::strings_in(v, &s.languages, &mut raws);
            }
            for raw in raws {
                match date_bounds(&field.datatype, &raw) {
                    Some(b) => {
                        let mut qualified = Vec::new();
                        if b.approximate {
                            qualified.push("approximate");
                        }
                        if b.uncertain {
                            qualified.push("uncertain");
                        }
                        facts.push(Fact {
                            lower: b.lower,
                            upper: b.upper,
                            raw,
                            id: id.to_string(),
                            model,
                            field: field.reference.clone(),
                            node_id: field.node_id.clone(),
                            qualified,
                            with: with.to_vec(),
                        });
                    }
                    None => undated.push(json!({
                        "value": raw,
                        "what": name_or_id(id, entries),
                        "id": id,
                        "field": field.reference,
                    })),
                }
            }
        }
    }
}

/// Whether `fact` is inside the window `before` / `after` / `in` set (`None`
/// when none is set), each value quantised as the query compiler quantises it
/// for the fact's own field; and whether a fact left out nevertheless REACHES
/// across the boundary (it began before a `before` date, or ran on after an
/// `after` date, without lying wholly on that side).
fn window_of(s: &Session, req: &SceneRequest, fact: &Fact) -> Result<(Option<bool>, bool), String> {
    let graph = &s.models[fact.model].graph;
    let bounds = |raw: &Scalar, key: &str| {
        ros_madair_compile::quantize_ordered_bounds(graph, &fact.field, &s.registry, &raw.raw())
            .map_err(|e| format!("scene: \"{key}\": {}", e.0))
    };
    let mut keep = None;
    let mut reaches = false;
    if let Some(v) = &req.before {
        let (lo, _) = bounds(v, "before")?;
        let inside = fact.upper.is_some_and(|u| u < lo);
        reaches |= !inside && fact.lower.is_none_or(|l| l < lo);
        keep = Some(keep.unwrap_or(true) && inside);
    }
    if let Some(v) = &req.after {
        let (_, hi) = bounds(v, "after")?;
        let inside = fact.lower.is_some_and(|l| l > hi);
        reaches |= !inside && fact.upper.is_none_or(|u| u > hi);
        keep = Some(keep.unwrap_or(true) && inside);
    }
    if let Some(v) = &req.within {
        let (lo, hi) = bounds(v, "in")?;
        let overlaps = fact.lower.is_none_or(|l| l <= hi) && fact.upper.is_none_or(|u| u >= lo);
        keep = Some(keep.unwrap_or(true) && overlaps);
    }
    Ok((keep, reaches && keep == Some(false)))
}

/// Resolve one `about` entry to a record, or say why not.
pub(crate) fn subject_of(
    s: &Session,
    about: &str,
) -> Result<Result<(String, Option<Value>), Value>, String> {
    let given = about.trim();
    let excluded = s.excluded();
    let tail = given
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|t| !t.is_empty() && *t != given);
    // Something with a space in it is a name, not an id: no id lookup for it.
    for id in std::iter::once(given)
        .chain(tail)
        .filter(|id| !id.contains(char::is_whitespace))
    {
        let raw = s
            .reader
            .resource_entries(&[id.to_string()])
            .map_err(|e| e.to_string())?;
        if let Some((graph_id, ..)) = raw.get(id) {
            if excluded.contains(graph_id) {
                // The refusal `get` gives, for this entry alone.
                return Ok(Err(json!({
                    "about": about, "status": "denied",
                    "reason": format!("denied: model '{graph_id}' is out of scope for this tier (excluded model)"),
                })));
            }
            if s.model_index(graph_id).is_none() {
                return Ok(Err(json!({
                    "about": about, "status": "unreadable",
                    "reason": format!("the record belongs to model {graph_id}, whose graph the server was not given"),
                })));
            }
            return Ok(Ok((id.to_string(), None)));
        }
    }
    let found = lookup(
        s,
        std::slice::from_ref(&given.to_string()),
        None,
        UNRESOLVED_SHOWN,
    )?;
    if found.status == LookupStatus::Unique {
        let top = &found.candidates[0];
        let mut by = Map::new();
        by.insert("name".into(), json!(given));
        by.insert("match".into(), json!(top.how.as_str()));
        if let Some(m) = &top.matched {
            by.insert("matched".into(), json!(m));
        }
        let others = found.candidates.len() - 1 + found.more;
        if others > 0 {
            by.insert("other_candidates".into(), json!(others));
        }
        return Ok(Ok((top.id.clone(), Some(Value::Object(by)))));
    }
    let mut o = Map::new();
    o.insert("about".into(), json!(about));
    o.insert("status".into(), json!(found.status.as_str()));
    if !found.candidates.is_empty() {
        o.insert(
            "candidates".into(),
            Value::Array(found.candidates.iter().map(|f| f.to_json(s)).collect()),
        );
    }
    if found.more > 0 {
        o.insert("more".into(), json!(found.more));
    }
    if !found.related.is_empty() {
        // Not matches for the name: records of a related kind, by meaning.
        o.insert(
            "related_by_meaning".into(),
            Value::Array(found.related.iter().map(|f| f.to_json(s)).collect()),
        );
    }
    if !found
        .candidates
        .iter()
        .any(|c| c.how <= crate::entity::How::Alias)
        && s.base_form_hint().is_some()
    {
        o.insert("base_form".into(), json!(crate::lang::UNMATCHED_NOTE));
    }
    Ok(Err(Value::Object(o)))
}

/// The record `id` at one end of the link `from —node→ to`, as a link shows
/// it, marked when the link (or the record) is one the caller remembered.
fn shown_target(
    s: &Session,
    entries: &HashMap<String, Entry>,
    id: &str,
    from: &str,
    node: &str,
    to: &str,
) -> Value {
    let mut v = target_json(s, id, entries);
    // Whose word this is: a link a memory layer states, or a published link
    // to a record that exists only in memory (and, in a stack of several
    // memories, which layer's).
    if let Some(o) = v.as_object_mut() {
        if let Some(layer) = s.link_layer(from, node, to) {
            o.insert("remembered".into(), json!("link"));
            s.layer_into(o, layer);
        } else if s.mark_of(id).is_some_and(|(kind, _)| kind == "record") {
            s.mark_into(o, id);
        }
    }
    v
}

/// The field groups of `model` whose entries must be kept together: a
/// list-valued group (one tile per entry) with two or more value fields the
/// caller may read. Flattened into per-field lists, "Enemy, Friend" and
/// "Hroth, Alder" no longer say which goes with which. `(nodegroup, key)`:
/// the key is the alias of the node the fields hang under, or the fields'
/// own aliases joined when they hang under the root.
fn paired_groups(s: &Session, model: &Model, tiles: &[StaticTile]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for ng in model.graph.nodegroups_slice() {
        let id = ng.nodegroupid.as_str();
        let held = tiles.iter().filter(|t| t.nodegroup_id == id).count();
        if held == 0 || (ng.cardinality.as_deref() != Some("n") && held < 2) {
            continue;
        }
        let fields: Vec<&Field> = model
            .fields
            .iter()
            .filter(|f| {
                f.nodegroup.as_deref() == Some(id)
                    && f.datatype != "semantic"
                    && s.denied(f).is_none()
            })
            .collect();
        if fields.len() < 2 {
            continue;
        }
        let parents: Vec<&str> = fields
            .iter()
            .filter_map(|f| {
                f.path
                    .rsplit_once('.')
                    .map(|(up, _)| up.rsplit('.').next().unwrap_or(up))
            })
            .collect();
        let key = match parents.first() {
            Some(first) if parents.len() == fields.len() && parents.iter().all(|p| p == first) => {
                first.to_string()
            }
            _ => fields
                .iter()
                .map(|f| f.alias.as_str())
                .collect::<Vec<_>>()
                .join("+"),
        };
        out.push((id.to_string(), key));
    }
    out
}

/// The `links` and `linked_from` groups of one record.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn links_json(
    s: &Session,
    subject: &str,
    model: usize,
    out_links: &[(usize, Vec<String>)],
    incoming: &[(usize, usize, Vec<String>)],
    entries: &HashMap<String, Entry>,
    brief: bool,
    skip: &HashSet<String>,
) -> (Vec<Value>, Vec<Value>) {
    // `from`, `node`, `to`: the link as stored, whichever end is being shown.
    let show = |id: &String, from: &str, node: &str, to: &str| -> Value {
        if brief {
            return json!(name_or_id(id, entries));
        }
        shown_target(s, entries, id, from, node, to)
    };
    let mut links = Vec::new();
    for (f, ids) in out_links {
        let field = &s.models[model].fields[*f];
        let targets: Vec<Value> = ids
            .iter()
            .filter(|id| !skip.contains(*id))
            .map(|id| show(id, subject, &field.node_id, id))
            .collect();
        if targets.is_empty() {
            continue;
        }
        let mut head = Map::new();
        head.insert("field".into(), json!(field.reference));
        if let Some(p) = property_of(field).filter(|_| !brief) {
            head.insert("property".into(), json!(p));
        }
        links.push(group_json(head, "to", targets));
    }
    let mut linked_from = Vec::new();
    for (m, f, ids) in incoming {
        let field = &s.models[*m].fields[*f];
        let sources: Vec<Value> = ids
            .iter()
            .filter(|id| !skip.contains(*id))
            .map(|id| show(id, id, &field.node_id, subject))
            .collect();
        if sources.is_empty() {
            continue;
        }
        let mut head = Map::new();
        head.insert("model".into(), json!(s.models[*m].name));
        head.insert("field".into(), json!(field.reference));
        if let Some(p) = property_of(field).filter(|_| !brief) {
            head.insert("property".into(), json!(p));
        }
        linked_from.push(group_json(head, "from", sources));
    }
    (links, linked_from)
}

/// Incoming links per target, grouped by the source's `(model, field)`.
#[allow(clippy::type_complexity)]
fn incoming_groups(
    s: &Session,
    rows: &[ros_madair_duck::IncomingLink],
) -> HashMap<String, Vec<(usize, usize, Vec<String>)>> {
    let mut out: HashMap<String, Vec<(usize, usize, Vec<String>)>> = HashMap::new();
    for r in rows {
        let Some(m) = s.model_index(&r.src_graph) else {
            continue;
        };
        let Some(f) = s.models[m]
            .fields
            .iter()
            .position(|f| f.node_id == r.src_node)
        else {
            continue;
        };
        if s.denied(&s.models[m].fields[f]).is_some() {
            continue;
        }
        let groups = out.entry(r.target_resource.clone()).or_default();
        match groups.iter_mut().find(|g| g.0 == m && g.1 == f) {
            Some(g) => {
                if !g.2.contains(&r.src_resource) {
                    g.2.push(r.src_resource.clone());
                }
            }
            None => groups.push((m, f, vec![r.src_resource.clone()])),
        }
    }
    out
}

/// What the budget cut, by kind.
#[derive(Default)]
struct Cut {
    nearby: usize,
    timeline: usize,
    link_targets: usize,
    text: usize,
    fields: usize,
    link_groups: usize,
    entities: usize,
    candidates: usize,
    group_entries: usize,
}

/// The longest list under `entities[*].(links|linked_from)[*].(to|from)` with
/// more than `floor` entries, as `(entity, key, group)`.
fn longest_group(out: &Value, floor: usize) -> Option<(usize, &'static str, usize)> {
    let mut best: Option<(usize, (usize, &'static str, usize))> = None;
    for (e, entity) in out["entities"].as_array()?.iter().enumerate() {
        for (key, list) in [("links", "to"), ("linked_from", "from")] {
            for (g, group) in entity[key].as_array().into_iter().flatten().enumerate() {
                let n = group[list].as_array().map_or(0, Vec::len);
                // Ties go to the later record: the first named is cut last.
                if n > floor && best.is_none_or(|(len, _)| n >= len) {
                    best = Some((n, (e, key, g)));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// Pop one target off the longest link list that has more than `floor`.
fn cut_target(out: &mut Value, cut: &mut Cut, floor: usize) -> bool {
    let Some((e, key, g)) = longest_group(out, floor) else {
        return false;
    };
    let list = if key == "links" { "to" } else { "from" };
    let group = out["entities"][e][key][g].as_object_mut().unwrap();
    let targets = group.get_mut(list).and_then(Value::as_array_mut).unwrap();
    targets.pop();
    let emptied = targets.is_empty();
    let more = group.get("more").and_then(Value::as_u64).unwrap_or(0) + 1;
    group.insert("more".into(), json!(more));
    cut.link_targets += 1;
    if emptied {
        // The group stays as a count: the field, and how many it links.
        group.remove(list);
        cut.link_groups += 1;
    }
    true
}

/// Pop one entry off the longest paired group that has more than `floor`,
/// counting it in the record's `groups_more`.
fn cut_group_entry(out: &mut Value, cut: &mut Cut, floor: usize) -> bool {
    let mut best: Option<(usize, usize, String)> = None;
    for (e, entity) in out["entities"].as_array().into_iter().flatten().enumerate() {
        for (key, list) in entity["groups"].as_object().into_iter().flatten() {
            let n = list.as_array().map_or(0, Vec::len);
            if n > floor && best.as_ref().is_none_or(|b| n >= b.0) {
                best = Some((n, e, key.clone()));
            }
        }
    }
    let Some((n, e, key)) = best else {
        return false;
    };
    let entity = out["entities"][e].as_object_mut().unwrap();
    let groups = entity
        .get_mut("groups")
        .and_then(Value::as_object_mut)
        .unwrap();
    if n == 1 {
        groups.remove(&key);
    } else {
        groups
            .get_mut(&key)
            .and_then(Value::as_array_mut)
            .unwrap()
            .pop();
    }
    if groups.is_empty() {
        entity.remove("groups");
    }
    let more = entity.entry("groups_more").or_insert_with(|| json!({}));
    more[&key] = json!(more[&key].as_u64().unwrap_or(0) + 1);
    cut.group_entries += 1;
    true
}

/// Cut the longest text value (a field's, or a description) short.
fn cut_text(out: &mut Value, cut: &mut Cut) -> bool {
    let mut longest: Option<(usize, usize, String, usize)> = None;
    for (e, entity) in out["entities"].as_array().into_iter().flatten().enumerate() {
        for (k, v) in entity["fields"].as_object().into_iter().flatten() {
            let values: Vec<&Value> = v
                .as_array()
                .map(|a| a.iter().collect())
                .unwrap_or_else(|| vec![v]);
            for (i, x) in values.into_iter().enumerate() {
                let n = x.as_str().map_or(0, |t| t.chars().count());
                if n > SHORT_CHARS + 24 && longest.as_ref().is_none_or(|l| n > l.0) {
                    longest = Some((n, e, k.clone(), i));
                }
            }
        }
        let n = entity["description"]
            .as_str()
            .map_or(0, |t| t.chars().count());
        if n > SHORT_CHARS + 24 && longest.as_ref().is_none_or(|l| n > l.0) {
            longest = Some((n, e, String::new(), 0));
        }
    }
    let Some((_, e, k, i)) = longest else {
        return false;
    };
    let entity = &mut out["entities"][e];
    let slot = if k.is_empty() {
        &mut entity["description"]
    } else if entity["fields"][&k].is_array() {
        &mut entity["fields"][&k][i]
    } else {
        &mut entity["fields"][&k]
    };
    let text = slot.as_str().unwrap_or_default().to_string();
    *slot = json!(format!(
        "{}… (cut)",
        text.chars().take(SHORT_CHARS).collect::<String>()
    ));
    cut.text += 1;
    true
}

/// One step of the budget cut, in the order the module docs give. `false` =
/// nothing left to cut.
fn cut_once(out: &mut Value, cut: &mut Cut) -> bool {
    // Records one link away.
    if let Some(nearby) = out.get_mut("nearby").and_then(Value::as_array_mut) {
        if nearby.pop().is_some() {
            cut.nearby += 1;
            if nearby.is_empty() {
                out.as_object_mut().unwrap().remove("nearby");
            }
            return true;
        }
    }
    // The oldest dated entries, down to three.
    let timeline_len = out["timeline"].as_array().map_or(0, Vec::len);
    if timeline_len > 3 {
        out["timeline"].as_array_mut().unwrap().remove(0);
        cut.timeline += 1;
        return true;
    }
    // Candidates of unresolved names, beyond two each.
    for u in out
        .get_mut("unresolved")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let o = u.as_object_mut().unwrap();
        if o.get("candidates")
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
            > 2
        {
            o.get_mut("candidates")
                .and_then(Value::as_array_mut)
                .unwrap()
                .pop();
            let more = o.get("more").and_then(Value::as_u64).unwrap_or(0) + 1;
            o.insert("more".into(), json!(more));
            cut.candidates += 1;
            return true;
        }
    }
    // Link targets beyond two per group, entries of a paired group beyond
    // two, then long text.
    if cut_target(out, cut, 2) || cut_group_entry(out, cut, 2) || cut_text(out, cut) {
        return true;
    }
    // The rest of the timeline.
    if timeline_len > 0 {
        out["timeline"].as_array_mut().unwrap().remove(0);
        cut.timeline += 1;
        if timeline_len == 1 {
            out.as_object_mut().unwrap().remove("timeline");
        }
        return true;
    }
    // Fields, from the record with the most (the last by alias first).
    let most = out["entities"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(e, x)| (x["fields"].as_object().map_or(0, Map::len), e))
        .max_by_key(|(n, e)| (*n, std::cmp::Reverse(*e)));
    if let Some((n, e)) = most.filter(|(n, _)| *n > 0) {
        let entity = out["entities"][e].as_object_mut().unwrap();
        let fields = entity
            .get_mut("fields")
            .and_then(Value::as_object_mut)
            .unwrap();
        let last = fields.keys().next_back().cloned().unwrap();
        fields.remove(&last);
        cut.fields += 1;
        let dropped = entity
            .get("fields_omitted")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            + 1;
        entity.insert("fields_omitted".into(), json!(dropped));
        if n == 1 {
            entity.remove("fields");
        }
        return true;
    }
    // The remaining link targets (a group is left as a count), then the
    // remaining entries of paired groups.
    if cut_target(out, cut, 0) || cut_group_entry(out, cut, 0) {
        return true;
    }
    // Whole records, last first; the first is never dropped.
    let entities = out["entities"].as_array_mut().unwrap();
    if entities.len() > 1 {
        entities.pop();
        cut.entities += 1;
        return true;
    }
    false
}

/// The `scene` tool.
pub fn scene(s: &Session, req: &SceneRequest) -> Result<Value, String> {
    let asked = req.about.to_vec();
    if asked.is_empty() {
        return Err("scene: \"about\" is empty: give record ids or names".into());
    }
    let hops = req.hops.unwrap_or(1);
    if !(1..=2).contains(&hops) {
        return Err("scene: \"hops\" is 1 (the records and their links) or 2 (also the linked records' links)".into());
    }
    let budget = req
        .budget
        .map(|b| b as usize)
        .unwrap_or(DEFAULT_BUDGET)
        .clamp(MIN_BUDGET, MAX_BUDGET);
    let mut truncated: Map<String, Value> = Map::new();
    let mut unresolved: Vec<Value> = Vec::new();
    let mut subjects: Vec<Subject> = Vec::new();
    let mut not_packed: Vec<String> = Vec::new();
    for about in &asked {
        match subject_of(s, about)? {
            Err(why) => unresolved.push(why),
            Ok((id, found_by)) => {
                if subjects.iter().any(|x| x.id == id) {
                    continue;
                }
                if subjects.len() == MAX_ENTITIES {
                    not_packed.push(about.clone());
                    continue;
                }
                subjects.push(Subject {
                    id,
                    model: usize::MAX,
                    tiles: Vec::new(),
                    found_by,
                });
            }
        }
    }
    if !not_packed.is_empty() {
        truncated.insert("about_not_packed".into(), json!(not_packed));
    }
    let subject_ids: Vec<String> = subjects.iter().map(|x| x.id.clone()).collect();
    // The records' models and tiles, in one read each.
    let own = s.entries(&subject_ids)?;
    let mut own_tiles = s
        .reader
        .resource_tiles_many(&subject_ids)
        .map_err(|e| e.to_string())?;
    for x in &mut subjects {
        // `subject_of` took only records of a model the server has and may read.
        x.model = own
            .get(&x.id)
            .and_then(|e| e.model)
            .ok_or_else(|| format!("scene: record '{}' is no longer readable", x.id))?;
        x.tiles = own_tiles.remove(&x.id).unwrap_or_default();
    }
    let subject_set: HashSet<String> = subject_ids.iter().cloned().collect();

    // Links out (from the tiles) and in (the reverse edge store).
    let out_links: Vec<Vec<(usize, Vec<String>)>> = subjects
        .iter()
        .map(|x| outgoing(s, &s.models[x.model], &x.tiles))
        .collect();
    let incoming = s
        .reader
        .links_to(&subject_ids, INCOMING_CAP)
        .map_err(|e| e.to_string())?;
    if !incoming.complete {
        truncated.insert("links_in_read_up_to".into(), json!(INCOMING_CAP));
    }
    let in_groups = incoming_groups(s, &incoming.links);

    // Everyone one link away, in order of appearance, and whom they touch.
    let mut neighbours: Vec<String> = Vec::new();
    // Per neighbour: (packed record, the field that links them, whether the
    // packed record holds the link).
    let mut touches: HashMap<String, Vec<(usize, String, bool)>> = HashMap::new();
    for (i, x) in subjects.iter().enumerate() {
        let outs = out_links[i].iter().flat_map(|(f, ids)| {
            ids.iter()
                .map(|id| (id, s.models[x.model].fields[*f].reference.clone(), true))
        });
        let ins = in_groups.get(&x.id).into_iter().flatten().flat_map(|g| {
            g.2.iter()
                .map(|id| (id, s.models[g.0].fields[g.1].reference.clone(), false))
        });
        for (id, field, outward) in outs.chain(ins) {
            if subject_set.contains(id) {
                continue;
            }
            if !neighbours.contains(id) {
                neighbours.push(id.clone());
            }
            let t = touches.entry(id.clone()).or_default();
            if !t
                .iter()
                .any(|have| have.0 == i && have.1 == field && have.2 == outward)
            {
                t.push((i, field, outward));
            }
        }
    }
    let mut all_ids = subject_ids.clone();
    all_ids.extend(neighbours.iter().cloned());
    let mut entries = s.entries(&all_ids)?;
    // A neighbour that cannot be named is not walked any further.
    neighbours.retain(|id| entries.get(id).is_some_and(|e| e.model.is_some()));

    // Dated values: the records' own, then their neighbours'.
    let mut facts: Vec<Fact> = Vec::new();
    let mut undated: Vec<Value> = Vec::new();
    for x in &subjects {
        facts_of(
            s,
            &x.id,
            x.model,
            &x.tiles,
            &[],
            &mut facts,
            &mut undated,
            &entries,
        );
    }
    let dated_model = |m: usize| {
        s.models[m]
            .fields
            .iter()
            .any(|f| matches!(f.datatype.as_str(), "date" | "edtf") && s.denied(f).is_none())
    };
    // One read for the tiles of every neighbour that will be looked at: those
    // with dated fields (up to the cap), and those `nearby` expands.
    // Which linked records' dates belong on the timeline: those of models
    // whose records are happenings, when the models say which are; every
    // dated one when none does (no ontology classes: it cannot be told).
    let events_known =
        (0..s.models.len()).any(|m| s.denied_model(m).is_none() && is_happening(s, m));
    let mut wanted: Vec<String> = Vec::new();
    let mut unread = 0usize;
    let mut not_events = 0usize;
    for id in &neighbours {
        let m = entries[id].model.unwrap();
        if dated_model(m) {
            if events_known && !is_happening(s, m) {
                not_events += 1;
            } else if wanted.len() == MAX_DATED_READS {
                unread += 1;
            } else {
                wanted.push(id.clone());
            }
        }
    }
    let dated_reads: HashSet<String> = wanted.iter().cloned().collect();
    if hops == 2 {
        wanted.extend(
            neighbours
                .iter()
                .take(MAX_NEARBY)
                .filter(|id| !dated_reads.contains(*id))
                .cloned(),
        );
    }
    let mut neighbour_tiles: HashMap<String, Vec<StaticTile>> = s
        .reader
        .resource_tiles_many(&wanted)
        .map_err(|e| e.to_string())?;
    let no_tiles: Vec<StaticTile> = Vec::new();
    for id in neighbours.iter().filter(|id| dated_reads.contains(*id)) {
        let m = entries[id].model.unwrap();
        let tiles = neighbour_tiles.get(id).unwrap_or(&no_tiles);
        // How this record is tied to the packed ones, the link read left to right.
        let with: Vec<String> = touches[id]
            .iter()
            .map(|(i, field, outward)| {
                let subject = name_or_id(&subjects[*i].id, &entries);
                if *outward {
                    format!("{subject} —{field}→ this")
                } else {
                    format!("this —{field}→ {subject}")
                }
            })
            .collect();
        facts_of(s, id, m, tiles, &with, &mut facts, &mut undated, &entries);
    }
    if unread > 0 {
        truncated.insert("dated_records_not_read".into(), json!(unread));
    }
    let windowed = req.before.is_some() || req.after.is_some() || req.within.is_some();
    let mut outside = 0usize;
    // Left out, but reaching across the boundary: named, so that "nothing
    // before D" is not read where something began before D and ran on.
    let mut straddling: Vec<Value> = Vec::new();
    if windowed {
        let mut kept = Vec::new();
        for f in facts {
            match window_of(s, req, &f)? {
                (Some(false), reaches) => {
                    outside += 1;
                    if reaches {
                        straddling.push(
                            json!({"date": f.raw, "what": name_or_id(&f.id, &entries), "id": f.id}),
                        );
                    }
                }
                _ => kept.push(f),
            }
        }
        facts = kept;
    }
    facts.sort_by(|a, b| {
        let key = |f: &Fact| {
            (
                f.lower.or(f.upper).unwrap_or(i64::MIN),
                f.upper.or(f.lower).unwrap_or(i64::MAX),
            )
        };
        key(a)
            .cmp(&key(b))
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.field.cmp(&b.field))
    });

    // The records.
    let langs: Vec<&str> = s.languages.iter().map(String::as_str).collect();
    let mut clipped = 0usize;
    let mut entities: Vec<Value> = Vec::new();
    let no_skip = HashSet::new();
    for (i, x) in subjects.iter().enumerate() {
        let model = &s.models[x.model];
        // Entries of a paired group stay whole (one object per tile); every
        // other tile is flattened into per-field lists as before.
        let paired = paired_groups(s, model, &x.tiles);
        let (grouped, rest): (Vec<StaticTile>, Vec<StaticTile>) = x
            .tiles
            .iter()
            .cloned()
            .partition(|t| paired.iter().any(|(ng, _)| *ng == t.nodegroup_id));
        let mut groups: Map<String, Value> = Map::new();
        let mut groups_more: Map<String, Value> = Map::new();
        for (ng, key) in &paired {
            let mut list: Vec<Value> = Vec::new();
            let of_group: Vec<&StaticTile> =
                grouped.iter().filter(|t| t.nodegroup_id == *ng).collect();
            for t in of_group.iter().take(MAX_TARGETS) {
                let one = std::slice::from_ref(*t);
                let mut tree = ros_madair_duck::hydrate_tiles_with_labels(
                    one.to_vec(),
                    &x.id,
                    &model.graph,
                    s.labels()?,
                    &langs,
                )
                .map_err(|e| format!("hydrate: {e}"))?;
                crate::tools::drop_nulls(&mut tree);
                let mut values: Vec<(String, Vec<Value>)> = Vec::new();
                flatten(&tree, model, &mut values, &mut clipped);
                let mut entry: Map<String, Value> = values
                    .into_iter()
                    .map(|(k, mut v)| {
                        (
                            k,
                            if v.len() == 1 {
                                v.remove(0)
                            } else {
                                Value::Array(v)
                            },
                        )
                    })
                    .collect();
                for (f, ids) in outgoing(s, model, one) {
                    let field = &model.fields[f];
                    let mut targets: Vec<Value> = ids
                        .iter()
                        .map(|id| shown_target(s, &entries, id, &x.id, &field.node_id, id))
                        .collect();
                    entry.insert(
                        field.reference.clone(),
                        if targets.len() == 1 {
                            targets.remove(0)
                        } else {
                            Value::Array(targets)
                        },
                    );
                }
                if !entry.is_empty() {
                    list.push(Value::Object(entry));
                }
            }
            if of_group.len() > MAX_TARGETS {
                groups_more.insert(key.clone(), json!(of_group.len() - MAX_TARGETS));
            }
            if !list.is_empty() {
                groups.insert(key.clone(), Value::Array(list));
            }
        }
        // Read from the tiles before the tree builder takes them.
        let shown_links = if paired.is_empty() {
            out_links[i].clone()
        } else {
            outgoing(s, model, &rest)
        };
        let mut tree = ros_madair_duck::hydrate_tiles_with_labels(
            rest,
            &x.id,
            &model.graph,
            s.labels()?,
            &langs,
        )
        .map_err(|e| format!("hydrate: {e}"))?;
        crate::tools::drop_nulls(&mut tree);
        let mut fields: Vec<(String, Vec<Value>)> = Vec::new();
        flatten(&tree, model, &mut fields, &mut clipped);
        let entry = &entries[&x.id];
        let mut o = Map::new();
        o.insert("id".into(), json!(x.id));
        if let Some(n) = &entry.name {
            o.insert("name".into(), json!(n));
        }
        o.insert("model".into(), json!(model.name));
        if let Some(by) = &x.found_by {
            o.insert("found_by".into(), by.clone());
        }
        let visible: HashSet<String> = x.tiles.iter().filter_map(|t| t.tileid.clone()).collect();
        if let Some(r) = s.remembered_json(&x.id, model, &visible, req.history) {
            o.insert("remembered".into(), r);
        }
        if let Some(d) = &entry.description {
            let (text, cut) = clip(d, VALUE_CHARS);
            clipped += cut as usize;
            o.insert("description".into(), json!(text));
        }
        // A TEXT field that only repeats the display name says nothing new (a
        // term that happens to be the record's name does: it stays).
        fields.retain(|(alias, v)| {
            let text = model.fields.iter().any(|f| {
                f.alias == *alias && ros_madair_handlers::text::is_text_datatype(&f.datatype)
            });
            !(text
                && v.len() == 1
                && v[0]
                    .as_str()
                    .is_some_and(|t| Some(t) == entry.name.as_deref()))
        });
        if !fields.is_empty() {
            let map: Map<String, Value> = fields
                .into_iter()
                .map(|(k, mut v)| {
                    (
                        k,
                        if v.len() == 1 {
                            v.remove(0)
                        } else {
                            Value::Array(v)
                        },
                    )
                })
                .collect();
            o.insert("fields".into(), Value::Object(map));
        }
        if !groups.is_empty() {
            o.insert("groups".into(), Value::Object(groups));
        }
        if !groups_more.is_empty() {
            o.insert("groups_more".into(), Value::Object(groups_more));
        }
        let none = Vec::new();
        // The links of a paired group are in its entries, beside what they go with.
        let (links, linked_from) = links_json(
            s,
            &x.id,
            x.model,
            &shown_links,
            in_groups.get(&x.id).unwrap_or(&none),
            &entries,
            false,
            &no_skip,
        );
        if !links.is_empty() {
            o.insert("links".into(), Value::Array(links));
        }
        if !linked_from.is_empty() {
            o.insert("linked_from".into(), Value::Array(linked_from));
        }
        entities.push(Value::Object(o));
    }

    // One more hop: each neighbour with its own links.
    let mut nearby: Vec<Value> = Vec::new();
    if hops == 2 && !neighbours.is_empty() {
        let shown: Vec<String> = neighbours.iter().take(MAX_NEARBY).cloned().collect();
        if neighbours.len() > shown.len() {
            truncated.insert(
                "nearby_not_listed".into(),
                json!(neighbours.len() - shown.len()),
            );
        }
        let theirs = s
            .reader
            .links_to(&shown, INCOMING_CAP)
            .map_err(|e| e.to_string())?;
        if !theirs.complete {
            truncated.insert("nearby_links_in_read_up_to".into(), json!(INCOMING_CAP));
        }
        let their_groups = incoming_groups(s, &theirs.links);
        let mut their_out: Vec<Vec<(usize, Vec<String>)>> = Vec::new();
        let mut second: Vec<String> = Vec::new();
        for id in &shown {
            let m = entries[id].model.unwrap();
            let tiles = neighbour_tiles.remove(id).unwrap_or_default();
            let outs = outgoing(s, &s.models[m], &tiles);
            second.extend(outs.iter().flat_map(|(_, ids)| ids.iter().cloned()));
            second.extend(
                their_groups
                    .get(id)
                    .into_iter()
                    .flatten()
                    .flat_map(|g| g.2.iter().cloned()),
            );
            their_out.push(outs);
        }
        second.retain(|id| !entries.contains_key(id));
        entries.extend(s.entries(&second)?);
        for (id, outs) in shown.iter().zip(&their_out) {
            let entry = &entries[id];
            let m = entry.model.unwrap();
            let mut o = Map::new();
            o.insert("id".into(), json!(id));
            if let Some(n) = &entry.name {
                o.insert("name".into(), json!(n));
            }
            o.insert("model".into(), json!(s.models[m].name));
            let mut near: Vec<String> = touches[id]
                .iter()
                .map(|t| name_or_id(&subjects[t.0].id, &entries))
                .collect();
            near.dedup();
            o.insert("near".into(), json!(near));
            let none = Vec::new();
            // Links back to the packed records are already theirs.
            let (links, linked_from) = links_json(
                s,
                id,
                m,
                outs,
                their_groups.get(id).unwrap_or(&none),
                &entries,
                true,
                &subject_set,
            );
            if !links.is_empty() {
                o.insert("links".into(), Value::Array(links));
            }
            if !linked_from.is_empty() {
                o.insert("linked_from".into(), Value::Array(linked_from));
            }
            nearby.push(Value::Object(o));
        }
    }

    let timeline: Vec<Value> = facts
        .iter()
        .map(|f| {
            let mut o = Map::new();
            o.insert("date".into(), json!(f.raw));
            o.insert("what".into(), json!(name_or_id(&f.id, &entries)));
            o.insert("model".into(), json!(s.models[f.model].name));
            o.insert("field".into(), json!(f.field));
            if !f.with.is_empty() {
                o.insert("id".into(), json!(f.id));
                o.insert("link".into(), json!(f.with));
            }
            if !f.qualified.is_empty() {
                o.insert("qualified".into(), json!(f.qualified));
            }
            if let Some(layer) = s.date_layer(&f.id, &f.node_id, &f.raw) {
                o.insert("remembered".into(), json!(true));
                s.layer_into(&mut o, layer);
            } else if s.mark_of(&f.id).is_some_and(|(kind, _)| kind == "record") {
                s.mark_into(&mut o, &f.id);
            }
            Value::Object(o)
        })
        .collect();

    let mut out = Map::new();
    out.insert("entities".into(), Value::Array(entities));
    if !unresolved.is_empty() {
        out.insert("unresolved".into(), Value::Array(unresolved));
    }
    if !timeline.is_empty() {
        out.insert("timeline".into(), Value::Array(timeline));
    }
    if windowed {
        let mut w = Map::new();
        for (key, v) in [
            ("before", &req.before),
            ("after", &req.after),
            ("in", &req.within),
        ] {
            if let Some(v) = v {
                w.insert(key.into(), json!(v.raw()));
            }
        }
        w.insert("outside".into(), json!(outside));
        if !straddling.is_empty() {
            let more = straddling.len().saturating_sub(STRADDLING_SHOWN);
            straddling.truncate(STRADDLING_SHOWN);
            w.insert("straddling".into(), Value::Array(straddling.clone()));
            if more > 0 {
                w.insert("straddling_more".into(), json!(more));
            }
        }
        out.insert("window".into(), Value::Object(w));
    }
    if !undated.is_empty() {
        out.insert("undated".into(), Value::Array(undated));
    }
    if not_events > 0 {
        // Not a cut: the timeline's scope. Said so that it is not a surprise.
        out.insert("timeline_skipped_non_events".into(), json!(not_events));
    }
    if !nearby.is_empty() {
        out.insert("nearby".into(), Value::Array(nearby));
    }
    let mut out = Value::Object(out);

    // Cut to the budget, counting what goes. Each round measures the answer as
    // it would be sent (bookkeeping included), so the limit is exact.
    let finish = |body: &Value, cut: &Cut, fits: bool| -> Value {
        let mut out = body.clone();
        let mut truncated = truncated.clone();
        for (key, n) in [
            ("nearby", cut.nearby),
            ("timeline_oldest", cut.timeline),
            ("candidates", cut.candidates),
            ("link_targets", cut.link_targets),
            ("text_cut", cut.text),
            ("fields", cut.fields),
            ("group_entries", cut.group_entries),
            ("entities", cut.entities),
            ("text_clipped", clipped),
        ] {
            if n > 0 {
                truncated.insert(key.into(), json!(n));
            }
        }
        // Lists shortened before any budget cut carry their own "more".
        let preset_more: u64 = out["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|e| ["links", "linked_from"].into_iter().flat_map(|k| e[k].as_array().into_iter().flatten()))
            .filter_map(|g| g["more"].as_u64())
            .sum::<u64>()
            // Paired groups capped before any budget cut (a budget cut is
            // counted in `truncated.group_entries` as well).
            + out["entities"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|e| e["groups_more"].as_object().into_iter().flatten())
                .filter_map(|(_, n)| n.as_u64())
                .sum::<u64>();
        let unreadable = out["entities"]
            .to_string()
            .matches("\"unreadable\":true")
            .count();
        // A value that could not be placed in the timeline is not "left out",
        // but an answer that holds one is not the whole ordered story either.
        let undated = out["undated"].as_array().map_or(0, Vec::len);
        let complete =
            truncated.is_empty() && preset_more == 0 && unreadable == 0 && undated == 0 && fits;
        let o = out.as_object_mut().unwrap();
        if !truncated.is_empty() {
            o.insert("truncated".into(), Value::Object(truncated));
        }
        if unreadable > 0 {
            // Why the answer is not complete when nothing was cut.
            o.insert("unreadable_links".into(), json!(unreadable));
        }
        if undated > 0 {
            o.insert("undated_count".into(), json!(undated));
        }
        o.insert("complete".into(), json!(complete));
        let mut b = json!({"limit": budget, "used": budget});
        if !fits {
            b["exceeded"] = json!("still over the budget with everything cut that can be");
        }
        o.insert("budget".into(), b);
        let used = chars(&out);
        out["budget"]["used"] = json!(used);
        out
    };
    let mut cut = Cut::default();
    let mut answer = finish(&out, &cut, true);
    while answer["budget"]["used"].as_u64().unwrap_or(0) as usize > budget {
        if !cut_once(&mut out, &mut cut) {
            answer = finish(&out, &cut, false);
            break;
        }
        answer = finish(&out, &cut, true);
    }
    answer["source"] = s.source(false);
    Ok(answer)
}
