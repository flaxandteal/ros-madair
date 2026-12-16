// SPDX-License-Identifier: AGPL-3.0-or-later
//! The `map` of `overview`: one short line per model the caller may read and
//! per branch on offer, meant to be read once at the start of an agent's
//! context. See `docs/design/extend-node.md`.
//!
//! A line gives the root's ontology class, the field groups that have a class
//! (nested as the model nests them), and the links to other models gathered
//! by ontology property. It says where things are; `browse` and the field
//! list say what the fields are.
//!
//! It is kept small. A link names at most [`TARGETS_NAMED`] target models and
//! counts the rest; a property, and a field group's class, is given by its
//! readable name the first time the map names it and by its code alone after
//! that (a model's own class is always given whole); a field group with no
//! class is named only when a classed group lies under it; value fields are
//! not listed at all.
//!
//! **The tier:** a model some layer's tier excludes has no line and is not
//! named as a link's target; a field group the tier withholds, and everything
//! under it, is left out.

use std::collections::HashSet;

use alizarin_core::graph::{StaticGraph, StaticNode};
use ros_madair_resolve::onto::{label_forms, readable};
use serde_json::{json, Map, Value};

use crate::branch::classes_of;
use crate::session::Session;

/// Target models a link names at most; the rest are counted (`+N`).
const TARGETS_NAMED: usize = 3;

fn class_said(node: &StaticNode) -> String {
    classes_of(node)
        .iter()
        .map(|c| readable(c))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A field group's class(es): each by its readable name the first time the
/// map names it for a group, by its code alone after that (`E33`).
fn group_class_said(node: &StaticNode, named: &mut HashSet<String>) -> String {
    classes_of(node)
        .iter()
        .map(|c| term_said(c, named))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A term by its readable name (`P74 has current or former residence`) the
/// first time `named` meets its code, by the code alone (`P74`) after that.
/// A term with no code is always shown whole.
fn term_said(iri: &str, named: &mut HashSet<String>) -> String {
    match &label_forms(iri)[..] {
        [full, code, _] => {
            if named.insert(code.clone()) {
                full.clone()
            } else {
                code.clone()
            }
        }
        forms => forms.first().cloned().unwrap_or_else(|| readable(iri)),
    }
}

/// The nodes directly under `parent`, in the model's own order.
fn children<'a>(graph: &'a StaticGraph, parent: &str) -> Vec<&'a StaticNode> {
    let mut out: Vec<&StaticNode> = graph
        .edges_slice()
        .iter()
        .filter(|e| e.domainnode_id == parent)
        .filter_map(|e| {
            graph
                .nodes_slice()
                .iter()
                .find(|n| n.nodeid == e.rangenode_id)
        })
        .collect();
    out.sort_by_key(|n| (n.sortorder.unwrap_or(0), n.alias.clone()));
    out
}

/// One link property of a graph: per set of models it reaches (as shown,
/// `A|B`; `?` when none may be named), the fields that carry it there.
#[derive(Default)]
struct Carried {
    to: Vec<(String, Vec<String>)>,
}

struct Walk<'a> {
    graph: &'a StaticGraph,
    /// Field groups the tier withholds.
    excluded: &'a HashSet<String>,
    /// A target model's name; `None` for one the caller may not read or the
    /// server does not have.
    model_name: &'a dyn Fn(&str) -> Option<String>,
    /// property (its IRI; empty for none) → what carries it, in first-met order.
    links: Vec<(String, Carried)>,
    /// The codes of the group classes and properties already named in full.
    named: &'a mut HashSet<String>,
    steps: usize,
}

impl Walk<'_> {
    /// The classed field groups under `parent`, nested, as text; link fields
    /// met on the way are gathered into `links`.
    fn groups(&mut self, parent: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.steps += 1;
        if self.steps > self.graph.nodes_slice().len() + 1 {
            return out;
        }
        for node in children(self.graph, parent) {
            if node
                .nodegroup_id
                .as_ref()
                .is_some_and(|g| self.excluded.contains(g))
            {
                continue;
            }
            let alias = node
                .alias
                .as_deref()
                .filter(|a| !a.is_empty())
                .unwrap_or(&node.nodeid);
            match node.datatype.as_str() {
                "semantic" => {
                    // The group before what is under it: named in reading order.
                    let class = group_class_said(node, self.named);
                    let inner = self.groups(&node.nodeid);
                    let nested = if inner.is_empty() {
                        String::new()
                    } else {
                        format!("{{{}}}", inner.join("; "))
                    };
                    // A group with no class is named only for what is under it.
                    if !class.is_empty() {
                        out.push(format!("{alias} ({class}){nested}"));
                    } else if !inner.is_empty() {
                        out.push(format!("{alias}{nested}"));
                    }
                }
                "resource-instance" | "resource-instance-list" => {
                    // The property as `overview` "relationships" reads it: the
                    // node's own, the edge's, then the link config's.
                    let property = ros_madair_handlers::ontology::link_properties(self.graph, node)
                        .into_iter()
                        .find(|p| !p.trim().is_empty())
                        .unwrap_or_default();
                    let targets: Vec<String> =
                        ros_madair_handlers::ontology::link_declared_targets(node)
                            .into_iter()
                            .filter_map(|g| (self.model_name)(g))
                            .collect();
                    let at = match self.links.iter().position(|(p, _)| *p == property) {
                        Some(i) => i,
                        None => {
                            self.links.push((property, Carried::default()));
                            self.links.len() - 1
                        }
                    };
                    let carried = &mut self.links[at].1;
                    let targets = targets_said(targets);
                    match carried.to.iter_mut().find(|(t, _)| *t == targets) {
                        Some((_, fields)) => fields.push(alias.to_string()),
                        None => carried.to.push((targets, vec![alias.to_string()])),
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// How a link property is shown: its readable name (`P74 has current or
/// former residence`) the first time the map names it, its code alone
/// (`P74`) after that. A property with no code is always shown whole.
/// The target models of one link: [`TARGETS_NAMED`] named at most, the rest
/// counted; `?` when none can be named.
fn targets_said(mut targets: Vec<String>) -> String {
    if targets.is_empty() {
        return "?".to_string();
    }
    if targets.len() > TARGETS_NAMED {
        let more = targets.len() - TARGETS_NAMED;
        targets.truncate(TARGETS_NAMED);
        targets.push(format!("+{more}"));
    }
    targets.join("|")
}

fn property_said(property: &str, named: &mut HashSet<String>) -> String {
    if property.is_empty() {
        return "(no property)".to_string();
    }
    term_said(property, named)
}

/// One graph's line: `CLASS [group (Class){nested}; …] | PROPERTY > Model (field, field), Model (field); …`.
///
/// `named`: the codes the map has already given the label of.
///
/// `typed`: whether any model carries an ontology term. Where none does the
/// line is the links alone, as `Model (field, field)`, or `-` when it has none.
fn line(
    graph: &StaticGraph,
    root: &StaticNode,
    excluded: &HashSet<String>,
    model_name: &dyn Fn(&str) -> Option<String>,
    typed: bool,
    named: &mut HashSet<String>,
) -> String {
    let mut walk = Walk {
        graph,
        excluded,
        model_name,
        links: Vec::new(),
        named,
        steps: 0,
    };
    let groups = walk.groups(&root.nodeid);
    let Walk { links, named, .. } = walk;
    if !typed {
        let links: Vec<String> = links
            .iter()
            .flat_map(|(_, c)| c.to.iter())
            .map(|(t, fields)| format!("{t} ({})", fields.join(", ")))
            .collect();
        return if links.is_empty() {
            "-".to_string()
        } else {
            links.join(", ")
        };
    }
    let class = class_said(root);
    let mut out = if class.is_empty() {
        "no class".to_string()
    } else {
        class
    };
    if !groups.is_empty() {
        out.push_str(&format!(" [{}]", groups.join("; ")));
    }
    if !links.is_empty() {
        let links: Vec<String> = links
            .iter()
            .map(|(property, c)| {
                format!(
                    "{} > {}",
                    property_said(property, named),
                    c.to.iter()
                        .map(|(t, fields)| format!("{t} ({})", fields.join(", ")))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect();
        out.push_str(&format!(" | {}", links.join("; ")));
    }
    out
}

/// The `map` block of `overview`.
pub fn map(s: &Session) -> Value {
    let excluded = s.reader.excluded_nodegroups();
    let model_name = |g: &str| {
        s.model_index(g)
            .filter(|i| s.denied_model(*i).is_none())
            .map(|i| s.models[i].name.clone())
    };
    let typed = s.has_ontology();
    let mut named: HashSet<String> = HashSet::new();
    let mut models = Map::new();
    // In name order, the order the answer lists them in: a property's label
    // is given where it is first read.
    let mut order: Vec<usize> = (0..s.models.len())
        .filter(|m| s.denied_model(*m).is_none())
        .collect();
    order.sort_by(|a, b| s.models[*a].name.cmp(&s.models[*b].name));
    for m in order {
        let model = &s.models[m];
        models.insert(
            model.name.clone(),
            json!(line(
                &model.graph,
                model.graph.get_root(),
                excluded,
                &model_name,
                typed,
                &mut named
            )),
        );
    }
    let read = if typed {
        "Class [field groups: alias (Class), nested {…}] | PROPERTY > Models (link fields). A property or a group's class is named in full once, then by its code. +N: more models."
    } else {
        "per model: its links to other models, as Model (the link fields that reach it). The models carry no classes or properties."
    };
    let mut out = json!({"read": read, "models": models});
    if let (true, Some(library)) = (s.grafting_offered(), &s.branches) {
        let branches: Map<String, Value> = library
            .branches
            .iter()
            .map(|b| {
                let root = b
                    .graph
                    .nodes_slice()
                    .iter()
                    .find(|n| n.istopnode)
                    .unwrap_or(&b.graph.root);
                (
                    b.name.clone(),
                    json!(line(
                        &b.graph,
                        root,
                        excluded,
                        &model_name,
                        typed,
                        &mut named
                    )),
                )
            })
            .collect();
        if !branches.is_empty() {
            out["branches"] = Value::Object(branches);
            out["branches_note"] = json!("these are BRANCHES, not models: a branch can be grafted (`graft`) into any model whose class its attaching property allows.");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(names: &[&str]) -> String {
        targets_said(names.iter().map(|n| n.to_string()).collect())
    }

    #[test]
    fn a_link_names_three_target_models_at_most_and_counts_the_rest() {
        assert_eq!(said(&[]), "?");
        assert_eq!(said(&["Place"]), "Place");
        assert_eq!(said(&["Place", "Event", "Group"]), "Place|Event|Group");
        assert_eq!(
            said(&["Place", "Event", "Group", "Rule"]),
            "Place|Event|Group|+1"
        );
        assert_eq!(
            said(&["Place", "Event", "Group", "Rule", "Person"]),
            "Place|Event|Group|+2"
        );
    }
}
