# Browser harness: the wasm package with duckdb-wasm over HTTP

Runs the `ros-madair` wasm package (the compiler) with duckdb-wasm in a headless browser,
against heads served by a range-capable server that logs every request, and checks each answer
against the native reader's for the same head.

What it covers: `Compiler.compile` with a `text` filter, `Compiler.compileSearch`,
`TextIndex` (`viewSql`, `footerSql`, `addFooters`, `gaps`, `refusal`, `require`, `stats`),
`Compiler.compileFacets` / `FacetPlan.sql` / `FacetPlan.assemble`, `Compiler.setLayers` /
`entryRowsSql` (the base set of an unfiltered facet), `Compiler.quantizeOrdered`
(with its format 8 `end`), date `range` / `before` / `after` conditions,
`conceptLabelsViewSql`, `tokenize`, `textTokenizerId`, and `LayerStack` (`prepareSql`,
`viewsSql`: every layered view of the structured stores, by each layer's declared mode) with
`TextIndex`'s `compose` / `tileIdSql` / `setTileId` / `prepareSql`.

| file | |
|---|---|
| `cases.json` | the cases, read by the page and by the native example |
| `page/harness.js`, `page/index.html` | the page: opens a dataset in a new duckdb-wasm database, answers one case |
| `run.mjs` | bundles the page, serves the site (`bench/multihop/range_log_server.py`), drives the browser, compares, writes results |
| `crates/ros-madair-duck/examples/wasm_browser_native.rs` | the native reader's answers (`DuckReader::open_layers`, public API) |
| `gen_mixed.py` | emit input for the "mixed" head and its overlay |
| `make_site.sh` | lays out the served directory (symlinks) |
| `bloom_reads.mjs` | which requests of a run fetched Parquet Bloom filters |
| `schema_dump.mjs`, `sql_diff.mjs` | what two emitters / two packages do differently (format 6 vs 7) |
| `results/` | the runs below |

## Read this before pointing duckdb-wasm at a head

Two settings of the page, not of Rós Madair, decide what every query costs. Both were measured
here, at duckdb-wasm 1.32.0 (DuckDB v1.4.3) and 1.33.1-dev57.0 (v1.5.4), on the 148 MB Zipf head.

**1. duckdb-wasm downloads every file whole unless told not to.** With no `db.open(…)` call, the
first statement that touches an HTTP file fetches all of it with one `GET` and no `Range` header:

```js
const db = new duckdb.AsyncDuckDB(logger, worker);
await db.instantiate(wasmUrl);
await db.open({ filesystem: { forceFullHTTPReads: false } });   // without this: whole files
```

| Zipf head (8 files, 148,031,271 bytes) | requests | bytes |
|---|--:|--:|
| open, duckdb-wasm's defaults | 8 | 148,031,271 (all of it) |
| open, `forceFullHTTPReads: false` | 34 | 559,910 |
| then a rare-term search, `forceFullHTTPReads: false` | 3 | 344,064 |
| then that search, defaults | 0 | 0 (it is all in memory) |

On loopback the whole-file open is the quicker one (1.1–1.3 s against 1.6 s); over a network it
is 148 MB before the first answer. A site whose files are all small may want the default — then
say so on purpose.

**2. Name files with `registerFileURL`, not by URL in the SQL.** Both range-read, but with
`read_parquet('https://…')` every statement issues a `HEAD` for each file it touches, warm runs
included: 3 to 9 extra requests per search here, where the registered name
(`db.registerFileURL(name, url, duckdb.DuckDBDataProtocol.HTTP, false)`) issues none.

## Heads

| dataset | layers | size | what it is for |
|---|---|--:|---|
| `zipf` | `text-1M/zipf-head` | 141 MiB | 250,000 documents with a text index (`bench/text/gen_text_corpus.py`): search over a large file |
| `aat` | `labels-aat/head` | 1.5 MiB | 5,563 Getty AAT concepts in two collections, 2,000 records: roll-up, labels |
| `aat2` | `aat` + `labels-aat/overlay-synonyms` | | a labels-only overlay: one preferred label replaced, 556 hidden labels added |
| `mixed` | `mixed-base` | 7.0 MiB | 20,000 Sites and 40 Parishes with a concept hierarchy labelled in English and Irish, dates (`built`, full days; `dated`, an `edtf` field of years, months, days, approximate years, 25-year intervals, seasons, open starts, open ends and a few unreadable sets), links and a text index on `title`: every facet kind on one corpus |
| `mixed2` | `mixed-base` + `mixed-overlay` | | 200 Sites re-emitted, 50 added |
| `mixed2c` | `mixed-base` + `mixed-overlay-contrib` | | the same overlay emitted `--compose contribute`: composed by tile (`docs/design/layer-composition.md`) |
| `mixed-gap` | `mixed-base` + `mixed-overlay-notext` | | the same overlay emitted without a text index |
| `mixed-notes` | `mixed-base` + `mixed-overlay-notes` | | the same overlay with `notes` indexed too, over a base that indexes `title` only |

The first two come from `rm-bench-data` (`bench/text`, `bench/terms`; the AAT head's input is
written by `bench/terms/aat_to_head_input.py`); `gen_mixed.py` makes the rest. Both write their
vocabulary as `SkosCollection` JSON.

## Running it

Nothing is installed. `--tools` is any `node_modules` that has `playwright`, `esbuild` and (for
`bloom_reads.mjs` / `schema_dump.mjs`) `@duckdb/node-api`, with Chromium already in Playwright's
cache; `--duckdb-wasm` is an installed `@duckdb/duckdb-wasm`. Cargo with `-j2`, output to a log.

```sh
REPO=$PWD                                  # the repository root
DATA=/path/to/rm-bench-data                # holds text-1M/ and labels-aat/
WORK=$DATA/wasm-browser                    # scratch
TOOLS=/path/to/cairn-world/node_modules    # playwright 1.64.0, esbuild 0.28.2, @duckdb/node-api
DUCKDB=/path/to/node_modules/@duckdb/duckdb-wasm

# 1. the wasm package, as .github/workflows/release.yml builds it
wasm-pack build crates/ros-madair-wasm --target web --release --no-opt --out-dir pkg -- -j2 > $WORK/wasm-pack.log 2>&1

# 2. the emitter and the native example
cargo build --release -j2 -p ros-madair-emit > $WORK/build-emit.log 2>&1
cargo build --release -j2 -p ros-madair-duck --example wasm_browser_native > $WORK/build-native.log 2>&1

# 3. the mixed heads
python3 -I bench/wasm-browser/gen_mixed.py $WORK/mixed-input
E=target/release/ros-madair-emit
$E $WORK/mixed-input/base    $WORK/mixed-base           --base-uri https://example.org/ --text-fields title
$E $WORK/mixed-input/overlay $WORK/mixed-overlay        --base-uri https://example.org/ --text-fields title
$E $WORK/mixed-input/overlay $WORK/mixed-overlay-contrib --base-uri https://example.org/ --text-fields title --compose contribute
$E $WORK/mixed-input/overlay $WORK/mixed-overlay-notext --base-uri https://example.org/
$E $WORK/mixed-input/overlay $WORK/mixed-overlay-notes  --base-uri https://example.org/ --text-fields title,notes

# 4. the served directory, and the native answers
bench/wasm-browser/make_site.sh $WORK/site $DATA $WORK
target/release/examples/wasm_browser_native $WORK/site bench/wasm-browser/cases.json $WORK/native.json

# 5. the browser
node bench/wasm-browser/run.mjs --site $WORK/site --tools $TOOLS --duckdb-wasm $DUCKDB \
     --native $WORK/native.json --out $WORK/results --label chromium-duckdb-1.5.4
```

`run.mjs` exits 1 if any case disagrees. Options: `--only <text>` (cases whose id contains it),
`--http default` (duckdb-wasm's own HTTP settings instead of `forceFullHTTPReads: false`),
`--files url` (name files to DuckDB by URL instead of `registerFileURL`), `--facet-base
auto|tiles|entry` (where an unfiltered facet takes its base set from; below),
`--no-metadata-cache`, `--port`, `--browser`.

`--facet-base auto` is the default and is what a page should do: after building its views the
page fetches each layer's `manifest.json`, counts the layer's entry rows
(`entryRowsSql(files)`, one `count(*)` answered from the Parquet footers) and hands both to
`Compiler.setLayers`; `compileFacets` is then called with its trailing `entry_universe` omitted
and the compiler decides — the entry table for a stack of full heads, the tiles otherwise. Those
requests are in the case's `open` phase. `tiles` and `entry` skip `setLayers` and pass
`entry_universe` as `false` / `true`: the two overrides, and `tiles` is what every run before
this flag existed measured. (`--entry-universe` is still accepted, as `--facet-base entry`.)

DuckDB's Parquet reader is an extension in duckdb-wasm. The page looks for it under
`<site>/ext`; if it is not there `run.mjs` fetches it once from `extensions.duckdb.org` into
that directory, says so, and reruns the case. For these runs that was
`v1.5.4/wasm_eh/parquet.duckdb_extension.wasm` (3,218,307 bytes); the v1.4.3 one (3,045,039
bytes) was copied from cairn-world's cache.

Then, for the Bloom filter question and the format comparison:

```sh
node bench/wasm-browser/bloom_reads.mjs --site $WORK/site --tools $TOOLS --results $WORK/results/detail-chromium-duckdb-1.5.4.json
node bench/wasm-browser/schema_dump.mjs --tools $TOOLS <head dir>
node bench/wasm-browser/sql_diff.mjs <old pkg dir> crates/ros-madair-wasm/pkg $WORK/mixed-input/base/graphs \
     $DATA/1M/input/graphs/building.json footprint
```

## How a case is run and compared

Each case gets a new duckdb-wasm database (a new worker), so nothing is cached from the case
before it. `open` registers the dataset's files, creates the views and reads the text footers;
`cold` is the first run of the case's statement; `warm` is the best of three more in the same
database (Parquet metadata cache on, as cairn-world sets it). The page marks each phase on the
server (`/__mark/…`), and requests and bytes are counted from the server's log, for the heads'
files only. The server sends `Cache-Control: no-store`.

The native example opens the same directories with `DuckReader::open_layers` and answers through
`search`, `resolve_ids_linked`, `facet_counts_linked`, `vocabulary`, `text_stats` and
`text_unindexed`. A search passes when the hits are the same resources in the same order with
scores within 1e-9; ids, facet results (with the quantized boundaries), label rows and text
statistics must be equal; a refusal must be a refusal on both sides; and the fields a layer's
text store lacks (`searchGaps` / `textGaps` in the page, `unindexed_fields` / `text_field_gaps`
natively) must be the same list. A case's `expect` adds what it is there to show (a refusal and
what it says, gaps, two languages, a particular label).

The page composes every layered view with the package: the structured stores with
`LayerStack`, `text_index` with `TextIndex`, `concept_labels` with `conceptLabelsViewSql`, each
given the layer's `compose` block (`run.mjs` reads it from the layer's `manifest.json` into
`site.json`). (Until the fourth pass the page carried its own port of the native reader's
`shadow_set_union` / `shadow_set_union_under` for the structured stores.) It still reads the
topmost layer's concept catalogue, which is only right because the two mixed layers' catalogues
are identical: the catalogue banding of the native reader is not SQL text and is not exported.

## Results, fifth pass: the entry table is the default for a full head

`results/facet-default/`. An unfiltered facet now takes its base set from the entry table
without being asked, wherever the stack is made of full heads (`docs/design/facets.md` has the
rule; `--facet-base` above is how the harness exercises it). Same browser and duckdb-wasm
(1.33.1-dev57.0 = DuckDB v1.5.4), range reads, files registered by name, the 78 cases of the
format 8 pass (measured before the fourth pass's 22 layer-composition cases were merged in; see
the end of this section for the 100), format 8 heads re-emitted by this tree (the Zipf head as it was; the AAT and mixed
heads from `SkosCollection` JSON input, which changes one `concept_labels` row per collection and
nothing a case reads).

| run | `--facet-base` | what the page does | cases agreeing with native |
|---|---|---|--:|
| `results-facet-default-tiles` | `tiles` | `compileFacets(…, false)`: every run before this pass | 78 of 78 |
| `results-facet-default-auto` | `auto` (the default) | `setLayers`, then `compileFacets(…)` with the argument omitted | 78 of 78 |
| `results-facet-default-entry` | `entry` | `compileFacets(…, true)`: the override | 78 of 78 |
| `results-merged-auto` | `auto` | the same, on the tree merged with the fourth pass (100 cases) | 100 of 100 |

In `auto` the compiler chose the entry table for all seven datasets, including `aat2`, whose
second layer is a labels-only overlay with no manifest (left out of the rule: it holds none of
the stores a facet reads). Cold, from the server log (ms on a laptop that other builds were
using; requests and bytes are exact):

| unfiltered facet | `tiles` (before): ms, requests, KiB | `auto` (after): ms, requests, KiB |
|---|--:|--:|
| zipf / concept facet, all 250,000 documents | 9886, 339, 11376 | 3023, 95, 3056 |
| mixed / concept facet, roll-up | 1442, 34, 688 | 294, 7, 208 |
| mixed / concept facet, own values | 1600, 34, 688 | 291, 7, 208 |
| mixed / concept facet, roll-up under Medieval | 1596, 34, 688 | 319, 7, 208 |
| mixed / ordered facet (`built`) | 1581, 36, 768 | 340, 9, 288 |
| mixed / ordered facet (`dated`, by century) | 1524, 35, 752 | 306, 8, 272 |
| mixed / link facet, top 10 | 1545, 36, 720 | 364, 9, 240 |
| mixed / model facet | 1427, 32, 628 | 202, 5, 196 |
| mixed + overlay / concept facet, roll-up | 1572, 35, 704 | 411, 11, 388 |
| mixed + overlay / ordered facet (`dated`, by century) | 1616, 37, 784 | 459, 13, 468 |
| mixed + overlay / link facet, top 10 | 1589, 37, 736 | 529, 13, 420 |
| mixed + overlay / model facet | 1502, 33, 644 | 213, 5, 196 |
| aat / concept facet, roll-up (1.5 MiB head) | 819, 9, 478 | 574, 8, 462 |
| aat + synonyms / concept facet, roll-up | 540, 9, 478 | 561, 8, 462 |

- `auto` and `entry` issue the same requests and bytes for every case: the default now is what
  the override was.
- A facet with a `where` is the same statement in all three runs (zipf concept + text filter:
  71 requests, 2912 KiB; mixed 4 facets + filters: 22, 804).
- What `auto` costs at open: one request per layer for `manifest.json` (a page that verifies its
  heads has it already) and no further one for the entry-row counts, whose footers the view
  creation had read: zipf 34 → 35 requests (547 → 549 KiB), mixed 59 → 60, mixed + overlay 86 → 88.

Natively (`facet_bench`, 8 threads, p50 of 20 warm runs, best of 2 runs at 1M and 3 at 10M,
on format 8 heads of the two multihop corpora; other builds were running, and single runs of
the 10M cases varied by up to 40%; `results/facet-default/facet_bench-*.txt`):

| unfiltered case | 1M: reference / tiles base (before) / default (after) ms | 10M: reference / tiles base (before) / default (after) ms |
|---|--:|--:|
| role / all Buildings | 26.3 / 14.0 / 11.0 | 152.3 / 100.5 / 75.1 |
| keyholder top 10 / all Buildings | 41.2 / 35.5 / 32.4 | 350.5 / 298.1 / 271.8 |
| member_of top 10 / all Persons | 24.0 / 17.5 / 15.9 | 215.4 / 153.0 / 120.1 |
| role + keyholder top 10, one request | 51.4 / 41.2 / 37.6 | 459.7 / 375.1 / 349.4 |

"tiles base" is `DuckReader::facet_counts_from_tiles`, which is what `facet_counts` ran before
this pass; "default" is `facet_counts` now (the reader chose the entry table on both heads);
"reference" is `facet_counts_reference_plan`. All gave the same answers. The filtered cases are
one statement under every plan and did not move (role in a bbox of 10,000 Buildings at 10M:
37.7 / 38.5 / 37.9).

**After the merge with the fourth pass** (`results-merged-auto`): the 100 cases, every head
re-emitted by the merged tree (per-tile text postings; `mixed-overlay-contrib` with `--compose
contribute`), `--facet-base auto`: **100 of 100 agree with the native reader**, and the compiler
chose the entry table for all eight datasets, the contributing stack included (entry rows are
keyed by resource alone, so the mode does not enter the rule). The requests are those of the
table above (zipf 95 / 3056 KiB; mixed roll-up 7 / 208; mixed + overlay 11 / 388). Over the
contributing overlay an unfiltered concept facet is 15 requests / 1009 KiB, where the fourth
pass, with the tile base, measured 16 / 5,239: the tile-id column it fetched for the base set is
no longer read. Only `auto` was run on the merged tree; the three-way comparison is the one
above.

## Results, fourth pass: layers that declare how they compose

`results/layer-compose/`, on `feat/layer-compose-mode`. Heads re-emitted with this branch's
emitter (the text stores gain `tile_id`), under `rm-bench-data/layer-compose/wasm/`; the AAT
head is the third pass's. Same browser, duckdb-wasm 1.33.1-dev57.0 (DuckDB v1.5.4), range reads,
registered names. Package: `ros_madair_wasm_bg.wasm` 2,015,497 bytes.

| run | what | cases agreeing with native |
|---|---|--:|
| `results-layer-compose` | the 78 cases of the third pass, with every layered view now built by `LayerStack`; and the 22 `mixed+overlay/` cases again over `mixed2c`, whose overlay is contributing | 100 of 100 |

What a contributing overlay costs here, the first (cold) run of a case, requests and KB
(`mixed+overlay/` against `mixed+contributing overlay/`, the same overlay data):

| case | edit overlay | contributing overlay |
|---|--:|--:|
| open | 86, 212 | 86, 212 |
| concept facet, all Sites | 35, 704 | 16, 5239 |
| ordered facet (date boundaries) | 38, 800 | 19, 6313 |
| link facet (parish, top 10) | 37, 736 | 16, 5312 |
| concept facet + text filter | 10, 544 | 14, 1165 |
| 4 facets + text AND concept filter | 24, 836 | 34, 3659 |
| date range, overlap | 6, 144 | 9, 510 |
| date in one year | 5, 128 | 7, 207 |
| search, 2 terms | 5, 450 | 7, 478 |
| all 22 cases, bytes | 8.5 MB | 47.8 MB |
| all 22 cases, warm ms | 835 | 915 |

A contributing layer makes each scan of the base read the base store's tile-id column to
anti-join it, and that column (a unique UUID per row) is most of `tiles_*.parquet` in this head:
the unfiltered facets fetch that file whole. The warm times are about equal. See
`docs/design/layer-composition.md`, "What it costs".

What the new cases show: a page that builds its views from `LayerStack.viewsSql` and
`TextIndex.viewSql`, passing each layer's `manifest.compose`, answers a stack with a
contributing overlay as `DuckReader::open_layers` does — ids, ranked hits and scores, every
facet kind, the date conditions. What they do not show: the mixed overlay restates its tiles
under the base's tile ids, so the contributing stack's ANSWERS equal the edit stack's (the
statements differ: tile-keyed anti-joins); a contributing overlay that appends tiles under new
ids, and one with nested cardinality-1 nodegroups (`prepareSql` not empty), are covered by the
native tests (`crates/ros-madair-duck/tests/layer_composition.rs`) and not in a browser.

## Results, third pass: format 8 (dates as intervals)

`results/format8/`, on `feat/date-intervals` merged with `feat/multihop` a4c5326. Every head
re-emitted at format 8 with alizarin 153 (copies under `rm-bench-data/wasm-browser/f8/`; the
format 7 heads elsewhere were not touched), the mixed corpus with its new `dated` field. Same
browser, duckdb-wasm 1.33.1-dev57.0 (DuckDB v1.5.4), range reads, registered names. Package:
`ros_madair_wasm_bg.wasm` 1,964,327 bytes.

| run | what | cases agreeing with native |
|---|---|--:|
| `results-format8` | the 60 cases of the second pass and 18 date cases | 78 of 78 |
| `results-format8-entry` | the same with `--entry-universe` | 78 of 78 |

The date cases (`cases.json`: a case's `date` is a condition as a person would say it; the page
turns it into keys with `quantizeOrdered(model, alias, raw[, "upper"])`, the native example with
`quantize_ordered_bounds`). Cold, after the open; requests / KiB of the heads' files:

| case | ids or total | `mixed` | `mixed` + overlay |
|---|--:|--:|--:|
| range with overlap, March to June 1200 (years, seasons and intervals covering it) | 443 / 445 | 4 / 112 | 6 / 144 |
| in one year (1450) | 310 | 3 / 96 | 5 / 128 |
| 0300 to 0400, before every closed value: only open starts match | 444 / 446 | 1 / 16 | 3 / 48 |
| 2100, after every closed value: only open ends match | 223 | 1 / 16 | 3 / 48 |
| an interval as the endpoint (`1000/1100`) | 1598 / 1602 | 4 / 112 | 6 / 144 |
| `before` 0700 | 1200 / 1116 | 3 / 96 | 5 / 128 |
| `after` 1900 | 1156 / 1158 | 2 / 32 | 4 / 64 |
| facet `dated` by century, no filter (counts sum to more than the records: `spans`) | 20000 / 20050 | 35 / 752 | 37 / 784 |
| … with `--entry-universe` | | 8 / 272 | 13 / 467 |
| facet `dated`, quarter centuries, with a concept filter | 6818 / 6881 | 11 / 416 | 13 / 448 |

- The open-ended values are found over HTTP, and cheaply: the range only open starts can match
  is one 16 KiB request on the single head. The closed-rows branch of the overlap reads nothing
  (every row group pruned on `q_lo` / `q_hi`) and the open-rows branch goes to the row group
  `open_ends` points at.
- duckdb-wasm reads in 16 KiB blocks, so its request counts are lower than native DuckDB's with
  httpfs for the same statement (measured natively on the 1M bench head: 13 requests, 207 kB
  for a two-branch overlap).
- The page's own port of the layered views needed no change: it selects `*` from each layer's
  ordered store, so the format 8 columns ride along. A page that lists the columns must list
  the new ones (`docs/consumer-handoff-format8.md`).
- The 60 earlier cases agree as before on the re-emitted heads. The Zipf head's text store now
  carries `rm.text.fields` (it is no longer "a store written before" that key), so the case of
  that name is answered from the key; both sides still agree.

## Results, second pass: field refusal and the unfiltered facet

`results/pass2/`, on the tree after `fede43b` with the two changes below, 60 cases (the 53 of the
first pass and 7 for fields the text index does not cover). Same browser, duckdb-wasm
1.33.1-dev57.0, range reads; the mixed heads re-emitted (their text stores now carry
`rm.text.fields`; no other file changed by a byte), the Zipf and AAT heads as they were.

| run | what | cases agreeing with native |
|---|---|--:|
| `results-before` | `fede43b` as merged, the first pass's 53 cases | 53 of 53 |
| `results-after-tiles` | this branch, `compileFacets` as before (`entry_universe` not passed) | 60 of 60 |
| `results-after-entry` | this branch, `--entry-universe` | 60 of 60 |

Package: `ros_madair_wasm_bg.wasm` 1,943,963 bytes (gzip -9: 653,436), +37 KB on the first pass.

**A text request restricted to fields the index does not cover.** `mixed-base` indexes `title`,
not `notes`:

| case | before | after (native and browser alike) |
|---|---|---|
| search, `fields: ["notes"]` | 0 hits, no refusal | refused: `text search refused: 'notes' is not in the text index of any layer, so restricting the search to it could match nothing. Indexed: {"descriptor": "description"}, {"descriptor": "name"}, 'title'. To search it, re-emit the head with --text-fields notes (or --text-all-strings).` |
| `compile` of `{"text": {"query": "cairn", "fields": ["notes"]}}` | compiles; 0 ids | `Compiler.textGaps(query, index)` throws the same message (`compile` itself does not see the index) |
| facet over `{"not": {"text": {…, "fields": ["notes"]}}}` | counts every record (the `not` excluded nothing) | refused |
| search, `fields: ["title", "notes"]` | 20 hits | 20 hits, and `searchGaps` = `[{"layer": 0, "store": "<Site>", "field": "notes"}]` |
| search, `fields: ["notes"]`, base + an overlay that does index `notes` | 20 hits (the overlay's) | 20 hits, gap `[{"layer": 0, …, "field": "notes"}]`: the base's notes were not searched |
| search, `fields: ["nonesuch"]` | `search: unknown field alias 'nonesuch'` | the same: "no such field" stays its own error |
| Zipf (a store written before `rm.text.fields`), `fields: ["body"]` / the `description` descriptor, which no record has | 20 hits / 0 hits | the same, no refusal: an old store is read as indexing the descriptors and the fields its statistics list |

**An unfiltered facet.** Cold, from the server log (ms on a loaded laptop):

| case | before: ms, requests, KiB | after, `tiles` base | after, `entry_universe` |
|---|--:|--:|--:|
| zipf / concept facet, all 250,000 documents | 9948, 339, 11376 | 9985, 339, 11376 | 2864, 95, 3056 |
| mixed / concept facet, roll-up | 1229, 35, 992 | 1221, 35, 992 | 288, 7, 208 |
| mixed / concept facet, own values | 1227, 35, 992 | 1208, 35, 992 | 269, 7, 208 |
| mixed / ordered facet | 1227, 35, 992 | 1217, 35, 992 | 264, 7, 208 |
| mixed / link facet, top 10 | 1306, 37, 1024 | 1297, 37, 1024 | 347, 9, 240 |
| mixed / model facet | 1182, 33, 931 | 1161, 33, 931 | 175, 5, 195 |
| mixed + overlay / concept facet, roll-up | 1296, 36, 1008 | 1302, 36, 1008 | 371, 11, 387 |
| mixed + overlay / model facet | 1258, 34, 947 | 1248, 34, 947 | 212, 5, 195 |
| aat / concept facet, roll-up (1.5 MiB head) | 473, 7, 438 | 541, 9, 477 | 470, 8, 461 |
| zipf / concept facet + text filter | 1808, 71, 2912 | 1792, 71, 2912 | 1776, 71, 2912 |
| mixed / 4 facets + filters | 614, 20, 723 | 632, 20, 723 | 628, 20, 723 |

What changed, and what did not:

- With no `where`, the facet stores are now read without the semijoin to the base set (always;
  same answers). Over HTTP that alone saves nothing: the base set is still needed for the
  `total`, and reading it from `tiles` is the 277 requests. On the tiny AAT head the stores'
  columns are read in another order, which costs two more small requests.
- With `entry_universe` the base set is the entry table's `graph_id`, counted without building a
  list of ids: the Zipf case drops to 95 requests (62 of them the concept store itself) and
  3.0 MiB. A facet with a filter is untouched.
- `entry_universe` is the caller's assertion that every entry row is a resource with tiles. It
  holds for these heads (the answers are the native reader's). It does not for an offline slice
  (its reference-grade resources have entry rows and no tiles) or a head with tile-less
  resources: `total` and `missing` then count those rows. Off by default.

Natively (`facet_bench`, 8 threads, p50 of 20 warm runs, best of 2 runs at 1M and 3 at 10M; the
machine was running other builds, and single runs of the unfiltered link cases jumped to 1–2 s
under any of the three plans):

| case | 1M: reference / default / entry ms | 10M: reference / default / entry ms |
|---|--:|--:|
| role / all Buildings | 24.2 / 13.1 / 10.7 | 143.2 / 91.0 / 68.7 |
| keyholder top 10 / all Buildings | 41.2 / 34.0 / 30.5 | 333.9 / 299.3 / 251.2 |
| member_of top 10 / all Persons | 20.5 / 15.7 / 13.7 | 196.6 / 143.1 / 107.5 |
| role + keyholder top 10, one request | 46.4 / 37.2 / 34.9 | 412.3 / 346.6 / 298.5 |
| role / Buildings in a bbox of 10,000 | 11.7 / 11.4 / 11.3 | 37.6 / 37.7 / 37.6 |
| role / two-hop filter | 16.8 / 16.1 / 17.6 | 84.8 / 83.9 / 84.7 |
| role / C1 (concept and bbox) | 11.4 / 11.5 / 11.2 | 47.4 / 47.1 / 48.0 |

"reference" is the statement as it was (`DuckReader::facet_counts_reference_plan`), "default"
what `facet_counts` now runs, "entry" `facet_counts_from_entry_table`. All three gave the same
answers on both corpora. Filtered cases are the same statement under all three.

## Results, first pass (2026-12-01)

Headless Chromium 156.0.8078.4 (Playwright 1.64.0), Linux, loopback, on a laptop running two
other builds: the times are indicative, the requests and bytes exact.

| run | duckdb-wasm | DuckDB | cases agreeing with native |
|---|---|---|--:|
| `results-chromium-duckdb-1.5.4` | 1.33.1-dev57.0 (newest installed locally) | v1.5.4 | 53 of 53 |
| `results-chromium-duckdb-1.4.3` | 1.32.0 (cairn-world's pin) | v1.4.3 | 53 of 53 |
| `results-chromium-duckdb-1.5.4-urls` | 1.33.1-dev57.0, files by URL, `zipf/search*` | v1.5.4 | 9 of 9 |
| `results-chromium-duckdb-1.4.3-default-http`, `…-1.5.4-default-http` | duckdb-wasm's default HTTP settings, `*search 2 terms` | both | 4 of 4 each |

Every search score was bit-equal to the native reader's (largest difference 0).

Package size: `ros_madair_wasm_bg.wasm` 1,906,878 bytes (gzip -9: 637,416); the published
`ros-madair` 0.1.0-alpha.34 is 1,494,318 (486,915). The JS glue went from 14,470 to 35,895 bytes.
For scale, `duckdb-eh.wasm` is 34.2 MB (1.32.0) / 35.9 MB (1.33.1-dev57.0).

Selected rows from `results-chromium-duckdb-1.5.4.md` (range reads, files registered by name);
1.32.0 gave the same requests and bytes except two more requests on the queries that read the concept catalogue:

| case | data | open: ms, requests, KiB | cold: ms, requests, KiB | warm ms |
|---|--:|--:|--:|--:|
| zipf / search, rare term | 141 MiB | 1647, 34, 546 | 108, 3, 336 | 20 |
| zipf / search, medium term | | | 329, 8, 416 | 22 |
| zipf / search, common term (25% of documents) | | | 180, 4, 1360 | 53 |
| zipf / search, 2 terms | | | 420, 12, 1776 | 50 |
| zipf / search, 3 terms (one in 97% of documents) | | | 632, 17, 7232 | 162 |
| zipf / search, field = title | | | 223, 8, 1520 | 26 |
| zipf / search with a concept filter | | | 651, 23, 992 | 29 |
| zipf / concept facet + text filter | | | 1772, 71, 2912 | 48 |
| zipf / concept facet, all 250,000 documents | | | 9661, 339, 11376 | 180 |
| aat / concept facet, roll-up | 1.5 MiB | 1409, 27, 39 | 453, 7, 438 | 158 |
| aat / labels of one concept | | | 72, 3, 336 | 3 |
| mixed / search, 2 terms | 7.0 MiB | 2296, 57, 123 | 100, 4, 433 | 12 |
| mixed / concept facet, roll-up | | | 1220, 35, 992 | 30 |
| mixed / ordered facet, 4 boundaries | | | 1189, 35, 992 | 22 |
| mixed / link facet, top 10 | | | 1285, 37, 1024 | 24 |
| mixed / model facet | | | 1149, 33, 931 | 25 |
| mixed / 4 facets, text and concept filter, one statement | | | 583, 20, 723 | 31 |
| mixed + overlay / search, 2 terms | 7.1 MiB | 3125, 84, 171 | 157, 5, 449 | 19 |
| mixed + overlay / concept facet, roll-up | | | 1294, 36, 1008 | 54 |

No warm run made a request.

### What the requests show

- **duckdb-wasm reads whole files unless `forceFullHTTPReads: false` is set.** With its default
  settings, at both versions, opening the Zipf head was 8 requests for 148,031,271 bytes: every
  file in full, with no `Range` header. On loopback that is quicker than range reads (1.1–1.3 s
  against 1.6 s); over a network it is the whole head. The rest of this section is with range
  reads on.
- **Open costs about four requests per file**: a 1-byte `GET`, a `HEAD`, and the footer in one to
  four reads (a 69 MB file's footer is 100–300 KiB). 8 files, 34 requests; 18 files, 57; two
  layers, 84.
- **A search reads what it needs**: 3 requests and 336 KiB of a 69.5 MB text store for a rare
  term, 1.4 MiB for a term in a quarter of the documents.
- **A statement that scans a column issues about two requests per row group.** duckdb-wasm's
  read-ahead starts again at 16 KiB after every seek (then 64 KiB, 256 KiB, 1 MiB). A facet with
  no filter resolves the model's resources from `tiles` (277 requests for 8.7 MiB of the 68.7 MB
  file) and then reads the concept store (62 requests for 2.4 MiB of its 2.6): 339 requests, ten
  seconds on loopback. This is the one case flagged as unreasonable; a facet restricted by a
  filter is 20–70. The matching set of an unfiltered query could come from the entry table
  (`resources_<graphid>.parquet`, 7 MB here) instead of `tiles`; that is a compiler change, not
  made here.
- **Files flagged as read in full** are the stores a facet groups over (expected: a facet counts
  every row of the matching resources) and the mixed head's 433 KiB text store, which is one row
  group.
- **Bloom filters are not fetched separately.** The DuckDB-written stores carry them (553 in the
  Zipf head's three DuckDB-written stores), but the most requests overlapping one in any cold query was 1
  (v1.5.4) or 2 (v1.4.3), and those are read-ahead blocks next to the footer. The 61 extra
  requests seen natively over HTTP do not happen here. `results/bloom-reads.json`.
- **By URL instead of by registered name**, every statement issues a `HEAD` for each file it
  touches, warm runs included (3–9 per search).

## Findings

1. No disagreement with the native reader in 53 cases at two DuckDB versions (60 in the second
   pass). No bug was found in `crates/ros-madair-wasm`.
2. The package composes layers for `text_index` and `concept_labels` only. There is no export for
   the layered `tiles`, `concept_index`, `ordered_index`, `edges`, `grid`, `resources` or
   `concepts` views, so facets and filters over a stack need the page to write them (as the
   harness does, for identical catalogues only).
3. A search restricted to a string field that was not indexed (`mixed/search field=notes`)
   returned no hits and no refusal, in the native reader and in the browser. Fixed in the second
   pass: it is refused, naming what is indexed.
4. duckdb-wasm's default HTTP mode downloads every file whole (top of this file).
5. An unfiltered facet over a large model is hundreds of requests. The second pass's
   `entry_universe` takes it from 339 to 95 on the Zipf head, where the caller can assert it;
   from the fifth pass the compiler decides it from the layers (`Compiler.setLayers`), and a
   stack of full heads gets it without asking.
6. Not covered here: an offline slice in the browser. Natively, an unfiltered link facet over a
   slice counted the links of its reference-grade resources (which have no tiles); fixed in the
   fifth pass where the reader knows it has a slice, and a page must call `setLayers` to get
   the same (`docs/design/facets.md`).

## Format 6 vs 7

`results/schema-alpha34.json` and `results/schema-branch.json` are `schema_dump.mjs` over two
heads emitted from `mixed-input/base` with `--no-render-cache`, by the alpha.34 release binary
and by this branch. `results/sql-alpha34-vs-branch.txt` is `sql_diff.mjs` over the published
alpha.34 package and this branch's. `docs/consumer-handoff-format7.md` is the write-up.

## Not covered

Firefox and WebKit (Playwright 1.64 wants builds 1555 and 2370; the cache has 1490/1495 and 2203), mobile
browsers, a CDN or any latency, HTTP/2, compression, the `coi` and `mvp` duckdb-wasm builds,
partitioned tiles, offline slices, signed or tiered heads, the spatial extension, layers whose
concept catalogues differ, and cairn-world's own explorer (read, not run).
