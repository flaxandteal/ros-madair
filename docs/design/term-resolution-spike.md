# Term resolution: hierarchy-constrained semantic matching (spike)

Status: measurement spike, not a feature. No engine crate was changed and nothing was added to
the head format. Scripts, queries and raw results are in `bench/terms/`; the full tables are
`bench/terms/results/concepts.md` and `bench/terms/results/schema.md`.

The question: an LLM querying a head must name concepts and schema elements it has never seen.
What should `resolve(text, context) -> ranked candidates` do so that the guess lands, and so
that `Materials > Metals > Gold` and `Materials > Plastic > By Colour > Gold` are told apart?

## Recommendation

1. **Store one vector per distinct label and compose with the hierarchy at query time.** Score
   = leaf evidence + λ · best decayed ancestor match, where leaf evidence is a blend of lexical
   match (exact, token, trigram, edit distance) and vector similarity. Do not blend ancestors
   into the concept vector at build time. On 144 homonym-with-context queries this got 91–92%
   top-1; a bonn-style blended vector got 3% with bonn's weighting and 61–65% with a
   leaf-heavy one; a sentence embedding of the whole path string (the better of two
   renderings) got 73–84% and paid for it on plain names (55–74% against 93%).
2. **Lexical evidence on the leaf must dominate when present.** Vectors alone put `gold alloy`
   and `precious metal` above `gold` for "gold metal" (right answer at rank 5 leaf-only, rank 3
   with hierarchy). The hybrid ranks it first.
3. **Keep description matching as a separate channel over scope notes, not blended in.** A
   label vector cannot answer "black glassy volcanic stone knapped into arrowheads": every
   method scored 0–12% top-1 on blind paraphrases against labels. Against scope-note vectors
   the sentence model reached 39% top-1 and 62% top-5. Mixing the two channels into one score
   damaged both, so the call should route (or let the caller say which it wants) and label
   each candidate with the channel that found it.
4. **Supplier: a small sentence model (`bge-small-en-v1.5`, 384 d), with the file format
   model-agnostic.** It beat static word vectors by 4 points of top-1 overall (0.81 against
   0.77; 21 queries won, 8 lost, sign test p = 0.02) and static vectors could not embed 6% of
   the labels at all. That is a modest margin on a self-written test set; see confidence below.
5. **Ship alt labels and ontology labels as leaf evidence.** Alt labels moved synonym queries
   from 6–22% to 83% for every supplier, including the lexical one. Ontology class and property
   labels moved CIDOC-anchored schema queries from 40% to 75% top-1 (90% top-5).
6. **Ambiguity is a structural tie, not a score margin.** Flag `ambiguous` when two or more
   candidates have the same leaf evidence and the context term does not separate them. That
   flagged all 26 bare homonyms with exactly their senses and falsely flagged no control query.
   Bonn's signal-to-noise idea, applied to continuous scores, did worse on every method.

How confident: the ordering of the hierarchy treatments is not in doubt, the effects are tens
of points and hold on the held-out half. The supplier choice is weaker evidence: 328 concept
and 128 schema queries, all written by the author of the methods with the labels in view, and
the method was refined after looking at failures across the whole set. The uncomfortable
finding for the premise is that **lexical matching plus hierarchy plus alt labels already gets
most of the way** (89% names, 85% homonyms-in-context); the sentence model adds about 4 and 7
points there and 9 points on descriptions. Hierarchy, alt labels and scope notes each matter
more than which vectors are used.

## What was tested

**Vocabulary.** Getty AAT, Materials hierarchy plus Colors hierarchy: 5,563 concepts, depth up
to 13, 96% with an English scope note, 81% with alt labels, and 164 labels shared by more than
one concept (gold, copper, slate, ash, vellum, tabby, …; AAT separates them only by a qualifier,
which was stripped from the label). Licence: Open Data Commons Attribution 1.0; extracted by
`bench/terms/extract_aat.py` from the public N-Triples dump. Nothing suitable was on disk: the
Aonach Mór collections are 17 small flat lists. The owner's exact example does not exist in the
AAT (gold is a metal and a colour, not a colour of plastic), so four rows were grafted on,
`plastic > by colour > {gold, silver, ivory}`, marked synthetic and reported separately.

**Schema.** 872 elements from 19 real model graphs: Arches HER `Heritage Item` (439 nodes) and
`Person` (197) from the alizarin test data, the 11 Aonach Mór models and the 8 Gréasán models.
A node's path is graph > ancestor nodes > node. Names repeat heavily: `Notes` 13 times, `Name`
12, `Association Type` 5, three graphs called `Person`.

**Queries** (`bench/terms/queries/*.psv`, kept for audit). 328 for concepts, 128 for schema,
each with its expected target, in four groups: *name* (the label, a synonym with no shared
token, a misspelling, or label plus a hint on a non-homonym); *context* (a homonym with a flat
hint "gold metal", a structured hint `gold` + `metal`, or a guessed path
`Materials/Metals/Gold`); *bare* (a bare homonym, where every sense is right and the call
should say so); *describe* (a paraphrase using none of the label's words). Schema adds *onto*:
queries anchored on a CIDOC-CRM or SOSA label ("E57 Material" in "heritage item construction
phase").

**Methods.** Suppliers: A static word vectors (fastText `wiki-news-300d-1M`, lookup and
average), B `BAAI/bge-small-en-v1.5`, C lexical only. Hierarchy treatments: (i) leaf label only;
(ii) one prebuilt vector per concept, either the path as a string (B, two renderings) or a
bonn-style weighted bag of leaf and ancestor words (A, three weightings, plus bonn's frequency
and significance adjustments); (iii) query-time composition from per-label vectors; (iv) the
same with lexical evidence on the leaf. C got the same composition with lexical context, and
BM25 over the scope notes, so that the control had its best shot. Numeric parameters were
picked on a hash-chosen half of the queries; numbers below are over all queries with the
held-out half in brackets where it differs by more than a point or two.

## Results: concepts

Top-1 / top-5 by group. Alt labels on, except where stated.

| method | name (84) | homonym + context (144) | bare homonym (26) | describe (74) |
|---|---:|---:|---:|---:|
| C lexical, leaf only | 0.70 / 0.89 | 0.17 / 0.65 | 1.00 | 0.00 / 0.09 |
| C lexical + hierarchy | 0.89 / 0.96 | 0.85 / 1.00 | 1.00 | 0.05 / 0.12 |
| A (ii) bonn bag, bonn weights, no alt | 0.06 / 0.17 | 0.03 / 0.16 | 0.04 | 0.05 / 0.09 |
| A (ii) leaf-heavy bag + lexical, no alt | 0.69 / 0.81 | 0.65 / 0.95 | 1.00 | 0.00 / 0.05 |
| A (iv) hybrid | 0.92 / 0.96 | 0.90 / 1.00 | 1.00 | 0.04 / 0.11 |
| B (i) leaf only | 0.77 / 0.81 | 0.18 / 0.86 | 1.00 | 0.11 / 0.26 |
| B (ii) path string, no alt | 0.55 / 0.63 | 0.84 / 0.94 | 1.00 | 0.09 / 0.24 |
| B (ii) path string + lexical, no alt | 0.74 / 0.80 | 0.73 / 0.99 | 1.00 | 0.01 / 0.01 |
| B (iii) composition | 0.79 / 0.83 | 0.85 / 0.97 | 1.00 | 0.12 / 0.26 |
| **B (iv) hybrid** | **0.93 / 0.96** | **0.91 / 0.99** | **1.00** | 0.11 / 0.15 |
| C routed: lexical + hierarchy, else BM25 on notes | 0.89 / 0.95 | 0.82 / 0.96 | 1.00 | 0.32 / 0.59 |
| A routed: hybrid, else note vectors | 0.92 / 0.96 | 0.88 / 0.97 | 1.00 | 0.34 / 0.53 |
| **B routed: hybrid, else note vectors** | **0.93 / 0.96** | **0.92 / 0.97** | **1.00** | **0.41 / 0.65** |

Held-out half for the last row: 0.93 / 0.92 / 1.00 / 0.39. Per-class top-1, top-5 and MRR for
all 36 method variants are in `results/concepts.md`. MRR over non-bare queries for the routed
methods: B 0.84, A 0.81.

What the rows say:

- **Hierarchy.** Without it, a homonym with a hint is a coin toss counted as a miss (0.17–0.18).
  Any positive hierarchy weight fixes most of it: with B (iv), context top-1 is 0.08 at λ = 0
  and 0.82–0.92 for every λ from 0.05 to 0.8 and every decay tried, because the leaf evidence ties and the ancestors
  only have to break the tie. Pushing λ to 0.8 or more starts to cost plain names (0.93 → 0.86):
  that is the ancestor swamping the leaf, and it is a query-time number here, not something
  baked into the file. Static vectors are more sensitive (names fall from 0.92 to 0.84 by
  λ = 0.3).
- **Blending at build time loses.** With bonn's weighting (ancestors 2, leaf 1) on a 13-deep
  tree the concept vector is its ancestry: the query `stainless steel` returns
  `austenitic stainless steel`, `gold metal` returns `fourteen-carat gold`. Bonn's taxonomy is
  three levels deep, where this weighting is reasonable; it does not transfer. A leaf-heavy bag
  recovers to 0.61–0.65 on homonyms, still 25 points behind composition, and it cannot return
  an exact tie for a bare homonym because every sense has a different vector.
- **Lexical evidence.** Semantic-only composition (iii) is 6–14 points behind the hybrid on
  names and homonyms and collapses on misspellings (0.41 against 0.91). Its failures are the
  predicted ones: the neighbour (`gold alloy`, `precious metal`) outranks the label itself.
- **Synonyms come from alt labels, not from the model.** For a synonym with no shared token
  (quicksilver, hessian, perspex) the sentence model alone got 1 of 18, static vectors 4 of 18;
  with alt labels every hybrid, the lexical one included, got 15 of 18. Alt labels also create new homonyms (`gold` is
  an alt label of `teocuitlatl`, `lime` of `linden`, `wood` of `woad`); a preferred-label match
  is therefore scored slightly above an alt-label match (×0.95), which keeps the right sense
  first while still listing the other.
- **Descriptions.** Against labels alone, nothing works. Against scope notes, called directly:
  B 0.39 / 0.62, A 0.32 / 0.54, BM25 0.31 / 0.57. So the sentence model's advantage over plain
  BM25 on notes is 8 points of top-1, and a good share of the misses are near: the parent
  (`sun-dried brick` for adobe, `fish glue` for isinglass) or a sibling. The router sends a
  query to the note channel when it has three or more content words and the best name candidate
  has weak lexical grounding; it sent 97% of paraphrases and 0% of names and misspellings
  there, but also 19% of flat homonym phrases ("ash left after burning"), which is why routed
  rows lose a point or two on context top-5. A caller-supplied `kind` avoids that.

Failure kinds for B routed (61 top-1 misses of 302 non-bare queries): 41 unrelated or distant,
11 ancestor or descendant of the target, 8 sibling, 1 tie, 0 wrong sense of a homonym.
Leaf-only B had 32 wrong-sense failures and 33 unresolved ties.

### The Gold cases

Rank of the right concept (1 = first). The plastic sense is the synthetic graft.

| query | C lex leaf | C lex + hier. | A bonn bag | A leaf-heavy bag + lex | A (iv) | B (i) leaf | B (ii) path | B (iii) | B (iv) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `gold metal` → metal | 7 | 1 | 12 | 1 | 1 | 5 | 6 | 3 | 1 |
| `gold the precious metal` → metal | 10 | 2 | 10 | 2 | 2 | 5 | 4 | 2 | 2 |
| `gold colour` → colour | 1 | 1 | 23 | 2 | 1 | 1 | 1 | 1 | 1 |
| `gold coloured plastic` → plastic | 10 | 1 | 94 | 1 | 1 | 10 | 1 | 5 | 1 |
| `gold plastic` → plastic | 8 | 1 | >99 | 1 | 1 | 5 | 1 | 2 | 1 |
| `gold` + `metal` → metal | 7 | 1 | 12 | 1 | 1 | 5 | 6 | 1 | 1 |
| `gold` + `precious metal` → metal | 7 | 1 | 10 | 2 | 1 | 4 | 5 | 1 | 1 |
| `gold` + `colour` → colour | 1 | 2 | 23 | 2 | 2 | 1 | 1 | 1 | 1 |
| `gold` + `plastic` → plastic | 8 | 1 | >99 | 1 | 1 | 5 | 1 | 1 | 1 |
| `gold` + `colour of plastic` → plastic | 18 | 1 | 23 | 1 | 1 | 7 | 1 | 1 | 1 |
| `Materials/Metals/Gold` → metal | 24 | 1 | 6 | 3 | 1 | 5 | 14 | 1 | 1 |
| `Materials/Plastic/By Colour/Gold` → plastic | 78 | 1 | 2 | 7 | 1 | 45 | 1 | 1 | 1 |
| `Materials/Plastics/Colours/Gold` → plastic | 11 | 1 | 4 | 4 | 1 | 20 | 1 | 1 | 1 |
| `Colours/Yellow/Gold` → colour | 15 | 1 | 19 | 2 | 1 | 9 | 1 | 1 | 1 |
| `Colours/Gold` → colour | 5 | 2 | 1 | 2 | 2 | 1 | 1 | 1 | 1 |
| bare `gold` → all three, tied | all 3 | all 3 | miss | all 3 | all 3 | all 3 | 1 of 3 | all 3 | all 3 |

B (iv) is right on 14 of 15; the miss is "gold the precious metal", where `precious metal`
(a real concept) explains two of the three words. For bare `gold` it returns the three senses
with identical scores, which is the ambiguity signal. `gold` + `colour` is itself ambiguous
once the plastic graft exists (`by colour` matches "colour"); A (iv) and the lexical control
put the plastic sense first there; B (iv) keeps the colour first by a small margin.

On the 129 real homonym queries (no synthetic rows): B (iv) 0.91, A (iv) 0.91, lexical +
hierarchy 0.85, B path string 0.86, B (iii) 0.86, leaf-only 0.17–0.18, bonn bag 0.03. Most of
the B (iv) misses are a more specific real concept winning (`roofing slate` for "slate roof
covering", `wood charcoal` for "charcoal burnt wood", `emerald green` the pigment for "emerald
green colour"), which a querier shown the paths can sort out.

So: **was hierarchy a sufficiently strong constraint?** Under query-time composition, yes, and
adjustably so. Under build-time blending, either too strong (bonn weights: the leaf is lost) or
too weak (leaf-heavy: 65%), with no way to change it without re-emitting. Under path-string
embedding, strong enough for context (84%) at the cost of names and of clean ties.

### Ambiguity rule

Three rules, thresholds picked on the dev half: `margin` (everything within δ of the top),
`leaftie` (within δ and with the same leaf evidence as the top), `snr` (bonn-like, candidates
whose (score − mean)/sd is within a ratio of the top's).

| method | best rule | bare: flagged with exactly the senses | homonym + context: right and not flagged | controls falsely flagged |
|---|---|---:|---:|---:|
| B (iv) hybrid | exact tie (δ = 0) | 26 / 26 | 0.91 | 0.00 |
| A (iv) hybrid | exact tie | 26 / 26 | 0.90 | 0.01 |
| C lexical + hierarchy | exact tie | 26 / 26 | 0.85 | 0.07 |
| B (iii) composition | snr 0.98 | 0.54 | 0.80 | 0.06 |
| B (iii) composition | leaftie 0.03 | 0.92 | 0.47 | 0.14 |
| B (ii) path + lexical | snr 0.95 | 0.96 | 0.53 | 0.17 |
| A (ii) leaf-heavy bag + lexical | any | ≤ 0.08 | 0.65 | 0.00–0.02 |

The hybrid needs no threshold because of how it reads the query: a label that accounts for the
whole query gets full context credit, so identical labels with no hint tie exactly. A small
margin on the context term is still worth having for weak hints: with `leaftie` at δ = 0.01,
B (iv) keeps 26 / 26 and 0.91 and flags 2% of controls. A score-margin or signal-to-noise rule
on continuous scores cannot separate "two senses" from "two near neighbours". For schema, B (iv)
flagged 10 of 10 bare names with exactly the set; 9–16% of other queries were flagged, most of
them correctly (the same node under `Heritage Item` and `Person`).

## Results: schema

Small numbers; read as direction only. Top-1 / top-5.

| method | name, misspelt (7) | name + model or branch hint (37) | bare name (10) | describe (54) | ontology-anchored (20) |
|---|---:|---:|---:|---:|---:|
| C lexical + hierarchy | 1.00 | 0.81 / 0.97 | 1.00 | 0.02 / 0.06 | 0.35 / 0.60 |
| C the same + ontology labels | 1.00 | 0.81 / 0.97 | 1.00 | 0.07 / 0.11 | 0.75 / 0.90 |
| A (iv) hybrid + ontology labels | 0.86 | 0.95 / 0.97 | 1.00 | 0.13 / 0.17 | 0.75 / 0.90 |
| B (iv) hybrid, no ontology labels | 0.86 | 0.84 / 0.95 | 1.00 | 0.24 / 0.37 | 0.40 / 0.65 |
| B (iv) hybrid + ontology labels | 1.00 | 0.86 / 0.97 | 1.00 | 0.11 / 0.19 | 0.75 / 0.90 |
| B routed + ontology labels | 1.00 | 0.84 / 0.97 | 1.00 | 0.28 / 0.41 | 0.75 / 0.90 |
| B (ii) path string | 0.57 | 0.97 / 0.97 | 0.90 | 0.33 / 0.56 | 0.45 / 0.80 |
| B (ii) path string + ontology labels | 0.29 | 0.81 / 0.97 | 0.90 | 0.33 / 0.59 | 0.85 / 0.95 |
| B description channel alone | 0.14 | 0.57 / 0.76 | 0.70 | 0.39 / 0.65 | 0.30 / 0.65 |

- The graph name works as hierarchy: `name` + `sensor` finds `Sensor > Name` among twelve.
- **Ontology labels are a good anchor.** Stored as extra leaf evidence, class and property
  labels took "E57 Material" in "heritage item construction phase" style queries from 25–40% to
  75% top-1 for every supplier including the lexical one; the LLM already knows CIDOC-CRM, so
  this is the cheapest reliable handle on a schema it has not seen. It costs a little
  elsewhere (`E55 Type` is on hundreds of nodes), so it should be a match kind the caller can
  see, not a silent boost.
- Short paths suit path-string embedding better than the 13-deep vocabulary did (0.97 on
  hinted names), but it still breaks exact names and bare ties.
- Blind descriptions of fields are poor everywhere (best 39% top-1, 65% top-5), and only the
  Aonach and Gréasán nodes have descriptions to match against. A model author's one-line node
  description is the schema equivalent of a scope note and is worth emitting.
- No supplier difference is detectable here (B against A: 9 won, 6 lost, p = 0.6).

## Cost

Measured on this machine (20 cores, CPU only), `results/cost.json` and `results/int8.json`.

**Vector files**, zstd Parquet, one vector per distinct string. The AAT subset has 0.97
distinct labels, 1.93 distinct alt labels and 0.96 scope notes per concept.

| per 1,000 concepts | B 384 d float32 | B int8 | A 300 d float32 | A int8 |
|---|---:|---:|---:|---:|
| labels | 1.49 MB | 0.27 MB | 1.12 MB | 0.21 MB |
| alt labels | 2.87 MB | 0.56 MB | 2.08 MB | 0.42 MB |
| scope notes | 1.42 MB | 0.26 MB | 1.14 MB | 0.21 MB |
| all three | 5.78 MB | 1.09 MB | 4.34 MB | 0.84 MB |

int8 lost nothing measurable end to end: the four group scores were identical for both
suppliers (22 of 328 queries changed some rank; maximum cosine error 0.015), and identical
labels still tie exactly. The ancestor closure for 5,567 concepts is 38,013 rows, 96 KB.

**Latency.** Brute-force cosine over the 16,151 label and alt-label vectors: 0.17 ms in numpy
(6 ms at 100,000 vectors). The whole hybrid scoring in unoptimised Python, excluding query
embedding: median 10 ms, 95th percentile 43 ms. Embedding one query: 12 ms for bge-small on CPU
under PyTorch, 0.04 ms for the word-table lookup. In DuckDB 2.0.1 the composition was written
as one SQL statement over three Parquet files (`array_cosine_similarity` on the vectors cast to
`FLOAT[384]`, joined to the label table and to the ancestor closure with
`max(pow(γ, depth − 1) · sim)`): 43 ms from float32, 39 ms from int8 cast on read, 4 threads,
reading the files each time, and the same top five as numpy. Building: bge-small embedded the
16,151 strings in about 22 s and the 5,326 scope notes in about 54 s (observed once).

**What the client holds.**

| supplier | client needs | measured |
|---|---|---|
| C lexical | nothing | |
| A static | the word table | 1.2 GB as float32 for the full 1M words (682 MB download); pruned to the 200,000 most frequent words as int8 Parquet 38 MB; 100,000 words 19 MB |
| B sentence model | the model | 133 MB (`pytorch_model.bin`, float32). A quantised ONNX export would be roughly a quarter of that: assumed, not measured. |

**Out-of-vocabulary, static vectors.** With all 1M words: 13.6% of the distinct label tokens
(504 of 3,693) and 20% of alt-label tokens have no vector, 336 of 5,393 labels (6.2%) cannot be
embedded at all (teocuitlatl, tachylite, trade names), and 4.5% of query tokens (21 of 469)
miss. With the 200,000-word table: 32% of label tokens, 769 labels (14%), 7% of query tokens.
The test queries name well-known materials, so the static results above are flattering: a
query for a long-tail label falls back to lexical matching only.

## What the call should return

For each candidate, enough for an LLM to choose or to ask again:

- `id`, `kind` (concept, graph, node), preferred `label`, and the full `path` as a list; for a
  node, its graph, datatype and ontology class and property.
- `match`: which evidence found it: `exact`, `alt_label` (and the alt label that matched),
  `fuzzy`, `semantic`, `definition` (scope-note channel), `ontology` (class or property label).
- `score` with its breakdown: `leaf` (and its lexical and vector parts), `context` (and which
  ancestor matched, at what depth), the weight used. The breakdown is what lets a caller see
  that two candidates differ only by 0.02 of context.
- `ambiguous: true` on the result when the top candidates tie on leaf evidence and the context
  does not separate them, with all of them returned and a hint of what would split them (the
  first ancestor at which their paths diverge: `metal` / `colors` / `plastic`).
- `usage`: how many records use the concept (or hold a value in the node). Not measured in
  this spike, but it is the tie-breaker a path cannot give, and it tells the caller when the
  right-looking sense is empty in this head.
- `narrower`: count of children, so a caller that landed on the parent (`fish glue`) can ask
  for them. About a third of the routed method's misses (19 of 61) were the parent, a child
  or a sibling of the target.

Inputs: `text`; optional `context` (a word, a phrase or a guessed path; a slash path in `text`
is read the same way); optional `kind` (`name` or `description`) to bypass the router;
optional `scope` (a collection, a graph, or a node whose collection is meant), which is a hard
filter and stronger than any weight; `limit`.

## What a head would store

Not built. A small opt-in file beside the existing ones, nothing existing changed:

- `terms_vectors.parquet`: `string_id`, `text`, `vec` (int8, fixed length), one row per
  distinct label, alt label and ontology label; a second row group or file for definition
  texts (scope notes, node descriptions).
- `terms_items.parquet`: `item` (concept, graph or node id), `kind`, `label string_id`,
  `match_kind` rows for alt and ontology labels, `parent`, `usage`.
- The ancestor closure (`item`, `depth`, `ancestor`) can be stored or derived on load.
- Metadata: supplier model id, dimension, normalisation, quantisation scale, and the query
  instruction if the model uses one (bge needs its retrieval prefix for the definition channel
  only). A reader that does not hold that model uses the lexical path and says so in `match`.

For this vocabulary that is about 6 MB with alt labels and notes, 1.5 MB with labels only. The
lexical channel needs no file. The emitter needs the model at build time; the reader needs it
at query time, or receives the query vector from the caller.

## Not tested

- **Real blind LLM guesses.** Every query was written by the spike's author with the labels in
  view. Paraphrases were written from general knowledge rather than from the scope notes and
  avoid the label's words, which mitigates but does not remove the leak, and it biases against
  lexical methods on that class by construction. A model's real guesses are probably closer to
  the name and synonym classes than to the definitional paraphrases. The method (coverage
  blend, alt-label discount, router rule, lexical containment in context) was also adjusted
  after reading failures on the whole set; only the numeric parameters were held out.
- **Other languages, Irish in particular.** Everything is English. bge-small-en and the
  fastText English table are monolingual; initial mutation and inflection would hurt the
  lexical leaf match (`gloine` / `ghloine` / `ngloine`) and the token rules here assume
  English plurals. A multilingual model or per-language word table was not tried.
- **Larger and different vocabularies.** One vocabulary of 5,567 concepts from one publisher,
  with unusually good scope notes. Flat collections (no hierarchy to use) and vocabularies of
  50,000 and up were not tried; scan cost was only extrapolated to 100,000 vectors.
- **Other models.** One sentence model, one word table. A larger model might lift the
  description channel; not measured.
- **Usage counts and scope filters** as ranking evidence; the ONNX model size; latency inside
  the engine or in WASM; behaviour when a collection is reused by several nodes.
- Target selection favours well-known materials, which flatters static vectors (see OOV).

## Reproducing

```
D=…/rm-bench-data/spike-terms           # venv, downloads, caches (not in the repo)
python -I bench/terms/extract_aat.py $D/dl-aat/explicit.zip $D/out/aat_all.jsonl
python -I bench/terms/extract_schema.py bench/terms/data/schema.jsonl arches-her=… aonach=… greasan=…
$D/venv/bin/python -I bench/terms/prep_fasttext.py $D/dl-fasttext/wiki-news-300d-1M.vec.zip $D/out/ft1m
cd bench/terms && $D/venv/bin/python run.py concepts && $D/venv/bin/python run.py schema
$D/venv/bin/python report.py && $D/venv/bin/python cost.py && $D/venv/bin/python int8_check.py
```

Data and models: Getty AAT (ODC-By 1.0, © J. Paul Getty Trust); fastText `wiki-news-300d-1M`
(CC BY-SA 3.0); `BAAI/bge-small-en-v1.5` (MIT). Prior art read: `bonn-py` (category vectors as
weighted bags over title, ancestors and distinctive record words; frequency scaling, vector-norm
significance, signal-to-noise cut). Bonn's record-derived "distinctive words" were not
reproduced: no records are filed under the AAT here.
