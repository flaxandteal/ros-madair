# Term vectors: matching a guess by meaning (as built)

*2026-12-01. Step 5 of `llm-query-resolution.md` ("vectors"). It builds what
`term-resolution-spike.md` recommended: one vector per distinct string in an
opt-in side file, hierarchy composed at query time, lexical evidence dominant,
descriptions on a separate channel. The measurements are in
`bench/terms/results/vectors.md` (the spike's queries through the Rust
resolver) and `bench/terms/results/blind-replay.md` (the blind test's real
calls). The queries are the spike's, written with the labels in view: read the
numbers as direction, as there.*

## What it is for

A model querying a head guesses names. When a guess does not resolve it gets a
list to choose from, and that list was trigram noise (`perspex` → pepper,
persimmon, perspiration), and a field named by what it means (`usage` for
`role`) was not found at all. With vectors the list is ranked by meaning as
well as spelling.

What changed, on the spike's 328 concept queries against the AAT head (5,567
concepts, alternative labels and scope notes in the head):

| | without vectors | with vectors |
|---|---:|---:|
| guesses that come back `unmatched` | 55 | 78 |
| of those, the right term in the first 5 / 10 / 20 listed | 6 / 7 / 7 (11% / 13% / 13%) | 51 / 58 / 68 (65% / 74% / 87%) |
| right term resolved, or within the first 5 / 10 offered (all 328) | 0.74 / 0.74 | 0.88 / 0.90 |
| resolved to the WRONG term, silently | 35 | 13 |
| resolved to the right term | 198 | 190 |
| returned as a tie containing the right term | 39 | 46 |

Held-out half (161): unmatched shortlist 1 / 1 / 1 of 21 → 21 / 24 / 28 of 32;
offered within 5 / 10: 0.78 / 0.78 → 0.89 / 0.91; silent wrong 15 → 5.

Where the gain is and is not:

- **Blind descriptions** (60 paraphrases using none of the label's words):
  offered within 5 / 10 goes from 0.08 / 0.10 to 0.62 / 0.70. This is almost
  all of it, and it comes from the SCOPE NOTES: against labels alone the blend
  ranks a paraphrase's target first 8% of the time, top-10 17%.
- **Synonyms the head does not store** (18: quicksilver, hessian, perspex):
  with alternative labels in the head 15 of 18 resolve on spelling and vectors
  add nothing. With NO alternative labels: 0 resolve either way, and the right
  term is within the first 5 offered for 1 of 18 without vectors and 3 of 18
  with. The sentence model does not know trade names; synonyms come from
  alternative labels (or the caller's own alternates), as the spike found.
- **Names, misspellings, homonyms with a hint**: already 0.9 and up. Vectors
  cost one right resolution in 22 misspellings and one in 16 flat names (each
  becomes a question with the right term listed) and remove every silent wrong
  resolution of a homonym with a structured hint (3 → 0).
- **Schema** (128 queries over 872 model and field names): silent wrong 7 → 0;
  right field within the first 5 / 10 offered 0.57 / 0.61 → 0.74 / 0.81; a
  field described by meaning (40 queries) 0.10 / 0.15 → 0.55 / 0.65.

## The file: `terms_vectors.parquet`

Beside `concept_labels.parquet`, in a head or an overlay. Contract:
`ros_madair_format::term_vectors`.

One row per (channel, distinct string), sorted by `channel`, `key`:

| column | type | |
|---|---|---|
| `channel` | VARCHAR | `label` (names) or `note` (definitions) |
| `key` | VARCHAR | first 32 hex digits of the SHA-256 of the string's UTF-8 bytes, exactly as written: `substr(sha256(text), 1, 32)` |
| `vec` | LIST(TINYINT), always `dim` long | the vector, L2-normalised then `round(x · 127)` |

Footer key-value metadata (`rm.term_vectors.*`): layout `version` (`1`),
`model` id, `dim`, `normalisation` (`l2`), `scale` (`127`),
`query_prefix.label`, `query_prefix.note` (the model's retrieval instruction,
used for queries against notes only), and `model_sha256` (the weights file;
informational).

- **One vector per string, not per concept.** Two concepts labelled `gold`
  share a row, so they still tie exactly. Ancestors are not blended in: the
  spike measured blended path vectors at 3–65% on homonyms against 91% for
  query-time composition.
- **The string is not stored**, only its key. A reader looks a string it
  already holds up by hashing it. The file adds no text to a head and repeats
  none of the labels file (whose scope notes would otherwise be stored twice).
- **Two channels, never one score.** `label`: preferred, alternative and
  hidden labels, collection names; model names, slugs as words, field names,
  aliases as words, and the name forms of ontology classes and properties
  (`E57 Material`, `E57`, `Material`). `note`: scope notes and field
  descriptions. A string that is both has a row in each.
- **Opt-in.** Written only when the emitter is given a model
  (`--vectors-model <dir>`, or `ros-madair-emit vectors <head> --model <dir>
  [--data <input dir>]` on a head already emitted). Without one the head is
  byte for byte what it was. Listed in the manifest and covered by the
  `snapshot_id` and so by the signature; `FORMAT_VERSION` stays 7 (no store
  glob matches the name; a reader that does not know the file never opens it).
  A stale file left in the output directory by an earlier emit is removed.
- **Not deterministic across machines.** The strings and their order are; the
  vectors are whatever the model's runtime returns, and a different CPU or
  ONNX Runtime build may round a component the other way. A head with vectors
  has a reproducible snapshot id only on one build of the supplier.

On the AAT head: 16,153 label and 5,086 note vectors, 6.44 MB (303 bytes a
vector; int8 barely compresses). The head goes from 1.58 MB to 8.03 MB: the
vectors are four fifths of it. Every other file is unchanged.

### Tier rule

The strings are read back from the HEAD, not from the emitter's inputs: the
vocabulary strings from the head's own `concept_labels.parquet`, the schema
strings from the models and fields that remain (a model not in
`exclude_models`, a node whose nodegroup is not in `exclude_nodegroups`). The
labels file of a tiered head is already cut to the vocabulary its remaining
fields use, so a tiered head has a vector for exactly the strings it still
carries. A vector is a lossy function of its string and a key confirms a
guessed string, so this is the same disclosure rule as for labels, not a
weaker one. `ros-madair-emit vectors` reads the exclusions from the head's
manifest. Tested: `ros-madair-emit/tests/term_vectors.rs` (a field cut and a
model cut; no key of a tiered head is outside its own labels file and
remaining schema).

What the file does disclose that the head did not: that a string with a given
hash is present (for schema strings, which a head does not otherwise carry:
the names of its remaining models and fields).

### Layer rule

Rows are keyed by string, so composing layers is a union of string → vector,
the topmost layer that has a string supplying it. A layer with no file adds
and hides nothing; a synonym overlay ships the vectors of the strings it adds.

**Vectors of different models are never compared.** One space is in use per
load: the caller's model's, or with no model the lowest layer's that has a
readable file. A layer whose footer names another model, length, normalisation
or query instruction, or has no readable footer, or a row of the wrong length,
is ignored WHOLE and reported with the reason (`embedded with model 'x', not
'y'`); its strings are then matched by spelling only. The MCP server says so
in `semantic.ignored_layers`. The weights hash is not part of the comparison:
a float32 and an int8 export of one model are one space.

The files are read after the open's verify gate: a vector file altered after
sealing, or dropped unlisted into a sealed head, refuses the open
(`ros-madair-duck/tests/term_vectors.rs`). Only local layers are read; a
reader opened over HTTP reports no vector files.

## The supplier

`ros-madair-embed`, behind the `vectors` feature of `ros-madair-emit` and
`ros-madair-mcp` (off by default). ONNX Runtime through `ort` plus the Hugging
Face `tokenizers` crate, running a model from a directory the caller names:
`model.onnx`, `tokenizer.json` and `rm-embed.json` (`{"model": id, "pooling":
"cls"|"mean", "query_prefix_note": …, "floor_label": …, "floor_note": …}`;
the floors are optional, see "Saying nothing close"). Nothing is downloaded
at run time. Besides vectors the supplier says how its tokenizer cuts a text
into word pieces (`Embedder::pieces`), which is what the subword-artefact
check reads.
Anything implementing `ros_madair_format::term_vectors::Embedder` can write a
vector file (`ros_madair_emit::vectors::add_term_vectors`); the tests use a
hashing one.

`ort` + `tokenizers` against `fastembed`:

| | `ort` 2.0.0-rc.13 + `tokenizers` 0.23 | `fastembed` 7.8 |
|---|---|---|
| crates in its dependency graph (minimal features) | 98 | 116 (the same two plus `ndarray`, `safetensors`, …) |
| builds on this workspace's pinned toolchain (1.91.1) | yes | no: every 7.x pins `ort =2.0.0-rc.15`, which needs rustc 1.92 |
| downloads models itself | no | yes by default (hub client) |

So `ort` directly. `fastembed` was not built (it cannot be, on the pin).
`ort` is pinned to rc.13 for the same reason.

Cost, measured at `-j2`:

| | |
|---|---|
| `ros-madair-embed` alone, cold | 52 s (includes fetching the ONNX Runtime static library) |
| first build of `ros-madair-emit --features vectors` | 650 s, 1.5 GB peak. Not the supplier: the feature changes the unified features of shared dependencies, so `libduckdb-sys`, `arrow` and `alizarin-core` are compiled a second time. Later builds of either flavour are incremental. |
| `ros-madair-emit` binary | 34.5 MB → 58.9 MB |
| `ros-madair-mcp` binary | 31.1 MB → 55.6 MB |
| packages added to `Cargo.lock` | 55 (locked for everyone; compiled only with the feature) |

The `download-binaries` feature of `ort` fetches the runtime at BUILD time
(pyke's CDN); `ORT_LIB_LOCATION` links a local one instead. A default build
compiles none of this (`ros-madair-embed` without its `onnx` feature is a
config struct).

ONNX against the spike's PyTorch embeddings, 400 strings (200 labels, 150
scope notes, 50 instructed queries): cosine 1.000000 mean and minimum; after
int8, minimum 0.9989 (`ros-madair-embed/tests/onnx_parity.rs`, ignored unless
`RM_EMBED_MODEL` is set).

## The matcher

`ros_madair_resolve::vector`: arithmetic over vectors the caller supplies. No
model, no I/O; the crate still builds for `wasm32-unknown-unknown` (built, not
run there).

```
leaf    = best over the candidate's labels of  weight(kind) · (α · lexical + (1 − α) · cosine)
context = best over ancestors of  decay · max(lexical match, cosine)(hint, ancestor label)
score   = leaf + λ · context
```

- `score_with(index, guess, params, Some(&Semantic{vectors, queries}))`. A
  label or a guess text with no vector is scored lexically at full weight, so
  a missing vector costs a candidate nothing.
- `query_texts(index, guess)` lists what the caller must embed: the name, each
  hint segment, and for a flat guess ("gold metal") the name/hint split per
  label sharing a word. Median 3 texts a guess, 95th percentile 13, most 31.
- `Params::hybrid()`: α 0.5, λ 0.5, β 2.0. The best of a 3 × 3 × 2 grid on the
  dev half of the concept queries, and the spike's own tuned values. The same
  values are used for schema, where the dev half preferred α 0.7, λ 0.8 by a
  margin that did not hold on the test half.
- `describe_by_vector`: the note channel. Candidates ranked by cosine of the
  guess (embedded with the model's retrieval instruction) with their note's
  vector; an item with no note stands in with its label's vector.
- `shortlist`: merges the two rankings BY RANK, never by score, and labels
  each candidate `lexical`, `label-vector` or `note-vector`.

This reproduces the spike: its sentence-model hybrid scored 0.93 / 0.96 on
names and 0.91 / 0.99 on homonyms with a hint (top-1 / top-5); this code,
reading the vectors from the head's file, gives 0.93 / 0.96 and 0.91 / 0.99.
Routed descriptions 0.39 / 0.65 against its 0.41 / 0.65.

## What a vector match licenses, and what it does not

**It orders candidates and fills the list. It never resolves a slot.** Three
rules, each from a measurement.

1. **Acceptance is lexical.** A slot is matched only when the top candidate's
   LEXICAL evidence reaches `accept` (0.6). With α = 0.5 a candidate found by
   vector alone has a leaf of at most 0.5, so the question is whether weak
   spelling plus a good vector should do. Letting a blended leaf accept:

   | accept when the blended leaf is at least | right resolutions gained | silent wrong resolutions gained |
   |---|---:|---:|
   | 0.7 | 2 | 4 |
   | 0.6 | 7 | 24 |
   | 0.5 | 8 | 55 |

   (328 concept queries, alternative labels in the head. With none: 7 against
   36 at 0.6, and of the 18 stored-nowhere synonyms none gained, 6 lost.) Most
   of the wrong ones are paraphrases resolved to a neighbour of the right
   term. `Params::accept_vector` exists to measure this and is off.

2. **Vectors may withhold a resolution, never grant one**
   (`decide_blended`). A slot resolves to X only when the blended ranking
   puts X alone at the top AND the lexical matcher, run on the same guess
   with the server's ordinary parameters, also resolves to X. If spelling
   alone ties X with others, the tie stands (listed in blended order). If
   spelling resolves elsewhere or not at all, both are offered, the blended
   choice first. So the guesses that resolve with vectors are a subset of
   those that resolve without, each to the same item.

   Deciding on the blended ranking wherever it had lexical evidence was
   tried: 206 right and 17 silent wrong (from 198 and 35). But 3 of the 17
   were new, each a near-tie the vector broke the wrong way (`fibreglas`
   between fiberglass and glass fiber; `diamond gemstone` to gemstone;
   `emerald green colour` to the pigment), on schema 5 of its 7 were new
   (`sensor name` to `Sensor type`), and replaying the blind test's calls it
   silently chose between two alternative names the caller had offered
   (`["parchment", "vellum"]`, `["red", "red colors"]`) that the lexical
   server had rightly returned as a choice. Any two texts have some cosine,
   so a rule that lets vectors split a lexical tie splits every tie. With the
   rule as built: 190 right, 13 silent wrong, and all 35 blind calls keep
   their outcome.

   The 13 that remain are wrong on spelling too (a paraphrase containing a
   label's word; `slate roof covering` → roofing slate). Vectors remove 22
   of the lexical matcher's 35 silent wrong resolutions by disagreeing; they
   cannot remove one both agree on.

3. **Descriptions are a separate channel, and the list keeps both.** An
   unmatched guess of three or more content words whose best name candidate
   has lexical evidence under 0.8 reads as a description (the spike's
   router): notes lead two to one. Otherwise names lead two to one. Neither
   channel is ever shut out, because the router is wrong about one flat
   homonym phrase in five:

   | list for an unmatched guess | right term in the first 5 / 10 / 20 |
   |---|---|
   | lexical ranking (no vectors) | 6 / 7 / 7 of 55 |
   | blended name ranking only | 15 / 18 / 24 of 78 |
   | interleaved 1:1 | 46 / 52 / 64 of 78 |
   | routed, one channel only | 51 / 62 / 69 of 78 |
   | **routed, 2:1 (as built)** | 51 / 58 / 68 of 78 |

   One channel only is 4 better at ten and loses 3 of 13 homonym phrases
   outright when the head has no alternative labels (10 of 13 against 13 of
   13 within twenty); on schema it is clearly worse (32 against 36 of 54 at
   ten). A caller that knows it is describing says `"kind": "description"`
   and gets the note channel alone.

Unchanged: hierarchy and `under` (query time, both channels), the class
constraints on model and field guesses, and scope: a concept is a candidate
only inside its field's declared ∪ observed vocabulary, whatever its vector.

## Saying nothing close

*Added 2026-12-01, after the blind re-run. Measurements:
`bench/terms/results/vectors.md`, "Saying nothing close".*

Any two texts have some cosine, so "the nearest twenty" is always a full
list. For a word the model does not know it is a list of lookalikes: the
re-run's bare guess `perspex` against the AAT head came back with 14
`label-vector` and 6 `note-vector` candidates (perspiration, peroba,
perfluoropolyether, pepper, persimmon, perlite) and no acrylic. The cause is
the tokenizer. `bge-small-en-v1.5` has no entry for `perspex`: WordPiece cuts
it into `per`, `sp`, `ex`, and `perspiration` into `per`, `sp`, `ira`, `tion`.
The vector of a cut-up word is composed from its pieces, so its neighbours
are the strings that share them. Vectors may withhold or shortlist, never
grant; twenty lookalikes presented as matches by meaning is not a shortlist.

Three things now stand between a candidate and the list of an `unmatched`
guess (`ros_madair_resolve::{Floor, sift, sift_notes, subword_artefact}`).
None of them touches what resolves, ties or is asked about: every count of
right, silently wrong and tied resolutions is what it was.

1. **A floor per kind of evidence.** A candidate found by its label's vector
   needs cosine ≥ `floor.label`; by its note's vector, ≥ `floor.note`; by
   spelling, lexical evidence ≥ `floor.lexical` (0.55, just under `accept`).
   One that passes on spelling only is scored and labelled on spelling only.
   The cosine floors belong to the MODEL (unrelated short strings sit near
   0.5 under bge-small; another model has another scale): the supplier may
   give them (`rm-embed.json`: `floor_label`, `floor_note`), else
   `Floor::for_model` has the measured ones, else there is no floor and
   `semantic.floor` in every answer says so. bge-small: **0.74 / 0.64**.

2. **The subword-artefact check.** The supplier says how its tokenizer cuts a
   text (`Embedder::pieces`: per word, the pieces as written). A guess word in
   one piece is a word the model has; a word in several is spelt out to it.
   `piece_share(guess, label)` is the share of the guess's letters (content
   words) lying in pieces of CUT words that the label also has as pieces:
   `perspex`/`perspiration` 5 of 7, `plumbago`/`plum` 4 of 8,
   `quicksilver`/`quicklime` 5 of 11. At 0.3 or more (`ARTEFACT_SHARE`) the
   label's vector similarity is discounted to nothing: the candidate can
   still be listed on its spelling, not as a match by meaning. Not counted: a
   guess word in one piece; a piece of one letter; a stop word; and a cut
   word the label contains whole (`polyester` in a guess of three words
   against the label `polyester` is the word itself). The same test is put to
   a note candidate through its term's label (a note defining
   `perfluoropolyether` is near `perspex` for the reason the label is).

3. **The answer says it.** With nothing left the slot comes back `unmatched`
   with no candidates and the note *"Meaning-search found NOTHING CLOSE either
   (nearest label similarity 0.73, nearest note 0.63; this model's floors are
   0.74 and 0.64), so nothing is listed. Do not take a lookalike for it: try
   other names for the same thing (a generic term for a trade name; several
   at once as a list)."* With only near spellings left it says those are
   spellings. A `"kind": "description"` guess near no note is `unmatched`,
   not an empty `described`. `browse … describe` lists only what is near and
   carries `nothing_close`.

### What it costs and buys (bge-small, floors 0.74 / 0.64 / 0.55)

Guesses that HAVE a right answer. offered@10 = resolved right, or the right
term within the first 10 listed. "Junk only" = a list was sent and the right
term is not in it (within 20). The classes are the spike's; the head has
alternative labels unless said.

| set (n) | | offered@10 | silent wrong | unmatched | of them: right term listed / junk only / nothing listed | mean listed |
|---|---|---:|---:|---:|---|---:|
| all concept queries (328) | before | 0.90 (294) | 13 | 78 | 68 / 10 / 0 | 20.0 |
| | after | 0.89 (293) | 13 | 78 | 67 / 10 / 1 | 17.8 |
| blind descriptions (74) | before | 0.69 (51) | 4 | 66 | 58 / 8 / 0 | 20.0 |
| | after | 0.68 (50) | 4 | 66 | 57 / 9 / 0 | 18.8 |
| unstored synonyms, NO alternative labels in the head (18) | before | 0.17 (3) | 4 | 12 | 3 / 9 / 0 | 20.0 |
| | after | 0.11 (2) | 4 | 12 | 2 / 5 / 5 | 3.1 |
| all schema queries (128) | before | 0.81 (104) | 0 | 54 | 44 / 10 / 0 | 20.0 |
| | after | 0.83 (106) | 0 | 54 | 39 / 13 / 2 | 9.6 |
| fields by meaning (40) | before | 0.65 (26) | 0 | 36 | 30 / 6 / 0 | 20.0 |
| | after | 0.65 (26) | 0 | 36 | 25 / 9 / 2 | 8.3 |

Guesses with NO right answer (`bench/terms/queries/negatives.psv`: 44 against
the vocabulary, 20 against the schema; names, made-up words shaped like
trade names, real words outside the domain, descriptions of things that are
not materials). **These were written after the fault was known, by the
author of the floor: read them as "does it do what it was built for".**

| set | unmatched | before: nothing close / junk-only list | after | mean listed, before → after |
|---|---:|---|---|---|
| vocabulary (44) | 39 | 0 / 39 | **30 / 9** | 20.0 → 0.6 |
| … made-up words (11) | 8 | 0 / 8 | 5 / 3 | 20.0 → 1.2 |
| … real words outside the domain (19) | 17 | 0 / 17 | 13 / 4 | 20.0 → 0.4 |
| … names, descriptions (14) | 14 | 0 / 14 | 12 / 2 | 20.0 → 0.5 |
| schema (20) | 20 | 0 / 20 | **14 / 6** | 20.0 → 1.4 |

(The other five of the 44 are taken on SPELLING, wrongly, floor or no floor:
`glaxomite` resolves to glauconite, `trennalite` ties tremolite with
tennantite. A made-up word one edit from a label is a misspelling as far as
the lexical matcher can tell. Not this change's doing, and not fixed by it.)

What got worse, in full (`results/vectors.md` lists every right answer that
moved):

- one concept query in 328 leaves the first ten on balance: a paraphrase
  whose target was listed on a note at 0.63, just under the note floor;
- **`catgut` → gut** is no longer offered (unstored synonyms 3 → 2 of 18).
  Its label cosine is 0.738 against a floor of 0.74, and at lexical 0.45 it
  is under the spelling floor too. A lower label floor would not have saved
  it: `gut` is a piece of `catgut`, a word the model has no entry for, so the
  piece check discounts it as well. The one real synonym in this set that is
  indistinguishable from a lookalike by anything measured here;
- **schema: six right answers are no longer listed**, three of which were in
  the first ten (`which device took the reading` → Made by sensor, listed
  2nd; `flood extent polygon` → HazardFootprint, 4th; `kind of disaster` →
  Hazard type, 9th) and three at 12–18. Each was found on a note or a label
  just under its floor. Five others move INTO the first ten as the weak
  candidates above them go (`monitoring device` → Sensor 15th → 4th;
  `underlying rock at the site` → Geology 18th → 6th), so offered@10 on
  schema goes up, 104 → 106, while junk-only lists among fields by meaning go
  6 → 9 and two guesses get nothing. A net gain made of real losses;
- lists for guesses that do have an answer are shorter (20 → 17.8 for
  concepts, 20 → 9.6 for schema): fewer second choices to read.

### The curve, and the point taken

offered@10 as counts over the four sets with a right answer, against the
unmatched no-answer guesses answered "nothing close" (vocabulary of 39 +
schema of 20). Piece check on, lexical floor 0.55.

| note floor (label 0.74) | concepts (328) | descriptions (74) | schema (128) | fields by meaning (40) | nothing close |
|---|---:|---:|---:|---:|---|
| no floor at all | 294 | 51 | 104 | 26 | 0 + 0 |
| 0.58 | 294 | 51 | 111 | 30 | 13 + 7 |
| 0.60 | 294 | 51 | 110 | 29 | 21 + 8 |
| 0.62 | 294 | 51 | 110 | 29 | 24 + 14 |
| **0.64** | 293 | 50 | 106 | 26 | **30 + 14** |
| 0.66 | 293 | 50 | 102 | 22 | 31 + 17 |
| 0.68 | 292 | 49 | 99 | 20 | 32 + 17 |
| 0.70 | 289 | 46 | 96 | 18 | 32 + 18 |
| 0.74 | 277 | 34 | 94 | 17 | 32 + 18 |

| label floor (note 0.64) | concepts | descriptions | schema | fields by meaning | nothing close |
|---|---:|---:|---:|---:|---|
| 0.64 | 292 | 50 | 106 | 29 | 7 + 6 |
| 0.70 | 293 | 50 | 106 | 27 | 17 + 11 |
| 0.72 | 293 | 50 | 106 | 27 | 23 + 13 |
| **0.74** | 293 | 50 | 106 | 26 | **30 + 14** |
| 0.76 | 296 | 53 | 103 | 24 | 33 + 14 |
| 0.80 | 296 | 54 | 101 | 24 | 33 + 14 |

The rule the point was taken by (`bench/terms/floor.py`, so that another
model's floor is chosen the same way): the pair with the most no-answer
guesses answered "nothing close" among those where offered@10 is at most ONE
query under the unfloored figure on each of the four sets; on a tie the lower
floors. The description gain the channel exists for is kept (0.69 → 0.68 on
blind descriptions, from 0.10 without vectors; fields by meaning 0.65 →
0.65). The note floor is the one with a real trade: 0.62 keeps everything
(and gains 6 schema hits over no floor) and answers 38 of 59 "nothing close";
0.64 gives 44 of 59 for one concept and four schema hits; past 0.66 the
description channel starts to go (0.70: 46 of 74). The label floor is flat for
right answers from 0.64 to 0.84, because a label reached by meaning with a
right answer is either well above it or was not in the first ten anyway; it
is set where "nothing close" stops rising.

The point the rule does NOT take, and the owner may prefer: **0.76 / 0.62**
loses nothing anywhere (concepts 297, descriptions 54, schema 108, fields by
meaning 28: each ABOVE the unfloored figure) and answers 40 of 59 "nothing
close" instead of 44. It is the choice if no right answer may be traded.
Its price is the headline case: `perspex` then lists at least one stray term
(flyspeck, on its note at 0.63). Both are a line in `rm-embed.json`.

Rejected: a floor RELATIVE to the guess's own distribution (z-score of a
candidate's cosine over the whole vocabulary), tried in a simulation of the
shortlist before the absolute floor was built. At the setting that answered
14 of 39 "nothing close" it had lost 11 concept hits; the absolute floor
answers 30 for 1. The dev and test halves agree (concepts 147 / 146
against 147 / 147 unfloored; schema 46 / 60 against 47 / 57).

The piece check on top of the floor: "nothing close" 28 → 30 of 39; junk-only
lists for unstored synonyms 7 → 5; it moved no right answer into or out of
the first ten or a list (`catgut` was already under the floor). Most of the perspex-shaped junk is already under 0.74
(perspiration 0.73, perlite 0.72); the check is for the lookalikes that are
not (`plumbago` → plum 0.80, `limewood` → lancewood 0.80, `perdantex` →
mordant 0.79, `trennalite` → tremolite 0.88), which no floor a synonym can
clear would stop. An earlier form of the check ("shares any piece") took
`polyester` out of the list for `polyester plastic resin` and `volcanic
glass` out of the list for a seven-word description containing `glassy`;
hence the share of the WHOLE guess and the whole-word exemption.

### `find`

A name that nothing spells came back `candidates`, made of records reached
through a term NEAR the words: in the game runs, `Sable Wren` → Brannoc Vale
(via the term Warden), `the Anvil` → four records via Warden, Smith and
Tower, `spell` → Dual Weapons via Combat. Now:

- a record reached only by meaning is never a candidate. It is listed apart,
  under `related_by_meaning` ("NOT matches for the name…"), and counts for
  nothing in `status`: a name nothing spells is `unmatched`;
- a term is tried by meaning only above the model's floor and never as a
  subword artefact, so on those calls the list is in fact empty.

Replayed against the same heads with the old and the new binary: the three
calls above go from `candidates` to `unmatched` with nothing listed; `Sable
Wren` on the full head stays `unique` (it is a record's name) and loses its
unrelated companion; every other `find` is unchanged. The museum run's 40
calls are unchanged but for `perspex` (20 candidates → none).

## A larger model

*2026-12-01. Three other models through the same emit, the same queries and
the same floor rule. The default was NOT changed. Model files were fetched
from Hugging Face into `rm-bench-data/term-vectors/model/` (outside the
repository); per-model reports were written by `vectors_eval.sh` with
`OUT=`/`FLOOR=` and are not committed.*

| | bge-small-en-v1.5 (default) | bge-base-en-v1.5 | gte-base | multilingual-e5-small |
|---|---:|---:|---:|---:|
| dimension, pooling | 384, cls | 768, cls | 768, mean | 384, mean |
| `model.onnx` (+ tokenizer) | 133 MB (0.7) | 436 MB (0.7) | 436 MB (0.7) | 470 MB (17) |
| `terms_vectors.parquet`, AAT head (21,239 strings) | 6.44 MB | 11.29 MB | 10.81 MB | 5.94 MB |
| the head (1.58 MB without vectors) | 8.03 MB | 12.88 MB | 12.39 MB | 7.52 MB |
| emit of the vectors (20 cores) | 71 s | 311 s | 310 s | 118 s |
| server: model load / reading the vectors | 0.54 s / 70 ms | 2.0 s / 130 ms | 2.3 s / 190 ms | 2.6 s / 80 ms |
| one text embedded | 3.8 ms | 11.3 ms | 11–17 ms (machine busy) | 4.7 ms |
| matcher, score + rank one guess, median | 12 ms | 25 ms | 26 ms | — |
| server time per call, the re-run's 40 calls, median | 16 ms | 30 ms | 30–44 ms | 22 ms |
| floor by the rule (label / note) | 0.74 / 0.64 | 0.76 / 0.52 | 0.84 / 0.82 | 0.84 / 0.82 |

The binary is the same for every model (`ros-madair-mcp` 37.4 MB, 61.9 MB
with `--features vectors`).

offered@10, no floor → with that model's floor:

| set (n) | bge-small | bge-base | gte-base | multilingual-e5-small |
|---|---|---|---|---|
| all concept queries (328) | 294 → 293 | 299 → 299 | 301 → 302 | 294 → 293 |
| blind descriptions (74) | 51 → 50 | 57 → 57 | 58 → 59 | 52 → 51 |
| unstored synonyms, no alternative labels (18) | 3 → 2 | 5 → 4 | 4 → 3 | 3 → 2 |
| all schema queries (128) | 104 → 106 | 109 → 110 | 102 → 104 | 94 → 98 |
| fields by meaning (40) | 26 → 26 | 28 → 28 | 25 → 25 | 18 → 21 |
| no right answer, answered "nothing close" (vocabulary + schema) | 30 of 39 + 14 of 20 | 26 of 39 + 9 of 20 | 25 of 38 + 12 of 20 | 6 of 38 + 3 of 20 |

Ranking alone (top-1 / top-5 / top-10 of the right term, pessimistic):

| | bge-small | bge-base | gte-base | multilingual-e5-small |
|---|---|---|---|---|
| descriptions, routed (74) | 0.39 / 0.65 / 0.81 | 0.45 / 0.77 / 0.84 | 0.36 / 0.72 / 0.82 | 0.42 / 0.68 / 0.73 |
| unstored synonyms by LABEL blend (18) | 0.11 / 0.11 / 0.17 | 0.06 / 0.11 / 0.22 | 0.06 / 0.11 / 0.17 | 0.11 / 0.11 / 0.11 |
| unstored synonyms by NOTE vector (18) | 0.11 / 0.17 / 0.22 | 0.11 / 0.39 / 0.50 | 0.11 / 0.39 / 0.44 | 0.11 / 0.22 / 0.39 |
| misspellings, label blend, top-1 (22) | 0.95 | 0.77 | 0.95 | 1.00 |
| fields by meaning, note vectors (40) | 0.42 / 0.60 / 0.72 | 0.47 / 0.75 / 0.82 | 0.53 / 0.62 / 0.78 | 0.35 / 0.45 / 0.60 |

What it says:

- **A base model is better at descriptions, by 6 to 7 of 74 at ten, and at
  nothing else by much.** Concepts overall +5 to +7 of 328; schema +5
  (bge-base) or −2 (gte-base).
- **No model finds trade names.** `perspex` → polymethyl methacrylate is in
  no model's first ten by label (cosine 0.54 under bge-small, against 0.73
  for perspiration). The best is 5 of 18 offered (bge-base). The larger
  models do rank the synonym's SCOPE NOTE better (top-10 0.50 against 0.22):
  a note often names the synonym. A single-word guess is name-led, so little
  of that reaches the list.
- **`perspex` after the floor**: bge-small and gte-base answer nothing close.
  bge-base lists five unrelated terms on their notes at 0.52–0.53, because
  the rule puts its note floor at 0.52 (its description gains sit low on its
  scale, and the rule protects them); multilingual-e5-small lists two. A
  larger model does not make the answer more honest: by the same rule the
  default says "nothing close" to 44 of 59 no-answer guesses, bge-base to 35,
  gte-base to 37 of 58.
- bge-base ranks a misspelling's target first less often (0.77 against 0.95)
  because its lookalike similarities are higher; resolution is on spelling
  and is not affected, the order of a list is.
- multilingual-e5-small is no better in English and its similarities are too
  compressed to floor (9 of 58). It was run with `query: ` on guesses and
  NOTHING on the stored strings (the file format has one prefix per query
  channel and none for what is stored; e5 wants `passage: ` there), so this
  is not a fair run of e5, only of e5 as this format can use it. Irish
  labels were not measured with any model.

**The cheap fix for trade names is not a model.** The caller's own other
names, measured on the same 18 with NO alternative labels in the head
(`resolve_eval`, `queries/synonym_alternates.psv`, lexical matcher only):

| | resolved right | resolved wrong | right term in the first 5 |
|---|---:|---:|---:|
| the guess as written, no vectors | 0 | 7 | 1 of 18 |
| the guess as written, best model (bge-base), offered | 0 | not counted | 5 of 18 within ten |
| with the caller's alternates (`["perspex", "acrylic", "polymethyl methacrylate"]`) | 12 | 0 | 18 of 18 (6 as ties to choose from) |
| alternative labels stored in the head | 15 | 1 | 15 of 18 |

In the blind re-run the model did exactly this unprompted on its next call
and got its answer. The "nothing close" note now asks for it.

**Recommendation: keep bge-small as the default.** A base model costs 3.3×
the model file, 1.7× the vector file (the head goes 8.0 → 12.9 MB), 4.4× the
emit, 4× the start and about 2× per call, for 6 or 7 more of 74 descriptions
found and nothing for trade names; and its floor separates worse. If a
deployment lives on descriptions (a vocabulary with good scope notes, callers
that describe rather than name) bge-base is the one to opt into: best on
descriptions, synonyms by note and schema. It needs its floors in
`rm-embed.json` (`"floor_label": 0.76, "floor_note": 0.52`, or a higher note
floor if junk matters more than description recall: 0.56 answers 44 of 59
"nothing close" and costs 6 of its 28 fields by meaning, 8 of 110 schema
hits and 2 of its 4 synonyms). Synonyms are better bought with alternative
labels in the head, or the caller's alternates, than with dimensions.

## In the MCP server

`ros-madair-mcp --vectors-model <dir>` (`RM_MCP_VECTORS_MODEL`), in a build
with `--features vectors`. Asking for a model in a build without the feature
is an error at start, not a silent lexical server.

- **Concept and field guesses** that come back `unmatched` list up to 20
  candidates ABOVE THE FLOOR ("Saying nothing close"; possibly none), ranked
  as above; a model guess lists every model, nearest first. Each candidate
  comes with its path (so `Materials > metal > gold` and `Materials > plastic >
  gold` are told apart), `matched` (which
  label, or `scope note`) and `match`: `lexical`, `label-vector` or
  `note-vector`. Tied candidates carry `match` too.
- **`"kind": "description"`** ranks by note vector (a term with no note stands
  in with its label and says so); fields by their descriptions.
- **`browse` takes `"describe": "<text>"`**: with `model` and `field` the
  nearest terms of that field's vocabulary with counts; with `model` its
  nearest fields; alone the nearest terms anywhere and the nearest fields of
  every model. It resolves nothing. Without vectors it answers by spelling
  and BM25 over notes (`lexical`, `note-bm25`).
- **`find`** lists records that carry a term near the words by meaning under
  `related_by_meaning`, apart from `candidates` and outside `status`.
- **Every reply that lists candidates, and `overview`, carry `semantic`**: the
  model and vector counts, the similarity `floor` in force (or that the model
  has none), any layer ignored and why, or `"absent: <reason>. Names are
  matched by spelling only."` Without a model or a usable file the
  server's answers are otherwise what they were (the fixture tests pass
  unchanged).

Cost on the AAT head:

| | without | with vectors |
|---|---:|---:|
| start (process start to the `initialize` reply) | 35–50 ms | 510–600 ms (model load 420–480, reading 21,239 vectors 55–65) |
| one text embedded | | 3.6 ms |
| matcher, score and rank one guess, whole vocabulary (16,151 label strings): median / 95th / max | 0.7 / 2.5 / 7.4 ms | 9.2 / 22 / 52 ms |
| note-vector ranking | | 1.2 ms |
| server time per call, the blind test's 35 calls: median / max | 7 / 241 ms | 18 / 279 ms |
| the 21 `query` calls carrying a guess, median | 7 ms | 23 ms |
| emit of the head (2,000 records, 21,239 strings) | 0.25 s | 66 s (65 s embedding, 3.1 ms a string) |

The machine was shared with another build while these ran; treat them as
upper bounds of the right order. The scan is brute force over int8 rows,
compiled at `opt-level = "s"`.

## Reproducing

```
M=…/model/bge-small-en-v1.5     # model.onnx, tokenizer.json, rm-embed.json
cargo build --release -p ros-madair-emit --features vectors
cp -r …/labels-aat/head aat-head
ros-madair-emit vectors aat-head --model $M --data …/labels-aat/input
bench/terms/vectors_eval.sh $M aat-head            # → bench/terms/results/vectors.md
python3 bench/terms/blind/replay.py <ros-madair-mcp> aat-head …/labels-aat/input/graphs with.jsonl --model $M
python3 bench/terms/blind/compare.py without.jsonl with.jsonl   # → results/blind-replay.md
```

`vector_eval` builds its index from the spike's vocabulary file (so the four
synthetic Gold rows are there and the tables line up with
`resolve_eval`), and takes each string's stored vector from the head's
`terms_vectors.parquet` by key: 16,150 label and 5,086 note vectors came from
the file; the 910 schema strings and 227 field descriptions, which that head
does not carry, were embedded directly and quantised the same way.

## Not verified

- **WASM.** The matcher builds for `wasm32`; nothing was run there, and there
  is no browser supplier (a page would embed the guess itself and pass the
  vector in). `ros-madair-wasm` does not expose the file.
- **Other languages.** Every label in every language gets a vector from an
  English model. Irish labels were not evaluated; the vectors of non-English
  strings from `bge-small-en` should not be trusted.
- **Other models**: three were run ("A larger model"); none became the
  default, and their floors are not compiled in (`Floor::for_model` knows
  bge-small only; another model needs `floor_label` / `floor_note` in its
  `rm-embed.json`, or runs unfloored and says so). e5-style models cannot be
  given their passage prefix.
- **The floor on other data.** It was read from one vocabulary (AAT materials
  and colours), one schema set, and no-answer guesses written by its author
  after the fault was known. Whether 0.74 / 0.64 is right for a vocabulary
  of place names or people is not known. Scope notes of another style
  (terse, or none) move the note scale.
- **A model chooses from the shorter lists** no better or worse than from the
  long ones: not measured. The blind test was replayed, not rerun.
- **Real Arches data**, and a vocabulary without scope notes. The gain is
  mostly the note channel: a head whose vocabulary has no notes gets the
  label channel only (paraphrases: top-10 17%).
- **Real blind guesses with vectors on.** The blind test was replayed, not
  rerun: the model's guesses were made against the lexical server. Whether a
  model chooses well from the new lists was not measured.
- **Field scope.** Measured against the whole vocabulary, as the spike did,
  not inside a field's declared ∪ observed scope (tested for correctness in
  `ros-madair-mcp/tests/semantic.rs`, with a toy supplier).
- **The model slot.** The schema queries rank models and fields in one index;
  the server resolves a model against model names only, where there are no
  descriptions.
- **HTTP layers** carry no vectors to the reader. **Offline slices** carry no
  vocabulary and so no vectors.
- **Scale.** 16,151 label strings. The scan is brute force and linear in
  them, and a guess needs several; nothing larger was run.
- **Quantised model on the client** (a float32-embedded head queried with an
  int8 export): allowed by the space rule, not measured.
- **Emit determinism across machines** (above).

## Looked wrong, not changed

- The lexical matcher resolves 15 of 60 blind paraphrases silently and wrongly
  (a label's word occurs in the paraphrase and the split reading clears
  `accept`). Vectors veto 12 of them; the cause is in the lexical accept
  rule for flat guesses.
- Raw cosine as hierarchy context: unrelated texts sit near 0.5, so a hint
  moves an unmatched list less than it should (`perspex` under `plastics`
  still lists perspiration second).
- (Fixed since: a lookalike of an unknown word was labelled `label-vector`.
  See "Saying nothing close".)
- A made-up or foreign word one edit from a label RESOLVES to it on spelling
  (`glaxomite` → glauconite): the lexical matcher cannot tell a misspelling
  from another word. Five of the 44 no-answer guesses.
- The lexical-only server (no model) still fills an unmatched list with the
  nearest trigram matches and the most used terms ("recall first"): `perspex`
  there still lists pepper and persimmon, labelled as nothing. The floor is
  applied only where the vector channel is on.
- `SkosConcept` in alizarin still drops alternative labels and scope notes, so
  a SKOS-sourced head has neither and the note channel has nothing to read.
