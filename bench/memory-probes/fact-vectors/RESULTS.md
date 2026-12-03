# Fact vectors over categorical pairs: results (2026-12-03)

The design, the cues and the metrics are in `DESIGN.md` and `cues.py`, committed (`990a79b`)
before anything was embedded. Nothing in the server or the on-disk format was changed. Every
figure below is in `results/report.txt`; `run.py eval` rewrites it.

**Short answer.** No, not as proposed, and not for memory. On Hollowmere a vector per
(field, concept) pair ranks the right pair first for about half of the cues and in the first
five for about four in five, which is no better than the value's label vector the head already
has; no similarity floor separates a right pair from "nothing close" once the cue is a
paragraph; and concept values are **18 of the 853 values (2.1%)** the six players remembered.
Half of what they remembered is a link to a named record and the other half is dates, numbers
and prose. If it is built anyway: the weighted sum at a low field weight (0.3) costs nothing to
store and is as good as any phrase; record scoring barely matters on this data.

## What the test really has

- 1,278 records, 24 concept fields, 22 collections, 236 concepts. **26 distinct
  (field, concept) pairs are in use** in the base head; the six layers add 4 (30). Per layer:
  5, 1, 1, 2, 2 and 0 pairs, of which new to the head 3, 0, 0, 2, 0, 0.
- Thirty pairs cannot fail a ranking test, so the main candidate set is the **declared** one:
  every concept field with every concept of its collection, 255 pairs. Both are reported. The
  small set flatters the method, and flatters the phrase form most (below).
- 53 cues, written by me with the labels in view: 36 have a right pair in the declared set, 17
  have none. 68 right pairs in all. None was edited after the run and I found none to be wrong;
  two weaknesses of the set are under "Not verified".
- The embedder is RM's own (`crates/ros-madair-embed/examples/embed_lines.rs`). Its vectors for
  the head's 232 concept labels, quantised, are **identical, component for component**, to the
  rows of the head's own `terms_vectors.parquet`.

## Main figures (declared set, 255 pairs)

Floor chosen on half the cues, per form. Ties are broken against the method.

| pair vector | floor | MRR | first right pair at 1 / in 5 / in 10 (of 36 cues) | right pairs in top 5 / 10 (of 68) | best right beats best wrong (of 36) | over the floor: right (of 68) / wrong | no-answer cues with nothing over the floor (of 17) |
|---|---:|---:|---|---|---:|---|---:|
| **baseline: words** over the phrases | 0.5 | 0.36 | 0.36 / 0.36 / 0.36 | 29 / 31 | 13 | 20 / 4 | 15 |
| **baseline: term vectors as today** (label vector, floor 0.74; field resolved apart) | 0.74 | 0.68 | 0.61 / 0.69 / 0.83 | 39 / 50 | 22 | 10 / 2 | 17 |
| the same label vector, its own floor | 0.68 | 0.68 | 0.61 / 0.69 / 0.83 | 39 / 50 | 22 | 21 / 17 | 16 |
| phrase `NPC tie kind: Enemy` | 0.66 | 0.61 | 0.50 / 0.78 / 0.89 | 39 / 51 | 18 | 22 / 116 | 15 |
| phrase `Enemy (tie kind of NPC)` | 0.67 | 0.57 | 0.42 / 0.72 / 0.89 | 38 / 53 | 15 | 24 / 81 | 17 |
| phrase with class and property labels | 0.64 | 0.52 | 0.42 / 0.64 / 0.75 | 36 / 47 | 15 | 21 / 147 | 16 |
| sum, field weight 0.3 | 0.69 | 0.64 | 0.56 / 0.81 / 0.86 | 44 / 53 | 20 | 23 / 71 | 16 |
| sum, field weight 0.5 | 0.70 | 0.59 | 0.47 / 0.78 / 0.86 | 40 / 54 | 17 | 22 / 57 | 16 |
| sum, field weight 0.7 | 0.69 | 0.38 | 0.22 / 0.56 / 0.67 | 26 / 36 | 8 | 13 / 63 | 17 |
| sum with the bare alias (`tie kind`), 0.5 | 0.70 | 0.49 | 0.36 / 0.61 / 0.75 | 35 / 48 | 13 | 16 / 19 | 16 |
| phrase, cue given the model's retrieval instruction | 0.60 | 0.64 | 0.53 / 0.81 / 0.92 | 44 / 55 | 19 | 31 / 162 | 14 |

On the 30 pairs in use (34 cues with a right pair, 19 without): label vector 0.79 MRR, 0.68 at
rank 1; phrase 0.89 and 0.85; sum at 0.3, 0.86 and 0.79; words 0.35. **The phrase form's lead
exists only on the small set.** With every sibling value of a field present it is gone.

By kind of cue (declared set; MRR, then first right pair in the top five):

| | paraphrase (16) | two categories (4) | needs a layer (7) | scene or summary (9) |
|---|---|---|---|---|
| words | 0.12, 0.12 | 1.00, 1.00 | 0.00, 0.00 | 0.78, 0.78 |
| label vector | 0.78, 0.81 | 1.00, 1.00 | 0.37, 0.29 | 0.59, 0.67 |
| phrase | 0.70, 0.81 | 1.00, 1.00 | 0.18, 0.43 | 0.61, 0.89 |
| sum 0.3 | 0.78, 0.81 | 1.00, 1.00 | 0.30, 0.71 | 0.48, 0.78 |

Term vectors as today find the concept for 10 of the 68 right pairs at the label floor and the
field for none: the cosine of a cue with the right field's alias or model name never reached
0.74 (median 0.48).

## What the figures say

- **Vectors beat word matching on paraphrases and lose to it on scene text.** My scene and
  summary cues use the category words ("a religious order", "a tribe", "a landmark"), so words
  win there; my paraphrases avoid them, so words fail there. Both are artefacts of how I wrote
  the cues; the direction is what one would expect.
- **A pair vector is not better than the label vector alone.** The phrase puts the field's
  words into every pair of that field, so siblings crowd together (below), and the right value
  no longer stands out from them: 116 wrong pairs clear the phrase's floor across the 36 cues
  against 17 for the bare label. The sum at weight 0.3 sits between and is the best form in
  the top five (44 of 68).
- **The margins are nothing.** Median of (best right − best wrong) is +0.015 for the label
  vector, −0.001 for the phrase, +0.006 for the sum. The lowest right pair is below the best
  wrong one in 20 to 26 of 36 cues.
- **Class and property labels hurt.** Every field here is `E55 Type` by `P2 has type` (two are
  `P177`), so they add the same words to every pair.

## The floor

Chosen on half A (27 cues) as the value handling most cues, tested on half B (26). A cue with a
right pair is handled when its top pair is right and over the floor; one with none, when
nothing is over it.

| | chosen | handled on A | on B | at 0.74: A | B |
|---|---:|---:|---:|---:|---:|
| label vector | 0.68 | 16 of 27 | 16 of 26 | 12 | 12 |
| phrase | 0.66 | 14 | 15 | 10 | 12 |
| sum 0.3 | 0.69 | 16 | 17 | 13 | 14 |
| words | 0.5 | 11 | 12 | | |

- **0.74 is too high for a pair and nothing lower is right either.** At 0.74 the phrase keeps 6
  of 68 right pairs (3 wrong); at its own 0.66 it keeps 22 and lets in 116 wrong. The chosen
  floors hold up on the other half, and handle a little over half the cues.
- **The scale has no room.** For the phrase: best right pair of a short cue 0.57 to 0.82; of a
  paragraph cue **0.48 to 0.60**; top pair of a cue with no answer **0.55 to 0.69**. A scene
  description's right pairs all score below "football league standings" (0.69, `Group form:
  League`) and "perspex sheeting and other plastics" (0.67, `PC clothing: Soiled`, the
  word-piece junk the label floor was built to stop). At the chosen floors **no right pair of
  any paragraph cue is returned** by the label vector, the first two phrase forms or any sum
  (0 of 32); the phrase with class labels returns 1, the instructed cue 3; word matching 20.
- **Cutting the cue into clauses** (added after the run; split at punctuation and " and ", best
  clause per pair) brings 18 of the 32 back with 61 wrong pairs beside them, and costs the
  short cues that contain a comma. It is the obvious next thing to try and is not a fix.

## Records

34 cues have right records (765 in all; one pair is held by 269 rules). Declared set, each
form's chosen floor; first right record at rank 1 (of 34), right records in the top five (of
100 possible):

| | best tile | idf | idf + fill | mean vector |
|---|---|---|---|---|
| label vector | 11, 34 | 13, 41 | 13, 41 | 15, 51 |
| phrase | 13, 34 | 12, 40 | 14, 40 | 14, 46 |
| sum 0.3 | 12, 39 | 15, 51 | 15, 51 | 15, 52 |
| phrase, no floor (ranking alone) | 25, 72 | 6, 16 | 4, 28 | 24, 77 |

- **The data cannot separate the scorings.** 703 of the 764 base records that hold a concept
  hold exactly one pair, 61 hold two, none more. The scorings differ only on the four
  two-category cues ("bulky armour"), where best-tile cannot tell a record holding both from
  one holding either (0 of 17 in the top five, by the tie rule), idf gets 7 to 12 and the
  mean vector 12 to 17.
- **The averaged vector was not the worst**, against expectation; on records of one or two
  pairs it has nothing to blur.
- **idf needs the floor.** Without one it is the worst by far (6 of 34): the rare pair wins
  whatever its similarity. The fill discount moved two cues' first right record to rank 1 for
  the phrase form and changed nothing else.
- **What comes back is mostly wrong.** At its floor the phrase returns 1,272 records over the
  34 cues, 141 of them right (of 765); the label vector 736, 405 right. One wrong pair over the
  floor is up to 269 wrong records.
- **Links.** The cues name 36 records a reader would want (13 cues). With a floor the five best
  records include none of them and one hop reaches none, because those cues are paragraphs or
  have no concept pair, and return nothing. With clauses: 5, and 11 after one hop. Word matching: 7, and 15.

## Pairs differing only in the field, or only in the value

Cosine between pair vectors (declared set; minimum, median, maximum):

| | same value, other field (23 pairs of pairs) | same field, other value (2,161) | any two |
|---|---|---|---|
| label vector | 1.00 (the same vector) | 0.40, 0.59, 0.88 | 0.36, 0.55, 1.00 |
| phrase | 0.63, 0.89, 0.93 | 0.65, 0.81, 0.96 | 0.41, 0.58, 0.96 |
| sum 0.3 | 0.94, 0.98, 0.98 | 0.64, 0.76, 0.93 | 0.51, 0.67, 0.98 |
| sum 0.7 | 0.66, 0.89, 0.91 | 0.93, 0.96, 0.99 | 0.52, 0.69, 0.99 |

They separate, a little. Fourteen cues written after the run to tell such pairs apart ("greasy
locks": `PC hair: Oily` against `PC skin: Oily`; "a brief trip": `Route distance: Short`
against `PC physique: Short`): phrase 13 right, median margin 0.10; sum 0.3, 13 right, margin
0.04; label vector 0 (a tie by construction). So a pair vector does carry the field, and the
price is that all values of one field sit within 0.81 of each other, which is why it ranks
worse.

## Cost

- **Hollowmere:** 26 vectors for the base head, 30 with all six layers (each layer 0 to 3 of
  its own). Written in the layout of `terms_vectors.parquet`: 9,232 bytes for 26 (0.4% of the
  2.36 MB head); 82,324 for all 255 declared (323 bytes a vector; the head's own file is 286,
  the AAT head's 303).
- **The tile pointer already exists.** `concepts_<model>.parquet` has a row per (record, tile,
  field node, concept): that is the posting list from a pair to its tiles. A pair's key is
  (node id, concept id). No per-tile store is needed.
- **The sum stores nothing new** if the field vector is the alias's, which the head has; that
  variant is clearly worse (MRR 0.49). The better one needs a vector for `"{Model} {field}"`,
  which the head does not have: one per concept field (24 here).
- **The phrase needs one vector per pair in use.** It could ride in the existing file as more
  `label` strings (the key is a hash of the text) with no layout change, but that changes what
  the file is declared to hold and would be the owner's decision. Not added.
- **100,000 records, 3,000 concepts.** The count follows the vocabulary, not the records: at
  most Σ over concept fields of the concepts of its collection. One field per collection, all
  in use: 3,000 pairs, about 0.9 MB. One large thesaurus on five fields: 15,000 pairs, about
  4.7 MB; as a sum computed at load, nothing on disk and 5.8 MB of int8 in memory. Hollowmere
  uses 26 of its 255 declared pairs.
- Embedding: 2,545 short texts in 7.7 s on two threads.

## Reach: what share of a player's memory this can touch

Values in the six remembered layers after scene 6 (one value in one tile):

| layer | values | concept | link (the value is a NAME) | literal | records the player made (their names) |
|---|---:|---:|---:|---:|---:|
| cap, Wren | 235 | 9 (3.8%) | 139 (59%) | 87 (37%) | 49 |
| cap, Corvin | 196 | 1 (0.5%) | 116 (59%) | 79 (40%) | 43 |
| cap, Isolde | 172 | 1 (0.6%) | 100 (58%) | 71 (41%) | 41 |
| fields, Wren | 76 | 5 (6.6%) | 24 (32%) | 47 (62%) | 27 |
| fields, Corvin | 63 | 2 (3.2%) | 12 (19%) | 49 (78%) | 22 |
| fields, Isolde | 111 | 0 | 33 (30%) | 78 (70%) | 31 |
| **all six** | **853** | **18 (2.1%)** | **424 (49.7%)** | **411 (48.2%)** | 213 |

- The 411 literals: 145 dates, 143 numbers, 89 prose strings, 17 `name` values, 14 short
  strings, 3 booleans. With the 213 record names counted as values, concepts are 1.7%.
- **By record:** 18 of the 255 records the six layers touch hold a remembered concept (7%).
  One link out from those reaches 55 (22%).
- **By ledger fact** (the landing table of `bench/mcp-scene/session/RESULTS-2.md`): of 29 facts,
  **one** has a concept in its typed home, F23 (Marta now counts Alder her enemy), stored that
  way in 4 of 6 layers. Its concept does not find it: Marta already had an `Enemy` tie in the
  base, and what changed is who the tie is with, which is a link. F18 (Old Tam's death) could
  have carried `Event kind: Death`; no player set it.
- **"Burned" is not a concept.** `Place.status` is a string field. Tested as an extension
  (short strings of string fields as pairs, 145 more): "places that were destroyed by fire"
  puts `Place status: Burned` first at 0.78 against 0.63 for the best wrong pair, and "where is
  the barge tied up" puts `Place status: Moored` first at 0.66 (the bare label ranks it 40th).
  The same extension lets in dice strings and table headings and raises the wrong pairs over
  the floor from 116 to 285. Short strings are 14 of the 853 values.
- **Links, a look and not a measurement.** Five cues against the 709 distinct
  `"{Model} {field}: {linked record's name}"` phrases of the base and one layer: a name made of
  ordinary words scores high when the cue contains it ("Hroth the Antlered" 0.93, "Gallow Hill"
  0.83), which is word matching by a dearer route; "who holds the bell now" finds `Relic
  itemtype: Bell` (0.70) and no holder.

So on this evidence the technique as proposed can seed from about 2% of what a player stored,
and reaches a fifth of the touched records after one hop if every one of those seeds were
found, which the figures above say they are not.

## Failures, with examples (phrase form, declared set)

- A near neighbour outranks the right value: "towns and villages" → `Place kind: Region` 0.71,
  `Settlement` 15th at 0.63. "a notable feature of the landscape that travellers steer by" →
  `Route terrain: Perilous` 0.73, `Landmark` 10th.
- The field's words pull in the whole field: "run-ins with hostile scouts along the way" →
  `Group type: Spies` 0.71; `Event kind: Encounter` 38th. "the legs of our travels, from one
  place to the next" → `Route kind: Passage` 0.77; `Event kind: Journey` 10th.
- A remembered change is invisible: "who has turned against a former friend" →
  `NPC tie kind: Former Lover` 0.67; `Enemy` 10th.
- Paragraphs: "Summary so far: the party travelled by night to Gallow Hill, a landmark with a
  gibbet, skirmished with Brackenfolk scouts …" has five right pairs; the best scores 0.53,
  fourth, below `Group type: Pilgrims`. The names-and-numbers summary ("Wren, Corvin and Isolde
  hold 2, 4 and 13 gold …") has no right pair and its top pair, `Rule category: Warden's
  Guide`, scores 0.64, higher than the right pairs of every real scene cue.
- No answer, yet over the floor: `Group form: League` for "football league standings" (0.69);
  `PC clothing: Soiled` for "perspex sheeting and other plastics" (0.67).
- Word matching fails every paraphrase and every layer cue that does not reuse a label word
  (0 of 7), and my version of it normalises by the whole phrase, so one matched value word
  seldom clears 0.5: counting any matched value word instead (added after the run) it keeps
  31 of 68 right pairs with 9 wrong, against 20 and 4.

## Not verified

- **I wrote the cues and the expected answers**, with the labels in view, and the scene cues
  use label words. The paraphrase and scene figures bracket the truth; neither is it.
- **One world, one model, 255 pairs at most, 26 in use.** Nothing here is evidence about a
  large vocabulary with hierarchy, alternative labels or scope notes (the AAT head), where the
  existing term vectors gain most from notes; pair vectors were not tried there.
- **The floors** were chosen on 27 cues and tested on 26. They are indicative.
- **Record scoring** is untested in any real sense: no record here holds more than two pairs.
- **The words baseline is a re-implementation** in Python of the resolver's folding rules
  (`ros-madair-resolve/src/text.rs`), not a call to it, and its scoring rule is mine.
- **"Term vectors as today"** is the label channel's cosine alone, given a whole cue. The
  resolver's lexical blend, hints, hierarchy and note channel were not run; today it is given
  a guessed name, not a paragraph.
- **Layer composition** is my replay of each journal (facts, minus the forgotten, a base tile
  hidden by a tile of the same id or by a single-valued group), not the server's reader. The
  concept rows were not cross-checked against each layer's `concepts_*.parquet`.
- **The clause split, the minimal-pair cues, the unfloored record ranking, the looser word
  rule and the link look were added after the first results** and are marked so above.
- **Not run:** another embedding model; the first session's layers; pair vectors in the
  server; any timing of a query.

## Files

- `DESIGN.md`, `cues.py`: the design and the cues, as committed before the run.
- `enumerate_pairs.py`: every value of the head and the layers, classified; works on copies of
  the layers under `<data>/memory-probes/fact-vectors/layers/`.
- `run.py embed | eval`; `results/report.txt`: every figure and the per-cue lines.
- `crates/ros-madair-embed/examples/embed_lines.rs`: the embedder, as the server runs it.
- Data (`RM_BENCH_DATA`, else `../rm-bench-data`): `memory-probes/fact-vectors/` holds
  `facts.jsonl`, `pairs.json`, `texts.jsonl`, `vectors.f32`, `results.json`, `parity.json`.
