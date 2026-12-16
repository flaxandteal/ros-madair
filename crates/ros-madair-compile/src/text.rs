// SPDX-License-Identifier: AGPL-3.0-or-later
//! Lowering of the full-text leaf ([`Expr::Text`]) to semijoins on the
//! `text_index` view — the composed view over the optional
//! `text_<graphid>.parquet` postings stores (schema:
//! [`ros_madair_handlers::text`]).
//!
//! One pruned scan per term, intersected:
//!
//! ```text
//! (SELECT DISTINCT resource_id FROM text_index WHERE graph_id = G AND term = 'aonach')
//! INTERSECT
//! (SELECT DISTINCT resource_id FROM text_index WHERE graph_id = G AND term >= 'mo' AND term < 'mp')
//! ```
//!
//! The store is sorted by `term`, so `term = …` and the prefix range both prune
//! on row-group min/max; `graph_id` is constant per file, so other models' files
//! are skipped on their statistics. The result is a set of `resource_id`s like
//! every other leaf, so it composes under `All`/`Any`/`Not` and inside a hop.
//!
//! **Model scope** is the `graph_id` column (the model in scope: `Query.model`,
//! or the hop's `model` inside an `OnLink`/`OnBacklink` `where`). It is a column
//! rather than a nodegroup test because a descriptor posting belongs to no
//! nodegroup.
//!
//! **What this module does NOT check**: that the reader has a `text_index` view
//! at all, and that it was built with this tokeniser. The compiler's capability
//! flags are a fixed positional list shared with the other consumers, so the
//! reader checks both before it compiles ([`ros_madair_query::uses_text`] tells
//! it whether a query needs the index). The tier's nodegroup cut is applied in
//! two places: a `fields` entry that names an excluded field is refused here
//! ([`check_tier`]), and the reader builds `text_index` without the excluded
//! nodegroups' rows.

use std::collections::HashSet;

use alizarin_core::graph::StaticGraph;
use ros_madair_handlers::text::{
    is_text_datatype, prefix_upper, tokenize, FIELD_DESCRIPTION, FIELD_NAME,
};
use ros_madair_query::{Descriptor, TextField, TextMode};

use crate::{resolve, sql_lit, CompileError};

/// The `node_id` values a `fields` restriction selects, in order, de-duplicated.
/// A path must resolve to a string node of `graph`.
fn field_node_ids(graph: &StaticGraph, fields: &[TextField]) -> Result<Vec<String>, CompileError> {
    let mut out: Vec<String> = Vec::new();
    for field in fields {
        let id = match field {
            TextField::Descriptor(Descriptor::Name) => FIELD_NAME.to_string(),
            TextField::Descriptor(Descriptor::Description) => FIELD_DESCRIPTION.to_string(),
            TextField::Path(path) => {
                let (node, _) = resolve(graph, path)?;
                if !is_text_datatype(&node.datatype) {
                    return Err(CompileError(format!(
                        "text filter: '{path}' is a '{}' node, not a string field — the text \
                         index covers string nodes and the resource descriptors \
                         ({{\"descriptor\": \"name\"}} / {{\"descriptor\": \"description\"}})",
                        node.datatype
                    )));
                }
                node.nodeid.clone()
            }
        };
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

/// Lower `Text { query, fields, mode }` under `graph` to a `SELECT` of distinct
/// `resource_id`s.
pub(crate) fn lower(
    graph: &StaticGraph,
    query: &str,
    fields: &[TextField],
    mode: TextMode,
) -> Result<String, CompileError> {
    let terms = tokenize(query);
    if terms.is_empty() {
        return Err(CompileError(format!(
            "text filter: '{query}' has no searchable term (a term is a run of letters or \
             digits)"
        )));
    }
    let mut scope = format!("graph_id = '{}'", sql_lit(&graph.graphid));
    let nodes = field_node_ids(graph, fields)?;
    match nodes.as_slice() {
        [] => {}
        [one] => scope.push_str(&format!(" AND node_id = '{}'", sql_lit(one))),
        many => scope.push_str(&format!(
            " AND node_id IN ({})",
            many.iter()
                .map(|n| format!("'{}'", sql_lit(n)))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
    // Repeated terms add nothing to an AND; keep first occurrences. The prefix
    // term is the LAST one typed, whatever came before it.
    let last = terms.len() - 1;
    let mut seen: HashSet<(&str, bool)> = HashSet::new();
    let mut parts = Vec::with_capacity(terms.len());
    for (i, term) in terms.iter().enumerate() {
        let prefix = mode == TextMode::Prefix && i == last;
        if !seen.insert((term.as_str(), prefix)) {
            continue;
        }
        parts.push(format!(
            "SELECT DISTINCT resource_id FROM text_index WHERE {scope} AND {}",
            term_cond(term, prefix)
        ));
    }
    Ok(match parts.as_slice() {
        [one] => one.clone(),
        many => format!("({})", many.join(")\nINTERSECT\n(")),
    })
}

/// The `term` predicate for one query term: equality, or the half-open range
/// of every token that starts with it.
pub fn term_cond(term: &str, prefix: bool) -> String {
    if !prefix {
        return format!("term = '{}'", sql_lit(term));
    }
    match prefix_upper(term) {
        Some(upper) => format!(
            "term >= '{}' AND term < '{}'",
            sql_lit(term),
            sql_lit(&upper)
        ),
        None => format!("term >= '{}'", sql_lit(term)),
    }
}

/// The tier check for a `Text` leaf: a `fields` entry that resolves into an
/// excluded nodegroup is refused (the same audited deny the other leaves give).
/// An unrestricted `Text` is not refused — it searches what the tier carries;
/// the excluded nodegroups have no rows in the store (and the reader's
/// `text_index` view filters them out regardless).
pub(crate) fn check_tier(
    graph: &StaticGraph,
    fields: &[TextField],
    excluded: &HashSet<String>,
) -> Result<(), CompileError> {
    for field in fields {
        if let TextField::Path(path) = field {
            if let Ok((_, ng)) = resolve(graph, path) {
                if excluded.contains(&ng) {
                    return Err(CompileError(format!(
                        "denied: '{path}' is out of scope for this tier \
                         (nodegroup '{ng}' was excluded at emit)"
                    )));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile_query;
    use alizarin_core::graph::StaticGraph;
    use ros_madair_query::{Expr, Measure, Query};
    use serde_json::json;

    fn graph() -> StaticGraph {
        let mut g: StaticGraph = serde_json::from_value(json!({
            "graphid": "g", "name": "G",
            "root": {"nodeid": "root", "name": "G", "datatype": "semantic", "graph_id": "g"},
            "nodes": [
                {"nodeid": "root", "name": "G", "datatype": "semantic", "graph_id": "g"},
                {"nodeid": "n-link", "name": "Related", "alias": "related",
                 "datatype": "resource-instance-list", "nodegroup_id": "ng-link",
                 "graph_id": "g", "is_collector": true},
                {"nodeid": "n-name", "name": "Label", "alias": "label",
                 "datatype": "string", "nodegroup_id": "ng-name",
                 "graph_id": "g", "is_collector": true},
            ],
            "nodegroups": [
                {"nodegroupid": "ng-link", "cardinality": "n", "parentnodegroup_id": null},
                {"nodegroupid": "ng-name", "cardinality": "1", "parentnodegroup_id": null},
            ],
            "edges": [
                {"domainnode_id": "root", "rangenode_id": "n-link", "graph_id": "g"},
                {"domainnode_id": "root", "rangenode_id": "n-name", "graph_id": "g"},
            ],
        }))
        .unwrap();
        g.build_indices();
        g
    }

    fn text(query: &str, fields: Vec<TextField>, mode: TextMode) -> Expr {
        Expr::Text {
            query: query.into(),
            fields,
            mode,
        }
    }

    fn compile(expr: Expr, excluded: &[&str]) -> Result<String, CompileError> {
        let g = graph();
        let registry = ros_madair_handlers::default_registry();
        let excluded: HashSet<String> = excluded.iter().map(|s| s.to_string()).collect();
        compile_query(
            &Query {
                model: "g".into(),
                r#where: Some(expr),
                measures: vec![Measure::SelectIds],
                limit: None,
            },
            &g,
            &[&g],
            &registry,
            false,
            true,
            false,
            false,
            false,
            false,
            &excluded,
        )
    }

    #[test]
    fn one_term_is_one_pruned_scan_scoped_to_the_model() {
        assert_eq!(
            compile(text("Mór", vec![], TextMode::Terms), &[]).unwrap(),
            "SELECT DISTINCT resource_id FROM text_index WHERE graph_id = 'g' AND term = 'mor'"
        );
    }

    #[test]
    fn terms_intersect_and_only_the_last_is_a_prefix() {
        let sql = compile(text("Aonach mó", vec![], TextMode::Prefix), &[]).unwrap();
        assert_eq!(
            sql,
            "(SELECT DISTINCT resource_id FROM text_index WHERE graph_id = 'g' AND term = 'aonach')\n\
             INTERSECT\n\
             (SELECT DISTINCT resource_id FROM text_index WHERE graph_id = 'g' \
             AND term >= 'mo' AND term < 'mp')"
        );
        // A repeated term is one scan; the same word as whole term AND prefix is two.
        let sql = compile(text("mill mill", vec![], TextMode::Terms), &[]).unwrap();
        assert_eq!(sql.matches("FROM text_index").count(), 1);
        let sql = compile(text("mill mill", vec![], TextMode::Prefix), &[]).unwrap();
        assert_eq!(sql.matches("FROM text_index").count(), 2);
    }

    #[test]
    fn fields_restrict_by_node_id() {
        let sql = compile(
            text(
                "x",
                vec![TextField::name(), "label".into(), TextField::name()],
                TextMode::Terms,
            ),
            &[],
        )
        .unwrap();
        assert!(sql.contains("node_id IN ('__name', 'n-name')"), "{sql}");
        let sql = compile(
            text("x", vec![TextField::description()], TextMode::Terms),
            &[],
        )
        .unwrap();
        assert!(sql.contains("node_id = '__description'"), "{sql}");
        let err = compile(text("x", vec!["related".into()], TextMode::Terms), &[]).unwrap_err();
        assert!(err.0.contains("not a string field"), "{err}");
        let err = compile(text("x", vec!["nope".into()], TextMode::Terms), &[]).unwrap_err();
        assert!(err.0.contains("unknown path alias"), "{err}");
    }

    #[test]
    fn a_query_with_no_term_is_an_error() {
        let err = compile(text(" — ", vec![], TextMode::Terms), &[]).unwrap_err();
        assert!(err.0.contains("no searchable term"), "{err}");
    }

    #[test]
    fn quotes_in_terms_cannot_break_out() {
        // The tokeniser never yields a quote, but the literal is escaped anyway.
        assert_eq!(term_cond("o'x", false), "term = 'o''x'");
        assert_eq!(term_cond("o'", true), "term >= 'o''' AND term < 'o('");
    }

    #[test]
    fn the_tier_refuses_a_named_excluded_field_but_not_an_unrestricted_search() {
        let err = compile(
            text("x", vec!["label".into()], TextMode::Terms),
            &["ng-name"],
        )
        .unwrap_err();
        assert!(
            err.0.starts_with("denied:") && err.0.contains("ng-name"),
            "{err}"
        );
        // Buried under Not / All it is still refused.
        let buried = Expr::All(vec![Expr::Not(Box::new(text(
            "x",
            vec!["label".into()],
            TextMode::Terms,
        )))]);
        assert!(compile(buried, &["ng-name"]).is_err());
        assert!(compile(text("x", vec![], TextMode::Terms), &["ng-name"]).is_ok());
        assert!(compile(
            text("x", vec![TextField::name()], TextMode::Terms),
            &["ng-name"]
        )
        .is_ok());
    }

    #[test]
    fn text_composes_as_a_set_and_is_a_typed_positive() {
        // All([Text, Not(Text)]) is a relative complement: no scan of the model's tiles.
        let sql = compile(
            Expr::All(vec![
                text("a", vec![], TextMode::Terms),
                Expr::Not(Box::new(text("b", vec![], TextMode::Terms))),
            ]),
            &[],
        )
        .unwrap();
        assert!(!sql.contains("FROM tiles"), "{sql}");
        assert!(sql.contains("EXCEPT"), "{sql}");
        // Inside a hop the scope is the hop's model.
        let sql = compile(
            Expr::OnLink {
                path: "related".into(),
                model: "g".into(),
                r#where: Box::new(text("a b", vec![], TextMode::Terms)),
            },
            &[],
        )
        .unwrap();
        assert_eq!(sql.matches("graph_id = 'g' AND term").count(), 2, "{sql}");
    }
}
