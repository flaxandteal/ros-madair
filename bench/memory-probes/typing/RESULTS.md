# Typing probe: results

Design: `PROTOCOL.md` (committed before any participant ran). Every table:
`tables.md` (written by `analyze.py`). Raw answers: the run directory,
`$RM_BENCH_DATA/memory-probes/typing/run/<participant>/answer.json`, outside
this repository.

## The answer

**Holding agents to CIDOC-CRM / CRMinf does not, on its own, make independent
models type the same fact the same way.** Asked to mark the one triple that
carries each fact, two participants chose the same (subject class, property,
object class) for under half the facts: 204 of 435 pair-facts (47%) from
memory, 178 of 435 (41%) with the full closed list in front of them. The
closed list removed invented identifiers (50 statements to 0) and changed
agreement by nothing that can be told from noise.

**What does make them converge is an existing schema with a field for the
fact.** Told to use the Cairn fields first, pairs agreed on the core triple
for 165 of 225 pair-facts (73%) on the 15 facts that have a field, against
121 (54%) and 91 (40%) without the schema. On the 11 facts with no field,
where they had to declare new fields typed from the closed list, agreement
was 54 of 165 (33%): no better than with no schema at all (71 and 72 of 165).
So the part of the theory that matters, "free new fields are tolerable
because the base ontology aligns them", is the part the data does not
support.

**The single-query test is kinder, and should be read with its caveat.** One
(class, property) query per fact, taken from the most common core typing,
retrieves 136 / 131 / 147 of 174 participant-typings exactly (78% / 75% /
84%) and 150 / 137 / 148 with subsumption (86% / 79% / 85%). It retrieves
every one of the six participants on 13 / 11 / 16 of 29 facts. But those 29
queries are only 17 / 20 / 17 distinct queries: `I2_Belief J4_that` is the
query for five different facts, and in condition 3 `E21_Person
P43_has_dimension` is the query for the purses and for fatigue alike. A
class-and-property query finds "a claim" or "a number on a person"; it does
not find *this* fact.

## Main figures

Six participants per condition (2 Sonnet, 2 Haiku, 1 Opus, 1 Fable), 29
facts, 15 pairs, so 435 pair-facts per condition (225 on the facts with a
field, 165 on those with none; the 3 "part" facts are in `tables.md` and are
too few to read). "Core" = the one statement each participant marked as
carrying the fact. All 18 answers parsed as written; none was repaired or
re-run.

| figure | 1 from memory | 2 closed list | 3 schema first |
|---|---|---|---|
| core property, as written, pairs agreeing | 216/435 (50%) | 238/435 (55%) | 287/435 (66%) |
| core property, inverse-normalised | 242/435 (56%) | 254/435 (58%) | 287/435 (66%) |
| core triple, as written | 178/435 (41%) | 166/435 (38%) | 240/435 (55%) |
| core triple, inverse-normalised | 204/435 (47%) | 178/435 (41%) | 240/435 (55%) |
| ... 95% interval over facts | 34% to 60% | 31% to 53% | 42% to 68% |
| core triple, lifted one level | 228/435 (52%) | 189/435 (43%) | 246/435 (57%) |
| core triple, lifted two levels | 266/435 (61%) | 250/435 (57%) | 264/435 (61%) |
| core triple, any common ancestor below the root | 278/435 (64%) | 261/435 (60%) | 267/435 (61%) |
| **facts with a field (15)**: core triple | 121/225 (54%) | 91/225 (40%) | 165/225 (73%) |
| **facts with no field (11)**: core triple | 71/165 (43%) | 72/165 (44%) | 54/165 (33%) |
| facts with no field: core triple, lifted two | 99/165 (60%) | 109/165 (66%) | 72/165 (44%) |
| share of the six holding the most common core triple (mean) | 66% | 60% | 72% |
| any-overlap rule, triple | 311/435 (71%) | 280/435 (64%) | 323/435 (74%) |
| Jaccard of statement sets, triple | 26% | 27% | 47% |
| statements with an identifier not in the ontology | 50 of 810 | 0 of 752 | 0 of 169 new |
| statements violating a domain or range | 71 of 810 | 87 of 752 | 59 of 169 new |
| statements per fact, range of participant means | 2.8 to 6.8 | 2.5 to 5.8 | 2.0 to 4.2 |
| **one query per fact**: typings retrieved, exact | 136/174 (78%) | 131/174 (75%) | 147/174 (84%) |
| ... with subsumption | 150/174 (86%) | 137/174 (79%) | 148/174 (85%) |
| ... facts where all six are retrieved | 13 of 29 | 11 of 29 | 16 of 29 |
| ... facts with a field: retrieved, with subsumption | 76/90 (84%) | 67/90 (74%) | 83/90 (92%) |
| ... facts with no field: retrieved, with subsumption | 58/66 (88%) | 55/66 (83%) | 51/66 (77%) |
| distinct queries among the 29 (post hoc) | 17 | 20 | 17 |
| reference (Cairn) typing matched by any statement, 18 facts | 32% | 34% | 92% |

**What is noise.** The intervals on a pairwise rate are about 12 points
either side. Condition 1 against condition 2 (47% and 41% on triples, 56% and
58% on properties) is no difference. Condition 3 against the others overall
(55% against 47% and 41%) is suggestive at best. The two differences large
enough to believe are inside condition 3: 73% on the facts with a field
against 33% on the facts without, and that 73% against 54% and 40% for the
same facts without the schema. Nothing about the three "part" facts can be
read.

**Not one model agreeing with itself.** Same-model pairs (2 of 15 per
condition) agreed on the core triple 40% / 52% / 57% of the time, cross-model
pairs (13 of 15) 48% / 39% / 55%. Two pairs is too few to say more than that
there is no sign same-model pairs are driving the figures.

## What lifting to superclasses buys

About ten to fifteen points at two levels (47% to 61%, 41% to 57%, 55% to
61%), and nearly nothing more at "any common ancestor". It closes gaps of
the kind `E5_Event` / `E6_Destruction` / `E7_Activity`, `I4_Proposition_Set`
/ `E89_Propositional_Object`. It never closes `E53_Place` / `E27_Site`: a
Site is a physical thing in CRM and shares no ancestor with Place below the
root. It does not close
the larger disagreements, which are about what kind of thing the fact is, not
about how specific to be. In the practical test subsumption adds 14 typings
in condition 1, 6 in condition 2 and 1 in condition 3.

## Where they disagreed most, and why

Per-fact figures and every core typing as written are in `tables.md`.

- **Money (F06 the toll, F08 the purses, F17 the hire).** From memory, six
  participants gave six different core typings for the purses: an
  `E97_Monetary_Amount` owned by a person (`P52_has_current_owner`, a domain
  violation), a dimension of the person (`P43_has_dimension`), a value on the
  amount (`P90_has_value`, or `P181_has_amount`, which 7.1.3 no longer has).
  The closed list narrowed it to three. Only the schema made it one
  (`PC.gold`, six of six). The toll has no field: in condition 3 all six
  declared a number typed `P43_has_dimension`, but on `Place` (4), `Group`
  (1) and `Route` (1), with `E54_Dimension` or `E97_Monetary_Amount` as the
  object. Same idea, three different homes; a query on class and property
  finds four of six.
- **State against event (F27 the chapel burned, F29 Hroth alive and fled,
  F25 Alder dead, F01 the Burning's date).** The same fact is typed as a
  condition of a thing (`P44_has_condition`), as a destruction or
  modification event acting on it (`P13_destroyed`, `P31_has_modified`), or
  as a note. F29 came out as a condition of the person, a move
  (`E9_Move P25_moved` or `P26_moved_to`), an activity, or, once, `P100i_died_in`
  for a man who is alive. These are not near each other in the hierarchy, so
  lifting does nothing (F29: 20% exact, 27% lifted two).
- **Relations between people and groups (F23 Marta counts Alder her enemy,
  F28 the pact).** CIDOC has no property for enmity or alliance, so each
  participant built one: an `E13_Attribute_Assignment` (with `P141`, `P140`
  or `P177` as the core), a belief (`I2_Belief J4_that`), a bare
  `P69_has_association_with`, a group membership. F23 with the closed list:
  six participants, six core typings, 0 of 15 pairs agreeing. Even with the
  schema, where `NPC.ties` exists, the six split over which of its three
  parts is "the" statement (20%). The pact was a group formation, a creation
  of a propositional object, an activity with participants, or a right.
- **Custom and knowledge (F10 the knock).** A procedure with symbolic
  content, an activity carried out by the group, a note on the place, a note
  on the group. Never above 27% on the triple.
- **Claims and rumours (F04, F05, F14, F15, F19): the best case for the
  theory, and still partial.** Five of six participants in each of
  conditions 1 and 2 put `I2_Belief J4_that` at the core, so the query finds
  five or six of six. But the object splits between `I4_Proposition_Set`
  (right) and `E89_Propositional_Object` (a range violation), and from
  memory four of the six (both Sonnets, Opus, Fable) used CRMinf 0.7
  identifiers (`I6_Belief_Value`, `J6_adopted`; 31 statements), which 1.0
  dropped. In condition 3 five of six invented a
  `Claim` model of class `I2_Belief`, but its core field was `J4_that` for
  four, `J2_concluded_that` for one and `J5_holds_to_be` on the person for
  one. And everything after `J4_that` (who said it, about whom, what it
  says) is where they differ: 1 to 8 statements per claim.
- **Where they agreed completely in every condition**: a nickname is
  `P1_is_identified_by` (F02), membership is `P107` (F03, F13), with the
  schema or without. These are the facts for which CIDOC has exactly one
  obvious property.

**Validity.** The closed list fixed existence and nothing else. Domain and
range violations went from 71 of 810 statements to 87 of 752, most of them
from the two Haiku participants (34 of 72 and 33 of 76 statements; Opus 1 of
167, Fable 0 of 168). The commonest: an `E27_Site` where `P7_took_place_at`
wants a place, `E89_Propositional_Object` after `J4_that`, a time-span after
`P8_took_place_on_or_within`, an actor carrying out a belief. In condition 3
the newly declared fields violate a domain or range in 59 of 169 cases, 40 of
them on the no-field facts: new fields are where the typing is least
reliable, which is the opposite of what the theory needs.

## Condition 3 in detail

- On the 15 facts with a field: the core statement was an existing field
  91% of the time; pairs chose the same existing field as core 73% of the
  time; 98% of participant-facts used at least one of the reference fields
  and 81% used all of them. No participant named a field that does not
  exist.
- On the 11 facts with no field: the core was nonetheless an existing field
  27% of the time (the fact pushed into `Event.participants`,
  `Event.description`, `Event.place`, `NPC.name`). Where new fields were
  declared they were alike in intent and unlike in form: `NPC.alias` (3),
  `NPC.epithet` (1), `NPC.name` reused (2) for the nickname; `Place.toll`
  (4), `Group.toll`, `Route.toll`; `Relic.condition` (3), `Relic.times_lit`,
  `Relic.uses_spent`, `Relic.description` for the torch;
  `Place.night_door_knock`, `Group.night_door_knock`, `Place.knock_signal`,
  `Place.knock`, `Group.knock_signal`, `Group.recognition_signal` for the
  knock. Their typings agree for 33% of pairs exactly and 44% lifted two.
- The agreement the schema produces is agreement on **the field**, not on
  the ontology. The Cairn models type 56 of 204 fields `P3_has_note` and 29
  `P43_has_dimension`; gold, fatigue, HP and STR are all `E21_Person
  P43_has_dimension E54_Dimension`. Two agents who both use `PC.gold` agree;
  that their triples are also equal says little, and a class-and-property
  query cannot tell gold from fatigue.

## Alignment: my rule, and where it changes the answer

I wrote the fact sentences, the cast list and the alignment rules. The
primary rule compares the one statement each participant marked as core;
that mark is the participant's, the decision to rely on it is mine. The
alternatives are any-overlap (generous) and Jaccard (strict). Overall, on
triples: core 47 / 41 / 55%, any-overlap 71 / 64 / 74%, Jaccard 26 / 27 /
47%. The ordering of conditions is the same under all three; the level is
not. The three facts where the rule moves the result most:

| condition, fact | core rule | any-overlap | Jaccard | why |
|---|---|---|---|---|
| 3, F18 Old Tam drowned | 20% | 100% | 39% | All six made an Event and set `Event.date` and `Event.place` (four also `Event.participants`). They marked different ones as core (date 3, participants 1, description 1, a new death property 1). Under the core rule this is disagreement; in a store it is not. |
| 1, F20 the inscription | 20% | 100% | 33% | All six have `E22 P128_carries E34_Inscription`. Four made the inscription's content the core, but one of them wrote the text itself where the literal kind belongs, so it matches nobody; the other two chose the carrying triple and a belief. Partly a formatting defect, partly a different choice of core. |
| 1, F17 Nettle hired | 20% | 93% | 14% | 3 to 14 statements per participant. Nearly every pair shares some triple (a name, a payment), which is all any-overlap asks; the hire itself is typed four ways. Here the generous rule flatters. |

So the core rule understates agreement where a fact is an event with several
equally central parts (F18, F16, F28 in condition 3), and any-overlap
overstates it wherever participants write many supporting triples. The truth
for retrieval lies nearer the practical test, which uses the core typing to
form the query and any statement to match it.

Sentence wording matters too and was not varied: "carries" (F24) and "holds"
(F26) both went to `P50_has_current_keeper` from memory, but one sentence per
fact is one draw.

## Departures from the protocol, and defects counted

- No participant was re-run. No answer needed repair.
- Three participants (c1-sonnet-a 25 statements, c1-sonnet-b 21, c3-haiku-b
  5) wrote the value where the literal kind was asked for (`"literal":
  "0431-10-02"`). As the protocol says, nothing was repaired: such an object
  equals nothing, which lowers condition 1's triple figures (not its
  property or class-and-property figures, nor the practical test). I did not
  measure by how much.
- Added after seeing the results (`posthoc.py`): the count of distinct
  queries, and the count of the defect above.
- `analyze.py` is as committed before the run.

## Not verified

- Whether a matching triple holds the fact's content. "Retrieved" means the
  participant stored a triple of that class and property for that fact. No
  graph was built and no query was run against a store.
- That participants obeyed "use no other tool". Isolation was by
  instruction. Each reported three tool calls (read, write, hand back), one
  reported four; I did not read their transcripts. They also inherit this
  machine's user-level agent instructions (tone only).
- Which model actually answered: `model` is what the launcher was asked for.
- Variance within a model: one run each, two participants at most per
  model, one sentence per fact, one prompt wording per condition. All
  participants are Claude models; a different vendor's model may agree less.
- The `rdfs:domain` / `rdfs:range` of the official RDFS were taken as given;
  the "literal where an entity is expected" count is 1 to 2 per condition
  and was not examined.
- Whether a richer condition 2 (labels plus scope notes, or domain and
  range) would do better. It was given identifiers and labels only, as
  specified.
