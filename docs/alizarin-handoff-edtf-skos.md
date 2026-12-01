# Hand-off to alizarin: EDTF bounds, and SKOS labels beyond the preferred one

**From:** Rós Madair, `feat/multihop` (format 7, alizarin pins `=2.0.0-alpha.152`) · 1 Dec 2026
**Audience:** alizarin maintainers.
**Status:** two asks, neither started. RM does not edit alizarin; it consumes published crates.
**How this was established:** by reading `alizarin-core` 2.0.0-alpha.152 as published on
crates.io. Where a behaviour is stated below as "by reading", nobody has run that value through
the function; treat it as a test to write first.

**Short version**

1. **EDTF.** `quantize_date` / `quantize_date_upper` read `YYYY[-MM[-DD]]` only. Every other EDTF
   form is unorderable, and a few are read as something they are not. RM needs one function that
   gives an EDTF value's lower and upper day and its qualifiers, shared by whoever writes an index
   and whoever builds a query. RM's side of it (a second bound in the ordered store) is a format
   bump waiting on this.
2. **SKOS.** The SKOS parser reads `skos:altLabel` and `skos:scopeNote` triples, but `SkosConcept`
   has nowhere to carry them, so they are dropped. RM measured that these two are where most of
   its term-resolution quality comes from, and currently works around the gap with a second
   loader.

Both can ship in one release. Section 4 lists what RM needs to know about that release.

---

## 1. EDTF: one function for bounds and qualifiers

### 1.1 What exists (alpha.152)

- `quantize::quantize_date(s) -> Option<i64>`: `YYYY[-MM[-DD]]`, leading `-` for years before 0,
  time suffix ignored. Missing month and day default to 1.
- `quantize::quantize_date_upper(s) -> Option<i64>`: the same grammar, giving the last day the
  string covers (`1860` → 1860-12-31).
- `datatype_fold`: `Builtin::Date | Builtin::Edtf` take their `(lower, upper)` from those two; an
  `edtf` value that either function returns `None` for is skipped and counted.
- `type_coercion::scalars::is_valid_edtf`: accepts any string starting with a digit, `-` or `X`.
- `datatype_index`: `date` and `edtf` are `IndexClass::Ordered`, keys are the raw strings.

RM's emitter calls `quantize_date` on the first key and stores one day number per value. It does
not use `quantize_date_upper`.

### 1.2 What goes wrong

A consumer whose dates are all EDTF (cairn-world: a fictional chronology, years about -1200 to
812) reported these at alpha.24. The code path is unchanged at alpha.152.

| Value | Meaning | Today |
|---|---|---|
| `0812`, `-0400`, `0812-03-15` | plain | Ordered. RM indexes the first day only, so a bare year is a point |
| `0812-21` | spring 812 | Unorderable (month 21). `quantize_date_upper("1850-21")` is tested to be `None` |
| `0812?`, `-0400~`, `0812%` | uncertain, approximate, both | Unorderable (the year does not parse) |
| `08XX`, `0812-XX` | unspecified digits | `08XX` unorderable. `0812-XX`, by reading: the year 812 (month fails to parse and defaults) |
| `-1188~/-0188~`, `0800/0812` | interval | Unorderable |
| `../0812`, `0812/..`, `/0812` | open or unknown end | Unorderable |
| `1850-01/1860` | interval whose start has a month | **By reading: read as 1850.** The year parses, `01/1860` does not, so the month defaults: lower 1850-01-01, upper 1850-12-31 |
| `2004-06~` | approximately June 2004 | **By reading: read as the whole of 2004**, with nothing to say it was qualified |

The last two rows are the ones to fix first: a value whose year parses but whose month or day
does not is silently read as the bare year. The others are honest misses (alizarin's fold counts
them; RM's emitter currently does not, which RM is fixing on its side).

### 1.3 The ask

One public function in `alizarin_core::quantize`, used by `datatype_fold`'s `bounds` and offered to
callers:

```rust
pub struct DateBounds {
    /// First day the value can mean; None = open or unknown start.
    pub lower: Option<i64>,
    /// Last day the value can mean, INCLUSIVE, in the same space as quantize_date_upper;
    /// None = open or unknown end.
    pub upper: Option<i64>,
    pub approximate: bool, // `~` or `%` anywhere in the value
    pub uncertain: bool,   // `?` or `%` anywhere in the value
}

/// None only when the value cannot be read at all.
pub fn quantize_edtf(s: &str) -> Option<DateBounds>;
```

- **Inclusive upper** is proposed because `quantize_date_upper` and the fold already use it. The
  consumer's own proposal used an exclusive upper; in whole days the two are one apart, and RM can
  store either. Pick one and say so in the doc comment: the point is that there is one.
- **Qualifiers leave the bounds as written.** A reader may widen an approximate date; the function
  should not.
- **`quantize_date` and `quantize_date_upper` keep their grammar**, but a string that is not wholly
  `YYYY[-MM[-DD]]` (plus the ignored time suffix) should return `None`, not the bare year. That is a
  behaviour change for the two bold rows above and for nothing that was right before.
- **Plain `date` values** go through the same function and come out with `lower` and `upper` from
  the two existing functions and both flags false.

### 1.4 Forms and expected bounds

Bounds are given as calendar dates (proleptic Gregorian); the day numbers follow from
`days_from_civil`.

| Form | Example | lower | upper | flags |
|---|---|---|---|---|
| Year | `0812` | 0812-01-01 | 0812-12-31 | |
| Year before 0 | `-0400` | -0400-01-01 | -0400-12-31 | |
| Year 0 | `0000` | 0000-01-01 (day -719528) | 0000-12-31 | |
| Month | `0812-03` | 0812-03-01 | 0812-03-31 | |
| Day | `0812-03-15` | same day | same day | |
| Season 21 spring | `0812-21` | 0812-03-01 | 0812-05-31 | |
| Season 22 summer | `0812-22` | 0812-06-01 | 0812-08-31 | |
| Season 23 autumn | `0812-23` | 0812-09-01 | 0812-11-30 | |
| Season 24 winter | `0812-24` | 0812-12-01 | 0813-02-28 | |
| Uncertain | `0812?` | as `0812` | as `0812` | uncertain |
| Approximate | `-0400~` | as `-0400` | as `-0400` | approximate |
| Both | `0812%` | as `0812` | as `0812` | both |
| Qualified month | `2004-06~` | 2004-06-01 | 2004-06-30 | approximate |
| Unspecified year digits | `08XX` | 0800-01-01 | 0899-12-31 | |
| Unspecified month | `0812-XX` | 0812-01-01 | 0812-12-31 | |
| Unspecified day | `0812-03-XX` | 0812-03-01 | 0812-03-31 | |
| Interval | `0800/0812` | 0800-01-01 | 0812-12-31 | |
| Interval, mixed precision | `1850-01/1860` | 1850-01-01 | 1860-12-31 | |
| Interval, qualified ends | `-1188~/-0188~` | -1188-01-01 | -0188-12-31 | approximate |
| Open start | `../0812` | None | 0812-12-31 | |
| Open end | `0812/..` | 0812-01-01 | None | |
| Unknown start | `/0812` | None | 0812-12-31 | |
| Unknown end | `0812/` | 0812-01-01 | None | |

Decisions these rows assume, each of which is alizarin's to change:

- **Seasons are the northern-hemisphere meteorological quarters**, as the consumer proposed. EDTF
  itself does not fix them. If that is unacceptable as a default, a season could return bounds for
  the whole year with a flag; say which.
- **Winter runs into the next year.** `0812-24` ends in February 813.
- **Open and unknown ends are both `None`.** The distinction is lost. RM has no use for it today.
- **A qualifier on one end of an interval sets the flag for the whole value.**

Out of scope, expected to return `None` and be counted by the fold: sets and one-of lists
(`[1667,1668]`, `{1667,1668}`), the level 2 season codes 25 to 41, `Y`-prefixed long years,
exponential years, significant digits (`1950S2`), and group qualification (`2004-06-11?` with
per-component marks). If any of these is cheap, more is welcome, but none is asked for.

### 1.5 Tests RM would like to see upstream

- Every row of 1.4.
- **The consumer's range:** every form above across years **-2000 to 1000**, including year 0 and
  the leap rule on both sides of it. `days_from_civil` is exact there; nothing has exercised it.
- **Monotonic:** for plain values, `lower` strictly increases with the date, as the existing
  ordering test asserts for `quantize_date`.
- **Fold agreement:** `datatype_fold` over `edtf` gives `min_day` / `max_day` equal to the least
  `lower` and greatest `upper` of the same values, and counts as skipped exactly the values for
  which `quantize_edtf` is `None`. An open end makes the corresponding summary bound open (say how
  the summary writes that).
- **The two regressions:** `1850-01/1860` and `2004-06~` no longer read as a bare year, through
  `quantize_date`, `quantize_date_upper` and the fold.

### 1.6 Smaller points

- `is_valid_edtf` could call the parser, so that coercion accepts what can be read and reports
  what cannot. If coercion must stay permissive, a separate "is orderable" answer would do.
- Exposing `quantize_edtf` through the NAPI, wasm and Python bindings would let consumers drop
  their own readers (cairn-world carries `src/edtf.mjs` for exactly this).

### 1.7 What RM does once this lands

Not alizarin's work; listed so the shape of the function can be judged against its use.

- The ordered store gains an upper bound and the two flags (format bump, RM's gate).
- A date range predicate becomes an overlap test, `lower <= hi AND upper >= lo`, with `None` open.
- Until then, and independent of alizarin: RM's emitter will count values it could not index, per
  field, and report them, and can start using `quantize_date_upper` for plain years and months.

---

## 2. SKOS: carry alternative labels, hidden labels and scope notes on a concept

### 2.1 What exists (alpha.152)

- `skos.rs` defines `SKOS_ALT_LABEL` and `SKOS_SCOPE_NOTE`. The triple reader stores
  `prefLabel` and `altLabel` literals in `labels` (tagged with the predicate) and `scopeNote`
  literals in `scope_notes`.
- `SkosConcept` has `id`, `uri`, `pref_labels`, `source`, `sort_order`, `children`. There is no
  field for the other two, so for a concept they are read and then dropped. (Alternative labels
  are built for the scheme itself.)
- `skos:hiddenLabel` is not read.
- `RdmConcept` (`rdm_cache.rs`) does have `altLabels`, as plain strings per language.

### 2.2 Why RM cares

RM resolves a caller's guess ("perspex", "black glassy volcanic stone") to a concept. Measured on
5,563 Getty AAT concepts:

- **Synonyms come from stored alternative labels, not from any model.** With them, 15 of 18
  synonym guesses resolve; without, 0. A sentence-embedding model did not close that gap (it lifts
  the right term into the first ten offered 17% of the time).
- **Descriptions only match against scope notes.** For a paraphrase using none of a label's words,
  the right term is in the first ten offered 10% of the time against labels and 70% against
  scope-note vectors.

A head built from SKOS XML through `SkosCollection` therefore gets neither. RM's workaround is a
second loader for the `RdmCollection` JSON form (`ros-madair-emit`, `load_rdm_collections`), which
alizarin's SKOS loader rejects. RM would like to delete it.

### 2.3 The ask

On `SkosConcept`, three optional fields:

```rust
#[serde(default, rename = "altLabels", skip_serializing_if = "HashMap::is_empty", ...sorted)]
pub alt_labels: HashMap<String, Vec<SkosValue>>,     // by language
#[serde(default, rename = "hiddenLabels", skip_serializing_if = "HashMap::is_empty", ...sorted)]
pub hidden_labels: HashMap<String, Vec<SkosValue>>,  // by language
#[serde(default, rename = "scopeNotes", skip_serializing_if = "HashMap::is_empty", ...sorted)]
pub scope_notes: HashMap<String, Vec<SkosValue>>,    // by language
```

- **Filled by the parser** from the triples it already collects, plus `skos:hiddenLabel`.
  `skos:definition` could feed `scope_notes` or a field of its own; RM treats both as "a sentence
  about the concept" and has no preference.
- **Value ids** by the existing `generate_value_id(scheme, lang, value)`, as the scheme-level
  alternative labels use, so an alternative label is addressable the way a preferred label is.
- **Written back** by `collection_to_skos_xml`, so a round trip keeps them.
- **Absent means absent in the output.** With `skip_serializing_if`, a collection that has none of
  these serialises byte-for-byte as it does today. A consumer downstream uses a hash of its build
  output as an acceptance test, so this matters.
- **Order within a language** stable (input order, or sorted; say which), for the same reason.
- If `RdmConcept` and `SkosConcept` could agree on one shape for these (`RdmConcept.altLabels` is
  strings, with no ids), RM would read whichever is canonical.

### 2.4 Tests RM would like to see upstream

- SKOS XML with two alternative labels in two languages, one hidden label and one scope note on a
  concept: all present on the parsed `SkosConcept`, and again after XML → collection → XML →
  collection.
- A collection with none of them: serialised JSON identical to alpha.152's.
- A concept in two collections keeps its labels in both.

---

## 3. Not asked for here

Recorded so they are not mistaken for requests: in-text references as a datatype (still being
thought through on the consumer side; a sibling link node may be enough), and anything to do with
layer composition.

## 4. The release these would ship in

- alizarin's `release/2.0` is 12 commits past `v2.0.0-alpha.152` in the checkout RM can see, three
  of them marked breaking (card traversal on both ORMs; Python view models in snake_case; removal
  of unused native APIs). RM uses `alizarin-core`, `alizarin-clm-core` and `alizarin-extension-api`
  only, with exact pins.
- **In the reply, please say** which of those commits change anything exported by those three
  crates, so RM's bump can be planned with the rest.
- RM will move its pins in one step when the release is on crates.io, as before.

## 5. What to send back

- The released version, and the answers to the decisions in 1.3 and 1.4 (upper inclusive or
  exclusive; seasons; open against unknown ends) and 2.3 (`definition`; ordering; one shape or two).
- Anything in 1.4 that was left returning `None`.
- The point in section 4.
