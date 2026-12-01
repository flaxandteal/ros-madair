# Browser harness results: after-tiles

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.33.1-dev57.0 = DuckDB v1.5.4; `duckdb-eh.wasm` 35072 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1898 KiB; tokeniser `rm-fold-1`
- unfiltered facets take their base set from `tiles`
- HTTP: `forceFullHTTPReads: false` (range reads); files named to DuckDB by registered name (`registerFileURL`, HTTP); Parquet metadata cache: on; extensions fetched this run: none
- 60 of 60 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/text-stats | pass: index true; docs 250000; 3 fields; gaps [] | 144564 | 1842 | 34 / 547 | 0.7 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| zipf/search rare (1 term) | pass: 3 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000008be0 @ 8.667354 | 144564 | 1826 | 34 / 547 | 98 | 3 / 336 | 24 | 0 / 0.0 |  |
| zipf/search medium (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002abc3 @ 13.224066 | 144564 | 1786 | 34 / 547 | 317 | 8 / 416 | 28 | 0 / 0.0 |  |
| zipf/search common (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000383a5 @ 5.802403 | 144564 | 1837 | 34 / 547 | 181 | 4 / 1360 | 71 | 0 / 0.0 |  |
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144564 | 1847 | 34 / 547 | 450 | 12 / 1776 | 64 | 0 / 0.0 |  |
| zipf/search 3 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.616484 | 144564 | 2055 | 34 / 547 | 632 | 17 / 7232 | 184 | 0 / 0.0 |  |
| zipf/search prefix (as-you-type) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000039494 @ 14.69074 | 144564 | 1776 | 34 / 547 | 401 | 12 / 1776 | 64 | 0 / 0.0 |  |
| zipf/search field=title | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000032fc5 @ 5.731984 | 144564 | 1730 | 34 / 547 | 234 | 8 / 1520 | 28 | 0 / 0.0 |  |
| zipf/search field=descriptor name | pass: 8 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000310b9 @ 10.475329 | 144564 | 1719 | 34 / 547 | 532 | 18 / 2016 | 43 | 0 / 0.0 |  |
| zipf/search with concept filter | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000075b7 @ 11.576397 | 144564 | 1819 | 34 / 547 | 698 | 23 / 992 | 37 | 0 / 0.0 |  |
| zipf/ids text filter | pass: 2501 ids | 144564 | 1813 | 34 / 547 | 363 | 9 / 432 | 20 | 0 / 0.0 |  |
| zipf/ids text AND concept | pass: 509 ids | 144564 | 1964 | 34 / 547 | 741 | 24 / 1008 | 34 | 0 / 0.0 |  |
| zipf/facet concept own-values, all docs | pass: total 250000; 5 of 5 buckets (top 50000, missing 0) | 144564 | 1827 | 34 / 547 | 9985 | 339 / 11376 | 197 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 339 requests |
| zipf/facet concept + text filter | pass: total 2501; 5 of 5 buckets (top 514, missing 0) | 144564 | 1860 | 34 / 547 | 1792 | 71 / 2912 | 52 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 71 requests |
| zipf/facet model + text filter | pass: total 62645; 1 of 1 buckets (top 62645, missing 0) | 144564 | 1638 | 34 / 547 | 1653 | 68 / 3872 | 69 | 0 / 0.0 | 68 requests |
| aat/facet concept roll-up (material) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1545 | 1472 | 27 / 39 | 541 | 9 / 478 | 171 | 0 / 0.0 |  |
| aat/facet concept own-values (material) | pass: total 2000; 20 of 3540 buckets (top 2, missing 0) | 1545 | 1411 | 27 / 39 | 409 | 11 / 558 | 12 | 0 / 0.0 |  |
| aat/facet concept roll-up (colour) | pass: total 2000; 594 of 594 buckets (top 1333, missing 667) | 1545 | 1405 | 27 / 39 | 383 | 9 / 478 | 20 | 0 / 0.0 |  |
| aat/labels of one concept | pass: 6 rows; languages en; kinds alt, note, pref | 1545 | 1404 | 27 / 39 | 71 | 3 / 336 | 3.3 | 0 / 0.0 |  |
| aat/search refused (no text index) | pass: refused by both | 1545 | 1432 | 27 / 39 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat/text-stats (no index) | pass: index false; docs 0; 0 fields; gaps [{"layer":0,"store":"aa700000-0000-4000-8000-000000000001"}] | 1545 | 1397 | 27 / 39 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat+synonyms/labels, preferred label replaced by the overlay | pass: 6 rows; languages en; kinds alt, note, pref | 1556 | 1493 | 30 / 50 | 89 | 3 / 336 | 13 | 0 / 0.0 |  |
| aat+synonyms/labels, hidden label added by the overlay | pass: 12 rows; languages en; kinds alt, hidden, note, pref | 1556 | 1515 | 30 / 50 | 93 | 3 / 336 | 9.0 | 0 / 0.0 |  |
| aat+synonyms/facet concept roll-up (2 layers) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1556 | 1521 | 30 / 50 | 555 | 9 / 478 | 170 | 0 / 0.0 |  |
| mixed/text-stats | pass: index true; docs 20040; 2 fields; gaps [] | 7150 | 2415 | 57 / 123 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 10.007579 | 7150 | 2472 | 57 / 123 | 110 | 4 / 434 | 16 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.50291 | 7150 | 2387 | 57 / 123 | 139 | 4 / 226 | 9.6 | 0 / 0.0 |  |
| mixed/search overlay-only term | pass: 0 hits, same order, max score difference 0 | 7150 | 2357 | 57 / 123 | 75 | 1 / 16 | 4.6 | 0 / 0.0 |  |
| mixed/facet concept roll-up | pass: total 20000; 8 of 8 buckets (top 6818, missing 1819) | 7150 | 2368 | 57 / 123 | 1221 | 35 / 992 | 32 | 0 / 0.0 |  |
| mixed/facet concept own-values | pass: total 20000; 8 of 8 buckets (top 2273, missing 1819) | 7150 | 2364 | 57 / 123 | 1208 | 35 / 992 | 23 | 0 / 0.0 |  |
| mixed/facet concept roll-up under Medieval | pass: total 20000; 3 of 3 buckets (top 6817, missing 1819) | 7150 | 2349 | 57 / 123 | 1233 | 35 / 992 | 32 | 0 / 0.0 |  |
| mixed/facet ordered (date boundaries) | pass: total 20000; 5 of 5 buckets (top 3685, missing 2858); keys -390809,-281237,-171664,-62091 | 7150 | 2359 | 57 / 123 | 1217 | 35 / 992 | 23 | 0 / 0.0 |  |
| mixed/facet link (parish, top 10) | pass: total 20000; 10 of 32 buckets (top 4038, missing 4000) | 7150 | 2409 | 57 / 123 | 1297 | 37 / 1024 | 21 | 0 / 0.0 |  |
| mixed/facet model | pass: total 20000; 1 of 1 buckets (top 20000, missing 0) | 7150 | 2424 | 57 / 123 | 1161 | 33 / 932 | 29 | 0 / 0.0 |  |
| mixed/facet concept roll-up + text filter | pass: total 2309; 8 of 8 buckets (top 788, missing 209) | 7150 | 2373 | 57 / 123 | 299 | 9 / 528 | 17 | 0 / 0.0 |  |
| mixed/4 facets + text AND concept filter, one request | pass: total 786; 5 of 5 buckets (top 124, missing 115); 3 of 3 buckets (top 786, missing 0); 5 of 6 buckets (top 144, missing 155); 1 of 1 buckets (top 786, missing 0); keys -390809,-281237,-171664,-62091 | 7150 | 2450 | 57 / 123 | 632 | 20 / 724 | 39 | 0 / 0.0 |  |
| mixed/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 7150 | 2647 | 57 / 123 | 28 | 0 / 0.0 | 3.4 | 0 / 0.0 |  |
| mixed+overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 7252 | 3330 | 84 / 171 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 7252 | 3316 | 84 / 171 | 182 | 5 / 450 | 24 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 7252 | 3398 | 84 / 171 | 212 | 5 / 242 | 19 | 0 / 0.0 |  |
| mixed+overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 7252 | 3348 | 84 / 171 | 144 | 2 / 32 | 11 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 7252 | 3311 | 84 / 171 | 1302 | 36 / 1008 | 54 | 0 / 0.0 |  |
| mixed+overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 7252 | 3230 | 84 / 171 | 1263 | 36 / 1008 | 39 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 7252 | 3115 | 84 / 171 | 1292 | 36 / 1008 | 48 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 7252 | 3097 | 84 / 171 | 1264 | 36 / 1008 | 38 | 0 / 0.0 |  |
| mixed+overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 7252 | 3115 | 84 / 171 | 1349 | 38 / 1040 | 35 | 0 / 0.0 |  |
| mixed+overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 7252 | 3101 | 84 / 171 | 1249 | 34 / 948 | 38 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 7252 | 3093 | 84 / 171 | 351 | 10 / 544 | 21 | 0 / 0.0 |  |
| mixed+overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 7252 | 3089 | 84 / 171 | 645 | 21 / 740 | 43 | 0 / 0.0 |  |
| mixed+overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 7252 | 3123 | 84 / 171 | 33 | 0 / 0.0 | 6.3 | 0 / 0.0 |  |
| mixed/search field=notes (not indexed): refused | pass: refused by both | 7150 | 2288 | 57 / 123 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search fields=title+notes (notes not indexed): answered, gap reported | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 2.501907; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 7150 | 2332 | 57 / 123 | 145 | 4 / 352 | 11 | 0 / 0.0 |  |
| mixed/ids text filter on notes (not indexed): refused | pass: refused by both | 7150 | 2287 | 57 / 123 | 0.4 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/facet + NOT text filter on notes (not indexed): refused | pass: refused by both | 7150 | 2303 | 57 / 123 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search field=nonesuch (no such field): its own error | pass: refused by both | 7150 | 2273 | 57 / 123 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+notes overlay/search field=notes: overlay answers, base is a gap | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000001518 @ 6.427278; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 7257 | 3091 | 84 / 177 | 85 | 1 / 16 | 7.3 | 0 / 0.0 |  |
| zipf/search field=body (store written before rm.text.fields) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002f48f @ 7.906268 | 144564 | 1558 | 34 / 547 | 380 | 10 / 496 | 23 | 0 / 0.0 |  |
| zipf/search field=descriptor description (no value anywhere; old store): no hits, not refused | pass: 0 hits, same order, max score difference 0 | 144564 | 1611 | 34 / 547 | 349 | 8 / 176 | 16 | 0 / 0.0 |  |
| mixed+unindexed overlay/text-stats (gaps) | pass: index true; docs 20040; 2 fields; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 7246 | 3036 | 81 / 166 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+unindexed overlay/search 2 terms (gaps) | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.054975; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 7246 | 3035 | 81 / 166 | 153 | 5 / 450 | 14 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
