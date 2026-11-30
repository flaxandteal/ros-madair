
## 10M  (DuckDB 1.5.6, threads=4; medians over seeds; cold = open + first query on a fresh DuckDB instance and an empty proxy cache)
| query | seeds | same | base req | base bytes | col req | col bytes | col bytes x | col req x | rg req | rg bytes | rg bytes x | base cold ms | col cold ms | rg cold ms | col hash ms | rg hash ms | base warm ms | col warm ms | col fresh ms |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Q3 | 5 | True | 1680 | 31065246 | 1655 | 30557389 | 0.98 | 0.99 | 1117 | 71694363 | 2.31 | 440 | 749 | 642 | 70.0 | 86.1 | 77.6 | 79.6 | 370 |
| Q4 | 5 | True | 1166 | 18425033 | 1141 | 17917176 | 0.97 | 0.98 | 823 | 39556613 | 2.15 | 329 | 496 | 467 | 38.5 | 48.3 | 55.8 | 55.9 | 263 |
| Q7 | 5 | True | 662 | 12540239 | 637 | 12032382 | 0.96 | 0.96 | 455 | 27073050 | 2.16 | 289 | 463 | 369 | 29.9 | 42.8 | 56.2 | 56.8 | 243 |
| F1 | 5 | True | 1766 | 21885620 | 1741 | 21377716 | 0.98 | 0.99 | 720 | 34717316 | 1.59 | 442 | 684 | 615 | 57.5 | 50.1 | 63.7 | 61.9 | 360 |
| C1 | 1 | True | 559 | 30330357 | 527 | 29789638 | 0.98 | 0.94 | 310 | 78776551 | 2.60 | 202 | 303 | 287 | 50.0 | 63.7 | 49.2 | 48.6 | 169 |
| C2 | 5 | True | 41 | 2666023 | 16 | 2158119 | 0.81 | 0.39 | 15 | 2422319 | 0.91 | 66 | 75 | 73 | 1.7 | 1.9 | 12.4 | 12.3 | 65 |

warm (same connection) origin traffic, median: Q3: base 7rq/0B, col 0rq/0B, rg 0rq/0B; Q4: base 7rq/0B, col 0rq/0B, rg 0rq/0B; Q7: base 7rq/0B, col 0rq/0B, rg 0rq/0B; F1: base 7rq/0B, col 0rq/0B, rg 0rq/0B; C1: base 14rq/0B, col 0rq/0B, rg 0rq/0B; C2: base 7rq/0B, col 0rq/0B, rg 0rq/0B
fresh DuckDB over warm proxy cache, origin requests (median): Q3: col 0, rg 0; Q4: col 0, rg 0; Q7: col 0, rg 0; F1: col 0, rg 0; C1: col 2, rg 0; C2: col 0, rg 0
query-phase only cold ms (base/col/rg): Q3: 394/696/583; Q4: 283/441/411; Q7: 226/378/302; F1: 395/629/543; C1: 153/247/231; C2: 20/21/23
col bytes ratio over all 26 runs: min 0.81 median 0.97 max 0.98
rg bytes ratio over all 26 runs: min 0.89 median 2.13 max 2.60
colt bytes ratio over all 26 runs: min 0.81 median 0.97 max 0.98
open phase alone: base 18rq/1213429B 47ms; col 6rq/934901B 56ms; rg 6rq/934901B 63ms
colt (column chunk + cut at size-16384), cold origin traffic: Q3: 1655rq/30557389B x0.98; Q4: 1141rq/17917082B x0.97; Q7: 637rq/12032382B x0.96; F1: 1741rq/21377716B x0.98; C1: 527rq/29789638B x0.98; C2: 16rq/2158119B x0.81
all answers identical: True runs: 104
