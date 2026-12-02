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
| bytes returned, total | 28119 |
| bytes per turn | 1406 |
| bytes per turn without the `source` and `semantic` blocks | 993 |
| latency per READ call, first pass (cold session; n = 20) | p50 56.3 ms, p95 153.5 ms, max 168.5 ms |
| latency per READ call, passes 2 to 6 (n = 100) | p50 51.0 ms, p95 130.6 ms, max 173.0 ms |
| latency per `remember` call that wrote (all passes, the clean-up call included; n = 24) | p50 179.0 ms, p95 377.4 ms, max 404.4 ms |
| of which: validate / re-emit the overlay / reopen the stack | p50 14.4 / 71.3 / 86.9 ms; p95 208.1 / 78.2 / 93.7 ms |
| restart (open the stack, replay the journal, attach; n = 6) | p50 238.9 ms, max 245.4 ms |

## Per turn

| turn | calls | tools | bytes | first pass ms | later passes ms (median) |
|---|---|---|---|---|---|
| 1 | 2 | find, scene | 2542 | 142.6 | 64.8 |
| 2 | 1 | find | 1086 | 153.5 | 97.3 |
| 3 | 1 | scene | 1799 | 69.7 | 56.6 |
| 4 | 2 | find, scene | 2526 | 94.6 | 82.8 |
| 5 | 1 | scene | 1438 | 38.7 | 32.4 |
| 6 | 1 | scene | 1607 | 38.6 | 32.7 |
| 7 | 1 | scene | 627 | 54.8 | 48.2 |
| 8 | 1 | find | 746 | 55.4 | 50.3 |
| 9 | 2 | find, scene | 1205 | 79.7 | 74.1 |
| 10 | 1 | scene | 1737 | 118.3 | 107.3 |
| 11 | 1 | find | 568 | 57.5 | 51.0 |
| 12 | 1 | find | 646 | 51.5 | 42.8 |
| 13 | 1 | remember | 1798 | 404.4 | 370.8 |
| 14 | 1 | remember | 921 | 247.1 | 229.5 |
| 15 | 1 | remember | 1026 | 179.0 | 173.9 |
| 16 | 1 | scene | 1988 | 168.5 | 166.4 |
| 17 | 2 | find, find | 1545 | 142.6 | 147.3 |
| 18 | 1 | scene | 2149 | 50.9 | 52.5 |
| 19 | 1 | scene | 1938 | 129.8 | 128.2 |
| 20 | 1 | remember | 227 | 0.0 | 0.0 |

Turn 19 is read after a restart; the restart itself is in the table above, not in the turn.

## What one `remember` costs as the layer grows

Every call re-emits the WHOLE overlay from the journal and reopens the stack. One more fact (an
epithet on a person) when the layer already holds n facts; the median of three.

| facts in the layer | whole call ms | re-emit ms | reopen ms |
|---|---|---|---|
| 0 | 147 | 47 | 84 |
| 10 | 145 | 44 | 86 |
| 100 | 149 | 49 | 86 |
| 500 | 159 | 64 | 79 |
| 1000 | 181 | 78 | 87 |
| 2000 | 208 | 106 | 85 |

## Against the four older tools

The same question answered with `query` and `get` only (scripted for three of the turns;
`overview` and any `browse` to learn the field names are NOT counted, and the ids a turn starts
from are taken as known). Times are of a warm session on both sides (the second run of the old
script; the median later pass of the new one).

| turn | calls before | bytes before | ms before | calls now | bytes now | ms now |
|---|---|---|---|---|---|---|
| 1 | 7 | 4279 | 75.1 | 2 | 2542 | 64.8 |
| 3 | 7 | 4500 | 83.9 | 1 | 1799 | 56.6 |
| 5 | 2 | 1314 | 28.8 | 1 | 1438 | 32.4 |

## What a player would be misled by

Found while replaying; each is asserted or detected by the test.

- **Turn 1.** Brannoc Reed's `handler` link points at a record of a model the player's tier excludes. The tier cuts such links (the player head's files hold neither the link nor the record's id, and the full head under it is not read for them), so the pack does not show the field and the player does not learn that he HAS a handler. Before the link cut the pack showed the bare id with `"unreadable": true`.
- **Turn 2.** "the innkeeper" is two people. With `near` (the inn the party is in) the one linked to it is listed first and marked; WITHOUT it the order is the head's, and the first listed is not "the one here". Either way the status is `candidates`: a caller that takes the first without reading `near` is guessing.
- **Turn 3.** "A Quiet Bargain" (dated "some night after rain") is under `undated`, outside the timeline: a player reading only `timeline` misses an event at the inn. The pack now says so up front (`complete: false`, `undated_count: 1`); before, `complete` was true.
- **Turn 5.** "before 0811" leaves The Long Watch (0810/.., no end) out of the timeline: it began before 811 but is not WHOLLY before it, exactly as `query` reads it. The pack names it under `window.straddling`; `query` alone answers one event and says nothing of the other.
- **Turn 9.** without `model`, "ford crossing" ranks the place Marrow Ford and the event Skirmish at Marrow Ford above the rule that answers the question (the rule matches in its text only). The player has to say it wants a rule.
- **Turn 10.** at 1500 characters for two records and two hops the pack keeps both records and their link fields but drops ALL of Ysolde's own fields (`fields_omitted`: 3) and most link targets. Every cut is counted, but a pack this tight tells a player almost nothing about her.
- **Turn 16.** in the pack of Marrow Ford the remembered event is marked on its link (`"remembered": "link"`) and on its timeline entry (`true`); the base's skirmish carries no mark. The marks are per link and per entry: a caller that reads names out of `linked_from` without the key beside them cannot tell rumour from canon.
- **Turn 17.** `find` resolves "Dun the Deep" to Dunmor Hale as `unique` on an alias the PLAYER remembered. It is marked `"remembered": "facts"`, which says the record carries remembered facts, not that this match rests on one: `find` does not know which value matched.
- **Turn 20.** a player cannot unsay a base fact: `forget` of a base tile is refused, in words. The only way to hold "he no longer lives there" is a further remembered fact beside the base's, and for a list-valued field both then read as true.
