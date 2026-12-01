# Blind test of the MCP tools (2026-11-30)

A fresh model instance, given only the server's `instructions` and tool list,
answered 30 questions through `kb` (a wrapper that starts `ros-madair-mcp` per
call and logs it). It was told to use nothing else. Heads: `museum` =
`rm-bench-data/labels-aat/head` (5,563 AAT concepts, 2,000 synthetic records),
`city` = `rm-bench-data/1M/head`. Server at commit b3b2ba5.

`calls-2026-11-30.jsonl.gz` is every call and response. Answers were checked
afterwards against direct SQL over the head's Parquet and the corpus CSVs.

| | |
|---|---|
| Questions | 30 (20 museum, 10 city) |
| Right, checked | 28 |
| Defensible substitute | 1 (perspex is not in the vocabulary; answered as "acrylic") |
| Tool could not answer | 1 ("five most common materials": the facet only rolls up) |
| Tool calls | 54 (43 `query`: 33 ran with results, 2 ran empty, 8 asked for a choice) |
| Slots sent back | 6 ambiguous, 2 unmatched |
| Per call, cold process | median 279 ms, max 537 ms |

Homonyms were never resolved silently: gold (material vs colour) resolved by
field scope; ash, lime, slate, parchment/vellum and red/red colors came back
as choices with paths and counts.

Limits: the questions were written by someone who knew roughly what the
vocabulary holds; the subject is the same model family that built the server;
one run; synthetic records.

Problems the subject reported, all reproducible from the log:

1. An alternatives list substitutes silently: `["perspex", "acrylic"]`
   resolves to acrylic with no note that the first term matched nothing.
2. A parent and its child offered as alternatives come back as an ambiguity
   with no statement that one contains the other.
3. Facets always roll up, so root concepts dominate; no leaf-only counts.
4. `get` ignores `fields`, and returns linked records as bare ids.
5. Candidates for an unmatched term are trigram noise (perspex → pepper,
   persimmon, perspiration).
6. Field names guessed by meaning miss (use / usage / function / building type
   for `role`): three calls for one question. The refusal did name the field.
7. The instructions recommend ontology terms even where the models carry none.
8. No documented "field is empty" filter; boilerplate repeated in every reply.

## Re-run (2026-12-01)

The same 30 questions against the current server on format 8 heads, with other models as the
subjects: `../results/blind-rerun.md`. The wrapper, prompts and scripts are in `rerun/`; a
game-shaped set with `--memory` is in `bench/mcp-scene/results/blind.md`.
