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
    KV_FIELDS, KV_STATS, KV_TOKENIZER, TEXT_FILE_PREFIX, TOKENIZER_ID,
};
use ros_madair_query::{Descriptor, Expr, ModelRef, OntologyExpansion, Query, TextField};

use crate::layering::{Layer, Stack};
use crate::text::term_cond;
use crate::{graphs_of_class, sql_lit, CompileError};
use ros_madair_handlers::compose::LayerCompose;

/// The columns of a postings row, in store order.
pub const TEXT_COLS: &str = "term, resource_id, graph_id, nodegroup_id, node_id, tf, dl, tile_id";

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
    /// How the layer composes with those below it (`manifest.compose`).
    pub compose: LayerCompose,
    /// The layer's text files carry the `tile_id` column (a head written before
    /// the column existed does not). Without it the layer's postings cannot be
    /// hidden tile by tile: a contributing layer above hides them by pair.
    pub has_tile_id: bool,
    /// Some posting of the layer HAS a tile id, i.e. a field may have several
    /// postings per term (one per tile). `false` when the column is absent or
    /// all NULL. See [`split_postings`].
    pub tile_ids_set: bool,
}

/// The statement that says what the text files `files` hold of the `tile_id`
/// column, from their footers: one row, two BOOLEANs — `has_column` (some file
/// has the column: [`TextLayer::has_tile_id`]) and `any_set` (some posting has
/// a value, or a file does not say: [`TextLayer::tile_ids_set`]). Run it once
/// per layer that has text files.
pub fn has_tile_id_sql(files: &[String]) -> String {
    format!(
        "SELECT count(*) > 0 AS has_column, \
                coalesce(bool_or(stats_null_count IS NULL OR stats_null_count < num_values), \
                         false) AS any_set \
         FROM parquet_metadata({}) WHERE path_in_schema = 'tile_id'",
        file_list(files)
    )
}

/// Whether a field can have MORE THAN ONE posting per term in the composed
/// `text_index` of `layers`: some layer writes postings per tile, or a
/// contributing layer adds its postings of a field to a lower layer's. The
/// ranked search then sums them per field ([`SearchSpec::split_postings`]);
/// otherwise it reads each posting as the field's, as it always did.
pub fn split_postings(layers: &[TextLayer]) -> bool {
    layers.iter().any(|l| l.tile_ids_set) || layers.iter().skip(1).any(|l| l.compose.contributes())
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
/// A lower layer's posting is hidden with the tile it came from — as the
/// layers above declare ([`crate::layering`]): an edit layer hides the
/// `(resource_id, nodegroup_id)` it holds a tile for, a contributing layer the
/// `(resource_id, tile_id)` it restates and the pairs of its cardinality-1
/// nodegroups — or, for a descriptor posting, by a higher layer's entry row for
/// the resource. A posting with no `tile_id` (a field that is one tile per
/// resource; a store from before the column) is hidden by ANY tile a
/// contributing layer holds in its pair. Whether or not that higher layer has a text store, so text an
/// overlay cleared does not stay findable. `excluded` is the reader's tier
/// field cut: rows of those nodegroups are dropped from every layer.
///
/// A stack that uses [`crate::layering::HIDDEN_TILES`] must have run
/// [`crate::layering::Stack::prepare_sql`] first.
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
    let stack = text_stack(layers);
    let mut parts = Vec::new();
    for (i, layer) in layers.iter().enumerate() {
        if layer.text_files.is_empty() {
            continue;
        }
        // What the layers above hide of THIS layer's postings.
        //
        // - `strict`: pairs that hide every posting of the pair — an edit
        //   layer's tiles, a contributing layer's cardinality-1 nodegroups, and
        //   (the descriptors) any higher layer's entry row.
        // - `loose`: a contributing layer's other pairs. They hide only a
        //   posting with NO tile id: one the emitter wrote for a field that is
        //   one tile per resource, or a store from before the column existed.
        //   Such a posting cannot be matched tile by tile, so any tile above it
        //   in its pair supersedes it.
        // - `tiles`: the `(resource, tile id)` a contributing layer restates.
        let mut strict = Vec::new();
        let mut loose = Vec::new();
        let mut tiles = Vec::new();
        for above in &layers[i + 1..] {
            if let Some(src) = &above.tiles_src {
                let h = crate::layering::hides(&above.compose, src, crate::layering::TILE_KEYS);
                let named = |s: String| s.replace(" AS _rm_r", "").replace(" AS _rm_ng", "");
                strict.extend(h.pairs.into_iter().map(named));
                if !h.tiles.is_empty() {
                    loose.push(format!("SELECT resource_id, nodegroup_id FROM {src}"));
                    tiles.extend(h.tiles);
                }
            }
            if let Some(resources) = &above.resources_src {
                strict.push(format!(
                    "SELECT resource_id, '{DESCRIPTOR_NODEGROUP}' AS nodegroup_id \
                     FROM {resources}"
                ));
            }
        }
        if stack.uses_hidden_tiles() && layers[i + 1..].iter().any(|l| l.compose.contributes()) {
            tiles.push(format!(
                "SELECT resource_id AS _rm_r, tile_id AS _rm_t FROM {} WHERE layer = {i}",
                crate::layering::HIDDEN_TILES
            ));
        }
        let mut conds = Vec::new();
        if !cut.is_empty() {
            conds.push(cut.clone());
        }
        let not_in = |pairs: &[String], extra: &str| {
            format!(
                "NOT EXISTS (SELECT 1 FROM ({}) h WHERE h.resource_id = base.resource_id \
                 AND h.nodegroup_id = base.nodegroup_id){extra}",
                pairs.join(" UNION ALL ")
            )
        };
        if !strict.is_empty() {
            conds.push(not_in(&strict, ""));
        }
        let mut join = String::new();
        if layer.has_tile_id {
            if !loose.is_empty() {
                conds.push(format!(
                    "(base.tile_id IS NOT NULL OR {})",
                    not_in(&loose, "")
                ));
            }
            // The tile-keyed part: a left anti-join on the small set of restated
            // tiles (a NULL tile id matches nothing).
            if !tiles.is_empty() {
                join = format!(
                    " LEFT JOIN (SELECT DISTINCT _rm_r, _rm_t FROM ({})) ht \
                     ON ht._rm_r = base.resource_id AND ht._rm_t = base.tile_id",
                    tiles.join(" UNION ALL ")
                );
                conds.push("ht._rm_r IS NULL".to_string());
            }
        } else if !loose.is_empty() {
            // No tile id in this layer's files at all: every posting is loose.
            conds.push(not_in(&loose, ""));
        }
        let filter = if conds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conds.join(" AND "))
        };
        // A file written before the column existed reads it as NULL.
        let cols = TEXT_COLS
            .split(", ")
            .map(|c| match (c, layer.has_tile_id) {
                ("tile_id", false) => "NULL::VARCHAR AS tile_id".to_string(),
                (c, _) => format!("base.{c}"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        parts.push(format!(
            "SELECT {cols} FROM read_parquet({}, union_by_name=true) base{join}{filter}",
            file_list(&layer.text_files)
        ));
    }
    (!parts.is_empty()).then(|| parts.join("\nUNION ALL\n"))
}

/// The layers as a composition stack: rank = position.
pub fn text_stack(layers: &[TextLayer]) -> Stack {
    Stack::new(
        layers
            .iter()
            .enumerate()
            .map(|(rank, l)| Layer {
                rank,
                compose: l.compose.clone(),
                tiles: l.tiles_src.clone(),
            })
            .collect(),
    )
}

/// The statement that reads the tokeniser id and statistics from the footers of
/// `files`. Columns: `file_name`, key, value (all VARCHAR). Feed its rows to
/// [`read_footers`].
pub fn footer_sql(files: &[String]) -> String {
    format!(
        "SELECT file_name, decode(key) AS key, decode(value) AS value \
         FROM parquet_kv_metadata({}) \
         WHERE decode(key) IN ('{KV_TOKENIZER}', '{KV_STATS}', '{KV_FIELDS}')",
        file_list(files)
    )
}

/// Check one layer's footer rows (`(file_name, key, value)`, from
/// [`footer_sql`]) and add its statistics into `stats`. Returns the first reason
/// text queries must be refused, if any: a file with no tokeniser id, a
/// tokeniser this build does not implement, or unreadable statistics. Readable
/// files are still added up when another file is refused.
///
/// `coverage` records which fields each readable file INDEXES
/// ([`KV_FIELDS`]; for a file written before that key, the descriptors and the
/// fields its statistics list), under layer `layer` and the file's store.
pub fn read_footers(
    layer: usize,
    files: &[String],
    rows: impl IntoIterator<Item = (String, String, String)>,
    stats: &mut TextStats,
    coverage: &mut TextCoverage,
) -> Option<String> {
    let mut refusal: Option<String> = None;
    let mut refuse = |why: String| {
        refusal.get_or_insert(why);
    };
    // Per file: the three key-value entries read from its metadata, where present.
    type Entries = (Option<String>, Option<String>, Option<String>);
    let mut seen: BTreeMap<String, Entries> = BTreeMap::new();
    for (file, key, value) in rows {
        let entry = seen.entry(file).or_default();
        if key == KV_TOKENIZER {
            entry.0 = Some(value);
        } else if key == KV_FIELDS {
            entry.2 = Some(value);
        } else {
            entry.1 = Some(value);
        }
    }
    if coverage.layers.len() <= layer {
        coverage.layers.resize_with(layer + 1, BTreeMap::new);
    }
    if seen.len() != files.len() {
        refuse(format!(
            "layer {layer}: a text index file carries no tokeniser id — it was not \
             written by a Rós Madair emitter; re-emit the head"
        ));
    }
    for (file, (tokenizer, file_stats, file_fields)) in seen {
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
                // What the file indexes: as it says, or — a file from before it
                // said — the descriptors (always indexed) and whatever has a
                // posting.
                let indexed: BTreeSet<String> = file_fields
                    .as_deref()
                    .and_then(|json| serde_json::from_str::<Vec<String>>(json).ok())
                    .map(|listed| listed.into_iter().collect())
                    .unwrap_or_else(|| {
                        s.fields
                            .keys()
                            .cloned()
                            .chain([FIELD_NAME.to_string(), FIELD_DESCRIPTION.to_string()])
                            .collect()
                    });
                if let Some(store) = store_stem(&file, TEXT_FILE_PREFIX) {
                    coverage.layers[layer]
                        .entry(store)
                        .or_default()
                        .extend(indexed);
                }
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

// ---------------------------------------------------------------------------
// Which fields the index covers
// ---------------------------------------------------------------------------

/// Which fields each layer's text stores index: `layers[i]` (stack order, base
/// first) maps a store (`<X>` of `text_<X>.parquet`: a graph id for a head) to
/// the `node_id`s it indexes. Filled by [`read_footers`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextCoverage {
    pub layers: Vec<BTreeMap<String, BTreeSet<String>>>,
}

/// A field a text request names, resolved to what the postings call it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedField {
    /// The model the field belongs to. `None`: a descriptor named by a search
    /// that is not restricted to one model (it then stands for every model's).
    pub graph_id: Option<String>,
    /// The postings' `node_id`.
    pub node_id: String,
    /// As the request wrote it: an alias, or `{"descriptor": "name"}`.
    pub name: String,
}

/// A named field that ONE layer's text store does not index although the layer
/// has a text store for the field's model: what that layer holds for the field
/// was not searched (and what it re-emits hides the lower layers' postings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFieldGap {
    pub layer: usize,
    /// The store: a graph id for a head.
    pub store: String,
    /// The field as the request named it.
    pub field: String,
}

fn descriptor_name(d: &Descriptor) -> &'static str {
    match d {
        Descriptor::Name => "{\"descriptor\": \"name\"}",
        Descriptor::Description => "{\"descriptor\": \"description\"}",
    }
}

/// The fields a `fields` restriction names, for [`check_fields`]. A path is
/// looked up in `path_graph`; one that does not resolve to a string node is left
/// out (the statement's own lowering reports it, as "unknown" or "not a string
/// field"), and so is one in a nodegroup the tier excluded (the lowering
/// refuses it as `denied`, which must not be pre-empted by "not indexed").
/// `scope` is the model a descriptor is restricted to, if any.
pub fn named_fields(
    fields: &[TextField],
    path_graph: Option<&StaticGraph>,
    scope: Option<&StaticGraph>,
    excluded_nodegroups: &HashSet<String>,
) -> Vec<NamedField> {
    let mut out: Vec<NamedField> = Vec::new();
    for field in fields {
        let named = match field {
            TextField::Descriptor(d) => NamedField {
                graph_id: scope.map(|g| g.graphid.clone()),
                node_id: match d {
                    Descriptor::Name => FIELD_NAME.to_string(),
                    Descriptor::Description => FIELD_DESCRIPTION.to_string(),
                },
                name: descriptor_name(d).to_string(),
            },
            TextField::Path(path) => {
                let Some(graph) = path_graph else { continue };
                let Some(node) = graph.find_node_by_alias(path) else {
                    continue;
                };
                if !is_text_datatype(&node.datatype) {
                    continue;
                }
                if node
                    .nodegroup_id
                    .as_ref()
                    .is_some_and(|ng| excluded_nodegroups.contains(ng))
                {
                    continue;
                }
                NamedField {
                    graph_id: Some(graph.graphid.clone()),
                    node_id: node.nodeid.clone(),
                    name: path.clone(),
                }
            }
        };
        if !out.contains(&named) {
            out.push(named);
        }
    }
    out
}

/// The `fields` of every [`Expr::Text`] leaf of `query` that names any, each
/// resolved against the model in scope at that leaf (`Query.model` at the top,
/// a hop's `model` inside its `where`). One entry per leaf (per model, for a
/// class-addressed scope).
pub fn query_text_fields(
    query: &Query,
    graph: &StaticGraph,
    graphs: &[&StaticGraph],
    expansion: &OntologyExpansion,
    excluded_nodegroups: &HashSet<String>,
) -> Vec<Vec<NamedField>> {
    fn scope<'g>(
        model: &ModelRef,
        primary: Option<&'g StaticGraph>,
        graphs: &[&'g StaticGraph],
        expansion: &OntologyExpansion,
    ) -> Vec<&'g StaticGraph> {
        match model {
            ModelRef::Id(id) => primary
                .filter(|g| g.graphid == *id)
                .or_else(|| graphs.iter().copied().find(|g| g.graphid == *id))
                .into_iter()
                .collect(),
            ModelRef::Class(class) => graphs_of_class(graphs, class, expansion).unwrap_or_default(),
        }
    }
    fn walk<'g>(
        expr: &Expr,
        scopes: &[&'g StaticGraph],
        graphs: &[&'g StaticGraph],
        expansion: &OntologyExpansion,
        excluded: &HashSet<String>,
        out: &mut Vec<Vec<NamedField>>,
    ) {
        match expr {
            Expr::Text { fields, .. } if !fields.is_empty() => {
                for g in scopes {
                    let named = named_fields(fields, Some(g), Some(g), excluded);
                    if !named.is_empty() {
                        out.push(named);
                    }
                }
            }
            Expr::All(cs) | Expr::Any(cs) | Expr::OnTile(cs) => {
                for c in cs {
                    walk(c, scopes, graphs, expansion, excluded, out);
                }
            }
            Expr::Not(inner) => walk(inner, scopes, graphs, expansion, excluded, out),
            Expr::OnLink { model, r#where, .. } | Expr::OnBacklink { model, r#where, .. } => {
                let inner = scope(model, None, graphs, expansion);
                walk(r#where, &inner, graphs, expansion, excluded, out);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(expr) = &query.r#where {
        let scopes = scope(&query.model, Some(graph), graphs, expansion);
        walk(
            expr,
            &scopes,
            graphs,
            expansion,
            excluded_nodegroups,
            &mut out,
        );
    }
    out
}

/// Whether the index covers the fields ONE request names (`named`: one search's
/// `fields`, or one `Text` leaf's).
///
/// - `Ok(gaps)`: the request can be answered. `gaps` lists every (layer, field)
///   where the layer has a text store for the field's model that does not index
///   the field — the answer is then not exhaustive for that layer, as for a
///   layer with no text store at all ([`text_gaps`]).
/// - `Err(why)`: EVERY named field is indexed by no layer, so the request could
///   only ever answer "nothing". `why` names the fields and lists what the
///   index does cover.
///
/// A layer "has a text store for the field's model" when it has `text_<graph
/// id>.parquet`. Where NO layer has a store named after the model, a store that
/// is not named after one of `graphs` either (an offline slice's, which merges
/// its layer's models) is taken to hold it. A
/// model with no text store in a layer is that layer's [`TextGap`], not a field
/// gap; a field whose model has no text store anywhere is neither refused nor
/// listed here.
pub fn check_fields(
    layers: &[TextLayer],
    coverage: &TextCoverage,
    named: &[NamedField],
    graphs: &[&StaticGraph],
) -> Result<Vec<TextFieldGap>, String> {
    let is_model = |store: &str| graphs.iter().any(|g| g.graphid == store);
    // Whether any layer has a store (of any kind) named after the model.
    let has_own_store = |g: &str| {
        layers.iter().any(|l| l.stores.contains(g))
            || coverage.layers.iter().any(|stores| stores.contains_key(g))
    };
    let mut gaps: Vec<TextFieldGap> = Vec::new();
    // Per named field: (some store could hold it, some store indexes it).
    let mut seen: Vec<(bool, bool)> = Vec::with_capacity(named.len());
    let mut indexed: BTreeSet<(Option<String>, String)> = BTreeSet::new();
    for field in named {
        let (mut held, mut covered) = (false, false);
        for (i, _) in layers.iter().enumerate() {
            let Some(stores) = coverage.layers.get(i) else {
                continue;
            };
            for (store, nodes) in stores {
                let holds = match &field.graph_id {
                    Some(g) => store == g || (!is_model(store) && !has_own_store(g)),
                    None => true,
                };
                if !holds {
                    continue;
                }
                held = true;
                for node in nodes {
                    indexed.insert((Some(store.clone()), node.clone()));
                }
                if nodes.contains(&field.node_id) {
                    covered = true;
                } else {
                    let gap = TextFieldGap {
                        layer: i,
                        store: store.clone(),
                        field: field.name.clone(),
                    };
                    if !gaps.contains(&gap) {
                        gaps.push(gap);
                    }
                }
            }
        }
        seen.push((held, covered));
    }
    let unindexed: Vec<&NamedField> = named
        .iter()
        .zip(&seen)
        .filter(|(_, (held, covered))| *held && !*covered)
        .map(|(f, _)| f)
        .collect();
    let refused = !unindexed.is_empty() && seen.iter().all(|(held, covered)| !*covered && *held);
    if !refused {
        return Ok(gaps);
    }
    // What IS indexed, in the request's own terms: an alias where a supplied
    // model has the node, the descriptor form for the descriptors.
    let mut listed: Vec<String> = Vec::new();
    for (store, node) in &indexed {
        let text = match node.as_str() {
            FIELD_NAME => descriptor_name(&Descriptor::Name).to_string(),
            FIELD_DESCRIPTION => descriptor_name(&Descriptor::Description).to_string(),
            id => graphs
                .iter()
                .filter(|g| {
                    store
                        .as_deref()
                        .is_none_or(|s| g.graphid == s || !is_model(s))
                })
                .find_map(|g| g.get_node_by_id(id))
                .and_then(|n| n.alias.clone())
                .map(|alias| format!("'{alias}'"))
                .unwrap_or_else(|| format!("node {id}")),
        };
        if !listed.contains(&text) {
            listed.push(text);
        }
    }
    let names: Vec<String> = unindexed.iter().map(|f| format!("'{}'", f.name)).collect();
    let (it, is) = if names.len() == 1 {
        ("it", "is")
    } else {
        ("them", "are")
    };
    let aliases: Vec<&str> = unindexed
        .iter()
        .filter(|f| !f.name.starts_with('{'))
        .map(|f| f.name.as_str())
        .collect();
    let how = if aliases.is_empty() {
        "re-emit the head with --text-index".to_string()
    } else {
        format!(
            "re-emit the head with --text-fields {} (or --text-all-strings)",
            aliases.join(",")
        )
    };
    Err(format!(
        "text search refused: {} {is} not in the text index of any layer, so restricting \
         the search to {it} could match nothing. Indexed: {}. To search {it}, {how}.",
        names.join(", "),
        if listed.is_empty() {
            "nothing".to_string()
        } else {
            listed.join(", ")
        }
    ))
}

/// [`check_fields`] for a ranked search's `fields` ([`SearchSpec::fields`], with
/// the same `path_graph` / `model`).
pub fn check_search_fields(
    layers: &[TextLayer],
    coverage: &TextCoverage,
    fields: &[TextField],
    path_graph: Option<&StaticGraph>,
    model: Option<&StaticGraph>,
    graphs: &[&StaticGraph],
    excluded_nodegroups: &HashSet<String>,
) -> Result<Vec<TextFieldGap>, String> {
    let named = named_fields(fields, path_graph, model, excluded_nodegroups);
    if named.is_empty() {
        return Ok(Vec::new());
    }
    check_fields(layers, coverage, &named, graphs)
}

/// [`check_fields`] for every `Text` leaf of `query` that names fields: the
/// first refusal, or the gaps of all of them. A leaf whose fields are all
/// unindexed is refused wherever it sits (under a `not` it would otherwise
/// silently exclude nothing).
pub fn check_query_fields(
    layers: &[TextLayer],
    coverage: &TextCoverage,
    query: &Query,
    graph: &StaticGraph,
    graphs: &[&StaticGraph],
    expansion: &OntologyExpansion,
    excluded_nodegroups: &HashSet<String>,
) -> Result<Vec<TextFieldGap>, String> {
    let mut gaps: Vec<TextFieldGap> = Vec::new();
    for named in query_text_fields(query, graph, graphs, expansion, excluded_nodegroups) {
        for gap in check_fields(layers, coverage, &named, graphs)? {
            if !gaps.contains(&gap) {
                gaps.push(gap);
            }
        }
    }
    Ok(gaps)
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
    /// A field may have several postings per term ([`split_postings`]): sum
    /// them per (resource, field) before scoring.
    pub split_postings: bool,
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
                let node = graph
                    .find_node_by_alias(path)
                    .ok_or_else(|| CompileError(format!("search: unknown field alias '{path}'")))?;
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
        // One row per (resource, field). A prefix term matches several tokens,
        // and with `split_postings` a field's postings are per TILE (and, under
        // a contributing layer, may come from more than one layer): `tf` is
        // summed, `dl` is the largest length a layer recorded for the field.
        // Otherwise a posting IS the field's and is read as it stands.
        arms.push(if prefix || spec.split_postings {
            format!(
                "SELECT {ti} AS ti, resource_id, any_value(graph_id) AS graph_id, node_id, \
                 sum(tf)::DOUBLE AS tf, {dl}(dl)::DOUBLE AS dl \
                 FROM text_index WHERE {scope}{cond} \
                 GROUP BY resource_id, nodegroup_id, node_id",
                dl = if spec.split_postings {
                    "max"
                } else {
                    "any_value"
                }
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
            compose: Default::default(),
            has_tile_id: true,
            tile_ids_set: false,
        }
    }

    #[test]
    fn a_contributing_layer_hides_postings_by_tile() {
        use ros_madair_handlers::compose::ComposeMode;
        let mut layers = [
            layer(&["b/text_g.parquet"], &["g"], Some("T0"), Some("R0")),
            layer(&["o/text_g.parquet"], &["g"], Some("T1"), Some("R1")),
        ];
        layers[1].compose = LayerCompose {
            mode: ComposeMode::Contribute,
            single_nodegroups: vec!["one".into()],
            single_nested_nodegroups: vec![],
        };
        let sql = text_index_select(&layers, &HashSet::new()).unwrap();
        let base = sql.split("UNION ALL\n").next().unwrap();
        // By tile id; by pair only for the cardinality-1 nodegroups and the
        // descriptors.
        assert!(
            base.contains("SELECT resource_id AS _rm_r, tileid AS _rm_t FROM T1"),
            "{base}"
        );
        assert!(base.contains("ht._rm_t = base.tile_id"), "{base}");
        assert!(
            base.contains("SELECT resource_id, nodegroup_id FROM T1 WHERE nodegroup_id IN ('one')"),
            "{base}"
        );
        assert!(base.contains("FROM R1"), "{base}");
        // A posting with no tile id is hidden by any tile of its pair above.
        assert!(
            base.contains(
                "(base.tile_id IS NOT NULL OR NOT EXISTS (SELECT 1 FROM (\
                 SELECT resource_id, nodegroup_id FROM T1) h"
            ),
            "{base}"
        );
        // Postings written before `tile_id` cannot be split by tile: the
        // contributing layer hides them by pair, and the column reads as NULL.
        layers[0].has_tile_id = false;
        let sql = text_index_select(&layers, &HashSet::new()).unwrap();
        let base = sql.split("UNION ALL\n").next().unwrap();
        assert!(base.contains("NULL::VARCHAR AS tile_id"), "{base}");
        assert!(
            base.contains(
                "AND NOT EXISTS (SELECT 1 FROM (SELECT resource_id, nodegroup_id FROM T1) h"
            ),
            "{base}"
        );
        assert!(!base.contains("_rm_t"), "{base}");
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
        assert!(
            !sql.contains("T0"),
            "a layer is not shadowed by itself: {sql}"
        );
        assert!(!sql.to_uppercase().contains("OVER ("), "no window: {sql}");
    }

    #[test]
    fn no_text_store_anywhere_is_no_view() {
        assert!(text_index_select(&[layer(&[], &["g"], None, None)], &HashSet::new()).is_none());
    }

    #[test]
    fn excluded_nodegroups_are_cut_from_the_view() {
        let excluded: HashSet<String> = ["ng-secret".to_string()].into();
        let sql = text_index_select(&[layer(&["text_g.parquet"], &["g"], None, None)], &excluded)
            .unwrap();
        assert!(
            sql.contains("base.nodegroup_id NOT IN ('ng-secret')"),
            "{sql}"
        );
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
            &mut TextCoverage::default(),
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
            &mut TextCoverage::default(),
        )
        .expect("refused");
        assert!(
            why.contains("'other-9'") && why.contains(TOKENIZER_ID),
            "{why}"
        );

        let why = read_footers(
            0,
            &files,
            Vec::new(),
            &mut TextStats::default(),
            &mut TextCoverage::default(),
        )
        .expect("refused");
        assert!(why.contains("no tokeniser id"), "{why}");
    }

    /// A model with two string fields (`title`, `notes`) and a concept (`kind`).
    fn doc_model(id: &str) -> StaticGraph {
        let node = |alias: &str, datatype: &str| {
            serde_json::json!({"nodeid": format!("{id}-{alias}"), "nodegroup_id": format!("{id}-ng-{alias}"),
                "name": alias, "alias": alias, "datatype": datatype, "graph_id": id,
                "istopnode": false, "is_collector": true, "isrequired": false,
                "issearchable": true, "exportable": false, "sortorder": 0})
        };
        let root = serde_json::json!({"nodeid": format!("{id}-root"), "name": id, "alias": "root",
            "datatype": "semantic", "graph_id": id, "istopnode": true});
        let aliases = ["title", "notes", "kind"];
        let mut g: StaticGraph = serde_json::from_value(serde_json::json!({
            "graphid": id, "name": id, "root": root,
            "nodes": [root, node("title", "string"), node("notes", "string"), node("kind", "concept")],
            "nodegroups": aliases.iter().map(|a| serde_json::json!({
                "nodegroupid": format!("{id}-ng-{a}"), "cardinality": "1",
                "parentnodegroup_id": null})).collect::<Vec<_>>(),
            "edges": aliases.iter().map(|a| serde_json::json!({
                "edgeid": format!("{id}-e-{a}"), "domainnode_id": format!("{id}-root"),
                "rangenode_id": format!("{id}-{a}"), "graph_id": id})).collect::<Vec<_>>(),
        }))
        .unwrap();
        g.build_indices();
        g
    }

    /// Coverage of one layer per entry: `(store, indexed node ids)`.
    fn covering(layers: &[&[(&str, &[&str])]]) -> TextCoverage {
        TextCoverage {
            layers: layers
                .iter()
                .map(|stores| {
                    stores
                        .iter()
                        .map(|(store, nodes)| {
                            (
                                store.to_string(),
                                nodes.iter().map(|n| n.to_string()).collect(),
                            )
                        })
                        .collect()
                })
                .collect(),
        }
    }

    fn text_layer(store: &str) -> TextLayer {
        let file = format!("text_{store}.parquet");
        layer(&[file.as_str()], &[store], None, None)
    }

    #[test]
    fn a_footer_says_what_it_indexes_and_an_old_one_is_read_from_its_statistics() {
        let files = vec![
            "h/text_g.parquet".to_string(),
            "h/text_old.parquet".to_string(),
        ];
        let mut coverage = TextCoverage::default();
        let refusal = read_footers(
            1,
            &files,
            vec![
                (files[0].clone(), KV_TOKENIZER.into(), TOKENIZER_ID.into()),
                (
                    files[0].clone(),
                    KV_STATS.into(),
                    r#"{"docs":1,"fields":{"n-title":{"docs":1,"len":2}}}"#.into(),
                ),
                // `n-notes` is indexed although no resource has a value for it.
                (
                    files[0].clone(),
                    KV_FIELDS.into(),
                    r#"["__description","__name","n-notes","n-title"]"#.into(),
                ),
                (files[1].clone(), KV_TOKENIZER.into(), TOKENIZER_ID.into()),
                (
                    files[1].clone(),
                    KV_STATS.into(),
                    r#"{"docs":1,"fields":{"n-title":{"docs":1,"len":2}}}"#.into(),
                ),
            ],
            &mut TextStats::default(),
            &mut coverage,
        );
        assert_eq!(refusal, None);
        assert_eq!(
            coverage,
            covering(&[
                &[],
                &[
                    ("g", &["__description", "__name", "n-notes", "n-title"]),
                    // No list: the descriptors, and what has a posting.
                    ("old", &["__description", "__name", "n-title"]),
                ]
            ])
        );
    }

    #[test]
    fn a_field_no_layer_indexes_is_refused_naming_it_and_what_is_indexed() {
        let g = doc_model("g");
        let layers = [text_layer("g")];
        let coverage = covering(&[&[("g", &["__name", "__description", "g-title"])]]);
        let check = |fields: &[TextField]| {
            check_search_fields(
                &layers,
                &coverage,
                fields,
                Some(&g),
                Some(&g),
                &[&g],
                &HashSet::new(),
            )
        };
        // Indexed: nothing to report.
        assert_eq!(check(&["title".into()]), Ok(vec![]));
        assert_eq!(check(&[TextField::name()]), Ok(vec![]));
        assert_eq!(check(&[]), Ok(vec![]));
        // Not indexed: refused, never "no hits".
        let why = check(&["notes".into()]).unwrap_err();
        assert!(
            why.starts_with("text search refused: 'notes' is not in the text index"),
            "{why}"
        );
        assert!(
            why.contains(
                r#"Indexed: {"descriptor": "description"}, {"descriptor": "name"}, 'title'."#
            ),
            "{why}"
        );
        assert!(why.contains("--text-fields notes"), "{why}");
        // One indexed field among those named: answered, and the gap reported.
        assert_eq!(
            check(&["title".into(), "notes".into()]),
            Ok(vec![TextFieldGap {
                layer: 0,
                store: "g".into(),
                field: "notes".into()
            }])
        );
        // A field the model does not have, or one that is not a string, is not
        // this check's to report: the statement's lowering says so.
        assert_eq!(check(&["nonesuch".into()]), Ok(vec![]));
        assert_eq!(check(&["kind".into()]), Ok(vec![]));
        // Nor is a field the tier cut: the lowering refuses it as `denied`.
        let cut: HashSet<String> = ["g-ng-notes".to_string()].into();
        assert_eq!(
            check_search_fields(
                &layers,
                &coverage,
                &["notes".into()],
                Some(&g),
                Some(&g),
                &[&g],
                &cut
            ),
            Ok(vec![])
        );
        // Another model's store beside it says nothing about this model's field,
        // even when the caller did not supply that model's graph.
        let two = [layer(
            &["text_g.parquet", "text_h.parquet"],
            &["g", "h"],
            None,
            None,
        )];
        let coverage = covering(&[&[("g", &["g-title"]), ("h", &["h-notes"])]]);
        assert_eq!(
            check_search_fields(
                &two,
                &coverage,
                &["title".into()],
                Some(&g),
                Some(&g),
                &[&g],
                &HashSet::new()
            ),
            Ok(vec![])
        );
    }

    #[test]
    fn a_field_only_some_layers_index_is_a_gap_per_layer_not_a_refusal() {
        let g = doc_model("g");
        let other = doc_model("h");
        let graphs = [&g, &other];
        // Base indexes notes; the overlay has a text store for the model without
        // it; a third layer has no text store for the model at all (that is its
        // layer-level gap, not a field gap); a fourth holds another model only.
        let layers = [
            text_layer("g"),
            text_layer("g"),
            layer(&[], &["g"], None, None),
            text_layer("h"),
        ];
        let coverage = covering(&[
            &[("g", &["__name", "g-title", "g-notes"])],
            &[("g", &["__name", "g-title"])],
            &[],
            &[("h", &["__name"])],
        ]);
        let gaps = check_search_fields(
            &layers,
            &coverage,
            &["notes".into()],
            Some(&g),
            Some(&g),
            &graphs,
            &HashSet::new(),
        );
        assert_eq!(
            gaps,
            Ok(vec![TextFieldGap {
                layer: 1,
                store: "g".into(),
                field: "notes".into()
            }])
        );
        assert_eq!(
            text_gaps(&layers),
            vec![TextGap {
                layer: 2,
                store: "g".into()
            }]
        );
        // A descriptor with no model restriction stands for every model's.
        let coverage = covering(&[&[("g", &["g-title"])], &[], &[], &[("h", &["__name"])]]);
        assert_eq!(
            check_search_fields(
                &layers,
                &coverage,
                &[TextField::name()],
                None,
                None,
                &graphs,
                &HashSet::new()
            ),
            Ok(vec![TextFieldGap {
                layer: 0,
                store: "g".into(),
                field: r#"{"descriptor": "name"}"#.into()
            }])
        );
        // A model with no text store anywhere: nothing to refuse (its layers
        // are layer-level gaps).
        let bare = [layer(&[], &["g"], None, None)];
        assert_eq!(
            check_search_fields(
                &bare,
                &covering(&[&[]]),
                &["notes".into()],
                Some(&g),
                Some(&g),
                &graphs,
                &HashSet::new()
            ),
            Ok(vec![])
        );
        // An offline slice's store is named after the slice, not a model: it is
        // taken to hold every model.
        let slice = [text_layer("slice")];
        let coverage = covering(&[&[("slice", &["__name", "g-title"])]]);
        assert_eq!(
            check_search_fields(
                &slice,
                &coverage,
                &["title".into()],
                Some(&g),
                Some(&g),
                &graphs,
                &HashSet::new()
            ),
            Ok(vec![])
        );
        let why = check_search_fields(
            &slice,
            &coverage,
            &["notes".into()],
            Some(&g),
            Some(&g),
            &graphs,
            &HashSet::new(),
        )
        .unwrap_err();
        assert!(why.contains("'notes' is not in the text index"), "{why}");
        assert!(why.contains("'title'"), "{why}");
    }

    #[test]
    fn a_text_filter_is_checked_at_every_leaf_in_its_own_model() {
        let g = doc_model("g");
        let h = doc_model("h");
        let graphs = [&g, &h];
        let layers = [text_layer("g"), text_layer("h")];
        // g indexes title; h indexes notes.
        let coverage = covering(&[
            &[("g", &["__name", "g-title"])],
            &[("h", &["__name", "h-notes"])],
        ]);
        let text = |fields: &[&str]| Expr::Text {
            query: "x".into(),
            fields: fields.iter().map(|f| (*f).into()).collect(),
            mode: ros_madair_query::TextMode::Terms,
        };
        let query = |w: Expr| Query {
            model: "g".into(),
            r#where: Some(w),
            measures: vec![ros_madair_query::Measure::SelectIds],
            limit: None,
        };
        let check = |w: Expr| {
            check_query_fields(
                &layers,
                &coverage,
                &query(w),
                &g,
                &graphs,
                &OntologyExpansion::default(),
                &HashSet::new(),
            )
        };
        assert_eq!(check(text(&[])), Ok(vec![]));
        assert_eq!(check(text(&["title"])), Ok(vec![]));
        // Refused wherever the leaf sits: under `not` it would exclude nothing.
        for w in [
            text(&["notes"]),
            Expr::Not(Box::new(text(&["notes"]))),
            Expr::All(vec![text(&["title"]), text(&["notes"])]),
        ] {
            let why = check(w).unwrap_err();
            assert!(why.contains("'notes' is not in the text index"), "{why}");
        }
        // Inside a hop the model in scope is the hop's: h indexes notes, not title.
        let hop = |inner: Expr| Expr::OnLink {
            path: "kind".into(),
            model: "h".into(),
            r#where: Box::new(inner),
        };
        assert_eq!(check(hop(text(&["notes"]))), Ok(vec![]));
        let why = check(hop(text(&["title"]))).unwrap_err();
        assert!(why.contains("'title' is not in the text index"), "{why}");
        assert!(
            why.contains("Indexed: {\"descriptor\": \"name\"}, 'notes'."),
            "{why}"
        );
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
            split_postings: false,
        };
        assert_eq!(search_sql(&spec("  ,, ", false, 5)).unwrap(), None);
        assert_eq!(search_sql(&spec("mor", false, 0)).unwrap(), None);
        let sql = search_sql(&spec("Aonach Mó", true, 5)).unwrap().unwrap();
        assert!(sql.contains("term = 'aonach'"), "{sql}");
        assert!(sql.contains("term >= 'mo' AND term < 'mp'"), "{sql}");
        assert!(
            sql.contains(&format!("node_id IN ('{FIELD_NAME}')")),
            "{sql}"
        );
        assert!(
            sql.contains("resource_id IN (SELECT resource_id FROM x)"),
            "{sql}"
        );
        assert!(sql.contains("2.5::DOUBLE"), "avgdl inline: {sql}");
        assert!(sql.contains("greatest(10.0, df.df)"), "{sql}");
        assert!(sql.trim_end().ends_with("LIMIT 5"), "{sql}");
        // An exact term reads each posting as the field's; only the prefix arm
        // is grouped …
        assert_eq!(
            sql.matches("GROUP BY resource_id, nodegroup_id, node_id")
                .count(),
            1,
            "{sql}"
        );
        assert!(sql.contains("tf::DOUBLE AS tf, dl::DOUBLE AS dl"), "{sql}");
        // … unless a field may have several postings per term (per tile, or per
        // layer under a contributing one): then every arm sums them.
        let split = SearchSpec {
            split_postings: true,
            ..spec("Aonach Mó", true, 5)
        };
        let sql = search_sql(&split).unwrap().unwrap();
        assert_eq!(
            sql.matches("GROUP BY resource_id, nodegroup_id, node_id")
                .count(),
            2,
            "{sql}"
        );
        assert_eq!(
            sql.matches("sum(tf)::DOUBLE AS tf, max(dl)::DOUBLE AS dl")
                .count(),
            2,
            "{sql}"
        );
    }

    #[test]
    fn postings_are_split_per_tile_or_by_a_contributing_layer() {
        use ros_madair_handlers::compose::ComposeMode;
        let mut layers = [
            layer(&["b/text_g.parquet"], &["g"], Some("T0"), None),
            layer(&["o/text_g.parquet"], &["g"], Some("T1"), None),
        ];
        assert!(
            !split_postings(&layers),
            "no tile ids, edit layers: one posting per field"
        );
        layers[0].tile_ids_set = true;
        assert!(split_postings(&layers), "a layer writes postings per tile");
        layers[0].tile_ids_set = false;
        layers[1].compose.mode = ComposeMode::Contribute;
        assert!(
            split_postings(&layers),
            "a contributing layer adds postings to a field"
        );
        // The base's own declaration has nothing below it to add to.
        layers[1].compose.mode = ComposeMode::Edit;
        layers[0].compose.mode = ComposeMode::Contribute;
        assert!(!split_postings(&layers));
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
            split_postings: false,
        })
        .unwrap_err();
        assert!(err.0.contains("set `model`"), "{}", err.0);
    }
}
