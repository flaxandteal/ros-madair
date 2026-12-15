# `graft`: a memory layer adds a published branch to a model

*2026-12-03. **As built**, on `feat/branch-graft` (from `feat/multihop` `46eed8c`), alizarin-core
`=2.0.0-alpha.153`, format 8. It follows the spike `branch-graft-spike.md` and the owner's
decisions of 2026-12-03 in `schema-realignment.md`. Code: `crates/ros-madair-mcp/src/branch.rs`
(the library, the checks, the tool, replay, what a reader lacks), `memory.rs` (the journal line),
`stack.rs` (values under unknown field groups), `config.rs` and `main.rs` (the options). Tests:
`crates/ros-madair-mcp/tests/graft.rs` (11 tests, and one against the real Cairn models that is
run on request).*

*Changed on `feat/ontology-primitives` (from `feat/multihop` `01e2995`), same pin, same format:
literal classes (the CIDOC CRM primitive value classes among them) and the check of the base's
own models against the ontology when the server starts. See "Literal classes", "The base's own
models, checked at start" and "The real Cairn models".*

*Changed on `chore/alizarin-154` (from `feat/multihop` `cea1754`, 4 Dec 2026): the pin moved to
alizarin-core `=2.0.0-alpha.154`, which answers the hand-off
(`docs/alizarin-handoff-branch-graft.md`). See "What alpha.154 changed" below; the sections it
touches are rewritten in place. Format 8 still. **Every grafted field id changed with the pin:
a memory layer that holds values under a graft made before it does not read under this one.***

*Added on `feat/extend-node` (from `feat/onto-expansion` `281b092`, 5 Dec 2026): `extend`, which
adds ONE field or field group to a model where no published branch fits, is described in
`extend-node.md`. It changed three things here and nothing in what `graft` does: the session now
holds the ontology and the base check (`Session::ontology`), with or without a library, and the
library refers to the same ones; the journal's grafts are replayed in journal order together with
its extensions (`Session::replay_schema`, in place of `replay_grafts`), since an extension may sit
under a grafted group and a branch under an extended one; and
`"source"."schema_not_in_use"` also lists a lower layer's extensions. The order of preference an
agent is told: a field the model has, then a branch (`graft`), then `extend`.*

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
| `--ontology <file>` (repeat, base first) | `RM_MCP_ONTOLOGY` (`:`-separated) | the base's ontology as RDFS/XML: ALL of it, the base's own additions to a standard ontology included |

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
- With them, the base's own models are checked against the ontology before anything is offered.
  Where they disagree the server starts and **nothing is grafted** ("The base's own models,
  checked at start"). **[run]**

### What "the base's ontology" means

The head does not name an ontology and does not sign one: no manifest key, no file, no hash
(and none is added here; `FORMAT_VERSION` is 8). So "the base's ontology" is **whatever RDFS
the operator hands the server**. The only tie between that RDFS and the base is the start-up
check: the base's own models must agree with it, node by node and edge by edge, by the same rule
a graft is held to. That shows the RDFS is *an* ontology the base's models satisfy. It does not
show it is *the* one they were built against: a superset of it passes, and so does any ontology
when the models carry no classes or properties at all. A reader of a layer cannot tell which
ontology the layer's grafts were checked against; that would need the head to name one, which
is the carrier's business (stage 5), not this change's.

The ontology is all of it. A base that adds terms of its own to a standard ontology (cairn-world
does, in a CSV) was built against the standard RDFS *and* those terms, and the server must be
given both as RDFS (`--ontology crm.rdfs --ontology own-terms.rdfs`).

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
| a value class under a property that takes an entity | `edge 'a' -> 'b': E62_String is a literal class (a value), and P2_has_type does not take a literal (declared range: E55_Type)` |
| an entity class under a property that takes a literal | `edge 'a' -> 'b': P3_has_note takes a literal (E59_Primitive_Value, E60_Number, E61_Time_Primitive, E62_String, E94_Space_Primitive, E95_Spacetime_Primitive, Literal), not E21_Person` |
| a node below a value | `edge 'a' -> 'b': E62_String is a literal class (a value): it cannot be the domain of P3_has_note, or of any property` |
| a node has no edge into it, or several; or is in no field group | `node 'x' has N edges into it (a branch is a tree: exactly one)` |
| its graph id is a model's | `its graph id is the id of the model 'NPC' (alizarin derives a graph id from the name alone: …)` |
| another entry has the same graph id, or the same name | `another library entry has the same graph id …`. **Neither** is offered, so which one a graft means never depends on file order |

The edge check is alizarin's `OntologyValidator::validate_edge_multi(classes of the one end,
property, classes of the other)`. That call passes an empty property and a node without a class;
here both are refusals (alizarin's `strict_ontology`, which a graft is made with, refuses them
too). alizarin reports a property the ontology does not have as "not valid
for domain class … (declared domain: none)"; here it is said plainly: `the ontology has no
property '…'`.

## Literal classes

CIDOC CRM has six primitive value classes: `E59_Primitive_Value`, `E60_Number`,
`E61_Time_Primitive`, `E62_String`, `E94_Space_Primitive`, `E95_Spacetime_Primitive`. The
published CRM 7.1.3 RDFS does not declare them; a property that ranges over one (`P3_has_note`)
has range `rdfs:Literal` there. Models type their value fields with them all the same (a note
is an `E62_String` by `P3_has_note`), and by CRM that is right. alizarin's validator knows a
literal class from alpha.154 on (`docs/alizarin-handoff-branch-graft.md`, item 11).

**How a class is marked literal: it is a subclass of `rdfs:Literal`**, directly or through other
classes, in any RDFS file the server is given. `rdfs:Literal` itself is literal. Nothing else
marks one. **[run]**

**The CRM primitives** are declared that way by alizarin's validator itself: `E59_Primitive_Value`
under `rdfs:Literal`, the other five under `E59_Primitive_Value`, **when, and only when, one of
the files given defines a term in the namespace `http://www.cidoc-crm.org/cidoc-crm/`**. For any
other ontology nothing is added. There is no switch (`--crm-primitives`, which this server had
for a day, is gone: the rule is alizarin's now and cannot be turned off from here). The crate
still embeds the same six declarations (`crates/ros-madair-mcp/ontology/crm-primitives.rdfs`,
`branch::CRM_PRIMITIVES`), read under the same condition, only so that this server knows which
classes are literal when it words a refusal; the file is not handed to the validator. **[run:
six literal classes for a CRM ontology; none added to the toy `urn:o/` ontology, which keeps its
7 classesoff, the old rejection returns]**

**The rule**, in `Ontology::check` (`literal_rule`), put in front of alizarin's validator and
applied to branches, to the attaching edge of a graft, and to the base's own models alike:

| | |
|---|---|
| a property whose declared range is `rdfs:Literal` or a literal class | takes literal classes only: `P3_has_note takes a literal (…the ontology's literal classes…), not E21_Person` |
| any other property | takes no literal class: `E62_String is a literal class (a value), and P2_has_type does not take a literal (declared range: E55_Type)` |
| a literal class as the domain of an edge | refused: `E62_String is a literal class (a value): it cannot be the domain of P3_has_note, or of any property` |

Everything else is still alizarin's decision, with the embedded file among the files it is
loaded from: that the class and property exist, the domain, and WHICH literal class a literal
range takes (a range of `rdfs:Literal` takes any; a range of a literal class takes that class
and those below it: `Class 'Count' is not a valid range for property 'spells' … (declared
range: Text)`). **[run]** The rule looks only at classes the ontology has, so an unknown class
is still reported as unknown. A node with several classes is held to the rule on each: one
entity class among literal ones under `P3_has_note` is refused, and so is one literal class
among entity ones elsewhere.

A non-CRM ontology that declares literal classes of its own the same way works with no flag
**[run, `an_ontology_that_is_not_crm_gets_no_primitives_and_may_declare_its_own_literals`]**.

**What is honest to say about the rule's weight. [read, alizarin's `ontology.rs`; not run
without the rule]** Once the classes are declared as subclasses of `rdfs:Literal`, alizarin's
subclass reasoning already refuses the three cases above on the CRM RDFS (an entity is no
subclass of `rdfs:Literal`; a literal is no subclass of an entity range; no property has a
literal domain). The rule in RM adds the guarantee that this does not depend on how an ontology
happens to be written (one that states, as RDFS itself does, that `rdfs:Literal` is a subclass
of `rdfs:Resource` would otherwise let a literal class stand wherever a domain or range is
`rdfs:Resource`) and the message that says what the property takes. It is about 25 lines and is
meant to be deleted when alizarin has it.

**A node classed `rdfs:Literal` itself** is accepted where the range is `rdfs:Literal`, as it was
before this change (alizarin knows `rdfs:Literal` as a class because it is a range). cairn-world's
own rule would refuse it. **PROVISIONAL (11).**

**Not checked:** a link field's target models against the property's range (cairn-world checks
`targetClasses`; here the link node's own class is what is checked). A field's datatype against
its class (a `number` typed `E62_String` passes).

## The base's own models, checked at start

When a library is attached (so whenever `--ontology` is given), `check_base` runs over every
model graph the server was handed, before any graft is replayed:

- every class a node carries must be in the ontology (literal classes counted);
- every property an edge carries must be in the ontology, and valid for the classes at its two
  ends by `Ontology::check`, the same call a branch's edges and a graft's attaching edge go
  through.

**If anything disagrees, grafting is not offered. [run,
`the_base_is_checked_against_the_ontology_when_the_server_starts`]** The server starts and
reads as before; `remember` works. But:

- `graft` is not in `tools/list`, and the instructions do not mention it;
- a call to `graft` (a dry run too) is refused: `graft: grafting is NOT OFFERED: the models
  this server reads disagree with the ontology it was given (--ontology) in 3 places (3 kinds),
  so that ontology is not taken to be the one the base was built against, and nothing is
  grafted on the strength of it. … Nothing was written`;
- `overview` says so under `memory.branches`, lists no branch as on offer, and gives the count
  and the first five kinds of disagreement, most frequent first, each with where it was first
  met:

```json
{"grafting": "NOT OFFERED: the models this server reads disagree with the ontology it was given (--ontology), so … The operator must supply the ontology the base was built against. …",
 "base_ontology": {"checked": "29 nodes and 27 edges of 2 models", "disagree": 3, "kinds": 3,
   "first": [{"why": "Class 'Being' is not a valid range for property 'has_sign' on domain 'Being' (declared range: Sign)", "count": 1, "first": "NPC: 'npc' -> 'ties'"},
             {"why": "the ontology has no class 'urn:o/Place'", "count": 1, "first": "Place: 'place'"},
             {"why": "the ontology has no property 'urn:o/has_portent'", "count": 1, "first": "NPC: 'ties' -> 'tie_kind'"}],
   "not_checked": {"nodes_without_class": 25, "edges_without_property": 25}}}
```

- stderr, at start, has every kind with its count and first place (`ros-madair-mcp: ontology: …`).

**Why not offered, and not a refusal to start.** The owner's intent is that the ontology
supplied is the one the base was built against. A base that fails it shows it is not, and then
a graft "checked against the base's ontology" would be checked against something else. Refusing
to start would take the reads and the memory away over an operator's wrong file; a warning
alone would let grafts through. **PROVISIONAL (12).**

**A memory whose journal already holds grafts is still attached** over a base that fails the
check: each graft is replayed, checked as it was when made (its branch against the ontology,
its attaching edge), and its values are read. Nothing NEW is grafted. **[run]** Refusing to
attach would hide a layer's values because of nodes the layer never touched.
**PROVISIONAL (13).**

**Nodes with no class and edges with no property** are counted apart (`without_class`,
`without_property`) and reported, on stderr and in `overview`. **They do not block.** There is
nothing to check them against, a base may predate the rule, and the test fixture's own models
are mostly unclassed. A graft still cannot be attached at a node with no class. A base with no
classes at all therefore passes any ontology. **PROVISIONAL (14).** **[run]**

When the base agrees, `overview` carries one line, `memory.branches.base_ontology`:
`"225 nodes and 204 edges of 21 models agree with the ontology this server was given"` (and
`"; 26 nodes have no class and 27 edges no property (not checked, and not counted against
it)"` when there are any).

**The tier.** The check covers every model the server holds, a withheld one included, and
stderr names everything. `overview` lists only disagreements met in models and field groups the
caller's tier shows, and counts the rest: `"withheld": "2 more are in models or field groups
this tier does not show"`. **[run, `the_base_check_names_nothing_a_tier_withholds`]** A class
or property URI that is used ONLY in withheld parts is not listed; one used in both is listed
with the count of the shown uses.

**Cost. [run on request]** On the 21 Cairn models (225 nodes, 204 edges): 0.2 ms, release
build. It is one pass over nodes and edges with set lookups.

**Not checked at start:** the graphs of the layers stacked above the base (the check is of the
graphs the server was handed, before the journal is replayed; a grafted branch was checked on
its own when the library was read).

**`overview` lists the branches** under `memory.branches`:

```json
{"how_to_read": "…",
 "offered": [{"name": "Sign", "root_class": ["urn:o/Sign"], "holds": "one per record",
              "fields": "sign_kind term [Kind via has_kind]; sign_meaning text [Meaning via has_meaning]; sign_seen_at link [Place via seen_at]; sign_sightings+{sighting_note text [Meaning via has_note]} [Sighting via has_sighting]"}],
 "not_offered": [{"file": "odd.json", "name": "Odd", "why": "…"}],
 "base_ontology": "29 nodes and 27 edges of 2 models agree with the ontology this server was given; 26 nodes have no class and 27 edges no property (not checked, and not counted against it)"}
```

Classes and properties inside a branch are shown by their last segment; the root class is
given in full (it is the range the attaching property must have). It is under the same switch
as the field list: with `--memory-fields off`, `offered` is a list of names. What is not
offered is always listed. **[run]**

**Size, measured.** The fixture branch above (5 fields): 286 bytes; the legend, once: 376
bytes. **[run, printed as `SIZE|`]** On the real Cairn head (21 models) with two branches
offered (three fields) and two rejected: the `branches` block is 1,357 bytes of an `overview` of
20,593, of which the `base_ontology` line is 84. **[run on request]** The `graft` tool's entry in `tools/list` is 2,101 bytes (`remember`'s
is 6,993); the instructions gain one sentence, about 300 bytes. **[by hand]**

## The tool

`graft` is a tool of its own, present only on a server with both a memory directory and a
library, whose base agrees with the ontology. **PROVISIONAL (2):** it could have been an action of `remember`. It is separate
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
| the branch is already in the model, elsewhere or by another property | `graft: branch Sign is already in model NPC, attached at 'npc' by urn:o/has_sign. The same branch cannot also be attached at 'ties' by urn:o/has_sign: the second copy would be separate fields under the same names, and a branch is grafted into a model once. Write to the fields it already has.` At the same node by another property: `… cannot also be attached at 'npc' by urn:o/has_omen: one graft has one property.` |
| a lower layer of the stack grafted it elsewhere or by another property | `graft: layer wren@unsigned, lower in this stack, grafted branch Sign into NPC at 'npc' by urn:o/has_sign. Grafted at 'ties' by urn:o/has_sign it would not be the same fields as that layer's. Graft it there, or not at all.` |
| a lower layer grafted another version of the branch | `graft: layer wren@unsigned grafted ANOTHER VERSION of branch Sign into NPC (its file's SHA-256 was …; the library's is …): the two would share field ids and disagree on what they are.` |
| a branch field name the model already uses | `graft: branch Sign names a field 'sign_meaning', and model Place already has a node of that name. A branch is grafted under its own names (renamed to 'sign_meaning_n1', no other layer's graft of this branch would match it), so this graft is refused.` |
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

By alizarin's public `grafted_id(host graph id, item kind, id in the branch, attach node, suffix)`,
which alpha.154 added with a statement that the derivation is stable and that changing it is a
breaking change. `branch::plan` computes the id each branch node would get at the attach node
asked for. If the model holds all of them, with this version's origin mark and one edge from the
attach node by the property asked for, the graft is there. All of them by another property, or
with another version's mark, or only some of them, is a refusal. The branch ELSEWHERE in the
model is found by the branch's graph id on the grafted root's field group
(`sourcebranch_graph_id`, new in alpha.154) or, for a graph grafted by an older alizarin, by the
origin mark on its nodes. **[run: present, another property, another node; read, not run:
another version's mark at the same node, a partial graft]**

alizarin then makes the graft, with the validator, `strict_ontology` and `AliasClash::Refuse`,
and is the check that counts: the refusals above it are this server's wording of the same rules,
plus the one rule that is this server's own (a branch once per model).

| what stops a replay | the server says |

|---|---|
| no `--branches` | `this server was started without a branch library (--branches, with --ontology)` |
| the library has no such branch | `the library at <dir> has no branch with graph id …` |
| the branch is there and no longer passes the ontology | `the library at <dir> holds the branch (sign.json) but does not offer it: <why>` |
| the branch file's content changed | `the branch file <path> has changed since it was grafted (its SHA-256 was … and is now …); a published branch must not change under a graft made from it` |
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
`RM_CAIRN_WORLD` and `RM_CAIRN_HEAD`]** Read only; nothing of cairn-world is in the repo. The
models are the 21 graphs of a head emitted from cairn-world earlier
(`rm-bench-data/blind-rerun/cairn/input/graphs`), not a fresh build of it; the BRACE world was
not run.

**The start-up check, three ways:**

| Ontology given | Result |
|---|---|
| the CIDOC CRM 7.1.3 RDFS cairn-world ships, alone | **11 disagreements, 11 kinds**: grafting not offered. Each is a property of the world's own that the RDFS does not have, used once: `http://cairn-world.example/ns/` `allied_with` (Group), `hostile_to` (Group), `carries` (PC), `played_by` (PC), `connects` (Route), `holds_spell` (Item Type), `period_of` (Era), `played_out` (Session), `set_in` (Campaign), `starts_with` (Background), `wields` (Monster Type) |
| that RDFS and the world's own terms, before the primitives were literal classes (alpha.153, or this server's `--crm-primitives off` while it had one) | **58 disagreements, 3 kinds**: `E62_String` 50 nodes, `E60_Number` 7, `E94_Space_Primitive` 1. (77 classes, 321 properties.) Not reproducible on alpha.154, which always declares the six |
| that RDFS and the world's own terms (alpha.154) | **all 225 nodes and 204 edges of the 21 models agree**; no node without a class, no edge without a property; 0.2 ms. (83 classes, 321 properties, 6 literal.) |

**No node or edge of the Cairn models fails the rule** once the ontology is the whole of what
they were built against. The models are right, as the owner said.

**A finding the owner should see: the CRM RDFS alone is not the Cairn base's ontology.**
cairn-world declares 12 properties of its own in `worlds/cairn/ontology/extensions.csv` (term,
kind, label, parent, domain, range), and its models use 11 of them. That file is a CSV; RM takes
RDFS. The test writes the CSV out as RDFS/XML (domain, range, `rdfs:subPropertyOf` for the
parent) under `rm-bench-data/ontology-primitives/` and gives it as a second `--ontology`. An
operator of a Cairn head must do the same, or cairn-world must publish its terms as RDFS. One
of them, `cairn:played_by`, has range `rdfs:Literal`, and the PC model's `player` field
(`E62_String`) passes by the literal rule.

**Grafts**, with the full ontology:

- a branch rooted at `E73_Information_Object`, with a text field (`E33_Linguistic_Object` via
  `P67i_is_referred_to_by`) and a link to a Place (`E53_Place` via `P129_is_about`), is offered;
- **a branch typed the way the Cairn models type a text field (`E62_String` via `P3_has_note`)
  is offered**, is grafted into NPC by `P129i_is_subject_of`, and its text is written, read
  back (`browse` shows class `E62_String`, property `P3_has_note`) and replayed at the next
  start;
- a branch with an `E21_Person` under `P3_has_note` is not offered (`P3_has_note takes a literal
  (…), not E21_Person`), nor one with an `E62_String` under `P2_has_type` (`… does not take a
  literal (declared range: E55_Type)`);
- grafting the first into **Place** by `P128_carries` is refused: `Property 'P128_carries' is
  not valid for domain class 'E53_Place' (declared domain: E18_Physical_Thing) … Valid from
  E53_Place to E73_Information_Object: …P129i_is_subject_of, …P67i_is_referred_to_by`;
- grafting it into **NPC** (`E21_Person`) by `P128_carries` works; a value and a link are
  written to a real NPC and read back; the graft replays at the next start.

## What alpha.154 changed (4 Dec 2026)

alizarin answered all eleven items of the hand-off in 2.0.0-alpha.154. What that did here:

| Hand-off item | In alizarin now | Here |
|---|---|---|
| 1. `AddSubgraph` ignored the validator | checks the attaching edge and the branch's inside | the graft is made WITH the validator; this server's check in front stays, for its wording |
| 2. the same branch twice gave duplicate ids | refused at the same node; ids are salted by the attach node, so another node gives other ids | presence is recognised by `grafted_id`, not by running the graft; **a second copy at another node is still refused here**, as this server's own rule **(PROVISIONAL 17)** |
| 3. missing class or property passed | refused with `strict_ontology` | set |
| 4. a branch and a model of one name shared a graph id | a branch's id is in its own namespace | the library's check that a branch's graph id is not a model's stays (a file can carry any id) |
| 5. the branch root kept its alias | prefixed and renamed like the rest | `AliasClash::Refuse` set; no prefix is ever used |
| 6. the origin mark had no version | a branch's publication id changes with its content; the branch's graph id is on the grafted root's field group | used to find a branch elsewhere in a model. The journal still keeps and checks the file's SHA-256: a file says whatever publication id it was given, and only one published by alizarin 154 on is known to follow its content |
| 7. no public id derivation | `grafted_id`, declared stable | used |
| 11. no literal classes | built in | the switch is gone; the embedded file is read for wording only |

Items 8, 9 and 10 change nothing here.

**The break.** Every grafted id changed (the attach node is in it), and so did the graph id of a
branch built from a skeleton recipe. The journal records a graft by branch graph id, file hash,
model, attach node and property, so replay rebuilds the model graph with the new ids; but the
values a layer already emitted sit under the old field-group ids and are not read. A layer
grafted before this pin must be re-made, not replayed. Nothing released holds such a layer.
A journal that names a skeleton-built branch by its old graph id is refused at start ("has no
branch with graph id"), which is the right answer. **[read, not run: no test opens an
alpha.153 memory under alpha.154]**

**Not taken up yet:** `UpdateSubgraph`, which can now tell versions apart, as the way to move a
graft to a new version of its branch; the "field F of branch B" query reference, which
`grafted_id` and the root group's `sourcebranch_graph_id` make straightforward
(`tests/branch_graft.rs`, the prototype in `q3`, already goes that way).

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
4. **A journal that cannot be replayed stops the server.** (From 2026-12-15 an attaching edge
   or a link target that the ontology no longer allows is not such a case: a replay is
   structural, and `overview` reports the field under `source.schema_drift`. A missing
   library, a changed branch file, a missing model or attach node still stop it.) The alternative is to start
   read-only with a warning in `overview`; that would show records without their grafted
   values, which is the silent partial read decision 5 rules out.
5. **The version of a branch is the SHA-256 of its file's bytes.** A canonical form of the
   graph would let a library be re-serialised; it would also be one more thing two parties
   must compute alike.
6. **Another layer's journal is read where it lies beside the layer**, as unsigned evidence, to
   refuse a conflicting graft and to report; it is never replayed. Replaying it would be a
   schema carrier by the back door.
7. **Every node of a branch needs a class the ontology has**, value fields included. This
   stands (the owner confirmed it on 2026-12-03); a value field's class is a literal class.
8. **Two library entries of one graph id or name: neither is offered** (the server still
   starts). The stricter reading is to refuse to start.
9. **An attach point is the model's root or a field group with a class**, never a value node.
10. **The branch list is under `--memory-fields`**; off gives names only.
11. **A node classed `rdfs:Literal` itself is accepted** under a property that takes a literal,
    as before this change. The stricter reading (cairn-world's) wants a declared literal class.
12. **A base that disagrees with the ontology: grafting is not offered, and the server starts.**
    The stricter reading is to refuse to start.
13. **A journal's grafts are replayed over a base that disagrees**, each checked as it was when
    made. The stricter reading is not to attach the memory.
14. **A node with no class and an edge with no property do not block.** So a base that carries
    no classes passes any ontology, and the check ties nothing in that case. The stricter
    reading (every node classed, every edge with a property) would refuse grafting on the test
    fixture and on any head built before the rule.
15. **The CRM primitives are added by namespace**: when any file given defines a term under
    `http://www.cidoc-crm.org/cidoc-crm/`. An ontology that only mentions CRM terms as a domain
    or range does not count. *(From alpha.154 this is alizarin's rule, not a choice made here.)*
16. **`overview` carries the `base_ontology` line on every call** (84 bytes on Cairn) when the
    base agrees. It could be stderr only.
17. **A branch is grafted into a model once.** From alpha.154 alizarin would accept the same
    branch at a second node, as separate fields with other ids; with no alias prefix their names
    would clash, so allowing it also means choosing how the second copy is named.
