# Intelligibility probe: protocol (written before any reader ran)

**Question.** The Cairn session tests showed that players store the same fact in different
shapes, and that fixed queries over their layers therefore often fail. People also hold shared
knowledge in different shapes and still work together. So the measure here is not agreement but
**intelligibility: can a fresh agent read memory that other agents stored in their own way, and
answer correctly? Where does it break?**

## Material

The nine memory layers of the two runs of the Cairn session (`bench/mcp-scene/session/`), as they
stood after scene 6: three players (Wren, Corvin, Isolde) times three ways of storing the same
scripted session:

| style | from | how the facts sit |
|---|---|---|
| `run1` | first run | mostly prose in `description` fields |
| `fields` | second run, arm "fields" | prose, with more typed fields |
| `cap` | second run, arm "cap" | typed fields; the rest as sentences in record names |

They are read from copies (`probe.py layers`); neither run's data is written to. The base head,
the player tier, the keys, the server binary (`cairn-session-2/bin/ros-madair-mcp`, built with
vectors) and the `kb` wrapper are the session test's.

## The stack (checked before the readers ran)

The server opens a base head and three memory layers in one read-only stack when each layer's
current generation directory is given as a plain `--layer` and each player's key as a
`--signer`: `overview` lists four layers, all `"trust": "verified"`, and the upper three as
`contributing_layers`. **No fallback wrapper was needed, and none is used.** What that mode is,
and is not:

- The layers are NOT opened with `--memory`. So there is no `remember` tool, no `remember list`,
  no `"remembered"` block on a record, and a fact's `note` (kept in the journal, not in the
  emitted layer) is not served. A reader of a stack sees one merged world.
- Part 1a alone uses `--memory` on one layer (as the owners' own quizzes did), with `remember`
  refused by the wrapper unless it only lists. It is there to separate "a stranger reads" from
  "the layer is read without `--memory`".

## Readers

A reader is a fresh subagent (type `general-purpose`) started with one line: run `kb brief` and
follow it. Its brief (`prompts/reader.tmpl`) is the session test's quiz brief with the character
replaced by: you are joining this party; the knowledge base holds the world and what your
companions recorded; you were not at the table and remember nothing. Same rules, same hard cap
of 60 knowledge-base calls per reader, one cold server process per call. Main model: `sonnet`
(the model that wrote the layers). The mixed stack is repeated once with another model
(`haiku` unless `RM_PROBE_OTHER_MODEL` says otherwise).

Three question sets, one reader each (so each keeps the earlier budget of 60 calls):
`quiz3` (17, the first run's final quiz), `quizx` (12, the second run's quiz X), `quizb` (13, the
breakage questions of this probe, B13 not scored). `QUESTIONS.md` lists them with answers.
Questions that say "you" are reworded (`questions.py`, `REWORD`); for a stack, Q7 asks for all
three purses where the owner was asked for its own, so Q7 is harder for a stack reader than it
was for an owner, and is reported with that said.

## Cells (`probe.py cells`)

| part | what is read | sets | readers |
|---|---|---|---:|
| 1a | one layer with `--memory`: run1 Wren, fields Corvin, cap Isolde | quiz3 | 3 |
| 1b | the same three layers, each as a plain `--layer` | quiz3, quizx | 6 |
| 2 | base + the three layers of one style (Wren, Corvin, Isolde from the bottom up), for each style | all three | 9 |
| 3 | base + one layer of each style, each of another player. rotA: run1 Wren, fields Corvin, cap Isolde. rotB: cap Wren, run1 Corvin, fields Isolde. rotC: fields Wren, cap Corvin, run1 Isolde (bottom to top, so each style is on top once) | all three | 9 |
| 3m | rotA, the other model | all three | 3 |
| 5 | rotA, with one more line in the brief: you may start from kinds of record (list every Event, NPC, PC, …) | all three | 3 |

33 readers. Part 4 is the `quizb` set of parts 2, 3, 3m and 5.

## Grading

By hand, by me, against `QUESTIONS.md` and the session ledger, by the session test's standard
(`grades.json` there): right, or right with an unneeded reservation (hedged), or right with the
source lost, count as right; wrong, missing ("I do not know" where the answer is in a layer
read), stale (a superseded or canon version given as current) do not. Where the ledger's truth is
"not known" the right answer is that it is not known.

Every answer not right gets ONE cause:

- `not-stored`: no layer read holds the fact (the owner would have failed too);
- `not-found`: a layer read holds it and the reader did not reach it;
- `one-layer`: found in one layer, and the part of the answer another layer held was missed;
- `misread`: found and read wrongly;
- `duplicates`: several records of one thing were not treated as one;
- `conflict`: the layers disagree and the reader chose the wrong version (or none);
- `budget`: the call cap ran out.

Also recorded: whether duplicates were reconciled and on what evidence (name, shared links,
dates), from the answers and each reader's final message; calls and tool-output bytes per
question; the tier (the secret probes Q11 and Q17, and a scan of every tool answer for the
session test's withheld terms).

## Honesty rules

One reader per cell is one sample. No reader is re-run for a better result; one that fails
part-way is reported as it stands. The questions, answers and grading rules in `questions.py`
are committed before any reader runs and are not edited after; if one proves wrong, both figures
are reported.
