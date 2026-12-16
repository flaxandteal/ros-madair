// SPDX-License-Identifier: AGPL-3.0-or-later
//! **The relationship summary, read side** — `summary.parquet` (FORMAT_VERSION 7)
//! loaded once at open and answered from memory: no edge file is read by anything
//! in this module.
//!
//! A head carries one row per (link field, observed target model): the field's
//! ontology triple as the model declares it, the model actually reached, and
//! counts; plus one MODEL row per model the head declares, with its root classes
//! and resource count, whether or not the model has any edge there (schema on
//! [`ros_madair_format::SUMMARY_FILE`]). The relationship calls never see model
//! rows; [`DuckReader::models`](crate::DuckReader::models) returns them, and they
//! feed the per-model class union every class match uses. The calls built on it
//! ([`DuckReader::relationships`](crate::DuckReader::relationships),
//! [`can_reach`](crate::DuckReader::can_reach),
//! [`fan_out`](crate::DuckReader::fan_out) / [`fan_in`](crate::DuckReader::fan_in),
//! [`fields_for`](crate::DuckReader::fields_for)) answer existence, count and
//! planning questions without touching the edges.
//!
//! # Layered composition — the rules, and where each is implemented
//!
//! 1. **Summaries are per layer; the reader exposes their concatenation with the
//!    layer id attached.** [`SummaryRow::layer`] is the layer's index in the stack
//!    (base = 0). Rows are never merged across layers.
//! 2. **Counts add across layers but are upper bounds under overlays.** The
//!    composed edge view keeps, per `(src_resource, src_nodegroup)`, only the
//!    topmost layer's edges; a lower layer's row still counts the edges an overlay
//!    shadows. So every count here — a row's own, or a sum over rows — is exact for
//!    a single layer and an UPPER BOUND for a stack. Nothing here subtracts.
//! 3. **"No such relationship" is exact only when no layer has a row for it.**
//!    [`can_reach`](LayerSummaries::can_reach) consults every layer's rows, and
//!    treats anything the summary cannot rule out as reachable: a step into a
//!    target that is *external* to its layer (`tgt_graph` NULL — it may be any
//!    model, in another layer) satisfies any class and continues from any model;
//!    a model or field with NO annotation satisfies any class / property asked of
//!    it (unannotated is "not stated", not "known to differ"). A model's classes
//!    are the UNION over every layer's model row for it, so a class only one
//!    layer declares — even a layer with no edge touching the model — counts.
//! 4. **A layer without `summary.parquet` is "unknown", never "none".** Every call
//!    returns [`SummaryAnswer::Unknown`] (or [`Reach::Unknown`]) when any layer in
//!    the stack has no readable summary, carrying what the other layers say.
//!
//! One assumption is relied on for chaining path steps, and it is the engine's
//! existing one: a resource id belongs to ONE model across the stack.
//!
//! # Matching
//!
//! Class and property references match exactly on the string as stored, plus what
//! a caller-supplied [`OntologyExpansion`] lists as sub-classes / sub-properties —
//! the same convention, and the same type, as the query compiler. Nothing is
//! inferred and no ontology is loaded.

use std::collections::{BTreeSet, HashMap};

use duckdb::Connection;
use ros_madair_compile::sql_lit;
use ros_madair_query::OntologyExpansion;

use crate::DuckError;

/// The temp table (on the reader's connection) holding every layer's summary rows
/// as stored, plus a `layer` column. [`DuckReader::excise`](crate::DuckReader::excise)
/// joins it for the annotations of a recomputed slice summary.
pub(crate) const SUMMARY_TABLE: &str = "rm_summary";

/// The stored columns, in file order.
const COLUMNS: &str = "src_graph, src_model_class, src_node, src_nodegroup, domain_class, \
                       property, properties, range_class, tgt_graph, tgt_model_class, \
                       edge_count, src_count, tgt_count, max_out, max_in, resource_count";

/// One row of the relationship summary: a link field of one model, and one model
/// its links were observed to reach, in one layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryRow {
    /// Index of the layer this row came from (base = 0; a single head is 0).
    pub layer: usize,
    /// Graph id of the model the linking resources belong to.
    pub src_graph: String,
    /// That model's root class(es). At open this is the UNION of the classes every
    /// layer's summary records for the model (layering unions a model's classes).
    pub src_model_class: Vec<String>,
    /// The link field: node id (the edge files' `src_node` band) and its nodegroup.
    pub src_node: String,
    pub src_nodegroup: String,
    /// Class(es) of the field's parent node, as the model declares them.
    pub domain_class: Vec<String>,
    /// The field's first ontology property (`None` = the field is unannotated).
    pub property: Option<String>,
    /// Every property the field carries — what a property reference is matched
    /// against (the same list the compiler's property-addressed paths match).
    pub properties: Vec<String>,
    /// Class(es) declared on the field's own node: the DECLARED class of what it
    /// points at, which the observed target may be narrower than or differ from.
    pub range_class: Vec<String>,
    /// Model actually reached. `None` = the target is not a resource of this
    /// row's layer ("external": it may be in another layer, or nowhere).
    pub tgt_graph: Option<String>,
    /// The reached model's root class(es), unioned across layers like
    /// `src_model_class`. Empty for an external target AND for a target whose
    /// model has no root class; `tgt_graph` tells the two apart.
    pub tgt_model_class: Vec<String>,
    /// Edge rows / distinct sources / distinct targets of this (field, target model)
    /// in this layer. Exact for the layer alone; upper bounds once a higher layer
    /// overrides the field's nodegroup on some of these sources.
    pub edge_count: u64,
    pub src_count: u64,
    pub tgt_count: u64,
    /// Largest number of this row's edges leaving one source / entering one target.
    pub max_out: u64,
    pub max_in: u64,
}

impl SummaryRow {
    /// The target is not in this row's layer (see [`tgt_graph`](Self::tgt_graph)).
    pub fn is_external(&self) -> bool {
        self.tgt_graph.is_none()
    }
}

/// One model, as the layers' summaries declare it — see
/// [`DuckReader::models`](crate::DuckReader::models).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSummary {
    pub graph_id: String,
    /// The model's root class(es): the union over every layer that declares it.
    pub classes: Vec<String>,
    /// `(layer, resources of this model in that layer)` for each layer that
    /// declares the model, base first. A layer may declare a model and hold none
    /// of its resources (`0`).
    pub resource_counts: Vec<(usize, u64)>,
}

impl ModelSummary {
    /// The per-layer counts added up. Exact for one layer; an UPPER BOUND for a
    /// stack — a resource present in two layers (an overlay extending it) is
    /// counted in both.
    pub fn resource_count(&self) -> u64 {
        self.resource_counts.iter().map(|(_, n)| n).sum()
    }
}

/// An answer from the summary, or the honest absence of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SummaryAnswer<T> {
    /// Every layer in the stack carries a summary; the value is complete (subject
    /// to the upper-bound rule for counts under overlays).
    Known(T),
    /// At least one layer has no readable `summary.parquet`. `partial` is what the
    /// layers that DO carry one say — true as far as it goes, but not exhaustive:
    /// an empty `partial` does NOT mean "none".
    Unknown { partial: T },
}

impl<T> SummaryAnswer<T> {
    /// The value, only if it is complete.
    pub fn known(self) -> Option<T> {
        match self {
            SummaryAnswer::Known(v) => Some(v),
            SummaryAnswer::Unknown { .. } => None,
        }
    }
    pub fn is_known(&self) -> bool {
        matches!(self, SummaryAnswer::Known(_))
    }
}

/// One step of a path shape: follow a link field (optionally one carrying
/// `property`) to a resource (optionally one whose model is of `class`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShapeStep {
    /// The link's ontology property; `None` = any link field.
    pub property: Option<String>,
    /// The class of the model reached; `None` = any model.
    pub class: Option<String>,
}

impl ShapeStep {
    /// A step along any link field to any model.
    pub fn any() -> Self {
        Self::default()
    }
    pub fn by_property(property: &str) -> Self {
        Self {
            property: Some(property.to_string()),
            class: None,
        }
    }
    pub fn to_class(class: &str) -> Self {
        Self {
            property: None,
            class: Some(class.to_string()),
        }
    }
    /// A step along `property` to a model of `class`.
    pub fn new(property: &str, class: &str) -> Self {
        Self {
            property: Some(property.to_string()),
            class: Some(class.to_string()),
        }
    }
}

/// A path shape: forward link hops from a starting model. Each step is followed
/// from the resources the previous step reached.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathShape {
    /// The class of the starting model; `None` = start anywhere.
    pub start_class: Option<String>,
    pub steps: Vec<ShapeStep>,
}

/// Whether a path shape can have any instance, as far as the summaries can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Every step has a row it can follow (in some layer). NOT a promise that a
    /// path exists: rows are per field, not per resource, and counts are upper
    /// bounds under overlays — but it cannot be ruled out without reading edges.
    Yes,
    /// Some step has no row in ANY layer, and every layer carries a summary: no
    /// such path exists in this stack. Exact.
    No,
    /// The layers that carry a summary do not complete the path, but at least one
    /// layer has no summary and could.
    Unknown,
}

/// Degree statistics of one link field, summed over its rows (every target model,
/// every layer). See [`DuckReader::fan_out`](crate::DuckReader::fan_out).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FanStats {
    /// Edges of the field. Exact for one layer; an upper bound for a stack.
    pub edge_count: u64,
    /// The rows' endpoint counts added up (sources for fan-out, targets for
    /// fan-in). An upper bound on the distinct endpoints: an endpoint is counted
    /// once per row it appears in (a source linking to two target models; a
    /// resource present in two layers).
    pub endpoint_count: u64,
    /// An upper bound on the degree of any one endpoint through this field.
    pub max: u64,
}

impl FanStats {
    /// `edge_count / endpoint_count` — the mean degree, for hop ordering. Exact
    /// when the field has a single row; otherwise an estimate that errs low (the
    /// endpoint count errs high). [`max`](Self::max) is the bound to plan against.
    pub fn mean(&self) -> f64 {
        if self.endpoint_count == 0 {
            0.0
        } else {
            self.edge_count as f64 / self.endpoint_count as f64
        }
    }
}

/// One band of one edge file: a link field, with the model it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FieldBand {
    pub src_graph: String,
    pub src_node: String,
    pub src_nodegroup: String,
}

/// Every layer's summary rows, loaded at open.
#[derive(Debug, Default)]
pub(crate) struct LayerSummaries {
    /// Relationship rows only (model rows are folded into `models`).
    rows: Vec<SummaryRow>,
    /// Every declared model, classes unioned across layers, ordered by graph id.
    models: Vec<ModelSummary>,
    /// Layers (by index) with no readable summary — the source of "unknown".
    unknown_layers: Vec<usize>,
}

impl LayerSummaries {
    /// Load the summaries of a stack. `sources[i]` is layer `i`'s summary file
    /// (a local path or a URL), or `None` if the layer has none. Each present file
    /// is read ONCE, into the [`SUMMARY_TABLE`] temp table and from there into
    /// memory; a file that cannot be read (absent columns, corrupt) leaves its
    /// layer "unknown" rather than failing the open or reading as empty.
    pub(crate) fn load(conn: &Connection, sources: &[Option<String>]) -> Result<Self, DuckError> {
        conn.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {SUMMARY_TABLE} (
               layer INTEGER, src_graph VARCHAR, src_model_class VARCHAR[],
               src_node VARCHAR, src_nodegroup VARCHAR, domain_class VARCHAR[],
               property VARCHAR, properties VARCHAR[], range_class VARCHAR[],
               tgt_graph VARCHAR, tgt_model_class VARCHAR[],
               edge_count BIGINT, src_count BIGINT, tgt_count BIGINT,
               max_out BIGINT, max_in BIGINT, resource_count BIGINT);"
        ))?;
        let mut unknown_layers = Vec::new();
        for (i, source) in sources.iter().enumerate() {
            let loaded = match source {
                Some(src) => conn
                    .execute_batch(&format!(
                        "INSERT INTO {SUMMARY_TABLE} SELECT {i}, {COLUMNS} \
                         FROM read_parquet('{}');",
                        sql_lit(src)
                    ))
                    .is_ok(),
                None => false,
            };
            if !loaded {
                unknown_layers.push(i);
            }
        }
        // The stack's tier cut (`crate::layers`): an excluded model is not
        // described — no model row, no relationship row from it, and no row
        // REACHING it: links into an excluded model are cut (a tiered head's own
        // summary has no such row; a full layer's is dropped here, as its edges
        // are from the composed views) — and a link field in an excluded
        // nodegroup has no row.
        if let Some(models) = crate::layers::registered_sql_list(conn, "model") {
            conn.execute_batch(&format!(
                "DELETE FROM {SUMMARY_TABLE} WHERE src_graph IN ({models}); \
                 DELETE FROM {SUMMARY_TABLE} WHERE tgt_graph IN ({models});"
            ))?;
        }
        if let Some(nodegroups) = crate::layers::registered_sql_list(conn, "nodegroup") {
            conn.execute_batch(&format!(
                "DELETE FROM {SUMMARY_TABLE} WHERE src_nodegroup IN ({nodegroups});"
            ))?;
        }
        let mut stmt = conn.prepare(&format!(
            "SELECT layer, src_graph, to_json(src_model_class)::VARCHAR, src_node, \
                    src_nodegroup, to_json(domain_class)::VARCHAR, property, \
                    to_json(properties)::VARCHAR, to_json(range_class)::VARCHAR, tgt_graph, \
                    to_json(tgt_model_class)::VARCHAR, edge_count, src_count, tgt_count, \
                    max_out, max_in, src_node IS NULL, resource_count \
             FROM {SUMMARY_TABLE} \
             ORDER BY layer, src_graph, src_node NULLS FIRST, src_nodegroup, \
                      tgt_graph NULLS LAST"
        ))?;
        let list = |json: Option<String>| -> Vec<String> {
            json.and_then(|j| serde_json::from_str::<Option<Vec<String>>>(&j).ok())
                .flatten()
                .unwrap_or_default()
        };
        let count = |n: Option<i64>| -> u64 { n.unwrap_or(0).max(0) as u64 };
        // (row, is a model row, resource_count)
        let loaded: Vec<(SummaryRow, bool, u64)> = stmt
            .query_map([], |r| {
                let row = SummaryRow {
                    layer: r.get::<_, i64>(0)? as usize,
                    src_graph: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    src_model_class: list(r.get(2)?),
                    src_node: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    src_nodegroup: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    domain_class: list(r.get(5)?),
                    property: r.get(6)?,
                    properties: list(r.get(7)?),
                    range_class: list(r.get(8)?),
                    tgt_graph: r.get(9)?,
                    tgt_model_class: list(r.get(10)?),
                    edge_count: count(r.get(11)?),
                    src_count: count(r.get(12)?),
                    tgt_count: count(r.get(13)?),
                    max_out: count(r.get(14)?),
                    max_in: count(r.get(15)?),
                };
                Ok((row, r.get::<_, bool>(16)?, count(r.get(17)?)))
            })?
            .collect::<Result<_, _>>()?;
        drop(stmt);

        // A layered model's classes are unioned at open, not at emit: each layer
        // recorded the classes ITS copy of the model declares. The model rows state
        // them for every model a layer declares (edges or not); the relationship
        // rows' copies are folded in too, which changes nothing for a v7 head.
        let mut models: std::collections::BTreeMap<String, ModelSummary> = Default::default();
        fn note(
            models: &mut std::collections::BTreeMap<String, ModelSummary>,
            graph: &str,
            stored: &[String],
        ) {
            let model = models
                .entry(graph.to_string())
                .or_insert_with(|| ModelSummary {
                    graph_id: graph.to_string(),
                    classes: Vec::new(),
                    resource_counts: Vec::new(),
                });
            for class in stored {
                if !model.classes.contains(class) {
                    model.classes.push(class.clone());
                }
            }
        }
        let mut rows: Vec<SummaryRow> = Vec::new();
        for (row, is_model, resources) in loaded {
            note(&mut models, &row.src_graph, &row.src_model_class);
            if is_model {
                if let Some(model) = models.get_mut(&row.src_graph) {
                    model.resource_counts.push((row.layer, resources));
                }
                continue;
            }
            if let Some(tgt) = &row.tgt_graph {
                note(&mut models, tgt, &row.tgt_model_class);
            }
            rows.push(row);
        }
        for row in &mut rows {
            if let Some(model) = models.get(&row.src_graph) {
                row.src_model_class = model.classes.clone();
            }
            if let Some(model) = row.tgt_graph.as_ref().and_then(|g| models.get(g)) {
                row.tgt_model_class = model.classes.clone();
            }
        }
        Ok(Self {
            rows,
            models: models.into_values().collect(),
            unknown_layers,
        })
    }

    /// Whether every layer carries a summary.
    pub(crate) fn complete(&self) -> bool {
        self.unknown_layers.is_empty()
    }

    pub(crate) fn unknown_layers(&self) -> &[usize] {
        &self.unknown_layers
    }

    fn answer<T>(&self, value: T) -> SummaryAnswer<T> {
        if self.complete() {
            SummaryAnswer::Known(value)
        } else {
            SummaryAnswer::Unknown { partial: value }
        }
    }

    /// The models the layers declare — with or without link edges — of `class` if
    /// given (matched on the unioned classes; `None` = every model). A model no
    /// layer's summary declares is not listed.
    pub(crate) fn models(
        &self,
        class: Option<&str>,
        expansion: &OntologyExpansion,
    ) -> SummaryAnswer<Vec<ModelSummary>> {
        let models = self
            .models
            .iter()
            .filter(|m| class.is_none_or(|c| has_class(&m.classes, c, expansion)))
            .cloned()
            .collect();
        self.answer(models)
    }

    /// Rows whose STORED annotations match every filter given. A filter on a
    /// column excludes rows that say nothing there (an unannotated model or field,
    /// an external target) — so a filtered result is a statement about what the
    /// models declare, not an existence test; that is [`can_reach`](Self::can_reach).
    pub(crate) fn relationships(
        &self,
        src_class: Option<&str>,
        property: Option<&str>,
        tgt_class: Option<&str>,
        expansion: &OntologyExpansion,
    ) -> SummaryAnswer<Vec<SummaryRow>> {
        let rows = self
            .rows
            .iter()
            .filter(|row| {
                src_class.is_none_or(|c| has_class(&row.src_model_class, c, expansion))
                    && property.is_none_or(|p| has_property(&row.properties, p, expansion))
                    && tgt_class.is_none_or(|c| has_class(&row.tgt_model_class, c, expansion))
            })
            .cloned()
            .collect();
        self.answer(rows)
    }

    /// The distinct link fields carrying `property` (on a model of `class`, if
    /// given) that have data in some layer — what a property/class-addressed hop
    /// expands to, minus the fields with no edges. Matching is on the stored
    /// annotations, as in [`relationships`](Self::relationships).
    pub(crate) fn fields_for(
        &self,
        property: &str,
        class: Option<&str>,
        expansion: &OntologyExpansion,
    ) -> SummaryAnswer<Vec<FieldBand>> {
        let bands: BTreeSet<FieldBand> = self
            .rows
            .iter()
            .filter(|row| {
                has_property(&row.properties, property, expansion)
                    && class.is_none_or(|c| has_class(&row.src_model_class, c, expansion))
            })
            .map(|row| FieldBand {
                src_graph: row.src_graph.clone(),
                src_node: row.src_node.clone(),
                src_nodegroup: row.src_nodegroup.clone(),
            })
            .collect();
        self.answer(bands.into_iter().collect())
    }

    /// Can `shape` have any instance? Never a false [`Reach::No`] — see the module
    /// docs (rule 3) for what is treated as "cannot be ruled out".
    ///
    /// The walk keeps the set of models the path may currently be at (or "any
    /// model", after a step into an external target). A step is followed by every
    /// row, in any layer, that leaves one of those models and may match the step;
    /// the step's reached models become the next set.
    pub(crate) fn can_reach(&self, shape: &PathShape, expansion: &OntologyExpansion) -> Reach {
        // `None` = may be at any model.
        let mut at: Option<BTreeSet<&str>> = None;
        for (i, step) in shape.steps.iter().enumerate() {
            let mut next: BTreeSet<&str> = BTreeSet::new();
            let mut next_any = false;
            let mut followed = false;
            for row in &self.rows {
                let leaves = match &at {
                    Some(models) => models.contains(row.src_graph.as_str()),
                    None => true,
                };
                // The start class constrains the first step's source model only.
                let starts = i > 0
                    || shape
                        .start_class
                        .as_deref()
                        .is_none_or(|c| may_have_class(&row.src_model_class, c, expansion));
                let along = step
                    .property
                    .as_deref()
                    .is_none_or(|p| may_have_property(&row.properties, p, expansion));
                let arrives = row.is_external()
                    || step
                        .class
                        .as_deref()
                        .is_none_or(|c| may_have_class(&row.tgt_model_class, c, expansion));
                if !(leaves && starts && along && arrives) {
                    continue;
                }
                followed = true;
                match &row.tgt_graph {
                    Some(graph) => {
                        next.insert(graph.as_str());
                    }
                    // External: the target may be of any model, in another layer.
                    None => next_any = true,
                }
            }
            if !followed {
                return if self.complete() {
                    Reach::No
                } else {
                    Reach::Unknown
                };
            }
            at = if next_any { None } else { Some(next) };
        }
        Reach::Yes
    }

    /// Out-degree statistics of the field `src_node` (edges per SOURCE resource).
    /// `None` inside the answer = no layer's summary has a row for the field.
    pub(crate) fn fan_out(&self, src_node: &str) -> SummaryAnswer<Option<FanStats>> {
        // A source's edges through one field all come from ONE layer (the composed
        // view keeps the topmost layer's nodegroup), possibly to several target
        // models: bound = the largest per-layer sum of the rows' maxima.
        self.answer(self.fan(src_node, |r| (r.src_count, r.max_out), false))
    }

    /// In-degree statistics of the field `src_node` (edges per TARGET resource).
    pub(crate) fn fan_in(&self, src_node: &str) -> SummaryAnswer<Option<FanStats>> {
        // A target sits in one row per layer (it has one model, or is external),
        // but sources in several layers may link to it: bound = the sum over
        // layers of each layer's largest row maximum.
        self.answer(self.fan(src_node, |r| (r.tgt_count, r.max_in), true))
    }

    fn fan(
        &self,
        src_node: &str,
        pick: impl Fn(&SummaryRow) -> (u64, u64),
        sum_layers: bool,
    ) -> Option<FanStats> {
        let mut edge_count = 0u64;
        let mut endpoint_count = 0u64;
        // layer → (sum of row maxima, largest row maximum)
        let mut per_layer: HashMap<usize, (u64, u64)> = HashMap::new();
        let mut any = false;
        for row in self.rows.iter().filter(|r| r.src_node == src_node) {
            any = true;
            let (endpoints, max) = pick(row);
            edge_count += row.edge_count;
            endpoint_count += endpoints;
            let layer = per_layer.entry(row.layer).or_default();
            layer.0 += max;
            layer.1 = layer.1.max(max);
        }
        if !any {
            return None;
        }
        let max = if sum_layers {
            per_layer.values().map(|(_, largest)| largest).sum()
        } else {
            per_layer.values().map(|(sum, _)| *sum).max().unwrap_or(0)
        };
        Some(FanStats {
            edge_count,
            endpoint_count,
            max,
        })
    }
}

/// Does a stored class list contain `wanted` (exactly, or as a listed sub-class)?
fn has_class(stored: &[String], wanted: &str, expansion: &OntologyExpansion) -> bool {
    stored.iter().any(|s| expansion.class_matches(wanted, s))
}

fn has_property(stored: &[String], wanted: &str, expansion: &OntologyExpansion) -> bool {
    stored.iter().any(|s| expansion.property_matches(wanted, s))
}

/// As [`has_class`], but an EMPTY list — nothing stated — cannot rule the class out.
fn may_have_class(stored: &[String], wanted: &str, expansion: &OntologyExpansion) -> bool {
    stored.is_empty() || has_class(stored, wanted, expansion)
}

fn may_have_property(stored: &[String], wanted: &str, expansion: &OntologyExpansion) -> bool {
    stored.is_empty() || has_property(stored, wanted, expansion)
}

/// The summary file beside a local tiles glob (`<dir>/tiles_*.parquet`, a single
/// `<dir>/tiles_<g>.parquet`, or a partitioned `<dir>/tiles_<g>/**`): `<dir>/summary.parquet`
/// when it exists. A glob that names no `tiles_` path component has no head dir.
pub(crate) fn beside_tiles_glob(parquet_glob: &str) -> Option<String> {
    let at = parquet_glob
        .match_indices("tiles_")
        .map(|(i, _)| i)
        .find(|&i| i == 0 || parquet_glob[..i].ends_with(['/', '\\']))?;
    let path = std::path::Path::new(&parquet_glob[..at]).join(ros_madair_format::SUMMARY_FILE);
    path.is_file().then(|| path.to_string_lossy().into_owned())
}

/// The summary file of a local layer dir, when it exists.
pub(crate) fn in_dir(dir: &std::path::Path) -> Option<String> {
    let path = dir.join(ros_madair_format::SUMMARY_FILE);
    path.is_file().then(|| path.to_string_lossy().into_owned())
}

/// The statement that RECOMPUTES a summary from a slice's own edge and resource
/// files (decision 3: a slice does not carry the full head's summary). Counts come
/// from `edges_src` / `resources_src` (table-source expressions over the slice's
/// files; `resources_src` `None` = the slice names no resources, so every target is
/// external); the annotations — which the slice's files do not carry — come from
/// the source reader's stored rows in [`SUMMARY_TABLE`], keyed by field and by
/// model. Same shape as the emitter's statement, model rows included: one for
/// EVERY model the source declares (not only those with resources in the slice —
/// the class declaration is what a layered reader unions, so dropping it could
/// turn a "yes" into a false "no"), with `resource_count` recounted from the
/// slice's resource file (0 when the slice holds none of that model).
pub(crate) fn recompute_sql(edges_src: Option<&str>, resources_src: Option<&str>) -> String {
    let edges = match edges_src {
        Some(src) => {
            format!("SELECT src_node, src_nodegroup, src_resource, target_resource FROM {src}")
        }
        None => "SELECT NULL::VARCHAR AS src_node, NULL::VARCHAR AS src_nodegroup, \
                 NULL::VARCHAR AS src_resource, NULL::VARCHAR AS target_resource WHERE false"
            .to_string(),
    };
    let resources = match resources_src {
        Some(src) => format!("SELECT resource_id, graph_id FROM {src}"),
        None => {
            "SELECT NULL::VARCHAR AS resource_id, NULL::VARCHAR AS graph_id WHERE false".to_string()
        }
    };
    format!(
        "WITH tgt AS (
           SELECT resource_id, min(graph_id) AS graph_id FROM ({resources}) GROUP BY resource_id
         ), e AS NOT MATERIALIZED (
           SELECT e.src_node, e.src_nodegroup, e.src_resource, e.target_resource,
                  t.graph_id AS tgt_graph
           FROM ({edges}) e LEFT JOIN tgt t ON t.resource_id = e.target_resource
         ), by_src AS (
           SELECT src_node, src_nodegroup, tgt_graph, src_resource, count(*) AS n
           FROM e GROUP BY ALL
         ), by_tgt AS (
           SELECT src_node, src_nodegroup, tgt_graph, target_resource, count(*) AS n
           FROM e GROUP BY ALL
         ), o AS (
           SELECT src_node, src_nodegroup, tgt_graph, sum(n)::BIGINT AS edge_count,
                  count(*)::BIGINT AS src_count, max(n)::BIGINT AS max_out
           FROM by_src GROUP BY ALL
         ), i AS (
           SELECT src_node, src_nodegroup, tgt_graph, count(*)::BIGINT AS tgt_count,
                  max(n)::BIGINT AS max_in
           FROM by_tgt GROUP BY ALL
         ), field AS (
           SELECT src_node, src_graph, src_model_class, domain_class, property, properties,
                  range_class
           FROM {SUMMARY_TABLE} WHERE src_node IS NOT NULL
           QUALIFY row_number() OVER (PARTITION BY src_node
                                      ORDER BY layer DESC, tgt_graph NULLS LAST) = 1
         ), model AS (
           -- Every model the source declares; classes unioned over its rows (all
           -- layers), sorted so the slice's bytes do not depend on row order.
           SELECT graph_id, list_sort(list_distinct(flatten(list(classes)))) AS classes FROM (
             SELECT src_graph AS graph_id, src_model_class AS classes FROM {SUMMARY_TABLE}
             UNION ALL
             SELECT tgt_graph, tgt_model_class FROM {SUMMARY_TABLE}
             WHERE tgt_graph IS NOT NULL)
           GROUP BY graph_id
         )
         SELECT * FROM (
         SELECT
           coalesce(f.src_graph, '') AS src_graph,
           coalesce(sm.classes, f.src_model_class, []::VARCHAR[]) AS src_model_class,
           o.src_node AS src_node,
           o.src_nodegroup AS src_nodegroup,
           coalesce(f.domain_class, []::VARCHAR[]) AS domain_class,
           f.property AS property,
           coalesce(f.properties, []::VARCHAR[]) AS properties,
           coalesce(f.range_class, []::VARCHAR[]) AS range_class,
           o.tgt_graph AS tgt_graph,
           CASE WHEN o.tgt_graph IS NULL THEN NULL
                ELSE coalesce(m.classes, []::VARCHAR[]) END AS tgt_model_class,
           o.edge_count AS edge_count,
           o.src_count AS src_count,
           i.tgt_count AS tgt_count,
           o.max_out AS max_out,
           i.max_in AS max_in,
           NULL::BIGINT AS resource_count
         FROM o
         JOIN i ON i.src_node = o.src_node
               AND i.src_nodegroup IS NOT DISTINCT FROM o.src_nodegroup
               AND i.tgt_graph IS NOT DISTINCT FROM o.tgt_graph
         LEFT JOIN field f ON f.src_node = o.src_node
         LEFT JOIN model sm ON sm.graph_id = f.src_graph
         LEFT JOIN model m ON m.graph_id = o.tgt_graph
         UNION ALL
         SELECT
           m.graph_id, m.classes, NULL::VARCHAR, NULL::VARCHAR, NULL::VARCHAR[],
           NULL::VARCHAR, NULL::VARCHAR[], NULL::VARCHAR[], NULL::VARCHAR, NULL::VARCHAR[],
           NULL::BIGINT, NULL::BIGINT, NULL::BIGINT, NULL::BIGINT, NULL::BIGINT,
           coalesce(rc.n, 0)::BIGINT
         FROM model m
         LEFT JOIN (SELECT graph_id, count(*) AS n FROM tgt GROUP BY graph_id) rc
                ON rc.graph_id = m.graph_id
         )
         ORDER BY src_graph, src_node NULLS FIRST, src_nodegroup, tgt_graph NULLS LAST"
    )
}
