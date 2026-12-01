# ros-madair-mcp

An MCP server over a Rós Madair head. A model that has never seen the head
queries it by guessing names; the server resolves the guesses or asks.

Four tools: `overview`, `query`, `browse`, `get`. Design, wire forms and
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
state and signer key ids.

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
- An empty result says how many records each condition matches on its own.
- A field the tier excluded at emit is refused as out of scope. It is absent
  from these layers; the server does not hold it back.

## Tests

```bash
cargo test --release -j2 -p ros-madair-mcp --lib --test fields --test tools --test stdio
```

`tests/stdio.rs` spawns the binary against a head emitted in the test and
drives it over stdio.
