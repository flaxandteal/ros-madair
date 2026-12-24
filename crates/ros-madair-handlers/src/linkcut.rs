// SPDX-License-Identifier: AGPL-3.0-or-later
//! The VALUE edits of the tier's link cut, shared by the emitter (which cuts a
//! tiered head's stores) and the layered reader (which applies the same cut to
//! what a full layer under a tiered one still holds). Pure JSON; nothing here
//! decides WHICH targets are cut — the caller passes that as `is_cut`.
//!
//! A link value is, as alizarin's index extractor reads it: a bare target id, an
//! object carrying `resourceId`, or an array of either. [`cut_link_value`]
//! removes the cut targets and keeps the rest in order.

use serde_json::Value;

/// The key under which a tile's `data` carries its slice of the resource's
/// related-resource cache (titles of link targets).
pub const CACHE_KEY: &str = "__cache";

/// What [`cut_link_value`] did to a value.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkValueCut {
    /// No target of the value is cut (or it is not a link value at all).
    Unchanged,
    /// Some targets were cut; these remain.
    Kept(Value),
    /// Every target was cut: the node has no value left.
    Emptied,
}

fn target_of(item: &Value) -> Option<&str> {
    match item {
        Value::String(s) => Some(s.as_str()),
        Value::Object(m) => m.get("resourceId").and_then(Value::as_str),
        _ => None,
    }
}

/// The target ids a link value names (the same reading as the emitter's edge
/// rows for the core link datatypes).
pub fn link_targets(value: &Value) -> Vec<&str> {
    match value {
        Value::Array(items) => items.iter().filter_map(target_of).collect(),
        other => target_of(other).into_iter().collect(),
    }
}

/// `value` without the targets for which `is_cut` holds.
pub fn cut_link_value(value: &Value, is_cut: &dyn Fn(&str) -> bool) -> LinkValueCut {
    match value {
        Value::Array(items) => {
            let kept: Vec<Value> = items
                .iter()
                .filter(|item| !target_of(item).is_some_and(is_cut))
                .cloned()
                .collect();
            if kept.len() == items.len() {
                LinkValueCut::Unchanged
            } else if kept.is_empty() {
                LinkValueCut::Emptied
            } else {
                LinkValueCut::Kept(Value::Array(kept))
            }
        }
        other => match target_of(other).is_some_and(is_cut) {
            true => LinkValueCut::Emptied,
            false => LinkValueCut::Unchanged,
        },
    }
}

/// The key of the related-resource table in a cache (alizarin's value cache,
/// `{"resources": {target id: entry}, …}`), an entry being `{id, title, …}`.
pub const CACHE_RESOURCES: &str = "resources";

/// The related-resource entries of a cache or of one tile's slice of it, in
/// either form a head may carry:
///
/// - the table (alizarin alpha.160 on): `{"resources": {target id: entry}}`;
/// - by node (heads emitted before it): `{node id: entry | {"_": [entry, …]}}`.
///
/// A slice is read as the table when it has a `resources` object: a node id is
/// a UUID, so the two cannot be confused.
pub fn cache_entries(slice: &Value) -> Vec<&Value> {
    let Value::Object(map) = slice else {
        return Vec::new();
    };
    if let Some(Value::Object(table)) = map.get(CACHE_RESOURCES) {
        return table.values().collect();
    }
    let mut out = Vec::new();
    for entry in map.values() {
        match entry.get("_").and_then(Value::as_array) {
            Some(list) => out.extend(list.iter()),
            None => out.push(entry),
        }
    }
    out
}

/// `(target id, title)` of a cache entry: its `title`, else its descriptors'
/// name (in `language`, falling back as alizarin's descriptors do). `None` for
/// an entry with no id or no title to show.
pub fn entry_title<'a>(entry: &'a Value, language: Option<&str>) -> Option<(&'a str, String)> {
    let id = entry.get("id").and_then(Value::as_str)?;
    let title = match entry.get("title").and_then(Value::as_str) {
        Some(t) => Some(t.to_string()),
        None => entry.get("descriptors").and_then(|d| {
            serde_json::from_value::<alizarin_core::graph::StaticResourceDescriptors>(d.clone())
                .ok()?
                .get(alizarin_core::graph::DescriptorField::Name, language)
                .map(str::to_string)
        }),
    }?;
    (!title.is_empty()).then_some((id, title))
}

/// Remove the cut targets' entries from a cache or one tile's slice of it, in
/// either form (see [`cache_entries`]). By node, a node left with no entry
/// loses its key. Returns whether anything was removed.
pub fn cut_cache_slice(slice: &mut Value, is_cut: &dyn Fn(&str) -> bool) -> bool {
    let Value::Object(nodes) = slice else {
        return false;
    };
    let entry_cut = |e: &Value| e.get("id").and_then(Value::as_str).is_some_and(is_cut);
    if let Some(Value::Object(table)) = nodes.get_mut(CACHE_RESOURCES) {
        let before = table.len();
        table.retain(|id, entry| !(is_cut(id) || entry_cut(entry)));
        return table.len() != before;
    }
    let mut changed = false;
    nodes.retain(|_, entry| {
        if let Some(Value::Array(list)) = entry.get_mut("_") {
            let before = list.len();
            list.retain(|e| !entry_cut(e));
            changed |= list.len() != before;
            return !(list.is_empty() && before > 0);
        }
        let cut = entry_cut(entry);
        changed |= cut;
        !cut
    });
    changed
}

/// A `render_summary` (`{node id: [{id, title}, …]}`) without the cut targets:
/// `None` when nothing is left, the text unchanged when nothing was cut.
pub fn cut_render_summary(summary: &str, is_cut: &dyn Fn(&str) -> bool) -> Option<String> {
    let Ok(Value::Object(mut nodes)) = serde_json::from_str::<Value>(summary) else {
        return Some(summary.to_string());
    };
    let mut changed = false;
    nodes.retain(|_, list| {
        let Value::Array(items) = list else {
            return true;
        };
        let before = items.len();
        items.retain(|e| !e.get("id").and_then(Value::as_str).is_some_and(is_cut));
        changed |= items.len() != before;
        !(items.is_empty() && before > 0)
    });
    if !changed {
        return Some(summary.to_string());
    }
    if nodes.is_empty() {
        return None;
    }
    serde_json::to_string(&Value::Object(nodes)).ok()
}

/// Whether a tile's `data` still holds a value: any key but the cache slice
/// with a value other than JSON `null`.
pub fn tile_has_values<'a>(data: impl IntoIterator<Item = (&'a String, &'a Value)>) -> bool {
    data.into_iter()
        .any(|(k, v)| k != CACHE_KEY && !v.is_null())
}

/// Drop the tiles the link cut emptied. `changed` are the indices of the tiles
/// the cut edited; one of them that holds no value any more
/// ([`tile_has_values`]) is removed, unless a remaining tile names it as its
/// parent. Repeated to a fixpoint, so an emptied child goes before its emptied
/// parent is looked at. A tile the cut did not edit is never dropped.
///
/// `remains` says whether a tile will be in the result at all: the emitter
/// passes "its nodegroup is not excluded", so a child the field cut is about to
/// drop does not keep an emptied parent.
pub fn drop_emptied_tiles(
    tiles: &mut Vec<alizarin_core::StaticTile>,
    changed: &[usize],
    remains: &dyn Fn(&alizarin_core::StaticTile) -> bool,
) {
    let mut dropped: std::collections::HashSet<usize> = std::collections::HashSet::new();
    loop {
        let next = changed.iter().copied().find(|i| {
            !dropped.contains(i)
                && !tile_has_values(tiles[*i].data.iter())
                && !tiles.iter().enumerate().any(|(j, t)| {
                    !dropped.contains(&j)
                        && j != *i
                        && remains(t)
                        && t.parenttile_id.is_some()
                        && t.parenttile_id == tiles[*i].tileid
                })
        });
        match next {
            Some(i) => dropped.insert(i),
            None => break,
        };
    }
    if !dropped.is_empty() {
        let mut i = 0;
        tiles.retain(|_| {
            i += 1;
            !dropped.contains(&(i - 1))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_list_keeps_the_permitted_targets_in_order() {
        let cut = |id: &str| id == "x";
        let v =
            json!([{"resourceId": "a"}, {"resourceId": "x", "ontologyProperty": "p"}, "b", "x"]);
        assert_eq!(
            cut_link_value(&v, &cut),
            LinkValueCut::Kept(json!([{"resourceId": "a"}, "b"]))
        );
        assert_eq!(
            cut_link_value(&json!([{"resourceId": "x"}]), &cut),
            LinkValueCut::Emptied
        );
        assert_eq!(
            cut_link_value(&json!({"resourceId": "x"}), &cut),
            LinkValueCut::Emptied
        );
        assert_eq!(cut_link_value(&json!("x"), &cut), LinkValueCut::Emptied);
        assert_eq!(
            cut_link_value(&json!([{"resourceId": "a"}]), &cut),
            LinkValueCut::Unchanged
        );
        assert_eq!(
            cut_link_value(&json!({"en": "x"}), &cut),
            LinkValueCut::Unchanged
        );
        assert_eq!(cut_link_value(&json!(3), &cut), LinkValueCut::Unchanged);
        assert_eq!(link_targets(&v), vec!["a", "x", "b", "x"]);
    }

    #[test]
    fn cache_and_summary_lose_the_cut_targets() {
        let cut = |id: &str| id == "x";
        let mut slice = json!({
            "n1": {"id": "x", "title": "X"},
            "n2": {"_": [{"id": "a", "title": "A"}, {"id": "x", "title": "X"}]},
            "n3": {"_": [{"id": "x", "title": "X"}]},
            "n4": {"id": "a", "title": "A"}
        });
        assert!(cut_cache_slice(&mut slice, &cut));
        assert_eq!(
            slice,
            json!({"n2": {"_": [{"id": "a", "title": "A"}]}, "n4": {"id": "a", "title": "A"}})
        );
        assert!(!cut_cache_slice(&mut slice, &cut));
        let s = r#"{"n1":[{"id":"x","title":"X"}],"n2":[{"id":"a","title":"A"},{"id":"x","title":"X"}]}"#;
        assert_eq!(
            cut_render_summary(s, &cut).as_deref(),
            Some(r#"{"n2":[{"id":"a","title":"A"}]}"#)
        );
        assert_eq!(
            cut_render_summary(r#"{"n1":[{"id":"x","title":"X"}]}"#, &cut),
            None
        );
        let same = r#"{"n2":[{"id":"a","title":"A"}]}"#;
        assert_eq!(cut_render_summary(same, &cut).as_deref(), Some(same));
    }

    #[test]
    fn the_table_form_is_read_and_cut_as_the_node_form_is() {
        let cut = |id: &str| id == "x";
        let mut table = json!({"resources": {
            "a": {"id": "a", "title": "A"},
            "x": {"id": "x", "title": "X"},
            "d": {"id": "d", "descriptors": {"en": {"name": "D en"}, "ga": {"name": "D ga"}}},
            "f": {"id": "f", "descriptors": {"name": "F flat"}},
            "n": {"id": "n"}
        }});
        let titles = |v: &Value, lang: Option<&str>| -> Vec<(String, String)> {
            cache_entries(v)
                .into_iter()
                .filter_map(|e| entry_title(e, lang))
                .map(|(id, t)| (id.to_string(), t))
                .collect()
        };
        let got = titles(&table, Some("ga"));
        assert!(got.contains(&("a".into(), "A".into())));
        assert!(got.contains(&("d".into(), "D ga".into())));
        assert!(got.contains(&("f".into(), "F flat".into())));
        assert!(!got.iter().any(|(id, _)| id == "n"));
        assert!(cut_cache_slice(&mut table, &cut));
        assert!(table["resources"].get("x").is_none());
        assert!(table["resources"].get("a").is_some());
        assert!(!cut_cache_slice(&mut table, &cut));
        // By node, as an older head carries it.
        let by_node = json!({
            "n1": {"id": "a", "title": "A"},
            "n2": {"_": [{"id": "b", "title": "B"}, {"id": "c", "title": ""}]}
        });
        let got = titles(&by_node, None);
        assert_eq!(got.len(), 2);
        assert!(got.contains(&("b".into(), "B".into())));
    }

    fn tile(id: &str, parent: Option<&str>, data: Value) -> alizarin_core::StaticTile {
        serde_json::from_value(json!({
            "tileid": id, "nodegroup_id": "ng", "parenttile_id": parent,
            "resourceinstance_id": "r", "sortorder": 0, "provisionaledits": null, "data": data
        }))
        .unwrap()
    }

    #[test]
    fn an_emptied_tile_is_dropped_unless_a_remaining_tile_is_its_child() {
        let ids = |tiles: &[alizarin_core::StaticTile]| -> Vec<String> {
            tiles.iter().map(|t| t.tileid.clone().unwrap()).collect()
        };
        let mut tiles = vec![
            tile("emptied", None, json!({"a": null})),
            tile("parent", None, json!({"a": null})),
            tile("child", Some("parent"), json!({"b": "x"})),
            tile("never-had-a-value", None, json!({"a": null})),
            tile("kept-value", None, json!({"a": null, "b": 1})),
            tile("grandparent", None, json!({"a": null})),
            tile(
                "emptied-child",
                Some("grandparent"),
                json!({"a": null, "__cache": {}}),
            ),
        ];
        // Every tile but "never-had-a-value" and "child" was edited by the cut.
        drop_emptied_tiles(&mut tiles, &[0, 1, 4, 5, 6], &|_| true);
        // The emptied child goes first, and then its emptied parent.
        assert_eq!(
            ids(&tiles),
            ["parent", "child", "never-had-a-value", "kept-value"]
        );
        // A child that will not be in the result keeps no parent.
        drop_emptied_tiles(&mut tiles, &[0], &|t| t.tileid.as_deref() != Some("child"));
        assert_eq!(ids(&tiles), ["child", "never-had-a-value", "kept-value"]);
    }

    #[test]
    fn a_tile_with_only_nulls_and_cache_has_no_values() {
        let data: std::collections::BTreeMap<String, Value> = [
            ("a".to_string(), Value::Null),
            (CACHE_KEY.to_string(), json!({})),
        ]
        .into();
        assert!(!tile_has_values(&data));
        let data: std::collections::BTreeMap<String, Value> = [("a".to_string(), json!(""))].into();
        assert!(tile_has_values(&data));
    }
}
