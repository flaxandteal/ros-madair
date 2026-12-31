// SPDX-License-Identifier: AGPL-3.0-or-later
//! `extend`: add ONE node (a field, or a field group) to a model, in the
//! caller's memory layer. See `docs/design/extend-node.md`.
//!
//! The order of preference is: a field the model has; then a published branch
//! (`graft`, [`crate::branch`]), which is reusable and can be grafted into
//! more than one model; then `extend`, for a single node that fits neither.
//!
//! # What is needed
//!
//! A memory directory and the ontology (`--ontology`). No branch library is
//! needed. As with `graft`, it is offered only when the base's own models
//! agree with the ontology ([`crate::branch::check_base`]).
//!
//! # What is checked
//!
//! The caller states the new node's ontology class and the ontology property
//! that runs to it from its parent. The parent is the model's root or a field
//! group (a `semantic` node), and must have a class. The edge is checked by
//! [`Ontology::check`], the rule a graft is checked by, and then again by
//! alizarin's `GraphMutation::AddNode` under `strict_ontology`, which makes
//! the node. [`plan`] is the one place an extension is decided, for the tool
//! and for replay alike.
//!
//! Where the caller names no parent (`"at"`), every node of the model the
//! edge is valid under is collected ([`valid_parents`]): one is used, none
//! and several are refusals, and the root is not preferred over a nested
//! node. A node of a field group the tier withholds is never collected and
//! never named.
//!
//! # Field groups and how many
//!
//! This follows alizarin's `AddNode`. The new node gets a field group of its
//! own (with the node's id) when it is attached to the root, or when it holds
//! several (`"many"`). Otherwise (one value, under a field group) it JOINS the
//! parent's field group: it is one more field of that group's entries.
//!
//! # Ids
//!
//! alizarin derives the node id from the model's graph id and the alias alone
//! (`generate_uuid_v5(("graph", graph id), "node-" + alias)`), and a field
//! group the node owns has the node's id. So replay gives the same ids, and
//! two layers that add a node of one alias to one model give it one id. The
//! tool checks the id alizarin made against that derivation; the journal
//! keeps both ids ([`crate::memory::Extend`]) and replay refuses to attach
//! the memory when what it makes is not those.
//!
//! Because the id follows the alias alone, a lower layer of the stack that
//! added the same alias to the same model with another parent, class,
//! property, type or "many" is a refusal: the two would be one field id with
//! two meanings.

use std::collections::HashSet;
use std::time::Instant;

use alizarin_core::graph::{StaticGraph, StaticNode};
use alizarin_core::graph_mutator::{
    apply_mutations, generate_uuid_v5, AddNodeParams, AliasClash, Cardinality, GraphMutation,
    MutatorOptions, NodeOptions,
};
use ros_madair_resolve::onto::{distinct_matches, readable};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::branch::{
    alias_or_id, classes_of, short, short_type, shorts, Ontology, Targets, NOT_WRITTEN,
    PROPERTIES_NAMED,
};
use crate::memory::{Extend, SchemaChange};
use crate::session::Session;

/// Nodes a refusal or an answer names at most.
const NODES_NAMED: usize = 12;
/// The longest alias taken.
const ALIAS_CHARS: usize = 60;
/// The longest label taken.
const NAME_CHARS: usize = 80;

/// The `extend` tool's arguments.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtendRequest {
    /// The host model, by name, slug or graph id.
    pub into: String,
    /// The alias of the node to attach under. Left out: the one node of the
    /// model the property and class are valid under.
    #[serde(default)]
    pub at: Option<String>,
    /// The field's label.
    pub name: String,
    /// Its alias; made from the name when absent.
    #[serde(default)]
    pub alias: Option<String>,
    /// The ontology class of the new node (a short form is settled).
    pub class: String,
    /// The ontology property from the parent to the new node (likewise).
    pub property: String,
    /// `text`, `number`, `date`, `duration`, `relative-time`, `bool`, `link`,
    /// `term`, `terms` or `group`.
    #[serde(rename = "type")]
    pub kind: String,
    /// `term` / `terms`: the vocabulary (collection) of the head its terms
    /// are taken from, by label or id.
    #[serde(default)]
    pub collection: Option<String>,
    /// `link`: the model, or the models, it points at.
    #[serde(default)]
    pub to: Option<Value>,
    /// `duration` / `relative-time`: the unit its values are whole numbers
    /// of (`second`, `hour`, `day`, `month` or `year`).
    #[serde(default)]
    pub unit: Option<String>,
    /// `relative-time`: the named moment its values are counted from.
    #[serde(default)]
    pub epoch: Option<String>,
    #[serde(default)]
    pub many: bool,
    /// Why the model needs the field, in a sentence.
    #[serde(default)]
    pub because: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

/// The types `extend` offers, as a refusal lists them.
pub const TYPES: &str =
    "text, number, date, duration (with \"unit\"), relative-time (with \"unit\" and \"epoch\"), bool, link (with \"to\"), term or terms (with \"collection\"), group";

/// The alizarin datatype of a `"type"`; the refusal for one not offered.
fn datatype_of(kind: &str) -> Result<&'static str, String> {
    Ok(match kind.trim().to_lowercase().as_str() {
        "text" | "string" => "string",
        "number" => "number",
        // `edtf` reads everything `date` does (YYYY, YYYY-MM, YYYY-MM-DD)
        // and uncertain or approximate dates beside.
        "date" | "edtf" => "edtf",
        "bool" | "boolean" => "boolean",
        // A length of time, and a position counted from a named moment
        // (alizarin's datetime extension): whole ticks of the field's unit.
        "duration" => "duration",
        "relative-time" | "relative_time" => "relative-time",
        "link" => "resource-instance",
        "group" => "semantic",
        // One term of a vocabulary the head has, or several (one value that
        // is a list). The vocabulary is named with "collection"; `extend`
        // makes none and adds no term to one.
        "term" | "concept" => "concept",
        "terms" | "concept-list" => "concept-list",
        other => {
            return Err(format!(
                "\"type\": '{other}' is not a type `extend` adds. Types: {TYPES}"
            ))
        }
    })
}

/// An alias from a label: lower case, every run of other characters one `_`.
pub fn alias_from(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// The full IRI a class or property was given as: itself when the ontology
/// has it, else the one term a short form (`E41`, `E41 Appellation`,
/// `crm:E41_Appellation`) names among the ontology's, matched as
/// `crate::fields` matches one.
fn settle<'a>(
    given: &str,
    known: impl IntoIterator<Item = &'a str>,
    what: &str,
    plural: &str,
) -> Result<String, String> {
    let given = given.trim();
    if given.is_empty() {
        return Err(format!(
            "\"{what}\" is required: the ontology {what} of the new field"
        ));
    }
    let found = distinct_matches(given, known);
    match found[..] {
        [one] => Ok(one.to_string()),
        [] => Err(format!("the ontology has no {what} '{given}'")),
        _ => Err(format!(
            "'{given}' names {} different {plural} of the ontology ({}): give the full IRI",
            found.len(),
            found.join(", ")
        )),
    }
}

/// `alias (E53 Place)`, for an answer or a refusal.
fn node_said(node: &StaticNode) -> String {
    let classes: Vec<String> = classes_of(node).iter().map(|c| readable(c)).collect();
    format!(
        "{} ({})",
        alias_or_id(node),
        if classes.is_empty() {
            "no class".to_string()
        } else {
            classes.join(", ")
        }
    )
}

fn nodes_said(nodes: &[&StaticNode]) -> String {
    let shown: Vec<String> = nodes
        .iter()
        .take(NODES_NAMED)
        .map(|n| node_said(n))
        .collect();
    format!(
        "{}{}",
        shown.join(", "),
        if nodes.len() > shown.len() {
            format!(" and {} more", nodes.len() - shown.len())
        } else {
            String::new()
        }
    )
}

/// "Valid from A to B: …", in the words of a field (`Ontology::valid_said`
/// speaks of a branch).
fn valid_said(ontology: &Ontology, domain: &[String], range: &[String]) -> String {
    let valid = ontology.valid_between(domain, range);
    if valid.is_empty() {
        return format!(
            "The ontology has no property that runs from {} to {}",
            shorts(domain),
            shorts(range)
        );
    }
    let shown = &valid[..valid.len().min(PROPERTIES_NAMED)];
    format!(
        "Valid from {} to {}: {}{}",
        shorts(domain),
        shorts(range),
        shown.join(", "),
        if shown.len() < valid.len() {
            format!(" and {} more", valid.len() - shown.len())
        } else {
            String::new()
        }
    )
}

/// Whether `node` is in a field group the tier withholds, or under one.
pub(crate) fn withheld(graph: &StaticGraph, node: &StaticNode, excluded: &HashSet<String>) -> bool {
    let mut group = node.nodegroup_id.clone();
    let mut steps = 0;
    while let Some(g) = group.filter(|g| !g.is_empty()) {
        if excluded.contains(&g) {
            return true;
        }
        steps += 1;
        if steps > graph.nodegroups_slice().len() {
            break;
        }
        group = graph
            .get_nodegroup_by_id(&g)
            .and_then(|n| n.parentnodegroup_id.clone());
    }
    false
}

/// Every node of `graph` a new node of `class` may be attached under by
/// `property`: the root and the field groups (`semantic` nodes) that have a
/// class, are not withheld by the tier (`excluded`), and for which the
/// ontology allows the edge. The root first, then in the graph's node order.
pub fn valid_parents<'a>(
    ontology: &Ontology,
    graph: &'a StaticGraph,
    excluded: &HashSet<String>,
    property: &str,
    class: &str,
) -> Vec<&'a StaticNode> {
    let root = graph.get_root();
    let range = [class.to_string()];
    let ok = |n: &StaticNode| {
        let classes = classes_of(n);
        !classes.is_empty() && ontology.check(&classes, property, &range).is_ok()
    };
    let mut out: Vec<&StaticNode> = Vec::new();
    if ok(root) {
        out.push(root);
    }
    out.extend(graph.nodes_slice().iter().filter(|n| {
        n.nodeid != root.nodeid
            && n.datatype == "semantic"
            && !withheld(graph, n, excluded)
            && ok(n)
    }));
    out
}

/// "In NPC, P1 to E41 Appellation is valid under: …", for a refusal.
fn valid_under_said(
    ontology: &Ontology,
    graph: &StaticGraph,
    model: &str,
    excluded: &HashSet<String>,
    property: &str,
    class: &str,
) -> String {
    let valid = valid_parents(ontology, graph, excluded, property, class);
    if valid.is_empty() {
        format!(
            "In {model}, {} to {} is valid under: no node",
            short(property),
            short(class)
        )
    } else {
        format!(
            "In {model}, {} to {} is valid under: {}",
            short(property),
            short(class),
            nodes_said(&valid)
        )
    }
}

/// One extension, as [`plan`] decides it: an [`Extend`] less its ids, time
/// and reason.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    pub at_node: String,
    pub alias: String,
    pub name: String,
    pub class: String,
    pub property: String,
    pub datatype: String,
    pub many: bool,
    pub to: Vec<String>,
    /// A term field: the id of the collection its terms are taken from.
    pub collection: Option<String>,
    /// A `duration` or `relative-time` field: its node config.
    pub config: Option<Value>,
}

/// The collection a term node's config names (`rdmCollection`).
fn collection_of(node: &StaticNode) -> Option<&str> {
    node.config
        .get("rdmCollection")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
}

fn is_term(datatype: &str) -> bool {
    matches!(datatype, "concept" | "concept-list")
}

fn is_time(datatype: &str) -> bool {
    matches!(datatype, "duration" | "relative-time")
}

/// The config a time field was made with, as [`Definition::config`] holds
/// it: the node's `unit` and `epochDefault`.
fn time_config_of(node: &StaticNode) -> Option<Value> {
    let mut out = serde_json::Map::new();
    for key in ["unit", "epochDefault"] {
        if let Some(v) = node.config.get(key).filter(|v| !v.is_null()) {
            out.insert(key.to_string(), v.clone());
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

impl Definition {
    fn of(x: &Extend) -> Definition {
        Definition {
            at_node: x.at_node.clone(),
            alias: x.alias.clone(),
            name: x.name.clone(),
            class: x.class.clone(),
            property: x.property.clone(),
            datatype: x.datatype.clone(),
            many: x.many,
            to: x.to.clone(),
            collection: x.collection.clone(),
            config: x.config.clone(),
        }
    }
}

/// What [`plan`] decided.
pub enum Planned {
    /// The model graph already carries this node, exactly: nothing to do.
    /// Its node id and field group id.
    Present(String, String),
    /// The extended model graph, and the new node's id and field group id.
    Apply(Box<StaticGraph>, String, String),
}

/// The id alizarin's `AddNode` gives a node of `alias` in graph `graph_id`.
pub fn node_id_for(graph_id: &str, alias: &str) -> String {
    generate_uuid_v5(("graph", Some(graph_id)), &format!("node-{alias}"))
}

/// Decide one extension of `host`: the one statement of what is refused, for
/// the tool and for replay. `exact`: replay, where a node of this alias that
/// IS this extension (a handed graph that already carries it) is accepted.
pub fn plan(
    ontology: Option<&Ontology>,
    targets: &Targets,
    host: &StaticGraph,
    model: &str,
    def: &Definition,
    exact: bool,
) -> Result<Planned, String> {
    let alias = &def.alias;
    let root = host.get_root();
    let Some(parent) = (if def.at_node == root.nodeid {
        Some(root)
    } else {
        host.nodes_slice().iter().find(|n| n.nodeid == def.at_node)
    }) else {
        return Err(format!(
            "model {model} has no node {} to add '{alias}' under",
            def.at_node
        ));
    };
    let is_root = parent.nodeid == root.nodeid;
    let at_said = alias_or_id(parent).to_string();
    if !is_root && parent.datatype != "semantic" {
        return Err(format!("'{at_said}' of model {model} holds a value ({}); a field is added to the model itself or to a field group", parent.datatype));
    }
    let node_id = node_id_for(&host.graphid, alias);
    // What a field group of the node's own would be, by alizarin's rule.
    let own_group = def.many || parent.is_root();
    let group_id = if own_group {
        Some(node_id.clone())
    } else {
        parent.nodegroup_id.clone()
    };
    if let Some(have) = host
        .nodes_slice()
        .iter()
        .find(|n| n.alias.as_deref() == Some(alias.as_str()))
    {
        let into: Vec<(&str, Option<&str>)> = host
            .edges_slice()
            .iter()
            .filter(|e| e.rangenode_id == have.nodeid)
            .map(|e| (e.domainnode_id.as_str(), e.ontologyproperty.as_deref()))
            .collect();
        let same = have.nodeid == node_id
            && have.datatype == def.datatype
            && classes_of(have) == [def.class.clone()]
            && (!is_term(&def.datatype) || collection_of(have) == def.collection.as_deref())
            && (!is_time(&def.datatype) || time_config_of(have) == def.config)
            && have.nodegroup_id == group_id
            && into == [(parent.nodeid.as_str(), Some(def.property.as_str()))]
            && (!own_group
                || host.get_nodegroup_by_id(&node_id).is_some_and(|g| {
                    g.cardinality.as_deref() == Some(if def.many { "n" } else { "1" })
                }));
        if exact && same {
            return Ok(Planned::Present(node_id, group_id.unwrap_or_default()));
        }
        return Err(format!(
            "model {model} already has a node '{alias}'{}. A field is added under its own name and nothing is renamed: choose another \"alias\"",
            if same { ", and it is this same field (set it with `remember`)" } else { "" }
        ));
    }
    if host.nodes_slice().iter().any(|n| n.nodeid == node_id)
        || host.get_nodegroup_by_id(&node_id).is_some()
    {
        return Err(format!("model {model} already has a node or field group with the id a field '{alias}' is given ({node_id}), under another name"));
    }
    let parent_classes = classes_of(parent);
    // A replay is not checked against the ontology (see [`Targets`]): it is given none.
    let checked = ontology.filter(|_| targets.strict());
    if let Some(ontology) = checked {
        if parent_classes.is_empty() {
            return Err(format!(
                "'{at_said}' of model {model} has no ontology class, so no property from it to '{alias}' can be checked against the ontology, and nothing unchecked is added"
            ));
        }
        if let Err(why) = ontology.check(
            &parent_classes,
            &def.property,
            std::slice::from_ref(&def.class),
        ) {
            let declared = if ontology.declared(&def.property).is_some() {
                format!("{}; here", ontology.declared_said(&def.property))
            } else {
                "Here".to_string()
            };
            return Err(format!(
                "{why}. {declared} it would run from '{at_said}' of {model} ({}) to the new field '{alias}' ({}). {}",
                shorts(&parent_classes),
                short(&def.class),
                valid_said(ontology, &parent_classes, std::slice::from_ref(&def.class))
            ));
        }
    }
    // alizarin finds the parent by its alias.
    let parent_alias = if is_root {
        None
    } else {
        match parent.alias.as_deref().filter(|a| !a.is_empty()) {
            Some(a) if host.find_node_by_alias(a).is_some_and(|n| n.nodeid == parent.nodeid) => Some(a.to_string()),
            _ => return Err(format!("node {} of model {model} has no alias of its own, and a field is added under a node by its alias", parent.nodeid)),
        }
    };
    let config = match def.datatype.as_str() {
        "resource-instance" | "resource-instance-list" => Some(
            json!({"graphs": def.to.iter().map(|g| json!({"graphid": g})).collect::<Vec<_>>()}),
        ),
        "concept" | "concept-list" => {
            let Some(collection) = def.collection.as_deref() else {
                return Err(format!(
                    "the term field '{alias}' of model {model} names no collection to take its terms from"
                ));
            };
            Some(json!({"rdmCollection": collection}))
        }
        "duration" | "relative-time" => {
            let Some(config) = def.config.clone() else {
                return Err(format!(
                    "the {} field '{alias}' of model {model} names no unit",
                    def.datatype
                ));
            };
            Some(config)
        }
        _ => None,
    };
    let before = host.nodes_slice().len();
    let mutation = GraphMutation::AddNode(AddNodeParams {
        parent_alias,
        alias: alias.clone(),
        name: def.name.clone(),
        cardinality: if def.many {
            Cardinality::N
        } else {
            Cardinality::One
        },
        datatype: def.datatype.clone(),
        ontology_class: Some(vec![def.class.clone()]),
        parent_property: def.property.clone(),
        description: None,
        config,
        options: NodeOptions {
            hascustomalias: Some(true),
            ..Default::default()
        },
    });
    let (target_graphs, target_concepts) = targets.given();
    let options = MutatorOptions {
        autocreate_card: false,
        autocreate_widget: false,
        ontology_validator: checked.map(Ontology::validator),
        strict_ontology: checked.is_some(),
        alias_clash: AliasClash::Refuse,
        skip_publication: true,
        target_graphs,
        target_concepts,
        ..Default::default()
    };
    let mut extended = apply_mutations(host, vec![mutation], options)
        .map_err(|e| format!("alizarin refused to add '{alias}' to {model}: {e}"))?;
    extended.build_indices();
    let added = &extended.nodes_slice()[before..];
    let [made] = added else {
        return Err(format!(
            "alizarin added {} nodes for the one field '{alias}': not added",
            added.len()
        ));
    };
    // The ids are a function of the graph id and the alias: checked, not assumed.
    if made.nodeid != node_id || made.nodegroup_id != group_id {
        return Err(format!(
            "alizarin gave '{alias}' the node id {} in field group {} where this server computed {node_id} in {}: not added (facts are filed under these ids, so they must be the ones a replay gives)",
            made.nodeid,
            made.nodegroup_id.as_deref().unwrap_or("none"),
            group_id.as_deref().unwrap_or("none")
        ));
    }
    let group = made.nodegroup_id.clone().unwrap_or_default();
    Ok(Planned::Apply(Box::new(extended), node_id, group))
}

/// What differs between two definitions of one alias, in words; empty when
/// they are the same field.
fn differences(graph: &StaticGraph, mine: &Definition, theirs: &Extend) -> Vec<String> {
    let said = |id: &str| {
        graph
            .nodes_slice()
            .iter()
            .find(|n| n.nodeid == id)
            .map(alias_or_id)
            .unwrap_or(id)
            .to_string()
    };
    let mut out = Vec::new();
    if mine.at_node != theirs.at_node {
        out.push(format!(
            "under '{}' (here: '{}')",
            theirs
                .at_alias
                .clone()
                .unwrap_or_else(|| said(&theirs.at_node)),
            said(&mine.at_node)
        ));
    }
    if mine.class != theirs.class {
        out.push(format!(
            "of class {} (here: {})",
            short(&theirs.class),
            short(&mine.class)
        ));
    }
    if mine.property != theirs.property {
        out.push(format!(
            "by {} (here: {})",
            short(&theirs.property),
            short(&mine.property)
        ));
    }
    if mine.datatype != theirs.datatype {
        out.push(format!(
            "of type {} (here: {})",
            type_said(&theirs.datatype),
            type_said(&mine.datatype)
        ));
    }
    if mine.many != theirs.many {
        out.push(format!(
            "holding {} (here: {})",
            if theirs.many { "several" } else { "one" },
            if mine.many { "several" } else { "one" }
        ));
    }
    if mine.config != theirs.config {
        let said = |c: &Option<Value>| {
            c.as_ref()
                .map(Value::to_string)
                .unwrap_or_else(|| "none".into())
        };
        out.push(format!(
            "counted as {} (here: {})",
            said(&theirs.config),
            said(&mine.config)
        ));
    }
    if mine.collection != theirs.collection {
        out.push(format!(
            "with terms from collection {} (here: {})",
            theirs.collection.as_deref().unwrap_or("none"),
            mine.collection.as_deref().unwrap_or("none")
        ));
    }
    out
}

fn type_said(datatype: &str) -> &str {
    match datatype {
        "semantic" => "group",
        other => short_type(other),
    }
}

impl Session {
    /// One extension of the journal, the `n`th: the model it is into, and
    /// the extended graph (`None` when the model already carries the node).
    pub(crate) fn replay_extension(
        &self,
        n: usize,
        x: &Extend,
    ) -> Result<(usize, Option<Box<StaticGraph>>), String> {
        let said = format!(
            "the memory journal's extension {} (field '{}' added to model {}, {})",
            n,
            x.alias,
            self.model_index(&x.graph_id)
                .map(|m| self.models[m].name.clone())
                .unwrap_or_else(|| x.graph_id.clone()),
            crate::memory::iso_utc(x.at)
        );
        let fail = |why: String| {
            format!("{said} cannot be replayed: {why}. The layer's facts under the added field cannot be read without it, so the memory is not attached")
        };
        let Some(m) = self.model_index(&x.graph_id) else {
            return Err(fail(format!(
                "this server was given no model graph {}",
                x.graph_id
            )));
        };
        if let Some(denied) = self.denied_model(m) {
            return Err(fail(denied));
        }
        let model = &self.models[m];
        // Structural: no ontology is needed, and none is consulted.
        let (graph, node, group) = match plan(
            None,
            &Targets::as_made(),
            &model.graph,
            &model.name,
            &Definition::of(x),
            true,
        )
        .map_err(fail)?
        {
            Planned::Present(node, group) => (None, node, group),
            Planned::Apply(graph, node, group) => (Some(graph), node, group),
        };
        if node != x.node_id || group != x.nodegroup_id {
            return Err(fail(format!(
                "it now gives the field the node id {node} in field group {group}, and the journal says {} in {}: the layer's facts are filed under the journalled ids",
                x.node_id, x.nodegroup_id
            )));
        }
        Ok((m, graph))
    }
}

/// The `extend` tool.
pub fn extend(s: &mut Session, req: &ExtendRequest) -> Result<Value, String> {
    let started = Instant::now();
    if s.memory.is_none() {
        return Err("this server has no memory directory (--memory): it is read-only".into());
    }
    let refuse = |why: String| format!("extend: {why}. {NOT_WRITTEN}");
    let (line, graph, m, said) = {
        let s: &Session = s;
        let Some(checked) = &s.ontology else {
            return Err("this server has no ontology (--ontology): no field can be added".into());
        };
        if !checked.base.agrees() {
            return Err(refuse(checked.base.extend_refusal()));
        }
        let ontology: &Ontology = &checked.ontology;
        let because = crate::memory::reason("because", req.because.as_ref())?;
        let readable_models = || -> Vec<&str> {
            s.models
                .iter()
                .enumerate()
                .filter(|(i, _)| s.denied_model(*i).is_none())
                .map(|(_, x)| x.name.as_str())
                .collect()
        };
        let find_model = |said: &str| {
            s.models.iter().position(|x| {
                x.graph_id == said
                    || x.slug.eq_ignore_ascii_case(said)
                    || x.name.eq_ignore_ascii_case(said)
            })
        };
        let into = req.into.trim();
        let Some(m) = find_model(into) else {
            return Err(refuse(format!(
                "no model '{into}'. Models: {}",
                readable_models().join(", ")
            )));
        };
        if let Some(denied) = s.denied_model(m) {
            return Err(format!("{denied}. {NOT_WRITTEN}"));
        }
        let model = &s.models[m];
        let excluded = s.reader.excluded_nodegroups();

        // The field itself: label, alias, type, link targets.
        let name = req.name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() || name.chars().count() > NAME_CHARS {
            return Err(refuse(format!(
                "\"name\" is the field's label, 1 to {NAME_CHARS} characters (\"Nickname\")"
            )));
        }
        let alias = match req
            .alias
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            Some(a) => a.to_string(),
            None => alias_from(&name),
        };
        let well_formed = alias.chars().next().is_some_and(char::is_alphabetic)
            && alias
                .chars()
                .all(|c| c == '_' || (c.is_alphanumeric() && !c.is_uppercase()))
            && alias.chars().count() <= ALIAS_CHARS;
        if !well_formed {
            return Err(refuse(format!(
                "'{alias}' cannot be a field's alias: an alias is lower-case letters, digits and '_', starts with a letter and is at most {ALIAS_CHARS} characters{}",
                if req.alias.is_none() { " (it was made from \"name\"; give \"alias\")" } else { "" }
            )));
        }
        let datatype = datatype_of(&req.kind).map_err(&refuse)?;
        let wanted: Vec<String> = match &req.to {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::String(t)) => vec![t.clone()],
            Some(Value::Array(list)) if list.iter().all(Value::is_string) => list
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
            Some(other) => {
                return Err(refuse(format!(
                    "\"to\" is a model's name, or a list of them; got {other}"
                )))
            }
        };
        let mut to: Vec<String> = Vec::new();
        if datatype == "resource-instance" {
            if wanted.is_empty() {
                return Err(refuse(format!(
                    "a link needs \"to\": the model (or models) its records are of. Models: {}",
                    readable_models().join(", ")
                )));
            }
            for t in &wanted {
                // A withheld model is worded as one that is not there.
                let Some(target) = find_model(t.trim()).filter(|i| s.denied_model(*i).is_none())
                else {
                    return Err(refuse(format!(
                        "\"to\": no model '{}'. Models: {}",
                        t.trim(),
                        readable_models().join(", ")
                    )));
                };
                let id = s.models[target].graph_id.clone();
                if !to.contains(&id) {
                    to.push(id);
                }
            }
        } else if !wanted.is_empty() {
            return Err(refuse(format!(
                "\"to\" names what a link points at, and \"type\" is '{}'",
                req.kind.trim()
            )));
        }

        // A time field: the unit its values are whole numbers of, and for a
        // relative-time the moment they are counted from. The handler checks
        // the config; the refusal is its own.
        let unit = req.unit.as_deref().map(str::trim).filter(|u| !u.is_empty());
        let epoch = req
            .epoch
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty());
        let mut time_config: Option<Value> = None;
        if is_time(datatype) {
            let Some(unit) = unit else {
                return Err(refuse(format!(
                    "a {datatype} needs \"unit\": what its values are whole numbers of (second, hour, day, month or year)"
                )));
            };
            let mut config = json!({"unit": unit.to_lowercase()});
            match (datatype, epoch) {
                ("relative-time", Some(epoch)) => config["epochDefault"] = json!(epoch),
                ("relative-time", None) => {
                    return Err(refuse(
                        "a relative-time needs \"epoch\": the named moment its values are counted from (for a length of time with no starting moment, \"type\": \"duration\")".to_string(),
                    ))
                }
                (_, Some(_)) => {
                    return Err(refuse(
                        "\"epoch\" names the moment a relative-time is counted from; a duration has none".to_string(),
                    ))
                }
                (_, None) => {}
            }
            if let Err(why) = s.registry.check_node_config(datatype, None, &config) {
                return Err(refuse(format!(
                    "the field's unit or epoch is refused: {why}"
                )));
            }
            time_config = Some(config);
        } else if unit.is_some() || epoch.is_some() {
            return Err(refuse(format!(
                "\"unit\" and \"epoch\" belong to a duration or a relative-time, and \"type\" is '{}'",
                req.kind.trim()
            )));
        }

        // A term field: the collection of the head its terms are taken from.
        let mut collection: Option<(String, String)> = None;
        let named = req
            .collection
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty());
        if is_term(datatype) {
            let vocab = s.vocab().map_err(|e| {
                refuse(format!(
                    "the vocabulary could not be read, so the collections a term field may use are not known: {e}"
                ))
            })?;
            if !vocab.has_collections {
                return Err(refuse(
                    "this head does not say which terms are in which collection, so a term field's terms could not be checked: no term field is added"
                        .into(),
                ));
            }
            let listed = || {
                vocab
                    .collections
                    .values()
                    .map(|(label, n)| format!("{label} ({n} terms)"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let Some(named) = named else {
                return Err(refuse(format!(
                    "a term field needs \"collection\": the vocabulary its terms are taken from, by label or id. `extend` makes no vocabulary and adds no term to one. Collections: {}",
                    listed()
                )));
            };
            let found: Vec<(&String, &String)> = vocab
                .collections
                .iter()
                .filter(|(id, (label, _))| {
                    id.as_str() == named || label.eq_ignore_ascii_case(named)
                })
                .map(|(id, (label, _))| (id, label))
                .collect();
            match found[..] {
                [(id, label)] => collection = Some((id.clone(), label.clone())),
                [] => {
                    return Err(refuse(format!(
                        "\"collection\": no collection '{named}'. Collections: {}",
                        listed()
                    )))
                }
                _ => {
                    return Err(refuse(format!(
                        "\"collection\": '{named}' names {} collections ({}): give the id",
                        found.len(),
                        found
                            .iter()
                            .map(|(id, label)| format!("{label} = {id}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )))
                }
            }
        } else if named.is_some() {
            return Err(refuse(format!(
                "\"collection\" names the vocabulary of a term field, and \"type\" is '{}'",
                req.kind.trim()
            )));
        }

        // Class and property, in full.
        let class =
            settle(&req.class, ontology.class_names(), "class", "classes").map_err(&refuse)?;
        let property = settle(
            &req.property,
            ontology.property_names(),
            "property",
            "properties",
        )
        .map_err(&refuse)?;

        // A link's class is what its records are: checked here, where the models have names.
        let targets: Vec<&str> = to.iter().map(String::as_str).collect();
        if let Some(why) = crate::branch::link_class_refusal_of(
            ontology,
            s,
            &alias,
            std::slice::from_ref(&class),
            &targets,
        ) {
            return Err(refuse(why));
        }

        // Where it goes.
        let root = model.graph.get_root();
        let (parent, chosen): (&StaticNode, Option<String>) = match req
            .at
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            Some(a) if root.alias.as_deref() == Some(a) || root.nodeid == a => (root, None),
            Some(a) => {
                let Some(node) = model
                    .graph
                    .nodes_slice()
                    .iter()
                    .find(|n| n.alias.as_deref() == Some(a) || n.nodeid == a)
                else {
                    return Err(refuse(format!(
                        "model {} has no node '{a}'. Add the field to the model itself (\"at\": \"{}\") or under a field group, by its alias as `browse` lists it. {}",
                        model.name,
                        alias_or_id(root),
                        valid_under_said(ontology, &model.graph, &model.name, excluded, &property, &class)
                    )));
                };
                // A node of a field group the tier withholds: as any tool says it.
                if let Some(ng) = node
                    .nodegroup_id
                    .as_deref()
                    .filter(|ng| excluded.contains(*ng))
                {
                    return Err(format!("denied: '{a}' is out of scope for this tier (nodegroup '{ng}' was excluded at emit). {NOT_WRITTEN}"));
                }
                if withheld(&model.graph, node, excluded) {
                    return Err(format!("denied: '{a}' is out of scope for this tier (it is under a nodegroup that was excluded at emit). {NOT_WRITTEN}"));
                }
                (node, None)
            }
            None => {
                let valid = valid_parents(ontology, &model.graph, excluded, &property, &class);
                match valid[..] {
                    [one] => (one, Some(format!("\"at\" was left out: '{}' is the one node of {} that {} to {} is valid under", alias_or_id(one), model.name, short(&property), short(&class)))),
                    [] => {
                        let declared = if ontology.declared(&property).is_some() { ontology.declared_said(&property) } else { format!("the ontology has no property '{property}'") };
                        return Err(refuse(format!(
                            "no node of {} can take a field of class {} by {}: {declared}. {} (from the model itself). {}",
                            model.name,
                            short(&class),
                            short(&property),
                            valid_said(ontology, &classes_of(root), std::slice::from_ref(&class)),
                            valid_under_said(ontology, &model.graph, &model.name, excluded, &property, &class)
                        )));
                    }
                    _ => {
                        return Err(refuse(format!(
                            "{} to {} is valid under {} nodes of {}, and the field goes under ONE of them. Say which with \"at\": {}",
                            short(&property),
                            short(&class),
                            valid.len(),
                            model.name,
                            nodes_said(&valid)
                        )));
                    }
                }
            }
        };
        let def = Definition {
            at_node: parent.nodeid.clone(),
            alias: alias.clone(),
            name: name.clone(),
            class: class.clone(),
            property: property.clone(),
            datatype: datatype.to_string(),
            many: req.many,
            to: to.clone(),
            collection: collection.as_ref().map(|(id, _)| id.clone()),
            config: time_config.clone(),
        };
        let planned = plan(
            Some(ontology),
            &Targets::for_models(s, &to).with_collection(def.collection.as_deref()),
            &model.graph,
            &model.name,
            &def,
            false,
        )
        .map_err(|why| {
            // A refusal of the edge also says where in this model it WOULD be valid.
            if model
                .graph
                .nodes_slice()
                .iter()
                .any(|n| n.alias.as_deref() == Some(alias.as_str()))
                || ontology
                    .check(&classes_of(parent), &property, std::slice::from_ref(&class))
                    .is_ok()
            {
                refuse(why)
            } else {
                refuse(format!(
                    "{why}. {}",
                    valid_under_said(
                        ontology,
                        &model.graph,
                        &model.name,
                        excluded,
                        &property,
                        &class
                    )
                ))
            }
        })?;
        let Planned::Apply(graph, node_id, nodegroup_id) = planned else {
            return Err(refuse(format!(
                "model {} already has a node '{alias}'",
                model.name
            )));
        };

        // What the layers below say they added to this model under this alias.
        let mut also: Vec<String> = Vec::new();
        for (layer, x) in s
            .layer_extensions()
            .filter(|(_, x)| x.graph_id == model.graph_id && x.alias == alias)
        {
            let label = s.layer_label(layer).to_string();
            let differs = differences(&model.graph, &def, x);
            if !differs.is_empty() {
                return Err(refuse(format!(
                    "layer {label}, lower in this stack, added a field '{alias}' to {} {}. A field's id follows its alias, so the two would be one field id with two meanings. Add it as that layer did, or under another \"alias\"",
                    model.name,
                    differs.join(", ")
                )));
            }
            if !also.contains(&label) {
                also.push(label);
            }
        }

        let own_group = nodegroup_id == node_id;
        let parent_said = alias_or_id(parent).to_string();
        let nested = parent.nodeid != root.nodeid;
        let holds = match (req.many, nested) {
            (false, false) => "one per record".to_string(),
            (true, false) => "several per record".to_string(),
            (false, true) => format!("one per '{parent_said}' entry"),
            (true, true) => format!("several per '{parent_said}' entry"),
        };
        let mut said = json!({
            "into": model.name,
            "at": parent_said,
            "at_class": classes_of(parent).iter().map(|c| readable(c)).collect::<Vec<_>>().join(", "),
            "property": property,
            "field": alias,
            "name": name,
            "class": class,
            "type": type_said(datatype),
            "holds": holds,
            "field_group": if own_group {
                "its own".to_string()
            } else {
                format!("that of '{parent_said}': it is one more field of each '{parent_said}' entry (to set it on an entry that exists, name the entry with \"entry\" in `remember`)")
            },
        });
        if !to.is_empty() {
            said["to"] = json!(to
                .iter()
                .filter_map(|g| s.model_index(g))
                .map(|i| s.models[i].name.clone())
                .collect::<Vec<_>>());
        }
        if let Some((id, label)) = &collection {
            said["collection"] = json!({"id": id, "label": label});
            said["terms"] = json!("its terms are the collection's, as `browse` lists them for this field; `extend` adds no term");
        }
        if let Some(config) = &time_config {
            said["unit"] = config["unit"].clone();
            if let Some(epoch) = config.get("epochDefault") {
                said["epoch"] = epoch.clone();
            }
            said["values"] = json!("ISO 8601 durations (P3D, PT8H30M, P1Y6M), kept as whole numbers of the unit; a range condition takes the same form");
        }
        if let Some(c) = chosen {
            said["chosen"] = json!(c);
        }
        if let Some(b) = &because {
            said["because"] = json!(b);
        }
        if !also.is_empty() {
            said["same_field_as"] = json!(also);
            said["matches"] = json!(format!(
                "the same field as layer {} added: its values and yours read as one field",
                also.join(", ")
            ));
        }
        if req.dry_run {
            return Ok(
                json!({"would_extend": said, "dry_run": "nothing was written", "source": s.source(false)}),
            );
        }
        let line = Extend {
            graph_id: model.graph_id.clone(),
            at_node: parent.nodeid.clone(),
            at_alias: parent.alias.clone(),
            alias,
            name,
            class,
            property,
            datatype: datatype.to_string(),
            many: req.many,
            models_as_made: s.models_as_made(
                std::iter::once(model.graph_id.as_str()).chain(to.iter().map(String::as_str)),
            ),
            to,
            collection: collection.map(|(id, _)| id),
            config: time_config,
            node_id,
            nodegroup_id,
            at: crate::memory::now(),
            because,
        };
        (line, graph, m, said)
    };
    let validate_ms = started.elapsed().as_secs_f64() * 1e3;
    // The overlay is emitted from the session's model graphs: the extended
    // model goes in first and comes out again if the write fails.
    let old = s.replace_model(m, *graph);
    s.models_changed();
    let (cost, reload_ms) =
        match s.write_memory_changing(Vec::new(), &[], Some(SchemaChange::Extend(line))) {
            Ok(done) => done,
            Err(e) => {
                s.models[m] = old;
                s.models_changed();
                return Err(e);
            }
        };
    let mem = s.memory.as_ref().unwrap();
    let round = |x: f64| (x * 10.0).round() / 10.0;
    Ok(json!({
        "extended": said,
        "memory": {"facts": mem.told().count(), "extensions": mem.extensions().count(), "ms": {"validate": round(validate_ms), "emit": round(cost.emit_ms), "reload": round(reload_ms)}},
        "note": if said["type"] == "group" {
            "it is a field group of this model IN YOUR LAYER only: it holds no value itself; add fields under it with `extend` (\"at\": its alias) and set those with `remember`. It is kept in your memory journal and replayed when the server starts. Someone who reads your layer without your model graphs does not see it."
        } else {
            "it is a field of this model IN YOUR LAYER only: set it with `remember` (`browse` lists it). It is kept in your memory journal and replayed when the server starts. Someone who reads your layer without your model graphs does not see it."
        },
        "source": s.source(false),
    }))
}
