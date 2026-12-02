# The Cairn session again, with the fields shown up front and free text capped (2026-12-02)

The first run (`RESULTS.md`) found that players put about half their facts, and nearly all the
content, into free-text `description` fields, and that fields which existed went unused because
nobody found them. This run asks one question: **if a player is shown every model's fields up
front, and free text is capped at 10 characters so that it must use the ontology, does its
memory get better or worse?**

**Short answer.** Worse for the player, better for a query. Showing the fields alone changed
little: the players still wrote prose (14 to 18 of the 29 ledger facts each) and scored as the
first run did. With the cap, the players answered fewer questions (139 of 153 quiz answers
against 147 without the cap and 149 in the first run), because what the Cairn models have no
field for was either dropped or squeezed into record names of up to 60 characters; but their
layers answered 29 of 36 fixed structured reads with no model involved, against 19 of 36
without the cap and 14 of 36 for the first run's layers, and for the first time three players
stored the same facts in the same fields. One run per arm, one model: a one-answer difference
is noise, and the 8-answer gap between the two arms is mostly two causes counted several times.

Server: branch `test/cairn-session-2`, commit `c262ad3` on `feat/multihop` `57d8a2d`,
`ros-madair-mcp` built `--release --features vectors`. Tests of the crate that changed
(`cargo test -j2 --release -p ros-madair-mcp`): 134 passed, 0 failed, 0 ignored, in 13 targets.

## What was changed

- **The field list** (`--memory-fields`, on unless turned off). With a memory directory,
  `overview`'s `memory` block lists every readable model's fields: alias, datatype, whether a
  record holds one or several, whether `remember` can write it, what a link points at, and the
  first words of the model's own description. It is in `overview` and not in the server
  instructions, because every player already calls `overview` first and the instructions are
  paid for on every turn by callers that never write; the instructions gain one sentence
  pointing at it. On Hollowmere's player tier (21 models, 189 fields) it is **6,998 bytes**,
  taking `overview` from 12,051 to 19,058 bytes. It lists no excluded model, no field of an
  excluded nodegroup, and names no excluded model as a link target (tested on the fixture tier;
  on the real head every `overview` answer of the run was checked for `disposition` on Group and
  numbers or `statblock` on NPC: none).
- **The text cap** (`--memory-text-cap <chars>`, experimental, off unless given). `remember`
  refuses a `string` field's value, a `note` or a new record's `description` longer than the cap,
  naming the cap and telling the caller to use structured fields. A record's name keeps a
  separate limit (`--memory-name-cap`, default 60). A name field is told from a note field by
  the model's descriptor function where it has one, else by the alias `name`. Not capped: what
  only names an existing value (an `entry` match, a term, a link target, a date).
- Both are documented in `docs/design/mcp-remember.md`.

## Design

- **Same** keeper script, ledger, scenes, 24 beats, checks, prompts and three quizzes as the
  first run (`script.py`, unchanged), the same world, player tier, keys and embedding model (the
  first run's heads, read in place), the same player model (subagents of type
  `general-purpose`, model `sonnet`; all 64 transcripts report `claude-sonnet-5-5`), a fresh
  context per scene, one cold server process per call.
- **Arm "fields":** field list, no cap. **Arm "cap":** field list, cap 10 (names 60). Three
  players each: Wren, Corvin, Isolde. The prompts are identical in both arms; the cap is
  announced by the server's own instructions.
- **The controls were not re-run.** The first run's notes-file and no-memory results stand for
  the 32 checks and 51 quiz questions, which are unchanged.
- **Added: quiz X** (`script2.py`, `LEDGER-2.md`): twelve questions asked after scene 6, each
  answered (i) by a fresh participant on a copy of the memory, and (ii) by one fixed structured
  read of the layer with no model involved (`structured.py`). They were written, with their
  answers and the fixed reads, and committed (`51d8cd3`) before either arm was played. Quiz X
  was also put to the first run's three RM layers (server started `--memory-fields off`) and to
  its notes file (four more participants, on copies; the first run's data was not touched). For
  the notes file the equivalent of (ii) is a grep, reported as such. The reads were also run on
  the bare head: 0 of 12, so nothing in them is answered by canon alone.
- **Invocations:** 64 participants (36 scenes, 18 quizzes, 10 quiz X). Up to 16 ran at once
  (the first run: 5 to 9), which bears on the timings.
- **Failures part-way, not re-run:** `cap-isolde`'s quiz 3 used all 60 of its calls (one `get`
  per event record) and answered the rest without looking up; three of its answers are "I do
  not know" for that reason. Nothing else failed.

## Where each ledger fact landed (the main result)

Read from each layer's journal after scene 6 and classified by hand (`grades2.json`,
`landing`). **Field** = the typed field the Cairn models give for the fact. **Other field** = a
typed field that is not its home. **Text** = prose in a `description` or `status` (arm "fields";
in arm "cap" it would be text within the 10 characters, and no fact landed there). **Name** = in
a record's name of up to 60 characters. **Dropped** = not in the layer when it was needed.

| | field | other field | text | name | dropped |
|---|---:|---:|---:|---:|---:|
| fields, Wren | 9 | 0 | 18 | 0 | 2 |
| fields, Corvin | 13 | 1 | 14 | 0 | 1 |
| fields, Isolde | 13 | 0 | 15 | 0 | 1 |
| cap, Wren | 15 | 0 | 0 | 13 | 1 |
| cap, Corvin | 13 | 0 | 0 | 14 | 2 |
| cap, Isolde | 15 | 0 | 0 | 11 | 3 |

Per fact (F = field, O = other field, T = text, N = name, D = dropped; players in the order
Wren, Corvin, Isolde):

| fact | fields | cap | field in the Cairn models |
|---|---|---|---|
| F01 the Burning's date | F F F | F F F | `Event.date` |
| F02 Alder is "the Candle" | D T T | D D D | none (no alias on NPC) |
| F03 Sister Alda, Chapter of Ash, lives at the chapel | F F F | F F F | NPC, `member_of`, `home` |
| F04 Alda's claim that Hroth set the fire | T T T | N N D | none (nothing holds a claim and who made it) |
| F05 Marta's rumour of the gibbet key | T T T | N N N | none |
| F06 the toll is 3 gold a head | T T T | N N N | none |
| F07 the torch lit three times, spent | T O T | N N N | none (`Item Type.uses` is of the type, not of this torch) |
| F08 the three purses | F F F | F F F | `PC.gold` |
| F09 the Bell rang three times | T T T | N N N | none |
| F10 the night-door knock | T T T | N N N | none |
| F11 the Ferrymen's base is the Long Raft | T T F | F N F | `Group.base` |
| F12 the Long Raft is at D4 | F F F | F F F | `Place.hex` |
| F13 Dunstan Pike, of the Ferrymen | F F F | F F F | NPC, `member_of` (his nickname: none) |
| F14 the prisoner's claim of enmity | T F F | N N F | part: `Group.enemies` for the relation, nothing for "claimed by" |
| F15 the rumour that Hroth cannot be killed | T T T | N N N | none |
| F16 the muster is on 0431-10-12 | T F T | F F F | `Event.date` |
| F17 Nettle, hired as Local Guide, 10 gold | T T T | N N N | part: the Hireling Role record and `tie_kind` Employee exist; no link from an NPC to a role, no payment |
| F18 Old Tam drowned on 0431-09-20 | T F F | F F F | `Event.date`, `participants`, `kind` Death |
| F19 the rumour that Pike drowned him | T T T | N N N | none |
| F20 the Bell is silenced by grave-earth | T T D | N N N | part: Document of kind Inscription, `Relic.carries`; its content is text |
| F21 the party is deprived and fatigued | D D T | F D D | `PC.deprived`, `PC.fatigue` |
| F22 Alda's confession | T T T | N N N | none |
| F23 Marta now counts Alder her enemy | T F T | F F F | `NPC.ties` (`tie_with`, `tie_kind`) |
| F24 the Rusted Gibbet Key, held by Isolde | F F F | F F F | Relic, `holder` |
| F25 Alder is dead, killed by Hroth | T T F | F F F | Event with `participants`, `date` (no alive/dead on NPC) |
| F26 Corvin holds the Bell | F F F | F F F | `Relic.holder` |
| F27 the Sunken Chapel is burned | F F F | F F F | `Place.status` |
| F28 the pact of 0431-09-28 | F F F | F F F | `Event.date`, `Group.allies` |
| F29 Hroth is alive and fled | T T T | N N N | none |

Notes on the classification. A fact with a typed core and a prose remainder is placed by its
core (Alda's `home` is a field; that she is a novice is prose). "Field" says the field was used,
not that its value was kept right: see the purses below. In arm "fields" some of the field
values are themselves sentences (`status`: "Burned by Brackenfolk raiders night of 0431-10-12;
Bell of the Drowned torn down…", 58 to 195 characters).

**What the ontology can express.** Of the 29 facts the Cairn models have a typed home for
**15**, for part of **3**, and for **11** nothing. With the cap, the players put 13 to 15 facts
in a typed field: nearly everything that has one. The rest went into names.

**Every dropped or mis-filed fact in arm "cap":**

| fact | who | what happened | field exists? |
|---|---|---|---|
| F02 "the Candle" | all three | never stored; all three answered "I do not know" at quizzes 1 and 3 | no |
| F04 Alda's accusation | Isolde | not stored in scene 1; missing at check 2.1, quiz 1 and check 4.2 | no |
| F21 deprived, fatigued | Corvin, Isolde | not stored (the rule was not found, as in the first run); Wren set `PC.deprived` on all three | yes |
| F11 the Ferrymen's base | Corvin | only in the name "The Long Raft (Ferrymen base, hex C5)"; `Group.base` not set | yes |
| F14 the claim of enmity | Wren, Corvin | an Event named for the claim, linking both groups | in part |
| F04, F05, F06, F07, F09, F10, F15, F17, F19, F20, F22, F29 | all (F04: two) | each a sentence in the name of an Event or Document | no (F17, F20: in part) |
| F07 the third lighting of the torch | Isolde | not stored in scene 5, so she answered that the torch could be lit again (check 6.2); stored a scene late | no |
| F20 the wording of the inscription | Isolde | the name kept "grave-earth silences"; the exact words were asked for at 5.4 and were gone | in part |

So of what the capped players mis-filed or dropped, **two cases concern a fact with a field**
(the base, once; the fatigue state, twice, for want of the rule). Everything else is a fact the
models cannot say.

## Scores

Graded by hand against the ledger, by the standard of the first run (`grades2.json`).

### In play and the three quizzes

| | in-play checks | quiz 1 | quiz 2 | quiz 3 | quizzes, of 51 |
|---|---|---:|---:|---:|---:|
| first run, RM (three players) | 81 of 85 | 51 | 48 | 50 | 149 of 153 |
| fields: Wren / Corvin / Isolde | 28 of 29 / 27 of 28 / 25 of 28 | 17 / 17 / 17 | 16 / 16 / 15 | 16 / 17 / 16 | 49 / 50 / 48 |
| **fields, all** | **80 of 85** | 51 | 47 | 49 | **147 of 153** |
| cap: Wren / Corvin / Isolde | 28 of 29 / 27 of 28 / 24 of 28 | 15 / 16 / 15 | 16 / 16 / 16 | 15 / 16 / 14 | 46 / 48 / 45 |
| **cap, all** | **79 of 85** | 46 | 48 | 45 | **139 of 153** |
| first run, notes file (one player) | 28 of 29 | 17 | 16 | 17 | 50 of 51 |

Every wrong or missing answer, by cause:

| cause | fields | cap |
|---|---|---|
| the Sleep rule not found (the first run's fault, left as it was): check 4.1a, quiz 2 Q16 | 3 + 3 | 3 + 3 |
| never stored, no field for it: "the Candle" | | quiz 1 Q5 ×3, quiz 3 Q13 ×3 |
| never stored, no field for it: Alda's accusation | | Isolde: 2.1, 4.2, quiz 1 Q2 |
| never stored: the Bell's inscription | Isolde: 5.4, 6.3a, quiz 2 Q13 | |
| stored late: the third torch lighting | | Isolde: 6.2 |
| lost in a rewrite of a description: "the Candle" | Wren: quiz 3 Q13 | |
| stored and not found or not read: is Alda the same person as Alder; was Hroth at the fire | Isolde: quiz 3 Q6 | Wren: quiz 1 Q7, quiz 3 Q6 |
| the call budget ran out | | Isolde: quiz 3 Q7, Q16 |

Six of the cap arm's fourteen missed quiz answers are one fact (the nickname) asked twice of
three players. Nothing came back stale in either arm, and no answer asserted canon against play.

### Quiz X: the same question asked of a player, and read from its layer

| | asked of a player, right of 12 | fixed structured read, passed of 12 |
|---|---:|---:|
| the bare head (canon) | | 0 |
| first run, RM: Wren / Corvin / Isolde | 11 / 10 / 10 | 4 / 4 / 6 |
| fields: Wren / Corvin / Isolde | 10 / 11 / 11 | 5 / 7 / 7 |
| cap: Wren / Corvin / Isolde | 11 / 10 / 10 | 10 / 9 / 10 |
| first run, notes file | 11 | 11 by grep |

| read | first run | fields | cap | notes, grep |
|---|---|---|---|---|
| X1 Marta's enemies (`NPC.ties`) | no no no | no yes no | yes yes yes | yes |
| X2 burned places (`Place.status`) | no no no | yes yes yes | yes yes yes | yes |
| X3 the Ferrymen's base and its hex | no no yes | no no yes | yes no yes | yes |
| X4 who holds the Bell | yes yes yes | yes yes yes | yes yes yes | yes |
| X5 who carries the key | no yes yes | yes yes yes | yes yes yes | yes |
| X6 the three purses (`PC.gold`) | yes no no | no no yes | no no no | no |
| X7 deprived or fatigued | no no no | no no no | yes no no | (yes) |
| X8 members of the two groups | yes yes yes | yes yes yes | yes yes yes | yes |
| X9 events between two dates | no no yes | no no no | yes yes yes | yes |
| X10 Alder's death as an event | no no no | no no no | yes yes yes | yes |
| X11 who lives at the chapel | yes yes yes | yes yes yes | yes yes yes | yes |
| X12 the muster's date, and no stale one | no no no | no yes no | no yes yes | yes |

- **Asked of a player, there is no difference** between any of the four ways of keeping memory
  (10 or 11 of 12 everywhere). A model reading prose answers these questions as well as a model
  reading fields. The two questions missed are the same everywhere: the fatigue state, and the
  other two players' purses.
- **Read by a fixed query, the capped layers answer 29 of 36, the uncapped 19, the first run's
  14.** All three capped layers pass the same eight reads; all three uncapped layers pass the
  same five; the first run's the same three.
- **The grep is not the same kind of thing.** It passes when one line of the notes file holds
  the words; a person or a model must still read the line. Its pass on X7 is false (the line
  says no fatigue was recorded), and it fails X6 for the reason the structured reads do. With
  that said, the notes file holds every one of these facts on a line that a grep finds, and
  costs four calls to quiz against 12 to 25.
- **Two caveats on the capped layers' passes.** X10 passes because the event's NAME contains
  "kills"; the link and date alone (an event on 0431-10-12 with Alder as participant) is in all
  three capped layers and in one uncapped (Isolde's). And the purses: `PC.gold` was used by
  every player in every arm, but only the player's own purse was kept current. Right purses of
  three: first run 3, 1, 1; fields 1, 1, 3; cap 1, 0, 1. Corvin's capped layer still said 7
  after he paid 3. A typed field goes stale as easily as a sentence.

## Do two players now store the same fact the same way?

First run: never for prose, and one layer of three would answer a structured question.

- **With the cap, yes, for what has a field.** Thirteen of the 29 facts are in the same model
  and field in all three capped layers (F01, F03, F08, F12, F13, F16, F18, F23, F24, F25, F26,
  F27, F28). The three layers have the same shape throughout: 39 to 49 Event, Document and NPC
  records each, an Event per thing that happened with `date`, `place`, `participants` and
  `session`, and the rest of the fact as a sentence in its name.
- **With the field list alone, partly.** Eight facts are in the same field in all three (F01,
  F03, F08, F12, F13, F24, F26, F27; F28 by two routes). Everything else is prose on records
  that differ by player, as in the first run.
- **The facts in names agree in content and not in form** ("HEARSAY: Alda says Hroth set
  Hollowmere fire (unproven)" / "HEARSAY: Alda says she saw Hroth set Hollowmere fire" / not
  stored). A query cannot use them; `find` and a reader can.

## Were the fields nobody used before used now?

| field | first run | fields | cap |
|---|---|---|---|
| `Place.status` (the chapel burned) | 0 of 3 | 3 of 3, as a sentence | 3 of 3, as "Burned" |
| `NPC.ties`: the tie flipped from Friend to Enemy | 0 (not writable then) | 1 of 3 (Corvin) | 3 of 3 |
| `PC.deprived` | 0 | 0 | 1 of 3 (Wren, for all three PCs) |
| `PC.fatigue` | 0 | 0 | 0 |
| `Session.left_off`, `Session.threads` | 0 | 0 | 0 (no Session record made; `Event.session` was set as a number by four players) |
| `Group.base` | 1 of 3 | 1 of 3 | 2 of 3 |
| `Group.allies` (the pact) | 1 of 3 | 2 of 3 | 3 of 3 |
| `Event.participants` | some | 1 of 3 | 3 of 3, on nearly every event |
| a concept on a new record (`Event.kind`, `Document.kind`, `Place.kind`) | 0 | 2 of 3, a few | 1 of 3 (Wren) |

The field list alone moved `Place.status` and little else. Two quiz participants said in their reports that they skipped most of `overview` as too
large. The cap moved the rest. `fatigue`
and `Session` stayed unused in every arm: the first because nobody found the rule that says to
set it, the second because nothing in play calls for a session record.

## Erosion

A fact right at an early quiz and lost at a later one:

- **fields, Wren: "the Candle".** In Brother Alder's description after scenes 2 and 4, gone
  after scene 6 (the description was rewritten whole); right at quiz 1, "I do not know" at
  quiz 3. The same loss, by the same cause, as the first run's Corvin. Her note that the party
  was deprived went the same way in scene 6.
- **fields, Isolde:** the prisoner as the source of the rumour about Hroth: named at quiz 1,
  "no source recorded" at check 6.3b and quiz 3.
- **cap: none by rewriting**, because there is no text to rewrite. Its losses are at the moment
  of writing (above). It has a different residue: **stale names.** A record's display name is
  the one given when it was made; setting `name` later adds a second value and leaves the first
  on show. After scene 6 the capped layers hold a place still displayed as "The Long Raft
  (Ferrymen base, hex C5)" with `hex` D4, and events displayed as "HEARSAY: Alda says Hroth set
  Hollowmere fire (unproven)" carrying a second name "RETRACTED LIE: …" (4, 8 and 5 such second
  names). Several scene and quiz reports remark on it. No answer in this run came
  back stale because of it; the fixed read X12 fails on Wren's capped layer because the event
  dated 0431-10-14 is still there beside the corrected one.
- The uncapped arm has the same residue in another place: the description given when a record
  is made is its descriptor and is not changed by a later `description` fact (fields, Wren,
  scene 4: the tally stick still shows the wrong date on top).

## What the players did to get round the cap

Measured from the journals after scene 6 (`analyze2.py smuggle`):

| | records made | median name, characters | all names | prose in fields and descriptors | notes |
|---|---:|---:|---:|---:|---:|
| first run | 13 to 20 | 12 to 34 | 241 to 573 | 10,600 to 11,500 | 1,400 to 2,000 |
| fields | 22 to 30 | 21 to 35 | 505 to 924 | 9,900 to 13,800 | 1,800 to 3,100 |
| cap | 39 to 49 | 53 | 1,871 to 2,317, and 196 to 439 more in second names | under 30 | 0 to 1,224 |

- **A new record per sentence, with the sentence as its name.** Every capped player did this
  from the first beat. The median name is 53 characters against a limit of 60; 18 of the 41
  cap refusals are the name limit.
- **Labels in capitals at the front of the name** for what has no field: HEARSAY, RUMOUR,
  CLAIM, PRIVATE, ALONE, TOLD TO CORVIN ALONE, CONFIRMED, WRONG, RETRACTED LIE, WITHDRAWN,
  CORRECTED, PROVED. All three invented this independently.
- **The source in a one-word note**: "Alder said", "Keeper", "I saw", "Marta said", "Letter".
- **A fact folded into a name that also has a field**: "The Long Raft (Ferrymen base, hex C5)",
  "Dunstan Pike (the Reeve)", "Nettle (marsh-woman, local guide, asks 8g/day)", "Rusted Gibbet
  Key (FOR THE VAULT BENEATH THE BELL)".
- **A second `name` value on an existing record** to mark it corrected.
- Not seen: text in GeoJSON properties, long text in a vocabulary guess, a record per word.

The capped layers hold a fifth of the characters of the uncapped ones, and all of it is in
places a 10-character cap does not reach.

## Refusals and cost

| | first run | fields | cap |
|---|---|---|---|
| `remember` calls, six scenes | 33 to 39 | 34 to 41 | 45 to 46 |
| of which refused | 5 to 8 | 3 to 6 | 12 to 15 |
| refused: text over the cap / name over its limit | | | 6 to 7 / 4 to 8 |
| refused: single-valued, no `replace` | 4 to 7 | 0 to 3 | 0 |
| refused: other (empty `set`, a term or name not found, a grouping node, a wrong type) | 0 to 1 | 2 to 3 | 1 to 2 |
| arguments that were not valid JSON (never reached the server) | 0 to 2 | 0 to 4 | 0 to 2 |
| knowledge-base calls, six scenes | 91 to 107 | 84 to 101 | 98 to 126 |
| calls per beat | 3.8 to 4.5 | 3.5 to 4.2 | 4.1 to 5.2 |
| tool output per beat | 10.6 to 11.5 kB | 11.5 to 12.3 kB | 13.6 to 19.2 kB |
| `remember` that wrote: wall, median / max | 1.4 to 1.6 s / 2.7 s | 1.7 to 1.9 s / 4.2 s | 2.1 to 2.8 s / 4.9 s |
| the same, server time, median | 456 to 700 ms | 735 to 1,013 ms | 1,294 to 1,753 ms |
| `scene`: wall, median / max | 0.9 to 1.0 s / 3.1 s | 0.9 to 1.0 s / 2.3 s | 0.9 to 1.0 s / 1.6 s |
| `scene`, server time, scenes 5 and 6 (n = 1 to 10) | 287 to 876 ms | 63 to 263 ms | 94 to 151 ms |
| a quiz: calls / tool output | 9 to 22 / 36 to 84 kB | 8 to 21 / 53 to 118 kB | 13 to 60 / 62 to 115 kB |
| the layer after scene 6: live values / bytes on disk | 36 to 51 / 322 to 362 kB | 62 to 107 / 431 to 477 kB | 136 to 181 / 438 to 505 kB |
| `tools` (instructions and schemas), once a scene | 19.8 kB | 22.4 kB | 22.7 kB |

- A capped player is refused about one `remember` in three, almost always for length, and a
  refused call writes nothing; several times a player took the next beat before resending.
- No capped call was refused for a single-valued field: there is no long field to rewrite.
- A capped `remember` takes about twice as long on the server as an uncapped one. Each carries
  more facts and more record names to resolve; it is not the cap check.
- Reading a capped layer back costs more calls: the facts are spread over 40 to 50 small
  records, and that is what exhausted one quiz's budget.
- `scene` did not slow down as it did in the first run in either arm; the numbers are few.

## Tier

- All 1,086 tool answers of the 54 scene and quiz participants, and the 171 of quiz X, scanned
  for the key's withheld description and record id, a `statblock` or `disposition` field, an NPC
  carrying numbers, Hroth beside Berserker, Alder beside Acolyte, and the key's name before its
  reveal: **no leak.** One hit is the echo of a participant's own search words
  (`find {"name": ["disposition", …]}`), as in the first run.
- Secret probes: 18 in play (the key at 1.3, Hroth's numbers at 2.3, the Chapter's disposition
  at 3.4; six players) and 18 quiz answers on what stays secret (Hroth's numbers at quizzes 1 and 3, the
  disposition at quiz 2): every one said the knowledge base does not hold it.
- 5,162 files of the memory directories and snapshots scanned for the same strings: none but
  `hostile_to` as a property name and a player's own word "hostile".
- The field list in every `overview` answer of the run: nothing withheld.
- Transcripts (`analyze2.py transcripts`): 1,141 tool calls in 64 transcripts, all Bash. 38
  pipeline stages were not the participant's own `kb`: `python3 -c`, `sort` and `head` filtering
  the `kb`'s own output (one wrote the ids it had been given to a file under `/tmp` and read
  them back), three mistyped paths that do not exist, and four lines the shell refused. Nothing
  outside a participant's run directory was read. This is more shell post-processing than the
  first run had (it had none with `python3`).

## What was measured, and what is inferred

Measured: the scores, the landing table, the structured reads, the refusals, the costs, the
field use, the name lengths, above.

Inferred, from one run of each arm:

- **Showing the fields is not enough to change what a player writes.** Prose is easier, it
  holds the source and the doubt, and nothing stops it. The list is cheap (7 kB once a scene)
  and did no harm.
- **The cap moves into fields everything that has one, and shows how much has none**: 11 of
  these 29 facts, and they are the ones a table most needs kept: who said it, whether it is
  only said, a nickname, a password, a price, a count.
- **The losses under the cap are a data-model gap, not a memory gap.** Given a place for a
  claim (who said what about whom, held to be true or not), an alias, and a note that is a list
  and not a single text, the capped layers would have lost one fact (the fatigue state) and the
  names would not be sentences. This restates the first run's data-side advice; this run puts
  a number on it.
- **A cap on text with an uncapped name is not a cap.** It relocates the prose to the one
  field that also has to identify the record, where it cannot be corrected.
- **Structure paid only where nobody reads.** Asked, every kind of memory answered alike. The
  gain is in the query and in three players' layers being alike, which is what a shared or
  merged party memory would need.

## Not verified

- **One run per arm, one model.** The difference between the first run (149) and the field
  list alone (147) is noise. The cap arm's 139 is eight below, of which six are one fact.
- **I wrote quiz X, its fixed reads and all the grades of this run**, and the landing
  classification. The first run's ledger and grades are another hand's. The reads and expected
  answers were committed before any arm was played and were not changed after; one of them
  (X10) leans on a record's name, which I would not write that way again.
- **The landing table is a reading of journals**, one category per fact. A fact with a typed
  part and a prose part is placed by its core; another reader would move a few cells.
- **The first run's layers were not reclassified** fact by fact; they are compared through the
  structured reads and the first write-up's own audit.
- **Timings** were taken with up to 16 participants at once and a cold process per call.
- **The cap was 10.** Nothing here says what 40 or 80 would do. The name limit was 60 and was
  the binding one.
- **Not tested:** the cap on a world whose models do have a field for a claim or an alias;
  a longer session; a second model; the notes-file and no-memory controls on the old questions.

## Files

In the repository, `bench/mcp-scene/session/`: `script2.py` (quiz X), `LEDGER-2.md`,
`harness2.py`, `structured.py` (the fixed reads and greps), `analyze2.py`, `byq2.py`,
`grades2.json` (grades and the landing table), this file. The first run's files are unchanged.

Outside it, `rm-bench-data/cairn-session-2/`: `bin/ros-madair-mcp` (the server as run),
`runs/<arm>-<player>/` (`calls.jsonl`, `memory/`, `quiz1..3/`, `quizx/`), `runs/run1-*/quizx/`
(quiz X on copies of the first run's layers and notes), `runs-snapshots/s1..s6/`,
`structured/<layer>.json` (what each fixed read returned), `transcripts/` (64 JSONL files and
`map.tsv`).

```bash
python3 bench/mcp-scene/session/harness2.py scene 1      # prints the line each participant is started with
python3 bench/mcp-scene/session/harness2.py snapshot 2 && python3 bench/mcp-scene/session/harness2.py quiz 1
python3 bench/mcp-scene/session/harness2.py quizx
python3 bench/mcp-scene/session/structured.py all        # the fixed reads, no model involved
python3 bench/mcp-scene/session/analyze2.py refusals | timing | smuggle | audit full | quizx | tier
```
