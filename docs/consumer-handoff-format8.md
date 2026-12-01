# Format 8 for consumers: dates are intervals

**From:** Rós Madair, `feat/date-intervals` (format 8, alizarin pins `=2.0.0-alpha.153`).
**Audience:** anyone who reads RM heads: a duckdb-wasm page using the `ros-madair` wasm
compiler, a page or script with its own SQL over the Parquet, and anyone running the emit binary.
**Stands alone.** Design and measurements: `docs/design/date-intervals.md`.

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
new columns. Register `ordered_index` over the format 8 files exactly as before
(`SELECT *`, so every column is there).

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
  `scopeNotes` in any shape other than `{"en": [{"id": "…", "value": "…"}]}` is now rejected
  whole, and its collection is missing from the head. Watch the emit's stderr for
  `Failed to parse JSON collection … not a valid SkosCollection`.

## The MCP server

- `{"range": {"path": F, "from": A, "to": B}}`: unchanged shape, overlap semantics; `to` now
  reaches the END of B.
- `{"range": {"path": F, "in": X}}`: new, one value for both ends.
- `{"before": {"path": F, "value": X}}`, `{"after": {"path": F, "value": X}}`: new.
- `ordered` facets on a date field carry `"spans"`.

## Checklist

1. Re-emit with the format 8 binary; read its stderr for unindexed values.
2. Upgrade the wasm package and crates to the same release.
3. For every range you build on a date field: `hi` from `quantizeOrdered(…, "upper")`.
4. Replace any "before" / "after" you built from an open-ended `range` with the new leaves, if
   you meant "wholly before / after".
5. Hand-written SQL: `q_ordered` → the two-branch overlap above.
6. Facet UI: handle `spans`.
7. Read `date_coverage` and surface `unindexed`.
