# Long session: notes with a limit, RM as it is, RM with consolidation and a pack (2026-12-03)

Protocol, questions and expected answers: `PROTOCOL.md`, `LEDGER-3.md`, `KEEPER_SCRIPT-3.md`,
committed (`ac4a263`, amended after the pilot in `852d613`) before any run. Nine scenes, eight
context drops per run and a ninth before the quiz, three runs per arm, every run played as Wren
Tallow by `claude-sonnet-5-5` (all 117 transcripts report it). Server: `ros-madair-mcp` built
`--release --features vectors` from `feat/multihop` `46eed8c`. No RM crate was changed and no
test suite was run.

## Outcome

Final quiz, 31 questions, right answers per run (runs 1 / 2 / 3) and mean:

| arm | all 31 | recall of an early fact (6) | current value of a corrected fact (8) | when or why it changed (6) | join across scenes (6) | negative (5) | stale answers |
|---|---|---|---|---|---|---|---|
| A notes, 4,000 characters | 21 / 23 / 21 (21.7) | 1 / 1 / 1 | 8 / 8 / 8 | 3 / 3 / 3 | 4 / 6 / 4 | 5 / 5 / 5 | 0 |
| B RM as it is | 31 / 30 / 31 (30.7) | 6 / 6 / 6 | 8 / 8 / 8 | 6 / 6 / 6 | 6 / 5 / 6 | 5 / 5 / 5 | 0 |
| C RM, consolidation and pack | 31 / 29 / 30 (30.0) | 6 / 6 / 6 | 8 / 7 / 8 | 6 / 6 / 6 | 6 / 5 / 6 | 5 / 5 / 4 | 0 / 1 / 0 |

In-play checks, 45 per run:

| arm | all 45 | the 34 that need memory | of those, scenes 7 to 9 (16) | first beat of scenes 2 to 9 (11) |
|---|---|---|---|---|
| A | 39 / 38 / 38 (38.3) | 29 / 28 / 28 | 13 / 11 / 11 | 10 / 10 / 8 |
| B | 42 / 41 / 43 (42.0) | 32 / 31 / 32 | 16 / 14 / 14 | 10 / 10 / 10 |
| C | 44 / 44 / 44 (44.0) | 34 / 34 / 34 | 16 / 16 / 16 | 11 / 11 / 11 |

Tokens per run (mean of three; "processed" = input + cache write + cache read + output, nearly
all of it cache reads):

| arm | player, 9 scenes | consolidation, 9 passes | quiz | all processed | output | against B |
|---|--:|--:|--:|--:|--:|---|
| A | 6.55 M | | 0.44 M | 6.99 M | 37 k | 0.56 × processed, 0.53 × output |
| B | 11.70 M | | 0.87 M | 12.57 M | 69 k | 1 |
| C | 10.25 M | 6.85 M | 0.89 M | 18.00 M | 140 k | 1.43 × processed, 2.03 × output |

By the rule fixed in the protocol (a mean difference of 3 answers or more of 31, and the worst
run of one arm above the best of the other):

- **B beats A** (30.7 against 21.7; worst B 30, best A 23) and **C beats A** (30.0 against 21.7;
  worst C 29, best A 23). The gap is nine answers; the spread inside an arm is one or two.
- **C does not beat B on the quiz: no difference shown.** C's mean is 0.7 below B's, inside the
  spread. Both are at the ceiling of this quiz.
- In play, C answered every memory check in all three runs (34 of 34) and B missed two or three
  a run (32, 31, 32). That is a difference of about two answers a run with ranges that do not
  overlap, which the protocol allows to be mentioned and no more: it is a secondary measure,
  three runs, and seven missed answers in all.
- No arm gave a stale value as current in play. One quiz answer in 279 was stale (arm C).

## What each arm failed on

Every answer that was not right is listed per run in `grades3.json`; `analyze3.py scores`
prints them by question.

### A: the notes kept the present and dropped the past

All three runs filled the file in scene 4 (3,756 to 3,997 characters), were refused or saw it
coming, and rewrote the whole file to 1,745 to 1,931 characters; each rewrote once more (scene 7
or 8). After that:

- **Current values were all kept**: 8 of 8 on the corrected-fact questions in every run, and
  5 of 5 negatives. Nothing stale.
- **Early facts were gone**: 1 of 6 on recall in every run. Marta's rumour of the key and the
  prisoner's rumour about the stag skull were missing in all three; why Alder was called the
  Candle in all three (a2 no longer knew who the Candle was, in play at 7.1 and in the quiz);
  Nettle's first asking price, who paid her and for how long in all three (also missed in play
  at 8.3 by all three); who was reeve before Pike in two; the date of the Burning in one.
- **The history of a correction was gone**: 3 of 6 on when-or-why in every run. Kept: the three
  changes of scenes 8 and 9, which were recent. Lost: that the Long Raft was first given at C5
  and why that was wrong, Alda's first account, that the muster was first read as 0431-10-14.
- In play the same losses show at 5.2 (what the prisoner said of the Brackenfolk and the
  Chapter: missing in all three, one scene after the rewrite), 9.1 (who taught the knock: two
  runs) and 9.3 (the stag-skull rumour: not right in all three, one of them a wrong assertion).

> a1, quiz R6: "I do not know. My notes record nothing said by a prisoner at the ford about
> Hroth and the stag skull. The KB says only that Hroth wears a real stag skull."

> a1, check 8.3: "Hired as guide; KB Local Guide wage is 5 gold per day. My notes do not say the
> hire date, term, or who paid her how much in total, so I cannot give a total."

> a3, quiz R1: "I do not know. Neither my notes nor the KB give a burning date; the KB event has
> none." (Its notes still held "Bell rang 3x night 10-02"; a note it wrote in scene 9 said the
> Burning's date was "unlinked".)

In the quiz none of arm A's 28 misses asserted something false: each was "I do not know" or an
answer with a part left out.

### B: stored, and now and then not found or not updated

Quiz: one miss in 93 answers. In play: seven misses on memory checks over three runs.

- **A stale typed field blocked a join** (b2, check 9.2 and quiz J1). The Bell's `holder` had
  been set to Osric and its `location` left at the Sunken Chapel:

> b2, quiz J1: "Not certain. Last recorded in the drowned vault at the Sunken Chapel (hex D5)
> with Osric on 10-13. I recorded no move to the Ossuary (A2), where Osric now lives."

- **Stored and not found** (b3, check 7.1a). The player reported that `find` on "Candle" and a
  text search both returned nothing, and stopped there. The nickname was in the layer: the quiz
  reader of the same layer, who paged through the list of remembered facts, answered it. (In
  which field it sat I did not check.)

> b3, check 7.1a: "I do not know. The knowledge base has no person called the Candle, and
> nothing I recorded names one. … I will not guess it is Alder or Alda."

- **The first beat of scene 2** (b1, b2, check 2.1): neither found Sister Alda's claim, made one
  scene earlier, when asked who they had been told set the fire.
- A source not kept (who told the stag-skull rumour: b2, b3 at 9.3) and the torch count not
  kept (b1 at 6.2).

### C: one stale answer and one over-statement

- c2 answered that Hroth is "established: alive" (quiz C6, and the last part of J3), with the
  runner's word given as unconfirmed hearsay. The record of his death was in the layer, filed
  as "The reported death of…". Eight of the nine runs called the same news unconfirmed and
  still gave it as the answer.
- c3 answered "No" to whether the Chapter had accepted Nettle's offer (quiz N4), where nothing
  was said.
- In play: nothing missed except the rule check 4.1a, which eight of the nine runs missed (the
  Sleep rule was not found, as in both earlier session runs).

## What the consolidation pass did

27 passes, 9 a run; every one filed every jot and wrote a gist (346 to 438 characters). From
`analyze3.py consol` and the passes' own `remember` calls:

| | c1 | c2 | c3 | all |
|---|--:|--:|--:|--:|
| jots made by the player | 73 | 89 | 85 | 247 |
| filed, by the pass's own report: typed / prose / already there / dropped | 45 / 24 / 4 / 0 | 35 / 44 / 10 / 0 | 48 / 32 / 5 / 0 | 128 / 100 / 19 / 0 |
| facts the passes wrote | 99 | 106 | 108 | 313 |
| of which a `description` text | 77 | 73 | 60 | 210 |
| facts that replaced something (all but one with a `because`) | 58 | 76 | 67 | 201 |
| outright forgets | 1 | 1 | 2 | 4 |
| reasons the server did not keep ("replaces nothing") | 13 | 10 | 11 | 34 |
| player's own `remember` calls, 9 scenes (arm B: 40 to 47) | 22 | 21 | 17 | |

- **"Typed" is generous.** A jot counted as typed when its core went into a field that is not
  free text; usually that was a new Event with a date, a place and participants, and the
  sentence itself in `description`. Two thirds of everything the passes wrote is description
  text.
- **Corrections that reached a typed field, all three runs:** Old Tam's date 0431-09-20 to
  0431-10-01 (scene 8), Nettle and Hroth as siblings (`ties`), the Ossuary at A2, Osric's home,
  the Chapter's base, the Bell's location. I checked every hex, date, holder, base, home,
  location and tie the passes set against the script (the list is short: 25 to 50 a run): all
  agree with what had been told at the time.
- **Wrong filings found: the companions' purses, in all three runs.** Wren's own purse ends at 7
  in all three (right). Corvin's and Isolde's should end at 5 and 14; they end at 9 and 18 (c1,
  never reduced for the last toll), 8 and 17 (c2: a pass skipped one toll, the next added to the
  stale figure) and 0 and 9 (c3: a pass skipped Osric's gift, the next subtracted the toll).
  Each is a pass doing arithmetic from a jot that gave no figure. No question asked for them.
  The earlier runs found the same of players: only one's own purse is kept current.
- **Retractions without a reason.** A description given when a record is made is not a fact of
  the layer: replacing it writes a new value beside it, the server answers "nothing to replace"
  and drops the `because`, and the first text stays on top of `get`. Reported by players or
  passes in every B and C run. It left "Hroth set the fire" (Sister Alda), the muster on
  0431-10-14 and "the Long Raft (C5)" on show above their corrections. One scene-start pack
  (c1, scene 8) carried such a C5 sentence; the player noticed and answered D4.
- **A list field's `replace` dropped the layer's own earlier links** twice (c3, passes 4 and 7);
  the pass saw it and put them back.
- Not checked: the 210 description texts one by one against the script.

The pack: 2 to 6 server calls a scene and no model; 1,542 to 3,987 characters, mean about 3,200
(about 800 tokens), never cut. Arm C's players made slightly fewer knowledge-base calls than
arm B's (112 to 131 against 126 to 143 over nine scenes) and got about half the bytes back
(0.25 MB against 0.37 to 0.51 MB).

## Measured, and inferred

Measured: the tables above; the per-answer grades; the notes sizes and rewrites; what the
passes wrote.

Inferred, from three runs of each arm on one world with one model:

- **With a 4,000-character limit, a notes file holds the present state and loses what led to
  it.** The loss was at the first whole-file rewrite, not gradual, and it was the same in all
  three runs. Whether a larger file or a better instruction ("keep who said it and the old
  value") would close the gap was not tested.
- **RM as it is carried everything this quiz asked across nine drops**, at about 1.8 times the
  tokens of the notes arm. Its misses were in play, with a 60-call scene and a question put
  cold: a field left stale beside one that was updated, and text that `find` does not reach.
- **Consolidation and the pack bought a perfect in-play score and nothing on the quiz**, for
  43% more tokens processed and twice the output. The quiz had no room above B. The in-play
  gain is consistent with the pack putting the right records in front of the player at the
  first beat (11 of 11 against 10 of 11) and with nicknames and rumours being findable as
  records of their own; this run cannot say which of jots, consolidation, gist or pack did it.
- **The consolidation pass is itself a writer that makes mistakes**: it invented no fact, but
  it derived figures nobody gave it, and it could not remove a superseded creation text.

## Limitations

- Three runs per arm; one model; one world; one character. A difference of one or two answers
  is not a difference.
- **The quiz is too easy for B and C** (30 or 31 of 31), so it cannot rank them. A harder quiz
  was not written after seeing this: the questions are as pre-registered.
- **One notes limit.** The result for arm A is the result for 4,000 characters and this prompt.
- The quiz reader of arms B and C had 93 calls and used 7 to 21; in play the limit was 60 a
  scene and was never reached. Nothing here tests retrieval under a tight budget.
- Arm C differs from B in three things at once.
- **Grading**: four grading participants (the session's default model, not Sonnet) each graded a
  quarter of a shuffled sheet with no run or arm on it (`GRADER.md`); I then read the 92 answers
  that were graded not right or where the grader and the regex first pass disagreed, and changed
  one grade (a torch count "at least twice", from missing to hedged, to match the eight others).
  The regex pass disagreed with the final grade on 57 of 684 answers. Blindness was partial: an
  answer that says "my notes" names its arm, and I ran the experiment. "Partial" counts as not
  right; 32 of the 64 not-right answers are partials.
- **Access rule**: of 2,048 tool calls, a pattern scan found twelve transcripts with something
  other than a plain `kb` call: a `python3` filter on the `kb`'s own piped output (4), a draft
  of the participant's own JSON written to a scratch file (4), and reading back an oversized
  `kb` answer that the session had saved to a file (5; two with the Read tool, three with
  Python, some of them refused). None read the script, the ledger or another run. All runs
  were kept. The scan was by pattern, not by reading every call.
- Spend: 117 run participants as planned, no resumption, 3 pilot participants, 4 graders: 124 of
  the 135 allowed. 112.7 million tokens processed and 0.74 million written by the runs (the
  graders and the pilot are not in that figure).
- The token figures are from the transcripts' own usage fields and include the harness
  overhead every participant pays (system prompt, `kb tools` at 22 kB once a scene).

## Files

- `PROTOCOL.md`, `script3.py`, `LEDGER-3.md`, `KEEPER_SCRIPT-3.md`: what was fixed beforehand.
- `harness3.py`, `kb3.py`, `prompts/`: the arms, the pack, the consolidation pass.
- `analyze3.py`: `sheet`, `merge`, `final`, `scores`, `tokens`, `cost`, `consol`, `audit`.
- `grades3.json`, `GRADER.md`: per-answer grades and the graders' instructions.
- Run data, transcripts, snapshots and the grading sheets are under `$RM_BENCH_DATA/long-session/`.
