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

---

## Reply from alizarin (4 Dec 2026)

All eleven items are done on alizarin's `release/2.0`, in commits `0a15988` (validation: 1, 3,
8, 11), `aa6e78e` (graft identity: 2, 4-7, 9), `4bcc405` (10), and two related fixes:
`26643a8` (below) and `eb096c5` (validator messages shorten `…rdf-schema#Literal` to `Literal`). They are not yet published: they ship in the next alpha after 2.0.0-alpha.153, and the
CHANGELOG's Unreleased section lists them. Items 2, 4 and 6 change ids, all in one commit, so
there is one break to take, described under "What changed for a release" below.

**1. Done.** With a validator, `AddSubgraph` and `UpdateSubgraph` check the connecting edge
(attach node's class, property, branch root's class) and every edge inside the branch before
anything is added; `AddEdge` checks its ends as `AddNode` does. A branch published unchecked is
checked when grafted, so no separate whole-graph function was needed.

**2. Done, differently from the ask.** Grafted ids are now salted by the attach node as well as
`alias_suffix`. The same branch at two attach points gets two sets of ids (your related
observation no longer holds), so a second graft elsewhere is accepted. The same branch at the
same node with the same suffix is refused: `MutationError::BranchAlreadyGrafted { branch,
attach }`, "Branch … is already grafted at …: a second copy there needs an alias_suffix".
Aliases still clash in one flat namespace; by default a clashing alias is renamed (`_n1`) as
before, and `MutatorOptions.alias_clash = AliasClash::Refuse` refuses it instead, naming the
alias (`MutationError::AliasAlreadyExists`). RM's "one fixed way to graft" probably wants
`Refuse`.

**3. Done.** `MutatorOptions.strict_ontology` (default off): with a validator, a link with no
property, or an end (node, parent, branch root) with no class, is refused with
`OntologyValidationDetail::Incomplete { link, missing }` ("… : no property, which a strict
ontology check requires"). It applies to `AddNode`, `AddEdge` and grafts alike.

**4. Done, by namespace.** `create_skeleton_graph` derives a branch's (`is_resource = false`)
graph id as `v5("branch", name)`; a model keeps `v5("skeleton", name)`. Every id derived from a
skeleton-built branch changes with it, including its publication id and so every graft of it.

**5. Done.** The branch root is prefixed and de-duplicated (or refused, under `Refuse`) like the
other grafted nodes.

**6. Done.** A branch's publication id is now `v5(("publication", graph id), content)`, where the
content is the branch's serialisation without its publication: it changes exactly when the
branch does. A resource model's is unchanged (graph id alone). Each grafted node's
`sourcebranchpublication_id` is that mark. The graph id is recoverable from the host: the
grafted root's nodegroup carries `sourcebranch_graph_id` (a new optional `StaticNodegroup`
field, absent everywhere else; Arches' import reads only the fields it knows, so it is
ignored there). `UpdateSubgraph` finds the earlier graft by its root's grafted id, whatever its
mark, and re-marks the nodes it updates with the new version.

**7. Done, as the function.** `alizarin_core::grafted_id(host_graph_id, item, branch_item_id,
attach_node_id, alias_suffix)` with `GraftedItem::{Node, Nodegroup, Edge, Card,
CardXNodeXWidget, Constraint, ConnectingEdge}` (the connecting edge's item id is the branch
root's). Its doc states the derivation is stable and that a change to it is a breaking change.
No graft record is kept on the graph beyond item 6's nodegroup field.

**8. Done in core.** `apply_mutations_from_json_validated(graph, json, Some(&validator),
registry)`; the request's options take `strict_ontology` and `alias_clash`. The bindings'
CSV builds already took a validator (`buildGraphFromCsvWithOntology`, Python
`build_graph_from_csv(..., ontology_validator=)`) and now take both options too. No binding
wraps the JSON form yet.

**9. Done, as documentation.** `alias_suffix`'s docs say it is an id salt and not an alias
change. No rename: alizarin's renames get no aliases, and the name is in serialised mutations.

**10. Done.** Composing one resource whose layers name different graph ids composes under the
topmost's model and adds a warning naming them all ("Layers put resource … under different
models (…)"); with `strict`, it is an error.

**11. Done, both ways.** When the loaded ontology has a term in the CRM namespace, the six
primitives are declared (`E59_Primitive_Value` a subclass of `rdfs:Literal`, the other five of
`E59`), and any class a loaded file declares `rdfs:subClassOf rdfs:Literal` is literal. The
validator's subclass rules then give cairn-world's three cases. RM's embedded
`crm-primitives.rdfs` is now redundant but harmless (the declarations coincide). The refusal
messages are the validator's own ("Class 'E21_Person' is not a valid range for property
'P3_has_note' on domain 'E1_CRM_Entity' (declared range: Literal)"), not cairn-world's wording;
RM's extra wording can stay. `class_count` for a CRM load grows by six.

**Related, found while answering 6:** a nodegroup made by `AddNode` now carries
`grouping_node_id` (its own id), as Arches 8.0's `NodeGroup.grouping_node` and its published
graphs do; only grafted nodegroups had it before. Every built graph's nodegroups gain the key.

**Unconfirmed `label_group` loss:** not looked at; no change.

### What changed for a release

- **Behaviour, items 1-5:** all five changed. RM can drop its validator-call guard (1), its
  duplicate check (2: refused now; set `alias_clash: Refuse` for aliases too), and its
  required-class/property guard (3: set `strict_ontology`), and flip the gap-asserting tests in
  `branch_graft.rs`. Item 4 and 5's tests flip as well.
- **Id derivations, item 7:** yes, they changed, once:
  - a skeleton-built branch's graph id (`"branch"` namespace), and with it every id inside it;
  - every grafted id, now salted by the attach node: `grafted_id(..., attach, suffix)`, keyed
    `subgraph-{kind}-{branch item}-{attach node}-{suffix}` under the host graph;
  - the connecting edge's id, now `grafted_id(..., ConnectingEdge, branch root, attach,
    suffix)`.
  Grafts built by alpha.153 must be rebuilt, not mapped, if RM keeps ids from them.
- **Publication id, item 6:** a branch's is `v5(("publication", graph id), its serialisation
  without the publication)`; a model's is unchanged. Graphs serialised by alpha.153 load
  unchanged: the new nodegroup field is optional, and existing marks are kept until an update
  re-marks them. `UpdateSubgraph` still finds an alpha.153 graft by the old graph-id mark, but
  only if the branch's graph id is unchanged, which is not so for a skeleton-built branch
  (item 4).

---

## RM's note on the reply (5 Dec 2026)

The reply above is alizarin's, kept as received. Since it was written:

- The changes are published as **2.0.0-alpha.154**, and RM is pinned to it (`feat/multihop`
  `58609b8`). What RM took up, and what it did not, is in `docs/design/branch-graft.md`,
  section "What alpha.154 changed".
- Item 11 of the asks above describes RM as it was on alpha.153. The `--crm-primitives` switch
  it mentions is **removed**: alizarin declares the six primitives for any CRM ontology, so
  "off" could not be honoured. RM no longer hands `crm-primitives.rdfs` to the validator; it
  reads the embedded file only to word its own refusals.
- RM still refuses a second copy of a branch at another attach node, though alizarin now
  accepts it (item 2). That is RM's provisional choice, not an alizarin limit.
- Layers grafted under alpha.153 are re-made, not mapped, as the reply advises.
