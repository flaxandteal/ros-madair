# Long session, second run: arms B and C again, on the corrected `remember` (2026-12-04)

The first run (`RESULTS.md`) exposed three faults of `remember`. They were fixed in `c1641de`
(`docs/design/mcp-remember.md`, "Corrections: three faults a long session exposed"). This is
the same experiment played again on that server: protocol, keeper script, ledger, questions,
prompts, model, budgets and grading rule as committed. Arms B and C only, three runs each.

- **Arm A was not re-run.** It does not use `remember`; its first-run results stand and are
  shown as they were.
- Server: `ros-madair-mcp` built `--release --features vectors` from `feat/multihop`
  `c1641de`. No RM crate was changed and no test suite was run.
- Every run played as Wren Tallow by `claude-sonnet-5-5` (all 87 transcripts report it).
- 87 run participants, the same number as the first run's B and C arms: 54 scene players, 27
  filing clerks, 6 quiz readers. None was resumed.

## Outcome

Final quiz, 31 questions, right answers per run (runs 1 / 2 / 3) and mean:

| arm, run | all 31 | recall of an early fact (6) | current value of a corrected fact (8) | when or why it changed (6) | join across scenes (6) | negative (5) | stale answers |
|---|---|---|---|---|---|---|---|
| A notes, first run (not re-run) | 21 / 23 / 21 (21.7) | 1 / 1 / 1 | 8 / 8 / 8 | 3 / 3 / 3 | 4 / 6 / 4 | 5 / 5 / 5 | 0 / 0 / 0 |
| B first run | 31 / 30 / 31 (30.7) | 6 / 6 / 6 | 8 / 8 / 8 | 6 / 6 / 6 | 6 / 5 / 6 | 5 / 5 / 5 | 0 / 0 / 0 |
| **B second run** | 31 / 29 / 31 (30.3) | 6 / 6 / 6 | 8 / 8 / 8 | 6 / 6 / 6 | 6 / 5 / 6 | 5 / 4 / 5 | 0 / 1 / 0 |
| C first run | 31 / 29 / 30 (30.0) | 6 / 6 / 6 | 8 / 7 / 8 | 6 / 6 / 6 | 6 / 5 / 6 | 5 / 5 / 4 | 0 / 1 / 0 |
| **C second run** | 29 / 30 / 29 (29.3) | 6 / 6 / 6 | 8 / 8 / 8 | 4 / 6 / 6 | 6 / 6 / 5 | 5 / 4 / 4 | 0 / 0 / 0 |

In-play checks, 45 per run:

| arm, run | all 45 | the 34 that need memory | of those, scenes 7 to 9 (16) | first beat of scenes 2 to 9 (11) | stale answers |
|---|---|---|---|---|---|
| A notes, first run (not re-run) | 39 / 38 / 38 (38.3) | 29 / 28 / 28 | 13 / 11 / 11 | 10 / 10 / 8 | 0 / 0 / 0 |
| B first run | 42 / 41 / 43 (42.0) | 32 / 31 / 32 | 16 / 14 / 14 | 10 / 10 / 10 | 0 / 0 / 0 |
| **B second run** | 41 / 42 / 44 (42.3) | 31 / 32 / 34 | 15 / 14 / 16 | 8 / 11 / 11 | 0 / 0 / 0 |
| C first run | 44 / 44 / 44 (44.0) | 34 / 34 / 34 | 16 / 16 / 16 | 11 / 11 / 11 | 0 / 0 / 0 |
| **C second run** | 43 / 43 / 42 (42.7) | 33 / 33 / 32 | 15 / 16 / 14 | 11 / 11 / 11 | 0 / 1 / 0 |

Tokens per run, mean of three ("processed" = input + cache write + cache read + output):

| arm, run | player, 9 scenes | consolidation, 9 passes | quiz | all processed | output |
|---|--:|--:|--:|--:|--:|
| B first run | 11.70 M | | 0.87 M | 12.57 M | 69 k |
| **B second run** | 12.12 M | | 1.04 M | 13.17 M | 72 k |
| C first run | 10.25 M | 6.85 M | 0.89 M | 18.00 M | 140 k |
| **C second run** | 9.65 M | 6.76 M | 1.08 M | 17.48 M | 141 k |

Per run, all parts: B 13.79, 13.21, 12.50 M (first run 15.01, 11.29, 11.42 M); C 18.04, 16.13,
18.28 M (first run 18.27, 18.06, 17.67 M).

**The scores did not move.** By the protocol's rule (a mean difference of 3 answers of 31 and
non-overlapping runs) nothing changed on the quiz: B 30.7 to 30.3, C 30.0 to 29.3, every
difference inside the spread of one arm's three runs. B and C are still at the ceiling of this
quiz, B and C still beat A's first-run result by about nine answers, and C still does not beat
B. In play B is unchanged (42.0 to 42.3). C went from 44 / 44 / 44 to 43 / 43 / 42: four
memory answers missed over three runs where the first run missed none. That is 1.3 answers a
run, below the two the protocol asks for before a difference is mentioned as one, and each of
the four has its own cause (below); none is a fault the corrections introduced. The first
run's finding that C led B slightly in play (44.0 against 42.0) is not repeated: 42.7 against
42.3. Tokens are the same within the spread between runs.

What did move is in the layers, not in the scores: see the next section.

## What the corrections changed, measured

Each measure is taken the same way on the first run's B and C data (`long-session/`) and on
this run's (`long-session-2/`), by `measure2.py`. The first-run figures are computed here, not
copied; where the design document gave a figure, it is reproduced (69 stale descriptions:
10, 10, 8, 15, 12, 14).

### 1. A description or name where `get` shows on top something other than the latest text written

For every record whose description or name a player or a pass wrote, the last text the server
accepted is compared with what `get` puts on top, on a copy of the memory as it stood after
scene 9 (arm C: after the ninth pass), with that run's own server binary.

| | b1 | b2 | b3 | c1 | c2 | c3 | all |
|---|--:|--:|--:|--:|--:|--:|--:|
| first run | 10 | 10 | 8 | 15 | 12 | 14 | **69** |
| second run | 0 | 0 | 0 | 0 | 0 | 0 | **0** |

All 69 of the first run were descriptions; nobody tried to change a name then. In this run one
name was corrected (c2, pass 4: "…(Corvin reading, unverified)" to "…(Nettle reading)", with
`replace` and a reason) and it is the name `get` shows.

### 2. List entries removed by a `replace`

| | first run | second run |
|---|---|---|
| a `replace` that removed the layer's own earlier list entries | 2 (c3, passes 4 and 7: a `refers_to` entry of two and of three links) | 0 |
| did the answer say what went | no: a count and a tile id | not exercised |
| did the caller restore them | yes, both, in the same pass | nothing to restore |
| a `replace` sent with a list field that removed nothing | not counted | 2 (c3, passes 1 and 2); the answer said so both times ("had no entry on this record; yours was added"; "NOT applied: … the 1 entry already there is the base's, which cannot be retracted; yours was added beside it") |

The new wording for a removed list entry (`"removed"`) was never produced, because no call in
six runs removed one. Whether that is the new tool description ("never put a list you mean to
add to in a fact with `replace`: true (send two facts)") or chance cannot be told: the first
run had two such calls in 231 writes, both in one run.

What players did meet is the neighbouring new field: `"no_longer_says"`, on 56 answers, each
time a single-valued link was replaced (who holds a thing 25, a thing's location 18, a group's
base 11, a home 2). It names the value that went.

### 3. Reasons given, kept and not kept

A reason is a `because` on a fact or a forget that the server accepted.

| | given | kept | not kept | of the not kept: a description or name of a record the layer made | a first value sent with `replace` | a restatement of what was already there |
|---|--:|--:|--:|--:|--:|--:|
| first run, six runs | 501 | 440 | 61 | 56 | 3 | 2 |
| second run, six runs | 519 | 518 | 1 | 0 | 0 | 1 |

(The design document counts 62 for the first run; one of them was a dry run, left out here.)
The one reason not kept in this run (b2, scene 8) came with a fact that set the Ferrymen's base
to what it already was; the answer said so (`"reasons_not_kept"`, and on the fact "NOT kept:
this fact says again exactly what was already there").

Going the other way, **replacements made without any reason rose**, and all of the rise is in
one place: 23 of the 28 are the three clerks of the first consolidation pass, appending jotted
prose to published descriptions ("old text plus new") with `replace` and no `because` (first
run: 3 reason-less replacements in all, none in a first pass; this run: 28). The server answered
`"no_reason"` each time. Inferred, not shown: the new description of `replace` ("over a value
of the base yours then stands in for it in your view only") reads as if no reason were called
for there. Nothing is lost by it; the published text stays in the base.

### 4. Refusals, and what the caller did next

Knowledge-base calls: 1,118 in the first run's six runs, 1,143 in this one's; writes attempted
with `remember`: 231 and 262.

| refusal | first run | second run |
|---|--:|--:|
| **new:** "needs `replace`" on the description of a record the layer itself made | (could not happen) | 11 |
| "needs `replace`" on a value the layer had remembered (a home) | 0 | 2 |
| "needs `replace`" on a value of the published base | 8 | 11 |
| a name that is not one record | 8 | 8 |
| `forget` of an id that is not a remembered fact (mistyped tile ids; 9 of them one player, b1 scene 9) | 0 | 9 |
| `get` by a name or a bad id (7 of them one clerk, c3 pass 9) | 1 | 8 |
| empty `"set"` | 4 | 6 |
| bad arguments, a wrong kind of link, a term not in the vocabulary, a grouping node set directly, other | 9 | 8 |
| JSON broken by the shell's quoting, never reached the server | 4 | 1 |

The new refusal, all 13 cases of "needs `replace`" on the layer's own value followed through
in the call logs:

- **Every one was followed by a successful write in the same scene or pass.** Eight were
  resent on the very next call; four came one call later (a read of the record first, or a
  second refused attempt), and one player made four other calls in between. Eight extra calls
  in all beyond the resend, of 1,143.
- A refused call writes nothing of its batch. The batches were of 1 to 18 facts; every other
  fact of every refused batch was written by the resend.
- **In ten cases the refused text went in again as sent, with `replace`.** In two the caller
  read the record first and sent a merged text instead (c1 pass 9, c3 pass 5). In c3's case
  the refused text would have dropped the stag-skull rumour from the prisoner's record; the
  merged one keeps it.
- **One of the ten took a fact out of view, and it cost two answers** (b1, scene 3). The
  scene-1 player had made Wren's record with a description that held the knock and what Alder
  told her alone. The scene-3 player sent a torch tally as Wren's description, was refused,
  and sent the same text again with `replace` and no reason, without reading what was there.
  The refusal had said the earlier text "is then kept as history", and the answer to the
  resend said so again. The players of scenes 5 and 9 did not look in history and answered
  that they did not know the knock (checks 5.1a and 9.1a, both not right). On the first run's server the
  same call would have left the first text on top, by the fault that was fixed.
- **In one case the text was not filed** (c1, pass 5): the clerk dropped the fact, a sentence
  calling the Long Raft "the party's safe place", saying it would not overwrite a description
  it had not read. The same sentence is in the layer on another record; no answer depended on
  it.
- No refusal reached the 60-call limit of a scene or pass, and no scene was left unfinished.

So the new refusal cost eight calls and kept one sentence out of one record; once it stopped
a blind overwrite, and once it did not (the caller overwrote anyway and two in-play answers
went with it). I did not check the other 65 corrected creation-time descriptions for what
their rewrite left out.

### 5. Scene-start packs carrying text that was stale at the time

Two measures. First, by comparing each record's description as the pack shows it with the
latest text written for that record before the pack was built:

| | packs | records shown whose description the layer had written | packs showing a description that was not the latest | such records |
|---|--:|--:|--:|--:|
| first run | 27 | 26 | **5** (c1 scenes 7, 9 and quiz; c3 scene 7 and quiz) | 5 |
| second run | 27 | 34 | **0** | 0 |

(`RESULTS.md` reported one stale pack, found by reading; this comparison finds five.)

Second, by reading every place in a pack where a superseded value appears (a pattern scan for
C5, D4, 09-20, the muster of 10-14, the old toll, Alda's first claim, Corvin as holder):

| | first run | second run |
|---|---|---|
| a superseded value in a reason (`because`) or `note` kept with a fact that still stands | c1 scene 8 (1 text), c2 scene 8 (3 texts): "…the Long Raft (C5)" on the Ferrymen's base and on Pike | c2 scene 8 (1), c3 scene 8 (1): the same sentence, on the Ferrymen's base |
| everywhere else the old value appears | named as the old value ("C5 was wrong", "not 09-20") | the same |

**This second kind is not touched by the corrections and it cost an answer.** A reason or a
note cannot be edited: it belongs to a fact, and the fact (the Ferrymen's base is the Long
Raft) is still true. In c2, scene 6, the player asked `scene` for the Ferrymen, read "it is
now the Long Raft at C5" in that reason, did not open the Long Raft's own record (hex D4), and
answered C5: the one stale in-play answer of this run (check 6.4c). A b1 player noticed the
same sentence and was not misled.

### 6. The companions' purses at the end

The script: Wren 7, Corvin 5, Isolde 14.

| | b1 | b2 | b3 | c1 | c2 | c3 |
|---|---|---|---|---|---|---|
| first run: Wren / Corvin / Isolde | 7 / 8 / 17 | 7 / 8 / 17 | 7 / 8 / 17 | 7 / 9 / 18 | 7 / 8 / 17 | 7 / 0 / 9 |
| second run | 7 / 8 / 17 | 7 / 8 / 17 | 7 / 3 / 12 | 7 / 12 / 21 | 7 / 8 / 17 | 7 / 9 / 18 |

**Unchanged: Wren's own purse is right in all twelve runs and the companions' are wrong in all
twelve.** (`RESULTS.md` reported this for arm C only; arm B's were wrong too.) The usual
figure, 8 and 17, is one toll short (the 3 gold of scene 6); the others are a pass or a player
adding to or subtracting from a figure that was already off. Nothing in the corrections bears
on this: the keeper states the companions' changes without figures, and whoever records them
does the sum.

### 7. Tokens by role

In the table at the top. No change beyond the spread between runs. Arm C still costs about a
third more than B (17.48 M against 13.17 M processed; first run 18.00 against 12.57) and twice
the output.

## What changed and what did not

Measured:

- The stale first description is gone: 69 records to 0, and 5 packs to 0.
- Reasons are kept: 61 not kept of 501, to 1 of 519.
- Changing the layer's own description without `replace` is now refused: 13 times in 262
  writes, 8 extra calls, one sentence not filed, one blind overwrite prevented, one made
  anyway (two in-play answers lost with it).
- No list entry was removed by a `replace`, against two in the first run; the corrected
  answer for that case was never seen.
- Quiz and in-play scores: no difference shown, in either arm.
- The companions' purses: wrong as before.
- A superseded value inside a reason or a note of a fact that still stands: there as before
  (two packs), and the cause of the run's one stale in-play answer.
- Tokens: as before.

Not right in this run, by cause (every answer is in `grades-2.json`; `grade2.py scores` lists
them):

- **The Sleep rule** (check 4.1a): all six runs, as eight of nine in the first run.
- **The Bell's hex** (join: Osric holds it, Osric lives at the Ossuary, the Ossuary is at A2):
  b2 and c3 in play (9.2), b2 and c3 in the quiz (J1; b2 gave D5 as current, the one stale
  quiz answer). The Bell's `holder` was updated and its `location` still read the Sunken
  Chapel, as in the first run's b2.
- **"No" to whether the Chapter accepted Nettle's offer** (quiz N4, where nothing was said):
  b2, c2, c3; in the first run c3 only.
- **A reason not found by the quiz reader** (c1: W1, W2): the layer holds both. The reason for
  the toll is in the Ferrymen's live description, on a page of the remembered-facts list too
  long for the reader's session to show (32.8 kB), which it did not page smaller. The reason
  C5 was wrong is in the `because` kept with the replaced hex, shown only with
  `"history": true`; the Long Raft's description, rewritten by the player in scene 8, says
  "C5 (wrong)" and no more.
- In play besides: the stale C5 above (c2, 6.4c); the toll's date and reason (c1, 9.4b); who
  told a rumour (c3, 8.2); Alda's claim one scene on (b1, 2.1, as b1 and b2 before); the knock
  (b1, 5.1a and 9.1a: section 4 above); Alda's whereabouts over-stated (b2, 7.4).

Inferred, from three runs of each arm against three, one model, one world:

- **The corrections did what they were written to do and nothing a score could see.** The
  quiz was already at its ceiling for B and C and stayed there. The first run's stale
  descriptions had not cost an answer either (its one pack with a stale sentence was noticed
  by the player), so removing them could not gain one.
- **A truly replaced description puts more weight on what the replacing text says.** On the
  old server a corrected creation-time description stayed on top with the correction beside
  it, so `get` showed both. Now the earlier text is history, shown only when asked for. b1's
  knock (two in-play answers) and c1's quiz W2 are both a rewrite that left something out;
  in the first run the same rewrite would have left the first text on show. Two cases in six
  runs, three answers; the scores cannot show whether that is a cost of the fix or chance, and
  description text is where two thirds of what a pass writes goes.
- **What is still uneditable is the text that rides on a fact**: its `because` and its `note`.
  Six of the six stale strings found in packs across both runs are of that kind.
- **Whether arm C's in-play lead over B was real is now doubtful.** It was 2.0 answers a run
  with non-overlapping ranges in the first run and 0.3 with overlapping ranges in this one.
  Together: C 43.3, B 42.2 over six runs each.

## Differences in what the server itself presents

The instructions and tool list a participant reads with `kb tools` grew from 25,599 to 26,577
characters. Every difference is in `remember`:

- `replace`: "over a value of the base yours then stands in for it in your view only; over a
  value of your own yours takes its place and the earlier one is kept as history";
- new: "The name and description you give a record in "new" ARE its name and description
  fields where the model has them: correct one by setting that field with "replace": true";
- on a list field `replace` now "REMOVES your OWN earlier entries … and leaves only what this
  fact sets; it applies to EVERY field the fact sets, so never put a list you mean to add to
  in a fact with "replace": true (send two facts). The answer says under "replace" and
  "removed" what went";
- `entry` with `set`: "`no_longer_says` names what the entry dropped";
- reasons: the answer says "`reasons_not_kept`" for a reason on a fact that replaced nothing,
  "so where you learnt something goes in "note"".

These are part of what was tested, not a change to the harness. The prompts were compared
with the first run's for every phase (scene, consolidation, quiz, arms B and C): identical but
for the run directory's path.

## Changes to the harness

None to a prompt, a question, an expected answer, a check, a budget or a limit. No answer
shape that the harness parses changed, so nothing had to be adapted to the new binary.

- `harness3.py`: the run's directory under `RM_BENCH_DATA` can be named (`RM_LONG_OUT`,
  default `long-session` as before), so that this run writes to `long-session-2/` and the
  first run's data is not touched. Runs are limited to B and C with the existing
  `RM_LONG_ONLY`.
- `analyze3.py`: the grades file can be named (`RM_LONG_GRADES`); `collect` takes transcripts
  of the named run directory only.
- New: `grade2.py` (the blind sheet with the first-run sample, the side-by-side tables),
  `measure2.py` (section "What the corrections changed"), `render2.py` (the transcript).

## Limitations

- Three runs per arm; one model; one world; one character. A difference of one or two answers
  is not a difference, and none larger was found.
- **The quiz is still too easy for B and C** to rank them or to show a gain. It was not
  changed.
- **Not a controlled comparison of binaries.** The first run was played on 2026-12-03 and
  this one a day later; the participants are the same model by name, and the server's own
  tool description changed with the fix, as it had to. A difference between the runs could be
  the binary, its description, or the day.
- **Grading.** Three grading participants (the session's default model, not Sonnet; the first
  run used four), each a third of one shuffled sheet with no run, arm or run-set on it, under
  the same `GRADER.md`. The sheet held this run's 456 answers and 134 of the first run's B and
  C answers, unmarked: one drawn at random for each of the 76 questions and checks, and the
  58 others that had not been graded plain `correct`. I read the 47 answers graded not right
  or where the grader and the regex pass disagreed, blind, and changed one (a torch count "at
  least twice", from missing to hedged, the same change as in the first run). **The first
  run's grades reproduce:** all 134 fall on the same side (right or not right) as before; 124
  have the same grade, and the 10 that differ moved between `correct` and `hedged` (7) or
  between two not-right grades (3). The regex pass disagreed with the final grade on 19 of
  this run's 456. Blindness was partial, as before: I ran the experiment.
- **A fault of mine in running it.** I armed scene 9 for run c3 when the pass after scene 8
  had written its gist but was still running: its last `remember` (a resend after a "needs
  `replace`" refusal) landed 13 seconds after the gist. It landed before the scene-9 pack was
  built and before the player started, so play was not affected, but the snapshot
  `snapshots/s8/c3` was taken 8 seconds before it and is one write short. No other pass wrote
  after its gist (checked for all 27), and the snapshot the quiz uses (after pass 9) was taken
  after every clerk had finished.
- **Access rule**, by the first run's pattern scan of 1,554 tool calls: nothing but the Bash
  tool was used. Besides plain `kb` calls: a `python3` filter on the `kb`'s own piped output
  (five transcripts); the participant's own JSON drafted to a scratch file before sending
  (four clerks, one of them to `/tmp`); a clerk reading back an oversized `kb` answer that its
  session had saved (once, and once refused by the session); two mistyped paths that ran
  nothing. None read the script, the ledger or another run. All runs were kept. The scan was
  by pattern, not by reading every call.
- **The measures of this document were written for it** and checked against the first run's
  known figures (69; 34 of the unkept reasons in the passes; the two list removals). The pack
  comparison of section 5 is new and was not checked by hand beyond the cases it flags.
- Spend: 87 run participants, as the first run's B and C arms, and 3 graders. 91.95 million
  tokens processed by the runs against the first run's 91.72 million for the same arms: 0.3%
  over, known only when the last quiz reader had finished. 0.64 million written (first run
  0.63).
- The token figures are from the transcripts' own usage fields, as before.

## Files

- `grades-2.json`: per-answer grades of this run, and the first-run sample with its grade
  then and now. `grades3.json` and `RESULTS.md` are the first run's, unchanged.
- `grade2.py`, `measure2.py`, `render2.py`: see above.
- Under `$RM_BENCH_DATA/long-session-2/`: the binary, run data, transcripts, snapshots, the
  grading sheets, `measures/` (the output of every measure for both runs), and
  **`transcript-C1.md`**: run c1 complete, every scene with its pack, every turn, every call
  with the server's full answer, the jots, each consolidation pass and its gist, and the quiz
  with expected answers and grades (7,919 lines, 2.8 MB), with `transcript-C1-guide.md`
  beside it.
