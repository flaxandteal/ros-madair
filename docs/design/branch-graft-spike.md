# Grafting a published branch instead of changing a record's model: what happens today

*2026-12-03. A spike, following `reclassify-kept-id.md`. **Nothing here is built.** What was RUN
is in `crates/ros-madair-mcp/tests/branch_graft.rs` (5 tests; the printed observations are the
`SPIKE|` lines of `$RM_BENCH_DATA/branch-graft/spike.log`), on `feat/multihop` `aad6034`,
alizarin-core `=2.0.0-alpha.153`, format 8. Each claim below is marked **[run]** (a test asserts
it), **[read]** (read in source, not run) or **[not checked]**.*

The idea under test: a record keeps its one model. When a layer learns that "a man with a horse's
head has a *sign*", it does not move the record to another model; it grafts a reusable branch (an
alizarin graph with `is_resource = false`) into the record's model with
`GraphMutation::AddSubgraph` and files the value under the grafted fields. The base would publish
a library of such branches.

The branch used throughout, built with alizarin from a recipe, and a toy ontology in which
`has_sign` runs from a Being to a Sign:

```text
Sign (branch)                              class Sign
  sign_meaning    string, one              class Meaning   via has_meaning
  sign_sightings  (list)                   class Sighting  via has_sighting
    sighting_note string                   class Meaning   via has_note
```

alizarin paths below are under
`~/.cargo/registry/src/*/alizarin-core-2.0.0-alpha.153/src/`.

## The three answers

### 1. Same ids across layers? Yes, with three conditions

Two parties who each graft the same branch into the same model at the same node get **the same
graph, byte for byte** when serialised: node, nodegroup, edge, card and widget ids. **[run, `q1`]**

What an id is made from **[run for nodes, edges, cards, the connecting edge; read for the rest:
`graph_mutator.rs:3551-3625` (`IdRemapper`), `:3926` (connecting edge), `:477` (`generate_uuid_v5`)]**:

| Id | Made from |
|---|---|
| grafted node | host graph id + the node's id **in the branch** + `alias_suffix` |
| grafted nodegroup | the new id of its grouping node (so: the same three) |
| grafted edge, card, widget, constraint | host graph id + its id in the branch + `alias_suffix` |
| the one new edge, host node to branch root | host graph id + attach node's id + the root's new id + `alias_suffix` |

Nothing random, nothing from the clock. Not an input: the alias (the brief's "graph id + alias"
holds for `AddNode`, not for a graft), `alias_prefix`, the attach point (except in the one
connecting edge), the branch's graph id or publication, the order of other mutations.

So the conditions are:

- **the same branch file.** The ids hang on the ids inside the branch. A branch built with
  alizarin from a recipe has deterministic ids (graph id from its NAME alone,
  `graph_mutator.rs:4891`; node ids from graph id + alias) **[run]**. A branch exported from
  Arches has whatever ids Arches gave it; then the file is the shared input **[read]**.
- **the same host graph id.**
- **the same `alias_suffix`** (normally none).

The variations asked about, all **[run, `q1`]**:

| Variation | Result |
|---|---|
| Different attach point (root, or a field group `body`) | The SAME node, nodegroup, card and widget ids. One edge id differs, and the grafted root group's parent. **Gap:** two layers that graft at different places write under the same field ids with different shapes above them, and nothing notices |
| `alias_prefix` | The same ids, other aliases (`omen_sign_meaning`). The kept branch root is NOT prefixed (still `sign`) |
| `alias_suffix` | Every id differs. The aliases do not change: the suffix is a salt for ids, not an alias suffix |
| After an unrelated earlier mutation | No effect |
| After an earlier mutation that took the alias `sign_meaning` | Same ids; the grafted field is renamed `sign_meaning_n1`. So two layers can hold one field id under two aliases |
| Same branch twice, no suffix | **Accepted, and the graph is then broken:** each grafted node id is in it twice (11 nodes, 7 distinct ids), under `sign_meaning` and `sign_meaning_n1`. Nothing refuses it |
| Same branch twice, second with a suffix | Distinct ids; clashing aliases get `_n1`; but two nodes are both aliased `sign` (the root is never renamed) |
| Another host model | No id in common. The aliases are the same |

The grafted root is kept as a node and becomes a field group of its own in the host; fields that
sat directly under the branch root are in it. Its cardinality is the branch's (here `1`: one Sign
per record). **[run]**

### 2. Does branch origin survive? Partly. Class and property: kept, and not validated

**Origin [run, `q2`].** Every grafted node, the kept root included, carries
`sourcebranchpublication_id` = the branch's publication id (`graph_mutator.rs:3853`). It survives
serialisation and the graph file a reader loads (`session::load_graphs`). An unpublished branch
is refused (`:3689-3698`). What is NOT kept:

- nothing on nodegroups, edges or cards;
- the branch's **graph id** appears nowhere in the host graph;
- **which branch node** a grafted node was. It can be recomputed (id = host + branch node id +
  suffix) by someone who holds the branch and knows the suffix; it is not stored;
- the attach point as such, the prefix and the suffix used;
- **the version.** alizarin's publication id is a function of the branch's graph id alone
  (`:4836-4837`), so a changed branch has the same mark **[run]**.

**Class and property [run, `q2`].** Each grafted node's `ontologyclass` and `parentproperty` and
each branch edge's `ontologyproperty` are the branch's, unchanged. The attaching property is put
on the new edge only; the kept root's own `parentproperty` stays empty (Rós Madair's
`property_into` reads the edge as a fallback, `crates/ros-madair-handlers/src/ontology.rs:113`,
so `browse` would still show it **[read]**).

**Validation: none. [run, `q2`]** With an `OntologyValidator` supplied in `MutatorOptions`,
`AddSubgraph` accepted all of:

| Graft | Result |
|---|---|
| `has_sign` from a Being (valid) | accepted |
| `has_sign` from a Place (wrong domain) | **accepted** |
| a property the ontology does not have | **accepted** |
| no property at all (the edge then has none) | **accepted** |
| a branch whose own classes and properties the ontology does not have | **accepted** |

The cause **[read]**: the dispatcher calls `apply_add_subgraph(graph, params)` without the
options (`graph_mutator.rs:2220`, `:3677`), so the validator never reaches it. `AddEdge` is the
same (`:2516`). The JSON entry points never have a validator at all (`:4576`).

What alizarin does validate today, for contrast **[run]**: `AddNode` with a validator refuses a
wrong domain, an unknown class and an unknown property (`:2284-2289`), naming the declared
domain. It still accepts a class with no property, and a property with no class, and skips the
check when the parent node has no class (`ontology.rs:347-362`).

So the owner's hard requirement is **not met by `AddSubgraph`**. The building block exists and
works: `OntologyValidator::validate_edge_multi(host node's classes, property, branch root's
classes)` gives the right answer for the attaching edge, with the declared domain in the error
**[run]**. Rós Madair would have to call it, refuse an empty class or property itself, and check
the branch's inside (once, when the branch is published).

### 3. Can a query reach a branch's fields across host models? Partly: by luck of naming, not by design

Set-up **[run, `q3`]**: the base head of the structured fixture world (models without the
branch); one contributing layer whose NPC and Place graphs both carry the Sign branch at the
root, with a sign on two NPCs and one Place. The one branch field has two node ids, one per host,
and nothing stored says they are the same field.

| Route | Result |
|---|---|
| Query IR, one model, by alias, grafted graph | **Yes.** Also the nested field, and the text of the values |
| Query IR, `model: {class}` + alias | **Yes, if** both roots carry a common class AND the field has the same alias in both. Refused whole (`unknown path alias`) if any model of the class lacks the branch, or calls the field something else (`q3b`) |
| Query IR, by the branch's own class (`{class: Sign}`) | **No.** A class reaches a model through its ROOT only (`crates/ros-madair-handlers/src/ontology.rs:59`); "everything that has a Sign" cannot be said |
| Query IR, by property on a value field | **No.** `{property}` is for link fields; `has_value`, `concept`, `range` take one alias string (`crates/ros-madair-query/src/lib.rs:104`, `:276`) |
| MCP `query`, per model, by alias, by `{property}`, by a guess with class | **Yes** (the server turns the property into the one alias it names, `crates/ros-madair-mcp/src/fields.rs:637`) |
| MCP `query`, `{class}` model + alias or `{property}`, same alias in both hosts | **Yes**, 3 records, `models: [NPC, Place]` |
| MCP `query`, `{class}` model + a guess | **No answer:** asks the caller to choose between `NPC > Sign > sign_meaning` and `Place > Sign > sign_meaning` |
| MCP `query`, `{class}` model, alias differs in one host (`q3b`) | **No answer** by property or by guess: "several fields carry this property; this condition takes one field" |
| MCP `find` | **Yes**: it searches the text of every model, so it finds the values in both hosts (not "has a value", and only for strings) |
| MCP `browse` | Lists the grafted fields under `sign.` with class and property; by description lists the field once per host. Nothing says they came from a branch |
| By branch origin | **No.** Nothing in Rós Madair reads `sourcebranchpublication_id` |

**What is missing, precisely.** Not data: the tiles are there and each host's field answers. What
is missing is a way to NAME the branch field across hosts:

1. a field reference that means "this field of this branch", resolved at compile time to each
   host's own node, as `{property}` is for link fields today;
2. a model scope that means "every model that hosts the branch" (a root class is the only
   cross-model scope today, and a missing field refuses the whole query instead of skipping the
   model).

**It needs no on-disk change**, given what readers are already handed. A test-only prototype
(`records_with_branch_field` in the test file) answers "all records with a value in the branch's
`sign_meaning`" across both hosts, also when one host calls it `omen_sign_meaning` **[run, `q3`,
`q3b`]**. It uses the published branch and the model graphs only: the field's id in a host is
`v5(host graph id, branch node id, suffix)`, checked against the origin mark, then one ordinary
alias query per host, united. Its conditions are the real requirements:

- the reader holds the **grafted model graphs** (today supplied from outside, unsigned; a reader
  with the base's graphs does not know the field exists);
- the reader holds the **branch** (to know the branch node's id), or the mapping from grafted
  node to branch node is stored somewhere. alizarin keeps none;
- the **suffix** is known (none, by convention, or recorded).

An index in the head ("field X is branch B's field Y") would be needed only to answer without
the graphs. That would be an on-disk addition and belongs with the schema carrier of
`schema-realignment.md` decision 5, not here.

## Observations on the way

- **A grafted layer composes over an ungrafted base. [run, `q3`]** The stack opens. `get` shows
  the base's values and the layer's sign in one record; `scene` lists the grafted fields; the
  base's fields answer as before; `duck.resource_tiles` returns all 8 tiles.
- **A reader with the base's graphs only shows the record without the sign, and says nothing.
  [run, `q3`]** A query on the field finds no such field. `find` still finds the value (the text
  index is in the head), so it names a record whose `get` does not show why. This is the fault
  `schema_realignment.rs` `s2` found, unchanged: the layer must carry or name its schema.
- **The head holds no trace of the graft. [run]** The layer's manifest names neither branch nor
  publication. Its only mark is the grafted root groups among `compose.single_nodegroups`.
- **Cardinality. [run, `q1`, `o1`]** The grafted root group takes the branch root's cardinality
  (`1` for an alizarin skeleton branch). `remember` therefore refuses a second sign on a record
  ("single-valued … pass replace"). "A thing may have several signs" must be decided in the
  branch before it is published, or widened in the host afterwards (the stack-wide rule of
  decision 1 then applies).
- **`remember` writes to grafted fields if handed the grafted graphs. [run, `o1`]** A value, a
  second value (refused, single), a nested field (filed under the record's sign tile), and the
  other host all behave as ordinary fields. It grafts nothing itself and checks no ontology.
  Handed the base's graphs it answers `needs_choice` with unrelated fields.
- **A branch and a model of the same name share a graph id. [run here for the branch; `s2` of
  `schema_realignment.rs` for the model]** Both are `v5("skeleton", name)`; `is_resource` is not
  in it. A library needs distinct names, or explicit graph ids (`CreateGraph.graph_id`).
- **`UpdateSubgraph` exists [read, `graph_mutator.rs:4121`]**: it finds the nodes of an earlier
  graft by the origin mark and updates them in place, keeping ids. Not run. With one publication
  id per branch for ever, it cannot tell which version a host has.
- **Tier [read, not run].** The field cut is by nodegroup id and takes every group below
  (`crates/ros-madair-emit/src/lib.rs:51-54`, `tiergraph.rs`), so naming the grafted root group
  cuts the whole graft, graph file included. The ids differ per host, so "withhold the Sign
  branch" is one id per hosting model. They are computable from the branch.
- **Arches export [read, not run].** A search of the crates by name found no Arches exporter (a grep, not a review). In Arches
  `sourcebranchpublication_id` is a foreign key to a published graph (alizarin's own comment,
  `graph_mutator.rs:3686-3688`), so a grafted model would import only where that branch is
  published under the same publication id. alizarin's is derived; one Arches assigns would not
  match.

## What a "graft a published branch" stage would need

In dependency order. None of it is started.

1. **A branch library the base publishes**: branch graph files, published (alizarin refuses
   otherwise), each validated once against the base ontology, node by node and edge by edge,
   since a graft carries its inside over unchecked. Distinct names or explicit graph ids. A
   stated cardinality for the root.
2. **One fixed way to graft**, so that independent layers agree: no suffix, no prefix unless
   recorded, and a rule for the attach point. The ids already agree when these do.
3. **Refusals alizarin does not make**, in Rós Madair, before `AddSubgraph`:
   - the attaching edge fails `validate_edge_multi`; or the host node has no class; or the
     property is empty. The refusal names the declared domain and range (the validator returns
     them);
   - the branch is already grafted in this model with this suffix (today: a broken graph);
   - the branch is grafted elsewhere in this model by a lower layer (same ids, another shape).
4. **The layer must name its graft where readers will find it.** A graft replays exactly from
   (branch, host model, attach node, property, prefix, suffix), so a schema log could carry
   those six values in place of a graph, if readers hold the library. This is the carrier of
   decision 5; the graft does not change that decision, it makes the log entry small.
5. **A branch field reference in the query IR and the MCP resolver**, compile-time only, as
   prototyped: "field F of branch B" over "every model hosting B". Also: a model of the scope
   that lacks the field should be skipped, not refuse the query.
6. **Recording the branch version** if branches are to change: alizarin's origin mark cannot
   tell versions apart.

## Not checked

- The browser path (the compiler's layered views on a bare DuckDB connection, as
  `schema_realignment.rs` runs it). Only `ros-madair-duck` and the MCP tools were run.
- An edit-mode overlay; signed heads and a strict trust policy; a tiered head.
- Two layers that each graft independently, stacked. The graphs are identical **[run]**; that
  two layers writing under the same new field ids compose is `s3` of `schema_realignment.rs`,
  not rerun here.
- A graft under a field group rather than the root, with tiles under it.
- Facets, `concept` and date fields inside a branch (the branch here has strings only), and a
  link field inside a branch (where `{property}` addressing would apply).
- alizarin's `LayeredGraph` over a base graph and a grafted one; `UpdateSubgraph`.
- The real Cairn NPC and Place models, and a branch exported from Arches.
