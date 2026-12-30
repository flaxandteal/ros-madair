# Rós Madair — consumer handoff (format 7 → format 8): dates are intervals

For a downstream integrator moving from a format 7 head and package to format 8 (alizarin pins
`=2.0.0-alpha.153`): a duckdb-wasm page using the `ros-madair` wasm compiler, a page or script
with its own SQL over the Parquet, and anyone running the emit binary.

**The pair.** `docs/consumer-handoff-format7.md` is the 6 → 7 step (the summary, the text index,
the vocabulary file, facets, the package's exports); this is the 7 → 8 step. Coming from format
6, read that one, then this one; where they disagree, this one is later. Design and
measurements: `docs/design/date-intervals.md`.

## Before anything else: two duckdb-wasm settings

Not a Rós Madair change, and still what decides the cost of every query on a page (measured in
Chromium, `bench/wasm-browser/README.md`; the detail is in the format 7 note):

1. **duckdb-wasm fetches every HTTP file WHOLE unless
   `await db.open({ filesystem: { forceFullHTTPReads: false } })` is called** after
   `db.instantiate(…)`. On a 148 MB head: 148 MB at open with its defaults, 560 KB with the
   setting. Every request and byte count below assumes it.
2. **Name files with `db.registerFileURL(name, url, DuckDBDataProtocol.HTTP, false)`**, not by
   URL in the SQL, or every statement issues a `HEAD` per file it touches.

## What the format 7 note says that format 8 changes

| The format 7 note says | At format 8 |
|---|---|
| "Nothing a format-6 browser consumer reads was removed, renamed or re-typed" | `ordered_<graphid>.parquet` loses `q_ordered` and gains five columns (below). Nothing else is removed or renamed |
| `ordered_<graphid>.parquet`: "unchanged columns" | changed |
| `Compiler.quantizeOrdered(model, alias, raw)` | an optional fourth argument, `end` (`"lower"` \| `"upper"`); three arguments still give the lower key |
| `Compiler.compile(…)`, `Compiler.compileFacets(…, entry_universe?)`: signatures | unchanged, argument for argument (`entry_universe` is still the trailing optional one). The SQL they return for a date condition or a date facet is different, and the query JSON has two new leaves |
| the ordered facet | on a dated field a value counts in every bucket it overlaps, and the assembled result carries `spans` |
| checklist 3: "Nothing to change in `viewsSql` … the draft tables" | `ordered_index` and `draft_ordered` change (checklist below) |
| the wasm compiler never sees the manifest, so a page compares `manifest.format_version` itself | still so; the number to compare with is 8 |
| "Every byte of the head changes" on the upgrade | again |

## What changed, in one paragraph

A `date` / `edtf` value is now stored as the days it covers, not as its first day. `0812` is 1
January to 31 December 812. A date range matches a record when the two overlap, so "March to
June 812" finds a record dated only `0812`. EDTF seasons, qualified dates (`?` `~` `%`), `X`
digits, intervals and open ends are indexed (read by alizarin's `quantize_edtf`); the few forms
that are not are counted in the manifest instead of being silently absent. The ordered store's
`q_ordered` column is gone.

## You must re-emit

`FORMAT_VERSION` is 8. A format 8 reader refuses a format 7 head (`snapshot FORMAT_VERSION 7 is
not supported by this reader (expected 8); re-emit the snapshot`) and a format 7 reader refuses a
format 8 head. Emit binary, wasm compiler and crates move together, as always.

Re-emitting changes answers, on purpose:

- records dated at year or month precision now match ranges inside that year or month;
- values in the forms listed below are found where they were invisible;
- three kinds of value that format 7 stored under the wrong date are now stored correctly:
  `1850-01/1860` (was the year 1850, is January 1850 to December 1860), `2004-06~` (was the year
  2004, is June 2004, approximate), `0812-XX` (was 812, still 812, now by design);
- a day its month does not have (`2021-02-29`) is no longer read as the next month; it is
  unindexed and counted.

## `ordered_<graphid>.parquet`

| Format 7 | Format 8 |
|---|---|
| `resource_id`, `tile_id`, `nodegroup_id`, `node_id` | unchanged |
| `q_ordered BIGINT` | **removed** |
| | `q_lo BIGINT`: date/edtf: first day the value can mean, in days from 1970-01-01; number: the value, fixed-point. **NULL = open or unknown start** |
| | `q_hi BIGINT`: date/edtf: last day, **inclusive**; number: equal to `q_lo`. **NULL = open or unknown end** |
| | `approximate BOOLEAN`: an edtf value marked `~` or `%` |
| | `uncertain BOOLEAN`: an edtf value marked `?` or `%` |
| | `open_ends TINYINT`: which bound is NULL: 0 none, 1 `q_lo`, 2 `q_hi`, 3 both |
| sorted `(node_id, q_ordered, …)` | sorted `(node_id, open_ends, q_lo, q_hi, …)` |

Qualifiers leave the bounds as written (`0812~` has the bounds of `0812`). Days are proleptic
Gregorian; year 0 exists; 0000-01-01 is day -719528.

`q_ordered` was renamed rather than kept as the lower bound so that SQL written for format 7
fails with "no such column" instead of quietly answering with first-day semantics.

What is read, by field datatype (this is alizarin's reading, unchanged by RM):

| | `edtf` field | `date` field |
|---|---|---|
| `0812`, `0812-03`, `0812-03-15`, `-0400`, `0000` | yes | yes |
| seasons `0812-21` … `-24` (northern quarters; winter ends next February) | yes | no |
| `0812?`, `-0400~`, `0812%`, `2004-06~` | yes, flagged | no |
| `08XX`, `-04XX`, `0812-XX`, `0812-03-XX` | yes (least to greatest) | no |
| `0800/0812`, `1850-01/1860`, `-1188~/-0188~` | yes | no |
| `../0812`, `/0812`, `0812/..`, `0812/` | yes, NULL bound | no |
| sets `[..]` `{..}`, seasons 25 to 41, `Y12000`, `1950S2`, `2004?-06-11`, start after end | no | no |

## If you use the wasm compiler

**Nothing changes in how you call `compile` / `compileFacets`.** The SQL they return reads the
new columns. A page that registers `ordered_index` with `SELECT *` over the format 8 files has
every column and needs no change. A page that LISTS the columns
(`SELECT resource_id, tile_id, nodegroup_id, node_id, q_ordered FROM read_parquet(…)`, as
cairn-world's `engine-sql.mjs` does) fails at once with "no such column" and must list
`q_lo, q_hi, approximate, uncertain, open_ends` instead; so must any table of the page's own
that is unioned into that view (see the checklist).

**`quantizeOrdered` has an optional fourth argument.**

```js
compiler.quantizeOrdered(model, alias, "0812")           // "-422951": 0812-01-01, as before
compiler.quantizeOrdered(model, alias, "0812", "lower")  // the same
compiler.quantizeOrdered(model, alias, "0812", "upper")  // "-422586": 0812-12-31
```

A dated value has two keys. Which to use:

| You are building | Use |
|---|---|
| `{"range": {"path", "lo", "hi"}}` from A to B | `lo` = lower of A, `hi` = **upper** of B |
| "in X" (equality on a date) | `lo` = lower of X, `hi` = upper of X |
| `{"before": {"path", "key"}}` (new) | `key` = lower of X |
| `{"after": {"path", "key"}}` (new) | `key` = **upper** of X |
| an `ordered` facet's `boundaries` | lower of each |

If you keep passing the lower key as `hi`, "up to 812" stops at 1 January 812. That is the one
change you can get wrong without an error.

On an `edtf` field the raw value may be any readable EDTF form: an interval gives its start as
lower and its end as upper; an open end gives the open-range sentinel (`-9223372036854775807` /
`9223372036854775807`). For a number the two keys are equal. A value that cannot be read is an
error, as before.

**Two new filter leaves** in the query JSON:

```json
{"before": {"path": "built", "key": -422951}}
{"after":  {"path": "built", "key": -422586}}
```

`before`: the whole value lies before the key (`q_hi < key`). `after`: the whole value lies
after it (`q_lo > key`). A value with an open end is never before anything; one with an open
start is never after anything. On a number they are `<` and `>`.

**Ordered facets over a dated field** count a value in every bucket it overlaps. A record dated
`0812` counts in both halves of a facet split at `0812-07`, so the counts can add up to more
than the records. The assembled result carries
`"spans": "a dated value counts in every bucket it overlaps"` on such a facet; show it or
account for it. Number facets are unchanged.

## If you write your own SQL over the ordered store

A date range `[lo, hi]`, both ends as day numbers:

```sql
SELECT DISTINCT resource_id FROM (
  SELECT resource_id FROM ordered_index
   WHERE node_id = :node AND q_lo <= :hi AND q_hi >= :lo
  UNION ALL
  SELECT resource_id FROM ordered_index
   WHERE node_id = :node AND open_ends > 0
     AND (q_lo IS NULL OR q_lo <= :hi) AND (q_hi IS NULL OR q_hi >= :lo)
) o
```

Keep the two branches. Folding them into one `WHERE` with `OR … IS NULL` returns the same rows
but stops duckdb pruning row groups over HTTP (measured: more than twice the bytes on a field
with no open value at all). `open_ends` exists so the second branch can find the open rows by
row-group min/max; `IS NULL` alone cannot.

If you are certain a field has no open-ended value (`date_coverage[].open_ended` is absent or 0
in the manifest, see below), the first branch alone is the whole answer.

- Before X: `WHERE node_id = :node AND q_hi < :lower_of_x`
- After X: `WHERE node_id = :node AND q_lo > :upper_of_x`
- A number: `WHERE node_id = :node AND q_lo BETWEEN :lo AND :hi` (as format 7, with the new name).
- Excluding approximate or uncertain values: add `AND NOT approximate` / `AND NOT uncertain`.
  The compiler does not offer this yet.

## `manifest.json`: `date_coverage`

Additive; absent when the head has no dated values.

```json
"date_coverage": [
  { "graph_id": "…", "node_id": "…", "nodegroup_id": "…", "datatype": "edtf",
    "values": 76760, "unindexed": 12, "examples": ["Y12000", "[0812,0813]"],
    "approximate": 2352, "uncertain": 1213, "open_ended": 1189 }
]
```

| Field | Meaning |
|---|---|
| `values` | non-null values of the field in this head |
| `unindexed` | how many are **not** in the ordered store: no range, `before`, `after` or ordered facet can see them. They are still in the tile data and hydrate as written |
| `examples` | up to five distinct unindexed values (the smallest, each cut to 64 characters); absent when `unindexed` is 0 |
| `approximate`, `uncertain`, `open_ended` | how many of the indexed values are so marked, or have a NULL bound; absent when 0 |

Counted after a tier's cuts: a withheld field or record contributes nothing. Under overlays the
per-layer counts are added, so they are upper bounds.

Tell your users when `unindexed` is not 0 for a field they filter on. The MCP server does
(`overview` lists `dates_not_indexed` per model; a `query` touching such a field carries a note),
and marks each result whose value on a date field of the query is approximate or uncertain
(`"qualified": {"built": ["approximate"]}`).

## If you run the emit binary

- Nothing to change on the command line.
- It prints one line on stderr per dated field with unindexed values:
  `ros-madair-emit: 12 of 76760 edtf values of 'built' (graph …) are not in the ordered store: … (e.g. "Y12000", "[0812,0813]")`.
  Treat it as a data-quality report.
- A field declared `date` reads plain dates only. If it holds EDTF, declare it `edtf`.
- Every snapshot id changes (the manifest carries the format version).

## Also in this release: vocabulary labels (alizarin 153)

Not a format change, but re-emitting brings it:

- A head built from **SKOS XML** now carries alternative labels and scope notes in
  `concept_labels.parquet` (`kind` = `alt` / `note`), where it had preferred labels only.
  Term matching gets better without any change on your side.
- A **`SkosCollection` JSON** file whose concepts carry `altLabels`, `hiddenLabels` or
  `scopeNotes` in any shape other than `{"en": [{"id": "…", "value": "…"}]}` is rejected
  whole by alizarin. The emitter now **fails** on such a file, naming it and the collection
  (`vocabulary file …: collection <id> ("<label>") is not a valid SkosCollection (…)`), where
  it used to finish with that collection missing from the head and only a warning on stderr.
  The same goes for SKOS XML that does not parse and for JSON that is not a collection.
  *Since alizarin 2.0.0-alpha.167:* those shapes are read as labels (`{"en": ["…"]}`,
  `{"en": "…"}`, `{"en": {"id", "value"}}`). The emit still fails on a file alizarin cannot
  read, and on a label or note in a shape it would drop (`vocabulary file …: concept <id>:
  <field> cannot be read as labels or notes`); the message gives the file and alizarin's
  reason, and no longer the collection's label.
- The **`RdmCollection` JSON** form (`{"id", "name", "concepts": [{"id", "prefLabel",
  "altLabels", "scopeNote", "broader"}]}`) is **no longer read**: the emit fails and says to
  write SKOS XML or `SkosCollection` JSON instead. It was the way to get alternative labels
  and scope notes into a head before alizarin 153; the SKOS forms now carry them. Converted,
  a head is byte-identical except that a collection's own label row in
  `concept_labels.parquet` has `lang = 'en'` where the bare `name` gave `''`.
- **Hidden labels** (`skos:hiddenLabel`): *since alizarin 2.0.0-alpha.167 they are carried*,
  from SKOS XML and `SkosCollection` JSON, with the effect described here. As written for
  format 8: they are **not yet carried** from any input form, pending
  alizarin: 153 parses them (SKOS XML and `SkosCollection` JSON) but its concept cache, which
  the emitter writes labels from, has no field for them
  (`docs/alizarin-handoff-edtf-skos.md`, section 9). When an alizarin release carries them, a
  re-emitted head whose source states any will gain `kind = 'hidden'` rows in
  `concept_labels.parquet`: same columns as `alt`, `value_id` NULL, no format change, and a new
  snapshot id for that head only. A `hidden` row can already reach you from a labels-only
  overlay layer, so the rule holds today: **match against hidden labels, never display one**.
  If you pick a term's display label from the `concept_labels` view yourself, take `pref`, else
  `alt`, never `hidden` (a term with nothing else has no name; show its id). The MCP server
  does this: a guess equal to a hidden label resolves as through an alternative one and
  `matched` reads `hidden label "…"`; `label`, paths, facet buckets and `browse` listings never
  show one. The catalogue's `label` column, which facets and hydration read, never holds one.

## Also since: the unfiltered facet takes its base set from the entry table by default

Not a format change; no re-emit. For a facet request with no `where`, the native and HTTP readers
now take "every resource of the model" from the entry table (`resources_*.parquet`) whenever the
stack is made of full heads, and from the tiles otherwise (a tiered head, an offline slice, a
layer with no manifest, a head with tile-less resources). Same answers, far fewer bytes over
HTTP. `docs/design/facets.md` has the rule.

In the browser the compiler has to be told what the layers are, once per `Compiler`:

```js
import { Compiler, entryRowsSql } from 'ros-madair';
const layers = [];
for (const layer of stack) {                       // base first; skip a labels-only layer
  const sql = entryRowsSql(JSON.stringify(layer.resourcesFiles));   // undefined if it has none
  layers.push({
    manifest: layer.manifestText,                  // the manifest.json you verified; null if none
    entryRows: sql ? String((await conn.query(sql)).toArray()[0].n) : 0,
  });
}
const whyNot = compiler.setLayers(JSON.stringify(layers));   // undefined = the entry table is used
// then, as before, with the trailing argument omitted:
compiler.compileFacets(query, facets, cat, edges, cidx, ord, grid, hasResources, spatial);
```

| | |
|---|---|
| `Compiler.setLayers(layersJson)` → `string \| undefined` | new. One `{manifest, entryRows}` per layer. Returns why the entry table will NOT be used, or `undefined` |
| `Compiler.entryUniverse` (bool), `Compiler.entryUniverseRefusal` (string \| undefined) | new getters: what `compileFacets` will do with `entry_universe` omitted |
| `entryRowsSql(filesJson)` → `string \| undefined` | new. `SELECT count(*) … AS n` over one layer's `resources_*.parquet`; duckdb-wasm answers it from the footers |
| `compileFacets(…, entry_universe?)` | signature unchanged. Omitted: follows `setLayers` (and is `false`, as before, if that was never called). `true` / `false`: the override, as before |

Two things to know:

- **A page that never calls `setLayers` behaves exactly as before** (tile base set).
- **A page that registers an offline slice must call `setLayers`.** A slice's edge store holds
  the edges of its reference-grade resources, which have no tiles, so an unfiltered link facet
  over a slice over-counted (natively too; fixed where the reader knows it has a slice). With the
  layers given, the compiler keeps every facet store semijoined to the base set for such a stack.

## The MCP server

- `{"range": {"path": F, "from": A, "to": B}}`: unchanged shape, overlap semantics; `to` now
  reaches the END of B.
- `{"range": {"path": F, "in": X}}`: new, one value for both ends.
- `{"before": {"path": F, "value": X}}`, `{"after": {"path": F, "value": X}}`: new.
- `ordered` facets on a date field carry `"spans"`.

## Checked in a browser

`bench/wasm-browser` (headless Chromium, duckdb-wasm 1.33.1-dev57.0 = DuckDB v1.5.4, range
reads, files registered by name), against format 8 heads: **78 of 78 cases agree with the native
reader** — the 60 cases of the format 7 run, re-run on re-emitted heads, and 18 date cases on a
20,000-record head (`dated`, an `edtf` field with years, months, days, approximate years,
25-year intervals, seasons, open starts, open ends and a few sets) and on that head under an
overlay. The same 78 agree with `compileFacets(…, entry_universe = true)`. Cold cost of the date
cases, after the open (which reads the footers):

| case | single head: requests / KiB | base + overlay |
|---|--:|--:|
| range with overlap (March to June 1200) | 4 / 112 | 6 / 144 |
| in one year | 3 / 96 | 5 / 128 |
| a range only open-start values reach | 1 / 16 | 3 / 48 |
| a range only open-end values reach | 1 / 16 | 3 / 48 |
| `before` | 3 / 96 | 5 / 128 |
| `after` | 2 / 32 | 4 / 64 |
| date facet by century, no filter | 35 / 752 | 37 / 784 |
| date facet with a filter | 11 / 416 | 13 / 448 |

duckdb-wasm reads in 16 KiB blocks (every count above is a multiple), so these are fewer,
larger requests than native DuckDB with httpfs makes for the same statement (13 requests /
207 kB for an overlap on the larger 1M bench head). The range that only open values can match
is ONE request of one block: nothing is read for the closed rows, whose row groups are all
pruned on `q_lo` / `q_hi`, and the open rows' row group is found by `open_ends`.

## Added inside format 8 after the first format 8 heads: how a layer composes

`FORMAT_VERSION` is still 8 (unreleased). These are every on-disk and manifest change of
`feat/layer-compose-mode`; design, cases and limits are in `docs/design/layer-composition.md`.
The declaration is **provisional**: it may change before a release relies on it.

| where | change | who is affected |
|---|---|---|
| `manifest.json` | optional `compose: {"mode": "contribute", "single_nodegroups": […], "single_nested_nodegroups": […]}`. Written only by `--compose contribute`; absent = edit (today's rule). Covered by `snapshot_id` | a head emitted without the flag has the same manifest bytes as before |
| `text_<graphid>.parquet` | new last column `tile_id VARCHAR`. Set for a posting of a field whose nodegroup is cardinality-n or nested under a parent nodegroup, and then there is **one posting per (term, resource, field, tile)**, `tf` per tile; NULL (one posting per field, as before) for a top-level cardinality-1 nodegroup and for the descriptors | **every head with a text index gets new `text_*.parquet` bytes and a new `snapshot_id` on re-emit.** A head without a text index is byte-identical |
| slice `manifest.json` | optional `layers[i].compose`, the source layer's block. Absent = edit. Covered by the slice id | a slice of undeclared layers is unchanged |
| every other store | unchanged | |

What a consumer does:

- **Nothing, to keep today's behaviour.** Undeclared layers compose exactly as before, with one
  exception that is a behaviour change and not a format change: the native free function
  `hydrate_layers` now composes by the layers' declarations like the query views. For a stack of
  undeclared layers it therefore renders the topmost layer's tiles of a nodegroup, where it used
  to render the union of the layers' tiles (alizarin's composition). To keep the union, emit the
  upper layer with `--compose contribute`.
- **To have an overlay ADD to the layers below** (alizarin's `composeResourceLayers` result at
  read time): emit it with `--compose contribute`. Re-emit the layers BELOW it with this
  emitter too if they have a text index: without the `tile_id` column their text is hidden by
  `(resource, nodegroup)` under the contributing layer, as under an edit layer.
- **Own SQL over `text_*.parquet`**: a field can now have several rows per (term, resource) —
  one per tile. Sum `tf` over them (`GROUP BY resource_id, nodegroup_id, node_id`); `dl` is the
  same on each. `SELECT DISTINCT resource_id` filters need no change.
- **The wasm package** has a new class, `LayerStack(layersJson)`: `prepareSql` (a JSON array of
  statements to run first, usually `[]`) and `viewsSql` (the `CREATE VIEW` statements for
  `tiles`, `edges`, `edges_rev`, `concept_index`, `ordered_index`, `grid`, `resources`). A page
  with more than one layer no longer writes those views itself, and must not if any layer may
  be contributing. Each layer object takes `compose` (the layer's `manifest.compose`, verbatim
  or absent). `TextIndex` takes the same `compose` key and has `tileIdSql(i)` (one row:
  `has_column`, `any_set`) / `setTileId(i, hasColumn, anySet)` (run once per layer with a text
  store, before `viewSql` and before compiling a search) and `prepareSql`. A page that
  passes no `compose` gets the edit views it always got.
- **A reader or package built before this** ignores `compose` and composes a contributing layer
  as an edit layer, silently. Do not mix.

Cost, measured (`rm-bench-data/layer-compose/`, a machine under other load; see the design
note for what was not measured):

- a head with no text index: byte-identical;
- `text_<graphid>.parquet`: +0.03% where every text field is in a top-level cardinality-1
  nodegroup (Zipf corpus, 9.71M postings: 69,536,855 → 69,557,660 bytes); about 5.7 bytes per
  posting where a tile id is written — +79% of the text store if every posting has one;
- text queries: no measurable change unless a store has tile ids set or a layer contributes;
  then the ranked search sums postings per field, +35–40% on a term with tens of thousands of
  postings (27.5 → 38.3 ms); the `Text` filter is unchanged;
- a contributing overlay against an edit overlay of the same data (1M-edge corpus, 1000
  Buildings overlaid): counts and facets 0.5 to 9 ms slower (bbox count 8.4 → 11.3 ms; concept
  facet over all Buildings 27.9 → 31.2 ms); the per-resource tile read the same.
- **in a browser, a contributing overlay costs bytes**: every scan of a lower layer's store
  also reads its tile-id column, the least compressible one. On the 7 MB mixed head (Chromium,
  range reads, cold): an unfiltered concept facet 704 KB → 5,239 KB, a date range 144 KB →
  510 KB, a ranked search 450 KB → 478 KB; open is unchanged (86 requests, 212 KB). If the
  overlay only ever needs alizarin's result and bytes matter, compose before emit instead.

## Added inside format 8: a tier cuts the links into a model it excludes

Only for a publisher of TIERED heads (`--tier … --exclude-model …`). No `FORMAT_VERSION` change,
no schema change: a format 8 reader opens a head emitted either way.

**What was wrong.** A tier that excluded a model but kept a field of another model that links to
it left the target's bare record id in the tiered head: in the kept tile's `data`, in `edges_*`
and `redges_*`, and in what is derived from them (a "target not in this head" row of
`summary.parquet`, a bucket of a link facet, `{"id": …, "unreadable": true}` in the MCP `scene`).
No name or text of the excluded record, but its id and the fact of the link.

**What the emitter does now.** It removes a kept link field's VALUES whose target is known, at
emit, to be a record of an excluded model:

- the target is a record of the emitter's input whose model is excluded; or
- every target model the field declares (`config.graphs`) is excluded, in which case every value
  of the field goes and `tier-graph` removes the field from the model file.

A list keeps its other values. A tile left with no value is not written (unless another tile is
its child). A descriptor whose template names the field is dropped for the records that lost a
value. `manifest.tier.links_cut` is `true` on a head cut this way.

**What it does not do.** A link whose target is NOT a record of the input, under a field that
declares no target models or at least one kept model, stays: the emitter cannot know that
record's model and does not guess. A link to a record dropped by `--include-resources` (a
record of a kept model) stays too, as before. If such a field must not be published, exclude its
nodegroup.

**You must re-emit a tiered head that excludes a model.** A head emitted before this has no
`manifest.tier.links_cut` and may hold those ids. It cannot be patched: the tile store, both edge
stores, the summary and every hash in the manifest change, and with them the `snapshot_id` and
any signature. Check after re-emitting: `manifest.tier.links_cut === true`, and search the head
for the id of one record of the excluded model (raw bytes AND decoded Parquet rows; the stores
are compressed). A tier that excludes only nodegroups or resources is byte-identical to before
and needs nothing.

**What changes for a consumer of such a head.**

- A link field into the excluded model has no such values: no facet bucket, no `has_link` match,
  no `handler: {"id": …}` in a hydrated record, no `unreadable` entry in a `scene`. A UI that drew
  "linked to something you cannot see" from the bare id no longer has anything to draw; if you
  want that affordance, it now has to come from a field the publisher keeps for it.
- Asking for the excluded model itself is still refused by name
  (`denied: model '<graph id>' is out of scope for this tier (excluded model)`); asking about the
  link field is not an error, it is empty.
- `summary.parquet` of the tiered head has no row for a field whose every link was cut.
- **A stack with a full head under the tiered one** (native reader, MCP server): the layered
  reader applies the same cut to what the full layer holds — the composed `edges` / `edges_rev`
  views, `resource_tiles`, `resource_tiles_many`, `hydrate`, `render_summaries`, the relationship
  summary — keyed on the excluded model's records that the stack's entry tables hold. It does
  not rewrite the `data` / `render_summary` text for SQL you run yourself over the `tiles`,
  `resources` or `grid` views.
- **In a browser** nothing enforces a tier (`ros-madair-wasm` never has): a page is protected by
  what the head it loads does not contain. Do not stack a full head under a tiered one in a page
  that must not show the full head's content; that was true before and is unchanged.

**The Python module** (`ros-madair-python`) now opens through the same gated opener as every
other reader: `Reader(dir_or_list, pinned_signers=None)`. A format 7 head and a signed head that
does not match its manifest are refused at construction, tier exclusions apply (an excluded field
or model raises `ValueError` naming it), a list of directories is a stack (base first), and
`Reader.layer_trust()` reports what was opened. A `bbox` is answered as before (exactly where
DuckDB's `spatial` extension loads, by bounding-box overlap where it does not).

## Added inside format 8 with alizarin 2.0.0-alpha.168: `linked-text` fields

*Unreleased: on the branch `feat/extend-term-field`, not in 0.1.0-alpha.35.*

A `linked-text` field (alizarin's extension: text holding links to records,
`[[model/key|label]]`, and embeds of the record's own fields, `{{#.field}}`) is read as follows.

- **Its links are edges.** Each `[[model/key]]` whose model the field's config maps
  (`config.models`, slug to graph id) is an edge from the record to that target, in
  `edges_<graphid>.parquet` and its reverse, exactly as a `resource-instance` field's value is.
  The emitter's test checks the edge row. The readers that work from edges (a filter on the
  field by a target record, a `cited_by` walk, the relationship summary) were not each tested
  on such a field. The target's id is alizarin's: UUIDv5 of the key under the namespace for
  `resource/<graph id>`.
- **A bare `[[Name]]` is words, not a link.** Alizarin resolves no names (decided 30 Dec 2026).
  It makes no edge. A consumer that wants the link writes `[[model/key|Name]]` before emitting.
- **Its words are indexed as its search form.** With the text index on, a link contributes its
  label (else its key) and an embed contributes nothing. The link's `model/key` and an embed's
  path are not terms of the field. A text filter on the field works as on a `string` field.
- **The head declares the handler** (`handlers[]`: `linked-text`, provider
  `alizarin-linked-text-core`) only when a model has such a field. A reader built before this
  refuses such a head by name; every other head's manifest is unchanged.
- **The rendered node is not a field.** A model CSV row of `linked-text` brings a transient node,
  alias `@<alias>`, that only alizarin's display fills. It never has a value: it is left out of
  the model catalogue, the text index's field list and the MCP server's field lists.
- **Under a tier that leaves records out, the field is refused** (excluded models, or a list of
  included records). Its text names its targets and a tier does not cut inside text, so a kept
  text could name a record the tier leaves out. Exclude the field's nodegroup, or emit the model
  untiered. A tier that only cuts fields accepts it. Rendered text declared in `stored` mode is
  refused under any tier, as before.
- **The MCP server does not write it.** `remember` refuses a `linked-text` field as a datatype
  whose tile form it has not been checked against. Reading one through the server is untested.

## Checklist

1. Re-emit with the format 8 binary; read its stderr for unindexed values. Compare
   `manifest.format_version` with 8.
2. Upgrade the wasm package and crates to the same release.
3. `ordered_index`: if the view lists columns, replace `q_ordered` with
   `q_lo, q_hi, approximate, uncertain, open_ends`.
4. Rows of your own that are unioned into `ordered_index` (cairn-world's `draft_ordered`, written
   in `store.mjs`): the table needs
   `q_lo BIGINT, q_hi BIGINT, approximate BOOLEAN, uncertain BOOLEAN, open_ends TINYINT`. A number
   is `q_lo = q_hi = the fixed-point value` (what `q_ordered` held), both flags false,
   `open_ends` 0. A dated value is what alizarin's `quantizeEdtf` binding returns (wasm and NAPI
   from 2.0.0-alpha.153, by alizarin's release note; not run here): `lower` → `q_lo`, `upper` → `q_hi` (null for an open end), the two flags,
   and `open_ends` = (lower is null ? 1 : 0) + (upper is null ? 2 : 0). The order of such rows
   does not matter for correctness; `open_ends` must be right, or an open-ended draft value is
   not found.
5. For every range you build on a date field: `hi` from `quantizeOrdered(…, "upper")`.
6. Replace any "before" / "after" you built from an open-ended `range` with the new leaves, if
   you meant "wholly before / after".
7. Hand-written SQL: `q_ordered` → the two-branch overlap above.
8. Facet UI: handle `spans`.
9. Read `date_coverage` and surface `unindexed`.
10. If you publish a tiered head that excludes a model: re-emit it, and check
    `manifest.tier.links_cut` and that an excluded record's id is nowhere in it (above).

## Not verified

As the format 7 note lists (Firefox, WebKit, a real CDN, cairn-world's own build, which was
read and not run), and for this step: the page's own draft rows in the new shape; a tiered or
signed head in the browser. For the link cut: the stacked read side over HTTP (`open_http_layers`
takes the same code path as the local opener, but the remote tests are `#[ignore]`d and were not
run); a corpus with an extension link datatype; the cost of the extra id pass and of the
open-time id table on a large corpus.
