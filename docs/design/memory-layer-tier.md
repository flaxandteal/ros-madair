# A memory layer and the tier: what its files hold, and the cut that may be handed on

*2026-12-03. Built on `fix/memory-layer-tier` from `feat/multihop` `01e2995`, alizarin-core
`=2.0.0-alpha.153`, format 8. **No on-disk change, no new manifest key, `FORMAT_VERSION` stays
8.** What was RUN is `crates/ros-madair-mcp/tests/memory_layer_tier.rs` (tests `a1`, `c1` to
`c6`, `g1`, `w1`, `w2`, `u1`; the printed observations are the `AUDIT|` lines of
`$RM_BENCH_DATA/memory-layer-tier/mlt.log`) and `t8` of `tests/reclassify_kept_id.rs`. Every
statement of absence below was made by reading the FILES (each Parquet file row by row with every
column as text, every other file as bytes), not by asking a reader what it shows. Everything
else is read in the code or is reasoning, and says so. It closes the "still open" entry of
`tier-cut-by-values.md` (`t8`).*

## The fault

Rós Madair's protection is absence plus control of who is handed which files. A tiered reader
is safe because the tiered head it was handed does not hold what the tier withholds. A reader's
cut over files that do hold it is honest display, not protection.

A memory layer (`mcp-remember.md`) is written by a reader of some stack. Written by someone who
reads the FULL base, it holds in its own files whatever its writer read or wrote: so handing
that layer to a tiered reader hands over withheld data, with no full base anywhere in the
reader's stack. `t8` pinned the sharpest form (the layer restates a base record's entry row,
with the map pin computed from a withheld geometry and the render field holding a withheld
status VALUE). The audit below shows it is the general condition of such a layer, not one
column.

Nothing a reader does to such a layer at read time is the fix. The fix is that the layer is
not what is handed over.

## The audit: what a memory layer's directory holds

Test `a1`. Bo reads the full base and uses `remember`: a tag on a base Place (Hollowmere, which
has a geometry and a status in the base), a status and a geometry on another base Place, a new
Place with a status and a geometry, a new NPC, a fact on a base NPC, links from NPCs to a Place
and an NPC, and one replaced value. Then three tiers are asked of the same directory: one that
withholds the status and geometry FIELD GROUPS of Place, one that withholds the MODEL NPC, one
that withholds the model Place.

"Copied" = the owner did not write it; the layer carries it because its writer's stack showed
it. "Written" = the owner stated it. "Derived" = computed from either.

| File of the memory directory | Holds, of a withheld field group | Holds, of a withheld model | Copied, written or derived |
|---|---|---|---|
| `gen-N/resources_<model>.parquet` (entry rows) | the BASE's render field value (`{"status":"Burned"}`) and the BASE's map pin of a record the layer only tagged; the pin of a geometry the owner wrote | the record's id, its NAME (a base record's is restated; a new record's is the owner's), its model id; a base Place's name as the TITLE of a link from another model's row (`render_summary`) | copied (base pin, render columns, base names, titles); derived (pin of an owner geometry); written (new names) |
| `gen-N/tiles_<model>.parquet` | the values the owner wrote under the group (status text, the GeoJSON with its coordinates), the tile bounds, the group's id | every tile of the model's records, their ids and names (`descriptor_name` on every row); in ANOTHER model's tiles, a link value naming a record of the withheld model and that record's title in `__cache` | written; copied (names, cached titles) |
| `gen-N/grid_<model>.parquet` | the cells, coordinates and pin of an owner geometry | the model's records that have a geometry, by id and name | derived |
| `gen-N/text_<model>.parquet` | the WORDS of a status the owner wrote (as postings: `razed`, not the sentence), under the group's id | words of the records' names and strings, the record ids, the model id | derived |
| `gen-N/concepts_<model>.parquet`, `ordered_…` | (none in this fixture: no concept or date field under the two groups) | record ids, field group ids, the concepts of the model's fields | derived |
| `gen-N/edges_<model>.parquet`, `redges_…` | (none here) | the ids of both ends of every remembered link, the field group ids | derived |
| `gen-N/memory_facts.parquet` | the note of each withheld fact, the reason it replaced another, and for a retracted fact the VALUE it held (`was`), with the group's id | the same for facts of the model's records, with the record ids; notes naming the records | written |
| `gen-N/summary.parquet` | (none here) | the model's id and its relationship rows | derived |
| `gen-N/manifest.json` | the group's id (the composition declaration lists the groups the layer holds) | the model's id, slug and record count | derived |
| `journal.jsonl` | ALL of the above: every fact ever accepted, retracted ones included, each with the record's header as the stack showed it (name, description, legacy id, pin, render columns) | all of it | written and copied |
| `src/resources/<model>/memory.json`, `src/memory_facts.json` | the emitter's input: the tiles, notes, reasons and retracted values | the same | written and copied |
| `src/restate.json` | the base's pin and render columns, per touched base record | the ids of touched base records, the titles in their render summaries | copied |
| `src/graphs/<model>.json` | the model's whole graph (field group ids and field names; a published schema, but not cut for any tier) | the withheld model's graph | copied |
| `layer.json`, `current`, `emitted` | nothing: the layer's namespace and name, the generation, a hash | nothing | — |

Not in a memory head at all (checked: the directory listing of `a1`): a concept catalogue or
label store (the emitter is given no vocabulary), term vectors (not configured). The memory
head declares no tier (`manifest.tier` absent): nothing in it says what it was written over.

**So: every data file of a memory layer written over the full base can hold withheld values,
and the journal and `src/` always do.** The withheld values are PRESENT in the files.

## The route taken

In the order the brief preferred.

### (a) Carry less: NOT taken. PROVISIONAL, the owner's call.

The layer copies a base record's pin and render columns because the topmost entry row wins
whole (`mcp-remember.md`, "Entry rows: what the overlay restates"). Not copying them, and
having the readers fall through to the lower layer for a column the upper layer left NULL, was
looked at and not built. Exactly why:

1. **It cannot be done for the name.** The name and description are on the entry row too, and
   the name is also on every tile row (`descriptor_name`), on the grid rows, in the text
   postings and in other records' link titles. A name rendered from a withheld field is a
   derived value like the pin. A fall-through for the entry row's three columns leaves it
   everywhere else.
2. **It makes no file safe to hand on.** What the owner WROTE under a withheld group or model
   stays in the layer whatever is or is not copied. So (b) is needed with or without (a), and
   (b) alone already yields a copy with nothing withheld in it.
3. **It changes what a NULL means in files of the same format version.** Today a NULL pin on
   the top entry row means "no pin". Under fall-through it would mean "ask the layer below" for
   a contributing layer. A reader that has not been changed (the browser runtime composes these
   stores itself, `ros-madair-wasm`; so do the consumers pinned to earlier releases) would show
   a layer written the new way with its pins lost: the lost-pin fault back, for those readers,
   with nothing in the file to tell them. Saying so in the file is a manifest key or a version
   bump: the owner's gate.
4. **The grid.** The same columns ride on the grid rows for the cell-pruned spatial read, and a
   lower layer's grid rows are per cell: falling through there is a join the composition was
   built to avoid (`shadow_set_union`'s reason for being).
5. The composition rule it would change is itself marked provisional
   (`mcp-remember.md`, "What leans on the PROVISIONAL composition mode").

What a format change would buy, precisely: a declared flag (per layer, in the manifest) that
this layer's entry rows state only what the layer itself holds, with readers composing the
rest from below. A memory layer would then never copy a base pin, render column or name, the
uncut layer would hold only what its owner wrote, and the lost-pin fix would no longer depend
on restating. It would NOT remove the need for the cut (reason 2).

### (b) A tier cut for a memory layer: BUILT.

`Session::cut_memory(tier, below, out, key)` (`crates/ros-madair-mcp/src/memory.rs`), and from
the command line:

```
ros-madair-mcp --layer <the stack the memory was written over> --graphs <dir> --memory <dir> \
    --cut-memory-to <new dir> --cut-for <the tiered head> [--cut-key <file>]
```

It does not serve; it writes ONE head directory, prints what it left out as JSON, and exits.
The memory directory is not changed.

- **The exclusions** are those the `--cut-for` layers declare (the reader's own union), plus
  any given as lists (`--cut-exclude-models`, `--cut-exclude-nodegroups`).
- **It is the existing tier emit.** The layer's facts are staged as `remember` stages them and
  emitted by `emit_parquet_composing` with a `TierFilter`: the same code that cut the tiered
  head cuts the copy. That gives, with no second implementation: no tile under an excluded
  field group or under a group below one, in any store (tiles, concept and ordered rows, edges,
  grid, text postings, entry-row pin and render columns computed from the layer's own tiles);
  no record of an excluded model; the link cut; the descriptor cut (a name a model's template
  draws from an excluded field is dropped); no fact row for a tile that was not staged; and
  `manifest.tier` declaring the exclusions as applied, with `links_cut`.
- **What the cut adds before the emit** (`cut_memory`):
  - facts of an excluded model, and facts under an excluded group or below one, are dropped
    before staging, so a record all of whose facts are cut is not in the copy at all;
  - **the restated columns come from the recipient's stack, or are not restated.** With
    `--cut-for`, each base record the layer touches is restated as THAT stack shows it (name,
    description, legacy id, pin, render columns), so everything restated is already in the
    recipient's hands; a base record that stack does not show under the same model is left out
    with every fact about it. This is the only way a tier's ROW cut reaches the copy: a row cut
    is in no manifest. Without `--cut-for` (lists only), the pin and render columns are not
    restated at all, and the name, description and legacy id are kept as the cutting session
    read them, less the emitter's descriptor cut;
  - **link targets.** The emitter cuts a link when the target is a record of its input under an
    excluded model, or the field's declared targets are all excluded. A memory layer links
    mostly to BASE records, which are not in its input. So every link target that is not a
    record the layer itself makes under a kept model is looked up in the cutting session's
    stack; one that is of an excluded model, **or that cannot be found at all** (PROVISIONAL:
    the conservative reading), is told to the emitter as a record of an excluded model, and the
    emitter's link cut does the rest (the value, the edge rows, the cached title, the tile if
    it is left empty);
  - a fact a link was cut from loses its **note and reason** (PROVISIONAL, conservative: either
    may name the target).
- **History.** A retracted fact is kept only when the tier lets it through: its model is not
  excluded, its field group is not excluded, and the value it held names no link the link cut
  removes. One that fails is left out whole (value, note, reason); a retracted value is never
  edited. This is now the emitter's rule for every tiered emit (`facts.rs`; it used to write no
  retracted row at all under a tier, which was safe when no memory layer was ever emitted under
  one and would now have cost a tiered writer their history).
- **The journal and the emitter's input are omitted.** The copy holds no `journal.jsonl`, no
  `src/`, no `layer.json`. The input the cut emits from is written beside the output and
  removed, also when the emit fails.
- **Whose head it is.** The copy is a NEW head with its own snapshot id: the owner's signature
  over the layer says nothing about it and is not carried. It is signed with `--cut-key`, the
  key of whoever makes the cut, or is unsigned. It keeps the layer's display name
  (`provenance.owner_display_name`), which is a label and not proof. **PROVISIONAL**: nothing
  stops a holder who is not the owner from cutting and signing; whether only the owner's key
  should be accepted on a cut is the owner's call.
- **Not a memory directory.** The copy is read-only: a head to stack, not a layer to write to.

### (c) A guard at open: BUILT.

`ros-madair-duck` (`layers::tier_gaps`), in `open_layers_with_policy` and the layered HTTP
opener. A layer is REMEMBERED when its manifest lists `memory_facts.parquet`. Every remembered
layer whose manifest does not declare every model and field group that some OTHER layer of the
stack excludes is a gap, wherever it sits in the stack.

- Under the permissive default the stack opens and the reader reports it:
  `DuckReader::tier_gaps()`; the MCP server prints a warning at start and marks the layer in
  the `source` block of every answer (`not_cut_for_this_tier`, which says in words that what is
  not shown is a reader's cut and not protection).
- Under `TrustPolicy::strict` and `strict_any_signer` (`allow_untiered_memory: false`, a new
  switch on the policy; not a file format) the open is refused, naming the layer, the missing
  exclusions and the layers that declare them.

**What it catches**: the honest mistake. A layer written over the full base and stacked as it
is on a tiered head (`t8`, `g1`); a copy cut for one tier and stacked with another that
withholds more (`g1`).

**What it cannot catch**, and why:

- **It reads a declaration, not the files.** A layer that declares the exclusions and holds
  withheld values anyway passes. `g1` does exactly this: the uncut layer's files under a
  manifest edited to claim the tier open with no gap reported, because the layer is unsigned
  and an unsigned manifest is only a claim. Signed, the edit breaks the signature and the layer
  is refused as altered (reasoning from `verify`; not run here). A signed layer that declares
  a tier it does not honour would have to come from a modified emitter.
- **The base snapshot.** The brief asked for a refusal when the layer's recorded base snapshot
  is not the one in the stack. **No head records the base it was written over**, and the
  journal does not either (the design note planned it; it was not built). So a layer written
  over ANOTHER base that declares the same exclusions passes. Detecting it needs a manifest
  key: see "What a format change would buy".
- A layer no manifest calls remembered is not judged: one emitted before the fact store
  existed, a layer with no manifest, and any overlay made with the emitter directly.
- The glob openers and the single-head openers read no stack and judge nothing.
- **The browser runtime has no tier at all** (`ros-madair-wasm`: no model refusal, no field
  refusal, no link cut), so it has no guard either.

By the time the guard runs the files are in the reader's hands. It is honest reading, and a
tripwire for a holder's mistake. It is not protection.

### (d) The write side: VERIFIED, and made structural.

A `remember` session whose own stack is tiered could not put a withheld value in its layer
before this work, by validation: the tool refuses a field in an excluded group and a record of
an excluded model, and what it restates of a base record is read through the stack, whose top
entry row is the tiered head's. `w1` verifies it in the FILES of the whole memory directory
(journal and emit input included), over the tiered head alone and over a full base under the
tiered head: nothing withheld.

Two things were changed all the same:

- **A session whose stack declares a tier now emits its layer UNDER that tier**
  (`Session::stack_tier`, `Memory::stage`). The layer's files are then held to the tier by the
  emitter, not only by the tool's checks, and the layer DECLARES the exclusions. Without the
  declaration the guard would report every tiered player's own memory.
- The fingerprint that says whether the emitted head is behind the journal now includes the
  tier, so a memory directory attached under another tier is re-emitted (`w2`). An untiered
  session's fingerprint, and so its head, is unchanged.

## What the holder of a memory layer must do

1. **Never hand a memory DIRECTORY to anyone under a narrower tier.** The journal and `src/`
   hold everything, and nothing cuts them.
2. **Never hand a `gen-N` head written over a wider stack to a tiered reader.** It declares no
   tier and holds what its writer read.
3. **Cut it**: run `--cut-memory-to` over the stack the memory was written over, with
   `--cut-for` the tiered head the recipient reads. Give the tiered head, not just lists: only
   the head shows a row cut, and only then are base records restated as the recipient sees
   them.
4. **Read the report.** `not_inspected` counts the kept facts that carry a note or a reason.
   Free text the owner wrote and the tier keeps (a text field's value, a name, a note, a
   reason) is handed on as written: no machine can tell that a sentence under a kept field
   names something withheld.
5. Sign the copy (`--cut-key`) if the recipient opens under a strict policy, and tell them the
   key.
6. Cut again after remembering more: the copy is a snapshot.

## After this change: what can still hold withheld or derived content

| Files | Condition | Withheld values |
|---|---|---|
| A memory directory (`journal.jsonl`, `src/`, `gen-N`) written over a full base | always | **PRESENT.** By design: it is the owner's. Not to be handed on (the guard reports or refuses its head in a tiered stack) |
| The same directory re-attached under a tier (`w2`) | after the attach | the head `gen-N`: **ABSENT** (re-emitted under the tier). `journal.jsonl` and `src/`: **PRESENT** |
| A memory directory written by a session whose stack is tiered | the stack held no full base | **ABSENT** from every file (`w1`) |
| The same, the stack being a full base under a tiered head | — | **ABSENT** from every file for field-group tiers (`w1`). For a tier with a ROW cut: not run; by reasoning the by-id lookups read the full base below, so a fact about a row-cut record can be written (its values are on that reader's disk already) |
| A cut copy: any Parquet file, the manifest | made with `--cut-for` | **ABSENT**: values under withheld groups, records of withheld models, their ids, names, text postings, link values, cached titles, notes, reasons, history; the base's pin and render columns (`c1`, `c3`, `c4`, `c5`, `c6`, `t8`) |
| A cut copy | made from lists only | the same **ABSENT**, except: a ROW cut is unknown to it, so facts about records the tier does not carry stay (**PRESENT**); and a base record's name is the cutting session's, kept unless a descriptor template says it draws on a withheld field |
| A cut copy: text fields, record names, notes, reasons the tier keeps | the owner wrote about something withheld in free text | **PRESENT if the owner put it there.** Not inspected |
| A cut copy: a link value in a kept field | the target is of a kept model but the recipient's head row-cuts it | the target's id is **PRESENT**: the emitter's rule for every tiered head (a link to a record dropped by `include_resources` stays) |
| A cut copy: a link value of an extension link datatype, or in a journal written by hand | the target is a base record of a withheld model | **PRESENT**: only `resource-instance(-list)` values are looked up; reasoning, not run |
| A cut copy: the entry row of a base record | every fact of it was emptied by the link cut inside the emitter | the row remains with no value: the record's id and name as the recipient already sees them. Not a withheld value; it shows the layer touched the record |
| Any layer, read by the browser runtime | — | no tier is applied there at all |

## What a format change would buy (not made: the owner's gate)

1. **The base a layer was written over** (the snapshot ids of the layers below it, and the
   exclusions their tiers declared), in the manifest and so under the signature. The guard
   could then refuse a layer stacked on a base it was not written over, and could tell "written
   under this tier" from "declares this tier". Today neither is detectable.
2. **A declared "this layer's entry rows state only what it holds"** (route (a)): no copied
   pins, render columns or names in any memory layer.
3. Neither makes the guard protection. They narrow the honest mistakes it catches.

## Provisional choices (the conservative option was taken in each)

1. Route (a) not built; restating stays.
2. A link target that cannot be found in the cutting session's stack is cut.
3. A fact a link was cut from loses its note and reason.
4. A cut from lists alone restates no pin and no render column.
5. A cut copy is a new head by whoever cut it; it keeps the layer's display name; the owner's
   signature is not carried, and a non-owner can cut.
6. The guard judges remembered layers only, anywhere in the stack, and both strict policies
   refuse a gap. A deployment that opens strictly and stacks a full-base memory layer on a
   tiered head is now refused until the layer is cut.
7. A tiered session's own layer now declares the stack's tier. Its existing head is re-emitted
   once, at the next start.

## Not run

- The guard over HTTP and over an offline slice (the code path is shared; no test here opens
  either with a remembered layer).
- A signed cut under `TrustPolicy::strict`; a signed layer with a forged tier declaration.
- A cut of a layer that grafted a branch (`graft`): the copy is emitted from the grafted model
  graphs, and the recipient needs those graphs to read the grafted fields. Reasoning only.
- A descriptor template drawing on a withheld field (the fixture's models have no descriptor
  function; the cut relies on the emitter's descriptor cut, which `tier_carriers.rs` tests for
  heads).
- A tiered session attaching a journal that holds facts of a model its tier excludes.
- What the MCP tools show of the session's OWN journal when it holds facts the session's tier
  withholds (`w2`'s case): the head is cut; the in-memory journal state was not examined.
- A real agent.
