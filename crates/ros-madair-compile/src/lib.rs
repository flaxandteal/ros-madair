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
use ros_madair_query::{ConceptOp, Expr, Query};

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
    match &query.r#where {
        Some(expr) => {
            if !excluded_nodegroups.is_empty() {
                check_tier(expr, graph, excluded_nodegroups)?;
            }
            compile_expr(
                expr,
                graph,
                graphs,
                registry,
                has_catalog,
                has_edges,
                has_concept_index,
                has_ordered,
                has_grid,
                spatial,
            )
        }
        None => Ok(model_resources_sql(graph)),
    }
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
) -> Result<(), CompileError> {
    let refuse = |path: &str, ng: &str| {
        CompileError(format!(
            "denied: '{path}' is out of scope for this tier \
             (nodegroup '{ng}' was excluded at emit)"
        ))
    };
    let check_path = |path: &str| -> Result<(), CompileError> {
        if let Ok((_, ng)) = resolve(graph, path) {
            if excluded.contains(&ng) {
                return Err(refuse(path, &ng));
            }
        }
        Ok(())
    };
    match expr {
        Expr::All(children) | Expr::Any(children) | Expr::OnTile(children) => {
            for c in children {
                check_tier(c, graph, excluded)?;
            }
        }
        Expr::Not(inner) => check_tier(inner, graph, excluded)?,
        Expr::Concept { path, .. }
        | Expr::HasLink { path, .. }
        | Expr::Range { path, .. }
        | Expr::Bbox { path, .. }
        | Expr::GridBox { path, .. }
        | Expr::OnLink { path, .. } => check_path(path)?,
        // Reverse/untyped backlinks name a target resource, not a field path in this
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
    let mut lowering = Lowering {
        graphs,
        registry,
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
                    // Descendant-or-self: the node's concept must fall in the queried
                    // concept's DFS interval — range-join the DFS-ordered `concepts` catalog
                    // over the melted store (works for `concept` AND `reference` — shared
                    // class). concept_index = the melt; concepts = the interval catalog.
                    ConceptOp::DescendantOrSelfOf => {
                        if !self.has_catalog {
                            return Err(CompileError(format!(
                                "descendant-or-self on '{path}' needs the concept \
                                 catalog — open with `open_with_catalog`"
                            )));
                        }
                        Ok(Frag::sql(format!(
                            "SELECT DISTINCT ci.resource_id FROM concept_index ci \
                             JOIN concepts c ON c.concept_id = ci.concept_id \
                             WHERE ci.node_id = '{}' \
                               AND c.dfs_enter BETWEEN \
                                 (SELECT dfs_enter FROM concepts WHERE concept_id = '{}') AND \
                                 (SELECT dfs_leave FROM concepts WHERE concept_id = '{}')",
                            sql_lit(&node.nodeid),
                            sql_lit(value),
                            sql_lit(value)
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
                // Node-scoped range over the (node_id, q_ordered)-sorted ordered store, so
                // the predicate zone-map-prunes instead of scanning the geo-clustered tile row.
                Ok(Frag::sql(format!(
                    "SELECT DISTINCT resource_id FROM ordered_index \
                     WHERE node_id = '{}' AND q_ordered BETWEEN {lo} AND {hi}",
                    sql_lit(&node.nodeid)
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
            Expr::HasLink { path, target } => {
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
                        // This tile's node-scoped concept falls in the DFS interval.
                        Ok(Frag::sql(format!(
                            "EXISTS (SELECT 1 FROM concept_index ci \
                               JOIN concepts c ON c.concept_id = ci.concept_id \
                             WHERE ci.tile_id = t.tileid AND ci.node_id = '{n}' \
                               AND c.dfs_enter BETWEEN \
                                 (SELECT dfs_enter FROM concepts WHERE concept_id = '{v}') AND \
                                 (SELECT dfs_leave FROM concepts WHERE concept_id = '{v}'))",
                            n = sql_lit(&node.nodeid),
                            v = sql_lit(value)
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
                    "t.tileid IN (SELECT tile_id FROM ordered_index \
                     WHERE node_id = '{}' AND q_ordered BETWEEN {lo} AND {hi})",
                    sql_lit(&node.nodeid)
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
        Expr::Concept { path, .. }
        | Expr::Range { path, .. }
        | Expr::Bbox { path, .. }
        | Expr::HasLink { path, .. }
        | Expr::OnLink { path, .. } => {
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
        | Expr::HasLink { .. }
        | Expr::Range { .. }
        | Expr::Bbox { .. }
        | Expr::GridBox { .. }
        | Expr::OnLink { .. }
        | Expr::OnTile(_)
        | Expr::OnBacklink { .. }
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
        | Expr::Range { .. }
        | Expr::HasLink { .. }
        | Expr::Backlink { .. }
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
}
