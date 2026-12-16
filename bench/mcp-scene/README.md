# MCP scripted game scene

A deterministic replay (no model in the loop) of twenty turns a player agent would make against
the MCP server used as a memory. Twelve are lookups: who is X, what do I know about place Y, what
happened before date D, does rule R apply. Eight write: the player remembers a new event and a
link, mishears a nickname and corrects it, reads all of it back mixed with canon, the server is
restarted on the same memory directory, and the player tries to retract a base fact. It is a
test, and the test writes the numbers:

```bash
RM_SCENE_REPORT=$PWD/bench/mcp-scene/results/scene.md \
  cargo test --release -j2 -p ros-madair-mcp --test it scene::a_scripted_game_scene
```

- The script and every assertion: `crates/ros-madair-mcp/tests/scene.rs`
  (`play`, `a_scripted_game_scene_takes_at_most_two_calls_a_turn`).
- The world: `crates/ros-madair-mcp/tests/support/scene_world.rs`. 21 records in six models
  with a CIDOC-like shape (Person, Place, Event, Group, Rule, and an Informant model that the
  player tier excludes), four small vocabularies, a text index over every string field.
- The server under test is opened as a player's would be in the worst case for a leak: the
  full head with the player tier stacked on top, plus an unsigned memory directory. Every answer of the replay is scanned for
  the excluded model's names and the excluded field's text.
- Calls are in process (`tools::call`), so the latencies leave out stdio and JSON-RPC framing.

What is asserted (and so does not depend on the run): the answers, the calls per turn, the
bytes per call without `source` (identical on every pass), and the call counts of the three
turns replayed with the four older tools. What is measured: latency of reads (first pass and
five more), of each `remember` with the server's own split into validate / re-emit / reopen, of
a restart, and of one more `remember` as the layer grows from 0 to 2,000 facts.

**Read the latencies with care.** The head is tiny, so they are the fixed cost of the
statements a call makes through the layered views, not a figure for a real head. A ranked text
search is the unit: `find` makes two to four. `results/scene.md` is one run of the scripted test
alone (`-- --test-threads=1`) on a shared machine (load average about 3 during this run; an
earlier run under load 9 gave read medians a third higher, and one that coincided with another
job's benchmark five times higher). Total bytes include the layer paths in each answer's
`source` block, which vary by a few bytes with the temporary directory's name.

Nothing here measures `find`, `scene` or `remember` on a head of realistic size. The growth
table grows the MEMORY layer, not the base.
