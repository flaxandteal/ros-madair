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

use std::collections::HashSet;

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
        models.iter().flat_map(|m| m.graph.nodegroups_slice()).map(|ng| {
            (ng.nodegroupid.as_str(), ng.parentnodegroup_id.as_deref())
        }),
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
            n.nodegroup_id.as_deref().is_some_and(|ng| excluded.contains(ng))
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
            d.name = None;
            r.resourceinstance.name = String::new();
        }
        if self.description {
            d.description = None;
        }
        if self.map_popup {
            d.map_popup = None;
        }
        if self.slug {
            d.slug = None;
        }
        if self.point {
            d.point = None;
        }
    }
}

/// The descriptor kinds (`name`, `description`, …) whose template, in ANY
/// function of `graph` that carries `descriptor_types`, draws on a nodegroup in
/// `excluded`. Read from the raw function config, so a function this build
/// does not know is still covered.
pub(crate) fn descriptor_kinds_over(graph: &StaticGraph, excluded: &HashSet<String>) -> Vec<String> {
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
                    .any(|n| n.nodegroup_id.as_deref().is_some_and(|ng| excluded.contains(ng)))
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
    template.split('<').skip(1).filter_map(|rest| rest.split_once('>').map(|(name, _)| name))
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
        assert_eq!(descendants_closed(&set(&["a"]), ngs.iter().copied()), set(&["a", "a1", "a11"]));
        assert_eq!(descendants_closed(&set(&["a1"]), ngs.iter().copied()), set(&["a1", "a11"]));
        assert_eq!(descendants_closed(&set(&[]), ngs.iter().copied()), set(&[]));
        // An id no model has stays listed.
        assert_eq!(descendants_closed(&set(&["zz"]), ngs.iter().copied()), set(&["zz"]));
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
        assert_eq!(placeholders("<A> of <B C>, plain").collect::<Vec<_>>(), vec!["A", "B C"]);
    }
}
