# MCP scripted game scene: results

Written by `crates/ros-madair-mcp/tests/scene.rs`
(`a_scripted_game_scene_takes_at_most_two_calls_a_turn`) with `RM_SCENE_REPORT` set; see the README
beside this file. The head is the 21-record fixture world of `tests/support/scene_world.rs`, opened
as a stack: the full head under the player tier. Calls are in process (no stdio). Counts and bytes
are deterministic; latencies are of one run on one machine.

| | |
|---|---|
| turns | 12 |
| tool calls | 15 |
| calls per turn | 1.25 (max 2) |
| bytes returned, total | 16364 |
| bytes per turn | 1364 |
| bytes per turn without the `source` and `semantic` blocks | 957 |
| latency per call, first pass (cold session; n = 15) | p50 71.0 ms, p95 154.2 ms, max 154.2 ms |
| latency per call, passes 2 to 6 (n = 75) | p50 65.7 ms, p95 149.0 ms, max 261.3 ms |

## Per turn

| turn | calls | tools | bytes | first pass ms | later passes ms (median) |
|---|---|---|---|---|---|
| 1 | 2 | find, scene | 2636 | 112.4 | 106.1 |
| 2 | 1 | find | 867 | 108.2 | 54.9 |
| 3 | 1 | scene | 1780 | 78.0 | 98.3 |
| 4 | 2 | find, scene | 2526 | 121.5 | 123.9 |
| 5 | 1 | scene | 1438 | 51.4 | 47.7 |
| 6 | 1 | scene | 1588 | 50.2 | 53.1 |
| 7 | 1 | scene | 627 | 73.7 | 69.8 |
| 8 | 1 | find | 746 | 77.9 | 70.0 |
| 9 | 2 | find, scene | 1205 | 126.3 | 100.8 |
| 10 | 1 | scene | 1737 | 154.2 | 156.0 |
| 11 | 1 | find | 568 | 83.8 | 80.8 |
| 12 | 1 | find | 646 | 61.7 | 67.6 |

## Against the four older tools

The same question answered with `query` and `get` only (scripted for three of the twelve turns;
`overview` and any `browse` to learn the field names are NOT counted, and the ids a turn starts
from are taken as known). Times are of a warm session on both sides (the second run of the old
script; the median later pass of the new one).

| turn | calls before | bytes before | ms before | calls now | bytes now | ms now |
|---|---|---|---|---|---|---|
| 1 | 7 | 4357 | 124.0 | 2 | 2636 | 106.1 |
| 3 | 7 | 4503 | 121.8 | 1 | 1780 | 98.3 |
| 5 | 2 | 1314 | 41.9 | 1 | 1438 | 47.7 |

## What a player would be misled by

Found while replaying; each is asserted or detected by the test.

- **Turn 1.** Brannoc Reed's `handler` link points at a record the player's tier does not hold: the pack shows the id with `"unreadable": true`, counts it in `unreadable_links` and sets `complete: false`. The player learns that he HAS a handler, which the tier leaves in the kept field by design (the head itself keeps that id); whether that is acceptable for a game is the publisher's call, not something the server can hide.
- **Turn 2.** "the innkeeper" lists every innkeeper in the world (two), not the one where the party is: `find` has no notion of the current place. The status is `candidates`, so nothing is chosen, but the first listed is not "the one here".
- **Turn 3.** "A Quiet Bargain" (dated "some night after rain") is under `undated`, outside the timeline: a player reading only `timeline` misses an event at the inn. `complete` is true, since nothing was cut.
- **Turn 5.** "before 0811" leaves The Long Watch (0810/.., no end) out of the timeline: it began before 811 but is not WHOLLY before it, exactly as `query` reads it. The pack names it under `window.straddling`; `query` alone answers one event and says nothing of the other.
- **Turn 9.** without `model`, "ford crossing" ranks the place Marrow Ford and the event Skirmish at Marrow Ford above the rule that answers the question (the rule matches in its text only). The player has to say it wants a rule.
- **Turn 10.** at 1500 characters for two records and two hops the pack keeps both records and their link fields but drops ALL of Ysolde's own fields (`fields_omitted`: 3) and most link targets. Every cut is counted, but a pack this tight tells a player almost nothing about her.
