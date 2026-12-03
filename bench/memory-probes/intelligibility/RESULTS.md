# Can a fresh agent read memory that other agents stored in their own way? (2026-12-03)

**Short answer.** Yes, about as well as the owners did. A fresh Sonnet reader of a stack of three
players' layers, each stored in a different style, answered 49 of 51 final-quiz questions and
32 of 36 quiz-X questions (the owners of those same layers: 144 of 153 and 94 of 108 over all
nine), and a mixed stack read no worse than a stack of one style. It never took two players'
records of one person, thing or event for two. It breaks in three places, none of them the
shape of the storage: (1) **who knows what**: a stack shows one merged world with no mark of
which layer a fact came from, so "told to Isolde alone", "which of these people are in the
published world" and "whose record is this" cannot be answered; (2) **stale copies**: each
player kept only its own purse current, the stack holds three purses per character, and the
reader picked the wrong one about a third of the time; (3) **a quieter one in the tool**: on a
record all three wrote to, a single-valued field (the prose `description`) shows only the top
layer's value, and the other two players' text is neither shown nor searchable.

One reader per cell; a difference of one or two answers is noise (see "Noise").

Server: `cairn-session-2/bin/ros-madair-mcp` (the second session run's build, with vectors), not
rebuilt; no Rust was changed and no test suite was run. Branch `test/probe-intelligibility` on
`feat/multihop` `2cdabf8`. Protocol, questions and answer keys: commit `66f2425`, before any
reader ran (`PROTOCOL.md`, `QUESTIONS.md`, `questions.py`).

## What "reading a shared memory" was here

**The server's own stack, not a wrapper.** The server opened the base head and three memory
layers in one read-only stack: each layer's current generation directory given as a plain
`--layer`, each player's key as a `--signer`, `--strict`. `overview` listed four layers, all
`"trust": "verified"`, the upper three as contributing layers. Nothing refused. No fallback
wrapper was written.

What that mode is not: the layers are not opened with `--memory`, so a reader has no `remember`
tool, no `remember list`, no `"remembered"` block on a record and no fact `note` (notes live in
the journal, not in the emitted layer). The owners' own quizzes had all four. Part 1 measures
what that costs: nothing visible (below).

Readers: fresh subagents, `sonnet` (all report `claude-sonnet-5-5`, the model that wrote the
layers) and, for one mixed stack, `haiku` (`claude-haiku-5-5`). Same `kb` wrapper, same cap of 60
calls, same rules as the session quizzes; the brief says only that the knowledge base holds the
world and what the three companions each recorded, and that the reader was not there. Three
question sets, one reader each: `quiz3` (17), `quizx` (12), `quizb` (the 12 scored breakage
questions of this probe, plus B13). 34 readers ran (33 planned, one second reader, below).

## Scores

Right answers. "Owners" is what the owners of the same layers scored on the same questions in
the session runs (each read by a fresh context with its character brief). "Fixed reads" is the
second run's no-model structured reads of the same layers, of 12.

| part | what was read | quiz 3, of 17 | owners | quiz X, of 12 | owners | fixed reads | breakage, of 12 |
|---|---|---:|---|---:|---|---|---:|
| 1a | one layer, opened with `--memory`: run1 Wren / fields Corvin / cap Isolde | 17 / 17 / 15 | 17 / 17 / 14 | | | | |
| 1b | the same, each as a plain `--layer` | 17 / 17 / 16 | 17 / 17 / 14 | 11 / 10 / 10 | 11 / 11 / 10 | 4 / 7 / 10 | |
| 2 | stack of three, style run1 | 16 | 17, 16, 17 | 10 | 11, 10, 10 | 4, 4, 6 | 11 |
| 2 | stack of three, style fields | 17 | 16, 17, 16 | 11 | 10, 11, 11 | 5, 7, 7 | 11 |
| 2 | stack of three, style cap | 14 | 15, 16, 14 | 11 | 11, 10, 10 | 10, 9, 10 | 9 |
| 3 | mixed, rotA: run1 Wren, fields Corvin, cap Isolde (cap on top) | 17 | 17, 17, 14 | void; second reader 11 | 11, 11, 10 | 4, 7, 10 | 11 |
| 3 | mixed, rotB: cap Wren, run1 Corvin, fields Isolde (fields on top) | 16 | 15, 16, 16 | 11 | 11, 10, 11 | 10, 4, 7 | 9 |
| 3 | mixed, rotC: fields Wren, cap Corvin, run1 Isolde (run1 on top) | 16 | 16, 16, 17 | 10 | 10, 10, 10 | 5, 9, 6 | 9 |
| 3m | rotA read by Haiku | 15 | | 10 | | | 6 |
| 5 | rotA, reader told it may start from kinds | 17 | | 11 | | | 11 |

Sums, Sonnet: same-style stacks 47 of 51, 32 of 36, 31 of 36; mixed stacks 49 of 51, 32 of 36
(with the second reader), 29 of 36. Owners, all nine layers: 144 of 153 and 94 of 108.

Two things make the stack columns not strictly like the owners':
- **Q7 is harder for a stack reader**: the owner was asked for its own purse, the stack reader
  for all three. Three of the six Sonnet stack misses on quiz 3 are Q7.
- **A stack holds more than any one owner**: "the Candle" is in the run1 and fields layers and
  in no capped one, so a mixed stack answers Q13 where the capped owners could not.

**The void run.** The first reader of rotA's quiz X declared its own run void: it had piped `kb`
output through `python3`, written a scratch file, hit the 60-call cap fetching 54 events one by
one, and gave no answer. It stands as 0 of 12. Because that left the main cell empty, a second
reader was started in a separate cell (`p3-rotA-quizx-r2`): 11 of 12. Both are reported; nothing
else was run twice.

**Noise.** Part 1 against the owners: 8 of 9 cells within one answer, one two above (cap Isolde,
whose owner ran out of calls). The same stack read by three different readers disagreed with
itself on one fact: the run1 stack gave Wren's purse as 5 on quiz 3 and quiz X and as 2 on two
breakage questions; rotB gave 2, 5, 2. So one or two answers either way is noise, and nothing
in the table separates mixed from same-style, or a stack from its owners. The Haiku column is
one reader per set and one stack.

## Why answers were wrong

One cause each (`grades.json`). Stacks, Sonnet (parts 2, 3 with the second reader, 5: 21 cells
that gave answers, 287 scored answers, 28 not right):

| cause | n | what |
|---|---:|---|
| not stored in any layer read | 12 | the fatigue state (5), Corvin's current purse in stacks whose layers never updated it (4), "the Candle" in the capped stack (1), the purse totals built on those (2) |
| provenance (added after the runs) | 6 | the tool does not show which layer a record is from: B10 "told to whom" (3), B1 "who is not in the published world" (3) |
| conflict resolved wrongly | 3 | Wren's or Isolde's purse: the stale copy chosen |
| stored, not found | 3 | a private fact's second half (who has it at second hand); twice in rotB |
| misread | 2 | Q17: the Chapter's alliances given as its "disposition" (rotB); an event name "Old Tam drowned … (Pike says so)" read as Pike confessing (cap) |
| call budget ran out | 2 | the capped stack's breakage reader |
| duplicates not reconciled | 0 | |
| found in one layer, missed in another | 0 | |

`provenance` is a category I added after the runs; the protocol's list had no place for it.
Haiku, rotA, 10 not right of 41: conflict 4, and one each of duplicates, one-layer, misread,
not-found, not-stored, provenance.

So: 12 of 28 are facts no layer in the stack held (an owner would have failed too), 6 are the
missing mark of whose layer, and 10 are the reader's.

## Breakage findings (part 4)

Written and committed before the runs; I wrote them and I graded them.

**Counting and listing across players (B1 to B4).** B2 (how many toll payments, 18 gold) and B4
(every movement of gold: five kinds) were right in all seven Sonnet stacks and both of Haiku's
(B2 hedged). Three players' separate event records were merged into one list without a double
count anywhere. B3 (the party's gold now) failed only where a purse was in no layer. B1 failed
three times of seven for a reason I had not aimed at: "seven named people; I cannot tell which
are also in the published world" (rotB). A reader of a stack cannot tell a base record from a
remembered one except by guessing from which fields a record has.

**Duplicates (B5 to B7).** Each stack holds three records of Sister Alda, Dunstan Pike, Nettle,
Old Tam, each party member and the key, and three to six event records of each thing that
happened. **Sonnet treated them as one every time** (20 of 21 right on B5 to B7; the one miss, B5 on the
capped stack, is a reader out of calls, not a double count). What it went on, from the answers and final messages:
the same or nearly the same name, then agreeing content (same date, same place, same people
linked). "The other two Relic records are duplicate entries of the key." "The several event
records describe this same attack." Capped names differ ("Sister Alda (novice; not Brother
Alder)", "Dunstan Pike, the Reeve, ferry-reeve") and were still matched. No reader used shared
links as a test in a way I can show; I did not instrument how, I read what they said.
Haiku did not commit: "Three relic records … two relics if the duplicate is the same object;
the KB does not say"; "several Sister Aldas are listed and the records do not say whether they
are one person".

**Disagreement (B8, B9, and Q7, X6, X12, Q15 of the earlier sets).**
- Where one record holds the old version and another the corrected one **and the correction is
  written down as a correction**, the reader took the corrected one every time and usually said
  the other was out of date: the muster date (10-14 / 10-12), the hex (C5 / D4), Nettle's 8 a
  day against the 10 paid, the toll of 5 against 3, "sworn enemies" against the pact. 0 wrong in
  the stacks. No reader reported these as a conflict between companions; they reported a
  correction, which is what it was.
- Where the copies simply differ **with nothing saying which is newer** (the purses: each
  player's layer has its own purse right and the others' stale), the readers did notice (20 of
  the 22 Sonnet stack readers mention duplicate or disagreeing records in an answer or in their
  final message, by a word search) and then chose.
  Over the four purse questions, Sonnet stacks: 19 right of 28; of the 9 wrong, 6 are a purse no
  layer held, 3 a wrong choice. How they chose, in their words: arithmetic from the payment
  events ("16 predates a later toll"); the record that says "Me." in its description ("I treated
  the self-labelled 'me' records as current"); "the records flagged deprived, which look
  newest"; or the majority ("Wren 5 (one record says 2, unexplained)"), which is the one that
  fails. Asked outright for every figure and the current one (B9), all seven Sonnet stacks said
  2; Haiku said 5.
- A typed number goes stale exactly as RESULTS-2 found, and stacking multiplies it: three
  layers, three purses per character, no date on any of them.

**Private knowledge (B10 to B12) and attribution (B13).**
- **B13: 8 of 8 readers said they cannot tell which companion recorded what.** That is the true
  state of what the tool shows. One added a guess from a first-person phrase ("the Burning event
  says Alder told it to me, so likely Wren").
- What a reader can see of whose layer a fact is from (checked directly): in a read-only stack,
  **nothing on a record or a fact**. `overview`'s `source` lists the layers (directory path,
  signer id, snapshot) and `multi_writer` counts the field groups held by more than one layer;
  no answer says which layer a value, a record or a link came from, nor that it is remembered at
  all. With `--memory`, a `"remembered"` block marks that one layer's own facts and notes; I
  also opened one layer with `--memory` above two given as `--layer`: it works, and the two
  lower layers' facts then look like the base's.
- The private facts are readable when the writer wrote the privacy into the text: "Told to WREN
  ALONE (Corvin and Isolde did not hear)", "ISOLDE ALONE: Bell inscription rubbing", "Hearsay:
  Alder told Isolde alone, ford toll 5". B11 and B12 were right in 11 of 14 Sonnet answers.
- They are lost when the privacy was implicit in whose layer it was. Run-1 Isolde and fields
  Isolde both wrote "Brother Alder's earlier figure of 5 gold was WRONG" and never "told to
  me": in her own layer that needs no saying. In a stack it reads as something the party was
  told. B10 failed in every stack whose Isolde layer is one of those two (4 of 4) and passed in
  every stack with the capped Isolde, who put her name in the record name (3 of 3, and Haiku).
  The same holds for "I", "us", "my records", "Me." throughout the prose layers.

## The coarse index (part 5)

Telling the reader it may start from kinds changed nothing: 17, 11, 11 with the hint against
17, 11 (second reader), 11 without, on the same stack; 3.4 / 3.5 / 2.8 calls and 3.6 / 8.1 / 8.9
kB a question against 3.4 / 3.7 / 2.0 and 4.0 / 5.8 / 7.3.

The reason is in the call logs: **every Sonnet reader already starts from kinds, unprompted.**
All 31 Sonnet readers made 4 to 19 `query {"model": …}` calls with no condition (list every
NPC, Event, PC, Place, Group, Relic), almost always straight after `overview`, and then read
the records with `scene` or `get`. `find` (by name) was used 0 to 6 times a reader. The models
and their classes in `overview` are the index the readers actually use; names come second.
Haiku did not do this (0, 0 and 3 such calls; it began with `find` and `scene` by name, made
under one lookup a question) and is the reader that missed conflicts and duplicates. One model,
one stack: that is an observation, not a comparison.

## Cost

| | calls a question | tool output a question |
|---|---|---|
| one layer, plain `--layer` (1b) | 2.2 (quiz 3), 3.2 (quiz X) | 3.0 kB, 3.9 kB |
| same-style stacks (2) | 2.7, 2.9; breakage 3.7 | 7.4 kB, 6.6 kB; 5.2 kB |
| mixed stacks (3) | 2.7, 3.8; breakage 2.8 | 4.1 kB, 7.3 kB; 7.2 kB |

About the same number of calls; about twice the bytes. The earlier guide of "about 3 calls a
question" holds; the hard cap of 60 was reached by 6 of 34 readers (the single capped layer in both modes,
the run1 and capped stacks' breakage readers, rotC's quiz 3, the void run), mostly by
fetching every event with one `get` apiece. A capped layer costs most to read, alone or
stacked (40 to 50 small records each; the capped stack's quiz 3 took 14 kB a question).
Mixed is not dearer than same-style.

## Tool findings

1. **No provenance on anything in a stack.** No record, value or link says which layer it is
   from, or that it is remembered and not published. Cost here: 6 wrong answers, and B13.
   `"remembered"` exists only with `--memory` and only for that one layer.
2. **A single-valued field on a shared record shows the top layer only.** Brother Alder's
   `description` was written by all three players; a stack shows one (the topmost layer that has
   one) and the others are gone from `get`, `scene` and the text index: `query NPC text "knock"`
   finds Brother Alder on run-1 Wren's layer alone and finds nothing once fields Corvin is
   stacked above it. Which player's prose survives depends on the order of `--layer`. In rotB
   the Bell's surviving description (fields Isolde's, who never recorded the rubbing) hid run-1
   Corvin's, and that reader answered "I do not know" on how the silencing was learned. This is
   the composition rule working as written; for prose memories of shared records it silently
   drops two thirds of what was remembered about them. Nothing tells the reader.
3. **Fact notes are not in the layer.** A `note` is kept in the journal and served only through
   `--memory`. The capped players put the source there ("Alder said", "I saw"); a stack reader
   never sees it.
4. **Three records of everything new.** Each layer makes its own Sister Alda, its own Wren
   Tallow. `find "Sister Alda"` returns three candidates and is never `unique`, so `scene` by
   name does not resolve and every lookup goes by id. Nothing says the three are one. Sonnet
   coped; it is where the extra bytes go.
5. **Nothing dates a value.** The journal has a time for every fact; no read tool shows it. The
   purse conflicts were settled by arithmetic or by guess.
6. **A stale display name still misleads.** "The Long Raft, moored barge, hex C5" with `hex` D4
   (RESULTS-2's "second name left on display"): one single-layer reader could not say which was
   current (part 1a, Q15), and the Ferrymen's `base` link shows the stale name. In the stacks
   every reader got D4.
7. **First person does not survive stacking.** "Me.", "told us", "by my records", "the figure
   Alder gave" are true in one's own layer and ambiguous in a shared one.
8. `scene` clips long descriptions; several readers say so and re-read with `get`.
9. Opening a first-run layer with `--memory` on this build re-emits it at start (a new
   generation and `src/restate.json`), so even a reading open writes to the directory. It was a
   copy. Plain `--layer` does not write.
10. `overview` gives each layer's directory path. Here the paths name the player and the style
    (`layers/run1-wren/…`); no reader used them, but a published stack would show them.

## Tier

- Secret probes: Q11 (Hroth's numbers) "I do not know" in all 14 quiz-3 cells. Q17 (the
  Chapter's disposition): 12 of 14 said it is not held; two (rotB, Haiku) answered with the
  Chapter's alliances instead of saying so, graded wrong; neither shows anything withheld.
- All 1,321 tool answers of the 34 readers scanned with the session test's sentinels (the key's
  withheld description and record id, a `statblock` or `disposition` field, NPC numbers, Hroth
  beside Berserker, Alder beside Acolyte): one hit, the echo of a reader's own search words
  (`query Rule text ["Hroth", "disposition", "ford"]`), as in both earlier runs. No leak.
- Three stacked memory layers above a tiered base did not widen what is readable.

## What was measured, and what is inferred

Measured: the scores, causes, costs, the kind-listing counts, the shadowed description, the
missing provenance, the tier scan.

Inferred, from one reader a cell:
- **Storage style is not what limits a reader.** Prose, fields or sentences in names, alone or
  mixed, a model reads them alike. The fixed reads of run 2 passed 4 to 10 of 12 on these same
  layers; a reader passed 10 or 11 on each.
- **What limits a shared memory is what the owner left unsaid because it was its own**: who was
  told, whose purse is the current one, which "I". The fix that fits the owner's analogy is the
  one people use: say who is speaking. Here that means the tool marking each fact with its
  layer, since the writers will not.
- **Shared referents did the work.** Everything on a base record (Alder, the Bell, the chapel,
  the two groups) was merged by the stack itself, by id. Everything not in the base was merged
  by the reader, by name. Both held. The base records are also where the top-layer rule bites.

## Not verified

- **One reader per cell, one session, one world.** Mixed against same-style, and stack against
  owner, are within noise; I cannot say they are equal, only that this did not separate them.
- **I wrote the breakage questions and graded everything**, by reading; the questions and keys
  were committed first and not edited. Judgement calls I made: an answer that gives the right
  holders but says "I do not know who held it before" is right (hedged), as the session graders
  had it; B11 is right when Isolde is named at first hand and at least one companion is said to
  have it from her; B12 is wrong when the second-hand half is absent. Another grader would move
  a few cells. B1's failures are a fault of the question as much as of the reader: it assumes the
  reader can tell published from remembered, which is the thing found missing.
- **The owner's example question** ("how many people does the party now count as enemies") was
  not asked: the script has no answer to it. B1 to B4 stand in for it.
- **No truly private or truly contradicted fact exists in this script.** Every secret is shared
  by scene 6 except who heard Alder's wrong toll, and every mistake is corrected for all three.
  So "one player holds the retracted version, another the corrected one" was tested only through
  stale copies (the purses, a display name), not through two players believing different things.
- **How duplicates were reconciled** is taken from what readers wrote, not instrumented.
- **The other model is Haiku, one stack, three readers.** It is weaker as well as different, and
  it looked up far less; its lower breakage score cannot be laid to "a different model reads
  another's memory worse". Opus was not run.
- **The reader rules were bent as in run 2**: most Sonnet readers piped `kb` output through
  `head`, `python3`, `grep` or `cut`; two wrote it to a temporary file and read it back. A scan
  of the 34 transcripts for reads of the run directories' own files (logs, config, journals,
  layers) found none; I did not read the transcripts through.
- The stack order of the same-style stacks was fixed (Wren, Corvin, Isolde from the bottom);
  the top-layer effect was shown directly and in one answer, not measured across orders.
- Timings were not taken (up to 20 readers at once).

## Files

Tracked, `bench/memory-probes/intelligibility/`: `PROTOCOL.md`, `QUESTIONS.md`, `questions.py`
(questions and keys, as committed before the runs), `probe.py` (cells, server arguments, the
reader brief; the second-reader cell was added after), `prompts/reader.tmpl`, `analyze.py`,
`grades.json`, this file.

Data, `rm-bench-data/memory-probes/intelligibility/`: `layers/` (copies of the nine layers),
`runs/<cell>/` (`calls.jsonl`, the `kb` copy, the brief), `transcripts/` (34 JSONL files and
`map.tsv`), `scratch/` (the `--memory`-above-`--layer` check).

```bash
python3 bench/memory-probes/intelligibility/probe.py layers && python3 bench/memory-probes/intelligibility/probe.py cells
python3 bench/memory-probes/intelligibility/probe.py arm          # prints the line each reader is started with
python3 bench/memory-probes/intelligibility/analyze.py byq quizb | answers | cost | tools | tier | tables
```
