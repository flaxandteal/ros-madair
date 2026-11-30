# Resolving LLM queries: flow, tools and what must be built

*2026-11-30. A proposal; nothing in it is built. It supersedes Clódóir
(`magic/Clódóir`) as the way a model queries a Rós Madair head. Evidence for the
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
  fields carrying it are candidates.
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
  de-duplication is per collection). The layered `concepts` view keeps one row
  per `concept_id`, so one interval is dropped.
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
   `resolved_as`; per-condition counts. No format change.
2. **The MCP server**: a Rust binary (`ros-madair-mcp`) with the four tools,
   opening layers through the trust policy and reporting `layer_trust()` and
   unindexed layers with every answer.
3. **Vocabulary detail in the head**: collection id per catalogue row, all
   labels in every language, scope notes. Built as the additive side file
   `concept_labels.parquet`; see "Step 3 as built" below. It is what makes
   declared scope and synonyms work.
4. **Membership check in the compiler**: refuse a concept that is in neither
   scope of its field, naming both.
5. **Optional vector file**, if step 1 measured on real guesses falls short.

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
renumbers the DFS intervals of the concepts it restates (existing behaviour of
the `concepts` view), so a synonym or correction layer should carry no catalogue.

**What reaches the file.** Less than the sources hold:

| input form | pref, all languages | alt | hidden | scope note | collection label |
|---|---|---|---|---|---|
| SKOS XML `ConceptScheme` | yes | lost | lost | lost | `dcterms:title` as `en`; its `prefLabel`s lost |
| SKOS XML `Collection` | yes | lost | lost | lost | every language |
| `SkosCollection` JSON | yes | lost | lost | lost | every language |
| `RdmCollection` JSON | yes | yes | no field | yes | `name`, no language |

The losses are in alizarin-core (2.0.0-alpha.152): `SkosConcept` has preferred
labels only, so neither the XML parser (which does read a concept's `altLabel`
and `scopeNote` triples) nor serde over the JSON can keep them, and
`skos_to_rdm_collection` fills `RdmConcept::alt_labels` / `scope_note` with
empty maps. Nothing there models hidden labels. Until that changes, a
vocabulary that needs synonyms or scope notes in the head goes in as
`RdmCollection` JSON (`{id, name, concepts: [{id, prefLabel, altLabels,
scopeNote, broader}]}`), which the emitter now loads from the same directories;
alizarin's SKOS loader rejects that form, so the emitter did not load it
before. `bench/terms/aat_to_rdm_head_input.py` writes it from the AAT extract.
Collection-level alternative labels and scope notes do arrive and are not
emitted (no kind for them).

**Tier.** The catalogue of a tiered head is the whole vocabulary: neither a
field cut nor a model cut removes a concept. The labels file follows the
catalogue exactly, so a tiered head also carries the labels, synonyms and scope
notes of a vocabulary only an excluded field uses. That is a leak by the
project's own rule (excluded data is absent), it predates this file, and this
file widens what leaks. Not changed here.

**Slices.** `excise` has never copied the catalogue, so an offline slice carries
neither file and has no `concepts` or `concept_labels` view.

**Size and cost**, on the 5,563-concept AAT extract (two collections, 11,008
alternative labels, 5,326 scope notes; 2,000 synthetic records): 21,899 rows,
686 KB (1.76 MB uncompressed; the catalogue beside it is 511 KB), 0.03 s to
build and write. Through the view: all 19,736 rows of the larger collection in
20 ms, the smaller (2,163 rows) in 5 ms; with a 557-row synonym overlay
composed on top, 40 ms and 12 ms.

**The duplicate-row finding, verified.** A concept in two collections has one
catalogue row in each. The single-layer reader answers every ancestor query
correctly, but a `descendant-or-self` whose value is the shared concept itself
fails (the compiler reads the value's interval with a scalar subquery, which
returns two rows). The layered `concepts` view keeps one row per `concept_id`,
so that query works but the descendants of the concept's ancestors in one of
the two collections silently miss it; which one is undefined. Both are pinned
in `ros-madair-duck/tests/descendant.rs` and neither is fixed: the repair is
the layered view (keep every row of the winning layer) together with the
compiled SQL (join the value's intervals instead of a scalar subquery), and the
facet code's `min`/`max` over a concept's rows. An Arches export that lists a
scheme's concepts again in its collections makes shared concepts the norm.

## Not covered

- **Real blind guesses.** Step 1 should be evaluated by letting a model query a
  head it has not seen, and logging every slot's outcome.
- **Other languages.** Irish initial mutations will hurt label matching; the
  tokeniser folds accents, not mutations.
- **Concepts with several parents.** The spike followed one parent per concept.
- **Writes**, and **per-user access**. Tier exclusions apply as they do to any reader.
- **Cost of observed scope** on a large head: it is a facet over the field, so
  the whole-model figure above applies until roll-ups are precomputed or cached
  per session.
