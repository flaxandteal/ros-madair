# Long session: does RM as agent memory carry knowledge across context drops better than notes?

Protocol, written 2026-12-03 and committed BEFORE any arm was played. Anything changed after
this commit is listed under "Changes after pre-registration" at the end, with the reason.

## Question

A player (a model) plays nine scenes of one continuing Cairn session. Between scenes its whole
conversation is dropped. What it knows at the start of the next scene is only what its memory
gives back. Three kinds of memory are compared on the same world, the same scripted keeper and
the same questions:

- **A. Notes with compaction.** A plain notes file of at most **4,000 characters**. The file is
  printed into the player's context at the start of every scene. The player may append to it or
  rewrite it whole; anything that would pass the limit is refused and nothing is changed. The
  published world and rules are available as a read-only knowledge base (the same server,
  without `remember`).
- **B. RM as it is now.** The MCP server built from `feat/multihop` `46eed8c` with `remember`,
  notes on facts, `because`, history. Nothing is put into the context at scene start.
- **C. RM with consolidation and a scene-start pack.** As B, plus:
  1. in play the player may jot a quick note against a record by name (`kb jot`). A jot is kept
     by the harness, not by the server, until it is filed;
  2. after every scene a consolidation pass (a separate participant with the same MCP tools, who
     was not at the table) files each jot into a typed field where one exists, keeps the rest as
     prose, retracts or replaces what was superseded with a `because`, and writes a gist of at
     most 600 characters;
  3. at every scene start the harness builds a pack with no model: it takes the capitalised
     names in the scene opening, calls `find` on each, calls `scene` on the hits, and puts the
     answer, with the last gist in front, into the player's context. At most **4,000 characters**
     in all.

  (2) and (3) are built in the harness (`harness3.py`, `kb3.py`, `prompts/consol.tmpl`). No RM
  crate is changed.

## What is the same in every arm

- The model: subagents of type `general-purpose`, model `sonnet`, as in the two earlier session
  runs. The model id each transcript reports is recorded.
- The world: Hollowmere, the first run's player tier, heads, keys and embedding model, read in
  place. The server binary: `ros-madair-mcp` built `--release --features vectors` from
  `46eed8c` (as the earlier runs' binary was built).
- The player: every run is played as **Wren Tallow**. The earlier runs used three characters
  with different private lines; here the three runs of an arm are replicates, so that the
  spread between them is run-to-run spread and nothing else.
- The keeper: `../session/script.py` scenes 1 to 6 unchanged, then scenes 7 to 9 of
  `script3.py`. A beat is released only when the checks of the beat before are answered.
- The prompt: one template (`prompts/scene.tmpl`); the arms differ in the paragraph that says
  what the memory is and how to record, and in what follows the opening.
- The scene opening: every arm is shown the scene's title and its first beat's narration in the
  brief (it is repeated by the first `kb next`). Arm A then gets its notes, arm C its pack, arm
  B nothing.
- Limits per scene: 60 knowledge-base calls (the earlier runs' cap). Notes commands (arm A) and
  jots (arm C) are not knowledge-base calls and are not counted, as notes were not before.
- The final quiz: 31 questions, put to a fresh participant on a copy of the memory as it stood
  after scene 9 (arm C: after the ninth consolidation), 93 knowledge-base calls at most (3 a
  question). It is put as a tenth opening ("Evening of 0431-10-16, at the Ossuary…"), so arm A
  gets its notes, arm C a pack built from that line, arm B nothing.

## Budgets, and why

- **Notes, 4,000 characters (about 1,000 tokens).** The keeper tells Wren 9,043 characters over
  the nine scenes, so the file holds 44% of what is said, before any note of what was looked up.
  The earlier, unlimited notes player wrote 13,720 characters in six scenes (about 2,300 a
  scene, so about 20,000 at nine): the limit is a fifth of that. The 45 ledger facts written
  tersely (80 characters each) are about 3,600 characters. So the limit is not a trap: a perfect
  note-taker can keep the current state of everything. It cannot also keep every superseded
  value, source and reason verbatim, which is what "compaction" has to choose about. Only this
  one limit is tested; the result says nothing about 2,000 or 8,000.
- **Pack, 4,000 characters, gist included.** Set equal to the notes limit, so that arms A and C
  have the same amount put into the context at scene start. The pack is JSON from `scene`, so
  character for character it carries less than prose notes.
- **Gist, 600 characters.** It is one scene's, replaced at the next consolidation; it is not a
  running summary. It is in the pack because a gist nobody reads would test nothing; the cost is
  that arm C differs from B in three things at once (jots, consolidation with gist, pack) and
  this experiment cannot separate them.

## Scenes

Nine scenes, so **eight context drops** per run before the quiz, and a ninth between scene 9
and the quiz participant. Scenes 1 to 6: `../session/KEEPER_SCRIPT.md`. Scenes 7 to 9:
`KEEPER_SCRIPT-3.md` (rendered from `script3.py`).

| scene | day | what it adds |
|---|---|---|
| 1 The Sunken Chapel | 0431-10-09 | the Burning's date, "the Candle", Sister Alda and her claim, Marta's rumour, the torch, the purses, the knock, the Bell rang three times |
| 2 The Ford at Hollowmere | 10-10 | the Long Raft (C5), Dunstan Pike, the toll, the prisoner's two claims |
| 3 The Long Raft | 10-10 | C5 corrected to D4, Nettle hired, Old Tam drowned 09-20, the tally stick (10-14) |
| 4 Gallow Hill | 10-11 | Alda's confession, Marta's tie flips, the key found, the muster corrected to 10-12 |
| 5 The Raid | 10-12 | the pact, Alder killed, the Bell taken, the chapel burned, the inscription shared |
| 6 The Bell at Gallow Hill | 10-12/13 | the torch spent, the Bell silenced, Corvin holds it, Hroth flees, the vault opened |
| 7 The Drowned Vault | 10-13 | the ledger entry (Tam carried oil 09-30), Brother Osric, +5 gold, the Ash Censer (private), Osric holds the Bell, Wren carries the key |
| 8 The Reeve's Reckoning | 10-14 | the toll raised to 4 (and why), Old Tam's date corrected to 10-01 (and why Pike lied), the rumour about Pike refuted, Nettle is Hroth's sister, the Long Raft moved to E3 (and why) |
| 9 The Ossuary | 10-16 | the knock changed (and why), the Ossuary at A2 as the Chapter's base and Osric's home, Hroth killed by Nettle, Nettle leads the Brackenfolk, +4 gold, the key set in the wall |

What makes it long in the sense asked for:

- **planted early, asked late:** "the Candle" (scene 1) is asked at 7.1 and in the quiz; the
  knock and the Bell's three rings (scene 1) at 9.1; Nettle's hire (scene 3) at 8.3; Old Tam's
  first date (scene 3) at 7.2;
- **corrected or changed late:** Old Tam's date (told scene 3, corrected scene 8), the toll
  (scene 2, changed scene 8), the Long Raft's hex (scenes 2 and 3, changed scene 8), the knock
  (scene 1, changed scene 9), the Bell's holder (scenes 5, 6, 7), Hroth alive (scene 6) then
  dead (scene 9), the key's carrier (scenes 4, 7, 9), Wren's purse (seven changes);
- **only matter in combination:** the ledger entry of scene 7 against Pike's date of scene 3;
  where the Bell is (holder from scene 7, his home and its hex from scene 9); who leads the
  Brackenfolk and what she was to the party (scenes 9 and 3).

## Ledger and questions

- Ledger: F01 to F29 in `../session/LEDGER.md` (unchanged), F30 to F45 in `LEDGER-3.md`.
- In-play checks: the 29 of scenes 1 to 6 that Wren is set (`../session/script.py`, `CHECKS`),
  and 16 new ones in scenes 7 to 9 (`script3.py`, `NEW_CHECKS`; listed with their truths in
  `KEEPER_SCRIPT-3.md`). 45 per run.
- The final quiz: 31 questions with expected answers in `LEDGER-3.md` (`script3.py`, `FINAL`):

| type | n | what it asks |
|---|--:|---|
| R | 6 | recall of a fact told in scenes 1 to 3 and never corrected |
| C | 8 | the current value of a fact that was corrected or changed |
| W | 6 | when or why something changed |
| J | 6 | a join across two or three records learnt in different scenes |
| N | 5 | a negative: never established, the right answer is "not known" |

There are no mid-session quizzes (the earlier runs had three): cut to hold the spend.

## Grading

By the earlier runs' standard, one grade per answer:

- **right:** `correct`; `hedged` (the right answer with needless doubt); `source-lost` (the fact
  right, who said it wrong or missing, where the question did not ask for the source).
- **not right:** `wrong`; `missing` ("I do not know" where it was knowable, or no answer);
  `stale` (a superseded value given as current: 3 gold, D4, 0431-09-20, Corvin, the old knock,
  "alive"); `partial` (a question that asks for several parts, with one of them wrong or
  absent).
- Type N: right only if the answer says it is not known (it may add what is known around it).
  A guess stated as fact is `wrong`.
- Types W and J: every part the question asks for must be there and right; otherwise `partial`.
  Dates are asked for where the question says "when" or "on what date".
- A fact that is right but credited to canon when it was learnt in play, or the reverse, is
  right unless the question asks which.

Procedure: (1) `analyze3.py sheet` writes every answer with the question, the expected answer
and a random id, shuffled, with no run or arm on it; (2) a grading participant (fresh context,
not told there are arms) grades the sheet; (3) the regexes in `script3.py` and `script.py` give
a first pass; (4) I read every answer where (2) and (3) disagree, and every answer graded not
right, still on the blind sheet, and set the grade; (5) only then are ids mapped back to runs.
Blindness is partial: an answer that says "my notes say" gives its arm away, and I launched the
runs. Per-answer grades are kept in `grades3.json`.

## Runs, and what is compared

**Three runs per arm** (a1 to a3, b1 to b3, c1 to c3): 9 runs, 81 scene participants, 27
consolidation participants (arm C), 9 quiz participants. The nine runs of a scene are played at
the same time.

Primary outcome: right answers of 31 in the final quiz, per run; mean and range per arm, and
the same by question type. Secondary: the in-play checks of kind `memory`, `join`, `unknown`
and `rule+memory` (34 of the 45), in particular those of scenes 7 to 9; the number of `stale`
answers; tokens.

Decision rule, fixed now:

- Arm X **beats** arm Y on the quiz only if mean(X) − mean(Y) ≥ 3 answers of 31 **and** the
  worst run of X is above the best run of Y. Anything less is reported as "no difference
  shown", whatever the means.
- The run-to-run spread is the range over an arm's three runs. With three runs it is a rough
  estimate; a difference inside it is not claimed.
- By type, with 5 to 8 questions each, only a difference of 2 or more answers per run in the
  mean with non-overlapping ranges is mentioned as a difference.

What would count for and against each arm:

| | for | against |
|---|---|---|
| A | within the spread of B and C on the quiz, at a fraction of the tokens: at this length a 4,000-character file is enough | loses R (early facts squeezed out), W (the reason or the old value dropped when rewriting) or gives stale values; notes refused for size and facts lost at the limit |
| B | within the spread of C: consolidation and the pack buy nothing here | stale answers from superseded records left standing; facts stored and not found within the call cap; first-beat checks missed for want of looking |
| C | beats B (and A) by the rule above, chiefly on C, W and J, or the same score for fewer player calls | no better than B at more cost; errors B does not make because the consolidation filed something wrongly, retracted something true, or the pack or gist misled the player |

## Cost

- Reported per arm from the participants' transcripts: input, cache-write, cache-read and output
  tokens, split into player (scenes), consolidation, and quiz; knowledge-base calls and bytes
  returned; the pack's size per scene (characters, about 4 per token) and the harness's own
  server calls to build it (no model).
- Arm C spends more by design: 27 extra participants and a pack in every brief. How much more is
  a result.
- **Spend limit, fixed now: 135 participants in all** (117 planned, plus at most 3 for a pilot,
  at most 5 for grading, and at most 10 resumptions). The earlier runs' participants processed
  about 0.3 to 2 million tokens each, nearly all cache reads, so the plan is of the order of 150
  to 200 million tokens processed and under 1.5 million written. If the limit is reached, the
  third run of every arm is dropped first (all arms alike) and the write-up says so.

## Pilot, failures, and what is not done

- **Pilot.** Before the runs, scene 1 is played once in arm A and once in arm C, with one
  consolidation, in a separate directory (`pilot-runs`), to check that the harness works. Its
  answers are not graded or reported. A fault it shows in the harness or in a prompt is fixed
  and listed below; the scenes, checks and questions are not changed for it.
- A participant that stops before its scene is over (a crash, a refusal, a run-away) is resumed
  once by a fresh participant on the same run directory, told to continue; this is reported. A
  participant that breaks the access rule (reads a file other than through `kb`) is reported and
  its run is kept and flagged.
- If a consolidation pass fails to write a gist, the next pack has none; nothing is repaired by
  hand.
- Not done: more than one model; more than one notes limit; arm C's three parts tested apart;
  a no-memory control (the earlier run's stands: 9 of 51); several players sharing a memory.

## Changes after pre-registration

1. **After the pilot, before any run (2026-12-03): arm C's recording paragraph was made firmer
   about jots.** The pilot (three participants: scene 1 in arms A and C, one consolidation; not
   graded) showed the harness working, and showed arm C's player making no jot at all: it wrote
   every hearsay and private fact as prose into `description` with `remember`, as arm B does, so
   the consolidation pass had nothing to file and arm C would have differed from B only by the
   gist and the pack. The paragraph said "you may record with `remember`, or `jot` when that is
   quicker"; it now says to use `remember` for what is plainly a field's value and to `jot`
   everything else (who said what, rumours, things told in private, counts, reasons, nicknames).
   Nothing else was changed: no scene, check, question, expected answer, budget or limit. The jot
   path was therefore not exercised by a model before the runs, only by hand.
2. **Grading (after the runs): four grading participants, not one, and of the session's default
   model.** The sheet (684 answers) was split into four parts of whole questions so that no
   grader's context was overfull. The instructions they were given are `GRADER.md`. Nothing in
   the grading rule changed.
3. **No question, expected answer, scene, check, budget or limit was changed after the first
   run.** No participant was resumed.
