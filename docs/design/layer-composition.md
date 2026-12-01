# Layer composition: stacked heads against alizarin's `composeResourceLayers`

*2026-12-01. Describes behaviour as built; nothing here was changed. Every statement about the
reader is pinned in `crates/ros-madair-duck/tests/layer_composition.rs`.*

A publisher with layered data has two routes to a reader:

1. **Compose, then emit.** Compose each view's layers with alizarin
   (`composeResourceLayers`) and emit one head per composed view. The head holds finished
   resources; the reader does no composition.
2. **Emit per layer, stack at read.** Emit one head per layer and open them together
   (`DuckReader::open_layers`, base first).

The two routes give the same resources **only for some shapes of overlay**. This note says
which, and what to do about the rest.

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

**Rós Madair's layered views** (`shadow_set_union` / `shadow_set_union_under` in
`ros-madair-duck/src/lib.rs`): the topmost layer holding *any* tile for a
`(resource_id, nodegroup_id)` pair hides every lower layer's tiles for that pair. Tile ids,
cardinality and parent tiles are not consulted; the reader composes without a graph. The stores
derived from tiles (concept index, ordered index, edges, reverse edges, text postings) are
hidden with the tile they came from, so filters and facets always agree with the layered tiles.

## Case by case

| | Overlay does | alizarin | RM stack | Same? |
|---|---|---|---|---|
| a | sets a single-valued field in a top-level cardinality-1 nodegroup the base also holds (same tile id, or another) | overlay's tile only; the base tile's other fields are not inherited | the same | **yes** |
| a′ | restates a cardinality-1 nodegroup nested under *one* tile of a cardinality-n parent | replaces the child under that parent; children under other parents stay | the overlay's child is the only one left for the resource | **no** |
| a″ | overrides a cardinality-1 tile, under another tile id, that has child tiles below | children re-parented onto the overlay's tile | children kept, still naming the base tile (now absent) as parent | values yes, `parenttile_id` **no** |
| b | adds a tile (new tile id) to a cardinality-n nodegroup | both tiles: the list grows | overlay's tile only: the list is replaced | **no** |
| b′ | writes a cardinality-n tile under the base's tile id | overlay's tile only (and a warning: almost always a missing namespace) | overlay's tile only | yes |
| c | changes a concept-list / resource-instance-list value inside one tile | overlay's list; values are never merged within a tile | the same | **yes** |
| d | holds only a nodegroup the base lacks | union of both layers' nodegroups | the same | **yes** (but see "A reader fault" below) |
| e | (derived stores for all of the above) | n/a | agree with the RM tiles in every case | n/a |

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

The free function `ros_madair_duck::hydrate_layers` is the exception inside RM: it gathers each
layer's tiles separately and composes them with alizarin's own two primitives, so the *tree* it
renders for Ferrymen shows both enemies while every *query* over the same stack sees one. A
consumer that both queries a stack and renders with `hydrate_layers` will see that disagreement
in exactly cases a′ and b.

## What a publisher must do to get alizarin's result

Any one of:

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

## What a read-side "append" mode would cost

Not built, and not proposed. To make a stack answer as alizarin for case b the reader would
shadow a cardinality-n nodegroup by `(resource_id, tileid)` instead of
`(resource_id, nodegroup_id)`, in the `tiles` view and in every store derived from tiles:
`concept_index` and `ordered_index` (they carry `tile_id`), `edges` and `edges_rev` (they carry
`src_tile`), and the text postings, which are per `(term, resource, field)` with no tile id and
would need one added (a schema change to `text_*.parquet`) or the lower layer's postings would
be all-or-nothing. The reader would also have to know each nodegroup's cardinality, and for a′
its parent, when it builds the views; today it opens a stack with no graph. That means either a
graph argument to every layered opener or a per-nodegroup cardinality list written into the
head (a manifest or sidecar addition, and with it a `FORMAT_VERSION` decision, since a reader
that ignored the list would silently compose the old way). The anti-join key would no longer be
the tiles' clustering-friendly pair, so the layered scan costs measured in `facets.md` would
need re-measuring. And a clearing overlay (a tile re-emitted with a value removed) would stop
hiding the lower value unless it reused the lower tile's id, which is the opposite of what the
tile-namespace rule asks publishers to do.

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
