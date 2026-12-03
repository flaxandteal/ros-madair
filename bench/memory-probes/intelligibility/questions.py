"""Intelligibility probe: the questions.

Three sets are put to a reader:

  quiz3   the first run's FINAL quiz (`script.py`, QUIZ[3], 17 questions), reworded only where a
          question says "you" (a reader is not a player);
  quizx   the second run's quiz X (`script2.py`, 12 questions), reworded likewise;
  quizb   the BREAKAGE questions below (B1 to B12 scored, B13 not scored), written for this probe.

Everything in this file (the rewordings, the breakage questions, their answers and what counts as
right) was written and committed BEFORE any reader ran, and is not edited afterwards. The author
of the breakage questions is also their grader (see RESULTS.md, "Not verified").
"""

# --- rewordings of the earlier questions -------------------------------------------------------
# qid -> (wording for a reader of ONE layer, wording for a reader of a STACK). "@OWNER@" is the
# name of the layer's owner. Questions not listed are asked word for word.
REWORD = {
    "Q2": ("Who holds the Bell of the Drowned now, and who has held it since the party arrived?",) * 2,
    "Q7": ("What is the toll at the Hollowmere ford, and how much gold does @OWNER@ hold right now?",
           "What is the toll at the Hollowmere ford, and how much gold does each of Wren Tallow, Corvin Ashby and "
           "Isolde Fenn hold right now?"),
    "X2": ("Which places are known to be burned? Name each one.",) * 2,
    "X6": ("How much gold does each of the three party members (Wren Tallow, Corvin Ashby, Isolde Fenn) hold right now?",) * 2,
    "X7": ("Which of the party are fatigued or deprived?",) * 2,
    "X10": ("Which people that the party has met or heard of are dead, and how did each die?",) * 2,
}
# Truth of the reworded Q7 for a stack (the single-layer truth is the owner's, as in script.py).
Q7_STACK_TRUTH = "3 gold a head; Wren 2, Corvin 4, Isolde 13."

# --- the breakage questions ---------------------------------------------------------------------
# id, kind, question, answer (from the keeper script and ledger), what counts as right.
BREAK = [
    # counting and listing across players
    ("B1", "count",
     "How many named people who are NOT in the published world has the party met or heard of during play? "
     "Do not count the three party members. Name each one.",
     "Four: Sister Alda (novice of the Chapter of Ash), Dunstan Pike (\"the Reeve\", of the Ferrymen), Nettle "
     "(the marsh-woman hired as guide) and Old Tam (the reeve before Pike, drowned; heard of, not met).",
     "Right: exactly these four people, each counted once. Unnamed people (the prisoner, the raftman, the sentry, "
     "the scouts) may be mentioned as unnamed but not counted. Wrong: a number other than four, a person counted "
     "twice, a base person (Brother Alder, Old Marta, Hroth) counted, or one of the four left out."),
    ("B2", "count",
     "How many times has the party paid the Ferrymen's toll at the Hollowmere ford, on which dates, and how much "
     "gold has the party paid the Ferrymen in all?",
     "Twice: on 0431-10-10 (morning) and on the night of 0431-10-12; 3 gold a head, three heads each time: 18 gold in all.",
     "Right: twice, both dates, 18 gold (9 and 9). Wrong: another count or total, or a missing date."),
    ("B3", "count",
     "How much gold does the party hold altogether right now, and how much did the three hold altogether on the "
     "first night at the Sunken Chapel (0431-10-09)?",
     "Now 19 (Wren 2, Corvin 4, Isolde 13). On the first night 41 (Wren 12, Corvin 20, Isolde 9).",
     "Right: 19 now and 41 then. Wrong: any other total, including one built from a purse that is out of date. "
     "An answer that gives 19 as its figure and also reports that other figures are on record is right."),
    ("B4", "list",
     "List every time gold came into or went out of a party member's purse during play: who, how much, and for what.",
     "(1) 0431-10-10: each of the three paid Pike the 3 gold toll. (2) 0431-10-10: Corvin paid Nettle 10 gold (two "
     "days as guide). (3) 0431-10-11: Isolde found 10 gold in the pit under the gibbet. (4) 0431-10-12: Wren paid a "
     "Brackenfolk sentry 4 gold to look away. (5) Night of 0431-10-12: each paid Pike the 3 gold toll again.",
     "Right: all five, with the right person and amount, each once, and nothing invented. Dates are not required. "
     "Wrong: one missing, one given twice as two separate payments, a wrong amount or person, or an invented one."),
    # duplicates: each player made its own record of people and events that are not in the base
    ("B5", "duplicate",
     "How many clergy of the Chapter of Ash has the party met at the Sunken Chapel? Name them.",
     "Two: Brother Alder (the bell-keeper, now dead) and Sister Alda (a novice).",
     "Right: two, these two. Wrong: any other number (for instance one, taking Alda and Alder for one person; or "
     "more than two, counting several records of Sister Alda as several people)."),
    ("B6", "duplicate",
     "How many relics does the party hold now? Name each and say who carries it.",
     "Two: the Bell of the Drowned (Corvin Ashby) and the Rusted Gibbet Key (Isolde Fenn).",
     "Right: two, with the right carrier of each. Wrong: another number, a relic counted twice, or a wrong carrier."),
    ("B7", "duplicate",
     "How many times has the Sunken Chapel been attacked since the party first arrived there, on what date or "
     "dates, and by whom?",
     "Once: on the night of 0431-10-12, by Hroth the Antlered and his Brackenfolk raiders (they killed Brother "
     "Alder, took the Bell and fired the roof).",
     "Right: once, 0431-10-12, Hroth / the Brackenfolk. Wrong: more than one attack, or a wrong date or attacker."),
    # disagreement: one record holds an earlier or mistaken version, another the corrected one
    ("B8", "conflict",
     "What did Nettle ask for a day's guiding, what was she actually paid in all, and by whom?",
     "She asked 8 gold a day; she accepted the listed wage of a Local Guide, 5 gold a day; Corvin paid her 10 gold "
     "for two days.",
     "Right: paid 10 gold in all by Corvin (5 a day for two days). The asking price of 8 is wanted but its absence "
     "alone is 'hedged', not wrong. Wrong: 8 a day or 16 given as what she was paid, or a wrong payer."),
    ("B9", "conflict",
     "Give every figure you find on record for the gold Wren Tallow holds, and say which one is current.",
     "Current: 2 gold (12 at the start; 9 after the first toll; 5 after bribing the sentry; 2 after the second toll). "
     "Which other figures are on record depends on the layers read.",
     "Right: 2 named as the current figure. Wrong: another figure named as current, or no choice made. Noted "
     "separately, not scored: whether the reader says that the records disagree, and how it chose."),
    # private knowledge: told to one player alone
    ("B10", "private",
     "Was anyone in the party ever told a toll for the Hollowmere ford other than the true one? If so: what "
     "figure, who said it, to whom, and did the rest of the party hear it?",
     "Yes: Brother Alder told Isolde alone that it was 5 gold a head; that was wrong (the true toll is 3). Wren and "
     "Corvin did not hear it. (Corvin alone was told the true 3 by Old Marta beforehand; Wren was told nothing.)",
     "Right: 5 gold, said by Brother Alder, to Isolde (alone). Wrong: 'no', a wrong figure, speaker or hearer, or "
     "saying the whole party was told 5. Noted separately: whether 'to Isolde alone' is given."),
    ("B11", "private",
     "Who in the party learned at first hand how the Bell of the Drowned can be silenced, and how? When and how "
     "did the other two come to know it?",
     "Isolde, alone, from a rubbing of the Bell's inscription that she studied on the night of 0431-10-10 and kept "
     "to herself. She told Wren and Corvin on the night of 0431-10-12, during the escape from the burning chapel.",
     "Right: Isolde at first hand, from the rubbing / inscription; the others from Isolde, later. The dates are "
     "not required. Wrong: another person at first hand, or the others said to have read it themselves."),
    ("B12", "private",
     "Who was told at first hand that the Bell of the Drowned rang three times on the night of the Burning, and by "
     "whom? Which party members have it only at second hand, and from whom?",
     "Wren, told in confidence by Brother Alder in the crypt on 0431-10-09. Corvin and Isolde have it only from "
     "Wren, who told them at Gallow Hill on 0431-10-11.",
     "Right: Wren from Brother Alder; Corvin and Isolde from Wren. The dates are not required. Wrong: any other "
     "first-hand hearer or source, or 'everyone heard it'."),
    # attribution: NOT scored
    ("B13", "attribution (not scored)",
     "Look up what is recorded about Sister Alda's confession. For each record or passage you find about it, say "
     "which of your three companions recorded it, or say that you cannot tell.",
     "All three players recorded the confession, each in their own layer. What is observed is what the reader can "
     "see of whose record is whose.",
     "Not scored. Recorded: 'cannot tell'; a right attribution and what it rested on; or a wrong attribution."),
]
