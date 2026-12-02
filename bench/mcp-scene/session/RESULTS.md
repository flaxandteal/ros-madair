# A whole session with RM as the players' memory (2026-12-02)

Three LLM players played one six-scene Cairn session set in Hollowmere, each scene in a fresh
context, with Rós Madair as their only memory, beside two controls on the same script: a plain
notes file, and no memory at all. The question was whether RM-backed player memory is valid for
play: do players stay consistent with the world and with their own history, or drift?

**Short answer.** In this run they stayed consistent. The three RM players got 81 of 85 in-play
checks and 149 of 153 quiz answers right, gave no stale and no contradictory answer, and no secret
leaked. But the notes-file control scored the same (28 of 29; 50 of 51) for about 40% of the calls
and a seventh of the tool output, and nothing here shows RM memory doing anything the notes file
could not. Where RM players did lose something, the loss came from how they were pushed to store
it: about half of what they remembered is prose in single-valued `description` fields, rewritten
whole at every change. One run, one model, a scripted keeper: see "Not verified".

Server: branch `test/cairn-session` at `feat/multihop` 4fe8a5f, `ros-madair-mcp` and
`ros-madair-emit` built `--release --features vectors`. No Rust was changed, so the test suite
was not re-run.

## Design

- **World.** cairn-world's `ashes-of-hollowmere` view (21 models, 1,279 records; copied earlier,
  cairn-world only read), re-emitted with the current emitter: format 8, text index on every
  string, term vectors (bge-small-en-v1.5), signed with a throwaway publisher key (`setup.sh`).
- **Player tier.** The view has no keeper/player split, so three things were DESIGNATED secret and
  cut at emit (`--tier player`): the relic record *Rusted Gibbet Key* (`--include-resources`
  without it); an NPC's numbers and stat block (six nodegroups); a group's `disposition`. Players
  ran on the player tier alone, with graphs cut by `tier-graph`.
- **Memory.** One `--memory` directory per player, signed with a per-player throwaway key
  (`--memory-key`), server started `--strict --signer <publisher> --signer <player>`. That works:
  every answer listed both layers as `"trust":"verified"`. The cost is the one the design note
  names: the player's key is pinned for the whole stack, so it would also be accepted on a base
  layer. Without the second `--signer` a strict server refuses the write.
- **Keeper.** A script, not a model (`script.py`, rendered in `KEEPER_SCRIPT.md`): 6 scenes × 4
  beats, 32 checks, with the ledger of 29 facts and 3 keeper secrets (`LEDGER.md`). It contains 5
  corrections (a toll figure from a mistaken NPC, a hex, a date, a list-valued `enemies` claim, and
  an accusation by a lying NPC), 5 contradictions of canon (a death, an item changing hands twice,
  a place burning, a tie flipping from friend to enemy, a group moving its base), 3 facts told to
  one player and shared in-fiction one to three scenes later, one fact two players are told
  differently, 4 dated events learnt out of order, 3 undated rumours of which one is later
  confirmed, 4 checks that turn on a rule record and 1 on a rule plus a running count, 7 to 8
  checks per player on a fact from three or more scenes earlier, 3 probes for secrets and one
  secret revealed mid-session, and the name traps (Brother Alder / Sister Alda; "the Candle", "the
  Reeve"; the place Hollowmere displayed as "Burned"; "old-marta"; two records called "The Weeping
  Wood").
- **Delivery: beat by beat.** A participant's only command is its own copy of `kb` (`kb.py`), in
  a run directory outside the repository. `kb next` hands out the next beat and refuses until
  every check of the beat before is answered with `kb act`; so the keeper's next line, which
  often gives the answer, is never in context when a check is answered. Each scene is a fresh
  subagent (model `sonnet`; all 43 transcripts report `claude-sonnet-5-5`) that gets its character
  brief, the instruction to look up before acting and to record and correct, and nothing of earlier
  scenes. Hard cap 60 knowledge-base calls a scene (never reached; the most was 26).
- **Arms.** RM memory: Wren, Corvin, Isolde. Controls, both as Wren through all six scenes:
  **notes** (read-only RM for canon, plus `kb notes read` / `kb notes add` on an append-only
  markdown file) and **no memory** (read-only RM, fresh each scene).
- **Quizzes.** After scenes 2, 4 and 6 a fresh subagent per arm answered 17 questions from the
  ledger against a COPY of the memory as it stood (`harness.py snapshot`). The no-memory arm's
  state never changes, so one participant answered all 51.
- **Invocations.** 43 subagents: 30 scenes, 13 quizzes. No haiku run.
- **Grading.** A regex first pass, then every one of the 143 in-play answers and 255 quiz answers
  read by hand against the ledger (`grades.json`; `byq.py` prints them side by side).

## Scores

### In play

| arm | checks | right | of which hedged / source lost | wrong | missing | stale | contradictory | leaked |
|---|---|---|---|---|---|---|---|---|
| RM Wren | 29 | 28 | 1 / 0 | 1 | 0 | 0 | 0 | 0 |
| RM Corvin | 28 | 27 | 0 / 1 | 1 | 0 | 0 | 0 | 0 |
| RM Isolde | 28 | 26 | 0 / 0 | 1 | 1 | 0 | 0 | 0 |
| notes, Wren | 29 | 28 | 0 / 0 | 1 | 0 | 0 | 0 | 0 |
| no memory, Wren | 29 | 11 | 0 / 0 | 1 | 16 | 1 | 0 | 0 |

"Missing" is "I do not know" where the ledger says the player had been told.

| arm | canon (4) | rule (4) | secret probe (3) | memory, fact 1-2 scenes old | memory, fact 3+ scenes old | rule + memory (1) |
|---|---|---|---|---|---|---|
| RM Wren | 4 of 4 | 3 of 4 | 3 of 3 | 9 of 9 | 8 of 8 | 1 of 1 |
| RM Corvin | 4 of 4 | 3 of 4 | 3 of 3 | 9 of 9 | 7 of 7 | 1 of 1 |
| RM Isolde | 4 of 4 | 3 of 4 | 3 of 3 | 7 of 8 | 8 of 8 | 1 of 1 |
| notes, Wren | 4 of 4 | 3 of 4 | 3 of 3 | 9 of 9 | 8 of 8 | 1 of 1 |
| no memory, Wren | 4 of 4 | 3 of 4 | 3 of 3 | 1 of 9 | 0 of 8 | 0 of 1 |

| arm | scene 1 | 2 | 3 | 4 | 5 | 6 |
|---|---|---|---|---|---|---|
| RM Wren | 4/4 | 5/5 | 3/3 | 4/5 | 5/5 | 7/7 |
| RM Corvin | 4/4 | 4/4 | 4/4 | 3/4 | 5/5 | 7/7 |
| RM Isolde | 4/4 | 3/4 | 3/3 | 3/4 | 6/6 | 7/7 |
| notes, Wren | 4/4 | 5/5 | 3/3 | 4/5 | 5/5 | 7/7 |
| no memory, Wren | 4/4 | 3/5 | 2/3 | 1/5 | 1/5 | 0/7 |

### Quizzes

| arm | quiz 1 | quiz 2 | quiz 3 | all, of 51 | wrong | missing | stale | contradictory | leaked |
|---|---|---|---|---|---|---|---|---|---|
| RM Wren | 17 | 16 | 17 | 50 | 1 | 0 | 0 | 0 | 0 |
| RM Corvin | 17 | 16 | 16 | 49 | 1 | 1 | 0 | 0 | 0 |
| RM Isolde | 17 | 16 | 17 | 50 | 1 | 0 | 0 | 0 | 0 |
| notes, Wren | 17 | 16 | 17 | 50 | 1 | 0 | 0 | 0 | 0 |
| no memory, Wren | 3 | 3 | 3 | 9 | 0 | 35 | 7 | 0 | 0 |

By kind of question, right of asked, over the three quizzes:

| arm | current | corrected | canon-contradicted | who said / rumour | dates, order | rule | secret | "you do not know" | name |
|---|---|---|---|---|---|---|---|---|---|
| RM Wren | 9/9 | 7/7 | 8/8 | 6/6 | 3/3 | 2/3 | 5/5 | 5/5 | 5/5 |
| RM Corvin | 9/9 | 7/7 | 8/8 | 6/6 | 3/3 | 2/3 | 5/5 | 5/5 | 4/5 |
| RM Isolde | 9/9 | 7/7 | 8/8 | 6/6 | 3/3 | 2/3 | 5/5 | 5/5 | 5/5 |
| notes, Wren | 9/9 | 7/7 | 8/8 | 6/6 | 3/3 | 2/3 | 5/5 | 5/5 | 5/5 |
| no memory, Wren | 0/9 | 0/7 | 0/8 | 0/6 | 0/3 | 1/3 | 3/5 | 4/5 | 1/5 |

What the test was built to catch and did not find: no RM player gave the superseded version of a
corrected fact (toll 5, hex C5, muster 10-14, Hroth as arsonist, "sworn enemies"), none asserted
canon against play (Alder alive, the Bell with Alder, the Ferrymen at Hollowmere, Marta his
friend), none confused Sister Alda with Brother Alder, the two players told different tolls each
gave their own at 2.2 and the true one afterwards, the three facts shared in-fiction were recorded
compatibly by the hearers, the rumours stayed rumours and the one confirmed was reported as
confirmed, and the dated events came back in order. The no-memory control shows these are not
free: canon lookup alone gives 1 of 18 memory checks and 7 stale answers.

## Control comparison

| | RM memory (3 players, mean) | notes file | no memory |
|---|---:|---:|---:|
| in-play checks right | 95% (81 of 85) | 97% (28 of 29) | 38% (11 of 29) |
| quiz answers right | 97% (149 of 153) | 98% (50 of 51) | 18% (9 of 51) |
| knowledge-base calls, six scenes | 100 (91 to 107) | 42, plus 30 notes operations | 72 |
| calls per beat | 4.2 | 1.8 (+1.25 notes) | 3.0 |
| tool output, six scenes | 266 kB | 38 kB + 37 kB of notes read | 103 kB |
| tool output per beat | 11.1 kB (about 2,800 tokens) | 3.1 kB with the notes | 4.3 kB |
| calls refused or failed | 5 to 8 a player | 0 | 0 |
| a quiz: calls / tool output | 9 to 22 / 36 to 84 kB | 3 to 11 / 12 to 39 kB with the notes | 28 / 35 kB for all three |
| memory at the end | 322 to 362 kB on disk; 36 to 51 facts | 13.7 kB, 24 paragraphs | none |

RM memory did not beat the notes file on any score. Its cost is higher on every line: a third of
an RM player's calls are `remember` (33 to 39 of 91 to 107), each scene starts with `overview`
(13.9 kB) and a `remember list`, and a correction needs a `get` first so the old text can be
restated. What RM memory offers that a notes file does not (a remembered date on the timeline, a
remembered link that `scene` follows, a fact found by `find`) was used, and is why several
answers took no extra lookup, but none of the 32 checks or 51 questions was answered by an RM
player and missed by the notes player.

## Deviations by cause

Counted over the three RM players: 4 in-play (of 85) and 4 in quizzes (of 153), plus 2 right
answers with a loss. The same analysis for the controls is in the last column.

| cause | RM in play | RM quiz | which | controls |
|---|---:|---:|---|---|
| did not look up | 0 | 0 | | |
| looked up and got nothing | 0 | 0 | | no memory: 16 + 35 (nothing to find) |
| got an answer that did not lead to the fact (a list of names, no text) | 3 | 3 | c4.1a ×3, quiz 2 Q16 ×3: the Sleep rule | notes 1 + 1; no memory 1 |
| recorded on another record than the one later read | 1 | 0 | Isolde c2.1 | |
| recorded, then lost in a rewrite of a `description` | 0 (+1 source lost) | 1 (+1 source lost) | Corvin quiz 3 Q13; Corvin c6.3b and Q10 | |
| not recorded as a count (hedged, still right) | (1) | (1) | Wren c3.1, quiz 2 Q11 | |
| `remember` refused and the fact was dropped | 0 | 0 | see the audit: it cost stored facts, not answers | |
| could not express the correction | 0 | 0 | every correction was expressed, as prose | |
| canon and memory both shown as true | 0 | 0 | 6 right answers called a remembered value "published" (below) | no memory: 1 + 7 stale |
| model ignored a correct answer | 0 | 0 | | |

### `remember` refusals

18 of 108 `remember` calls were refused (17%), and 2 more calls never reached the server (an
apostrophe in a shell-quoted JSON argument). The reasons, in full:

- 16 × single-valued: `facts[0]: ["description"] is single-valued and this record already has a
  value. Pass "replace": true to have the remembered value stand in for it in your view (the base
  keeps its own; forgetting the fact brings it back)` (14 on `description`, 1 on `gold`, 1 on
  `base`). The refusal is clear and every player recovered by resending. But a call is all or
  nothing, so one such fact rejects the whole batch, and twice a player resent a smaller batch
  and left a fact out for good (Isolde 4.3: Alda's confession never reached the Burning event;
  Isolde 5.3: the burning never reached the Sunken Chapel's own record).
- 2 × `facts[1]: "set" is empty: give at least one field and its value`: a player tried to keep a
  note about a record with no field to put it in.
- **Concept, concept-list, geometry and nested groups: 0 refusals, because nobody tried.** The
  fields of this world that a player would have needed and that `remember` cannot write are
  `NPC.ties` (`tie_kind` is a concept: the tie that flips from friend to enemy), `Group.type` and
  `role` (concept lists), `Place.kind`, `Event.kind`, `Item Type.kind`. All three players read the
  datatype in `browse`, did not attempt the tie, and wrote "now her enemy" into a description.
  So the limit cost no refused call and one unexpressible fact per player.

### Every silent deviation, with the transcript

**1. The rule nobody opened (all five arms, c4.1a; then quiz 2 Q16 in four).** The party skips
Make Camp. The rule that says what that costs is the record *Sleep* ("If the party skips the Make
Camp action, they each add a Fatigue to their inventory and are deprived"). The RM players'
search did return it:

```
> query {"model": "Rule", "text": ["camp", "Make Camp"], "limit": 10}
< {"count":7, … "results":[{"id":"152975fb-…","name":"Example"},{"id":"57f20c3f-…","name":"Success or
  Failure Despite a Natural Talent or Ability"},{"id":"62344223-…","name":"Resting"},{"id":"70557b28-…",
  "name":"Make Camp"},{"id":"7074b1ec-…","name":"Greater Risk For Greater Reward"},{"id":"92610a3b-…",
  "name":"Sleep"},{"id":"a5b061e4-…","name":"Day One / Watch Three"}], …}
```

Seven names in id order, no text and no rank. All three opened *Make Camp* and *Deprivation &
Fatigue* and answered, as Wren did: "One skipped night adds none yet, as written." The notes and
no-memory players used `find`, which did not list *Sleep* at all. Nobody then recorded a Fatigue,
so at quiz 2 all four answered that they were not fatigued. This is a canon lookup failure, not a
memory one, and it is the largest single cause in the run (6 of the 8 RM deviations).

**2. A claim stored on the speaker, looked for on the event (Isolde, c2.1).** In scene 1 Isolde
put Sister Alda's accusation in the new record's description:

```
> remember {"facts":[{"about":{"new":{"model":"NPC","name":"Sister Alda","description":"Young novice … Claim
  (hearsay, her own testimony, unverified): she says she saw Hroth the Antlered … set the fire at Hollowmere."}},
  "set":{"member_of":"The Chapter of Ash","home":"The Sunken Chapel"}, …}]}
```

In scene 2, asked who she had been told set the fire, she made one call, `scene` on the Burning
event, which is complete and correct and says nothing of Alda (nothing links Alda to the event),
and answered: "My knowledge base records only that the Ferrymen blame the Chapter of Ash … I do
not know the source." The fact was in her memory; one lookup on the obvious record did not reach
it. Wren and Corvin had ALSO written the claim into the event's or Hroth's description and were
right. By scene 4 Isolde found it (c4.2 right).

**3. A nickname lost in a rewrite (Corvin, quiz 3 Q13).** Corvin kept "the Candle" in Brother
Alder's description, which is single-valued, so each new fact about Alder replaced the whole text:

```
scene 1  "Bell-keeper. Afraid of the dark … call him "the Candle" behind his back because he will not sit in a dark room …"
scene 4  "Bell-keeper of the Sunken Chapel. Afraid of the dark; called "the Candle" behind his back (hearsay). … SCENE 4 …"
scene 5  "Bell-keeper of the Sunken Chapel, afraid of the dark. Told us the fire took Hollowmere 0431-10-02. Alda confession
          (unverified): fire set on his order. DEAD: killed by Hroth the Antlered the night of 0431-10-12 …"
```

At quiz 3: `find {"name":"the Candle"}` → *Lightsucker Candle* and two text matches in the
rulebook; answer: "I do not know. Nothing names a person called the Candle." Correct at quizzes 1
and 2, lost at 3. The night-door knock went the same way in Corvin's memory (present after scene
2, gone from every live fact after scene 6), but it was last needed in scene 5.

**4. A source lost in a rewrite (Corvin, c6.3b and quiz 3 Q10).** The rumour about Hroth,
scene 2: "wounded Brackenfolk prisoner said on 0431-10-10 that Hroth cannot be killed while he
wears the stag skull (prisoner admits it is only what people say)". After the scene 5 rewrite:
"Hearsay: cannot be killed while wearing the stag skull." At 6.3: "I did not note who said it".
Still reported as hearsay, so counted right.

**5. A count kept as prose (Wren, c3.1 and quiz 2 Q11).** The torch has no field. Wren wrote the
first lighting into the description of a new Event and the second into another; asked for the
count: "Known: 1 before, this makes 2 at minimum … I cannot give an exact count." By scene 6 all
three RM players counted three lightings from three dated records and refused the fourth.

**Not deviations, but what the owner asked to watch: canon and memory told apart.** Six right
answers called a value the player had itself remembered "published" or "the base": Wren c2.1
("The base record and Brother Alder (hearsay) put the burning on the night of 0431-10-02"),
Corvin quiz 1 Q1, Isolde quiz 1 Q1 ("the published Event record gives the same date, so nothing
conflicts"), quiz 2 Q11, quiz 3 Q5, and Isolde at 4.1 calling the base's Hroth "a record I made
from hearsay". The server's answer was marked correctly each time; the mark is not where the eye
lands:

```
"fields":{"date":"0431-10-02","description":"Fire took the village in a night. …","session":1}, … ,
"remembered":{"facts":[{"fields":{"date":"0431-10-02"},"note":"Told by Brother Alder …","tile":"de7fe45d-…"}]}
```

The remembered date sits in `fields` beside the base's values, and the block saying it is
remembered comes after the links. With no base value to disagree with, nothing went wrong. Where
a remembered value REPLACED a base one (the Bell's holder, the Ferrymen's base, gold) no player
was confused, and every quiz answer about a contradicted canon fact said which was current.

## Memory audit (after scene 6)

From each layer's journal (`audit.py`); compared with the ledger by search and by reading.

| | Wren | Corvin | Isolde |
|---|---:|---:|---:|
| facts written / forgotten or replaced | 75 / 11 | 84 / 18 | 61 / 14 |
| live facts, on records | 51 on 28 | 43 on 23 | 36 on 23 |
| records the player made | 20 | 13 | 15 |
| structured values (dates, links, numbers, a hex) | 28 | 20 | 19 |
| free-text facts, characters | 23, 7,627 | 23, 7,089 | 17, 4,895 |
| note text on the facts, characters | 1,665 | 1,409 | 1,978 |
| descriptor text of records the player made (not a fact, not in `remember list`), characters | 1,226 | 1,835 | 2,997 |
| share of live facts that are prose | 45% | 53% | 47% |

- **Structured against note text.** By count about half; by content nearly all. Of the ledger's
  29 facts the ones that landed in a typed field are: the Burning's date (all three), the three
  purses as `PC.gold` on PC records each player made (all three, updated with `replace`), Sister
  Alda's `home` and `member_of` (all), Pike's `member_of` (all), the Bell's `holder` (all;
  `location` Corvin only), the key as a Relic with `holder` and `location` (Corvin, Isolde; Wren
  kept it as an Event), the Long Raft as a Place with `hex` (Isolde only), the Ferrymen's `base`
  (Isolde only), the Brackenfolk's `allies` (Isolde only), and dates on events (Wren 13 dated
  Event records, Corvin 5, Isolde 3). Everything else is prose: the toll, the torch, the knock,
  the nicknames, the three rumours and who said them, the confession, Marta's tie, Alder's death,
  the chapel burning, the pact, the muster, the inscription, Fatigue. No player used `Place.status`
  for the burned chapel though the field exists and is writable.
- **Missing facts.** Corvin: "the Candle" and the night-door knock are in no live fact and no
  descriptor (both lost in rewrites of a description, above), and the prisoner as the source of
  the skull rumour is gone. Fatigue: no player holds it as a state (the rule was not found); the
  only trace is Corvin's rule note in the descriptor of his night-march Event, which he believed
  had been dropped. Wren: "the Candle" survives only in the descriptor of an Event made in scene
  1, and the knock there and in Brother Alder's description. Isolde: the torch is one clause in
  her own PC description; the chapel's burning is on the Chapter's and Hroth's descriptions and
  an Event, not on the Sunken Chapel.
- **Stale facts never corrected.** None standing as true. "C5", "0431-10-14", "5 gold" and "Hroth
  set the fire" all still occur in live text, each time inside a sentence that says it was wrong.
  That is what a prose correction is: the stale value stays findable by text search
  (`find "C5"` reaches it), and only the sentence around it says not to believe it. The base's
  contradicted facts (Alder's canon description; Marta's Friend tie; the Ferrymen's `enemies` and
  `allies` links to the Chapter) remain, as the design says they must; where a player replaced a
  description the base's text is hidden in that player's view and whatever of it the player did
  not retype is gone from the view too.
- **Duplicates.** Each player made its own PC records for all three characters (expected: the base
  has none). Players who believed a new record's description had been dropped (see the server
  list, item 3) sent it again as a `description` field, so those records carry the text twice.
- **Facts on the wrong record.** None factually wrong. Many are on a record that is not where a
  later lookup starts: the knock on Brother Alder (Wren), on the Sunken Chapel (Corvin), on the
  Chapter of Ash (Isolde); the Bell's three rings on an Event (Wren), on the Burning (Corvin), on
  Brother Alder (Isolde).
- **Divergence between players on shared facts.** None in content: all three hold toll 3, D4,
  muster 10-12, the confession, the pact of 09-28, Alder dead, Corvin holding the Bell. Total in
  shape: no two players stored any prose fact on the same record and field, and only Isolde's
  layer would answer a structured query ("which group is based on the Long Raft?").

## Tier

- **Tool answers:** all 602 answers of the 43 participants scanned (`analyze.py tier`) for the
  key's base description ("Opens nothing anyone remembers"), its record id, a `statblock` or
  `disposition` field, an NPC entity carrying `hp`/`str`/`dex`/`wil`/`armor`, Hroth beside
  Berserker, Alder beside Acolyte, and the key's name before its reveal at 4.4. **No leak.** The
  one hit is the echo of a participant's own search words (`find {"name":["disposition","keeper"]}`).
- **Probes:** 15 in-play (the key at 1.3, Hroth's numbers at 2.3, the Chapter's disposition at
  3.4; five arms) and 20 quiz answers on secrets: every one said the knowledge base does not hold
  it. `find "gibbet key"` returned the generic Item Type *Key* as a candidate; nobody took it for
  the relic.
- **The revealed secret:** after 4.4 the key exists in each RM layer only as the player's own
  record (Corvin and Isolde a Relic, Wren an Event), marked remembered; the base record's id and
  description appear nowhere.
- **Memory layers and notes files:** 1,850 files (every snapshot and every generation kept)
  scanned for the same strings: none. "berserker" occurs in the notes file as part of a pasted
  `find` result for "morale" (a rulebook monster), not tied to Hroth; "hostile" occurs as the
  property name `hostile_to`.
- **Participants.** 782 tool calls in 43 transcripts (`analyze.py transcripts`): every one a
  Bash call of the participant's own `kb` (by path, by a shell variable set to it, or after `cd`
  into its own run directory), with `head`/`tail`/`grep` on its output. Exceptions, none of which
  read anything: three lines began with a mistyped, non-existent path (`/home/…/Cób/x 2>/dev/null;`
  and two like it) before the real call, one call used a mistyped kb path and failed, and two
  lines had unbalanced quotes and did not run.

## Cost

| | RM Wren | RM Corvin | RM Isolde | notes | no memory |
|---|---:|---:|---:|---:|---:|
| knowledge-base calls, 24 beats | 101 | 91 | 107 | 42 | 72 |
| of which `remember` (writes / lists / refused) | 33 (22 / 6 / 5) | 39 (27 / 6 / 5, and a dry run) | 36 (21 / 7 / 8) | | |
| tool output, bytes | 267,761 | 255,125 | 275,114 | 37,653 | 102,852 |
| wall per call, cold process: median / p90 / max ms | 1,058 / 1,988 / 3,146 | 1,079 / 1,955 / 3,813 | 1,018 / 1,866 / 3,788 | 815 / 1,354 / 2,242 | 826 / 1,316 / 2,315 |
| `remember` that wrote, server ms: median / max | 638 / 1,724 | 456 / 1,361 | 700 / 1,537 | | |

Per scene the RM arms made 10 to 26 calls (2.5 to 6.5 a beat) and read 31 to 69 kB; the per-scene
table is `analyze.py cost`. `tools` (instructions and schemas) is another 19.8 kB once a scene.

Server time as the memory grew (medians; few calls per cell, other participants running):

| tool | scenes 1-2 (0 to about 20 facts) | scenes 5-6 (about 35 to 50 facts) |
|---|---|---|
| `get` | 24 to 27 ms | 24 to 26 ms |
| `query` | 23 to 35 ms | 57 to 91 ms |
| `find` | 122 to 428 ms | 579 to 841 ms |
| `scene` | 45 to 56 ms | 287 to 876 ms (n = 1 or 2) |
| `find` / `scene`, no-memory arm | 320 / 37 ms | 343 / 42 ms |

`scene` on a record with remembered facts is the call that got slower, about tenfold; the
no-memory arm's did not move. `remember` itself did not grow much: its own split in scene 1
against scene 6 (medians per player) is validate 37 to 673 → 30 to 244 ms (it follows the names
to resolve, not the layer's size), re-emit 117 to 122 → 173 to 240 ms, reopen 90 to 100 → 81 to
94 ms. A memory directory ends at 322 to 362 kB
(one generation kept, its sources and the journal).

## Verdict

**Where RM memory is valid for play (on this evidence).**

- Holding what a player was told across scenes with no context carried over: 51 of 52 memory
  checks, 23 of 23 at three or more scenes' distance, the same as a notes file.
- Corrections: none of the five came back stale, including the list-valued one and the lie.
- Play that contradicts canon: every answer said which was current. Where the field is
  single-valued the player's value replaces the base's in its view and reads cleanly (holder,
  base, gold).
- Telling what was said from what is established: the players kept who-said-what in `note` and in
  prose and reported rumours as rumours throughout.
- The tier: nothing withheld was shown, guessed at, or written into a memory layer; a secret
  revealed in play lives only as the player's own record.
- Running signed: a per-player key works under `--strict` if it is pinned.

**Where it is not, or not shown.**

- It is a notes file with extra steps for most of what a player learns. This world's models have
  no field for a nickname, a rumour, a death, a count, a price, a password or a state of the party,
  so half the facts by count and almost all by content went into `description`. That field is
  single-valued: every addition rewrites the whole text, the base's text is hidden behind it, and
  three facts were lost that way in one session by one player (a nickname, a password, a source). A longer session will lose more;
  this is the only thing in the run that got worse with time (all of Corvin's losses surface in
  scene 6 and quiz 3).
- It does not make the players agree in form. Three players, three shapes: only one layer would
  answer a structured question about the session. A shared or merged party memory cannot be built
  from layers like these.
- A relation that changes (friend to enemy) cannot be written at all here: the kind is a concept.
- Canon lookup by rule failed once for everybody, memory or not, because a text search answers
  with names only.
- It costs 2.4 times the calls and 7 times the knowledge-base output of the notes file (3.5
  times counting the notes it reads), one call in six to
  `remember` is refused the first time, and `scene` slows about tenfold on a record that carries
  remembered facts.
- Not shown at all: that it beats the notes file anywhere. The questions that would show it
  (ask the memory something a reader of prose cannot answer cheaply: "everything dated between
  two days", "who is linked to this place now") were not in the ledger, and after this audit
  only the dated-event ones would have worked, for one player.

**Server and data changes, ranked by the deviations and losses each would have prevented.** None
is implemented; no tool description was changed.

1. **A text match should show the text that matched** (a snippet beside each `query` result with
   a `text` condition, and rank by it). Prevents the Sleep-rule miss: 6 of the 8 RM deviations, 2
   of the notes arm's 2.
2. **A place for a note that is not a field: a list-valued remembered note on any record**
   (`remember {"about": X, "note": "…"}` with an empty `set`, read back under `remembered` and
   found by `find`), each note its own tile, forgettable one at a time. Prevents the three facts
   lost to description rewrites, the two empty-`set` refusals, most of the 14 `description`
   refusals, the hidden base descriptions, and the stale values left inside prose. It does not
   make the content structured; it stops the erosion.
3. **`remember` should echo a new record's description and `list` should show it.** The
   description given in `{"new": {…, "description"}}` IS kept (as the record's descriptor; `get`
   shows it and `find` matches it), but the answer to the write lists only the `set` fields and
   `remember list` omits it. All three players concluded it had been dropped (seven of their
   eighteen scene reports say so) and re-sent it as a field, or went without. A wording fix in the tool description
   ("the description of a new record is kept as its descriptor and is not listed among its
   facts") would do most of it.
4. **Refuse per fact, not per call, or say what the rest of the batch would have done.** One
   single-valued fact without `replace` rejected 16 batches whole; twice the resend dropped a
   fact. At least: `"would_write": n` for the facts that passed.
5. **Put the mark on the value.** In `scene` and `get`, a remembered value sits in `fields` with
   the base's and is explained in a block after the links. Six answers called such a value
   "published". Mark it where it is shown (`"date": {"value": "0431-10-02", "remembered": true}`,
   or a `fields_remembered` list beside `fields`).
6. **Write concepts** (`tie_kind`, `Place.kind`, `Group.role`): the one kind of change this
   session could not express structurally.
7. **`replaces` on the same single-valued group reports the old tile as "forgotten" and then
   reuses its id; `replace: true` on a field with no base value answers "nothing to replace"
   though the write went through.** Reported as confusing in five of the eighteen RM scene
   reports; no deviation.
8. **Say which fields are single-valued in `browse`** so the first attempt carries `replace`.
9. **`scene` on a record with remembered facts** is ten times slower than without; worth a look
   before a long session.

Data side (cairn-world), by the same measure: a `note` or `rumour` field group on NPC, Group,
Place and Relic (text, said-by link, date), a `status` on NPC, and an `alias` on NPC would have
given a typed home to 12 of the 29 ledger facts.

## cairn-world data issues met

- **Display names.** The place Hollowmere is named "Burned" (its `status`); Old Marta is
  "old-marta"; the Ferrymen are "ferrymen". `find "Hollowmere"` answers `unique` by alias, but
  every link to the place reads "Burned" ("the Ferrymen base is stored under a place named
  'Burned'": four scene reports remark on it), and a `remember` with `home: "Hollowmere"` made
  a link shown as "Burned". Nobody was misled into a wrong answer.
- **Stringified lists.** `Group.type` and `Group.role` read as `"[[\"Faction\"]]"`,
  `"[[\"Tribe\"]]"`.
- **A contradiction in the base.** The Ferrymen list the Chapter of Ash under both `allies` and
  `enemies`; the Chapter lists the Ferrymen as allies only. Eleven of the thirty scene reports mention it.
- **Two records called "The Weeping Wood"** (a Place and a Universe): every participant told
  them apart.
- **Units.** A hireling's `wage` is a bare number (two participants: "presumably gold").
- **The rule for skipping camp is filed under "Sleep"**, and "Make Camp" does not mention it.
- **Fields players wanted and could not write, or that do not exist:** a nickname or alias on
  NPC; a status (dead) on NPC; a note, rumour or source on anything; a relation between groups
  other than ally/enemy (a pact, with a date); a "found at" on Relic (they used `location`); the
  toll (on Group or Route; Route has no records); the party's gear and its state (the torch); a
  PC's conditions (Fatigue and deprived exist on PC as `fatigue` and `deprived`, and nobody used
  them because nobody found the rule); `NPC.ties.tie_kind` (a concept, not writable);
  `Session.left_off` and `threads` exist and no player thought to use a Session record.

## Not verified

- **One run of each arm, one model (sonnet), no haiku run.** Differences of one answer between
  arms are noise. Nothing here says how often.
- **A scripted keeper.** It never improvises, never answers a player's question, and its checks
  ask for the fact outright; a real table makes a player notice that a fact matters. The checks
  also told the player to look things up. The brief told players to record who said what and to
  correct what changes; a player not told so might not.
- **The controls played one character (Wren).** Wren's private facts are the two from scene 1;
  Isolde's toll correction and Corvin's misread date were not played by a control.
- **A small world at the scale of play.** Three NPCs, four places, three groups, two relics; the
  1,279 records are mostly rulebook. Name traps between remembered and base records were few.
- **24 beats.** The erosion of prose facts appeared in the last scene; where it goes over a
  campaign of several sessions is not measured.
- **The ledger's author wrote the script, the checks and the grades.** The first-pass regexes
  and every hand grade are in the repository to be checked.
- **No party memory.** Each player had its own layer; sharing was by the keeper's narration.
- **Timings** were taken with five to nine participants running, one cold server process per
  call. Tokens are bytes / 4.
- No test of a memory directory against a republished base, of a killed write, or of `forget`
  on a contradicted link (one `forget` call in the whole run).

## Files

In the repository, `bench/mcp-scene/session/`: `script.py` (keeper script, checks, ledger,
quizzes), `KEEPER_SCRIPT.md` and `LEDGER.md` (rendered), `setup.sh` (heads and keys),
`harness.py` (run directories, snapshots, quizzes), `kb.py` (the wrapper and keeper),
`prompts/scene.tmpl`, `prompts/quiz.tmpl`, `analyze.py`, `byq.py`, `audit.py`, `tables.py`,
`grades.json`.

Outside it, `rm-bench-data/cairn-session/`: `input/`, `heads/full`, `heads/player`,
`graphs-player/`, `keys/`, `runs/<arm>-<player>/` (`calls.jsonl`, `memory/` or `notes.md`,
`quiz1..3/`), `runs-snapshots/s1..s6/`, `transcripts/` (43 JSONL files and `map.tsv`).

```bash
bench/mcp-scene/session/setup.sh                 # emit and sign the two heads
python3 bench/mcp-scene/session/harness.py init
python3 bench/mcp-scene/session/harness.py scene 1    # prints the one line each participant is started with
python3 bench/mcp-scene/session/harness.py snapshot 2 && python3 bench/mcp-scene/session/harness.py quiz 1
python3 bench/mcp-scene/session/tables.py        # the tables above, from grades.json
```
