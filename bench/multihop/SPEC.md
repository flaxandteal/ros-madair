# Multihop benchmark — Phase 0 spec

Shared contract for the Phase 0 work packages of the multihop action plan
(`/home/philtweir/Cód/Oscailte/RM-ACTION-PLAN.md`; background in
`/home/philtweir/Cód/Oscailte/RM-NEO4J-comp.md`, read §9 first). Change this file only via
the lead.

## Synthetic schema

Seven models, two families. Every link node is `resource-instance-list` (tile value
`[{"resourceId": "<uuid>"}, ...]`, see `crates/ros-madair-duck/tests/backlink.rs`). Ids are
deterministic UUIDs.

| Model | Non-link nodes | Link nodes (→ target model) |
|---|---|---|
| Building | `footprint` geojson point, `role` concept {Shelter, Hospital, School, Depot, Housing} | `keyholder` → Person (0–3), `insured_by` → Policy (0–1) |
| Person | `name` | `member_of` → Organisation (0–2), `carer` → Person (0–1), `lives_at` → Building (0–1) |
| Organisation | `name` | `holds_keys_for` → Building (Zipf, mean ~5), `parent` → Organisation (0–1, forest depth ≤ 8) |
| Policy | `name` | `insurer` → Organisation (1), `covers` → Building (Zipf, mean ~4) |
| Lemma | `headword` | `sense` → Sense (1–4), `see_also` → Lemma (Zipf, mean ~2), `derived_from` → Lemma (0–1, chains ≤ 10) |
| Sense | `gloss_text` | `gloss` → Sense (0–2, cross-lingual), `example` → Example (0–3) |
| Example | `text` | `contributor` → Person (1) |

Degree distributions are skewed (Zipf/power-law, a few hubs); geo is clustered (a handful of
city-like centres), not uniform. Scale is set by total link edges: **1M, 10M, 100M**
(model sizes scale proportionally). Same seed ⇒ byte-identical input.

## Query set

Run each query from **20 seeds**, chosen deterministically (seed RNG 42) among resources that
have at least one outgoing edge on the first hop. Report p50/p95 over seeds.

| Id | Shape | Hops |
|---|---|---|
| Q1 | Lemma seed → `see_also` transitively, depth 1..4, distinct lemmas | 4 |
| Q2 | Lemma seed → `derived_from` chain to its root (≤ 10) | ≤10 |
| Q3 | Lemma seed → `sense` → `gloss` → `example` → `contributor` | 4 |
| Q4 | Building seed → `keyholder` → `member_of` → `holds_keys_for` (other buildings) | 3 |
| Q5 | Organisation seed → `parent` transitively to the root | ≤8 |
| Q6 | Building seed → `insured_by` → `insurer`; then Policies with that insurer → `covers`, filtered to `role = Shelter` | 4 |
| Q7 | Building seed → Persons whose `lives_at` is the seed → `carer` → `lives_at` | 3 |
| C1 | Buildings with `role = Shelter` in a fixed bbox (one centre) | 1 |
| C2 | Every resource linking to the seed Building, any predicate | 1 |
| C3 | Count of distinct keyholders per Organisation across all Buildings (via `member_of`) | 2, dense |

Resolved semantics (lead, after WP0.4): **Q1 excludes the seed.** **Q2 and Q5 return the root
only** (the ancestor with no outgoing link on that predicate), one row. **C3 is the real
aggregate**; an IR that only selects the organisations must be paired with the SQL that
counts. `hop_frontier` counts nodes *first reached* at each depth (BFS, deduplicated against
shallower depths).

Transitive queries (Q1, Q2, Q5) may be unrolled to fixed depth where the IR cannot express
variable length; the audit records that.

## Frontier-size dimension (added after the first G0 review)

Q1–Q7 all start from one seed and keep 1–5 nodes per hop, so they only measure each
system's fixed cost per query. F1 and F2 vary the frontier (nodes expanded per hop).
Parameters come from `<corpus>/frontier.json`, written by `bench/multihop/frontier_seeds.py`
(lead-owned). It is **not** in the corpus fingerprint; it carries `corpus_fingerprint` and a
harness must refuse it if that differs from `READY`.

| Id | Shape | Parameter |
|---|---|---|
| F1 | Organisation seed → Persons whose `member_of` is the seed → `lives_at` → `keyholder`; distinct Persons (the keyholders) | one seed; buckets by the seed's member count ≈ 1, 10, 100, 1000, … (`F1.buckets[].seeds`, ≤ 5 seeds each) |
| F2 | Buildings in a bbox (any role) → `keyholder` → `member_of`; distinct Organisations | no seed; concentric bboxes holding ≈ 10, 100, 1000, 10000, … Buildings (`F2.buckets[].bbox`, inclusive bounds as C1) |

F1 is the "district entity" case: one seed whose first hop fans out. F2 is the "area" case:
a filter result is the frontier. Only buckets present in `frontier.json` are run (a scale
may lack the largest).

Results: one record **per bucket**, `query` = `"F1@<bucket>"` / `"F2@<bucket>"`, same fields
as the other queries, with `hop_frontier_p50` filled (F1: `[members, buildings, keyholders]`;
F2: `[buildings, keyholders, organisations]`). F1 times each seed like Q1–Q7 (p50/p95 over
the bucket's seeds); F2 is seedless like C1 (20 timed runs after warm-up). Answers are
verified against the CSV reference like every other query. Bytes (`hop_bytes`) treat F1 as a
chain and F2 as a full-query wire measurement.

## Files and ownership

Repo: `magic/RosMadair-sandbox-parquet`, branch `feat/multihop`. Agents create only the files
they own; the lead commits after review.

| Owner | Paths |
|---|---|
| WP0.1 (+0.2) | `crates/ros-madair-emit/examples/gen_hop_corpus.rs`, `crates/ros-madair-duck/examples/hop_bench.rs`, `bench/multihop/queries/`, `bench/multihop/AUDIT.md`, `bench/multihop/results/rm-*.json` |
| WP0.3 | `crates/ros-madair-duck/examples/hop_bytes.rs`, `bench/multihop/BYTES.md`, `bench/multihop/results/bytes-*.json` |
| WP0.4 | `bench/multihop/baselines/`, `bench/multihop/results/{neo4j,duckpgq,duckdb-sql}-*.json` |

Corpora go to `/home/philtweir/Cód/Oscailte/magic/rm-bench-data/<scale>/`:
`input/` (emit input: `graphs/` + `resources/`), `head/` (emitted, signed head),
`csv/` (baseline export: `nodes_<Model>.csv` with `id,name[,role,lng,lat]`;
`edges__<SrcModel>__<pred>__<TgtModel>.csv` with `src,tgt`), `seeds.json`
(`{query_id: [uuid, ...]}`), and a `READY` file written last.

## Result formats

Timing (`results/<system>-<scale>.json`): array of
`{system, version, scale_edges, query, seeds, p50_ms, p95_ms, rows_out_p50,
  hop_frontier_p50: [..], warm: true, notes}`.

Bytes (`results/bytes-<scale>.json`): array of
`{query, scale_edges, seed, hops: [{store, bytes, row_groups_read, row_groups_total}],
  total_bytes, fileset_bytes, http_validated: bool}`.

## Rules (from the plan, restated)

- `-j2` always. **Release builds only.** Debug binaries link a 2.4 GB libduckdb each.
- **Always select explicit targets** (`--example X`, `--test Y`, `-p crate`). Never a bare
  `cargo test` or `--all-targets`: another agent's half-written example would break your build.
- Build with `cargo build --release -j2 -p <crate> --example <name>`, then **run the binary
  from `target/release/examples/` directly**, not via `cargo run`, so a long run does not hold
  the cargo build lock.
- Never delete anything under `target/`. Check `df -h /home` before writing a corpus; stop and
  report if free space would fall under 15 GB.
- Do not edit existing source files unless your WP says so. No commits, no pushes, no `sudo`,
  no global installs; user-space tools only.
- Report with the commands you ran and their output.
