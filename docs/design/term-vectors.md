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
"cls"|"mean", "query_prefix_note": …}`). Nothing is downloaded at run time.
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

## In the MCP server

`ros-madair-mcp --vectors-model <dir>` (`RM_MCP_VECTORS_MODEL`), in a build
with `--features vectors`. Asking for a model in a build without the feature
is an error at start, not a silent lexical server.

- **Concept, field and model guesses** that come back `unmatched` list up to
  20 candidates ranked as above, each with its path (so `Materials > metal >
  gold` and `Materials > plastic > gold` are told apart), `matched` (which
  label, or `scope note`) and `match`: `lexical`, `label-vector` or
  `note-vector`. Tied candidates carry `match` too.
- **`"kind": "description"`** ranks by note vector (a term with no note stands
  in with its label and says so); fields by their descriptions.
- **`browse` takes `"describe": "<text>"`**: with `model` and `field` the
  nearest terms of that field's vocabulary with counts; with `model` its
  nearest fields; alone the nearest terms anywhere and the nearest fields of
  every model. It resolves nothing. Without vectors it answers by spelling
  and BM25 over notes (`lexical`, `note-bm25`).
- **Every reply that lists candidates, and `overview`, carry `semantic`**: the
  model and vector counts, any layer ignored and why, or `"absent: <reason>.
  Names are matched by spelling only."` Without a model or a usable file the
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
- **Other models.** One model. The format takes any; mean pooling is
  implemented and was not exercised with a real model. A larger model might
  lift the description channel.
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
- A lookalike of an unknown word is labelled `label-vector`: the model's
  vector for `perspex` is its word pieces, which is spelling by another route.
- `SkosConcept` in alizarin still drops alternative labels and scope notes, so
  a SKOS-sourced head has neither and the note channel has nothing to read.
