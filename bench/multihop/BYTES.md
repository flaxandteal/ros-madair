# WP0.3: bytes per hop

This answers one question: for a multihop query over a head, how many bytes and HTTP round
trips does a Range reader fetch, per hop and in total, and what fraction of the fileset is that?
The hypothesis under test was that a scattered frontier gives DuckDB's semijoin a dynamic
min/max filter spanning the whole id range, so each hop fetches roughly the whole predicate
band.

Units: **KiB / MiB** (1024-based) everywhere in this file. Bytes are HTTP **body** bytes
unless stated; response headers are reported separately (`header_bytes`).

**Verdict, in short.** The hypothesis is right about *row groups* and wrong about *bytes*,
and it misses two worse effects.

- **Forward hops (seed or frontier → targets, `src_resource IN (…)`) read every row group of
  the predicate band.** Within each row group, DuckDB fetches only the `src_resource`
  column chunk unless some row matches. The cost is the band's `src_resource` column plus
  the full projection of the matching row groups: about 70–95% of the band's projected
  bytes. The band itself is pruned well by the `src_node` sort.
- **Reverse hops (frontier → sources, `target_resource …`) prune only for a single-id
  frontier.** The forward file is sorted `(src_node, target_resource)`. A 1-id frontier is
  pushed as a plain equality and prunes by stats: 1–2 of 10 band row groups. A frontier of
  **two or more ids** is pushed as *optional* filters (`IN (…)`, `>= min`, `<= max`, a
  runtime Bloom filter). In DuckDB 1.5.5 optional filters **do not prune row groups**; they
  filter rows after the probe column is fetched. So a multi-id reverse hop fetches the
  `target_resource` chunk of every band row group, plus the full projection of those with a
  match.
- **Untyped backlink over `redges_` prunes to one row group per model file** (3–4 of 126).
- **A hop whose input frontier is empty reads up to `min(threads, band row groups)` row
  groups.** No dynamic filter is pushed from an empty build side. The probe stops early, but
  each scan thread has already claimed and fetched a row group. At 20 threads (this machine)
  that is the whole band of every 1M predicate; at 1 thread it is one row group.
- **The IR's residual terms cost more than the hops.** `Not(seed)` (Q1, Q2, Q4) and
  `Not(HasLink)` (Q5, "root only") lower to `tiles EXCEPT …`, which scans the `resource_id`
  column of every tiles file: 2,140,715 B (2.04 MiB) at 1M, for every seed.
- **Bloom filters barely help.** See [Bloom filters](#bloom-filters): they exist only on
  dictionary-encoded chunks, almost never on the id columns, and DuckDB probes them in
  every row group it considers, so they mostly add round trips.

## How httpfs is obtained

`DuckReader::open_http` runs `INSTALL httpfs; LOAD httpfs;` (`configure_httpfs`,
`SpatialSource::Auto`), a runtime extension that is not cargo-bundled. The bundled engine is
DuckDB **v1.5.5** (`duckdb-rs 1.10505.0`). This machine already has
`~/.duckdb/extensions/v1.5.5/linux_amd64/httpfs.duckdb_extension`, so `INSTALL` is a no-op
and the open works offline. On a clean machine, `INSTALL` needs network once. For a fully
offline path, the platform binary would have to go in an `extension_directory`
(`SpatialSource::OfflineDir`), and `open_http` does not expose that.

## Method

### Ground truth: wire bytes

`bench/multihop/range_log_server.py` is `example/serve.py` plus threading, HTTP/1.1
keep-alive, suffix ranges, and one JSONL line per request (`method, path, range, status,
bytes, header_bytes`). `bytes` is the body; `header_bytes` is the status line plus response
headers as flushed (about 400 B per response here, CORS and cache headers included). It also
has a marker endpoint: `GET /__mark/<label>` logs a mark, so the client brackets phases
without any side channel.

`hop_bytes` runs each hop prefix (hops 1..k) and the full query on a **fresh** httpfs
connection with exactly `open_http`'s views, with `SET threads=N` (`--threads`). Each run
is bracketed `open | query | end`, and hop k's wire bytes are `prefix(k) − prefix(k−1)`.
Each logged range is attributed to `(file, row group, column)` chunks, Bloom blocks, the
footer, or other, using offsets from `parquet_metadata`.

### Results-file fields

- `total_bytes`, `fraction_of_fileset`: the **full query's wire bytes** (the full WP0.1 IR in
  IR mode; the whole chain in chain mode), query phase only.
- `hops[].bytes`: that hop's wire bytes (`prefix(k) − prefix(k−1)`), or `null` where the IR
  has no per-hop prefixes. For a one-hop query without residual terms (C2), hop 1 is the
  full query.
- `model_total_bytes`, `hops[].model_bytes`: the lazy-fetch model's prediction for the
  seed-anchored hop chain. `null` where there is no chain (C1, C3). The model never covers
  the IR's residual terms (`model_notes`).
- `wire_model_ratio`: per query, in every row. Per hop it lives in the summary rows
  (p50/min/max) and in the full-detail file, together with the cumulative
  `prefix_wire_model_ratio`, the per-hop `requests` and the Bloom GET counts. The committed
  per-seed `hops[]` keep only the SPEC fields plus `model_bytes` and `frontier_in`.
- `threads`: the replica connections' DuckDB thread count.
- `corpus_fingerprint`: `sha256(stats.json ‖ seeds.json)`, computed by `hop_bytes` and
  checked against the corpus's `READY` (the run aborts on a mismatch).
- `requests`, `model_requests`: HTTP requests (GET + HEAD) on the wire and in the model.
- `total_bytes_min` / `_max`: over `--repeats` (3 for Q1, Q2, Q5).

### Is the replica faithful to the real reader?

`--e2e` runs the same query through `DuckReader::open_http` + `resolve_ids_linked`, using
the real compiler on the IR. It now works in IR mode, for every IR that needs no harness
`$SELF` splice: at 1M that is **Q7 and C2**, 20 seeds each. It runs only at DuckDB's default
thread count (20 here), because `open_http` exposes no connection to `SET threads` on.

Result, 40 runs at 20 threads:

- **Query phase.** `open_http`'s query-phase bytes are **identical** to the replica's in
  all 40 runs: wire / replica is 1.0000 for every seed. Requests are the same, or the reader
  makes one fewer.
- **Open phase.** `open_http`'s open costs 790.4 KiB in 112 requests, against the replica's
  779.8 KiB in 110. The difference is the manifest and the spatial probe.

The replica is therefore what the app's reader fetches. The 1M results file carries this
check (`e2e_open_http`).

### The model

`crates/ros-madair-duck/examples/hop_bytes.rs` (`lazy_hop`) is the lazy-fetch model. It
evaluates each hop's frontier locally, then charges the following per row group of every
file in the hop's store:

1. **Row-group pruning on stats, constant filters only.** These are `src_node`,
   `src_nodegroup`, and the probe column when the frontier is a **single** id (the seed
   leaf `= 'x'`, or a one-key build side, which DuckDB pushes as a plain equality). A
   frontier of two or more ids prunes nothing. Its optional `IN`/min/max/BF filters act
   only on rows.
2. **Bloom probes.** These were measured from the server log, on the 1M head and the small
   head. For each row group, DuckDB checks the constant filters in this order: a
   `src_resource` equality, `src_nodegroup`, `src_node`, then a `target_resource`
   equality.
   - Each check is first a stats test, and the checks stop on exclusion.
   - If the chunk has a Bloom filter, a Bloom probe follows: **one GET** of the filter
     block. That is 47 B for the dictionary-encoded `src_node`/`src_nodegroup`, and about
     1–2 KiB for `target_resource`.
   - The probe happens *even when the stats already say the filter is always true*, and
     it stops on exclusion.
   - Blocks that sit in the tail the open phase already cached cost no GET. Open reads the
     last max(16 KiB, footer) bytes of each file. On the small head almost every Bloom
     block is there; at 1M almost none is.
3. **Lazy column fetch.** In a surviving row group, DuckDB fetches the filter columns one
   at a time, in schema order. After each column, if no row of the row group survives the
   filters so far, it fetches nothing more. If rows survive every filter, it fetches the
   projection-only columns as well. Survivor counts are exact, from the local file, using
   exact frontier membership.
4. **Empty build side.** The scan reads the first `min(threads, band row groups)` band row
   groups. This is an approximation of which row groups the threads claim.
5. **Cross-hop cache.** A chunk is charged once per query (DuckDB's
   `enable_external_file_cache`).
6. **Tail run-on.** This is observed behaviour, and the model only approximates it. When a
   fetched chunk ends exactly where the file's final row group begins, and that row group is
   not otherwise read, the GET runs on to the footer.
7. **Requests.** The model counts one GET per fetched chunk, plus one GET per Bloom probe,
   plus one HEAD per file of each store the query scans.

`alt_rules` keeps the old whole-row-group `minmax`/`inlist`/`bloom` rules for comparison
only. They overcount 1.2–3×.

**What changed after the WP0.3 review.** The model used to let a ≤50-id frontier prune
row groups by IN-list, and a larger one by `[min, max]`. That rule is wrong for 1.5.5,
because optional filters do not prune by stats. It survived the earlier 1M agreement table
only because no 1M query has a multi-id reverse hop. The reviewer's chains RX and RY
(below) exercise one. Under the old rule their per-hop wire/model was 6.73, 6.62, 3.30,
2.08, 1.81, and 0.42, and one hop was modelled at 0 B against 90 KiB on the wire.

**Known model error: multi-id hops whose band a later hop reuses.** With 6–16 frontier ids
(RY hop 2), DuckDB sometimes fetches the remaining columns of a row group that holds no
frontier member. This is consistent with the adaptive optional/BF filter switching itself
off. The model counts exact survivors, so it under-charges that hop by 0–27%. When the next
hop scans the same band (RY hop 3, `rev lives_at` after `fwd lives_at`), the chunks are
already cached, and the per-hop split moves:

- **RY hop 3.** Per-hop wire/model has p50 0.61. In one run it is −0.02: prefix 3 fetched
  less than prefix 2, so the effect is not deterministic.
- **The cumulative stays right.** It is 1.00 to 1.003 on every seed.

Per-hop ratios on a shared band are therefore unreliable in both directions, while query
totals are not.

## Bloom filters

Bloom filters are written **only for dictionary-encoded chunks**. These are the counts at 1M
(`hop_bytes` prints them at startup):

| Column | `edges_*` | `redges_*` |
|---|---|---|
| `src_node`, `src_nodegroup` | 126/126 | 126/126 |
| `target_resource` | **17/126** (low-cardinality-target row groups) | 16/126 |
| `src_resource`, `src_tile` | 0/126 | 0/126 |

So no forward-hop probe (`src_resource`) can prune by hash. The 17 `target_resource`
filters do exclude single-id reverse-hop row groups. The low-cardinality filters exclude
nothing within a band, but each costs a round trip in every row group considered. For
example, RY hop 1, a single-id `rev member_of`, makes 40 Bloom GETs against 4 chunk GETs:

- 27 are `src_nodegroup` (all Person link nodes share one nodegroup, so its stats never
  exclude);
- 10 are `src_node`;
- the rest are `target_resource`.

**Input to WP1.1** (the reviewer's experiment, `rm-bench-data/scratch-review03/`):

- **The change.** `edges_02a` was rewritten outside the repo with
  `DICTIONARY_SIZE_LIMIT 8192`.
- **The upside.** Bloom filters land on every column, and they work: an absent id is
  excluded in 27/27 row groups.
- **The cost.** The file grows from 3.35 MB to 5.23 MB, **+56%** (the reviewer's figures, in decimal MB):
  - Column chunks grow about 26%, because dictionary encoding of unique UUIDs is worse than
    PLAIN plus compression.
  - About 1 MB is Bloom blocks, 0.43 MB of which is on `src_tile`, which no query probes.
- **A larger limit failed.** A limit of 1e9 got the writer killed (exit 137).
- **The request cost.** Given the probe-every-row-group behaviour above, id Bloom filters
  would also add one GET per band row group per hop.

WP1.1's "expect under 10%" is badly off for the naive setting. A targeted
`bloom_filter_columns` for the id columns only, without `src_tile`, is what to measure.

## Corpus ids

The 1M ids are **sequential**, not random v4 UUIDs: `MM000000-0000-4000-8000-<seq>`. The
small head (below) uses random v4. Forward-hop results are unaffected, because
`src_resource` is unsorted within a band either way. Reverse hops and `[min, max]` ranges
do see the difference: a frontier of ids drawn from a narrow sequential range has a narrow
min/max.

## Results: small head

Corpus: `rm-bench-data/scratch-wp03/small/`, generated by `gen_small.py` (outside the repo,
RNG 42).

- **Models and size.** The SPEC's Building, Person, Organisation and Policy family, link
  nodes only. 114,000 resources and 270,612 edges.
- **Ids and degrees.** Random v4 UUIDs, Zipf-ish hubs.
- **Emit.** `ros-madair-emit` defaults, 8192-row row groups.
- **Sizes.** Fileset 88.6 MiB; `edges_*` 22.5 MiB in 4 files; `redges_*` 22.7 MiB.
- **Provenance.** This scratch head has no `READY`/`stats.json`, so it ran with
  `--allow-unready` and `corpus_fingerprint` is `null`.

The run is chain mode (`scratch-wp03/small/chain.json`), 20 LCG(42) seeds per query, at 20
threads, with `--e2e`. R3 is an extra target-anchored chain (Org ← member_of ← keyholder ←
lives_at). Results: `results/bytes-small.json`.

| Query | model KiB | wire KiB (p50) | requests wire / model | % fileset | per-hop wire/model, p50 [min–max] | e2e query / replica |
|---|---|---|---|---|---|---|
| Q4 | 5899 | 5917 | 56 / 57 | 6.52 | 1.00 [1.00–1.00] / 1.00 [1.00–1.02] / 0.99 [0.99–1.18] | — |
| Q5 | 561 | 548 | 12 / 12 | 0.60 | 0.96 / 1.00 [0.73–1.00] / 1.00 [0.73–1.00] / 1.00 | — |
| Q6 | 2970 | 2960 | 32 / 31 | 3.26 | 1.00 / 1.00 / 1.01 / 0.99 | — |
| Q7 | 3758 | 3779 | 47 / 55 | 4.16 | 1.00 [1.00–1.09] / 1.00 / 1.00 [0.98–1.01] | 0.995–1.000 |
| R3 | 5114 | 5068 | 86 / 95 | 5.58 | 1.00 / 0.96 [0.85–1.38] / 1.01 [0.71–1.31] | 1.000 |
| C2 | 1184 | 1171 | 9 / 10 | 1.29 | 0.99 [0.35–1.00] | 1.000 |

The query total is within ±20% of the model on 117 of 120 runs (range 0.35–1.21). The misses
have three causes:

- **C2, 2 seeds (0.35×): tail-heuristic over-count.** The seed sorts into a file's final row
  group, the heuristic charges a run-on to the footer, but DuckDB fetches the small final
  row groups chunk by chunk.
- **R3, 1 seed.**
- **R3's per-hop spread (0.71–1.38).** This is the multi-id effect described under the
  model: the adaptive optional filter fetches extra chunks on one hop, and the band is
  reused on the next.

## Results: 1M

**Corpus.** `rm-bench-data/1M`, the final signed head.

- **Edges and resources.** 998,218 edges, 404,909 resources.
- **Fileset.** 60.6 MiB (63,528,009 B). `edges_*` is 14.7 MiB in 7 files (126 row groups);
  `redges_*` is 14.7 MiB.
- **Provenance.** `corpus_fingerprint` in every record is
  `b5ce1a618b439aefe757753f6533c961d8e73bd2d20492f13592c512bec79687`, equal to `READY`.

**Queries.** The WP0.1 IR files in `queries/`, compiled by `compile_query` with AUDIT's
`$SELF` splice, which is the same SQL the timing harness runs. There are 20 seeds per
query from `seeds.json`. C1 and C3 are seedless and run once each.

Two thread counts were run:

- **`threads=20`** (nproc on this machine, DuckDB's default);
- **`threads=4`** (a phone-class device).

The Q1, Q2 and Q5 full IRs run **3 times** per seed. RX and RY are the reviewer's
multi-id reverse-hop chains (chain mode, 20 LCG(42) seeds; spec under
[Reproduce](#reproduce)).

**Model coverage.** The model covers each IR's seed-anchored hop chain:

- `any` of unrolled depths (Q1, Q2, Q5): the deepest chain;
- `all` (Q4, Q6): the chain branch.

Residual terms (`not`, `concept`, `bbox`) are on the wire only (`model_notes`). So
`model_total_bytes` is **not** a prediction of `total_bytes` for Q1, Q2, Q4 and Q5. Each of
them carries a 2.04 MiB `tiles_` scan the model does not cover.

**Files.**

- `results/bytes-1M.json`: per-seed rows in the SPEC fields, then one `"summary": true`
  row per (query, threads) with `"seed": null`. One record per line, 462 KB.
- Full detail (per-prefix wire, per-file and attribution breakdowns, alt rules): it lives
  at `rm-bench-data/bytes-1M.full.json`, the concatenation of the four run outputs
  (`ir-t20`, `ir-t4`, `rev-t20`, `rev-t4`). Its sha256 is
  `aab1b200888541ab560ea41d575661a68f85d9d95abd9388ef047d6dd753dfb5`.

### Wire per query

The table shows full-query wire body bytes in KiB. Each cell is the p50 over seeds, with
[min–max] over seeds and repeats.

- **edges / other** split the threads=20 p50 by store. "Other" is `tiles_`, plus
  `concepts_` for C1 and Q6.
- **requests** are GET + HEAD at threads=20.
- **Response headers** add 387–420 B per request on top. That is 23–94 KiB per query,
  reported per record as `header_bytes`.

| Query | wire t=20 | wire t=4 | model (chain only) | edges t=20 | other t=20 | requests wire / model | % fileset t=20 |
|---|---|---|---|---|---|---|---|
| C1 | 2,865 | 2,865 | — | 0 | 2,865 | 58 / — | 4.62 |
| C2 | 186 [138–252] | 186 [138–252] | 186 | 186 | 0 | 12 / 12 | 0.30 |
| C3 | 3,772 | 3,772 | — | 1,681 | 2,091 | 240 / — | 6.08 |
| Q1 | **3,086 [2,840–3,423]** | **2,894 [2,704–3,125]** | 747 | 996 | 2,091 | 167 / 84 | 4.97 |
| Q2 | **2,361 [2,328–2,470]** | **2,361 [2,328–2,458]** | 215 | 270 | 2,091 | 117 / 46 | 3.81 |
| Q3 | 2,908 [2,252–3,282] | 2,768 [1,446–3,159] | 2,804 | 2,908 | 0 | 213 / 202 | 4.69 |
| Q4 | 3,705 [3,542–3,806] | 3,672 [3,542–3,806] | 1,615 | 1,615 | 2,091 | 191 / 132 | 5.97 |
| Q5 | **2,212 [2,189–2,310]** | **2,200 [2,189–2,245]** | 95 | 121 | 2,091 | 77 / 15 | 3.57 |
| Q6 | 983 [811–1,028] | 983 [811–1,017] | 902 | 908 | 75 | 88 / 75 | 1.58 |
| Q7 | 1,001 [965–1,163] | 1,001 [786–1,121] | 1,001 | 1,001 | 0 | 78 / 82 | 1.61 |
| RX | 1,365 [1,298–1,404] | 1,349 [1,292–1,404] | 1,365 | 1,365 | 0 | 141 / 141 | 2.20 |
| RY | 830 [820–832] | 831 [821–832] | 829 | 830 | 0 | 101 / 100 | 1.34 |

A cold open (`open_http` views: footers of every store) adds **780 KiB in 110 requests**
once per session (`open_bytes`).

**Ranges, not points, for Q1, Q2 and Q5.** Their IR is a `UNION` of unrolled re-expansions
from the seed. The branches run concurrently, and the external file cache does not
deduplicate in-flight reads, so the wire varies run to run. Per seed, max − min over 3
repeats is:

| Threads | Q1 | Q2 | Q5 |
|---|---|---|---|
| 20 | p50 5.2%, max 7.6% | p50 2.8%, max 5.1% | p50 1.1%, max 5.0% |
| 4 | p50 0.9%, max 1.8% | p50 1.4%, max 5.6% | p50 0.6%, max 2.6% |

Fewer threads means less overlap. Every other query is deterministic at a given thread
count.

### Thread dependence

At a given seed, threads=4 differs from threads=20 in two cases:

- **Concurrent `UNION`s (Q1, Q2, Q5).** These differ on every seed. Q1's p50 drops
  6% at 4 threads.
- **Empty-frontier hops (Q3, Q4, Q6, Q7, RX).** These differ on 1–9 seeds per query. The
  empty hop reads `min(threads, band)` row groups. For example, a Q3 seed whose hop 3 has an
  empty frontier reads 1.07 MiB at 20 threads and 169 KiB at 4. Q3's minimum falls from
  2,252 to 1,446 KiB; RX's empty-frontier hop 3 falls from 82.1 to 24.7 KiB.

The model tracks both thread counts. Q3 is within 0.90–1.08 at threads=4, and RX's empty
hop is exact at both. Non-empty, non-UNION hops are thread-independent.

### Ground truth vs model at 1M, per hop

The table shows threads=20. Each hop's wire is prefix(k) − prefix(k−1); the ratio is
per-hop wire/model, p50 [min–max] over seeds. The threads=4 per-hop p50s are the same to two
decimals. The ranges differ in two places:

- **Q3 hops 3–4.** Their minimum drops to 0.68–0.72 on empty-frontier seeds. The model's
  "first row groups" guess for which row groups 4 threads claim is only approximate.
- **Q4 hop 3.** Its p50 moves to 8.22.

| Query | hop | frontier in (p50) | wire KiB | model KiB | wire/model | row groups read / band |
|---|---|---|---|---|---|---|
| C2 | backlink | 1 | 186 | 186 | 1.00 [0.94–1.00] | 3/126 |
| Q1 | 1–4 fwd see_also | 1 / 2 / 3 / 4 | 547 / 50 / 29 / 0 | 547 / 50 / 26 / 26 | 1.00 at every hop; ranges up to [0.00–1.73] past hop 1 (UNION) | 11/11 |
| Q2 | 1–10 fwd derived_from | 1 → 0 from hop 3 | 160 / 0 / 55 / 0… | 160 / 0 / 55 / 0… | 1.00 [1.00–1.02] | 3/3 |
| Q3 | fwd sense | 1 | 622 | 622 | 1.00 [1.00–1.00] | 12/12 |
| Q3 | fwd gloss | 2 | 556 | 555 | 1.00 [1.00–1.31] | 10/10 |
| Q3 | fwd example | 2 | 789 | 785 | 1.00 [1.00–1.11] | 15/15 |
| Q3 | fwd contributor | 3 | 876 | 822 | 1.00 [0.98–1.19] | 15/15 |
| Q4 | fwd keyholder | 1 | 799 | 799 | 1.00 [1.00–1.00] | 15/15 |
| Q4 | fwd member_of | 2 | 508 | 508 | 1.00 [1.00–1.04] | 10/10 |
| Q4 | fwd holds_keys_for (+ `Not(seed)` tiles) | 2 | 2,390 | 300 | 7.98 [6.24–14.48] | 5/5 |
| Q5 | 1–8 fwd parent | 1 → 0 from hop 5 | 98 / 0… | 87 / 0… | 1.13 [1.05–1.13] at hop 1 | 2/2 |
| Q6 | fwd insured_by | 1 | 353 | 353 | 1.00 [1.00–1.00] | 7/7 |
| Q6 | fwd insurer | 1 | 105 | 105 | 1.00 [1.00–1.00] | 2/2 |
| Q6 | rev insurer | 1 | 30 | 25 | 1.22 [1.19–1.22] | 2/2 |
| Q6 | fwd covers | 4 | 494 | 419 | 1.18 [1.16–1.34] | 8/8 |
| Q7 | rev lives_at | 1 | 109 | 110 | 0.99 [0.99–1.20] | **2/10** |
| Q7 | fwd carer | 1 | 480 | 479 | 1.00 [1.00–1.06] | 9/9 |
| Q7 | fwd lives_at | 1 | 412 | 412 | 1.00 [1.00–1.07] | 10/10 |
| **RX** | fwd keyholder | 1 | 797 | 797 | 1.00 [1.00–1.00] | 15/15 |
| **RX** | fwd member_of | 2 | 517 | 511 | 1.00 [1.00–1.06] | 10/10 |
| **RX** | **rev member_of (multi-id)** | 2 (0–6) | 54 | 54 | **1.00 [1.00–1.49]** | **10/10** |
| **RY** | rev member_of (1 id) | 1 | 66 | 65 | 1.03 [1.02–1.04] | **1/10** |
| **RY** | fwd lives_at | 10 (6–16) | 707 | 632 | 1.05 [1.00–1.27] | 10/10 |
| **RY** | **rev lives_at (multi-id)** | 9 (5–15) | 57 | 132 | **0.61 [−0.01–1.00]** | 10/10 |

**Multi-id reverse hops** are new; the reviewer's chains supply them. The query totals for
the two chains agree:

- RX's wire/model is 1.000–1.023;
- RY's is 1.002–1.003.

Under the old IN-list rule their per-hop ratios were 6.73, 6.62, 3.30, 2.08, 1.81 and 0.42.
RX hop 3 now matches the wire at 1.00, and it reads all 10 band row groups, not 2–4.

RY hop 3's low per-hop ratio is the band-sharing artefact: hop 2 fetches part of hop 3's
`target_resource` chunks first. The RY row table in the full file shows prefix 2's excess
equal to prefix 3's shortfall.

A multi-id reverse hop costs the band's `target_resource` column, about 54 KiB for
member_of and 90 KiB for lives_at. A single-id reverse hop costs one or two row groups.

**Full query, wire ÷ model** (`wire_model_ratio`):

- **Pure chains** (Q3, Q7, C2, RX, RY): 0.90–1.08.
- **Q6:** 1.08–1.15. That is `concepts_` plus the multi-id/adaptive excess on `covers`.
- **Q1, Q2, Q4, Q5:** 2–25×. Here the model is not meant to predict the total; the tiles
  scan and the UNION dominate.

**The ±20% claim, restated per hop.** Per hop at threads=20, excluding hops with 0 modelled
bytes, the outliers are:

- **Q4 hop 3:** the full query, tiles included.
- **Q5 hop 1:** 1.13, the prefix IR's own shape.
- **Q6 hop 3:** 1.22, a 5 KiB difference on a 25 KiB hop.
- **Q1 hops 2–4:** the UNION race.
- **RY hop 3:** the band-sharing artefact above.

All other per-hop p50s are 0.99–1.05.

### What 1M says about the hypothesis

- **Every forward hop reads every row group of its predicate band.** It is 11/11, 15/15,
  10/10, whether the frontier has 1 id or 16, and it pulls 70–95% of the band's projected
  bytes.
- **Band size decides the cost.**
  - A seed-anchored 4-hop walk to a handful of resources (Q3) fetches 2.84 MiB: 19% of the
    edge store and 4.7% of the fileset.
  - "Bytes per hop under 1% of the edge file", the G0 default, fails for every forward hop
    on a large predicate. Keyholder alone is 5.3%.
- **Only single-id reverse hops and backlinks prune** (1–2 of 10, 3 of 126).
  - A multi-id reverse hop reads its whole band's probe column.
  - At 1M that column is small (54–90 KiB), because the forward file sorts by
    `target_resource` within a band. It grows linearly with the band.
- **The IR's own shape costs more than the walk.** These are compiler/engine fixes,
  independent of the layout:
  - The `Not(...)` lowering adds 2.04 MiB of `tiles_` scan to Q1, Q2, Q4 and Q5: **1.3–17×
    the hop bytes**.
  - The unrolled transitive `UNION` adds 26–33% of edge bytes over the chain, varying run to run.
  - An empty-frontier hop re-reads up to `threads` row groups.
- **Round trips.** Queries take 58–240 requests at threads=20, which a CDN pays as latency:
  - one GET per column chunk;
  - one GET per Bloom probe (Q3 makes 102 Bloom GETs of its 213 requests);
  - one HEAD per file per scanned store.
- **Device thread count matters only for the empty-hop and UNION terms.** At 4 threads the
  bytes are equal or lower (Q1 −6%, Q3 down to −1.8 MiB on empty-hop seeds); the per-hop
  forward costs do not change.

We expect these numbers to grow linearly in band size with scale: forward hops grow with
the corpus, and only single-id reverse hops and backlinks stay flat. We have not measured
beyond 1M, nor on a real device (threads=4 here is DuckDB's thread count on this machine,
not a phone's I/O).

## Reproduce

```sh
# build (release, explicit target, -j2)
cargo build --release -j2 -p ros-madair-duck --example hop_bytes
# serve the head with the logging server (one server, one hop_bytes run at a time)
python3 -I bench/multihop/range_log_server.py 18780 <corpus>/head <log>.jsonl &
# IR mode (WP0.1 queries) at 20 and 4 threads; Q1/Q2/Q5 full IR repeated 3x; e2e at 20
cd target/release/examples
./hop_bytes --head <corpus>/head --graphs <corpus>/input/graphs \
  --queries ../../../bench/multihop/queries --seeds <corpus>/seeds.json \
  --url http://127.0.0.1:18780 --log <log>.jsonl --scale 1000000 --max-seeds 20 \
  --threads 20 --repeats 3 --e2e --out ir-t20.json          # and --threads 4 → ir-t4.json
# multi-id reverse-hop chains (RX, RY; spec below), 20 LCG(42) seeds
./hop_bytes … --queries rev-chain.json --threads 20 --out rev-t20.json   # and 4
# commit-sized results file from the full-detail runs
./hop_bytes --summarize --out ../../../bench/multihop/results/bytes-1M.json \
  ir-t20.json ir-t4.json rev-t20.json rev-t4.json
# --explain : EXPLAIN ANALYZE + model vs wire chunk lists
# --sql "<q>" ["<q>" …] : run SQL on the local head views and exit
```

`rev-chain.json`:

```json
{"queries":[
 {"id":"RX","seed_model":"Building","hops":[["fwd","Building","keyholder"],["fwd","Person","member_of"],["rev","Person","member_of"]]},
 {"id":"RY","seed_model":"Organisation","hops":[["rev","Person","member_of"],["fwd","Person","lives_at"],["rev","Person","lives_at"]]}
]}
```

Run one `hop_bytes` at a time per server log. Marks bracket the log, so a concurrent run
would contaminate the segments.
