# `remember`: a write tool for the MCP server

*2026-12-01, extended 2026-12-02. Written as a design before the per-layer composition mode
existed; **built the same day** once it had (`docs/design/layer-composition.md`, "As built"),
and extended the next day with concepts, entries, nested field groups and geometry. The first
section describes the tool AS BUILT; the design sections after it are kept as written, with the
differences marked.*

## As built

Code: `crates/ros-madair-mcp/src/memory.rs`; tests: `tests/memory.rs`, `tests/structured.rs`
(fixture `tests/support/structured_world.rs`) and turns 13 to 20 of the scripted scene
(`tests/scene.rs`); measurements: `bench/mcp-scene/results/scene.md`.

**Starting it.** `ros-madair-mcp … --memory <dir> [--memory-key <file>]` (or `RM_MCP_MEMORY`,
`RM_MCP_MEMORY_KEY`); also `--memory-fields on|off` and the experimental `--memory-text-cap`, below. Without `--memory` the server is as before: `remember` is not in the tool
list, the instructions do not mention it, nothing says which fields are writable, and a call to
it is an unknown tool.

**The call.**

```json
{"facts": [
   {"about": "63000000-…-01", "set": {"participants": "Maera Tolland"}, "note": "Ysolde said so"},
   {"about": {"new": {"model": "event", "name": "The Night Crossing"}},
    "set": {"when": "0812-04", "took_place_at": "Marrow Ford", "kind": "Meeting"}},
   {"about": "Old Marta", "entry": {"tie_with": "Brother Alder"}, "set": {"tie_kind": "Enemy"}},
   {"about": "Old Marta", "entry": {"tie_with": "Brother Alder"}, "set": {"tie_since": "0812"}},
   {"about": "The Sunken Chapel", "set": {"geometry": {"type": "Point", "coordinates": [-7.31, 54.99]}}},
   {"about": "61000000-…-05", "set": {"epithet": "Dun the Deep"}, "replaces": "<tile id>"}],
 "forget": ["<tile id>"], "dry_run": false}
```

`set` is always a map (one field is a map of one); fields of one field group become ONE tile
(one entry), fields of several groups one tile per group. The answer lists, per fact, the record
and each tile's id and fields (with `under`, `carried_over`, `replace`, `stands_in_for`,
`under_new_entry` where they apply), then `memory: {facts, ms: {validate, emit, sign?, reload},
unsigned?}`.

### What is written, and in what form

`memory::unwritable(datatype)` is the one statement of what is writable; `memory::stored_value`
turns a caller's value into the tile form and is where every check on a value is made.

| datatype | the caller gives | the tile holds | checked |
|---|---|---|---|
| `string` | a string | `{lang: {"value", "direction"}}`, `lang` the server's first language | non-empty |
| `number`, `boolean` | the JSON value | the same | its JSON type |
| `date`, `edtf` | a string (or a bare year) | the string | `ros_madair_handlers::date_bounds` reads it |
| `reference` | a term or a list (id, label, `{"guess"}`) | a list of list-item ids | each is in the field's vocabulary |
| `concept` | ONE term | the id of that concept's preferred-label VALUE, a bare string | in the field's vocabulary |
| `concept-list` | a term or a list | a list of such value ids | each in the field's vocabulary |
| `resource-instance(-list)` | a record id or exact name (or a list) | `[{"resourceId"}]` | readable through this stack, of a model the field allows |
| `geojson-feature-collection` | a GeoJSON Geometry, Feature or FeatureCollection (an object, or its JSON as text) | a FeatureCollection | see "Geometry" |

**Concepts.** A concept tile stores the id of the concept's preferred-label *value*, not of the
concept: that is what Arches stores and what alizarin-core 2.0.0-alpha.153 reads and writes
(`type_coercion::coerce_concept_value`: "UUID is the value ID in the collection - tile stores
this"; a concept id handed to it is turned into the value id; an id of another collection is
refused). The writer takes the value id of the label in the first of the server's languages the
concept has one in, then English, then its lowest language tag
(`Session::value_id_of`, from `DuckReader::concept_value_ids`); a concept the vocabulary gives no
value id is stored under its own id, which the emitter and the label map both also accept.

The emitter keys the concept store by CONCEPT id and resolves a tile's value id through the
vocabulary files of its data directory. The overlay has none (and must have none: a second
catalogue renumbers the hierarchy, see `register_layered_concepts`), so the write hands the
emitter the mapping for exactly the value ids its tiles store, in `src/restate.json`
(`value_concepts`; `crates/ros-madair-emit/src/restate.rs`). Without it the value id would be
indexed as if it were a concept and no filter would find the tile. Verified
(`a_concept_is_stored_as_its_label_value_id_and_reads_like_a_base_value`): the stored form is
what alizarin's coercion returns unchanged for the collection, and the remembered concept is
found by `is`, by the default (term or narrower), under a broader term, in own-value and roll-up
facets, in `browse`'s counts, by `find`, and shown by `get` and `scene`.

The vocabulary check is the one `reference` had (`memory::terms`), with one tightening that
applies to `reference` too: **an id is no longer a pass**. The resolver takes a known id as
given (a read may name a term no record uses); a write now also requires the id to be in the
field's vocabulary scope (declared collection where the head lists it, else declared ∪
observed).

### Entries: adding one, changing one

Fields that share a field group make one entry (tile). A list-valued group (an NPC's ties: who,
and what kind) holds several.

- **Add:** `"set"` alone. The new tile's id is `uuid5(layer namespace, resource | group | data)`,
  so it sits beside the base's entries and a repeated call is a no-op.
- **Change one, keep the rest:** name the entry, by what it says (`"entry": {field: value}`, the
  value given as for `set`; a link or term matches when the entry holds it, a string when it is
  one of the entry's texts) or by tile id (`"replaces"`). It must be exactly one entry; if none
  or several match, the refusal lists the group's entries with their tile ids. `set` gives only
  what changes: the entry's other fields are carried over (`carried_over`).
  - If the entry is the layer's own, it is forgotten and the new tile written (`replaced`);
    facts remembered under it move to the new tile.
  - If the entry is the BASE's, the new tile is written **under the base tile's own id**. A
    contributing layer's tile replaces the tile of the same `(resource, tile id)` below it, in the
    tiles and in every derived store, so the base's entry is no longer seen and the group's other
    entries are untouched. The fact is marked `supersedes` in the journal and `stands_in_for` in
    answers; it keeps the base tile's sort order; forgetting it brings the base's entry back.
    **No tombstone and no format change is involved**: this is alizarin's own rule (tiles of one
    id collapse to the topmost) as the contributing mode already implements it.
- **Single-valued groups** are as before: `"replace": true`, one tile per group (per parent
  entry when nested), the other fields carried over.
- **`"replace": true` on a list-valued group** replaces the layer's own plain entries of it (not
  the ones standing in for base entries, and never the base's), and says so.

What this does NOT do: remove a base entry, or blank one field of one. See "Refusals".

### Nested field groups

A tile of a nested field group needs a parent tile (`parenttile_id`). The parent is, in this
order: the entry of the parent group that the same fact writes; the entry `"entry"` names (when
it is of the parent group: "in the tie with Marta, set `tie_since`"); the entry `"under":
TILE_ID` names; the record's only entry of the parent group; or, when the record has none or
`"under": "new"` is given, a new EMPTY parent tile (`Fact::scaffold`, said as `under_new_entry`).
Several candidates and nothing said: a refusal listing them with their tile ids.

A scaffold is not a fact: it is not listed or counted, and it is dropped when nothing sits under
it any more. Forgetting an entry forgets what was remembered under it (`forgotten_beneath`),
except under an entry that stood in for a base entry (the base's comes back under the same id).
A single-valued nested group is single **per parent entry**: its tile id is
`uuid5(namespace, resource | group | ^parent)`. A top-level tile's id is computed as before, so
existing journals keep their ids.

### Geometry

`remember` takes a GeoJSON Geometry, Feature or FeatureCollection and stores a FeatureCollection
(what the emitter's bounding box and the reader's exact `ST_Intersects` step read). Validation is
ONE function outside the MCP crate, for any writer:

> **`ros_madair_handlers::geojson::feature_collection(&serde_json::Value) -> Result<(Value, Extent), String>`**

It is in the crate every other crate depends on and that builds for the browser (`serde_json`
only). An application whose user draws on a map calls it and stores the returned value; to write
through the same journal and layer as the MCP tool it calls
`ros_madair_mcp::memory::remember(&mut Session, &RememberRequest)`, which is the tool without the
protocol. Refused, saying where: no or unknown `type`; a position that is not `[lng, lat(, alt)]`
of finite numbers within ±180 / ±90; a line of fewer than 2 positions; a ring of fewer than 4 or
not closed; an empty collection; a Feature without geometry; GeometryCollections nested more than
4 deep; more than 20,000 positions, 500 features or 1,000,000 bytes. NOT checked: winding order,
self-intersection, holes inside shells.

A remembered geometry is shown by `get` (whole) and by `scene` (in a few words: kind, features,
positions, bounding box; `scene` now says this for base geometry too, where it said nothing),
answers `bbox` (tiles) and `grid_box` (the grid), and gives the record its map pin.

### Entry rows: what the overlay restates (the lost-geometry fix)

In a stack the topmost entry row (`resources_*.parquet`) of a record wins WHOLE. The overlay's
row for a base record was computed from the overlay's own tiles, so a base record that gained any
remembered fact lost, in the caller's view, its **map pin** (`geo_descriptor`), its **render
columns** (`render_summary`, `render_fields`) and its **legacy id**. (Its geometry tile, and so
`get`, `bbox` and `grid_box`, were not lost: tiles compose by tile and the base's grid rows are
hidden only by a layer that has grid rows of its own for the record.)

Fixed by restating, not by changing the composition rule. When a layer first touches a base
record it captures the row as the stack shows it (`Session::entry_header`: through the tier, so
nothing withheld is restated), keeps it in the journal header beside the name and description,
re-reads it from the base alone at every start, and hands it to the emitter in
`src/restate.json` (`entries`): the legacy id through the resource itself, the pin used where the
overlay has none of its own, the two render columns written as given. An overlay that holds a
geometry for the record gets pin and grid rows computed from that geometry, as any head does.

Consequences, stated plainly:
- The restated render columns are the BASE's. A remembered link or render field on a base record
  shows in tiles, queries, `get` and `scene`, but not in `render_summary` / `render_fields`.
- Like the names, they follow a base change at the next start, not before.
- `restate.json` is a new optional INPUT of the emitter. No output file, column or
  `FORMAT_VERSION` changed; a data directory without it emits byte-for-byte as before.

### What the read tools say about writing

Only with a memory directory: `browse {"model"}` marks each field `remember` would refuse with
`"writable": false` and `"not_writable_because"` (nothing on a writable field) and adds one line
saying so and that `GROUP.FIELD` paths are fields of one entry; `browse … "describe"` marks the
same on its field candidates; `overview`'s `memory` block has `"writable"`: either `"every field
of every model"` or `{"every_field_except": ["Model.field (datatype)", …]}`.

### The field list up front (`--memory-fields`, on unless turned off)

Added 2026-12-02 for the second session test (`bench/mcp-scene/session/RESULTS-2.md`): in the
first, fields that existed and were writable went unused because no player found them.

With a memory directory, `overview`'s `memory` block carries `fields`: per readable model one
line, `NAME TYPE; …` (`memory::field_list`). Per field: its alias as `remember` takes it; its
datatype in a short form the block's own legend spells out (`text`, `number`, `bool`, `date`,
`term`/`terms`, `link`/`links`, `geo`); `+` when a record holds several (the field group's
cardinality is `n`), nothing when it holds one and a second write needs `"replace": true`;
`group+{a …; b …}` for fields that make one entry together; `!` when `remember` cannot write it;
`> Model|Model` for what a link points at (the first five); and the first 48 characters of the
model's own description of the field, where it has one.

- **Where, and why there.** In the `overview` answer, not in the server instructions. The
  instructions already tell every caller to call `overview` first, and in the first session
  every player did, at the start of every scene. `overview` is where the models are listed, by
  the same tier-filtered walk. The instructions are sent to every client at `initialize` and
  many clients keep them in the system prompt for the whole conversation: seven kilobytes of
  field names there would be paid for on every turn by callers who never write. The
  instructions gain one sentence saying where the list is.
- **Size.** Hollowmere's player tier (21 models, 189 fields): 6,998 bytes of JSON (37 a field),
  which takes `overview` from about 12 kB to 19 kB. The fixture world (6 models): 1,215 bytes.
- **The tier.** A model a tier excludes is not listed, a field of an excluded nodegroup is not
  listed, and an excluded model is not named as a link's target
  (`overview_lists_every_models_fields_and_the_tier_holds`).
- **The option.** `--memory-fields on|off` (`RM_MCP_MEMORY_FIELDS`), default on. A head with
  hundreds of models should turn it off: the list grows with the number of fields and is sent
  whole. With it off the block is as before and the instructions do not mention it.

### The text cap (`--memory-text-cap <chars>`, EXPERIMENTAL, off unless given)

Also added for the second session test, to see what a player does when prose is not available.
**Experimental: it exists to run that test, it is not a recommendation, and it may go.**

`--memory-text-cap N` (`RM_MCP_MEMORY_TEXT_CAP`) makes `remember` refuse free text longer than
N characters (`memory::TextCap`). Lengths are counted in characters after trimming. A refusal
names the cap and the flag, tells the caller to put the content into structured fields (not to
shorten the prose) and where the field list is, and, like every refusal, leaves nothing written.

| | limit |
|---|---|
| the value given in `"set"` for a `string` field that is not a name field | N |
| a fact's `"note"` | N |
| a new record's `"description"` | N |
| a new record's `"name"`; the value of a name field | `--memory-name-cap` (`RM_MCP_MEMORY_NAME_CAP`), default 60, never below N |
| a value in `"entry"` (it picks an existing entry and is not stored) | none |
| a vocabulary term or a record name given for a term or link field; a date; a tile id | none |
| strings inside a GeoJSON Feature's `properties` | none: **not covered** |

**How a name field is told from a note field** (`memory::is_name_field`): only a `string`
field can be one; where the model has a descriptor function, it is the field its `name`
template draws on (`functions_x_graphs[].config.descriptor_types.name.string_template`, a
`<Node Name>` placeholder equal to the field's node name); where the model has none (the name
arrives already rendered in the data, as in the Cairn models), it is the field whose alias is
exactly `name`. The names are spared so that a new person, place or thing can still be made.
The price is known and was measured: a name of up to 60 characters is the one place left for a
sentence.

With the cap on, the instructions say so up front (the caller is not left to find out by being
refused) and `overview`'s `memory` block carries `text_cap`. The cap is on the write only: text
already in the layer is read back as it is.

### Refusals that remain, and why

Every refusal leaves nothing written (a call is all or nothing) and names the fact.

| Refused | Why |
|---|---|
| a field of datatype `file-list` | files are not kept in a memory layer |
| `domain-value`, `domain-value-list`, `url`, `non-localized-string`, and any other datatype not in the table above (extension types included) | no head the writer was checked against stores one, so the tile form is unverified. This is the rule that kept concepts out until a fixture stored them |
| a grouping (`semantic`) node | it holds no value; set the fields beneath it |
| a term outside the field's vocabulary, by label, guess or id | a write must stay inside the vocabulary; the nearest terms are named |
| more than one term on a `concept` field | it holds one |
| a date `date_bounds` cannot read | it would match no date condition and sit outside every timeline |
| a link to a record this stack does not let the caller read, or of a model the field does not allow; more than one on `resource-instance` | absent and excluded are worded alike, so a refusal is no oracle |
| a malformed or oversized geometry | see "Geometry" |
| a second geometry in a LIST-valued geometry group that already has one | the grid holds one footprint per record per layer (the emitter takes the first geometry it meets), so a second would leave one of them out of `grid_box`. Change the one there with `"replaces"` |
| a single-valued group that already has a value, without `"replace": true` | the caller must say that the base's value is to be stood in for |
| `"entry"` matching no entry, or several | nothing is changed on a guess; the entries are listed |
| `"entry"` naming a geometry field, or fields of two groups | an entry is one group's, and is not picked by a shape |
| `"replaces"` / `"under"` naming a tile that is not an entry of this record (or, for `under`, not of the parent group) | |
| `"entry"` or `"replaces"` together with `"under"`; `"entry"` together with `"replaces"` | one way of naming the entry |
| a nested field when the record has several parent entries and none is named | the entries are listed with their tile ids |
| `"under": "new"` for a single-valued parent group that has its entry | |
| `"forget"` of a tile id that is not the layer's own | **a base entry cannot be removed**: a contributing layer removes nothing below it. It can be CHANGED (above) |
| a record or field the tier excludes | a caller must not write what it cannot read |
| a new record whose name an existing record of that model has | unless `"allow_duplicate": true` |
| any write when the stack would not open with the new layer under the server's policy | no policy is relaxed |

Not expressible at all, by design or for want of a format change:

- **Removing a base entry**, and **blanking one field of a base entry** (a carried-over field is
  always copied; there is no "unset"). A tile under the base tile's id with NO data would hide the
  base tile and contribute nothing, which is a removal without a tombstone; it is not built
  because nobody has decided that a memory layer should be able to make canon disappear, and
  because an empty tile's behaviour in `hydrate` is only exercised here for parent scaffolds.
- **One footprint per record in the grid** (see the geometry row above).
- Writes over HTTP-opened stacks; one layer with several writers; term vectors for remembered
  strings.

### What leans on the PROVISIONAL composition mode

`layer-composition.md`'s per-layer mode is provisional. `remember` leans on these parts of it:

1. The layer is **contributing** (adds by tile). Unchanged from the first version.
2. **A tile of the same id replaces the lower tile, in every store**, now used ACROSS layers
   (the tie flip), where the first version used it only within the layer. This is alizarin's own
   rule and the one a restate-mark scheme would keep; but the text postings of a base emitted
   before postings carried a tile id are hidden by `(resource, nodegroup)` instead, so on such a
   base a text filter can disagree with the tiles of a changed entry. The session's heads carry
   the column.
3. **Cardinality-1 groups nested under a parent** (`single_nested_nodegroups`, the probe at
   open) are now exercised: a nested single-valued tile under a base parent hides the base's
   tile under that parent only. Its cost at open is still unmeasured.
4. **The topmost entry row wins whole**, which is why the row is restated. If composition came to
   take a contributing layer's row only where no lower layer has one, the restatement would be
   unnecessary but harmless.
5. Re-parenting of a base tile's children when a single-valued parent is replaced under another
   id (case a″) is relied on, not tested here: no fixture has a single-valued group with nested
   children.

**The open questions, answered from the code.**

| Question | Built answer | Consequence here |
|---|---|---|
| Entry rows | the topmost entry row wins, whatever the modes | every fact carries the record's name, description, legacy id, map pin and render columns as the stack showed them when the layer first touched the record, and the overlay restates them (see "Entry rows"); at every start they are re-read from the BASE (the reader is the base alone before the layer is attached). A base change to them is picked up at the next start, not before |
| Cardinality 1 under `contribute` | the overlay's tile wins (`compose.single_nodegroups`, from the graph the layer was emitted with) | `"replace": true` exists. A single-valued group is ONE tile, so the group's other fields are copied into the remembered tile as they read at that moment (`carried_over` in the answer); a later base change to those is hidden until the fact is forgotten |
| Same tile id in two layers | the upper replaces | within the layer: a tile id is `uuid5(layer namespace, resource + nodegroup [+ data] [+ parent])`, so a repeated fact is a no-op and a single-valued group has one tile however often it is set. Across layers: how ONE base entry of a list is changed (`supersedes`) |
| Derived stores | composed per tile (edges, reverse edges, concept and ordered indexes, text postings by their `tile_id`) | filters, facets, `find` and `scene` agree with `get` on a remembered fact (asserted) |
| Where the mode is declared | `manifest.compose`, written by `emit_parquet_composing(…, ComposeMode::Contribute, …)`; no version bump | the overlay is emitted with it; an untouched base is opened below |
| Nested cardinality-1 groups | composed by a probe at open | used: a nested single-valued group is one tile per parent entry |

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
- *Datatypes written:* see "What is written". Anything else is refused by name, with the reason.
- *Base refresh.* Only what the overlay restates of a base record's entry row is refreshed, at
  start; a record that is gone from the base keeps its facts under the name last seen, with a
  warning on stderr. Facts are NOT re-validated against a new base (no quarantine). A fact that
  stands in for a base tile whose id the new base no longer has would become a plain added entry
  (it has nothing to replace); that case is not tested.
- *Signer per layer.* Not built. The server opens the stack under the one policy it was given.
  If the player's key is pinned so that the memory layer opens under a strict policy, that key
  is thereby also accepted on a base layer; a deployment that cares must keep the two apart
  itself (see "Signing" below).
- *Shared (party) layers:* not built. One memory directory, one writer.

**Rumour and canon.** Built as the design asked, from the journal (the layer knows its own
tiles): `get` and each `scene` record carry `remembered: {record?: true, facts: [{tile, fields,
note?, stands_in_for?}]}`; a `scene` link target or source carries `"remembered": "link"` (the
link was remembered) or `"record"` (the record at the other end exists only in memory); a
timeline entry `true` (THAT date was remembered: a base date of the same field on the same record
is not marked) or `"record"`; `query` rows and `find` candidates `"remembered": "record" |
"facts"`. Absent key = the base's. `"facts"` on a `query` row or a `find` candidate says the
record carries remembered facts, not that the match rests on one. One imprecision: a tile that
stands in for a base entry carries the entry's unchanged fields too, so a link the base also
states reads as `"remembered": "link"` once another field of its entry has been changed.

**Forgetting.** `forget` and `replaces` take tile ids; `forget` only of the layer's own facts.
The journal gets a `forget` line and the overlay is re-emitted without the tile, which is how a
contributing layer "removes" its own. A tile id that is not the layer's own is refused with the
words "a fact of the base cannot be retracted".

**Cost** (fixture world, one run; `bench/mcp-scene/results/scene.md` has the table; NOT
re-measured for the structured writes). One more fact costs about 130 ms with an empty layer and
about 230 ms with 2,000 facts in it: the re-emit grows from about 40 to about 125 ms, and
reopening the three-layer stack is a flat 75 to 85 ms. The whole-overlay re-emit is therefore not
the bottleneck at these sizes; the reopen and, for facts given by name, the lookups in validation
(up to 200 ms for a five-field new record with three names) are. Reads through a stack with a
contributing layer on it are slower than without (the pack of a place with a remembered event:
about 165 ms against 55). New per-write reads: the record's composed tiles (as before), and, the
first time a record is touched, two by-id reads of its entry row.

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
| nodegroup shape | *(as designed; now built, see "Nested field groups")* the nodegroup is nested (it needs a parent tile): not in the first version. `set` names fields of different nodegroups |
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

*(As designed. Nested nodegroups and geometry are now built; see "As built" for what remains
refused.)*

Nested nodegroups; geometry; deleting or hiding a base fact; one layer with several writers;
writes over HTTP-opened stacks (the layer must be a local directory); term vectors for
remembered strings.
