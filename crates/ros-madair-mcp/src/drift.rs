// SPDX-License-Identifier: AGPL-3.0-or-later
//! Drift: a field the memory added, over models that have changed since.
//!
//! A graft or an `extend` is checked against the ontology when it is made, and
//! replayed without that check ([`crate::branch::Targets::as_made`]): a base
//! that has changed since does not stop the memory attaching. So that such a
//! change is not silent, `overview` says where a line no longer fits
//! ([`Session::schema_drift`]). For every line whose nodes the model carries:
//!
//! - the edge it hangs by, from the node it was attached to as that node is
//!   classed NOW. Where this fails, what the field's values mean is in doubt;
//! - each of its links: the models it points at must be here, and of its class.
//!
//! A line that fits is not listed. The journal line also keeps the PUBLICATION
//! ID of each model it leans on (`models_as_made`: the host, and the models its
//! links point at), so a listed line can say WHICH models have changed since
//! ("models_changed"). The ids only add that: a line with none (an older
//! journal, a model with no publication id) is checked all the same, and so is
//! one whose models changed without a new id.
//!
//! Nothing is repaired, and a term field whose list has left the vocabulary is
//! not looked at.
//!
//! The tier: a line whose nodes sit under a field group the tier withholds
//! (or hang from one) is not listed, and a withheld model is neither looked at
//! nor named. Where the base's own models disagree with the ontology, the
//! report says so ("ontology_in_doubt"): the cause may be the ontology file.
//! With no ontology nothing is judged, and that is said ("not_checked").

use std::collections::BTreeMap;

use alizarin_core::{StaticGraph, StaticNode};
use serde_json::{json, Value};

use crate::branch::{alias_or_id, classes_of, link_class_refusal_of, short};
use crate::memory::SchemaChange;
use crate::session::Session;

/// A model's publication id, when it has one.
pub(crate) fn publication_of(graph: &StaticGraph) -> Option<String> {
    graph
        .publication
        .as_ref()?
        .get("publicationid")?
        .as_str()
        .filter(|p| !p.is_empty())
        .map(String::from)
}

impl Session {
    /// The publication ids of these models as they are now, for a journal
    /// line (`models_as_made`). A model this server does not have, one with no
    /// publication id, and one the tier withholds are left out.
    pub(crate) fn models_as_made<'a>(
        &self,
        graph_ids: impl IntoIterator<Item = &'a str>,
    ) -> BTreeMap<String, String> {
        graph_ids
            .into_iter()
            .filter_map(|id| {
                let m = self
                    .model_index(id)
                    .filter(|m| self.denied_model(*m).is_none())?;
                Some((id.to_string(), publication_of(&self.models[m].graph)?))
            })
            .collect()
    }

    /// What `overview` says of one journal line, if it no longer fits the
    /// models as they are now.
    fn drift_of(&self, change: &SchemaChange) -> Option<Value> {
        let (as_made, host, at, property, mut said) = match change {
            SchemaChange::Graft(g) => (
                &g.models_as_made,
                &g.graph_id,
                &g.at_node,
                &g.property,
                json!({"branch": g.branch}),
            ),
            SchemaChange::Extend(x) => (
                &x.models_as_made,
                &x.graph_id,
                &x.at_node,
                &x.property,
                json!({"field": x.alias}),
            ),
        };
        let m = self
            .model_index(host)
            .filter(|m| self.denied_model(*m).is_none())?;
        let ontology = &*self.ontology.as_ref()?.ontology;
        // The line's own nodes in the host as it is read now; a line the host
        // does not carry is `schema_not_in_use`'s to report.
        let graph = &self.models[m].graph;
        let nodes: Vec<&StaticNode> = match change {
            SchemaChange::Graft(g) => graph
                .nodes_slice()
                .iter()
                .filter(|n| n.sourcebranchpublication_id.as_deref() == Some(g.publication.as_str()))
                .collect(),
            SchemaChange::Extend(x) => graph
                .nodes_slice()
                .iter()
                .filter(|n| n.nodeid == x.node_id)
                .collect(),
        };
        // The tier: a line with a node under a field group the tier withholds
        // (its own, or the one it hangs from) is not spoken of at all.
        let excluded = self.reader.excluded_nodegroups();
        let hidden = |n: &StaticNode| crate::extend::withheld(graph, n, excluded);
        if nodes.iter().any(|n| hidden(n))
            || graph
                .nodes_slice()
                .iter()
                .any(|n| n.nodeid == *at && hidden(n))
        {
            return None;
        }
        let mut broken: Vec<String> = Vec::new();
        // The edge the line hangs by.
        if let Some(parent) = graph.nodes_slice().iter().find(|n| n.nodeid == *at) {
            let hung = |n: &&&StaticNode| {
                graph
                    .edges_slice()
                    .iter()
                    .any(|e| e.rangenode_id == n.nodeid && e.domainnode_id == *at)
            };
            for n in nodes.iter().filter(hung) {
                if let Err(why) = ontology.check(&classes_of(parent), property, &classes_of(n)) {
                    broken.push(format!(
                        "'{}' hangs from '{}' by {}, which no longer holds: {why}. What its values mean there is in doubt",
                        alias_or_id(n),
                        alias_or_id(parent),
                        short(property)
                    ));
                }
            }
        }
        // What its links point at. A withheld model is neither looked at nor named.
        for n in nodes.iter().filter(|n| {
            matches!(
                n.datatype.as_str(),
                "resource-instance" | "resource-instance-list"
            )
        }) {
            let targets = ros_madair_handlers::ontology::link_declared_targets(n);
            for id in targets.iter().filter(|id| self.model_index(id).is_none()) {
                broken.push(format!(
                    "link '{}' points at model {id}, and this server was given no graph for it",
                    alias_or_id(n)
                ));
            }
            broken.extend(link_class_refusal_of(
                ontology,
                self,
                alias_or_id(n),
                &classes_of(n),
                &targets,
            ));
        }
        if broken.is_empty() {
            return None;
        }
        let changed: Vec<&str> = as_made
            .iter()
            .filter_map(|(id, was)| {
                let i = self
                    .model_index(id)
                    .filter(|i| self.denied_model(*i).is_none())?;
                (publication_of(&self.models[i].graph).as_deref() != Some(was.as_str()))
                    .then_some(self.models[i].name.as_str())
            })
            .collect();
        said["into"] = json!(self.models[m].name);
        if !changed.is_empty() {
            said["models_changed"] = json!(changed);
        }
        said["no_longer_fits"] = json!(broken);
        Some(said)
    }

    /// The fields this memory (and the layers under it) added that no longer
    /// fit the models they were added over, for `overview`. `None` when there
    /// is nothing to say.
    ///
    /// The tier: a line into a model the caller may not read is not listed,
    /// and a withheld model is neither compared nor named.
    pub fn schema_drift(&self) -> Option<Value> {
        // With no ontology nothing can be judged; say so where there is something to judge.
        let Some(checked) = &self.ontology else {
            let readable = |graph_id: &str| {
                self.model_index(graph_id)
                    .is_some_and(|m| self.denied_model(m).is_none())
            };
            let any = self.memory.as_ref().is_some_and(|m| {
                m.schema().iter().any(|c| match c {
                    SchemaChange::Graft(g) => readable(&g.graph_id),
                    SchemaChange::Extend(x) => readable(&x.graph_id),
                })
            });
            return any.then(|| json!({"not_checked": "this server was given no ontology (--ontology), so the fields this memory added to the models are read but not checked against the models as they are now"}));
        };
        let mut list: Vec<Value> = Vec::new();
        // One entry per field, with every layer whose journal has the line.
        let mut see = |layer: Value, change: &SchemaChange| {
            let Some(mut o) = self.drift_of(change) else {
                return;
            };
            match list.iter_mut().find(|have| {
                have.as_object().is_some_and(|h| {
                    o.as_object()
                        .is_some_and(|o| o.iter().all(|(k, v)| h.get(k) == Some(v)))
                })
            }) {
                Some(have) => have["layers"]
                    .as_array_mut()
                    .expect("set below")
                    .push(layer),
                None => {
                    o["layers"] = json!([layer]);
                    list.push(o);
                }
            }
        };
        for lg in self.layer_grafts() {
            see(
                json!(self.layer_label(lg.layer)),
                &SchemaChange::Graft(lg.graft.clone()),
            );
        }
        for lx in self.layer_extensions() {
            see(
                json!(self.layer_label(lx.layer)),
                &SchemaChange::Extend(lx.extend.clone()),
            );
        }
        if let Some(memory) = &self.memory {
            for change in memory.schema() {
                see(json!("memory"), change);
            }
        }
        if list.is_empty() {
            return None;
        }
        let mut out = json!({
            "fields": list,
            "means": "these were added (a grafted branch, or a field from `extend`) over models that have changed since, and no longer fit them. \"no_longer_fits\" says what no longer holds; \"models_changed\" names the models published again since, where the journal kept their ids. \"layers\": whose journal has the line. Their values are kept and still shown; nothing was changed.",
        });
        // An ontology the base's own models disagree with is not taken to be the one
        // they were built against: what is listed may come of the file, not of a change.
        if !checked.base.agrees() {
            out["ontology_in_doubt"] = json!(format!(
                "the base's own models disagree with the ontology this server was given in {} places (`overview` lists them): what is listed here may come of that ontology file, not of a change to the models",
                checked.base.failing()
            ));
        }
        Some(out)
    }
}
