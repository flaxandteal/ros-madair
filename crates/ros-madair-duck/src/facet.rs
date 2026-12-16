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
use ros_madair_compile::{compile_facets, sql_lit, Capabilities, EntryLayer, FacetRow};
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
        self.facet_counts_planned(query, graph, linked, registry, expansion, specs, Base::Auto)
    }

    /// [`facet_counts_linked_expanding`](Self::facet_counts_linked_expanding)
    /// with each concept bucket labelled in the caller's `languages`, best
    /// first: the concept's preferred label in the first of them it has one in
    /// (then English, then its lowest language tag), read from the
    /// `concept_labels` view. Counts, keys and order are the same; only labels
    /// differ. On a reader with no labels view
    /// ([`has_concept_labels`](Self::has_concept_labels) false), or with no
    /// languages, the labels are the catalogue's, as the other forms give.
    #[allow(clippy::too_many_arguments)]
    pub fn facet_counts_in_languages(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
        specs: &[FacetSpec],
        languages: &[&str],
    ) -> Result<FacetResults, DuckError> {
        let languages: &[&str] = if self.has_concept_labels {
            languages
        } else {
            &[]
        };
        self.facet_counts_run(
            query,
            graph,
            linked,
            registry,
            expansion,
            specs,
            Base::Auto,
            languages,
        )
    }

    /// Whether this reader's entry table (`resources`) lists exactly the
    /// resources its tiles do, so that a facet request with no `where` takes its
    /// base set from it: `Ok(())`, or why not. This is what
    /// [`facet_counts`](Self::facet_counts) and its `_linked` / `_expanding`
    /// forms decide by; nothing needs to call it.
    ///
    /// The rule is [`ros_madair_compile::entry_universe`]: every layer of the
    /// stack is a full head — it has a judged manifest, is not a layer of an
    /// offline slice, has no `tier` — and its entry table has as many rows as its
    /// manifest counts resources with tiles (so no entry row is tile-less or
    /// repeated). The row counts are read from the Parquet footers on the first
    /// call and kept. A glob-opened reader ([`open`](Self::open) and friends)
    /// read no manifest, so the answer there is always "no". A layer with no
    /// manifest that holds none of the stores a facet reads (a labels-only
    /// overlay) is not counted against the stack.
    pub fn entry_table_is_universe(&self) -> Result<(), String> {
        self.entry_universe
            .verdict
            .get_or_init(|| {
                if !self.has_resources {
                    return Err("no entry table (resources_*.parquet) is registered".into());
                }
                let layers: Vec<EntryLayer> = self
                    .entry_universe
                    .layers
                    .iter()
                    .filter(|l| l.counts())
                    .map(|l| l.counted(&self.conn))
                    .collect();
                ros_madair_compile::entry_universe(&layers)
            })
            .clone()
    }

    /// [`facet_counts_linked_expanding`](Self::facet_counts_linked_expanding)
    /// with the base set of a query with no `where` ALWAYS taken from the tiles,
    /// whatever [`entry_table_is_universe`](Self::entry_table_is_universe) says.
    /// (Whether the facet stores are then read without the semijoin to it is
    /// still the reader's call: not over an offline slice, nor on a reader that
    /// read no manifest.)
    /// The answer is the same where the default would have used the entry table;
    /// it only reads more. For measuring, and for a caller that wants the plan
    /// fixed.
    pub fn facet_counts_from_tiles(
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
    /// `where`, instead of from the tiles — WITHOUT asking
    /// [`entry_table_is_universe`](Self::entry_table_is_universe). The default
    /// already does this wherever that holds; this is the override for a caller
    /// who knows it holds where the reader cannot tell (a glob-opened head), or
    /// who wants the entry table's count. It also keeps the store shortcut
    /// (`Capabilities::reference_grade` off), for the same reason.
    ///
    /// It reads far less — over HTTP, one
    /// small column instead of two columns of every tile row group — and gives
    /// the same answer **when every entry row is a resource with tiles**.
    ///
    /// It does not when the entry table lists a resource that has no tile: an
    /// offline slice's reference-grade resources, a resource emitted with no
    /// tiles, a resource whose every tile a tier's field cut removed. Such a
    /// resource is then counted in `total` and in every `missing`, although
    /// [`count_records`](Self::count_records) and
    /// [`resolve_ids`](Self::resolve_ids) do not return it. A query with a `where`,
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

    /// The statement [`facet_counts_linked_expanding`](Self::facet_counts_linked_expanding)
    /// would run, unexecuted — so a test or a bench can see which base set the
    /// default chose.
    #[doc(hidden)]
    pub fn facet_statement(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
        specs: &[FacetSpec],
    ) -> Result<String, DuckError> {
        Ok(self
            .facet_plan(query, graph, linked, registry, expansion, specs, Base::Auto)?
            .sql)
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
        self.facet_counts_run(query, graph, linked, registry, expansion, specs, base, &[])
    }

    #[allow(clippy::too_many_arguments)]
    fn facet_counts_run(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
        specs: &[FacetSpec],
        base: Base,
        languages: &[&str],
    ) -> Result<FacetResults, DuckError> {
        let plan = self
            .facet_plan(query, graph, linked, registry, expansion, specs, base)?
            .with_label_languages(languages);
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

    #[allow(clippy::too_many_arguments)]
    fn facet_plan(
        &self,
        query: &Query,
        graph: &StaticGraph,
        linked: &[&StaticGraph],
        registry: &ExtensionTypeRegistry,
        expansion: &OntologyExpansion,
        specs: &[FacetSpec],
        base: Base,
    ) -> Result<ros_madair_compile::FacetPlan, DuckError> {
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
            entry_universe: match base {
                Base::Entry => true,
                Base::Auto => self.entry_table_is_universe().is_ok(),
                Base::Tiles | Base::Reference => false,
            },
            // An offline slice in the stack, or a layer nothing is known about.
            // (Forcing the entry table is the caller saying every entry row
            // has tiles, which rules it out.)
            reference_grade: base != Base::Entry
                && ros_madair_compile::reference_grade(
                    &self
                        .entry_universe
                        .layers
                        .iter()
                        .filter(|l| l.counts())
                        .map(|l| l.layer.clone())
                        .collect::<Vec<_>>(),
                ),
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
        Ok(plan)
    }
}

/// Where a facet statement's base set comes from (see `facet_counts_planned`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Base {
    /// `Entry` where the stack's entry table is known to list exactly the
    /// resources with tiles (`entry_table_is_universe`), else `Tiles`.
    Auto,
    /// The query lowering's set; the semijoin dropped when there is no `where`.
    Tiles,
    /// As `Tiles`, with the entry table as the set when there is no `where`.
    Entry,
    /// The query lowering's set, always semijoined.
    Reference,
}

/// What the opener recorded about each layer for
/// [`DuckReader::entry_table_is_universe`], and the answer once worked out.
#[derive(Default)]
pub(crate) struct EntryUniverse {
    /// One per layer of the stack, base first. Empty for a glob-opened reader.
    pub(crate) layers: Vec<EntryLayerSource>,
    verdict: std::cell::OnceCell<Result<(), String>>,
}

impl EntryUniverse {
    pub(crate) fn of(layers: Vec<EntryLayerSource>) -> Self {
        Self {
            layers,
            verdict: std::cell::OnceCell::new(),
        }
    }
}

/// One layer: what its judged manifest says, and where its entry table is.
pub(crate) struct EntryLayerSource {
    /// `entry_rows` is filled by [`counted`](Self::counted).
    pub(crate) layer: EntryLayer,
    /// A `read_parquet(…)` expression over the layer's `resources_*.parquet`;
    /// `None` when the layer has none.
    pub(crate) entry_table: Option<String>,
    /// Whether the layer holds any store a facet statement reads (tiles, entry
    /// table, edges, concept / ordered stores). A layer with none of them — a
    /// labels-only synonym overlay, say — cannot change what the entry table or
    /// the stores hold, so without a manifest it is left out of the rule
    /// instead of failing it.
    pub(crate) has_stores: bool,
}

impl EntryLayerSource {
    /// A head with a judged manifest (`None`: no manifest was read).
    pub(crate) fn head(manifest: Option<&ros_madair_format::Manifest>) -> Self {
        let layer = match manifest {
            Some(m) => EntryLayer::Head {
                tiered: m.tier.is_some(),
                tiled_resources: m.models.iter().map(|m| m.resource_count as u64).sum(),
                entry_rows: None,
            },
            None => EntryLayer::NoManifest,
        };
        Self {
            layer,
            entry_table: None,
            has_stores: true,
        }
    }

    pub(crate) fn slice() -> Self {
        Self {
            layer: EntryLayer::Slice,
            entry_table: None,
            has_stores: true,
        }
    }

    /// Whether the rule looks at this layer at all (see `has_stores`).
    fn counts(&self) -> bool {
        self.has_stores || self.layer != EntryLayer::NoManifest
    }

    /// The layer with its entry rows counted (`count(*)`, which DuckDB answers
    /// from the Parquet footers). Only a full head is counted: nothing else can
    /// pass the rule. A failed count leaves it unknown.
    fn counted(&self, conn: &duckdb::Connection) -> EntryLayer {
        match &self.layer {
            EntryLayer::Head {
                tiered: false,
                tiled_resources,
                ..
            } => EntryLayer::Head {
                tiered: false,
                tiled_resources: *tiled_resources,
                entry_rows: match &self.entry_table {
                    None => Some(0),
                    Some(src) => conn
                        .query_row(&format!("SELECT count(*) FROM {src}"), [], |r| {
                            r.get::<_, i64>(0)
                        })
                        .ok()
                        .map(|n| n as u64),
                },
            },
            other => other.clone(),
        }
    }
}
