# Spike results on bundled DuckDB 1.5.6 (after the compiler fixes)

Harness runs, `hop_bench` with spike flags; file name = `<scale>-<variant>-t<threads>.json`.

| Variant | Flags |
|---|---|
| `cache` | `--set parquet_metadata_cache=true` |
| `src-cache` | plus `--src-sorted <corpus>/sedges-8192` (forward hops read a copy of the edge files sorted `(src_node, src_resource, target_resource)`, written by `make_srcsort.py`, outside the head) |
| `native` | `--native edges,perpred,art,tiles` (one indexed in-memory table per relationship; see `../spike-native/README.md`) |
| `native-…-thr1000` | plus `--set dynamic_or_filter_threshold=1000` |

Answers verified against the CSV reference in the passes run with `--verify-csv`
(183 at 1M, 188 at 10M, 0 mismatches).

Findings at 10M (p50 ms; Neo4j in brackets):
- native, best of 1/4 threads: Q1 4.2 (3.0), Q3 3.2 (1.5), Q4 2.8 (1.3), Q7 2.4 (0.8),
  F1@1 2.3 (1.0), F1@10 2.6 (1.4), F1@100 4.0 with thr1000 (3.4), F1@1000 15.6 (16.7), C2 0.4 (0.8).
  Still far: Q2 29 (2.1), Q5 12 (1.1), Q6 12.5 (1.3), F2@10 14 (1.1).
  Load about 19 s, 6.7 GiB in memory.
- Parquet, 20 threads: metadata cache roughly halves most walks (Q4 51 -> 29, Q7 44 -> 23,
  Q5 96 -> 34, C2 10 -> 3.1); the source-sorted file adds up to 2.5x more where each hop
  expands one node (F1@1 24 -> 9.3, Q7 23 -> 12, Q4 29 -> 18) and little otherwise.
- ROW_GROUP_SIZE 2048 for the source-sorted file was slower than 8192.

Caveat on 20-thread passes: this machine is a laptop CPU (i7-1370P, 6 P-cores + 8 E-cores)
with swap full. Passes at 20 threads show intermittent stalls of about 400 ms that last for
a whole bucket of seeds and land on different queries each run (e.g. `10M-cache-t20` F1@100
and F1@1000 at about 300 ms; `10M-src-cache-t20` Q5 at 238 ms; `../rm-10M.json` F1@1000 and
F1@10000 at about 470-535 ms). They do not reproduce on a re-run of the same query and never
appear at 4 threads. Read 4-thread files as the stable reference.

## Final passes (reader defaults: 8 threads, metadata cache on)

`*-final-src-t8.json` and `*-final-native-t4.json` were taken on the final format-7 corpora
with the harness mirroring the reader's open-time defaults. The stalls described above also
occur at 8 threads: in these passes `../rm-10M.json` Q7 first recorded 170 ms (re-run alone
three times: 23-25 ms; the row was replaced and annotated) and `10M-final-src-t8.json`
F2@100000 recorded 793 ms against about 100 ms in every other variant. No stall has been
seen at 4 threads or 1 thread.
