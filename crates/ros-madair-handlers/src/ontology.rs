// SPDX-License-Identifier: AGPL-3.0-or-later
//! **What a model's ontology annotations say** — the one reading of them.
//!
//! Two consumers read the same annotations off an alizarin graph and must agree:
//! the query compiler (`ros-madair-compile`), which expands a property- or
//! class-addressed reference over the models it is handed, and the emitter
//! (`ros-madair-emit`), which writes them into `summary.parquet`. They share
//! these functions, so a property-addressed query and the relationship summary
//! match the same fields by construction rather than by parallel code.
//!
//! No inference and no ontology file: only the strings the model carries.

use alizarin_core::graph::{StaticGraph, StaticNode};

fn push_unique(out: &mut Vec<String>, value: &str) {
    let value = value.trim();
    if !value.is_empty() && !out.iter().any(|x| x == value) {
        out.push(value.to_string());
    }
}

/// The ontology properties a link node carries — everything a property-addressed
/// path is matched against, in this order, deduplicated:
///
/// 1. `StaticNode.parentproperty` — the property on the schema edge into the node;
/// 2. `StaticEdge.ontologyproperty` of each schema edge whose range is the node
///    (Arches keeps the same property on the edge; a graph may have only one of
///    the two populated);
/// 3. each non-empty `config.graphs[].ontologyProperty` — the property Arches
///    records for the resource-to-resource relation to that target model.
///
/// Empty strings are ignored (the CSV model loader writes `""` for 3).
pub fn link_properties(graph: &StaticGraph, node: &StaticNode) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(p) = node.parentproperty.as_deref() {
        push_unique(&mut out, p);
    }
    for edge in graph.edges_slice() {
        if edge.rangenode_id == node.nodeid {
            if let Some(p) = edge.ontologyproperty.as_deref() {
                push_unique(&mut out, p);
            }
        }
    }
    if let Some(graphs) = node.config.get("graphs").and_then(|g| g.as_array()) {
        for entry in graphs {
            if let Some(p) = entry.get("ontologyProperty").and_then(|p| p.as_str()) {
                push_unique(&mut out, p);
            }
        }
    }
    out
}

/// The ontology classes of a MODEL: its root node's `ontologyclass` (a list — a
/// model may be typed under more than one ontology, and layering unions them).
/// Both copies of the root are read (`graph.root` and the node of the same id in
/// `graph.nodes`), since a layered graph merges classes on the latter.
pub fn model_classes(graph: &StaticGraph) -> Vec<String> {
    let root = graph.get_root();
    let mut out: Vec<String> = Vec::new();
    let copies = std::iter::once(root).chain(
        graph
            .nodes_slice()
            .iter()
            .filter(|n| n.nodeid == root.nodeid),
    );
    for node in copies {
        for class in node.ontologyclass.iter().flatten() {
            push_unique(&mut out, class);
        }
    }
    out
}

/// The ontology classes a NODE declares (`ontologyclass`, a list), deduplicated.
/// For a link node this is the declared class of what the field points at — the
/// range of the field's ontology triple.
pub fn node_classes(node: &StaticNode) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for class in node.ontologyclass.iter().flatten() {
        push_unique(&mut out, class);
    }
    out
}

/// The domain of a link field's ontology triple: the class(es) of the domain node
/// of each schema edge whose range is `node` — the field's parent in the model
/// tree, which need not be the model root.
pub fn link_domain_classes(graph: &StaticGraph, node: &StaticNode) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for edge in graph.edges_slice() {
        if edge.rangenode_id != node.nodeid {
            continue;
        }
        for parent in graph
            .nodes_slice()
            .iter()
            .filter(|n| n.nodeid == edge.domainnode_id)
        {
            for class in parent.ontologyclass.iter().flatten() {
                push_unique(&mut out, class);
            }
        }
    }
    out
}

/// The ontology property on the schema edge INTO `node` — the first of what
/// [`link_properties`] reads from the schema itself: `parentproperty`, else the
/// `ontologyproperty` of an edge whose range is the node. Defined for every node,
/// not only links (a model catalogue reports it per field).
pub fn property_into(graph: &StaticGraph, node: &StaticNode) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(p) = node.parentproperty.as_deref() {
        push_unique(&mut out, p);
    }
    for edge in graph.edges_slice() {
        if edge.rangenode_id == node.nodeid {
            if let Some(p) = edge.ontologyproperty.as_deref() {
                push_unique(&mut out, p);
            }
        }
    }
    out.into_iter().next()
}

/// A link node's `config.graphs` entries as `(target graph id, ontologyProperty,
/// inverseOntologyProperty)`, trimmed, each `""` when absent.
pub fn link_target_entries(node: &StaticNode) -> Vec<(String, String, String)> {
    let text = |entry: &serde_json::Value, key: &str| {
        entry
            .get(key)
            .and_then(|v| v.as_str())
            .map(|v| v.trim().to_string())
            .unwrap_or_default()
    };
    node.config
        .get("graphs")
        .and_then(|g| g.as_array())
        .map(|graphs| {
            graphs
                .iter()
                .map(|e| {
                    (
                        text(e, "graphid"),
                        text(e, "ontologyProperty"),
                        text(e, "inverseOntologyProperty"),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The target models a link node declares, non-empty: `config.graphs[].graphid`
/// for a `resource-instance` field, the graph ids of `config.models` for a
/// `linked-text` one. Empty if it declares none (a `resource-instance` field
/// may then point anywhere; a `linked-text` field then has no links).
pub fn link_declared_targets(node: &StaticNode) -> Vec<&str> {
    let graphs = node
        .config
        .get("graphs")
        .and_then(|g| g.as_array())
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("graphid").and_then(|id| id.as_str()));
    let models = node
        .config
        .get("models")
        .and_then(|m| m.as_object())
        .into_iter()
        .flat_map(|m| m.values())
        .filter_map(|id| id.as_str());
    let mut out: Vec<&str> = Vec::new();
    for id in graphs
        .chain(models)
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Can this link field point at model `toward`? True when it declares no target
/// models at all, or lists `toward` among them.
pub fn link_can_target(node: &StaticNode, toward: &str) -> bool {
    let declared = link_declared_targets(node);
    declared.is_empty() || declared.contains(&toward)
}

/// The inverse properties a link field DECLARES in its own config — each
/// non-empty `config.graphs[].inverseOntologyProperty`, restricted to the entry
/// for model `toward` when one is given (`None` = toward any model).
/// Deduplicated, in config order.
pub fn link_declared_inverses(node: &StaticNode, toward: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (target, _, inverse) in link_target_entries(node) {
        if toward.is_none_or(|t| t == target) {
            push_unique(&mut out, &inverse);
        }
    }
    out
}
