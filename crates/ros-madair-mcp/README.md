# ros-madair-mcp

An MCP server over a Rós Madair head. A model that has never seen the head
queries it by guessing names; the server resolves the guesses or asks.

Six tools (seven with `--memory`). `overview`, `query`, `browse`, `get` start from a kind of record
and a filter; `find` and `scene` start from a record's NAME, for a caller that
uses the head as a memory (see "By name" below). Design, wire forms and
measurements: `docs/design/llm-query-resolution.md`.

## Run

```bash
cargo build --release -p ros-madair-mcp --bin ros-madair-mcp

ros-madair-mcp --layer /data/head --graphs /data/input/graphs
```

| flag | environment | |
|---|---|---|
| `--layer <dir>` (repeat, base first) | `RM_MCP_LAYERS` (`:`-separated) | head, overlay or offline-slice directories |
| `--graphs <dir or file>` (repeat) | `RM_MCP_GRAPHS` (`:`-separated) | the model graphs (`*.json`, Arches export or a bare graph) |
| `--strict` | `RM_MCP_STRICT=1` | refuse unsigned layers and layers with no manifest |
| `--signer <z6Mk…>` (repeat) | `RM_MCP_SIGNERS` (`,`-separated) | pinned publisher keys; implies strict |
| `--lang <en,ga>` | `RM_MCP_LANG` | display languages, best first (default `en`) |
| `--expansion <file.json>` | `RM_MCP_EXPANSION` | `{"sub_classes": {"<IRI>": ["<IRI>"]}, "sub_properties": {…}, "inverse_properties": {"<IRI>": "<IRI>"}}` |
| `--vectors-model <dir>` | `RM_MCP_VECTORS_MODEL` | embedding model directory (`model.onnx`, `tokenizer.json`, `rm-embed.json`): turns on the semantic channel for layers that carry `terms_vectors.parquet` from the same model. Needs a build with `--features vectors` |
| `--vectors-threads <n>` | `RM_MCP_VECTORS_THREADS` | model threads (default: the runtime's choice) |

With a model and vectors, a guess that does not resolve comes back with
candidates ranked by meaning as well as spelling (`match`: `lexical`,
`label-vector`, `note-vector`), and `browse` takes `"describe": "<text>"`. A
vector never resolves a guess. Without them the server matches by spelling
only and says so (`semantic` in `overview` and in every reply that lists
candidates). See `docs/design/term-vectors.md`.

Without `--strict` the reader's permissive policy applies: only a layer proven
altered is refused. A layer the policy refuses stops the server before it
serves anything. Every answer carries a `source` block with each layer's trust
state, signer key ids and snapshot. While EVERY layer is verified, and only
then, it is sent in full once per session (the `initialize` result's `_meta`,
every `overview`, and the first answer after it changes, as when a `remember`
restacks the layers) and otherwise as `{"id", "trust": "verified"}`, the id
naming the block last sent. While any layer is unsigned, unverifiable or
failed, every answer carries the block whole: a trust state that is not clean
is never abbreviated. `semantic` is cut to `"on"` / `"absent"` when unchanged
(whole when a layer's vectors were ignored). `--full-source`
(`RM_MCP_FULL_SOURCE=1`) sends both whole every time.

**Languages that inflect.** Names and terms are matched by spelling (case and
accents folded, nothing stemmed), so in a language whose words change form in a
sentence the form a caller writes may not be the form stored. The server does
not lemmatise. When the head's labels or strings are tagged with such a
language (anything but `en`, `zh`, `vi`, `th`, holding a tenth or more of the
tagged labels or of a sample of the tagged strings; the tags are read from the
label store and from a few tiles per string field, since the manifest records
none), the instructions, the `find` / `query` descriptions and every answer
that found nothing by name ask for `[as written, dictionary form]`.
`--base-form-hint on|off|auto` (`RM_MCP_BASE_FORM_HINT`; default `auto`)
overrides. A text condition takes a list of alternative wordings too. Where
the head is Irish a leading article (`an`, `na`, `an t-`, `na h-`) is set aside
as `the` is, and when two stored names differ only by accents a guess written
with accents takes the one written the same way (a guess without them is
offered both). See `src/lang.rs`.

It speaks MCP on stdio (newline-delimited JSON-RPC 2.0). stdout is protocol
only; logs, one line per tool call with its duration, go to stderr.

## `.mcp.json`

```json
{
  "mcpServers": {
    "ros-madair": {
      "command": "/path/to/ros-madair-mcp",
      "args": ["--layer", "/data/head", "--layer", "/data/my-overlay", "--graphs", "/data/input/graphs"]
    }
  }
}
```

## By hand

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"overview"}}' \
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"query","arguments":{"model":{"guess":"buildings"},"where":{"concept":{"path":{"guess":"role"},"value":{"guess":"shelter"}}},"limit":3}}}' \
  | ros-madair-mcp --layer /data/head --graphs /data/input/graphs
```

## A query

Any model, field or vocabulary term is an exact reference (a string, as the
typed query IR takes) or a guess:

```json
{ "model": {"guess": "monument"},
  "where": {"concept": {
      "path":  {"guess": "construction material", "property": "P45"},
      "value": {"guess": ["gold", "aurum"], "under": "metals"} }} }
```

- It runs when every guess resolves to one candidate, and says how in
  `resolved_as` (which is itself a valid request with real ids).
- Equal matches are never picked between: the slot comes back under
  `needs_choice` with candidates (id, label, path, records) and nothing runs.
- A vocabulary term is looked for only in the vocabulary of the field it is
  applied to: what the model declares for the field and what its records use.
- A `class` beside a guess must be carried; a `property` is strong evidence.
  Both take the full IRI, `E53_Place`, `crm:E53_Place`, `E53` or `Place`.
- A guess given as a list resolves through ONE of its names. The slot in
  `resolved_as` says which (`used`), which of the others match nothing on
  their own (`no_match`), and which would on their own have meant something
  else (`other_match`: that candidate in full, or `ambiguous` with the first
  three it tied between). A name in none of these reaches the same thing as
  `used`.

  ```json
  {"slot": "where.concept.value", "guess": ["perspex", "acrylic", "polymethyl methacrylate"],
   "id": "300014426", "label": "acrylic", "used": "acrylic", "no_match": ["perspex"],
   "other_match": [{"guess": "polymethyl methacrylate", "id": "300014431", "label": "polyacrylate",
                    "path": "Materials > … > thermoplastic > acrylic > polyacrylate", "records": 0}]}
  ```
- Candidates of a choice where one is a broader term of another carry
  `contains` / `within` (the other candidates' ids), and the slot's note says
  that choosing the broader one includes the narrower one's records.
- A concept facet rolls up by default where the vocabulary has a hierarchy (a
  record counts under its term and every broader term, so the top terms lead).
  `{"concept": {"field": F, "rollup": false}}` counts each record under exactly
  the term it carries, which is what "the most common values" needs. Every
  concept facet says which it did in `counts` (`rollup: …` or `own: …`).
- A facet's buckets come largest count first, equal counts in id order. When
  `limit` cuts the list between two values of EQUAL count the facet says so:
  `"tie_at_limit": {"count", "tied", "shown", "distinct", "note"}` (how many
  values share the count at the cut, how many of them are listed, how many
  distinct values there are). "The five most common" may have no answer.
- A guess that resolves to a term says, in its `resolved_as` slot, the term's
  immediate `broader` term with THAT term's rolled-up count, how many
  `narrower` terms it has, and `no_records` when nothing carries it: "red"
  (2 records) under "red colors" (119).
- `{"missing": {"path": F}}` / `{"has_value": {"path": F}}`: records with no
  value / some value on a field of any type (a concept field through the
  melted concept store, a link field through the edge table, anything else
  from the tile rows; JSON null, an empty string, list or object is no value).
  It compiles to the IR leaf `has_value` (`ros-madair-query`), negated for
  `missing`. A field the tier excludes is refused, never reported as missing.
- `overview` on a stack counts records, links and unindexed dates as the
  layers COMPOSE: a record held by a tier and by the full head under it counts
  once (`"counts"` says so). `source.multi_writer` gives, per model, how many
  field groups more than one layer holds and for how many records.
- `get` takes `{"id": …}` or the id alone (also a `query` result row, or a URL
  ending in the id). With `fields` it returns those fields and nothing else,
  not the rest of their nodegroup. A linked record is `{"id", "name"}`: the
  name from the tiles' title cache, or looked up when the head was emitted
  without one; a target with no name keeps its id alone.
- The instructions, the tool schemas and `overview` mention ontology terms
  (`class`, `domain_class`, `property`) only when some model or field carries
  one. Otherwise the guess schema does not have those keys, the instructions
  say to guess by name, and `overview` has `"ontology": "none: …"`.
- An empty result says how many records each condition matches on its own.
- A field the tier excluded at emit is refused as out of scope. It is absent
  from these layers; the server does not hold it back.

## By name: `find` and `scene`

```json
{"name": "find", "arguments": {"name": "the innkeeper"}}
```

lists the records the words may mean, across every model, each saying what
found it (`match`: `name`, `name-part`, `alias`, `concept`, `description`,
`text`, `concept-vector`). `status` is `unique` only when exactly one record's
name or alias is the words given; otherwise `candidates` (nothing is chosen)
or `unmatched`.

```json
{"name": "scene", "arguments": {"about": ["Brannoc Reed", "62000000-…-02"], "before": "0811", "budget": 4000}}
```

returns one bounded bundle: each record's fields, the entries of its repeated
multi-field groups kept whole (`groups`: a tie's kind beside whom it is with,
as `get` shows them), its links both ways with the
predicate and the target's name, and a timeline of its own dates and those of
the events linked to it, optionally cut to a date window. The answer is cut to
`budget` characters; `complete`, `truncated` and each list's `more` say what
was left out. A name that is not `unique` is not packed: it comes back under
`unresolved` with its candidates.

`find` takes an optional `"near": <record id or exact name>`: candidates one
link from that record are listed first and marked. It orders; it never makes an
answer `unique`.

## Writing: `remember` (only with `--memory`)

```bash
ros-madair-mcp --layer /data/head --graphs /data/input/graphs --memory /data/players/ysolde [--memory-key /keys/ysolde.key]
```

A server started with a memory directory has a seventh tool. `remember`
records facts in a per-player contributing layer over the base (the base is
never written): a value of a field of an existing record, or a new record.
Everything is validated against the models and vocabularies first and refused,
with the reason, rather than adjusted; a write is all or nothing. `forget` and
`replaces` drop or correct the layer's OWN facts; a base fact cannot be
retracted. `"replace": true` overrides a single-valued field in the caller's
view; on a field that holds a list it replaces the layer's own earlier entries
on that record and the answer says, under `replace`, what it did and what it
could not (the base's entries stay). A term that is not in a field's
vocabulary is refused, naming the nearest terms. `{"list": true}` (with
`limit` / `offset`) writes nothing and lists the layer's own facts, oldest
first: tile id, record, fields, note, when. Every read marks what came from the layer (`remembered`), so a
caller can tell what it was told from what the base holds. Without
`--memory-key` the layer is unsigned and the server says so; it then opens only
under a policy that accepts unsigned layers (a strict server refuses the write
and writes nothing). Without `--memory` the tool does not exist.
Design and what was built: `docs/design/mcp-remember.md`.

Both apply the tier exactly as the other tools do. Module docs:
`src/entity.rs`, `src/scene.rs`. A scripted twelve-turn replay with call
counts, bytes and latencies: `bench/mcp-scene/`.

## Tests

```bash
cargo test --release -j2 -p ros-madair-mcp --lib --test fields --test tools --test stdio --test scene --test memory
```

`tests/stdio.rs` spawns the binary against a head emitted in the test and
drives it over stdio.
