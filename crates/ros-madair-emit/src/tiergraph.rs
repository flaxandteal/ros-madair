// SPDX-License-Identifier: AGPL-3.0-or-later
//! The tier cut of a MODEL FILE: [`tier_graph`].
//!
//! The emitter writes no graph file. A publisher copies each model's graph
//! into a head for the reader (which resolves field aliases against it and
//! hydrates with it), and an uncut graph describes every node the tier
//! excludes: its name, alias, description, card and widget, the collection it
//! draws on, the models it links to. [`tier_graph`] returns the graph a tiered
//! head may carry. The publisher writes THAT in place of the source file (the
//! CLI's `tier-graph` subcommand does it for one file).
//!
//! # What is removed
//!
//! For a model in `exclude_models`: everything — there is no graph (`None`).
//!
//! For a kept model, with the tier's nodegroups taken WITH every nodegroup
//! below them (the same list the stores are cut by, [`crate::tiercut`]):
//!
//! - every **node** of an excluded nodegroup, and with it its `config`
//!   (`rdmCollection`, `controlledList`, `graphs`);
//! - the excluded **nodegroups**;
//! - every **edge** to or from a removed node;
//! - every **card** of an excluded nodegroup, every **widget**
//!   (`cards_x_nodes_x_widgets`) of a removed node or card, and a removed node's
//!   id in a remaining card's `constraints`;
//! - in a **function** carrying `descriptor_types`: each descriptor kind whose
//!   template draws on an excluded nodegroup (by `nodegroup_id`,
//!   `nodegroup_ids`, or a `<Node Name>` placeholder) — the same test that
//!   drops the rendered descriptor from the stores;
//! - any other **function** whose configuration still names a removed node,
//!   nodegroup or card, or an excluded model: removed whole (an arbitrary
//!   function's config cannot be edited safely);
//! - a **closed link field**: a node, in a kept nodegroup, whose
//!   `config.graphs` is a non-empty list of excluded models only. The emitter
//!   removes every value of such a field (`crate::tiercut`, "Links into an
//!   excluded model"), and here it is handled as a node of an excluded
//!   nodegroup is: the node goes, with its edges, widgets, constraint entries
//!   and the descriptor templates that name it; a nodegroup left with nothing
//!   but grouping (`semantic`) nodes, and no remaining nodegroup below it, goes
//!   too, with those nodes and its card. Left in place the field would read
//!   `graphs: []`, which Arches takes to mean "any model". The reader's refusal
//!   by name works by nodegroup (`manifest.tier.exclude_nodegroups`), and the
//!   emitter does NOT add such a nodegroup to that list: with the cut graph the
//!   field is simply not a field; with the full graph a query on it is
//!   answered, with nothing, since the head holds no value of it. A node that hangs below a closed field
//!   is refused as below;
//! - on a remaining link node, the entries of `config.graphs` that name an
//!   excluded model (the field keeps its other targets; a value of it that
//!   pointed at a record of an excluded model is absent from the head where
//!   the emitter knew the target's model, and kept where it did not — a target
//!   outside the emitter's input under a field that also declares a kept model
//!   or none); and an excluded model in `relatable_resource_model_ids` /
//!   `resource_2_resource_constraints`.
//!
//! Everything else is passed through as it came, unknown keys included.
//!
//! # Refusals
//!
//! The cut is checked before it is returned, and an error is returned instead
//! of a graph when:
//!
//! - a remaining node is no longer reachable from the root (it hangs below a
//!   removed node although its nodegroup is not below an excluded nodegroup —
//!   list that nodegroup in the tier);
//! - an id that was removed — a node, nodegroup or card, an excluded model, or
//!   a collection only removed nodes declared — still occurs anywhere in the
//!   document (in a key this module does not know).
//!
//! Names are not checked that way (a removed node's name may legitimately be a
//! kept node's too); they go with the objects that carry them.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::parquet::TierFilter;
use crate::EmitError;

/// The graph document a head tiered by `tier` may carry for this model, or
/// `None` when the tier excludes the model. `doc` is a graph file as the
/// emitter reads it: the Arches wrapper `{"graph": [ … ]}` (each graph in it is
/// cut; excluded ones are dropped) or a bare graph object. See the module docs
/// for what is removed and when this refuses.
pub fn tier_graph(doc: &Value, tier: &TierFilter) -> Result<Option<Value>, EmitError> {
    if let Some(list) = doc.get("graph").and_then(Value::as_array) {
        let mut kept = Vec::new();
        for g in list {
            if let Some(cut) = cut_one(g, tier)? {
                kept.push(cut);
            }
        }
        if kept.is_empty() {
            return Ok(None);
        }
        let mut out = doc.clone();
        out["graph"] = Value::Array(kept);
        return Ok(Some(out));
    }
    cut_one(doc, tier)
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// Retain the elements of the array at `obj[key]` (if it is one) for which
/// `keep` holds.
fn retain(obj: &mut Map<String, Value>, key: &str, mut keep: impl FnMut(&Value) -> bool) {
    if let Some(Value::Array(items)) = obj.get_mut(key) {
        items.retain(|v| keep(v));
    }
}

/// The collection ids a node's config declares.
fn collections_of(node: &Value) -> impl Iterator<Item = &str> {
    ["rdmCollection", "controlledList"]
        .into_iter()
        .filter_map(move |k| {
            node.get("config")
                .and_then(|c| c.get(k))
                .and_then(Value::as_str)
        })
        .filter(|id| !id.is_empty())
}

/// Whether the JSON text of `v` contains any of `ids`.
fn names_any<'a>(v: &Value, mut ids: impl Iterator<Item = &'a String>) -> bool {
    let text = v.to_string();
    ids.any(|id| !id.is_empty() && text.contains(id.as_str()))
}

fn cut_one(graph: &Value, tier: &TierFilter) -> Result<Option<Value>, EmitError> {
    let Some(source) = graph.as_object() else {
        return Err("tier_graph: a graph must be a JSON object".into());
    };
    let graph_id = str_of(graph, "graphid").unwrap_or_default().to_string();
    if tier.exclude_models.contains(&graph_id) {
        return Ok(None);
    }
    let mut g = source.clone();
    let array = |key: &str| {
        source
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };

    // The applied field cut within this model.
    let excluded = crate::tiercut::descendants_closed(
        &tier.exclude_nodegroups,
        array("nodegroups")
            .filter_map(|ng| Some((str_of(ng, "nodegroupid")?, str_of(ng, "parentnodegroup_id")))),
    );
    let in_cut = |v: &Value, key: &str| str_of(v, key).is_some_and(|id| excluded.contains(id));
    // A CLOSED link field — every model its `config.graphs` declares is
    // excluded — is removed like a node of an excluded nodegroup: the emitter
    // removes every value of it (`crate::tiercut`), so the tiered head has no
    // such field.
    let closed = |n: &Value| {
        !in_cut(n, "nodegroup_id")
            && crate::tiercut::targets_all_excluded(n.get("config"), &tier.exclude_models)
    };
    let mut removed_nodes: HashSet<String> = array("nodes")
        .filter(|n| in_cut(n, "nodegroup_id") || closed(n))
        .filter_map(|n| str_of(n, "nodeid").map(str::to_string))
        .collect();
    // A nodegroup the closed fields leave with nothing but grouping (`semantic`)
    // nodes, and with no remaining nodegroup below it, goes with them — its
    // grouping nodes and its card too. It is not added to the head's
    // `exclude_nodegroups`: its tiles are dropped by the link cut, having no
    // value left (`crate::tiercut::emptied_nodegroups` is the same rule over a
    // loaded graph). To a fixpoint, for a parent emptied once its child is.
    let mut emptied: HashSet<String> = HashSet::new();
    loop {
        let next: Vec<String> = array("nodegroups")
            .filter_map(|ng| str_of(ng, "nodegroupid"))
            .filter(|id| !excluded.contains(*id) && !emptied.contains(*id))
            .filter(|id| {
                let mut any_closed = false;
                let only_grouping = array("nodes")
                    .filter(|n| str_of(n, "nodegroup_id") == Some(*id))
                    .all(|n| {
                        let gone =
                            str_of(n, "nodeid").is_some_and(|nid| removed_nodes.contains(nid));
                        any_closed |= gone;
                        gone || str_of(n, "datatype") == Some("semantic")
                    });
                let has_child = array("nodegroups").any(|c| {
                    str_of(c, "parentnodegroup_id") == Some(*id)
                        && str_of(c, "nodegroupid")
                            .is_some_and(|cid| !excluded.contains(cid) && !emptied.contains(cid))
                });
                only_grouping && any_closed && !has_child
            })
            .map(str::to_string)
            .collect();
        if next.is_empty() {
            break;
        }
        for n in array("nodes") {
            if str_of(n, "nodegroup_id").is_some_and(|ng| next.iter().any(|x| x == ng)) {
                removed_nodes.extend(str_of(n, "nodeid").map(str::to_string));
            }
        }
        emptied.extend(next);
    }
    let in_cut = |v: &Value, key: &str| {
        str_of(v, key).is_some_and(|id| excluded.contains(id) || emptied.contains(id))
    };
    let removed_cards: HashSet<String> = array("cards")
        .filter(|c| in_cut(c, "nodegroup_id"))
        .filter_map(|c| str_of(c, "cardid").map(str::to_string))
        .collect();
    let removed_nodegroups: HashSet<String> = array("nodegroups")
        .filter_map(|ng| str_of(ng, "nodegroupid"))
        .chain(array("nodes").filter_map(|n| str_of(n, "nodegroup_id")))
        .filter(|id| excluded.contains(*id) || emptied.contains(*id))
        .map(str::to_string)
        .collect();
    // Node name -> whether a node of that name is removed (descriptor templates
    // address nodes by name).
    let mut removed_by_name: HashMap<&str, bool> = HashMap::new();
    for n in array("nodes") {
        if let Some(name) = str_of(n, "name") {
            *removed_by_name.entry(name).or_default() |=
                str_of(n, "nodeid").is_some_and(|id| removed_nodes.contains(id));
        }
    }
    let gone = |id: &str| removed_nodes.contains(id);

    retain(&mut g, "nodes", |n| !str_of(n, "nodeid").is_some_and(gone));
    retain(&mut g, "nodegroups", |ng| !in_cut(ng, "nodegroupid"));
    retain(&mut g, "edges", |e| {
        !str_of(e, "domainnode_id").is_some_and(gone)
            && !str_of(e, "rangenode_id").is_some_and(gone)
    });
    retain(&mut g, "cards", |c| !in_cut(c, "nodegroup_id"));
    if let Some(Value::Array(cards)) = g.get_mut("cards") {
        for card in cards.iter_mut().filter_map(Value::as_object_mut) {
            if let Some(Value::Array(constraints)) = card.get_mut("constraints") {
                for c in constraints.iter_mut().filter_map(Value::as_object_mut) {
                    retain(c, "nodes", |n| !n.as_str().is_some_and(gone));
                }
                constraints.retain(|c| {
                    c.get("nodes")
                        .and_then(Value::as_array)
                        .is_none_or(|n| !n.is_empty())
                });
            }
        }
    }
    retain(&mut g, "cards_x_nodes_x_widgets", |w| {
        !str_of(w, "node_id").is_some_and(gone)
            && !str_of(w, "card_id").is_some_and(|c| removed_cards.contains(c))
    });

    // Link fields and model lists: an excluded model is not named.
    let model_gone = |id: &str| tier.exclude_models.contains(id);
    if let Some(Value::Array(nodes)) = g.get_mut("nodes") {
        for config in nodes
            .iter_mut()
            .filter_map(|n| n.get_mut("config")?.as_object_mut())
        {
            retain(config, "graphs", |entry| {
                !entry
                    .as_str()
                    .or_else(|| str_of(entry, "graphid"))
                    .is_some_and(model_gone)
            });
        }
    }
    retain(&mut g, "relatable_resource_model_ids", |id| {
        !id.as_str().is_some_and(model_gone)
    });
    retain(&mut g, "resource_2_resource_constraints", |c| {
        !names_any(c, tier.exclude_models.iter())
    });

    // Functions: descriptor kinds over an excluded nodegroup go; then any
    // function still naming something removed goes whole.
    if let Some(Value::Array(functions)) = g.get_mut("functions_x_graphs") {
        for types in functions.iter_mut().filter_map(|f| {
            f.get_mut("config")?
                .get_mut("descriptor_types")?
                .as_object_mut()
        }) {
            types.retain(|_, cfg| {
                !crate::tiercut::descriptor_type_draws_on(cfg, &excluded, &|name| {
                    removed_by_name.get(name).copied().unwrap_or(false)
                })
            });
        }
        functions.retain(|f| {
            !names_any(
                f.get("config").unwrap_or(&Value::Null),
                removed_nodes
                    .iter()
                    .chain(&removed_nodegroups)
                    .chain(&removed_cards)
                    .chain(&tier.exclude_models),
            )
        });
    }

    // --- checks ---
    let nodes = || {
        g.get("nodes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    // Every remaining node hangs from the root.
    if let Some(root) = g.get("root").and_then(|r| str_of(r, "nodeid")) {
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for e in g
            .get("edges")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(d), Some(r)) = (str_of(e, "domainnode_id"), str_of(e, "rangenode_id")) {
                children.entry(d).or_default().push(r);
            }
        }
        let mut seen: HashSet<&str> = HashSet::from([root]);
        let mut open = vec![root];
        while let Some(n) = open.pop() {
            for c in children.get(n).into_iter().flatten() {
                if seen.insert(c) {
                    open.push(c);
                }
            }
        }
        if let Some(orphan) =
            nodes().find(|n| !str_of(n, "nodeid").is_some_and(|id| seen.contains(id)))
        {
            return Err(format!(
                "tier_graph: graph {graph_id}: node {} (nodegroup {}) hangs below a node the tier \
                 removes, but its nodegroup is not below an excluded nodegroup; exclude that \
                 nodegroup too",
                str_of(orphan, "nodeid").unwrap_or("?"),
                str_of(orphan, "nodegroup_id").unwrap_or("none"),
            )
            .into());
        }
    }
    // Nothing removed is still named. A collection counts when only removed
    // nodes declared it.
    let still_declared: HashSet<&str> = nodes().flat_map(collections_of).collect();
    let removed_collections: HashSet<String> = array("nodes")
        .filter(|n| in_cut(n, "nodegroup_id"))
        .flat_map(collections_of)
        .filter(|c| !still_declared.contains(c))
        .map(str::to_string)
        .collect();
    let mut residue: Vec<String> = Vec::new();
    for (key, value) in &g {
        let text = value.to_string();
        for (what, ids) in [
            ("node", &removed_nodes),
            ("nodegroup", &removed_nodegroups),
            ("card", &removed_cards),
            ("collection", &removed_collections),
            ("excluded model", &tier.exclude_models),
        ] {
            for id in ids
                .iter()
                .filter(|id| !id.is_empty() && text.contains(id.as_str()))
            {
                residue.push(format!("{what} {id} under \"{key}\""));
            }
        }
    }
    if !residue.is_empty() {
        residue.sort();
        return Err(format!(
            "tier_graph: graph {graph_id} still names what the tier excludes: {}",
            residue.join("; ")
        )
        .into());
    }
    Ok(Some(Value::Object(g)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tier(ngs: &[&str], models: &[&str]) -> TierFilter {
        TierFilter {
            name: "t".into(),
            exclude_nodegroups: ngs.iter().map(|s| s.to_string()).collect(),
            exclude_models: models.iter().map(|s| s.to_string()).collect(),
            include_resources: None,
        }
    }

    fn graph() -> Value {
        json!({
            "graphid": "g", "name": "G",
            "root": {"nodeid": "root"},
            "nodes": [
                {"nodeid": "root", "name": "G"},
                {"nodeid": "ng-a", "nodegroup_id": "ng-a", "name": "A"},
                {"nodeid": "node-a1", "nodegroup_id": "ng-a", "name": "Shared",
                 "config": {"rdmCollection": "c-shared"}},
                {"nodeid": "ng-s", "nodegroup_id": "ng-s", "name": "S"},
                {"nodeid": "node-s1", "nodegroup_id": "ng-s", "name": "Shared",
                 "config": {"rdmCollection": "c-shared"}},
                {"nodeid": "node-s2", "nodegroup_id": "ng-s", "name": "Secret",
                 "config": {"controlledList": "c-secret"}},
                {"nodeid": "ng-k", "nodegroup_id": "ng-k", "name": "K"}],
            "nodegroups": [
                {"nodegroupid": "ng-a", "parentnodegroup_id": null},
                {"nodegroupid": "ng-s", "parentnodegroup_id": null},
                {"nodegroupid": "ng-k", "parentnodegroup_id": "ng-s"}],
            "edges": [
                {"domainnode_id": "root", "rangenode_id": "ng-a"},
                {"domainnode_id": "ng-a", "rangenode_id": "node-a1"},
                {"domainnode_id": "root", "rangenode_id": "ng-s"},
                {"domainnode_id": "ng-s", "rangenode_id": "node-s1"},
                {"domainnode_id": "ng-s", "rangenode_id": "node-s2"},
                {"domainnode_id": "ng-s", "rangenode_id": "ng-k"}],
            "unknown_key": {"kept": true},
        })
    }

    #[test]
    fn an_excluded_model_has_no_graph_bare_or_wrapped() {
        assert!(tier_graph(&graph(), &tier(&[], &["g"])).unwrap().is_none());
        assert!(tier_graph(&json!({"graph": [graph()]}), &tier(&[], &["g"]))
            .unwrap()
            .is_none());
        let both = json!({"graph": [graph(), {"graphid": "h", "nodes": []}]});
        let cut = tier_graph(&both, &tier(&[], &["g"])).unwrap().unwrap();
        assert_eq!(cut["graph"].as_array().unwrap().len(), 1);
        assert_eq!(cut["graph"][0]["graphid"], "h");
    }

    #[test]
    fn a_nodegroup_goes_with_everything_below_it_and_the_rest_is_untouched() {
        let cut = tier_graph(&graph(), &tier(&["ng-s"], &[]))
            .unwrap()
            .unwrap();
        let ids = |key: &str, id: &str| -> Vec<String> {
            cut[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v[id].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(ids("nodes", "nodeid"), ["root", "ng-a", "node-a1"]);
        assert_eq!(ids("nodegroups", "nodegroupid"), ["ng-a"]);
        assert_eq!(ids("edges", "rangenode_id"), ["ng-a", "node-a1"]);
        assert_eq!(cut["unknown_key"], json!({"kept": true}));
        // A collection a kept node also declares stays declared by it.
        assert_eq!(cut["nodes"][2]["config"]["rdmCollection"], "c-shared");
        // Untiered-equivalent: nothing excluded, nothing changed.
        assert_eq!(
            tier_graph(&graph(), &tier(&["zz"], &["other"]))
                .unwrap()
                .unwrap(),
            graph()
        );
    }

    #[test]
    fn a_removed_id_left_in_an_unknown_key_is_refused() {
        let mut g = graph();
        g["mystery"] = json!({"points_at": "node-s2"});
        let err = tier_graph(&g, &tier(&["ng-s"], &[]))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("node node-s2") && err.contains("mystery"),
            "{err}"
        );
        // …and so is a collection only removed nodes declared.
        let mut g = graph();
        g["mystery"] = json!(["c-secret"]);
        let err = tier_graph(&g, &tier(&["ng-s"], &[]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("collection c-secret"), "{err}");
        let mut g = graph();
        g["mystery"] = json!(["c-shared"]);
        assert!(tier_graph(&g, &tier(&["ng-s"], &[])).is_ok());
    }

    #[test]
    fn a_kept_node_left_hanging_below_a_removed_one_is_refused() {
        let mut g = graph();
        // `k` hangs below `s` in the node tree but claims no parent nodegroup.
        g["nodegroups"][2]["parentnodegroup_id"] = Value::Null;
        let err = tier_graph(&g, &tier(&["ng-s"], &[]))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("node ng-k") && err.contains("exclude that nodegroup"),
            "{err}"
        );
    }
}
