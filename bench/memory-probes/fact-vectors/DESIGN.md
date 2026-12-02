# Fact vectors over categorical pairs: the design, fixed before anything is embedded

*2026-12-02. A measurement only: scripts, data and a write-up. Nothing in the server or the
on-disk format changes.*

## The proposal under test

Give each distinct **(field, concept value)** pair one vector; every tile holding the pair points
at it. Retrieve by: cue text → nearest pairs above a floor → the tiles and records holding them
→ expand along links. Free text and names are NOT embedded (the model cuts an unknown word into
pieces and matches junk; `docs/design/term-vectors.md`, "Saying nothing close").

## What is already known from enumerating the data (`enumerate_pairs.py`; no embedding)

- The Hollowmere player head has 1,278 records, 24 concept fields over 22 collections, 236
  concepts. **26 distinct (field, concept) pairs are in use** in the base; the six remembered
  layers of the second session add 4 more (30 in all). Every concept field with every concept of
  its collection is 255 pairs.
- `Place.status` ("Burned") is a **string** field, not a concept. As the proposal is stated, it
  is outside it. It is tested as an extension (below) and reported separately.

Thirty pairs is too few for a ranking test to mean much, so the main candidate set is the
declared one.

## Candidate sets

| set | what | pairs |
|---|---|---:|
| **declared** (main) | every concept field × every concept of its collection | 255 |
| used | the pairs some tile holds, in the base or any of the six layers: what a head would store | 30 |
| extension | declared + (string field, value) for values of at most 3 words and 24 characters, in fields other than `name` and `description` | declared + what the data has |

## Pair vectors

Stored vectors are int8 (`round(x·127)` of the L2-normalised vector), as a head stores them; a
cue's vector is float. The cue is embedded as written (the label channel has no query prefix);
one variant adds the model's retrieval instruction.

- **phrase**, three templates (`tie_kind` is written `tie kind`):
  - `T1` `"{Model} {field}: {Value}"` → `NPC tie kind: Enemy`
  - `T2` `"{Value} ({field} of {Model})"` → `Enemy (tie kind of NPC)`
  - `T3` `"{Model} ({model class}) {field} ({property}): {Value}"` with the CIDOC labels as words
    → `NPC (Person) tie kind (assigned property of type): Enemy`
- **sum**: `normalise(w·f + (1−w)·c)`, `c` the vector of the value's label alone, `f` the
  vector of `"{Model} {field}"`, `w` ∈ {0.3, 0.5, 0.7}; and one variant with `f` the vector of
  the field alias alone (`"tie kind"`), `w` = 0.5, which uses only strings the head already has
  vectors for. Built from the int8 vectors, as a server would at load time; nothing new stored.
- **value only** (`T0`, the label's own vector): the degenerate case, and the existing term
  vector.

## Record scoring

A tile's score is the best cosine of the pairs it holds that clear the floor. A record:

- **best**: its best tile.
- **idf**: Σ over its distinct pairs that clear the floor of `cos · ln(1 + N/df)`, `N` the
  records of the view, `df` the records holding the pair.
- **idf+fill**: the same, each term also multiplied by `1.1 − fill`, `fill` the share of the
  model's records that have the field at all (a field on nearly every record says little).
- **mean**: one vector per record, the normalised mean of its distinct pairs' vectors; the
  record's score is its cosine with the cue (floored the same way). Expected worst.

Records are ranked by score; at equal scores the wrong record is placed first (pessimistic),
since one pair held by 269 records gives 269 equal scores.

**Links**: from the five best records, one hop along links in either direction; how many of the
cue's `named` records that reaches, and how many records the hop returns.

## Cues

`cues.py`: 53 cues. 16 paraphrases of one category (P), 4 of two categories at once (C), 9 that
need a remembered layer (L), 10 scene descriptions or compaction summaries (S), 14 with no right
answer (N). Three of the L and S cues also have no right CONCEPT pair (the fact is a string, a
name, a number or a date), so 17 of 53 have no right pair in the declared set. **I wrote the
cues and the expected answers, with the labels in view.** They are not edited after the run; a
cue found to be wrong is reported as wrong, with the figures both ways.

## Metrics

Per cue, at the pair level, over a candidate set:

- rank of the first right pair (`ok` pairs are skipped: neither right nor wrong);
- right pairs in the top 5 and the top 10 (of how many right there are);
- margin: lowest right score − highest wrong score; and best right − highest wrong;
- for a cue with no right pair: the top score, and how many pairs clear the floor.

The same at the record level, on the cue's view, for each record scoring.

Summaries: mean reciprocal rank and the share with the first right pair at rank 1 / in 5 / in
10, by class; for no-answer cues the share with nothing over the floor and the mean count over
it.

## The floor

Candidates: the existing label floor 0.74, and one chosen for each pair form. A cue with a
right pair is **handled** at floor `t` when its top pair is right (or `ok`) and scores ≥ `t`; a
cue with none is handled when no pair scores ≥ `t`. The floor is the `t` in 0.50 … 0.90 (step
0.01) with the most cues handled on half A (the middle of the best run of values), and is then
tested on half B. Halves alternate within each class (`cues.py`).

## Baselines, on the same cues and candidate sets

- **words**: word matching over the `T1` phrases. Tokens as RM's resolver folds them (NFKD,
  diacritics dropped, lowercase, split on non-alphanumerics, the light plural stem, the stop
  list of `ros-madair-resolve/src/text.rs`), re-implemented in Python from that file, not
  called. Score: the IDF-weighted share of the phrase's tokens found in the cue (IDF over the
  phrases); a pair "clears" at ≥ 0.5 with at least one token of the VALUE matched.
- **term vectors as today**: field and concept resolved separately. The pair's score is the
  cosine of the cue with the concept's label vector (the `label` channel, floor 0.74); pairs
  sharing a label tie. Reported beside it: whether the cue's cosine with the right field's or
  model's name reaches 0.74. Only the vector channel of the resolver is used, not its lexical
  blend (that is what the words baseline is for), and the resolver is given a paragraph where
  today it is given a guessed name.

## Also reported

- pairs differing only in the field, or only in the value: the cosines between them, for each
  pair form (the declared set has `NPC`/`PC tie kind`, `Place`/`Route terrain`, `Oily` hair and
  skin, `Filthy` hair and clothing, `Short` physique and distance, `Long` hair and distance);
- distinct pairs and vectors, bytes in a head (measured by writing them in the layout of
  `terms_vectors.parquet`), and the same projected to 100,000 records and a few thousand concepts;
- **reach**: of the values in each remembered layer, how many are concepts, how many links (the
  value is a NAME), how many literals (numbers, dates, booleans, short strings, prose), and how
  many are the names of records the player made; and the same per ledger fact, from the landing
  table of `bench/mcp-scene/session/RESULTS-2.md`.

## Parity

The embedder is RM's own (`crates/ros-madair-embed/examples/embed_lines.rs`: `OnnxEmbedder`, the
model directory the session used). Check: the vectors it gives for the head's concept labels,
quantised, against the rows of the head's own `terms_vectors.parquet`.
