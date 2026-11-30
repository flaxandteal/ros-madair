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
