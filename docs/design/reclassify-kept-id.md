# Reclassifying a record that keeps its id: what a stack does today

*2026-12-03. A spike, for decision 2 of `schema-realignment.md`. **Nothing here is built.** What
was RUN is in `crates/ros-madair-mcp/tests/reclassify_kept_id.rs` (9 tests; the printed
observations are the `SPIKE|` lines of `$RM_BENCH_DATA/reclassify-kept-id/spike.log`), on
`feat/multihop` `e2af18f`, alizarin-core `=2.0.0-alpha.153`, format 8. Everything else was read in
the code or is reasoning, and says so.*

> **Since this note (2026-12-03, later the same day): the tier leak is closed**, by the owner's
> rule "cut the excluded values, not the whole record", which is NOT the rule this note
> recommended under "The tier" below. See [`tier-cut-by-values.md`](tier-cut-by-values.md). The
> three `k6` rows of the table and "The tier" paragraph describe the stack BEFORE that change;
> the `k6` test now pins what it does after. Everything else here stands.

Fixture: `support/structured_world.rs`. The published kind is `NPC`, the new kind `Place`.
Brother Alder (ties, a standing, a home) is reclassified as a Place; Hollowmere (a Place with a
polygon) as an NPC, for the map grid. "The three readers" are `ros-madair-duck`, the compiler's
layered views and SQL on a bare DuckDB connection (as the browser runs them; no tier, no text
view there), and the MCP tools. The overlays were made two ways, named per row: **emitter**
(business data handed to `ros_madair_emit`) and **journal** (a memory directory's
`journal.jsonl` written by hand and replayed by the server, since `remember` cannot say "a fact
of model B on a record of model A").

## Short answer

- **A record of the layer's own: a kept id works today**, with no reader or format change, if
  the layer retracts every fact under the old kind and restates under the new one in one step.
- **A published record: it does not work today, and no data a layer can write makes it work.**
  The record becomes two kinds at once. Empty tiles hide the old values and still leave the
  record listed under the old model, on the map, and as empty shells. It needs one rule in the
  readers. The rule was prototyped in test SQL (`k9`) and needs no change to the data files.
- **A record another layer also wrote to:** as a published record, plus one more fault: the kind
  follows the order of the layers, and any layer that merely adds a fact flips it back.

The fact that shapes all of it: **"the record's model" is decided three different ways today**,
and they only ever agreed because no record had two kinds.

| Where | How the model is decided | Used by |
|---|---|---|
| the composed entry row | the topmost layer's row wins whole | `get`, `find`, `scene`, counts, the model facet |
| the tiles | a record is "of model M" if it has any tile in one of M's field groups | every query's "all records of M", `not`, `missing`, the count `query` returns |
| each layer's own filing | the model the layer that wrote the row filed the record under | text postings (`graph_id` column), the tier's link cut and `get` refusal (any layer's entry row) |

## What was run

| Tried (route) | Result | Test |
|---|---|---|
| Own record, old-kind facts forgotten and a new-kind fact added under the same id (journal) | Nothing objects. One entry row. Place in all three readers; not among NPC; a link to it through an NPC-only field still resolves and names it | `k1` |
| The same, old-kind facts left live (journal) | Nothing objects. ONE layer holds TWO entry rows for the id; counted under both models; duck reports NPC, the bare connection both | `k1` |
| Then `remember` a new NPC of that name (the real tool, dry run) | Accepted, with the SAME id and model NPC: ids are `uuid5(layer, model + name)`, so the old kind comes back under the kept id | `k1` |
| Published record, overlay row + tiles under the new kind (emitter; contributing and edit alike) | Model: Place in all three. Among "all NPC" AND "all Place" in both SQL readers and `query` (count 5), while entry-table counts and the model facet say 4 and 3; `find … model npc` finds nothing. Old values still answer NPC queries (`standing is Trusted`) and facets; `get` shows the Place fields only and says nothing of NPC. duck `resource_tiles`: all 9 tiles; `hydrate` shows whichever half the graph it is given describes | `k2` |
| Text | A base posting is found under the model its own layer filed the record as: Hollowmere's base status under Place, not under NPC (duck) | `k2` |
| An empty tile under each base tile id (emitter; contributing and edit alike) | Hidden in both SQL readers and MCP: the values, edges, reverse edges, concept index, ordered index, text postings, `bbox`. NOT hidden: the record is still among "all NPC" and matches `missing standing` (the empty tile is a tile of that group); the grid still finds the base polygon (1,369 cells kept); tiles read back as 6 empty shells | `k3` |
| A base link TO the record through a field that allows only the old kind | Kept everywhere: `cited_by`, `has_link`, the link facet, `get`. `scene` names the target with its new model. A NEW such link is refused by `remember` ("links to NPC records"); a link the new kind allows is accepted | `k4` |
| Links FROM the record under old-kind fields | Left: still queryable, but `scene` of the record shows none. With empty tiles: gone. Never dangling | `k4` |
| Hop "NPC tied to an NPC" | Still matches through the reclassified target while it has any NPC tile, empty or not; with empty tiles a hop that asks a value of it stops matching | `k4` |
| Another memory layer with facts under the old kind, both orders (journal + the real tool) | The TOP layer's entry row decides: `[base, Bo, Ann]` Place, `[base, Ann, Bo]` NPC. Bo's facts stay queryable in all four stacks (Ann's empty tiles sit under the base's tile ids, not Bo's). Provenance: only the top kind's facts are listed; no `not_shown`, no word that another layer holds facts under another kind. With Ann's empty tiles and Bo on top, `get` prints the shells (`"home_group": [{}]`) | `k5` |
| Tier, full base under a tiered head, record moved OUT of the excluded model (emitter; duck and MCP) | `get` still refused (some layer files the id under the excluded model). `find`, `scene` and `query` on the visible model now name it: its id, name and new kind. No base value of the excluded kind came out | `k6` |
| Tier, record moved INTO the excluded model | `get` refused, `find` empty, base links to it cut; `query` on the model it was published under still lists it by name. A text search of the visible model for an excluded-kind base value: 0 | `k6` |
| Tier, tiered head alone under the overlay | A record the base does not carry appears whole under the new kind (the overlay's own content). A visible base record moved into the excluded model: as the row above | `k6` |
| Round trip: reclassified with empty tiles (journal), then `forget` (the real tool) | Forgetting the stand-ins brings the old values back; forgetting the rest leaves no layer. `get`, both listings, a concept query and the link to it equal the base's. The owner's history keeps every retracted fact, filed as Place, with the reason | `k7` |
| alizarin `compose_resource_across_layers`, base (NPC) and overlay (Place), in both orders, with the NPC graph, the Place graph and a `LayeredGraph` of the two (that one strict) | Never refuses. Header and `graph_id` of whichever is first; all 9 tiles of both kinds; no warning about the kind (only "duplicate tile id" for the empty tiles) | `k8` |
| `hydrate_layers` with `LayeredGraph(NPC, [Place])` | Renders the NPC half without its `label_group` (both models have a group of that alias; the cause was not looked into) | `k8` |
| PROTOTYPE, test SQL only: rows a layer filed under model M are not shown for a record whose composed entry row names another model | With the plain overlay and no empty tiles: gone from "all NPC", from every NPC condition, from the grid; Place conditions answer; the base link to the record stays; without the overlay the base is whole. With Bo's layer: whole under whichever kind the top row names, in both orders | `k9` |

## Which of the two statements is true

Both, about different things.

- `mcp-remember.md` is right that an empty tile under a base tile's id hides that tile with no
  tombstone and no format change, **for the tile's values and every store derived from them**,
  in a contributing and in an edit overlay alike.
- `schema-realignment.md` is right that a layer cannot remove a lower layer's tiles: the empty
  tile is itself a tile of the old model's field group, so **the record stays a member of the
  old model**; the **grid** is composed by record, not by tile, so the base's cells stay unless
  the overlay has a geometry of its own for the record; and the empty tiles are **handed back**
  by `resource_tiles`, `hydrate` and `get`. An empty tile also hides only the tile ids its
  writer knew: another layer's facts under the old kind are untouched.

So empty tiles are not a route to reclassification. They are also the wrong tool on other
grounds: one per base tile, restated by hand, and stale as soon as the base adds a tile.

## What a kept id needs

**Where the kind is decided.** Today the topmost entry row wins. That is not acceptable as the
rule, for a reason beyond order: every memory layer restates the entry row of each record it
touches (the lost-geometry fix), with the model it saw when it first touched the record. A row
is therefore a copy, not a statement, and a layer stacked above that merely added a fact undoes
the reclassification (`k5`). The alternative: **the kind is the lowest layer's, unless a layer
DECLARES another; among declaring layers the topmost wins.** Order then matters only between two
layers that both reclassify the same record, as it does for any single-valued fact. The
declaration needs a carrier in the layer (below).

**Values under the former kind.** They cannot be deleted and should not be: undoing must bring
them back (`k7`). Recommended: **not shown and not queryable while the record is of another
kind**, by the reader rule of `k9`, and listed on request as "from its former kind" (the switch
that shows retracted facts). Keeping them visible is today's `k2`: a record that answers as two
things at once.

**Links.** Inbound links are what a kept id buys: they keep resolving with no old-to-new row
(`k1`, `k4`). What is missing is saying so: a link whose field does not allow the target's kind
should be shown with a remark, not dropped (the open question of the staged plan). The record's
own links under old-kind fields go with the old kind's values; `carry` re-states the ones the new
kind has a field for. A hop that names the old model stops matching through the record once the
rule is in.

**The tier.** *(Superseded: the owner chose the other rule, built in
[`tier-cut-by-values.md`](tier-cut-by-values.md). What follows is the recommendation as it was
made.)* Today the three meanings above give three answers (`k6`). One rule is needed: **a
record is cut for a tier if ANY layer of the stack files it under an excluded model.** The link
cut and `get` already do this; `find`, `scene`, `Session::entries` and the listing `query` returns
do not. With it, reclassifying cannot move a record out from under an exclusion while the stack
still holds the excluded filing, and moving a record into an excluded model hides it whole for
that tier. Reasoning, not run: under a tier `remember` cannot name an excluded record (it is
denied, or absent from a tiered head) and must refuse `reclassify` into an excluded model as an
unknown model, so a tiered writer can do neither; both cases arise only when a wider-tier writer's
layer is stacked for a narrower-tier reader, which is the existing gap that a memory layer is
never emitted with a tier.

**Provenance.** Nothing says it today. Needed on the record in `get`, `scene` and `find`: its
kind, the layer that declared it, what it was published as, when and why ("a Place in
Ann@1a2b3c4d, published as an NPC; because …"); and, where another layer holds facts under the
former kind, a line like `not_shown` naming the layer, the kind and the fields.

| | Works today | Needs code | Needs an on-disk change |
|---|---|---|---|
| Own record | stores and readers (`k1`) | the `reclassify` operation in `memory.rs`; a guard so a new record cannot land on a kept id under its old model | none (the retracted facts already carry their model in `memory_facts.parquet`) |
| Published record | inbound links; the round trip | the reader rule in `ros_madair_compile::layering` (both readers), in duck's in-memory compose (`resource_tiles`, `hydrate`, `hydrate_layers`), the text view, the grid; the tier rule; provenance | none for the data files (they are one per model already). A carrier for the declaration, and a mark by which a reader without the rule refuses the layer |
| Shared record | nothing more | the declared-kind rule; the `not_shown` line | the same carrier |

**The refusal.** A reader without the rule shows the two-kinds record of `k2` and says nothing.
By the owner's decision 5 (a layer that changes the schema may simply be refused by a reader
that cannot apply it, provided the refusal says why) a reclassifying layer should carry a mark
such a reader trips on. `FORMAT_VERSION` is 8; a manifest key inside 8 or a bump is the same
call as for the schema log, and the declaration can ride in that log. Not run: an older reader.

## The cases to treat differently

1. **A record of the layer's own.** One journal line; old-kind facts retracted with the reason,
   new-kind facts written, same id. Clean in every reader today. The layer's own links to it are
   re-validated, not re-pointed.
2. **A published record.** The layer can only add: an entry row, new-kind tiles, the
   declaration. Everything else is the reader rule. Until that is built it should be refused,
   not approximated with empty tiles.
3. **A record another layer also wrote to.** That layer's server never sees the reclassifying
   layer (each memory server stacks the base and its own layer), so it goes on writing facts
   under the old kind. A reader of both must be told; nothing can stop it.

## Recommendation for stage 2

Split it.

- **2a, about 4 to 5 days: `reclassify` for records of the layer's own**, with a kept id: the
  journal line (`from`, `to`, `carried`, `left_behind`, `because`), `carry`, the id guard, the
  cross-model duplicate refusal offering it, `get` saying what the record was and why. No reader
  change, no format change. A published record is refused with the reason.
- **2b, about 2 weeks, after the decisions below: published and shared records.** The reader
  rule, the declaration and its carrier, the refusal mark, the tier rule, provenance, absence
  tests. It belongs with stage 5 (the schema log in the signed head), which has the same
  carrier and the same refusal.

A kept id for published records is not a large format change, but it is a change to every read
path of two readers and the MCP server. The smallest honest step is 2a now and 2b with stage 5.

**For the owner to decide**

1. The kind when layers disagree: the top entry row (today; order-dependent, undone by any
   layer that restates), or a declared kind (recommended).
2. Former-kind values: hidden and shown on request (recommended), or kept in view.
3. A base link through a field that does not allow the new kind: kept with a remark
   (recommended), or hidden.
4. Whether a reader that cannot apply the rule must refuse the layer, and if so a manifest key
   in format 8 or a bump.
5. The tier: "cut if any layer files it under an excluded model" everywhere, accepting that a
   stacked layer can thereby hide a visible record from a tiered reader. **Decided 2026-12-03:
   no. Cut the excluded values, not the record** ([`tier-cut-by-values.md`](tier-cut-by-values.md);
   the link cut alone still follows "any layer", provisionally).
6. Whether 2a ships alone.

**What I am least sure of**

1. **That "one file per model" is a safe thing for the reader rule to lean on.** It held for
   every head here, and text postings carry their model as a column. Not checked: a head
   emitted with `--partition-by-nodegroup`, an offline slice, a stack opened over HTTP, the
   browser's `LayerStack`. If it does not hold there, the rule needs the model on the rows,
   which is an on-disk change.
2. **The cost of the rule.** An anti-join on a small set, like the existing ones; not measured.
3. **duck's layer-by-layer read** for a stack with a contributing layer was not prototyped;
   `k9` ran on the bare connection only.
4. **Consumers that compose with alizarin before emitting** get a two-kinds record from
   `compose_resource_across_layers` (`k8`). alizarin's registry and indexes take a resource's
   one `graph_id` from its header (read). Whether alizarin should learn the rule is not settled
   here.
5. **Whether other agents' facts under a former kind should be hidden at all**, or shown with
   the remark.

Not run: the browser package itself; text on the bare connection; `remember` under a tier;
signed layers under a strict policy; an old reader against a marked layer; a real agent.
