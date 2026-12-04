# The tier, cut by values: a record that layers file under two models

*2026-12-03. Built on `fix/tier-cut-by-values` from `feat/branch-graft` `ad593c6`, alizarin-core
`=2.0.0-alpha.153`, format 8. **No on-disk change, no manifest key, `FORMAT_VERSION` stays 8.**
What was RUN is `crates/ros-madair-mcp/tests/reclassify_kept_id.rs`, tests `t1` to `t8` (the
printed observations are the `TIER|` lines of `$RM_BENCH_DATA/tier-cut/tier-cut.log`);
everything else is read in the code or is reasoning, and says so. Against the reader as it was
(the cut switched off, `rule-tests-before.log`): `t1`, `t2`, `t4`, `t5` and `t6` failed and `t3`
passed. `t7`, and the remembered-link half of `t2`, were written after the reader's cut and
were seen to fail only against the two smaller faults they then found (`stack.rs`, `facts.rs`);
they were not run against the reader as it was. `t8` pinned a gap this work left open; it is closed
by `memory-layer-tier.md` (same day), and `t8` now asserts that. It closes the tier leak of
`reclassify-kept-id.md` (test `k6`) by the owner's rule of 2026-12-03.*

## First: what this is and is not

**It is a reader's cut, not protection.** In every case below where a full base is in the
stack, the values a tier withholds are **physically present in the files the reader was
handed**. The reader does not show them. Anyone with the same files and another reader (the
browser package, a bare DuckDB connection, `hydrate_layers`) reads all of it. Rós Madair's
protection claim is absence: a tiered head does not hold what its tier excludes, and control of
who is handed which files is what keeps the rest away. Nothing here changes that claim or adds
to it.

**The leak the spike found was of this kind.** A full base stacked under a tiered head puts the
excluded model's records on the reader's disk; `k6` showed the reader then naming one of them
by id, name and model, because three parts of it decided "which model is this record" three
ways. That is closed (below). What was on disk is still on disk.

**Only a hand-written layer can produce the case.** Changing a record's model is not being
built (the schema is extended by grafting branches). A record is filed under two models only by
business data or a journal written by hand. The fix is there so that the tier does not depend on
layers being well-behaved.

## The rule

Decided by the owner, 2026-12-03: **cut the excluded values, not the whole record.** ("Cut the
record if any layer files it under an excluded model" was rejected.)

Terms:

- A **withheld model** is one in `manifest.tier.exclude_models` of any layer of the stack (for a
  slice layer, of its carried source manifest). A **withheld field group** is a nodegroup in any
  layer's `exclude_nodegroups`. Both are unions over the stack, as before.
- A layer **files** a record under a model by its entry row for it (`resources_*`, column
  `graph_id`). **What a layer files under a model** is, in a head, the rows of its files named
  for that model (`tiles_`, `edges_`, `redges_`, `concepts_`, `ordered_`, `grid_`, `resources_`,
  `text_<graph id>.parquet`): a head's files are one per model, and the emitter puts everything
  it holds for a record filed under M into M's files. In an offline slice (one file per store)
  it is every row the layer holds for a record that the layer's own entry row files under that
  model. A text posting and a remembered fact carry the model their layer filed the record
  under.
- A record is **split** when some layer files it under a withheld model and some layer files it
  under a model that is not withheld.

1. **Values.** Nothing a layer files under a withheld model is read: not its tiles, edges,
   concept and ordered rows, grid row, text postings, remembered facts, nor its entry row with
   the name, description, pin and render columns on it. Nothing under a withheld field group is
   read, from any layer, whatever model the layer files the record under. A value not read is
   not shown, counted, matched by a condition or a text search, summed into a facet, or used
   for a name, summary, pin or link.
2. **Which records there are.** A record is visible to the tiered reader exactly when some
   layer files it under a model that is not withheld. Every read path gives that one answer.
   A record with such an entry row and no value left (every tile of it was under a withheld
   group, or the layer wrote none) is visible, with no values: as it already is in a tiered
   head, where a field cut can leave an entry row with no tile.
3. **Its model and name.** Those of the topmost entry row that is filed under a model not
   withheld; description, pin and render columns from the same row. A record is never labelled
   with a withheld model's name. The order of the layers decides only among entry rows the
   reader may read.
4. **A record every layer files under withheld models** is not visible: not listed, counted or
   matched, and refused by name when addressed by id (as before; see "What a refusal says").
5. **Links.** A link value is cut when the field holding it is withheld (rule 1). A link in a
   field the caller reads is cut when **any** layer files its target under a withheld model,
   **also when the target is visible** because another layer files it under a model the caller
   reads. This is the stack's existing link cut, unchanged. **PROVISIONAL**: see "Where the
   rule needed interpretation".
6. **Nothing changes for a stack with no split record.** The cut of rules 1 to 3 is applied
   only to split records; a record every layer files under one model is read by the code paths
   it was read by before, and a stack whose layers agree on every record's model is composed by
   the same SQL as before.

## Where the fault was, and the fix

"Which model is this record" was decided by the composed top entry row (`get`, `find`, `scene`,
counts, the model facet), by having a tile in one of a model's field groups (a query's "all
records of M"), and by each layer's own filing (text, the link cut, the `get` refusal). The fix
makes the third the only one, by removing the rows instead of adding a check to each path:

- `ros-madair-duck`, at open (`layers::register_split`): the split records are read into a temp
  table, from the same entry rows the link cut's targets are read from. For a stack with none,
  nothing further happens.
- Otherwise every layer's source of every per-model store is re-defined without what the layer
  files under a withheld model for a split record (`layers::FilingCut::source`), before the
  composed views are built. The composed `tiles`, `edges`, `edges_rev`, `concept_index`,
  `ordered_index`, `grid` and `resources` views, the per-layer tile views a contributing stack
  is read through, and the shadowing of the text index are all built from those sources, so
  every read path of the reader is over the cut rows without knowing of it. Text postings are
  cut in the composed `text_index` view by the model they carry.
- `facts.rs`: a remembered layer's live facts were given the model of the layer's entry row
  for the record. A layer that files one record under two models has two such rows, so each
  fact came back twice, once under each model, and the copy under the model the caller reads
  survived the cut whatever the fact was about (`t7`: the reader handed out the NPC standing
  and its note labelled as a Place fact; the MCP server then dropped it, having no such field
  on a Place). A live fact now takes the model its layer filed its TILE under (the tile's
  file).
- The composed entry row of a split record is then the topmost one the caller may read, and
  the MCP tools, which take a record's model from that row, needed no change for rules 1 to 4.
- `ros-madair-mcp` (`stack.rs`): one change, for rule 5. A remembered fact's link was kept when
  its target was a record the caller reads, which a split target is; the record's own tile had
  lost the link to the reader's cut. The fact then named the target, or was reported under
  `not_shown`. The fact store's links are now cut by `DuckReader::withheld_link_targets`, the
  set the reader cuts by.
- Applies to `open_layers` / `open_layers_with_policy` (local heads and slices) and
  `open_http_layers` (+ `_with_policy`). `open_http` and the glob openers read one head, which
  cannot hold a split record.

**The compiler and browser path.** `ros-madair-compile` composes layers and lowers queries; it
knows nothing of tiers. `ros-madair-wasm` enforces **no tier at all** (stated in its source:
"No tier enforcement in the browser runtime"): no model refusal, no field refusal, no link cut,
before this change or after it. It therefore does not "share the fault" so much as have no cut
to be inconsistent about: a browser handed a full base under a tiered head shows the whole
base. Nothing was changed there, and nothing in it is closed by this work. The only thing that
keeps withheld data from a browser is not handing it the files.

## Case by case

Fixture: `support/structured_world.rs`. Brother Alder is an NPC in the base; a layer files him
as a Place. Hollowmere is a Place in the base; a layer files it as an NPC. "Present" = the
withheld values are in the files the reader was handed and are not shown by this reader.
"Absent" = they are in none of those files.

| Case | Before | After | Withheld values | Test |
|---|---|---|---|---|
| Full base, tiered head (NPC withheld), layer files Alder as a Place (moved OUT) | `get` refused "excluded model"; `find`, `scene`, `query place` named him as a Place; counts 4 by the listing, 3 by the entry table | A Place by every path, with the layer's Place values and nothing of the base's NPC values; counts 4 everywhere | **Present** (the base's NPC files) | `t1` |
| The same, Hollowmere filed as an NPC by the layer (moved INTO the withheld model) | `get` refused; `find` empty; the composed entry row named the withheld model; `query place` still listed it by name | The base's Place, whole, by every path, as if the layer had not touched it; nothing of the layer's NPC values | **Present** (the layer's NPC files, and the base's) | `t1` |
| Place withheld instead: Hollowmere moved OUT, Alder moved INTO | as above, mirrored | as above, mirrored; Hollowmere is not found by the base's polygon and has no pin | **Present** | `t1` |
| The layer's empty tiles under the base's tile ids ("hide"), layer filed under the withheld model | the empty tiles hid the base's values from the caller | the base's values are shown: a tile the caller cannot read hides nothing | **Present** | `t1` |
| Contributing and edit layers | the same fault in both | the same answers in both | **Present** | `t1` |
| Tiered head ALONE under the layer (no full base) | `find`/`scene`/`query` as with the base; `get` of the INTO record refused | the same answers as with the full base, compared answer by answer | **Absent** for the base's; **present** for what the layer itself files under the withheld model | `t1` (step 6) |
| A link to a split record through a field the caller reads | cut | cut (rule 5, PROVISIONAL): Marta's home and her tie to Alder are not shown although both targets are | **Present** (the link values are in the base) | `t2` |
| A remembered link to a split record | the fact named the target, or was listed under `not_shown` | the fact loses the link, as the record does; a fact left with no field is not mentioned | **Present** | `t2` |
| A withheld FIELD GROUP, the layer holding a value under it for a record it files under another model | not shown by `get`, `scene`, history, text, or a condition (refused) | unchanged: this route was not faulty | **Present** | `t3` (passes before and after) |
| Two memory layers, one with NPC facts on Alder, one filing him as a Place, both orders | the top layer's row decided; `get` refused or showed one half by order | the model the caller reads, in both orders, the same answers; no mark, note, reason, history or `not_shown` for a fact the caller cannot read | **Present** | `t4` |
| An offline slice cut from the stack | as the stack | as the stack; the slice of the full base holds Alder's 6 NPC tiles on disk | **Present, in the slice** | `t5` |
| The stack opened over HTTP | as the stack | as the stack (reader level: entry rows, all records of a model, counts, tiles, the model refusal) | **Present** on the host | `t6` (`--ignored`: needs python3 and httpfs; run) |
| ONE layer that files its own record under both models | two entry rows in one layer; counted under both; the reader's fact store handed out the withheld half's fact and note under the other model's label (the MCP tools did not show it) | the half filed under the model the caller reads, in the views and in the fact store | **Present** | `t7` |

Read paths checked for the one answer (`t1`, `one_answer` and `counts_agree`): duck's composed
entry row, "all records of the model", `count_records`, the model facet's total,
`composed_model_counts`, `resource_tiles`; MCP `get`, `scene`, `find`, `query` (listing and
count), `overview`'s record counts; and by a scan of every answer for withheld words: `get` and
`scene` with and without history, `find` and `scene` by every name, text queries. Space: `Bbox`
and `GridBox` on the model the caller reads, `ids_in_bbox`, the pin.

## What a refusal says

Unchanged, and worth stating because it is the one place a caller can tell present from
absent. A record that only a withheld model holds, addressed by its id: over a full base the
reader answers `denied: model '<graph id>' is out of scope for this tier (excluded model)`;
over a tiered head alone, `no record with id …`. A caller who already has the id learns from
the first that the id is on file under that model. This is how every tiered stack over a full
base has answered since model exclusions were built; rule 4 keeps it. A split record is never
refused.

## Where the rule needed interpretation

1. **"Filed under a field group of a withheld model" became "filed by a layer under a withheld
   model".** Tile, edge, concept, ordered and grid rows carry no model, and the reader has no
   graph at open, so it cannot tell from a nodegroup id which model a field group belongs to.
   What it can tell without any change on disk is how the layer filed the row: by the file's
   name in a head, by the layer's own entry row in a slice. For every layer the emitter writes
   the two readings agree, with one exception, next.
2. **A tile under a withheld model's field group inside a record the layer files under a model
   the caller reads** is governed by the layer's filing, so it is read. The emitter writes such
   a tile when business data gives a record of model B a tile with a nodegroup of model A: the
   "empty tiles" of `k3`. With NPC withheld and the layer filing Alder as a Place with empty
   stand-ins under his NPC tile ids, `DuckReader::resource_tiles` returns the 6 empty shells
   (their tile ids and nodegroup ids, no value) beside his 3 Place tiles. The MCP tools do not
   show them (they hydrate by the Place graph). Such a tile with a value in it was not tried.
   **PROVISIONAL**: closing it needs the model's graph in the reader at open, or the model on
   the rows (an on-disk change).
3. **Links: the conservative reading (rule 5). PROVISIONAL.** The owner's rule read strictly
   says a link value in a field the caller reads is not a withheld value, so a link to a
   visible split record would be shown. That discloses something: with Place withheld, the
   base's "Marta lives at Hollowmere" is a link the tiered head does not hold (the emitter cut
   it, the target being a Place); shown from the full base because a layer also files
   Hollowmere as an NPC, it is a relationship the tier withholds. So the existing cut is kept:
   any layer's filing of the target under a withheld model cuts the link. The cost is the
   opposite fault in the other direction: a layer that files a visible record under a withheld
   model thereby removes every link to it from the tiered reader's view (Marta's tie to Alder,
   an NPC to NPC link, goes because a layer calls Alder a Place). That is the consequence the
   owner rejected for records, here for links to them; and a caller who can compare two stacks
   can see the links go. The reading that matches a stack of tier-emitted layers exactly is
   per layer ("cut where the link's own layer, or the tiered head, knew the target as
   withheld"); it was not built. For the owner.
4. **The name of a split record** is the one on the entry row the layer filed under the model
   the caller reads. The reader takes that as the layer's statement under that model. It cannot
   tell a name the layer was given for the Place from one its writer copied from the NPC: in
   the fixture the layer calls the Place "Brother Alder", which is also the NPC's name. The
   same goes for the description, the pin and the render columns of that row (see "Not
   covered", first item, for the general form of this).
5. **A slice layer that files one record under both models** has all its rows for the record
   cut (they cannot be told apart in one file); its entry row under the model the caller reads
   stays. Reasoning, not run: `t7` runs this for a head, where the two halves are in two files
   and each is treated exactly.
6. **Rule 6 was put before thoroughness.** A simpler fix, not reading any file a layer names
   for a withheld model, was written first and withdrawn: it changed what a stack with NO split
   record answers (the by-id reads `resource_entries`, `descriptors`, `render_summaries` and
   `ids_in_bbox` stopped returning a withheld model's records, `get` by id said "no record"
   where it said "denied", and an existing test that reads a withheld name through `descriptors`
   to show the layer holds it failed). The cut is therefore confined to split records.

## Not covered

- **CLOSED 2026-12-03 by `memory-layer-tier.md` (was OPEN, pinned by `t8`; not the two-models
  fault): columns derived from a withheld field group, in a layer written with a wider view.**
  A memory layer restates the entry row of each record it touches, with the pin and render
  columns its writer's stack showed. A writer who read the full base puts the pin (from the
  geometry) and the render field (`status`, the VALUE) on that row; a reader whose tier
  withholds those field groups is handed them by `DuckReader::render_summaries`, with no full
  base in the stack: **the withheld value is physically present in the memory layer itself**.
  No reader's cut was added for it, on purpose: the values are in the files, so the layer is
  not to be handed to a tiered reader at all. What was built instead: a cut that makes a copy
  holding nothing withheld in any file (`Session::cut_memory`); a guard that reports, or under
  a strict policy refuses, a remembered layer that does not declare the stack's tier; and a
  tiered session's own layer is now emitted under its stack's tier. `t8` asserts all three,
  and that the layer AS WRITTEN still holds the values and still yields them to a reader handed
  it (present, reported). That note also audits every other file of a memory directory: the
  entry row was the sharpest case, not the only one.
- **By-place and by-id reads of the reader** (`ids_in_bbox`, `neighbours`, `geo_points`,
  `descriptors`, `resource_entries`, `render_summaries`) return what the layers hold for a
  record of a withheld model that is NOT split, and tile bounds of a withheld field group (in
  `t8`, `ids_in_bbox` finds Hollowmere by a geometry the tier withholds when the full base is
  under the tiered head). As documented in `layers.rs` before this work; unchanged. For a
  split record they are covered, because the rows are not in the views.
- **The vocabulary.** A full base holds the whole concept catalogue; `overview` lists the
  pick-lists of a withheld model's fields (`t1`, step 6, compares `overview` by models and
  relationships only for this reason). Not this fault; unchanged.
- **The browser runtime and any other reader**: no tier (above).
- **`hydrate_layers`, `cited_by`, `descriptors` and `concept_labels` as free functions over
  bare directories** read no manifest and apply no tier. Unchanged.
- **A layer made by writing Parquet by hand** (not through the emitter) can put any row in any
  file. The reader trusts a layer's files to be what their names and entry rows say.
- **Vector search** (`find` by meaning) was not run: this build has no `vectors` feature.
  Reasoning only: term vectors are keyed by the string, not the record, and a record a match
  leads to is named through the composed entry row, so a split record follows the rule; whether
  a string of a withheld record's name can surface as a suggestion from a full base's vector
  file was not examined, and would not be new.
- **Cost.** One more scan of the entry tables' `resource_id` and `graph_id` columns at open,
  for a stack that holds any record of a withheld model (a full head under a tiered one);
  nothing for other stacks. Over HTTP that is a read of those columns of every entry file. For
  a stack with a split record, each query adds an anti-join of the withheld-model files against
  the split set (as small as the number of split records). Not measured.
- **Not run:** a signed stack under a strict policy; a head emitted with
  `--partition-by-nodegroup` (the file-name test accepts the partition directory
  `tiles_<graph id>/`, by reasoning); the MCP tools over HTTP (the server opens local
  directories only); `remember` by a tiered caller onto a split record; a real agent.
