// SPDX-License-Identifier: AGPL-3.0-or-later
//! The reader-side SQL of the native text index, shared by every consumer:
//! the composed `text_index` view, the footer read (tokeniser id + statistics)
//! and the ranked (BM25) search statement.
//!
//! `ros-madair-duck` runs these natively and `ros-madair-wasm` hands them to
//! duckdb-wasm, so a browser composes layers, refuses a foreign tokeniser and
//! scores hits exactly as the native reader does. Nothing here executes SQL.
//!
//! The filter leaf ([`Expr::Text`](ros_madair_query::Expr::Text)) is lowered in
//! the sibling `text` module; this module is what a reader needs AROUND it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use alizarin_core::graph::StaticGraph;
use ros_madair_handlers::text::{
    is_text_datatype, tokenize, TextStats, DESCRIPTOR_NODEGROUP, FIELD_DESCRIPTION, FIELD_NAME,
    KV_STATS, KV_TOKENIZER, TEXT_FILE_PREFIX, TOKENIZER_ID,
};
use ros_madair_query::{Descriptor, TextField};

use crate::text::term_cond;
use crate::{sql_lit, CompileError};

/// The columns of a postings row, in store order.
pub const TEXT_COLS: &str = "term, resource_id, graph_id, nodegroup_id, node_id, tf, dl";

/// BM25 term-frequency saturation.
pub const BM25_K1: f64 = 1.2;
/// BM25 length normalisation.
pub const BM25_B: f64 = 0.75;

/// What ONE layer contributes to the `text_index` composition (base first).
#[derive(Debug, Clone, Default)]
pub struct TextLayer {
    /// The layer's text store files (paths or URLs); empty = no index.
    pub text_files: Vec<String>,
    /// The `<X>` of every `resources_<X>` / `tiles_<X>` store in the layer.
    pub stores: BTreeSet<String>,
    /// Table-source expression over the layer's tiles (`read_parquet(…)`).
    pub tiles_src: Option<String>,
    /// Table-source expression over the layer's entry table.
    pub resources_src: Option<String>,
}

/// A layer's resources that no text store covers: layer `layer` (stack index,
/// base = 0) has `resources_<store>.parquet` / `tiles_<store>.parquet` but no
/// `text_<store>.parquet`. `store` is the graph id for a head, `slice` for an
/// offline slice's layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextGap {
    pub layer: usize,
    pub store: String,
}

/// `['a', 'b']`: a SQL list literal of file paths / URLs.
pub fn file_list(files: &[String]) -> String {
    let list = files
        .iter()
        .map(|f| format!("'{}'", sql_lit(f)))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{list}]")
}

/// `text_<X>.parquet` → `X`, for any of the store prefixes (`file` may be a
/// path or URL; only its last segment is read).
pub fn store_stem(file: &str, prefix: &str) -> Option<String> {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    name.strip_prefix(prefix)
        .map(|rest| rest.strip_suffix(".parquet").unwrap_or(rest).to_string())
}

/// The stores each layer holds that no text store of that layer covers.
pub fn text_gaps(layers: &[TextLayer]) -> Vec<TextGap> {
    let mut gaps = Vec::new();
    for (i, layer) in layers.iter().enumerate() {
        let indexed: BTreeSet<String> = layer
            .text_files
            .iter()
            .filter_map(|f| store_stem(f, TEXT_FILE_PREFIX))
            .collect();
        for store in layer.stores.difference(&indexed) {
            gaps.push(TextGap {
                layer: i,
                store: store.clone(),
            });
        }
    }
    gaps
}

/// The `SELECT` that composes the layers' text stores into the `text_index`
/// view (wrap it as `CREATE VIEW text_index AS …`). `None` when no layer has a
/// text store.
///
/// A lower layer's posting is hidden when a HIGHER layer carries the tile it
/// came from (`resource_id`, `nodegroup_id`), or the resource's entry row for a
/// descriptor posting — whether or not that higher layer has a text store, so
/// text an overlay cleared does not stay findable. `excluded` is the reader's
/// tier field cut: rows of those nodegroups are dropped from every layer.
pub fn text_index_select(layers: &[TextLayer], excluded: &HashSet<String>) -> Option<String> {
    let cut = if excluded.is_empty() {
        String::new()
    } else {
        let mut ngs: Vec<&String> = excluded.iter().collect();
        ngs.sort();
        format!(
            "base.nodegroup_id NOT IN ({})",
            ngs.iter()
                .map(|ng| format!("'{}'", sql_lit(ng)))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let mut parts = Vec::new();
    for (i, layer) in layers.iter().enumerate() {
        if layer.text_files.is_empty() {
            continue;
        }
        let mut higher = Vec::new();
        for above in &layers[i + 1..] {
            if let Some(tiles) = &above.tiles_src {
                higher.push(format!("SELECT resource_id, nodegroup_id FROM {tiles}"));
            }
            if let Some(resources) = &above.resources_src {
                higher.push(format!(
                    "SELECT resource_id, '{DESCRIPTOR_NODEGROUP}' AS nodegroup_id \
                     FROM {resources}"
                ));
            }
        }
        let mut conds = Vec::new();
        if !cut.is_empty() {
            conds.push(cut.clone());
        }
        if !higher.is_empty() {
            conds.push(format!(
                "NOT EXISTS (SELECT 1 FROM ({}) h WHERE h.resource_id = base.resource_id \
                 AND h.nodegroup_id = base.nodegroup_id)",
                higher.join(" UNION ALL ")
            ));
        }
        let filter = if conds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conds.join(" AND "))
        };
        parts.push(format!(
            "SELECT {TEXT_COLS} FROM read_parquet({}, union_by_name=true) base{filter}",
            file_list(&layer.text_files)
        ));
    }
    (!parts.is_empty()).then(|| parts.join("\nUNION ALL\n"))
}

/// The statement that reads the tokeniser id and statistics from the footers of
/// `files`. Columns: `file_name`, key, value (all VARCHAR). Feed its rows to
/// [`read_footers`].
pub fn footer_sql(files: &[String]) -> String {
    format!(
        "SELECT file_name, decode(key) AS key, decode(value) AS value \
         FROM parquet_kv_metadata({}) \
         WHERE decode(key) IN ('{KV_TOKENIZER}', '{KV_STATS}')",
        file_list(files)
    )
}

/// Check one layer's footer rows (`(file_name, key, value)`, from
/// [`footer_sql`]) and add its statistics into `stats`. Returns the first reason
/// text queries must be refused, if any: a file with no tokeniser id, a
/// tokeniser this build does not implement, or unreadable statistics. Readable
/// files are still added up when another file is refused.
pub fn read_footers(
    layer: usize,
    files: &[String],
    rows: impl IntoIterator<Item = (String, String, String)>,
    stats: &mut TextStats,
) -> Option<String> {
    let mut refusal: Option<String> = None;
    let mut refuse = |why: String| {
        refusal.get_or_insert(why);
    };
    let mut seen: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    for (file, key, value) in rows {
        let entry = seen.entry(file).or_default();
        if key == KV_TOKENIZER {
            entry.0 = Some(value);
        } else {
            entry.1 = Some(value);
        }
    }
    if seen.len() != files.len() {
        refuse(format!(
            "layer {layer}: a text index file carries no tokeniser id — it was not \
             written by a Rós Madair emitter; re-emit the head"
        ));
    }
    for (file, (tokenizer, file_stats)) in seen {
        match tokenizer.as_deref() {
            Some(TOKENIZER_ID) => {}
            found => {
                refuse(format!(
                    "layer {layer}: text index {file} was built with tokeniser {} but this \
                     reader implements '{TOKENIZER_ID}' — its terms would not match; re-emit \
                     the head (or upgrade the reader)",
                    found.map_or("<none>".to_string(), |t| format!("'{t}'"))
                ));
                continue;
            }
        }
        match file_stats.as_deref().map(serde_json::from_str::<TextStats>) {
            Some(Ok(s)) => {
                stats.docs += s.docs;
                for (node, f) in s.fields {
                    let sum = stats.fields.entry(node).or_default();
                    sum.docs += f.docs;
                    sum.len += f.len;
                }
            }
            _ => refuse(format!(
                "layer {layer}: text index {file} has no readable statistics \
                 ('{KV_STATS}'); re-emit the head"
            )),
        }
    }
    refusal
}

/// A ranked search request, already resolved to what the SQL needs.
pub struct SearchSpec<'a> {
    /// The user's text; split with the index's tokeniser.
    pub text: &'a str,
    /// Restrict to these fields; empty = every indexed field.
    pub fields: &'a [TextField],
    /// The LAST term matches as a prefix (as-you-type).
    pub prefix: bool,
    pub limit: usize,
    /// Restrict to this model's resources.
    pub model: Option<&'a StaticGraph>,
    /// The model a `TextField::Path` alias is looked up in (normally `model`, or
    /// the structured filter's model).
    pub path_graph: Option<&'a StaticGraph>,
    /// A compiled matching-ids `SELECT` (a `resource_id` column): keep only the
    /// resources it returns.
    pub filter_select: Option<&'a str>,
    /// The index's statistics, added up over the layers ([`read_footers`]).
    pub stats: &'a TextStats,
    /// The reader's tier field cut: naming one of these fields is refused.
    pub excluded_nodegroups: &'a HashSet<String>,
}

/// The ranked search statement: the resources in which EVERY term occurs, best
/// first, as rows `(resource_id, graph_id, score)`. `None` when the text holds
/// no term or `limit` is 0 (no hits; nothing to run).
///
/// Score is BM25 ([`BM25_K1`], [`BM25_B`]) summed over every matched posting;
/// `df` is counted from the composed view, `N` and each field's `avgdl` come
/// from `stats`. See `DuckReader::search` for the full definition and what the
/// statistics mean under layers.
pub fn search_sql(spec: &SearchSpec<'_>) -> Result<Option<String>, CompileError> {
    let terms = tokenize(spec.text);
    if terms.is_empty() || spec.limit == 0 {
        return Ok(None);
    }
    // Scope: model + fields.
    let mut scope: Vec<String> = Vec::new();
    if let Some(model) = spec.model {
        scope.push(format!("graph_id = '{}'", sql_lit(&model.graphid)));
    }
    let mut nodes: Vec<String> = Vec::new();
    for field in spec.fields {
        let id = match field {
            TextField::Descriptor(Descriptor::Name) => FIELD_NAME.to_string(),
            TextField::Descriptor(Descriptor::Description) => FIELD_DESCRIPTION.to_string(),
            TextField::Path(path) => {
                let graph = spec.path_graph.ok_or_else(|| {
                    CompileError(format!(
                        "search: field '{path}' is a node path — set `model` (or a \
                         `filter`) so it can be resolved"
                    ))
                })?;
                let node = graph.find_node_by_alias(path).ok_or_else(|| {
                    CompileError(format!("search: unknown field alias '{path}'"))
                })?;
                if !is_text_datatype(&node.datatype) {
                    return Err(CompileError(format!(
                        "search: '{path}' is a '{}' node, not a string field",
                        node.datatype
                    )));
                }
                if let Some(ng) = node.nodegroup_id.as_ref() {
                    if spec.excluded_nodegroups.contains(ng) {
                        return Err(CompileError(format!(
                            "denied: '{path}' is out of scope for this tier \
                             (nodegroup '{ng}' was excluded at emit)"
                        )));
                    }
                }
                node.nodeid.clone()
            }
        };
        if !nodes.contains(&id) {
            nodes.push(id);
        }
    }
    if !nodes.is_empty() {
        scope.push(format!(
            "node_id IN ({})",
            nodes
                .iter()
                .map(|n| format!("'{}'", sql_lit(n)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let scope = if scope.is_empty() {
        String::new()
    } else {
        format!("{} AND ", scope.join(" AND "))
    };
    // One arm per distinct term; the prefix term is the last one typed.
    let last = terms.len() - 1;
    let mut seen: HashSet<(&str, bool)> = HashSet::new();
    let mut arms = Vec::new();
    for (i, term) in terms.iter().enumerate() {
        let prefix = spec.prefix && i == last;
        if !seen.insert((term.as_str(), prefix)) {
            continue;
        }
        let ti = arms.len();
        let cond = term_cond(term, prefix);
        arms.push(if prefix {
            format!(
                "SELECT {ti} AS ti, resource_id, any_value(graph_id) AS graph_id, node_id, \
                 sum(tf)::DOUBLE AS tf, any_value(dl)::DOUBLE AS dl \
                 FROM text_index WHERE {scope}{cond} \
                 GROUP BY resource_id, nodegroup_id, node_id"
            )
        } else {
            format!(
                "SELECT {ti} AS ti, resource_id, graph_id, node_id, \
                 tf::DOUBLE AS tf, dl::DOUBLE AS dl \
                 FROM text_index WHERE {scope}{cond}"
            )
        });
    }
    let filter = match spec.filter_select {
        Some(select) => format!(" WHERE resource_id IN ({select})"),
        None => String::new(),
    };
    // Per-field average lengths, inline (a handful of rows).
    let avgdl: Vec<String> = spec
        .stats
        .fields
        .iter()
        .filter(|(_, f)| f.docs > 0)
        .map(|(node, f)| {
            format!(
                "('{}', {:?}::DOUBLE)",
                sql_lit(node),
                f.len as f64 / f.docs as f64
            )
        })
        .collect();
    let fields_cte = if avgdl.is_empty() {
        "SELECT NULL::VARCHAR AS node_id, NULL::DOUBLE AS avgdl WHERE false".to_string()
    } else {
        format!(
            "SELECT * FROM (VALUES {}) v(node_id, avgdl)",
            avgdl.join(", ")
        )
    };
    let n = spec.stats.docs as f64;
    Ok(Some(format!(
        "WITH q AS MATERIALIZED ({arms}),
         f AS ({fields_cte}),
         df AS (SELECT ti, count(DISTINCT resource_id)::DOUBLE AS df FROM q GROUP BY ti),
         m AS (SELECT resource_id FROM q{filter} GROUP BY resource_id \
               HAVING count(DISTINCT ti) = {n_terms})
         SELECT q.resource_id AS resource_id, any_value(q.graph_id) AS graph_id,
                round(sum(ln(1 + (greatest({n:?}, df.df) - df.df + 0.5) / (df.df + 0.5))
                          * q.tf * ({k1:?} + 1)
                          / (q.tf + {k1:?} * (1 - {b:?} + {b:?} * q.dl / coalesce(f.avgdl, q.dl)))), 6)
                  AS score
         FROM q JOIN m ON m.resource_id = q.resource_id
                JOIN df ON df.ti = q.ti
                LEFT JOIN f ON f.node_id = q.node_id
         GROUP BY q.resource_id
         ORDER BY score DESC, q.resource_id
         LIMIT {limit}",
        arms = arms.join("\nUNION ALL\n"),
        n_terms = arms.len(),
        k1 = BM25_K1,
        b = BM25_B,
        limit = spec.limit,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ros_madair_handlers::text::FieldStats;

    fn layer(text: &[&str], stores: &[&str], tiles: Option<&str>, res: Option<&str>) -> TextLayer {
        TextLayer {
            text_files: text.iter().map(|s| s.to_string()).collect(),
            stores: stores.iter().map(|s| s.to_string()).collect(),
            tiles_src: tiles.map(str::to_string),
            resources_src: res.map(str::to_string),
        }
    }

    #[test]
    fn a_layer_without_a_text_store_is_a_gap_and_still_shadows() {
        let layers = [
            layer(&["b/text_g.parquet"], &["g"], Some("T0"), Some("R0")),
            layer(&[], &["g"], Some("T1"), Some("R1")),
        ];
        assert_eq!(
            text_gaps(&layers),
            vec![TextGap {
                layer: 1,
                store: "g".into()
            }]
        );
        let sql = text_index_select(&layers, &HashSet::new()).unwrap();
        // Only the base contributes rows, and the overlay's tiles + entries hide them.
        assert_eq!(sql.matches("read_parquet(['b/text_g.parquet']").count(), 1);
        assert!(sql.contains("FROM T1") && sql.contains("FROM R1"), "{sql}");
        assert!(!sql.contains("T0"), "a layer is not shadowed by itself: {sql}");
        assert!(!sql.to_uppercase().contains("OVER ("), "no window: {sql}");
    }

    #[test]
    fn no_text_store_anywhere_is_no_view() {
        assert!(text_index_select(&[layer(&[], &["g"], None, None)], &HashSet::new()).is_none());
    }

    #[test]
    fn excluded_nodegroups_are_cut_from_the_view() {
        let excluded: HashSet<String> = ["ng-secret".to_string()].into();
        let sql =
            text_index_select(&[layer(&["text_g.parquet"], &["g"], None, None)], &excluded).unwrap();
        assert!(sql.contains("base.nodegroup_id NOT IN ('ng-secret')"), "{sql}");
    }

    #[test]
    fn footers_add_up_and_a_foreign_tokeniser_is_refused() {
        let files = vec!["a".to_string(), "b".to_string()];
        let stats_json = r#"{"docs":3,"fields":{"n":{"docs":2,"len":10}}}"#;
        let mut stats = TextStats::default();
        let ok = read_footers(
            0,
            &files,
            vec![
                ("a".into(), KV_TOKENIZER.into(), TOKENIZER_ID.into()),
                ("a".into(), KV_STATS.into(), stats_json.into()),
                ("b".into(), KV_TOKENIZER.into(), TOKENIZER_ID.into()),
                ("b".into(), KV_STATS.into(), stats_json.into()),
            ],
            &mut stats,
        );
        assert_eq!(ok, None);
        assert_eq!(stats.docs, 6);
        assert_eq!(stats.fields["n"], FieldStats { docs: 4, len: 20 });

        let mut stats = TextStats::default();
        let why = read_footers(
            2,
            &files[..1],
            vec![("a".into(), KV_TOKENIZER.into(), "other-9".into())],
            &mut stats,
        )
        .expect("refused");
        assert!(why.contains("'other-9'") && why.contains(TOKENIZER_ID), "{why}");

        let why = read_footers(0, &files, Vec::new(), &mut TextStats::default()).expect("refused");
        assert!(why.contains("no tokeniser id"), "{why}");
    }

    #[test]
    fn search_sql_shape() {
        let mut stats = TextStats {
            docs: 10,
            ..Default::default()
        };
        stats
            .fields
            .insert(FIELD_NAME.to_string(), FieldStats { docs: 4, len: 10 });
        let none = HashSet::new();
        let spec = |text: &'static str, prefix, limit| SearchSpec {
            text,
            fields: &[TextField::Descriptor(Descriptor::Name)],
            prefix,
            limit,
            model: None,
            path_graph: None,
            filter_select: Some("SELECT resource_id FROM x"),
            stats: &stats,
            excluded_nodegroups: &none,
        };
        assert_eq!(search_sql(&spec("  ,, ", false, 5)).unwrap(), None);
        assert_eq!(search_sql(&spec("mor", false, 0)).unwrap(), None);
        let sql = search_sql(&spec("Aonach Mó", true, 5)).unwrap().unwrap();
        assert!(sql.contains("term = 'aonach'"), "{sql}");
        assert!(sql.contains("term >= 'mo' AND term < 'mp'"), "{sql}");
        assert!(sql.contains(&format!("node_id IN ('{FIELD_NAME}')")), "{sql}");
        assert!(sql.contains("resource_id IN (SELECT resource_id FROM x)"), "{sql}");
        assert!(sql.contains("2.5::DOUBLE"), "avgdl inline: {sql}");
        assert!(sql.contains("greatest(10.0, df.df)"), "{sql}");
        assert!(sql.trim_end().ends_with("LIMIT 5"), "{sql}");
    }

    #[test]
    fn a_path_field_needs_a_model() {
        let stats = TextStats::default();
        let none = HashSet::new();
        let err = search_sql(&SearchSpec {
            text: "x",
            fields: &[TextField::Path("notes".into())],
            prefix: false,
            limit: 1,
            model: None,
            path_graph: None,
            filter_select: None,
            stats: &stats,
            excluded_nodegroups: &none,
        })
        .unwrap_err();
        assert!(err.0.contains("set `model`"), "{}", err.0);
    }
}
