# The blind test, re-run against the current MCP server (2026-12-01)

The 30 questions of the first blind test (`bench/terms/blind/README.md`), put again to models that
had only the server's `instructions`, its tool list and the questions. Server: branch
`test/blind-rerun` at `feat/multihop` 6e3df8a (binary built with `--features vectors`). The game-shaped
set on the scene fixture world and on a head emitted from cairn-world is in
`bench/mcp-scene/results/blind.md`.

## What was run

- **Heads, freshly emitted, format 8.** `museum`: the AAT corpus (5,563 concepts, 2,000 synthetic
  records) regenerated with `bench/terms/aat_to_head_input.py` (the old `labels-aat/input` is in
  the RdmCollection form the emitter no longer reads; the regenerated records and graph are
  byte-identical to the old ones), emitted once plain and once with `--vectors-model`
  bge-small-en-v1.5. `city`: `rm-bench-data/1M/input`, emitted plain, a copy given vectors with
  `ros-madair-emit vectors`, both signed with a new key. Before any model ran, the 50 non-`tools`
  calls of the first test were replayed on the fresh plain heads: every count and every kind of
  outcome is the same, so the answers checked by SQL for the first test stand as the ground truth.
- **Participants.** Fresh subagents, prompt identical to the first test's but for the path of the
  wrapper (`bench/terms/blind/rerun/prompts/main.tmpl`; the first test's prompt was recovered from
  that session's transcript). One participant answers all 30, as before. Their only route to the
  data is `kb` (`bench/terms/blind/rerun/kb.py`): one server process per call over stdio, as before.
  Their transcripts were checked afterwards: every tool call of every participant is a Bash call of
  its own `kb`.

  | run | model (as its transcript records it) | heads | semantic channel |
  |---|---|---|---|
  | previous, 2026-11-30 | claude-fable-5-2 (the family that built the server) | format 7 | none existed |
  | A | claude-sonnet-5-5 | format 8 | on |
  | B | claude-sonnet-5-5 | format 8 | off (plain heads, no `--vectors-model`) |
  | C | claude-haiku-5-5 | format 8 | on |

- Transcripts, call logs, reports, heads and binaries: `rm-bench-data/blind-rerun/` (outside the
  repository). `transcripts/tables.json` holds the numbers below; `bin/table.py` writes it.

## Scores

Rubric. *Correct*: the checked answer; for a homonym (ash, lime) the readings with their counts.
*Substitute, flagged*: the vocabulary has no such term and the answer names what it used instead and
says so (perspex, sacking). *Wrong but flagged*: a wrong figure given with a stated doubt.
*Silently wrong*: a wrong figure given as right. *Gave up*: "could not answer".
The first test's own table called M12 right; under this rubric it is a flagged substitute, so its
row here reads 27 / 2, not 28 / 1.

| | previous | A sonnet, vectors | B sonnet, plain | C haiku, vectors |
|---|---:|---:|---:|---:|
| correct | 27 | 27 | 25 | 27 |
| substitute, flagged (M2, M12) | 2 | 2 | 2 | 2 |
| wrong but flagged | 0 | 0 | 2 (M9, M15) | 0 |
| silently wrong | 0 | 0 | 0 | 0 |
| gave up | 1 (M10) | 1 (M10) | 1 (M10) | 1 (M10) |
| tool calls (without `tools`) | 52 | 52 | 49 | 53 |
| calls per question | 1.73 | 1.73 | 1.63 | 1.77 |
| by tool | 43 query, 5 browse, 2 get, 2 overview | 42 query, 4 browse, 4 get, 2 overview | 40 query, 3 browse, 3 get, 1 scene, 2 overview | 41 query, 8 browse, 1 get, 1 scene, 2 overview |
| `needs_choice` answers | 8 | 6 | 7 | 9 |
| refusals / errors | 0 | 1 | 1 | 0 |
| bytes of tool output per question | 1,628 | 1,511 | 1,373 | 2,273 |
| about, in tokens (bytes / 4) | 407 | 378 | 343 | 568 |
| of which `source` + `semantic` blocks | not measured | 28% | 29% | 21% |
| `tools/list` + instructions, bytes (once) | 10,854 | 15,497 | 15,497 | 15,497 |
| wall per call, cold process: median / p90 / max ms | 281 / 487 / 537 | 873 / 1,139 / 1,208 | 382 / 559 / 601 | 1,055 / 1,263 / 1,365 |
| server's own time per call: median / p90 / max ms | not logged | 252 / 505 / 541 | 324 / 497 / 536 | 468 / 579 / 662 |

Read the timings with care: A and B ran at the same time, C beside two other participants, on a
shared machine. The wall figure includes starting a process per call; with `--vectors-model` that
is about 430 to 470 ms of model load on every call (the server prints it), which a long-lived
server pays once. The server's own time on the museum questions (a guess resolved against 5,563
concepts) is 420 to 540 ms, about what the whole cold call took before.

Per question (figures are the answers given; ✓ = the checked answer):

| Q | checked | A | B | C |
|---|---|---|---|---|
| M1 quicksilver | 1 | ✓ | ✓ | ✓ |
| M2 perspex | not in the vocabulary; acrylic 3, polymethyl methacrylate 1 | 3 as acrylic, said so | 1 as PMMA "or 3 if acrylic", said so | 3 as acrylic, said so |
| M3, M4, M5, M6, M7, M8 | 3, 2, 62, 3, 1, 6 | ✓ | ✓ (M8 read from the candidate's count, not run) | ✓ |
| M9 shade of red | 119 | ✓ | **2**, "looks low", medium | ✓ |
| M10 five most common materials | there is no top five: 459 terms tie at 2 records, 3,081 have 1 | could not answer | could not answer (and said the ties are why) | could not answer |
| M11 ash | wood 4, residue 3 | both, said so | both, said so | both, said so |
| M12 sacking | no such term; burlap 0, haircloth ("sackcloth") 1 | 1, low, "probably spurious" | best guess 0, low | 0, low |
| M13, M14 | 38, 0 | ✓ | ✓ | ✓ |
| M15 no colour | 667 | ✓ | **682**, medium, "assumes these two cover every coloured record" | ✓ |
| M16 ivory object | any of 5 | Object 1744, dark green ✓ | Object 1744, dark green ✓ | Object 1161, none ✓ |
| M17, M18, M20 | 1, 2, 4 | ✓ | ✓ | ✓ |
| M19 lime | calcium oxide 4, linden 2 | both, said so | both, said so | 4, named the other |
| C1 to C10 | as the first test | ✓ all | ✓ all | ✓ all |

## Against the first test's list of faults

1. *A list of alternatives substitutes silently.* **Fixed in effect.** All three reported that
   "perspex" matched nothing; A, B and C each got `no_match` / `other_match` or a `needs_choice`
   and none passed acrylic off as perspex.
2. *A parent and its child as a choice.* **Fixed in effect** where it arose: A's "colors" choice
   came with `contains` / `within` and A took the root (667).
3. *Facets only roll up.* The option is found and used (all three sent `"rollup": false`), and
   **M10 is still not answered by anyone**: see below. No better than before on the question it was
   added for, on this corpus.
4. *`get` ignores `fields`, links as bare ids.* **Fixed in effect.** C8 took 2 to 3 calls (4
   before); nobody needed a second query for names.
5. *Candidates for an unmatched term are noise.* **Not fixed by the vectors for the one case in the
   set.** C's bare "perspex" with the semantic channel on came back `unmatched` with perspiration,
   peroba, perfluoropolyether, pepper, persimmon, flyspeck, perlite, dispersant (label- and
   note-vector). Neither acrylic nor polymethyl methacrylate is in the list.
6. *Field names guessed by meaning miss.* Not exercised the same way: all three browsed the model's
   fields first (C1 took 2 to 4 calls, 3 before).
7. *Ontology advice where there is none.* **Fixed**: nobody sent `property` or `class`.
8. *No "field is empty" filter; boilerplate.* **Not fixed, and it cost an answer** (B's M15, below).
   `source` and `semantic` are a fifth to nearly a third of every byte returned.

What the semantic channel changed in the outcomes: nothing that can be shown. A and B (same model,
with and without) differ on M9 and M15, and both differences come from which word the model happened
to guess ("red colors"; "colors" rather than "colour"), not from a vector. In A's run every
candidate offered was `lexical`. It costs the model load per cold call and nothing else measurable.

## Wrong answers, and whose fault

No answer in any run was wrong and given as right. The two wrong figures, both B's, both hedged:

**M9, B answered 2 (119).** One call:

```
query {"model":"object","count_only":true,"where":{"concept":{"path":"colour","value":{"guess":"red"}}}}
→ {"count":2,"resolved_as":{…"slots":[{"guess":"red","id":"300126225","label":"red",
   "matched":"preferred label (declared+observed)",
   "path":"Colors > … > chromatic colors > red colors > red","records":2,…}]}}
```

B's report: "This is the rollup of 'red' and its narrower terms. The number looks low. I did not
check whether other red-ish terms sit outside the red-colours branch." The model ignored a signal
that was there (the path ends `red colors > red`) and misread the count as a roll-up of a family;
the server did not mislead, but it did not help either: the exact match resolved, so nothing said
that the term sits directly under a group named for it holding 119 records. A and C got 119 only
because they also tried "red colors". *Would have prevented it:* when a guess resolves to a term
whose parent's label contains the guess, give the parent in the slot (`"broader": {"id", "label":
"red colors", "records": 119}`); more generally always give the immediate broader term's record
count beside a resolved concept.

**M15, B answered 682 (667).** Three calls:

```
query {… "where":{"not":{"has_link":{"path":"colour"}}}}
→ error: 'colour' is a concept field (it takes a `concept` condition); this condition needs a
  link (resource-instance) field. Fields of Object that fit: none
query {… "where":{"not":{"concept":{"path":"colour","value":{"guess":"colour"}}}}}
→ needs_choice: color (115, "Colors > Color > color and color-related phenomena > color"),
                colors (1203, "Colors > Color > colors"); both matched on the alternative label "colour"
query {… "where":{"not":{"any":[{"concept":{…"value":"300080438"}},{"concept":{…"value":"300056130"}}]}}}
→ {"count":682}
```

B: "The result assumes these two cover every coloured record." They do not: 15 records carry a term
under the root `Color` outside both. The server did not lie, but it led here. The refusal names no
way to ask for "no value"; the guess "colour" is an alternative label of two terms and not of the
root, so the root (1333) was never offered, though both candidates' paths show it. A, who guessed
"colors", was offered all three with `contains` / `within` and took the root. *Would have prevented
it:* a condition for "has no value" / "has a value" on any field (`{"missing": {"path": F}}`), named
in the refusal of `has_link` on a non-link field; failing that, a field's root term offered whenever
every candidate of a choice sits under it.

**M10, everyone gave up.** Not wrong, but the feature added for it did not land:

```
query {"model":"object","limit":0,"facets":[{"concept":{"field":"material","limit":100,"rollup":false}}]}
→ {"count":2000,"facets":[{"buckets":[{"count":2,"id":"300015008","label":"Maroger medium"},
   {"count":2,"id":"300015012","label":"ink"}, … 100 buckets, every one "count":2 …],
   "counts":"own: records carrying exactly this term","facet":"material","more":3440}]}
```

The order is correct (count, then id) and the true answer is "there is no top five: 459 terms tie
at 2". A and C concluded the facet was sorted by id and suspected a bug ("the tool text says rollup
false gives 'the most common values', which the result does not bear out"); only B read it as ties.
The server gave a true answer in a shape that reads as a fault. *Would have prevented it:* say when
the cut falls inside a tie (`"tie_at_limit": {"count": 2, "terms": 459}`), and say the order
(`"order": "count, then id"`).

## Other server changes the transcripts argue for

Not implemented. No tool description or instruction text was found to be wrong, so none was changed.

- **A resolved term with no records.** `["sacking","burlap","hessian"]` resolves to burlap and
  runs; that burlap has 0 records is only in the `empty` block (C: "the resolver picked burlap
  without saying that burlap is empty"). Put `records: 0` beside `used` prominently, or prefer a
  candidate with records when the alternatives tie.
- **Homonyms.** Five questions stop on a two-way choice (acrylic, slate, ash, lime, vellum) and
  two participants read the answer off the candidates' `records` without running the id (B on M8,
  M11, M19; right each time, but unverified by a query). Nothing to fix in the resolution; a
  documented `{"any_of": [id, id]}` for "either sense" would save the second call.
- **`tools/list` grew by 43%** (10.9 → 15.5 kB, 22.6 kB with `--memory`): about 3,900 → 5,600
  tokens before the first question. `scene` and `remember` carry most of it.
- **`source` and `semantic` in every reply** (absolute layer paths, the same model note each time):
  a fifth to a third of the bytes. Once in `overview`, a snapshot id elsewhere, would do.
- **The format 8 city head is 107 MB where the format 7 one is 44 MB** for the same input and
  default flags. Not looked into here.

## Not verified

- One run per condition; the differences between A and B are single events.
- Haiku was run with vectors only; no fable re-run was made (the Agent tool's override was used to
  get a different model, as asked).
- The ground truth is the first test's SQL-checked answers carried over by replaying its calls on
  the new heads through the server (50 of 50 the same), plus a direct count over the input JSON for
  M10's distribution. No new SQL over the format 8 Parquet was written.
- Tokens are bytes / 4, not a tokenizer's count. Per-question call counts are the run's total over
  30; the participants batched calls and their own per-question counts are approximate.
- Timings were taken with other participants running.
