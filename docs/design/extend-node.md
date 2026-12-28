# `extend`: a memory layer adds one node to a model, and the `map` in `overview`

*2026-12-05. **As built**, on `feat/extend-node` (from `feat/onto-expansion` `281b092`),
alizarin-core `=2.0.0-alpha.154`, format 8 (unchanged). It sits beside `graft`
(`branch-graft.md`), which it does not change. Code: `crates/ros-madair-mcp/src/extend.rs` (the
tool, the one place an extension is decided, replay), `map.rs` (the `map`), `branch.rs` (the
ontology and the base check now held by the session; replay of grafts and extensions in journal
order), `memory.rs` (the journal line), `tools.rs`, `protocol.rs`, `main.rs`, `config.rs`. Tests:
`crates/ros-madair-mcp/tests/extend.rs` (9 tests).*

*Each claim is **[run]** (a test asserts it), **[by hand]** (run once against the Cairn base, not
in a test) or **[read]**. Choices that are really the owner's are marked **PROVISIONAL** and
listed at the end.*

## What it is for

An agent learns something that fits no field of the model and no published branch (a nickname).
`extend` adds ONE node to the model in the agent's own layer: a field that holds a value, or a
field group that holds none and under which later `extend` calls put fields. The agent states the
node's ontology class and the ontology property that runs to it from its parent. The record keeps
its model and its id.

The order of preference, said in the server instructions and in the tool's description **[run]**:

1. a field the model already has;
2. a published branch (`graft`): it is reusable and can be grafted into more than one model;
3. `extend`, for a single node that neither covers.

## Starting it

`extend` needs `--memory` and `--ontology`. It does **not** need `--branches` **[run]**. The
session now holds the ontology and the check of the base's own models against it
(`Session::ontology`, a `branch::Checked`), whether or not a library is attached; the library keeps
a reference to the same ontology and a copy of the same check, so `graft` behaves as it did
(`tests/graft.rs` passes unchanged) **[run]**. `main.rs` loads the ontology once: for the
expansion, then for the session.

Like `graft`, `extend` is offered only when the base's own models agree with the ontology
(`check_base`). Where they disagree the tool is not listed, a call is refused with the count, and
`overview` says so under `"memory"."extending"` and lists what disagrees under
`"memory"."base_ontology"` **[run]**.

## The tool

Arguments (unknown ones are refused **[run]**):

| argument | meaning |
|---|---|
| `into` | the model, by name, slug or graph id |
| `at` | optional: the alias of the node to attach under (the model's root alias, or a field group) |
| `name` | the field's label ("Nickname"), 1 to 80 characters |
| `alias` | optional; otherwise made from the name: lower case, each run of other characters one `_` |
| `class` | the ontology class of the new node |
| `property` | the ontology property from the parent to the new node |
| `type` | `text`, `number`, `date`, `duration` (with `unit`), `relative-time` (with `unit` and `epoch`), `bool`, `link` (with `to`), `group` |
| `unit` | for a duration or relative-time: `second`, `hour`, `day`, `month` or `year` |
| `epoch` | for a relative-time: the named moment its values are counted from |
| `to` | for a link: a model, or a list of models |
| `many` | optional: a record (or an entry of the parent group) holds several |
| `because` | one sentence, at most 200 characters, as for `graft` |
| `dry_run` | check and say what would be added; write nothing **[run]** |

`class` and `property` may be a full IRI or a short form (`E41`, `E41 Appellation`,
`crm:E41_Appellation`, `P1`). They are settled with `ros_madair_resolve::onto::distinct_matches`,
the function `fields.rs` settles a short form with, over every class and every property of the
ontology. One match is used; none is "the ontology has no class 'X'"; several is a refusal that
lists them and asks for the full IRI (`is identified by` names both `P1` and `P87`) **[run]**.
The journal and the answer carry the full IRIs.

Types and the alizarin datatype each becomes: `text` `string`, `number` `number`, `date` `edtf`,
`bool` `boolean`, `link` `resource-instance`, `term` `concept`, `terms` `concept-list`, `group`
`semantic`, and `duration` and `relative-time` as themselves (alizarin's datetime extension;
the node config is `{"unit"}` and, for a relative-time, `{"unit", "epochDefault"}`, checked by
the extension's own handler). Their values are written and queried as ISO 8601 durations and
stored as whole ticks of the unit. These are all datatypes `remember` writes
(`memory::unwritable`).

A `term` or `terms` field takes its terms from a collection the head ALREADY has, named with
`"collection"` (its label, in any case, or its id). The node's config is `{"rdmCollection": id}`
and the journal line keeps the id (`Extend::collection`), so a replay makes the same node. A
missing or unknown collection is refused with the head's collections and their sizes; so is a
head that does not say which terms are in which collection, and `"collection"` beside any other
type **[run]**. `extend` makes no collection and adds no term to one: a field on a new
vocabulary, and a new term, are not built. Geometry and `reference` are not offered.

The answer (`"extended"`, or `"would_extend"` on a dry run) says the model, the parent (`at`,
`at_class`), the property, the new field's alias, label, class and type, `holds` (one or several,
per record or per entry of the parent group), which field group it is in, and the note that it is
a field of this model in the caller's layer only, set with `remember` **[run]**.

### Where it goes

The parent is the model's root or a field group (a `semantic` node). A node that holds a value is
refused as a parent **[run]**. The parent must have an ontology class **[run]**, and
`Ontology::check(parent classes, property, [class])` must pass: the rule a graft is checked by,
the literal-class rules included **[run]**. alizarin's `AddNode` then checks the same edge again
under `strict_ontology` and makes the node.

`at` left out: every node the edge is valid under is collected (`extend::valid_parents`: the root
and the field groups that have a class, less what the tier withholds).

- Exactly one: it is used, and the answer says so in `"chosen"` **[run]**.
- None: refused, with the property's declared domain and range, the properties valid from the
  model itself to the class, and "is valid under: no node" **[run]**.
- Several: refused, listing them, asking for `at`. The root is not preferred over a nested node
  **[run]**. Against the real CIDOC CRM this is the common case for a broad property: `P1` runs
  from `E1 CRM Entity`, so every classed node is valid **[by hand]**.

A refusal of the edge names: the property's declared domain and range; the properties that WOULD
be valid between that parent and that class; and the nodes of THIS model under which this
property and class would be valid ("In NPC, P87_is_identified_by to E41_Appellation is valid
under: home_group (E53 Place)") **[run]**. The last is also added to the refusals for a parent
with no class, a parent that holds a value and an `at` that names no node.

### Field groups and how many

This follows alizarin's `AddNode` and adds nothing to it:

| attached under | `many` | field group of the new node |
|---|---|---|
| the model itself | no | its own, holding one per record |
| the model itself | yes | its own, holding several per record |
| a field group | no | **the parent's**: it is one more field of that group's entries |
| a field group | yes | its own, nested under the parent's, holding several per entry |

The same table holds for a `group`. A group that joins its parent's field group has no entries of
its own; a value under it (not `many`) is again a field of the outer group's entries.

Every row is exercised with `remember`, `get`, `browse` and the `overview` field list **[run]**:
a value under the root; a value that joins a group the base already has entries of (set on an
existing base entry with `"entry"`, the entry's other fields carried over, and as part of a new
entry); a value with a list of its own under a group; a group under the root, single and
several; a group under a group, joining and with its own field group, each with a value under it.
No case is refused for want of support. One display effect: an entry written before a joining
inner group was added shows that group as `{}` in `get` **[run]**.

### Refusals **[run]**

No memory directory; no ontology; a base that disagrees with the ontology; no such model; a model
the tier withholds (the reader's own wording); an `at` in a field group the tier withholds
(graft's wording: "denied: 'x' is out of scope for this tier (nodegroup '…' was excluded at
emit)"); no such node; a parent that holds a value; a parent with no class; an edge the ontology
refuses; a class or property the ontology lacks, or a short form that names several; a type not
offered; a link without `to`, `to` on anything else, `to` naming no readable model (a withheld
model is worded exactly as one that does not exist); an alias the model already uses (nothing is
renamed; when the node is the layer's own identical extension the refusal says it is this same
field); an alias that is not lower-case letters, digits and `_`; a reason over the limit; a
conflicting extension in a lower layer (below). A refusal journals nothing and leaves the models
as they were.

## Ids (rule 6)

alizarin's `AddNode` derives the node id from the graph id and the alias alone:
`generate_uuid_v5(("graph", graph id), "node-" + alias)`. A field group the node owns has the
node's id; otherwise the node is in the parent's field group, whose id already exists. Nothing
random and nothing positional enters. **[read]** (`graph_mutator.rs`, `apply_add_node`).

So the ids are deterministic from the inputs, and this is relied on, in three steps:

- `extend::plan` computes the node id and the field group id itself and refuses if what alizarin
  made differs **[read]**; the test asserts the id equals the derivation **[run]**.
- The journal line keeps both ids all the same.
- Replay makes the node again and refuses to attach the memory when the ids are not the
  journalled ones ("it now gives the field the node id … and the journal says …"). Tested with a
  journal edited to another id **[run]**.

A reopened session's model graph is equal, to the byte, to the graph the extensions were made on
**[run]**; on the Cairn base the value read back after a restart is the value written **[by hand]**.

One consequence: the id does not depend on the parent, the class, the property or the type. Two
layers that add `nickname` to one model give it one id whatever else they say. Hence the next
section.

## The journal, and replay

A new line kind, `"op":"extend"` (`memory::Extend`): `graph_id`, `at_node`, `at_alias`, `alias`,
`name`, `class`, `property`, `datatype`, `many` (when true), `to` (when a link), `config` (when a
duration or relative-time), `node_id`,
`nodegroup_id`, `at`, `because`. Nothing else is stored: no manifest key, no file in the head,
`FORMAT_VERSION` unchanged.

At start the journal's grafts and extensions are replayed **in journal order, interleaved**
(`Session::replay_schema`), so an extension may sit under a grafted group and a branch may be
grafted under an extended group **[run]**. Replay is all or nothing: on any failure the models
replaced so far are put back, the memory is not attached, and the reason is given **[run]**: the
model or the parent node gone; ids that differ. (No ontology is needed to replay an extension,
from 2026-12-16: `overview` then says the added fields were not checked.) An edge no longer valid under the
ontology now given, or under a host reclassed since, does NOT stop it (from 2026-12-15): a replay
is not checked against the ontology, and `overview` lists the field under `source.schema_drift`
(`drift.rs`) **[run]**. A journal put in another order does not replay (the parent is not there
yet) **[run]**. A handed model graph that already carries the identical node is accepted and
left as it is **[read]**.

The memory's fingerprint (what decides whether the emitted head is stale) includes the
extensions: when a layer has any, the whole ordered list of grafts and extensions is added to it.
A layer with grafts only has the fingerprint it had **[read]**; reopening re-emits nothing
**[run]**.

`overview` lists the layer's extensions under `"memory"."extended"` **[run]**.

## A lower layer that extended the same model (rule 8)

As for grafts, the evidence is the journal lying beside a lower layer
(`Session::layer_extensions`); it is unsigned, used to refuse and to report, never to change what
is read. For a lower layer's extension of the same model with the same alias:

- another parent, class, property, type or `many`: refused, naming the layer and what differs
  ("added a field 'nickname' to NPC under 'npc' (here: 'home_group')") **[run]**;
- the same in all five: allowed, and the answer says so (`"same_field_as"`, `"matches"`). The
  two layers' values then read as one field **[run]**.

Before the upper layer extends, `overview` reports under `"source"."schema_not_in_use"` the lower
layer's extension as not in use and counts its values that are not shown **[run]**.

## The tier **[run]**

- A model the tier withholds: `extend` into it is denied in the reader's words; it is not listed
  among the models in any refusal; as a link target it is worded as a model that is not there.
- A field group the tier withholds, and any node under one: never collected as a parent, never
  named in "valid under", and `at` naming it is denied in graft's wording.
- Not covered: an alias that exists only on a withheld node is refused as taken, which tells the
  caller the alias exists. `graft` has the same property for a branch's aliases.

## The `map` in `overview`

`overview` gains `"map"`: one line per model the caller may read and per branch on offer.

```
"NPC": "E21 Person [ties (E13 Attribute Assignment)] | P2 > Background (background); P74 > Place (home); P107i > Group (member_of); P141 assigned > NPC|PC (tie_with)"
```

A line is: the root's ontology class; in `[…]` the field groups that have a class, as
`alias (Class)`, nested `{…}` as the model nests them; after `|` the links to other models, one
per ontology property, as `PROPERTY > Model (the link fields that carry it there)`, several
target sets separated by commas. Branches are under `"branches"`, with `"branches_note"`: they
are branches, and a branch can be grafted into any model whose class its attaching property
allows. Branches are listed only where grafting is offered **[run]**.

Tier: a withheld model has no line and is not named as a target (a link all of whose targets are
withheld shows `?`); a withheld field group and everything under it is left out **[run]**.

Where no model carries any ontology term the line is the links alone and the legend says so
**[read]**.

### Size

On the Cairn base (21 models, no library): **2,986 bytes** as compact JSON, of which the 21
lines are 2,793 **[by hand]**. The first form measured 4,207 bytes. What was cut to come under
3 KB:

1. A link names at most three target models and counts the rest (`Rule|Roll Table|Item Type|+5`)
   **[run]**.
2. A property is given by its readable name (`P74 has current or former residence`) the first
   time the map names it, and by its code alone (`P74`) after that; a property with no code is
   always whole. Lines are in name order, the order the answer lists them in **[run]**.
3. The same for a field group's class (`text_refs (E33)` after the first). A model's own class is
   always whole **[run]**.
4. The labels `groups:` and `links:` were dropped for brackets and one `|`.
5. The legend was shortened to one line.

Never in it: value fields, field groups without a class (unless a classed group lies under one),
record counts.

## Not built

- **The schema carrier.** As for grafts: a reader of the emitted layer that was handed the base's
  graphs does not know the added field. `--cut-memory-to` copies carry no journal.
- **A new vocabulary, and a new term.** A term field uses a collection the head has; a memory
  layer carries no vocabulary of its own. Also not said: `overview`'s drift does not report a
  collection that has since gone from the base.
- **Geometry and `reference`** fields. `terms` is the one list datatype; for every other type
  `many` is the field group's cardinality.
- **Undo, rename, change.** An extension cannot be removed or altered; the tool says so.
- **Coherence of class and type.** A `link`'s class is not checked against the classes of the
  models in `to`; a `text` field may have a non-literal class (`E41 Appellation`, as Arches models
  do); a `group` may be given a literal class (nothing can then go under it).
- **A lower layer's GRAFT that uses the alias** is not looked for; only its extensions are.
- **Lower layers without a journal beside them** are not known to have extended anything (as for
  grafts).
- **The `+N` cap and the code-after-first-use rule on the real Cairn map** are in a test for the
  scene world, and were read by eye on Cairn; no test pins the Cairn byte count.

## Provisional choices (the owner's to confirm)

1. **The tool is named `extend`** and is a tool of its own, not an action of `graft` or `remember`.
2. **`date` makes an `edtf` node**, not a `date` node: it reads everything `date` does and
   uncertain or approximate dates too.
3. **`many` is the field group's cardinality** for every type. A link that holds several is a
   `resource-instance` field in a field group of cardinality `n`, not a `resource-instance-list`.
4. **A single value under a field group joins that group** (alizarin's rule). The alternative,
   always a field group of its own, would keep the base's entries untouched but would not put the
   value in the entry it describes.
5. **A `group` follows the same table**: not `many` and under a group, it has no field group of
   its own (`is_collector` is not forced).
6. **`at` left out with several valid nodes is always a refusal**, also when one of them is the
   root. With the real CRM and a broad property this makes `at` necessary in practice.
7. **A same-alias extension by the layer itself is a refusal**, not a no-op (graft's second call
   is a no-op). The refusal says it is the same field.
8. **What "the same definition" compares** against a lower layer: parent node id, class,
   property, datatype, `many`. Not the label, and not a link's targets.
9. **The ids are journalled although they are derivable**, and replay refuses on a mismatch
   rather than adopting the new ids.
10. **A handed graph that already carries the identical node** is accepted at replay.
11. **Alias rule**: lower-case letters (any script), digits, `_`; starts with a letter; at most
    60 characters. The default from the name keeps non-ASCII letters.
12. **The extended node** is made with `hascustomalias: true`, no card and no widget, and no
    description.
13. **The fingerprint** adds the ordered list of grafts and extensions only when the layer has an
    extension, so a layer with grafts only keeps its head.
14. **`overview` on a server with the ontology and no library** says the base check under
    `"memory"."base_ontology"`; with a library it stays under `"memory"."branches"`.
15. **`schema_not_in_use`** now also lists a lower layer's extensions, and its `"means"` text
    mentions `extend`.
16. **The map's form**: every choice under "Size" above; the legend's wording; groups without a
    class omitted; the map present on every server, with or without a memory directory; branches
    in it only where grafting is offered.
17. **Refusals for a missing class, a value parent and an unknown `at`** also carry the "valid
    under" list, which the brief asked for only on a refused edge.
