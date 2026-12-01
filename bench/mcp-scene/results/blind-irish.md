# Irish (Ulster) blind runs, with and without the base-form hint (2026-12-01)

> **THE IRISH IS UNVERIFIED.** The test world, the questions and every judgement below about the
> participants' Irish were written by a language model with no native speaker in the loop. The review
> file for a native Ulster speaker is `rm-bench-data/irish-blind/REVIEW.md` (every string, source → Irish,
> doubts flagged; the questions; samples of the participants' answers). Until that is read, treat the
> inflected forms used here as plausible, not as correct.

Branch `feat/base-form-hint` (on `feat/multihop` 38f047b). Server: `ros-madair-mcp` built without the
`vectors` feature; **the Irish heads carry no vectors** (the default embedding model is English-only), so
every match below is by spelling. Data, heads, transcripts, call logs: `rm-bench-data/irish-blind/`.
Scripts and prompts: `bench/mcp-scene/irish/`.

## Short version

- **The blind runs do not separate the two conditions.** All eight participants answered essentially
  everything correctly, hint or no hint (one silently wrong answer in 208, in a hint-ON haiku run, unrelated
  to word forms). The world has 21 records and every participant read most of it by id after two or three
  lookups, so few inflected forms ever reached the resolver. That is a limit of this test, not evidence
  that the hint is unnecessary.
- **Models put names in the nominative on their own.** With the hint off, no participant sent a mutated
  NAME to `find` (they sent `Brannoc`, `Dó Thúr Chaeil`, `an Casúr`). The forms that leaked through
  unlemmatised were ordinary nouns in text search (`láimh` for the stored `lámh`: a miss in a hint-off run,
  worked around by guessing record ids).
- **With the hint on, lists were sent far more often** (sonnet no-dump run: 8 of 10 name/word arguments
  were lists, against 1 of 6 with the hint off; haiku: 11 lists against 5), at a cost of about 6 more
  calls and 14% more bytes per session here. Several lists were not what the hint asks for (the same string
  twice; case variants; words for three different questions in one list).
- **What the hint is worth when it is followed is measured by the scripted probe** (no model): of 29
  inflected or mutated forms taken from the questions, 15 find their target as written, 19 after rule-based
  demutation of the query, **26 as `[as written, dictionary form]`**. The 3 left need the STORED text
  normalised (see the classification).
- The runs found one bug in the new accent rule (fixed, with a test; see below).

## What was built (job 1)

**The hint.** Appended to the server instructions when it applies (591 bytes for Irish):

> Names and text here are in Irish, where a word changes form inside a sentence, and matching is by
> spelling. So wherever you give a name or search words (a guess, `find` "name", a text query), send a
> list: the words as written, then their dictionary form (nominative singular, no initial mutation,
> standard spelling if you used a dialect form) ({"guess": ["leabhair", "leabhar"]}, `find` {"name":
> ["Sheáin Mhóir", "Seán Mór"]}, {"text": {"query": ["mbád", "bád"]}}). The best match is used and the
> answer says which. `scene` "about" takes one name per record: give the dictionary form.

Also one sentence each on the `find` and `query` descriptions and three words on `scene` "about"
(+177 bytes of `tools/list`), a `languages` block in `overview` (+81 bytes here), and a
`"base_form"` note (141 bytes) on any answer that found nothing by name: `find` unmatched or found only
through text or a term, a `needs_choice` with an unmatched slot, an empty text query, an unresolved
`scene` name. "No initial mutation" and the examples are given only for the six Celtic languages; other
languages get the sentence without them.

**When it shows.** The manifest records no language. At open the server reads (a) the `lang` column of
`concept_labels.parquet`, grouped (every label row), and (b) the language keys of string values
(`{"ga": {"value": …}}`) in a SAMPLE of tiles: the first 8 tiles of up to 24 string fields, taken in
turn from each readable model. Kept for the session; 10 ms on the 21-record world, 40 ms on the cairn head,
58 ms on the 1M-record head. Record display names carry no language tag at all and are taken to be in the
languages of the head's strings. The hint is on when a language outside `en`, `zh`, `vi`, `th` holds at
least 10% of the tagged labels or of the tagged sampled strings. Why that list: English is measured (the
earlier blind runs resolved names as written; plural and possessive `s` are already absorbed); the other
three are isolating languages with no inflection at all. Everything else gets the hint, because asking
costs one extra string where it was not needed and not asking costs a miss where it was. A head with no
language tags gets no hint (unknown is not assumed to inflect). `--base-form-hint on|off|auto`
(`RM_MCP_BASE_FORM_HINT`) overrides; the decision is logged to stderr at start.

**A text condition takes a list** (`"text": ["mbád", "bád"]`, any of them), so the hint has somewhere to
go for text search. This is on for every head.

**`find` says which name was `used`** when given several and the leading match is exact.

**Resolver fixes** (no tokeniser change: `rm-fold-1` is untouched; nothing on disk changes):

- A leading Irish article (`an`, `na`, and the hyphenated `an t-`, `na h-`, `na n-`) is set aside in the
  word-for-word comparison of `find`, as `the` is, when the head's labels or strings are tagged `ga`. A
  term label tagged `ga` that leads with its article is also matched without it (as a hidden label). A
  prefix written without a hyphen (`an tSráid`, `na hÉireann`) is left alone: removing it is demutation.
- Two stored names (or two terms in one field) that differ only by accents: a guess written WITH accents
  takes the one written the same way and says so; a guess without accents is offered both. (Before:
  both cases were a choice. Nothing was ever wrongly `unique`.)
- Not done: demutation, lemmatisation; models and fields (only records and terms got the accent rule).

**A bug the blind runs found.** Two participants sent `find ["Eascann Órga", "Eascann"]`: two different
records each match one of the two names exactly (the inn; a person's epithet). The first version of the
accent rule treated them as accent variants and answered `unique` for the inn. Both participants still
answered correctly, but the status was wrong. Fixed (the rule now applies only among spellings of ONE
name), with a unit and an integration test. No conclusion below depends on it; the
scripted probe was re-run on the fixed binary. The blind runs used the binary before the fix
(`irish-blind/bin/ros-madair-mcp.blind-runs`).

Tests: `crates/ros-madair-mcp/tests/base_form.rs` (14), and unit tests in `src/lang.rs` and `src/config.rs`.

## The world (job 2)

The scene fixture world (`tests/support/scene_world.rs`: 5 people, 5 places, 6 events, 1 group, 3 rules,
1 informant) in Irish, every string tagged `ga`: model and field display names, vocabulary, names,
descriptions, rule text. Field ALIASES stay English (they are identifiers). Seven descriptions and two
event accounts were ADDED (the English fixture has almost no prose) so that stored text holds mutated and
inflected forms: `Óstóir na hEascainne Órga i mBaile an Locha … ag ól tigh Bhrannoic`, `Rinne sí claíomh
do Bhrannoc Mac Dara`. Stored NAMES contain mutations too (`Túr Chaeil`, `Dó Thúr Chaeil`, `Dáil na
bhFarantóirí`, `An Fhaire Liath`). Heads: full, and the player tier (no informant model, no secret
notes), emitted with `--text-all-strings`, no vectors. 91 strings, 46 with a doubt flagged.

**Not done:** the Hollowmere slice of cairn-world was not translated.

## Blind runs (job 3)

Eight fresh subagents (the limit), each given only the `kb` wrapper and the questions: 20 lookup
questions and 6 remember-then-use turns in Irish using vocative-free but genitive, lenited, eclipsed,
h-prefixed and plural forms (`beirt Bhrannoc`, `roimh Dhó Thúr Chaeil`, `na hóstóirí`, `i mBaile an Locha`,
`maor Thúr Chaeil`, `ceird Mhaera`, `ag cuartú claímh`, `de na gaibhne`). (a) = 13 questions answerable by
name or term lookup; (b) = 7 that need a match inside running text (rule text, descriptions).
Runs `*-s3` had one more rule: do not list a whole kind of record ("in real play this world holds
thousands"), added after the first six all read the whole world.

| run | model | hint | (a) correct /13 | (b) correct /7 | remember /6 | silently wrong | gave up | calls | calls / question | answer bytes | bytes / question | unfiltered `query` | lists sent / name-or-word arguments |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| off-s1 | sonnet | off | 13 | 7 | 6 | 0 | 0 | 19 | 0.73 | 36268 | 1394 | 5 | 1 / 2 |
| off-s2 | sonnet | off | 13 (C12 opened wrong, corrected itself) | 7 | 6 | 0 | 0 | 17 | 0.65 | 34162 | 1313 | 5 | 0 / 1 |
| off-s3 | sonnet, no-dump | off | 13 (C4 adds an event he only shares a place with, flagged) | 7 | 6 | 0 | 0 | 18 | 0.69 | 35408 | 1361 | 0 | 1 / 6 |
| off-h | haiku | off | 13 (C4 leaves out the open-ended watch) | 7 | 6 | 0 | 0 | 25 | 0.96 | 41047 | 1578 | 2 | 5 / 7 |
| on-s1 | sonnet | on | 13 | 7 | 6 | 0 | 0 | 22 | 0.85 | 36824 | 1416 | 5 | 1 / 1 |
| on-s2 | sonnet | on | 13 (C10 said three towers, corrected itself) | 7 | 6 | 0 | 0 | 24 | 0.92 | 38448 | 1478 | 5 | 1 / 3 |
| on-s3 | sonnet, no-dump | on | 13 | 7 | 6 | 0 | 0 | 23 | 0.88 | 40431 | 1555 | 0 | 8 / 10 |
| on-h | haiku | on | 13 | 7 | 5 (M4 lists the 0809 skirmish under "from 0810") | 1 | 0 | 35 | 1.35 | 51123 | 1966 | 1 | 11 / 27 |

Wrong-but-flagged: none beyond the self-corrections noted. Mean per session: hint off 19.8 calls,
36721 bytes; hint on 26.0 calls, 41706 bytes. Four runs a side, one of them
haiku, and the haiku pair accounts for most of the difference: read it as "the hint did not make sessions
cheaper", no more.

Per-question call counts are not given: every participant shared a handful of bulk reads across the
questions and said so, so a per-question split would be invented.

### Which forms were sent, and which was `used`

Every name or word argument of every run (ids left out), from the call logs
(`python3 bench/mcp-scene/irish/analyse.py <run> …` prints them):

| run | sent → status (`used`) |
|---|---|
| off-s1 | `["geasa","geas"]` → unmatched; `an Casúr` → unique |
| off-s2 | `an Casúr` → unique |
| off-s3 | `Sean-Bhran` → unique; `Brannoc` → candidates; `Dó Thúr Chaeil` → unique; text `["teitheadh","geasa","láimh"]` → 1 (found Meanma by `teitheadh`; **`láimh` missed `lámh`**); `an Casúr` → unique; `Gabha` → 2 |
| off-h | `["Sean-Bhran","Seán Bhran","Sean Bhran"]` → unique (Sean-Bhran); `["Brannoc","Brannoc Mac Dara","Brannoc Ó Riada"]` → unique (Brannoc Ó Riada); `["an Eascann","Eascann"]` → unique (an Eascann); `["geas","geasa","geis"]` → unmatched; `["claíomh","claíomh"]` → candidates (by description); `["an Casúr","Casúr"]` → unique |
| on-s1 | `["an Casúr","Casúr"]` → unique (an Casúr) |
| on-s2 | `["Sean-Bhran","Sean-Bhran"]` → unique; `["an Casúr","Casúr"]` → unique (an Casúr); `Gabha` → 2 |
| on-s3 | `["Sean-Bhran","Sean-Bhran"]` → unique; `["Brannoc"]` → candidates; `["Eascann Órga","Eascann"]` → unique (Eascann Órga) **wrongly, the bug above**; `["teitheadh","geasa","arm"]` → candidates; text `["teitheadh","geasa","arm","láimh"]` → 2; text `["geasa","geis","draíocht"]` → 0; `["geasa","geis"]` → unmatched; text `["spell","geasa","cuir"]` → 0; `["Casúr","an Casúr"]` → unique (Casúr); `["Gabha","gabha"]` → 2 (Gabha) |
| on-h | `["Sean-Bhran","Seán Bhran"]` → unique; `["Brannoc","Brannoc Mac Dara","Bhrannoc"]` → unique (Brannoc Mac Dara); text `["theitheadh","teitheadh","teitheadh"]` → 1; text `["harm","láimh","lámh","lámha"]` → 1; `["Eascann","Eascann Órga","an Eascann"]` → unique (Eascann Órga), the same bug; `["Óstóir","óstóir"]` → 2; text `["túr","Túr"]` → 2; text `["geas","geasa","geasa"]` → 0; `Maor` → 1; `["claíomh","claíomhanna"]` → candidates (by description); `["an Casúr","Casúr"]` → unique; `Gabha` → 2 |

What this shows:

- Only the hint-on haiku run sent `[as written, dictionary form]` pairs as asked (`theitheadh`/`teitheadh`,
  `harm, láimh`/`lámh`), and they worked. The sonnet runs under the hint mostly sent lists whose second
  entry added nothing, because they had already written the dictionary form.
- A list of alternatives is being used as "OR over several things" (`["Brannoc","Brannoc Mac Dara","Brannoc
  Ó Riada"]`, words for three questions in one text query). On `find` that made an answer `unique` for one
  of two different people the caller was asking about. The contract says a list is ONE thing; nothing
  enforces it.
- The model's own Irish was not the source of any miss: no participant sent a wrong lemma. (`claíomhanna`
  as a plural of `claíomh` is not the standard `claimhte`; it was harmless.)

## Scripted probe: what each fix would catch

`bench/mcp-scene/irish/scripted.py`, no model: each form sent as written, after a crude rule-based
demutation done IN THE SCRIPT (not in the server: what a resolver-side rule would send), and as the list
the hint asks for. "hit" = `find` unique or the target listed by name; a term resolved; a text query
returning the target.

| form in the question | channel | as written | demutated by rule | [as written, dictionary form] |
|---|---|---|---|---|
| C2 beirt Bhrannoc: `Bhrannoc` → `Brannoc` | find | miss (candidates) | `Brannoc`: **hit** (candidates) | **hit** (candidates) |
| C3 fán Eascann Órga: `Eascann Órga` → `An Eascann Órga` | find | **hit** (unique) | `Eascann Órga`: **hit** (unique) | **hit** (unique, used "Eascann Órga") |
| C4 roimh Dhó Thúr Chaeil: `Dhó Thúr Chaeil` → `Dó Thúr Chaeil` | find | **hit** (candidates) | `Dó Túr Caeil`: **hit** (candidates) | **hit** (unique, used "Dó Thúr Chaeil") |
| C5 Dáil na bhFarantóirí: `Dáil na bhFarantóirí` → `Dáil na bhFarantóirí` | find | **hit** (unique) | `Dáil na Farantóirí`: **hit** (candidates) | **hit** (unique) |
| C8 an Eascann: `an Eascann` → `Eascann` | find | **hit** (unique) | `an Eascann`: **hit** (unique) | **hit** (unique, used "an Eascann") |
| C9 na hóstóirí: `hóstóirí` → `óstóir` | term:role | **hit** (resolved) | `óstóirí`: **hit** (resolved) | **hit** (resolved, used "óstóir") |
| C10 na túir: `túir` → `túr` | term:kind | miss (needs_choice:unmatched) | `túir`: miss (needs_choice:unmatched) | **hit** (resolved, used "túr") |
| C11 na Farantóirí: `na Farantóirí` → `Na Farantóirí` | find | **hit** (unique) | `na Farantóirí`: **hit** (unique) | **hit** (unique, used "na Farantóirí") |
| C14 i mBaile an Locha: `mBaile an Locha` → `Baile an Locha` | find | **hit** (candidates) | `Baile an Locha`: **hit** (unique) | **hit** (unique, used "Baile an Locha") |
| C15 maor Thúr Chaeil: `Thúr Chaeil` → `Túr Chaeil` | find | miss (candidates) | `Túr Caeil`: **hit** (candidates) | **hit** (unique, used "Túr Chaeil") |
| C16 ceird Mhaera Ní Tholainn: `Mhaera Ní Tholainn` → `Maera Ní Tholainn` | find | **hit** (candidates) | `Maera Ní Tolainn`: **hit** (candidates) | **hit** (unique, used "Maera Ní Tholainn") |
| M2 i dTúr Chaeil: `dTúr Chaeil` → `Túr Chaeil` | find | **hit** (candidates) | `Túr Caeil`: **hit** (candidates) | **hit** (unique, used "Túr Chaeil") |
| M5 de na gaibhne: `gaibhne` → `gabha` | term:role | miss (needs_choice:unmatched) | `gaibhne`: miss (needs_choice:unmatched) | **hit** (resolved, used "gabha") |
| extra: vocative a Bhrannoic Uí Riada: `a Bhrannoic Uí Riada` → `Brannoc Ó Riada` | find | **hit** (candidates) | `a Brannoic Uí Riada`: **hit** (candidates) | **hit** (unique, used "Brannoc Ó Riada") |
| extra: genitive teach Dhunmóir Uí Eala: `Dhunmóir Uí Eala` → `Dunmór Ó hEala` | find | miss (candidates) | `Dunmóir Uí Eala`: miss (candidates) | **hit** (unique, used "Dunmór Ó hEala") |
| extra: genitive na hEascainne Órga: `na hEascainne Órga` → `An Eascann Órga` | find | **hit** (candidates) | `na Eascainne Órga`: **hit** (candidates) | **hit** (unique, used "An Eascann Órga") |
| extra: genitive na Faire Léithe: `na Faire Léithe` → `An Fhaire Liath` | find | miss (unmatched) | `na Faire Léithe`: miss (unmatched) | **hit** (unique, used "An Fhaire Liath") |
| extra: ag an Fhaire Liath: `Fhaire Liath` → `Faire Liath` | find | **hit** (unique) | `Faire Liath`: **hit** (candidates) | **hit** (unique, used "Fhaire Liath") |
| C6 fá theitheadh (rule text has 'teitheadh'): `theitheadh` → `teitheadh` | text:Riail | miss (count 0) | `teitheadh`: **hit** (count 1) | **hit** (count 1) |
| C7 le harm (text has 'arm'): `harm` → `arm` | text:Riail | miss (count 0) | `arm`: **hit** (count 1) | **hit** (count 1) |
| C7 i ngach láimh (text has 'lámh'): `láimh` → `lámh` | text:Riail | miss (count 0) | `láimh`: miss (count 0) | **hit** (count 1) |
| C17 ag cuartú claímh (text has 'claíomh'): `claímh` → `claíomh` | text:Duine | miss (count 0) | `claímh`: miss (count 0) | **hit** (count 1) |
| C19 phióga (text has 'phióg'): `phióga` → `pióg` | text:Áit | miss (count 0) | `pióga`: miss (count 0) | miss (count 0) |
| C19 eascann, gen. pl. (text has 'eascainne'): `eascann` → `eascann` | text:Áit | **hit** (count 1) | `eascann`: **hit** (count 1) | **hit** (count 1) |
| C18 an oíche a dódh é (text has 'dódh'): `dódh` → `dóigh` | text:Duine | **hit** (count 1) | `dódh`: **hit** (count 1) | **hit** (count 1) |
| C20 ag an áth (text has 'Áth', 'átha'): `áth` → `áth` | text:Duine | **hit** (count 3) | `áth`: **hit** (count 3) | **hit** (count 3) |
| extra: who is mentioned with Brannoc (text has 'Bhrannoc', 'Bhrannoic'): `Brannoc` → `Brannoc` | text:Duine | miss (count 2) | `Brannoc`: miss (count 2) | miss (count 2) |
| extra: the inn in a person's description (text has 'hEascainne'): `Eascann` → `eascann` | text:Duine | miss (count 1) | `Eascann`: miss (count 1) | miss (count 1) |
| extra: garastúin (text has 'garastún'): `garastúin` → `garastún` | text:Áit | miss (count 0) | `garastúin`: miss (count 0) | **hit** (count 1) |

hits: as written 15/29; demutated 19/29; list 26/29

Split: (a) names and terms, 18 forms: as written 12, demutated 14, list 18
(settled outright, `unique` or resolved: as written 6, list 17).
(b) words in running text, 11 forms: as written 3, demutated 5, list 8.

### Classification of the misses (forms that miss as written: 14)

| class | forms | count |
|---|---|---|
| **the hint fixes it** (a list with the dictionary form hits) | `Bhrannoc`, `túir`, `Thúr Chaeil`, `gaibhne`, `Dhunmóir Uí Eala`, `na Faire Léithe`, `theitheadh`, `harm`, `láimh`, `claímh`, `garastúin` | 11 |
| of those, **rule-based demutation of the QUERY in the resolver would also fix it** | `Bhrannoc`, `Thúr Chaeil` (listed by name only: the rule also strips the lenition that belongs to the stored name, `Chaeil`), `theitheadh`, `harm` | 4 |
| of those, **only a lemma fixes it** (plural, genitive, dative: the model supplies it under the hint; a server would need a lemmatiser or lemmas stored at emit) | `túir`, `gaibhne`, `Dhunmóir Uí Eala`, `na Faire Léithe`, `láimh`, `claímh`, `garastúin` | 7 |
| **the hint does not fix it: the STORED text is the mutated or inflected form** | `pióg` against stored `phióg`; `Brannoc` against `do Bhrannoc`, `tigh Bhrannoic`; `Eascann` against `na hEascainne` | 3 |
| of those, demutation of the stored tokens would fix it (needs a second key at emit, or a tokeniser change) | `phióg`, `Bhrannoc` | 2 |
| of those, only emit-side lemmas fix it | `hEascainne`, `Bhrannoic` | 1 form (2 stored tokens) |
| the model's Irish was wrong | none seen | 0 |

Two cautions from the probe:

- **Query-side demutation alone can make things worse.** Stored names carry their own mutations: `Dáil na
  bhFarantóirí` is `unique` as written and only a candidate once the query is demutated to `Dáil na
  Farantóirí`; `Fhaire Liath` likewise. A demutation rule has to be applied to both sides (a folded key
  for names at load is possible without an on-disk change; for the text index it is not).
- The resolver's near-spelling evidence already absorbs some forms (`hóstóirí` resolves to `Óstóir`;
  `mBaile an Locha` lists the place first), which is why "as written" is not lower.

## English: anything worse?

- The 152 logged read calls of the earlier English blind runs (`b-sonnet-plain`, `g-sonnet`, `h-haiku`,
  `i-sonnet2`, `k-sonnet-cairn`), replayed without vectors or memory against `feat/multihop` and this
  branch: 151 answers byte-identical; one gains `"used"` (+17 bytes).
- `tools/list` is 151 bytes larger for every head (the text-list wording). Instructions and `overview`
  are unchanged for an English head; the hint is off on all four English heads tried (scene world, cairn,
  museum, 1M city).
- Start-up reads the languages: 5 to 58 ms per server start on those heads. The `kb` wrapper starts a
  server per call, so there it is paid per call.
- Not English-specific but seen here: `slugify` is ASCII-only (`Áit` → `it`, `Grúpa` → `gr-pa`); which
  string fields count as another NAME of a record is decided by English words in the alias (`epithet`,
  `name`, `title`…), so an Irish-aliased model would lose alias matching; the stop list is English.

## What is unverified

- **The Irish itself**: world strings, questions, the "dictionary forms" in the probe, and the judgement
  of the participants' Irish (fluent standard Irish from sonnet with Ulster forms held only partly; haiku
  weaker, with likely errors). See `REVIEW.md`.
- The hint's effect on accuracy: not shown either way by eight runs on 21 records. A world too large to
  read whole (the Hollowmere slice, not translated here) is what would show it.
- Scoring was done by the author from the reports against the fixture, not by a second judge.
- One run per configuration except sonnet (three a side, one of them under a different rule).
- The 10% share and the `en/zh/vi/th` list are choices, not measurements.

## Reproduce

```
python3 bench/mcp-scene/irish/make_world.py rm-bench-data/blind-rerun/world/input rm-bench-data/irish-blind
ros-madair-emit irish-blind/input irish-blind/heads/full --text-all-strings
ros-madair-emit irish-blind/input irish-blind/heads/player --text-all-strings --tier player \
    --exclude-model b6000000-0000-4000-8000-0000000000a0 --exclude-nodegroup b1700000-0000-4000-8000-00000000000a
python3 irish-blind/build/scripted.py        # the probe (expects bin/ros-madair-mcp beside heads/)
```
Server flags for the runs: `--layer heads/full --layer heads/player --graphs input/graphs --lang ga
--memory <run>/memory --base-form-hint off|auto`.
