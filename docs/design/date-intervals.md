# Dated values as intervals (FORMAT_VERSION 8)

Status: as built on `feat/date-intervals`, alizarin pins `=2.0.0-alpha.152`. This is section 1.7
of `docs/alizarin-handoff-edtf-skos.md` ("what RM does once this lands") plus the interim: the
store, the predicates and the facets are in their final shape; the *reading* of an EDTF value is
still the plain-date subset, behind one function that alizarin's parser replaces.
Consumers: `docs/consumer-handoff-format8.md`.

## The problem

Up to format 7 the ordered store held one day number per dated value, the first day it could
mean. A record dated `0812` was the point 1 January 812, so "March to June 812" did not find
it; every EDTF form beyond `YYYY[-MM[-DD]]` was silently absent; and three forms were stored
under a date they do not mean, because the year happened to parse (`1850-01/1860` as 1850,
`2004-06~` as 2004, `0812-XX` as 812). Nothing counted what was left out.

## One function reads a date

`ros_madair_handlers::date_bounds(raw: &str) -> Option<DateBounds>`, next to the number
quantiser:

```rust
pub struct DateBounds {
    pub lower: Option<i64>,   // first day the value can mean; None = open / unknown start
    pub upper: Option<i64>,   // last day, INCLUSIVE; None = open / unknown end
    pub approximate: bool,    // `~` or `%`
    pub uncertain: bool,      // `?` or `%`
}
```

Days are counted from 1970-01-01 in the proleptic Gregorian calendar (year 0 exists and is a
leap year; 0000-01-01 is day -719528). This is the shape the hand-off asks alizarin for.

The emitter calls it for every `date` / `edtf` value. The query side calls it for every range
endpoint, `before` / `after` value and facet boundary
(`ros_madair_compile::quantize_ordered_bounds`, which the MCP server and the wasm
`quantizeOrdered` go through). Nothing else in RM turns a date string into a day number.

**What it reads today.** Only a string that is wholly `YYYY[-MM[-DD]]`: an optional leading
`-`, a four-digit year, a two-digit month, a two-digit day that exists in that month, and,
after a full day only, a time suffix (`T…` or a space, then a digit), which is ignored as
alizarin ignores it. `lower` is `alizarin_core::quantize::quantize_date`, `upper` is
`quantize_date_upper`; both flags are false and neither bound is `None`.

**Everything else is unreadable**: seasons, `?` `~` `%`, `X` digits, intervals, open ends. That
includes the three misread forms above: the function checks the whole string before it asks
alizarin for a day number, so they are counted as unindexed instead of stored wrongly. It also
refuses things alizarin alpha.152 accepts that are not dates of this shape: a day the month does
not have (`0812-02-30`, which alizarin rolls into March), a year of other than four digits
(`812`), an unpadded month or day.

**Why it is not an EDTF parser.** alizarin summarises the same values (`datatype_fold`); two
readers would be two answers about one value. RM reads the subset both agree on and counts the
rest.

**The swap-in point.** When `alizarin_core::quantize::quantize_edtf` is published
(2.0.0-alpha.153 has it; see "alizarin 153" below), the body of `date_bounds` becomes a call to
it. No caller changes: the store already has the upper bound, nullable ends and both flags; the
predicates already treat a NULL bound as open; the facets already place an open end.

## The store

`ordered_<graphid>.parquet`, the `ordered_index` view. One row per (tile, ordered node, value):

| column | type | meaning |
|---|---|---|
| `resource_id`, `tile_id`, `nodegroup_id`, `node_id` | VARCHAR | where the value is |
| `q_lo` | BIGINT, nullable | date/edtf: first day; number: the value, fixed-point. NULL = open start |
| `q_hi` | BIGINT, nullable | date/edtf: last day, inclusive; number: equal to `q_lo`. NULL = open end |
| `approximate` | BOOLEAN | marked approximate; false today, and for a number |
| `uncertain` | BOOLEAN | marked uncertain; false today, and for a number |

Sorted `(node_id, q_lo, q_hi, resource_id, tile_id, nodegroup_id)`, row groups of 8192.

**Why `q_lo` / `q_hi` and not `q_ordered` plus a new column.** Keeping `q_ordered` as the lower
bound would have meant less churn, and that is the argument against it: hand-written SQL that
says `q_ordered BETWEEN lo AND hi` would keep running against a format 8 head and keep answering
with first-day semantics, which is the bug this format exists to remove. With the rename it
fails with "no such column". The version gate already refuses a format 7 head; the rename
covers the consumer who reads the files with their own SQL. `q_lo` / `q_hi` are the names the
format comment anticipated at version 5 and the names the consumer proposed.

**What a number holds.** `q_lo = q_hi = the value`, flags false. One layout serves both kinds, a
NULL bound keeps one meaning (open) everywhere, and `before` / `after` need no case split
(`q_hi < k` and `q_lo > k` are right for a point too). A number range is still compiled as
`q_lo BETWEEN lo AND hi`, the same statement as before on the same sort key, so its plan and its
pruning are unchanged; the cost is the extra column on disk (see the measurements).

**Open ends.** NULL, not a sentinel. Nothing writes one today. Under DuckDB's default ordering
NULLs sort last within a node, so open-start rows sit at the end of the node's rows and do not
disturb the `q_lo` order of the rest.

**Upper bound: inclusive.** As `quantize_date_upper` and alizarin's fold have it. The
consumer's proposal used an exclusive upper; in whole days the two differ by one.

**Layers and slices.** The layered `ordered_index` view (`shadow_set_union_under`) and the
offline-slice excise both select `*`, so the four columns ride along; an overlay that re-emits
a tile hides both bounds of the row beneath it, and a tile re-emitted with an unreadable or
absent date hides the row and adds none. The tier cuts happen before the ordered rows are made.

## Predicates

All on `ordered_index`, node-scoped. `lo`, `hi` and `key` are quantised keys.

| IR leaf | On a `date` / `edtf` field | On a `number` field |
|---|---|---|
| `Range { path, lo, hi }` | the value's days overlap `[lo, hi]`: `q_lo <= hi AND q_hi >= lo`, a NULL bound open on its side | `q_lo BETWEEN lo AND hi` (unchanged) |
| `Before { path, key }` | the whole value is before: `q_hi < key`. An open upper bound never matches | `value < key` |
| `After { path, key }` | the whole value is after: `q_lo > key`. An open lower bound never matches | `value > key` |

How a human value becomes keys (`quantize_ordered_bounds` gives `(lower, upper)`):

| Asked | Keys |
|---|---|
| from A to B | `lo = lower(A)`, `hi = upper(B)`; "from 0812 to 0812" is the whole year |
| in X (equality on a date) | `lo = lower(X)`, `hi = upper(X)`: overlap with X's own days |
| before X | `key = lower(X)`: the value ends before X begins |
| after X | `key = upper(X)`: the value begins after X ends |
| a missing end | the MCP server's sentinels `i64::MIN + 1` / `i64::MAX` |

So a record dated `0812` matches "March to June 812", "in 0812-06" and "in 812"; it is not
before June 812 and not after March 812. `0812-03` does not match "in 0812-06"; it is before
June 812.

**What existed before.** There were no comparison operators: the IR had `Range` only, and the
MCP server's `range` took `from` / `to` with either end optional. So `before` and `after` are
new leaves with the strict whole-value meaning, and nothing conflicted. A one-ended `range`
keeps the meaning it now gets from overlap: `{"range": {"from": "0812"}}` is "some day of the
value is on or after 1 January 812" (it includes a record that starts earlier and runs into
812), where `{"after": "0811"}` is "it begins after 811". On point values (full days,
numbers) the two coincide, as they did in format 7.

`Not(Range)` on a multi-valued field is "no value overlaps", as for every other leaf.

**The SQL for a date range** is three branches:

```sql
SELECT DISTINCT resource_id FROM (
  SELECT resource_id FROM ordered_index WHERE node_id = '…' AND q_lo <= :hi AND q_hi >= :lo
  UNION ALL
  SELECT resource_id FROM ordered_index WHERE node_id = '…' AND q_lo IS NULL
     AND (q_hi IS NULL OR q_hi >= :lo)
  UNION ALL
  SELECT resource_id FROM ordered_index WHERE node_id = '…' AND q_hi IS NULL AND q_lo <= :hi
) o
```

The obvious single scan, `(q_lo <= :hi OR q_lo IS NULL) AND (q_hi >= :lo OR q_hi IS NULL)`,
loses the row-group pruning over HTTP: measured below, 239 kB in 23 requests against 99 kB in 5.
The `IS NULL` branches cost no bytes while a file holds no NULL bound, because the row groups'
null counts prune them whole.

**Pruning, including the upper bound alone.** `q_hi` follows `q_lo` closely for dated values
(a year is at most 365 days after its start) and equals it for numbers, so `q_hi`'s row-group
min/max are near-sorted as well. An upper-bound-only predicate prunes: `q_hi >= k` near the end
of the range read 28 kB of the node's 571 kB, and `q_hi < k` near the start read 83 kB, the
same as a format 7 `BETWEEN`. This holds while values are short relative to the range the field
covers. Long intervals (once alizarin reads them) smear `q_hi` across row groups sorted by
`q_lo`, and an "after X" on such a field will read more; that needs measuring on real interval
data, and a second sort order is the remedy if it matters.

## Ordered facets

Boundaries are `lower` keys; bucket `k` is `[b(k-1), b(k))`.

- **A dated value counts in every bucket its `[q_lo, q_hi]` overlaps**: from the bucket of
  `q_lo` to the bucket of `q_hi`, an open start reaching the first bucket and an open end the
  last. A record dated `0812` counts in both halves of a facet split at `0812-07`. Bucket
  counts can therefore sum to more than the number of records, and the facet says so:
  `FacetResult::spans = "a dated value counts in every bucket it overlaps"` (the MCP server
  passes it through as `"spans"`). `missing` is still the matching records with no indexed
  value.
- **A number facet is unchanged**: one bucket per value, no `spans`.

## What is not indexed, and saying so

A value `date_bounds` cannot read is not in the ordered store. It is still in the tile's `data`
and hydrates as written; it cannot match a range, `before` or `after`, and counts as `missing`
in a facet. Today that is every EDTF form beyond a plain date.

The emitter counts, per `(model, node)`, after the tier's row and field cuts:

```json
"date_coverage": [
  { "graph_id": "…", "node_id": "…", "nodegroup_id": "…", "datatype": "edtf",
    "values": 76760, "unindexed": 9399,
    "examples": ["-0001-21", "-0002-01/0008", "-0002-03~", "-0002-06~", "-0002/0010"] }
]
```

- In `manifest.json`, additive, skipped when the head has no dated values, covered by the
  `snapshot_id` like the rest of the manifest. A field with values and nothing unindexed has an
  entry with `unindexed: 0`.
- `examples`: up to five distinct values, the lexicographically smallest (so the manifest does
  not depend on ingest order), each cut to 64 characters.
- **Tier.** A tile in an excluded nodegroup and a record outside the tier are skipped before
  the count, so a withheld field or record contributes no count and no example
  (`a_tier_excluded_field_or_record_contributes_no_count_and_no_example`). The examples that do
  appear are values the head already carries in `data`.
- **stderr**, one line per field with anything unindexed:
  `ros-madair-emit: 9399 of 76760 edtf values of 'built' (graph …) are not in the ordered store: only YYYY[-MM[-DD]] is readable yet (e.g. …)`.
- **`DuckReader::date_coverage()` / `date_coverage_of(node_id)`**: the layers' entries merged
  per field. Counts are summed over layers, so they are upper bounds when an overlay re-emits
  records; a slice reports its source head's counts; a field in a nodegroup any layer's tier
  excludes has no entry; the glob openers read no manifest and report nothing.
- **MCP.** `overview` lists, per model, `dates_not_indexed`: field, `values`, `not_indexed`, the
  examples and the note "N of M dated values are not indexed: uncertain, approximate, interval
  and season forms are not readable yet". A `query` whose condition (`range`, `before`,
  `after`) or `ordered` facet touches such a field carries one note per field in `notes`.

## Measurements

1M-edge corpus with dates (`gen_hop_corpus --edges 1000000 --seed 42 --dates`: 76,760
`Building.built` edtf values of which 12% are not plain dates, 76,760 `Person.born` dates,
76,760 `Person.height` numbers; everything else identical to the plain 1M corpus). Native
`DuckReader::open_layers`, 8 threads, p50 of 20 warm runs, three alternating runs of each
binary, the third shown. Format 7 is `feat/multihop` 667dc26 with the same harness
(`examples/date_bench.rs`). Other builds were running on the machine; run-to-run spread is
about ±0.5 ms on the counts.

| Case | Format 7 rows | p50 ms | Format 8 rows | p50 ms |
|---|---|---|---|---|
| `built` in 0800 (one year) | 30 | 1.7 | 30 | 4.7 |
| `built` 0800 to 0809 | 340 | 1.9 | 323 | 4.4 |
| `built` -0500 to -0401 | 3,425 | 2.6 | 3,372 | 4.3 |
| `built` -1200 to 0812 (all) | 69,070 | 4.8 | 67,361 | 7.4 |
| `built` 0812-03 to 0812-06 | 9 | 1.7 | 21 | 4.4 |
| `born` in 1970 | 722 | 2.2 | 722 | 4.5 |
| `born` on 1970-06-15 | 2 | 1.8 | 2 | 4.3 |
| `height` 150.0 to 160.0 (number) | 12,834 | 3.0 | 12,834 | 3.0 |
| `height` = 171.3 (number) | 115 | 1.8 | 115 | 1.9 |
| facet `built` by century, all Buildings | | 28.9 | | 42.5 |
| facet `built` by century, within a century | | 8.7 | | 15.4 |
| facet `born` by decade, all Persons | | 28.4 | | 44.0 |
| facet `height` by 10, all Persons (number) | | 28.7 | | 28.5 |

Reading it:

- **The row counts differ, and that is the point.** Format 7 indexed 69,070 `built` values;
  1,709 of them were qualified months and mixed-precision intervals stored as a bare year.
  Format 8 indexes 67,361 and reports 9,399 unindexed. "March to June 812" goes from 9 records
  to 21: the twelve dated only `0812` now match.
- **A date range costs about 2.5 ms more natively** (1.7 to 4.4 ms). That is the two
  `IS NULL` branches: each is a scan to plan and open even though it reads nothing. The plain
  two-sided conjunction alone measured about 0.4 ms over format 7. See "Not done".
- **Numbers are unchanged** in time, as they are in SQL.
- **A date facet costs about 14 ms more** (29 to 43 ms over 77k values): the
  `unnest(range(lo_bucket, hi_bucket + 1))` that places a value in every bucket it spans.

Bytes over HTTP, one file, a fresh connection per statement (`bench/multihop/range_log_server.py`),
node `built` (67k rows, 9 row groups; the whole node is 571 kB):

| Statement | Requests | Body bytes |
|---|---|---|
| format 7, `q_ordered BETWEEN` a decade | 4 | 82,586 |
| format 8, the three-branch overlap, same decade | 5 | 99,038 |
| format 8, plain `q_lo <= hi AND q_hi >= lo` (no NULL handling) | 5 | 99,038 |
| format 8, single scan with `OR … IS NULL` | 23 | 238,868 |
| format 8, upper bound only, `q_hi >= k` (k near the end) | 3 | 28,009 |
| format 8, `q_hi < k` (k near the start) | 4 | 82,984 |
| format 8, `q_lo > k` (k near the end) | 4 | 29,850 |

Store size and emit:

| | Format 7 | Format 8 | |
|---|---|---|---|
| `ordered_<Building>.parquet` (one edtf node) | 995,393 B (69,070 rows) | 1,106,760 B (67,361 rows) | +11%, +14% per row |
| `ordered_<Person>.parquet` (a date and a number node) | 2,117,974 B | 2,315,679 B | +9% |
| whole head | 68,610,168 B | 68,920,181 B | +0.45% |
| emit, wall clock | EMIT7 | EMIT8 | EMITNOTE |

## Tests

- `ros-madair-handlers`: every row of the hand-off's table with today's expected result, the
  shapes that are refused, and every year, month and day from -2000 to 1000 (contiguous,
  monotonic, the leap rule on both sides of year 0).
- `ros-madair-duck/tests/date_intervals.rs`: the store's columns; overlap; `before` / `after`;
  numbers; spanning facets; `date_coverage` and its tier case; an overlay shadowing both bounds;
  an offline slice; NULL bounds (a hand-rewritten store, since nothing emits them yet); a sparse
  sample of -2000 to 1000 through emit, head and query against a brute-force overlap; the format
  7 refusal.
- `ros-madair-compile`, `ros-madair-wasm`, `ros-madair-mcp/tests/tools.rs`: the SQL shapes, the
  two-ended `quantizeOrdered`, the MCP conditions, notes and overview.

## alizarin 153

ALIZARIN153

## Not done

- **A cheaper native date range.** When no layer holds an open bound the two `IS NULL` branches
  are dead weight (about 2 ms). The manifest could say whether any open bound was written and
  the reader could pass that to the compiler, which would then emit the plain conjunction.
  That is a new compiler capability flag through `compile_query` and the wasm `compile(…)`
  argument list, so it was left out of a change that already moves the format.
- **A cheaper date facet**, for the common case where every value fits one bucket.
- **`approximate` / `uncertain` in queries.** Stored, always false, not yet filterable or
  returned.
- **Pruning on long intervals** is unmeasured: there are none to measure until alizarin's
  parser is in.
- **`date_coverage` under overlays** is a sum, not a recount.
