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

## Level A — schema-level summary (propose building)

One row per (field, target model) that has at least one edge in the layer:

| Column | Meaning |
|---|---|
| `src_graph`, `src_model_class` | Model of the source resources and the class(es) of its root node |
| `src_node`, `src_nodegroup` | The link field (today's edge key), so a row maps to one band of one edge file |
| `domain_class`, `property`, `range_class` | The field's ontology triple, as the model declares it (see below) |
| `tgt_graph`, `tgt_model_class` | Model actually reached and its root class(es); `NULL` graph = target not in this layer ("external") |
| `edge_count`, `src_count`, `tgt_count` | Edges, distinct sources, distinct targets |
| `max_out`, `max_in` | Largest out-degree and in-degree, for fan-out bounds |

- **Size.** Tens to a few hundred rows per layer (the 10M benchmark corpus: 15). Loaded at open.
- **Emit.** One `GROUP BY` over the edge stage joined to the resources stage for the target's
  model; classes and properties are read from the models already in the prebuild. No change to
  existing files.
- **Stored as** `summary.parquet` in the head, listed in the manifest and covered by the
  signature like every other artifact.

Reader API (all answered with zero edge reads):

- `relationships(src_class?, property?, tgt_class?)` → matching rows with counts: the
  aggregation unit for "how are people related to places here".
- `can_reach(shape)` → false when some step of a path shape has no row.
- `fan_out(src_node)` / `fan_in(src_node)` → `edge_count / src_count`, `max_out`, for hop ordering.
- `fields_for(property, class?)` → the `(src_node, src_nodegroup)` bands realising a property,
  which is what a class/property-addressed query expands to. The compiler can already derive
  this from the models (in progress, no format change); the summary adds *which of them have
  data, and to which target models*, so empty branches are dropped before any read.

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
