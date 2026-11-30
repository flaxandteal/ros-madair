# Spike: indexed native tables at open (not a product change)

`hop_bench --native edges,perpred,art,tiles --threads N`: on the timed connection only, the
`edges` view is replaced by one in-memory table per (src_node, src_nodegroup), sorted by
`src_resource`, each with ART indexes on `src_resource` and `target_resource`, behind a
`UNION ALL` view that re-adds the two constant columns. `edges_rev` and `tiles` are loaded as
single native tables. The compiled SQL is unchanged; answers are verified against the CSV
reference (183 at 1M, 188 at 10M, 0 mismatches). `rm-<scale>-native-t<threads>.json` are the
harness results on the bundled DuckDB 1.5.5.

Findings:
- One native table for all edges, with or without ART, does not help (1M: 14-60 ms walks).
- Per-relationship indexed tables do: Q3 at 10M 75 ms -> 3.2 ms (Neo4j 1.5 ms).
- Cost at 10M: 17-20 s load, 4.4 GiB (edges only) to 6.7 GiB (with tiles) in memory.
- DuckDB version matters: `diag.py` on 1.5.6 runs compiled F1@1 at 10M in 1.5 ms; 1.5.5 runs
  it in 6 ms (Python) / 12 ms (harness) because the constant-target probe is a sequential scan.
- `dynamic_or_filter_threshold` (default 50) caps the frontier for which hops use the index:
  `diag2.py`, 10M, 1.5.6, 1 thread, F1@100 20 ms -> 2.6 ms and F1@1000 22 -> 9.5 ms when
  raised, but F1@10000 32 -> 67 ms, so it needs a bounded value, not "unlimited".
- Queries with `Not` (Q1, Q2, Q4, Q5) are still dominated by the model-universe scan.

`exp_native.py`, `diag.py`, `diag2.py` are the stand-in scripts (Python DuckDB; argument: corpus dir).
