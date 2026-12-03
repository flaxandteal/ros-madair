# `graft`: a memory layer adds a published branch to a model

*2026-12-03. **As built**, on `feat/branch-graft` (from `feat/multihop` `46eed8c`), alizarin-core
`=2.0.0-alpha.153`, format 8. It follows the spike `branch-graft-spike.md` and the owner's
decisions of 2026-12-03 in `schema-realignment.md`. Code: `crates/ros-madair-mcp/src/branch.rs`
(the library, the checks, the tool, replay, what a reader lacks), `memory.rs` (the journal line),
`stack.rs` (values under unknown field groups), `config.rs` and `main.rs` (the options). Tests:
`crates/ros-madair-mcp/tests/graft.rs` (7 tests, and one against the real Cairn models that is
run on request).*

*Each claim is **[run]** (a test asserts it), **[by hand]** (run once, not in a test) or
**[read]**. Choices that are really the owner's are marked **PROVISIONAL** and listed at the end.*

## What it is for

A record keeps its one model and its id. When an agent learns something that fits no field of
the model ("a man with a horse's head has a *sign*"), it does not move the record to another
model. It grafts a **branch** (a small reusable group of fields, published by the base) into the
record's model, in its own memory layer, and then files the value under the grafted fields with
`remember` as under any other field.

What this does **not** do: change the base, change a record's model, let an agent declare a
field of its own, or tell other readers about the new fields (see "What another reader sees").

## Starting it

```text
ros-madair-mcp --layer <base> --graphs <dir> --memory <dir>
               --branches <dir> --ontology <rdfs file> [--ontology <rdfs file> …]
```

| flag | environment | |
|---|---|---|
| `--branches <dir>` | `RM_MCP_BRANCHES` | the branch library: a directory of branch graph files |
| `--ontology <file>` (repeat, base first) | `RM_MCP_ONTOLOGY` (`:`-separated) | the base's ontology as RDFS/XML |

- `--branches` without `--ontology` is an error at start (exit 2): nothing is offered that has
  not been checked. So is `--ontology` without `--branches`, and `--branches` without `--memory`
  (a graft is a write to the memory layer). **[run, `branch_options_flag_and_environment`]**
- **The server held no ontology before this.** The brief says "the ontology the server holds";
  it held only the classes and properties written on the model graphs, and the optional
  `--expansion` lists. alizarin's `OntologyValidator` needs the RDFS itself, so the ontology is
  a new input. **PROVISIONAL (1).**
- Without `--branches` the server is exactly as before: no `graft` in the tool list, nothing
  about branches in `overview` or the instructions, and a call to `graft` is an unknown tool.
  **[run]**

## The library

A directory of `*.json` files, **one branch per file** (the file's content hash is what a graft
records). A file is `{"graph": [ … ]}` or a bare graph, as for model graphs; a file whose name
starts with `_` is skipped.

Each branch is checked **once, when the server starts**, against the ontology. A branch that
fails is **not offered**, and the reason is printed to stderr and listed in `overview` under
`memory.branches.not_offered`. **[run, `the_library_offers_only_checked_branches_and_says_why_not`]**

| Not offered when | The reason given |
|---|---|
| the file is not JSON, or not a graph | `it is not JSON: …` / `it is not a graph: …` |
| the file holds several graphs | `it holds N graphs: a library file is one branch …` |
| it is a resource model | `it is a resource model, not a branch (isresource is true)` |
| it was never published | `it is not published (no publication.publicationid)` |
| its root has no field group, or the group states no cardinality | `it has no field group for its root …` / `its root field group states no cardinality ("1" or "n") …` |
| a node has no alias, or two share one | `node … has no alias` / `alias '…' is in it twice` |
| a node has no class | `node 'x' has no ontology class` |
| a node's class is not in the ontology | `node 'x': the ontology has no class '…'` |
| an edge has no property | `edge 'a' -> 'b': no ontology property` |
| an edge's property is not valid for its two ends | `edge 'a' -> 'b': Property 'p' is not valid for domain class 'A' (declared domain: B)` (alizarin's words) |
| a node has no edge into it, or several; or is in no field group | `node 'x' has N edges into it (a branch is a tree: exactly one)` |
| its graph id is a model's | `its graph id is the id of the model 'NPC' (alizarin derives a graph id from the name alone: …)` |
| another entry has the same graph id, or the same name | `another library entry has the same graph id …`. **Neither** is offered, so which one a graft means never depends on file order |

The edge check is alizarin's `OntologyValidator::validate_edge_multi(classes of the one end,
property, classes of the other)`. alizarin passes an empty property and a node without a class;
here both are refusals. alizarin reports a property the ontology does not have as "not valid
for domain class … (declared domain: none)"; here it is said plainly: `the ontology has no
property '…'`.

**`overview` lists the branches** under `memory.branches`:

```json
{"how_to_read": "…",
 "offered": [{"name": "Sign", "root_class": ["urn:o/Sign"], "holds": "one per record",
              "fields": "sign_kind term [Kind via has_kind]; sign_meaning text [Meaning via has_meaning]; sign_seen_at link [Place via seen_at]; sign_sightings+{sighting_note text [Meaning via has_note]} [Sighting via has_sighting]"}],
 "not_offered": [{"file": "odd.json", "name": "Odd", "why": "…"}]}
```

Classes and properties inside a branch are shown by their last segment; the root class is
given in full (it is the range the attaching property must have). It is under the same switch
as the field list: with `--memory-fields off`, `offered` is a list of names. What is not
offered is always listed. **[run]**

**Size, measured.** The fixture branch above (5 fields): 286 bytes; the legend, once: 376
bytes. **[run, printed as `SIZE|`]** On the real Cairn head (21 models) with one branch of two
fields offered and one rejected: the `branches` block is 923 bytes of an `overview` of 21,446
(the field list is 7,566). The `graft` tool's entry in `tools/list` is 2,101 bytes (`remember`'s
is 6,993); the instructions gain one sentence, about 300 bytes. **[by hand]**

## The tool

`graft` is a tool of its own, present only on a server with both a memory directory and a
library. **PROVISIONAL (2):** it could have been an action of `remember`. It is separate
because (a) `remember` is one all-or-nothing call over facts, and a call that both changed a
model and set fields of the changed model would need an order of its own; (b) a server without
a library keeps a tool list and a `remember` description that are byte for byte what they were;
(c) a schema change is rarer and heavier than a fact and reads better as a separate decision.

```json
{"branch": "Sign", "into": "npc", "property": "urn:o/has_sign",
 "at": "ties", "because": "a man with a horse's head is a sign, not a body part", "dry_run": false}
```

- `branch`: its name (case does not matter) or graph id.
- `into`: the model, by name, slug or id.
- `at`: the alias of a field group to attach under. Left out: the model itself (its root).
- `property`: the ontology property from the attach point's class to the branch's root class.
- `because`: one sentence, at most 200 characters (the limit `remember` has).

What it does, in order: finds the branch and the model; applies the tier; checks the attaching
edge; checks whether the branch is already there; checks the layers below; checks the names;
runs alizarin's `AddSubgraph` **with no id suffix and no alias prefix**; journals the graft;
re-emits the layer from the grafted model graph (when the layer holds facts); and reads through
the new stack. A refusal leaves the journal and the models as they were (every refusal test
checks both). **[run]**

The answer: `grafted` (branch, model, attach point, property, `holds`, the fields as `remember`
takes them, `because`, and `same_fields_as` when a lower layer grafted the same), `memory`
(facts, grafts, milliseconds) and a note.

After a graft **[run, `a_valid_graft_and_writes_to_its_fields`]**:

- `browse` lists the fields under the kept branch root (`sign.sign_meaning`) with class and
  property; `overview`'s field list has them (`sign{sign_kind term; sign_meaning text;
  sign_seen_at link > Place}`), and `memory.grafted` says what the layer grafted, when and why.
- `remember` writes them like any field: a string, a concept (checked against the field's
  vocabulary), a link (checked against the models the field allows), a nested field (filed
  under the record's sign), and the three fields of the root group as ONE entry.
- A value is moved from an old field in one call: the new fact, `"forget": [old tile]` and
  `"because"`. The old value leaves every read and is kept as history with the reason.
- `get`, `scene`, `query` (has a value; a term or a narrower one; a link by its property) and
  `find` read the values.
- One Sign per record (the branch root's cardinality): a second is refused unless it replaces.

### Refusals

Each ends `Nothing was written`. `Being`, `Sign` and so on are the fixture's classes.

| Refused | The message (from the tests) |
|---|---|
| no `property`, or a blank one | `graft: "property" is required: the ontology property that runs from 'npc' of NPC (Being) to the root of branch Sign (Sign). Valid from Being to Sign: urn:o/has_omen, urn:o/has_sign.` |
| the property's domain does not fit the attach point | `graft: Property 'has_sign' is not valid for domain class 'Place' (declared domain: Being). 'has_sign' is declared from Being to Sign; here it would run from 'place' of Place (Place) to the root of branch Sign (Sign). Valid from Place to Sign: urn:o/has_omen.` |
| its range does not fit the branch root | the same shape: alizarin's sentence, the declared domain and range, the valid properties |
| a property the ontology does not have | `graft: the ontology has no property 'urn:o/has_portent'. Here it would run from … Valid from Being to Sign: …` |
| no property leads from this class to this branch | `… The ontology has no property that runs from Being to Kind, so this branch cannot be attached here.` |
| the attach point has no class | `graft: 'home_group' of model NPC has no ontology class, so no property from it to branch Sign can be checked against the ontology, and nothing unchecked is grafted.` |
| an unknown branch | `graft: no branch 'Omen' is on offer. Branches on offer: Lone, Sign.` |
| a branch the library holds and does not offer | `graft: no branch 'Odd' is on offer. 'Odd' is in the library (odd.json) but is NOT offered: <why>. Branches on offer: …` |
| an unknown model | `graft: no model 'beast'. Models: NPC, Place.` (a model a tier withholds is not in the list) |
| an unknown attach point | `graft: model NPC has no node 'nowhere'. Attach at the model itself (leave "at" out) or at a field group, by its alias as `browse` lists it.` |
| an attach point that holds a value | `graft: 'tie_kind' of model NPC holds a value (concept); a branch is attached to the model itself or to a field group.` |
| the branch is already in the model, elsewhere or by another property | `graft: branch Sign is already in model NPC, attached at 'npc' by urn:o/has_sign. The same branch cannot also be attached at 'ties' by urn:o/has_sign: its fields would be the same ids under another shape. Write to the fields it already has.` |
| a lower layer of the stack grafted it elsewhere or by another property | `graft: layer wren@unsigned, lower in this stack, grafted branch Sign into NPC at 'npc' by urn:o/has_sign. Grafted at 'ties' by urn:o/has_sign it would have the same field ids under another shape. Graft it there, or not at all.` |
| a lower layer grafted another version of the branch | `graft: layer wren@unsigned grafted ANOTHER VERSION of branch Sign into NPC (its file's SHA-256 was …; the library's is …): the two would share field ids and disagree on what they are.` |
| a branch field name the model already uses | `graft: branch Sign names a field 'sign_meaning', and model Place already has a node of that name. A branch is grafted under its own names (alizarin would rename the newcomer to 'sign_meaning_n1', and then no other layer's graft of this branch would match it), so this graft is refused.` |
| a model the tier withholds | `denied: model '<id>' is out of scope for this tier (excluded model).` (the reader's own words, as every tool says it) |
| an attach point in a field group the tier withholds | `denied: 'secret_notes_group' is out of scope for this tier (nodegroup '<id>' was excluded at emit).` |
| an argument the tool does not have (`suffix`, `prefix`) | `bad arguments for `graft`: unknown field …` |
| a `because` longer than 200 characters | as `remember` says it |

Not refusals:

- **The same graft again** (same branch, model, attach point and property, already in this
  layer's journal): `already_grafted`, "your layer already grafted this branch here: nothing was
  written". Nothing is journalled and the model is not touched. **[run]**
- **The model graph the server was handed already carries the branch there** (someone handed
  the server a grafted graph): the model is left as it is, and the graft IS journalled, so that
  the layer replays over graphs that lack it. The answer says so (`already_in_model`).
  **PROVISIONAL (3).** **[run]**
- **A lower layer grafted the same branch at the same place**: allowed, and the answer names
  the layer (`same_fields_as`). The ids are the same, so the values are one field. **[run]**

A second copy of one branch in one model cannot be made at all: there is no suffix.

### How "already there" is recognised

Not by copying alizarin's id derivation (the hand-off asks alizarin for a public function and a
stability promise; neither exists yet). `branch::plan` RUNS the graft on a copy and reads the
ids alizarin gave the appended nodes; if the model already holds nodes of those ids, the branch
is there, and the edge into the grafted root says where and by which property. If alizarin's
derivation changes with a pin, the guard follows it without an edit; stored layers would not,
which is the hand-off's point.

## What is recorded

One line of `<memory>/journal.jsonl`, and nothing else **[run: the line has `op` and these ten
values]**:

```json
{"op":"graft","branch":"Sign","branch_graph_id":"36e02de6-…","publication":"62f25072-…",
 "sha256":"7bb3e8e7…","graph_id":"c1000000-…","at_node":"c1f00000-…","at_alias":"npc",
 "property":"urn:o/has_sign","at":1796336941,"because":"…"}
```

| value | |
|---|---|
| `branch`, `at_alias` | names, for messages only |
| `branch_graph_id` | which branch |
| `publication` | alizarin's origin mark on every grafted node. A function of the graph id alone: it does not change when the branch does **[run]** |
| `sha256` | SHA-256 of the branch FILE's bytes when grafted. This is the version |
| `graph_id`, `at_node` | the host model and the node attached to |
| `property` | the property on the edge from that node to the branch root |
| `at`, `because` | when (seconds since 1970) and why |

A graft is always made the same way (no suffix, no prefix, no cards or widgets created, the
host's publication not re-stamped), so `(sha256, graph_id, at_node, property)` determine the
grafted graph. **Two servers that share nothing but the base's graphs and the library produce
the same model graph, every id. [run]**

**Nothing is added to the head.** No manifest key, no file, no column; `FORMAT_VERSION` is 8.
The layer is emitted from the grafted model graph as from any graph. **[run: the layer's
manifest has no key the base's lacks other than `compose` and `provenance`, and names neither
the branch nor a graft]**

A server built before this change cannot read a journal that holds a graft line: it stops at
that line with `unknown variant 'graft'`. It does not open the layer without the grafted
fields. **[read]**

## Replay

At every start the server replays the journal's grafts, in order, over the model graphs it was
handed, before anything else is read from the memory. The result is the same graph, to the
byte, as when the graft was made, and equals the graph file the layer was emitted from; the
head is not re-emitted. **[run, `reopening_replays_the_graft_or_says_why_it_cannot`]**

If a graft cannot be replayed exactly, **the memory is not attached and the server does not
start** (exit 1), saying which graft and why. **PROVISIONAL (4).** The model graphs are left
as they were handed. Every message begins `the memory journal's graft 1 (branch Sign into model
NPC, 2026-12-03T22:23:55Z) cannot be replayed:` and ends `The layer's facts under the grafted
fields cannot be read without it, so the memory is not attached`. **[run, each row]**

| When | The reason |
|---|---|
| no `--branches` | `this server was started without a branch library (--branches, with --ontology)` |
| the library has no such branch | `the library at <dir> has no branch with graph id …` |
| the branch is there and no longer passes the ontology | `the library at <dir> holds the branch (sign.json) but does not offer it: <why>` |
| the branch file's content changed | `the branch file <path> has changed since it was grafted (its SHA-256 was … and is now …); a published branch must not change, and alizarin's publication id cannot tell the versions apart` |
| the attaching edge is no longer valid | the refusal `graft` would give |
| the model is not among the graphs handed over | `this server was given no model graph …` |
| the model is withheld by a tier of this stack | `denied: model … is out of scope for this tier` **[read, not run]** |
| the attach node is gone, or the branch is now elsewhere in the model | as `graft` would say **[read, not run]** |

The hash is of the file's bytes. The same graph written with other whitespace is a changed
file. **[run]** **PROVISIONAL (5).**

## Two layers

**[run, `two_layers_that_graft_independently_read_as_one_field`]** Two servers, each with the
base, the base's graphs, the library and a memory directory of its own, each graft Sign into
NPC and remember signs. Then:

- **B reads A's layer beneath its own** (`--layer base --layer A/gen-N --memory B`). B's
  journal's graft is replayed. A query for "has a sign" finds the records of both; `get` shows
  A's value marked with A's label and note. Where both hold a Sign for one record, the upper
  layer's is read and the lower one is named under `not_shown` (one Sign per record; the
  existing rule for a single-valued group).
- **A third party over A's layer** is told in `overview`, before it grafts, that A's layer
  holds values it cannot show (below). It must graft where A did; having done so it reads A's
  values.
- **A reader of both layers that was handed A's model graphs** (the files under
  `A/src/graphs`) and no library reads both layers' values as one field.

How a server learns what a lower layer grafted: a layer given with `--layer` that is a
generation of a memory directory has that directory's `journal.jsonl` beside it. The server
reads the graft lines of that journal. It is unsigned, and it is used **only to refuse and to
report**; nothing is replayed from it. **PROVISIONAL (6).** A layer copied away from its
memory directory has no journal beside it, and then only the model graph itself and the fact
store (below) can speak.

## What another reader sees

The schema carrier (how a layer's schema change reaches its readers) is stage 5 of
`schema-realignment.md` and is **not built**. So:

- A reader that was handed the grafted model graphs reads everything. That is how graphs
  reach a reader today.
- A reader that was handed the base's graphs does not know the grafted fields. `get`, `scene`,
  `query` and `browse` do not show the values; `find` can still match their text (the text
  index is in the head). This is the fault the spike found. It is still there.

What the reader now says about it, in `overview`, under `source.schema_not_in_use` **[run]**:

```json
{"layers": [{"layer": "wren@unsigned",
             "grafts": [{"branch": "Sign", "into": "NPC", "at": "npc", "property": "urn:o/has_sign",
                         "in_use": false, "note": "the model graph this server reads does not carry this branch: …"}],
             "values_not_shown": 2, "unknown_field_groups": 1}],
 "means": "… they are in the layer and are NOT shown by get, scene, query or browse (`find` may still match their text). To read them, give this server the layer's model graphs, or attach it as the memory with the branch library its journal names."}
```

It is absent when nothing is missing.

**What is detectable without an on-disk change, and what is built:**

| | Detectable | Built |
|---|---|---|
| The server's OWN journal names a graft it cannot replay | yes | yes: the memory is not attached, with the reason |
| ANOTHER layer's journal names a graft the handed graphs lack | only when the journal lies beside the layer (a generation inside its memory directory) | yes: `grafts`, `in_use: false` |
| A layer holds remembered values under field groups no handed graph has | yes, for a memory layer that carries its fact store (`memory_facts.parquet`, every memory layer emitted since 2026-12-03): each row names its field group | yes: `values_not_shown`, `unknown_field_groups` (live facts of records the caller reads) |
| The same, for a layer with no fact store (a published overlay; an older memory layer) | yes in principle: its tile files name each tile's field group | **no**: it needs a per-layer read of the tile files that `ros-madair-duck` does not have |
| The same, for RETRACTED facts | yes (the fact store's retracted rows name the group) | **no** |
| A layer grafted a branch and holds NO value under it | partly: a single-valued grafted root group is in the manifest's `compose.single_nodegroups`, as an id no handed graph has; a many-valued one leaves no trace | **no** |
| WHICH branch an unknown field group came from, without the journal or the graphs | **no**: the head holds no trace of a graft. Naming it is the carrier's job | no |
| Over HTTP, or in the browser reader | not looked at | no |

The tier: a graft into a model the caller may not read is not listed, and the count is of
records the caller reads. A fact of a field group a tier withholds is dropped by the reader
before it could be counted. **[read; the count under a tier is not run]**

## The tier

**[run, `a_tier_holds_for_a_graft_and_after_it`]** On the scene world read through a player's
tier (no `Informant` model, no `secret_notes`), with a branch whose link field may point at a
Person or an Informant:

- a graft into the withheld model is refused, by name or by id, in the reader's words; a graft
  under the withheld field group is refused; a refusal that lists the models does not list the
  withheld one;
- a graft into a readable model works, and its fields are written;
- a link to a withheld record through the grafted field is refused in the same words as a
  link to a record that does not exist;
- after the graft, `overview` (models, field list, branches), `get`, `scene`, `query` and the
  graft's own answer show none of the withheld words and do not name the withheld model; the
  field list names only `Person` as the link's target;
- the layer is emitted from the graph of the model it holds facts for, and from no other;
- reopened under the same tier, the graft replays and the tier still holds.

**Not the graft's doing, and worth knowing:** `browse` on a model names the DECLARED target
models of a link field from the model graph, a withheld model included. It did so before (the
base's `handler` field shows `Informant`), and it does so for a grafted link field that
declares one. The test pins it. A branch published for a tiered audience should not declare a
withheld model as a target.

**Not run:** emitting a TIER of a head that holds grafted fields (the spike's reading stands:
the cut is by field group, so naming the grafted root group cuts the whole graft). A memory
layer is never emitted with a tier.

## The real Cairn models

**[run on request, `a_graft_into_the_real_cairn_models`; `#[ignore]`d because it needs
`RM_CAIRN_WORLD` and `RM_CAIRN_HEAD`]** Read only; nothing of cairn-world is in the repo. With
the CIDOC CRM 7.1.3 RDFS that cairn-world ships (77 classes, 309 properties) and a head emitted
from cairn-world (21 models):

- a branch rooted at `E73_Information_Object`, with a text field (`E33_Linguistic_Object` via
  `P67i_is_referred_to_by`) and a link to a Place (`E53_Place` via `P129_is_about`), is offered;
- grafting it into **Place** by `P128_carries` is refused: `Property 'P128_carries' is not
  valid for domain class 'E53_Place' (declared domain: E18_Physical_Thing) … Valid from
  E53_Place to E73_Information_Object: …P129i_is_subject_of, …P67i_is_referred_to_by`;
- grafting it into **NPC** (`E21_Person`) by `P128_carries` works; a value and a link are
  written to a real NPC and read back; the graft replays at the next start.

**A finding the owner should see.** cairn-world's own models type a text field as class
`E62_String` by `P3_has_note`. Against the published RDFS that does not pass: the RDFS has no
class `E62_String` (primitive values are `rdfs:Literal` there) and `P3_has_note`'s range is
`rdfs:Literal`. A branch typed that way is not offered (`the ontology has no class
'…E62_String'`). So the strict rule built here ("every node a class the ontology has, every
edge valid for its ends") is stricter than the base's own models are. Either branches type
their text fields with classes the RDFS has, or the rule gets an exception for literal-valued
fields. **PROVISIONAL (7).**

## Not built

- **The schema carrier** (stage 5): a reader with the base's graphs is told that values are
  missing, where that is detectable; it is not given the fields.
- **"Field F of branch B" across host models** in a query (the spike's prototype): waits on a
  checkpoint. One branch in two models is two fields that share a name.
- **Undoing a graft**; changing a branch after publication (`UpdateSubgraph`); a new version of
  a branch beside the old; widening a grafted group's cardinality afterwards.
- **A field declared by an agent** (`AddNode`): only published branches.
- **Stack-wide cardinality** (decision 1). Every layer that grafts a branch file takes the same
  cardinality from it, so they agree; a layer that widened a grafted group would not be seen by
  the others.
- **The browser / wasm reader.** Nothing here was run in it. What was learnt: `branch::plan`
  and `Ontology` are pure (no file system, no DuckDB; alizarin's mutator, `rio_xml`, `sha2`),
  so replay from a journal line and a branch file could run there; the library loader, the
  journal and the gap report are native.
- **A graft into a model the layer holds no facts for** changes no emitted file (the layer
  emits graphs only for models it has records of), so a reader handed `<memory>/src/graphs`
  gets that model's grafted graph only once the layer holds a fact of that model. **[read]**

## Provisional choices (the owner's to confirm)

1. **The ontology is a new input** (`--ontology`, RDFS/XML), and the options are named
   `--branches` / `--ontology`, not `--memory-…`: the library and the ontology are the base's,
   not the memory's. `--branches` needs both `--memory` and `--ontology`.
2. **A tool of its own**, not an action of `remember`.
3. **A graft asked for where the handed model graph already carries it is journalled**, so the
   layer names what it relies on. The alternative (record nothing) leaves a layer whose facts
   sit under fields its own journal does not account for.
4. **A journal that cannot be replayed stops the server.** The alternative is to start
   read-only with a warning in `overview`; that would show records without their grafted
   values, which is the silent partial read decision 5 rules out.
5. **The version of a branch is the SHA-256 of its file's bytes.** A canonical form of the
   graph would let a library be re-serialised; it would also be one more thing two parties
   must compute alike.
6. **Another layer's journal is read where it lies beside the layer**, as unsigned evidence, to
   refuse a conflicting graft and to report; it is never replayed. Replaying it would be a
   schema carrier by the back door.
7. **Every node of a branch needs a class the ontology has**, value fields included. See the
   Cairn finding.
8. **Two library entries of one graph id or name: neither is offered** (the server still
   starts). The stricter reading is to refuse to start.
9. **An attach point is the model's root or a field group with a class**, never a value node.
10. **The branch list is under `--memory-fields`**; off gives names only.
