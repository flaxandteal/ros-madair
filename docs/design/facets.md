# Faceted counts

*2026-11-30. Built on `feat/multihop-facets`. Everything here is as built and tested unless it
says "not measured" or "not built".*

A search portal shows "412 results: 180 medieval, 96 post-medieval". The reader could already
resolve and count a result set; this adds grouping it.

## API

Request and answer types are in `ros-madair-query` (`facet.rs`), serde-able like the IR:

```rust
pub enum FacetSpec {
    Concept { field: FieldRef, limit: Option<u32>, rollup: bool, under: Option<String> },
    Ordered { field: FieldRef, boundaries: Vec<i64> },
    Link    { field: FieldRef, limit: Option<u32> },
    Model,
}
pub struct FacetResults { pub total: u64, pub facets: Vec<FacetResult> }
pub struct FacetResult  { pub buckets: Vec<FacetBucket>, pub bucket_count: u64, pub missing: u64 }
pub struct FacetBucket  { pub key: FacetKey, pub label: Option<String>, pub count: u64 }
pub enum FacetKey { Concept(String), Range { lo: Option<i64>, hi: Option<i64> }, Resource(String), Model(String) }
```

The SQL is generated in `ros-madair-compile` (`facet.rs`), which builds for wasm32, so the
browser runs the same statement and decodes it with the same function:

```rust
pub fn compile_facets(query, graph, graphs, registry, &Capabilities, excluded_nodegroups, expansion, specs) -> Result<FacetPlan, CompileError>
pub fn compile_facets_over(base_select, model, graph, graphs, registry, &Capabilities, excluded_nodegroups, expansion, specs) -> Result<FacetPlan, CompileError>
impl FacetPlan { pub sql: String; pub fn assemble(&self, rows: impl IntoIterator<Item = FacetRow>) -> Result<FacetResults, CompileError> }
pub fn quantize_ordered(graph, alias, registry, raw: &str) -> Result<i64, CompileError>
```

The native reader (`ros-madair-duck`, `facet.rs`) runs it:

```rust
impl DuckReader {
    pub fn facet_counts(&self, query, graph, registry, specs) -> Result<FacetResults, DuckError>
    pub fn facet_counts_linked(&self, query, graph, linked, registry, specs) -> Result<FacetResults, DuckError>
    pub fn facet_counts_linked_expanding(&self, query, graph, linked, registry, expansion, specs) -> Result<FacetResults, DuckError>
}
```

One call takes any number of specs. It is ONE statement: the matching set is a materialized
CTE that every facet reads, so the query is evaluated once. (A temp table for the base was
tried and was slower: 190 ms against 142 ms for the role facet over all Buildings at 10M.)

### A query with no `where`: where the base set comes from

When the matching set is "every resource of the model" the statement is shorter in two ways
(`compile` crate, `facet.rs`, module docs):

1. the facet stores are read without the semijoin to the base set;
2. the base set itself — the `total`, a `model` facet, an inverse link facet — comes from the
   **entry table** (`resources_*.parquet`, one row per resource) instead of from `tiles`. Over
   HTTP that is one small column against two columns of every tile row group.

Both are only right when the stores and the entry table hold nothing beyond what the tiles hold,
so the readers decide from what they judged at open. One rule, in `ros-madair-compile`
(`entry_universe`, `reference_grade`, over `EntryLayer`), used by the native reader, the HTTP
openers and the browser alike:

| the stack | base set (2) | semijoin dropped (1) |
|---|---|---|
| every layer a **full head** whose entry table has as many rows as its manifest counts resources with tiles | entry table | yes |
| a full head with a tile-less resource, or a repeated entry row (the two counts differ) | tiles | yes |
| any layer a **tiered** head (`manifest.tier`) | tiles | yes |
| any layer of an **offline slice** | tiles | **no** |
| any layer with no judged manifest (a glob-opened reader, a directory without a manifest) | tiles | **no** |

Why each line:

- *Full head.* The emitter writes an entry row for every resource it is given, tiles or not,
  and counts `models[].resource_count` over the tile rows (distinct resources). Every resource
  with a tile has an entry row, so `rows(entry table) == Σ resource_count` holds exactly when no
  entry row is tile-less and none is repeated. The left side is one `count(*)` per layer, answered
  from the Parquet footers, taken on the first facet call and kept.
- *Tiered.* A field cut can remove every tile of a resource and leave its entry row. (With a field
  cut the compiler ignores the flag anyway; a model-only tier is treated the same, to keep the
  rule one line.)
- *Slice.* A slice's entry table lists its reference-grade resources (the 2-hop targets), which
  have no tiles; and its **edge** store keeps their edges. The second is why the semijoin stays:
  without it an unfiltered link facet counted a reference-grade resource's link. That was a bug
  in the shorter plan as first built (always dropping the semijoin), found by the slice test
  here; it is fixed where the reader can know, which is the last two lines of the table.
- *No manifest.* Nothing is known, so nothing is assumed. The exception is a manifest-less layer
  that holds none of the stores a facet reads (a labels-only synonym overlay): it cannot change
  the entry table or the stores, so it is left out of the rule.
- *Stacks.* The composed `resources` view keeps one layer's rows per resource id and the composed
  `tiles` at least one tile of every resource any layer has a tile for: both are the union over
  the layers, so the rule is per layer. Assumed, not checked: a resource id is of the same model
  in every layer.

The overrides stay: `DuckReader::facet_counts_from_entry_table` (the caller knows every entry row
has tiles where the reader cannot tell, or wants the entry table's count),
`facet_counts_from_tiles` (the tile base, for measuring), and
`facet_counts_reference_plan` (the statement with neither shortcut: the oracle the tests compare
against). `DuckReader::entry_table_is_universe()` says what the default will do, and why not.
In the browser: `Compiler.setLayers(layersJson)` gives the compiler each layer's manifest and
entry-row count (`entryRowsSql` writes the count), after which `compileFacets` with its trailing
`entry_universe` omitted follows the table; `true` / `false` override it. A `Compiler` that was
never given its layers behaves as before this rule existed (tiles, semijoin dropped), so **a page
that registers an offline slice must call `setLayers`**.

Tests: `crates/ros-madair-duck/tests/facets.rs` holds the default against the reference plan on a
full head, base + overlay, a tiered head alone and stacked, a slice (by root, by layer directory,
and under a full head), a glob-opened reader, and over HTTP.

## Semantics

- **Counts are distinct resources.** A bucket's count is the number of matching resources
  that carry that value. A resource with the same value in two tiles counts once.
- **Multi-valued fields overlap.** A resource with two values counts once in each of the two
  buckets, so the buckets can sum to more than `total`.
- **`missing`** is the number of matching resources with no value at all for the facet. A
  `limit` or an `under` does not change it. For a class-addressed query it includes the
  resources of models that do not have the field.
- **`total`** is what `count_records` returns for the query.
- **Top-N.** `limit` keeps the largest buckets, count descending then key ascending, so ties
  are deterministic. `bucket_count` says how many buckets there were before the cut.
- **Concept `rollup`.** Each resource also counts toward every ancestor of its concept, once
  per ancestor however many of its values lie under it. Ancestors come from the DFS intervals
  of the concept catalog. A value the catalog does not list stays its own bucket.
- **Concept `under`.** Only buckets for that concept and its descendants (the concept itself
  included). An `under` concept that is not in the catalog is an error.
- **A concept in several collections** has a catalog row, and an interval, in each; its
  position is the set of them. Its ancestors are the concepts with an interval containing
  any of its intervals, so a roll-up counts its resources under every parent chain (once per
  ancestor), and `under: X` keeps the concepts with an interval inside any interval of X.
  (`under` used to take `min(dfs_enter)`/`max(dfs_leave)` over X's rows, which for a shared X
  spanned everything numbered between its two positions; it now joins X's rows.) In a layered
  reader, layers that share one numbering of intervals (tiered heads of one vocabulary) are
  unioned; between numberings the topmost layer that lists a concept supplies all of its
  rows, and intervals of different numberings are never compared: see "A concept in two collections" in
  `llm-query-resolution.md` for the limit that leaves. `tests/shared_concepts.rs`.
- **Labels.** A concept bucket carries the catalog label when the reader has a catalog (the
  least label over the concept's rows, so it does not depend on row order). Link
  and model buckets carry none; name a resource with `DuckReader::descriptors`.
- **Ordered boundaries** are quantized keys, strictly ascending, in the field's key space:
  the same integers `Expr::Range` takes. `quantize_ordered` converts a raw date or number
  with the function the emitter used for that field (a number's `decimals` included). `n`
  boundaries give `n + 1` half-open ranges, all returned, empty or not:
  `(-inf, b0)`, `[b0, b1)`, …, `[b(n-1), +inf)`. A value equal to a boundary is in the range
  above it. A resource with dates in two ranges counts in both.
- **Link** buckets are target resources. Addressed by property, the facet also reads the
  inverse fields the compiler's property addressing already recognises (a field of another
  model pointing at this one); the bucket is then the source of that edge.
- **Model** counts per graph id, from the `resources` entry table.
- **Field addressing.** An alias is looked up in the query's model; for a class-addressed
  query, in every model of the class (models without it add nothing, none having it is an
  error). `{"property": …}` stands for every field of the right kind carrying that property
  in those models, with the caller's sub-property lists. An ordered facet over fields that
  were quantized differently is refused.
- **Refusals**, never empty counts: a field in a tier-excluded nodegroup (`denied: … out of
  scope for this tier`, the compiler's wording; a property is refused if any field it stands
  for is cut); a field not indexed for the kind; a head without the store the facet reads;
  `rollup` or `under` without the catalog. One refused facet refuses the request.
- **A coarse base stays coarse.** `open_layers` loads no spatial extension, so a `Bbox`
  filter is the bbox-overlap superset there, and the facets count that superset. It is exact
  for point geometry.

## Overlays, and the shadowing finding

A facet reads the same composed views a filter reads, so nothing in the facet code knows
about layers. Getting them right meant fixing the views.

**The hole.** `open_layers` composed each store with `shadow_set_union`: a lower layer's row is
hidden only when a higher layer's *same store* has a row with the same
`(resource, nodegroup)`. The derived stores (`concept_index`, `ordered_index`, `edges`,
`edges_rev`) have a row only where the tile has a value. An overlay that re-emits a tile with
the value cleared (a concept list emptied, a date nulled, a link removed) writes the tile and
no derived row, so the base's row stayed visible. The `tiles` view showed the value gone
while filters and facets still saw it.

**Evidence.** `tests/facets.rs`, `an_overlay_that_clears_a_value_removes_it_from_the_counts`
and `an_overlay_with_only_cleared_values_removes_them_from_the_counts`, against heads written
by the real emitter. With the old composition both fail; the first reports, for one cleared
period, one nulled date and one emptied parish link:

```
period facet:      got early 1, late 2, missing 1     want late 1, no early, missing 2
built facet:       got [4, 2, 1] missing 2            want [4, 1, 1] missing 3
parish facet:      got parish 2 = 2, missing 3        want parish 2 = 1, missing 4
filter period is early:   got [site 2]                want []
filter has a built date:  got 6 sites                 want 5
filter has a parish:      got 5 sites                 want 4
```

So this was a defect in `resolve_ids` on layered heads too, not only in facets. The unit test
`shadow_tests::a_re_emitted_tile_hides_the_derived_rows_below_it` shows the same thing on the
view SQL alone.

**The fix.** The derived stores are now composed with `shadow_set_union_under`: a layer's row
is hidden when a higher layer has its key in the same store *or has the tile*
`(resource_id, nodegroup_id)`. Both, because a layer can hold derived rows without the tile
(an edge-only overlay, an offline slice's reference-grade resources). `tiles`, `grid`,
`resources` and the catalog are composed as before (the catalog's rule has since changed, for
a concept in several collections: see above). Both layered openers (`open_layers`,
`open_http_layers`) use it. A one-layer reader's view text is unchanged.

**No window, and faster than before.** Adding the tile keys to the existing correlated
`NOT EXISTS` was correct but slower (a two-hop count over the 1M head plus a 1000-Building
overlay went from 23 ms to 32 ms). The plan showed why: bundled DuckDB decorrelates the
`NOT EXISTS` through a duplicate-eliminating aggregate over the base layer's keys. Written as
`LEFT JOIN (SELECT DISTINCT keys …) h … WHERE h.key IS NULL` it is one hash join built on the
overlay's keys, and the same query takes 14 ms. The base layer keeps its pushable filters;
`shadow_tests::shadowing_under_tile_keys_keeps_the_base_pruned` checks that, alongside the
existing `shadow_set_union_prunes_where_the_window_scanned`, which is untouched.

1M head plus the overlay, p50 ms, 8 threads, two interleaved runs each
(`bench/multihop/results/facets/`):

| | before (wrong counts) | tile keys, `NOT EXISTS` | tile keys, left anti-join (committed) |
|---|---|---|---|
| count, Buildings → keyholder → member_of → seed Org | 24.1, 23.1 | 31.8, 33.8 | 15.1, 13.6 |
| count, C1 (role = Shelter in a bbox) | 11.2, 13.1 | 11.0, 12.4 | 11.9, 10.8 |
| role facet, Buildings in bbox F2@10 | 16.8, 15.8 | 18.0, 18.8 | 13.2, 12.4 |
| role facet, all Buildings | 36.9, 36.4 | 37.8, 38.6 | 32.5, 31.2 |
| keyholder top 10, all Buildings | 51.8, 54.6 | 64.5, 70.3 | 50.8, 45.8 |

`tiles`, `grid` and `resources` still use the `NOT EXISTS` form. The same rewrite would
probably speed them up; it was left alone because the pruning test asserts that text and the
change was not needed for correctness.

**Not covered.** An overlay cannot delete a tile outright (there is no tombstone), so a value
can only be removed by re-emitting its tile empty. Over HTTP the anti-join now also reads the
overlay's tile keys (`resource_id`; `nodegroup_id` is the Hive partition) for every query
that touches a derived store of a lower layer. That cost was not measured.

## What it costs

Single head, p50 ms over 20 warm runs, 8 threads, `count` → `facet` (the facet call includes
resolving the base; `examples/facet_bench.rs`, outputs in `bench/multihop/results/facets/`):

| Case | 1M (77k Buildings) | 10M (768k Buildings) |
|---|---|---|
| role, all Buildings | 4.1 → 23.7 | 27.2 → 142 |
| role, bbox of 10 Buildings | 3.6 → 8.4 | 19.0 → 33.1 |
| role, bbox of 1000 | 3.4 → 8.7 | 19.1 → 35.0 |
| role, bbox of 10 000 | 4.1 → 10.2 | 19.3 → 36.8 |
| role, bbox of 100 000 | n/a | 21.3 → 50.2 |
| role, Buildings → keyholder → member_of → seed Org (3k / 17k) | 8.0 → 13.7 | 34.0 → 74.3 |
| keyholder top 10, all Buildings (57k / 571k buckets) | 4.3 → 35.9 | 28.2 → 316 |
| member_of top 10, all Persons (7.7k / 77k buckets) | 4.3 → 21.1 | 28.4 → 173 |
| role + keyholder top 10, one request | 4.3 → 46.4 | 28.3 → 392 |

At 4 threads the 10M figures are a quarter to a third higher (role over all Buildings 188 ms,
keyholder top 10 388 ms).

Reading it: a facet reads every row of the faceted field and semijoins it to the base, so a
small base still pays for the field's size (about 5 ms at 1M, 15 ms at 10M for `role`). Over
a whole model the time goes to hashing resource ids: the semijoin, the distinct
`(resource, value)` pairs, the per-bucket count, the distinct count behind `missing`. Six
formulations of that were tried at 10M and all landed within 15 % of each other. Two facets
in one request cost about the sum of the two minus one base.

## What it does not do

- **No precomputed facet summary.** Every count is computed from the stores at query time.
  A summary in the head (per field and value: resource count; for rollup, per ancestor) would
  answer the unfiltered landing page from a few kilobytes. It needs a new emitted file listed
  in the manifest, hence a `FORMAT_VERSION` bump, and it only helps when the base is a whole
  model with no filter. Under an overlay its counts would be upper bounds, as the
  relationship summary's are, so a layered reader would have to fall back to the stores. Not
  built.
- **No disjunctive-facet helper.** A portal that lets the user tick several values of one
  facet usually wants that facet's counts computed *without* its own filter (so the other
  values do not all drop to zero), and the other facets with it. The caller does that today
  with two calls: `facet_counts(query_without_the_period_filter, [period])` and
  `facet_counts(full_query, [the other facets])`. Each call resolves its own base.
- **No facet on a string, boolean or geometry field**, and no numeric statistics (min, max,
  histogram with automatic bounds). Ranges need caller-given boundaries.
- **No link labels, no paging through buckets** beyond `limit` and `bucket_count`.
- **Browser.** `ros-madair-wasm` exports `Compiler.compileFacets(query, facets, …caps)`,
  returning a plan with `sql` (run it in duckdb-wasm) and `assemble(rowsJson)` (the same
  decoder as the native reader), and `Compiler.quantizeOrdered(model, alias, raw)` for
  `ordered` boundaries (format 8: an optional fourth argument `"upper"` gives a dated
  value's last day; an ordered facet over a dated field counts a value in every bucket it
  overlaps, see `date-intervals.md`). Checked from Node against a `wasm-pack --no-opt` build; not yet run
  against duckdb-wasm on real Parquet. It applies no tier exclusions and no ontology
  expansion, like the browser's query compile.
