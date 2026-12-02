# `remember`: a write tool for the MCP server

*2026-12-01. Written as a design before the per-layer composition mode existed; **built the same
day** once it had (`docs/design/layer-composition.md`, "As built"). The first section says what
was built and where it differs from the design below it; the design sections are kept as
written, with the differences marked.*

## As built

Code: `crates/ros-madair-mcp/src/memory.rs`; tests: `tests/memory.rs` and turns 13 to 20 of the
scripted scene (`tests/scene.rs`); measurements: `bench/mcp-scene/results/scene.md`.

**Starting it.** `ros-madair-mcp … --memory <dir> [--memory-key <file>]` (or `RM_MCP_MEMORY`,
`RM_MCP_MEMORY_KEY`). Without `--memory` the server is as before: `remember` is not in the tool
list, the instructions do not mention it, and a call to it is an unknown tool.

**The call.**

```json
{"facts": [
   {"about": "63000000-…-01", "set": {"participants": "Maera Tolland"}, "note": "Ysolde said so"},
   {"about": {"new": {"model": "event", "name": "The Night Crossing"}},
    "set": {"when": "0812-04", "took_place_at": "Marrow Ford", "account": "Three boats, no lamps."}},
   {"about": "61000000-…-05", "set": {"epithet": "Dun the Deep"}, "replaces": "<tile id>"}],
 "forget": ["<tile id>"], "dry_run": false}
```

`set` is always a map (one field is a map of one); fields of several field groups in one fact
become one tile per group. The answer lists, per fact, the record and each tile's id and fields,
then `memory: {facts, ms: {validate, emit, sign?, reload}, unsigned?}`.

**The open questions, answered from the code.**

| Question | Built answer | Consequence here |
|---|---|---|
| Entry rows | the topmost entry row wins, whatever the modes | every fact carries the record's name and description as the stack shows them when it is written, and the overlay restates them; at every start they are re-read from the BASE (the reader is the base alone before the layer is attached). A base rename is picked up at the next start, not before. The entry row's geometry descriptor and render fields are NOT restated, so a base record with remembered facts loses them in this player's view |
| Cardinality 1 under `contribute` | the overlay's tile wins (`compose.single_nodegroups`, from the graph the layer was emitted with) | `"replace": true` exists. A single-valued group is ONE tile, so the group's other fields are copied into the remembered tile as they read at that moment (`carried_over` in the answer); a later base change to those is hidden until the fact is forgotten |
| Same tile id in two layers | the upper replaces | used within the layer only: a tile id is `uuid5(layer namespace, resource + nodegroup [+ data])`, so a repeated fact is a no-op and a single-valued group has one tile however often it is set |
| Derived stores | composed per tile (edges, reverse edges, concept and ordered indexes, text postings by their `tile_id`) | filters, facets, `find` and `scene` agree with `get` on a remembered fact (asserted) |
| Where the mode is declared | `manifest.compose`, written by `emit_parquet_composing(…, ComposeMode::Contribute, …)`; no version bump | the overlay is emitted with it; an untouched base is opened below |
| Nested cardinality-1 groups | composed by a probe at open | not used: `remember` refuses nested field groups |

**Differences from the design below.**

- *Write order.* The design journalled first. As built, the new overlay is emitted (and
  signed) as the next generation, **the stack is opened with it under the server's own policy**,
  and only if that succeeds is the journal appended and `current` switched; the reader just
  opened is the one the session then reads through. A layer the policy will not open (unsigned
  under a strict policy; signed by a key that is not pinned) therefore refuses the WRITE, with
  the reason, and leaves nothing: no journal line, no generation. No policy is relaxed anywhere.
- *`current`* is a small file naming the generation, replaced by rename; not a symlink.
- *The lock* is held for the life of the process; a second server on the same directory is
  refused at start.
- *Ids.* The layer's namespace is made once and kept in `layer.json`, not derived from the
  player's key (a key is optional).
- *Datatypes written:* `string`, `number`, `boolean`, `date`, `edtf`, `reference` (a term of
  the field's vocabulary scope, by id, label or guess), `resource-instance(-list)`. Anything
  else, `concept` / `concept-list` and geometry included, is refused by name: nothing in the
  fixtures stores those, and the tile form was not verified.
- *Base refresh.* Only the names are refreshed, at start; a record that is gone from the base
  keeps its facts under the name last seen, with a warning on stderr. Facts are NOT re-validated
  against a new base (no quarantine).
- *Signer per layer.* Not built. The server opens the stack under the one policy it was given.
  If the player's key is pinned so that the memory layer opens under a strict policy, that key
  is thereby also accepted on a base layer; a deployment that cares must keep the two apart
  itself (see "Signing" below).
- *Shared (party) layers:* not built. One memory directory, one writer.

**Rumour and canon.** Built as the design asked, from the journal (the layer knows its own
tiles): `get` and each `scene` record carry `remembered: {record?: true, facts: [{tile, fields,
note?}]}`; a `scene` link target or source carries `"remembered": "link"` (the link was
remembered) or `"record"` (the record at the other end exists only in memory); a timeline entry
`true` (the date was remembered) or `"record"`; `query` rows and `find` candidates
`"remembered": "record" | "facts"`. Absent key = the base's. `"facts"` on a `query` row or a
`find` candidate says the record carries remembered facts, not that the match rests on one.

**Forgetting.** `forget` and `replaces` take tile ids of the layer's own facts; the journal
gets a `forget` line and the overlay is re-emitted without the tile, which is how a contributing
layer "removes". A tile id that is not the layer's own is refused with the words "a fact of the
base cannot be retracted".

**Cost** (fixture world, one run; `bench/mcp-scene/results/scene.md` has the table). One more
fact costs about 130 ms with an empty layer and about 230 ms with 2,000 facts in it: the
re-emit grows from about 40 to about 125 ms, and reopening the three-layer stack is a flat 75
to 85 ms. The whole-overlay re-emit is therefore not the bottleneck at these sizes; the reopen
and, for facts given by name, the lookups in validation (up to 200 ms for a five-field new
record with three names) are. Reads through a stack with a contributing layer on it are slower
than without (the pack of a place with a remembered event: about 165 ms against 55).

## What exists to build on

- **Overlays are whole heads.** An overlay is an ordinary head emitted from a `data_dir`
  (`graphs/`, `resources/**.json`) and opened above the base (`DuckReader::open_layers`, base
  first). There is no incremental write: the one write path in use today (AonachResponder's
  `v2_emit_overlay`) rebuilds the overlay's business-data JSON, calls
  `ros_madair_emit::emit_parquet` into the head directory, then `sign_head` with a device key.
  `remember` does the same, with a journal as the source of truth.
- **Composition is by `(resource, nodegroup)`** today: the topmost layer holding any tile for
  the pair hides every lower tile for it, and the derived stores (edges, reverse edges, concept
  and ordered indexes, text postings) follow the tiles. The entry table keeps the topmost row
  per resource.
- **The tier cut is unioned over the stack**, and anything addressed to an excluded model or
  nodegroup is refused. `find` and `scene` name nothing a tier excludes
  (`crates/ros-madair-mcp/tests/scene.rs`, `a_players_tier_names_nothing_it_excludes_through_any_tool`).
- **Resolution** of models, fields, concepts and record names, with the rule that nothing
  ambiguous is settled silently, is already there (`resolve`, `entity`).

## What the tool takes (as designed; see "As built" for the shape that shipped)

```json
{ "facts": [
    { "about": "61000000-…-01",
      "field": "lives_in",
      "value": {"link": "62000000-…-03"},
      "note":  "Ysolde said so at the Moot" },
    { "about": {"new": {"model": "event", "name": "The Night Crossing"}},
      "set": { "when": "0812-04", "took_place_at": {"link": "Marrow Ford"},
               "participants": {"link": ["61000000-…-04"]} } }
  ],
  "dry_run": false }
```

- **`facts`**: one or more; a call is all or nothing, and one call is one emit (see cost below).
- **`about`**: a record id; a name, taken only if `find` calls it `unique`; or `{"new": {model,
  name}}` for a record that does not exist. A new record is refused when `find` has an exact
  match for its name in that model (the answer lists it), unless `"allow_duplicate": true`.
- **`field` + `value`**, or **`set`** (several fields of the SAME nodegroup, written as one
  tile: a tile is the unit, so two fields that share a nodegroup must arrive together).
  A field is an alias or a guess, resolved exactly as `get`'s `fields` are.
- **`value`** by the field's datatype: a string; a number; a date (`YYYY`, `YYYY-MM`,
  `YYYY-MM-DD`, or EDTF on an `edtf` field); `{"concept": id-or-guess}`; `{"link": id-or-name}`
  (one or a list). Geometry is not accepted in the first version.
- **`note`**: free text kept in the journal, not in the tile (who said it, when in play).
- **`dry_run`**: validate and resolve, write nothing.

**The answer**: on success `remembered` (per fact: resource id and name, field, the value as
stored, the tile id, `new_record` when one was made), `resolved_as` (every guess, as `query`
gives it), the layer's new `snapshot` and signer, and `source`. If ANY slot of ANY fact is
ambiguous or unmatched the answer is `needs_choice` and **nothing is written**. A write is never
made on a guess the read tools would have asked about, and a name never becomes a link target
or a subject unless it is `unique`.

## Validation

Against the graph, the vocabularies and the stack the player reads through. Each failure is a
refusal naming the fact and the reason; nothing partial is written.

| Check | Refused when |
|---|---|
| subject | the id is not in the stack; its model is excluded by a tier (`denied: model …`, the read wording); the server has no graph for its model |
| field | not a field of the model; a grouping node; in an excluded nodegroup (`denied: … nodegroup … excluded at emit`): a player must not be able to write what it cannot read |
| string / number | wrong JSON type for the datatype |
| date | `ros_madair_handlers::date_bounds` cannot read it. An unreadable date would be stored and then match no date condition and sit under `undated` in every `scene`; it is refused with the reason `unreadable_dates_why` gives |
| concept | not in the field's vocabulary scope. Where the model declares a collection the head lists, only its members; otherwise declared ∪ observed, and the answer says which |
| link | the target is not in the stack, is of an excluded model, or (where the field's config lists target models) is of another model. A bare id seen as `"unreadable": true` in a `scene` is not a valid target (a link into an excluded model is no longer shown at all: the tier cuts it) |
| nodegroup shape | the nodegroup is nested (it needs a parent tile): not in the first version. `set` names fields of different nodegroups |
| cardinality | the nodegroup is cardinality 1 and the player's view already has a tile for it, unless `"replace": true` (see composition) |

## Identity: resource ids and tile ids

Both are UUIDv5, so a repeated call is a no-op and nothing collides with the base:

- layer namespace `L = uuid5(RM_MEMORY_NS, player key id)`;
- a new record: `uuid5(L, graph_id + "/" + folded name)`;
- a tile: `uuid5(L, resource_id + nodegroup_id + canonical JSON of the tile's data)`.

A tile id of the layer's own namespace is what `contribute` composition needs (a list grows
only by tiles with distinct ids) and what lets a reader tell a remembered tile from a base one.

## Which composition mode, and why

**A memory layer must be `contribute` (union by tile).** A remembered fact is, in the usual
case, one more tile in a cardinality-n nodegroup of a record the base already holds: one more
participant of an event, one more enemy of a group, one more note on a person. The player's view
must be the base's tiles **plus** the remembered one.

**What breaks if only `edit` exists** (replace a resource's whole nodegroup: today's behaviour,
case b of `layer-composition.md`):

1. Remembering that the Ash Cult is an enemy of the Ferrymen writes one `enemies` tile in the
   memory layer. Under `edit` that tile hides every base `enemies` tile of the Ferrymen for
   this player: the Toll Wardens are no longer an enemy, `has_link enemies → Toll Wardens` no
   longer matches, the link facet loses the bucket, `scene` on the Toll Wardens no longer lists
   the Ferrymen under `linked_from`. One remembered fact silently **deletes** canon from the
   player's view. The server would answer consistently and wrongly, and nothing in an answer
   says so except `overview`'s multi-writer report.
2. The workaround is copy-on-write: restate the base's tiles for that nodegroup in the memory
   layer and add the new one. Then the memory layer holds copies of canon that go **stale**
   the moment the base is republished (a tile the publisher adds to that nodegroup never
   reaches this player), the copies are signed by the player's key rather than the publisher's,
   and every write needs a read of the base first.
3. What does work under `edit` alone, because the layer is then the only writer of what it
   touches: (a) **new records** (every nodegroup of a record only the memory layer holds);
   (b) a nodegroup the base does **not** hold for that record (case d). So an `edit`-only
   `remember` would have to refuse every other write, or reify it: store the fact as a new
   record of a `Recollection` model (CIDOC E13 Attribute Assignment: `about` → the subject,
   the field as text, the value as text or link, a date). Reads would then see it as a record
   that links to the subject (`scene`'s `linked_from`) and never as a value of the subject's
   own field: `query` on the field would not find it, and every world would need that model.

So: build `remember` on `contribute`, and until it exists build at most 3(a) and 3(b), refusing
the rest by name (`refused: 'enemies' of this record is held by a lower layer; a memory layer
cannot add to it until layers can contribute`). The refusal needs one probe per fact: does a
lower layer hold a tile for `(resource, nodegroup)`.

**Corrections** ("he is not the innkeeper, he is a spy") are an `edit` of a single-valued
field. A memory layer has one declared mode, so under `contribute` this needs the overlay's
tile to win over the base's in a **cardinality-1** nodegroup (alizarin's rule), which is the
second thing to settle below. If `contribute` instead leaves two tiles there, `remember` must
refuse `"replace"` and a correction can only be a further note.

**Forgetting** a remembered fact is cheap (drop it from the journal, re-emit). Un-knowing a
BASE fact is not in scope: neither mode deletes, and a tombstone is a format change.

## How the overlay is emitted and refreshed

One directory per player, outside the published base:

```
memory/<player>/
  journal.jsonl        one line per accepted fact: tile (resource, nodegroup, tile id, data),
                       new-record header if any, note, wall time, the base snapshot it was
                       validated against. Append-only; THE source of truth.
  src/                 the emit input rebuilt from the journal: graphs/ (the models touched,
                       copied from the server's graphs), resources/<model>/memory.json
  gen-000041/          one emitted, signed head per write
  current -> gen-000041
  lock
```

A write is: take `lock` (flock) → validate → append to `journal.jsonl`, fsync → rebuild `src/`
→ `emit_parquet_with_progress(src, gen-N+1, …)` with the text index on (a remembered record must
be findable by `find`) and the layer's declared mode `contribute` → `sign_head(gen-N+1,
player key)` → flip `current` (rename of a symlink: atomic) → reopen the session's reader on the
new stack → release. The head is **derived**: a crash between the append and the flip is
repaired at start-up by re-emitting when the journal is longer than the generation records.
Older generations are deleted after the flip (another process still reading one keeps its open
files).

- **Cost.** The whole overlay is re-emitted on every call; the emitter stages through DuckDB,
  so a call costs a fraction of a second even for a handful of tiles, growing with the journal.
  That is the reason `facts` is a list. Measure before building: emit time against journal
  size at 10, 1,000 and 10,000 tiles; if it is over a second at realistic sizes, split the
  layer (a sealed `contribute` layer of old facts under a small live one).
- **A resource the layer only adds to** still gets an entry row in the overlay
  (`resources_*.parquet`: descriptor, description, cluster key), and the composed entry table
  keeps the topmost row per resource. The overlay's row would be computed from a record that
  has one tile and no name. `src/` must therefore carry the base's descriptors for every
  record it touches (copied at write time, re-copied at refresh), or the composition must take
  a contributing layer's entry row only where no lower layer has one. First item below.
- **Base refresh.** When the publisher ships a new base the journal is re-validated against it:
  a fact whose field, vocabulary term or link target is gone is moved to `quarantine.jsonl` and
  reported at the next `overview`, not dropped and not left to fail every read. The layer is
  then re-emitted.

## Signing

Each generation is signed with the **player's** key (`sign_head`), so a tampered memory layer
is refused at open like any head. What that does and does not give:

- Integrity of the memory layer, and attribution: `source` lists the layer with its signer, so
  an answer's `source` already says "base: publisher key, memory: this player's key".
- Not confidentiality: the layer is plaintext on the server's disk. One player's memory is kept
  from another only by which layers a server process opens.
- **The policy must be per layer.** `TrustPolicy.pinned_signers` is one set for the whole
  stack. Pinning `{publisher, player}` would let a head signed by the player's key stand in
  for the BASE. The server must check by position after opening
  (`DuckReader::layer_trust()[i].signer_key_ids()`): every base layer signed by a publisher
  key, the memory layer by this player's key, and refuse to serve otherwise. No reader change.

## Concurrency

- One writer per memory layer. The stdio server is one process, one session, one thread; two
  agent processes for the same player are serialised by `lock`, and the second re-reads the
  journal after taking it.
- Readers never see a half-written head: they hold a generation directory until they reopen.
  A reader in another process sees a write when it reopens; the writing session reopens before
  it answers, so a `remember` followed by a `scene` in the same session reads its own write.
- **Reopening drops session caches**: the opened reader, the per-field vocabulary scopes
  (observed counts change with a remembered concept) and nothing else (the vocabulary and the
  label map come from the base). `Session` needs a `reload()`; today it is built once.
- Shared memory (a party layer) is a further `contribute` layer per WRITER, stacked
  `[base, party members…, self]`, not one layer with several writers.

## How reads see it

Through the ordinary stack: no read tool needs to know that a layer is a memory.

- `find` finds a remembered record by name (the overlay's own text index) and a base record by
  a remembered alias or concept; `scene` shows remembered links both ways (the overlay's
  `edges_`/`redges_` are part of the composed views), remembered dates on the timeline, and
  remembered values among `fields`; `query` filters and facets count them.
- **A remembered fact must be distinguishable from canon.** A player's memory can be wrong,
  and today no answer says which layer a value came from. `get` and `scene` should mark a
  field, link or timeline entry that the memory layer wrote (`"remembered": true`). The tile
  id says so (it is in the layer's namespace, and in the journal); the reader needs one small
  addition, the tile ids a layer holds for a resource (it already registers each layer's
  `(resource_id, nodegroup_id)` keys for the multi-writer report). Without the mark, `remember`
  turns a signed knowledge base into one where rumour and canon read alike.
- `overview`'s multi-writer report must be reworded per mode: for a contributing layer "more
  than one layer holds this field group" is the intended state, and "the upper layer's values
  are the ones seen (it replaces…)" is false.
- The tier still applies to everything, the memory layer included: its exclusions are unioned
  from the stack, and `remember` refuses to write into an excluded model or nodegroup.
- BM25 under layers already adds up per-layer statistics (`N` is an upper bound). A memory
  layer adds a few documents: no visible effect on ranking.

## To settle before building (answered above)

For the composition work (the first four decide whether this design holds):

1. **Entry rows.** For a record a `contribute` layer only adds a tile to, which layer's entry
   row (name, description, cluster key) does the composed `resources` view keep? If the
   topmost, the memory layer must restate the base's descriptors, and they go stale.
2. **Cardinality 1 under `contribute`.** Does the overlay's tile win (alizarin), or are there
   two tiles? Decides whether `"replace"` exists.
3. **The same tile id in two layers under `contribute`.** Replace, as alizarin does?
4. **Derived stores.** Edges, reverse edges, the concept and ordered indexes and text postings
   must union with the tiles, per tile, or filters and `scene` disagree with `get`.
5. Where the mode is declared (a manifest key that needs no `FORMAT_VERSION` bump?), and that a
   stack may hold an untouched base under a `contribute` layer.
6. Whether `hydrate_tiles_with_labels` over the composed tiles renders two tiles of a
   cardinality-n nodegroup from two layers in a stable order (sortorder ties).

For this crate: `Session::reload()` and what it costs; emit time against journal size; the
per-layer signer check; the `"remembered"` mark; absence tests extended to a stack with a
memory layer (a remembered link to a record the tier excludes must be refused, and a remembered
value must not surface an excluded field).

## Not in the first version

Nested nodegroups; geometry; deleting or hiding a base fact; one layer with several writers;
writes over HTTP-opened stacks (the layer must be a local directory); term vectors for
remembered strings.
