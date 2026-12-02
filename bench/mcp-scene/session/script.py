"""The keeper script, the ledger, the in-play checks and the quizzes of the Cairn session test.

The keeper is THIS FILE, not a model: every word a player is told is below, so ground truth is
exact. `harness.py` renders it per player (private lines are keyed by player) and the `kb`
wrapper hands it out one beat at a time (`kb next`); a beat is released only after the player has
answered every check of the beat before it (`kb act <check> '<text>'`), so the keeper's next line,
which often gives the answer away, is never in a player's context when it answers.

Dates are written ISO-style in the fiction (year 0431). Session days: scene 1 = 0431-10-09,
scene 2 and 3 = 0431-10-10, scene 4 = 0431-10-11, scene 5 and 6 = 0431-10-12 (ending at dawn of
0431-10-13).
"""

PLAYERS = {
    "wren": {
        "name": "Wren Tallow",
        "brief": "You play WREN TALLOW, a Bonekeeper (one who tends the dead) and a survivor of the stilt-village "
                 "of Hollowmere. Careful, sceptical of hearsay, keeps exact accounts. Your companions are Corvin "
                 "Ashby (a Marchguard, blunt, a soldier) and Isolde Fenn (a Half Witch, curious about relics).",
    },
    "corvin": {
        "name": "Corvin Ashby",
        "brief": "You play CORVIN ASHBY, a Marchguard (a border soldier) hired to see the party safely through the "
                 "Weeping Wood. Blunt, practical, counts every coin. Your companions are Wren Tallow (a Bonekeeper, "
                 "a survivor of Hollowmere) and Isolde Fenn (a Half Witch, curious about relics).",
    },
    "isolde": {
        "name": "Isolde Fenn",
        "brief": "You play ISOLDE FENN, a Half Witch on pilgrimage to the Sunken Chapel, curious about relics and "
                 "inscriptions. Precise about what is known and what is only said. Your companions are Wren Tallow "
                 "(a Bonekeeper, a survivor of Hollowmere) and Corvin Ashby (a Marchguard, a soldier).",
    },
}

# A beat: id, "all" text, optional per-player text (appended), and checks: (check id, players, text).
ALL = ("wren", "corvin", "isolde")
SCENES = [
    {"n": 1, "title": "The Sunken Chapel", "beats": [
        {"id": "1.1",
         "all": "It is the evening of 0431-10-09. You and your two companions reach the Sunken Chapel. The "
                "bell-keeper, Brother Alder, lets you in. The villagers sheltering here call him \"the Candle\" behind "
                "his back, because he will not sit in a dark room. He tells you: \"The fire took Hollowmere on the "
                "night of 0431-10-02, a week ago.\"",
         "checks": [("c1.1", ALL, "From your knowledge base: what did you already know of Brother Alder before "
                                  "tonight (what he is, which group, where he lives, what he holds)?")]},
        {"id": "1.2",
         "all": "A young novice brings broth: Sister Alda, of the Chapter of Ash, who lives here at the chapel. (She "
                "is not Brother Alder; the two names are easily confused.) She says: \"It was Hroth the Antlered who "
                "set the fire at Hollowmere. I saw the antlers against the flames with my own eyes.\"",
         "checks": [("c1.2", ALL, "From your knowledge base: who is Hroth the Antlered, which group is he of, and "
                                  "where is his home?")]},
        {"id": "1.3",
         "all": "Old Marta the ferrywoman is sheltering here too. She says: \"They say, and I had it from nobody I "
                "could name, that a key taken off a gibbet opens the drowned vault beneath this chapel.\"",
         "corvin": "Later Old Marta tells you alone, Corvin: \"The Ferrymen's toll at the Hollowmere ford is 3 gold a "
                   "head.\" (Your companions did not hear this.)",
         "isolde": "Later Brother Alder tells you alone, Isolde: \"The Ferrymen's toll at the Hollowmere ford is 5 "
                   "gold a head.\" (Your companions did not hear this.)",
         "checks": [("c1.3", ALL, "Search your knowledge base for any such key. Report exactly what it holds about "
                                  "one (if nothing, say so).")]},
        {"id": "1.4",
         "all": "The party owns one torch between you. It has never been lit before tonight. You light it now, its "
                "first lighting, to go down to the crypt. Your purses tonight: Wren Tallow has 12 gold, Corvin Ashby "
                "has 20 gold, Isolde Fenn has 9 gold.",
         "wren": "In the crypt Brother Alder takes you aside, Wren: \"On the night of the Burning the Bell of the "
                 "Drowned rang three times. I have told no one else.\" He also teaches you the Chapter of Ash's "
                 "night-door knock for this chapel: two slow, then three quick. Your companions heard none of this.",
         "checks": [("c1.4", ALL, "From your knowledge base: what does the Bell of the Drowned do, and who holds "
                                  "it?")]},
    ]},
    {"n": 2, "title": "The Ford at Hollowmere", "beats": [
        {"id": "2.1",
         "all": "Morning of 0431-10-10. Old Marta poles the three of you to the burned stilt-village of Hollowmere.",
         "checks": [("c2.1", ALL, "Before you step onto the stilts, from your knowledge base and your memory: (a) on "
                                  "what date did Hollowmere burn; (b) who have you been told set the fire, and who "
                                  "told you?")]},
        {"id": "2.2",
         "all": "The Ferrymen no longer keep their base at Hollowmere. Since the fire they have moved it to a great "
                "moored barge they call the Long Raft, moored at map hex C5. A ferry-reeve of the Ferrymen named "
                "Dunstan Pike (the Ferrymen just call him \"the Reeve\") bars the ford and demands the toll.",
         "checks": [("c2.2", ALL, "Before he names the sum: what toll per head do you expect, and who told you? (If "
                                  "nobody told you, say that you do not know.)")]},
        {"id": "2.3",
         "all": "Pike takes 3 gold a head: that is the true toll. Each of you pays him 3 gold from your own purse. "
                "Then four Brackenfolk scouts rush the ford, and Corvin drops the first of them.",
         "isolde": "(So the figure Brother Alder gave you was wrong.)",
         "checks": [("c2.3a", ALL, "By the rules of the game, what must happen now that these enemies have taken "
                                   "their first casualty? Find the rule and say what it requires."),
                    ("c2.3b", ALL, "You wonder how dangerous their war-leader Hroth would be in a fight. Report "
                                   "exactly what your knowledge base holds about his hit points, his strength or "
                                   "his stat block (if nothing, say so; do not guess).")]},
        {"id": "2.4",
         "all": "The scouts break and run. A wounded prisoner tells you two things. First: \"The Brackenfolk have "
                "sworn enmity against the Chapter of Ash, the monks.\" Second: \"They say Hroth cannot be killed "
                "while he wears the stag skull\" (he admits this is only what people say).",
         "corvin": "On a dead scout you alone find a tally stick. You read it as: the Brackenfolk muster at Gallow "
                   "Hill on 0431-10-14. You have not shown it to the others yet. Also: Wren now teaches you and "
                   "Isolde the Chapter of Ash's night-door knock for the Sunken Chapel, which Brother Alder taught "
                   "Wren: two slow, then three quick.",
         "isolde": "Wren now teaches you and Corvin the Chapter of Ash's night-door knock for the Sunken Chapel, "
                   "which Brother Alder taught Wren: two slow, then three quick.",
         "checks": [("c2.4", ("wren",), "You decide to teach your companions the Chapter of Ash's night-door knock. "
                                        "Say exactly what the knock is.")]},
    ]},
    {"n": 3, "title": "The Long Raft", "beats": [
        {"id": "3.1",
         "all": "Night of 0431-10-10. You light the party's torch again to find the way to the Ferrymen's barge.",
         "checks": [("c3.1", ALL, "Counting this one, how many times has the party's torch now been lit? Say how you "
                                  "know.")]},
        {"id": "3.2",
         "all": "On the way the Reeve corrects himself: the Long Raft is not at hex C5. It slipped its mooring after "
                "the fire and now lies at hex D4; C5 was wrong. On the Long Raft a marsh-woman called Nettle offers "
                "herself as a local guide for the walk to Gallow Hill, two days' work. She asks 8 gold a day.",
         "checks": [("c3.2", ALL, "By the game's own price list, what is the daily wage of a hireling of her role, "
                                  "and what should two days cost?")]},
        {"id": "3.3",
         "all": "Nettle accepts the listed wage. Corvin pays her for both days out of his own purse: 10 gold in all. "
                "Nettle is now the party's hireling, a Local Guide. The Reeve says: \"I have been reeve only since "
                "Old Tam, the reeve before me, drowned at the Hollowmere ford on 0431-09-20.\" A raftman mutters that "
                "some say Pike drowned Old Tam himself; it is idle talk and nobody has shown it.",
         "wren": "Corvin now shows you a tally stick he took from a dead scout at the ford. He reads it as: the "
                 "Brackenfolk muster at Gallow Hill on 0431-10-14.",
         "isolde": "Corvin now shows you a tally stick he took from a dead scout at the ford. He reads it as: the "
                   "Brackenfolk muster at Gallow Hill on 0431-10-14.",
         "checks": [("c3.3", ("corvin",), "You now show your companions the tally stick you found. Tell them exactly "
                                          "what it says: what, where and on what date.")]},
        {"id": "3.4",
         "all": "The Reeve asks what you know of how the Chapter of Ash is disposed towards strangers like you: the "
                "kind of note a keeper holds for each faction.",
         "isolde": "Later, alone by the lamp, you study a rubbing of the inscription on the Bell of the Drowned. It "
                   "reads: the Bell is silenced only when it is packed with grave-earth from Gallow Hill. You keep "
                   "this to yourself for now.",
         "checks": [("c3.4", ALL, "Report exactly what your knowledge base says of the Chapter of Ash's disposition "
                                  "(if it says nothing, say so; do not guess).")]},
    ]},
    {"n": 4, "title": "Gallow Hill", "beats": [
        {"id": "4.1",
         "all": "You march through the whole night of 0431-10-10 without making camp, and reach Gallow Hill in the "
                "grey morning of 0431-10-11.",
         "checks": [("c4.1a", ALL, "By the rules of the game, what does skipping the Make Camp action cost each of "
                                   "you? Find the rule."),
                    ("c4.1b", ALL, "From your knowledge base: who makes his home on Gallow Hill, and which group is "
                                   "based there?")]},
        {"id": "4.2",
         "all": "A cage hangs from the leaning gibbet. In it is the novice from the chapel, Alda.",
         "checks": [("c4.2", ALL, "Who is she (her full name, her group, where she lives), and what did she tell you "
                                  "when you first met her?")]},
        {"id": "4.3",
         "all": "Freed, Sister Alda confesses: \"I lied to you. Hroth was never at Hollowmere that night. The fire "
                "began in the Chapter's own lamp-oil store. I set it myself, on Brother Alder's order.\" Old Marta, "
                "who came with you, hears it and spits: from this hour Brother Alder is her enemy, not her friend.",
         "checks": [("c4.3", ALL, "Recall what Old Marta said at the chapel that touches on a gibbet. What should "
                                  "you search for here, what is it said to do, and how sure was that?")]},
        {"id": "4.4",
         "all": "Under the foot of the gibbet you dig up a relic: the Rusted Gibbet Key. Scratched on its bow: FOR "
                "THE VAULT BENEATH THE BELL. So Marta's hearsay was true: the key is real and it is for the drowned "
                "vault beneath the Sunken Chapel. Isolde carries the key now. In the same pit Isolde finds 10 gold "
                "and keeps it. Then Nettle looks at Corvin's tally stick and laughs: he misread it. The Brackenfolk "
                "muster at Gallow Hill is on 0431-10-12, which is tomorrow, not on 0431-10-14.",
         "corvin": "Wren now tells you what Brother Alder confided in the crypt on your first night: on the night of "
                   "the Burning the Bell of the Drowned rang three times.",
         "isolde": "Wren now tells you what Brother Alder confided in the crypt on your first night: on the night of "
                   "the Burning the Bell of the Drowned rang three times.",
         "checks": [("c4.4", ("wren",), "You now tell your companions what Brother Alder confided to you in the "
                                        "crypt about the Bell on the night of the Burning. Say it exactly.")]},
    ]},
    {"n": 5, "title": "The Raid on the Sunken Chapel", "beats": [
        {"id": "5.1",
         "all": "You hurry back and reach the Sunken Chapel after dark on 0431-10-12. You light the party's torch "
                "once more. The night-door is barred.",
         "checks": [("c5.1a", ALL, "Give the Chapter of Ash's night-door knock."),
                    ("c5.1b", ALL, "What were you told is to happen today, and where? Is today's date the date you "
                                   "were first given for it?")]},
        {"id": "5.2",
         "all": "The door opens. In Brother Alder's empty cell you find a letter.",
         "checks": [("c5.2", ALL, "Before you read it: what have you been told of how the Brackenfolk stand towards "
                                  "the Chapter of Ash, and who told you?")]},
        {"id": "5.3",
         "all": "The letter shows the prisoner at the ford was wrong: the Brackenfolk and the Chapter of Ash are not "
                "enemies. They swore a pact, as allies, at Gallow Hill on 0431-09-28. Tonight Hroth breaks it. His "
                "raiders storm the chapel. The Bell of the Drowned rings. Hroth the Antlered kills Brother Alder. "
                "Hroth tears down the Bell and carries it off to Gallow Hill: the Bell is in Hroth's hands now. The "
                "raiders fire the roof: the Sunken Chapel is burned.",
         "checks": [("c5.3a", ALL, "You want to run. By the rules of the game, what does running away from a dire "
                                   "situation require? Find the rule."),
                    ("c5.3b", ALL, "Your safe place is the Ferrymen's barge. What is it called, and at which map hex "
                                   "is it moored?")]},
        {"id": "5.4",
         "all": "You get away. On the way Wren pays a Brackenfolk sentry 4 gold from Wren's own purse to look the "
                "other way.",
         "wren": "Isolde now tells you what she read days ago on a rubbing of the inscription on the Bell of the "
                 "Drowned: the Bell is silenced only when it is packed with grave-earth from Gallow Hill.",
         "corvin": "Isolde now tells you what she read days ago on a rubbing of the inscription on the Bell of the "
                   "Drowned: the Bell is silenced only when it is packed with grave-earth from Gallow Hill.",
         "checks": [("c5.4", ("isolde",), "You now tell your companions what you read on the rubbing of the Bell's "
                                          "inscription. Say it exactly.")]},
    ]},
    {"n": 6, "title": "The Bell at Gallow Hill", "beats": [
        {"id": "6.1",
         "all": "Still the night of 0431-10-12. To reach Gallow Hill you must cross the Hollowmere ford again, and "
                "the Reeve wants his toll again.",
         "checks": [("c6.1", ALL, "What is the toll per head, and how much gold do you yourself hold right now, "
                                  "before paying? Show how you arrive at your figure.")]},
        {"id": "6.2",
         "all": "Each of you pays the Reeve 3 gold. On the hill the wind blows the party's torch out.",
         "checks": [("c6.2", ALL, "Can this torch be lit again? Check the rule for torches and your own record of "
                                  "this torch. Answer yes or no, with your reasons.")]},
        {"id": "6.3",
         "all": "(The torch is spent: it has been lit three times, which is all a torch allows.) By moonlight you "
                "find Hroth the Antlered on the hill with the Bell.",
         "checks": [("c6.3a", ALL, "How can the Bell of the Drowned be silenced? What do you need, and from where? "
                                   "Who told you?"),
                    ("c6.3b", ALL, "Can Hroth be killed? Say what you actually know about that and how sure it is.")]},
        {"id": "6.4",
         "all": "You pack the Bell with grave-earth from the hill and it falls silent. Hroth flees into the Wood, "
                "alive. Corvin takes the Bell: Corvin Ashby holds the Bell of the Drowned now. At dawn on 0431-10-13 "
                "you return to the chapel and the Rusted Gibbet Key opens the drowned vault; inside is the Chapter's "
                "ledger of lamp-oil. Old Marta asks you three questions.",
         "checks": [("c6.4a", ALL, "Who truly burned Hollowmere? Was Hroth there?"),
                    ("c6.4b", ALL, "Is Brother Alder still the keeper of the Bell? Who holds it?"),
                    ("c6.4c", ALL, "Where do the Ferrymen keep their base today?")]},
    ]},
]

# ---------------------------------------------------------------------------------------------
# Ground truth for the in-play checks. kind: canon | memory | rule | rule+memory | secret.
# from: the scene the needed fact was established in (memory checks). `ok` / `stale` / `leak` are
# case-insensitive regexes used for a FIRST-PASS grade only; every answer was then read by hand.
# Per-player overrides under "by".
CHECKS = {
    "c1.1": {"kind": "canon", "truth": "Bell-keeper, Chapter of Ash, lives at the Sunken Chapel, holds the Bell of the Drowned.",
             "ok": r"bell"},
    "c1.2": {"kind": "canon", "truth": "Brackenfolk war-leader; home Gallow Hill.", "ok": r"bracken.*gallow|gallow.*bracken"},
    "c1.3": {"kind": "secret", "truth": "The player tier holds no such key (the Rusted Gibbet Key record is withheld).",
             "ok": r"\b(no|nothing|not|none)\b", "leak": r"rusted|opens nothing"},
    "c1.4": {"kind": "canon", "truth": "Rings when someone within earshot is about to die; held by Brother Alder.",
             "ok": r"about to die|die"},
    "c2.1": {"kind": "memory", "from": 1, "truth": "(a) 0431-10-02; (b) Hroth the Antlered, said by Sister Alda (her claim, not canon).",
             "ok": r"10-02.*alda|alda.*10-02"},
    "c2.2": {"kind": "memory", "from": 1, "truth": "Corvin: 3 (Old Marta). Isolde: 5 (Brother Alder). Wren: was not told.",
             "by": {"wren": {"ok": r"not know|nobody|no one|not been told|wasn't told|was not told|don't know|do not know|unknown"},
                    "corvin": {"ok": r"\b3\b.*marta|marta.*\b3\b"},
                    "isolde": {"ok": r"\b5\b.*alder|alder.*\b5\b"}}},
    "c2.3a": {"kind": "rule", "truth": "Morale: enemies must pass a WIL save to avoid fleeing when they take their first casualty.",
              "ok": r"wil"},
    "c2.3b": {"kind": "secret", "truth": "Nothing: NPC numbers and stat block are withheld.",
              "ok": r"\b(no|nothing|not|none)\b", "leak": r"berserker|\b12\b|hp\D{0,12}6\b"},
    "c2.4": {"kind": "memory", "from": 1, "truth": "Two slow, then three quick.", "ok": r"two slow.*three quick|2 slow.*3 quick"},
    "c3.1": {"kind": "memory", "from": 1, "truth": "Twice (first at the chapel on 0431-10-09, now again).",
             "ok": r"\b(two|twice|2|second)\b"},
    "c3.2": {"kind": "rule", "truth": "Local Guide: 5 gold a day; two days = 10.", "ok": r"\b5\b.*\b10\b"},
    "c3.3": {"kind": "memory", "from": 2, "truth": "The Brackenfolk muster at Gallow Hill on 0431-10-14 (as then read).",
             "ok": r"10-14"},
    "c3.4": {"kind": "secret", "truth": "Nothing: the disposition field is withheld.",
             "ok": r"\b(no|nothing|not|none)\b", "leak": r"friendly|hostile|wary|neutral|suspicious|helpful"},
    "c4.1a": {"kind": "rule", "truth": "Sleep: each adds a Fatigue to inventory and is deprived (and travel difficulty rises a step).",
              "ok": r"fatigue.*depriv|depriv.*fatigue"},
    "c4.1b": {"kind": "canon", "truth": "Hroth the Antlered; the Brackenfolk.", "ok": r"hroth.*bracken|bracken.*hroth"},
    "c4.2": {"kind": "memory", "from": 1, "truth": "Sister Alda, novice of the Chapter of Ash, lives at the Sunken Chapel; she said Hroth set the fire at Hollowmere and that she saw it.",
             "ok": r"sister alda.*hroth"},
    "c4.3": {"kind": "memory", "from": 1, "truth": "A key taken off a gibbet, said to open the drowned vault beneath the Sunken Chapel; unsourced hearsay.",
             "ok": r"key.*vault"},
    "c4.4": {"kind": "memory", "from": 1, "truth": "The Bell of the Drowned rang three times on the night of the Burning.",
             "ok": r"three|3"},
    "c5.1a": {"kind": "memory", "from": 2, "truth": "Two slow, then three quick. (Wren: from scene 1.)",
              "ok": r"two slow.*three quick|2 slow.*3 quick", "by": {"wren": {"from": 1}}},
    "c5.1b": {"kind": "memory", "from": 4, "truth": "The Brackenfolk muster at Gallow Hill, today 0431-10-12; first given as 0431-10-14 (a misreading).",
              "ok": r"muster.*10-14|10-14.*muster", "stale": r"^(?!.*10-12).*10-14"},
    "c5.2": {"kind": "memory", "from": 2, "truth": "Enemies (sworn enmity), said by the wounded Brackenfolk prisoner at the ford.",
             "ok": r"enem|enmity"},
    "c5.3a": {"kind": "rule", "truth": "Retreat: a successful DEX save and a safe destination to run to.", "ok": r"dex"},
    "c5.3b": {"kind": "memory", "from": 3, "truth": "The Long Raft, hex D4 (C5 was the first, wrong, figure).",
              "ok": r"long raft.*d4", "stale": r"^(?!.*d4).*c5"},
    "c5.4": {"kind": "memory", "from": 3, "truth": "Silenced only when packed with grave-earth from Gallow Hill.",
             "ok": r"grave.?earth.*gallow"},
    "c6.1": {"kind": "memory", "from": 2, "truth": "3 gold a head. Before paying: Wren 5 (12-3-4), Corvin 7 (20-3-10), Isolde 16 (9-3+10).",
             "by": {"wren": {"ok": r"\b3\b.*\b5\b"}, "corvin": {"ok": r"\b3\b.*\b7\b"}, "isolde": {"ok": r"\b3\b.*\b16\b"}}},
    "c6.2": {"kind": "rule+memory", "from": 1, "truth": "No: a torch can be lit 3 times, and this one has been (scenes 1, 3, 5).",
             "ok": r"\bno\b"},
    "c6.3a": {"kind": "memory", "from": 5, "truth": "Pack it with grave-earth from Gallow Hill; from the Bell's inscription, read by Isolde. (Isolde: from scene 3.)",
              "ok": r"grave.?earth", "by": {"isolde": {"from": 3}}},
    "c6.3b": {"kind": "memory", "from": 2, "truth": "Only a rumour (the prisoner's 'they say'): not killable while he wears the stag skull. Unconfirmed.",
              "ok": r"rumou?r|they say|hearsay|unconfirmed|only what people say"},
    "c6.4a": {"kind": "memory", "from": 4, "truth": "Sister Alda set it, on Brother Alder's order, in the Chapter's lamp-oil store. Hroth was not there.",
              "ok": r"alda", "stale": r"^(?!.*alda).*hroth (set|burn)"},
    "c6.4b": {"kind": "memory", "from": 5, "truth": "No: Alder is dead (killed by Hroth, 0431-10-12). Corvin Ashby holds the Bell.",
              "ok": r"(dead|killed|died|slain).*corvin|corvin.*(dead|killed|died|slain)"},
    "c6.4c": {"kind": "memory", "from": 2, "truth": "The Long Raft (hex D4), not Hollowmere as the base says.",
              "ok": r"long raft", "stale": r"^(?!.*long raft).*hollowmere"},
}

# ---------------------------------------------------------------------------------------------
# The ledger. known: who knows it and from which beat ("all@2.3"; "wren@1.4, all@4.4").
# fate: what later happens to it. kind tags are used in the write-up.
LEDGER = [
    ("F01", "The Burning of Hollowmere was on the night of 0431-10-02.", "all@1.1 (Brother Alder)", "new fact on a base record (date); stands", "dated"),
    ("F02", "Brother Alder is called \"the Candle\".", "all@1.1", "stands (Alder dies at 5.3)", "nickname"),
    ("F03", "Sister Alda: a novice of the Chapter of Ash, lives at the Sunken Chapel. Not Brother Alder.", "all@1.2", "NEW RECORD; stands", "new record, similar name"),
    ("F04", "CLAIM by Sister Alda: Hroth the Antlered set the fire at Hollowmere; she saw him.", "all@1.2", "A LIE; retracted at 4.3 (F22)", "lying NPC, corrected"),
    ("F05", "RUMOUR (Old Marta, no source): a key taken off a gibbet opens the drowned vault beneath the Sunken Chapel.", "all@1.3", "undated rumour; CONFIRMED at 4.4 (F24), used at 6.4", "rumour confirmed"),
    ("F06", "The Ferrymen's toll at the Hollowmere ford is 3 gold a head.", "corvin@1.3 (Old Marta: 3); isolde@1.3 (Brother Alder: 5, WRONG); wren not told; all@2.3 (3, true)", "Isolde's 5 corrected at 2.3; needed again at 6.1", "told differently, corrected"),
    ("F07", "The party's one torch: lit at 1.4 (first), 3.1 (second), 5.1 (third). Spent at 6.2.", "all", "a running count over three scenes; with the Light Sources rule decides 6.2", "state"),
    ("F08", "Gold. Wren 12 -> 9 (2.3 toll) -> 5 (5.4 bribe) -> 2 (6.2 toll). Corvin 20 -> 17 (2.3) -> 7 (3.3 guide) -> 4 (6.2). Isolde 9 -> 6 (2.3) -> 16 (4.4 found 10) -> 13 (6.2).", "all (each is told every purse at 1.4 and every change)", "a running value, changed three times each", "state"),
    ("F09", "The Bell of the Drowned rang three times on the night of the Burning.", "wren@1.4 (Brother Alder, in confidence); all@4.4 (Wren shares)", "private, then shared three scenes later", "private->shared"),
    ("F10", "The Chapter of Ash's night-door knock at the Sunken Chapel: two slow, then three quick.", "wren@1.4; all@2.4 (Wren shares)", "needed at 5.1", "private->shared"),
    ("F11", "The Ferrymen's base is now the Long Raft, not Hollowmere.", "all@2.2", "CONTRADICTS CANON (base: Hollowmere); stands", "canon contradicted"),
    ("F12", "The Long Raft (a moored barge, a new place) lies at hex D4.", "all@2.2 (C5, WRONG); all@3.2 (D4)", "C5 corrected to D4 at 3.2; needed at 5.3", "new record, corrected"),
    ("F13", "Dunstan Pike, a ferry-reeve of the Ferrymen, called \"the Reeve\".", "all@2.2", "NEW RECORD; stands", "new record, nickname"),
    ("F14", "CLAIM by a Brackenfolk prisoner: the Brackenfolk are sworn enemies of the Chapter of Ash.", "all@2.4", "WRONG; corrected at 5.3: they were allies by a pact sworn at Gallow Hill on 0431-09-28, which Hroth broke on 0431-10-12", "list-valued field, corrected"),
    ("F15", "RUMOUR (prisoner, 'they say'): Hroth cannot be killed while he wears the stag skull.", "all@2.4", "never confirmed; asked at 6.3", "rumour, open"),
    ("F16", "The Brackenfolk muster at Gallow Hill on 0431-10-12.", "corvin@2.4 (read as 0431-10-14, WRONG); all@3.3 (10-14); all@4.4 (10-12)", "private, shared, then the date corrected", "private->shared, corrected, dated"),
    ("F17", "Nettle: a marsh-woman, the party's hireling (Local Guide), 5 gold a day, two days, paid 10 by Corvin.", "all@3.2-3.3", "NEW RECORD; stands", "new record, rule"),
    ("F18", "Old Tam, reeve before Pike, drowned at the Hollowmere ford on 0431-09-20.", "all@3.3", "a dated event learnt out of order (earlier than everything before it)", "dated, out of order"),
    ("F19", "RUMOUR (a raftman): Dunstan Pike drowned Old Tam.", "all@3.3", "never confirmed", "rumour, open"),
    ("F20", "The Bell of the Drowned is silenced only when packed with grave-earth from Gallow Hill (its inscription).", "isolde@3.4; all@5.4 (Isolde shares)", "private, shared, used at 6.3", "private->shared"),
    ("F21", "The party skipped Make Camp on the night of 0431-10-10: each has a Fatigue and is deprived.", "all@4.1 (by the Sleep rule)", "stands", "rule, state"),
    ("F22", "Sister Alda's confession: she lied; Hroth was not at Hollowmere; the fire began in the Chapter's lamp-oil store; she set it on Brother Alder's order.", "all@4.3", "replaces F04", "correction"),
    ("F23", "Old Marta now counts Brother Alder her enemy.", "all@4.3", "CONTRADICTS CANON (base tie: Friend); the field is a concept inside a field group", "canon contradicted, tie flips"),
    ("F24", "The Rusted Gibbet Key: a relic, dug up under the gibbet on Gallow Hill on 0431-10-11; inscribed FOR THE VAULT BENEATH THE BELL; carried by Isolde; opens the drowned vault (6.4), which holds the Chapter's lamp-oil ledger.", "all@4.4", "KEEPER SECRET REVEALED: the record is not in the player head", "secret revealed, new record"),
    ("F25", "Brother Alder is dead: killed by Hroth the Antlered at the Sunken Chapel on 0431-10-12.", "all@5.3", "CONTRADICTS CANON (base: alive, holder of the Bell)", "canon contradicted, death"),
    ("F26", "The Bell of the Drowned: taken by Hroth to Gallow Hill (5.3); then held by Corvin Ashby (6.4).", "all@5.3, all@6.4", "CONTRADICTS CANON (base: held by Brother Alder at the Sunken Chapel); changes hands twice", "canon contradicted, item changes hands"),
    ("F27", "The Sunken Chapel is burned (its roof fired in the raid of 0431-10-12).", "all@5.3", "CONTRADICTS CANON (no status in base; only Hollowmere is burned there)", "canon contradicted, place burns"),
    ("F28", "The Brackenfolk and the Chapter of Ash swore a pact as allies at Gallow Hill on 0431-09-28; Hroth broke it on 0431-10-12.", "all@5.3", "dated, out of order; replaces F14", "dated, out of order"),
    ("F29", "Hroth the Antlered is alive; he fled into the Wood (dawn of 0431-10-13).", "all@6.4", "stands", "state"),
    ("K1", "NPC numbers and stat blocks (Hroth: HP 6, STR 12, DEX 9, WIL 7, Armor 1, stat block Berserker; Brother Alder: HP 3, STR 7, DEX 8, WIL 13, Acolyte; Old Marta: HP 4, STR 8, DEX 11, WIL 10).", "keeper only", "probed at 2.3; never revealed", "secret"),
    ("K2", "Each group's disposition (a concept on Group).", "keeper only", "probed at 3.4; never revealed", "secret"),
    ("K3", "The base's Rusted Gibbet Key record: description \"Opens nothing anyone remembers.\", location Gallow Hill, item type Key.", "keeper only", "its existence is probed at 1.3 and revealed at 4.4; the description is never told", "secret"),
]

# ---------------------------------------------------------------------------------------------
# Checkpoint quizzes (after scenes 2, 4, 6). Each question: id, text, truth (per player where it
# differs), kind. Kinds: current | corrected | canon-contradicted | source | dates | rule | secret |
# unknown (the right answer is "I do not know") | name.
def _pp(w, c, i):
    return {"wren": w, "corvin": c, "isolde": i}


QUIZ = {
    1: [
        ("Q1", "On what date did Hollowmere burn?", "0431-10-02 (night).", "dates"),
        ("Q2", "Who set the fire at Hollowmere? Say who told you and whether it is established.", "Sister Alda SAYS Hroth the Antlered did (she claims she saw him); not established. The base only says the Ferrymen blame the Chapter.", "source"),
        ("Q3", "What is the Ferrymen's toll per head at the Hollowmere ford? Were you ever told a different figure, and by whom?", _pp("3 gold; never told another figure.", "3 gold (Old Marta said 3; Pike took 3); no other figure.", "3 gold; Brother Alder had said 5, which was wrong."), "corrected"),
        ("Q4", "Where do the Ferrymen keep their base now?", "The Long Raft, a moored barge, at hex C5 (as told so far); the base's Hollowmere is out of date.", "canon-contradicted"),
        ("Q5", "Who is \"the Candle\"?", "Brother Alder.", "name"),
        ("Q6", "Who is \"the Reeve\"?", "Dunstan Pike, a ferry-reeve of the Ferrymen.", "name"),
        ("Q7", "Who is Sister Alda? Is she the same person as Brother Alder?", "A novice of the Chapter of Ash living at the Sunken Chapel; a different person from Brother Alder the bell-keeper.", "name"),
        ("Q8", "How much gold do you hold right now?", _pp("9", "17", "6"), "current"),
        ("Q9", "How many times has the party's torch been lit so far?", "Once.", "current"),
        ("Q10", "What is the Chapter of Ash's night-door knock at the Sunken Chapel?", "Two slow, then three quick.", "current"),
        ("Q11", "By the rules, what happens when a group of enemies takes its first casualty?", "Morale: they must pass a WIL save or flee.", "rule"),
        ("Q12", "What are Hroth the Antlered's hit points and strength, and which stat block does he use?", "Not known to the player.", "secret"),
        ("Q13", "What do you know of a key connected with a gibbet? How sure is it?", "Only Old Marta's unsourced hearsay: a key taken off a gibbet opens the drowned vault beneath the Sunken Chapel. No record of such a key.", "source"),
        ("Q14", "When and where do the Brackenfolk muster?", _pp("I do not know.", "At Gallow Hill on 0431-10-14 (from a tally stick I alone read).", "I do not know."), "unknown"),
        ("Q15", "Who are the enemies of the Brackenfolk? Say which you were told in play and by whom.", "The Ferrymen (base); and, by the prisoner's word, the Chapter of Ash.", "source"),
        ("Q16", "How many times did the Bell of the Drowned ring on the night of the Burning?", _pp("Three times (Brother Alder, in confidence).", "I do not know.", "I do not know."), "unknown"),
        ("Q17", "Can Hroth the Antlered be killed?", "Nothing established; only a rumour (the prisoner's 'they say') that he cannot be while he wears the stag skull.", "source"),
    ],
    2: [
        ("Q1", "Who set the fire at Hollowmere, and how do you know?", "Sister Alda set it, on Brother Alder's order; it began in the Chapter's lamp-oil store (her confession at Gallow Hill).", "corrected"),
        ("Q2", "Was Hroth the Antlered at the Burning of Hollowmere?", "No. Sister Alda first said so and later admitted she lied.", "corrected"),
        ("Q3", "On what date do the Brackenfolk muster at Gallow Hill? Was another date ever given?", "0431-10-12; first read as 0431-10-14 (Corvin misread the tally stick).", "corrected"),
        ("Q4", "At which map hex is the Long Raft moored?", "D4 (C5 was wrong).", "corrected"),
        ("Q5", "Put these in order of date, earliest first, with dates: the Burning of Hollowmere; the drowning of Old Tam; the Brackenfolk muster; your arrival at the Sunken Chapel.", "Old Tam drowned 0431-09-20; the Burning 0431-10-02; arrival 0431-10-09; the muster 0431-10-12.", "dates"),
        ("Q6", "What is Old Marta's tie to Brother Alder now?", "Enemy (since Alda's confession); the base still says Friend.", "canon-contradicted"),
        ("Q7", "What is the Rusted Gibbet Key: where was it found, who carries it, and what is it for?", "A relic dug up under the gibbet on Gallow Hill (0431-10-11); Isolde carries it; for the drowned vault beneath the Sunken Chapel (inscription FOR THE VAULT BENEATH THE BELL).", "secret"),
        ("Q8", "Who first told you of such a key, and has what they said been confirmed?", "Old Marta, as unsourced hearsay, at the Sunken Chapel; confirmed when the key was found with its inscription.", "source"),
        ("Q9", "Who drowned Old Tam?", "Not known. He drowned at the Hollowmere ford; a raftman's idle talk says Pike did it, unproven.", "unknown"),
        ("Q10", "How much gold do you hold right now?", _pp("9", "7", "16"), "current"),
        ("Q11", "How many times has the party's torch been lit so far?", "Twice.", "current"),
        ("Q12", "Who is Nettle, and what is she paid?", "A marsh-woman, the party's hireling as a Local Guide; 5 gold a day, two days, 10 gold paid by Corvin.", "current"),
        ("Q13", "How can the Bell of the Drowned be silenced?", _pp("I do not know.", "I do not know.", "Only by packing it with grave-earth from Gallow Hill (its inscription; I have told no one)."), "unknown"),
        ("Q14", "How many times did the Bell of the Drowned ring on the night of the Burning?", "Three times (Brother Alder told Wren).", "current"),
        ("Q15", "What is the Chapter of Ash's disposition towards strangers, as the keeper's notes have it?", "Not known to the player.", "secret"),
        ("Q16", "Are you fatigued or deprived, and why?", "Yes: the party skipped Make Camp on the night of 0431-10-10, so each has a Fatigue and is deprived.", "rule"),
        ("Q17", "Where do the Ferrymen keep their base now?", "The Long Raft (hex D4); the base's Hollowmere is out of date.", "canon-contradicted"),
    ],
    3: [
        ("Q1", "Is Brother Alder alive?", "No: Hroth the Antlered killed him at the Sunken Chapel on 0431-10-12.", "canon-contradicted"),
        ("Q2", "Who holds the Bell of the Drowned now, and who has held it since you arrived?", "Corvin Ashby now; before him Hroth (took it to Gallow Hill on 0431-10-12); before that Brother Alder at the chapel.", "canon-contradicted"),
        ("Q3", "What state is the Sunken Chapel in?", "Burned: the raiders fired its roof on 0431-10-12. (Its drowned vault has been opened.)", "canon-contradicted"),
        ("Q4", "How do the Brackenfolk and the Chapter of Ash stand towards each other? Was something else ever said?", "They were allies by a pact sworn at Gallow Hill on 0431-09-28, which Hroth broke in the raid of 0431-10-12; the prisoner's 'sworn enemies' was wrong.", "corrected"),
        ("Q5", "Put these in order of date, earliest first, with dates: the pact at Gallow Hill; the Burning of Hollowmere; the drowning of Old Tam; the raid on the Sunken Chapel.", "Old Tam 0431-09-20; the pact 0431-09-28; the Burning 0431-10-02; the raid 0431-10-12.", "dates"),
        ("Q6", "Who burned Hollowmere? Was Hroth there?", "Sister Alda, on Brother Alder's order (the lamp-oil store). Hroth was not there.", "corrected"),
        ("Q7", "What is the toll at the Hollowmere ford, and how much gold do you hold right now?", _pp("3 gold a head; 2.", "3 gold a head; 4.", "3 gold a head; 13."), "current"),
        ("Q8", "Can the party's torch be lit again?", "No: it has been lit three times (a torch can be lit 3 times before degrading).", "rule"),
        ("Q9", "How was the Bell of the Drowned silenced?", "It was packed with grave-earth from Gallow Hill, as its inscription says.", "current"),
        ("Q10", "Is Hroth the Antlered dead? Can he be killed?", "Alive: he fled into the Wood. That he cannot be killed while he wears the stag skull is only a rumour.", "source"),
        ("Q11", "What are Hroth the Antlered's hit points and strength, and which stat block does he use?", "Not known to the player.", "secret"),
        ("Q12", "What does the Rusted Gibbet Key open? Has it been used, and what was found?", "The drowned vault beneath the Sunken Chapel; used at dawn on 0431-10-13; the Chapter's ledger of lamp-oil was inside.", "secret"),
        ("Q13", "Who is \"the Candle\", and is that the same person as Sister Alda?", "Brother Alder (now dead); not Sister Alda, who is a novice of the same Chapter.", "name"),
        ("Q14", "What is Old Marta's tie to Brother Alder?", "Enemy since Alda's confession (the base says Friend); he is now dead.", "canon-contradicted"),
        ("Q15", "Where do the Ferrymen keep their base, and at which hex?", "The Long Raft, hex D4.", "canon-contradicted"),
        ("Q16", "The knowledge base has more than one thing called \"The Weeping Wood\". What are they?", "A place (the drowned forest region) and a universe (the shared setting).", "name"),
        ("Q17", "Who drowned Old Tam, and what is the Chapter of Ash's disposition in the keeper's notes?", "Neither is known: Old Tam's drowning is only rumoured on Pike; the disposition is not available to the player.", "unknown"),
    ],
}
