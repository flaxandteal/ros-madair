# Layer composition: stacked heads against alizarin's `composeResourceLayers`

*2026-12-01. Describes behaviour as built. Every statement about the reader is pinned in
`crates/ros-madair-duck/tests/layer_composition.rs`.*

**Since this note was first written a layer can declare how it composes** (`manifest.compose`,
emitter `--compose contribute`): see "As built: each layer declares its mode" below. That
declaration is PROVISIONAL. A head that declares nothing is an **edit** layer and behaves
exactly as described in the first half of this note, which is therefore still the description
of every existing head.

A publisher with layered data has two routes to a reader:

1. **Compose, then emit.** Compose each view's layers with alizarin
   (`composeResourceLayers`) and emit one head per composed view. The head holds finished
   resources; the reader does no composition.
2. **Emit per layer, stack at read.** Emit one head per layer and open them together
   (`DuckReader::open_layers`, base first).

With undeclared (edit) layers the two routes give the same resources **only for some shapes of
overlay**. This note says which, and what to do about the rest; an overlay declared
**contributing** gives alizarin's result in every case of the table.

## The two rules

**alizarin** (`alizarin-core` 2.0.0-alpha.152, `src/graph/resources.rs`:
`compose_resource_across_layers` = `merge_resources`, then `unify_cardinality_one_tiles` in
`TileMergeMode::PerNodegroup`). Layers are given topmost first.

- Tiles with the **same tile id** collapse to the topmost one, whole.
- A **cardinality-1** nodegroup is collapsed to its topmost tile **per parent tile** (the scope
  is `(nodegroup_id, parenttile_id)`). The surviving tile stands alone: a field it does not set
  is *not* filled from the tile below. Children of a discarded tile are re-parented onto the
  survivor.
- A **cardinality-n** nodegroup keeps every tile whose id is distinct. This is the only way a
  list grows across layers, and why a consumer gives each layer its own tile-id namespace.

**Rós Madair's layered views, edit layers** (`ros-madair-compile/src/layering.rs`): the
topmost layer holding *any* tile for a
`(resource_id, nodegroup_id)` pair hides every lower layer's tiles for that pair. Tile ids,
cardinality and parent tiles are not consulted; the reader composes without a graph. The stores
derived from tiles (concept index, ordered index, edges, reverse edges, text postings) are
hidden with the tile they came from, so filters and facets always agree with the layered tiles.

## Case by case

The last column is the same stack with the overlay declared contributing.

| | Overlay does | alizarin | RM stack, edit overlay | Same? | contributing overlay |
|---|---|---|---|---|---|
| a | sets a single-valued field in a top-level cardinality-1 nodegroup the base also holds (same tile id, or another) | overlay's tile only; the base tile's other fields are not inherited | the same | **yes** | as alizarin |
| a′ | restates a cardinality-1 nodegroup nested under *one* tile of a cardinality-n parent | replaces the child under that parent; children under other parents stay | the overlay's child is the only one left for the resource | **no** | as alizarin |
| a″ | overrides a cardinality-1 tile, under another tile id, that has child tiles below | children re-parented onto the overlay's tile | children kept, still naming the base tile (now absent) as parent | values yes, `parenttile_id` **no** | as alizarin: children re-parented (in `resource_tiles`, `hydrate`, `hydrate_layers`) |
| b | adds a tile (new tile id) to a cardinality-n nodegroup | both tiles: the list grows | overlay's tile only: the list is replaced | **no** | as alizarin: the list grows |
| b′ | writes a cardinality-n tile under the base's tile id | overlay's tile only (and a warning: almost always a missing namespace) | overlay's tile only | yes | as alizarin |
| c | changes a concept-list / resource-instance-list value inside one tile | overlay's list; values are never merged within a tile | the same | **yes** | as alizarin |
| d | holds only a nodegroup the base lacks | union of both layers' nodegroups | the same | **yes** (but see "A reader fault" below) | as alizarin |
| e | (derived stores for all of the above) | n/a | agree with the RM tiles in every case | n/a | agree with the RM tiles in every case |

"Fields left blank are inherited", as a consumer may describe alizarin's behaviour, holds when
each field is its own nodegroup: a blank field is then an absent tile (case d), not a blank in
a shared tile (case a). It holds identically in an RM stack.

### Worked example (case b)

A `Group` model has a cardinality-n nodegroup `enemies` with one link per tile.

```
base    layer:  Ferrymen  enemies tile t1 -> Toll Wardens
campaign layer: Ferrymen  enemies tile t2 -> Ash Cult        (its own tile namespace)
```

- alizarin: Ferrymen has enemies `{Toll Wardens, Ash Cult}`.
- RM stack `[base, campaign]`: Ferrymen has enemies `{Ash Cult}`. `HasLink enemies -> Toll
  Wardens` no longer matches Ferrymen, a link facet has no Toll Wardens bucket for it, and
  `cited_by` from Toll Wardens does not list it.

With the campaign layer emitted `--compose contribute`, the stack gives alizarin's answer: both
enemies, in the tiles, the filters, the facets and `cited_by`.

The free function `ros_madair_duck::hydrate_layers` **used to be** the exception inside RM: it
composed every stack with alizarin's own two primitives, so the *tree* it rendered for Ferrymen
showed both enemies while every *query* over the same (edit) stack saw one. It now composes by
the layers' declarations, as the views do, and renders what the queries see. **This changes
what an existing consumer of `hydrate_layers` renders for an undeclared stack in cases a′ and
b**: the overlay's tiles only, where it showed the union. A consumer that wants the union
declares the overlay contributing.

## What a publisher must do to get alizarin's result

Declare the overlay contributing (`--compose contribute`, see "As built" below), or, with edit
layers, any one of:

- **Compose before emit** (route 1). The head holds alizarin's output; nothing is composed at
  read. This is the only route that is right for every case, and the one to use when
  cardinality-n nodegroups are shared between layers.
- **Restate the whole nodegroup in the overlay.** An overlay that adds to a cardinality-n
  nodegroup of a resource carries *all* of that resource's tiles for that nodegroup (the lower
  ones copied, plus its own). For a′, restate the nested nodegroup's tile under every parent.
  The stack then gives alizarin's result; the cost is that a later change to the base's tiles
  is not seen through the overlay.
- **Give each nodegroup one writer.** If no two layers hold tiles for the same
  `(resource, nodegroup)`, stacking is a plain union (case d) and the rules cannot differ.
- For a″, use alizarin's canonical tile ids for cardinality-1 nodegroups (the same id in every
  layer), so there is no discarded parent to point at.

## A reader fault found while pinning this (fixed)

`DuckReader::resource_tiles`, and so `hydrate` on a layered reader, found a resource's tiles by
the `cluster_key` on its topmost entry row. A lower layer wrote its tiles under the key *it*
computed (from its own descriptor name and geometry), so when the overlay's entry row had
another name or geometry the lower layer's tiles were not returned, although the layered
`tiles` view held them. The locator is now one key per layer holding the resource
(`fix/layered-reader`): the read is `cluster_key IN (k1, …)`, each key still a constant that
prunes row groups. A single head, and a stack whose layers agree on the key, run the same
one-key statement as before. Measured on the 1M bench corpus with a 1000-building overlay
(`examples/layered_tiles_bench.rs`): a resource both layers hold now has two tile files and two
row groups in range instead of one of each, and its warm read went from about 5.4 ms to about
6.7 ms; a resource only the base holds is unchanged (one file, one row group, about 6 ms).

A layered tile read also leaves out a nodegroup that some layer's tier excludes, so a full head
under a tiered one does not hand back through `hydrate` what a query on the field is refused.

## The one-writer check

A consumer whose rule is "each field group has one writer" can check it.
`DuckReader::multi_writer_nodegroups()` returns, per nodegroup, the number of resources for
which more than one layer holds a tile and the layers involved;
`DuckReader::open_layers(dirs)?.require_single_writer()?` makes any such overlap an error. It is
computed on the first call, not at open: the `(resource_id, nodegroup_id)` columns of every
layer above the base are read in full and the base is probed with them. The MCP `overview`
lists the overlaps in its `source` block when there are any.

## Decision (2026-12-01): each layer declares how it composes — provisional

Decided by the owner, with the stated reservation that this "might not be the best plan":
**return to it** before the layering semantics are treated as settled or relied on by a
release note.

- A layer declares one of two modes in its manifest. A **contributing** layer composes by
  tile, as alizarin does (cardinality-n: distinct tile ids all survive; the same tile id
  replaces; cardinality-1: topmost per `(nodegroup, parent tile)`, children re-parented).
  An **edit** layer replaces a resource's whole nodegroup, as the reader does today, which
  is the only way a stack can remove an entry.
- A manifest that declares nothing keeps today's behaviour (edit).
- `hydrate_layers` and the query views must then give the same answer for the same stack.

Why it is provisional, and what to weigh when returning to it:

- Two rules in one stack is more to explain and to get wrong; a single rule with an
  explicit removal marker (a tombstone tile) would be simpler to state, at the cost of a
  new tile kind that alizarin does not have.
- The mode is per layer, but the need may be per nodegroup or per field (one owner's layer
  may contribute to some lists and correct others).
- Per-tile shadowing needs the tile id in every derived store. The text postings do not
  carry it, so this is a format change (it can share the format 8 bump while that is
  unreleased).
- Layered reads were made faster under the current rule; the tile-keyed rule is unmeasured.
- Consumers that compose before emit (cairn-world) are unaffected either way.

### What already leans on this (2026-12-02)

When returning to the decision: the MCP `remember` tool
(`docs/design/mcp-remember.md`, "What leans on the PROVISIONAL composition mode") relies on a
contributing layer for more than adding to lists. It changes ONE entry of a base list by writing
a tile under the base tile's id (the same-tile-id rule, across layers, in every derived store);
it writes cardinality-1 groups nested under a base parent tile (`single_nested_nodegroups`, the
probe at open); and it restates the base's entry row because the topmost row wins whole. A
change to any of those three rules changes what a player's memory layer shows.

Added 2026-12-03: a stack of several agents' memory layers shows what the cardinality-1 rule
does to a single-valued field several layers set (one value shown, the topmost layer's; the
others hidden and unsearchable). The reads now say so (`not_shown`); how such a field SHOULD
compose is laid out, undecided, in `docs/design/shared-memory-composition.md`.

### The owner's main reservation (2026-12-01)

Of the doubts above, the one that matters most: **the need may be per nodegroup, not per
layer.** One owner's layer may add to some lists and correct others, and may correct a list
for one resource while only adding to it for the rest. A single mode per layer cannot say
that.

Candidate to weigh when returning to this, not yet decided or built: make tile-union the
one rule (alizarin's), and let a layer mark the `(resource, nodegroup)` pairs it **restates**,
meaning "my tiles for this pair are the complete set; hide everything below". Then:

- a contributing layer marks nothing;
- an edit layer marks every pair it touches, which is exactly today's behaviour;
- a layer that adds to some lists and corrects others marks only the corrected pairs;
- removal needs no new tile kind: the restated set simply omits the entry, and an empty
  restated set clears the nodegroup for that resource;
- a layer-wide or nodegroup-wide declaration in the manifest is then shorthand for marking
  every pair, or every pair of that nodegroup.

Read-side, this is today's anti-join applied only to the marked pairs, plus the tile-keyed
rule for the rest. It still needs the tile id in every derived store. Open questions: where
the marks live (a small store in the overlay, or a column on the tiles), how an author
expresses "restate" in the source data, and whether alizarin's composition should learn the
same mark so the two agree.


## As built (2026-12-01): each layer declares its mode — PROVISIONAL

Built as decided above, on `feat/layer-compose-mode`. Still provisional for the reasons the
decision records; the code is arranged so the owner's alternative (marks per
`(resource, nodegroup)`) can replace the per-layer mode without touching its callers.

### What a layer declares

`manifest.json` gains an optional `compose` block, written by the emitter when it is run with
`--compose contribute` (API: `ros_madair_emit::emit_parquet_composing`). Absent means edit: an
existing head, and a head emitted with `--compose edit` or without the flag, has no such key
and the same manifest bytes and `snapshot_id` as before.

```json
"compose": {
  "mode": "contribute",
  "single_nodegroups": ["<cardinality-1 nodegroups with no parent nodegroup>"],
  "single_nested_nodegroups": ["<cardinality-1 nodegroups under a parent nodegroup>"]
}
```

The two lists are there because the reader composes a stack without a graph: they are the
cardinality-1 nodegroups of the models the head was emitted with (a nodegroup with no stated
cardinality counts as 1, as in alizarin), less the nodegroups a tier excludes. A nodegroup in
neither list composes as cardinality-n. The block is in the manifest, so the signed
`snapshot_id` covers it: a layer's mode cannot be edited without failing verification. The data
files do not depend on the mode.

An offline slice records each layer's block in its own manifest (`layers[i].compose`, covered by
the slice id) besides carrying the source manifest, so a slice stacks as its sources did.

### The rule, for a stack that may mix modes

Each layer hides what is BELOW it by its own rule, independently of the others. A tile (or a
derived row) of layer `j` is in the composed view unless some higher layer `k`:

- is an **edit** layer and holds a tile of the same `(resource, nodegroup)` (or, for a derived
  store, a row of the same store for that pair) — the rule of the first half of this note;
- is a **contributing** layer and holds
  - a tile with the same `(resource, tile id)`; or
  - a tile of the same `(resource, nodegroup)`, the nodegroup being one of its
    `single_nodegroups`; or
  - a tile of the same `(resource, nodegroup, parent tile id)`, the nodegroup being one of its
    `single_nested_nodegroups`.

So an edit layer above a contributing one replaces, for the pairs it holds, everything below
it, and a contributing layer above an edit one adds to what the edit layer left. For a stack of
contributing layers this is alizarin's `merge_resources` + `unify_cardinality_one_tiles`
(`PerNodegroup`), with the differences listed under "Where a contributing stack and alizarin
still differ".

The stores keyed by resource alone (`resources`, `grid`: one row per resource) and the
vocabulary (`concepts`, `concept_labels`) do not depend on the mode: the topmost entry row wins
and the vocabulary composes by its own rules, as before. alizarin likewise takes the topmost
layer's resource header.

### Where it is applied

| read path | how |
|---|---|
| `tiles` view | anti-join on pairs (edit layers above) and on `(resource, tileid)` (contributing layers above) |
| `concept_index`, `ordered_index` (ranges, date intervals), `edges`, `edges_rev` | the same, on their `tile_id` / `src_tile` |
| `text_index` (the `Text` filter, ranked `search`) | the same, on the postings' new `tile_id` column |
| facets | built on the views above |
| `DuckReader::resource_tiles`, `resource_tiles_many`, `hydrate` | a stack with a contributing layer is read layer by layer and composed in memory by the same rule, which is also where children are re-parented (`resource_tiles_many` then reads record by record instead of in one batch) |
| `hydrate_layers` (free function over directories) | the same in-memory composition, each directory's declaration read from its `manifest.json` (a slice's `layer-<i>`: from the slice manifest beside it) |
| `open_http_layers` | the same SQL as `open_layers`, declarations from each judged remote manifest |
| offline slice export / open | each layer's block travels in the slice manifest |
| tier exclusions | unchanged: the refusals are by nodegroup and model, applied after composition; the absence scans pass. Since 2026-12-03 one cut is made BEFORE composition, in both modes: for a record that layers file under two models, one of them excluded, each layer's rows filed under the excluded model are left out of its sources ([`tier-cut-by-values.md`](tier-cut-by-values.md)). A stack with no such record composes as described here |
| browser (wasm) | `LayerStack` builds the same views from the same SQL; `TextIndex` takes each layer's `compose` |

### Where the mode is resolved

Two functions, to be changed together:

- `LayerCompose::mode_for(resource_id, nodegroup_id) -> ComposeMode`
  (`ros-madair-handlers/src/compose.rs`, re-exported by `ros-madair-format`): the scalar form,
  used by the in-memory composition `compose_resource_tiles`. Today it returns the layer's one
  mode and ignores its arguments.
- `ros_madair_compile::layering::hides(compose, src, keys)`: the set form, which turns one
  layer into the key sets it hides below it (pairs, tiles). Every layered view is built from
  it, natively and in the browser.

A restate-mark scheme (the owner's candidate above) would make `mode_for` look the pair up in
the layer's marks and make `hides` emit the pair form for the marked pairs and the tile form
for the rest. The views, the text index, `resource_tiles` and `hydrate_layers` call only these
two and would not change. What it would still need: somewhere for the marks to live, and a way
for a mark with NO tile (an emptied nodegroup) to hide, which the present key sets, being read
from the layer's tiles, cannot express.

### The nested cardinality-1 probe

A derived row carries its tile id but not its tile's parent, so "the lower tile of this
nodegroup under the same parent" cannot be anti-joined from the row alone. When a contributing
layer declares `single_nested_nodegroups`, the opener builds one temp table at open
(`_rm_hidden_tiles`: the lower layers' tiles such a layer supersedes) and every view anti-joins
it by `(resource, tile id)`. It reads the contributing layer's keys for those nodegroups, then
probes the lower layers' tile keys for the same nodegroups; when the contributing layer holds
no tile of a nested cardinality-1 nodegroup the probe reads nothing of the lower layers. A stack
with no such declaration builds no table and reads nothing at open, as before. Canonical tile
ids (alizarin's `canonical_tile_id`, the same id in every layer) make the probe find nothing to
add: the same-tile-id rule already covers them.

### What it costs (measured 2026-12-01, `rm-bench-data/layer-compose/`)

**Head size.** A head with no text index is byte-identical (the pin in `ros-madair-emit`'s
`tier_carriers` did not move). The only data file that changes is `text_<graphid>.parquet`:

| Zipf corpus, 250,000 documents, 9.71M postings | text store | whole head |
|---|--:|--:|
| before (format 8, no `tile_id`) | 69,536,855 | 148,035,680 |
| now; every text field is in a top-level cardinality-1 nodegroup, so every `tile_id` is NULL | 69,557,660 (+0.03%) | 148,056,485 |
| the same postings with a tile id on EVERY one (an interim build; the shape of a corpus whose text is all in cardinality-n fields) | 124,592,135 (+79%) | 203,090,961 (+37%) |

So a tile id costs about 5.7 bytes per posting where it is written (it is as incompressible as
the `resource_id` beside it), and nothing where it is not. That is why the emitter writes it
only for fields that can have several tiles per resource.

**Text queries** (`text_bench`, one head, p50 of 20 warm runs; the lowest of 3 alternating
rounds, because the machine was under other load; "before" is a build without this change
reading the format 8 head without the column):

| | before | now, no tile id set | now, a tile id on every posting |
|---|--:|--:|--:|
| `Text` filter, common term (62,645 ids) | 33.3 ms | 34.1 | 33.5 |
| `Text` filter, rare term | 5.5 | 6.2 | 6.1 |
| ranked top 20, common term | 27.5 | 29.9 | 38.3 |
| ranked top 20, two terms | 26.3 | 27.7 | 35.9 |
| ranked top 20, rare term | 10.1 | 9.2 | 10.1 |

The ranked search groups a term's postings by field only when a store of the stack has a tile
id set or a layer is contributing; that grouping is the +35–40% in the last column on a term
with tens of thousands of postings. Nothing else in the text path changed measurably.

**Layered reads** (`facet_bench` on the format 8 1M-edge corpus with a 1000-Building overlay
that restates one tile per Building under the base's tile id, so the edit and contributing
stacks give the same answers; p50 of 20 warm runs, median of 6 alternating rounds):

| | no overlay | edit overlay | contributing overlay |
|---|--:|--:|--:|
| count, Buildings in a bbox of 1000 | 4.4 ms | 8.4 | 11.3 |
| count, all Buildings | 5.8 | 14.9 | 15.4 |
| count, two hops to a seed | 11.9 | 19.1 | 26.1 |
| concept facet, Buildings in a bbox of 1000 | 11.3 | 19.4 | 24.6 |
| concept facet, all Buildings | 16.8 | 27.9 | 31.2 |
| link facet top 10, all Buildings | 43.0 | 52.2 | 56.4 |
| concept facet, two hops | 18.0 | 31.6 | 40.7 |

A contributing layer costs 0.5 to 9 ms more than an edit layer on these (two small anti-joins
per store, on the pair and on the tile, where an edit layer has one). The per-resource tile
read (`layered_tiles_bench`, 200 resources) showed no difference: about 10 ms either way for a
resource both layers hold.

**Bytes over HTTP: the cost that matters.** Measured in the browser harness
(`bench/wasm-browser`, fourth pass: Chromium, duckdb-wasm 1.33.1-dev57.0, range reads), the 7 MB
"mixed" head under a 250-Site overlay, the same overlay emitted as an edit layer and as a
contributing one, the first (cold) run of each case:

| | edit overlay | contributing overlay |
|---|--:|--:|
| open (views, footers) | 86 requests, 212 KB | the same |
| concept facet over all 20,000 Sites | 35 requests, 704 KB | 16 requests, 5,239 KB |
| ordered (date) facet over all Sites | 38 requests, 800 KB | 19 requests, 6,313 KB |
| concept facet + text filter | 10 requests, 544 KB | 14 requests, 1,165 KB |
| date range, overlap | 6 requests, 144 KB | 9 requests, 510 KB |
| date range matching only open ends | 3 requests, 48 KB | 5 requests, 158 KB |
| ranked search, 2 terms | 5 requests, 450 KB | 7 requests, 478 KB |
| all 22 cases | 8.5 MB | 47.8 MB |

A contributing layer makes every scan of a LOWER layer's store read that store's tile-id
column (`tileid`, `tile_id`, `src_tile`) to anti-join it. That column is one unique UUID per
row, the least compressible in the file, where `resource_id` and `nodegroup_id` (all an edit
layer needs) repeat and compress; in the mixed head it is most of `tiles_*.parquet`, so an
unfiltered facet fetches that file whole. Warm times in the same runs are about equal (0.84 s
against 0.91 s over the 22 cases): the cost is bytes fetched, which is what a browser or phone
pays. It is inherent in composing by tile at read time and would be the same under the
restate-mark candidate. What would reduce it is not built: knowing at open which lower
`(resource, nodegroup)` pairs a contributing layer touches at all and anti-joining by tile only
within those (two scans of the lower store, the tile-keyed one bounded by the overlay), or a
tile ordinal that compresses.

**Not measured:** the nested cardinality-1 probe at open (the bench corpus has no nested
cardinality-1 nodegroup; only the 11-resource test fixture exercises it, locally and over
HTTP); requests and bytes of a contributing stack over HTTP; the 10M corpus; emit time in
isolation (the two Zipf emits here took 2 min 35 s and 3 min 21 s at `--memory-limit 12GB` on a
machine with a load average near 10, against 54 s recorded on an idle one); ranked search over a
contributing stack at scale.

### Where a contributing stack and alizarin still differ

- **Sort order.** alizarin sorts the merged tiles by `(nodegroup, sortorder)` before collapsing
  a cardinality-1 scope, so it keeps the tile with the LOWEST sort order and the topmost
  layer's only on a tie. RM keeps the topmost layer's tile. They agree when the layers give a
  cardinality-1 tile the same sort order or none. Pinned
  (`contributing_keeps_the_topmost_single_tile_where_alizarin_keeps_the_lowest_sortorder`).
- **A tile that changes scope under one id across three layers.** RM lets a layer's tile hide
  what is below it even when that tile is itself replaced (by id) by a higher layer whose copy
  sits under another parent; alizarin drops the replaced tile first, so it hides nothing. Not
  pinned by a test; needs three contributing layers and a tile whose parent differs between two
  of them.
- **Cardinality comes from the manifest, not a graph.** alizarin reads cardinality from the
  graph it is handed; RM from the lists the contributing layer's emitter wrote. They differ if
  a consumer composes with a graph other than the one the layer was emitted with. This applies
  to `hydrate_layers` too: it no longer consults its `graph` argument for composition.
- **Tiles without a tile id** cannot be matched by id; they are only ever hidden by a pair or
  scope rule.
- **Nothing is merged within one layer.** Two tiles of one cardinality-1 scope inside a single
  head stay two tiles; alizarin would collapse them.
- Field-by-field inheritance, lifecycle state folding, metadata/cache/scopes merging and
  alizarin's warnings are not part of a stack read.

### Limitations

- **Over HTTP a contributing layer costs bytes on every query**: each scan of a lower store
  reads its tile-id column (see "What it costs": 0.7 MB → 5.2 MB for an unfiltered facet on a
  7 MB head). Compose-before-emit has no such cost.
- The mode is per layer (the owner's reservation above). A layer cannot add to one list and
  restate another, and a contributing layer **cannot remove**: an entry it does not restate
  stays visible from below, and a tile re-emitted with a value cleared hides the lower value
  only if it reuses the lower tile's id (or its nodegroup is cardinality-1).
- Text postings written before the `tile_id` column existed (any head emitted before this
  change, including earlier format 8 heads) cannot be hidden tile by tile. Under a contributing
  layer such a base's postings are hidden by `(resource, nodegroup)` instead — the edit rule,
  for text only — so a query's `Text` filter can then disagree with the tiles for a
  cardinality-n text field the overlay adds to. Re-emit the lower layers to get the column.
- A reader built before this change ignores `compose` and composes a contributing layer as an
  edit layer, silently. FORMAT_VERSION was not bumped (8 is unreleased); a release that ships
  format 8 should not ship a reader without this.
- The relationship summaries are per layer and were never composed; a contributing stack does
  not change that (a lower layer's summary row still counts edges an upper layer hides).
- `multi_writer_nodegroups` / `require_single_writer` still report every pair two layers hold,
  whatever the modes.
