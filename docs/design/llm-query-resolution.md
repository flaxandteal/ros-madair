# Resolving LLM queries: flow, tools and what must be built

*2026-11-30. Steps 1 to 3 of "What must be built" are built: the resolver
(`crates/ros-madair-resolve`, `crates/ros-madair-mcp`), the MCP server
(`ros-madair-mcp`) and the vocabulary side file (`concept_labels.parquet`).
The sections up to "What Clódóir found" are the proposal as written, with
corrections marked "As built"; "Steps 1 and 2 as built" and "Step 3 as built"
say what exists. It supersedes Clódóir (`magic/Clódóir`). Evidence for the
matching method is in `term-resolution-spike.md`; that test set was written with
the labels in view, so its numbers are direction, not proof. Nothing here has
been run against a real model.*

## The problem

A model given a short, generic system prompt does not know a head's models,
fields or vocabularies. It has to name them anyway. A vocabulary can hold
thousands of entries, so listing them per call is too costly, and a guessed name
may match several entries ("gold" the metal, "gold" the colour) or none.

The aim is one round trip in the common case, and a specific question back when
the server cannot decide. The server never breaks a tie silently.

## The flow

1. **Orient, once.** `overview` returns the models (name, classes, count), the
   relationships between them and the vocabularies with sizes. It is answered from
   `summary.parquet` and the catalogue, so it reads no record data.
2. **Draft with guesses.** The model writes a query. Any model, field or concept
   in it may be a guess instead of an id.
3. **Resolve, server side, in dependency order.**
   1. Models, by class, name or slug.
   2. Fields, within the resolved model(s), by ontology property and class, name,
      alias and the path of nodes above them.
   3. Concepts, within the vocabulary scope of the field they are applied to
      (below), using any hierarchy hint.
   4. Structure: the operator fits the field's type; a hop between models can
      exist (`can_reach`); a tier-excluded field is refused as it is today.
4. **Run or ask.** If every slot resolved to one candidate, run. If any slot is
   tied or unmatched, do not run: return those slots only, each with candidates.
5. **Echo.** A successful answer carries the query rewritten with real ids and
   labels (`resolved_as`), so the model can check it and reuse the ids.
6. **Explain an empty result.** Return how many records each condition matches
   on its own, and for a concept with no records the nearest broader concept
   that has some.

### System prompt

```
You can query a knowledge base through the tools below. You do not know its
schema or vocabularies in advance.

1. Call `overview` once to see the kinds of record, how they relate, and counts.
2. Write your query with your best guess at names. Use standard ontology terms
   (e.g. CIDOC-CRM classes and properties) where you know them. For a
   vocabulary term, give the word and, if you can, what it falls under
   ("gold", under "metals").
3. Call `query`. If it answers, check the "resolved_as" section says what you
   meant. If it returns choices, pick by path and count, and call again with
   the ids.
4. If a result is empty, read the per-condition counts before rephrasing.
Never invent ids. Report which layers the answer came from if asked.
```

### Tools

| Tool | Purpose |
|---|---|
| `overview` | Models, relationships, vocabularies, counts |
| `query` | Accepts guesses; runs or returns choices. Filters, hops, text search, facets, count-only |
| `browse` | One level at a time: children of a concept, or fields of a model, with counts |
| `get` | One record, or only the named fields of it |

There is no separate resolve tool. Resolution inside `query` makes the common
case one call and cannot be skipped. `browse` is the fallback for a vocabulary
the model wants to walk.

## Guesses in a query

A reference is either exact (what the IR takes today) or a guess. Sketch of the
wire form, to be settled when built:

```json
{ "model": {"guess": "monument"},
  "where": {"concept": {
      "path":  {"guess": "construction material", "property": "P45_consists_of"},
      "op": "descendant_or_self",
      "value": {"guess": "gold", "under": "metals"} }} }
```

- `guess` is free text. `under` is an optional hierarchy hint, itself free text;
  a path form (`"metals > gold"`) means the same.
- A `property` or `class` given beside a guess is a constraint, not a hint: only
  fields carrying it are candidates. **As built this is true of `class` only.**
  A `property` is strong evidence, not a filter, because most models leave it
  unrecorded on most fields; see "Steps 1 and 2 as built".
- A guess that names a description rather than a name ("the precious yellow
  metal") is flagged by the caller (`"kind": "description"`). The spike's
  automatic router sent 19% of ordinary phrases the wrong way.
- Guesses live in the MCP layer's request type and resolve to the existing typed
  IR (`FieldRef`, `ModelRef`, concept ids). The compiler does not change.

## Matching

From the spike, for concepts and for schema elements alike:

```
score(candidate) = leaf + λ · context
leaf    = α · lexical(guess, labels) + (1 − α) · vector(guess, labels)   # α = 1 with no vector file
context = best over ancestors of  decay(distance) · match(hint, ancestor label)
```

- **Labels** are the preferred label, alternative labels and, for schema, the
  alias and the ontology class and property labels. Alternative labels supplied
  nearly all synonym matches (15 of 18); ontology labels took CIDOC-phrased
  schema queries from 25–40% to 75% top-1.
- **Hierarchy is applied at query time**, never blended into a stored vector.
  Any λ from 0.05 to 0.8 gave 0.82–0.92 on homonyms with context; blended
  vectors gave 0.03–0.65 and cannot produce an exact tie. Start at λ = 0.3.
- **Decay**: geometric per level in the spike. Weighting an ancestor by how much
  it narrows (log of total concepts over concepts beneath it) is the better
  guess for vocabularies of uneven depth; not yet tested.
- **Descriptions** are matched against scope notes as a separate channel
  (BM25, or vectors if present), never mixed into the name score.
- **Vectors are optional.** Lexical + hierarchy + alternative labels reached
  0.89 on names and 0.85 on homonyms with no model; a sentence model added
  about 4 and 7 points. Ship without, add an opt-in model-agnostic vector file
  if real blind guesses show the need.

### Ambiguity

A slot is ambiguous when two or more candidates tie exactly on the leaf and no
hint separates them. This rule flagged 26 of 26 bare homonyms with exactly their
senses and none of the controls. A score-margin or signal-to-noise cut gave
6–17% false flags.

An ambiguous or unmatched slot comes back as:

```json
{ "slot": "where.concept.value", "guess": "gold", "status": "ambiguous",
  "candidates": [
    {"id": "…", "label": "gold", "path": "Materials > Metals > gold",
     "matched": "preferred label", "records": 412, "in_scope": "declared"},
    {"id": "…", "label": "gold", "path": "Materials > Plastic > by colour > gold",
     "matched": "preferred label", "records": 3, "in_scope": "observed"} ] }
```

`records` is the roll-up count for the field in question, from the facet code.

## Scoping a concept to its field: what the check found

The flow assumed each concept field records which vocabulary it draws from.
That is only partly true.

- **The model can say.** A node's `config.rdmCollection` (or `controlledList`)
  names its collection; alizarin exposes it (`label_resolution::node_collection_id`).
- **Most real models here do not.** Across 19 model graphs on disk (the RM
  examples, the Chennai kit, Gréasán data, Clódóir's data), 56 fields are concept
  or reference fields and 13 of them name a collection. All 12 reference fields
  do; 1 of 44 concept and concept-list fields does.
- **The head forgets it anyway.** `concept_catalog.parquet` has
  `concept_id, dfs_enter, dfs_leave, label, value_ids`: no collection column, and
  no row for the collection itself. Each collection occupies a contiguous
  interval range, but nothing records which.
- **The compiler does not check membership.** A `Concept` filter with a concept
  from the wrong vocabulary compiles and returns nothing.

So scope is defined as the union of two sets, and each candidate says which it
came from:

1. **Declared**: the field's collection, when the model names one and the head
   carries it.
2. **Observed**: the concepts that occur under that field in `concept_index`,
   plus their ancestors. This needs no declaration and no format change, and is
   what Clódóir concluded too ("faceting a specific field is the sharper answer").

Observed alone cannot resolve a valid term that no record uses yet; declared
alone is absent for most fields. A candidate outside both is not offered.

Two side findings (both since verified; see "Step 3 as built"):

- A concept that belongs to two collections gets a catalogue row in each (the
  de-duplication is per collection). The layered `concepts` view kept one row
  per `concept_id`, so one interval was dropped. (Fixed since: see "A concept in
  two collections, fixed" below.)
- The catalogue's single label is English, or the lowest language key. Alizarin's
  SKOS XML reader keeps preferred labels only; its JSON collection form has
  `altLabels` and `scopeNote`. Carrying all labels therefore needs the JSON
  form, or a change in alizarin's XML reader.

## What Clódóir found

Clódóir is a Python MCP server (10 tools) over the earlier SQLite head.

**Keep:**

- **Labels straight into filters.** The model passes "Church", not a UUID. This
  is the behaviour the guess slots generalise.
- **`count` is the true total; results are a page; a zero limit is count-only.**
- **Facet as "what can I filter this field by"**, ancestors included, with counts.
- **An honest refusal beats a misleading empty result.** It returned
  `unsupported` for a filter on a non-indexed field.
- **Reverse lookup** ("what references X") as a first-class question.
- **Return only the fields asked for**, hydrating only their nodegroups, in batches.
- **A write tool** (`remember`) that stores a typed observation in an overlay.
  Out of scope here; it becomes the editable personal layer.

**Fix:**

- **Label resolution was global and first-match.** `_resolve_concept` took the
  first vocabulary row with that label: no field scope, no hierarchy, no
  ambiguity. Its `lookup_concept` and `list_concepts` accept a collection id and
  ignore it, because that head, like this one, did not group concepts by collection.
- **Fields were keyed by bare alias**, the last path segment, in one map across
  models. Two models sharing an alias collide.
- **Discovery cost a full schema dump** (`describe_model`) before any query.
- **Ten single-purpose tools**: separate calls for one filter, several filters,
  date ranges and facets. One `query` covers them.
- **Two native Python bindings that must be built from matching trees.** The
  successor should be one Rust binary over `DuckReader`.

**Lost since:** that head had precomputed roll-up counts per field, so an
unfiltered facet was a lookup. The Parquet head computes them (142 ms for a
whole-model facet at 10M edges). `facets.md` describes the file that would
restore this; it is a format change.

## What must be built

In order; each step is usable without the next.

1. **Resolver over what a head has today**: lexical + hierarchy matching on
   catalogue labels and model graphs; observed scope; ambiguity rule;
   `resolved_as`; per-condition counts. No format change. **Built**; see
   "Steps 1 and 2 as built".
2. **The MCP server**: a Rust binary (`ros-madair-mcp`) with the four tools,
   opening layers through the trust policy and reporting `layer_trust()` and
   unindexed layers with every answer. **Built.**
3. **Vocabulary detail in the head**: collection id per catalogue row, all
   labels in every language, scope notes. Built as the additive side file
   `concept_labels.parquet`; see "Step 3 as built" below. It is what makes
   declared scope and synonyms work.
4. **Membership check in the compiler**: refuse a concept that is in neither
   scope of its field, naming both.
5. **Optional vector file**, if step 1 measured on real guesses falls short.

## Steps 1 and 2 as built

Three pieces, each usable without the next:

| crate | what | depends on |
|---|---|---|
| `ros-madair-resolve` | the matcher: labelled items with parent links in, scored candidates and a status out. No I/O; builds for `wasm32-unknown-unknown` | `ros-madair-handlers` (the tokeniser) |
| `ros-madair-duck::vocab` | what a resolver needs from a reader: `vocabulary()` (labels + DFS intervals as rows), `excluded_nodegroups()`, `resolve_page()`, `count_records_linked_expanding()` | nothing new |
| `ros-madair-mcp` | request types with guess slots, resolution in dependency order, the four tools, the stdio loop; a library and the `ros-madair-mcp` binary | the two above, `serde`, `serde_json` |

No format version change, no change to an emitted file, no change to the
compiler. Run it: `crates/ros-madair-mcp/README.md`.

### The matcher

A port of the spike's "C lexical + hierarchy" (`bench/terms/run.py`,
`m_compose` with `mode="lex"`), with these rules kept as measured:

- **Normalisation**: the text index's tokeniser
  (`ros_madair_handlers::text::tokenize`: NFKD, Latin diacritics and case
  folded), after a split at camelCase boundaries; a trailing `s` dropped from a
  token of more than three characters not ending `ss`; the spike's English stop
  list, used only to tell content words in a flat guess.
- **Lexical score** of a guess against one label: 1.0 on equality after
  normalising and stemming, else `0.9 · max(token F1, trigram Dice, 1 − OSA
  distance / length)`, the edit distance computed only where Dice ≥ 0.3 and
  the lengths are within 3.
- **Leaf** = best over the candidate's labels of weight × score; a preferred
  label weighs 1.0, every other kind (alternative, hidden, alias, ontology
  label) 0.95.
- **Hidden labels are for matching, not display.** A hidden label (a known
  misspelling or legacy name) is matched and weighted as an alternative label
  is, and `matched` reports it as `hidden label "<text>"`. It is never a
  term's display label: `Index::label` is the first preferred label, else the
  first label that is not hidden, else the id, and every `label`, path, facet
  bucket and `browse` listing goes through it (or through the catalogue's
  `label`, which holds preferred labels only). A term whose only label is
  hidden is shown by its id. A hidden label has a `label`-channel vector like
  any other label string, so it is matched by meaning too.
- **Context** = best over ALL ancestors (every parent chain) of decay × match
  of the hint against the ancestor's preferred label, where match is the
  lexical score or 0.9 × the share of the hint's content words the label
  contains. Several hint segments (`a > b`) are averaged.
- **A flat guess** ("gold metal") is read whole and, per label sharing a word
  with it, split into name and residual hint, blended by `coverage^β`. A label
  that accounts for the whole guess gets full context credit, which is why
  identical labels with no hint tie exactly.
- **Ambiguity**: candidates within 1e-6 of the top total whose leaf is the
  top's (within 0.02) are a tie; two or more are returned as `ambiguous`.

Differences from the spike:

- Several parents per item.
- A second decay, **narrowing**: an ancestor weighs `ln(N / items beneath it) /
  ln(N)`, whatever its distance.
- **Alternatives**: `guess` and `under` each take a list (the caller's own
  other names for the one thing). Every (name, hint) pair is scored and a
  candidate keeps its best: a maximum, never a sum. The tie rule applies to the
  combined result. The product owner asked for this so that resolution does not
  depend on a maintained synonym list.
- **`accept`**: the top candidate needs at least this much leaf evidence or the
  slot is `unmatched`. The spike had no such threshold (its router was a
  different thing).
- **`context_floor`** (off by default): see "Known weaknesses".
- A path is written `a > b` on the wire. The spike's `/` is not treated as a
  path separator; the evaluation converts it.

Defaults (`ros_madair_resolve::Params`): **λ = 0.3, decay = geometric γ = 1.0,
β = 1.0, accept = 0.6, context floor 0**.

### Measured against the spike

`cargo run --release -p ros-madair-resolve --example resolve_eval` loads the
spike's vocabulary (5,563 AAT concepts plus the four-row Gold graft), schema
(872 elements) and queries (328 and 128), uses its dev/test split (MD5 of the
query) and its pessimistic ranks.

**The port reproduces the spike.** With the spike's own tuned parameters every
figure of its two "C lex-path" rows comes out identical (top-1 / top-5):

| | name (84) | homonym + context (144) | bare (26) | describe (74) |
|---|---:|---:|---:|---:|
| spike, no alt labels (λ 0.1, γ 0.8, β 0.5) | 0.71 / 0.80 | 0.84 / 1.00 | 1.00 / 1.00 | 0.00 / 0.00 |
| this code, same parameters | 0.71 / 0.80 | 0.84 / 1.00 | 1.00 / 1.00 | 0.00 / 0.00 |
| spike, alt labels (λ 0.8, γ 1.0, β 1.0) | 0.89 / 0.96 | 0.85 / 1.00 | 1.00 / 1.00 | 0.05 / 0.12 |
| this code, same parameters | 0.89 / 0.96 | 0.85 / 1.00 | 1.00 / 1.00 | 0.05 / 0.12 |

So are the test-half rows, the schema rows (with and without ontology labels),
the Gold cases column (1 2 1 1 1, 1 1 2 1 1, 1 1 1 1 2, all three tied) and the
ambiguity figures (26 / 26 exactly, 0.85, 0.06 controls, 0.05 paraphrases; the
spike's table prints the controls figure as 0.07).

**With the shipped defaults** (one λ for every case, not the spike's
per-switch tuning):

| | name | homonym + context | bare | describe |
|---|---:|---:|---:|---:|
| no alt labels, all queries | 0.74 / 0.80 | 0.85 / 1.00 | 1.00 / 1.00 | 0.00 / 0.00 |
| alt labels, all queries | 0.90 / 0.96 | 0.84 / 1.00 | 1.00 / 1.00 | 0.04 / 0.12 |
| alt labels, test half | 0.90 / 1.00 | 0.84 / 1.00 | 1.00 / 1.00 | 0.00 / 0.00 |

Within 3 points of the spike's rows in every cell. Ambiguity rule, alt labels,
all queries: 26 of 26 bare homonyms flagged with exactly their senses; homonym
with context right and not flagged 0.84 (121 / 144); controls falsely flagged
0.06 (5 / 84; 0.10 on the test half, 4 / 42); paraphrases flagged 0.05. Gold
cases: the same ranks as the spike's column. Schema, with alias and ontology
labels: name 1.00, hinted names 0.78 / 0.97 (spike 0.81 / 0.97, one query),
bare 1.00 / 0.70, ontology-anchored 0.75 / 0.90.

**Decay: geometric against narrowing** (λ 0.3, β 1.0, alt labels; the
objective is the spike's, mean over the groups of top-1):

| decay | dev | test | homonym + context top-1, all |
|---|---:|---:|---:|
| geometric γ = 0.6 | 0.6845 | 0.6762 | 0.785 |
| geometric γ = 0.8 | 0.6954 | 0.6795 | 0.812 |
| geometric γ = 1.0 | 0.7026 | 0.6862 | 0.840 |
| narrowing | 0.6990 | 0.6862 | 0.833 |

γ = 1.0 (no decay with distance) is the best on dev and is the default;
narrowing is one dev query behind it and level on the test half, and identical
without alt labels. On the schema set narrowing is better on the
ontology-anchored class (0.85 against 0.75, two queries). This vocabulary does
not separate the two. The guess that narrowing suits vocabularies of uneven
depth is still untested; it is a parameter.

**`accept`** was chosen on the dev half: at 0.6, 107 of 111 real name guesses
are accepted (0.93 of them right) and 16 of 46 blind paraphrases, against 21 of
46 at 0.5 and 6 of 46 at 0.7 (which refuses 5 real guesses).

**Caller-side alternates** (the 18 synonym queries, class `alt`:
quicksilver, hessian, perspex, …; alternates in
`bench/terms/queries/synonym_alternates.psv`):

| labels in the head | guess | top-1 | top-5 | resolved and right | resolved and wrong | ambiguous | unmatched |
|---|---|---:|---:|---:|---:|---:|---:|
| preferred only | as written | 0 / 18 | 1 / 18 | 0 | 7 | 3 | 8 |
| preferred only | with alternates | 12 / 18 | 18 / 18 | 12 | 0 | 6 | 0 |
| preferred + alternative | as written | 15 / 18 | 15 / 18 | 15 | 1 | 0 | 2 |
| preferred + alternative | with alternates | 12 / 18 | 18 / 18 | 12 | 0 | 6 | 0 |

With no stored synonyms, a caller's two or three alternates take the right
concept from never first to first in 12 of 18 and into the list in all 18, and
remove every wrong outright resolution. The six that are not first are
ambiguous by the rule above: two alternates each name a different concept
exactly (`polyvinyl chloride` and `vinyl`; `acrylic` and
`polymethyl methacrylate`), so the caller is asked. That is also why alternates
make a head that DOES store synonyms look worse on top-1 (15 to 12): three
clean resolutions become choices. The leak: the alternates were written by the
resolver's author, a language model, from general knowledge with only the query
column in view; one target (`fool's gold` → pyrite) had been seen, and the
author had read the spike's AAT-derived result tables. 18 queries.

### Wire form

A request is the typed IR's JSON with a guess object allowed wherever a model,
a field path or a concept value appears (`ros_madair_mcp::request`, serde):

```json
{ "model": {"guess": "monument", "class": "E22"},
  "where": {"concept": {
      "path":  {"guess": "construction material", "property": "P45_consists_of"},
      "op": "descendant_or_self_of",
      "value": {"guess": ["gold", "aurum"], "under": "metals"} }},
  "facets": [{"concept": {"field": {"guess": "period"}}}],
  "limit": 10, "offset": 0, "count_only": false }
```

A guess object:

| key | |
|---|---|
| `guess` | a string, or a list of alternative names for the one thing meant |
| `under` | a broader term or a path `a > b`; a list gives alternatives |
| `kind` | `name` (default) or `description` |
| `class` | hard constraint. Model slot: the model's root class. Field slot: the field's own node class |
| `domain_class` | field slot: hard constraint on the class of the field's parent node |
| `property` | field slot: evidence, not a constraint |

- **Exact references are unchanged.** A plain string (graph id, slug, name;
  alias or dotted path; concept id) and the typed `{"class": IRI}` /
  `{"property": IRI}` are tried exactly as today and never fuzzy-matched when
  they resolve. `{"class"}` and `{"property"}` keep exact string semantics
  (plus a supplied `OntologyExpansion`).
- **A plain string that names nothing is read as a guess**, and the answer's
  `notes` say so. (A string shaped like a UUID or an IRI is never guessed at.)
  This is what lets a model write `"value": "Church"`, Clódóir's best habit.
- `op` may be omitted: `descendant_or_self_of` when the head has a concept
  catalogue, else `is`. `descendant_or_self` and `under` are accepted spellings.
- `range` takes the IR's quantised `lo` / `hi`, or human `from` / `to`
  (`"1850"`, `"1850-06-01"`, `12.5`), quantised with the compiler's
  `quantize_ordered`; either end may be left out.
- `on_link` may omit `model` when the field links to one model only (declared
  or observed).
- `text` at the top level is shorthand for a `text` condition ANDed in.
- Facets are `FacetSpec` with a field slot, a concept slot for `under`, and
  human boundaries for `ordered`.

### Resolution order and structure checks

`ros_madair_mcp::resolve`, as in "The flow": the model; then each field within
the model(s) in scope; then each concept within that field's scope; a slot that
depends on a pending one is not evaluated. Either a typed `Query` results and
is run, or only the pending slots come back.

- **Operator fits the field**: a field guess only considers fields of the kind
  the condition needs (concept / link / date-or-number / geometry); an exact
  alias of the wrong kind is refused, naming the fields that would fit.
- **A hop can exist**: for a hop to a model, the relationship summary's rows
  for that field are read; it is refused only when every layer has a summary
  and no row (external ones included) reaches the target, and the answer lists
  what the field does reach. A class-addressed hop uses `can_reach`.
- **Tier**: a field in an excluded nodegroup is refused with the compiler's
  wording (`denied: '<alias>' is out of scope for this tier (nodegroup '<id>'
  was excluded at emit)`), whether named exactly, guessed, faceted or asked of
  `get`. `browse` does not list such fields and says how many are absent.

**Models** match on name, slug and the labels of their classes.

**Fields** match on the node name, the alias, the labels of the node's class
and properties, and the names of the nodes above (as hierarchy). Ontology terms
are accepted as the full IRI, the local name (`E53_Place`), a prefixed name
(`crm:E53_Place`, `schema:name`), the bare code (`E53`) or the label without
its code (`Place`, `consists of`), in any case
(`ros_madair_resolve::onto`). No namespace is assumed. A short form that names
two different IRIs among the candidates is itself reported as an ambiguous
slot (`<slot>.class`, `<slot>.property`).

- `class` / `domain_class`: candidates must carry it (or a class a supplied
  `OntologyExpansion` lists under it). Nothing is inferred otherwise. A class
  no candidate carries is an `unmatched` slot listing the classes they do
  carry.
- `property`: a candidate that carries it gains 0.6
  (`fields::PROPERTY_EVIDENCE`), one that carries a different property loses
  0.6, one with no property recorded is untouched. So it outranks a better
  name on a field annotated otherwise, and an unannotated field can still win
  on its name. Properties are read from all three places a model keeps them
  (`ontology::link_properties`). If no candidate carries it the slot resolves
  on the other evidence and `notes` says `"property": "…" is not recorded on
  any candidate; used as a hint only`.

**Concepts** match within the field's scope, **declared ∪ observed**:

- *declared*: the node's `config.rdmCollection` or `controlledList`, when the
  labels view lists that collection's members;
- *observed*: the concepts under that field in `concept_index` plus their
  ancestors with roll-up record counts, from the facet code
  (`FacetSpec::Concept { rollup }`), computed once per field per session.

Each candidate says `declared`, `observed` or `declared+observed`. A concept
outside both is not offered; when the guess names one exactly the slot says
that such concepts exist outside the field's scope.

- `ambiguous`: every tied candidate (up to 20, then `more`).
- `unmatched`: recall first, since the caller is a model that can choose: up to
  20 in-scope candidates, the nearest first and then the field's most used
  terms, with paths and counts, and a line saying `browse` walks the field's
  vocabulary.
- `described`: for `"kind": "description"`, the scope notes in scope ranked by
  BM25; never resolved, always a list. When the scope has no notes the slot is
  `unmatched` with no candidates and says a description cannot be matched.

### Responses

Success:

```json
{ "count": 1, "results": [{"id": "…", "name": "Gold Hall"}], "more": 0,
  "resolved_as": {
    "model": "<graph id>",
    "where": {"concept": {"path": "material", "op": "descendant_or_self_of", "value": "<concept id>"}},
    "slots": [{"slot": "where.concept.value", "guess": ["aurum", "gold"], "id": "…", "label": "gold",
               "path": "Materials > metal > gold", "matched": "alternative label \"aurum\", via \"aurum\" (declared+observed)",
               "records": 1}],
    "names": {"<concept id>": "gold", "<graph id>": "Site"} },
  "source": {"layers": [{"layer": "<dir>", "trust": "verified", "signers": ["<key id>"], "snapshot": "…"}]} }
```

`resolved_as.model` + `.where` is a valid request with exact references.
`count` is the true total; `results` is a page (`limit` default 10, at most
100; `more` = records beyond it).

A choice (nothing was run):

```json
{ "status": "needs_choice",
  "needs_choice": [{ "slot": "where.concept.value", "guess": "gold", "status": "ambiguous",
    "candidates": [
      {"id": "…", "label": "gold", "path": "Materials > metal > gold", "matched": "preferred label",
       "records": 1, "in_scope": "declared+observed"},
      {"id": "…", "label": "gold", "path": "Materials > plastic > gold", "matched": "preferred label",
       "records": 1, "in_scope": "declared+observed"}],
    "note": "…" }],
  "resolved_so_far": [ … ], "next": "…", "source": { … } }
```

An empty result adds:

```json
"empty": { "model_records": 5,
  "conditions": [
    {"condition": {"concept": {…}}, "count": 0,
     "broader": {"id": "…", "label": "metal", "records": 3}},
    {"condition": {"range": {…}}, "count": 1} ] }
```

"Top-level condition" is each child of a top-level `all`, or the whole `where`.
`broader` is the nearest ancestor of a no-record concept that has records on
that field.

`source` is on every answer: per layer the trust state (`verified`, `unsigned`,
`offline slice (device-signed)`, or that there was no manifest and nothing was
checked), signer key ids and snapshot id from `layer_trust()`; `text_unindexed`
(layer and model) when text was used and some layer has no text index; and
`vocabulary` when the layers carry less than the full vocabulary detail
(catalogue only, or none, as an offline slice).

Output is compact JSON with no nulls; candidate lists stop at 20 and browse
pages at 50 (200 at most) with `more`; a path longer than five steps is shown
as `root > … > last three`; a record over 24,000 characters is not returned
whole by `get`, which lists its top-level fields instead.

### The tools

| tool | arguments | returns |
|---|---|---|
| `overview` | none | `models` (name, id, slug, classes, records, number of fields), `relationships` (from, field, property, to, links), `vocabularies` (id, label, concepts; or one total where the head has no collections), `text_search`. From the summary and the vocabulary; no record reads |
| `query` | `model` (required), `where`, `text`, `facets`, `limit`, `offset`, `count_only` | as above |
| `browse` | `{model}`: its fields (alias, name, path, datatype, which filter it takes, class, property, link targets with counts, and for concept fields the observed and declared scope sizes). `{model, field}`: the top of that field's vocabulary with roll-up counts; `+ concept`: the terms directly beneath it. `{concept}` alone: what is beneath it in the whole vocabulary, without counts. `limit`, `offset` | a page and `more` |
| `get` | `id` (or the id string alone), optional `fields` (aliases or guesses) | the record; with `fields`, only the tiles of those fields' nodegroups are hydrated and only those fields returned; links as `{"id", "name"}` |

Two more tools were added later for a caller that starts from a record's name
rather than a model and a filter (a game character consulting the head as its
memory); see "By name: `find` and `scene`" at the end of this note.

The schemas are in `ros_madair_mcp::tools::tool_list`. The server
`instructions` (`tools::instructions`) are the system prompt above with one
line added: when unsure of a name, give two or three alternative names. Both
drop the ontology advice for a head whose models carry no ontology terms (see
"After the blind test").

Protocol: MCP over stdio, newline-delimited JSON-RPC 2.0, hand-written and
synchronous (every call is one blocking DuckDB query, so an async SDK would add
a runtime for nothing): `initialize`, `notifications/initialized`, `ping`,
`tools/list`, `tools/call`. A refusal or a bad argument is a tool result with
`isError: true` that the model can read; only a malformed message, an unknown
method or an unknown tool is a JSON-RPC error. Logs go to stderr.

### After the blind test

A model given only the tools answered 30 questions (`bench/terms/blind/`); five
of the faults it reported are fixed here. Tests: `ros-madair-mcp/tests/tools.rs`
(the last five).

- **A list of alternatives no longer substitutes silently.** After a
  several-name guess resolves, each other name is resolved again ON ITS OWN
  (same hints, same scope, same property evidence; `explain::alternatives`),
  and the slot in `resolved_as.slots` (or `resolved_so_far`) gains `used` (the
  name the resolution went through), `no_match` (names that alone are
  `unmatched`) and `other_match` (names that alone resolve to a different
  candidate, given with id, label, path and records; or that alone are
  ambiguous, given as `ambiguous` with the first three tied and `more`). A name
  in none of them resolves to the same candidate. This applies to model, field
  and concept slots. It costs one more scoring pass per extra name, only when a
  list was given and it resolved. Two names that exactly match two different
  things were already a tie and still are.
- **A choice between a term and one beneath it says so.** For an `ambiguous`
  concept slot, a candidate that is an ancestor of another carries `contains`
  (the narrower candidates' ids) and the narrower one `within`, and the slot's
  note says that the broader choice includes the narrower's records unless
  `op` is `is` (`explain::relate`, from the scope's hierarchy). Only
  `ambiguous` lists: an `unmatched` or `described` list is a ranking, not a
  tie, and is left as it was.
- **Facets.** `rollup` was already in the wire form but not in the tool's
  description, so a caller could not know to ask. It is described now, and
  every concept facet answer carries `counts`: `rollup: …` or `own: …`, the
  latter also saying when a roll-up was asked of layers with no hierarchy.
- **`get`.** (a) With `fields` the hydrated tree is pruned to those aliases
  and the nodes above them; before, every field of the same nodegroup came
  back. (b) `arguments` may be the id string alone (for `get` only; the
  protocol layer still refuses a non-object for the other tools), a `query`
  result row as `id`, or a URL ending in the id. (c) A link is `{"id", "name"}`.
  Hydration gives the title alone when the tiles carry the emitter's `__cache`
  (the id is lost) and the bare id when they do not; the tool reads the linked
  ids from the tile data, takes names from the `__cache` and, for the rest,
  from one `descriptors` read, and rewrites the leaf. A title that two linked
  records of the same field share cannot be tied to one id and stays a title.
- **Ontology advice is conditional.** `Session::has_ontology` is true when any
  model has a class or any field a class, domain class or property. When it is
  false, `instructions` says to guess by name and to leave `class`,
  `domain_class` and `property` out, the guess schema in `tools/list` does not
  list those keys or the typed `{"class"}` / `{"property"}` forms, and
  `overview` says `"ontology": "none: …"`. The keys are still accepted (and
  come back `unmatched`, saying no model carries the class).

Not addressed from that list: unmatched candidates are still trigram
neighbours (finding 5; the vector channel is separate work), field names
guessed by meaning (6), and a documented "field is empty" filter and the
repeated boilerplate (8).

### What the check of the two side findings showed

`crates/ros-madair-duck/tests/vocabulary_claims.rs`, against the real emitter:

- **A concept of the wrong vocabulary compiles and returns nothing.** True for
  both operators. Nothing distinguishes it from "no record has that value".
- **A concept in two collections gets two catalogue rows; the layered view
  kept one.** It was true, and it changed answers: the concept was a descendant
  of only one of its two parents, so a record carrying it was missing from the
  other parent's `descendant_or_self_of`. The unlayered opener
  (`open_with_catalog`) kept both rows and instead failed
  `descendant_or_self_of` on the concept itself (a scalar subquery returned two
  rows). Both are fixed (next section); the test now asserts both rows are kept
  and both parents find the record.

### A concept in two collections, fixed

The catalogue is unchanged: one row, one DFS interval, per (collection,
concept). What changed is every reader that assumed one row per concept. A
concept's position is now the SET of its intervals:

- `descendant_or_self_of(X)` matches a record's concept C when any interval of
  C lies within any interval of X. The compiler lowers it (in both places: the
  record form and the `on_tile` form) to a semijoin of the melted store on
  `SELECT c.concept_id FROM concepts x JOIN concepts c ON c.dfs_enter BETWEEN
  x.dfs_enter AND x.dfs_leave WHERE x.concept_id = …` — a join on X's rows, not
  two scalar subqueries. One statement, no window; for a one-row concept the
  same range read, and DuckDB still pushes the subtree's ids down into the scan
  of the melted store when that is the larger side.
- A roll-up counts a resource once per ancestor, the ancestors of C being the
  concepts with an interval containing any interval of C. The roll-up SQL
  already joined on rows; it was wrong only through the layered view. `under:
  X` took `min`/`max` over X's rows and so, for a shared X, let in everything
  numbered between its two positions; it now uses the same subtree set.
- The layered `concepts` view (`open_layers`, `open_http_layers`) keeps ALL
  rows of the topmost layer that lists the concept, not one row.
- The resolver needed no change of its own: observed scope, roll-up counts,
  `browse` counts and the "nearest broader" term come from the facet code and
  the catalogue rows, and are right once those are. A consequence worth
  knowing: hierarchy belongs to the vocabulary, not the field, so a record
  whose `material` is gold now also counts under `yellow` on `material` when
  gold is listed under yellow in Colours — exactly the records
  `descendant_or_self_of yellow` on that field returns.

**Layers, and the limit that remains.** Each catalogue numbers its intervals
from zero, so an interval means something only beside others of the same
NUMBERING. Compared raw across numberings, an overlay catalogue that merely
ADDED a collection (numbered from zero) made its concepts descendants of
whatever base concepts carried the same numbers. But layers cut from one
vocabulary share a numbering, and must compose as one: a tiered head's
catalogue is a row-subset of the full vocabulary's with the original intervals
(see "Tier" below), and a stack of such heads — each keeping a different
part of a collection — is the normal deployment.

The file does not say which numbering it uses, so the reader decides at open,
by comparing the catalogues (`catalog_bands`): two layers AGREE when they list
at least one concept in common and, for every concept in common, one layer's
set of interval rows is a subset of the other's; they CONFLICT when a concept
in common fails that. Bottom-up, a layer joins the most recent **band** in
which it agrees with a layer and conflicts with none, else it starts one.
Then:

- within a band a concept's rows are the UNION of the band's layers' rows
  (each interval once; a tier may hold fewer of a shared concept's rows than
  the full head), and its label is the topmost layer's that lists it;
- between bands the topmost wins per concept, with its whole row set, and each
  band's intervals are shifted into a range of its own (lowest layer of the
  band × 2^40; a band holding the base layer is unshifted), so rows of
  different numberings never contain one another.

So: tiered heads of one vocabulary, in any order and with or without the full
head, compose exactly (`tests/tier_stack.rs`); an overlay catalogue that
restates the whole vocabulary under another numbering, or lists only concepts
the base lacks, is right (`tests/shared_concepts.rs`). What remains:

- hierarchy is not composed ACROSS bands. A renumbering overlay that restates
  a concept without its ancestors, or a shared concept in only one of its
  collections, loses the position only the base stated: the concept's records
  go missing from the base ancestors' descendants and roll-ups (a miss, never
  a false match; pinned as it behaves). Such a catalogue must be self-contained
  for what it restates;
- agreement is observed, not declared. Two unrelated numberings that give
  every concept they share identical intervals are taken for one. That needs
  them to share very few concepts (one top-level concept numbered `[0,0]` in
  both, say); a numbering fingerprint written by the emitter would settle it,
  at the price of changing every head's catalogue bytes, and was not built;
- two layers of one vocabulary that share NO concept stay in separate bands.
  Nothing is lost by that: a catalogue the emitter writes carries every kept
  concept's ancestors itself.

**What deciding costs.** One catalogue layer (a single head, or a stack where
one layer carries a catalogue): nothing — `concepts` stays a view of the file
and nothing is read at open. Two or more: every catalogue is read once, in
full, at open, compared, and the composed rows kept as a temporary table that
queries then read instead of the files. On the AAT head stacked on itself
(5,563 concepts, 511 KB catalogue, twice): `open_layers` 40 → 71 ms locally;
over HTTP one more GET per distinct catalogue, of the whole file (16 KB footer
read → that plus 494 KB), ~+25 ms on loopback. After it `descendant_or_self_of`
is faster than composing per query (8–9 → 4.5–5 ms), a 594-bucket roll-up the
same (22 → 21 ms), and a 4,015-bucket roll-up slower (69 → 119 ms: the same
figure the single-layer reader gets — the ancestor range join is planned as a
piecewise merge join and its speed follows how its input happens to be
scanned; an open performance item, not specific to layers).

Also not addressed: a concept with two parents inside ONE collection still gets
one row there (the emitter's `seen` set is per collection), so only its first
parent chain is in the catalogue. That is the catalogue's content, which this
fix does not change.

**Cost** (`examples/shared_concepts_bench.rs`; the 5,563-concept AAT head,
whose used concepts all have one interval; p50 of 20 warm runs, before → after):
`descendant_or_self_of` 3.6–4.8 → 3.3–5.4 ms single-layer and 5.4–6.5 →
5.5–6.3 ms layered; a roll-up facet on `material` (4,015 buckets) 238–259 →
105–109 ms single-layer and 82 → 69 ms layered, on `colour` (594 buckets)
20 → 15 ms and 16–17 → 16–17 ms. The roll-up gain is not from this fix's
semantics: the ancestor join now runs over the catalogue's intervals
materialized once, where before its cost depended on how the `concepts` view
happened to be defined. On a synthetic 8M-row melted store the semijoin and the
old scalar form time the same (9 ms for a 4-concept subtree, 60 ms for one
covering a third of the rows) and both prune the store's scan by the subtree's
ids. `facet_bench` on the 1M multihop corpus (no catalogue) is unchanged.

Tests: `ros-madair-duck/tests/shared_concepts.rs` (single-layer and layered:
`is`, descendants of the shared concept, each parent and a grandparent,
`on_tile`, facets with roll-up and `under`, a re-tagging overlay, and the three
overlay-catalogue cases including the limit, pinned as it is),
`tests/descendant.rs`, `tests/vocabulary_claims.rs` (the real emitter; HTTP
behind `--ignored`), `ros-madair-mcp/tests/tools.rs`.

### Known faults and weaknesses

- **A weak hint can break a tie.** Context is scored with trigram overlap too,
  so `"under": "heritage"` gives a sliver of context to concepts under
  `Materials` (shared trigram `eri`) and an otherwise exact tie is resolved on
  it. `Params::context_floor` removes that, but any floor from 0.2 to 0.6 costs
  homonym accuracy on the dev half (0.841 to 0.826 at 0.3), because weak
  lookalike hints usually help (`colour` against `colors`). Left off; pinned in
  `ros-madair-resolve/tests/matcher.rs`.
- **English.** The stem and the stop list are English; Irish initial mutations
  are not folded.
- **A head with no vocabulary** (the 1M bench head; any offline slice):
  concepts are known by id only, scope is observed only, there is no
  hierarchy, and `source.vocabulary` says so. Where the ids are words
  (`Shelter`) a guess still matches them.

### Not done

- No ranking of text results (`text` is the set-valued `Expr::Text`; the
  reader's BM25 `search` is not exposed).
- `get` hydrates only the named fields' nodegroups but still reads all of the
  record's tiles first (`resource_tiles`); the reader has no narrower read.
- No guess slots for text `fields`, `backlink.target` or `resource.ids`.
- Observed scope is cached per field for the session and never invalidated.
- Membership check in the compiler (step 4) and vectors (step 5).
- Nothing has been run against a real model.

## Step 3 as built: `concept_labels.parquet`

Written beside `concept_catalog.parquet` whenever a catalogue is written, on by
default (`--no-concept-labels` / `ROS_MADAIR_EMIT_CONCEPT_LABELS=0` omits it and
gives the head an earlier emitter wrote, byte for byte). Listed in the manifest
and covered by the signature. `FORMAT_VERSION` stays 7: no store glob matches
the name, so a reader that does not know the file never opens it. The
catalogue's bytes do not change.

**Schema.** One row per (collection, concept, language, kind, text):

| column | type | |
|---|---|---|
| `concept_id` | VARCHAR | on a `collection` row, the collection id |
| `collection_id` | VARCHAR | |
| `lang` | VARCHAR | as the source gave it; `''` = none stated |
| `kind` | VARCHAR | `collection`, `pref`, `alt`, `hidden`, `note` |
| `text` | VARCHAR | |
| `value_id` | VARCHAR | the label's value id where the source has one (what a tile stores); else NULL |
| `parent_id` | VARCHAR | the parent in this collection; NULL for a top concept and on `collection` rows |
| `depth` | INTEGER | 0 for a top concept; NULL on `collection` rows |

Membership is `SELECT DISTINCT collection_id, concept_id … WHERE kind <> 'collection'`.
Every catalogue concept has at least one row (a concept with no label gets one
`pref` row with empty `lang` and `text`). The rows are derived from the
catalogue rows, so no concept appears that the head's catalogue does not carry.

`parent_id` is single-valued: the parent in the catalogue's own tree, the one
its DFS interval nests in. A concept with several parents is reached under the
first parent the walk comes to and its other parents are not recorded, here or in the
catalogue. DFS intervals are not repeated in this file: they are per-layer
numbering, and labels compose across layers.

**Sort.** `collection_id`, then that collection's own label rows, then
`concept_id`, kind (in the order above), `lang`, `text`. Row groups of 8,192
rows, zstd. The common read, one collection's rows, is a contiguous range and
prunes on the row-group statistics.

**Reader.** The view `concept_labels` (those eight columns, always) is
registered by `open_layers`, the HTTP openers (from the judged manifest) and
`with_catalog` (a sibling file); `has_concept_labels()` says whether.
`collections()` and `collection_labels(id)` are the two reads provided. The
browser gets the same `CREATE VIEW` from `conceptLabelsViewSql`.

**Layer rule.** A layer with no labels file hides nothing. Otherwise:

- `pref`, `note`, `collection` (one value per language): the topmost layer that
  states a (collection, concept, language, kind) replaces the lower rows for it.
- `alt`, `hidden` (many values): the union of all layers.
- `parent_id`, `depth`: per (collection, concept), from the topmost layer that
  states them; a layer that leaves them NULL inherits.

So an overlay holding only `hidden` rows adds synonyms to a base vocabulary
without restating it, two such overlays both count in either order, and a
one-row overlay corrects one preferred label. Such an overlay is a directory
with that one file (the five contract columns are enough), sealed and signed
like any head. The price of the union: a layer cannot remove a lower layer's
alternative or hidden label. Replacing a concept's whole label set per layer,
as the catalogue does per concept, would make a synonym layer restate every
preferred label it touches and drop the languages it did not restate.

A labels-only overlay does not change the catalogue: the `label` a hydrated
record shows stays the base's. An overlay that ships a catalogue of its own
replaces every row of the concepts it restates, and its intervals are its own
numbering, never compared with the base's (see "A concept in two collections,
fixed"), so a synonym or correction layer should carry no catalogue.

**What reaches the file.** Less than the sources hold:

| input form | pref, all languages | alt | hidden | scope note | collection label |
|---|---|---|---|---|---|
| SKOS XML `ConceptScheme` | yes | yes | lost | first per language | `dcterms:title` as `en`; its `prefLabel`s lost |
| SKOS XML `Collection` | yes | yes | lost | first per language | every language |
| `SkosCollection` JSON | yes | yes | lost | first per language | every language |
| `RdmCollection` JSON | refused: the emit fails, naming the file and the collection |

As first built (alizarin-core 2.0.0-alpha.152) the three SKOS forms delivered
preferred labels only, and a vocabulary that needed synonyms or scope notes in
the head went in as `RdmCollection` JSON (`{id, name, concepts: [{id,
prefLabel, altLabels, scopeNote, broader}]}`), through a loader of the
emitter's own. From alpha.153 `SkosConcept` carries alternative labels, hidden
labels and scope notes and `skos_to_rdm_collection` passes the first and the
last on, so that loader is **retired**: there is one path, alizarin's SKOS
loading. What it still loses is in the table. Hidden labels are parsed and then
dropped, because `RdmConcept` (which the labels are written from) has no field
for them; they never arrived through the `RdmCollection` form either. A second
scope note in one language is dropped the same way. Both are asked of alizarin
in `docs/alizarin-handoff-edtf-skos.md`, section 9. The emitter does not read
them off `SkosConcept` instead: carrying them is alizarin's change. RM is ready
for it — the emitter has one place a concept's hidden labels are read
(`hidden_labels_of`, `ros-madair-emit/src/labels.rs`, which returns none
today), and the rows it would produce are already handled by the tier cut, the
layer composition and the resolver.
`bench/terms/aat_to_head_input.py` writes the AAT extract as `SkosCollection`
JSON. Collection-level alternative labels and scope notes do arrive and are not
emitted (no kind for them).

**Tier.** As first built, the catalogue of a tiered head was the whole
vocabulary — neither a field cut nor a model cut removed a concept — and the
labels file followed it, so a tiered head carried the labels, synonyms and scope
notes of a vocabulary only an excluded field used. That broke the project's own
rule (excluded data is absent). It is now cut at emit
(`ros-madair-emit/src/tiervocab.rs`); an untiered head is byte-identical to
before (pinned snapshot id).

A field *remains* in a tier when its model is not in `exclude_models` and its
nodegroup is not in `exclude_nodegroups`. A tiered head's catalogue keeps a row
(one concept as reached in one collection) when:

- **(a)** the row's collection is *declared* by a remaining field
  (`config.rdmCollection` or `config.controlledList`): the whole collection
  stays, used or not; or
- **(b)** the row's concept *occurs* in the tier's own concept store (after the
  row and field cuts) under a remaining field that declares **no** collection
  the vocabulary holds, or is an ancestor, in that row's collection, of one
  that does. Nothing says which collection such a field draws from, so the
  concept keeps its row and its ancestors' in every collection that lists it.

(b) was first written for every observed concept, declared field or not. That
kept, for a concept in two collections, its rows in BOTH even when only an
excluded field declared the second: the tiered head then named that collection,
gave the concept's place in it, and showed its ancestor there as a roll-up
bucket on a kept field (`tests/tier_shared_collection.rs`: `Alloys` on
`period`). Now a concept held by a field WITH a pick-list keeps rows only in
collections remaining fields declare, which (a) keeps whole anyway. Three
things follow:

- *the residual disclosure* is (b) itself: a concept held by a field with no
  declared collection still keeps its rows, ancestors and the collection's own
  label row in every collection that lists it, one only an excluded field
  declares included. Declaring a collection on the field closes it;
- *an answer the tier alone no longer gives*: hierarchy belongs to the
  vocabulary, so the full head finds a `period` of bronze under `alloys` when
  Metals lists bronze there. A tiered head without that row finds nothing under
  `alloys` and has no such bucket. Through every collection it kept it answers
  as before;
- a field whose pick-list IS in the vocabulary but whose records hold a concept
  from outside every declared collection gets no row for that concept (the
  value stays in the concept store, without a label or a place in a hierarchy).
  A field whose declared collection the vocabulary does not hold falls under
  (b).

Everything else is absent from `concept_catalog.parquet` and
`concept_labels.parquet`: a collection only excluded fields or excluded models
use, a collection no field uses, and the unobserved part of a collection no
remaining field declares. A collection's own `kind = 'collection'` row is
written only when the collection has a kept concept, so a dropped collection's
own row goes with it. `value_ids` loses the ids that only a dropped row's
collection stated (a concept kept under (b) keeps every row, so every id). A
tier that keeps no row writes neither file.

The surviving rows are **not renumbered**: they keep the `dfs_enter` /
`dfs_leave` of the full vocabulary. Containment still holds among them, so
`descendant_or_self_of` and roll-up facets answer on the tiered head as on an
untiered head of the same records wherever no concept is shared with a dropped
collection (tested for every concept of a vocabulary, kept or cut), and a
tiered head layered with a full head of the same vocabulary agrees with it on
every interval. The tighter (b) composes with the layered `concepts` view
unchanged: a tiered head's rows for a concept are a SUBSET of the full head's
in the same numbering, which `catalog_bands` takes for agreement, so the stack
is one band holding the union and answers as the full head; two tiers that
hold different numbers of a shared concept's rows compose the same way
(`tests/tier_shared_collection.rs`, `tests/tier_stack.rs`, the latter also
over HTTP).

What is still present, by rule (b): when a concept the tier's records use also
sits in a collection that only an excluded field declares, that concept's rows
in that collection (its labels there, its ancestors there) and that
collection's label row are in the tiered head. The rest of that collection is
not. Tightening (b) to "the declared collection only, when the field declares
one" would remove this, at the cost of hierarchy filters through ancestors that
live in another collection.

The reader adds nothing: the `concepts` and `concept_labels` views are the union
of the layers' files, so a tiered head alone exposes its own cut vocabulary, and
a stack that also holds a full head (the publisher's choice) exposes the full
one — the full layer's files carry it. Queries on the excluded field are still
refused in such a stack (the exclusions are the union over the layers).

The same pass applied the tier to the per-resource columns that are computed
beside the per-tile stores: `render_fields` no longer reads a node in an
excluded nodegroup, `render_summary` no longer reads the link cache of a tile in
one, the representative point / grid cells / cluster key no longer come from a
geometry in one, and the title of a record the tier's row cut drops is no
longer written into a kept link's `__cache` or `render_summary` (the link's
target id is: it is the kept field's value).

A later pass (`fix/tier-cut-rest`) closed what that left, found by searching
every byte of a tiered head, as published, for marked names and ids
(`ros-madair-duck/tests/tier_absence.rs`, with the reusable scan in
`tests/support/absence_scan.rs`):

- **Descriptors.** The emitter is handed descriptors already rendered. A name,
  description, map popup or slug is now *dropped* for every resource of a model
  whose descriptor function draws that kind from an excluded nodegroup (its
  `nodegroup_id`, any of `nodegroup_ids`, or a `<Node Name>` placeholder naming
  a node in one). It was in the entry table, every tile row
  (`descriptor_name`), the grid, the text index, and — as a link target's
  title — in other records' `__cache` and `render_summary`. A supplied `point`
  is dropped when the tier excludes a geometry of the model. Dropping rather
  than re-rendering is deliberate: the default function takes every placeholder
  from one nodegroup, so there is nothing left to render. A descriptor kind the
  graph has no template for is kept as supplied; the emitter cannot know what
  it was made from (`ros-madair-emit/src/tiercut.rs`).
- **Nodegroups below an excluded one** were published (their tiles, text
  postings and render fields), each tile naming its absent parent. The cut now
  takes a listed nodegroup with everything below it, and the manifest records
  that applied list.
- **The interval sidecar** listed every nodegroup of a model. It, and
  `ng_order`, now cover the remaining nodegroups only (no reader uses either
  across layers).
- **Model files.** The emitter still writes none. `ros_madair_emit::tier_graph`
  (CLI `tier-graph`) produces what a tiered head may carry: nothing for an
  excluded model; for a kept one the graph without the excluded nodes,
  nodegroups, edges, cards, widgets and descriptor templates, without any other
  function whose configuration names something removed, and without excluded
  models in a link field's `config.graphs` or the model's relatable list. It
  refuses (rather than guesses) when a removed id is still present under a key
  it does not know, or a kept node would be left hanging. The cut graph loads in
  alizarin-core and the reader answers on it; an excluded field is then simply
  not a field. A publisher who copies the *source* graph into a tiered head
  restores every excluded name.

What a tiered head still says, and why: `manifest.tier` holds the tier's name,
the excluded nodegroup ids and the excluded model ids, nothing else. The reader
uses the nodegroup ids to refuse a query on an excluded field (when handed the
full graph, or in a stack with a full head). It does not use the model ids; they
stay because a consumer shows from them that something is withheld (the reader
now reads them too: it refuses what is addressed to an excluded model). The id
of a record dropped by `include_resources` stays where a kept link field points
at it, once in that tile's `data` and once as `target_resource` in each edge
store; the summary counts the link with no target model.

**Links into an excluded model are cut** (`fix/tier-link-cut`, an owner
decision). Until then the id of an excluded MODEL's record stayed in a kept link
field in the same way: no name, but the id, and the fact of the link (found on
the scene fixture, whose player tier keeps Person / Handler -> Informant). The
rule, as built (`ros-madair-emit/src/tiercut.rs`, "Links into an excluded
model"):

- A link VALUE is removed when its target is **known** at cut time to be a
  record of a model in `exclude_models`. Known means one of two things. (1) The
  target is a record of the emitter's input whose `graph_id` is excluded: the
  emitter reads every record's id and model in a pass of its own before it
  writes anything (one extra read of the business data, only for a tier that
  excludes a model). (2) The field is *closed*: its `config.graphs` is a
  non-empty list of excluded models only; every value of it goes, whatever it
  names.
- A link whose target's model **cannot be established is kept**: the target is
  not a record of the input, and the field declares no target models or at
  least one kept model. The emitter does not guess from the id. Exclude the
  field's nodegroup to withhold it. The cut also follows `exclude_models` only,
  not `include_resources`.
- The record is cut before any store is written from it, so everything derived
  follows without a rule of its own: the tile `data`, `edges_*` / `redges_*`,
  `summary.parquet` (no row reaches an excluded model, named or as "not in this
  head"), the link facets, `__cache` and `render_summary` (also a cache the
  business data brought with it). The text index holds no ids; the intervals
  sidecar, the ordered store, `date_coverage` and the term vectors are not
  touched by a link value.
- A list keeps its permitted values, in order. A field left with none is JSON
  `null`. **A tile left with no value at all is dropped** — what the field cut
  does to an excluded nodegroup's tile — **unless a remaining tile is its
  child**, in which case it stays, empty, so the child keeps its parent. (A
  dated value on such a tile keeps the tile, so no date is lost to the cut.)
- **Descriptors.** A name, description, map popup or slug whose template names
  the link field by a `<Node Name>` placeholder is dropped for a record that
  lost a value of it, and for every record of the model when the field is
  closed; dropped, not re-rendered, as for an excluded nodegroup. A descriptor
  with no template in the graph is kept as supplied, as before.
- **`tier-graph`.** A closed field is removed from the model file as a node of
  an excluded nodegroup is (node, edges, widgets, constraint entries, descriptor
  templates naming it; a nodegroup and card left with no node). Emptying its
  `config.graphs` instead would have turned "Informants only" into Arches'
  "any model". A field with a kept target model beside the excluded one keeps
  the kept entries, as before.
- **`manifest.tier.links_cut: true`** marks a head cut this way; additive JSON,
  no `FORMAT_VERSION` change, written only when the tier excludes a model. A
  reader that ignores it is as safe as one that reads it: the data is absent.
  A head emitted before the rule has no marker and may hold the ids: it must be
  re-emitted (it cannot be patched in place: the tile store, both edge stores,
  the summary and the manifest hashes all change).

**The stacked read side**, with no format change (`ros-madair-duck/src/layers.rs`,
"Links into an excluded model"). A full head under a tiered one still holds the
links. The layered openers read the ids of every layer's records of an excluded
model from the entry tables into a temp table at open — at read time "known"
means: some layer of the stack holds the target under an excluded model — and

- re-define the composed `edges` / `edges_rev` views as an anti-join on it, so
  `has_link`, `has_value` on a link field (record-level and, now, inside
  `on_tile`), `on_link` / `on_backlink`, `cited_by`, `links_to`, `neighbours`,
  the link facets and `composed_link_counts` do not see such a link;
- cut the same values (and their `__cache` entries) from the tile `data` that
  `resource_tiles`, `resource_tiles_many` and `hydrate` return, dropping an
  emptied tile by the emitter's rule;
- cut those titles from `render_summaries` / `render_summary_of`;
- load no relationship-summary row that reaches an excluded model (it used to
  be loaded as reaching "a model not in the layer").

Nothing is built for a single head (a tiered head holds no record of a model it
excludes, so there is nothing to key on, and nothing to cut in a head emitted
under the rule). **What the read side does not reach**, plainly:

1. SQL a caller runs itself over the `tiles`, `resources` or `grid` views reads
   the layers' own `data` / `render_summary` text. Rewriting that JSON inside
   the views would put a JSON edit on every tile row read.
2. The browser runtime (`ros-madair-wasm`, `LayerStack`) enforces no tier at
   all, by its existing design: it does not drop excluded nodegroups either. A
   browser deployment is protected by what the head it is given does not
   contain, that is by the emit-time cut.
3. The tile `data` edit recognises the core link shapes (a bare id, an object
   carrying `resourceId`, a list of those) and does not consult the graph, so
   it also removes a bare string value that IS such a record's id from any
   field. An extension link datatype with another value shape loses its edges
   in a stack but keeps its tile value.
4. A pre-rule tiered head opened ALONE cannot be repaired at read time: it
   holds the link but no record of the excluded model, so the target's model is
   as unknown to the reader as it would be to anyone holding the file.
5. An offline slice cut from a stack keeps, in the layer cut from the FULL
   head, the tile `data` of the records it carries (as it keeps their excluded
   nodegroups' tiles: a slice of a full head is as sensitive as the full head).
   The closure is resolved over the composed stack, so it does not follow a
   cut link, and an edge is exported only with both endpoints; but the value in
   the exported tile `data` is cut on reading the slice only if the slice also
   carries the target's entry row (it can: `ids_in_bbox` seeds by place and
   does not apply the tier, as before).
6. The free functions over bare directories (`hydrate_layers`, …) read no
   manifest, as before.

**Slices.** `excise` has never copied the catalogue, so an offline slice carries
neither file and has no `concepts` or `concept_labels` view.

**Size and cost**, on the 5,563-concept AAT extract (two collections, 11,008
alternative labels, 5,326 scope notes; 2,000 synthetic records): 21,899 rows,
686 KB (1.76 MB uncompressed; the catalogue beside it is 511 KB), 0.03 s to
build and write. Through the view: all 19,736 rows of the larger collection in
20 ms, the smaller (2,163 rows) in 5 ms; with a 557-row synonym overlay
composed on top, 40 ms and 12 ms.

**The duplicate-row finding, verified, then fixed.** A concept in two
collections has one catalogue row in each. The single-layer reader answered
every ancestor query correctly, but a `descendant-or-self` whose value is the
shared concept itself failed (the compiler read the value's interval with a
scalar subquery, which returned two rows). The layered `concepts` view kept one
row per `concept_id`, so that query worked but the descendants of the concept's
ancestors in one of the two collections silently missed it; which one was
undefined. The repair is as predicted — the layered view keeps every row of the
winning layer, the compiled SQL joins the value's rows, and the facet code's
`under` no longer takes `min`/`max` over a concept's rows — and is described
under "A concept in two collections, fixed". An Arches export that lists a
scheme's concepts again in its collections makes shared concepts the norm.

## Step 5 as built: term vectors

Full account, measurements and what is unverified: `term-vectors.md`. In
short:

- **File.** `terms_vectors.parquet`, opt-in (`ros-madair-emit
  --vectors-model <dir>`, or `ros-madair-emit vectors <head> --model <dir>` on
  an emitted head; both need a build with `--features vectors`). One int8
  vector per distinct string, keyed by the string's hash, in two channels:
  `label` (labels, collection names, model and field names) and `note` (scope
  notes, field descriptions). The footer names the model. Listed in the
  manifest and signed; `FORMAT_VERSION` stays 7. A tiered head has vectors
  only for strings it still carries. Layers compose as a union by string; a
  layer embedded with another model is ignored and reported.
- **Matching.** The design formula is now real: `leaf = α · lexical + (1 − α)
  · vector`, α = 0.5 with vectors and 1 without, hierarchy still composed at
  query time (`ros_madair_resolve::score_with`). Descriptions are ranked
  against note vectors on their own channel. The resolver crate takes vectors
  and holds no model.
- **What a vector may do.** Order candidates, fill the list an unmatched guess
  comes back with (each candidate with its path and `match`: `lexical`,
  `label-vector` or `note-vector`), and turn a resolution into a question when
  it disagrees with the spelling. It never resolves a slot: with vectors a
  guess resolves only where the lexical matcher resolves it too, to the same
  item. "The server never breaks a tie silently" holds unchanged.
- **Server.** `ros-madair-mcp --vectors-model <dir>`. `browse` takes
  `"describe": "<text>"` for the nearest terms or fields. Replies that list
  candidates, and `overview`, carry `semantic`: the model in use, or `absent:
  <reason>`. Without a model or a usable file the answers are as before.
- **Measured** (the spike's 328 concept queries, AAT head): of the guesses
  that come back unmatched, the right term is in the first ten listed for 7 of
  55 without vectors and 58 of 78 with; silent wrong resolutions 35 → 13;
  right resolutions 198 → 190 (the rest became questions). The gain is the
  scope notes: a synonym the head does not store is found no more often than
  before. A guess costs about 16 ms more; the server starts in about 0.5 s
  instead of 0.04; the AAT head grows from 1.6 MB to 8.0 MB.

This answers items 5 and 6 of the blind test's list (noisy candidates; fields
named by meaning) for a head with scope notes and field descriptions, and
only partly otherwise: the AAT test head's model has two fields and no
descriptions, so item 6 was measured on the spike's schema set, not on a
rerun of the blind test.

## By name: `find` and `scene`

*2026-12-01.* The four tools assume the caller knows what KIND of record it
wants. A caller that uses the head as a memory starts from a name ("Brannoc",
"the innkeeper", "that ruined tower") and wants what is known about it; with
the four tools that is a `query` per model to find it, a `get`, a `query` per
linking field to see what points at it, and a `get` per event for its date:
seven calls for one record in the fixture world (`bench/mcp-scene/`).

**`find`** (`src/entity.rs`): `{name, model?, limit?}`. Candidates across every
model, gathered through the text index (the record's name; every indexed
field), the entry table's descriptions, and the vocabulary (a term the words
name, then the records carrying it on any concept field); the name evidence is
scored by the same matcher as every other guess. Each candidate says what found
it. The rules:

- `unique` needs exactly one record whose name or alias IS the guess word for
  word (case, accents, punctuation and a leading article aside). A near
  spelling, however close and however alone, is a candidate. So is a record
  found through a term, a description or other text.
- A term that is itself the guess word for word, carried by another record, is
  a second reading and keeps an exact name from being `unique` ("Tower": the
  kind of two places).
- A record found in more ways ranks above one found in fewer, after the names
  the spelling bears out.
- Term vectors add candidates at the end of the list (`concept-vector`: a term
  reached by meaning) and change nothing else: not the status, not the order
  of what spelling found. The stored vectors are of vocabulary terms and field
  names; record names have none, so vectors reach a record only through a term
  it carries.
- A head with no text index answers from a scan of the entry table's names and
  says that descriptions and other text were not searched.

**`scene`** (`src/scene.rs`): `{about, budget?, hops?, before?/after?/in?}`. One
bounded bundle about up to eight records, given by id or by a name `find` calls
`unique` (any other name comes back under `unresolved` with its candidates, and
nothing is packed for it). Per record: its own values by field alias; `links`
out, grouped by field with the ontology property and each target's id, name and
model; `linked_from`, grouped by the other model's field. Across them a
`timeline`: the records' own dated values and those of the EVENTS one link away
(models whose root class is a CIDOC-CRM temporal entity; every dated neighbour
when no model carries such a class), oldest first. A window is read exactly as
`query` reads a date condition on the same field (the test compares the two
over sixteen windows); entries left out that reach across the boundary are
named under `window.straddling`, and values that are not readable as dates are
listed under `undated`. `hops: 2` adds the linked records with their own links.

The answer is cut to `budget` characters (default 6,000) in a fixed order
(nearby records, the oldest timeline entries, candidates, link targets, long
text, fields, records); every cut is counted in `truncated`, a shortened list
says `more`, and `complete` is false when anything was left out.

**Tier.** A record of an excluded model is never a candidate and never a link
target: a kept link field into the excluded model has no such value (the link
cut, above — before it the link showed the bare id with `"unreadable": true`,
which was all a tiered head held of it; that marking remains for a target that
cannot be read for another reason, such as one no layer holds); it is not
listed under `linked_from`, `nearby` or the timeline; a field in an excluded
nodegroup is absent. Writing the tests for
this showed that `get` and a link facet named such a record when a full head
lies under the tiered one (the names came from `DuckReader::descriptors`, which
answers for whatever the layers hold): both now withhold it
(`Session::withhold_excluded_names`).

**Reader additions** (`ros-madair-duck/src/around.rs`), each applying the tier
itself: `links_to` (who links to these records, from the reverse edge store),
`resource_tiles_many` (the tiles of several records in two statements), and
`resources_named` (the name scan).

**Not measured**: either tool on a head of realistic size. In particular `find`
computes the observed vocabulary of every concept field the first time a term
matches (a facet per field, cached for the session), which on a large head is
the cost noted under "Not covered" below.

Added with the write tool: `find` takes `near` (a record the thing meant is
linked to: those candidates first, marked, status unchanged), and a `scene`
that holds a value under `undated` is no longer `complete` (`undated_count`).

**`remember`** (only on a server started with `--memory <dir>`): facts as tiles
in a per-player contributing layer over the base, validated and refused rather
than coerced, with every read marking what came from it. See
`docs/design/mcp-remember.md`, "As built".

## Not covered

- **Real blind guesses.** Step 1 should be evaluated by letting a model query a
  head it has not seen, and logging every slot's outcome.
- **Other languages.** Irish initial mutations will hurt label matching; the
  tokeniser folds accents, not mutations.
- **Concepts with several parents.** The spike followed one parent per concept.
  The matcher now uses every parent, the labels view gives a parent per
  collection, and record roll-ups follow every catalogue row of a concept in
  two collections. Two parents inside ONE collection are still one catalogue
  row (the emitter numbers a concept once per collection), so roll-ups there
  follow the first parent only.
- **Writes**, and **per-user access**. Tier exclusions apply as they do to any reader.
- **Cost of observed scope** on a large head: it is a facet over the field, so
  the whole-model figure above applies until roll-ups are precomputed or cached
  per session.
