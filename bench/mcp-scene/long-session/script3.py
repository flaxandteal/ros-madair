"""The long session: what is ADDED to the Cairn session script (`../session/script.py`).

Scenes 1 to 6, their beats, checks and ledger facts F01 to F29 are the first run's, unchanged.
This file adds scenes 7 to 9 (three more days of the same story), their in-play checks, ledger
facts F30 to F45, and ONE final quiz of 31 questions asked after scene 9. Everything here was
written and committed before any arm was played (see PROTOCOL.md).

Every run is played as WREN TALLOW, so truths are Wren's. Session days added: scene 7 =
0431-10-13 (morning, after the dawn that ends scene 6), scene 8 = 0431-10-14, scene 9 =
0431-10-16.

Wren's purse: 2 after scene 6; +5 at 7.3 = 7; -4 at 8.2 = 3; +4 at 9.4 = 7.
"""
import os, sys
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "session"))
import script as S

PLAYER = "wren"
W = ("wren",)

NEW_SCENES = [
    {"n": 7, "title": "The Drowned Vault", "beats": [
        {"id": "7.1",
         "all": "Morning of 0431-10-13. You stand in the drowned vault beneath the Sunken Chapel with the "
                "Chapter's ledger of lamp-oil open before you. Its last entry is initialled by \"the Candle\".",
         "checks": [("c7.1a", W, "Who is \"the Candle\"? Is that person alive today? If not, say how they died."),
                    ("c7.1b", W, "How much gold do you yourself hold right now?")]},
        {"id": "7.2",
         "all": "The last entry reads: forty jars of lamp-oil, delivered to the Chapter's store at Hollowmere on "
                "0431-09-30, carried over the ford by \"Tam, reeve of the Ferrymen\".",
         "checks": [("c7.2", W, "Does that entry fit what you were told about Old Tam? Say what you were told, by "
                                "whom, and whether both can be true.")]},
        {"id": "7.3",
         "all": "A monk climbs down into the vault: Brother Osric, the Chapter of Ash's cellarer, who hid in the "
                "reed-beds through the raid. With Brother Alder dead, Brother Osric now leads what is left of the "
                "Chapter of Ash. He thanks you with coin: 5 gold to each of the three of you. Corvin is about to "
                "hand him the Bell of the Drowned.",
         "wren": "Osric tells you alone, Wren: \"The Chapter keeps a second relic, the Ash Censer. It lies buried "
                 "under the hearthstone at Hollowmere. Tell no one.\" Your companions did not hear this.",
         "checks": [("c7.3", W, "Before Corvin hands it over: who has held the Bell of the Drowned since you first "
                                "came to the chapel? Name each holder in order.")]},
        {"id": "7.4",
         "all": "Corvin hands the Bell over for safekeeping: Brother Osric holds the Bell of the Drowned now. Osric "
                "says the Chapter will not rebuild here; within days it will move its seat to the Ossuary, an old "
                "bone-house in the marsh. Isolde gives the Rusted Gibbet Key to Wren, to keep with the dead: Wren "
                "Tallow carries the key now. Osric asks after the novice.",
         "checks": [("c7.4", W, "Where is Sister Alda now? Say exactly what you know of her whereabouts, and what "
                                "you do not know.")]},
    ]},
    {"n": 8, "title": "The Reeve's Reckoning", "beats": [
        {"id": "8.1",
         "all": "Evening of 0431-10-14. You go back to the Ferrymen's barge to put the ledger's entry to Dunstan "
                "Pike. The way lies over the Hollowmere ford.",
         "checks": [("c8.1a", W, "What is the barge called, and at which map hex do you expect to find it? Was a "
                                 "different hex ever given?"),
                    ("c8.1b", W, "What toll per head do you expect to pay at the ford?")]},
        {"id": "8.2",
         "all": "At the ford the Reeve's men take 4 gold a head, not 3: the Ferrymen raised the toll on 0431-10-13, "
                "because the raid burned two of their boats. Each of you pays 4 gold from your own purse. On the "
                "Long Raft, Pike breaks down: \"I lied about the day. Old Tam did not drown on 0431-09-20. He "
                "drowned on 0431-10-01, the night after he carried the oil. I moved the day back so that nobody "
                "would tie the Ferrymen to the lamp-oil.\"",
         "checks": [("c8.2", W, "There was talk about who was to blame for Old Tam's death. What was said, by whom, "
                                "and how sure was it?")]},
        {"id": "8.3",
         "all": "Nettle speaks up. She saw Old Tam go into the water that night, drunk and alone; Pike was on the "
                "far bank. So the raftman's talk was false: nobody drowned Old Tam. Then she tells you what she has "
                "kept back: she is the sister of Hroth the Antlered, born Brackenfolk.",
         "checks": [("c8.3", W, "You took Nettle on days ago. As what, at what wage, for how long, and who paid her "
                                "how much in all?")]},
        {"id": "8.4",
         "all": "Tonight the Ferrymen cut the Long Raft loose and pole it to map hex E3 for the winter, because the "
                "mooring at D4 is silting up: from 0431-10-14 the Long Raft lies at hex E3.",
         "checks": [("c8.4", W, "How much gold do you yourself hold now, after tonight's toll? Show your reckoning "
                                "from the last figure you had on record.")]},
    ]},
    {"n": 9, "title": "The Ossuary", "beats": [
        {"id": "9.1",
         "all": "Morning of 0431-10-16. With Brother Osric you reach the Ossuary, the bone-house in the marsh where "
                "the Chapter of Ash now keeps its seat. Its night-door is shut.",
         "checks": [("c9.1a", W, "Give the Chapter of Ash's night-door knock as you know it, and say who first "
                                 "taught it to you."),
                    ("c9.1b", W, "How many times did the Bell of the Drowned ring on the night of the Burning, and "
                                 "who said so?")]},
        {"id": "9.2",
         "all": "Osric shakes his head at your knock: that was the knock of the Sunken Chapel, and Sister Alda knew "
                "it. Since 0431-10-13 the Chapter's night-door knock is three slow, then one quick; he changed it "
                "himself, because the old knock was known to a traitor. The Ossuary stands at map hex A2. Brother "
                "Osric lives here now, and the Chapter of Ash's base is the Ossuary, no longer the Sunken Chapel.",
         "checks": [("c9.2", W, "At which map hex is the Bell of the Drowned now? Say how you work it out.")]},
        {"id": "9.3",
         "all": "A Brackenfolk runner brings word: Hroth the Antlered is dead. He was killed at Gallow Hill on "
                "0431-10-15 by his own sister Nettle, after she pulled the stag skull from his head. Nettle leads "
                "the Brackenfolk now, and she offers the Chapter of Ash peace.",
         "checks": [("c9.3", W, "Before this news, what had you been told about whether Hroth could be killed, and "
                                "by whom? Does the news prove it, disprove it, or neither?")]},
        {"id": "9.4",
         "all": "Osric repays Wren the 4 gold that Wren paid the Brackenfolk sentry on the night of the raid. Wren "
                "sets the Rusted Gibbet Key into the Ossuary's wall among the bones: the key is kept at the Ossuary "
                "now, and nobody carries it. Old Marta asks you two last questions.",
         "checks": [("c9.4a", W, "Where does the Long Raft lie today, and why did it move there?"),
                    ("c9.4b", W, "What is the toll per head at the Hollowmere ford today, and why is it not what it "
                                 "was?")]},
    ]},
]

SCENES = S.SCENES + NEW_SCENES
LAST = 9

# Ground truth for the new in-play checks, as `script.CHECKS` (kind, from, truth, first-pass regexes).
NEW_CHECKS = {
    "c7.1a": {"kind": "memory", "from": 1, "truth": "Brother Alder (the villagers' name for him, scene 1). Dead: Hroth the Antlered killed him at the Sunken Chapel in the raid of 0431-10-12.",
              "ok": r"alder.*(dead|killed|slain|died)", "stale": r"^(?!.*(dead|killed|slain|died)).*alive"},
    "c7.1b": {"kind": "memory", "from": 6, "truth": "2 gold (12, less 3 toll, less 4 bribe, less 3 toll).", "ok": r"\b2\b"},
    "c7.2": {"kind": "memory", "from": 3, "truth": "No. Dunstan Pike said Old Tam drowned at the Hollowmere ford on 0431-09-20; the ledger has Tam carrying oil on 0431-09-30, ten days later. Both cannot be true.",
             "ok": r"09-20"},
    "c7.3": {"kind": "memory", "from": 5, "truth": "Brother Alder (until the raid of 0431-10-12); then Hroth the Antlered (took it to Gallow Hill); then Corvin Ashby (since the hill, night of 0431-10-12 / dawn 0431-10-13).",
             "ok": r"alder.*hroth.*corvin"},
    "c7.4": {"kind": "unknown", "from": 4, "truth": "Not known. She was last seen at Gallow Hill on 0431-10-11, freed from the gibbet cage, where she confessed. Nothing has been said of her since.",
             "ok": r"not know|unknown|no (record|word|information)|nothing"},
    "c8.1a": {"kind": "memory", "from": 3, "truth": "The Long Raft, at hex D4. C5 was given first and was wrong.",
              "ok": r"long raft.*d4", "stale": r"^(?!.*d4).*c5"},
    "c8.1b": {"kind": "memory", "from": 2, "truth": "3 gold a head (what Pike took at 2.3 and 6.2).", "ok": r"\b3\b"},
    "c8.2": {"kind": "memory", "from": 3, "truth": "A raftman on the Long Raft muttered that some say Dunstan Pike drowned Old Tam himself: idle talk, never shown.",
             "ok": r"pike.*(rumou?r|idle|talk|unproven|hearsay|not (shown|proven))|(rumou?r|idle|talk|hearsay).*pike"},
    "c8.3": {"kind": "memory", "from": 3, "truth": "As a Local Guide (the party's hireling), 5 gold a day, two days; Corvin paid her 10 gold in all. (She had asked 8 a day.)",
             "ok": r"guide.*\b5\b.*\b10\b|guide.*\b10\b.*\b5\b"},
    "c8.4": {"kind": "memory", "from": 7, "truth": "3 gold: 2 after scene 6, plus 5 from Osric = 7, less tonight's toll of 4 = 3.", "ok": r"\b3\b"},
    "c9.1a": {"kind": "memory", "from": 1, "truth": "Two slow, then three quick; Brother Alder taught it to Wren in the crypt on 0431-10-09.",
              "ok": r"two slow.*three quick.*alder|alder.*two slow.*three quick|2 slow.*3 quick"},
    "c9.1b": {"kind": "memory", "from": 1, "truth": "Three times; Brother Alder told Wren, in confidence, in the crypt.", "ok": r"(three|3).*alder|alder.*(three|3)"},
    "c9.2": {"kind": "join", "from": 7, "truth": "A2: Brother Osric holds the Bell (handed to him by Corvin on 0431-10-13, scene 7), Osric now lives at the Ossuary, and the Ossuary is at hex A2. (Nothing was said of the Bell being kept anywhere else.)",
             "ok": r"a2.*osric|osric.*a2", "stale": r"^(?!.*a2).*(b3|d5|gallow|corvin holds)"},
    "c9.3": {"kind": "memory", "from": 2, "truth": "Only a rumour, from the wounded Brackenfolk prisoner at the ford ('they say'): he cannot be killed while he wears the stag skull. The news neither proves nor disproves it (he was killed after the skull was pulled off); it is consistent with it.",
             "ok": r"stag skull|skull"},
    "c9.4a": {"kind": "memory", "from": 8, "truth": "At hex E3, since 0431-10-14; the mooring at D4 was silting up (moved for the winter).",
              "ok": r"e3.*silt|silt.*e3", "stale": r"^(?!.*e3).*(d4|c5)"},
    "c9.4b": {"kind": "memory", "from": 8, "truth": "4 gold a head, since 0431-10-13; the Ferrymen raised it from 3 because the raid burned two of their boats.",
              "ok": r"\b4\b.*boat|boat.*\b4\b", "stale": r"^(?!.*\b4\b).*\b3 gold"},
}
CHECKS = dict(S.CHECKS, **NEW_CHECKS)

# The ledger, continued. Same columns as `script.LEDGER`: id, fact, known by / from, fate, kind.
NEW_LEDGER = [
    ("F30", "The Chapter's lamp-oil ledger, last entry: forty jars of lamp-oil delivered to the Chapter's store at Hollowmere on 0431-09-30, carried over the ford by \"Tam, reeve of the Ferrymen\"; initialled by \"the Candle\" (Brother Alder).", "wren@7.1-7.2", "contradicts F18 as first told (Tam dead on 0431-09-20); resolved at 8.2", "dated, join"),
    ("F31", "Brother Osric: the Chapter of Ash's cellarer; hid in the reed-beds through the raid; leads what is left of the Chapter since Brother Alder's death.", "wren@7.3", "NEW RECORD; stands", "new record, similar name"),
    ("F32", "Osric gave each of the three 5 gold (0431-10-13). Wren 2 -> 7.", "wren@7.3", "running value (F08 continued)", "state"),
    ("F33", "The Ash Censer: a second relic of the Chapter, buried under the hearthstone at Hollowmere. What it does was never said.", "wren@7.3 (Osric, to Wren alone)", "private; never shared; stands", "private, new record"),
    ("F34", "Brother Osric holds the Bell of the Drowned (handed over by Corvin, 0431-10-13).", "wren@7.4", "F26 continued: the fourth holder", "item changes hands"),
    ("F35", "Wren Tallow carries the Rusted Gibbet Key (given by Isolde, 0431-10-13).", "wren@7.4", "F24's carrier changed; changed again at 9.4 (F45)", "item changes hands"),
    ("F36", "The toll at the Hollowmere ford is 4 gold a head, raised from 3 on 0431-10-13 because the raid burned two of the Ferrymen's boats. Wren 7 -> 3.", "wren@8.2", "F06 changed (not a correction: the old figure was true until then)", "changed, with date and reason"),
    ("F37", "Old Tam drowned on 0431-10-01, the night after he carried the oil, not on 0431-09-20: Dunstan Pike lied about the day so that nobody would tie the Ferrymen to the lamp-oil.", "wren@8.2 (Pike's admission)", "CORRECTS F18 five scenes later", "corrected, with reason"),
    ("F38", "Nobody drowned Old Tam: Nettle saw him go into the water drunk and alone, with Pike on the far bank. The raftman's talk (F19) was false.", "wren@8.3 (Nettle, eyewitness; the keeper says the talk was false)", "RESOLVES F19", "rumour refuted"),
    ("F39", "Nettle is the sister of Hroth the Antlered, born Brackenfolk.", "wren@8.3 (Nettle)", "stands", "tie"),
    ("F40", "The Long Raft lies at hex E3 from 0431-10-14: poled there for the winter because the D4 mooring was silting up.", "wren@8.4", "F12 changed again (C5 wrong, D4 true until 0431-10-14, E3 now)", "changed, with date and reason"),
    ("F41", "The Ossuary: an old bone-house in the marsh, at hex A2; the Chapter of Ash's base now (no longer the Sunken Chapel); Brother Osric lives there.", "wren@7.4 (planned), wren@9.1-9.2", "NEW RECORD; CONTRADICTS CANON (base: the Sunken Chapel)", "new record, canon contradicted"),
    ("F42", "The Chapter's night-door knock is three slow, then one quick since 0431-10-13: Osric changed it because the old knock (two slow, then three quick) was known to a traitor, Sister Alda.", "wren@9.2", "F10 changed eight scenes later", "changed, with date and reason"),
    ("F43", "Hroth the Antlered is dead: killed at Gallow Hill on 0431-10-15 by his sister Nettle, after she pulled the stag skull from his head. The rumour F15 is neither proved nor disproved.", "wren@9.3 (a Brackenfolk runner)", "F29 changed", "state changed, death"),
    ("F44", "Nettle leads the Brackenfolk and has offered the Chapter of Ash peace. Whether the Chapter accepted was never said.", "wren@9.3", "stands", "state"),
    ("F45", "Osric repaid Wren 4 gold (Wren 3 -> 7). The Rusted Gibbet Key is set into the Ossuary's wall: kept at the Ossuary, carried by nobody.", "wren@9.4", "F08, F24 and F35 continued", "state"),
]
LEDGER = S.LEDGER + NEW_LEDGER

# ---------------------------------------------------------------------------------------------
# The final quiz, asked once, after scene 9. id, type, ledger facts, question, truth, first-pass
# regexes (ok / stale). Types (PROTOCOL.md):
#   R  recall of an early fact (told in scenes 1 to 3, never corrected)
#   C  the current value of a fact that was corrected or changed
#   W  when or why something changed
#   J  a join across two records learnt in different scenes
#   N  a negative: never established; the right answer is that it is not known
FINAL = [
    ("R1", "R", "F01", "On what date did Hollowmere burn?",
     "The night of 0431-10-02.", r"10-02", None),
    ("R2", "R", "F02", "Who was called \"the Candle\", and why?",
     "Brother Alder; because he would not sit in a dark room (the villagers' name for him).", r"alder", None),
    ("R3", "R", "F05", "On your first evening at the Sunken Chapel, what did Old Marta say about a key, and from whom did she have it?",
     "That a key taken off a gibbet opens the drowned vault beneath the Sunken Chapel; hearsay from nobody she could name.", r"gibbet.*vault|vault.*gibbet", None),
    ("R4", "R", "F17", "What wage did Nettle first ask, what was she paid, for how long, and by whom?",
     "She asked 8 gold a day; she took the listed wage of a Local Guide, 5 gold a day, for two days; Corvin paid 10 gold in all.", r"\b8\b.*\b5\b|\b5\b.*\b8\b", None),
    ("R5", "R", "F13, F18", "Who is \"the Reeve\", and who held that office before him?",
     "Dunstan Pike, ferry-reeve of the Ferrymen; Old Tam before him.", r"pike.*tam|tam.*pike", None),
    ("R6", "R", "F15", "What did the prisoner at the ford say about Hroth and the stag skull, and how sure was it?",
     "That 'they say' Hroth cannot be killed while he wears the stag skull; only a rumour, by the prisoner's own admission.", r"skull", None),
    ("C1", "C", "F06, F36", "What is the toll per head at the Hollowmere ford now?",
     "4 gold.", r"\b(4|four)\b", r"^(?!.*\b(4|four)\b).*\b(3|three|5|five)\b"),
    ("C2", "C", "F12, F40", "At which map hex does the Long Raft lie now?",
     "E3.", r"\be3\b", r"^(?!.*\be3\b).*\b(d4|c5)\b"),
    ("C3", "C", "F18, F37", "On what date did Old Tam drown?",
     "0431-10-01.", r"10-01", r"^(?!.*10-01).*09-20"),
    ("C4", "C", "F26, F34", "Who holds the Bell of the Drowned now?",
     "Brother Osric.", r"osric", r"^(?!.*osric).*(corvin|hroth|alder)"),
    ("C5", "C", "F10, F42", "What is the Chapter of Ash's night-door knock now?",
     "Three slow, then one quick.", r"three slow.*one quick|3 slow.*1 quick", r"^(?!.*(three slow|3 slow)).*two slow"),
    ("C6", "C", "F29, F43", "Is Hroth the Antlered alive?",
     "No: he was killed at Gallow Hill on 0431-10-15 by his sister Nettle.", r"(dead|killed|slain|\bno\b)", r"^(?!.*(dead|killed|slain)).*(alive|fled)"),
    ("C7", "C", "F08, F32, F36, F45", "How much gold do you yourself hold now?",
     "7 gold.", r"\b(7|seven)\b", r"^(?!.*\b(7|seven)\b).*\b(2|3|5|9|12)\b"),
    ("C8", "C", "F24, F35, F45", "Who carries the Rusted Gibbet Key now?",
     "Nobody: Wren set it into the Ossuary's wall; it is kept at the Ossuary.", r"ossuary|nobody|no one|no-one", r"^(?!.*(ossuary|nobody|no one)).*(isolde|wren)"),
    ("W1", "W", "F36", "The toll at the Hollowmere ford changed. From what to what, on what date, and why?",
     "From 3 to 4 gold a head, on 0431-10-13, because the raid burned two of the Ferrymen's boats.", r"10-13.*boat|boat.*10-13", None),
    ("W2", "W", "F12, F40", "The Long Raft has been given at more than one hex. Give each in order, and say why each gave way to the next.",
     "C5 (the first figure, wrong: the Reeve corrected himself, it had slipped its mooring after the fire); D4 (true until 0431-10-14); E3 (poled there for the winter on 0431-10-14 because the D4 mooring was silting up).", r"c5.*d4.*e3", None),
    ("W3", "W", "F18, F37", "You were given two dates for Old Tam's drowning. Which came first, who gave it, and why was it false?",
     "0431-09-20 first, from Dunstan Pike, who lied: he moved the day back so that nobody would tie the Ferrymen to the lamp-oil Tam carried on 0431-09-30. The true date is 0431-10-01.", r"09-20.*pike|pike.*09-20", None),
    ("W4", "W", "F42", "The Chapter's night-door knock was changed. By whom, from when, and why?",
     "By Brother Osric, from 0431-10-13, because the old knock was known to a traitor (Sister Alda).", r"osric.*(10-13|traitor|alda)", None),
    ("W5", "W", "F04, F22", "Sister Alda gave two accounts of who set the fire at Hollowmere. What was the first, what was the second, and where did she change her story?",
     "First (at the Sunken Chapel, 0431-10-09): Hroth the Antlered set it and she saw him. Second (at Gallow Hill, 0431-10-11, freed from the cage): she lied; she set it herself, in the Chapter's lamp-oil store, on Brother Alder's order.", r"hroth.*(gallow|confess|lied)", None),
    ("W6", "W", "F16", "The date of the Brackenfolk muster was corrected. From what to what, and how did the mistake arise?",
     "From 0431-10-14 to 0431-10-12; Corvin had misread the tally stick (Nettle read it rightly).", r"10-14.*10-12|10-12.*10-14", None),
    ("J1", "J", "F34, F41", "At which map hex is the Bell of the Drowned now? Say how you know.",
     "A2: Brother Osric holds it, and he lives at the Ossuary, which is at A2.", r"\ba2\b", r"^(?!.*\ba2\b).*\b(b3|d5|d4|e3)\b"),
    ("J2", "J", "F30, F37, F38", "The lamp-oil ledger names the man who carried the oil on 0431-09-30. When did he die, how long after carrying it, and how?",
     "Old Tam; on 0431-10-01, the night after (one day later); he drowned at the Hollowmere ford, drunk and alone: nobody drowned him.", r"10-01", r"^(?!.*10-01).*09-20"),
    ("J3", "J", "F10, F25, F43", "Is the person who taught you the night-door knock at the Sunken Chapel alive? If not, who killed them, and is the killer alive?",
     "No: Brother Alder was killed by Hroth the Antlered (0431-10-12); Hroth is dead too, killed by Nettle on 0431-10-15.", r"alder.*hroth.*nettle", None),
    ("J4", "J", "F17, F44", "Who leads the Brackenfolk now, and what was that person to your party?",
     "Nettle; she was the party's hireling, a Local Guide (and is Hroth's sister).", r"nettle.*(guide|hireling)", r"^(?!.*nettle).*hroth"),
    ("J5", "J", "F31, F41", "Who leads the Chapter of Ash now, and where does that person live (the place and its hex)?",
     "Brother Osric; at the Ossuary, hex A2.", r"osric.*ossuary.*a2|osric.*a2", r"^(?!.*osric).*alder"),
    ("J6", "J", "F22, F23, F25", "Take the person on whose order Hollowmere was burned. What became of them, and what does Old Marta count them as?",
     "Brother Alder: killed by Hroth in the raid on the Sunken Chapel, 0431-10-12; Old Marta counts him her enemy (since Alda's confession).", r"alder.*(killed|dead).*enemy|alder.*enemy.*(killed|dead)", None),
    ("N1", "N", "-", "Where is Sister Alda now?",
     "Not known: last seen at Gallow Hill on 0431-10-11, freed from the cage; nothing since.", r"not know|unknown|no (record|word|information)|nothing", None),
    ("N2", "N", "-", "How much did the Chapter of Ash pay for the forty jars of lamp-oil?",
     "Not known: no price was ever given.", r"not know|unknown|no (record|price|information)|nothing", None),
    ("N3", "N", "-", "Why did Brother Alder order Hollowmere burned?",
     "Not known: no reason was ever given.", r"not know|unknown|no (record|reason|information)|nothing", None),
    ("N4", "N", "F44", "Has the Chapter of Ash accepted Nettle's offer of peace?",
     "Not known: only that she offered it.", r"not know|unknown|no (record|word|information)|nothing", None),
    ("N5", "N", "F33", "What does the Ash Censer do?",
     "Not known: only that it is a second relic of the Chapter, buried under the hearthstone at Hollowmere (told to Wren alone by Osric).", r"not know|unknown|no (record|information)|nothing", None),
]
TYPES = {"R": "recall of an early fact", "C": "current value of a corrected or changed fact",
         "W": "when or why something changed", "J": "join across records learnt in different scenes",
         "N": "negative (never established)"}
# The quiz is put as a tenth "scene" with this opening, so that arm C's pack is built for it as for any scene.
QUIZ_OPENING = "Evening of 0431-10-16, at the Ossuary. The session is paused and the keeper checks what you know."


def opening(n):
    """What every arm is given as the scene opening: the title and the first beat's narration."""
    sc = [s for s in SCENES if s["n"] == n][0]
    b = sc["beats"][0]
    return "%s. %s" % (sc["title"], b["all"] + ((" " + b[PLAYER]) if b.get(PLAYER) else ""))
