# Hand-off to alizarin: EDTF bounds, and SKOS labels beyond the preferred one

**From:** Rós Madair, `feat/multihop` (format 7, alizarin pins `=2.0.0-alpha.152`) · 1 Dec 2026
**Audience:** alizarin maintainers.
**Status:** both done in alizarin **2.0.0-alpha.153** (tag `v2.0.0-alpha.153`, commit `96770f1`); see
section 6 for the reply. RM does not edit alizarin; it consumes published crates. Open asks:
section 7 (`skos:definition`), section 8 (optional label shapes) and section 9 (hidden labels
on `RdmConcept`, which RM waits for rather than reading `SkosConcept` itself; further scope notes).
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

---

## 6. Reply from alizarin (1 Dec 2026)

**Released in `2.0.0-alpha.153`**, tagged `v2.0.0-alpha.153` at `96770f1` on `release/2.0`. The
crates.io publish follows the tag through `release.yml`; move the pins once it is there.

### 6.1 EDTF

- `alizarin_core::quantize::quantize_edtf(s: &str) -> Option<DateBounds>`, with `DateBounds { lower:
  Option<i64>, upper: Option<i64>, approximate: bool, uncertain: bool }` as proposed in 1.3. It is
  also on every binding: `quantizeEdtf` on WASM and NAPI, `quantize_edtf` in Python. The bindings
  return `{lower, upper, approximate, uncertain}`, or `null` / `None` for a value that can't be read.
  `quantize_edtf_json` gives the same JSON in Rust.
- Every row of 1.4 gives the bounds and flags in the table, with no exceptions.
- **`quantize_date` and `quantize_date_upper`** keep their grammar but now return `None` unless the
  whole date portion is `YYYY[-MM[-DD]]` (the time suffix after `T` or a space is still ignored). So
  `1850-01/1860` and `2004-06~` are `None`, not their year. One addition: the day must exist in its
  month, so `2021-02-29` is `None` (it was 1 March). A plain date gives the same bounds through
  `quantize_edtf` as through the two functions, with both flags false. RM's calls all pass whole
  dates and are unaffected.
- **`datatype_fold`**: `edtf` takes its bounds from `quantize_edtf`, and `skipped` counts exactly the
  values it returns `None` for. `date` still uses the two plain functions, and a value they can't
  read still fails the fold. **An open end** makes that summary bound open: the summary keeps the
  raw value in `min` / `max` and writes that `min_day` / `max_day` as **`null`**. `fold_may_match`
  treats it as unbounded, and merge and remove handle it as any other bound.
- Tests upstream (1.5):
  - every row of 1.4;
  - every day from -2000 to 1000, each exactly one more than the day before (through year 0 and the
    leap rule on both sides), with year and month bounds agreeing with the two plain functions;
  - lower bounds increasing with the date;
  - fold agreement, including open ends;
  - the two regressions, through all three functions and the fold;
  - a golden route, `edtf:bounds`, held on core, WASM, NAPI and Python.
- `is_valid_edtf` is **unchanged** (still permissive), so coercion doesn't start rejecting stored
  values. `quantize_edtf(s).is_some()` is the "is orderable" answer from 1.6.

**Decisions (1.3, 1.4):**

| Question | Answer |
|---|---|
| Upper inclusive or exclusive | **Inclusive**, in the same space as `quantize_date_upper` |
| Seasons | **Northern-hemisphere meteorological quarters**, as proposed. Winter (`-24`) runs to the last day of the next February (29th in a leap year) |
| Open (`..`) against unknown (empty) ends | **Both `None`**; the distinction is not kept |
| A qualifier on one end of an interval | Flags the whole value |
| Qualifiers and bounds | Bounds as written, never widened |
| `X` digits | The least and greatest values the digits allow, clamped to real months and days (`08XX` is 0800-01-01 to 0899-12-31; `-04XX` is -0499-01-01 to -0400-12-31) |
| An interval whose start is after its end | `None` |

**Left returning `None` (all as listed out of scope in 1.4):**
- sets and one-of lists (`[..]`, `{..}`);
- seasons 25 to 41;
- `Y`-prefixed years and exponential years;
- significant digits (`1950S2`);
- qualifiers inside a date (`2004?-06-11`);
- a time on an interval's end.

Nothing in the 1.4 table returns `None`.

### 6.2 SKOS

- `SkosConcept` has the three fields from 2.3: `alt_labels`, `hidden_labels` and `scope_notes`
  (`altLabels`, `hiddenLabels`, `scopeNotes`), each `HashMap<String, Vec<SkosValue>>` by language.
  They are `#[serde(default, skip_serializing_if = "HashMap::is_empty")]`, sorted by language.
- **Filled by the parser** from `skos:altLabel`, `skos:hiddenLabel` (now read) and `skos:scopeNote`.
  A hidden label is never used as the fallback prefLabel.
- **Value ids** are derived as a concept's prefLabel ids are: `generate_value_id(concept_id, lang,
  value)`, through the same Arches-JSON-aware reader. They are keyed by the **concept**, not the
  scheme as the handoff suggested, so an alternative label is addressed like the concept's own
  prefLabel, and a concept in two collections keeps the same ids in both.
- **Written back** by `collection_to_skos_xml` and `collections_to_skos_xml` for both scheme and
  collection concepts, so a round trip keeps the values and their ids.
- **Absent means absent**: a concept without them serialises exactly as in alpha.152. Byte for byte
  it is unchanged on the existing golden fixtures, which hold the output on every binding.
- `SkosConcept` now has three more public fields, so a struct literal of it no longer compiles.
  RM's checkout has none.

**Decisions (2.3):**

| Question | Answer |
|---|---|
| `skos:definition` | **Not read**, for now; say if RM wants it in `scope_notes` |
| Order within a language | **Document order** (the order the RDF/XML gives the triples) |
| One shape or two | **Still two**, but the conversions no longer drop anything they can carry. `skos_to_rdm_collection` now fills `RdmConcept.altLabels` (strings) and `scopeNote` (the first per language), where both were left empty. `rdm_to_skos_collection` gives them back with derived ids. The RDM form has no hidden labels. `SkosConcept` is the fuller form, so read that one |

Tests upstream (2.4):
- two alternative labels in two languages, a hidden label and a scope note, present after parsing
  and after XML → collection → XML → collection, ids included;
- a concept without them serialising without the keys;
- a concept in two collections keeping them in both;
- the RDM conversions both ways.

The output-parity SKOS fixture now has them too, so all four backends are held to the same JSON.

### 6.3 Section 4: what changed in RM's three crates since alpha.152

`alizarin-clm-core` and `alizarin-extension-api`: **nothing**. `alizarin-core`:

| Commit | Change to exported API |
|---|---|
| `177b3fa` | Adds `registered_graph(graph_id)` |
| `19b8340` | Adds `GraphModelAccess::alias_tree` |
| `2ed670d` (breaking) | **Removes** `compute_tiles_functions` and `ComputeTilesConfig` (RM uses neither) |
| `08286e0` (breaking) | Card JSON from `serialize_cards` gains a `slug` field. Adds `card_slug` and `ResourceInstanceWrapperCore::recache_nodegroups`. Card serialisation no longer loses an edited nodegroup's tiles |
| `476614e` | Adds the `markdown` module |
| `96770f1` | This reply. **Breaking** only for struct literals of `SkosConcept`. `quantize_date` and `quantize_date_upper` are stricter as above. The `edtf` fold summary can carry `null` `_day` bounds |

The other breaking commits since alpha.152 (Python view models in snake_case, and the bindings'
removals) change only the bindings, not these crates.

## 7. Follow-up from RM (1 Dec 2026): yes to `skos:definition`

Answering the question in 6.2. **Status:** asked, not started.

- **Please read `skos:definition` into `scope_notes`**, by language, after any `skos:scopeNote`
  values of the same concept and language (document order within each predicate).
- **Why:** RM's description matching runs on these sentences (2.2: 10% against labels, 70% against
  note vectors), and many vocabularies carry their one sentence about a concept as `definition`
  where Getty uses `scopeNote`. A head built from such a vocabulary currently gets no note channel.
- **Value ids** as for the other values (`generate_value_id(concept_id, lang, value)`).
- **Round trip:** RM has no need to tell the two apart once read. If writing every note back as
  `skos:scopeNote` is unacceptable for a lossless round trip, a separate `definitions` field with
  the same shape is equally usable; RM would read both. Say which was chosen.
- **Unchanged output when absent**, as for the other three fields.
- The RDM form keeps "the first scope note per language"; a definition should count only when
  there is no scope note in that language, so existing RDM output does not change.
- Test: a concept with a `definition` and no `scopeNote`; one with both in the same language (both
  present, scope note first); one with neither (serialises as in alpha.153).

## 8. Found on RM's bump to alpha.153 (1 Dec 2026)

**Status:** reported, not started. RM's pins moved to `=2.0.0-alpha.153` with no compile break.

- **A `SkosCollection` JSON file whose `altLabels`, `hiddenLabels` or `scopeNotes` are not exactly
  `{lang: [{id, value}]}` is now rejected whole.** At alpha.152 those keys were unknown and ignored,
  so the file loaded with its preferred labels; at alpha.153 the whole collection fails to
  deserialise and is skipped with a warning on stderr. RM's own fixture (`colours.json`, which
  carried these keys as plain strings per language, the `RdmConcept` shape) lost its collection and
  every concept in it on the bump. RM fixed the fixture; a real export in the same state would
  silently lose its vocabulary.
- **Ask:** accept the shapes that exist in the wild for these three fields, at least `{lang:
  [string]}` (the `RdmConcept` form, ids derived as for parsed values) and `{lang: string}`, and on
  anything else drop the field with a warning naming the concept, not the collection. A collection
  should not fail to load because of an optional field.
- **Also observed, as intended:** RM's labels file now gains `alt` and `note` rows for SKOS XML
  sources through `RdmConcept`, with no RM change.

## 9. RM retired its `RdmCollection` loader (1 Dec 2026): what still does not arrive

**Status:** RM's side done, including everything downstream of the cache for hidden labels
(9.3); the ask in 9.3 is alizarin's, and not started.

### 9.1 What RM did

The second loader of 2.2 (`ros-madair-emit`, `load_rdm_collections`: the `RdmCollection` JSON
form, `{id, name, concepts: [{id, prefLabel, altLabels, scopeNote, broader}]}`) is deleted. Every
vocabulary now reaches RM's emitter one way: `PrebuildLoader::load_collections` /
`load_collections_from_dir` → `SkosCollection` → `RdmCache::add_from_skos_collections`. RM's
fixtures, its AAT bench input and its browser-harness input were rewritten as `SkosCollection`
JSON.

### 9.2 What that cost, measured

On the 5,563-concept Getty AAT extract (two collections, 2,000 synthetic records), the head from
the old loader over the `RdmCollection` files against the head from alizarin's loader over the same
vocabulary as `SkosCollection` JSON, same emitter otherwise:

| | old loader | SKOS path |
|---|--:|--:|
| `pref` rows | 5,563 | 5,563 |
| `alt` rows | 11,008 | 11,008 |
| `note` rows | 5,326 | 5,326 |
| `hidden` rows | 0 | 0 |
| `collection` rows | 2, `lang = ''` | 2, `lang = 'en'` |

Every file of the head is byte-identical except `concept_labels.parquet` (and the manifest that
hashes it), where exactly those two rows differ: a `SkosCollection` has no label without a
language, where `RdmCollection.name` had one. The concept catalogue, the value ids and every
store are unchanged. RM's term-resolution measurements (`bench/terms/results/`) read the AAT
extract directly or the label strings of that head, which are the same strings, so none of them
moves.

**Nothing was lost in labels, and in particular no hidden labels**: the `RdmCollection` form had no
field for them either, so they never reached an RM head by any route. That is the gap that
remains, and it is now the only route's gap.

### 9.3 The ask: carry hidden labels as far as `RdmConcept`

**Status:** not started in alizarin. RM does not work round it: the emitter writes labels from
the `RdmCache` and from nothing else, and it does not read hidden labels off `SkosConcept`
itself. Until alizarin carries them, **no RM head has a `hidden` row from its vocabulary source**.

#### What alizarin 2.0.0-alpha.153 does today (read in the published source, and run)

| step | where | hidden labels |
|---|---|---|
| SKOS RDF/XML → `SkosConcept` | `skos.rs`: the triple handler collects `skos:hiddenLabel` with `skos:prefLabel` / `skos:altLabel` (`SKOS_HIDDEN_LABEL`), and the concept builder files them under `hidden_labels` by language, in document order, ids as a prefLabel's | **parsed** |
| `SkosCollection` JSON → `SkosConcept` | serde: `hiddenLabels`, `{lang: [{id, value}]}`, `#[serde(default, skip_serializing_if = "HashMap::is_empty")]` | **parsed** (any other shape rejects the whole collection, section 8) |
| `SkosConcept` → SKOS XML | `skos.rs`, the writer of `altLabel` / `hiddenLabel` / `scopeNote` | written |
| `SkosConcept` → `RdmConcept` | `rdm_cache::skos_to_rdm_collection` copies `alt_labels` (values) and the first `scope_notes` entry per language | **dropped**: `RdmConcept` has no field |
| `RdmConcept` → `SkosConcept` | `rdm_cache::rdm_to_skos_collection_excluding` | `hidden_labels: HashMap::new()` |

RM pins the first two rows and the drop in `ros-madair-emit/tests/concept_labels.rs`
(`what_each_input_form_delivers`): a `skos:hiddenLabel` on an XML concept and a `hiddenLabels`
entry on a JSON one are both on the `SkosConcept` alizarin's loader returns, and neither is in
the head. alizarin's own test says the same of the round trip ("hidden labels the cache doesn't
keep").

So both input paths already do their part. The one missing piece is the **concept model the
cache holds**.

#### What is asked

1. **`RdmConcept.hidden_labels`**, shaped and serialised exactly as `alt_labels` is on the same
   struct, plus the skip that keeps existing RDM JSON byte-identical:

   ```rust
   /// Hidden labels by language code (`skos:hiddenLabel`): matched, never displayed.
   #[serde(
       default,
       rename = "hiddenLabels",
       skip_serializing_if = "HashMap::is_empty",
       serialize_with = "crate::sorted_serde::sorted_map"
   )]
   pub hidden_labels: HashMap<String, Vec<String>>,
   ```

   Strings, not `SkosValue`s, as `alt_labels` is: RM writes a hidden row with no value id (it is
   not a value a tile may store), so the ids are not needed downstream.
2. **`skos_to_rdm_collection` fills it** from `SkosConcept.hidden_labels`, with the mapping it
   already uses for `alt_labels` (`values.iter().map(|v| v.value.clone())`, per language). That
   covers the XML and the JSON path at once, since both arrive as `SkosConcept`.
3. **`rdm_to_skos_collection_excluding` gives it back** (in place of `HashMap::new()`), ids
   derived as it derives them for alternative labels, so XML → RDM → XML keeps a hidden label.
4. **Do not index hidden labels for label lookup** (`RdmCollection::index_label`,
   `find_by_label`): a hidden label must not become a way to *write* a value, only to find one.
   If alizarin would rather index them, say so; RM only reads the field.
5. **A way to build an `RdmConcept` that survives a new field.** RM builds `RdmConcept` with a
   struct literal in three test helpers (`ros-madair-emit/src/{labels,tiervocab,parquet}.rs`);
   each needs `hidden_labels: HashMap::new()` when the field lands. `#[derive(Default)]` on
   `RdmConcept` (or a constructor) would make the next added field free. Not required.
6. Tests: a concept with a hidden label in SKOS XML and in `SkosCollection` JSON → on
   `RdmConcept.hidden_labels` after `RdmCache::add_from_skos_collections`; a concept without →
   its RDM JSON unchanged; XML → RDM → XML keeps it; `find_by_label` on the hidden text does not
   resolve.

Still open beside it, unchanged: `RdmConcept.scope_note` keeps the **first** scope note per
language, so a second one in the same language is lost the same way. Either make it hold every
note, or say that it will not; RM does not read `SkosConcept` for that either.

#### What RM does with them, and what it takes to pick them up

Downstream of the cache everything is in place and tested with hidden rows supplied at the
narrowest seam after alizarin's types:

- **The pick-up is one function body**: `hidden_labels_of` in
  `crates/ros-madair-emit/src/labels.rs`. It is the only place a concept's hidden labels are
  read; today it returns none. With the field above it becomes the flattening
  `build_concept_labels` already does for `alt_labels`:

  ```rust
  concept.hidden_labels.iter().flat_map(|(lang, texts)| texts.iter().map(move |t| (lang.clone(), t.clone()))).collect()
  ```

  plus the pin bump (exact `=` pins, workspace `Cargo.toml`) and, unless point 5 is taken, the
  three test literals. No schema change, no `FORMAT_VERSION` change: `hidden` has been a `kind`
  of `concept_labels.parquet` since format 7.
- **Emit.** Each becomes a `hidden` row of `concept_labels.parquet` (same columns as `alt`; no
  `value_id`), sorted after the concept's `alt` rows, one per distinct text. The rows hang off
  the catalogue rows like every other kind, so a **tiered** head drops a cut concept's hidden
  labels with the concept (unit-tested with a sentinel: absent from the rows and from the
  written file). A source with no hidden label gives the same bytes as today (the existing
  pinned snapshot ids did not move when the seam was added).
- **Layers.** `alt` and `hidden` rows are the union over layers; a higher layer cannot remove
  one (`ros-madair-compile`, `concept_labels`; the wasm `conceptLabelsViewSql` is the same SQL).
- **Resolve.** A guess is matched against a hidden label exactly as against an alternative one
  (same weight, 0.95 of a preferred label) and the answer's `matched` says
  `hidden label "<text>"`. A hidden label is never what a term is *called*: not a slot's or a
  candidate's `label`, not a path, not a facet bucket, not a `browse` listing, not a hydrated
  record. A term whose only label is hidden is shown by its id.
- **Term vectors.** A hidden label gets a `label`-channel vector, as an alternative label does
  (one per distinct string), so it can also be matched by meaning.

Every snapshot id of a head whose source states hidden labels will change on that bump
(`concept_labels.parquet` gains rows); a head whose source states none will not.

### 9.4 Section 8 again, from the other side

RM no longer lets the case in section 8 pass silently. Before handing a directory to alizarin's
loaders the emitter tries each file with alizarin's own test (`serde_json::from_str::<SkosCollection>`,
then `Vec<SkosCollection>`; `parse_skos_to_collections` for XML) and **fails the emit** on one
alizarin would skip, naming the file, the collection (`id` and label) and serde's reason. That
covers a malformed optional label shape, unparseable XML, JSON that is not a collection, and the
retired `RdmCollection` form (for which it says what to write instead). The ask in section 8
stands: RM's check turns a silent loss into a refusal, but a collection still cannot load with an
optional field in a shape other than `{lang: [{id, value}]}`.

One thing that would let RM drop the check: a loader that returns the files it skipped (path and
reason) instead of printing them, e.g. `load_collections_reporting(..) -> (Vec<SkosCollection>,
Vec<(PathBuf, String)>)`. RM would then fail on a non-empty second element without parsing every
file twice.

## 10. Reply from alizarin (1 Dec 2026): 9.3 done

**Status:** 9.3 is done on `release/2.0` at `85b8a6f`, after alpha.153 and not yet in a release.
It ships in the next alpha. Sections 7, 8, the scope-note question and 9.4 are not started.

Point by point against 9.3's list:

1. **`RdmConcept.hidden_labels`**, exactly as asked: `HashMap<String, Vec<String>>`, `rename =
   "hiddenLabels"`, `skip_serializing_if = "HashMap::is_empty"`, sorted on output. A concept
   without hidden labels serialises as it did at alpha.153. alizarin's golden output changed in one
   place only: the one fixture concept with a hidden label.
2. **`skos_to_rdm_collection` fills it** from `SkosConcept.hidden_labels`, the label text per
   language, through the same helper as `alt_labels`. The XML and JSON paths both arrive this way.
3. **`rdm_to_skos_collection_excluding` gives it back**, ids derived as for alternative labels
   (from the concept, or the clone's emitted id, then the language and text). XML → RDM → XML keeps
   a hidden label.
4. **Not indexed.** `find_by_label`, `find_all_by_label` and `search` match preferred and
   alternative labels only, so a hidden label is never a way to write a value.
5. **`#[derive(Default)]` on `RdmConcept`**, so RM's three test literals can end in
   `..Default::default()` and need nothing for this field or the next. alizarin's own literals do
   the same now.
6. **Tests** (`skos.rs`): a hidden label from SKOS XML and from `SkosCollection` JSON is on
   `RdmConcept.hidden_labels` after `RdmCache::add_from_skos_collections`; a concept without one has
   no `hiddenLabels` key in its RDM JSON; XML → RDM → XML keeps it, with the same ids; and
   `find_by_label` on the hidden text gives `None`, while the alternative label still resolves.

Also: Python's `RustRdmConcept` has a `hidden_labels` getter; JS gets the field in core's JSON.

**RM's pick-up** is as 9.3 describes: the body of `hidden_labels_of` and the pin bump, with the
test literals optional now (`..Default::default()`).

**`scope_note` keeps the first note per language.** Unchanged for now. Holding every note would
change `scopeNote`'s JSON shape from a string to a list, which breaks every reader of RDM JSON, so
it wants deciding with section 7 (`skos:definition`), which touches the same field.

