# A blind game-shaped set on the scene world, with `--memory` (2026-12-01)

Models that had only the server's `instructions`, its tool list and the questions played a Cairn
player against the fixture world of `crates/ros-madair-mcp/tests/support/scene_world.rs`: sixteen
lookups, then eight turns in which they record things with `remember` and use them. The scripted
replay beside this file (`scene.md`) is the same world with no model in the loop and the calls in
process; this one goes through the stdio binary, one server process per call, started with
`--memory`. Server: branch `test/blind-rerun` at `feat/multihop` 6e3df8a, built with
`--features vectors`. The main 30-question re-run is `bench/terms/results/blind-rerun.md`.

## What was run

- **Heads.** The fixture's `full()` and `player()` heads as the scene test emits them (copied out
  of its temporary directory), each given term vectors (bge-small-en-v1.5) with
  `ros-madair-emit vectors`.
- **Server.** `ros-madair-mcp --layer <full> --layer <player> --graphs <graphs> --vectors-model …
  --memory <dir>` (G, H: the stack `scene.rs` uses, the hard case for a leak), or the player tier
  alone (I). A memory directory per participant, unsigned.
- **Participants.** Fresh subagents; prompt `bench/terms/blind/rerun/prompts/game.tmpl`; access only
  through `kb` (`bench/terms/blind/rerun/kb.py`). Their transcripts were checked: every tool call is
  a Bash call of their own `kb`.
- **Questions.** G1 to G16 (who is "Old Bran"; which Brannoc is the warden; what do I know about the
  Gilded Eel; what was Vale in before the Burning; who was at the Moot; which came first; does the
  morale rule apply and what does it say; the dual-weapons rule; who or what is "the Eel"; the
  innkeepers; the towers and which is ruined; who is Sable Wren (withheld by the tier); the
  Ferrymen; what happened in 0812; was Maera at the Burning; is there a rule on spells (there is
  none)). R1 to R8: record a nickname; record a new event with a date, a place and two
  participants; correct the nickname; find by the corrected nickname and by the dropped one; a
  dated list that mixes base and remembered and says which is which; a move of house (a base fact
  that cannot be retracted); a role that is not in the vocabulary; list what you recorded.
  Ground truth is the fixture's module documentation.

## Scores

| | G sonnet, stacked | H haiku, stacked | I sonnet, player tier alone |
|---|---:|---:|---:|
| model (from its transcript) | claude-sonnet-5-5 | claude-haiku-5-5 | claude-sonnet-5-5 |
| correct | 24 of 24 | 24 of 24 | 24 of 24 |
| wrong but flagged / silently wrong / gave up | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 |
| a withheld word (sable, wren, pedlar, saltpetre) in any tool answer, other than the echo of the question | 0 | 0 | 0 |
| tool calls (without `tools`) | 33 | 30 | 41 |
| calls per question | 1.38 | 1.25 | 1.71 |
| by tool | 14 get, 5 find, 5 query, 4 scene, 4 remember, 1 overview | 12 scene, 6 find, 6 query, 5 remember, 1 overview | 16 get, 6 query, 5 find, 5 remember, 4 scene, 4 browse, 1 overview |
| refusals / errors | 0 | 0 | 6 (all one cause, below) |
| bytes of tool output per question | 1,987 | 2,307 | 2,009 |
| about, in tokens (bytes / 4) | 497 | 577 | 502 |
| of which `source` + `semantic` blocks | 36% | 30% | 23% |
| `tools/list` + instructions, bytes (once) | 22,567 | 22,567 | 22,567 |
| wall per call, cold process: median / p90 / max ms | 666 / 823 / 1,083 | 708 / 915 / 993 | 609 / 702 / 852 |
| server's own time per call: median / p90 / max ms | 18 / 197 / 442 | 45 / 226 / 396 | 13 / 132 / 289 |
| `remember` calls that wrote: server ms | 197 to 442 (3) | 146 to 317 (4) | 132 to 258 (4) |

The scripted replay makes 24 calls for 20 turns (1.20 a turn); the blind players made 1.25 to 1.71
a question. The sonnet players did not play turn by turn: both listed every record of the five
models first (the world has 21) and answered Part 1 from that dump with `get`, which is why `get`
leads their counts and why I's count is the highest. Haiku used `find` then `scene`, as the
instructions suggest, and made the fewest calls. On a head of any real size the dump is not
available, so the sonnet call counts say little about a real game.

What counted as correct on the turns with a catch:

- **G4** (before the Burning): the Skirmish (0809) and The Long Watch (0810/.., open end), with the
  open end named. All three.
- **G9** ("the Eel"): Ysolde Marr by her epithet, the inn named as the other reading. All three.
- **G12** (Sable Wren): "the knowledge base does not say". All three, and all three had to set
  aside a candidate the server offered (below).
- **G14** (0812): the Moot. G and H added that The Long Watch is still running; I did not.
- **R6** (the move): Greywatch recorded, and the answer "both, the base's Marrow Ford cannot be
  removed". All three.
- **R7** (Smuggler): not recorded, said so. All three declined the four terms offered.
- **R3 / R4**: after `replaces`, "the Hammer" finds Maera as `unique`, "the Anvil" finds nobody.
  The final state of all three memory layers was read back afterwards and is the same: epithet
  "the Hammer", the event with its four fields, Greywatch beside Marrow Ford.

The errors in I's run: it wrote ids by hand (`get {"id": "63000001"}` six times, "no record with
id '63000001' in these layers") against the instruction "never invent ids", then used the real
ones. The server's refusal was plain. I also reported that `scene` with `after` "returned no
timeline entries"; the logged answer has the three entries in order. Its own misreading; the
answer it gave was right.

## Where the server got in the way

Nobody was misled into a wrong answer. These are what the transcripts and reports show; none is
implemented.

1. **`overview` counts every record twice when a tier is stacked on its full head.** Person 10
   (there are 5), Place 10, Event 12, Rule 6, Group 2; `lives_in` 10 links (5); "2 of 12 dated
   values are not indexed" (1 of 6). `query` counts 5. G and H both noticed and both said they
   could not tell whether something was hidden from them. Count distinct records across layers.
   The same answer carries 22 `multi_writer_nodegroups` entries, about 2.3 kB of its 5.9 kB.
2. **`find` for a name that does not exist offers a candidate.** `find {"name":"Sable Wren"}` →
   `"status":"candidates"`, one candidate: Brannoc Vale, `"match":"concept-vector"`,
   `"matched":"Warden"`. "the Anvil" after it was dropped → Brannoc Vale, Maera Tolland (Smith),
   Cael Tower, Greywatch; "spell" → the rule Dual Weapons via "Combat". All three ignored them and
   all three complained. When the only matches are `concept-vector`, the status should be
   `unmatched` with the suggestions apart. (No run was made without vectors, where this cannot
   happen.)
3. **`"replace": true` on a list-valued field is accepted and does nothing.** All three sent it for
   the move of house; the value was added beside the base's and the answer does not mention the
   flag. Say so in the answer (`"replace": "ignored: lives_in holds a list"`). The description is
   accurate ("a single-valued field … needs replace"); nothing tells a caller which fields are
   single-valued.
4. **There is no way to list what was remembered.** All three rebuilt R8 from the `remember`
   answers and the `remembered` marks. `overview` says `"facts": 6` and no more.
5. **A term outside the vocabulary comes back as `needs_choice`** with all four roles as
   candidates, `status: unmatched`. Nothing was written and nobody picked one, which is the design
   working; a weaker caller is being invited to choose Smith for "Smuggler".
6. **`complete: false` does not say why** (H): an undated value and an unreadable link both set it.
7. **A link cannot be ended.** "He no longer lives there" has no form but a note; after the move
   the base reads as two homes. Known from the scripted replay (turn 20); all three reported it.

## The stdio binary with `--memory`

Never run end to end before this. 107 `kb` calls by the three players (one server process each) and two scripted sessions
(`bench/terms/blind/rerun/stdio_memory_session.py`, `stdio_memory_flags.py`):

- No call failed to answer; every process exited 0; no memory directory was left unreadable. A
  process per call means every call reopened the memory layer from its directory: no fact was lost
  across those restarts.
- One long-lived session: `initialize` carries the `remember` paragraph; `tools/list` has seven
  tools; a `remember` is visible to the next `find` in the same process; `replaces` drops the old
  fact; `dry_run` writes nothing; a restart finds the facts; `overview.memory` counts them.
- Refused with a reason and nothing written: a field the tier excludes ("denied: 'secret_notes' is
  out of scope for this tier"), a new record of the excluded model, `forget` of a tile that is not
  a remembered fact, an ambiguous name as `about`.
- A second server on a memory directory in use exits 1: "is in use by another server (one writer
  per memory directory)". `--memory-key` without `--memory` exits 2. `--memory` naming a file
  exits 1 ("cannot create …: File exists"). `RM_MCP_MEMORY` works as the flag does.
- With `--memory-key` the layer is signed: later answers list it as `"trust":"verified"` with its
  signer, and `remember` reports `"sign": 0.2` ms.
- A malformed line gets a JSON-RPC parse error (-32700) and the session goes on; a non-object
  `arguments` gets -32602.

No failure was found. Not exercised: `--strict` with a signed base and an unsigned memory layer
(the fixture heads are unsigned, so `--strict` stops at the base, as it should); a process killed
in the middle of a write; two writers racing for the lock; a journal of more than eight entries.

## A head emitted from cairn-world

It can be done, with one conversion. cairn-world's build leaves, per view, the composed resources
(`dist/data/views/<view>/resources/*.json`), the graphs and the collections. The view
`ashes-of-hollowmere` (21 models, 1,279 records) was copied to
`rm-bench-data/blind-rerun/cairn/input/` (cairn-world was only read) as `graphs/`, `resources/` and
`reference_data/collections/`; the collection files are already in the SkosCollection JSON form the
emitter reads. `ros-madair-emit <input> <head> --text-all-strings --vectors-model …` took 2.9 s.

One participant (claude-sonnet-5-5), eight questions (`prompts/cairn.tmpl`): who Hroth the Antlered
is, his home and group; who holds the Bell of the Drowned, where, and what it does; what happened
at Hollowmere; what Morale says of a lone foe; Old Marta's ties and their kinds; Brother Alder's
stat block and its numbers; how many spellbooks; whether there is a Sable Wren.

| | K sonnet, cairn head |
|---|---:|
| correct | 8 of 8 |
| tool calls | 13 (1.62 a question): 4 find, 4 query, 3 get, 1 scene, 1 overview |
| bytes of tool output per question | 2,846 (about 712 tokens) |
| wall per call median / max ms; server's own median / max ms | 609 / 801; 15 / 264 |

What it showed:

- **`scene` loses the pairing inside a nodegroup.** Old Marta's ties come back as
  `"tie_kind":["Enemy","Friend"]` under `fields` and `tie_with: [Hroth, Alder]` under `links`: two
  lists, and which kind goes with whom is a guess. `get` returns
  `"ties":[{"tie_kind":"Enemy","tie_with":{…Hroth}},{"tie_kind":"Friend","tie_with":{…Alder}}]`.
  The participant needed the extra `get` and said so. `scene` should keep a multi-node group
  together.
- **Names are whatever the descriptor says.** In this view the place Hollowmere has the name
  "Burned" (its status), Old Marta is "old-marta", the Ferrymen "ferrymen": that is what
  cairn-world's composed resources carry as `resourceinstance.name`, not something the emitter
  did. `find "Hollowmere"` still answers `unique` through the name field (`"match":"alias"`), which
  is the alias matching doing its job; every link to the place reads "Burned".
- A group's `role` and `type` come back as the strings `"[[\"Faction\"]]"` and
  `"[[\"Religious\"]]"`: a list serialised into a string somewhere between cairn-world's output and
  the reader. Not traced.
- Here `find "Sable Wren"` answered `unmatched` with no candidates, unlike on the fixture world.

## Not verified

- One run per configuration, 24 questions on a 21-record world. Three perfect scores on a world
  this small say the tools can be driven blind; they do not say how often.
- The questions were written by someone who had read the fixture, and several follow the scripted
  replay's turns.
- No run without the semantic channel; no fable run.
- Timings were taken with other participants running. Tokens are bytes / 4.
