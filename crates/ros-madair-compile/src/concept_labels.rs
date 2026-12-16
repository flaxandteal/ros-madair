// SPDX-License-Identifier: AGPL-3.0-or-later
//! The `concept_labels` view: the reader-side SQL over each layer's
//! `concept_labels.parquet` (`ros_madair_format::CONCEPT_LABELS_FILE`),
//! shared by `ros-madair-duck` (which runs it) and `ros-madair-wasm` (which
//! hands it to duckdb-wasm). Nothing here executes SQL.
//!
//! # Columns
//!
//! `concept_id, collection_id, lang, kind, text, value_id, parent_id, depth` —
//! always all eight, whatever a layer's file holds: a column a file lacks reads
//! as NULL (a hand-built synonym file needs only the first five).
//!
//! # Layer rule
//!
//! A layer with no labels file hides nothing. Across the layers that have one:
//!
//! - **`pref`, `note`, `collection`** (one value per language) — the TOPMOST
//!   layer that states a `(collection_id, concept_id, lang, kind)` replaces the
//!   lower layers' rows for that key. So an overlay corrects the English
//!   preferred label of one concept with one row, and the concept's Irish label,
//!   its scope note and everything else in the vocabulary fall through.
//! - **`alt`, `hidden`** (many values) — the UNION of every layer's rows, one row
//!   per distinct `text`. So an overlay adds synonyms to a base vocabulary's
//!   concepts without restating them, and two overlays that each add synonyms
//!   to the same concept are both found, whatever their order. The cost: a
//!   layer cannot REMOVE a lower layer's alternative or hidden label.
//! - **`parent_id`, `depth`** — per `(collection_id, concept_id)`, from the
//!   topmost layer that states the concept's place in the tree (a non-NULL
//!   `depth`), on every row of that concept. A synonym-only layer leaves them
//!   NULL in its file and they are filled from the layer below.
//! - **`value_id`** — the row's own.
//!
//! Whole-set replacement per concept (the catalogue's rule) was the
//! alternative; it would make a synonym layer restate the preferred label of
//! every concept it touches, and silently drop the lower layer's labels in any
//! language it did not restate.
//!
//! The rule is about THIS view only. The `concepts` view (the interval
//! catalogue) is composed separately, per `concept_id`; a labels-only overlay
//! does not change a concept's catalogue label or its DFS interval.

use crate::text_search::file_list;

/// The view's columns, in order.
pub const CONCEPT_LABEL_COLS: &str =
    "concept_id, collection_id, lang, kind, text, value_id, parent_id, depth";

/// A zero-row relation with every column, so a file that lacks one still
/// composes (`UNION ALL BY NAME` fills the gap with NULL).
const SHAPE: &str = "SELECT NULL::VARCHAR AS concept_id, NULL::VARCHAR AS collection_id, \
     NULL::VARCHAR AS lang, NULL::VARCHAR AS kind, NULL::VARCHAR AS text, \
     NULL::VARCHAR AS value_id, NULL::VARCHAR AS parent_id, NULL::INTEGER AS depth WHERE false";

/// The `SELECT` behind `CREATE VIEW concept_labels AS …`, composing the layers
/// (base first) by the rule in the module docs. `layers[i]` holds layer `i`'s
/// labels file(s) as paths or URLs — empty for a layer that has none. `None`
/// when no layer has one (then there is no view).
pub fn concept_labels_select(layers: &[Vec<String>]) -> Option<String> {
    let with: Vec<(usize, &Vec<String>)> = layers
        .iter()
        .enumerate()
        .filter(|(_, files)| !files.is_empty())
        .collect();
    let src = |files: &[String]| format!("read_parquet({}, union_by_name=true)", file_list(files));
    match with.as_slice() {
        [] => None,
        // One layer carries labels: its rows as they are — no window, so every
        // filter prunes on the file's row-group statistics.
        [(_, files)] => Some(format!(
            "SELECT concept_id, collection_id, lang, kind, text, value_id, parent_id, \
             CAST(depth AS INTEGER) AS depth \
             FROM (SELECT * FROM {} UNION ALL BY NAME {SHAPE})",
            src(files)
        )),
        many => {
            let union = many
                .iter()
                .map(|(i, files)| format!("SELECT *, {i} AS _layer FROM {}", src(files)))
                .chain(std::iter::once(format!(
                    "SELECT *, -1 AS _layer FROM ({SHAPE})"
                )))
                .collect::<Vec<_>>()
                .join("\nUNION ALL BY NAME\n");
            // Every window partitions by (collection_id, concept_id, …), so a
            // filter on either pushes down into each layer's scan.
            Some(format!(
                "SELECT concept_id, collection_id, lang, kind, text, value_id, \
                        CASE WHEN kind = 'collection' THEN NULL ELSE _parent END AS parent_id, \
                        CASE WHEN kind = 'collection' THEN NULL \
                             ELSE CAST(_depth AS INTEGER) END AS depth \
                 FROM ( \
                   SELECT *, \
                     max(CASE WHEN _layer = _tree THEN parent_id END) \
                       OVER (PARTITION BY collection_id, concept_id) AS _parent, \
                     max(CASE WHEN _layer = _tree THEN depth END) \
                       OVER (PARTITION BY collection_id, concept_id) AS _depth \
                   FROM ( \
                     SELECT *, \
                       max(_layer) OVER (PARTITION BY collection_id, concept_id, lang, kind) \
                         AS _top, \
                       max(CASE WHEN depth IS NOT NULL AND kind <> 'collection' \
                                THEN _layer END) \
                         OVER (PARTITION BY collection_id, concept_id) AS _tree, \
                       row_number() OVER (PARTITION BY collection_id, concept_id, lang, kind, \
                                                       text ORDER BY _layer DESC) AS _dup \
                     FROM ({union}) \
                   ) \
                 ) \
                 WHERE _dup = 1 AND (kind IN ('alt', 'hidden') OR _layer = _top)"
            ))
        }
    }
}

/// The SQL order key that puts a label row's language in the caller's order of
/// preference: the position of `lang_col` in `languages` (a tag matches its own
/// subtags, `ga` takes `ga-IE`), then English, then the lowest language code.
/// With no languages it is the rule the single-label stores were written by
/// (`concept_catalog.label`: English, else the lowest key), so "no preference"
/// and "the catalogue's label" agree. The MCP server ranks its vocabulary the
/// same way (`Session::load_vocab`).
pub fn language_rank_sql(lang_col: &str, languages: &[&str]) -> String {
    let mut cases = String::new();
    for (i, l) in languages.iter().enumerate() {
        let l = l.replace('\'', "''");
        cases.push_str(&format!(
            "WHEN {lang_col} = '{l}' OR starts_with({lang_col}, '{l}-') THEN {i} "
        ));
    }
    let n = languages.len();
    if cases.is_empty() {
        format!("({lang_col} <> 'en', {lang_col})")
    } else {
        format!("(CASE {cases}ELSE {n} END, {lang_col} <> 'en', {lang_col})")
    }
}

/// One row per concept of the `concept_labels` view: its preferred label in the
/// first of `languages` it has one in (else English, else its lowest language),
/// as `concept_id, label, lang`. `lang` is the language of the label actually
/// given, so a caller can say when it fell back. Needs the view
/// ([`concept_labels_select`]); where two collections state different preferred
/// labels for a concept in one language, the lowest text is taken.
pub fn preferred_labels_select(languages: &[&str]) -> String {
    let key = language_rank_sql("lang", languages);
    format!(
        "SELECT concept_id, arg_min(text, ({key}, text)) AS label, \
         arg_min(lang, ({key}, text)) AS lang \
         FROM (SELECT concept_id, text, coalesce(lang, '') AS lang FROM concept_labels \
         WHERE kind = 'pref' AND text IS NOT NULL) GROUP BY concept_id"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_rank_puts_the_asked_languages_first_then_english_then_the_lowest() {
        assert_eq!(language_rank_sql("lang", &[]), "(lang <> 'en', lang)");
        let k = language_rank_sql("lang", &["ga", "en"]);
        assert_eq!(
            k,
            "(CASE WHEN lang = 'ga' OR starts_with(lang, 'ga-') THEN 0 \
             WHEN lang = 'en' OR starts_with(lang, 'en-') THEN 1 ELSE 2 END, lang <> 'en', lang)"
        );
        // A quote in a tag cannot leave the literal.
        assert!(language_rank_sql("lang", &["g'a"]).contains("'g''a'"));
    }

    #[test]
    fn preferred_labels_are_one_row_per_concept_from_the_pref_rows() {
        let sql = preferred_labels_select(&["ga"]);
        assert!(sql.starts_with("SELECT concept_id, arg_min(text, "));
        assert!(sql.contains("WHERE kind = 'pref'"));
        assert!(sql.contains("FROM concept_labels"));
        assert!(sql.ends_with("GROUP BY concept_id"));
    }

    #[test]
    fn no_layer_with_labels_is_no_view() {
        assert_eq!(concept_labels_select(&[]), None);
        assert_eq!(concept_labels_select(&[vec![], vec![]]), None);
    }

    #[test]
    fn one_labelled_layer_is_a_bare_scan_whatever_its_rank() {
        let sql = concept_labels_select(&[vec![], vec!["/h/it's/concept_labels.parquet".into()]])
            .unwrap();
        assert!(sql.contains("read_parquet(['/h/it''s/concept_labels.parquet']"));
        assert!(!sql.contains("OVER"), "no window over a single layer");
        assert!(sql.starts_with(&format!(
            "SELECT {}",
            CONCEPT_LABEL_COLS.replace(", depth", "")
        )));
    }

    #[test]
    fn several_layers_are_ranked_base_first() {
        let sql =
            concept_labels_select(&[vec!["a.parquet".into()], vec![], vec!["c.parquet".into()]])
                .unwrap();
        assert!(sql.contains("0 AS _layer FROM read_parquet(['a.parquet']"));
        assert!(sql.contains("2 AS _layer FROM read_parquet(['c.parquet']"));
        assert!(sql.contains("kind IN ('alt', 'hidden') OR _layer = _top"));
    }
}
