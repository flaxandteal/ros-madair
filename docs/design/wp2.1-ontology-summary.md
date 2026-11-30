# WP2.1 (revised) — ontology-keyed relationship summary

*2026-11-30. Replaces the WP2.1 text in `RM-ACTION-PLAN.md`. Decisions recorded at the end;
Level A is approved for build, including the `FORMAT_VERSION` bump. Level B is shelved.*

## Why this replaces the drafted WP2.1

v1's summary quads (`RosMadair.old/crates/ros-madair-core/src/summary_quads.rs`) were
`(page_s, predicate, page_o, edge_count, subject_count)` with the predicate an ontology
property. That gave two things the current engine has lost:

1. **Routing by ontology term.** One relationship could be followed across models without
   knowing each model's field alias.
2. **An aggregation unit.** "What relationships exist between these kinds of thing, and how
   many" was answered from the summary alone.

The drafted WP2.1 kept the page statistics and dropped the ontology key: it was keyed by
`src_node`, a field of one model. This note restores the key, and splits the summary into two
levels because a measurement (below) says the page level does not pay for itself yet.

## Level A — schema-level summary (built)

*As built on `feat/multihop-summary` (FORMAT_VERSION 7). The authoritative column
documentation is on `ros_madair_format::SUMMARY_FILE`; the reader rules are in the
module docs of `crates/ros-madair-duck/src/summary.rs`.*

One file, `summary.parquet`, with two kinds of row told apart by `src_node`:

- a **relationship row** (`src_node` not NULL): one per (field, target model) that has at
  least one edge in the layer;
- a **model row** (`src_node` NULL): one per model the layer *declares* (every graph it was
  emitted with, minus tier-excluded models), including a model with no resources and no
  edges in the layer. It carries `src_graph`, `src_model_class` and `resource_count`; every
  other column is NULL.

| Column | Type | Meaning |
|---|---|---|
| `src_graph` | VARCHAR | Model of the source resources (relationship row) / the model (model row) |
| `src_model_class` | VARCHAR[] | The class(es) of that model's root node; `[]` if unannotated |
| `src_node`, `src_nodegroup` | VARCHAR | The link field (today's edge key), so a row maps to one band of one edge file; NULL on a model row |
| `domain_class` | VARCHAR[] | Class(es) of the field's parent node; `[]` if none |
| `property` | VARCHAR | The field's first ontology property; NULL if none |
| `properties` | VARCHAR[] | Every property the field carries (see below); `[]` if none. This is what a property reference is matched against |
| `range_class` | VARCHAR[] | Class(es) declared on the field's own node; `[]` if none |
| `tgt_graph` | VARCHAR | Model actually reached; NULL = target not in this layer ("external") |
| `tgt_model_class` | VARCHAR[] | Its root class(es); `[]` = in this layer but its model has no root class; NULL exactly when `tgt_graph` is NULL |
| `edge_count`, `src_count`, `tgt_count` | BIGINT | Edges, distinct sources, distinct targets |
| `max_out`, `max_in` | BIGINT | Largest out-degree and in-degree, for fan-out bounds |
| `resource_count` | BIGINT | Model rows only: distinct resources of the model in the layer (0 allowed); NULL on a relationship row |

- **Why `properties` as well as `property`.** The compiler matches a property-addressed
  path against a *list* per field (`parentproperty`, the schema edge's `ontologyproperty`,
  each non-empty `config.graphs[].ontologyProperty`). The summary stores that same list,
  read by the same function (`ros_madair_handlers::ontology::link_properties`), so the two
  agree by construction; `property` is its first element.
- **Why model rows.** A layered model's classes are unioned at open. Relationship rows only
  mention a model that has an edge in the layer, so a layer that merely extends a model
  (adds a class, holds none of its links) would contribute nothing and `can_reach` could
  answer a false "no" for a shape needing that class. Model rows state every declared
  model's classes regardless of edges.
- **Size.** Tens to a few hundred rows per layer (the 10M benchmark corpus: 15 relationship
  rows plus one per model). Loaded at open.
- **Emit.** One statement over the edge stage joined to the resources stage for the target's
  model, unioned with one row per declared model; classes and properties are read from the
  models already in the prebuild. Computed after any tier cut. No change to existing files.
  A head with no link edges still gets the file (model rows only).
- **Stored as** `summary.parquet` in the head, listed in the manifest and covered by the
  signature like every other artifact.

Reader API on `DuckReader` (all answered with zero edge reads; each class/property-taking
call has an `_expanding` variant taking the compiler's `OntologyExpansion`):

- `relationships(src_class?, property?, tgt_class?)` → matching relationship rows with
  counts: the aggregation unit for "how are people related to places here". Filters match
  what a row *states*; a row that states nothing in a filtered column (unannotated, or an
  external target) is left out.
- `can_reach(shape)` → `Yes` / `No` / `Unknown` for a `PathShape` (optional start class,
  then forward steps of optional property and optional target class). Steps chain through
  the models actually reached. `No` is exact; anything the summary cannot rule out
  (external target, unannotated model or field) counts as reachable.
- `fan_out(src_node)` / `fan_in(src_node)` → `FanStats { edge_count, endpoint_count, max }`
  with `mean()`, for hop ordering.
- `fields_for(property, class?)` → the `(src_graph, src_node, src_nodegroup)` bands
  realising a property that *have data*, which is what a class/property-addressed query
  expands to once empty branches are dropped.
- `models(class?)` → the declared models: graph id, classes unioned across layers, and
  per-layer resource counts (their sum is an upper bound under overlays).
- `summary_unknown_layers()` → the layers with no readable summary.

Answers are `SummaryAnswer::Known(v)` or `SummaryAnswer::Unknown { partial }` (some layer
has no summary; `partial` is what the others say).

### The ontology key comes from alizarin's structure

An alizarin model is a tree of nodes joined by edges. Every node carries its ontology
class(es) (`StaticNode.ontologyclass`, a list) and every edge the property that joins its
domain node to its range node (`StaticEdge.ontologyproperty`, mirrored on the range node as
`parentproperty`). `alizarin_core::ontology::OntologyValidator` checks each edge's property
against the RDFS domain and range, with subclasses expanded. So for a link field:

- `property` = the property of the edge into the field's node;
- `domain_class` = the class(es) of that edge's domain node (the field's parent, which need
  not be the model root);
- `range_class` = the class(es) of the field's own node: the declared class of what it points at;
- the model's class = the class(es) of the root node.

The triple is therefore declared by the model and needs no lookup of target resources.
`tgt_graph` / `tgt_model_class` are the *observed* targets and may be narrower than, or (if
the data ignores the declaration) different from, `range_class`. Class lists are stored as
lists; a layered model's unioned classes are taken at open, not at emit. A field nested under
intermediate nodes has a longer property path from the root; the summary records the last
step only, which is also what property-addressed queries match.

## Level B — block-level summary (shelved)

The v1 idea proper: add `src_block`, `tgt_block` to the key so a hop can be restricted to the
row-group ranges that can contain its answers.

Measured on the 10M corpus, blocks = equal slices of each model ordered by `cluster_key`:

| Blocks per model | Summary rows | Size at 28 B/row |
|---|---|---|
| 64 | 61,440 (every cell populated) | 1.6 MiB |
| 1,024 | 6.6 M | 176 MiB |
| 8,192 | 9.7 M | 260 MiB |

At 64 blocks every (field, source block, target block) cell is occupied, so it prunes nothing;
at finer grain it approaches one row per edge. The benchmark corpus has no locality between a
resource's block and its link targets' blocks. v1 depended on that locality. So Level B is
worth building only if real heads show it: **measure the same table on the Aonach and Chennai
heads first** (a script, no engine change). `docs/graph-clustering-spike.md` is the related
question of whether a link-aware clustering key could create the locality.

## Layered composition

- Summaries are per layer. The reader exposes the concatenation with the layer id attached.
- Counts add across layers but are **upper bounds** once an overlay overrides a field group of a
  resource in a lower layer (the lower layer's edges from that group are shadowed).
- A "no such relationship" answer is exact only when no layer has a row for it. `can_reach`
  must therefore consult every layer in the stack, and must return true for any step whose
  target is "external" in some layer.
- A head without `summary.parquet` (older format, or a slice that drops it) makes every
  summary call return "unknown", never "none".
- Model classes are the union over every layer's model row for the model. `resource_count`
  adds across layers and is an upper bound (a resource an overlay extends is in both).
- An offline slice's summary is recomputed from the slice's own edge and resource files;
  the annotations come from the source reader's summary. It keeps a model row for every
  model the source declares (resource count recounted, 0 allowed), so slicing never loses a
  class declaration. A source with no summary yields a slice with none ("unknown").

## What it does not do

- It does not speed up a single-seed walk; that is the per-hop floor (see
  `bench/multihop/results/`). It removes reads for existence, count and planning questions,
  which matters most over HTTP.
- It does no inference. Sub-property and sub-class expansion is the caller's map, as in the
  compiler work.
- It does not resolve identity across layers: a target in another layer is "external" here.

## Decisions (2026-11-30)

1. Format bump for `summary.parquet`: approved.
2. Property of a link and class of a model: as alizarin's structure defines them (above).
3. Offline slices recompute the summary for the slice; they do not carry the full head's.
4. Level B: skipped for now.

## Acceptance (Level A)

- `summary.parquet` under 100 KB at 10M edges; emitted in under 5% of emit time.
- Each reader call verified against the equivalent full query on the benchmark corpus.
- Through `open_layers` with an overlay: counts are documented upper bounds; `can_reach` never
  returns a false "no".
- Verification and tamper tests unchanged and green; a tampered `summary.parquet` refuses the head.
