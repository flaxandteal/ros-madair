// SPDX-License-Identifier: AGPL-3.0-or-later
//! The pure `Query` IR → DuckDB SQL lowering, with **no** libduckdb dependency.
//!
//! This is the ONE compiler: `ros-madair-duck` (native) links libduckdb and
//! *executes* the SQL this crate produces; a browser build (`wasm32`) runs the
//! identical lowering and hands the SQL to duckdb-wasm. Keeping it here — free of
//! any `Connection` — is what lets the same `compile_expr` serve both without the
//! SQL ever being hand-ported to TypeScript (the drift hazard it replaces).
//!
//! The backend *capabilities* a query depends on (concept catalog, edge table,
//! melted concept/ordered stores, spatial extension) are passed in as explicit
//! booleans, because the caller — not the compiler — knows which artifacts are
//! present: native reads them off the `DuckReader`'s registered views; the browser
//! passes which Parquet files it registered.

use std::collections::{HashMap, HashSet};

use alizarin_core::datatype_index::datatype_index_spec;
use alizarin_core::extension_type_registry::{ExtensionTypeRegistry, IndexClass};
use alizarin_core::graph::{StaticGraph, StaticNode};
// The ONE reading of a model's ontology annotations, shared with the emitter's
// relationship summary (`summary.parquet`) so the two agree by construction.
use ros_madair_handlers::ontology::{
    link_declared_targets as declared_targets, link_properties, model_classes,
};
pub use ros_madair_query::OntologyExpansion;

mod text;
pub use text::term_cond as text_term_cond;
pub mod concept_labels;
pub mod layering;
pub mod text_search;
use ros_madair_query::{ConceptOp, Expr, FieldRef, ModelRef, Query};

pub mod facet;
pub use facet::{
    compile_facets, compile_facets_over, entry_universe, quantize_ordered, quantize_ordered_bounds,
    reference_grade, Capabilities, EntryLayer, FacetPlan, FacetRow,
};

/// The query could not be lowered to DuckDB SQL: a typed/schema error — an unknown
/// path alias, a datatype not indexed for the predicate, a coarse predicate under a
/// negation, a required store/edge table absent, etc. Carries the human-facing
/// message; `ros-madair-duck` wraps it into its own `DuckError::Compile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileError(pub String);

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "compile: {}", self.0)
    }
}
impl std::error::Error for CompileError {}

/// Every resource of the model in scope — the universe that `where: None`,
/// `All([])` and the minuend of `Not(x)` range over.
///
/// The composed `tiles` view spans EVERY model in the head and carries no
/// `graph_id` column, so a bare `SELECT DISTINCT resource_id FROM tiles` is every
/// resource of every model (the G4 defect: `Not(HasLink(keyholder))` on Building
/// also returned every Person, Policy, …). Nodegroup ids are globally unique and
/// each belongs to exactly one graph, so "a tile in one of this graph's
/// nodegroups" IS model membership — no extra store, capability flag or format
/// change. The scan is pruned on `nodegroup_id` wherever the row-group statistics
/// (or a hive `nodegroup_id=` partition) allow: other models' files are skipped
/// outright when their nodegroup-id range excludes this model's (always so for a
/// single-nodegroup model; a model with many nodegroups prunes less, and never
/// reads more than the bare select did).
///
/// Membership is deliberately defined over the composed `tiles` view (a resource
/// of the model = one with at least one tile there), exactly as the unscoped
/// lowering defined "every resource". That keeps layering correct by
/// construction: whatever `open_layers` does to a tile (overlay precedence per
/// `(resource_id, nodegroup_id)`, a tiered head's absent nodegroups, an offline
/// slice's reference-grade resources carrying no tiles) applies here unchanged.
/// The per-resource `resources` entry table also carries `graph_id`, but it is a
/// best-effort view the compiler has no capability flag for, and an offline slice
/// keeps reference-grade rows in it for resources whose tiles and outgoing edges
/// are absent — as a universe it would make `Not(..)` assert facts about
/// resources the slice cannot answer for.
///
/// The model in scope is `graph`: `Query.model` at the top, the `model` of the
/// enclosing `OnLink`/`OnBacklink` inside a hop's `where`.
fn model_resources_sql(graph: &StaticGraph) -> String {
    let mut ngs: std::collections::BTreeSet<&str> = graph
        .nodegroups_slice()
        .iter()
        .map(|ng| ng.nodegroupid.as_str())
        .collect();
    ngs.extend(
        graph
            .nodes_slice()
            .iter()
            .filter_map(|n| n.nodegroup_id.as_deref())
            .filter(|ng| !ng.is_empty()),
    );
    let ngs: Vec<String> = ngs.iter().map(|ng| format!("'{}'", sql_lit(ng))).collect();
    match ngs.as_slice() {
        // A model with no nodegroups can have no tiles, hence no resources.
        [] => "SELECT DISTINCT resource_id FROM tiles WHERE false".to_string(),
        [one] => format!("SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = {one}"),
        many => format!(
            "SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id IN ({})",
            many.join(", ")
        ),
    }
}

/// Compile a whole [`Query`] to a `SELECT DISTINCT resource_id`. This is the
/// top-level entry both consumers call: `ros-madair-duck` natively and the
/// browser wasm wrapper. An absent `where` means "every resource OF THE QUERY'S
/// MODEL" (see [`model_resources_sql`]); otherwise lower the predicate via
/// [`compile_expr`]. The capability flags say which backend artifacts are present
/// (see [`compile_expr`]).
///
/// **Model scoping.** `graph` is the model in scope. `where: None`, `All([])` and
/// `Not(x)` range over that model's resources only; inside an `OnLink` /
/// `OnBacklink` `where` the scope is the hop's `model`. Positive leaves are scoped
/// by construction (their node/nodegroup ids belong to one graph). The one
/// exception is the untyped [`Expr::Backlink`], which is deliberately NOT scoped:
/// it answers "what references this resource, of ANY model, through ANY
/// predicate". To restrict it, intersect it: `All([Backlink{..}, All([])])`.
///
/// **`Not` inside an `All`.** On its own, `Not(N)` is "the resources of the model
/// in scope that do not match N" (`universe EXCEPT N`). Inside an `All` that has a
/// TYPED positive sibling it is a relative complement instead: `All([P…, Not(N)…])`
/// lowers to `((P1) INTERSECT (P2) …) EXCEPT (N1) EXCEPT (N2) …`, with no scan of
/// the model's universe. There, `Not(N)` removes N from the positive siblings'
/// result and does NOT by itself re-check model membership. That is the same
/// answer whenever the positives are within the model, which source-side leaves
/// (`HasLink`, `Concept`/`Range`/`Bbox`/`GridBox`, `OnTile`, `OnLink`, `Resource`)
/// are by construction. An `OnBacklink` yields the hop's TARGETS, which need not
/// be in the model's universe ("has a tile in one of the model's nodegroups", see
/// [`model_resources_sql`]). `All([OnBacklink…, Not(N)])` therefore differs from
/// the universe lowering in exactly two cases, and in both it now keeps the target
/// — as `where: OnBacklink…` alone always has:
///
/// 1. the data holds a link to a resource of ANOTHER model than the hop declares;
/// 2. the target has NO TILES in this head — above all an offline slice's
///    reference-grade resources, which the slice names and links to but does not
///    carry tiles for.
///
/// To get model-membership filtering back, add `All([])` as a positive sibling:
/// `All([OnBacklink…, All([]), Not(N)])` intersects with the model's universe.
///
/// "Typed" means anything but a bare untyped `Backlink` (see [`is_typed`]). With
/// no typed positive sibling — only `Not`s, or only untyped `Backlink` positives —
/// the universe lowering is kept, so `All([Backlink{..}, Not(..)])` still returns
/// referrers of the query's model only.
///
/// **Ontology addressing.** A link `path` may name its field by ontology PROPERTY
/// and a hop `model` (or `Query.model`) its model by ontology CLASS — see
/// [`ros_madair_query::FieldRef`] / [`ros_madair_query::ModelRef`]. Both are
/// resolved here, at compile time, purely against the annotations on the graphs
/// supplied; nothing in the emitted head is consulted or changed. The rules:
///
/// - **The property of a link field** is any of: the link node's `parentproperty`
///   (the property on the schema edge INTO the node — what a model author writes
///   in a CSV's `parent_property` column); the `ontologyproperty` of the schema
///   edge whose range is the node (the same fact, as Arches stores it on the
///   edge); and each non-empty `config.graphs[].ontologyProperty` (the property
///   Arches records for the resource-to-resource relation itself). See
///   [`link_properties`].
/// - **Inverse properties.** A property path also matches, from the FAR side, a
///   link field whose inverse it is. "Q is the inverse of P" comes from exactly
///   two places — the field's own non-empty
///   `config.graphs[].inverseOntologyProperty`, and the caller's
///   [`OntologyExpansion::inverse_properties`] map (read in both directions) —
///   never from built-in ontology knowledge or name patterns. An inverse match is
///   the same edge read from its other end, so the hop flips (`HasLink`/`OnLink`
///   become `OnBacklink`, `OnBacklink` becomes `OnLink`; the table is on
///   [`Lowering::expand_ontology`]). Forward and inverse matches are unioned.
///   An inverse-matched `HasLink` / `OnLink` IS a reverse hop, so like any
///   `OnBacklink` it yields the link's targets as the data has them: over a field
///   that can also target other models it may return their resources too. Add
///   `All([])` as a sibling to keep to the model in scope. A field that declares
///   its targets is only an inverse match toward those models.
/// - **The class of a model** is its root node's `ontologyclass` — a list, so a
///   model typed under several ontologies matches any of them. See
///   [`model_classes`].
/// - Matching is exact on the string as stored, plus whatever the caller's
///   [`OntologyExpansion`] lists as sub-properties / sub-classes
///   ([`compile_query_expanding`]); no inference, no ontology loaded.
/// - A property path expands to the `Any` of the alias form for every matching
///   link field; a class model to the `Any` over every supplied model of the
///   class. With both, a (field, model) pair is dropped when the field declares
///   its target models (`config.graphs[].graphid`) and the model is not one of
///   them. Each branch is the ordinary alias/graph-id hop, lowered and interned
///   like any other sub-plan, so model scoping, the relative complement and
///   shared sub-plans all apply unchanged; one match lowers to exactly the alias
///   form's SQL.
/// - `Query.model` by class: `where` is lowered once per supplied model of the
///   class (`graphs`, in order) and the results unioned, so they span models; the
///   `graph` argument is then not used. The tier check runs per model, and a
///   property path is refused if ANY field it stands for — forward or inverse,
///   in this model or another supplied one — is in an excluded nodegroup.
/// - Not accepted inside `on_tile` (a tile is one nodegroup; name the field).
#[allow(clippy::too_many_arguments)]
pub fn compile_query(
    query: &Query,
    graph: &StaticGraph,
    graphs: &[&StaticGraph],
    registry: &ExtensionTypeRegistry,
    has_catalog: bool,
    has_edges: bool,
    has_concept_index: bool,
    has_ordered: bool,
    has_grid: bool,
    spatial: bool,
    // The tier's field cut (`manifest.tier.exclude_nodegroups`). A predicate whose
    // path resolves into one of these is REFUSED at compile time (L1 audited deny) —
    // the data is physically absent in a tiered head, so L0 already returns empty;
    // this turns the silent-empty into a typed, attributed refusal. Empty = untiered.
    excluded_nodegroups: &HashSet<String>,
) -> Result<String, CompileError> {
    compile_query_expanding(
        query,
        graph,
        graphs,
        registry,
        has_catalog,
        has_edges,
        has_concept_index,
        has_ordered,
        has_grid,
        spatial,
        excluded_nodegroups,
        &OntologyExpansion::default(),
    )
}

/// [`compile_query`] with caller-supplied sub-property / sub-class knowledge: a
/// property or class reference then also matches what `expansion` lists under it.
/// This is the whole seam for ontology reasoning — the compiler infers nothing.
#[allow(clippy::too_many_arguments)]
pub fn compile_query_expanding(
    query: &Query,
    graph: &StaticGraph,
    graphs: &[&StaticGraph],
    registry: &ExtensionTypeRegistry,
    has_catalog: bool,
    has_edges: bool,
    has_concept_index: bool,
    has_ordered: bool,
    has_grid: bool,
    spatial: bool,
    excluded_nodegroups: &HashSet<String>,
    expansion: &OntologyExpansion,
) -> Result<String, CompileError> {
    let mut lowering = Lowering {
        graphs,
        registry,
        expansion,
        has_catalog,
        has_edges,
        has_concept_index,
        has_ordered,
        has_grid,
        spatial,
        memo: HashMap::new(),
        plans: Vec::new(),
    };
    // The models the query ranges over: the caller's `graph`, or — addressed by
    // class — every supplied model of that class.
    let roots: Vec<&StaticGraph> = match &query.model {
        ModelRef::Id(_) => vec![graph],
        ModelRef::Class(class) => graphs_of_class(graphs, class, expansion)?,
    };
    let mut plans = Vec::with_capacity(roots.len());
    for root in roots {
        plans.push(match &query.r#where {
            Some(expr) => {
                if !excluded_nodegroups.is_empty() {
                    check_tier(expr, root, excluded_nodegroups, graphs, registry, expansion)?;
                }
                lowering.set(expr, root)?
            }
            None => lowering.universe(root),
        });
    }
    let root = match plans.as_slice() {
        [one] => *one,
        // Several models: the union of the per-model plans, as a plan of its own.
        many => {
            let parts = many
                .iter()
                .map(|plan| {
                    let mut part = Frag::default();
                    part.push_ref(*plan);
                    part
                })
                .collect();
            lowering.plans.push(Plan {
                body: Frag::join(parts, "(", ")\nUNION\n(", ")"),
                refs: 1,
            });
            lowering.plans.len() - 1
        }
    };
    Ok(lowering.render(root))
}

/// L1 tier refusal: walk the predicate tree and REFUSE any leaf whose `path`
/// resolves into an excluded nodegroup (the field cut). Returns a typed
/// `denied` error instead of letting the query compile to a silent-empty scan
/// over the absent store. A path that does not resolve is left for
/// [`compile_expr`] to report as the real path error (never masked by a tier
/// deny). An `OnLink` hop's cross-model `where` is NOT checked here — it is scoped
/// by its own target head's tier, not this one.
fn check_tier(
    expr: &Expr,
    graph: &StaticGraph,
    excluded: &HashSet<String>,
    // Every supplied model: an INVERSE-matched property path stands for fields of
    // other models, and those must be checked against the cut too.
    graphs: &[&StaticGraph],
    registry: &ExtensionTypeRegistry,
    expansion: &OntologyExpansion,
) -> Result<(), CompileError> {
    let refuse = |path: &str, ng: &str| {
        CompileError(format!(
            "denied: '{path}' is out of scope for this tier \
             (nodegroup '{ng}' was excluded at emit)"
        ))
    };
    let check_alias = |path: &str| -> Result<(), CompileError> {
        if let Ok((_, ng)) = resolve(graph, path) {
            if excluded.contains(&ng) {
                return Err(refuse(path, &ng));
            }
        }
        Ok(())
    };
    let check_path = |path: &FieldRef| -> Result<(), CompileError> {
        // A property-addressed path stands for every link field carrying the
        // property: refuse if ANY of them is cut (fail closed — the expansion
        // would otherwise quietly read around the excluded field).
        if let FieldRef::Property(property) = path {
            let forward = link_nodes_with_property(graph, property, registry, expansion);
            let inverse = inverse_fields_toward(graphs, property, graph, registry, expansion);
            for node in forward
                .into_iter()
                .chain(inverse.into_iter().map(|(_, n)| n))
            {
                if let Some(ng) = node.nodegroup_id.as_ref() {
                    if excluded.contains(ng) {
                        return Err(refuse(&path.to_string(), ng));
                    }
                }
            }
            return Ok(());
        }
        match path {
            FieldRef::Alias(alias) => check_alias(alias),
            FieldRef::Property(_) => Ok(()),
        }
    };
    match expr {
        Expr::All(children) | Expr::Any(children) | Expr::OnTile(children) => {
            for c in children {
                check_tier(c, graph, excluded, graphs, registry, expansion)?;
            }
        }
        Expr::Not(inner) => check_tier(inner, graph, excluded, graphs, registry, expansion)?,
        Expr::Concept { path, .. }
        | Expr::HasValue { path }
        | Expr::Range { path, .. }
        | Expr::Before { path, .. }
        | Expr::After { path, .. }
        | Expr::Bbox { path, .. }
        | Expr::GridBox { path, .. } => check_alias(path)?,
        Expr::HasLink { path, .. } | Expr::OnLink { path, .. } => check_path(path)?,
        Expr::Text { fields, .. } => text::check_tier(graph, fields, excluded)?,
        // A reverse hop's alias names a field of ANOTHER model (scoped by that
        // head's tier, not this one) — but addressed by property it may resolve, as
        // an inverse, to a field of THIS model, which the cut does govern.
        Expr::OnBacklink { path, .. } => {
            if let FieldRef::Property(property) = path {
                for toward in graphs {
                    for node in inverse_fields_of(graph, property, toward, registry, expansion) {
                        if let Some(ng) = node.nodegroup_id.as_ref() {
                            if excluded.contains(ng) {
                                return Err(refuse(&path.to_string(), ng));
                            }
                        }
                    }
                }
            }
        }
        // An untyped backlink names a target resource, not a field path in this
        // model, so there is nothing tier-scoped to refuse.
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Expr → a SELECT of DISTINCT resource_id
// ---------------------------------------------------------------------------

/// Lower one predicate to a `SELECT` of distinct `resource_id`s. `graph` is the
/// model in scope (this level's aliases); `graphs` resolves a hop's target model.
///
/// **Shared sub-plans.** A sub-expression that occurs more than once under the
/// same model scope is lowered ONCE, into a `WITH … AS MATERIALIZED` CTE that every
/// occurrence reads (`SELECT resource_id FROM _rmN`). This is what keeps an
/// unrolled transitive query — `Any(chain_1, …, chain_d)`, where `chain_k`
/// contains `chain_{k-1}` — at `d` edge semijoins instead of `1 + 2 + … + d`. A
/// query with no repeated sub-expression has no CTE and lowers to exactly the
/// nested-semijoin text it always did. Because the result may start with `WITH`,
/// embed it as a subquery (`FROM (…) t`, `IN (…)`), never by textual prefixing.
#[allow(clippy::too_many_arguments)]
pub fn compile_expr(
    expr: &Expr,
    graph: &StaticGraph,
    // The model set, for resolving an OnLink hop's target model. `graph` is the
    // CURRENT model (this level's aliases); `graphs` resolves the link target.
    graphs: &[&StaticGraph],
    registry: &ExtensionTypeRegistry,
    has_catalog: bool,
    has_edges: bool,
    has_concept_index: bool,
    has_ordered: bool,
    has_grid: bool,
    spatial: bool,
) -> Result<String, CompileError> {
    let expansion = OntologyExpansion::default();
    let mut lowering = Lowering {
        graphs,
        registry,
        expansion: &expansion,
        has_catalog,
        has_edges,
        has_concept_index,
        has_ordered,
        has_grid,
        spatial,
        memo: HashMap::new(),
        plans: Vec::new(),
    };
    let root = lowering.set(expr, graph)?;
    Ok(lowering.render(root))
}

/// One piece of a lowered sub-plan's SQL: literal text, or a reference to another
/// sub-plan (by index into [`Lowering::plans`]) whose SQL is spliced in at render
/// time — inline if that plan is used once, as a CTE read if it is shared.
enum Piece {
    Sql(String),
    Ref(usize),
}

/// SQL under construction: text interleaved with sub-plan references.
#[derive(Default)]
struct Frag(Vec<Piece>);

impl Frag {
    fn sql(s: impl Into<String>) -> Self {
        Frag(vec![Piece::Sql(s.into())])
    }
    fn push(&mut self, s: impl AsRef<str>) {
        match self.0.last_mut() {
            Some(Piece::Sql(last)) => last.push_str(s.as_ref()),
            _ => self.0.push(Piece::Sql(s.as_ref().to_string())),
        }
    }
    fn push_ref(&mut self, plan: usize) {
        self.0.push(Piece::Ref(plan));
    }
    fn append(&mut self, other: Frag) {
        for piece in other.0 {
            match piece {
                Piece::Sql(s) => self.push(s),
                Piece::Ref(p) => self.push_ref(p),
            }
        }
    }
    /// `open` + the fragments joined by `sep` + `close`.
    fn join(parts: Vec<Frag>, open: &str, sep: &str, close: &str) -> Frag {
        let mut out = Frag::sql(open);
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                out.push(sep);
            }
            out.append(part);
        }
        out.push(close);
        out
    }
}

/// A distinct set-valued sub-plan (a `SELECT` of `resource_id`) and how many
/// places in the lowered query read it.
struct Plan {
    body: Frag,
    refs: usize,
}

/// One lowering run: the backend capabilities, plus the table of distinct
/// sub-plans built so far (the common-subexpression memo).
struct Lowering<'a> {
    graphs: &'a [&'a StaticGraph],
    registry: &'a ExtensionTypeRegistry,
    /// Caller-supplied sub-property / sub-class lists for ontology-addressed
    /// paths and models (empty = exact matching).
    expansion: &'a OntologyExpansion,
    has_catalog: bool,
    has_edges: bool,
    has_concept_index: bool,
    has_ordered: bool,
    has_grid: bool,
    spatial: bool,
    /// `(model in scope, expression)` → its plan. The scope is part of the key
    /// because the same expression means different things under different models
    /// (aliases resolve per graph; `Not`/`All([])` range over the model in scope).
    /// The expression is keyed by its `Debug` text: structural, total over `f64`
    /// fields, and needing no `Hash`/`Eq` on the IR. The empty string keys the
    /// model's universe (no expression's `Debug` text is empty).
    memo: HashMap<(String, String), usize>,
    plans: Vec<Plan>,
}

impl<'a> Lowering<'a> {
    /// The plan for `expr` under `graph`, lowering it on first sight and counting
    /// one more reader otherwise. A repeat is NOT re-lowered, so the reader counts
    /// of its own sub-plans stay those of the DAG, not of the expanded tree: only
    /// a plan genuinely read from two places becomes a CTE.
    fn set(&mut self, expr: &Expr, graph: &StaticGraph) -> Result<usize, CompileError> {
        // `All([])` is the model's universe itself, not a plan wrapping it.
        if matches!(expr, Expr::All(children) if children.is_empty()) {
            return Ok(self.universe(graph));
        }
        let key = (graph.graphid.clone(), format!("{expr:?}"));
        if let Some(&plan) = self.memo.get(&key) {
            self.plans[plan].refs += 1;
            return Ok(plan);
        }
        let body = self.set_body(expr, graph)?;
        Ok(self.intern(key, body))
    }

    /// The plan for "every resource of the model in scope" (see
    /// [`model_resources_sql`]) — shared like any other, so several `Not`s under
    /// one model scan the model once.
    fn universe(&mut self, graph: &StaticGraph) -> usize {
        let key = (graph.graphid.clone(), String::new());
        if let Some(&plan) = self.memo.get(&key) {
            self.plans[plan].refs += 1;
            return plan;
        }
        self.intern(key, Frag::sql(model_resources_sql(graph)))
    }

    fn intern(&mut self, key: (String, String), body: Frag) -> usize {
        self.plans.push(Plan { body, refs: 1 });
        let plan = self.plans.len() - 1;
        self.memo.insert(key, plan);
        plan
    }

    /// The final SQL for plan `root`: every plan read more than once becomes a
    /// materialized CTE (in creation order, which is dependency order — a plan's
    /// sub-plans are interned before it), everything else is spliced inline.
    ///
    /// `AS MATERIALIZED` is explicit so the sharing does not depend on the
    /// engine's inlining heuristics (DuckDB ≥ 0.8 accepts it; newer versions
    /// materialize multiply-referenced CTEs by default anyway).
    fn render(&self, root: usize) -> String {
        let names: HashMap<usize, String> = self
            .plans
            .iter()
            .enumerate()
            .filter(|(_, p)| p.refs > 1)
            .enumerate()
            .map(|(n, (plan, _))| (plan, format!("_rm{}", n + 1)))
            .collect();
        if names.is_empty() {
            return self.plan_sql(root, &names);
        }
        let mut shared: Vec<usize> = names.keys().copied().collect();
        shared.sort_unstable();
        let ctes = shared
            .iter()
            .map(|plan| {
                format!(
                    "{} AS MATERIALIZED ({})",
                    names[plan],
                    self.plan_sql(*plan, &names)
                )
            })
            .collect::<Vec<_>>()
            .join(",\n");
        format!("WITH {ctes}\n{}", self.plan_sql(root, &names))
    }

    /// Plan `plan`'s own SQL, with each sub-plan reference resolved: a read of its
    /// CTE if it has one, its SQL inline otherwise.
    fn plan_sql(&self, plan: usize, names: &HashMap<usize, String>) -> String {
        let mut out = String::new();
        for piece in &self.plans[plan].body.0 {
            match piece {
                Piece::Sql(s) => out.push_str(s),
                Piece::Ref(sub) => match names.get(sub) {
                    Some(name) => {
                        out.push_str("SELECT resource_id FROM ");
                        out.push_str(name);
                    }
                    None => out.push_str(&self.plan_sql(*sub, names)),
                },
            }
        }
        out
    }

    /// Join set-operation operands, each PARENTHESIZED. DuckDB ranks `INTERSECT`
    /// above `UNION`/`EXCEPT`, so concatenating bare `SELECT`s lets a later term bind
    /// to an earlier `EXCEPT`'s right side (a sibling constraint silently narrowing the
    /// subtrahend instead of the result — an `All[…]` that grows when you add a `Not`).
    /// Wrapping every operand makes the grouping exactly what the IR says.
    fn set_op(
        &mut self,
        children: &[Expr],
        graph: &StaticGraph,
        op: &str,
    ) -> Result<Frag, CompileError> {
        let mut parts = Vec::with_capacity(children.len());
        for c in children {
            let mut part = Frag::default();
            part.push_ref(self.set(c, graph)?);
            parts.push(part);
        }
        Ok(Frag::join(parts, "(", &format!(")\n{op}\n("), ")"))
    }

    /// Lower a non-empty `All`.
    ///
    /// With no `Not` child it is the plain intersection. With `Not` children AND a
    /// typed positive sibling (see [`is_typed`]) it is a RELATIVE complement,
    ///
    /// ```text
    /// ((P1) INTERSECT (P2) …) EXCEPT (N1) EXCEPT (N2) …
    /// ```
    ///
    /// so the negations never touch the model's universe (a scan of every tile of
    /// the model, which dominated `All([hops…, Not(seed)])`). `EXCEPT` chains
    /// left-to-right, each subtrahend and the whole positive group are
    /// parenthesized, and the group's own operands are too, so DuckDB's
    /// INTERSECT-over-EXCEPT precedence cannot regroup anything. Positives and
    /// subtrahends go through the same interning as every other sub-plan: a seed
    /// used on both sides is still ONE shared CTE.
    ///
    /// Otherwise — only `Not`s, or positives that are all untyped `Backlink`s —
    /// each `Not` keeps its own `universe EXCEPT …` lowering, which is what
    /// restricts an untyped positive to the model in scope. See the "`Not` inside
    /// an `All`" section on [`compile_query`] for the semantics.
    fn all(&mut self, children: &[Expr], graph: &StaticGraph) -> Result<Frag, CompileError> {
        let (negated, positive): (Vec<&Expr>, Vec<&Expr>) =
            children.iter().partition(|c| matches!(c, Expr::Not(_)));
        if negated.is_empty() || !positive.iter().any(|p| is_typed(p)) {
            return self.set_op(children, graph, "INTERSECT");
        }
        let mut parts = Vec::with_capacity(positive.len());
        for p in &positive {
            let mut part = Frag::default();
            part.push_ref(self.set(p, graph)?);
            parts.push(part);
        }
        let mut out = if parts.len() == 1 {
            Frag::join(parts, "(", "", ")")
        } else {
            Frag::join(parts, "((", ")\nINTERSECT\n(", "))")
        };
        for n in negated {
            let Expr::Not(inner) = n else { unreachable!() };
            // The same soundness refusal a standalone `Not` applies.
            refuse_coarse_negation(inner, self.spatial)?;
            out.push("\nEXCEPT\n(");
            out.push_ref(self.set(inner, graph)?);
            out.push(")");
        }
        Ok(out)
    }

    /// If `expr` is a link predicate that addresses its field by PROPERTY and/or
    /// its far-side model by CLASS, the equivalent alias/graph-id predicates, one
    /// per match; `None` for the plain form (and for every other expression). The
    /// rules are stated on [`compile_query`]. An expansion that matches nothing is
    /// an error that names what WOULD match.
    ///
    /// A property matches FORWARD (a field of the model that owns the link carries
    /// it) and as an INVERSE (a field carries a property whose inverse it is — see
    /// [`inverse_fields_toward`]); the two sets of branches are unioned. An inverse
    /// match is the same edge read from its other end, so it flips the hop:
    ///
    /// | written on model B, property Q          | inverse match                  | lowered as                                          |
    /// |------------------------------------------|--------------------------------|-----------------------------------------------------|
    /// | `HasLink { Q, target: None }`            | field `a` of model A, toward B | `OnBacklink { a, A, where: All([]) }`               |
    /// | `HasLink { Q, target: X }`               | field `a` of model A, toward B | `OnBacklink { a, A, where: Resource { ids: [X] } }` |
    /// | `OnLink { Q, model: M, where: W }`       | field `a` of A ∈ M, toward B   | `OnBacklink { a, A, where: W }`                     |
    /// | `OnBacklink { Q, model: M, where: W }`   | field `b` of B, toward A ∈ M   | `OnLink { b, A, where: W }`                         |
    ///
    /// ("B has a Q-link to X" is "X has a P-link to B"; "B is the Q-target of an M
    /// matching W" is "B has a P-link to an M matching W".)
    fn expand_ontology(
        &self,
        expr: &Expr,
        graph: &StaticGraph,
    ) -> Result<Option<Vec<Expr>>, CompileError> {
        let (registry, expansion) = (self.registry, self.expansion);
        match expr {
            Expr::HasLink { path, target } => {
                let FieldRef::Property(property) = path else {
                    return Ok(None);
                };
                let mut out: Vec<Expr> =
                    link_nodes_with_property(graph, property, registry, expansion)
                        .into_iter()
                        .map(|n| Expr::HasLink {
                            path: node_path(graph, n).into(),
                            target: target.clone(),
                        })
                        .collect();
                // Inverse: some source resource links to this one — to `target`
                // itself when one is named ("this —Q→ X" is "X —P→ this").
                for (source, node) in
                    inverse_fields_toward(self.graphs, property, graph, registry, expansion)
                {
                    out.push(Expr::OnBacklink {
                        path: node_path(source, node).into(),
                        model: source.graphid.as_str().into(),
                        r#where: Box::new(match target {
                            Some(t) => Expr::Resource {
                                ids: vec![t.clone()],
                            },
                            None => Expr::All(vec![]),
                        }),
                    });
                }
                if out.is_empty() {
                    return Err(self.no_such_property(graph, property));
                }
                Ok(Some(out))
            }
            // Forward hop: the field is in the model in scope, the model is the TARGET.
            Expr::OnLink {
                path,
                model,
                r#where,
            } => {
                let (field, far) = (path, model);
                if matches!((field, far), (FieldRef::Alias(_), ModelRef::Id(_))) {
                    return Ok(None);
                }
                let fields: Vec<(String, Vec<&str>)> = match field {
                    FieldRef::Alias(alias) => {
                        let (node, _) = resolve(graph, alias)?;
                        vec![(alias.to_string(), declared_targets(node))]
                    }
                    FieldRef::Property(property) => {
                        link_nodes_with_property(graph, property, registry, expansion)
                            .into_iter()
                            .map(|n| (node_path(graph, n), declared_targets(n)))
                            .collect()
                    }
                };
                let targets: Vec<&str> = match far {
                    ModelRef::Id(id) => vec![id.as_str()],
                    ModelRef::Class(class) => graphs_of_class(self.graphs, class, expansion)?
                        .into_iter()
                        .map(|g| g.graphid.as_str())
                        .collect(),
                };
                let mut out = Vec::new();
                for (field_path, declared) in &fields {
                    for target in &targets {
                        // A field that declares its target models cannot reach others.
                        if !declared.is_empty() && !declared.contains(target) {
                            continue;
                        }
                        out.push(Expr::OnLink {
                            path: field_path.as_str().into(),
                            model: (*target).into(),
                            r#where: r#where.clone(),
                        });
                    }
                }
                // Inverse: a field of a TARGET model that points back at this one —
                // the same hop, read from the far end.
                let mut inverse_candidates = 0;
                if let FieldRef::Property(property) = field {
                    for (source, node) in
                        inverse_fields_toward(self.graphs, property, graph, registry, expansion)
                    {
                        inverse_candidates += 1;
                        if targets.contains(&source.graphid.as_str()) {
                            out.push(Expr::OnBacklink {
                                path: node_path(source, node).into(),
                                model: source.graphid.as_str().into(),
                                r#where: r#where.clone(),
                            });
                        }
                    }
                }
                if out.is_empty() {
                    if let (FieldRef::Property(property), true) =
                        (field, fields.is_empty() && inverse_candidates == 0)
                    {
                        return Err(self.no_such_property(graph, property));
                    }
                    return Err(CompileError(format!(
                        "on-link {}: no matching link field of model {} (forward or inverse) \
                         declares a target among the matching models ({}); the fields \
                         declare: {}",
                        describe_hop(path, model),
                        describe_model(graph),
                        targets.join(", "),
                        fields
                            .iter()
                            .map(|(f, d)| format!("{} -> [{}]", display_alias(f), d.join(", ")))
                            .collect::<Vec<_>>()
                            .join("; ")
                    )));
                }
                Ok(Some(out))
            }
            // Reverse hop: field AND model both describe the SOURCE side; the model
            // in scope is the target.
            Expr::OnBacklink {
                path,
                model,
                r#where,
            } => {
                let (field, far) = (path, model);
                if matches!((field, far), (FieldRef::Alias(_), ModelRef::Id(_))) {
                    return Ok(None);
                }
                let sources: Vec<&StaticGraph> = match far {
                    ModelRef::Id(id) => vec![self.hop_model(id, "reverse on-link source")?],
                    ModelRef::Class(class) => graphs_of_class(self.graphs, class, expansion)?,
                };
                let mut out = Vec::new();
                for source in &sources {
                    let nodes: Vec<&StaticNode> = match field {
                        // An alias need not exist in every model of a class: the
                        // models that lack it simply contribute no branch.
                        FieldRef::Alias(alias) => resolve_node(source, alias).into_iter().collect(),
                        FieldRef::Property(property) => {
                            link_nodes_with_property(source, property, registry, expansion)
                        }
                    };
                    for node in nodes {
                        let declared = declared_targets(node);
                        if !declared.is_empty() && !declared.contains(&graph.graphid.as_str()) {
                            continue;
                        }
                        out.push(Expr::OnBacklink {
                            path: node_path(source, node).into(),
                            model: source.graphid.as_str().into(),
                            r#where: r#where.clone(),
                        });
                    }
                    // Inverse: "this is the Q-target of a source matching W" is "this
                    // has a P-link TO a source matching W" — a field of the model in
                    // scope, toward that source model.
                    if let FieldRef::Property(property) = field {
                        for node in inverse_fields_of(graph, property, source, registry, expansion)
                        {
                            out.push(Expr::OnLink {
                                path: node_path(graph, node).into(),
                                model: source.graphid.as_str().into(),
                                r#where: r#where.clone(),
                            });
                        }
                    }
                }
                if out.is_empty() {
                    return Err(match (field, sources.as_slice()) {
                        (FieldRef::Property(property), [only]) => {
                            self.no_such_property(only, property)
                        }
                        _ => CompileError(format!(
                            "reverse on-link {}: none of the source models ({}) has a \
                             matching link field (forward or inverse) that can target \
                             model {}; their link fields carry: {}",
                            describe_hop(path, model),
                            sources
                                .iter()
                                .map(|g| describe_model(g))
                                .collect::<Vec<_>>()
                                .join(", "),
                            describe_model(graph),
                            sources
                                .iter()
                                .map(|g| format!(
                                    "{}: {}",
                                    describe_model(g),
                                    describe_link_properties(g, registry)
                                ))
                                .collect::<Vec<_>>()
                                .join("; ")
                        )),
                    });
                }
                Ok(Some(out))
            }
            _ => Ok(None),
        }
    }

    /// "No link field of this model carries that property" — naming the model,
    /// listing the properties its link fields DO carry and the properties it can be
    /// reached by as an inverse, so a caller can correct itself.
    fn no_such_property(&self, graph: &StaticGraph, property: &str) -> CompileError {
        CompileError(format!(
            "no link field of model {} carries property '{property}'; its link fields \
             carry: {}; as an inverse it is reachable by: {}",
            describe_model(graph),
            describe_link_properties(graph, self.registry),
            describe_inverse_properties(self.graphs, graph, self.registry, self.expansion)
        ))
    }

    /// The hop's other-side model, by graph id.
    fn hop_model(&self, model: &str, what: &str) -> Result<&'a StaticGraph, CompileError> {
        self.graphs
            .iter()
            .copied()
            .find(|g| g.graphid == *model)
            .ok_or_else(|| {
                CompileError(format!(
                    "{what} model '{model}' not available to the compiler \
                     (open the reader over all linked models)"
                ))
            })
    }

    fn set_body(&mut self, expr: &Expr, graph: &StaticGraph) -> Result<Frag, CompileError> {
        let registry = self.registry;
        let spatial = self.spatial;
        // A property-addressed path / class-addressed model is the `Any` of its
        // alias/graph-id forms. Each branch goes back through `set`, so it is
        // interned (and shared, scoped, complemented) exactly like a hand-written
        // one; a single match reads that one plan and renders as its SQL.
        if let Some(branches) = self.expand_ontology(expr, graph)? {
            return match branches.as_slice() {
                [one] => {
                    let mut out = Frag::default();
                    out.push_ref(self.set(one, graph)?);
                    Ok(out)
                }
                _ => self.set_op(&branches, graph, "UNION"),
            };
        }
        match expr {
            // (`All([])` never reaches here — `set` answers it with the universe.)
            Expr::All(children) => self.all(children, graph),
            Expr::Any(children) => {
                if children.is_empty() {
                    return Ok(Frag::sql("SELECT resource_id FROM tiles WHERE false"));
                }
                self.set_op(children, graph, "UNION")
            }
            Expr::Not(inner) => {
                // Soundness: `EXCEPT inner` is set-complement over resource_id, so if
                // `inner` compiles to a SUPERSET (a coarse predicate) the complement
                // UNDER-approximates and silently drops real matches. The only coarse
                // leaf in this backend is a `Bbox` WITHOUT the spatial extension (the
                // bbox-overlap superset, no exact ST_Intersects fine step). Refuse it
                // rather than mis-answer — the exact analogue of the head compiler's
                // `NegatedCoarsePredicate`. With spatial loaded a Bbox is exact and
                // this passes, so a Bbox under `Not` REQUIRES spatial.
                refuse_coarse_negation(inner, spatial)?;
                // The minuend is the MODEL IN SCOPE (see `model_resources_sql`), never
                // the whole head: `Not(x)` on Building is "the Buildings that do not
                // match x", not "every resource of every model that does not".
                //
                // Parenthesize the subtrahend: DuckDB gives INTERSECT higher precedence
                // than EXCEPT, so a bare `… EXCEPT a INTERSECT b` would regroup as
                // `(…) EXCEPT (a INTERSECT b)` and silently swallow a sibling term. The
                // whole Not is itself wrapped by the enclosing All/Any (see `set_op`).
                let mut out = Frag::default();
                out.push_ref(self.universe(graph));
                out.push(" EXCEPT (");
                out.push_ref(self.set(inner, graph)?);
                out.push(")");
                Ok(out)
            }
            Expr::Concept { path, op, value } => {
                if !self.has_concept_index {
                    return Err(CompileError(format!(
                        "concept filter on '{path}' needs the melted concept store — this \
                         reader has no concepts_*.parquet (this head carries no concept fields)"
                    )));
                }
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::ConceptHierarchical { .. }),
                    path,
                    "concept",
                )?;
                match op {
                    // Node-scoped EXACT membership over the melted concept store, keyed on
                    // the node (globally unique) — so two concept nodes in one nodegroup, or
                    // a concept-list node's several values, stay distinct. No cross-node
                    // conflation, and the (node_id, concept_id) sort zone-map-prunes.
                    ConceptOp::Is => Ok(Frag::sql(format!(
                        "SELECT DISTINCT resource_id FROM concept_index \
                         WHERE node_id = '{}' AND concept_id = '{}'",
                        sql_lit(&node.nodeid),
                        sql_lit(value)
                    ))),
                    // Descendant-or-self: the node's concept must be in the queried
                    // concept's subtree — a semijoin of the melted store on the ids
                    // `subtree_ids_sql` reads from the DFS-ordered `concepts` catalog
                    // (works for `concept` AND `reference` — shared class).
                    // concept_index = the melt; concepts = the interval catalog.
                    ConceptOp::DescendantOrSelfOf => {
                        if !self.has_catalog {
                            return Err(CompileError(format!(
                                "descendant-or-self on '{path}' needs the concept \
                                 catalog — open with `open_with_catalog`"
                            )));
                        }
                        Ok(Frag::sql(format!(
                            "SELECT DISTINCT ci.resource_id FROM concept_index ci \
                             WHERE ci.node_id = '{}' AND ci.concept_id IN ({})",
                            sql_lit(&node.nodeid),
                            subtree_ids_sql(value)
                        )))
                    }
                }
            }
            Expr::Range { path, lo, hi } => {
                if !self.has_ordered {
                    return Err(CompileError(format!(
                        "range filter on '{path}' needs the melted ordered store — this \
                         reader has no ordered_*.parquet (re-emit with the melt)"
                    )));
                }
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::Ordered),
                    path,
                    "range",
                )?;
                // Node-scoped range over the (node_id, q_lo, q_hi)-sorted ordered store, so
                // the predicate zone-map-prunes instead of scanning the geo-clustered tile row.
                Ok(Frag::sql(ordered_range_sql(
                    "SELECT DISTINCT resource_id",
                    "resource_id",
                    node,
                    *lo,
                    *hi,
                )))
            }
            Expr::Before { path, key } | Expr::After { path, key } => {
                if !self.has_ordered {
                    return Err(CompileError(format!(
                        "before/after filter on '{path}' needs the melted ordered store — this \
                         reader has no ordered_*.parquet (re-emit with the melt)"
                    )));
                }
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::Ordered),
                    path,
                    "before/after",
                )?;
                Ok(Frag::sql(format!(
                    "SELECT DISTINCT resource_id FROM ordered_index WHERE node_id = '{}' AND {}",
                    sql_lit(&node.nodeid),
                    ordered_side_cond(expr, *key)
                )))
            }
            Expr::Bbox {
                path,
                min_lng,
                min_lat,
                max_lng,
                max_lat,
            } => {
                let (node, ng) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::SpatialBbox),
                    path,
                    "bbox",
                )?;
                // Coarse zone-map overlap (a sound SUPERSET) AND, when spatial is loaded,
                // an exact ST_Intersects against EVERY feature of the tile (see
                // `bbox_predicate`). No spatial → coarse-only superset (the mobile path).
                let pred = bbox_predicate(
                    "",
                    &node.nodeid,
                    *min_lng,
                    *min_lat,
                    *max_lng,
                    *max_lat,
                    spatial,
                );
                Ok(Frag::sql(format!(
                    "SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = '{}' AND {pred}",
                    sql_lit(&ng)
                )))
            }
            // Spatial prune over the cell-sorted grid edge: the box → its overlapping
            // cells (the SHARED `cells_in_box` contract emit's `grid_cell` agrees with),
            // then a `cell IN (…)` semijoin that reads only those cells' row groups. A
            // cell-granular SUPERSET (see `first_coarse_path`), so no exact refine here.
            Expr::GridBox {
                path,
                min_lng,
                min_lat,
                max_lng,
                max_lat,
            } => {
                if !self.has_grid {
                    return Err(CompileError(format!(
                        "grid-box on '{path}' needs the grid edge — this reader has no \
                         grid_*.parquet (this head carries no geo resources)"
                    )));
                }
                // Validate the path names a geometry node (good errors), even though the
                // grid edge is per-resource (one centroid cell), not per-node.
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::SpatialBbox),
                    path,
                    "grid_box",
                )?;
                let cells =
                    ros_madair_handlers::cells_in_box(*min_lng, *min_lat, *max_lng, *max_lat)
                        .map_err(CompileError)?;
                let list = cells
                    .iter()
                    .map(|c| c.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                Ok(Frag::sql(format!(
                    "SELECT DISTINCT resource_id FROM grid WHERE cell IN ({list})"
                )))
            }
            // Presence: the cheapest store that holds a row for EVERY value of the
            // node. The melt writes one concept row per concept value (an
            // uncontrolled value under its raw key) and one edge row per link, so
            // those stores are exact for presence; the ordered store is not (a date
            // alizarin cannot read has no row), so everything else reads the tile.
            Expr::HasValue { path } => {
                let (node, ng) = resolve(graph, path)?;
                match index_class(node, registry) {
                    IndexClass::ConceptHierarchical { .. } if self.has_concept_index => {
                        Ok(Frag::sql(format!(
                            "SELECT DISTINCT resource_id FROM concept_index WHERE node_id = '{}'",
                            sql_lit(&node.nodeid)
                        )))
                    }
                    IndexClass::Link if self.has_edges => Ok(Frag::sql(format!(
                        "SELECT DISTINCT src_resource AS resource_id FROM edges \
                         WHERE src_node = '{}'",
                        sql_lit(&node.nodeid)
                    ))),
                    _ => Ok(Frag::sql(format!(
                        "SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = '{}' AND {}",
                        sql_lit(&ng),
                        has_value_predicate("", &node.nodeid)
                    ))),
                }
            }
            Expr::HasLink { path, target } => {
                let path = link_alias(path)?;
                if !self.has_edges {
                    return Err(CompileError(format!(
                        "has-link on '{path}' needs the edge table — this reader has no \
                         edges_*.parquet (open a snapshot emitted with the edge slice)"
                    )));
                }
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::Link),
                    path,
                    "link",
                )?;
                // EXACT membership over the columnar edge table — per node via src_node
                // (globally unique), so a multi-link nodegroup stays precise. `None`
                // target = "has any link on this node".
                let cond = match target {
                    Some(t) => format!(" AND target_resource = '{}'", sql_lit(t)),
                    None => String::new(),
                };
                Ok(Frag::sql(format!(
                    "SELECT DISTINCT src_resource AS resource_id FROM edges \
                     WHERE src_node = '{}'{cond}",
                    sql_lit(&node.nodeid)
                )))
            }
            // Untyped reverse lookup: every resource that links to `target` through
            // ANY predicate ("what references this resource"). Over the REVERSE edge
            // index (`edges_rev`, sorted target-first) so this target-anchored lookup
            // zone-map prunes — the src-first forward `edges` could not. EXACT, so it
            // negates soundly (unlike Bbox). `redges_` co-emits with `edges_`, so the
            // edge-table availability flag gates it.
            //
            // NOT model-scoped, on purpose (G5): the referrers come back whatever
            // their model, and `graph` plays no part. `Not(Backlink)` IS scoped (the
            // minuend is the model in scope), and `All([Backlink{..}, All([])])` is
            // the way to say "only referrers of this model".
            Expr::Backlink { target } => {
                if !self.has_edges {
                    return Err(CompileError(format!(
                        "backlink to '{target}' needs the reverse edge index — this reader \
                         has no redges_*.parquet / edges_rev view (open a snapshot emitted \
                         with the reverse edge slice)"
                    )));
                }
                Ok(Frag::sql(format!(
                    "SELECT DISTINCT src_resource AS resource_id FROM edges_rev \
                     WHERE target_resource = '{}'",
                    sql_lit(target)
                )))
            }
            // Cross-resource PATH predicate → an edge-table semijoin. Compile the inner
            // predicate against the TARGET model (a set of target resource ids), then
            // keep the source resources whose `path` link lands in that set. Nested
            // OnLinks fold naturally: each wraps the inner set in another semijoin, and
            // because the inner is nested INSIDE the semijoin the selective leaf is
            // evaluated first.
            Expr::OnLink {
                path,
                model,
                r#where,
            } => {
                let (path, model) = (link_alias(path)?, model_id(model)?);
                if !self.has_edges {
                    return Err(CompileError(format!(
                        "on-link path '{path}' needs the edge table — this reader has no \
                         edges_*.parquet (open a snapshot emitted with the edge slice)"
                    )));
                }
                let (link_node, src_ng) = resolve(graph, path)?;
                expect_class(
                    link_node,
                    registry,
                    |c| matches!(c, IndexClass::Link),
                    path,
                    "link",
                )?;
                // The hop declares its target model (the link node's config does not
                // carry it), so the inner predicate's aliases resolve against the right
                // model. Match by graph id.
                let target = self.hop_model(model, "on-link target")?;
                let inner = self.set(r#where, target)?;
                let mut out = Frag::sql(format!(
                    "SELECT DISTINCT src_resource AS resource_id FROM edges \
                     WHERE src_node = '{}' AND src_nodegroup = '{}' \
                       AND target_resource IN (",
                    sql_lit(&link_node.nodeid),
                    sql_lit(&src_ng)
                ));
                out.push_ref(inner);
                out.push(")");
                Ok(out)
            }
            // Typed REVERSE hop → the SAME edge-table semijoin read from the TARGET side.
            // `path` + `where` belong to the SOURCE model (the one that owns the forward
            // link), so resolve them against that graph; keep each `target_resource` whose
            // `src_resource` is in the inner set. "buildings whose keyholder works for an
            // NGO" → the buildings, not the people.
            Expr::OnBacklink {
                path,
                model,
                r#where,
            } => {
                let (path, model) = (link_alias(path)?, model_id(model)?);
                if !self.has_edges {
                    return Err(CompileError(format!(
                        "reverse on-link path '{path}' needs the edge table — this reader \
                         has no edges_*.parquet (open a snapshot emitted with the edge slice)"
                    )));
                }
                let source = self.hop_model(model, "reverse on-link source")?;
                let (link_node, src_ng) = resolve(source, path)?;
                expect_class(
                    link_node,
                    registry,
                    |c| matches!(c, IndexClass::Link),
                    path,
                    "link",
                )?;
                let inner = self.set(r#where, source)?;
                let mut out = Frag::sql(format!(
                    "SELECT DISTINCT target_resource AS resource_id FROM edges \
                     WHERE src_node = '{}' AND src_nodegroup = '{}' \
                       AND src_resource IN (",
                    sql_lit(&link_node.nodeid),
                    sql_lit(&src_ng)
                ));
                out.push_ref(inner);
                out.push(")");
                Ok(out)
            }
            // Resource-IDENTITY leaf: the listed ids themselves, intersected with the
            // model in scope — the model's universe (see `model_resources_sql`) with a
            // `resource_id` filter, so it means exactly "these resources, where they
            // are resources of this model" and composes with layers the way the
            // universe does. A literal `IN` list is right HERE (it is the leaf's own
            // constant, pushed into the scan as a filter); the hops above it stay
            // semijoins over this set.
            Expr::Resource { ids } => {
                if ids.is_empty() {
                    return Ok(Frag::sql("SELECT resource_id FROM tiles WHERE false"));
                }
                Ok(Frag::sql(format!(
                    "{} AND resource_id {}",
                    model_resources_sql(graph),
                    id_list_cond(ids)
                )))
            }
            // Full-text: one pruned scan of the postings per term, intersected (see
            // the `text` module). Scoped to the model in scope by `graph_id`.
            Expr::Text {
                query,
                fields,
                mode,
            } => Ok(Frag::sql(text::lower(graph, query, fields, *mode)?)),
            // Same-TILE correlation: every child must hold on ONE tile of the resource.
            // A tile is one nodegroup instance, so all children must resolve to a single
            // nodegroup (else unsatisfiable — a typed error). Promoted leaves read that
            // tile row `t`'s columns directly; a link/hop child becomes `t.tileid IN
            // (edges semijoin on src_tile)`, so the link must originate from THIS tile.
            // The result is the resources with such a tile — distinct from `All`, which
            // only requires each child somewhere in the resource.
            Expr::OnTile(children) => {
                let mut ng = None;
                for c in children {
                    tile_nodegroup(c, graph, &mut ng)?;
                }
                let ng = ng.ok_or_else(|| {
                    CompileError(
                        "on_tile has no leaf predicate to anchor a nodegroup (it needs at \
                         least one concept/range/bbox/link condition)"
                            .to_string(),
                    )
                })?;
                let cond = self.tile_cond(&Expr::All(children.clone()), &ng, graph)?;
                let mut out = Frag::sql(format!(
                    "SELECT DISTINCT t.resource_id FROM tiles t \
                     WHERE t.nodegroup_id = '{}' AND ",
                    sql_lit(&ng)
                ));
                out.append(cond);
                Ok(out)
            }
        }
    }

    /// Compile an `OnTile` child into a boolean SQL fragment over the tile row bound
    /// as `t` — every fragment constrains THE SAME tile. Promoted leaves read `t`'s
    /// columns; a link/hop child becomes `t.tileid IN (edges semijoin on src_tile)`,
    /// so the link must originate from this tile. Booleans compose. `ng` is the single
    /// nodegroup every child belongs to (validated by [`tile_nodegroup`] first).
    ///
    /// The fragment itself is correlated to `t` and is never shared; the set a hop
    /// child ranges over (its `where`, in the target model) is an ordinary sub-plan
    /// and is.
    fn tile_cond(
        &mut self,
        expr: &Expr,
        ng: &str,
        graph: &StaticGraph,
    ) -> Result<Frag, CompileError> {
        let registry = self.registry;
        let spatial = self.spatial;
        match expr {
            Expr::All(children) => {
                if children.is_empty() {
                    return Ok(Frag::sql("true"));
                }
                let mut parts = Vec::with_capacity(children.len());
                for c in children {
                    parts.push(self.tile_cond(c, ng, graph)?);
                }
                Ok(Frag::join(parts, "(", " AND ", ")"))
            }
            Expr::Any(children) => {
                if children.is_empty() {
                    return Ok(Frag::sql("false"));
                }
                let mut parts = Vec::with_capacity(children.len());
                for c in children {
                    parts.push(self.tile_cond(c, ng, graph)?);
                }
                Ok(Frag::join(parts, "(", " OR ", ")"))
            }
            Expr::Not(inner) => {
                // Same coarse-negation soundness rule as the top-level `Not`: a coarse
                // bbox (no spatial) complemented under-approximates.
                if let Some(path) = first_coarse_path(inner, spatial) {
                    return Err(CompileError(format!(
                        "cannot negate the bbox predicate on '{path}' without the spatial \
                         extension inside on_tile: bbox-overlap over-approximates, so the \
                         negation would drop matching tiles"
                    )));
                }
                let mut out = Frag::sql("NOT (");
                out.append(self.tile_cond(inner, ng, graph)?);
                out.push(")");
                Ok(out)
            }
            Expr::Concept { path, op, value } => {
                if !self.has_concept_index {
                    return Err(CompileError(format!(
                        "concept filter on '{path}' inside on_tile needs the melted concept \
                         store (concepts_*.parquet)"
                    )));
                }
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::ConceptHierarchical { .. }),
                    path,
                    "concept",
                )?;
                match op {
                    // Same-tile, node-scoped membership: THIS tile carries the (node, value)
                    // in the melted store (tile_id correlates back to t, like edges.src_tile).
                    ConceptOp::Is => Ok(Frag::sql(format!(
                        "t.tileid IN (SELECT tile_id FROM concept_index \
                         WHERE node_id = '{}' AND concept_id = '{}')",
                        sql_lit(&node.nodeid),
                        sql_lit(value)
                    ))),
                    ConceptOp::DescendantOrSelfOf => {
                        if !self.has_catalog {
                            return Err(CompileError(format!(
                                "descendant-or-self on '{path}' needs the concept catalog — \
                                 open with `open_with_catalog`"
                            )));
                        }
                        // This tile's node-scoped concept is in the value's subtree.
                        Ok(Frag::sql(format!(
                            "EXISTS (SELECT 1 FROM concept_index ci \
                             WHERE ci.tile_id = t.tileid AND ci.node_id = '{n}' \
                               AND ci.concept_id IN ({ids}))",
                            n = sql_lit(&node.nodeid),
                            ids = subtree_ids_sql(value)
                        )))
                    }
                }
            }
            Expr::Range { path, lo, hi } => {
                if !self.has_ordered {
                    return Err(CompileError(format!(
                        "range filter on '{path}' inside on_tile needs the melted ordered store"
                    )));
                }
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::Ordered),
                    path,
                    "range",
                )?;
                Ok(Frag::sql(format!(
                    "t.tileid IN ({})",
                    ordered_range_sql("SELECT tile_id", "tile_id", node, *lo, *hi)
                )))
            }
            Expr::Before { path, key } | Expr::After { path, key } => {
                if !self.has_ordered {
                    return Err(CompileError(format!(
                        "before/after filter on '{path}' inside on_tile needs the melted ordered store"
                    )));
                }
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::Ordered),
                    path,
                    "before/after",
                )?;
                Ok(Frag::sql(format!(
                    "t.tileid IN (SELECT tile_id FROM ordered_index WHERE node_id = '{}' AND {})",
                    sql_lit(&node.nodeid),
                    ordered_side_cond(expr, *key)
                )))
            }
            Expr::Bbox {
                path,
                min_lng,
                min_lat,
                max_lng,
                max_lat,
            } => {
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::SpatialBbox),
                    path,
                    "bbox",
                )?;
                Ok(Frag::sql(bbox_predicate(
                    "t.",
                    &node.nodeid,
                    *min_lng,
                    *min_lat,
                    *max_lng,
                    *max_lat,
                    spatial,
                )))
            }
            Expr::HasLink { path, target } => {
                let path = link_alias(path)?;
                if !self.has_edges {
                    return Err(CompileError(format!(
                        "has-link on '{path}' needs the edge table"
                    )));
                }
                let (node, _) = resolve(graph, path)?;
                expect_class(
                    node,
                    registry,
                    |c| matches!(c, IndexClass::Link),
                    path,
                    "link",
                )?;
                let cond = match target {
                    Some(t) => format!(" AND target_resource = '{}'", sql_lit(t)),
                    None => String::new(),
                };
                Ok(Frag::sql(format!(
                    "t.tileid IN (SELECT src_tile FROM edges \
                     WHERE src_node = '{}' AND src_nodegroup = '{}'{cond})",
                    sql_lit(&node.nodeid),
                    sql_lit(ng)
                )))
            }
            Expr::OnLink {
                path,
                model,
                r#where,
            } => {
                let (path, model) = (link_alias(path)?, model_id(model)?);
                if !self.has_edges {
                    return Err(CompileError(format!(
                        "on-link path '{path}' needs the edge table"
                    )));
                }
                let (link_node, _) = resolve(graph, path)?;
                expect_class(
                    link_node,
                    registry,
                    |c| matches!(c, IndexClass::Link),
                    path,
                    "link",
                )?;
                let target = self
                    .graphs
                    .iter()
                    .copied()
                    .find(|g| g.graphid == *model)
                    .ok_or_else(|| {
                        CompileError(format!(
                            "on-link target model '{model}' not available to the compiler"
                        ))
                    })?;
                let inner = self.set(r#where, target)?;
                let mut out = Frag::sql(format!(
                    "t.tileid IN (SELECT src_tile FROM edges \
                     WHERE src_node = '{}' AND src_nodegroup = '{}' \
                       AND target_resource IN (",
                    sql_lit(&link_node.nodeid),
                    sql_lit(ng)
                ));
                out.push_ref(inner);
                out.push("))");
                Ok(out)
            }
            // Resource identity on the tile row itself: THIS tile belongs to one of
            // the listed resources. (The tile is already pinned to one of this model's
            // nodegroups, so the model scope holds by construction.)
            Expr::Resource { ids } => {
                if ids.is_empty() {
                    return Ok(Frag::sql("false"));
                }
                Ok(Frag::sql(format!("t.resource_id {}", id_list_cond(ids))))
            }
            // The SAME tile stores a value at the node (whatever its datatype).
            // A link field is read from the edge table, as the record-level
            // `HasValue` reads it: one edge row per link, and a stack's link cut
            // (links into a model a tier excludes) applies to the edges.
            Expr::HasValue { path } => {
                let (node, ng) = resolve(graph, path)?;
                if self.has_edges && matches!(index_class(node, registry), IndexClass::Link) {
                    return Ok(Frag::sql(format!(
                        "t.tileid IN (SELECT src_tile FROM edges \
                         WHERE src_node = '{}' AND src_nodegroup = '{}')",
                        sql_lit(&node.nodeid),
                        sql_lit(&ng)
                    )));
                }
                Ok(Frag::sql(has_value_predicate("t.", &node.nodeid)))
            }
            Expr::OnTile(_) => Err(CompileError(
                "nested on_tile is not supported; flatten the conditions into one on_tile"
                    .to_string(),
            )),
            // A (reverse) backlink is resource-graph-wide, not a single-tile condition.
            Expr::Backlink { .. } | Expr::OnBacklink { .. } => Err(CompileError(
                "backlink cannot be an on_tile child — it is not node-scoped".to_string(),
            )),
            // A grid-box is a resource-level spatial prune, not a single-tile condition.
            Expr::GridBox { .. } => Err(CompileError(
                "grid_box cannot be an on_tile child — it is a resource-level spatial prune"
                    .to_string(),
            )),
            // Text postings are per (resource, field), summed over a nodegroup's tiles.
            Expr::Text { .. } => Err(CompileError(
                "text cannot be an on_tile child — the text index is per resource and \
                 field, not per tile"
                    .to_string(),
            )),
        }
    }
}

/// Accumulate the single nodegroup every leaf/link node in an `OnTile` subtree
/// belongs to, into `acc`. Errors if two children resolve to different nodegroups
/// — a tile is one nodegroup instance, so correlating across nodegroups is
/// unsatisfiable and a caller mistake. Leaves `acc == None` if the subtree carries
/// no leaf (e.g. an empty `All`). The OnLink/HasLink `path` resolves to the LINK
/// node, whose nodegroup is the source tile's — correct, the link lives in the tile.
fn tile_nodegroup(
    expr: &Expr,
    graph: &StaticGraph,
    acc: &mut Option<String>,
) -> Result<(), CompileError> {
    match expr {
        Expr::All(cs) | Expr::Any(cs) | Expr::OnTile(cs) => {
            for c in cs {
                tile_nodegroup(c, graph, acc)?;
            }
            Ok(())
        }
        Expr::Not(inner) => tile_nodegroup(inner, graph, acc),
        Expr::HasLink { path, .. } | Expr::OnLink { path, .. }
            if matches!(path, FieldRef::Property(_)) =>
        {
            Err(CompileError(format!(
                "a property-addressed link path ({}) cannot be an on_tile child — a tile \
                 is one nodegroup instance, and a property may name fields in several; \
                 name the field by alias inside on_tile",
                display_path(path)
            )))
        }
        Expr::OnLink { model, .. } if matches!(model, ModelRef::Class(_)) => {
            Err(CompileError(format!(
                "a class-addressed hop model ('{model}') is not supported inside on_tile; \
                 name the target model there"
            )))
        }
        Expr::Concept { .. }
        | Expr::HasValue { .. }
        | Expr::Range { .. }
        | Expr::Before { .. }
        | Expr::After { .. }
        | Expr::Bbox { .. }
        | Expr::HasLink { .. }
        | Expr::OnLink { .. } => {
            let path: &str = match expr {
                Expr::Concept { path, .. }
                | Expr::HasValue { path }
                | Expr::Range { path, .. }
                | Expr::Before { path, .. }
                | Expr::After { path, .. }
                | Expr::Bbox { path, .. } => path,
                Expr::HasLink { path, .. } | Expr::OnLink { path, .. } => link_alias(path)?,
                _ => unreachable!(),
            };
            let (_, ng) = resolve(graph, path)?;
            match acc {
                None => *acc = Some(ng),
                Some(existing) if *existing == ng => {}
                Some(existing) => {
                    return Err(CompileError(format!(
                        "on_tile children must share one nodegroup (a tile is one \
                         nodegroup instance), but '{path}' is in '{ng}' while a sibling \
                         is in '{existing}'"
                    )))
                }
            }
            Ok(())
        }
        // A backlink is not node-scoped (it spans the whole resource graph), so it
        // cannot be one of an on_tile's single-nodegroup children.
        Expr::Backlink { .. } | Expr::OnBacklink { .. } => Err(CompileError(
            "backlink cannot be an on_tile child — a tile is one nodegroup instance, \
             but a (reverse) backlink is resource-graph-wide, not node-scoped"
                .into(),
        )),
        // A resource-identity leaf constrains the tile's `resource_id`, whatever its
        // nodegroup: a valid on_tile child that anchors no nodegroup of its own.
        Expr::Resource { .. } => Ok(()),
        // A grid-box is a resource-level spatial prune (over the per-resource grid
        // edge), not a single-tile condition.
        Expr::GridBox { .. } => Err(CompileError(
            "grid_box cannot be an on_tile child — it is a resource-level spatial \
             prune, not node-scoped to one tile"
                .into(),
        )),
        Expr::Text { .. } => Err(CompileError(
            "text cannot be an on_tile child — the text index is per resource and \
             field, not per tile"
                .into(),
        )),
    }
}

// ---------------------------------------------------------------------------
// Ontology addressing: what the graphs carry, and how references match it
// ---------------------------------------------------------------------------

/// Internal path prefix naming a node by id — how the ontology expansion refers
/// to a matched link node whose alias is missing or not unique. Starts with NUL so
/// no caller-written alias can be mistaken for it.
const NODE_ID_PATH: &str = "\u{0}node:";

/// Is this node indexed as a link (resource-instance / -list, or an extension
/// datatype of the same class)?
fn is_link_node(node: &StaticNode, registry: &ExtensionTypeRegistry) -> bool {
    matches!(
        datatype_index_spec(
            &node.datatype,
            &serde_json::Value::Null,
            node_config_value(node).as_ref(),
            Some(registry),
        )
        .class,
        IndexClass::Link
    )
}

/// Every link node of `graph` carrying `property` (exactly, or as one of the
/// sub-properties `expansion` lists under it), in graph order.
fn link_nodes_with_property<'g>(
    graph: &'g StaticGraph,
    property: &str,
    registry: &ExtensionTypeRegistry,
    expansion: &OntologyExpansion,
) -> Vec<&'g StaticNode> {
    graph
        .nodes_slice()
        .iter()
        .filter(|n| n.nodegroup_id.is_some() && is_link_node(n, registry))
        .filter(|n| {
            link_properties(graph, n)
                .iter()
                .any(|stored| expansion.property_matches(property, stored))
        })
        .collect()
}

/// Every supplied model of `class` (exactly, or as one of the sub-classes
/// `expansion` lists under it), in the order supplied — or an error listing the
/// classes the supplied models do have.
fn graphs_of_class<'g>(
    graphs: &[&'g StaticGraph],
    class: &str,
    expansion: &OntologyExpansion,
) -> Result<Vec<&'g StaticGraph>, CompileError> {
    let mut seen = HashSet::new();
    let matched: Vec<&StaticGraph> = graphs
        .iter()
        .copied()
        .filter(|g| seen.insert(g.graphid.as_str()))
        .filter(|g| {
            model_classes(g)
                .iter()
                .any(|stored| expansion.class_matches(class, stored))
        })
        .collect();
    if matched.is_empty() {
        let mut seen = HashSet::new();
        let have = graphs
            .iter()
            .filter(|g| seen.insert(g.graphid.as_str()))
            .map(|g| {
                let classes = model_classes(g);
                format!(
                    "{}: {}",
                    describe_model(g),
                    if classes.is_empty() {
                        "(no class)".to_string()
                    } else {
                        classes.join(" | ")
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        return Err(CompileError(format!(
            "no supplied model has class '{class}'; the supplied models are: {have}"
        )));
    }
    Ok(matched)
}

/// Link fields that can be addressed as `property` from the side of model
/// `toward` — the INVERSE matches of a property path written on `toward`. A field
/// (of any supplied model, `toward` itself included: a self-link) qualifies when
/// `property` is one of its inverse properties toward that model
/// ([`ros_madair_query::link_inverse_properties`]): declared in its own
/// `config.graphs[].inverseOntologyProperty` for that target, or given by the
/// caller's `inverse_properties` map for a forward property it carries, in which
/// case it must also be able to target `toward` (declare it, or declare nothing).
/// Sub-property lists apply to the inverse name as to any property. In
/// supplied-model then graph order.
fn inverse_fields_toward<'g>(
    graphs: &[&'g StaticGraph],
    property: &str,
    toward: &StaticGraph,
    registry: &ExtensionTypeRegistry,
    expansion: &OntologyExpansion,
) -> Vec<(&'g StaticGraph, &'g StaticNode)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for graph in graphs.iter().copied() {
        if !seen.insert(graph.graphid.as_str()) {
            continue;
        }
        for node in inverse_fields_of(graph, property, toward, registry, expansion) {
            out.push((graph, node));
        }
    }
    out
}

/// The link fields of ONE model `graph` addressable as `property` from the side of
/// `toward` (see [`inverse_fields_toward`]).
fn inverse_fields_of<'g>(
    graph: &'g StaticGraph,
    property: &str,
    toward: &StaticGraph,
    registry: &ExtensionTypeRegistry,
    expansion: &OntologyExpansion,
) -> Vec<&'g StaticNode> {
    graph
        .nodes_slice()
        .iter()
        .filter(|n| n.nodegroup_id.is_some() && is_link_node(n, registry))
        .filter(|n| {
            ros_madair_query::link_inverse_properties(
                graph,
                n,
                Some(toward.graphid.as_str()),
                expansion,
            )
            .iter()
            .any(|stored| expansion.property_matches(property, stored))
        })
        .collect()
}

/// `Q (via 'Model'.alias), …` — the inverse properties `toward` can be addressed
/// by, with the field each comes from; for error messages.
fn describe_inverse_properties(
    graphs: &[&StaticGraph],
    toward: &StaticGraph,
    registry: &ExtensionTypeRegistry,
    expansion: &OntologyExpansion,
) -> String {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for graph in graphs.iter().copied() {
        if !seen.insert(graph.graphid.as_str()) {
            continue;
        }
        for node in graph
            .nodes_slice()
            .iter()
            .filter(|n| n.nodegroup_id.is_some() && is_link_node(n, registry))
        {
            for inverse in ros_madair_query::link_inverse_properties(
                graph,
                node,
                Some(toward.graphid.as_str()),
                expansion,
            ) {
                out.push(format!(
                    "{inverse} (via '{}'.{})",
                    graph.name,
                    node.alias.as_deref().unwrap_or(node.nodeid.as_str())
                ));
            }
        }
    }
    if out.is_empty() {
        "(nothing)".to_string()
    } else {
        out.join(", ")
    }
}

/// `alias: property | property, alias: (no property), …` for a model's link fields.
fn describe_link_properties(graph: &StaticGraph, registry: &ExtensionTypeRegistry) -> String {
    let fields: Vec<String> = graph
        .nodes_slice()
        .iter()
        .filter(|n| n.nodegroup_id.is_some() && is_link_node(n, registry))
        .map(|n| {
            let props = link_properties(graph, n);
            format!(
                "{}: {}",
                n.alias.as_deref().unwrap_or(n.nodeid.as_str()),
                if props.is_empty() {
                    "(no property)".to_string()
                } else {
                    props.join(" | ")
                }
            )
        })
        .collect();
    if fields.is_empty() {
        "(it has no link fields)".to_string()
    } else {
        fields.join(", ")
    }
}

/// `'Name' (graph-id)` for error messages.
fn describe_model(graph: &StaticGraph) -> String {
    format!("'{}' ({})", graph.name, graph.graphid)
}

/// A path as the caller wrote it, for messages (never the internal node-id form).
fn display_path(path: &FieldRef) -> String {
    match path {
        FieldRef::Property(property) => format!("property '{property}'"),
        FieldRef::Alias(alias) => display_alias(alias),
    }
}

/// An alias path for messages: quoted, or `node <id>` for the internal form.
fn display_alias(alias: &str) -> String {
    match alias.strip_prefix(NODE_ID_PATH) {
        Some(id) => format!("node {id}"),
        None => format!("'{alias}'"),
    }
}

/// The alias of a link path being LOWERED. A property path never gets here: the
/// expansion has already replaced it with its alias branches.
fn link_alias(path: &FieldRef) -> Result<&str, CompileError> {
    path.as_alias().ok_or_else(|| {
        CompileError(format!(
            "internal: property-addressed path '{path}' reached the lowering unexpanded"
        ))
    })
}

/// The graph id of a hop model being LOWERED (see [`link_alias`]).
fn model_id(model: &ModelRef) -> Result<&str, CompileError> {
    model.as_id().ok_or_else(|| {
        CompileError(format!(
            "internal: class-addressed model '{model}' reached the lowering unexpanded"
        ))
    })
}

/// `property 'P' -> class 'C'` etc., for hop error messages.
fn describe_hop(path: &FieldRef, model: &ModelRef) -> String {
    let model = match model {
        ModelRef::Class(class) => format!("class '{class}'"),
        ModelRef::Id(id) => format!("model '{id}'"),
    };
    format!("{} -> {model}", display_path(path))
}

/// The path the ontology expansion uses for a matched node: its alias when that
/// alias resolves back to this very node, otherwise the internal node-id form.
fn node_path(graph: &StaticGraph, node: &StaticNode) -> String {
    match node.alias.as_deref() {
        Some(alias)
            if !alias.is_empty()
                && !alias.contains(['.', ':'])
                && graph
                    .find_node_by_alias(alias)
                    .is_some_and(|found| found.nodeid == node.nodeid) =>
        {
            alias.to_string()
        }
        _ => format!("{NODE_ID_PATH}{}", node.nodeid),
    }
}

/// Refuse to negate a COARSE predicate (see the `Not` arm of the lowering): the
/// one check both forms of negation — `universe EXCEPT N` and the relative
/// complement inside an `All` — must pass.
fn refuse_coarse_negation(inner: &Expr, spatial: bool) -> Result<(), CompileError> {
    if let Some(path) = first_coarse_path(inner, spatial) {
        return Err(CompileError(format!(
            "cannot negate the bbox predicate on '{path}' without the spatial \
             extension: bbox-overlap over-approximates, so EXCEPT would drop \
             matching resources; open with the spatial extension (exact \
             ST_Intersects) to negate a spatial predicate"
        )));
    }
    Ok(())
}

/// Whether `expr`'s result is TYPED: bounded by the model in scope rather than
/// open to every model in the head. Only the untyped [`Expr::Backlink`] is not —
/// it returns referrers of any model. This decides whether a `Not` sibling inside
/// an `All` may be lowered as a relative complement (see [`Lowering::all`]):
///
/// - `Backlink` — untyped.
/// - `All(cs)` — typed if ANY child is (an intersection is bounded by its
///   tightest operand). `All([])` is the model's universe: typed. A `Not` child
///   counts as typed here: with a typed positive sibling the `All` is bounded by
///   that sibling, and without one the `Not` lowers to `universe EXCEPT …`, which
///   is within the model.
/// - `Any(cs)` — typed only if EVERY branch is (one untyped branch lets other
///   models into the union). `Any([])` is empty: typed.
/// - `Not(_)` — typed (standing alone it is `universe EXCEPT …`).
/// - every other leaf and hop — typed. That includes `OnBacklink`, whose result
///   is the hop's targets: in the model as far as the link data respects its
///   declared target model (see [`compile_query`]).
fn is_typed(expr: &Expr) -> bool {
    match expr {
        Expr::Backlink { .. } => false,
        Expr::All(children) => children.is_empty() || children.iter().any(is_typed),
        Expr::Any(children) => children.iter().all(is_typed),
        Expr::Not(_)
        | Expr::Concept { .. }
        | Expr::HasValue { .. }
        | Expr::HasLink { .. }
        | Expr::Range { .. }
        | Expr::Before { .. }
        | Expr::After { .. }
        | Expr::Bbox { .. }
        | Expr::GridBox { .. }
        | Expr::OnLink { .. }
        | Expr::OnTile(_)
        | Expr::OnBacklink { .. }
        | Expr::Text { .. }
        | Expr::Resource { .. } => true,
    }
}

/// The bbox predicate for a geometry node: the coarse zone-map overlap (a sound
/// SUPERSET of true intersection) AND — when the spatial extension is loaded — an
/// exact `ST_Intersects` against EVERY feature of the tile's FeatureCollection.
/// `prefix` qualifies the columns (`""` for a bare `FROM tiles`, `"t."` inside an
/// OnTile predicate).
///
/// Iterating all features is a soundness requirement, not a nicety: emit's
/// `extract_bbox` unions every feature's coordinates into the promoted bbox, so the
/// coarse prune admits a tile if *any* feature overlaps. Checking only `features[0]`
/// in the exact step would then DROP a tile whose later feature is the one that
/// intersects — a false negative beneath a sound coarse prune.
fn bbox_predicate(
    prefix: &str,
    node_id: &str,
    min_lng: f64,
    min_lat: f64,
    max_lng: f64,
    max_lat: f64,
    spatial: bool,
) -> String {
    let coarse = format!(
        "NOT ({p}geo_min_lng > {max_lng} OR {p}geo_max_lng < {min_lng} \
          OR {p}geo_min_lat > {max_lat} OR {p}geo_max_lat < {min_lat})",
        p = prefix
    );
    if !spatial {
        // No spatial extension (mobile: no android spatial binary) → coarse-only
        // superset. A Rust `geo` fine step could refine on hydrated candidates.
        return coarse;
    }
    let box_wkt = format!(
        "POLYGON (({min_lng} {min_lat}, {max_lng} {min_lat}, \
          {max_lng} {max_lat}, {min_lng} {max_lat}, {min_lng} {min_lat}))"
    );
    // ANY feature intersecting qualifies the tile: unnest the FeatureCollection and
    // test each feature's geometry. `data` is `{{ node_id: FeatureCollection }}`.
    let exact = format!(
        "EXISTS (SELECT 1 FROM (SELECT unnest(\
           CAST(json_extract({p}data, '$.\"{node}\".features') AS JSON[])) AS feat) \
         WHERE ST_Intersects(\
           ST_GeomFromGeoJSON(json_extract_string(feat, '$.geometry')), \
           ST_GeomFromText('{box_wkt}')))",
        p = prefix,
        node = sql_lit(node_id)
    );
    format!("({coarse} AND {exact})")
}

/// The path of the first predicate in `expr` that compiles to a COARSE superset
/// under the current backend capabilities, or `None` if every predicate is exact.
///
/// In the duck backend the ONLY coarse leaf is a `Bbox` without the spatial
/// extension (bbox-overlap, no exact ST_Intersects fine step); concept/range are
/// exact index reads and has-link/on-link are exact over the edge table. Recurses
/// through the boolean connectives and into an `OnLink`'s inner predicate — an
/// OnLink over a coarse target set is itself a superset of source resources.
/// `Not` uses this to refuse negating a superset (which would under-approximate).
fn first_coarse_path(expr: &Expr, spatial: bool) -> Option<&str> {
    match expr {
        Expr::Bbox { path, .. } if !spatial => Some(path.as_str()),
        Expr::Bbox { .. } => None,
        // A GridBox is ALWAYS a cell-granular superset (no exact in-substrate
        // refine — the spatial extension does not sharpen the grid), so it can
        // never be soundly negated, regardless of `spatial`.
        Expr::GridBox { path, .. } => Some(path.as_str()),
        Expr::All(children) | Expr::Any(children) | Expr::OnTile(children) => {
            children.iter().find_map(|c| first_coarse_path(c, spatial))
        }
        Expr::Not(inner) => first_coarse_path(inner, spatial),
        Expr::OnLink { r#where, .. } | Expr::OnBacklink { r#where, .. } => {
            first_coarse_path(r#where, spatial)
        }
        Expr::Concept { .. }
        | Expr::HasValue { .. }
        | Expr::Range { .. }
        | Expr::Before { .. }
        | Expr::After { .. }
        | Expr::HasLink { .. }
        | Expr::Backlink { .. }
        | Expr::Text { .. }
        | Expr::Resource { .. } => None,
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Resolve a bare-alias path to its node and nodegroup id.
fn resolve<'g>(
    graph: &'g StaticGraph,
    path: &str,
) -> Result<(&'g StaticNode, String), CompileError> {
    let node = resolve_node(graph, path)?;
    let ng = node
        .nodegroup_id
        .clone()
        .ok_or_else(|| CompileError(format!("node '{path}' has no nodegroup")))?;
    Ok((node, ng))
}

/// Resolve a path to its node: a bare alias (global lookup), or a dot-qualified
/// path walked from the root by alias through the schema tree (following edges) —
/// e.g. `address.location`. Mirrors `ros-madair-query`'s `PathResolver` so both
/// compilers resolve paths identically; independent of `build_indices`.
fn resolve_node<'g>(graph: &'g StaticGraph, path: &str) -> Result<&'g StaticNode, CompileError> {
    // Internal: a node the ontology expansion matched but that has no usable alias.
    if let Some(id) = path.strip_prefix(NODE_ID_PATH) {
        return graph
            .nodes_slice()
            .iter()
            .find(|n| n.nodeid == id)
            .ok_or_else(|| CompileError(format!("unknown node id '{id}'")));
    }
    let components: Vec<&str> = path.split('.').collect();
    if components.len() == 1 {
        return graph
            .find_node_by_alias(components[0])
            .ok_or_else(|| CompileError(format!("unknown path alias '{path}'")));
    }
    // Dotted: children by edge (domainnode -> rangenode), then walk from the root.
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for edge in graph.edges_slice() {
        children
            .entry(edge.domainnode_id.as_str())
            .or_default()
            .push(edge.rangenode_id.as_str());
    }
    let nodes_by_id: HashMap<&str, &StaticNode> = graph
        .nodes_slice()
        .iter()
        .map(|n| (n.nodeid.as_str(), n))
        .collect();
    let mut current: &StaticNode = graph.get_root();
    for component in &components {
        let child_ids = children
            .get(current.nodeid.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        match child_ids
            .iter()
            .filter_map(|id| nodes_by_id.get(id).copied())
            .find(|n| n.alias.as_deref() == Some(*component))
        {
            Some(node) => current = node,
            None => {
                return Err(CompileError(format!(
                    "unknown path component '{component}' in '{path}'"
                )))
            }
        }
    }
    Ok(current)
}

fn node_config_value(node: &StaticNode) -> Option<serde_json::Value> {
    if node.config.is_empty() {
        return None;
    }
    Some(serde_json::Value::Object(
        node.config
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    ))
}

/// The node's index class, as the emitter classified it.
fn index_class(node: &StaticNode, registry: &ExtensionTypeRegistry) -> IndexClass {
    datatype_index_spec(
        &node.datatype,
        &serde_json::Value::Null,
        node_config_value(node).as_ref(),
        Some(registry),
    )
    .class
}

/// SQL boolean: the tile row (columns prefixed `p`: `""` for a bare `FROM tiles`,
/// `"t."` inside an `on_tile`) stores a value at `node_id`. JSON `null`, an empty
/// string, an empty list and an empty object are "no value", as is an absent key.
pub fn has_value_predicate(p: &str, node_id: &str) -> String {
    let v = format!("json_extract({p}data, '$.\"{}\"')", sql_lit(node_id));
    format!("({v} IS NOT NULL AND CAST({v} AS VARCHAR) NOT IN ('null', '\"\"', '[]', '{{}}'))")
}

/// Assert the node's index class matches the predicate, or a typed error (same
/// discipline the head-SQL compiler enforces).
fn expect_class(
    node: &StaticNode,
    registry: &ExtensionTypeRegistry,
    ok: impl Fn(&IndexClass) -> bool,
    path: &str,
    predicate: &str,
) -> Result<(), CompileError> {
    let class = datatype_index_spec(
        &node.datatype,
        &serde_json::Value::Null,
        node_config_value(node).as_ref(),
        Some(registry),
    )
    .class;
    if ok(&class) {
        Ok(())
    } else {
        Err(CompileError(format!(
            "'{path}' (datatype '{}') is not indexed for a {predicate} predicate",
            node.datatype
        )))
    }
}

/// Whether an ordered node holds DATED values — `[q_lo, q_hi]` day bounds, read
/// by `ros_madair_handlers::date_bounds` — rather than a point (`number`:
/// `q_lo = q_hi`). The same test the emitter makes on the node's datatype.
fn is_dated(node: &StaticNode) -> bool {
    matches!(node.datatype.as_str(), "date" | "edtf")
}

/// The rows of `ordered_index` on `node` that a `Range [lo, hi]` matches, as a
/// subquery selecting `col` (`head` is its first `SELECT …` clause, so the
/// caller chooses `DISTINCT`).
///
/// A `number` is a point: `q_lo BETWEEN lo AND hi`, one scan, as before
/// FORMAT_VERSION 8.
///
/// A dated value is the days it covers, and matches when they OVERLAP the
/// range: `q_lo <= hi AND q_hi >= lo`, a NULL bound being open on its side.
/// The open-bound rows are fetched by their own `UNION ALL` branch rather than
/// `(q_lo <= hi OR q_lo IS NULL)` in one scan, and that is deliberate: an
/// `OR … IS NULL` is not pushed into the Parquet scan, so the row-group min/max
/// on `(q_lo, q_hi)` stop pruning (measured over HTTP on the 1M corpus: 239 kB
/// in 23 requests against 99 kB in 5, on a field with no open value at all).
/// The second branch finds the open rows by `open_ends > 0`: that column leads
/// the store's sort, so its min/max prune the branch to the row groups that
/// hold open rows — none, for a field without any.
fn ordered_range_sql(head: &str, col: &str, node: &StaticNode, lo: i64, hi: i64) -> String {
    let n = sql_lit(&node.nodeid);
    if !is_dated(node) {
        return format!(
            "{head} FROM ordered_index WHERE node_id = '{n}' AND q_lo BETWEEN {lo} AND {hi}"
        );
    }
    format!(
        "{head} FROM (\
         SELECT {col} FROM ordered_index WHERE node_id = '{n}' AND q_lo <= {hi} AND q_hi >= {lo} \
         UNION ALL \
         SELECT {col} FROM ordered_index WHERE node_id = '{n}' AND open_ends > 0 \
           AND (q_lo IS NULL OR q_lo <= {hi}) AND (q_hi IS NULL OR q_hi >= {lo})\
         ) o"
    )
}

/// The one-sided comparison of a `Before` / `After` leaf: the WHOLE value is on
/// that side of `key`. A NULL (open) bound compares to NULL, so such a value is
/// neither before nor after — no extra branch needed.
fn ordered_side_cond(expr: &Expr, key: i64) -> String {
    match expr {
        Expr::Before { .. } => format!("q_hi < {key}"),
        _ => format!("q_lo > {key}"),
    }
}

/// The comparison a resource-identity leaf applies to a `resource_id` column:
/// `= 'a'` for one id, `IN ('a', 'b')` for several (duplicates dropped, order
/// kept). `ids` must be non-empty — the caller lowers the empty list to "nothing".
fn id_list_cond(ids: &[String]) -> String {
    let mut seen = HashSet::new();
    let lits: Vec<String> = ids
        .iter()
        .filter(|id| seen.insert(id.as_str()))
        .map(|id| format!("'{}'", sql_lit(id)))
        .collect();
    match lits.as_slice() {
        [one] => format!("= {one}"),
        many => format!("IN ({})", many.join(", ")),
    }
}

/// Escape a single-quoted SQL string literal (double the quotes). Node/ng ids are
/// UUIDs and paths are trusted, but concept values / file paths get defended.
pub fn sql_lit(s: &str) -> String {
    s.replace('\'', "''")
}

/// The ids of the concepts at or below `concept` in the `concepts` catalogue
/// (its subtree, itself included), as a one-column subquery for `IN (…)`.
///
/// A concept's position is the SET of its catalogue rows: a concept that two
/// collections share has a row, and a DFS interval, in each. So this joins the
/// catalogue to `concept`'s rows instead of reading "the" interval with a scalar
/// subquery: a concept is in the subtree when ANY of its intervals starts
/// inside ANY interval of `concept`. Intervals of one numbering are nested or
/// disjoint, so starting inside is lying inside. With one row per concept this
/// is the same range read as before; the consumer semijoins on the ids, which
/// DuckDB turns into a pushed-down filter on the melted store when that is the
/// larger side. A concept the catalogue does not list has no rows: the
/// subquery is empty and nothing matches, as before.
pub(crate) fn subtree_ids_sql(concept: &str) -> String {
    format!(
        "SELECT c.concept_id FROM concepts x \
         JOIN concepts c ON c.dfs_enter BETWEEN x.dfs_enter AND x.dfs_leave \
         WHERE x.concept_id = '{}'",
        sql_lit(concept)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NG_LINK: &str = "ng-link";
    const NG_NAME: &str = "ng-name";

    /// A one-model graph: a self-link `related` (its own nodegroup) and a `label`
    /// string in a second nodegroup.
    fn graph() -> StaticGraph {
        let mut g: StaticGraph = serde_json::from_value(json!({
            "graphid": "g", "name": "G",
            "root": {"nodeid": "root", "name": "G", "datatype": "semantic", "graph_id": "g"},
            "nodes": [
                {"nodeid": "root", "name": "G", "datatype": "semantic", "graph_id": "g"},
                {"nodeid": "n-link", "name": "Related", "alias": "related",
                 "datatype": "resource-instance-list", "nodegroup_id": NG_LINK,
                 "graph_id": "g", "is_collector": true},
                {"nodeid": "n-name", "name": "Label", "alias": "label",
                 "datatype": "string", "nodegroup_id": NG_NAME,
                 "graph_id": "g", "is_collector": true},
            ],
            "nodegroups": [
                {"nodegroupid": NG_LINK, "cardinality": "n", "parentnodegroup_id": null},
                {"nodegroupid": NG_NAME, "cardinality": "1", "parentnodegroup_id": null},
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

    fn lower(expr: &Expr) -> String {
        let g = graph();
        let registry = ros_madair_handlers::default_registry();
        compile_expr(
            expr,
            &g,
            &[&g],
            &registry,
            false,
            true,
            false,
            false,
            false,
            false,
        )
        .expect("compiles")
    }

    fn links_to(target: &str) -> Expr {
        Expr::HasLink {
            path: "related".into(),
            target: Some(target.into()),
        }
    }
    fn hop(inner: Expr) -> Expr {
        Expr::OnLink {
            path: "related".into(),
            model: "g".into(),
            r#where: Box::new(inner),
        }
    }
    /// `chain(k)` = k `related` steps ending at `seed`: a `HasLink` leaf under
    /// `k - 1` nested hops. `chain(k)` contains `chain(k - 1)`.
    fn chain(k: usize) -> Expr {
        (1..k).fold(links_to("seed"), |inner, _| hop(inner))
    }
    /// The unrolled transitive query: `Any(chain(1), …, chain(d))`.
    fn unrolled(d: usize) -> Expr {
        Expr::Any((1..=d).map(chain).collect())
    }
    /// Edge-table reads in the lowered SQL — one per hop/leaf actually evaluated.
    fn edge_reads(sql: &str) -> usize {
        sql.matches("FROM edges WHERE").count()
    }

    const UNIVERSE: &str = "SELECT DISTINCT resource_id FROM tiles \
                            WHERE nodegroup_id IN ('ng-link', 'ng-name')";

    #[test]
    fn set_operands_are_parenthesized() {
        // Without the parens, `a INTERSECT b EXCEPT c INTERSECT d` regroups under
        // DuckDB precedence to `(a ∩ b) EXCEPT (c ∩ d)` — the bug that made an
        // All[…] grow when a Not was added. Each operand must be wrapped, and so
        // must the positive group the negation is subtracted from.
        let leaf = |t: &str| {
            format!(
                "SELECT DISTINCT src_resource AS resource_id FROM edges \
                 WHERE src_node = 'n-link' AND target_resource = '{t}'"
            )
        };
        let sql = lower(&Expr::All(vec![
            links_to("a"),
            Expr::Not(Box::new(links_to("x"))),
            links_to("c"),
        ]));
        assert_eq!(
            sql,
            format!(
                "(({})\nINTERSECT\n({}))\nEXCEPT\n({})",
                leaf("a"),
                leaf("c"),
                leaf("x")
            )
        );
    }

    #[test]
    fn not_beside_a_typed_positive_is_a_relative_complement() {
        let leaf = |t: &str| {
            format!(
                "SELECT DISTINCT src_resource AS resource_id FROM edges \
                 WHERE src_node = 'n-link' AND target_resource = '{t}'"
            )
        };
        let backlink = |t: &str| {
            format!(
                "SELECT DISTINCT src_resource AS resource_id FROM edges_rev \
                 WHERE target_resource = '{t}'"
            )
        };
        let not = |e: Expr| Expr::Not(Box::new(e));
        let untyped = |t: &str| Expr::Backlink { target: t.into() };

        // One typed positive, two negations: chained EXCEPTs, no universe scan.
        assert_eq!(
            lower(&Expr::All(vec![
                not(links_to("x")),
                links_to("a"),
                not(links_to("y")),
            ])),
            format!(
                "({})\nEXCEPT\n({})\nEXCEPT\n({})",
                leaf("a"),
                leaf("x"),
                leaf("y")
            )
        );
        // `All([])` as the positive side IS the universe — once, as the minuend.
        assert_eq!(
            lower(&Expr::All(vec![Expr::All(vec![]), not(links_to("x"))])),
            format!("({UNIVERSE})\nEXCEPT\n({})", leaf("x"))
        );

        // No typed positive: the universe lowering stays, so an untyped Backlink is
        // still restricted to the model by its Not sibling.
        assert_eq!(
            lower(&Expr::All(vec![untyped("t"), not(links_to("x"))])),
            format!(
                "({})\nINTERSECT\n({UNIVERSE} EXCEPT ({}))",
                backlink("t"),
                leaf("x")
            )
        );
        // Only Nots: likewise (each is its own complement within the model, and
        // they share the one universe scan).
        let only_nots = lower(&Expr::All(vec![not(links_to("x")), not(links_to("y"))]));
        assert_eq!(only_nots.matches("FROM tiles").count(), 1, "{only_nots}");
        assert_eq!(only_nots.matches(" EXCEPT (").count(), 2, "{only_nots}");

        // Classification of nested connectives.
        let typed = |e: &Expr| {
            !lower(&Expr::All(vec![e.clone(), not(links_to("x"))])).contains("FROM tiles")
        };
        // An untyped positive beside a typed one: the All is bounded by the typed one.
        assert!(typed(&Expr::All(vec![untyped("t"), links_to("a")])));
        // Any: typed only if every branch is.
        assert!(typed(&Expr::Any(vec![links_to("a"), links_to("b")])));
        assert!(!typed(&Expr::Any(vec![links_to("a"), untyped("t")])));
        assert!(!typed(&Expr::Any(vec![untyped("t")])));
        // A nested All of untyped + Not is within the model (its own Not keeps the
        // universe), so it is typed for the OUTER All; that inner universe remains.
        let nested = lower(&Expr::All(vec![
            Expr::All(vec![untyped("t"), not(links_to("y"))]),
            not(links_to("x")),
        ]));
        assert_eq!(nested.matches("FROM tiles").count(), 1, "{nested}");
        assert!(
            nested.ends_with(&format!("\nEXCEPT\n({})", leaf("x"))),
            "{nested}"
        );
        // Hops are typed, in both directions.
        assert!(typed(&hop(links_to("a"))));
        assert!(typed(&Expr::OnBacklink {
            path: "related".into(),
            model: "g".into(),
            r#where: Box::new(links_to("a")),
        }));
    }

    #[test]
    fn a_coarse_predicate_is_refused_under_both_forms_of_not() {
        // No geometry node in this graph is needed: the refusal precedes path
        // resolution. Bbox without spatial is a superset, so neither
        // `universe EXCEPT bbox` nor `P EXCEPT bbox` is sound.
        let bbox = Expr::Bbox {
            path: "label".into(),
            min_lng: 0.0,
            min_lat: 0.0,
            max_lng: 1.0,
            max_lat: 1.0,
        };
        let g = graph();
        let registry = ros_madair_handlers::default_registry();
        let compile = |e: &Expr| {
            compile_expr(
                e,
                &g,
                &[&g],
                &registry,
                false,
                true,
                false,
                false,
                false,
                false,
            )
        };
        let alone = compile(&Expr::Not(Box::new(bbox.clone()))).unwrap_err();
        let relative =
            compile(&Expr::All(vec![links_to("a"), Expr::Not(Box::new(bbox))])).unwrap_err();
        assert!(
            alone.0.starts_with("cannot negate the bbox predicate"),
            "{alone}"
        );
        assert_eq!(alone, relative);
    }

    #[test]
    fn has_value_reads_the_store_that_holds_every_value_of_the_field() {
        let has = |path: &str| Expr::HasValue { path: path.into() };
        let tile_scan = |ng: &str, node: &str| {
            format!(
                "SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = '{ng}' AND \
                 (json_extract(data, '$.\"{node}\"') IS NOT NULL AND \
                 CAST(json_extract(data, '$.\"{node}\"') AS VARCHAR) NOT IN ('null', '\"\"', '[]', '{{}}'))"
            )
        };
        // A link field, with the edge table: one edge row per link.
        assert_eq!(
            lower(&has("related")),
            "SELECT DISTINCT src_resource AS resource_id FROM edges WHERE src_node = 'n-link'"
        );
        // A string field has no derived store: the tile rows, null and empty left out.
        assert_eq!(lower(&has("label")), tile_scan(NG_NAME, "n-name"));
        // "Has no value" is the complement within the model, and negates soundly.
        assert_eq!(
            lower(&Expr::Not(Box::new(has("label")))),
            format!("{UNIVERSE} EXCEPT ({})", tile_scan(NG_NAME, "n-name"))
        );
        // Without the edge table the link field falls back to the tile rows
        // rather than failing: presence needs no index.
        let g = graph();
        let registry = ros_madair_handlers::default_registry();
        let bare = |e: &Expr| {
            compile_expr(
                e,
                &g,
                &[&g],
                &registry,
                false,
                false,
                false,
                false,
                false,
                false,
            )
        };
        assert_eq!(bare(&has("related")).unwrap(), tile_scan(NG_LINK, "n-link"));
        // An unknown path is the usual path error.
        assert!(bare(&has("nope"))
            .unwrap_err()
            .0
            .contains("unknown path alias 'nope'"));
        // Inside on_tile: the SAME tile holds the value (correlated on `t`). A
        // link field is read from the edge table there too…
        let on_tile = lower(&Expr::OnTile(vec![has("related"), links_to("x")]));
        assert!(
            on_tile.contains(
                "FROM tiles t WHERE t.nodegroup_id = 'ng-link' AND (t.tileid IN (SELECT src_tile FROM edges \
                 WHERE src_node = 'n-link' AND src_nodegroup = 'ng-link')"
            ),
            "{on_tile}"
        );
        // …and from the tile row without one, as any other field is.
        let on_tile = bare(&Expr::OnTile(vec![has("related")])).unwrap();
        assert!(
            on_tile.contains("FROM tiles t WHERE t.nodegroup_id = 'ng-link' AND ((json_extract(t.data, '$.\"n-link\"') IS NOT NULL"),
            "{on_tile}"
        );
        // …and two fields of different nodegroups cannot share a tile.
        let e = compile_expr(
            &Expr::OnTile(vec![has("related"), has("label")]),
            &g,
            &[&g],
            &registry,
            false,
            true,
            false,
            false,
            false,
            false,
        )
        .unwrap_err();
        assert!(
            e.0.contains("on_tile children must share one nodegroup"),
            "{e}"
        );
    }

    #[test]
    fn has_value_on_an_excluded_field_is_denied_not_answered_as_missing() {
        // The tier's field cut: a presence test would otherwise read "no record
        // has a value" off the absent rows, which is a lie about the record.
        let g = graph();
        let cut: HashSet<String> = [NG_NAME.to_string()].into();
        let q = |w: Expr| Query {
            model: "g".into(),
            r#where: Some(w),
            measures: vec![],
            limit: None,
        };
        let compile = |w: Expr| {
            compile_query(
                &q(w),
                &g,
                &[&g],
                &ros_madair_handlers::default_registry(),
                false,
                true,
                false,
                false,
                false,
                false,
                &cut,
            )
        };
        let has = Expr::HasValue {
            path: "label".into(),
        };
        for w in [
            has.clone(),
            Expr::Not(Box::new(has.clone())),
            Expr::All(vec![links_to("x"), Expr::Not(Box::new(has))]),
        ] {
            let e = compile(w).unwrap_err();
            assert!(
                e.0.starts_with("denied: 'label' is out of scope for this tier"),
                "{e}"
            );
        }
        // A field the tier keeps still compiles.
        assert!(compile(Expr::HasValue {
            path: "related".into()
        })
        .is_ok());
    }

    #[test]
    fn has_value_round_trips_through_json() {
        let e: Expr = serde_json::from_str(r#"{"not": {"has_value": {"path": "label"}}}"#).unwrap();
        assert!(
            matches!(&e, Expr::Not(inner) if matches!(&**inner, Expr::HasValue { path } if path == "label"))
        );
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"not":{"has_value":{"path":"label"}}}"#
        );
    }

    #[test]
    fn vacuous_and_negated_lowerings_are_model_scoped() {
        // G4: the universe is the model's own nodegroups, never the bare `tiles`.
        assert_eq!(lower(&Expr::All(vec![])), UNIVERSE);
        assert!(
            lower(&Expr::Not(Box::new(links_to("x")))).starts_with(&format!("{UNIVERSE} EXCEPT ("))
        );
        let g = graph();
        let q = Query {
            model: "g".into(),
            r#where: None,
            measures: vec![],
            limit: None,
        };
        let sql = compile_query(
            &q,
            &g,
            &[&g],
            &ros_madair_handlers::default_registry(),
            false,
            true,
            false,
            false,
            false,
            false,
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(sql, UNIVERSE);
    }

    #[test]
    fn resource_leaf_is_the_ids_within_the_model() {
        // G1: the ids themselves, filtered to the model in scope.
        let one = Expr::Resource {
            ids: vec!["r1".into()],
        };
        assert_eq!(lower(&one), format!("{UNIVERSE} AND resource_id = 'r1'"));
        assert_eq!(
            lower(&Expr::Resource {
                ids: vec!["r1".into(), "o'brien".into(), "r1".into()],
            }),
            format!("{UNIVERSE} AND resource_id IN ('r1', 'o''brien')"),
            "several ids: an IN list, quotes escaped, duplicates dropped"
        );
        assert_eq!(
            lower(&Expr::Resource { ids: vec![] }),
            "SELECT resource_id FROM tiles WHERE false",
            "no ids selects nothing"
        );
        // The forward-from-seed anchor the leaf exists for: one hop over the seed,
        // and the seed excluded — the seed plan is shared by both uses.
        let sql = lower(&Expr::All(vec![
            Expr::OnBacklink {
                path: "related".into(),
                model: "g".into(),
                r#where: Box::new(one.clone()),
            },
            Expr::Not(Box::new(one)),
        ]));
        assert_eq!(
            sql,
            format!(
                "WITH _rm1 AS MATERIALIZED ({UNIVERSE} AND resource_id = 'r1')\n\
                 (SELECT DISTINCT target_resource AS resource_id FROM edges \
                 WHERE src_node = 'n-link' AND src_nodegroup = 'ng-link' \
                 AND src_resource IN (SELECT resource_id FROM _rm1))\n\
                 EXCEPT\n\
                 (SELECT resource_id FROM _rm1)"
            )
        );
        // Exact, so it negates; and it is a valid same-tile condition.
        let on_tile = lower(&Expr::OnTile(vec![
            links_to("x"),
            Expr::Resource {
                ids: vec!["r1".into()],
            },
        ]));
        assert!(on_tile.ends_with("AND t.resource_id = 'r1')"), "{on_tile}");
    }

    // ---- ontology addressing ------------------------------------------------

    const P14: &str = "http://www.cidoc-crm.org/cidoc-crm/P14_carried_out_by";
    const ASSISTED: &str = "https://example.org/onto#assisted_by";
    const P107I: &str = "http://www.cidoc-crm.org/cidoc-crm/P107i_is_current_or_former_member_of";
    const E7: &str = "http://www.cidoc-crm.org/cidoc-crm/E7_Activity";
    const E5: &str = "http://www.cidoc-crm.org/cidoc-crm/E5_Event";
    const E21: &str = "http://www.cidoc-crm.org/cidoc-crm/E21_Person";
    const E39: &str = "http://www.cidoc-crm.org/cidoc-crm/E39_Actor";
    const E74: &str = "http://www.cidoc-crm.org/cidoc-crm/E74_Group";

    /// A model `id` of the given root classes with link fields
    /// `(alias, parentproperty, declared target graph ids)`; each field is its own
    /// nodegroup `<id>-<alias>-ng`, node `<id>-<alias>`.
    fn onto_model(id: &str, classes: &[&str], links: &[(&str, &str, &[&str])]) -> StaticGraph {
        let root = json!({"nodeid": format!("{id}-root"), "name": id, "datatype": "semantic",
                          "graph_id": id, "ontologyclass": classes});
        let mut nodes = vec![root.clone()];
        let mut nodegroups = vec![];
        let mut edges = vec![];
        for (alias, property, targets) in links {
            let ng = format!("{id}-{alias}-ng");
            let graphs: Vec<_> = targets
                .iter()
                .map(|g| json!({"graphid": g, "ontologyProperty": "", "inverseOntologyProperty": ""}))
                .collect();
            nodes.push(
                json!({"nodeid": format!("{id}-{alias}"), "name": alias, "alias": alias,
                "datatype": "resource-instance-list", "nodegroup_id": ng, "graph_id": id,
                "is_collector": true, "parentproperty": property,
                "config": {"graphs": graphs}}),
            );
            nodegroups
                .push(json!({"nodegroupid": ng, "cardinality": "n", "parentnodegroup_id": null}));
            edges.push(json!({"domainnode_id": format!("{id}-root"),
                "rangenode_id": format!("{id}-{alias}"), "graph_id": id}));
        }
        let mut g: StaticGraph = serde_json::from_value(json!({
            "graphid": id, "name": id, "root": root, "nodes": nodes,
            "nodegroups": nodegroups, "edges": edges,
        }))
        .unwrap();
        g.build_indices();
        g
    }

    /// Event and Survey both carry P14, under different aliases; Survey also has an
    /// `assistant` field with a property of its own. Person / Org are the targets.
    fn onto_models() -> Vec<StaticGraph> {
        vec![
            onto_model("event", &[E5, E7], &[("carried_out_by", P14, &[])]),
            onto_model(
                "survey",
                &[E7],
                &[
                    ("surveyor", P14, &["person", "org"]),
                    ("assistant", ASSISTED, &["person"]),
                    ("lead", P14, &["person"]),
                ],
            ),
            onto_model("person", &[E21], &[("member_of", P107I, &["org"])]),
            onto_model("org", &[E74], &[]),
        ]
    }

    /// Lower `expr` on model `scope` over the ontology models.
    fn onto_lower_with(
        scope: &str,
        expr: &Expr,
        expansion: &OntologyExpansion,
    ) -> Result<String, CompileError> {
        onto_query(scope, scope, Some(expr.clone()), expansion, &HashSet::new())
    }
    fn onto_query(
        scope: &str,
        model: impl Into<ModelRef>,
        r#where: Option<Expr>,
        expansion: &OntologyExpansion,
        excluded: &HashSet<String>,
    ) -> Result<String, CompileError> {
        let models = onto_models();
        let all: Vec<&StaticGraph> = models.iter().collect();
        let graph = all.iter().copied().find(|g| g.graphid == scope).unwrap();
        compile_query_expanding(
            &Query {
                model: model.into(),
                r#where,
                measures: vec![],
                limit: None,
            },
            graph,
            &all,
            &ros_madair_handlers::default_registry(),
            false,
            true,
            false,
            false,
            false,
            false,
            excluded,
            expansion,
        )
    }
    fn onto_lower(scope: &str, expr: &Expr) -> String {
        onto_lower_with(scope, expr, &OntologyExpansion::default()).expect("compiles")
    }
    fn by_p(property: &str) -> FieldRef {
        ros_madair_query::by_property(property)
    }
    fn by_c(class: &str) -> ModelRef {
        ros_madair_query::by_class(class)
    }

    fn any_person() -> Box<Expr> {
        Box::new(Expr::All(vec![]))
    }

    #[test]
    fn a_property_path_is_the_union_of_the_fields_that_carry_it() {
        fn has(path: impl Into<FieldRef>) -> Expr {
            Expr::HasLink {
                path: path.into(),
                target: None,
            }
        }
        // One match: byte-identical to the alias form.
        assert_eq!(
            onto_lower("event", &has(by_p(P14))),
            onto_lower("event", &has("carried_out_by"))
        );
        assert_eq!(
            onto_lower("person", &has(by_p(P107I))),
            onto_lower("person", &has("member_of"))
        );
        // Several: the Any of the alias forms, in graph order.
        assert_eq!(
            onto_lower("survey", &has(by_p(P14))),
            onto_lower("survey", &Expr::Any(vec![has("surveyor"), has("lead")]))
        );
        // Forward hop by property to a named model: only the fields that can
        // target it (`lead` and `surveyor` declare person; all do here).
        fn hop(path: impl Into<FieldRef>, model: impl Into<ModelRef>) -> Expr {
            Expr::OnLink {
                path: path.into(),
                model: model.into(),
                r#where: any_person(),
            }
        }
        assert_eq!(
            onto_lower("survey", &hop(by_p(P14), "person")),
            onto_lower(
                "survey",
                &Expr::Any(vec![hop("surveyor", "person"), hop("lead", "person")])
            )
        );
        // `lead` declares only person, so toward org it drops out.
        assert_eq!(
            onto_lower("survey", &hop(by_p(P14), "org")),
            onto_lower("survey", &hop("surveyor", "org"))
        );
    }

    #[test]
    fn a_class_model_is_the_union_of_the_models_of_that_class() {
        fn hop(path: impl Into<FieldRef>, model: impl Into<ModelRef>) -> Expr {
            Expr::OnLink {
                path: path.into(),
                model: model.into(),
                r#where: any_person(),
            }
        }
        // Exact class: one model, identical to naming it.
        assert_eq!(
            onto_lower("survey", &hop("surveyor", by_c(E21))),
            onto_lower("survey", &hop("surveyor", "person"))
        );
        // Property + class: "follow P14 to a Person, whatever the field is called".
        assert_eq!(
            onto_lower("survey", &hop(by_p(P14), by_c(E21))),
            onto_lower(
                "survey",
                &Expr::Any(vec![hop("surveyor", "person"), hop("lead", "person")])
            )
        );
        // REVERSE hop by property + class, from the target side: every activity
        // model (Event is E5|E7, Survey E7), every P14 field of each.
        fn back(path: impl Into<FieldRef>, model: impl Into<ModelRef>) -> Expr {
            Expr::OnBacklink {
                path: path.into(),
                model: model.into(),
                r#where: Box::new(Expr::All(vec![])),
            }
        }
        assert_eq!(
            onto_lower("person", &back(by_p(P14), by_c(E7))),
            onto_lower(
                "person",
                &Expr::Any(vec![
                    back("carried_out_by", "event"),
                    back("surveyor", "survey"),
                    back("lead", "survey"),
                ])
            )
        );
        // …toward org, `lead` (person only) drops out; event declares nothing.
        assert_eq!(
            onto_lower("org", &back(by_p(P14), by_c(E7))),
            onto_lower(
                "org",
                &Expr::Any(vec![
                    back("carried_out_by", "event"),
                    back("surveyor", "survey")
                ])
            )
        );
        // An alias with a class: models of the class lacking the alias are skipped.
        assert_eq!(
            onto_lower("person", &back("surveyor", by_c(E7))),
            onto_lower("person", &back("surveyor", "survey"))
        );
    }

    #[test]
    fn sub_property_and_sub_class_lists_widen_the_match() {
        fn has(path: impl Into<FieldRef>) -> Expr {
            Expr::HasLink {
                path: path.into(),
                target: None,
            }
        }
        let mut x = OntologyExpansion::default();
        x.sub_properties.insert(P14.into(), vec![ASSISTED.into()]);
        x.sub_classes
            .insert(E39.into(), vec![E21.into(), E74.into()]);
        // P14 now also means `assistant` (graph order: surveyor, assistant, lead).
        assert_eq!(
            onto_lower_with("survey", &has(by_p(P14)), &x).unwrap(),
            onto_lower(
                "survey",
                &Expr::Any(vec![has("surveyor"), has("assistant"), has("lead")])
            )
        );
        // …and only downward: the sub-property does not match its parent.
        assert_eq!(
            onto_lower_with("survey", &has(by_p(ASSISTED)), &x).unwrap(),
            onto_lower("survey", &has("assistant"))
        );
        // E39_Actor is nobody's stored class; with the list it is Person and Org.
        fn hop(path: impl Into<FieldRef>, model: impl Into<ModelRef>) -> Expr {
            Expr::OnLink {
                path: path.into(),
                model: model.into(),
                r#where: any_person(),
            }
        }
        assert!(onto_lower_with(
            "survey",
            &hop("surveyor", by_c(E39)),
            &OntologyExpansion::default()
        )
        .is_err());
        assert_eq!(
            onto_lower_with("survey", &hop("surveyor", by_c(E39)), &x).unwrap(),
            onto_lower(
                "survey",
                &Expr::Any(vec![hop("surveyor", "person"), hop("surveyor", "org")])
            )
        );
    }

    #[test]
    fn a_class_addressed_query_spans_the_models_of_the_class() {
        let x = OntologyExpansion::default();
        let none = HashSet::new();
        let has_p14 = Expr::HasLink {
            path: by_p(P14),
            target: None,
        };
        let per_model =
            |scope: &str| onto_query(scope, scope, Some(has_p14.clone()), &x, &none).unwrap();
        // `graph` (the first argument) is irrelevant for a class query.
        for scope in ["event", "person"] {
            assert_eq!(
                onto_query(scope, by_c(E7), Some(has_p14.clone()), &x, &none).unwrap(),
                format!("({})\nUNION\n({})", per_model("event"), per_model("survey"))
            );
        }
        // No filter: the union of the models' universes.
        assert_eq!(
            onto_query("event", by_c(E7), None, &x, &none).unwrap(),
            "(SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = 'event-carried_out_by-ng')\n\
             UNION\n\
             (SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id IN \
             ('survey-assistant-ng', 'survey-lead-ng', 'survey-surveyor-ng'))"
        );
        // One model of the class: exactly that model's query.
        assert_eq!(
            onto_query("event", by_c(E5), Some(has_p14.clone()), &x, &none).unwrap(),
            per_model("event")
        );
    }

    #[test]
    fn ontology_expansion_shares_sub_plans_and_keeps_the_complement() {
        // The same property hop twice: one CTE, lowered once.
        let back = Expr::OnBacklink {
            path: by_p(P14),
            model: by_c(E7),
            r#where: Box::new(Expr::All(vec![])),
        };
        let sql = onto_lower(
            "person",
            &Expr::Any(vec![
                back.clone(),
                Expr::OnLink {
                    path: "member_of".into(),
                    model: "org".into(),
                    r#where: Box::new(Expr::OnBacklink {
                        path: by_p(P107I),
                        model: by_c(E21),
                        r#where: Box::new(back.clone()),
                    }),
                },
            ]),
        );
        assert_eq!(sql.matches("'event-carried_out_by'").count(), 1, "{sql}");
        // Two CTEs: the repeated hop, and (inside it) the Survey universe that its
        // `surveyor` and `lead` branches both read.
        assert_eq!(sql.matches(" AS MATERIALIZED (").count(), 2, "{sql}");
        // Typed, so a Not sibling is a relative complement: no universe scan
        // beyond the hops' own `All([])` sources.
        let sql = onto_lower(
            "person",
            &Expr::All(vec![
                Expr::HasLink {
                    path: by_p(P107I),
                    target: None,
                },
                Expr::Not(Box::new(Expr::Resource {
                    ids: vec!["p1".into()],
                })),
            ]),
        );
        assert!(sql.contains("\nEXCEPT\n("), "{sql}");
        assert_eq!(
            sql.matches("FROM tiles").count(),
            1,
            "only the Resource leaf: {sql}"
        );
    }

    #[test]
    fn ontology_errors_say_what_would_match() {
        fn has(path: impl Into<FieldRef>) -> Expr {
            Expr::HasLink {
                path: path.into(),
                target: None,
            }
        }
        let x = OntologyExpansion::default();
        let err = |scope: &str, e: &Expr| onto_lower_with(scope, e, &x).unwrap_err().0;
        assert_eq!(
            err("survey", &has(by_p(P107I))),
            format!(
                "no link field of model 'survey' (survey) carries property '{P107I}'; its link \
                 fields carry: surveyor: {P14}, assistant: {ASSISTED}, lead: {P14}; as an \
                 inverse it is reachable by: (nothing)"
            )
        );
        assert_eq!(
            err("org", &has(by_p(P14))),
            format!(
                "no link field of model 'org' (org) carries property '{P14}'; its link fields \
                 carry: (it has no link fields); as an inverse it is reachable by: (nothing)"
            )
        );
        assert_eq!(
            err(
                "survey",
                &Expr::OnLink {
                    path: "surveyor".into(),
                    model: by_c(E39),
                    r#where: any_person(),
                }
            ),
            format!(
                "no supplied model has class '{E39}'; the supplied models are: \
                 'event' (event): {E5} | {E7}; 'survey' (survey): {E7}; \
                 'person' (person): {E21}; 'org' (org): {E74}"
            )
        );
        // A property that exists, but on no field able to reach the class.
        let e = err(
            "survey",
            &Expr::OnLink {
                path: by_p(ASSISTED),
                model: by_c(E74),
                r#where: any_person(),
            },
        );
        assert!(
            e.contains("declares a target among the matching models (org)"),
            "{e}"
        );
        assert!(e.contains("'assistant' -> [person]"), "{e}");
        // Reverse, one named source model: the plain "no such property" error.
        assert!(err(
            "person",
            &Expr::OnBacklink {
                path: by_p(P107I),
                model: "survey".into(),
                r#where: Box::new(Expr::All(vec![])),
            }
        )
        .starts_with("no link field of model 'survey' (survey) carries property"));
        // The unknown-alias error is unchanged.
        assert_eq!(err("survey", &has("nope")), "unknown path alias 'nope'");
        // A class query over no matching model.
        assert!(onto_query("event", by_c(E39), None, &x, &HashSet::new())
            .unwrap_err()
            .0
            .starts_with(&format!("no supplied model has class '{E39}'")));
        // Not inside on_tile.
        let e = err("survey", &Expr::OnTile(vec![has(by_p(P14))]));
        assert!(e.contains("cannot be an on_tile child"), "{e}");
    }

    #[test]
    fn a_tier_cut_refuses_a_property_that_reaches_the_cut_field() {
        // Fail closed: P14 on survey stands for `surveyor` AND `lead`; with `lead`'s
        // nodegroup excluded from the tier the property-addressed query is refused,
        // exactly as naming `lead` would be.
        let cut: HashSet<String> = ["survey-lead-ng".to_string()].into();
        let x = OntologyExpansion::default();
        fn has(path: impl Into<FieldRef>) -> Expr {
            Expr::HasLink {
                path: path.into(),
                target: None,
            }
        }
        let by_alias = onto_query("survey", "survey", Some(has("lead")), &x, &cut).unwrap_err();
        let by_prop = onto_query("survey", "survey", Some(has(by_p(P14))), &x, &cut).unwrap_err();
        assert!(
            by_alias.0.starts_with("denied: 'lead' is out of scope"),
            "{by_alias}"
        );
        assert!(by_prop.0.starts_with("denied: "), "{by_prop}");
        assert!(by_prop.0.contains("survey-lead-ng"), "{by_prop}");
        // A property whose fields are all in scope still compiles.
        assert!(onto_query("survey", "survey", Some(has(by_p(ASSISTED))), &x, &cut).is_ok());
        // …and through a class-addressed query the check runs per model.
        assert!(onto_query("event", by_c(E7), Some(has(by_p(P14))), &x, &cut).is_err());
    }

    #[test]
    fn a_matched_field_without_a_usable_alias_is_still_reached() {
        // Two link nodes share the alias `dup` (so the alias cannot name the second)
        // and one has none: the expansion addresses them by node id.
        let root =
            json!({"nodeid": "m-root", "name": "m", "datatype": "semantic", "graph_id": "m"});
        let link = |id: &str, alias: Option<&str>| {
            json!({"nodeid": id, "name": id, "alias": alias,
                "datatype": "resource-instance-list", "nodegroup_id": format!("{id}-ng"),
                "graph_id": "m", "is_collector": true, "parentproperty": P14})
        };
        let mut g: StaticGraph = serde_json::from_value(json!({
            "graphid": "m", "name": "m", "root": root.clone(),
            "nodes": [root, link("n1", Some("dup")), link("n2", Some("dup")), link("n3", None)],
            "nodegroups": [
                {"nodegroupid": "n1-ng", "cardinality": "n", "parentnodegroup_id": null},
                {"nodegroupid": "n2-ng", "cardinality": "n", "parentnodegroup_id": null},
                {"nodegroupid": "n3-ng", "cardinality": "n", "parentnodegroup_id": null}],
            "edges": [
                {"domainnode_id": "m-root", "rangenode_id": "n1", "graph_id": "m"},
                {"domainnode_id": "m-root", "rangenode_id": "n2", "graph_id": "m"},
                {"domainnode_id": "m-root", "rangenode_id": "n3", "graph_id": "m"}],
        }))
        .unwrap();
        g.build_indices();
        let sql = compile_expr(
            &Expr::HasLink {
                path: by_p(P14),
                target: None,
            },
            &g,
            &[&g],
            &ros_madair_handlers::default_registry(),
            false,
            true,
            false,
            false,
            false,
            false,
        )
        .unwrap();
        for node in ["n1", "n2", "n3"] {
            assert_eq!(
                sql.matches(&format!("src_node = '{node}'")).count(),
                1,
                "{sql}"
            );
        }
    }

    #[test]
    fn the_edge_and_config_annotations_also_define_a_links_property() {
        // No `parentproperty`: the property is on the schema edge for `a`, and in
        // `config.graphs[].ontologyProperty` for `b`.
        let root =
            json!({"nodeid": "m-root", "name": "m", "datatype": "semantic", "graph_id": "m"});
        let mut g: StaticGraph = serde_json::from_value(json!({
            "graphid": "m", "name": "m", "root": root.clone(),
            "nodes": [root,
                {"nodeid": "na", "name": "a", "alias": "a", "datatype": "resource-instance",
                 "nodegroup_id": "na-ng", "graph_id": "m", "is_collector": true},
                {"nodeid": "nb", "name": "b", "alias": "b", "datatype": "resource-instance",
                 "nodegroup_id": "nb-ng", "graph_id": "m", "is_collector": true,
                 "config": {"graphs": [{"graphid": "m", "ontologyProperty": ASSISTED,
                                        "inverseOntologyProperty": P107I}]}}],
            "nodegroups": [
                {"nodegroupid": "na-ng", "cardinality": "1", "parentnodegroup_id": null},
                {"nodegroupid": "nb-ng", "cardinality": "1", "parentnodegroup_id": null}],
            "edges": [
                {"domainnode_id": "m-root", "rangenode_id": "na", "graph_id": "m",
                 "ontologyproperty": P14},
                {"domainnode_id": "m-root", "rangenode_id": "nb", "graph_id": "m"}],
        }))
        .unwrap();
        g.build_indices();
        let registry = ros_madair_handlers::default_registry();
        let lower = |path: FieldRef| {
            compile_expr(
                &Expr::HasLink { path, target: None },
                &g,
                &[&g],
                &registry,
                false,
                true,
                false,
                false,
                false,
                false,
            )
        };
        assert_eq!(lower(by_p(P14)).unwrap(), lower("a".into()).unwrap());
        assert_eq!(lower(by_p(ASSISTED)).unwrap(), lower("b".into()).unwrap());
        // `b` declares P107I as its INVERSE toward model `m` (a self-link), so on `m`
        // "has a P107I link" is "is the target of some resource's `b` link".
        assert_eq!(
            lower(by_p(P107I)).unwrap(),
            compile_expr(
                &Expr::OnBacklink {
                    path: "b".into(),
                    model: "m".into(),
                    r#where: Box::new(Expr::All(vec![])),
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
            )
            .unwrap()
        );
    }

    // ---- inverse properties -------------------------------------------------

    const P14I: &str = "http://www.cidoc-crm.org/cidoc-crm/P14i_performed";
    const P107: &str = "http://www.cidoc-crm.org/cidoc-crm/P107_has_current_or_former_member";

    /// The caller's inverse map: P14 ↔ P14i, P107i ↔ P107 (each written one way).
    fn inverses() -> OntologyExpansion {
        let mut x = OntologyExpansion::default();
        x.inverse_properties.insert(P14.into(), P14I.into());
        x.inverse_properties.insert(P107.into(), P107I.into());
        x
    }
    fn back(path: impl Into<FieldRef>, model: impl Into<ModelRef>, w: Expr) -> Expr {
        Expr::OnBacklink {
            path: path.into(),
            model: model.into(),
            r#where: Box::new(w),
        }
    }
    fn fwd(path: impl Into<FieldRef>, model: impl Into<ModelRef>, w: Expr) -> Expr {
        Expr::OnLink {
            path: path.into(),
            model: model.into(),
            r#where: Box::new(w),
        }
    }

    #[test]
    fn an_inverse_property_is_the_opposite_direction_hop() {
        let x = inverses();
        let low = |scope: &str, e: &Expr| onto_lower_with(scope, e, &x).unwrap();
        let all = || Expr::All(vec![]);
        let w = || Expr::HasLink {
            path: "member_of".into(),
            target: None,
        };

        // HasLink, no target: "performed something" = is the P14 target of any
        // resource, through every field carrying P14 that can reach a Person.
        assert_eq!(
            low(
                "person",
                &Expr::HasLink {
                    path: by_p(P14I),
                    target: None
                }
            ),
            low(
                "person",
                &Expr::Any(vec![
                    back("carried_out_by", "event", all()),
                    back("surveyor", "survey", all()),
                    back("lead", "survey", all()),
                ])
            )
        );
        // HasLink with a target X: "this —P14i→ X" is "X —P14→ this".
        let x_is = |id: &str| Expr::Resource {
            ids: vec![id.into()],
        };
        assert_eq!(
            low(
                "person",
                &Expr::HasLink {
                    path: by_p(P14I),
                    target: Some("s1".into())
                }
            ),
            low(
                "person",
                &Expr::Any(vec![
                    back("carried_out_by", "event", x_is("s1")),
                    back("surveyor", "survey", x_is("s1")),
                    back("lead", "survey", x_is("s1")),
                ])
            )
        );
        // Toward Organisation, `lead` (declares person only) is not an inverse match.
        assert_eq!(
            low(
                "org",
                &Expr::HasLink {
                    path: by_p(P14I),
                    target: None
                }
            ),
            low(
                "org",
                &Expr::Any(vec![
                    back("carried_out_by", "event", all()),
                    back("surveyor", "survey", all()),
                ])
            )
        );
        // One match: byte-identical to the hand-written reverse hop. (The map entry
        // is written P107 → P107i; it is read in both directions.)
        assert_eq!(
            low(
                "org",
                &Expr::HasLink {
                    path: by_p(P107),
                    target: None
                }
            ),
            low("org", &back("member_of", "person", all()))
        );

        // OnLink: "performed a Survey matching W" — only fields of the named model.
        // (`where` is about the far-side model either way: a Survey predicate.)
        let assisted = || Expr::HasLink {
            path: "assistant".into(),
            target: None,
        };
        assert_eq!(
            low("person", &fwd(by_p(P14I), "survey", assisted())),
            low(
                "person",
                &Expr::Any(vec![
                    back("surveyor", "survey", assisted()),
                    back("lead", "survey", assisted())
                ])
            )
        );
        // …or of every model of a class.
        assert_eq!(
            low("person", &fwd(by_p(P14I), by_c(E7), all())),
            low(
                "person",
                &Expr::Any(vec![
                    back("carried_out_by", "event", all()),
                    back("surveyor", "survey", all()),
                    back("lead", "survey", all()),
                ])
            )
        );

        // OnBacklink: "is what a Person matching W performed" = has a P14 link TO
        // such a Person — a FORWARD hop over this model's own fields.
        assert_eq!(
            low("event", &back(by_p(P14I), "person", w())),
            low("event", &fwd("carried_out_by", "person", w()))
        );
        assert_eq!(
            low("survey", &back(by_p(P14I), by_c(E21), w())),
            low(
                "survey",
                &Expr::Any(vec![
                    fwd("surveyor", "person", w()),
                    fwd("lead", "person", w())
                ])
            )
        );
        // Without the map none of this resolves — nothing is guessed from the name.
        let exact = OntologyExpansion::default();
        let e = onto_lower_with(
            "person",
            &Expr::HasLink {
                path: by_p(P14I),
                target: None,
            },
            &exact,
        )
        .unwrap_err()
        .0;
        assert!(
            e.ends_with("as an inverse it is reachable by: (nothing)"),
            "{e}"
        );
    }

    #[test]
    fn forward_and_inverse_matches_union_and_errors_list_inverses() {
        // A contrived map that makes member_of's own property (P107i) ALSO the
        // inverse of P14: on Person, P107i is then the forward field and every
        // P14 field pointing at a Person.
        let mut x = OntologyExpansion::default();
        x.inverse_properties.insert(P14.into(), P107I.into());
        fn has(path: impl Into<FieldRef>) -> Expr {
            Expr::HasLink {
                path: path.into(),
                target: None,
            }
        }
        let all = || Expr::All(vec![]);
        assert_eq!(
            onto_lower_with("person", &has(by_p(P107I)), &x).unwrap(),
            onto_lower(
                "person",
                &Expr::Any(vec![
                    has("member_of"),
                    back("carried_out_by", "event", all()),
                    back("surveyor", "survey", all()),
                    back("lead", "survey", all()),
                ])
            )
        );
        // The error lists the inverse-reachable properties with their source field.
        let e = onto_lower_with("person", &has(by_p(ASSISTED)), &inverses())
            .unwrap_err()
            .0;
        assert_eq!(
            e,
            format!(
                "no link field of model 'person' (person) carries property '{ASSISTED}'; its \
                 link fields carry: member_of: {P107I}; as an inverse it is reachable by: \
                 {P14I} (via 'event'.carried_out_by), {P14I} (via 'survey'.surveyor), \
                 {P14I} (via 'survey'.lead)"
            )
        );
        // The inverse-expanded hop is typed and shares like any other.
        let performed = Expr::HasLink {
            path: by_p(P14I),
            target: None,
        };
        let sql = onto_lower_with(
            "person",
            &Expr::All(vec![
                performed.clone(),
                Expr::Not(Box::new(Expr::Resource {
                    ids: vec!["p1".into()],
                })),
            ]),
            &inverses(),
        )
        .unwrap();
        assert!(sql.contains("\nEXCEPT\n("), "relative complement: {sql}");
        let twice = onto_lower_with(
            "person",
            &Expr::Any(vec![
                performed.clone(),
                fwd("member_of", "org", back("member_of", "person", performed)),
            ]),
            &inverses(),
        )
        .unwrap();
        assert_eq!(
            twice.matches("'event-carried_out_by'").count(),
            1,
            "{twice}"
        );
    }

    #[test]
    fn a_tier_cut_refuses_a_property_that_reaches_the_cut_field_inversely() {
        let x = inverses();
        let cut: HashSet<String> = ["event-carried_out_by-ng".to_string()].into();
        // On Person, P14i stands (inversely) for Event's `carried_out_by`, which the
        // tier cut: refused, though the field is another model's.
        let performed = Expr::HasLink {
            path: by_p(P14I),
            target: None,
        };
        let e = onto_query("person", "person", Some(performed.clone()), &x, &cut).unwrap_err();
        assert!(e.0.starts_with("denied: "), "{e}");
        assert!(e.0.contains("event-carried_out_by-ng"), "{e}");
        let hop = fwd(by_p(P14I), "survey", Expr::All(vec![]));
        assert!(onto_query("person", "person", Some(hop), &x, &cut).is_err());
        // On Event, the reverse-hop form resolves (inversely) to Event's own cut field.
        let e = onto_query(
            "event",
            "event",
            Some(back(by_p(P14I), "person", Expr::All(vec![]))),
            &x,
            &cut,
        )
        .unwrap_err();
        assert!(e.0.starts_with("denied: "), "{e}");
        // A cut elsewhere does not refuse it; no cut compiles.
        let other: HashSet<String> = ["person-member_of-ng".to_string()].into();
        assert!(onto_query("person", "person", Some(performed.clone()), &x, &other).is_ok());
        assert!(onto_query("person", "person", Some(performed), &x, &HashSet::new()).is_ok());
    }

    #[test]
    fn a_query_without_repeats_has_no_cte() {
        // A plain chain is the nested semijoin it always was.
        let sql = lower(&chain(3));
        assert!(!sql.contains("WITH"), "{sql}");
        assert_eq!(edge_reads(&sql), 3);
        assert_eq!(
            sql,
            "SELECT DISTINCT src_resource AS resource_id FROM edges \
             WHERE src_node = 'n-link' AND src_nodegroup = 'ng-link' AND target_resource IN (\
             SELECT DISTINCT src_resource AS resource_id FROM edges \
             WHERE src_node = 'n-link' AND src_nodegroup = 'ng-link' AND target_resource IN (\
             SELECT DISTINCT src_resource AS resource_id FROM edges \
             WHERE src_node = 'n-link' AND target_resource = 'seed'))"
        );
    }

    #[test]
    fn unrolled_chains_share_their_prefixes() {
        // G2: Any(chain_1..chain_d) evaluates d edge semijoins, not 1 + 2 + … + d.
        for d in [2usize, 4, 8, 10] {
            let sql = lower(&unrolled(d));
            assert_eq!(edge_reads(&sql), d, "depth {d}:\n{sql}");
            // chain_1 … chain_{d-1} are each read twice (by the union and by the
            // next chain); chain_d once, so it stays inline.
            assert_eq!(sql.matches(" AS MATERIALIZED (").count(), d - 1, "{sql}");
        }
        assert_eq!(
            lower(&unrolled(2)),
            "WITH _rm1 AS MATERIALIZED (SELECT DISTINCT src_resource AS resource_id FROM edges \
             WHERE src_node = 'n-link' AND target_resource = 'seed')\n\
             (SELECT resource_id FROM _rm1)\nUNION\n\
             (SELECT DISTINCT src_resource AS resource_id FROM edges \
             WHERE src_node = 'n-link' AND src_nodegroup = 'ng-link' AND target_resource IN (\
             SELECT resource_id FROM _rm1))"
        );
    }

    #[test]
    fn only_plans_read_twice_become_ctes() {
        // X = hop(hop(seed)) appears twice; its inner hop(seed) and the leaf are
        // read only through X, so X alone is shared and they stay inline in it.
        let x = chain(3);
        let sql = lower(&Expr::All(vec![
            x.clone(),
            Expr::Not(Box::new(Expr::All(vec![x, links_to("other")]))),
        ]));
        assert_eq!(sql.matches(" AS MATERIALIZED (").count(), 1, "{sql}");
        assert_eq!(edge_reads(&sql), 4, "{sql}");
    }

    #[test]
    fn the_model_universe_is_shared_between_negations() {
        let sql = lower(&Expr::Any(vec![
            Expr::Not(Box::new(links_to("a"))),
            Expr::Not(Box::new(links_to("b"))),
        ]));
        assert_eq!(sql.matches("FROM tiles").count(), 1, "{sql}");
        assert_eq!(
            sql.matches("SELECT resource_id FROM _rm1 EXCEPT (").count(),
            2,
            "{sql}"
        );
    }

    /// `descendant_or_self_of` is a semijoin on the ids of the value's subtree,
    /// read by joining the catalogue to the value's rows. The exact text is
    /// pinned: a scalar subquery here ("the" interval of the value) fails on a
    /// concept that two collections share, which has two rows.
    #[test]
    fn descendant_or_self_joins_the_values_catalogue_rows() {
        let mut g: StaticGraph = serde_json::from_value(json!({
            "graphid": "g", "name": "G",
            "root": {"nodeid": "root", "name": "G", "datatype": "semantic", "graph_id": "g"},
            "nodes": [
                {"nodeid": "root", "name": "G", "datatype": "semantic", "graph_id": "g"},
                {"nodeid": "n-topic", "name": "Topic", "alias": "topic",
                 "datatype": "reference", "nodegroup_id": "ng-topic",
                 "graph_id": "g", "is_collector": true},
            ],
            "nodegroups": [
                {"nodegroupid": "ng-topic", "cardinality": "n", "parentnodegroup_id": null},
            ],
            "edges": [{"domainnode_id": "root", "rangenode_id": "n-topic", "graph_id": "g"}],
        }))
        .unwrap();
        g.build_indices();
        let registry = ros_madair_handlers::default_registry();
        let leaf = Expr::Concept {
            path: "topic".into(),
            op: ConceptOp::DescendantOrSelfOf,
            value: "it's".into(),
        };
        let lower = |e: &Expr| {
            compile_expr(
                e,
                &g,
                &[&g],
                &registry,
                true,
                false,
                true,
                false,
                false,
                false,
            )
            .expect("compiles")
        };
        const SUBTREE: &str = "SELECT c.concept_id FROM concepts x \
                               JOIN concepts c ON c.dfs_enter BETWEEN x.dfs_enter AND x.dfs_leave \
                               WHERE x.concept_id = 'it''s'";
        assert_eq!(subtree_ids_sql("it's"), SUBTREE);
        assert_eq!(
            lower(&leaf),
            format!(
                "SELECT DISTINCT ci.resource_id FROM concept_index ci \
                 WHERE ci.node_id = 'n-topic' AND ci.concept_id IN ({SUBTREE})"
            )
        );
        // Inside `on_tile` the same set, correlated on the tile.
        let on_tile = lower(&Expr::OnTile(vec![leaf.clone(), leaf]));
        assert_eq!(
            on_tile
                .matches(&format!(
                    "EXISTS (SELECT 1 FROM concept_index ci \
                     WHERE ci.tile_id = t.tileid AND ci.node_id = 'n-topic' \
                     AND ci.concept_id IN ({SUBTREE}))"
                ))
                .count(),
            2,
            "{on_tile}"
        );
        // One statement, no window, and no scalar read of the catalogue.
        for sql in [
            lower(&Expr::OnTile(vec![Expr::Concept {
                path: "topic".into(),
                op: ConceptOp::DescendantOrSelfOf,
                value: "x".into(),
            }])),
            on_tile,
        ] {
            assert!(!sql.contains("OVER ("), "{sql}");
            assert!(
                !sql.contains("(SELECT dfs_enter") && !sql.contains("(SELECT dfs_leave"),
                "{sql}"
            );
        }
    }
}
