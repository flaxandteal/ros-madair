# WP0.2 — Query IR expressivity audit

Every SPEC query written as Query IR (`ros-madair-query::Expr`) and compiled with the one
compiler (`ros_madair_compile::compile_query`, the function `DuckReader::resolve_ids_linked`
calls). The compiler was **not** extended.

- IR files: `bench/multihop/queries/<id>.json` — `query` is the full IR; `hop_prefixes` is the
  IR at each hop depth. The harness evaluates each prefix on its own and reports, per SPEC's
  resolved semantics, the nodes *first reached* at that depth (deduplicated against the seed
  and all shallower depths).
- Resolved semantics (SPEC ce08f9a) applied: Q1 excludes the seed (`All(.., Not(seed))`); Q2/Q5
  return the root only (one row); C3 is the aggregate (IR paired with counting SQL).
  Model names (`"Building"`) are rewritten to graph ids by the harness, as `aonach-query` does.
- Lowered SQL: `bench/multihop/queries/lowered/<id>.sql` (compiled against the 1M head, first
  seed, before the `$SELF` splice described in G1).
- Placeholders in the IR files:
  - `"$SEED"` — replaced with the seed UUID in the IR JSON before parsing. Real IR semantics
    (used as a `has_link.target` / `backlink.target`).
  - `{"backlink": {"target": "$SELF"}}` — **not** real IR semantics. It stands for "the seed
    resource itself", which the IR cannot say (G1). It compiles to
    `SELECT DISTINCT src_resource AS resource_id FROM edges_rev WHERE target_resource = '$SELF'`;
    the harness replaces exactly that string in the compiled SQL with
    `SELECT '<seed>' AS resource_id`. Nothing else in the SQL is touched.
  - `"$C1.min_lng"` etc. — C1's fixed bbox, from the corpus `params.json`.

## Summary table

| Query | IR file | Compiles | Expressible in IR alone | Lowered shape | Gap |
|---|---|---|---|---|---|
| Q1 | `queries/Q1.json` | y | no | `(UNION of 4 independent nested edges semijoin chains, lengths 1–4) INTERSECT (tiles EXCEPT seed)` | G1 (anchor and seed exclusion), G2 (transitive: unrolled to depth 4; 10 semijoins for 4 hops), G4 |
| Q2 | `queries/Q2.json` | y | no | `(UNION of 10 chains, lengths 1–10) INTERSECT (tiles EXCEPT has-derived_from)` | G1, G2 (unrolled to 10; 55 semijoins), G4 (root test = full `tiles` scan) |
| Q3 | `queries/Q3.json` | y | no | one 4-deep nested `edges` semijoin | G1 only |
| Q4 | `queries/Q4.json` | y | no | 3-deep nested semijoin `INTERSECT (tiles EXCEPT seed)` | G1 (twice: anchor and "other than seed"), G4 |
| Q5 | `queries/Q5.json` | y | no | `(UNION of 8 chains) INTERSECT (tiles EXCEPT has-parent)` | G1, G2 (unrolled to 8; 36 semijoins), G4 |
| Q6 | `queries/Q6.json` | y | no | `concept_index` semijoin `INTERSECT` 4-deep nested semijoin (hop 3 is the one target-bound `OnLink`) | G1 only |
| Q7 | `queries/Q7.json` | y | **yes** | 3-deep nested semijoin; leaf is `HasLink(lives_at, target = seed)` | none |
| C1 | `queries/C1.json` | y | **yes** | `concept_index` semijoin `INTERSECT` `tiles` geo-overlap scan | none (Bbox is coarse without the spatial extension; exact for point footprints) |
| C2 | `queries/C2.json` | y | **yes** | one `edges_rev` probe on `target_resource` | none (G5 note: untyped backlink ignores `Query.model`) |
| C3 | `queries/C3.json` | y (selection only) | no | IR: 2-deep nested semijoin over `All([])` selecting the organisations; paired counting SQL (`pair_sql`) does the per-organisation count | G3 (no group-by / per-group count). Result row `C3` = hand SQL wrapping the IR (labelled so); `C3-ir` = the IR alone, which is the RM measurement |

Every IR file compiles. Only Q7, C1 and C2 are expressible end to end; for those the harness
also runs them through `DuckReader::open_layers(...).resolve_ids_linked(...)` and asserts identical
ids (it does, at 20k and 1M).

## Gaps (exactly what is missing)

### G1 — no resource-identity leaf
The IR has no leaf that selects a given resource by id. The only leaves that name a resource id
are `HasLink { target }` ("resources whose `path` links **to** X") and `Backlink { target }`
("resources linking **to** X, any predicate"). Both select the *referrers* of X, never X itself.
So a walk *forward* from a bound seed — "the resources the seed links to via `p`" =
`OnBacklink { path: p, model: SeedModel, where: <the seed> }` — has nothing to put in `where`.
Affects Q1–Q6 (every forward-from-seed query), and Q4's "other buildings" (`Not(<the seed>)`).
Q7 escapes only because its first hop is reverse (`HasLink(lives_at, target = seed)`).
What would close it: an `Expr::Resource { ids: [..] }` (or `Id`) leaf lowering to
`SELECT unnest([...]) AS resource_id` (or a `resources` entry-table probe). Not implemented here.

### G2 — no variable-length / transitive path
`OnLink`/`OnBacklink` are single fixed hops; there is no repetition (`p*`, `p{1,4}`), no
closure, no "to the root". Q1/Q2/Q5 are unrolled to their SPEC maximum depth as
`Any(chain_1, …, chain_d)`. Two costs follow, both visible in the lowered SQL:
1. **No shared sub-plan.** `chain_k` is compiled independently of `chain_{k-1}`, so the union
   spells out 1 + 2 + … + d edge semijoins (Q1: 10, Q5: 36, Q2: 55) instead of d. Whether
   DuckDB shares any of these repeated nested `IN` subqueries was not measured; the timings
   (Q2 ~190 ms, Q5 ~170 ms at 1M vs ~20 ms for the fixed 4-hop Q3) are consistent with it not.
2. **No visited set / early stop.** Each depth re-expands from the seed; cycles (Q1's
   `see_also`) are walked to full depth; a chain that ends at depth 2 still pays for depths 3–10.
"Root of the chain" (Q2, Q5) needs `Not(HasLink(p))`, which lowers to
`SELECT DISTINCT resource_id FROM tiles EXCEPT (...)` — see G4.

### G3 — no aggregation per group
`Measure` is `CountRecords | SelectIds`, over the whole matching set of one model. C3 ("count
of distinct keyholders per Organisation") needs a group key from the far side of a hop and a
count-distinct per group. Not expressible. The IR proxy (`C3.json`) selects the Organisations
that have ≥ 1 keyholder member (same 2 dense hops, no counts); the harness additionally times
the real aggregate by pairing the compiled IR with counting SQL over the same `edges` view
(result row `C3`; the IR selection alone is row `C3-ir`):
`SELECT m.target_resource, count(DISTINCT k.target_resource) FROM edges k JOIN edges m ON
m.src_resource = k.target_resource WHERE k.src_node = <keyholder> AND m.src_node = <member_of>
AND m.target_resource IN (<compiled C3 IR>) GROUP BY 1`. The counts are checked against the CSV
export per organisation.

### G4 — `compile_query` never scopes by `Query.model` (affects cost and semantics)
`Query.model` selects which graph's aliases the paths resolve against, but no lowering ever
filters the *result* to that model. `tiles` (and `edges`, `edges_rev`) are composed views over
**every** model in the head and carry no `graph_id` column, so:
- `where: None` (`ros-madair-compile/src/lib.rs:91`) → `SELECT DISTINCT resource_id FROM tiles`
  — every resource of every model;
- `All([])` (lib.rs:162-164) → the same;
- `Not(x)` (lib.rs:240-242) → `SELECT DISTINCT resource_id FROM tiles EXCEPT (x)` — the
  complement over all models;
- `Backlink` (lib.rs:431) → no model filter (G5 is this same defect).

**Repro (independent reviewer, `rm-bench-data/review-wp01.md` §5):** on the 1M head, model
`Building`, `Not(HasLink(keyholder))` returns 19,234 Buildings **plus 328,149 ids of the other
six models**. That is a semantic bug in the lowering, independent of this benchmark.

In Q1/Q2/Q4/Q5 the `Not` is intersected with a typed hop, so the answers are right (CSV-checked),
but each pays a scan of every tile of every model (~405k tiles at 1M). The reviewer measured
this as the larger part of the compiled-vs-hand-SQL gap (table below). Not changed here.

### G5 — untyped `Backlink` ignores `Query.model` (same root cause as G4)
`Backlink` reads `edges_rev` across all models; `Query.model` plays no part. Correct for C2
("every resource linking to the seed, any predicate"), but there is no way to say "only
Persons that link to X by any predicate" short of an `Any` of typed `HasLink`s.

### Lowering vs storage — where the time goes (independent reviewer's measurement)
Reproduced from `rm-bench-data/review-wp01.md` §4 (reviewer's scripts:
`rm-bench-data/scratch-review01/item4.py`, `item4b.py`, results `item4.json`). DuckDB 1.5.6
(Python), threads=20, baseline protocol (global warm-up; per seed 1 warm-up + 5 runs, median;
p50 over 20 seeds), 1M corpus. Every variant agrees on all 20 seeds. Not re-measured by WP0.1.

| ms p50 | Q1 | Q2 | Q4 | Q5 |
|---|---|---|---|---|
| RM harness (Rust, duckdb 1.5.5), file / reviewer rerun | 67 / 69 | 188 / 197 | 52 / 57 | 167 / 176 |
| RM compiled IR over RM Parquet (py) | 87 | 132 (harness-protocol 120) | 74 | 114 |
| same, only `INTERSECT (tiles EXCEPT ..)` replaced by a model-scoped EXCEPT | 24 | 73 | 10.7 | 55 |
| **hand SQL over RM Parquet** (same views) | **12.1** (rec CTE) / 16.3 (BFS visited-set) | **7.7** | **8.0** | **10.4** |
| hand SQL, RM edges in a native table, no index | 8.1 | 4.7 | 6.7 | 5.9 |
| hand SQL, native table + ART(src_resource, target_resource) | 10.2 | 5.3 | 6.3 | 5.5 |
| baseline SQL, per-predicate native tables, no ART | 5.3 | 2.9 | 3.4 | 2.7 |
| baseline SQL, per-predicate native + ART (src,tgt) — reviewer rerun | 2.3 | 2.8 | 1.9 | 3.0 |
| baseline figure given (earlier corpus) | 2.4 | 4.0 | 2.6 | 3.0 |

Reviewer's reading: most of the gap is the **lowering** (compiled 74–132 ms vs hand SQL over the
same Parquet 8–12 ms, 7–17×): (a) the all-model `tiles` scan behind `Not` (G4), about 64 ms of
Q4's 74 and about 60 ms of Q1/Q2/Q5; (b) the unrolled, unshared union (G2) — Q2 is still 73 ms
and Q5 55 ms after fixing (a). The remaining ~3–4× (hand Parquet vs baseline) is storage/layout:
Parquet vs native table ~1.3–2×, one unified edges table vs per-predicate tables ~1.5–2×; ART
helps only the seed lookup on per-predicate tables; forward hops cannot prune below the
predicate band (no src-sorted copy of the edges). Compiled Q4 on native+ART regressed to 264 ms
(a planner regression with the index present).

### Observations on the lowering (no gap, but relevant to Phase 1)
- Every forward hop (`OnBacklink`) lowers to
  `SELECT DISTINCT target_resource FROM edges WHERE src_node = … AND src_nodegroup = … AND src_resource IN (…)`.
  `edges` is sorted `(src_node, target_resource)`, so the zone-map prunes to the predicate band
  only; within the band `src_resource IN` cannot prune. `edges_rev` is used only by untyped
  `Backlink`. This is WP1.2's subject (direction choice); recorded, not changed.
- The one target-bound hop (Q6 hop 3, `OnLink(insurer, …)`) lowers to
  `… WHERE src_node = … AND target_resource IN (…)`, which does use the sort order.
- Hops nest as `IN (subquery)` semijoins (leaf first), consistent with the §9 finding that
  semijoins, not inlined `IN` lists, are the right lowering.

## Frontier-size queries F1 / F2 (SPEC "Frontier-size dimension")

| Query | IR file | Compiles | Expressible in IR alone | Lowered shape | Gap |
|---|---|---|---|---|---|
| F1 | `queries/F1.json` | y | **yes** | 3-deep nested `edges` semijoin; leaf is `HasLink(member_of, target = seed)` | none |
| F2 | `queries/F2.json` | y | **yes** | 2-deep nested `edges` semijoin over a `tiles` geo-overlap leaf (`Bbox`) | none |

Both are IR-native (no `$SELF` splice, no hand SQL): F1's first hop is a reverse hop, like Q7,
and F2 starts from a filter. The harness also runs both through
`DuckReader::open_layers(..).resolve_ids_linked(..)` and asserts identical ids. Lowered SQL:
`queries/lowered/F1.sql`, `F2.sql`. Placeholders: `"$SEED"` (F1), `"$BBOX.min_lng"` etc. (F2),
filled per bucket from `<corpus>/frontier.json`.

`hop_frontier_p50` for F1/F2 is the **plain distinct set size at each hop** (F1 `[members,
buildings, keyholders]`, F2 `[buildings, keyholders, organisations]`), not the first-reached
(BFS-deduplicated) count used for Q1–Q7: the point of F1/F2 is the number of nodes expanded,
and F1's members and keyholders are both Persons. The harness aborts if the hop-1 size differs
from `frontier.json` (`first_hop` / `buildings`). The baselines report the same values
(confirmed by the lead), so the frontier columns are directly comparable across systems.

What in the compiled SQL scales with the frontier (read off the SQL; not profiled):
- **F1 leaf** `edges WHERE src_node = <member_of> AND target_resource = '<seed>'` — the one hop
  that uses the `(src_node, target_resource)` sort, so it is a pruned point read at any size.
- **Every forward hop** (`… AND src_resource IN (<frontier>)`) scans the whole predicate band
  (`lives_at` 74k, `keyholder` 117k, `member_of` 78k rows at 1M) and hash-probes the frontier;
  the band is not sorted by `src_resource`, so nothing below the band prunes. Cost is therefore
  ~flat in the frontier and linear in the band: at 1M, F1 goes 12 → 18 ms and F2 19 → 24 ms
  while the frontier grows 1 → ~400 and 10 → 10,000. The frontier-dependent part will only
  show once the band is large (10M/100M) or the reads are remote (bytes, WP0.3).
- **F2 leaf** `SELECT DISTINCT resource_id FROM tiles WHERE nodegroup_id = … AND NOT (geo_* …)`
  reads the `tiles` view over every model's file; only Building tiles carry `geo_*`, and
  pruning depends on the tiles' cluster-key order giving tight row-group geo min/max.
- Each hop is `SELECT DISTINCT … IN (SELECT DISTINCT …)`: a hash aggregate per level, which
  grows with the frontier but is small next to the band scan at these sizes.
- Neither query hits G4 (no `Not`, no `All([])`), so there is no all-model `tiles EXCEPT` scan.

## Corpus properties that shape the numbers (documented, generator unchanged)
- **Resource #0 of every model is a hub on every incoming predicate at once.** `pick()` draws
  25% of targets from `n · u⁴`, which concentrates on the lowest indices, and every predicate
  uses the same rule, so the same low-index resources are the hubs for every predicate into
  that model. Building 0 has 1,114 residents (`lives_at`), 721 covering policies and 469
  key-holding organisations (reviewer, 1M). A seed path that reaches resource #0 of any model
  therefore fans out much more than the median, which can drive the p95 tails (not separately measured).
- **Q2's median `derived_from` depth is 1.** Chains are up to 10 hops (`level = i % 11`, parent
  with p = 0.6), but at 1M the hop_frontier p50 is `[1,0,0,0,0,0,0,0,0,0]`: the median seed's
  root is its direct parent. Q2's cost (~190 ms) is therefore almost entirely the unrolled
  depth-10 union (G2) plus the all-model `Not` scan (G4), not walking a long chain. Q5 is
  similar (median depth 3).

## Schema / SPEC deviations
- One nodegroup per model (cardinality 1) holding every node; SPEC does not fix nodegroups.
  Links are `resource-instance-list` as specified.
- `role` is a `concept` node whose tile value is the bare label (`"Shelter"`), with no SKOS
  collection — the same convention the Aonach data uses (the melted `concepts_*` store keys on
  the label; `Concept { op: is, value: "Shelter" }` matches it). No `concept_catalog.parquet`
  is emitted, so `descendant_or_self_of` is unavailable (not needed by any SPEC query).
- Seeds for the seedless C1/C3 are `[]` in `seeds.json`; the harness repeats them 20 times. C1's
  bbox is in `params.json` (`C1.bbox`), not `seeds.json`, to keep `seeds.json` as SPEC'd.
- Q7's "first hop" eligibility is "≥ 1 Person has `lives_at` = the seed" (its first hop is a
  reverse hop); C2's is "≥ 1 incoming edge of any predicate".
