# Browser harness results: chromium-duckdb-1.4.3

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.32.0 = DuckDB v1.4.3; `duckdb-eh.wasm` 33440 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1862 KiB; tokeniser `rm-fold-1`
- HTTP: `forceFullHTTPReads: false` (range reads); files named to DuckDB by registered name (`registerFileURL`, HTTP); Parquet metadata cache: on; extensions fetched this run: none
- 53 of 53 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/text-stats | pass: index true; docs 250000; 3 fields; gaps [] | 144564 | 1585 | 34 / 547 | 0.9 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| zipf/search rare (1 term) | pass: 3 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000008be0 @ 8.667354 | 144564 | 1555 | 34 / 547 | 102 | 3 / 336 | 18 | 0 / 0.0 |  |
| zipf/search medium (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002abc3 @ 13.224066 | 144564 | 1547 | 34 / 547 | 328 | 8 / 416 | 20 | 0 / 0.0 |  |
| zipf/search common (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000383a5 @ 5.802403 | 144564 | 1543 | 34 / 547 | 170 | 4 / 1360 | 49 | 0 / 0.0 |  |
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144564 | 1562 | 34 / 547 | 409 | 12 / 1776 | 48 | 0 / 0.0 |  |
| zipf/search 3 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.616484 | 144564 | 1575 | 34 / 547 | 618 | 17 / 7232 | 155 | 0 / 0.0 |  |
| zipf/search prefix (as-you-type) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000039494 @ 14.69074 | 144564 | 1640 | 34 / 547 | 430 | 12 / 1776 | 54 | 0 / 0.0 |  |
| zipf/search field=title | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000032fc5 @ 5.731984 | 144564 | 1628 | 34 / 547 | 224 | 8 / 1520 | 28 | 0 / 0.0 |  |
| zipf/search field=descriptor name | pass: 8 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000310b9 @ 10.475329 | 144564 | 1565 | 34 / 547 | 530 | 18 / 2016 | 35 | 0 / 0.0 |  |
| zipf/search with concept filter | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000075b7 @ 11.576397 | 144564 | 1576 | 34 / 547 | 685 | 23 / 992 | 28 | 0 / 0.0 |  |
| zipf/ids text filter | pass: 2501 ids | 144564 | 1552 | 34 / 547 | 332 | 9 / 432 | 14 | 0 / 0.0 |  |
| zipf/ids text AND concept | pass: 509 ids | 144564 | 1586 | 34 / 547 | 695 | 24 / 1008 | 22 | 0 / 0.0 |  |
| zipf/facet concept own-values, all docs | pass: total 250000; 5 of 5 buckets (top 50000, missing 0) | 144564 | 1560 | 34 / 547 | 9592 | 339 / 11376 | 170 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 339 requests |
| zipf/facet concept + text filter | pass: total 2501; 5 of 5 buckets (top 514, missing 0) | 144564 | 1589 | 34 / 547 | 1773 | 71 / 2912 | 46 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 71 requests |
| zipf/facet model + text filter | pass: total 62645; 1 of 1 buckets (top 62645, missing 0) | 144564 | 1521 | 34 / 547 | 1637 | 68 / 3872 | 61 | 0 / 0.0 | 68 requests |
| aat/facet concept roll-up (material) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1545 | 1343 | 27 / 39 | 448 | 9 / 478 | 77 | 0 / 0.0 |  |
| aat/facet concept own-values (material) | pass: total 2000; 20 of 3540 buckets (top 2, missing 0) | 1545 | 1352 | 27 / 39 | 404 | 11 / 558 | 12 | 0 / 0.0 |  |
| aat/facet concept roll-up (colour) | pass: total 2000; 594 of 594 buckets (top 1333, missing 667) | 1545 | 1349 | 27 / 39 | 373 | 9 / 478 | 18 | 0 / 0.0 |  |
| aat/labels of one concept | pass: 6 rows; languages en; kinds alt, note, pref | 1545 | 1393 | 27 / 39 | 72 | 3 / 336 | 3.1 | 0 / 0.0 |  |
| aat/search refused (no text index) | pass: refused by both | 1545 | 1345 | 27 / 39 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat/text-stats (no index) | pass: index false; docs 0; 0 fields; gaps [{"layer":0,"store":"aa700000-0000-4000-8000-000000000001"}] | 1545 | 1390 | 27 / 39 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat+synonyms/labels, preferred label replaced by the overlay | pass: 6 rows; languages en; kinds alt, note, pref | 1556 | 1434 | 30 / 50 | 87 | 3 / 336 | 9.3 | 0 / 0.0 |  |
| aat+synonyms/labels, hidden label added by the overlay | pass: 12 rows; languages en; kinds alt, hidden, note, pref | 1556 | 1436 | 30 / 50 | 85 | 3 / 336 | 9.2 | 0 / 0.0 |  |
| aat+synonyms/facet concept roll-up (2 layers) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1556 | 1476 | 30 / 50 | 443 | 9 / 478 | 78 | 0 / 0.0 |  |
| mixed/text-stats | pass: index true; docs 20040; 2 fields; gaps [] | 7150 | 2271 | 57 / 123 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 10.007579 | 7150 | 2259 | 57 / 123 | 101 | 4 / 433 | 13 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.50291 | 7150 | 2272 | 57 / 123 | 140 | 4 / 225 | 9.4 | 0 / 0.0 |  |
| mixed/search overlay-only term | pass: 0 hits, same order, max score difference 0 | 7150 | 2301 | 57 / 123 | 74 | 1 / 16 | 5.5 | 0 / 0.0 |  |
| mixed/facet concept roll-up | pass: total 20000; 8 of 8 buckets (top 6818, missing 1819) | 7150 | 2277 | 57 / 123 | 1214 | 35 / 992 | 29 | 0 / 0.0 |  |
| mixed/facet concept own-values | pass: total 20000; 8 of 8 buckets (top 2273, missing 1819) | 7150 | 2251 | 57 / 123 | 1189 | 35 / 992 | 25 | 0 / 0.0 |  |
| mixed/facet concept roll-up under Medieval | pass: total 20000; 3 of 3 buckets (top 6817, missing 1819) | 7150 | 2246 | 57 / 123 | 1206 | 35 / 992 | 29 | 0 / 0.0 |  |
| mixed/facet ordered (date boundaries) | pass: total 20000; 5 of 5 buckets (top 3685, missing 2858); keys -390809,-281237,-171664,-62091 | 7150 | 2255 | 57 / 123 | 1190 | 35 / 992 | 25 | 0 / 0.0 |  |
| mixed/facet link (parish, top 10) | pass: total 20000; 10 of 32 buckets (top 4038, missing 4000) | 7150 | 2251 | 57 / 123 | 1263 | 37 / 1024 | 22 | 0 / 0.0 |  |
| mixed/facet model | pass: total 20000; 1 of 1 buckets (top 20000, missing 0) | 7150 | 2246 | 57 / 123 | 1133 | 33 / 932 | 23 | 0 / 0.0 |  |
| mixed/facet concept roll-up + text filter | pass: total 2309; 8 of 8 buckets (top 788, missing 209) | 7150 | 2253 | 57 / 123 | 275 | 9 / 528 | 14 | 0 / 0.0 |  |
| mixed/4 facets + text AND concept filter, one request | pass: total 786; 5 of 5 buckets (top 124, missing 115); 3 of 3 buckets (top 786, missing 0); 5 of 6 buckets (top 144, missing 155); 1 of 1 buckets (top 786, missing 0); keys -390809,-281237,-171664,-62091 | 7150 | 2239 | 57 / 123 | 710 | 22 / 756 | 30 | 0 / 0.0 |  |
| mixed/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 7150 | 2248 | 57 / 123 | 19 | 0 / 0.0 | 1.9 | 0 / 0.0 |  |
| mixed+overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 7252 | 3056 | 84 / 171 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 7252 | 3050 | 84 / 171 | 154 | 5 / 449 | 19 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 7252 | 3061 | 84 / 171 | 184 | 5 / 241 | 13 | 0 / 0.0 |  |
| mixed+overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 7252 | 3079 | 84 / 171 | 128 | 2 / 32 | 11 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 7252 | 3040 | 84 / 171 | 1278 | 36 / 1008 | 40 | 0 / 0.0 |  |
| mixed+overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 7252 | 3094 | 84 / 171 | 1264 | 36 / 1008 | 35 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 7252 | 3106 | 84 / 171 | 1284 | 36 / 1008 | 42 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 7252 | 3083 | 84 / 171 | 1258 | 36 / 1008 | 32 | 0 / 0.0 |  |
| mixed+overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 7252 | 3083 | 84 / 171 | 1356 | 38 / 1040 | 34 | 0 / 0.0 |  |
| mixed+overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 7252 | 3120 | 84 / 171 | 1252 | 34 / 948 | 43 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 7252 | 3190 | 84 / 171 | 354 | 10 / 544 | 23 | 0 / 0.0 |  |
| mixed+overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 7252 | 3180 | 84 / 171 | 764 | 23 / 772 | 62 | 0 / 0.0 |  |
| mixed+overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 7252 | 3355 | 84 / 171 | 37 | 0 / 0.0 | 7.0 | 0 / 0.0 |  |
| mixed/search field=notes (not indexed) | pass: 0 hits, same order, max score difference 0 | 7150 | 2421 | 57 / 123 | 33 | 0 / 0.0 | 6.4 | 0 / 0.0 |  |
| mixed+unindexed overlay/text-stats (gaps) | pass: index true; docs 20040; 2 fields; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 7246 | 3177 | 81 / 165 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+unindexed overlay/search 2 terms (gaps) | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.054975; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 7246 | 3191 | 81 / 165 | 173 | 5 / 449 | 18 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
