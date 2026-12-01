# MCP scripted game scene: results

Written by `crates/ros-madair-mcp/tests/scene.rs`
(`a_scripted_game_scene_takes_at_most_two_calls_a_turn`) with `RM_SCENE_REPORT` set; see the README
beside this file. The head is the 21-record fixture world of `tests/support/scene_world.rs`, opened
as a player's server: the full head under the player tier, with an (unsigned) memory directory.
Calls are in process (no stdio). Counts and bytes are deterministic; latencies are of one run on
one machine.

| | |
|---|---|
| turns | 20 (12 of lookups, 8 that remember, correct, read back and restart) |
| tool calls | 24 |
| calls per turn | 1.20 (max 2) |
| bytes returned, total | 28232 |
| bytes per turn | 1412 |
| bytes per turn without the `source` and `semantic` blocks | 999 |
| latency per READ call, first pass (cold session; n = 20) | p50 48.6 ms, p95 96.6 ms, max 176.7 ms |
| latency per READ call, passes 2 to 6 (n = 100) | p50 50.7 ms, p95 107.6 ms, max 170.2 ms |
| latency per `remember` call that wrote (all passes, the clean-up call included; n = 24) | p50 169.7 ms, p95 358.8 ms, max 359.5 ms |
| of which: validate / re-emit the overlay / reopen the stack | p50 15.1 / 69.5 / 72.7 ms; p95 206.9 / 73.0 / 79.9 ms |
| restart (open the stack, replay the journal, attach; n = 6) | p50 208.0 ms, max 213.3 ms |

## Per turn

| turn | calls | tools | bytes | first pass ms | later passes ms (median) |
|---|---|---|---|---|---|
| 1 | 2 | find, scene | 2654 | 70.0 | 59.2 |
| 2 | 1 | find | 1086 | 93.3 | 92.7 |
| 3 | 1 | scene | 1799 | 55.7 | 54.8 |
| 4 | 2 | find, scene | 2526 | 77.0 | 82.6 |
| 5 | 1 | scene | 1438 | 29.2 | 29.7 |
| 6 | 1 | scene | 1607 | 30.3 | 30.2 |
| 7 | 1 | scene | 627 | 44.4 | 46.8 |
| 8 | 1 | find | 746 | 48.6 | 49.5 |
| 9 | 2 | find, scene | 1205 | 65.8 | 71.0 |
| 10 | 1 | scene | 1737 | 96.6 | 106.7 |
| 11 | 1 | find | 568 | 49.5 | 51.1 |
| 12 | 1 | find | 646 | 42.6 | 41.9 |
| 13 | 1 | remember | 1799 | 359.5 | 351.6 |
| 14 | 1 | remember | 921 | 216.9 | 210.9 |
| 15 | 1 | remember | 1026 | 169.7 | 156.8 |
| 16 | 1 | scene | 1988 | 176.7 | 165.7 |
| 17 | 2 | find, find | 1545 | 158.6 | 150.4 |
| 18 | 1 | scene | 2149 | 50.0 | 51.5 |
| 19 | 1 | scene | 1938 | 80.9 | 80.4 |
| 20 | 1 | remember | 227 | 0.0 | 0.0 |

Turn 19 is read after a restart; the restart itself is in the table above, not in the turn.

## What one `remember` costs as the layer grows

Every call re-emits the WHOLE overlay from the journal and reopens the stack. One more fact (an
epithet on a person) when the layer already holds n facts; the median of three.

| facts in the layer | whole call ms | re-emit ms | reopen ms |
|---|---|---|---|
| 0 | 128 | 41 | 74 |
| 10 | 133 | 46 | 72 |
| 100 | 137 | 49 | 73 |
| 500 | 163 | 70 | 76 |
| 1000 | 191 | 89 | 83 |
| 2000 | 232 | 126 | 84 |

## Against the four older tools

The same question answered with `query` and `get` only (scripted for three of the turns;
`overview` and any `browse` to learn the field names are NOT counted, and the ids a turn starts
from are taken as known). Times are of a warm session on both sides (the second run of the old
script; the median later pass of the new one).

| turn | calls before | bytes before | ms before | calls now | bytes now | ms now |
|---|---|---|---|---|---|---|
| 1 | 7 | 4357 | 75.6 | 2 | 2654 | 59.2 |
| 3 | 7 | 4503 | 81.0 | 1 | 1799 | 54.8 |
| 5 | 2 | 1314 | 27.6 | 1 | 1438 | 29.7 |

## What a player would be misled by

Found while replaying; each is asserted or detected by the test.

- **Turn 1.** Brannoc Reed's `handler` link points at a record the player's tier does not hold: the pack shows the id with `"unreadable": true`, counts it in `unreadable_links` and sets `complete: false`. The player learns that he HAS a handler, which the tier leaves in the kept field by design (the head itself keeps that id); whether that is acceptable for a game is the publisher's call, not something the server can hide.
- **Turn 2.** "the innkeeper" is two people. With `near` (the inn the party is in) the one linked to it is listed first and marked; WITHOUT it the order is the head's, and the first listed is not "the one here". Either way the status is `candidates`: a caller that takes the first without reading `near` is guessing.
- **Turn 3.** "A Quiet Bargain" (dated "some night after rain") is under `undated`, outside the timeline: a player reading only `timeline` misses an event at the inn. The pack now says so up front (`complete: false`, `undated_count: 1`); before, `complete` was true.
- **Turn 5.** "before 0811" leaves The Long Watch (0810/.., no end) out of the timeline: it began before 811 but is not WHOLLY before it, exactly as `query` reads it. The pack names it under `window.straddling`; `query` alone answers one event and says nothing of the other.
- **Turn 9.** without `model`, "ford crossing" ranks the place Marrow Ford and the event Skirmish at Marrow Ford above the rule that answers the question (the rule matches in its text only). The player has to say it wants a rule.
- **Turn 10.** at 1500 characters for two records and two hops the pack keeps both records and their link fields but drops ALL of Ysolde's own fields (`fields_omitted`: 3) and most link targets. Every cut is counted, but a pack this tight tells a player almost nothing about her.
- **Turn 16.** in the pack of Marrow Ford the remembered event is marked on its link (`"remembered": "link"`) and on its timeline entry (`true`); the base's skirmish carries no mark. The marks are per link and per entry: a caller that reads names out of `linked_from` without the key beside them cannot tell rumour from canon.
- **Turn 17.** `find` resolves "Dun the Deep" to Dunmor Hale as `unique` on an alias the PLAYER remembered. It is marked `"remembered": "facts"`, which says the record carries remembered facts, not that this match rests on one: `find` does not know which value matched.
- **Turn 20.** a player cannot unsay a base fact: `forget` of a base tile is refused, in words. The only way to hold "he no longer lives there" is a further remembered fact beside the base's, and for a list-valued field both then read as true.
