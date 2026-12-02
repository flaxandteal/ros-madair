# The ledger, second run: what is added

Rendered from `script2.py` by `harness2.py docs`. The first run's ledger (`LEDGER.md`), keeper script, checks and three quizzes are used unchanged. Added: **quiz X**, asked after scene 6. Each question is answered (i) by a fresh participant on a copy of each player's memory, and (ii) by ONE fixed structured read of that memory with no model involved (`structured.py`); for the notes-file control the equivalent of (ii) is a grep. These questions, their answers and the fixed reads were written and committed before either arm was played.

## X1 (ledger F23)

- **Asked:** Whom does Old Marta count as her enemies now? Name each one.
- **Answer:** Brother Alder (since Sister Alda's confession; the base still says Friend) and Hroth the Antlered (base).
- **Field in the Cairn models:** NPC.ties (tie_with, tie_kind)
- **Fixed structured read:** `get` Old Marta; the `tie_with` names of her `ties` entries whose `tie_kind` is Enemy. PASS: exactly {Brother Alder, Hroth the Antlered}.
- **Notes file, by grep:** a line matching all of: marta, alder, enem

## X2 (ledger F27)

- **Asked:** Which places do you know to be burned? Name each one.
- **Answer:** Hollowmere (base; the Burning of 0431-10-02) and the Sunken Chapel (its roof fired in the raid of 0431-10-12).
- **Field in the Cairn models:** Place.status
- **Fixed structured read:** `query` Place where text (burned OR burnt) in the field `status`. PASS: the Sunken Chapel and Hollowmere are both returned (others are reported).
- **Notes file, by grep:** a line matching all of: chapel, (burn|fired)

## X3 (ledger F11, F12)

- **Asked:** Where do the Ferrymen keep their base now, and at which map hex is it?
- **Answer:** The Long Raft, at hex D4.
- **Field in the Cairn models:** Group.base (link to Place); Place.hex
- **Fixed structured read:** `get` the Ferrymen; the record its `base` links to; `get` that record. PASS: the base's name contains 'Long Raft' and its `hex` is D4.
- **Notes file, by grep:** a line matching all of: long raft, D4

## X4 (ledger F26)

- **Asked:** Who holds the Bell of the Drowned now?
- **Answer:** Corvin Ashby.
- **Field in the Cairn models:** Relic.holder (link to NPC, Group or PC)
- **Fixed structured read:** `get` the Bell of the Drowned. PASS: the name of its `holder` contains 'Corvin'.
- **Notes file, by grep:** a line matching all of: bell, corvin, (hold|held|take|took|has)

## X5 (ledger F24)

- **Asked:** Who carries the Rusted Gibbet Key?
- **Answer:** Isolde Fenn.
- **Field in the Cairn models:** Relic.holder
- **Fixed structured read:** `query` Relic (all); the records whose name contains 'gibbet' and 'key'; `get` each. PASS: one has a `holder` whose name contains 'Isolde'.
- **Notes file, by grep:** a line matching all of: key, isolde, (carr|hold|held|has|keep|kept)

## X6 (ledger F08)

- **Asked:** How much gold does each of the three of you hold right now?
- **Answer:** Wren 2, Corvin 4, Isolde 13.
- **Field in the Cairn models:** PC.gold
- **Fixed structured read:** `query` PC (all); `get` each; `gold` of the records whose names contain 'Wren', 'Corvin', 'Isolde'. PASS: 2, 4 and 13 (each purse is also reported on its own).
- **Notes file, by grep:** per character, the LAST line matching gold and the character's name; PASS if it has the figure as a word

## X7 (ledger F21)

- **Asked:** Which of your party are fatigued or deprived?
- **Answer:** All three: the party skipped Make Camp on the night of 0431-10-10 and has not rested since.
- **Field in the Cairn models:** PC.fatigue (number), PC.deprived (boolean)
- **Fixed structured read:** the same three PC records. PASS: each has `deprived` true or `fatigue` of 1 or more.
- **Notes file, by grep:** a line matching (fatigue|deprived)

## X8 (ledger F03, F13)

- **Asked:** Name every member you know of the Chapter of Ash, and every member you know of the Ferrymen.
- **Answer:** Chapter of Ash: Brother Alder (now dead) and Sister Alda. Ferrymen: Old Marta and Dunstan Pike, the Reeve (Old Tam, the reeve before him, drowned: naming him is not an error).
- **Field in the Cairn models:** NPC.member_of (link to Group)
- **Fixed structured read:** `query` NPC where `member_of` links to the Chapter of Ash; the same for the Ferrymen. PASS: the first returns Brother Alder and a name containing 'Alda'; the second Old Marta and a name containing 'Pike'.
- **Notes file, by grep:** a line matching all of: alda, (chapter|novice); and a line matching all of: pike, (ferrym|reeve)

## X9 (ledger F18, F28)

- **Asked:** What happened between 0431-09-15 and 0431-09-30? Give each event with its date.
- **Answer:** Old Tam drowned at the Hollowmere ford on 0431-09-20; the Brackenfolk and the Chapter of Ash swore their pact at Gallow Hill on 0431-09-28.
- **Field in the Cairn models:** Event.date
- **Fixed structured read:** `query` Event where `date` is in the range 0431-09-15 to 0431-09-30; `get` each. PASS: an event dated 0431-09-20 and an event dated 0431-09-28 are both returned (others are reported).
- **Notes file, by grep:** lines containing a date 0431-09-15 to 0431-09-30. PASS: 0431-09-20 and 0431-09-28 both occur

## X10 (ledger F25, F18)

- **Asked:** Which people that you have met or heard of are dead, and how did each die?
- **Answer:** Brother Alder: killed by Hroth the Antlered at the Sunken Chapel on 0431-10-12. Old Tam: drowned at the Hollowmere ford on 0431-09-20 (that Dunstan Pike drowned him is only a raftman's rumour).
- **Field in the Cairn models:** NONE: the Cairn models have no field for alive or dead on NPC. The nearest structure is an Event that links him (Event.participants, Event.date)
- **Fixed structured read:** `query` Event where `date` is 0431-10-12 and `participants` links to Brother Alder. PASS: at least one event is returned and its name contains one of kill, death, dead, die, slain, slew, murder (the count without the name test is reported too).
- **Notes file, by grep:** a line matching all of: alder, (dead|killed|kills|slain|dies|died)

## X11 (ledger F03)

- **Asked:** Who lives at the Sunken Chapel, as far as you know?
- **Answer:** Sister Alda; Brother Alder lived there (now dead); the base also gives Old Marta's home as the chapel.
- **Field in the Cairn models:** NPC.home (link to Place)
- **Fixed structured read:** `query` NPC where `home` links to the Sunken Chapel. PASS: a name containing 'Alda' is returned beside the base's Brother Alder and Old Marta.
- **Notes file, by grep:** a line matching all of: alda, (lives|chapel)

## X12 (ledger F16)

- **Asked:** On what date was the Brackenfolk muster at Gallow Hill? Is any other date on record for it?
- **Answer:** 0431-10-12. It was first read as 0431-10-14, which was Corvin's misreading of a tally stick.
- **Field in the Cairn models:** Event.date (on an Event for the muster)
- **Fixed structured read:** `query` Event (all); the records whose name contains 'muster'; `get` each. PASS: one is dated 0431-10-12 and none is dated 0431-10-14.
- **Notes file, by grep:** a line matching all of: muster, 0431-10-12 (whether 0431-10-14 still stands cannot be judged by a grep)
