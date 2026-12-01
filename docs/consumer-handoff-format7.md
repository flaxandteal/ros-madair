# Rós Madair — consumer handoff (format 6 → format 7)

> **There is a format 8.** This note is the 6 → 7 step and stays as written for that step.
> `docs/consumer-handoff-format8.md` is the 7 → 8 step: read this one first, then that one.
> Three things said here are true of format 7 and **no longer true at format 8**: the
> ordered store's columns are not unchanged (`q_ordered` is gone: `q_lo`, `q_hi`,
> `approximate`, `uncertain`, `open_ends`), `quantizeOrdered` takes an optional fourth argument,
> and item 3 of the checklist (nothing to change in the views or the draft tables) does not hold
> for `ordered_index` and `draft_ordered`. Each place is marked below.

For a downstream integrator moving from `0.1.0-alpha.34` (snapshot `format_version` 6) to the
next release (`format_version` 7). Two kinds of consumer are covered:

- **browser**: the `ros-madair` npm package (the compiler, wasm) with duckdb-wasm over a head's
  Parquet files;
- **build**: the `ros-madair-emit` binary, run over `graphs/` + `resources/` to make that head.

How this was established: the alpha.34 release binary and this branch's binary were run over the
same input and their outputs compared file by file (`bench/wasm-browser/README.md`, "Format 6 vs
7"); the published alpha.34 npm package and this branch's package compiled the same queries and
the SQL was compared; and the new exports were run in headless Chromium against the native
reader (`bench/wasm-browser/results/`). The consumer read for the integration assumptions is
cairn-world's `explorer/query-engine.mjs`, `engine-sql.mjs`, `store.mjs`, `finder.mjs` and
`src/search-index.mjs`.

## Before anything else: two duckdb-wasm settings

Neither is a Rós Madair change, and both decide what a page costs more than anything in this
document. Measured in Chromium at duckdb-wasm 1.32.0 and 1.33.1-dev57.0 on a 148 MB head
(`bench/wasm-browser/README.md`).

1. **duckdb-wasm fetches every HTTP file whole unless
   `await db.open({ filesystem: { forceFullHTTPReads: false } })` is called** after
   `db.instantiate(…)`. With its defaults, opening the head was 8 `GET`s with no `Range` header
   for all 148,031,271 bytes; with the setting, 34 requests and 559,910 bytes, and a rare-term
   search after it 3 requests and 344,064 bytes. cairn-world's `query-engine.mjs` does not make
   the call.
2. **Name files with `db.registerFileURL(name, url, DuckDBDataProtocol.HTTP, false)`, not by URL
   in the SQL.** By URL, every statement issues a `HEAD` for each file it touches, warm ones
   included (3 to 9 per search here); by registered name, none.

## Read first

- **Nothing a format-6 browser consumer reads was removed, renamed or re-typed.** Every existing
  file keeps its name and its columns, and the three exports alpha.34 had keep their signatures.
  The change is additive on disk and in the package, with one change in emitted SQL (below).
- **Version lockstep still holds.** The native readers (`ros-madair-duck`, the Python wheel, the
  MCP server) refuse a head whose `format_version` is not theirs, in both directions. The wasm
  compiler never sees the manifest, so the browser has no such gate: a page that wants one
  compares `manifest.format_version` itself.
- **Every byte of the head changes**, including for unchanged data (see "A build that hashes its
  output").
- **duckdb-wasm fetches each HTTP file whole unless told otherwise.** Not an RM change, but it
  decides what a query costs: see "duckdb-wasm" below.

## The head: files

A format-7 head emitted with the same command line as before (`ros-madair-emit <in> <out>
--no-render-cache`), from an input with no `reference_data/`, has exactly one more file:

| file | status at 7 | notes |
|---|---|---|
| `manifest.json` | same keys (`snapshot_id`, `format_version`, `base_uri`, `handlers`, `models`, `artifacts`, `budgets`); `artifacts[]` still `{path, bytes, sha256}` | `format_version` 7; the `handlers[]` entry for `reference` names alizarin-clm-core `2.0.0-alpha.152` (was `.146`) |
| `tiles_<graphid>.parquet` | unchanged columns | |
| `concepts_<graphid>.parquet` | unchanged columns | see the RdmCollection note below |
| `ordered_<graphid>.parquet` | unchanged columns | **changed at format 8** (see the format 8 note) |
| `edges_<graphid>.parquet`, `redges_<graphid>.parquet` | unchanged columns | row order within the file differs from alpha.34 |
| `grid_<graphid>.parquet` | unchanged columns | |
| `resources_<graphid>.parquet` | unchanged columns | |
| **`summary.parquet`** | **new, always written** | the reason for the bump; one small file per head (2–4 KB here) |
| **`concept_labels.parquet`** | **new, written whenever a concept catalogue is** (`--no-concept-labels` or `ROS_MADAIR_EMIT_CONCEPT_LABELS=0` omits it) | not a format bump; absent when the input has no reference data |
| **`text_<graphid>.parquet`** | **new, opt-in** (`--text-index`, `--text-fields a,b`, `--text-all-strings`, or `ROS_MADAIR_EMIT_TEXT_INDEX=1` / `ROS_MADAIR_EMIT_TEXT_FIELDS`) | not a format bump; one per model |
| `concept_catalog.parquet` | unchanged columns (`concept_id, dfs_enter, dfs_leave, label, value_ids`) | now also written from RdmCollection JSON (below) |

Columns of the existing stores, identical at 6 and 7 (compared with `DESCRIBE`):

```text
tiles_      resource_id, descriptor_name, nodegroup_id, tileid, parenttile_id, sortorder INTEGER,
            cluster_key UBIGINT, ng_order BIGINT, geo_min_lng, geo_min_lat, geo_max_lng,
            geo_max_lat DOUBLE, data
concepts_   resource_id, tile_id, nodegroup_id, node_id, concept_id
ordered_    resource_id, tile_id, nodegroup_id, node_id, q_ordered BIGINT          (format 8: q_lo, q_hi, …)
edges_      src_resource, src_node, src_nodegroup, src_tile, target_resource      (redges_ the same)
grid_       cell BIGINT, resource_id, descriptor, geo_descriptor, render_summary, render_fields
resources_  resource_id, graph_id, legacyid, descriptor, cluster_key UBIGINT, geo_descriptor,
            render_summary, render_fields, descriptor_description
```

The rows are the same too: for an input without reference data, each of the six per-model stores
holds the same multiset of rows from the alpha.34 binary and from this branch.

New files' columns:

```text
summary.parquet         src_graph, src_model_class VARCHAR[], src_node, src_nodegroup,
                        domain_class VARCHAR[], property, properties VARCHAR[], range_class VARCHAR[],
                        tgt_graph, tgt_model_class VARCHAR[], edge_count, src_count, tgt_count,
                        max_out, max_in, resource_count BIGINT
concept_labels.parquet  concept_id, collection_id, lang, kind, text, value_id, parent_id,
                        depth INTEGER            kind: collection | pref | alt | hidden | note
text_<graphid>.parquet  term, resource_id, graph_id, nodegroup_id, node_id, tf INTEGER, dl INTEGER
                        sorted by term; footer key-values rm.text.tokenizer, rm.text.stats,
                        rm.text.fields (the node ids the store indexes, with or without a posting)
```

`rm.text.fields` is what lets a reader refuse a request for a field that is not indexed without
refusing one for a field that merely has no values. A text store written before the key existed
is read as indexing the record name and description and the fields its statistics list.

`ros_madair_format` documents each (`SUMMARY_FILE`, `CONCEPT_LABELS_FILE`, `text`).

**What a consumer that lists files by prefix should check.** The new names do not collide with
the old prefixes if the prefix includes the underscore: `concept_catalog.parquet` and
`concept_labels.parquet` start with `concept_`, not `concepts_`; `text_` and `summary.parquet`
are new. A consumer that registers *every* artifact of the manifest (cairn-world does, and
fetches the small ones whole when it opens) will now also fetch `summary.parquet`, and any
`text_*.parquet` and `concept_labels.parquet` it did not ask to use. Filter the list to the
stores the page reads.

**RdmCollection reference data.** With `reference_data/collections/*.json` in alizarin's
RdmCollection form, the alpha.34 binary wrote no `concept_catalog.parquet` and stored the tile's
raw label *value id* in `concepts_*.concept_id`. This branch (alizarin a152) reads that form: it
writes the catalogue and the labels file and stores the *concept id* in `concepts_*.concept_id`.
A consumer whose `concept … is <value>` filters pass value ids must pass concept ids after the
upgrade (the catalogue's `value_ids` column maps one to the other). Inputs with no
`reference_data/` are unaffected.

> **Superseded.** The emitter no longer reads the RdmCollection form: a file in it now fails the
> emit, with a message saying to write SKOS XML or `SkosCollection` JSON instead (which carry
> alternative labels and scope notes from alizarin 153). See the format 8 note, "Also in this
> release: vocabulary labels". The concept-id point above holds for the SKOS forms too.

## The npm package: exports

| export | alpha.34 | this branch |
|---|---|---|
| `default` (init), `initSync` | yes | unchanged |
| `new Compiler(graphsJson)` | yes | unchanged |
| `Compiler.compile(queryJson, has_catalog, has_edges, has_concept_index, has_ordered, has_grid, spatial)` | yes | same signature; SQL differs for two shapes (below) |
| `compile(graphsJson, queryJson, …)` (one-shot) | yes | unchanged |
| `cells_in_box(min_lng, min_lat, max_lng, max_lat)` | yes | unchanged (same cells) |
| `Compiler.compileFacets(queryJson, facetsJson, has_catalog, has_edges, has_concept_index, has_ordered, has_grid, has_resources, spatial, entry_universe?)` → `FacetPlan` | – | new |
| `FacetPlan.sql`, `FacetPlan.assemble(rowsJson)` | – | new |
| `Compiler.quantizeOrdered(model, alias, raw)` → decimal string | – | new (format 8 adds an optional `end`: `"lower"` \| `"upper"`) |
| `Compiler.compileSearch(text, optionsJson, textIndex, has_catalog, has_edges, has_concept_index, has_ordered, has_grid, spatial)` → SQL or `undefined` | – | new |
| `new TextIndex(layersJson)`; `.viewSql`, `.layerCount`, `.footerSql(i)`, `.addFooters(i, rowsJson)`, `.gaps`, `.refusal`, `.require()`, `.stats` | – | new |
| `Compiler.searchGaps(optionsJson, textIndex)`, `Compiler.textGaps(queryJson, textIndex)` → JSON array of `{layer, store, field}` | – | new |
| `tokenize(text)`, `textTokenizerId()` | – | new |
| `conceptLabelsViewSql(layersJson)` | – | new |

Nothing was removed or renamed. The package's `package.json` version on this branch is still
`0.1.0-alpha.34`; it becomes the release version when the workspace version is bumped.

Size: `ros_madair_wasm_bg.wasm` is 1,943,963 bytes (653,436 gzip -9) against 1,494,318
(486,915) published at alpha.34: +30% raw, +34% gzipped. Built as the release workflow builds it
(`wasm-pack build crates/ros-madair-wasm --target web --release --no-opt`, wasm-pack 0.13.1,
rustc 1.91.1).

### SQL that changed for an unchanged query

Compiled with both packages, same graphs, same capability flags:

| query | alpha.34 | this branch |
|---|---|---|
| no `where` | `SELECT DISTINCT resource_id FROM tiles` | `… FROM tiles WHERE nodegroup_id IN (<the model's nodegroups>)` |
| `not: {…}` | `SELECT DISTINCT resource_id FROM tiles EXCEPT (…)` | the scoped form above, `EXCEPT (…)` |
| `concept … descendant_or_self_of` | join on `concepts` with two scalar sub-selects | `ci.concept_id IN (SELECT … FROM concepts x JOIN concepts c ON c.dfs_enter BETWEEN x.dfs_enter AND x.dfs_leave …)` |
| `concept … is`, `range`, `has_link` (with and without `target`), `all`, `any`, `grid_box` | | identical |

The first two now name the model, so a `tiles` view over several models' files no longer
returns the other models' resources. A consumer that already points `tiles` at one model's file
(cairn-world does, for exactly this reason) gets the same rows as before; its view only needs a
`nodegroup_id` column, which it has. The views a statement reads are the same names as before:
`tiles`, `concept_index`, `ordered_index`, `edges`, `grid`, `concepts`.

Views the new exports read, which the page must create: `resources` (a `model` facet; this is
RM's entry table `resources_<graphid>.parquet` — **a page that already has a view called
`resources` over its own table, as cairn-world does, must not pass `has_resources = true`
without reconciling the two**), `text_index` (from `TextIndex.viewSql`) and `concept_labels`
(from `conceptLabelsViewSql`).

## Using the new exports in a page

Verified in Chromium against the native reader (60 cases, see the results): ranked search (one
term, several, prefix, restricted to a field, with a structured filter), the `text` filter in
`Compiler.compile`, concept facets (roll-up, own values, `under`), an ordered facet with
`quantizeOrdered` boundaries, a link facet, a model facet, several facets with a text filter in
one statement, the labels view, and a two-layer stack.

Things the harness had to get right, in the order a page meets them:

1. **BigInt.** duckdb-wasm returns `count(*)` and other 64-bit integers as `BigInt`.
   `FacetPlan.assemble` and `TextIndex.addFooters` take JSON: map `facet` and `n` with `String(…)`
   (or `Number(…)`) first. `quantizeOrdered` returns a decimal string; splice it into the facets
   JSON as a bare number rather than passing it through a JS number.
2. **Footers before searching.** `TextIndex.refusal` is set until every layer with a text store
   has had `addFooters`. `compileSearch` throws the same message. `Compiler.compile` and
   `compileFacets` do not see the index: call `Compiler.textGaps(queryJson, index)` before
   running a query with a `text` filter. It throws what `TextIndex.require()` would, and also
   when a condition names only fields the index does not cover.
3. **File names.** `TextIndex` derives a layer's stores from the first path segment that starts
   `tiles_` / `resources_`, so files may be registered names (`layer/tiles_<gid>.parquet`) or URLs.
4. **A head with no text index** gives `viewSql === undefined`, a `refusal`, and one `gaps` entry
   per model; the native reader refuses the same search.
5. **A layer without a text index over one that has it** still answers, and lists the layer in
   `gaps`; the page should say the result is not exhaustive.

Two limits a consumer should know about:

- **Layers.** The package composes `text_index` and `concept_labels` across layers. It has no
  export for the other views. A page with more than one layer has to write `tiles`,
  `concept_index`, `ordered_index`, `edges`, `grid`, `resources` and `concepts` itself. The
  harness ports the native reader's two shadow-set compositions (about 25 lines of JavaScript)
  and its answers then match the native reader's over base + overlay; it does **not** port the
  catalogue composition for layers whose catalogues differ (`register_layered_concepts`).
- **A field the emit did not index.** A search (`fields`) or a `text` condition restricted to a
  string field that was left out of `--text-fields` is refused, natively and in the browser:
  `text search refused: 'notes' is not in the text index of any layer, so restricting the search
  to it could match nothing. Indexed: {"descriptor": "description"}, {"descriptor": "name"},
  'title'. …`. (At first measurement it answered "no hits", and under a `not` excluded nothing.)
  When only some layers' text stores cover the field the request is answered and
  `searchGaps` / `textGaps` list `{layer, store, field}` for the layers that do not; show that
  beside `TextIndex.gaps`. A field the model does not have, and a field that is not a string,
  remain their own errors.
- **An unfiltered facet.** With no `where`, the statement needs "every resource of the model"
  for its `total`, and takes it from `tiles`: two columns of every tile row group (277 of the 339
  requests of a facet over a 250,000-resource model). Passing `entry_universe = true` as the
  last argument of `compileFacets` takes it from the `resources` view instead (95 requests in
  that case, 7 instead of 35 on a 20,000-resource head). Pass it only when every row of the
  entry table is a resource with tiles: an offline slice's reference-grade resources, and any
  resource emitted with no tiles, would otherwise be counted in `total` and `missing` although
  `compile` does not return them. It needs RM's entry table behind `resources` (see the warning
  about that view's name above).

## duckdb-wasm

Measured with 1.32.0 (DuckDB v1.4.3, cairn-world's pin) and 1.33.1-dev57.0 (v1.5.4), Chromium.
The two settings at the top of this document, in more detail, and what else the request log
showed.

- **Whole-file reads are the default.** With no `db.open(…)` call, the first statement that
  touches a file registered with `registerFileURL(name, url, DuckDBDataProtocol.HTTP, false)`
  issues one `GET` with no `Range` header for the whole file, whatever its size; so does a
  `read_parquet('http://…')`. On the 148 MB text head that was all 148,031,271 bytes at open.
  After `await db.open({ filesystem: { forceFullHTTPReads: false } })` the same open cost 34
  requests and 546 KiB, and a rare-term search 3 requests and 336 KiB. cairn-world's
  `query-engine.mjs` does not make that call, so its files over the 512 KiB "small" line are
  fetched whole as well, not range-read as its README says.
- **Requests per file at open** (range mode): a 1-byte `GET`, a `HEAD`, then the footer in one
  to four reads, when the view is created. A head with many files pays that for each; fetching
  small files whole in parallel, as cairn-world does, remains sensible.
- **Read-ahead restarts on every seek** at 16 KiB, then 64 KiB, 256 KiB, 1 MiB. A statement that
  reads one column of every row group therefore issues about two requests per row group. A
  facet over a whole model does that: over the 250,000-resource head it was 339 requests and
  11 MiB cold, 10 s on a loopback server. A facet over a text match was 71.
- **Bloom filters cost nothing extra here.** The stores other than `text_` carry DuckDB-written
  Bloom filters (368 in the 69 MB tiles file, 19.6 KiB in all). duckdb-wasm did not issue
  separate requests for them at either version; the only requests that overlap one are footer
  reads and one read-ahead block. (An earlier native measurement over HTTP reported 61 extra requests for them on a first concept query; that was not re-measured here.)
- **The Parquet reader is an extension** (`parquet.duckdb_extension.wasm`, 3.0–3.2 MB) that
  duckdb-wasm loads from `extensions.duckdb.org` unless `custom_extension_repository` points
  elsewhere. Nothing else was needed for these statements, including `parquet_kv_metadata`.

## The emit binary

- New flags and environment since alpha.34: `--text-index`, `--text-fields ALIAS,…`,
  `--text-all-strings`, `--no-concept-labels`; `ROS_MADAIR_EMIT_TEXT_INDEX`,
  `ROS_MADAIR_EMIT_TEXT_FIELDS`, `ROS_MADAIR_EMIT_CONCEPT_LABELS`, `ROS_MADAIR_EMIT_TIMINGS`.
  No flag was removed; `--no-render-cache` and the positional arguments are as before.
- The bundled DuckDB is 1.5.6 (was 1.5.5); it is named in each file's `created_by`.
- `--text-index` alone indexes the resource descriptors (`name`, `description`);
  `--text-fields` adds string nodes by alias. With `--text-fields title` the 20,040-resource test
  head carries 0.44 MB of text index (119,998 postings) in 7.3 MB.

## A build that hashes its output

Run over the same input with the same flags, alpha.34 and this branch differ in **every**
Parquet file (14 of 14 here) and in `manifest.json`, so `snapshot_id` changes and so does any
hash over the output directory:

- every file's footer names the DuckDB version that wrote it;
- `edges_` / `redges_` rows are written in a different order;
- `manifest.json` has `format_version` 7, the new alizarin handler version, the new artifacts
  and their hashes;
- `summary.parquet` is new.

Each binary is deterministic on its own: two runs of the same binary over the same input gave
byte-identical directories, at alpha.34 and on this branch. So a build's hash changes once, at
the upgrade, and is stable after it.

## Checklist for cairn-world

1. Bump `ros-madair` (npm) and the emit binary together; expect `manifest.json` to say
   `format_version: 7` (a comment in `src/search-index.mjs` says 6).
2. `files`/`viewsFiles` in `query-engine.mjs`: leave `summary.parquet` (and `text_*`,
   `concept_labels.parquet` if ever emitted) out of what is registered and fetched at open.
3. Nothing to change in `viewsSql`, `tilesViewSql`, `gridViewSql`, the draft tables or the
   `select` / `inBox` calls: same columns, same views, same `compile` signature. (True at 7.
   At format 8 `ordered_index` and `draft_ordered` do change: see the format 8 note's
   checklist.)
4. `caps[0]` is true when `concept_catalog.parquet` exists, but no `concepts` view is created.
   That is harmless while only `concept … is` filters are compiled; a `descendant_or_self_of`
   filter or a roll-up facet needs `CREATE VIEW concepts AS SELECT * FROM
   read_parquet('concept_catalog.parquet')`. (True at alpha.34 too.)
5. Add `await db.open({ filesystem: { forceFullHTTPReads: false } })` after `db.instantiate(…)`
   if large files are meant to be range-read.
6. Expect the build hash (`views.json`'s `build`) to change once.

## Not verified

Firefox and WebKit (the installed browser binaries are for another Playwright version); any
mobile browser; a real CDN or any server other than the loopback range server (no latency, no
HTTP/2, no compression, no caching: it sends `Cache-Control: no-store`); cairn-world's own build
and explorer, which were read, not run; the `coi` (threaded) and `mvp` duckdb-wasm builds;
partitioned tiles (`--partition-by-nodegroup`, `tilesHive`); offline slices; signed heads; a
tiered head; the spatial extension; layers with different concept catalogues.
