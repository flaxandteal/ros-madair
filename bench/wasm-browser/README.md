# Browser harness: the wasm package with duckdb-wasm over HTTP

Runs the `ros-madair` wasm package (the compiler) with duckdb-wasm in a headless browser,
against heads served by a range-capable server that logs every request, and checks each answer
against the native reader's for the same head.

What it covers: `Compiler.compile` with a `text` filter, `Compiler.compileSearch`,
`TextIndex` (`viewSql`, `footerSql`, `addFooters`, `gaps`, `refusal`, `require`, `stats`),
`Compiler.compileFacets` / `FacetPlan.sql` / `FacetPlan.assemble`, `Compiler.quantizeOrdered`,
`conceptLabelsViewSql`, `tokenize`, `textTokenizerId`.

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

## Heads

| dataset | layers | size | what it is for |
|---|---|--:|---|
| `zipf` | `text-1M/zipf-head` | 141 MiB | 250,000 documents with a text index (`bench/text/gen_text_corpus.py`): search over a large file |
| `aat` | `labels-aat/head` | 1.5 MiB | 5,563 Getty AAT concepts in two collections, 2,000 records: roll-up, labels |
| `aat2` | `aat` + `labels-aat/overlay-synonyms` | | a labels-only overlay: one preferred label replaced, 556 hidden labels added |
| `mixed` | `mixed-base` | 7.0 MiB | 20,000 Sites and 40 Parishes with a concept hierarchy labelled in English and Irish, dates, links and a text index on `title`: every facet kind on one corpus |
| `mixed2` | `mixed-base` + `mixed-overlay` | | 200 Sites re-emitted, 50 added |
| `mixed-gap` | `mixed-base` + `mixed-overlay-notext` | | the same overlay emitted without a text index |

The first two come from `rm-bench-data` (`bench/text`, `bench/terms`); `gen_mixed.py` makes the
rest.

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
$E $WORK/mixed-input/overlay $WORK/mixed-overlay-notext --base-uri https://example.org/

# 4. the served directory, and the native answers
bench/wasm-browser/make_site.sh $WORK/site $DATA $WORK
target/release/examples/wasm_browser_native $WORK/site bench/wasm-browser/cases.json $WORK/native.json

# 5. the browser
node bench/wasm-browser/run.mjs --site $WORK/site --tools $TOOLS --duckdb-wasm $DUCKDB \
     --native $WORK/native.json --out $WORK/results --label chromium-duckdb-1.5.4
```

`run.mjs` exits 1 if any case disagrees. Options: `--only <text>` (cases whose id contains it),
`--http default` (duckdb-wasm's own HTTP settings instead of `forceFullHTTPReads: false`),
`--files url` (name files to DuckDB by URL instead of `registerFileURL`), `--no-metadata-cache`,
`--port`, `--browser`.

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
statistics must be equal; a refusal must be a refusal on both sides. A case's `expect` adds what
it is there to show (a refusal, gaps, two languages, a particular label).

The page composes `text_index` and `concept_labels` with the package. For the other views of a
two-layer dataset it uses its own port of the native reader's `shadow_set_union` /
`shadow_set_union_under`, because the package has no export for them; and it reads the topmost
layer's concept catalogue, which is only right because the two mixed layers' catalogues are
identical.

## Results (2026-12-01)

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

1. No disagreement with the native reader in 53 cases at two DuckDB versions. No bug was found in
   `crates/ros-madair-wasm`, and it was not changed.
2. The package composes layers for `text_index` and `concept_labels` only. There is no export for
   the layered `tiles`, `concept_index`, `ordered_index`, `edges`, `grid`, `resources` or
   `concepts` views, so facets and filters over a stack need the page to write them (as the
   harness does, for identical catalogues only).
3. A search restricted to a string field that was not indexed (`mixed/search field=notes`)
   returns no hits and no refusal, in the native reader and in the browser. Only a head or layer
   with no text store at all is refused or listed in `gaps`.
4. duckdb-wasm's default HTTP mode downloads every file whole (above).
5. An unfiltered facet over a large model is hundreds of requests (above).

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
