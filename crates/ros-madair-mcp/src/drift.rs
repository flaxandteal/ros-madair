// SPDX-License-Identifier: AGPL-3.0-or-later
//! Drift: a field the memory added, over models that have changed since.
//!
//! A graft or an `extend` is checked against the ontology when it is made, and
//! replayed as it was made ([`crate::branch::Targets::as_made`]): a base that
//! has changed since does not stop the memory attaching. So that such a change
//! is not silent, the journal line keeps the PUBLICATION ID of each model it
//! leans on (`models_as_made`: the host model and, for a link, the models it
//! points at), and `overview` says where a line no longer fits
//! ([`Session::schema_drift`]):
//!
//! 1. the trigger: a model whose publication id is not the one recorded, or
//!    that this server was not given. A publication id changes with ANY change
//!    to the model, so by itself this says only where to look;
//! 2. the diagnosis, over the lines so chosen: whether the edge the field
//!    hangs by is still valid from its parent, and whether each link still
//!    points at models of its class. A line that still fits is not reported.
//!
//! Known gaps, left as they are: a line journalled before the ids were kept is
//! never looked at; nothing is reported or repaired beyond this.

use std::collections::BTreeMap;

use alizarin_core::{StaticGraph, StaticNode};
use serde_json::{json, Value};

use crate::branch::{alias_or_id, classes_of, link_class_refusal_of, short};
use crate::memory::SchemaChange;
use crate::session::Session;

/// A model's publication id, when it has one.
pub(crate) fn publication_of(graph: &StaticGraph) -> Option<String> {
    graph.publication.as_ref()?.get("publicationid")?.as_str().filter(|p| !p.is_empty()).map(String::from)
}

fn parent_of<'a>(graph: &'a StaticGraph, node: &str) -> Option<&'a StaticNode> {
    let edge = graph.edges_slice().iter().find(|e| e.rangenode_id == node)?;
    graph.nodes_slice().iter().find(|n| n.nodeid == edge.domainnode_id)
}

impl Session {
    /// The publication ids of these models as they are now, for a journal
    /// line (`models_as_made`). A model this server does not have, one with no
    /// publication id, and one the tier withholds are left out.
    pub(crate) fn models_as_made<'a>(&self, graph_ids: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, String> {
        graph_ids
            .into_iter()
            .filter_map(|id| {
                let m = self.model_index(id).filter(|m| self.denied_model(*m).is_none())?;
                Some((id.to_string(), publication_of(&self.models[m].graph)?))
            })
            .collect()
    }

    /// What `overview` says of one journal line, if the models it leans on
    /// have changed AND it no longer fits them (or that cannot be checked).
    fn drift_of(&self, change: &SchemaChange) -> Option<Value> {
        let (as_made, host, mut said) = match change {
            SchemaChange::Graft(g) => (&g.models_as_made, &g.graph_id, json!({"branch": g.branch})),
            SchemaChange::Extend(x) => (&x.models_as_made, &x.graph_id, json!({"field": x.alias})),
        };
        let m = self.model_index(host).filter(|m| self.denied_model(*m).is_none())?;
        let (mut changed, mut missing): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
        for (id, was) in as_made {
            match self.model_index(id) {
                None => missing.push(id),
                Some(i) if self.denied_model(i).is_some() => {}
                Some(i) if publication_of(&self.models[i].graph).as_deref() != Some(was.as_str()) => changed.push(&self.models[i].name),
                Some(_) => {}
            }
        }
        if changed.is_empty() && missing.is_empty() {
            return None;
        }
        // The line's own nodes in the host as it is read now; a line the host
        // does not carry is `schema_not_in_use`'s to report.
        let graph = &self.models[m].graph;
        let nodes: Vec<&StaticNode> = match change {
            SchemaChange::Graft(g) => graph.nodes_slice().iter().filter(|n| n.sourcebranchpublication_id.as_deref() == Some(g.publication.as_str())).collect(),
            SchemaChange::Extend(x) => graph.nodes_slice().iter().filter(|n| n.nodeid == x.node_id).collect(),
        };
        if nodes.is_empty() {
            return None;
        }
        let mut broken: Vec<String> = missing.iter().map(|id| format!("this server was given no graph for model {id}, which it points at")).collect();
        match self.ontology.as_ref().map(|c| &*c.ontology) {
            Some(ontology) => {
                // The edge the line hangs by: from the node it was attached to.
                let (at, property) = match change {
                    SchemaChange::Graft(g) => (&g.at_node, &g.property),
                    SchemaChange::Extend(x) => (&x.at_node, &x.property),
                };
                for n in nodes.iter().filter(|n| parent_of(graph, &n.nodeid).is_some_and(|p| p.nodeid == *at)) {
                    let parent = parent_of(graph, &n.nodeid)?;
                    if let Err(why) = ontology.check(&classes_of(parent), property, &classes_of(n)) {
                        broken.push(format!("'{}' under '{}' by {}: {why}", alias_or_id(n), alias_or_id(parent), short(property)));
                    }
                }
                for n in nodes.iter().filter(|n| matches!(n.datatype.as_str(), "resource-instance" | "resource-instance-list")) {
                    let targets = ros_madair_handlers::ontology::link_declared_targets(n);
                    broken.extend(link_class_refusal_of(ontology, self, alias_or_id(n), &classes_of(n), &targets));
                }
                if broken.is_empty() {
                    return None;
                }
            }
            None => said["not_checked"] = json!("this server was given no ontology"),
        }
        said["into"] = json!(self.models[m].name);
        if !changed.is_empty() {
            said["models_changed"] = json!(changed);
        }
        if !broken.is_empty() {
            said["no_longer_fits"] = json!(broken);
        }
        Some(said)
    }

    /// The fields this memory (and the layers under it) added that no longer
    /// fit the models they were added over, for `overview`. `None` when there
    /// is nothing to say.
    ///
    /// The tier: a line into a model the caller may not read is not listed,
    /// and a withheld model is neither compared nor named.
    pub fn schema_drift(&self) -> Option<Value> {
        let mut list: Vec<Value> = Vec::new();
        let mut see = |layer: Value, change: &SchemaChange| {
            if let Some(mut o) = self.drift_of(change) {
                o["layer"] = layer;
                list.push(o);
            }
        };
        for lg in self.layer_grafts() {
            see(json!(self.layer_label(lg.layer)), &SchemaChange::Graft(lg.graft.clone()));
        }
        for lx in self.layer_extensions() {
            see(json!(self.layer_label(lx.layer)), &SchemaChange::Extend(lx.extend.clone()));
        }
        if let Some(memory) = &self.memory {
            for change in memory.schema() {
                see(json!("memory"), change);
            }
        }
        if list.is_empty() {
            return None;
        }
        Some(json!({
            "fields": list,
            "means": "these were added (a grafted branch, or a field from `extend`) when the models they lean on were another version; \"models_changed\" names the models that have changed since. \"no_longer_fits\" says what the ontology no longer allows. Their values are kept and still shown; nothing was changed. A field that still fits its changed models is not listed.",
        }))
    }
}
