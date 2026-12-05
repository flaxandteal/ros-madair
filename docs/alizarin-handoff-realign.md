# Hand-off to alizarin: realigning a schema that an agent extended

**From:** Rós Madair, `feat/extend-node` `0b8059a` (format 8, alizarin pins `=2.0.0-alpha.154`) · 5 Dec 2026
**Audience:** alizarin maintainers.
**Status:** asks only; nothing here is done. RM does not edit alizarin; it consumes published crates.
**How this was established:** by a test file in RM that drives `alizarin-core` 2.0.0-alpha.154 as
published on crates.io (`crates/ros-madair-mcp/tests/realign_asks.rs`, tests `a1` to `a4`), and by
reading its source. Each item says **[run]** (an RM test asserts it) or **[read]** (read in
alizarin source, not run). Line numbers are in `alizarin-core-2.0.0-alpha.154/src/`; check them
before relying on them. The earlier hand-off, on grafting, is `alizarin-handoff-branch-graft.md`.

## Why RM is asking

An agent that keeps a memory layer can now extend a model in that layer in two ways: graft a
published branch (`AddSubgraph`), or add one node with a class and a property (`AddNode`, RM's
`extend` tool, `docs/design/extend-node.md`). Both are checked against the ontology by alizarin.

The agent extends under time pressure, with one fact in view. In a nine-scene trial it added a
`hireling_role` link to a general person model, and a free-text `status` that held both "dead"
and "leads the Brackenfolk". Both are roles, and the text should be a term. The owner's design
is a separate, periodic REVIEW step that looks at all the extensions and the facts under them
and realigns them: generalise a field, move it under the group it belongs to, turn text into a
term from a list with a hierarchy, and carry the facts across.

The review needs four things from the graph library: to move or retire a node, to retype one, to
make and edit term lists, and to say what happens to the data when it does any of these.
alizarin has parts of each. The items below are what is missing or unchecked.

**Short version**

| # | Item | Kind | RM can work around it? |
|---|---|---|---|
| 1 | A graph mutation says nothing about the data under the nodes it changes | enhancement | partly: retract and refile, outside alizarin |
| 2 | No mutation moves a node to another parent, merges two, or retires one | enhancement | no, short of delete and add |
| 3 | `UpdateNode` and `ChangeNodeType` change a class or property without checking the edge | bug | yes, by calling the validator itself |
| 4 | What a link field or a term field points at is not checked | enhancement | partly |
| 5 | Term lists are edited outside the mutation list, and a term's id is its label | enhancement | partly |
| 6 | A node's id is its alias and nothing else | decision wanted | yes, by journalling the definition |

Items 1 and 2 matter most: without them every consumer that realigns a schema invents its own
migration, and two consumers will not agree on what the data became. Item 3 is the only plain
bug.

---

## 1. A mutation says nothing about the data (enhancement)

**[read]** `graph_mutator.rs` does not refer to tiles at all (the one occurrence of the word is
a comment on id namespaces, `:499`). `DeleteNode`, `ChangeNodeType`, `ChangeCardinality` and
`ConceptChangeCollection` change the graph and leave the question of the values already filed
under those nodes to the caller. `resource_edit.rs` edits one resource's tiles
(`EditOp::Set`, `Add`, `Remove`, `:467`), against a model as it stands; nothing joins the two.

What a review does is always a pair: a change to the graph, and the matching change to every
resource's data. The cases RM has in hand:

| Review step | Graph change | Data change it implies |
|---|---|---|
| Text becomes a term | datatype `string` to `concept`, with a collection | each text value becomes the term it maps to; unmapped values are reported |
| A specific field becomes a general group | add a group, retire the field | each old value becomes one entry of the group, with a fixed value in a second field (the kind of role) |
| A field moves under the group it belongs to | new parent | the value moves into that group's tile, or a new tile of it |
| Two fields are one | retire one | its values join the other's |
| One value becomes several | cardinality `1` to `n` | none |
| Several become one | cardinality `n` to `1` | a rule for which survives, or a refusal |

**Ask:** a mutation, or a pair type, that carries its data rule, and one function that applies
the rule to a resource's tiles. In outline: `(graph before, mutation) -> (graph after, a tile
transform)`, where the transform is data (a mapping), not code, so that it can be journalled,
signed and replayed by another party. Where no rule can be given the mutation should say so
(`ChangeNodeType` on a node that may hold values should need a mapping or an explicit "drop").

RM does not need alizarin to store anything or to know about layers. It needs the transform
defined in one place so that the tiles RM writes after a realignment are the ones any other
alizarin consumer would write.

**Until then:** RM will retract the old facts and file new ones under the new nodes, with the
reason, in its own layer. That is a stand-in: the mapping lives in RM's journal in RM's own
words.

## 2. No mutation moves, merges or retires a node (enhancement)

**[run]** (`a4`) `GraphMutation` has no variant that gives a node another parent, merges two
nodes, or marks one as retired. `DeleteNode` removes the node, its descendants and their edges,
and leaves no trace in the graph.

**Ask:**

- **Move** a node (with its subtree) under another parent, by a stated property, checked like
  `AddNode`. The owner's concern is the shape that grows when fields are only ever added:
  `Monument.postcode` beside `Monument.location.addresses`. A review must be able to put the
  postcode where it belongs without losing its id. Say what happens to nodegroup membership
  when a value node moves between a group and the root.
- **Retire** a node: it stays in the graph, marked, so that data filed under it can still be
  read and attributed, and tools stop offering it for new data. RM would then not need to keep
  a deleted node's definition in its own journal to explain old facts.
- **Merge** is the pair of a move of data (item 1) and a retire; it need not be its own
  mutation if those two exist.

## 3. Retyping a node is not checked against the ontology (bug)

**[run]** (`a1`) With a validator and `strict_ontology`, in a toy ontology where `has_name`
runs from Being to Name and `lives_at` from Being to Place:

| Mutation | Expected | Got |
|---|---|---|
| `AddNode`: a Place by `has_name` under a Being | refuse | refused |
| `UpdateNode`: class of that node to Place, property still `has_name` | refuse | accepted |
| `UpdateNode`: property to `lives_at`, class still Name | refuse | accepted |
| `UpdateNode`: class to one the ontology lacks | refuse | refused |
| `ChangeNodeType`: datatype to `concept`, with an unknown class and an unknown property | refuse | accepted |

**[read]** `apply_update_node` checks only that a new class is known (`:3215` on); it does not
call `validate_link` for the edge from the parent, and it does not look at `parent_property` at
all. `apply_change_node_type` is not given the options (`:2283` in the dispatcher, `:3304`), so
no validator reaches it.

So a graph that passed validation node by node as it was built can be changed into one that
would not pass, by the two mutations a review uses most.

**Ask:** both re-check the edge from the node's parent with the class and property as they will
be after the change, and each edge from the node to its children if its class changes; under
`strict_ontology`, refuse an empty class or property as `AddNode` does.

**RM's guard until then:** call the validator itself before either mutation, as it did for
`AddSubgraph` before alpha.154.

## 4. What a field points at is not checked (enhancement)

**[run]** (`a2`) All four of these are accepted:

- a `resource-instance` node classed Place, by a property whose range is Place, whose
  `config.graphs` names a model whose root class is Being;
- the same with a graph id that is no graph;
- a `concept` node whose `config.rdmCollection` is an id no collection has;
- `ConceptChangeCollection` to a string that is not an id.

**[read]** `AddNode` passes `config` through after parsing it as a map (`:2504` on). The mutator
sees one graph, so it cannot know another model's class or which collections exist.

For a review this is where mistakes will be made: "roles link to Hireling Role records" is a
claim about another model's class, and "status takes a term of this list" a claim about a
collection.

**Ask:** an optional resolver in `MutatorOptions`: given a graph id, its root classes; given a
collection id, whether it exists. With it, `AddNode`, `UpdateNode`, `ChangeNodeType` and
`ConceptChangeCollection` refuse a link whose target model's class is not the node's class or
beneath it, a target graph that is not known, and a collection that does not exist. Without it,
behaviour as now.

**RM's guard until then:** RM knows the models and can check the first two itself; `extend`
does not yet (`docs/design/extend-node.md`, "Not built").

## 5. Term lists are edited outside the mutation list (enhancement)

**[read]** Collections are built and edited through `rdm_editing.rs` on an `RdmCache`
(`add_from_label`, `add_child_from_label`, `update_from_nested_labels`, `:92` to `:240`). None
of it is a `GraphMutation`; the one variant that touches terms is `ConceptChangeCollection`,
which sets an id on a node. `GraphMutation::Extension` (`:1534`) could carry a collection edit,
but each consumer would define its own.

**[read]** A concept's id is uuid5 of the collection id and the label's text (`:90`). A label
is therefore the identity: correcting a label, or giving a term a better name during review,
makes a different concept, and data that pointed at the old id no longer resolves.

A review that turns text into terms does, as one act: make a list, add terms with their broader
terms (the owner's example: Hireling Roles beneath Role), add or retype a field to use the
list, and map the existing values (item 1). Today that is three APIs and RM's own glue, and a
journal cannot replay it as one sequence.

**Ask:**

- collection edits as mutations in the same list as graph mutations: create a collection; add a
  concept, with a broader concept; move a concept under another; relabel a concept keeping its
  id; retire a concept. Ordered with the graph mutations, so "create the list, then the field
  that uses it" is one replayable sequence;
- a concept id that survives a relabel: derived from the collection and a stable key given at
  creation, with the label free to change. If ids must stay label-derived, say so as the
  contract and give a "same as" from the old id to the new.

**RM's guard until then:** RM can call `rdm_editing` directly and journal the calls in its own
form. It has not built this.

## 6. A node's id is its alias and nothing else (decision wanted)

**[run]** (`a3`) Two copies of one model each add a field called `standing`: one a `string`
classed Name by `has_name`, the other a `concept` classed Kind by `has_kind`. Both get the same
node id. **[read]** The id is uuid5 of the graph id and `"node-" + alias` (`:2439` to `:2443`).

For grafts, alpha.154 made the id a statement of what was grafted (`grafted_id`). For a single
added node the id says only what it is called. Two layers that independently add `status` to a
person model will agree on the id while disagreeing on what the field is, and data from both
will land under one nodegroup.

This may be what alizarin intends (an alias is the name of a field, and one model has one field
of a name). RM asks for the decision to be stated, and for one of:

- the contract "alias is identity" written down, plus a function that fingerprints a node's
  definition (parent, property, classes, datatype, cardinality) so that two parties can tell
  that their same-named fields differ; or
- an id that includes the definition, as `grafted_id` includes the attach point.

**RM's guard until then:** `extend` journals the definition beside the id and refuses a second
layer's field of the same alias with a different parent, class, property, datatype or
cardinality.

---

## Not asked of alizarin

- Where realignments are kept, signed and replayed (RM's memory journal), how layers compose,
  the reasons and history RM keeps for a retracted fact, and the tier rules.
- Deciding WHEN to realign and what to: that is the review agent's.
- Anything about how text is matched to terms; RM has its own term resolution.

## Unconfirmed, mentioned so it is not lost

- **[read, not run]** `ChangeCardinality` from `n` to `1` changes the nodegroup and does not
  look at data (item 1 covers it); RM did not test what a reader then does with several tiles.
- **[not checked]** whether `UpdateSubgraph` re-validates edges when a branch version changes a
  node's class. RM does not use it yet.
- **[not checked]** whether the JSON and CSV instruction entry points can express every
  parameter used here (`config` on `AddNode` in particular).

## What RM needs to know about a release

- For item 3: whether the re-check is on by default when a validator is present, or only under
  `strict_ontology`.
- For items 1 and 2: the names and parameters of the new mutations, and the form of the data
  rule, before RM designs the journal line that carries a realignment. RM would rather wait for
  the form than fix its own and convert later.
- For item 5: whether existing concept ids change.
- For item 6: which of the two it is.
