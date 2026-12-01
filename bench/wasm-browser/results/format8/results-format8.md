# Browser harness results: format8

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.33.1-dev57.0 = DuckDB v1.5.4; `duckdb-eh.wasm` 35072 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1918 KiB; tokeniser `rm-fold-1`
- unfiltered facets take their base set from `tiles`
- HTTP: `forceFullHTTPReads: false` (range reads); files named to DuckDB by registered name (`registerFileURL`, HTTP); Parquet metadata cache: on; extensions fetched this run: none
- 78 of 78 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/text-stats | pass: index true; docs 250000; 3 fields; gaps [] | 144564 | 1615 | 34 / 547 | 0.6 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| zipf/search rare (1 term) | pass: 3 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000008be0 @ 8.667354 | 144564 | 1595 | 34 / 547 | 106 | 3 / 336 | 19 | 0 / 0.0 |  |
| zipf/search medium (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002abc3 @ 13.224066 | 144564 | 1548 | 34 / 547 | 326 | 8 / 416 | 21 | 0 / 0.0 |  |
| zipf/search common (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000383a5 @ 5.802403 | 144564 | 1541 | 34 / 547 | 172 | 4 / 1360 | 48 | 0 / 0.0 |  |
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144564 | 1536 | 34 / 547 | 420 | 12 / 1776 | 45 | 0 / 0.0 |  |
| zipf/search 3 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.616484 | 144564 | 1539 | 34 / 547 | 607 | 17 / 7232 | 150 | 0 / 0.0 |  |
| zipf/search prefix (as-you-type) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000039494 @ 14.69074 | 144564 | 1564 | 34 / 547 | 430 | 12 / 1776 | 50 | 0 / 0.0 |  |
| zipf/search field=title | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000032fc5 @ 5.731984 | 144564 | 1557 | 34 / 547 | 215 | 8 / 1520 | 25 | 0 / 0.0 |  |
| zipf/search field=descriptor name | pass: 8 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000310b9 @ 10.475329 | 144564 | 1540 | 34 / 547 | 525 | 18 / 2016 | 34 | 0 / 0.0 |  |
| zipf/search with concept filter | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000075b7 @ 11.576397 | 144564 | 1585 | 34 / 547 | 650 | 23 / 992 | 32 | 0 / 0.0 |  |
| zipf/ids text filter | pass: 2501 ids | 144564 | 1559 | 34 / 547 | 337 | 9 / 432 | 16 | 0 / 0.0 |  |
| zipf/ids text AND concept | pass: 509 ids | 144564 | 1587 | 34 / 547 | 706 | 24 / 1008 | 23 | 0 / 0.0 |  |
| zipf/facet concept own-values, all docs | pass: total 250000; 5 of 5 buckets (top 50000, missing 0) | 144564 | 1589 | 34 / 547 | 9587 | 339 / 11376 | 141 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 339 requests |
| zipf/facet concept + text filter | pass: total 2501; 5 of 5 buckets (top 514, missing 0) | 144564 | 1576 | 34 / 547 | 1784 | 71 / 2912 | 44 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 71 requests |
| zipf/facet model + text filter | pass: total 62645; 1 of 1 buckets (top 62645, missing 0) | 144564 | 1545 | 34 / 547 | 1636 | 68 / 3872 | 61 | 0 / 0.0 | 68 requests |
| aat/facet concept roll-up (material) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1545 | 1354 | 27 / 39 | 505 | 9 / 478 | 144 | 0 / 0.0 |  |
| aat/facet concept own-values (material) | pass: total 2000; 20 of 3540 buckets (top 2, missing 0) | 1545 | 1389 | 27 / 39 | 400 | 11 / 558 | 11 | 0 / 0.0 |  |
| aat/facet concept roll-up (colour) | pass: total 2000; 594 of 594 buckets (top 1333, missing 667) | 1545 | 1348 | 27 / 39 | 376 | 9 / 478 | 21 | 0 / 0.0 |  |
| aat/labels of one concept | pass: 6 rows; languages en; kinds alt, note, pref | 1545 | 1338 | 27 / 39 | 72 | 3 / 336 | 3.2 | 0 / 0.0 |  |
| aat/search refused (no text index) | pass: refused by both | 1545 | 1347 | 27 / 39 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat/text-stats (no index) | pass: index false; docs 0; 0 fields; gaps [{"layer":0,"store":"aa700000-0000-4000-8000-000000000001"}] | 1545 | 1386 | 27 / 39 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat+synonyms/labels, preferred label replaced by the overlay | pass: 6 rows; languages en; kinds alt, note, pref | 1556 | 1480 | 30 / 50 | 89 | 3 / 336 | 8.7 | 0 / 0.0 |  |
| aat+synonyms/labels, hidden label added by the overlay | pass: 12 rows; languages en; kinds alt, hidden, note, pref | 1556 | 1472 | 30 / 50 | 87 | 3 / 336 | 9.2 | 0 / 0.0 |  |
| aat+synonyms/facet concept roll-up (2 layers) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1556 | 1470 | 30 / 50 | 506 | 9 / 478 | 146 | 0 / 0.0 |  |
| mixed/text-stats | pass: index true; docs 20040; 2 fields; gaps [] | 8580 | 2383 | 59 / 155 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 10.007579 | 8580 | 2345 | 59 / 155 | 99 | 4 / 434 | 11 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.50291 | 8580 | 2335 | 59 / 155 | 136 | 4 / 226 | 9.2 | 0 / 0.0 |  |
| mixed/search overlay-only term | pass: 0 hits, same order, max score difference 0 | 8580 | 2334 | 59 / 155 | 75 | 1 / 16 | 4.5 | 0 / 0.0 |  |
| mixed/facet concept roll-up | pass: total 20000; 8 of 8 buckets (top 6818, missing 1819) | 8580 | 2393 | 59 / 155 | 1401 | 34 / 688 | 24 | 0 / 0.0 |  |
| mixed/facet concept own-values | pass: total 20000; 8 of 8 buckets (top 2273, missing 1819) | 8580 | 2396 | 59 / 155 | 1394 | 34 / 688 | 16 | 0 / 0.0 |  |
| mixed/facet concept roll-up under Medieval | pass: total 20000; 3 of 3 buckets (top 6817, missing 1819) | 8580 | 2392 | 59 / 155 | 1411 | 34 / 688 | 24 | 0 / 0.0 |  |
| mixed/facet ordered (date boundaries) | pass: total 20000; 5 of 5 buckets (top 3685, missing 2858); keys -390809,-281237,-171664,-62091 | 8580 | 2333 | 59 / 155 | 1437 | 36 / 768 | 17 | 0 / 0.0 |  |
| mixed/facet link (parish, top 10) | pass: total 20000; 10 of 32 buckets (top 4038, missing 4000) | 8580 | 2359 | 59 / 155 | 1469 | 36 / 720 | 15 | 0 / 0.0 |  |
| mixed/facet model | pass: total 20000; 1 of 1 buckets (top 20000, missing 0) | 8580 | 2373 | 59 / 155 | 1339 | 32 / 628 | 22 | 0 / 0.0 |  |
| mixed/facet concept roll-up + text filter | pass: total 2309; 8 of 8 buckets (top 788, missing 209) | 8580 | 2378 | 59 / 155 | 279 | 9 / 528 | 16 | 0 / 0.0 |  |
| mixed/4 facets + text AND concept filter, one request | pass: total 786; 5 of 5 buckets (top 124, missing 115); 3 of 3 buckets (top 786, missing 0); 5 of 6 buckets (top 144, missing 155); 1 of 1 buckets (top 786, missing 0); keys -390809,-281237,-171664,-62091 | 8580 | 2339 | 59 / 155 | 647 | 22 / 804 | 31 | 0 / 0.0 |  |
| mixed/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8580 | 2339 | 59 / 155 | 21 | 0 / 0.0 | 1.7 | 0 / 0.0 |  |
| mixed+overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 8701 | 3177 | 86 / 207 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 8701 | 3149 | 86 / 207 | 159 | 5 / 450 | 17 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 8701 | 3171 | 86 / 207 | 192 | 5 / 242 | 14 | 0 / 0.0 |  |
| mixed+overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 8701 | 3156 | 86 / 207 | 127 | 2 / 32 | 8.7 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 8701 | 3104 | 86 / 207 | 1481 | 35 / 704 | 40 | 0 / 0.0 |  |
| mixed+overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 8701 | 3174 | 86 / 207 | 1468 | 35 / 704 | 33 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 8701 | 3175 | 86 / 207 | 1488 | 35 / 704 | 40 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 8701 | 3186 | 86 / 207 | 1561 | 38 / 800 | 36 | 0 / 0.0 |  |
| mixed+overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 8701 | 3149 | 86 / 207 | 1556 | 37 / 736 | 34 | 0 / 0.0 |  |
| mixed+overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 8701 | 3139 | 86 / 207 | 1433 | 33 / 644 | 36 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 8701 | 3131 | 86 / 207 | 350 | 10 / 544 | 22 | 0 / 0.0 |  |
| mixed+overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 8701 | 3125 | 86 / 207 | 732 | 24 / 836 | 44 | 0 / 0.0 |  |
| mixed+overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8701 | 3191 | 86 / 207 | 33 | 0 / 0.0 | 6.1 | 0 / 0.0 |  |
| mixed/search field=notes (not indexed): refused | pass: refused by both | 8580 | 2349 | 59 / 155 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search fields=title+notes (notes not indexed): answered, gap reported | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 2.501907; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8580 | 2349 | 59 / 155 | 141 | 4 / 352 | 10 | 0 / 0.0 |  |
| mixed/ids text filter on notes (not indexed): refused | pass: refused by both | 8580 | 2342 | 59 / 155 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/facet + NOT text filter on notes (not indexed): refused | pass: refused by both | 8580 | 2320 | 59 / 155 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search field=nonesuch (no such field): its own error | pass: refused by both | 8580 | 2337 | 59 / 155 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+notes overlay/search field=notes: overlay answers, base is a gap | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000001518 @ 6.427278; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8707 | 3131 | 86 / 212 | 83 | 1 / 16 | 7.3 | 0 / 0.0 |  |
| zipf/search field=body (store written before rm.text.fields) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002f48f @ 7.906268 | 144564 | 1525 | 34 / 547 | 365 | 10 / 496 | 22 | 0 / 0.0 |  |
| zipf/search field=descriptor description (no value anywhere; old store): no hits, not refused | pass: 0 hits, same order, max score difference 0 | 144564 | 1587 | 34 / 547 | 350 | 8 / 176 | 16 | 0 / 0.0 |  |
| mixed+unindexed overlay/text-stats (gaps) | pass: index true; docs 20040; 2 fields; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3094 | 83 / 201 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+unindexed overlay/search 2 terms (gaps) | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.054975; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3045 | 83 / 201 | 145 | 5 / 450 | 13 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 443 ids | 8580 | 2355 | 59 / 155 | 158 | 4 / 112 | 5.1 | 0 / 0.0 |  |
| mixed/date in one year (1450) | pass: 310 ids | 8580 | 2378 | 59 / 155 | 111 | 3 / 96 | 5.3 | 0 / 0.0 |  |
| mixed/date range before every closed value (0300 to 0400: only open starts match) | pass: 444 ids | 8580 | 2396 | 59 / 155 | 65 | 1 / 16 | 4.6 | 0 / 0.0 |  |
| mixed/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8580 | 2372 | 59 / 155 | 63 | 1 / 16 | 4.4 | 0 / 0.0 |  |
| mixed/date range, an interval as the endpoint (1000/1100) | pass: 1598 ids | 8580 | 2388 | 59 / 155 | 155 | 4 / 112 | 6.8 | 0 / 0.0 |  |
| mixed/date before 0700 (wholly before; no open end) | pass: 1200 ids | 8580 | 2330 | 59 / 155 | 110 | 3 / 96 | 3.9 | 0 / 0.0 |  |
| mixed/date after 1900 (wholly after; no open start) | pass: 1156 ids | 8580 | 2389 | 59 / 155 | 105 | 2 / 32 | 3.5 | 0 / 0.0 |  |
| mixed/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20000; 14 of 14 buckets (top 1777, missing 2312); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8580 | 2356 | 59 / 155 | 1407 | 35 / 752 | 22 | 0 / 0.0 |  |
| mixed/facet ordered (dated, quarter centuries) + date filter | pass: total 6818; 6 of 6 buckets (top 1939, missing 800); keys -354285,-345154,-336023,-326892,-317761 | 8580 | 2343 | 59 / 155 | 326 | 11 / 416 | 13 | 0 / 0.0 |  |
| mixed+overlay/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 445 ids | 8701 | 3144 | 86 / 207 | 250 | 6 / 144 | 10 | 0 / 0.0 |  |
| mixed+overlay/date in one year (1450) | pass: 310 ids | 8701 | 3177 | 86 / 207 | 205 | 5 / 128 | 10 | 0 / 0.0 |  |
| mixed+overlay/date range before every closed value (0300 to 0400: only open starts match) | pass: 446 ids | 8701 | 3171 | 86 / 207 | 163 | 3 / 48 | 8.5 | 0 / 0.0 |  |
| mixed+overlay/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8701 | 3123 | 86 / 207 | 159 | 3 / 48 | 7.9 | 0 / 0.0 |  |
| mixed+overlay/date range, an interval as the endpoint (1000/1100) | pass: 1602 ids | 8701 | 3126 | 86 / 207 | 252 | 6 / 144 | 12 | 0 / 0.0 |  |
| mixed+overlay/date before 0700 (wholly before; no open end) | pass: 1116 ids | 8701 | 3170 | 86 / 207 | 198 | 5 / 128 | 5.7 | 0 / 0.0 |  |
| mixed+overlay/date after 1900 (wholly after; no open start) | pass: 1158 ids | 8701 | 3168 | 86 / 207 | 197 | 4 / 64 | 6.0 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20050; 14 of 14 buckets (top 1694, missing 2318); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8701 | 3131 | 86 / 207 | 1529 | 37 / 784 | 35 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated, quarter centuries) + date filter | pass: total 6881; 6 of 6 buckets (top 1944, missing 804); keys -354285,-345154,-336023,-326892,-317761 | 8701 | 3137 | 86 / 207 | 426 | 13 / 448 | 23 | 0 / 0.0 |  |
