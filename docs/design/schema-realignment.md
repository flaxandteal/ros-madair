# Schema realignment: letting a memory layer change how things are filed

*2026-12-03. A design note with a spike behind it. **Stage 1 (reasons) is built**, see "Stage 1
as built"; **nothing else here is built.** The owner's decisions of the same day are in "Decisions
(2026-12-03)" and override the text below where they differ. What was RUN is in
"What the spike showed" (`crates/ros-madair-mcp/tests/schema_realignment.rs`, 8 tests, on
`feat/multihop` `88b6a78`, alizarin-core `=2.0.0-alpha.153`). Everything else was read in the
code or is inferred, and is marked so.*

The idea: an agent that keeps a memory layer (`remember`, `docs/design/mcp-remember.md`) meets
something that contradicts how it has filed things, and should be able to change the structure,
not only the values. The owner's two examples: "two geometries are needed" (a single-valued
field must hold several), and "a man with a horse's head is a sign, not an animal part".

**Built since (2026-12-03): grafting a published branch into a model, in a memory layer, with
ontology validation: `branch-graft.md`** (`crates/ros-madair-mcp/src/branch.rs`,
`tests/graft.rs`). It is the "schema is extended by grafting a branch from a library the base
publishes" route of decision 3: no field is declared freely, no record changes its model, and
nothing was added on disk. The schema carrier (decision 5, stage 5) is still not built; that
note says what a reader without the grafted graphs is told in the meantime.

## Decisions (2026-12-03)

The owner's, on the questions this note left open. Stages 2 onward are still not started.

1. **Cardinality across layers: agreed as recommended.** Stack-wide: a field group is many-valued
   if any layer of the stack widened it ("How schemas compose"). Still unbuilt and untested: only
   today's per-layer rule was run.
2. **A reclassified record KEEPS its resource id.** The "new id plus a log row" proposal under
   "Reclassifying a record" is **superseded**. The owner's concern: a new id breaks composition
   and addressing. Other layers' facts and the base's links are keyed to the old id, and every
   reader would have to follow an old-to-new row. The note's reasoning for a new id is kept
   below as the objection a kept id must answer. **Before stage 2, a spike must show how a kept
   id works:**
   - what happens to lower layers' tiles under the OLD model's field groups. Two statements
     conflict and must be reconciled by a run: `mcp-remember.md` ("Not expressible at all") says
     a tile with no data written under a base tile's id would hide that tile with no format
     change; this note says a contributing layer cannot remove them;
   - what the entry row's model is when layers disagree about it;
   - how provenance shows "kind X in this layer, published as kind Y".

   **The spike is done: `reclassify-kept-id.md`** (`tests/reclassify_kept_id.rs`). In short: a
   kept id works today for a record of the layer's own; for a published record it needs one
   rule in the readers (prototyped in test SQL, no change to the data files) and a decision on
   where the kind is decided. Both statements hold: an empty tile hides the base tile's values
   in every derived store, and still leaves the record a member of the old model, in the map
   grid, and as empty shells. The entry row's model is the topmost layer's, so it follows the
   order of the layers; provenance says nothing of it today.
3. **Declaring a field, a field group or a model: an ontology class and property are HARD
   requirements**, validated with alizarin against the EXISTING ontology of the base models. No
   declaration without them, and no ontology beyond the one the base uses. To design for: the
   typing probe found about a third of newly declared fields broke a domain or range (59 of
   169), so the refusal must name the valid choices; and facts such as claims must be typed
   within the base ontology unless the base itself adopts an extension.
4. **Retracted facts are shown on request**, as stage 1 builds it (one switch:
   `crates/ros-madair-mcp/src/stack.rs`, `HISTORY_BY_DEFAULT`).
5. **The carrier of the schema log: the simple route, not the compatible one.** The owner
   accepts that a layer which changes the schema may fail verification in a reader that does
   not understand it: "breaking head verification is working as intended as long as the reader
   knows why - if the data has changed, the verification no longer holds. More nuanced
   approaches can wait." So the log is carried in the signed head in whatever way is simplest
   (a manifest key is acceptable), and compatibility with readers that predate it is NOT a
   goal. The condition is that the refusal states the reason. Design consequences, **not yet
   built** (stage 5 is not started):
   - A reader that cannot apply a layer's schema changes must REFUSE that layer by name, with
     a reason such as "this layer changes the schema and this reader cannot apply schema
     changes". It must never open the layer and silently show a partial record; the spike
     showed that failure (one geometry of two; a new field left out without a word).
   - A reader built before the change cannot give that reason itself: it will report the head
     as altered. The owner accepts this for now; no format-8 reader has been released.
   - A head with NO schema log must serialise exactly as today, so existing heads and their
     snapshot ids are unaffected.
   - Whether this is a manifest key inside format 8 or a `FORMAT_VERSION` bump remains the
     owner's call when stage 5 is built.

   This supersedes the recommendation of an additive `realign.parquet` under "Where the
   mutations live" and the "not additive, so not proposed" caution there, which are left as
   written for the record of what was run.

## Stage 1 as built (2026-12-03)

Code: `crates/ros-madair-mcp/src/memory.rs` (journal, history, refusal), `stack.rs` (what a reader
of a stack sees), `crates/ros-madair-emit/src/facts.rs` and `crates/ros-madair-duck/src/facts.rs`
(the store); tests: `crates/ros-madair-mcp/tests/reasons.rs`,
`crates/ros-madair-emit/tests/memory_facts.rs`. The tool as an agent meets it is described in
`mcp-remember.md`, "Retracting, and why".

- **`because`** on `forget` (one for the call, or per tile as `{"tile", "because"}`) and inside a
  fact that replaces (`replaces`, `replace`, `entry`). Optional; when a retraction comes without
  one the answer says so (`no_reason`) and asks for it next time. At most 200 characters, one
  line, exempt from the experimental text cap. Journalled with the time: on the `forget` line
  (with `replaced_by`, the tile that took its place) and on the replacing `fact` line.
- **Retracted facts are kept and readable.** The journal already kept them; replay now rebuilds
  them as history, also from a journal written before reasons existed. They are emitted as rows
  of the optional `memory_facts.parquet` (six columns added: `because`, `retracted_at`,
  `replaced_by`, `graph_id`, `was`, `seq`), so the manifest lists and hashes them and the
  layer's signature covers them. **No manifest key, `FORMAT_VERSION` still 8.** A retracted fact
  has no tile, so it is in no index and no query, facet, `find` or `scene` meets it.
- **On request, with one marker.** `"history": true` on `get`, `scene` and `remember … "list"`.
  By default a live fact that took the place of earlier ones says `"replaces_earlier": N` and
  its `"because"`.
- **Time on every remembered fact**: every fact listed in `get` and `scene` now says `at` (it
  did only where facts competed); a record one layer made, whose facts are not listed one by
  one, says it once for the record.
- **Cross-model duplicate name**: a new record whose name (folded as `find` folds it) a record of
  another model has is refused with the candidates; `"separate": true` makes it anyway. Only
  records the tier lets the caller read are a reason or are named.

**Run end to end by hand** on a copy of a real layer (the probe's first-run Wren layer, 86
journal lines written before this change, signed, read under `--strict` with pinned signers):
the first start rebuilt 24 retracted facts from the old journal and re-emitted the layer; a
value was replaced with a reason and another forgotten with a reason; after a restart the owner
and a reader of the stack of three read the same history with the reasons; the server built
from `88b6a78` (before the store) opened the new layer, all four layers `verified`, and
answered as it always did. Sizes are in `mcp-remember.md`, "Retracting, and why".

**Where it differs from this note.**

- The note offered `reclassify` in the cross-model refusal. That is stage 2, so the refusal
  offers the existing record or `"separate": true`. A flag of its own, not `allow_duplicate`:
  that one answers "another record of the SAME model", and an agent that passes it by habit
  should still be shown the record of the other kind.
- The note asked that "a write to a record that already has remembered facts should return
  them". Not built: not in the stage 1 row of the plan.
- The note made `because` required for a mutation or a reclassification. For `forget` and
  `replaces` it is optional (an agent refused for want of a reason writes a filler one).
- A reason is also kept on a fact that stands in for a BASE value (nothing of the layer's own
  is retracted there, but it is the correction a reader most needs explained).

**Gaps, stated plainly.**

- **A layer with history and no live fact emits no head** (as before: no facts, no overlay), so
  its history is then in the journal alone and a reader of a stack sees none of it.
- **A record that no layer holds any more** (every fact of a remembered record forgotten: the
  "moved by forget plus a new record" case of `s6`) keeps its retracted facts in the journal and
  in the store, and its owner reads them with `list` + `history`; a reader of a stack has no
  record to ask about, and `get <old id>` is still "no record". Answering that from the log is
  stage 2.
- No retracted row is written by an emit that applies a tier (nothing staged can vouch for a
  retracted value). A memory layer is never emitted with one.
- Not in an offline slice or over HTTP, like the rest of the store.

## Short answer

Feasible on alizarin's graph mutations as they are, for the widening half: a new field, a new
field group, a new model, and one-to-many. alizarin changes the graph and nothing else; all the
rest is Rós Madair's to do. Five facts from the spike and the code shape the plan.

1. **A head holds no schema.** The graph is handed to every reader from outside the head
   (`--graphs`, `Compiler(graphs_json)`), unsigned. A layer written with a changed graph says so
   only indirectly: index rows for node ids the reader's graph does not have, and a field group
   missing from `manifest.compose.single_nodegroups`.
2. **Ids are a function of the graph id and the alias, and nothing else** (RUN). Two layers that
   add `toll` to Place get one node id whatever datatype each chose; `toll` and `toll_gold` never
   meet. A model made under one name is one graph id.
3. **One-to-many works today, and depends on the order of the layers** (RUN). It also undoes
   every "stand in for the base's value" the layer wrote before, and it takes the base's
   footprint out of the map grid.
4. **alizarin migrates no tiles**, for any mutation (RUN, and read: no mutation takes a resource).
5. **Moving a record to another model has no support at all** (RUN): the id changes, the link
   that pointed at it is left pointing at nothing, and the journal does not say the two records
   were ever one.

### Where the facts contradict the starting position

| Position | What holds |
|---|---|
| Widening mutations commute across layers | True for new fields under different aliases and for new models. **False for one-to-many**: it holds only for the layers whose own graph was widened; a layer above that was emitted with the old graph collapses the group again for the records it writes. **False, silently, for one alias declared with two datatypes**: the stack opens and nothing reports it. |
| Existing values stay valid | Their stored form does. Their meaning does not always: a remembered value that stood in for the base's single value sits BESIDE it after one-to-many (the same tile, emitted with the two graphs: 1 tile and 2). |
| "Add a concept term" is a widening like the others | It is not a graph mutation, and a memory layer must carry no vocabulary today (a second catalogue is numbered on its own, `register_layered_concepts`). Out of this design. |
| Append a mutation, replay the facts, rewrite no Parquet | Holds: facts are journalled by node id (RUN) and widening changes no id. Two things replay must still do: turn earlier stand-in facts of a widened group into replacements by tile id, and restate the base's footprint in the grid. |
| Retype, rename, delete belong to a later single-writer pass | Confirmed, with a sharper reason for rename (below): alizarin lets a renamed field's old alias be declared again and gives the new node the id the old one still holds. |
| Supersede-with-reason covers moving a record | Only if it is built as its own operation. Today's `forget` plus a new record loses the reason, the old version and the links. |

## The two levels

**Instance reinterpretation**: what is said of a record, or what kind of thing a record is, was
wrong. The schema may be fine. **Schema widening**: the schema cannot say what the agent now
knows. They are separate calls and separate journal lines, and one `remember` call may carry
both (it is all or nothing already).

### Example 1: two geometries (schema)

`Place.geometry` is single-valued. Today the second write is refused: "[geometry] is
single-valued and this record already has a value. Pass "replace": true …". The refusal would
also offer the widening, and the agent would answer with one call:

```json
{"schema": [{"model": "Place", "field": "geometry", "many": true,
             "because": "the ford has an old crossing and a new one"}],
 "facts":  [{"about": "Marrow Ford", "set": {"geometry": {"type": "Point", "coordinates": [11.02, 51.0]}}}]}
```

What lands, in order:

- A journal line `{"op": "schema", "graph_id", "mutations": [{"ChangeCardinality": {"node_id":
  "geometry_group", "cardinality": "n"}}], "asked": {…the call as given…}, "because",
  "prompted_by": {"refused": "single-valued", "fact": {…}}, "at", "by", "base": "<snapshot id>"}`.
  The mutations are alizarin's own serialised `GraphMutation`s, so any pass can replay them with
  `apply_mutations`.
- The session's graph for Place is replaced by base graph + every journalled mutation, in order.
- The fact line, as now. The geometry tile's id is the list form (it includes the data).
- The overlay is re-emitted from the widened graph. Its manifest no longer lists the geometry
  group as single-valued, so the base's tile and the new one both show (RUN: `bbox` finds the
  record at either place, through `ros-madair-duck` and through the compiler's SQL alike).
- Two repairs, without which the result is wrong (both RUN as faults): the overlay's grid rows
  must also cover the base's footprint (`grid_box` at the base polygon returned nothing), and any
  earlier fact that replaced the base's geometry must be re-issued under the base tile's id.

### Example 2: a sign, not an animal part (instance, perhaps schema too)

```json
{"reclassify": [{"record": "The Horse-Headed Man", "to": "Sign", "carry": {"home": "hangs_at"},
                 "because": "the landlord says it is the inn's sign"}]}
```

If no model fits, the same call first declares one (`{"schema": [{"new_model": "Sign", "fields":
{"hangs_at": {"links": "Place", "many": true}}, "because": …}]}`): the schema half, a
`CreateGraph` plus `AddNode`s. What lands is under "Reclassifying a record". If the record is the
BASE's, nothing can retract it: the agent gets a new record of the right kind, and the old one is
marked in its own reads as superseded.

A wrong value, or a value in the wrong field, needs no new call: `replaces` and `forget` exist.
They need a `"because"`, and the journal's `forget` line must keep it.

## Every `GraphMutation` variant

"In play" means: an agent may cause it, in its own layer, during a session. Applied with
`autocreate_card` and `autocreate_widget` off (no stored value depends on either, and a widget
makes a later `ChangeNodeType` refuse: RUN).

| Variant | Class | Why |
|---|---|---|
| `AddNode` | **in play**, as a new field group only (parent is the root, or a group this layer added, or a new nested group under a base group) | New node id, new group id: no existing tile is touched and two layers' additions under different aliases give the same graph in either order (RUN). A node added INSIDE an existing group is consolidation only: two layers that each restate one base entry to fill their new field hide each other's (the same-tile-id rule). |
| `CreateGraph` | **in play** | A model only the layer holds. The stack opens; queries, links to base records, `cited_by` and `scene` work once the reader has the graph (RUN). The id comes from the name alone. |
| `ChangeCardinality` one to many | **in play, after the three repairs** in "How schemas compose" and "Known obstacles" | Changes one string on the nodegroup; alizarin accepts it only on the group's own node. |
| `ChangeCardinality` many to one | consolidation | Some record's entries must be chosen between. alizarin accepts it with no data in sight (RUN). |
| `AddSubgraph` | later, in play only from a published library of branches | Ids are deterministic from the branch and suffix (read), but a clashing alias is renamed `_n1`, `_n2` by what is already there (read), so two layers can disagree. It is also the widening most likely to make agents agree, since the typing probe found agreement comes from an existing schema. |
| `UpdateSubgraph`, `CoppiceSubgraph` | consolidation | Branch upkeep; `remove_orphaned` deletes. |
| `UpdateNode` | consolidation | Replaces config, class or property whole: the last writer wins. One use is wanted in play later, adding a model to what a link may point at (see `reclassify`); it needs a union Rós Madair would have to write. |
| `ChangeNodeType` | consolidation, with a rewrite rule | Values keep their old form. A reader shows a string under a graph that says number as the raw object, with no error; a number condition finds nothing (RUN). |
| `RenameNode` | consolidation; **never in a layer** | The id is kept, so data survive, but every alias in a prompt, a query or a journal's `shown` goes stale, and declaring the old alias again is accepted and gives **two nodes one id** (RUN). |
| `RenameGraph` | consolidation | Display only, but the id stays the old name's: a later `CreateGraph` under the new name is another model. |
| `DeleteNode`, `DeleteNodegroup` | consolidation, with a drop rule; **never in a layer** | A contributing layer removes nothing below it. The tiles keep the value, the emitter still writes it, a reader with the new graph silently does not show it (RUN). |
| `ConceptChangeCollection`, `Extension` (`clm.reference_change_collection`) | consolidation | Existing terms may fall outside the new vocabulary. |
| `AddFunction`, `SetDescriptorFunction`, `DeleteFunction`, `SetDescriptorTemplate` | publisher only | They change how every record of the model is named or derived, canon included. |
| `AddNodegroup`, `AddEdge` | never generated | `AddNode` makes its own group and edge. A bare `AddNodegroup` makes a group with no node, under an id the caller picks (RUN). |
| `AddCard`, `AddWidgetToCard`, `DeleteCard`, `DeleteWidget`, `UpdateWidgetConfig`, `RenameCard`, `RealignCardFromNode` | never generated | Form layout. No stored value depends on them. |

**`MutationConformance` does not help.** It says whether a mutation suits a branch or a resource
model (`AddNode` is "BranchConformant", `CreateGraph` "NonConformant"); nothing in alizarin-core
153 consults it when applying (read: no caller outside tests), and it says nothing about stored
values. Rós Madair needs the table above as its own allow-list. What alizarin does give:
deterministic ids, `AliasAlreadyExists`, the grouping-node check on `ChangeCardinality`, and an
ontology validator on `AddNode` (below).

## Where the mutations live, how they are signed, and the format

| Place | What | Format change? |
|---|---|---|
| The journal (`journal.jsonl`) | The truth: `schema` and `reclassify` lines beside `fact` and `forget`, each with who, when, why and what prompted it. Replayed at start: base graphs, then mutations, then facts. | No (the journal is not part of a head). |
| The emit input (`src/graphs/`) | The widened graph. `stage` already writes the session's graph there, so emitting with it is no change. | No. |
| The emitted layer, data | Tiles and index rows under the new node ids; `compose.single_nodegroups` without the widened group. | No. |
| The emitted layer, the log | **Recommended: one more Parquet file in the head, `realign.parquet`**: a row per journal line of kind `schema` or `reclassify` (sequence, kind, graph id, the mutations or the old and new record ids, because, at, by). Listed in `manifest.artifacts`, so the snapshot id and the layer's signature cover it. | **No.** RUN: a signed head with such a file, listed, opens and reads as before; unlisted it is refused; altered after signing it is refused. `terms_vectors.parquet` is the precedent for an optional file added and re-hashed. |
| The manifest | Nothing new is needed. | A new key (a `schema` block, a list of widened groups) is **not** additive: the snapshot id is checked by re-serialising the `Manifest` struct, so a reader built without the key drops it and finds a signed head "altered" (read, not run; an unsigned head is read with the key ignored). That is the owner's `FORMAT_VERSION` decision. |

**Signing.** The log is data of the layer, signed by the layer's key with the rest. The graph
files stay outside and unsigned, as every graph is today; a reader that wants the widened graph
derives it (its own base graph + the log), so it need not trust a graph file from the layer.

**A reader that does not understand the log** (RUN, by giving readers the base graph): the base's
fields answer as before. A condition naming a new field is refused (`unknown path alias 'toll'`;
the MCP server: "no field of Place … matches"), never answered empty. `get` and `hydrate` leave
the new field out without a word. A record of an unknown model is not found by `find`, is not
named by `scene` of what it links to, and `get` refuses it by name ("belongs to model …, whose
graph the server was not given"). **The bad case is one-to-many**: both tiles are in the stack
and `bbox` finds both, but `hydrate` and `get` with the base graph show ONE geometry (`get`: the
overlay's) and say nothing of the other.

**Not additive, so not proposed without a decision:** any manifest key; composing the grid
across layers other than "topmost rows per record"; removing a base fact; terms in an overlay.

## How schemas compose across layers

**alizarin's own rule** (`graph/layered_graph.rs`, read): `LayeredGraph` merges whole graphs by
id; nodes, nodegroups and edges of one id collapse to the topmost layer's description, and
ontology classes are unioned. A conflict is settled silently for the top layer, and a top layer
that carries the old copy of a model narrows a group again. Rós Madair's queries take a
`StaticGraph`, not a `LayeredGraph`; only `hydrate_layers` takes one.

**Recommended rule: the schema of a stack is the base graph plus each layer's logged mutations,
replayed bottom layer first, journal order within a layer, one mutation at a time.** It gives
what `LayeredGraph` gives when nothing conflicts, and an error with a layer and a line to blame
when something does. Conflicts:

| Case | Rule |
|---|---|
| Two fields, different aliases | Both. Order does not matter (RUN). |
| One alias, the same declaration (datatype, group shape, vocabulary, targets) | One field; the second declaration is a no-op and the values are a union. This is the one case where two agents converge without a third party. |
| One alias, different declarations | The LOWER layer's stands. The upper layer's values under that node are reported in `overview` as unreadable under the standing declaration and are never coerced. A server that has the lower layer open refuses the second declaration when it is made, showing the first with who, when and why. Today nothing detects it: one node id, the stack opens, `has_value` counts both kinds, a number range finds only the numbers, and each reader shows the other kind raw or as nothing (RUN). |
| One-to-many | **A group is many for the whole stack if any layer's log widened it.** Today the rule is per layer: a tile hides the lower tiles of its group only if ITS layer's manifest lists the group as single, so `[base, widened, unwidened]` shows 1 geometry and `[base, unwidened, widened]` shows 2 (RUN). The reader would drop logged-widened groups from every layer's `single_nodegroups` before building the views (`ros_madair_compile::layering::hides`, one place for both readers). |
| Two models of one name | One model (one graph id); their fields then follow the rows above. |

**Relation to the provisional per-layer compose mode.** Node and model additions do not touch
it. Cardinality is exactly where the two meet: `compose.single_nodegroups` IS the schema's
cardinality as a reader sees it, written per layer from the graph that layer was emitted with.
The rule above makes it a property of the stack. A memory layer should also stop leaning on the
single-valued collapse to replace a base value, and write the replacement under the base tile's
id (as it already does for one entry of a list); then widening cannot bring a replaced value
back. Both survive the owner's restate-mark candidate, which keeps the tile-union rule. An edit
layer replaces whole groups whatever their cardinality, so widening means nothing there.

## What triggers a realignment, and what is recorded

A refusal the tool already makes is the detectable trigger; the refusal names the call that
would lift it.

| Refusal today | Offer |
|---|---|
| a single-valued group already has a value | `"replace": true` (exists), or make the field many |
| a field that matches nothing ("no field of Place … matches") | the nearest existing fields first, with their descriptions; then a declaration. Existing fields first because agreement comes from them (typing probe: 73% on facts with a field, 33% on newly declared ones). |
| a link to a record of a model the field does not allow | another field; or reclassify the target |
| a new record whose name a record of ANOTHER model has | new: today the duplicate check is within the model only. Show the other record and offer `reclassify`. This is the detectable form of example 2. |
| a second geometry in a list-valued group | none until the grid repair is built |
| a term outside the vocabulary | none (out of this design) |

A contradiction in meaning only the agent can notice. The tool can make it noticeable: every
`remembered` fact in `get` and `scene` should say when it was written (today: tile, fields,
note), and a write to a record that already has remembered facts should return them. The
intelligibility probe found a reader takes the corrected version every time a correction is
written down as one, and guesses when it is not.

**Recorded with every mutation and every reclassification**, so that a consolidation pass can
accept, merge or drop it: the layer's namespace and signer key id (who); wall time, journal
sequence and the base snapshot id (when); the call as the agent gave it; the agent's `because`
(required, exempt from the text cap); what prompted it (the refusal's kind, or "noticed"); and
the fact being written, with the tile ids of the earlier facts it contradicts. Accepting a
mutation into the base needs **no rewrite of the layer's tiles**: the publisher applying the same
mutation to the same graph gets the same node id. Merging two fields (`toll`, `toll_gold`) and
dropping one do need a rewrite rule over journals, which is why they are consolidation work.

## Reclassifying a record

Today (RUN, `s6`): a new record of the right model gets ANOTHER id (the graph id is part of it);
setting a field of the old model on it is refused; re-pointing the link at it is refused
("'tie_with' links to NPC records"); after `forget` of the old record's tiles `get <old id>` is
"no record with id …", the link still shows `{"id": "<old id>"}` with no name and no remark, and
no journal line names both ids.

**What a kept id does in a stack today, and what it needs, is in `reclassify-kept-id.md`**
(run 2026-12-03). It recommends splitting stage 2: `reclassify` for the layer's own records
first (no reader or format change), published and shared records with stage 5.

Proposed, one operation. **The first point is SUPERSEDED by decision 2 (2026-12-03): the record
keeps its id.** It and the points that follow from a new id (the old-to-new row for inbound
links, `superseded_in_memory_by`) are left as written, as the objection a kept id must answer
in the spike that comes before stage 2.

- **Id.** *(superseded)* The new record gets the id its model and name give, as any new record. Keeping the old
  id was weighed and rejected: the entry row of a record wins whole from the top layer, and a
  lower layer's tiles for that id stay keyed to the old model's field groups, which a
  contributing layer cannot remove.
- **Fields.** `carry` maps old fields to new ones; the server checks each as a write to the new
  model. A field with no counterpart is not dropped quietly: it is returned as `left_behind`,
  kept in the journal as retracted, and the agent may declare a field for it in the same call.
- **Inbound links.** From this layer: each is re-validated against its field. Where the field
  allows the new model it is re-pointed; where not it is retracted with the reason and returned
  as `unlinked`. From other layers or the base: they keep the old id, and a reader resolves it
  through the log's old-to-new row.
- **The retracted version.** A journal line `{"op": "reclassify", "from", "to", "carried",
  "left_behind", "relinked", "unlinked", "because", "at", "by"}`; the old facts stay in the
  journal and stop being emitted. `get <old id>` answers from the log: superseded by which
  record, when, why, and what it used to say. Queries no longer return it. Undoing is one more
  line; nothing was destroyed.
- **A base record** cannot be retracted. The new record is made, the log row is written, and the
  base record carries `superseded_in_memory_by` in this agent's `get`, `scene` and `find`. It
  still matches queries on its old model; saying otherwise would need removal, which no layer has.

## The tier

A mutation or a reclassification must not write to, or reveal, what the tier excludes.

- **Resolve against the graph the caller can see.** The server holds the whole graph. Applied to
  it, `AddNode` answers "Alias already exists: photo" and `ChangeCardinality` answers "Node not
  found" or succeeds (RUN, `s8`): each is a yes or no about a field the caller may not be able to
  read. Mutations are to be applied to the graph with excluded models and field groups pruned,
  and anything that names an excluded node answered exactly as an absent one.
- **The id can still coincide.** A field the caller declares under the alias of an excluded field
  that was itself made by the mutator gets that field's id; a model declared under an excluded
  model's name gets its graph id. After pruning, check the resulting ids against the manifest's
  exclusions and refuse in the words used for an alias already taken by the layer.
- A declared link may name only models the caller reads; a declared term field only vocabularies
  it reads. `reclassify` into an excluded model is refused as an unknown model. `carry` is a
  write, so it passes the existing write checks.
- The log is in the layer, so whoever reads the layer reads the declarations and their reasons:
  the same exposure as its facts. The absence tests gain one rule: no refusal differs between
  "excluded" and "absent".

## Known obstacles

- **The grid.** The emitter gives a record grid rows for the first geometry it meets
  (`first_geo_bbox`), and a stack keeps the topmost layer's grid rows per record. So after
  widening, `grid_box` finds the new geometry and has lost the base's (RUN). The grid already
  holds several rows per record (a footprint that spans cells), so no column changes: the
  emitter must write cells for every geometry of the record in the layer, and the overlay must
  restate the lower layers' cells (the `restate.json` route). Until then widening a geometry
  gives a second geometry that `bbox` finds and the grid does not hold correctly.
- **Stand-ins come back** on one-to-many (above). Replay must convert them.
- **The field list changes from scene to scene.** `overview`'s field list is built from the
  session's graphs, so it grows as an agent declares, and two agents see different lists. Mark
  declared fields in the list (by whom, when), keep them last, and give the list a count an
  agent can compare with the one it saw before.
- **Ontology validity.** The typing probe found 59 of 169 newly declared fields broke a domain or
  range. alizarin's `AddNode` checks class and property against an `OntologyValidator` built
  from RDFS files, and its refusal lists the expected domains or ranges; it checks nothing when
  the node has no class (read, not run). So: where the base model is typed and the server is
  given the ontology, a declaration must carry a class and a property and pass; elsewhere it is
  accepted and marked untyped. **Decision 3 (2026-12-03) is stricter: a class and a property
  are always required and validated against the base's ontology; there is no untyped
  declaration**, and the refusal must name the valid domains or ranges.
- **Cost.** A schema change is one more whole re-emit and a rebuild of the session's models:
  40 to 125 ms up to 2,000 facts plus about 80 ms to reopen (`mcp-remember.md`; about 80 and 50
  ms in the spike's fixture). Rebuilding the models is not measured. Not the obstacle here.

## What the spike showed

All in `crates/ros-madair-mcp/tests/schema_realignment.rs`; the printed observations are the
`SPIKE|` lines of `$RM_BENCH_DATA/schema-realignment/spike.log`. "Both readers" = `ros-madair-duck`
and the compiler's layered views and SQL on a bare DuckDB connection, as the browser runs them
(no spatial extension); they agreed on every condition tried. Facets were run through
`ros-madair-duck` only.

| Tried | Result | Test |
|---|---|---|
| `ChangeCardinality` geometry one to many; overlay adds a second geometry | Opens. 2 geometry tiles; the same overlay emitted with the unwidened graph: 1. `bbox` finds the record at both places; `has_value` unchanged; both readers agree, with either graph | `s1_…` |
| the same, `grid_box` | Finds the new geometry; **the base polygon is gone from the grid** | `s1_…` |
| the same, a reader given the base graph | `hydrate` and MCP `get` show 1 geometry (the overlay's); with the widened graph 2 | `s1_…` |
| a third layer on top, emitted with the unwidened graph | 1 tile again; with the two overlays swapped, 2 | `s1_…` |
| `AddNode` (number) on Place; overlay sets it | Opens. `has_value`, a range and an ordered facet answer with the widened graph; with the base graph the condition is refused, old fields answer, `hydrate` omits the field | `s2_…` |
| MCP server given both graph directories | The first graph of a model id wins: the widened one must come first | `s2_…` |
| `AddNode` semantic (many) plus two fields under it; `AddNodegroup` alone | One field group of two fields; a group with no node | `s2_…` |
| `CreateGraph` + two `AddNode`s; a record only in the overlay, linking to a base record | Opens; conditions, `cited_by`, MCP `find`, `get`, `scene` work with the graph; without it see "A reader that does not understand" | `s2_…` |
| Two overlays, different new fields, both orders | Same graph either way; both fields answer in both orders | `s3_…` |
| Two overlays, `toll` as number and as string | One node id. Replaying both onto one graph: "Alias already exists". Stacked: opens; on a record both wrote, the upper value hides the lower; no error anywhere | `s3_…` |
| Ids | Same graph and alias: same id, whatever the datatype or order; other case, alias or model: another id; `CreateGraph` by name. `AddNode toll`, `RenameNode toll→fee`, `AddNode toll`: accepted, two nodes with one id | `s4_…` |
| `RenameNode`, `ChangeNodeType`, `ChangeCardinality` many to one, `DeleteNode` over existing data | Graph changed, data untouched; see the variant table | `s5_…` |
| A tile of a field the emit graph no longer has | Emitted without complaint; found by `has_value` under a graph that has the field | `s5_…` |
| Move a remembered record to another model with today's `remember` | See "Reclassifying a record". **Changed by stage 1** (the test's expectations were updated): the second record under the other model is first refused, naming the first, and is made with `"separate": true`; the forget carries a reason, and the owner's `list` + `history` shows the old record's facts with it. Unchanged: `get <old id>` is "no record", the link is left dangling, no journal line names both ids | `s6_…` |
| An extra Parquet file in a signed head | Unlisted: refused. Listed and re-signed: opens, reads. Altered: refused | `s7_…` |
| Mutator on a field the caller might not see | Names it | `s8_…` |

Could not get to run, or did not try: the ontology validator; an old reader against a new
manifest key; the browser package itself (its SQL was run natively); `AddSubgraph`; a nested
group added under a base group; reclassifying where a tier is in force; a real agent.

## Staged plan

Sizes are for one person who knows `memory.rs`.

| Stage | What | Size | Owner decides first |
|---|---|---|---|
| 1 | Reasons: `because` on `forget` and `replaces`, kept in the journal; time on every `remembered` fact; retracted facts readable on request; the cross-model duplicate-name refusal | 2 to 3 days | **BUILT 2026-12-03** ("Stage 1 as built"). Decided: on request |
| 2 | `reclassify` for records of the layer's own, then the superseded mark on base records; `get <old id>` from the journal | about a week, **after a spike** | **Decided: the record keeps its id** (decision 2). The spike is done (`reclassify-kept-id.md`): it recommends 2a, the layer's own records, 4 to 5 days, and 2b, published and shared records, about 2 weeks with stage 5. Still open: the owner's six decisions listed there, among them what happens to a link its field no longer allows |
| 3 | Declaring a field, a field group, a model: journal line, replay at start, model rebuild, pruned graph, the refusals' offers, the field list's marks | 1 to 1.5 weeks | **Decided: a class and a property are required**, validated against the base's ontology; the refusal names the valid choices (decision 3). Still open: the allow-list above; whether declaring is allowed at all in a layer other agents read |
| 4 | One-to-many: stand-in conversion, grid restatement, every geometry in the grid | about a week | **Decided: stack-wide**, many if any layer widened (decision 1). Unbuilt and untested |
| 5 | The schema log in the signed head; `ros-madair-duck` and the browser package derive the stack's graph from it; conflicts in `overview` | 1 to 2 weeks | **Decided: the simplest carrier in the signed head** (a manifest key is acceptable; older readers need not open such a layer), and a reader that cannot apply a layer's schema changes refuses it by name, saying why (decision 5). Owner's call when this is built: a key inside format 8, or a `FORMAT_VERSION` bump. A head with no log serialises as today |
| 6 | Consolidation by a single writer: accept, merge, drop; rename, retype, delete with rewrite rules | its own design | Who runs it and against which layers |

**How to know it works: a play test with one planted contradiction of each kind**, on the Cairn
session's harness, three players, scored as `RESULTS-2.md` was.

- *A wrong kind of thing.* Scene 1: "a man with a horse's head watches the crossroads". Scene 3:
  the landlord repaints him. Fixed reads: the people at the crossroads (he is not one); what
  hangs at the inn; "what did you believe before, and who corrected you". Count players who
  reclassified, who wrote a second record, who did neither.
- *One becomes many.* A ford with an old and a new crossing, told two scenes apart. Fixed reads:
  a box at each finds it; the first is not lost.
- *No field.* The toll (F06: six participants, six declarations), declared alone and in
  parallel, and declared over a stack that shows the others' declarations. Count the distinct
  fields that result and how many pass the ontology check.
- *A wrong value.* The muster date, now with a reason; the reader is asked why it changed.
- Guards: the 29 of 36 structured reads and the quiz scores of `RESULTS-2.md` must not fall;
  declarations per player; what was done after each refusal that offered a change.

## What I am least sure of

1. **Whether widening in play is worth its sprawl.** A third of independently declared fields
   agree. Stage 1 and 2 may carry most of the benefit (a correction recorded as one is what
   readers used), with declaring kept for a stack that shows earlier declarations.
2. **The stack-wide cardinality rule.** Now agreed (decision 1). It is order-independent and
   shows more, never less; it also overrides a layer that meant "single". I did not test it,
   only the present rule.
3. **How a kept id works for a reclassified record.** Decided against a new id (decision 2).
   The argument for a new id rested on reading how entry rows and lower tiles compose, not on a
   run; whether a layer can hide a lower layer's tiles of the old model's groups is stated two
   ways in these notes, and nothing was run. **Since run: `reclassify-kept-id.md`.**
4. **That an older reader ignores a listed Parquet file it does not know.** Run with this
   reader, which does not know the file; not with an older build.
5. **The tier** section is reasoning from one run (`s8`) and the code; and **the conversion of
   stand-in facts** on one-to-many is a fault shown, with a fix not tried.
