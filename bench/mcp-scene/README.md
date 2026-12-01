# MCP scripted game scene

A deterministic replay (no model in the loop) of twelve turns of lookups a player agent would
make against the MCP server used as a memory: who is X, what do I know about place Y, what
happened before date D, does rule R apply. It is a test, and the test writes the numbers:

```bash
RM_SCENE_REPORT=$PWD/bench/mcp-scene/results/scene.md \
  cargo test --release -j2 -p ros-madair-mcp --test scene a_scripted_game_scene
```

- The script and every assertion: `crates/ros-madair-mcp/tests/scene.rs`
  (`play`, `a_scripted_game_scene_takes_at_most_two_calls_a_turn`).
- The world: `crates/ros-madair-mcp/tests/support/scene_world.rs`. 21 records in six models
  with a CIDOC-like shape (Person, Place, Event, Group, Rule, and an Informant model that the
  player tier excludes), four small vocabularies, a text index over every string field.
- The server under test is opened as a player's would be in the worst case for a leak: the
  full head with the player tier stacked on top. Every answer of the replay is scanned for
  the excluded model's names and the excluded field's text.
- Calls are in process (`tools::call`), so the latencies leave out stdio and JSON-RPC framing.

What is asserted (and so does not depend on the run): the answers, the calls per turn, the
bytes per call (identical on every pass), and the call counts of the three turns replayed with
the four older tools. What is measured: latency, first pass and five more.

**Read the latencies with care.** The head is tiny, so they are the fixed cost of the
statements a call makes through the two-layer views (a ranked text search is about 10 to 15 ms
here, a tile read about 10, and `find` makes two to four searches), not a figure for a real
head. `results/scene.md` is one run of the scripted test alone (`-- --test-threads=1`) on a
shared machine that was running other builds (load average about 9); a run that coincided with
another job's benchmark gave later-pass medians five times higher. Total bytes include the
layer paths in each answer's `source` block, which vary by a few bytes with the temporary
directory's name; bytes without `source` do not vary.

Nothing here measures `find` or `scene` on a head of realistic size.
