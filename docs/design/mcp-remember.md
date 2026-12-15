# `remember`: a write tool for the MCP server

*2026-12-01, extended 2026-12-02 and 2026-12-03 (labels, notes and times in a stack: "Reading a
stack of memories"; reasons on retractions: "Retracting, and why"; a second write tool:
"Grafting a branch"), corrected 2026-12-04 ("Corrections: three faults a long session
exposed").*

*A memory layer and a TIER (what its files hold, the cut that may be handed to a tiered
reader, the guard at open): `docs/design/memory-layer-tier.md`.*

*Originally: Written as a design before the per-layer composition mode
existed; **built the same day** once it had (`docs/design/layer-composition.md`, "As built"),
and extended the next day with concepts, entries, nested field groups and geometry. The first
section describes the tool AS BUILT; the design sections after it are kept as written, with the
differences marked.*

## As built

Code: `crates/ros-madair-mcp/src/memory.rs`; tests: `tests/memory.rs`, `tests/structured.rs`
(fixture `tests/support/structured_world.rs`) and turns 13 to 20 of the scripted scene
(`tests/scene.rs`); measurements: `bench/mcp-scene/results/scene.md`.

**Starting it.** `ros-madair-mcp … --memory <dir> [--memory-key <file>]` (or `RM_MCP_MEMORY`,
`RM_MCP_MEMORY_KEY`); `--memory-name <name>` (`RM_MCP_MEMORY_NAME`) declares the layer's display
name (below); also `--memory-fields on|off` and the experimental `--memory-text-cap`, below. Without `--memory` the server is as before: `remember` is not in the tool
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
   {"about": "61000000-…-05", "set": {"epithet": "Dun the Deep"}, "replaces": "<tile id>",
    "because": "Ysolde says I misheard"}],
 "forget": ["<tile id>"], "because": "he was not there that night", "dry_run": false}
```

`set` is always a map (one field is a map of one); fields of one field group become ONE tile
(one entry), fields of several groups one tile per group. The answer lists, per fact, the record
and each tile's id and fields (with `under`, `carried_over`, `replace`, `stands_in_for`,
`under_new_entry`, `because` where they apply; since 2026-12-04 also `removed` and
`no_longer_says`, below), `no_reason` when something was retracted or replaced without a
`because`, `reasons_not_kept` when a `because` came on facts that replaced nothing, `removed`
when `"replace": true` took entries out of a list field, then `memory: {facts, ms: {validate,
emit, sign?, reload}, unsigned?}`.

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
  entry when nested), the other fields carried over. Over a value of the layer's OWN the refusal
  without the flag now says so (the earlier value is kept as history; nothing of the base is
  involved).
- **`"replace": true` on a list-valued group** REMOVES the layer's own plain entries of it (not
  the ones standing in for base entries, and never the base's) and leaves what the fact sets.
  The flag is the fact's: **it applies to every field group the fact sets**, so one fact that
  corrects a single-valued field and also sets a list field removes the layer's earlier entries
  of that list. Since 2026-12-04 the answer says what went: the tile's `"replace"` gives the
  count and what each removed entry said, by name, and the two ways to keep them (send it again
  without `"replace"`; or name one entry with `"entry"` / `"replaces"`); `"removed"` on the tile
  lists them as `{"tile", "fields"}`; and the call's answer says `"removed"` once, with the
  count. The removed entries are history, with the fact's `because`.
- **A value set for a field that holds a LIST in one entry** (several links or terms in one
  tile: `resource-instance-list`, `concept-list`, `reference`) takes the place of the whole
  list. Where an entry is changed (`"entry"`, `"replaces"`, or `"replace": true` on a
  single-valued group) and the new value drops items the old one held, the tile says
  `"no_longer_says": {field: what went}`. Items the caller itself named in `"entry"` are not
  repeated there.

### A made record's name and description (2026-12-04)

`{"new": {"model", "name", "description"?}}` gives a record its name and description. They go
to the record's entry row (what `get` and `scene` put on top and `find` matches; each fact
carries them in its journal header). Where the model ALSO has a field for one of them
(`memory::record_field`: a `string` field of a single-valued, top-level group; the one the
model's descriptor template for `name` / `description` is exactly `<Node Name>`, or, in a model
with no descriptor function, the field whose alias is exactly `name` / `description`) **the
field's value and the row's are one thing**:

- A fact that sets the field states the record's name or description: the row follows
  (`Session::settle_made`, at every write and every start), for facts later in the same call
  too.
- What the record was made with is the field's VALUE until a fact sets it. Setting the field to
  something else is therefore a replacement like any other: refused without `"replace": true`
  (the record has a value), and with it the earlier text is journalled as the fact it always
  was, immediately before the fact that takes its place, so it is retracted, kept as history
  with the `because`, and the live fact says `"replaces_earlier"`. Said again as it stands, it
  replaces nothing.
- A description given AGAIN in `"new"` for a record that exists, and not what it says, is the
  same correction and goes the same way (it was put in the row's place without a word). In a
  model with no description field it still takes the row's place, and the answer says that the
  earlier one is not kept (`"description"` on the fact).
- Two different descriptions (in `"new"` and as the field in `"set"`), or two different names,
  for a record made in that same fact are refused: neither is dropped for the other.
- Forgetting the field's live value: the description is then GONE from the record (it does not
  go back to an earlier text); the name stays as last stated (a record keeps a name) until the
  record has no fact left.
- A record renamed onto a name another record has is not refused (two things may share a
  name); the answer says `"same_name"` with those records.
- The record's id does not change with its name (it was made from the first one).

What this does not do: make a value given in `"new"` a fact of its own. Until it is corrected
it has no tile id, so it is not in `"list"`, and it cannot be forgotten, only replaced. See
"Corrections", below, for the choice.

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

**The tier (2026-12-03, `docs/design/memory-layer-tier.md`).** "Through the tier, so nothing
withheld is restated" holds for a session whose OWN stack is tiered, and only for it. A layer
written over the full base restates the base's pin and render columns as its writer read them,
and holds whatever else its writer wrote: **such a layer is never to be handed to a tiered
reader**. What may be handed on is a copy cut for the tier (`ros-madair-mcp --cut-memory-to`,
`Session::cut_memory`): one head, no journal, restated from the recipient's stack or not at
all. A session whose stack declares a tier now emits its layer under that tier, so the layer
declares the same exclusions; a reader reports (or, under a strict policy, refuses) a
remembered layer that does not. That note has the audit of every file of a memory directory.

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
| a single-valued group that already has a value, without `"replace": true` | the caller must say that the base's value is to be stood in for, or that its own earlier value (also the name or description a record was made with) is to be replaced |
| two different descriptions, or two different names, for a record made in the same fact (`"new"` and the field in `"set"`) | they are one thing; neither is dropped for the other |
| `"entry"` matching no entry, or several | nothing is changed on a guess; the entries are listed |
| `"entry"` naming a geometry field, or fields of two groups | an entry is one group's, and is not picked by a shape |
| `"replaces"` / `"under"` naming a tile that is not an entry of this record (or, for `under`, not of the parent group) | |
| `"entry"` or `"replaces"` together with `"under"`; `"entry"` together with `"replaces"` | one way of naming the entry |
| a nested field when the record has several parent entries and none is named | the entries are listed with their tile ids |
| `"under": "new"` for a single-valued parent group that has its entry | |
| `"forget"` of a tile id that is not the layer's own | **a base entry cannot be removed**: a contributing layer removes nothing below it. It can be CHANGED (above) |
| a record or field the tier excludes | a caller must not write what it cannot read |
| a new record whose name an existing record of that model has | unless `"allow_duplicate": true` |
| a new record whose name a record of ANOTHER model has | the thing may already be on file as another kind; the refusal shows that record. Unless `"separate": true` (see "Retracting, and why") |
| a `"because"` longer than 200 characters; a call-level `"because"` with no `"forget"` | a reason is a sentence, and it must have something to be the reason for |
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

### Grafting a branch: `graft` (2026-12-03)

Full note: `branch-graft.md`. Code: `crates/ros-madair-mcp/src/branch.rs`; tests:
`tests/graft.rs`.

A server started with `--memory`, `--branches <dir>` and `--ontology <rdfs file>` has a second
write tool, `graft`. It adds a published branch (a small group of fields from the library the
base publishes) to a model **in the memory layer**; the fields are then set with `remember`
like any others. A record keeps its model and its id.

What it changes in this document's terms:

- **The journal has a third kind of line**, `{"op": "graft", …}`: the branch (name, graph id,
  publication id, SHA-256 of its file), the host model, the attach node, the property, the time
  and the `because`. It holds no fact. A server built before it stops at that line.
- **At start the journal's grafts are replayed** over the model graphs the server was handed,
  before the facts are read. If one cannot be replayed exactly (no library, the branch gone or
  changed, the attach node gone) the memory is not attached and the reason is given. An edge the
  ontology no longer allows does not stop it (from 2026-12-15): the replay is not checked against
  the ontology, and `overview` lists the field under `source.schema_drift`.
- **The overlay is emitted from the grafted model graph.** Nothing is added to the head: no
  manifest key, no file, `FORMAT_VERSION` still 8. So a reader of the layer that was handed the
  base's graphs does not see the grafted fields; `overview` now tells it how many of the
  layer's remembered values it cannot show (`source.schema_not_in_use`, from the layer's fact
  store and, where it lies beside the layer, its journal).
- **`overview`'s `memory` block** gains `branches` (what is on offer, with fields, class and
  property; and what is not offered, with the reason) and `grafted` (what this layer grafted,
  when and why). The branch list is under `--memory-fields`.
- **Every class and property is checked** with alizarin's `OntologyValidator`: a branch's
  inside when the library is loaded, the attaching edge when a graft is made and again when it
  is replayed. `remember` itself still checks no ontology: it writes values into fields, and
  the fields are the model's or a checked branch's.

Without `--branches` nothing above applies and the server is as this document describes it.

### Reading a stack of memories: labels, notes, times (2026-12-03)

Code: `crates/ros-madair-mcp/src/stack.rs`, `crates/ros-madair-duck/src/facts.rs`,
`crates/ros-madair-emit/src/facts.rs`; tests: `crates/ros-madair-mcp/tests/stack.rs`,
`crates/ros-madair-emit/tests/memory_facts.rs`. Why: a fresh agent read three players' layers
stacked with `--layer` about as well as their owners, and failed where nothing said whose word a
value was (`bench/memory-probes/intelligibility/RESULTS.md`, tool findings 1, 3, 5 and 10).

**What was added on disk.** One optional file per emitted memory generation,
`memory_facts.parquet` (`ros_madair_format::MEMORY_FACTS_FILE`), one row per remembered tile:

| column | type | |
|---|---|---|
| `resource_id` | VARCHAR | the record |
| `tile_id` | VARCHAR | the tile, as in `tiles_*.parquet` |
| `nodegroup_id` | VARCHAR | the tile's field group, copied from the emitted tile |
| `remembered_at` | BIGINT | seconds since 1970 (UTC), the journal's `at` |
| `note` | VARCHAR, NULL | the fact's note |
| `new_record` | BOOLEAN | the record exists only because this layer made it |
| `stands_in` | BOOLEAN | the tile carries a lower layer's tile id (`supersedes`) |

and, when the layer declares a name, the existing manifest field
`provenance.owner_display_name`. Nothing else: no column added to any store, no new manifest
key, `FORMAT_VERSION` still 8.

- The memory writer hands the emitter `src/memory_facts.json`; the emitter writes a row only for
  a tile it staged (a tile a tier cut gets none) and takes the field group from that tile. A
  data directory without the input emits byte for byte as before (pinned: every other file of
  the head has the same hash with and without the store).
- The file is a `*.parquet` in the head, written before the manifest, so the manifest lists and
  hashes it and the signed `snapshot_id` covers it. Altered, removed, or dropped unlisted into a
  signed head, the layer does not open (tested for all three).
- **A reader built before this change opens such a layer.** No opener globs `*.parquet`; each
  store is found by its own name pattern, and a listed file is only re-hashed. Run by hand: the
  release server built from `feat/multihop` `88b6a78` opened a stack of the base and three
  re-emitted layers under `--strict` with pinned signers, all four `verified`, and answered
  `overview`, `get`, `scene`, `find` and `query` as it always did (no marks; the layers named by
  path). Not tested: a reader older than `provenance` in the manifest, the browser reader, a
  read over HTTP.
- A layer WITHOUT the store (every layer emitted before this) opens and reads as before. Its
  values are not marked one by one; `overview` calls it `remembered` if its directory sits in a
  memory directory (a `layer.json` beside it: unsigned evidence, used for that one word) and
  says `facts_not_marked`. Its owner's server re-emits it with the store at its next start with
  `--memory` (the head is derived from the journal). Sizes, the probe's first-run Wren layer: 98,343 bytes
  before, 108,684 after, of which the store is 6,094.
- An offline slice does not carry the store (the export copies the stores it knows), and a
  stack opened over HTTP does not read it: both then read as a layer without it.

**Labels.** A layer is named `NAME@KEY`: the declared name, and the first 8 characters of its
signer's key id. No name: `@KEY`. Unsigned: `NAME@unsigned`, or `layer-<position>`. Two alike:
`#<position>` is appended. A memory layer declares its name with `--memory-name` (1 to 40
characters, one line); it is kept in `layer.json` and signed into every head emitted after. The
label is made of nothing else: no path, no record, field or model name. The name itself is its
owner's free choice and is not checked against the tier. `source.layers[]` in `overview` (and in
every full `source` block) is now `{"layer": LABEL, "kind": "published" | "remembered", "name"?,
"trust", "signers"?, "snapshot"?}`; **the directory path is no longer printed** except under
`--full-source` (`"dir"`). This changes a base-only server's `source` too: a label where the
path was, and `kind`.

**Marks.** The rule is the earlier one for `source`: say nothing where there is nothing to say.

- A record that comes wholly from published layers carries no mark, as before.
- With the server's own memory layer alone, every mark is as it was (`"remembered"`, no layer):
  they are all that one layer's.
- When the stack holds a remembered layer OTHER than the server's own (one given with
  `--layer`), every mark also names its layer: `query` rows, `find` candidates, `scene` link
  targets and sources, and timeline entries get `"layer": LABEL` (or `"layers": […]` for a
  published record several layers added to) beside `"remembered"`. The instructions gain one
  paragraph and the four read tools one sentence each, only then.
- A record made separately in several layers under the same model and name (the same name
  after the tokeniser's folding; "Sister Alda" three times) says `"also_new_in": [LABEL, …]` on
  each `find` candidate and on each record in `get` and `scene`. Names that differ ("Sister
  Alda (novice)") are not matched. Nothing merges the records.
- `get` and `scene` list another layer's facts under `remembered.facts` with their fields (text
  cut to 80 characters, a link by its target's name: the record itself shows both whole), the
  `note`, and the `layer` where the record's facts are from several layers. No tile id (only
  one's own facts can be forgotten). Facts of one call on different fields are one entry. For a
  record one layer made, facts that add no note and no time are not listed: the record-level
  `"layer"` covers them.
- **`at`** (when it was remembered, UTC) was shown only where it helps choose: on every listed
  fact of a record that has parallel records (`also_new_in`), and on a fact that shares a field
  with another remembered fact of the same record. **Since "Retracting, and why" it is on every
  listed fact**, one's own included.
- **`not_shown`**: where a higher layer's value hides another layer's (a single-valued field
  several layers set), the hidden fact is listed as `{"layer", "fields", "at"}`: that it
  exists, whose it is and when, NOT its value. Showing the value is an option not taken here
  (`docs/design/shared-memory-composition.md`).
- `remember` with `"list": true` says `"layer"` (the caller's own label) when the layer is named
  or the stack holds other memories.

**Notes are not searchable.** A note is in no text index and no `query` or `find` matches on
it; it is read with the value it is on. Chosen because the text index is keyed by field, a note
has none, and a hit on a note would have to carry its own tier check (the note of a fact on a
withheld field must not be a way to find the record); and because a note read beside its value
is what the probe lacked. The cost: "which facts did Alder tell us" cannot be asked of the
index, only read off the records.

**The tier.** Tested (`labels_notes_and_times_show_nothing_of_what_a_tier_withholds`): a layer
written by someone who reads everything, read under a player's tier. A fact on a withheld field,
a fact on a record of a withheld model, a new record of a withheld model and a link into a
withheld model give no mark, no layer, no note and no time on any tool; a record whose only
remembered fact is withheld carries no mark at all. The cut is made twice: the reader drops rows
of excluded field groups and models (`DuckReader::layer_facts`), and the server keeps only
fields of the models it was given that the caller may read, and only link targets the caller
reads. A note's own words are free text: nothing checks what an agent wrote in a note on a
readable field.

**Cost in bytes** (the probe's first-run stack of three, one run; before = the server built from
`88b6a78` on the same re-emitted layers):

| call | before | now |
|---|--:|--:|
| `scene` Brother Alder (published, three layers wrote to it) | 1,876 | 2,504 |
| `get` Brother Alder | 736 | 1,192 |
| `scene` of the three "Wren Tallow" records | 905 | 1,957 |
| `query` every NPC (15 rows, 12 remembered) | 1,176 | 1,996 |
| `find` "Sister Alda" | 863 | 1,372 |
| `overview` | 12,827 | 12,642 |
| base only: `scene`, `get`, `query`, `find` | | unchanged, byte for byte |
| base only: `overview` | 11,472 | 11,424 |

A third to two thirds more on a stack, most of it the labels (13 characters each here) and, on
the records, the notes. Not measured: time. The other layers' facts are read once at start (one
query per memory layer); `get` and `scene` add one lookup of link names per record that has
such facts.

**Not built.** Marks for a published overlay (a layer above the base that is not a memory: its
values read as published, which is what they are, but not attributed to that layer); merging or
linking parallel records; `unique` for a name three layers made (`find` still returns three
candidates); notes without a fact; the store in slices and over HTTP; any change to how
single-valued fields compose.

### Retracting, and why (2026-12-03)

Stage 1 of `docs/design/schema-realignment.md`. Code: `memory.rs` (`Retired`, `apply`, `reason`),
`stack.rs` (`history_of`, `HISTORY_BY_DEFAULT`), the two `facts.rs`; tests:
`crates/ros-madair-mcp/tests/reasons.rs`, `crates/ros-madair-emit/tests/memory_facts.rs`. Why: an
agent that learns it filed something wrongly ("a man with a horse's head" was the inn's sign)
should be able to retract or replace the earlier fact and say why, and the agent itself in a
later conversation, another agent reading the layer and a later consolidation pass should all
be able to read what was believed, what replaced it and the reason. Before this, `forget` and
`replaces` kept no reason and the old version was in no read.

**`because`.** A short reason, in the writer's words:

- beside `"forget"`: one for every tile of the call; or per tile, `"forget": [{"tile": ID,
  "because": "…"}, ID]` (a tile's own reason wins over the call's);
- inside a fact that replaces: with `"replaces"`, `"entry"` or `"replace": true`. It is kept on
  the retracted fact AND on the fact that took its place. It is also kept on a fact that
  stands in for a value of the BASE (nothing of the layer's own is retracted there).

It is **optional**. When a retraction or a replacement comes without one, the answer carries
`no_reason` (how many, and how to give it); the tool description asks for it. Refused: more
than 200 characters (`memory::BECAUSE_CHARS`; whitespace is collapsed to one line; the
experimental text cap does not apply to it); a call-level `because` with no `forget`. A
`because` in a fact that replaces nothing is not kept, and the answer says so: under the fact
(`"because": "NOT kept: …"`, telling a first statement or an addition from the same thing said
again) and, since 2026-12-04, once for the call (`"reasons_not_kept"`: how many, which facts,
and that where something was learnt goes in `"note"`). A tile that
goes because the entry it sat under was forgotten takes that entry's reason.

**The journal.** A `forget` line is now `{"op": "forget", "tile_id", "at", "because"?,
"replaced_by"?}` (`replaced_by`: the tile that took its place); a `fact` line may carry
`because`. Both are optional, so an older journal reads as before and an older server reads a
newer journal (it ignores the keys). The journal always kept the retracted fact itself (the
`fact` line is never removed); what is new is that replay keeps it too, as history, instead of
dropping it. A single-valued field keeps its tile id when its value is replaced, so there the
earlier value is the earlier `fact` line of the same tile id with other data.

**What a retracted fact is.** History. It has no tile in the emitted layer, so it is in no
index, and no `query`, facet, `find`, `browse` count or `scene` meets it (tested, for the owner
and for a reader of a stack). It is shown only:

- **on request**: `"history": true` on `get` and `scene` adds `remembered.history`, oldest
  retraction first: `{"was": {field: value}, "note"?, "at", "retracted", "how": "replaced" |
  "forgotten", "because"?}`, with `"tile"` and `"replaced_by"` (tile ids) for one's own and
  `"layer"` in a stack of several memories. A record with nothing live remembered on it then
  has `remembered: {"history": […]}` and nothing else. `remember {"list": true, "history":
  true}` pages through the owner's retracted facts (with the record each was about), including
  those of a record that is wholly gone; the plain list says how many there are (`retracted`);
- **by one marker on a live value**: a remembered fact that took the place of earlier ones says
  `"replaces_earlier": N` and its `"because"` when one was given, in `get`, `scene` and `list`,
  so a reader knows there is history to ask for. A record one layer made lists such a fact
  (it would otherwise be covered by the record-level mark).

**On request or by default** is one constant, `stack::HISTORY_BY_DEFAULT` (`false`): set it to
`true` and `get` and `scene` list the history unless a call says `"history": false`. The owner
decided on request (2026-12-03).

**`at` on every fact.** Every fact listed in `get` and `scene` now says when it was remembered
(before: only where facts competed for a field, or on parallel records). A record one layer
made, whose facts are not listed one by one, says `at` once on the record. This changes a
single-memory answer too (one more key per listed fact).

**In the layer, for a reader of a stack.** The retracted facts are rows of the same optional
store, `memory_facts.parquet`, which gained six columns (the store was unreleased):

| column | type | |
|---|---|---|
| `because` | VARCHAR, NULL | a live row: why it replaced what it replaced; a retracted row: why it went |
| `retracted_at` | BIGINT, NULL | NULL = a live row; else when it was retracted (seconds, UTC) |
| `replaced_by` | VARCHAR, NULL | retracted rows: the tile that took its place; NULL = forgotten outright |
| `graph_id` | VARCHAR, NULL | retracted rows: the record's model (the head may no longer hold the record) |
| `was` | VARCHAR, NULL | retracted rows: the tile's data as it was (node id → value), JSON text |
| `seq` | BIGINT, NULL | retracted rows: the order of retraction (times are whole seconds) |

No new file, **no manifest key, `FORMAT_VERSION` still 8**; every other file of the head is byte
for byte what it is without the history (pinned in the emitter's test). The store is listed and
hashed in the manifest as before, so a reason or an old value altered after signing refuses the
open (tested by rewriting a reason in place). The old VALUE is carried whole, so nothing of a
retraction is lost to a reader: what it said, when it was remembered and retracted, why, what
took its place, and the layer.

- A store written before these columns (every layer emitted between the store's arrival and
  this change) is read as one with no reasons and no history; a layer with no store reads as
  before. The owner's server re-emits its layer at the next start when its journal holds
  retractions (the head is derived from the journal), so the history of retractions made
  BEFORE this change appears too, without reasons.
- A reader built before the store existed ignores the file (it is only re-hashed). A reader
  built between the store and this change reads the live rows by column name and is not
  affected by the new columns, but it does not tell a retracted row from a live one: see "Not
  built, and gaps".

**The tier.** Tested (`a_reason_on_what_a_tier_withholds_does_not_surface`), with a layer written
by someone who reads everything and read under a player's tier: a reason on a fact of a
withheld field, on a fact of a withheld model's record, on a forgotten link into a withheld
model, and on a READABLE fact that replaced a withheld one, is shown on no tool, with or
without `"history"`. The cut is made where the notes' is: the reader drops retracted rows of
excluded field groups and models (a retracted row whose model cannot be told is dropped), and
the server keeps only fields and link targets the caller reads; and a live fact loses its
`because` and its count when the fact it replaced is withheld (either place). A reason's own
words are free text, like a note's: nothing checks what was written in one on a readable field.
Reasons are **not searchable**, for the reasons notes are not. An emit that applies a tier
writes a retracted row only when the tier lets it through (its model and field group are not
excluded and the value it held names no link the link cut removes), and otherwise leaves it out
whole; until 2026-12-03 it wrote none (`memory-layer-tier.md`, "History").

**A new record under a name another model has.** `{"new": {"model": "place", "name": "The
Horse-Headed Man"}}` when a Person of that name exists (the name folded as `find` folds it; in
the stack, or made earlier in the same call) is refused with the candidates, saying: use the
existing record by its id, or pass `"separate": true` in `"new"` if this is a different thing
of the same name. This is the guard against quietly filing one thing twice under two kinds. It
is a flag of its own: `"allow_duplicate"` (the same model) does not lift it. The candidates
come from the lookup `find` uses, so a record the tier withholds is neither a reason to refuse
nor named (tested: the same call succeeds through the tier and is refused, naming the record,
without it).

**Cost in bytes** (one run by hand, 2026-12-03, on a copy of the probe's first-run Wren layer
stacked with Corvin's and Isolde's: the NPC "Sister Alda", three remembered facts, of which one
was then replaced with a reason and one forgotten with a reason; characters of the answer
without `source`):

| call | before the two retractions | after | after, `"history": true` |
|---|--:|--:|--:|
| owner: `get` | 1,373 | 1,139 | 2,332 |
| owner: `scene` | 1,653 | 1,317 | 2,510 |
| reader of the stack of three: `get` | 1,002 | 982 | 1,820 |
| reader of the stack of three: `scene` | 1,330 | 1,184 | 2,022 |
| the same stack, server built from `88b6a78`: `get` / `scene` | 567 / 806 | 484 / 641 | (no such option) |

The default answer got SMALLER here because a fact went; what the change itself adds by default
is `"at"` on every listed fact (29 characters each), `"replaces_earlier"` (21) and the reason
(its length plus 13). The history costs about 280 characters a retracted fact in this layer,
most of it the old value, the note and the reason. The layer on disk: 108,684 bytes before,
115,689 after, of which the store went from 6,094 to 13,356 (26 retracted rows, 24 of them
rebuilt from the journal as it was).

**Not built, and gaps.**

- A layer with history and NO live fact emits no head (no facts, no overlay, as before): its
  history is then in the journal only.
- A record no layer holds any more (all its facts forgotten) has its history in the journal and
  the store, readable by its owner with `list`; a reader of a stack has no record to ask about.
  `get` of the old id is still "no record" (stage 2 of the realignment note).
- A reader built between the store's arrival and this change (unreleased) would list a
  retracted row of a single-valued field as a second, older fact on the live tile, since such a
  row shares the live tile's id. Not run; read from that reader's SQL.
- `because` is not asked for when a fact is merely added, and a write does not return the
  record's earlier remembered facts.
- Not in an offline slice, not over HTTP (as for the rest of the store).

### Corrections: three faults a long session exposed (2026-12-04)

`bench/mcp-scene/long-session/RESULTS.md` ("What the consolidation pass did") reported three
faults of `remember`. Each was traced to the calls that showed it in that experiment's
transcripts, reproduced in `crates/ros-madair-mcp/tests/corrections.rs` on a fixture shaped
like that session's models (`tests/support/notes_world.rs`: every model has a single-valued
`name` and `description`; a Document's `refers_to` is a list-valued group whose one entry
holds a list of links), and fixed in `memory.rs`. No file of a head changed: no column, no
manifest key, `FORMAT_VERSION` still 8, and the journal has no new key or line kind.

**1. A description given when a record is made could not be replaced.** Accurate, in every
run of arms B and C. The calls: a record made with `"description"` in `"new"`; later
`{"about": ID, "set": {"description": "…"}, "replace": true, "because": "…"}`.

- *Cause.* The name and description of `"new"` were record PROPERTIES: kept only in the
  journal header of each of the record's facts and emitted as the entry row. The `description`
  FIELD of the model was a different thing with no value, so the correction was a first value
  of an empty field: `"nothing to replace: 'description' had no value on this record"`, the
  reason answered `"NOT kept"`, a tile written beside. Nothing ever updated the header from the
  field, so `get` and `scene` kept the first text on top (it is the row's `description`) with
  the correction under `fields`, and the text index kept matching the first text. The NAME had
  the same fault (`"set": {"name": …}` wrote a tile and renamed nothing; no run tried it). A
  description given again in `"new"` replaced the header's without a word and without history.
- *Fix.* "A made record's name and description", above.
- *Journals written before the fix* hold the first text in the headers only, the later one in
  a tile, and no reason (it was never journalled). `settle_made` recognises the shape (a fact
  holding the field whose own header states another text) and gives the first text its place
  in the history: retracted when the field's first value was remembered, replaced by it, no
  reason. Derived at every start; the journal is not rewritten. Run by hand on a COPY of run
  c3's memory directory: the record "Hearsay: Hroth set the fire at Hollowmere" reads the
  withdrawal on top and in the field, the hearsay in `"history"`; the layer's history went from
  65 retracted facts (the server the experiment ran) to 79, the 14 more being first
  descriptions, none with a reason; the journal still has its 214 lines. The six layers of
  arms B and C hold 69 such descriptions (10, 10, 8, 15, 12, 14: a live `description` tile
  beside a different first text, counted in their journals). One edge: where such a journal
  also FORGOT the later value, the record showed its first text again; it now shows none (the
  first text is history, replaced by the value that was then forgotten). No run did this.
- *Before* (the test at commit `9c53372`, and the transcripts): `"replace": "nothing to replace:
  'description' had no value on this record"`, `"because": "NOT kept: this fact replaces
  nothing, …"`, and `get` answering `"description": <the first text>` with the correction
  under `"record"`.

**2. `"replace": true` on a list field dropped the layer's own earlier links.** Accurate as to
what happened, and the tool did what this document said. Both cases (run c3, consolidation
passes 4 and 7) are one call shape: ONE fact that corrects `description` and also sets
`refers_to`, with `"replace": true`. The flag applies to every field group of the fact, and on
a list-valued group it replaces the layer's own entries: the earlier `refers_to` entry (one
tile holding two or three links) went. The answer said `"your 1 earlier entry here was
replaced (see "replaced")"` and a tile id: not what the entry held, nor that a list had lost
links. No other call shape lost entries in the six runs (every answer with `"replaced"` was
checked against the journal).

- *Fix: the answer and the description, not the meaning.* See "Entries", above (`"replace"`
  with count, names and the two alternatives; `"removed"` on the tile and on the call). The
  tool description now says REMOVES, that the flag covers every field of the fact, and to send
  two facts.
- *Found beside it and fixed the same way:* a value set for a list held in ONE entry replaces
  the whole list, so `"entry": {"refers_to": "A"}, "set": {"refers_to": "C"}` on an entry
  holding A and B dropped B without a word. Now `"no_longer_says"`.

**3. Reasons not kept ("replaces nothing").** The count is right (34 in the 27 passes; 62
over all six runs' calls) and "silently" is not: every one was answered `"because": "NOT kept:
this fact replaces nothing, …"`. Of the 62, 58 are fault 1 (a `description` set on a record
this layer had made with one; one of them a dry run: with fault 1 fixed these ARE replacements
and keep their reason), 2 are a first value sent with `"replace": true` (`status`,
`location`), 2 are an entry named with `"entry"` and set to what it already said. Of the 34 in
the passes, 32 are fault 1 and 2 the restated entries.

- *Decided by this document:* "A `because` in a fact that replaces nothing is not kept, and the
  answer says so" stands. A reason is the reason an EARLIER fact was wrong; the stores, the
  marker (`replaces_earlier` with `because`) and the tier's cut of a reason (a live fact loses
  its `because` when the fact it replaced is withheld) all read it that way.
- *Fix.* The answer is harder to miss and says which case it is: see "Retracting, and why".
  Nothing of an unkept reason is stored, on the fact or in the journal.

**Choices made here that are the owner's (PROVISIONAL).**

1. *A value given in `"new"` is still not a fact of its own.* It becomes one when it is first
   corrected. The alternative is to write the name and description of every new record as
   tiles of the model's fields when the record is made: they would then be listed, forgettable
   and found by a filter on the field from the start, at the price of one or two more facts
   per new record (every count in an answer and in the benches moves). Not taken because it
   changes every creation, not only corrections.
2. *An unkept reason stays unkept* (fault 3). The alternative, a reason kept with whatever fact
   it came with, changes what `because` means on a live fact for every reader and for the
   tier's cut; it loses no text, which the present rule does when the caller does not send it
   again as a `note`.
3. *`"replace": true` still applies to every field of a fact* (fault 2). The alternative is to
   leave a list-valued group alone when the same fact also sets a single-valued one, or to
   refuse that mix; either would have prevented both losses, and either changes what the flag
   is documented to do.
4. *Setting a made record's description (or name) to another text without `"replace": true` is
   now refused*, where before it was written beside the first text. This is the rule every
   single-valued field has.

**Found nearby, not changed.**

- *A BASE record's name or description corrected by its field* (`"replace": true`) shows in
  the field, in queries and under `remembered`, but the entry row is restated from the base
  ("Entry rows"), so `get` and `scene` keep the base's text on top and `find` still matches
  it. Run by hand on the fixture. The same look as fault 1, another cause: the row of a base
  record is the base's by design. Whether a remembered stand-in should also restate the row is
  a decision about canon, not a repair.
- *`forget` of a value given in `"new"`:* not possible before a first correction (choice 1).
  After one, forgetting the live value removes the description.
- *A correction in a grafted field* and *a correction under a tiered session* (the experiment's
  runs were tiered: the player's head) behave as any other; both are now pinned
  (`tests/graft.rs`, `a_valid_graft_and_writes_to_its_fields`; `tests/corrections.rs`,
  `a_correction_under_a_tiered_session_…`). Neither failed before the fix except through
  fault 1.
- *A fact that stands in for a BASE entry and says exactly what the base says* is counted as a
  replacement and keeps a `because` (the base's value is not compared).
- A made record whose model composes its name from several fields (a descriptor template with
  more than one placeholder) has no ONE name field: its name is corrected by none of this.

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

**Rumour and canon.** (For the server's OWN layer; other memory layers in the stack are marked
the same way with their layer named, see "Reading a stack of memories".) Built as the design
asked, from the journal (the layer knows its own tiles): `get` and each `scene` record carry `remembered: {record?: true, facts: [{tile, fields,
note?, stands_in_for?}]}`; a `scene` link target or source carries `"remembered": "link"` (the
link was remembered) or `"record"` (the record at the other end exists only in memory); a
timeline entry `true` (THAT date was remembered: a base date of the same field on the same record
is not marked) or `"record"`; `query` rows and `find` candidates `"remembered": "record" |
"facts"`. Absent key = the base's. `"facts"` on a `query` row or a `find` candidate says the
record carries remembered facts, not that the match rests on one. One imprecision: a tile that
stands in for a base entry carries the entry's unchanged fields too, so a link the base also
states reads as `"remembered": "link"` once another field of its entry has been changed.

**Forgetting.** `forget` and `replaces` take tile ids; `forget` only of the layer's own facts.
The journal gets a `forget` line (with the reason, see "Retracting, and why") and the overlay
is re-emitted without the tile, which is how a contributing layer "removes" its own; the fact
stays readable as history. A tile id that is not the layer's own is refused with the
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
  (As built, 2026-12-03: that is the READER's cut and the tool's check. What the layer's files
  hold, and what may be handed to a tiered reader, is `memory-layer-tier.md`.)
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
