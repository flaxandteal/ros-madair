# Hand-off to alizarin: grafting a branch (`AddSubgraph`), validation and identity

**From:** Rós Madair, `feat/multihop` `4965250` (format 8, alizarin pins `=2.0.0-alpha.153`) · 3 Dec 2026
**Audience:** alizarin maintainers.
**Status:** asks only; nothing here is done. RM does not edit alizarin; it consumes published crates.
**How this was established:** by tests in RM that drive `alizarin-core` 2.0.0-alpha.153 as
published on crates.io (`crates/ros-madair-mcp/tests/branch_graft.rs`, tests `q1`, `q2`; and
`schema_realignment.rs`, `reclassify_kept_id.rs`). Each item says **[run]** (an RM test asserts
it) or **[read]** (read in alizarin source, not run). Line numbers are in
`alizarin-core-2.0.0-alpha.153/src/` and were recorded by the spike; check them before relying
on them. The full evidence is `docs/design/branch-graft-spike.md`.

## Why RM is asking

RM is letting an agent's memory layer extend a model when what it learns does not fit: the
record keeps its one model, and the layer grafts a branch from a library the base publishes,
with `GraphMutation::AddSubgraph`. Several independent layers must be able to graft the same
branch and arrive at the same graph, and the owner's rule is that every class and property is
checked against the existing ontology by alizarin. `AddSubgraph` nearly supports this. The
items below are what stops it.

**Short version**

| # | Item | Kind | RM can work around it? |
|---|---|---|---|
| 1 | `AddSubgraph` and `AddEdge` ignore the `OntologyValidator` | bug | yes, by calling the validator itself |
| 2 | Grafting the same branch twice gives a graph with duplicate node ids | bug | yes, by checking first |
| 3 | `AddNode` validation has holes (empty class or property, classless parent) | bug | yes |
| 4 | A branch and a model of the same name get the same graph id | bug | yes, by naming |
| 5 | The branch root is never prefixed or renamed, so aliases can repeat | bug | partly |
| 6 | The origin mark has no version | enhancement | no |
| 7 | A grafted node does not record which branch node it was, or how it was grafted | enhancement | partly, by recomputing |
| 8 | The JSON mutation entry points cannot take a validator | enhancement | n/a for RM (Rust caller) |
| 9 | `alias_suffix` salts ids and does not touch aliases | naming / docs | yes |
| 10 | Composing one resource id under two models is silent | enhancement | yes |
| 11 | The validator does not know the CRM primitive value classes (`E62_String` and five others) | enhancement | yes, with an extension file |

Items 1, 2 and 6 matter most. With 1 and 2 fixed RM can drop its own guards; without 6 a branch
library can never change a published branch safely.

---

## 1. `AddSubgraph` and `AddEdge` ignore the validator (bug)

**[run]** With an `OntologyValidator` supplied in `MutatorOptions`, and a toy ontology in which
`has_sign` runs from Being to Sign, `AddSubgraph` accepted all of these:

| Graft | Expected | Got |
|---|---|---|
| `has_sign` from a Being | accept | accepted |
| `has_sign` from a Place (wrong domain) | refuse | accepted |
| a property the ontology does not have | refuse | accepted |
| no property (the connecting edge then has none) | refuse | accepted |
| a branch whose own classes and properties the ontology does not have | refuse | accepted |

**[read]** The dispatcher calls `apply_add_subgraph(graph, params)` without the options
(`graph_mutator.rs:2220`, `:3677`), so the validator never arrives. `AddEdge` is the same
(`:2516`).

**[run]** The check itself is sound: `OntologyValidator::validate_edge_multi(host node's
classes, property, branch root's classes)` returns the right verdict for each row above, with
the declared domain in the error.

**Ask.** When a validator is supplied:

- `AddSubgraph` validates the connecting edge (host node class, property, branch root class),
  and refuses an empty property or a host node with no class;
- `AddSubgraph` validates the inside of the branch (each node's class, each edge's property
  against its ends), or documents that a branch must be validated when published and offers a
  function that does that for a whole graph;
- `AddEdge` validates the same way `AddNode` does.

## 2. Grafting the same branch twice breaks the graph (bug)

**[run]** `AddSubgraph` of one branch into one model, twice, with no `alias_suffix`, is
accepted. The result has 11 nodes and 7 distinct node ids: every grafted node id is present
twice, once as `sign_meaning` and once as `sign_meaning_n1`.

**Ask.** Refuse a graft whose remapped ids are already in the host, with an error that names
the branch and says a suffix is needed for a second copy.

Related **[run]**: grafting the same branch at a different attach point produces the same
node, nodegroup, card and widget ids (only the connecting edge id and the root group's parent
differ). Two parties can therefore hold the same field ids with different structure above
them. The refusal above would catch this within one graph. Across independently built graphs
it is RM's to detect, unless item 7 gives it something to compare.

## 3. Holes in `AddNode` validation (bug)

**[run]** With a validator, `AddNode` refuses a wrong domain, an unknown class and an unknown
property (`graph_mutator.rs:2284-2289`). It accepts:

- a class with no property;
- a property with no class;
- any class and property when the parent node has no class (`ontology.rs:347-362` skips the
  check).

**Ask.** A strict mode on the validator (or on `MutatorOptions`) in which a missing class, a
missing property, or a classless parent is a refusal. RM's rule is that class and property are
required; other callers may want today's lenient behaviour, hence a mode.

## 4. A branch and a model of the same name share a graph id (bug)

**[run]** A graph built from a skeleton recipe gets id `v5("skeleton", name)`
(`graph_mutator.rs:4891`). `is_resource` is not an input, so a branch named `Sign` and a model
named `Sign` are the same graph id. The publication id is derived from the graph id
(`:4836-4837`), so that collides too.

**Ask.** Put `is_resource` (or a "branch" tag) into the derivation, or refuse to create a
graph whose id is already taken by one of the other sort where alizarin can see both. RM can
avoid it with explicit `CreateGraph.graph_id` or distinct names, but it is a quiet trap.

## 5. The branch root's alias is never prefixed or renamed (bug)

**[run]**

- With `alias_prefix: "omen_"`, grafted fields become `omen_sign_meaning`, but the kept branch
  root stays `sign`.
- Grafting the branch a second time with a suffix renames clashing field aliases to `…_n1`,
  but leaves two nodes aliased `sign`.

**Ask.** Treat the root like the other grafted nodes for prefixing and for the clash rename.

## 6. The origin mark has no version (enhancement)

**[run]** Every grafted node carries `sourcebranchpublication_id` (`graph_mutator.rs:3853`),
and it survives serialisation. The publication id is a function of the branch's graph id alone
(`:4836-4837`), so a branch that has since changed carries the same mark. `UpdateSubgraph`
(`:4121`, **[read]**, not run) finds earlier grafts by this mark and so cannot tell which
version a host has.

**Ask.** A publication id that changes when the branch's content changes (a content hash, or
graph id plus a version the publisher sets), with the graph id still recoverable from the
mark or stored beside it. RM cannot work around this: it is the only identity a grafted node
has.

## 7. A grafted node does not say which branch node it was, or how it was grafted (enhancement)

**[run]** Not recorded anywhere in the host graph: the branch's graph id; the branch node a
grafted node came from; the attach node; the prefix and suffix used. Nodegroups, edges and
cards carry no origin at all.

The branch node can be recomputed (grafted id = `v5(host graph id, branch node id, suffix)`),
and RM's prototype does that to answer "this field of this branch, in every model that hosts
it". It needs the branch file and the suffix in hand.

**Ask (either is enough).**

- A public function `grafted_id(host_graph_id, branch_item_id, alias_suffix)` so callers do
  not copy the derivation (`IdRemapper`, `:3551-3625`; the connecting edge, `:3926`), with a
  statement that the derivation is stable across releases. RM's layers depend on two parties
  computing the same ids, so a change here is a breaking change for stored data.
- Or a record of each graft kept on the graph: branch publication, attach node, property,
  prefix, suffix. A graft replays exactly from those values, so this also gives a compact
  schema log entry.

## 8. JSON entry points cannot take a validator (enhancement)

**[read]** The JSON mutation entry points construct no validator (`graph_mutator.rs:4576`), so
mutation CSV/JSON pipelines get no ontology check whatever items 1 and 3 do. RM calls the Rust
API and is not blocked; this is noted because the same branches will be authored through those
pipelines.

## 9. `alias_suffix` is a salt for ids (naming / docs)

**[run]** `alias_suffix` changes every grafted id and no alias. `alias_prefix` changes aliases
and no id. The name suggests otherwise. A doc comment would do; a rename (`id_salt`) with the
old name kept as an alias would be clearer.

## 10. One resource id under two models composes silently (enhancement)

**[run, `reclassify_kept_id.rs`]** `compose_resource_across_layers` given the same resource id
under two different graph ids takes the first layer's model, keeps the tiles of both, and
reports nothing.

**Ask.** Return a warning or a typed outcome for this case, so a caller can refuse or record
it. RM no longer plans to rely on it (branches replace changing a record's model), so this is
low priority.

## 11. The validator does not know the CRM primitive value classes (enhancement)

*Added 3 Dec 2026, after RM built its graft guard on `OntologyValidator`.*

CIDOC CRM defines six primitive value classes: `E59_Primitive_Value`, `E60_Number`,
`E61_Time_Primitive`, `E62_String`, `E94_Space_Primitive`, `E95_Spacetime_Primitive`. The
published CRM 7.1.3 RDFS does not declare them as classes; a property whose range is one of
them (`P3_has_note`, for one) has range `rdfs:Literal` there.

**[run, RM `tests/graft.rs`, the Cairn test]** A validator loaded from that RDFS refuses a node
classed `E62_String` reached by `P3_has_note`: "the ontology has no class …E62_String". That is
how Arches models conventionally type a text field, and how 77 fields of the Cairn and BRACE
models are typed (64 `E62_String`, 8 `E60_Number`, 5 `E94_Space_Primitive`).

**[read]** `ontology.rs` has no handling of `rdfs:Literal` or of the primitives.

The consumer of those models already has the rule RM wants (cairn-world,
`packages/engine/src/ontology.mjs`): the six are known classes marked literal; a literal class
is valid exactly where the property's range is `rdfs:Literal`; a non-literal class there is
refused ("P3_has_note takes a literal, not X"); a literal class under a property with an
entity range is refused.

**Ask.** The same rule in `OntologyValidator`, either built in for the CRM namespace or as a
documented way to declare literal classes (for example `rdfs:subClassOf rdfs:Literal` in a
loaded file). Until then RM does it itself (`branch.rs`, `Ontology::literal_rule`): a class is
literal when it is a subclass of `rdfs:Literal`; a file embedded in the binary
(`crates/ros-madair-mcp/ontology/crm-primitives.rdfs`) declares the six that way and is added to
the files handed to `OntologyValidator::from_rdfs_xml` when one of them defines a term in the
CRM namespace (`--crm-primitives off` turns that off); and the three refusals above are made
before `validate_edge_multi` is called. With the six declared as subclasses of `rdfs:Literal`,
the validator's own subclass reasoning already accepts `E62_String` under `P3_has_note` and
refuses the three cases; what RM adds is the wording and independence from how a given RDFS is
written.

---

## Not asked of alizarin

These stay in RM: the branch library and its naming rule; one fixed way to graft (no suffix,
a stated attach point); carrying the graft in the layer so readers that lack it refuse with
the reason; a "field F of branch B" reference in queries.

## Unconfirmed, mentioned so it is not lost

In an earlier RM spike, `hydrate_layers` with `LayeredGraph(NPC, [Place])` lost a `label_group`.
It was not investigated and may be RM's fault. No ask until someone reproduces it.

## What RM needs to know about a release

- Which of 1 to 5 changed behaviour, so RM can remove the matching guard and flip the tests in
  `branch_graft.rs` that currently assert the gap.
- Whether any id derivation changed (item 7). If it did, RM needs to know before pinning.
- The form of the new publication id (item 6), and whether graphs serialised by alpha.153 load
  unchanged.
