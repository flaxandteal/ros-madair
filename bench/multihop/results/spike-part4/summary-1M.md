
## 1M  (DuckDB 1.5.6, threads=4; medians over seeds; cold = open + first query on a fresh DuckDB instance and an empty proxy cache)
| query | seeds | same | base req | base bytes | col req | col bytes | col bytes x | col req x | rg req | rg bytes | rg bytes x | base cold ms | col cold ms | rg cold ms | col hash ms | rg hash ms | base warm ms | col warm ms | col fresh ms |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Q3 | 5 | True | 212 | 3089637 | 193 | 3056640 | 0.99 | 0.91 | 120 | 6783629 | 2.20 | 126 | 165 | 144 | 9.1 | 8.9 | 25.1 | 28.1 | 106 |
| Q4 | 5 | True | 150 | 1938663 | 131 | 1905683 | 0.98 | 0.87 | 90 | 3976636 | 2.05 | 97 | 125 | 115 | 5.3 | 6.3 | 17.9 | 17.7 | 91 |
| Q7 | 5 | True | 102 | 1369725 | 83 | 1336745 | 0.98 | 0.81 | 57 | 2727975 | 1.99 | 87 | 115 | 102 | 3.8 | 4.0 | 16.0 | 16.0 | 80 |
| F1 | 4 | True | 180 | 2268396 | 162 | 2235416 | 0.99 | 0.89 | 64 | 3682880 | 1.62 | 107 | 149 | 116 | 7.3 | 5.7 | 16.9 | 19.8 | 99 |
| C1 | 1 | True | 88 | 3271342 | 62 | 4247854 | 1.30 | 0.70 | 39 | 9344883 | 2.86 | 85 | 101 | 106 | 8.1 | 8.6 | 15.9 | 13.9 | 76 |
| C2 | 5 | True | 36 | 540250 | 17 | 511390 | 0.95 | 0.47 | 15 | 765700 | 1.42 | 59 | 67 | 69 | 1.6 | 1.2 | 6.6 | 6.9 | 54 |

warm (same connection) origin traffic, median: Q3: base 7rq/0B, col 0rq/0B, rg 0rq/0B; Q4: base 7rq/0B, col 0rq/0B, rg 0rq/0B; Q7: base 7rq/0B, col 0rq/0B, rg 0rq/0B; F1: base 7rq/0B, col 0rq/0B, rg 0rq/0B; C1: base 14rq/0B, col 0rq/0B, rg 0rq/0B; C2: base 7rq/0B, col 0rq/0B, rg 0rq/0B
fresh DuckDB over warm proxy cache, origin requests (median): Q3: col 0, rg 0; Q4: col 0, rg 0; Q7: col 0, rg 0; F1: col 0, rg 0; C1: col 0, rg 0; C2: col 0, rg 0
query-phase only cold ms (base/col/rg): Q3: 80/108/92; Q4: 51/71/62; Q7: 43/54/50; F1: 59/94/69; C1: 37/50/49; C2: 12/14/15
col bytes ratio over all 25 runs: min 0.92 median 0.98 max 1.30
rg bytes ratio over all 25 runs: min 1.27 median 1.99 max 2.86
colt bytes ratio over all 25 runs: min 0.80 median 0.95 max 0.99
open phase alone: base 15rq/167651B 53ms; col 6rq/172082B 56ms; rg 6rq/231652B 53ms
colt (column chunk + cut at size-16384), cold origin traffic: Q3: 193rq/2991333B x0.97; Q4: 131rq/1840359B x0.95; Q7: 83rq/1271421B x0.93; F1: 162rq/2170092B x0.96; C1: 62rq/3173038B x0.97; C2: 17rq/441946B x0.82
all answers identical: True runs: 100
