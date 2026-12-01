// SPDX-License-Identifier: AGPL-3.0-or-later
//! Faceted counts on a [`DuckReader`]: run the ONE statement
//! [`ros_madair_compile::compile_facets`] generates (the matching set as a
//! materialized CTE, read once by every facet) and decode it with the shared
//! [`FacetPlan::assemble`](ros_madair_compile::FacetPlan::assemble). The SQL and
//! the decoding live in the compile crate so the browser runs the same thing.
//!
//! The statement reads the reader's composed views, so on a layered reader
//! ([`DuckReader::open_layers`]) a facet sees exactly what a filter sees.

use alizarin_core::extension_type_registry::ExtensionTypeRegistry;
use alizarin_core::graph::StaticGraph;
use ros_madair_compile::{compile_facets, sql_lit, Capabilities, FacetRow};
use ros_madair_query::{FacetResults, FacetSpec, OntologyExpansion, Query};

use crate::{DuckError, DuckReader};

impl DuckReader {
    /// How the resources matching `query` break down by each of `specs`: the
    /// matching-set `total` and one [`FacetResult`](ros_madair_query::FacetResult)
    /// per spec, in order. See [`FacetSpec`] for the kinds and the counting rules
    /// (distinct resources per bucket; `missing`; a multi-valued resource counts
    /// in each of its buckets).
    ///
    /// The matching set is computed once for all the specs. A facet over a field
    /// the tier excluded, a field that is not indexed for the kind, or a store
    /// this head does not carry is an error, never empty counts.
    pub fn facet_counts(
        &self,
        query: &Query,
        graph: &StaticGraph,
        registry: &ExtensionTypeRegistry,
        specs: &[FacetSpec],
    ) -> Result<FacetResults, DuckError> {
        self.facet_counts_linked(query, graph, &[], registry, specs)
    }

    /// [`facet_counts`](Self::facet_counts) with additional linked models for
    /// cross-model hops (see [`resolve_ids_linked`](Self::resolve_ids_linked)).
    pub fn facet_counts_linked(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        specs: &[FacetSpec],
    ) -> Result<FacetResults, DuckError> {
        self.facet_counts_linked_expanding(
            query,
            graph,
            linked,
            registry,
            &OntologyExpansion::default(),
            specs,
        )
    }

    /// [`facet_counts_linked`](Self::facet_counts_linked) with caller-supplied
    /// sub-property / sub-class lists, for a class-addressed query or a
    /// property-addressed facet field (see
    /// [`resolve_ids_linked_expanding`](Self::resolve_ids_linked_expanding)).
    pub fn facet_counts_linked_expanding(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
        specs: &[FacetSpec],
    ) -> Result<FacetResults, DuckError> {
        self.facet_counts_planned(
            query,
            graph,
            linked,
            registry,
            expansion,
            specs,
            Base::Tiles,
        )
    }

    /// [`facet_counts_linked_expanding`](Self::facet_counts_linked_expanding),
    /// taking "every resource of the model" from the ENTRY TABLE
    /// (`resources_*.parquet`, one row per resource) when the query has no
    /// `where`, instead of from the tiles. It reads far less — over HTTP, one
    /// small column instead of two columns of every tile row group — and gives
    /// the same answer **when every entry row is a resource with tiles**.
    ///
    /// It does not when the entry table lists a resource that has no tile: an
    /// offline slice's reference-grade resources, a resource emitted with no
    /// tiles, a resource whose every tile a tier's field cut removed. Such a
    /// resource is then counted in `total` and in every `missing`, although
    /// [`count_records`](Self::count_records) and
    /// [`resolve_ids`](Self::resolve_ids) do not return it. The caller decides;
    /// the reader cannot tell without reading the tiles. A query with a `where`,
    /// a reader with a tier field cut and a reader with no entry table are
    /// answered exactly as by `facet_counts_linked_expanding`.
    pub fn facet_counts_from_entry_table(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
        specs: &[FacetSpec],
    ) -> Result<FacetResults, DuckError> {
        self.facet_counts_planned(
            query,
            graph,
            linked,
            registry,
            expansion,
            specs,
            Base::Entry,
        )
    }

    /// The statement as it was before a query with no `where` was special-cased:
    /// the base set from the query lowering, and every facet store semijoined to
    /// it. Kept so tests and `facet_bench` can check the shorter plans against it.
    #[doc(hidden)]
    pub fn facet_counts_reference_plan(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
        specs: &[FacetSpec],
    ) -> Result<FacetResults, DuckError> {
        self.facet_counts_planned(
            query,
            graph,
            linked,
            registry,
            expansion,
            specs,
            Base::Reference,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn facet_counts_planned(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
        specs: &[FacetSpec],
        base: Base,
    ) -> Result<FacetResults, DuckError> {
        let mut graphs: Vec<&StaticGraph> = Vec::with_capacity(1 + linked.len());
        graphs.push(graph);
        graphs.extend_from_slice(linked);
        // A model a layer's tier excludes is refused first (`denied`), then a
        // `text` condition needs the text index, and its fields indexed.
        self.deny_excluded_models(query, graph, &graphs, expansion)?;
        self.require_text_for(query, graph, &graphs, expansion)?;
        let caps = Capabilities {
            has_catalog: self.has_catalog,
            has_edges: self.has_edges,
            has_concept_index: self.has_concept_index,
            has_ordered: self.has_ordered,
            has_grid: self.has_grid,
            has_resources: self.has_resources,
            spatial: self.spatial,
            entry_universe: base == Base::Entry,
        };
        let plan = if base == Base::Reference {
            let select = ros_madair_compile::compile_query_expanding(
                query,
                graph,
                &graphs,
                registry,
                caps.has_catalog,
                caps.has_edges,
                caps.has_concept_index,
                caps.has_ordered,
                caps.has_grid,
                caps.spatial,
                &self.excluded_nodegroups,
                expansion,
            )?;
            ros_madair_compile::compile_facets_over(
                &select,
                &query.model,
                graph,
                &graphs,
                registry,
                &caps,
                &self.excluded_nodegroups,
                expansion,
                specs,
            )?
        } else {
            compile_facets(
                query,
                graph,
                &graphs,
                registry,
                &caps,
                &self.excluded_nodegroups,
                expansion,
                specs,
            )?
        };
        // An `under` concept the catalog does not list would silently select no
        // bucket; say so instead. (The compiler has already required the catalog.)
        for spec in specs {
            if let FacetSpec::Concept {
                under: Some(concept),
                ..
            } = spec
            {
                let known: bool = self.conn.query_row(
                    &format!(
                        "SELECT count(*) > 0 FROM concepts WHERE concept_id = '{}'",
                        sql_lit(concept)
                    ),
                    [],
                    |r| r.get(0),
                )?;
                if !known {
                    return Err(DuckError::Compile(format!(
                        "concept facet: 'under' concept '{concept}' is not in the concept catalog"
                    )));
                }
            }
        }
        let mut stmt = self.conn.prepare(&plan.sql)?;
        let rows = stmt.query_map([], |r| {
            Ok(FacetRow {
                facet: r.get::<_, i64>(0)?,
                row_kind: r.get(1)?,
                key: r.get(2)?,
                label: r.get(3)?,
                n: r.get(4)?,
            })
        })?;
        let rows: Vec<FacetRow> = rows.collect::<Result<_, _>>()?;
        Ok(plan.assemble(rows)?)
    }
}

/// Where a facet statement's base set comes from (see `facet_counts_planned`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Base {
    /// The query lowering's set; the semijoin dropped when there is no `where`.
    Tiles,
    /// As `Tiles`, with the entry table as the set when there is no `where`.
    Entry,
    /// The query lowering's set, always semijoined.
    Reference,
}
