# Dated values as intervals (FORMAT_VERSION 8)

Status: as built on `feat/date-intervals`, alizarin pins `=2.0.0-alpha.153`. This is section 1.7
of `docs/alizarin-handoff-edtf-skos.md` ("what RM does once this lands"), with the parser the
hand-off asked for now in use. Consumers: `docs/consumer-handoff-format8.md`.

## The problem

Up to format 7 the ordered store held one day number per dated value, the first day it could
mean. A record dated `0812` was the point 1 January 812, so "March to June 812" did not find
it; every EDTF form beyond `YYYY[-MM[-DD]]` was silently absent; and some forms were stored
under a date they do not mean, because the year happened to parse (`1850-01/1860` as 1850,
`2004-06~` as 2004). Nothing counted what was left out.

## One function reads a date

`ros_madair_handlers::date_bounds(datatype: &str, raw: &str) -> Option<DateBounds>`, next to
the number quantiser. `DateBounds` is alizarin's type, re-exported:

```rust
pub struct DateBounds {
    pub lower: Option<i64>,   // first day the value can mean; None = open / unknown start
    pub upper: Option<i64>,   // last day, INCLUSIVE; None = open / unknown end
    pub approximate: bool,    // `~` or `%`
    pub uncertain: bool,      // `?` or `%`
}
```

Days are counted from 1970-01-01 in the proleptic Gregorian calendar (year 0 exists and is a
leap year; 0000-01-01 is day -719528).

The emitter calls it for every `date` / `edtf` value. The query side calls it for every range
endpoint, `before` / `after` value and facet boundary
(`ros_madair_compile::quantize_ordered_bounds`, which the MCP server and the wasm
`quantizeOrdered` go through). Nothing else in RM turns a date string into a day number.

It is a thin delegation, split by the field's datatype exactly as alizarin's own summaries
(`datatype_fold`) split it, so the index and the summaries agree about every value:

| Field | Read by | Reads |
|---|---|---|
| `edtf` | `alizarin_core::quantize::quantize_edtf` | plain dates; `?` `~` `%` after a date; seasons 21 to 24; `X` digits; intervals; open and unknown ends |
| `date` (and anything else) | `quantize_date` (lower) and `quantize_date_upper` (upper) | a plain date `YYYY[-MM[-DD]]`, with an ignored time suffix; flags false |

What each form gives, on an `edtf` field (all rows of the hand-off's table hold):

| Form | Example | lower | upper | flags |
|---|---|---|---|---|
| Year, month, day | `0812`, `0812-03`, `0812-03-15` | first day | last day | |
| Year before 0, year 0 | `-0400`, `0000` | 1 January | 31 December | |
| Season | `0812-21` … `0812-24` | spring March, summer June, autumn September, winter December | May, August, November, **next** February | |
| Qualified | `0812?`, `-0400~`, `0812%`, `2004-06~` | as unqualified | as unqualified | uncertain / approximate / both |
| Unspecified digits | `08XX`, `-04XX`, `0812-XX`, `0812-03-XX` | least value | greatest value | |
| Interval | `0800/0812`, `1850-01/1860`, `-1188~/-0188~` | start's lower | end's upper | either end's |
| Open or unknown end | `../0812`, `/0812`, `0812/..`, `0812/` | `None` on the open side | | |

Not read, on either kind of field, and therefore not indexed: sets and one-of lists (`[..]`,
`{..}`), seasons 25 to 41, `Y` and exponential years, significant digits (`1950S2`), qualifiers
inside a date (`2004?-06-11`), an interval that starts after it ends, a day its month does not
have (`2021-02-29`), anything malformed. On a `date` field, every EDTF form beyond a plain date.

RM adds nothing and removes nothing. That includes alizarin's leniencies: surrounding
whitespace, anything after a `T` or a space, a year of other than four digits. `date_bounds` is
the one place to change if RM ever needs to differ from alizarin.

**History of this function.** It was first built against alizarin alpha.152, which had no EDTF
parser and misread a string whose year parsed. For that release RM accepted only a string that
was wholly `YYYY[-MM[-DD]]` and counted the rest. alpha.153 published `quantize_edtf` and made
the two plain functions strict while this work was in progress, and the body became the
delegation above. No caller, column or predicate changed in the swap; that was the point of the
shape.

## The store

`ordered_<graphid>.parquet`, the `ordered_index` view. One row per (tile, ordered node, value):

| column | type | meaning |
|---|---|---|
| `resource_id`, `tile_id`, `nodegroup_id`, `node_id` | VARCHAR | where the value is |
| `q_lo` | BIGINT, nullable | date/edtf: first day; number: the value, fixed-point. NULL = open or unknown start |
| `q_hi` | BIGINT, nullable | date/edtf: last day, inclusive; number: equal to `q_lo`. NULL = open or unknown end |
| `approximate` | BOOLEAN | an edtf value marked approximate; false for a date or a number |
| `uncertain` | BOOLEAN | an edtf value marked uncertain; false for a date or a number |
| `open_ends` | TINYINT | which bound is NULL: 0 none, 1 `q_lo`, 2 `q_hi`, 3 both |

Sorted `(node_id, open_ends, q_lo, q_hi, resource_id, tile_id, nodegroup_id)`, row groups of
8192.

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
pruning are unchanged; the cost is the extra columns on disk (see the measurements).

**Open ends: NULL, plus `open_ends`.** A NULL bound is the honest encoding, and a row-group
min/max cannot see it. Measured on bundled DuckDB 1.5.6 over HTTP: `q_lo IS NULL` on a column
with no NULL at all reads nothing, but once ONE row group holds a NULL the same predicate reads
`q_lo` for every row group of the file (169 kB of a 494 kB node, 22 requests): row groups are
not pruned on `IS NULL` by their null counts. So a single open-ended value would tax every
query on its field. `open_ends` is the fix: a redundant small integer that leads the sort, so
a node's open rows sit together after its closed ones and `open_ends > 0` prunes to their row
groups by min/max (45 kB in 5 requests in the same measurement: the one row group that holds
them). The closed rows' order by `q_lo` is undisturbed. It is an integer and not a boolean
because DuckDB prunes row groups on an integer's min/max, but for a boolean it read the column
of every row group to filter it (the same bytes, one more request per row group).

**Upper bound: inclusive.** As `quantize_date_upper`, `quantize_edtf` and alizarin's fold have
it. The consumer's proposal used an exclusive upper; in whole days the two differ by one.

**Layers and slices.** The layered `ordered_index` view (`shadow_set_union_under`) and the
offline-slice excise both select `*`, so the columns ride along; an overlay that re-emits a
tile hides both bounds (and a NULL bound) of the row beneath it, and a tile re-emitted with an
unreadable or absent date hides the row and adds none. The tier cuts happen before the ordered
rows are made.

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
| a missing end, or an endpoint that is itself open (`../0812`) | the sentinels `i64::MIN + 1` / `i64::MAX` |

So a record dated `0812` matches "March to June 812", "in 0812-06" and "in 812"; it is not
before June 812 and not after March 812. `0812-03` does not match "in 0812-06"; it is before
June 812. Qualifiers on a query endpoint are ignored (the bounds are used as written).

**What existed before.** There were no comparison operators: the IR had `Range` only, and the
MCP server's `range` took `from` / `to` with either end optional. So `before` and `after` are
new leaves with the strict whole-value meaning, and nothing conflicted. A one-ended `range`
keeps the meaning it now gets from overlap: `{"range": {"from": "0812"}}` is "some day of the
value is on or after 1 January 812" (it includes a record that starts earlier and runs into
812, and every value with an open end), where `{"after": "0811"}` is "it begins after 811". On
point values (full days, numbers) the two coincide, as they did in format 7.

`Not(Range)` on a multi-valued field is "no value overlaps", as for every other leaf.

**The SQL for a date range** is two branches:

```sql
SELECT DISTINCT resource_id FROM (
  SELECT resource_id FROM ordered_index WHERE node_id = '…' AND q_lo <= :hi AND q_hi >= :lo
  UNION ALL
  SELECT resource_id FROM ordered_index WHERE node_id = '…' AND open_ends > 0
     AND (q_lo IS NULL OR q_lo <= :hi) AND (q_hi IS NULL OR q_hi >= :lo)
) o
```

The obvious single scan, `(q_lo <= :hi OR q_lo IS NULL) AND (q_hi >= :lo OR q_hi IS NULL)`,
is not pushed into the Parquet scan and loses the row-group pruning over HTTP: on a field with
no open value, 239 kB in 23 requests against 99 kB in 5. In the first branch a NULL bound
simply fails the comparison, so open rows are never matched there and never matched twice.

**Pruning, including the upper bound alone.** `q_hi` follows `q_lo` closely for most dated
values and equals it for numbers, so its row-group min/max are near-sorted too, and an
upper-bound-only predicate prunes (table below). How well depends on how long the field's
values are relative to the range it covers: a store of years and days prunes on `q_hi` as it
does on `q_lo`; decade-long intervals and `XX` centuries spread each row group's `q_hi` and a
query reads more. The corpus below has both, on purpose.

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
in a facet.

The emitter counts, per `(model, node)`, after the tier's row and field cuts:

```json
"date_coverage": [
  { "graph_id": "…", "node_id": "…", "nodegroup_id": "…", "datatype": "edtf",
    "values": 76760, "unindexed": 12, "examples": ["Y12000", "[0812,0813]"],
    "approximate": 2352, "uncertain": 1213, "open_ended": 1189 }
]
```

- In `manifest.json`, additive, skipped when the head has no dated values, covered by the
  `snapshot_id` like the rest of the manifest. A field with values and nothing unindexed has an
  entry with `unindexed: 0`.
- `examples`: up to five distinct unindexed values, the lexicographically smallest (so the
  manifest does not depend on ingest order), each cut to 64 characters.
- `approximate`, `uncertain`, `open_ended`: how many INDEXED values are so marked or have a NULL
  bound (absent when 0), so a reader knows whether those columns are ever set without scanning.
- **Tier.** A tile in an excluded nodegroup and a record outside the tier are skipped before
  the count, so a withheld field or record contributes no count and no example
  (`a_tier_excluded_field_or_record_contributes_no_count_and_no_example`). The examples that do
  appear are values the head already carries in `data`. `nodegroup_id` is there so a reader
  composing layers can drop an entry for a field another layer's tier excludes.
- **stderr**, one line per field with anything unindexed:
  `ros-madair-emit: 12 of 76760 edtf values of 'built' (graph …) are not in the ordered store: EDTF sets, seasons 25 to 41, long (Y) years, qualifiers inside a date and malformed values are not readable (e.g. …)`.
- **`DuckReader::date_coverage()` / `date_coverage_of(node_id)`**: the layers' entries merged
  per field. Counts are summed over layers, so they are upper bounds when an overlay re-emits
  records; a slice reports its source head's counts; a field in a nodegroup any layer's tier
  excludes has no entry; the glob openers read no manifest and report nothing.
- **MCP.** `overview` lists, per model, `dates_not_indexed`: field, `values`, `not_indexed`, the
  examples and a note. A `query` whose condition (`range`, `before`, `after`) or `ordered`
  facet touches such a field carries one note per field in `notes`.

## Qualified values

`approximate` and `uncertain` are stored and left out of matching: a qualified value matches by
its bounds as written.

- `DuckReader::date_qualifiers(node_id, ids)` says which of a set of records carry a qualified
  value on a field (any of its values, for a multi-valued field).
- The MCP server uses it on each page of results: a result whose value on a date field of the
  query is marked says so, `"qualified": {"built": ["approximate"]}`, and the response notes how
  many such values the field has. It reads nothing for a field whose `date_coverage` shows no
  qualified value.
- **Not done:** a condition that excludes or requires qualified values. In SQL it is
  `AND NOT approximate`; in the IR it is a new field on `Range` / `Before` / `After`, which
  touches every construction of those leaves, so it was left for its own change.

## Measurements

1M-edge corpus with dates (`gen_hop_corpus --edges 1000000 --seed 42 --dates`): 76,760
`Building.built` edtf values over years -1200 to 812, of which 50% are years, 20% months, 18%
days and 12% other forms in equal parts (a season, `~`, `?`, a century as `YYXX`, a 12-year
interval, an open start `../Y`, a qualified month, a 10-year mixed-precision interval); 76,760
`Person.born` dates; 76,760 `Person.height` numbers. Everything else is identical to the plain
1M corpus. Native `DuckReader::open_layers`, 8 threads, p50 of 20 warm runs, three alternating
runs of each binary, the middle one shown. Format 7 is `feat/multihop` 667dc26 (alizarin 152)
with the same harness (`examples/date_bench.rs`). Other agents' builds were running on the
machine throughout: the spread between runs is about ±0.5 ms on the counts and several ms on
the facets, and runs taken under heavy load were discarded.

| Case | Format 7 rows | p50 ms | Format 8 rows | p50 ms |
|---|---|---|---|---|
| `built` in 0800 (one year) | 30 | 2.0 | 63 | 3.5 |
| `built` 0800 to 0809 | 340 | 2.2 | 394 | 3.3 |
| `built` -0500 to -0401 | 3,425 | 2.4 | 4,634 | 4.2 |
| `built` -1200 to 0812 (all) | 69,070 | 5.4 | 76,760 | 6.9 |
| `built` 0812-03 to 0812-06 | 9 | 1.8 | 59 | 2.9 |
| `born` in 1970 | 722 | 2.5 | 722 | 3.7 |
| `born` on 1970-06-15 | 2 | 2.2 | 2 | 3.3 |
| `height` 150.0 to 160.0 (number) | 12,834 | 3.7 | 12,834 | 3.8 |
| `height` = 171.3 (number) | 115 | 2.0 | 115 | 2.2 |
| facet `built` by century, all Buildings | | 29.5 | | 51.7 |
| facet `built` by century, within a century | | 9.5 | | 19.5 |
| facet `born` by decade, all Persons | | 28.7 | | 45.0 |
| facet `height` by 10, all Persons (number) | | 28.2 | | 29.1 |

Reading it:

- **The row counts differ, and that is the point.** Format 7 indexed 69,070 `built` values,
  1,709 of them qualified months and mixed-precision intervals stored as a bare year, and left
  7,690 out. Format 8 indexes all 76,760. "March to June 812" goes from 9 records to 59.
- **Numbers are unchanged** in time, as they are in SQL.
- **A date range costs 1.1 to 1.8 ms more natively** (about 2 ms to about 3.5 ms on the small
  cases). That is the second branch: a second scan of the view to plan and open, even when it
  prunes to nothing.
- **A date facet costs 16 to 22 ms more** over 77k values (about 29 ms to 45 to 52 ms): the
  `unnest(range(lo_bucket, hi_bucket + 1))` that places a value in every bucket it spans. The
  century facet's counts sum to 90,198 over 76,760 records, which is the spanning.

Bytes over HTTP, one file, a fresh connection per statement (`bench/multihop/range_log_server.py`),
node `built`, a ten-year range around -500:

| Statement | Requests | Body bytes |
|---|---|---|
| format 7, `q_ordered BETWEEN` (347 rows: first days only) | 4 | 82,586 |
| format 8, the two-branch overlap (1,309 rows) | 13 | 207,157 |
| … its first branch alone (515 rows) | 9 | 178,980 |
| … its second branch alone, `open_ends > 0` (794 open-start rows) | 5 | 44,561 |
| format 8, single scan with `OR … IS NULL` (1,309 rows) | 29 | 339,076 |
| format 8, `q_lo IS NULL` alone | 22 | 168,689 |
| format 8, `q_hi < k`, k near the start ("before") | 7 | 107,742 |
| format 8, `q_lo > k`, k near the end ("after") | 4 | 38,692 |
| the whole node, format 8 / format 7 | 21 / 18 | 494,439 / 468,202 |

The first branch reads 179 kB where format 7 read 83 kB. Two things are in that: the `q_hi`
column, and the long values this corpus has on purpose (3,448 of the 76,760 span more than a
year, up to a century), which widen each row group's `q_hi` range so that more row groups pass
`q_hi >= lo`. On the same file built from plain dates only (the alizarin 152 build of this
branch, where nothing else was readable) the same range read 99,038 bytes in 5 requests.

A field with no open value pays nothing for the second branch. `Person.born`, one year:

| Statement | Requests | Body bytes |
|---|---|---|
| format 7, `q_ordered BETWEEN` | 18 | 175,250 |
| format 8, first branch alone | 20 | 219,089 |
| format 8, the two-branch overlap | 20 | 219,302 |
| format 8, single scan with `OR … IS NULL` | 41 | 458,366 |

(`ordered_<Person>` holds two nodes, a date and a number, so one year of `born` reads more row
groups than a year of `built` does.)

Store size and emit:

| | Format 7 | Format 8 | |
|---|---|---|---|
| `ordered_<Building>.parquet` (one edtf node) | 995,393 B, 69,070 rows | 1,261,023 B, 76,760 rows | 14.4 to 16.4 B per row, +14% |
| `ordered_<Person>.parquet` (a date and a number node) | 2,117,974 B | 2,319,121 B | +9.5%, same rows |
| whole head | 68,610,168 B | 69,077,929 B | +0.7% |
| emit, wall clock | 26.7 s | 26.7 s | back to back; an earlier pair 25.4 s and 25.5 s. No measurable difference |

## Tests

- `ros-madair-handlers`: every row of the hand-off's table; what a `date` field refuses; every
  year, month and day from -2000 to 1000 (contiguous, monotonic, the leap rule on both sides of
  year 0) and, per year, seasons, qualifiers, `X` forms, closed, mixed, qualified, open and
  backwards intervals.
- `ros-madair-duck/tests/date_intervals.rs`: the store's columns, NULLs and flags; overlap;
  `before` / `after`; numbers; spanning facets; `date_coverage` and its tier case;
  `date_qualifiers`; an overlay shadowing both bounds and a NULL bound; an offline slice; an
  open start in a row group whose `q_lo` minimum is after the range asked for (20,000 values);
  a sparse sample of -2000 to 1000 in twelve forms through emit, head and query against a
  brute-force overlap; the format 7 refusal.
- `ros-madair-compile`, `ros-madair-wasm`, `ros-madair-mcp/tests/tools.rs`: the SQL shapes, the
  two-ended `quantizeOrdered`, the MCP conditions, notes, `qualified` and overview.
- The four pinned "byte-identical to before feature X" snapshot ids in `ros-madair-emit`'s tests
  were re-pinned: against the format 7 emitter the same input differs only in
  `manifest.format_version` and the `ordered_*.parquet` files.

## In a browser, and after the merge with `feat/multihop`

- **Browser.** `bench/wasm-browser` runs 18 date cases (range with overlap, in a year, ranges
  only open values can match, an interval as an endpoint, `before`, `after`, a spanning facet
  with and without a filter; on a single head and on base + overlay) in headless Chromium with
  duckdb-wasm over HTTP: 78 of 78 cases agree with the native reader, with either facet plan.
  The range only open-start values can match costs one 16 KiB request. Table in
  `bench/wasm-browser/README.md`, "third pass".
- **Unfiltered facets without the base semijoin** (`fix/text-refusal-facet-base`). Both arms of
  the ordered facet (spanning for dates, one bucket for numbers) take the semijoin from
  `in_base`, so with no `where` they read the store alone. `facets.rs` compares the default,
  entry-table and reference plans on a spanning `edtf` facet (a year, an interval, an open
  start, an open end, a season, an unreadable set) on one layer, under an overlay that clears,
  closes and replaces such values, and over a full head under a tiered one, and checks each
  against the fixture table.
- **Tier** (`fix/tier-cut-rest`, `fix/layered-reader`). `tier_absence.rs` now carries dated
  fields in an excluded nodegroup, in a nodegroup under it, and in the excluded model, with
  values that cannot be indexed (they would be `date_coverage` examples) and one that is (its
  day number would be a `q_lo`): the absence scan finds none of them, nor their node ids, in a
  tiered head, flat or partitioned. In a stack of the full head under the tiered one (either
  order), a date `Range` / `Before` / `After` / `OnTile` / `Not`, and a date facet under all
  three plans, are refused for those fields and for the excluded model.
- **Two reader fixes the stack case needed.** The composed `ordered_index` of such a stack still
  holds the full layer's rows, and its manifest still lists the excluded fields:
  `date_qualifiers()` now leaves out excluded nodegroups and the records of excluded models, and
  `date_coverage()` leaves out the fields of an excluded MODEL as it already did those of an
  excluded nodegroup.

## What else the alizarin 153 pin changed

Not dates, but it rides in the same re-emit, so it is recorded here:

- **`concept_labels.parquet` gains rows for SKOS XML sources.** alizarin 153 keeps a concept's
  `skos:altLabel` and `skos:scopeNote` and passes them to `RdmConcept`; RM's labels emitter
  already wrote out whatever `RdmConcept` held. With no change in RM, a head built from SKOS XML
  now has `alt` and `note` rows where it had preferred labels only. Hidden labels still do not
  arrive (`RdmConcept` has no field for them). `load_rdm_collections` and the emitter were left
  alone at the time; that loader has since been retired (`docs/alizarin-handoff-edtf-skos.md`,
  section 9).
- **A `SkosCollection` JSON file with `altLabels` / `hiddenLabels` / `scopeNotes` on a concept
  in any shape but `{lang: [{id, value}]}` is now rejected whole** ("not a valid
  SkosCollection") and its collection is absent from the head. Up to 152 those keys were
  unknown and ignored. RM's own test fixture carried them in made-up shapes and lost its
  collection; the fixture was corrected. A real export in a non-conforming shape would lose its
  vocabulary the same way, with only that warning on stderr. (Since then the emitter checks
  every vocabulary file first and fails, naming the file and the collection.)
- Nothing in RM failed to compile. RM reads no `datatype_fold` output.

## Not done

- **A condition on the qualifier flags** (above).
- **A cheaper date facet**, for the common case where every value fits one bucket.
- **A second sort order for `q_hi`.** If a field of long intervals needs "after X" to prune as
  well as "before X", the remedy is a second copy of the store sorted on `q_hi`, as the edge
  store has a reverse copy.
- **`date_coverage` under overlays** is a sum, not a recount.
- **Reading alizarin's fold summaries.** RM does not read `datatype_fold` output anywhere, so
  its new `null` `min_day` / `max_day` for open ends has nothing to break here.
