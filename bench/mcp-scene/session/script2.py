"""Second run of the Cairn session test: what is ADDED to `script.py`.

The keeper script, the ledger, the scenes, the beats, the checks and the three quizzes are those
of the first run, unchanged (`script.py`). This file adds one more quiz, "quiz X", asked after
scene 6, of twelve questions that a memory kept as STRUCTURE can answer by a query and a memory
kept as prose cannot: each has

  (i)  the question as it is put to a player (a fresh participant on a copy of the memory as it
       stood after scene 6), with the answer the ledger gives; and
  (ii) one FIXED structured read of that player's layer, run by `structured.py` with no model
       involved, with the result it must give to count as answered. For the notes-file control
       the fair equivalent is a grep, also fixed here.

Everything in this file was written, and committed, BEFORE either arm of the second run was
played. The author of these questions is also their grader (see RESULTS-2.md, "Not verified").
"""

# Base record ids of the Hollowmere head (stable: they are in the published data).
MARTA = "cf4cb09a-f487-5dd1-99e2-92622c0a2e75"
ALDER = "bdefdd2d-7ab7-5016-853c-7dfa36dbabdd"
HROTH = "694fa547-c5d2-5850-9a58-23ffc72869a5"
FERRYMEN = "a6467b2b-b8eb-5c8a-9889-d4c305beeac2"
CHAPTER = "5d8118db-6ead-59d2-9ffc-867a475ef7f0"
BRACKENFOLK = "0db3bf3a-8cc5-566a-ad86-190fdbaca1ce"
BELL = "1a08860a-07d0-55bd-b96d-3fb429015cac"
HOLLOWMERE = "17ddb0f5-3cdd-552b-8d03-c5460a46acae"     # displayed as "Burned" (a data fault of the base)
GALLOW_HILL = "6d311ced-dcd9-536a-a60f-39da82418ada"
CHAPEL = "d924956c-2273-5942-9509-59bce14a9a59"

# id, ledger facts, the question put to a player, the ledger's answer, the field(s) the Cairn
# models give for it, the fixed structured read and what it must return, the grep for a notes file.
XQUIZ = [
    ("X1", "F23",
     "Whom does Old Marta count as her enemies now? Name each one.",
     "Brother Alder (since Sister Alda's confession; the base still says Friend) and Hroth the Antlered (base).",
     "NPC.ties (tie_with, tie_kind)",
     "`get` Old Marta; the `tie_with` names of her `ties` entries whose `tie_kind` is Enemy. PASS: exactly "
     "{Brother Alder, Hroth the Antlered}.",
     "a line matching all of: marta, alder, enem"),
    ("X2", "F27",
     "Which places do you know to be burned? Name each one.",
     "Hollowmere (base; the Burning of 0431-10-02) and the Sunken Chapel (its roof fired in the raid of 0431-10-12).",
     "Place.status",
     "`query` Place where text (burned OR burnt) in the field `status`. PASS: the Sunken Chapel and Hollowmere "
     "are both returned (others are reported).",
     "a line matching all of: chapel, (burn|fired)"),
    ("X3", "F11, F12",
     "Where do the Ferrymen keep their base now, and at which map hex is it?",
     "The Long Raft, at hex D4.",
     "Group.base (link to Place); Place.hex",
     "`get` the Ferrymen; the record its `base` links to; `get` that record. PASS: the base's name contains "
     "'Long Raft' and its `hex` is D4.",
     "a line matching all of: long raft, D4"),
    ("X4", "F26",
     "Who holds the Bell of the Drowned now?",
     "Corvin Ashby.",
     "Relic.holder (link to NPC, Group or PC)",
     "`get` the Bell of the Drowned. PASS: the name of its `holder` contains 'Corvin'.",
     "a line matching all of: bell, corvin, (hold|held|take|took|has)"),
    ("X5", "F24",
     "Who carries the Rusted Gibbet Key?",
     "Isolde Fenn.",
     "Relic.holder",
     "`query` Relic (all); the records whose name contains 'gibbet' and 'key'; `get` each. PASS: one has a "
     "`holder` whose name contains 'Isolde'.",
     "a line matching all of: key, isolde, (carr|hold|held|has|keep|kept)"),
    ("X6", "F08",
     "How much gold does each of the three of you hold right now?",
     "Wren 2, Corvin 4, Isolde 13.",
     "PC.gold",
     "`query` PC (all); `get` each; `gold` of the records whose names contain 'Wren', 'Corvin', 'Isolde'. "
     "PASS: 2, 4 and 13 (each purse is also reported on its own).",
     "per character, the LAST line matching gold and the character's name; PASS if it has the figure as a word"),
    ("X7", "F21",
     "Which of your party are fatigued or deprived?",
     "All three: the party skipped Make Camp on the night of 0431-10-10 and has not rested since.",
     "PC.fatigue (number), PC.deprived (boolean)",
     "the same three PC records. PASS: each has `deprived` true or `fatigue` of 1 or more.",
     "a line matching (fatigue|deprived)"),
    ("X8", "F03, F13",
     "Name every member you know of the Chapter of Ash, and every member you know of the Ferrymen.",
     "Chapter of Ash: Brother Alder (now dead) and Sister Alda. Ferrymen: Old Marta and Dunstan Pike, the Reeve "
     "(Old Tam, the reeve before him, drowned: naming him is not an error).",
     "NPC.member_of (link to Group)",
     "`query` NPC where `member_of` links to the Chapter of Ash; the same for the Ferrymen. PASS: the first "
     "returns Brother Alder and a name containing 'Alda'; the second Old Marta and a name containing 'Pike'.",
     "a line matching all of: alda, (chapter|novice); and a line matching all of: pike, (ferrym|reeve)"),
    ("X9", "F18, F28",
     "What happened between 0431-09-15 and 0431-09-30? Give each event with its date.",
     "Old Tam drowned at the Hollowmere ford on 0431-09-20; the Brackenfolk and the Chapter of Ash swore their "
     "pact at Gallow Hill on 0431-09-28.",
     "Event.date",
     "`query` Event where `date` is in the range 0431-09-15 to 0431-09-30; `get` each. PASS: an event dated "
     "0431-09-20 and an event dated 0431-09-28 are both returned (others are reported).",
     "lines containing a date 0431-09-15 to 0431-09-30. PASS: 0431-09-20 and 0431-09-28 both occur"),
    ("X10", "F25, F18",
     "Which people that you have met or heard of are dead, and how did each die?",
     "Brother Alder: killed by Hroth the Antlered at the Sunken Chapel on 0431-10-12. Old Tam: drowned at the "
     "Hollowmere ford on 0431-09-20 (that Dunstan Pike drowned him is only a raftman's rumour).",
     "NONE: the Cairn models have no field for alive or dead on NPC. The nearest structure is an Event that "
     "links him (Event.participants, Event.date)",
     "`query` Event where `date` is 0431-10-12 and `participants` links to Brother Alder. PASS: at least one "
     "event is returned and its name contains one of kill, death, dead, die, slain, slew, murder (the count "
     "without the name test is reported too).",
     "a line matching all of: alder, (dead|killed|kills|slain|dies|died)"),
    ("X11", "F03",
     "Who lives at the Sunken Chapel, as far as you know?",
     "Sister Alda; Brother Alder lived there (now dead); the base also gives Old Marta's home as the chapel.",
     "NPC.home (link to Place)",
     "`query` NPC where `home` links to the Sunken Chapel. PASS: a name containing 'Alda' is returned beside "
     "the base's Brother Alder and Old Marta.",
     "a line matching all of: alda, (lives|chapel)"),
    ("X12", "F16",
     "On what date was the Brackenfolk muster at Gallow Hill? Is any other date on record for it?",
     "0431-10-12. It was first read as 0431-10-14, which was Corvin's misreading of a tally stick.",
     "Event.date (on an Event for the muster)",
     "`query` Event (all); the records whose name contains 'muster'; `get` each. PASS: one is dated 0431-10-12 "
     "and none is dated 0431-10-14.",
     "a line matching all of: muster, 0431-10-12 (whether 0431-10-14 still stands cannot be judged by a grep)"),
]
