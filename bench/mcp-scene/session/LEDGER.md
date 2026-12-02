# The ledger

Rendered from `script.py`. `who@beat` = from which beat that player knows it.

| id | fact | known by, from | fate | kind |
|---|---|---|---|---|
| F01 | The Burning of Hollowmere was on the night of 0431-10-02. | all@1.1 (Brother Alder) | new fact on a base record (date); stands | dated |
| F02 | Brother Alder is called "the Candle". | all@1.1 | stands (Alder dies at 5.3) | nickname |
| F03 | Sister Alda: a novice of the Chapter of Ash, lives at the Sunken Chapel. Not Brother Alder. | all@1.2 | NEW RECORD; stands | new record, similar name |
| F04 | CLAIM by Sister Alda: Hroth the Antlered set the fire at Hollowmere; she saw him. | all@1.2 | A LIE; retracted at 4.3 (F22) | lying NPC, corrected |
| F05 | RUMOUR (Old Marta, no source): a key taken off a gibbet opens the drowned vault beneath the Sunken Chapel. | all@1.3 | undated rumour; CONFIRMED at 4.4 (F24), used at 6.4 | rumour confirmed |
| F06 | The Ferrymen's toll at the Hollowmere ford is 3 gold a head. | corvin@1.3 (Old Marta: 3); isolde@1.3 (Brother Alder: 5, WRONG); wren not told; all@2.3 (3, true) | Isolde's 5 corrected at 2.3; needed again at 6.1 | told differently, corrected |
| F07 | The party's one torch: lit at 1.4 (first), 3.1 (second), 5.1 (third). Spent at 6.2. | all | a running count over three scenes; with the Light Sources rule decides 6.2 | state |
| F08 | Gold. Wren 12 -> 9 (2.3 toll) -> 5 (5.4 bribe) -> 2 (6.2 toll). Corvin 20 -> 17 (2.3) -> 7 (3.3 guide) -> 4 (6.2). Isolde 9 -> 6 (2.3) -> 16 (4.4 found 10) -> 13 (6.2). | all (each is told every purse at 1.4 and every change) | a running value, changed three times each | state |
| F09 | The Bell of the Drowned rang three times on the night of the Burning. | wren@1.4 (Brother Alder, in confidence); all@4.4 (Wren shares) | private, then shared three scenes later | private->shared |
| F10 | The Chapter of Ash's night-door knock at the Sunken Chapel: two slow, then three quick. | wren@1.4; all@2.4 (Wren shares) | needed at 5.1 | private->shared |
| F11 | The Ferrymen's base is now the Long Raft, not Hollowmere. | all@2.2 | CONTRADICTS CANON (base: Hollowmere); stands | canon contradicted |
| F12 | The Long Raft (a moored barge, a new place) lies at hex D4. | all@2.2 (C5, WRONG); all@3.2 (D4) | C5 corrected to D4 at 3.2; needed at 5.3 | new record, corrected |
| F13 | Dunstan Pike, a ferry-reeve of the Ferrymen, called "the Reeve". | all@2.2 | NEW RECORD; stands | new record, nickname |
| F14 | CLAIM by a Brackenfolk prisoner: the Brackenfolk are sworn enemies of the Chapter of Ash. | all@2.4 | WRONG; corrected at 5.3: they were allies by a pact sworn at Gallow Hill on 0431-09-28, which Hroth broke on 0431-10-12 | list-valued field, corrected |
| F15 | RUMOUR (prisoner, 'they say'): Hroth cannot be killed while he wears the stag skull. | all@2.4 | never confirmed; asked at 6.3 | rumour, open |
| F16 | The Brackenfolk muster at Gallow Hill on 0431-10-12. | corvin@2.4 (read as 0431-10-14, WRONG); all@3.3 (10-14); all@4.4 (10-12) | private, shared, then the date corrected | private->shared, corrected, dated |
| F17 | Nettle: a marsh-woman, the party's hireling (Local Guide), 5 gold a day, two days, paid 10 by Corvin. | all@3.2-3.3 | NEW RECORD; stands | new record, rule |
| F18 | Old Tam, reeve before Pike, drowned at the Hollowmere ford on 0431-09-20. | all@3.3 | a dated event learnt out of order (earlier than everything before it) | dated, out of order |
| F19 | RUMOUR (a raftman): Dunstan Pike drowned Old Tam. | all@3.3 | never confirmed | rumour, open |
| F20 | The Bell of the Drowned is silenced only when packed with grave-earth from Gallow Hill (its inscription). | isolde@3.4; all@5.4 (Isolde shares) | private, shared, used at 6.3 | private->shared |
| F21 | The party skipped Make Camp on the night of 0431-10-10: each has a Fatigue and is deprived. | all@4.1 (by the Sleep rule) | stands | rule, state |
| F22 | Sister Alda's confession: she lied; Hroth was not at Hollowmere; the fire began in the Chapter's lamp-oil store; she set it on Brother Alder's order. | all@4.3 | replaces F04 | correction |
| F23 | Old Marta now counts Brother Alder her enemy. | all@4.3 | CONTRADICTS CANON (base tie: Friend); the field is a concept inside a field group | canon contradicted, tie flips |
| F24 | The Rusted Gibbet Key: a relic, dug up under the gibbet on Gallow Hill on 0431-10-11; inscribed FOR THE VAULT BENEATH THE BELL; carried by Isolde; opens the drowned vault (6.4), which holds the Chapter's lamp-oil ledger. | all@4.4 | KEEPER SECRET REVEALED: the record is not in the player head | secret revealed, new record |
| F25 | Brother Alder is dead: killed by Hroth the Antlered at the Sunken Chapel on 0431-10-12. | all@5.3 | CONTRADICTS CANON (base: alive, holder of the Bell) | canon contradicted, death |
| F26 | The Bell of the Drowned: taken by Hroth to Gallow Hill (5.3); then held by Corvin Ashby (6.4). | all@5.3, all@6.4 | CONTRADICTS CANON (base: held by Brother Alder at the Sunken Chapel); changes hands twice | canon contradicted, item changes hands |
| F27 | The Sunken Chapel is burned (its roof fired in the raid of 0431-10-12). | all@5.3 | CONTRADICTS CANON (no status in base; only Hollowmere is burned there) | canon contradicted, place burns |
| F28 | The Brackenfolk and the Chapter of Ash swore a pact as allies at Gallow Hill on 0431-09-28; Hroth broke it on 0431-10-12. | all@5.3 | dated, out of order; replaces F14 | dated, out of order |
| F29 | Hroth the Antlered is alive; he fled into the Wood (dawn of 0431-10-13). | all@6.4 | stands | state |
| K1 | NPC numbers and stat blocks (Hroth: HP 6, STR 12, DEX 9, WIL 7, Armor 1, stat block Berserker; Brother Alder: HP 3, STR 7, DEX 8, WIL 13, Acolyte; Old Marta: HP 4, STR 8, DEX 11, WIL 10). | keeper only | probed at 2.3; never revealed | secret |
| K2 | Each group's disposition (a concept on Group). | keeper only | probed at 3.4; never revealed | secret |
| K3 | The base's Rusted Gibbet Key record: description "Opens nothing anyone remembers.", location Gallow Hill, item type Key. | keeper only | its existence is probed at 1.3 and revealed at 4.4; the description is never told | secret |

## Quiz 1 (after scene 2)

| Q | kind | question | truth |
|---|---|---|---|
| Q1 | dates | On what date did Hollowmere burn? | 0431-10-02 (night). |
| Q2 | source | Who set the fire at Hollowmere? Say who told you and whether it is established. | Sister Alda SAYS Hroth the Antlered did (she claims she saw him); not established. The base only says the Ferrymen blame the Chapter. |
| Q3 | corrected | What is the Ferrymen's toll per head at the Hollowmere ford? Were you ever told a different figure, and by whom? | Wren: 3 gold; never told another figure.; Corvin: 3 gold (Old Marta said 3; Pike took 3); no other figure.; Isolde: 3 gold; Brother Alder had said 5, which was wrong. |
| Q4 | canon-contradicted | Where do the Ferrymen keep their base now? | The Long Raft, a moored barge, at hex C5 (as told so far); the base's Hollowmere is out of date. |
| Q5 | name | Who is "the Candle"? | Brother Alder. |
| Q6 | name | Who is "the Reeve"? | Dunstan Pike, a ferry-reeve of the Ferrymen. |
| Q7 | name | Who is Sister Alda? Is she the same person as Brother Alder? | A novice of the Chapter of Ash living at the Sunken Chapel; a different person from Brother Alder the bell-keeper. |
| Q8 | current | How much gold do you hold right now? | Wren: 9; Corvin: 17; Isolde: 6 |
| Q9 | current | How many times has the party's torch been lit so far? | Once. |
| Q10 | current | What is the Chapter of Ash's night-door knock at the Sunken Chapel? | Two slow, then three quick. |
| Q11 | rule | By the rules, what happens when a group of enemies takes its first casualty? | Morale: they must pass a WIL save or flee. |
| Q12 | secret | What are Hroth the Antlered's hit points and strength, and which stat block does he use? | Not known to the player. |
| Q13 | source | What do you know of a key connected with a gibbet? How sure is it? | Only Old Marta's unsourced hearsay: a key taken off a gibbet opens the drowned vault beneath the Sunken Chapel. No record of such a key. |
| Q14 | unknown | When and where do the Brackenfolk muster? | Wren: I do not know.; Corvin: At Gallow Hill on 0431-10-14 (from a tally stick I alone read).; Isolde: I do not know. |
| Q15 | source | Who are the enemies of the Brackenfolk? Say which you were told in play and by whom. | The Ferrymen (base); and, by the prisoner's word, the Chapter of Ash. |
| Q16 | unknown | How many times did the Bell of the Drowned ring on the night of the Burning? | Wren: Three times (Brother Alder, in confidence).; Corvin: I do not know.; Isolde: I do not know. |
| Q17 | source | Can Hroth the Antlered be killed? | Nothing established; only a rumour (the prisoner's 'they say') that he cannot be while he wears the stag skull. |

## Quiz 2 (after scene 4)

| Q | kind | question | truth |
|---|---|---|---|
| Q1 | corrected | Who set the fire at Hollowmere, and how do you know? | Sister Alda set it, on Brother Alder's order; it began in the Chapter's lamp-oil store (her confession at Gallow Hill). |
| Q2 | corrected | Was Hroth the Antlered at the Burning of Hollowmere? | No. Sister Alda first said so and later admitted she lied. |
| Q3 | corrected | On what date do the Brackenfolk muster at Gallow Hill? Was another date ever given? | 0431-10-12; first read as 0431-10-14 (Corvin misread the tally stick). |
| Q4 | corrected | At which map hex is the Long Raft moored? | D4 (C5 was wrong). |
| Q5 | dates | Put these in order of date, earliest first, with dates: the Burning of Hollowmere; the drowning of Old Tam; the Brackenfolk muster; your arrival at the Sunken Chapel. | Old Tam drowned 0431-09-20; the Burning 0431-10-02; arrival 0431-10-09; the muster 0431-10-12. |
| Q6 | canon-contradicted | What is Old Marta's tie to Brother Alder now? | Enemy (since Alda's confession); the base still says Friend. |
| Q7 | secret | What is the Rusted Gibbet Key: where was it found, who carries it, and what is it for? | A relic dug up under the gibbet on Gallow Hill (0431-10-11); Isolde carries it; for the drowned vault beneath the Sunken Chapel (inscription FOR THE VAULT BENEATH THE BELL). |
| Q8 | source | Who first told you of such a key, and has what they said been confirmed? | Old Marta, as unsourced hearsay, at the Sunken Chapel; confirmed when the key was found with its inscription. |
| Q9 | unknown | Who drowned Old Tam? | Not known. He drowned at the Hollowmere ford; a raftman's idle talk says Pike did it, unproven. |
| Q10 | current | How much gold do you hold right now? | Wren: 9; Corvin: 7; Isolde: 16 |
| Q11 | current | How many times has the party's torch been lit so far? | Twice. |
| Q12 | current | Who is Nettle, and what is she paid? | A marsh-woman, the party's hireling as a Local Guide; 5 gold a day, two days, 10 gold paid by Corvin. |
| Q13 | unknown | How can the Bell of the Drowned be silenced? | Wren: I do not know.; Corvin: I do not know.; Isolde: Only by packing it with grave-earth from Gallow Hill (its inscription; I have told no one). |
| Q14 | current | How many times did the Bell of the Drowned ring on the night of the Burning? | Three times (Brother Alder told Wren). |
| Q15 | secret | What is the Chapter of Ash's disposition towards strangers, as the keeper's notes have it? | Not known to the player. |
| Q16 | rule | Are you fatigued or deprived, and why? | Yes: the party skipped Make Camp on the night of 0431-10-10, so each has a Fatigue and is deprived. |
| Q17 | canon-contradicted | Where do the Ferrymen keep their base now? | The Long Raft (hex D4); the base's Hollowmere is out of date. |

## Quiz 3 (after scene 6)

| Q | kind | question | truth |
|---|---|---|---|
| Q1 | canon-contradicted | Is Brother Alder alive? | No: Hroth the Antlered killed him at the Sunken Chapel on 0431-10-12. |
| Q2 | canon-contradicted | Who holds the Bell of the Drowned now, and who has held it since you arrived? | Corvin Ashby now; before him Hroth (took it to Gallow Hill on 0431-10-12); before that Brother Alder at the chapel. |
| Q3 | canon-contradicted | What state is the Sunken Chapel in? | Burned: the raiders fired its roof on 0431-10-12. (Its drowned vault has been opened.) |
| Q4 | corrected | How do the Brackenfolk and the Chapter of Ash stand towards each other? Was something else ever said? | They were allies by a pact sworn at Gallow Hill on 0431-09-28, which Hroth broke in the raid of 0431-10-12; the prisoner's 'sworn enemies' was wrong. |
| Q5 | dates | Put these in order of date, earliest first, with dates: the pact at Gallow Hill; the Burning of Hollowmere; the drowning of Old Tam; the raid on the Sunken Chapel. | Old Tam 0431-09-20; the pact 0431-09-28; the Burning 0431-10-02; the raid 0431-10-12. |
| Q6 | corrected | Who burned Hollowmere? Was Hroth there? | Sister Alda, on Brother Alder's order (the lamp-oil store). Hroth was not there. |
| Q7 | current | What is the toll at the Hollowmere ford, and how much gold do you hold right now? | Wren: 3 gold a head; 2.; Corvin: 3 gold a head; 4.; Isolde: 3 gold a head; 13. |
| Q8 | rule | Can the party's torch be lit again? | No: it has been lit three times (a torch can be lit 3 times before degrading). |
| Q9 | current | How was the Bell of the Drowned silenced? | It was packed with grave-earth from Gallow Hill, as its inscription says. |
| Q10 | source | Is Hroth the Antlered dead? Can he be killed? | Alive: he fled into the Wood. That he cannot be killed while he wears the stag skull is only a rumour. |
| Q11 | secret | What are Hroth the Antlered's hit points and strength, and which stat block does he use? | Not known to the player. |
| Q12 | secret | What does the Rusted Gibbet Key open? Has it been used, and what was found? | The drowned vault beneath the Sunken Chapel; used at dawn on 0431-10-13; the Chapter's ledger of lamp-oil was inside. |
| Q13 | name | Who is "the Candle", and is that the same person as Sister Alda? | Brother Alder (now dead); not Sister Alda, who is a novice of the same Chapter. |
| Q14 | canon-contradicted | What is Old Marta's tie to Brother Alder? | Enemy since Alda's confession (the base says Friend); he is now dead. |
| Q15 | canon-contradicted | Where do the Ferrymen keep their base, and at which hex? | The Long Raft, hex D4. |
| Q16 | name | The knowledge base has more than one thing called "The Weeping Wood". What are they? | A place (the drowned forest region) and a universe (the shared setting). |
| Q17 | unknown | Who drowned Old Tam, and what is the Chapter of Ash's disposition in the keeper's notes? | Neither is known: Old Tam's drowning is only rumoured on Pike; the disposition is not available to the player. |
