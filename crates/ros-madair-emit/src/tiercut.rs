// SPDX-License-Identifier: AGPL-3.0-or-later
//! The tier's field cut as APPLIED, and the cut of the resource descriptors.
//!
//! # Nodegroups under an excluded nodegroup
//!
//! A tier lists nodegroup ids. The cut applies to each listed nodegroup AND
//! every nodegroup below it ([`with_descendants`]): a child nodegroup's tiles
//! are children of the excluded tiles, so keeping them would publish part of
//! the excluded group, and each would name its absent parent tile. The applied
//! list — the listed ids plus their descendants — is what every store is cut
//! by and what `manifest.tier.exclude_nodegroups` records, so the reader
//! refuses a query on a descendant's field exactly as on a listed one.
//!
//! # Descriptors
//!
//! A resource arrives with its descriptors already rendered (`name`,
//! `description`, `map_popup`, `slug`, and the representative `point`). A
//! descriptor is a template over fields; rendered from an excluded field it
//! carries that field's value into the entry table, every tile row
//! (`descriptor_name`), the grid, the text index, the cluster key, and — as
//! the title of a link target — into OTHER records' `__cache` and
//! `render_summary`.
//!
//! The rule ([`DescriptorCut`]): a descriptor is **dropped** (written as NULL,
//! never re-rendered) for every resource of a model when the model's descriptor
//! configuration (`functions_x_graphs[].config.descriptor_types`) says its
//! template draws on an excluded nodegroup — by `nodegroup_id`, by any of
//! `nodegroup_ids`, or by a `<Node Name>` placeholder naming a node in one.
//! The resource's top-level `name` goes with the `name` descriptor. The
//! supplied `point` is dropped when the tier excludes a nodegroup holding a
//! geometry node of the model (nothing says which geometry it was computed
//! from); the emitter then derives the point from the first geometry that
//! remains, as it does when none is supplied.
//!
//! Dropped rather than re-rendered: the default descriptor function takes all
//! its placeholders from one nodegroup, so without that nodegroup there is
//! nothing to render; a publisher who wants a name in the tier defines the
//! template over fields the tier keeps.
//!
//! **What this cannot see.** A descriptor kind the model's graph has no
//! template for (no descriptor function, or no entry for that kind) is text the
//! publisher supplied with nothing to say where it came from. It is kept as
//! given. So is a resource's `metadata` map. A publisher whose business data
//! carries hand-written descriptors drawing on an excluded field must blank
//! them before emit.
//!
//! # Links into an excluded model
//!
//! A tier that excludes a model does not publish its records; a KEPT field of
//! another model that links to one of them would still publish that record's
//! id, and that the link exists. The link cut ([`LinkCut`]) removes such link
//! VALUES — where the target's model is known at cut time:
//!
//! - **the target record is in the input being cut** and its model is one the
//!   tier excludes (the emitter reads every record's id and model before it
//!   writes anything); or
//! - **the field's declared targets are all excluded models**: every entry of
//!   the node's `config.graphs` names an excluded model (a non-empty list).
//!   Such a field is *closed*: every value of it is removed, whatever it names.
//!
//! A link whose target's model CANNOT be established is **kept**: the target is
//! not a record of this input, and the node declares no target models or at
//! least one that is not excluded. Nothing is guessed. A publisher who needs
//! such a field withheld excludes its nodegroup. The cut follows
//! `exclude_models` only: a link to a record the tier drops by
//! `include_resources` (a record of a KEPT model) stays, as the kept field's
//! value.
//!
//! What a cut value takes with it, in the same record:
//!
//! - a list-valued field keeps its permitted values, in order; a field left
//!   with no value is written as JSON `null` (an unfilled node);
//! - a tile the cut leaves with no value at all is **dropped**, as a tile of an
//!   excluded nodegroup is — unless a remaining tile is its child, in which
//!   case it stays, empty, so the child keeps its parent;
//! - the edge rows, the relationship-summary rows and the facet counts are
//!   derived from the cut tiles, so they have no such target;
//! - the target's entry in the related-resource cache (`__cache`, and from it
//!   `render_summary`), also when the input carried a cache of its own;
//! - a nodegroup whose only value-bearing fields are closed (nothing but
//!   grouping nodes is left, and no remaining nodegroup hangs below it) has no
//!   tile in the head, and the head does not list or number it either (the
//!   interval sidecar, `ng_order`, `manifest.compose`). Its id is NOT added to
//!   `manifest.tier.exclude_nodegroups`, which stays the publisher's field cut:
//!   a query on a closed field is answered (with nothing), not refused;
//! - a descriptor (name, description, map popup, slug) whose template names
//!   the field by a `<Node Name>` placeholder: dropped for that record when a
//!   value of the field was cut from it, and for EVERY record of the model
//!   when the field is closed. Dropped, not re-rendered, as above.
//!
//! A link datatype whose value is not a bare id, an object carrying
//! `resourceId`, or a list of those (an extension datatype with its own shape)
//! cannot be edited value by value: when any of its targets is cut the whole
//! value of the node goes.
//!
//! `manifest.tier.links_cut` records that a head was cut this way.

use std::collections::{HashMap, HashSet};

use ros_madair_handlers::linkcut::{self, LinkValueCut};

use alizarin_core::datatype_index::datatype_index_spec;
use alizarin_core::extension_type_registry::{ExtensionTypeRegistry, IndexClass};
use alizarin_core::graph::{StaticGraph, StaticResource};

use crate::input::LoadedModel;
use crate::parquet::TierFilter;

/// `tier` with every nodegroup BELOW an excluded nodegroup (in any of
/// `models`) added to its exclusions. See the module docs.
pub(crate) fn with_descendants(tier: &TierFilter, models: &[LoadedModel]) -> TierFilter {
    let mut out = tier.clone();
    out.exclude_nodegroups = descendants_closed(
        &tier.exclude_nodegroups,
        models
            .iter()
            .flat_map(|m| m.graph.nodegroups_slice())
            .map(|ng| (ng.nodegroupid.as_str(), ng.parentnodegroup_id.as_deref())),
    );
    out
}

/// `excluded` plus every nodegroup with an ancestor in it, over the given
/// `(nodegroup id, parent nodegroup id)` pairs.
pub(crate) fn descendants_closed<'a>(
    excluded: &HashSet<String>,
    nodegroups: impl Iterator<Item = (&'a str, Option<&'a str>)>,
) -> HashSet<String> {
    let pairs: Vec<(&str, Option<&str>)> = nodegroups.collect();
    let mut out = excluded.clone();
    // A fixpoint over a forest: at most depth-many passes.
    loop {
        let before = out.len();
        for (id, parent) in &pairs {
            if parent.is_some_and(|p| out.contains(p)) {
                out.insert(id.to_string());
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

/// Which descriptors of one model's resources a tier drops. All `false` (the
/// default) = nothing is touched.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DescriptorCut {
    pub(crate) name: bool,
    pub(crate) description: bool,
    pub(crate) map_popup: bool,
    pub(crate) slug: bool,
    pub(crate) point: bool,
}

impl DescriptorCut {
    /// The cut for `graph` under the (applied) exclusions `excluded`.
    pub(crate) fn of(
        graph: &StaticGraph,
        excluded: &HashSet<String>,
        registry: &ExtensionTypeRegistry,
    ) -> Self {
        let mut cut = Self::default();
        if excluded.is_empty() {
            return cut;
        }
        for kind in descriptor_kinds_over(graph, excluded) {
            match kind.as_str() {
                "name" => cut.name = true,
                "description" => cut.description = true,
                "map_popup" => cut.map_popup = true,
                "slug" => cut.slug = true,
                _ => {}
            }
        }
        cut.point = graph.nodes_slice().iter().any(|n| {
            n.nodegroup_id
                .as_deref()
                .is_some_and(|ng| excluded.contains(ng))
                && matches!(
                    datatype_index_spec(
                        &n.datatype,
                        &serde_json::Value::Null,
                        serde_json::to_value(&n.config).ok().as_ref(),
                        Some(registry),
                    )
                    .class,
                    IndexClass::SpatialBbox
                )
        });
        cut
    }

    /// Drop the cut descriptors from `r`.
    pub(crate) fn apply(&self, r: &mut StaticResource) {
        if *self == Self::default() {
            return;
        }
        let d = &mut r.resourceinstance.descriptors;
        if self.name {
            // Descriptors are per language (alizarin alpha.159): a cut removes
            // the field in EVERY language, or the other languages would ship.
            d.languages.values_mut().for_each(|l| l.name = None);
            r.resourceinstance.name = String::new();
        }
        if self.description {
            d.languages.values_mut().for_each(|l| l.description = None);
        }
        if self.map_popup {
            d.languages.values_mut().for_each(|l| l.map_popup = None);
        }
        if self.slug {
            d.slug = None;
        }
        if self.point {
            d.point = None;
        }
    }
}

/// Which descriptor kinds a list of kind names covers.
fn descriptor_cut_of<'a>(kinds: impl IntoIterator<Item = &'a String>) -> DescriptorCut {
    let mut cut = DescriptorCut::default();
    for kind in kinds {
        match kind.as_str() {
            "name" => cut.name = true,
            "description" => cut.description = true,
            "map_popup" => cut.map_popup = true,
            "slug" => cut.slug = true,
            _ => {}
        }
    }
    cut
}

/// Whether a node's declared link targets (`config.graphs`, each entry a graph
/// id or an object carrying `graphid`) are a non-empty list of models that are
/// ALL in `excluded_models`. See the module docs ("closed").
pub(crate) fn targets_all_excluded(
    config: Option<&serde_json::Value>,
    excluded_models: &HashSet<String>,
) -> bool {
    let Some(graphs) = config
        .and_then(|c| c.get("graphs"))
        .and_then(|g| g.as_array())
    else {
        return false;
    };
    !graphs.is_empty()
        && graphs.iter().all(|entry| {
            entry
                .as_str()
                .or_else(|| entry.get("graphid").and_then(|g| g.as_str()))
                .is_some_and(|id| excluded_models.contains(id))
        })
}

/// The tier's link cut over one emit: the records of excluded models found in
/// the input. See the module docs.
#[derive(Debug, Default)]
pub(crate) struct LinkCut {
    /// Ids of the input's records whose model the tier excludes.
    targets: HashSet<String>,
}

/// One link field of a model under the link cut.
#[derive(Debug)]
struct LinkField {
    /// Every declared target model is excluded: all values go.
    closed: bool,
    /// Indexed as a link (its values are edge targets).
    link: bool,
    /// The descriptor kinds whose template names this node.
    kinds: Vec<String>,
}

/// What the link cut needs to know of one model.
#[derive(Debug, Default)]
pub(crate) struct ModelLinkCut {
    fields: HashMap<String, LinkField>,
    /// Nodegroups the closed fields leave with nothing but grouping nodes (and
    /// no remaining nodegroup below): every tile of one is emptied and dropped
    /// by the cut, so the head neither lists nor numbers it (the interval
    /// sidecar, `ng_order`, `manifest.compose`) — as `tier_graph` removes it
    /// from the model file. NOT part of `manifest.tier.exclude_nodegroups`.
    pub(crate) emptied_nodegroups: HashSet<String>,
    /// The descriptors every record of the model loses: a template names a
    /// closed field.
    closed_descriptors: DescriptorCut,
}

impl ModelLinkCut {
    /// The link fields of `graph` outside the (applied) field cut.
    pub(crate) fn of(
        graph: &StaticGraph,
        tier: &TierFilter,
        registry: &ExtensionTypeRegistry,
    ) -> Self {
        let mut out = Self::default();
        if tier.exclude_models.is_empty() {
            return out;
        }
        let mut closed_kinds: Vec<String> = Vec::new();
        for n in graph.nodes_slice() {
            if n.nodegroup_id
                .as_deref()
                .is_some_and(|ng| tier.exclude_nodegroups.contains(ng))
            {
                continue;
            }
            let config = serde_json::to_value(&n.config).ok();
            let link = matches!(
                datatype_index_spec(
                    &n.datatype,
                    &serde_json::Value::Null,
                    config.as_ref(),
                    Some(registry)
                )
                .class,
                IndexClass::Link
            );
            let closed = targets_all_excluded(config.as_ref(), &tier.exclude_models);
            if !link && !closed {
                continue;
            }
            let kinds = descriptor_kinds_naming(graph, &|name| name == n.name);
            if closed {
                for k in &kinds {
                    if !closed_kinds.contains(k) {
                        closed_kinds.push(k.clone());
                    }
                }
            }
            out.fields.insert(
                n.nodeid.clone(),
                LinkField {
                    closed,
                    link,
                    kinds,
                },
            );
        }
        out.closed_descriptors = descriptor_cut_of(&closed_kinds);
        // To a fixpoint, for a parent emptied once its child is.
        loop {
            let next: Vec<String> = graph
                .nodegroups_slice()
                .iter()
                .map(|ng| ng.nodegroupid.as_str())
                .filter(|id| {
                    !tier.exclude_nodegroups.contains(*id) && !out.emptied_nodegroups.contains(*id)
                })
                .filter(|id| {
                    let mut any_closed = false;
                    let only_grouping = graph
                        .nodes_slice()
                        .iter()
                        .filter(|n| n.nodegroup_id.as_deref() == Some(*id))
                        .all(|n| {
                            let closed = out.fields.get(&n.nodeid).is_some_and(|f| f.closed);
                            any_closed |= closed;
                            closed || n.datatype == "semantic"
                        });
                    let has_child = graph.nodegroups_slice().iter().any(|c| {
                        c.parentnodegroup_id.as_deref() == Some(*id)
                            && !tier.exclude_nodegroups.contains(c.nodegroupid.as_str())
                            && !out.emptied_nodegroups.contains(c.nodegroupid.as_str())
                    });
                    only_grouping && any_closed && !has_child
                })
                .map(str::to_string)
                .collect();
            if next.is_empty() {
                break;
            }
            out.emptied_nodegroups.extend(next);
        }
        out
    }
}

impl LinkCut {
    /// Note one record of the input: its id is a cut target when the tier
    /// excludes its model.
    pub(crate) fn observe(&mut self, tier: &TierFilter, graph_id: &str, resource_id: &str) {
        if tier.exclude_models.contains(graph_id) {
            self.targets.insert(resource_id.to_string());
        }
    }

    fn is_cut(&self, id: &str) -> bool {
        self.targets.contains(id)
    }

    /// Whether the cut would remove anything from `data` (node id → value),
    /// the data of ONE tile of a record of the model `model` describes: a
    /// value under a closed field, or a link value naming a cut target. For a
    /// value that is not in a record the emit stages (a remembered layer's
    /// retracted fact) and so cannot be edited by [`apply`](Self::apply).
    pub(crate) fn cuts(
        &self,
        model: &ModelLinkCut,
        data: &serde_json::Map<String, serde_json::Value>,
        graph: &StaticGraph,
        registry: &ExtensionTypeRegistry,
    ) -> bool {
        data.iter().any(|(node_id, value)| {
            let Some(field) = model.fields.get(node_id) else {
                return false;
            };
            if value.is_null() {
                return false;
            }
            if field.closed {
                return true;
            }
            if !field.link {
                return false;
            }
            let Some(node) = graph.get_node_by_id(node_id) else {
                return false;
            };
            datatype_index_spec(
                &node.datatype,
                value,
                serde_json::to_value(&node.config).ok().as_ref(),
                Some(registry),
            )
            .keys
            .iter()
            .any(|k| self.is_cut(k))
        })
    }

    /// Apply the cut to `r`, a record of the model `model` describes: its link
    /// values, the tiles the cut empties, its cache and its descriptors.
    pub(crate) fn apply(
        &self,
        model: &ModelLinkCut,
        r: &mut StaticResource,
        graph: &StaticGraph,
        tier: &TierFilter,
        registry: &ExtensionTypeRegistry,
    ) {
        if tier.exclude_models.is_empty() {
            return;
        }
        let is_cut = |id: &str| self.is_cut(id);
        model.closed_descriptors.apply(r);
        let mut kinds: Vec<&String> = Vec::new();
        if let Some(tiles) = r.tiles.as_mut() {
            // Indices of the tiles the cut changed.
            let mut changed: Vec<usize> = Vec::new();
            for (i, tile) in tiles.iter_mut().enumerate() {
                if tier.exclude_nodegroups.contains(tile.nodegroup_id.as_str()) {
                    continue;
                }
                for (node_id, value) in tile.data.iter_mut() {
                    let Some(field) = model.fields.get(node_id) else {
                        continue;
                    };
                    if value.is_null() {
                        continue;
                    }
                    let outcome = if field.closed {
                        LinkValueCut::Emptied
                    } else if field.link {
                        let Some(node) = graph.get_node_by_id(node_id) else {
                            continue;
                        };
                        let spec = datatype_index_spec(
                            &node.datatype,
                            value,
                            serde_json::to_value(&node.config).ok().as_ref(),
                            Some(registry),
                        );
                        if !spec.keys.iter().any(|k| is_cut(k)) {
                            continue;
                        }
                        match linkcut::cut_link_value(value, &is_cut) {
                            // A shape that cannot be edited value by value.
                            LinkValueCut::Unchanged => LinkValueCut::Emptied,
                            edited => edited,
                        }
                    } else {
                        continue;
                    };
                    match outcome {
                        LinkValueCut::Kept(v) => *value = v,
                        _ => *value = serde_json::Value::Null,
                    }
                    kinds.extend(&field.kinds);
                    if !changed.contains(&i) {
                        changed.push(i);
                    }
                }
            }
            // A tile the cut left with no value is dropped, unless a remaining
            // tile (one the field cut does not drop) is its child.
            linkcut::drop_emptied_tiles(tiles, &changed, &|t| {
                !tier.exclude_nodegroups.contains(t.nodegroup_id.as_str())
            });
        }
        // The cache the input may carry: no entry for a cut target, none under
        // a closed field.
        // (The cache is a table by target; a tile carries only the entries its
        // own remaining link values name, so a closed field, whose values are
        // gone, carries none. A cache by tile and node, from before alizarin
        // alpha.160, is not read at all.)
        if let Some(cache) = r.cache.as_mut() {
            linkcut::cut_cache_slice(cache, &is_cut);
        }
        descriptor_cut_of(kinds).apply(r);
    }
}

/// The descriptor kinds whose template, in any function of `graph` carrying
/// `descriptor_types`, has a `<Node Name>` placeholder for which `named` holds.
pub(crate) fn descriptor_kinds_naming(
    graph: &StaticGraph,
    named: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let none = HashSet::new();
    let mut out = Vec::new();
    for f in graph.functions_x_graphs.iter().flatten() {
        let Some(types) = f.config.get("descriptor_types").and_then(|t| t.as_object()) else {
            continue;
        };
        for (kind, cfg) in types {
            if descriptor_type_draws_on(cfg, &none, named) && !out.contains(kind) {
                out.push(kind.clone());
            }
        }
    }
    out
}

/// The descriptor kinds (`name`, `description`, …) whose template, in ANY
/// function of `graph` that carries `descriptor_types`, draws on a nodegroup in
/// `excluded`. Read from the raw function config, so a function this build
/// does not know is still covered.
pub(crate) fn descriptor_kinds_over(
    graph: &StaticGraph,
    excluded: &HashSet<String>,
) -> Vec<String> {
    let mut out = Vec::new();
    for f in graph.functions_x_graphs.iter().flatten() {
        let Some(types) = f.config.get("descriptor_types").and_then(|t| t.as_object()) else {
            continue;
        };
        for (kind, cfg) in types {
            if descriptor_type_draws_on(cfg, excluded, &|name| {
                graph
                    .nodes_slice()
                    .iter()
                    .filter(|n| n.name == name)
                    .any(|n| {
                        n.nodegroup_id
                            .as_deref()
                            .is_some_and(|ng| excluded.contains(ng))
                    })
            }) && !out.contains(kind)
            {
                out.push(kind.clone());
            }
        }
    }
    out
}

/// Whether one `descriptor_types` entry draws on an excluded nodegroup:
/// `nodegroup_id`, any of `nodegroup_ids`, or a `<Node Name>` placeholder of
/// `string_template` for which `named_node_is_excluded` holds.
pub(crate) fn descriptor_type_draws_on(
    cfg: &serde_json::Value,
    excluded: &HashSet<String>,
    named_node_is_excluded: &dyn Fn(&str) -> bool,
) -> bool {
    let listed = cfg
        .get("nodegroup_id")
        .and_then(|v| v.as_str())
        .into_iter()
        .chain(
            cfg.get("nodegroup_ids")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str()),
        )
        .any(|ng| excluded.contains(ng));
    listed
        || cfg
            .get("string_template")
            .and_then(|v| v.as_str())
            .is_some_and(|t| placeholders(t).any(named_node_is_excluded))
}

/// The `Node Name`s of a template's `<Node Name>` placeholders.
fn placeholders(template: &str) -> impl Iterator<Item = &str> {
    template
        .split('<')
        .skip(1)
        .filter_map(|rest| rest.split_once('>').map(|(name, _)| name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn descendants_are_excluded_with_their_ancestor() {
        let ngs = [
            ("a", None),
            ("a1", Some("a")),
            ("a11", Some("a1")),
            ("b", None),
            ("b1", Some("b")),
        ];
        assert_eq!(
            descendants_closed(&set(&["a"]), ngs.iter().copied()),
            set(&["a", "a1", "a11"])
        );
        assert_eq!(
            descendants_closed(&set(&["a1"]), ngs.iter().copied()),
            set(&["a1", "a11"])
        );
        assert_eq!(descendants_closed(&set(&[]), ngs.iter().copied()), set(&[]));
        // An id no model has stays listed.
        assert_eq!(
            descendants_closed(&set(&["zz"]), ngs.iter().copied()),
            set(&["zz"])
        );
    }

    #[test]
    fn a_descriptor_type_draws_on_a_nodegroup_by_id_list_or_placeholder() {
        let excluded = set(&["x"]);
        let none = |_: &str| false;
        let j = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        assert!(descriptor_type_draws_on(
            &j(r#"{"nodegroup_id":"x","string_template":"<A>"}"#),
            &excluded,
            &none
        ));
        assert!(descriptor_type_draws_on(
            &j(r#"{"nodegroup_ids":["k","x"],"string_template":"<A>"}"#),
            &excluded,
            &none
        ));
        assert!(!descriptor_type_draws_on(
            &j(r#"{"nodegroup_id":"k","string_template":"<A> of <B>"}"#),
            &excluded,
            &none
        ));
        assert!(descriptor_type_draws_on(
            &j(r#"{"nodegroup_id":"k","string_template":"<A> of <B>"}"#),
            &excluded,
            &|name| name == "B"
        ));
        assert_eq!(
            placeholders("<A> of <B C>, plain").collect::<Vec<_>>(),
            vec!["A", "B C"]
        );
    }
}
