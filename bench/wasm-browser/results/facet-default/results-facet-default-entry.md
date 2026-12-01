# Browser harness results: facet-default-entry

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.33.1-dev57.0 = DuckDB v1.5.4; `duckdb-eh.wasm` 35072 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1924 KiB; tokeniser `rm-fold-1`
- unfiltered facets take their base set from the entry table (`entry_universe = true`, the override)
- HTTP: `forceFullHTTPReads: false` (range reads); files named to DuckDB by registered name (`registerFileURL`, HTTP); Parquet metadata cache: on; extensions fetched this run: none
- 78 of 78 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/text-stats | pass: index true; docs 250000; 3 fields; gaps [] | 144564 | 1842 | 34 / 547 | 0.7 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| zipf/search rare (1 term) | pass: 3 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000008be0 @ 8.667354 | 144564 | 1787 | 34 / 547 | 94 | 3 / 336 | 25 | 0 / 0.0 |  |
| zipf/search medium (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002abc3 @ 13.224066 | 144564 | 1790 | 34 / 547 | 315 | 8 / 416 | 30 | 0 / 0.0 |  |
| zipf/search common (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000383a5 @ 5.802403 | 144564 | 1875 | 34 / 547 | 189 | 4 / 1360 | 86 | 0 / 0.0 |  |
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144564 | 2273 | 34 / 547 | 455 | 12 / 1776 | 88 | 0 / 0.0 |  |
| zipf/search 3 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.616484 | 144564 | 2372 | 34 / 547 | 747 | 17 / 7232 | 252 | 0 / 0.0 |  |
| zipf/search prefix (as-you-type) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000039494 @ 14.69074 | 144564 | 2236 | 34 / 547 | 457 | 12 / 1776 | 90 | 0 / 0.0 |  |
| zipf/search field=title | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000032fc5 @ 5.731984 | 144564 | 2094 | 34 / 547 | 249 | 8 / 1520 | 52 | 0 / 0.0 |  |
| zipf/search field=descriptor name | pass: 8 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000310b9 @ 10.475329 | 144564 | 2133 | 34 / 547 | 535 | 18 / 2016 | 43 | 0 / 0.0 |  |
| zipf/search with concept filter | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000075b7 @ 11.576397 | 144564 | 1816 | 34 / 547 | 689 | 23 / 992 | 39 | 0 / 0.0 |  |
| zipf/ids text filter | pass: 2501 ids | 144564 | 1775 | 34 / 547 | 362 | 9 / 432 | 20 | 0 / 0.0 |  |
| zipf/ids text AND concept | pass: 509 ids | 144564 | 1791 | 34 / 547 | 732 | 24 / 1008 | 32 | 0 / 0.0 |  |
| zipf/facet concept own-values, all docs | pass: total 250000; 5 of 5 buckets (top 50000, missing 0) | 144564 | 1839 | 34 / 547 | 2942 | 95 / 3056 | 81 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 95 requests |
| zipf/facet concept + text filter | pass: total 2501; 5 of 5 buckets (top 514, missing 0) | 144564 | 1805 | 34 / 547 | 1830 | 71 / 2912 | 64 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 71 requests |
| zipf/facet model + text filter | pass: total 62645; 1 of 1 buckets (top 62645, missing 0) | 144564 | 1801 | 34 / 547 | 1706 | 68 / 3872 | 79 | 0 / 0.0 | 68 requests |
| aat/facet concept roll-up (material) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1545 | 1604 | 27 / 39 | 538 | 8 / 462 | 218 | 0 / 0.0 |  |
| aat/facet concept own-values (material) | pass: total 2000; 20 of 3540 buckets (top 2, missing 0) | 1545 | 1620 | 27 / 39 | 391 | 10 / 542 | 12 | 0 / 0.0 |  |
| aat/facet concept roll-up (colour) | pass: total 2000; 594 of 594 buckets (top 1333, missing 667) | 1545 | 1578 | 27 / 39 | 329 | 8 / 462 | 27 | 0 / 0.0 |  |
| aat/labels of one concept | pass: 6 rows; languages en; kinds alt, note, pref | 1545 | 1592 | 27 / 39 | 95 | 3 / 336 | 4.7 | 0 / 0.0 |  |
| aat/search refused (no text index) | pass: refused by both | 1545 | 1606 | 27 / 39 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat/text-stats (no index) | pass: index false; docs 0; 0 fields; gaps [{"layer":0,"store":"aa700000-0000-4000-8000-000000000001"}] | 1545 | 1613 | 27 / 39 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat+synonyms/labels, preferred label replaced by the overlay | pass: 6 rows; languages en; kinds alt, note, pref | 1556 | 1737 | 30 / 50 | 106 | 3 / 336 | 13 | 0 / 0.0 |  |
| aat+synonyms/labels, hidden label added by the overlay | pass: 12 rows; languages en; kinds alt, hidden, note, pref | 1556 | 1795 | 30 / 50 | 108 | 3 / 336 | 18 | 0 / 0.0 |  |
| aat+synonyms/facet concept roll-up (2 layers) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1556 | 1684 | 30 / 50 | 553 | 8 / 462 | 199 | 0 / 0.0 |  |
| mixed/text-stats | pass: index true; docs 20040; 2 fields; gaps [] | 8580 | 2677 | 59 / 155 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 10.007579 | 8580 | 2998 | 59 / 155 | 100 | 4 / 434 | 19 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.50291 | 8580 | 2957 | 59 / 155 | 161 | 4 / 226 | 18 | 0 / 0.0 |  |
| mixed/search overlay-only term | pass: 0 hits, same order, max score difference 0 | 8580 | 2996 | 59 / 155 | 73 | 1 / 16 | 8.5 | 0 / 0.0 |  |
| mixed/facet concept roll-up | pass: total 20000; 8 of 8 buckets (top 6818, missing 1819) | 8580 | 3189 | 59 / 155 | 313 | 7 / 208 | 31 | 0 / 0.0 |  |
| mixed/facet concept own-values | pass: total 20000; 8 of 8 buckets (top 2273, missing 1819) | 8580 | 2928 | 59 / 155 | 283 | 7 / 208 | 13 | 0 / 0.0 |  |
| mixed/facet concept roll-up under Medieval | pass: total 20000; 3 of 3 buckets (top 6817, missing 1819) | 8580 | 2588 | 59 / 155 | 310 | 7 / 208 | 24 | 0 / 0.0 |  |
| mixed/facet ordered (date boundaries) | pass: total 20000; 5 of 5 buckets (top 3685, missing 2858); keys -390809,-281237,-171664,-62091 | 8580 | 2601 | 59 / 155 | 354 | 9 / 288 | 16 | 0 / 0.0 |  |
| mixed/facet link (parish, top 10) | pass: total 20000; 10 of 32 buckets (top 4038, missing 4000) | 8580 | 2692 | 59 / 155 | 379 | 9 / 240 | 12 | 0 / 0.0 |  |
| mixed/facet model | pass: total 20000; 1 of 1 buckets (top 20000, missing 0) | 8580 | 2658 | 59 / 155 | 196 | 5 / 196 | 12 | 0 / 0.0 |  |
| mixed/facet concept roll-up + text filter | pass: total 2309; 8 of 8 buckets (top 788, missing 209) | 8580 | 2685 | 59 / 155 | 286 | 9 / 528 | 22 | 0 / 0.0 |  |
| mixed/4 facets + text AND concept filter, one request | pass: total 786; 5 of 5 buckets (top 124, missing 115); 3 of 3 buckets (top 786, missing 0); 5 of 6 buckets (top 144, missing 155); 1 of 1 buckets (top 786, missing 0); keys -390809,-281237,-171664,-62091 | 8580 | 2659 | 59 / 155 | 690 | 22 / 804 | 45 | 0 / 0.0 |  |
| mixed/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8580 | 2698 | 59 / 155 | 25 | 0 / 0.0 | 3.1 | 0 / 0.0 |  |
| mixed+overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 8701 | 3493 | 86 / 207 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 8701 | 3476 | 86 / 207 | 183 | 5 / 450 | 22 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 8701 | 3579 | 86 / 207 | 209 | 5 / 242 | 17 | 0 / 0.0 |  |
| mixed+overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 8701 | 3519 | 86 / 207 | 112 | 2 / 32 | 12 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 8701 | 3559 | 86 / 207 | 444 | 11 / 388 | 49 | 0 / 0.0 |  |
| mixed+overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 8701 | 3722 | 86 / 207 | 403 | 11 / 388 | 32 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 8701 | 3680 | 86 / 207 | 422 | 11 / 388 | 42 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 8701 | 3657 | 86 / 207 | 468 | 14 / 484 | 29 | 0 / 0.0 |  |
| mixed+overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 8701 | 3676 | 86 / 207 | 466 | 13 / 420 | 28 | 0 / 0.0 |  |
| mixed+overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 8701 | 3609 | 86 / 207 | 223 | 5 / 196 | 22 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 8701 | 3371 | 86 / 207 | 385 | 10 / 544 | 27 | 0 / 0.0 |  |
| mixed+overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 8701 | 3399 | 86 / 207 | 778 | 24 / 836 | 56 | 0 / 0.0 |  |
| mixed+overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8701 | 3361 | 86 / 207 | 42 | 0 / 0.0 | 8.0 | 0 / 0.0 |  |
| mixed/search field=notes (not indexed): refused | pass: refused by both | 8580 | 2595 | 59 / 155 | 0.4 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search fields=title+notes (notes not indexed): answered, gap reported | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 2.501907; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8580 | 2584 | 59 / 155 | 159 | 4 / 352 | 12 | 0 / 0.0 |  |
| mixed/ids text filter on notes (not indexed): refused | pass: refused by both | 8580 | 2547 | 59 / 155 | 0.4 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/facet + NOT text filter on notes (not indexed): refused | pass: refused by both | 8580 | 2602 | 59 / 155 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search field=nonesuch (no such field): its own error | pass: refused by both | 8580 | 2539 | 59 / 155 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+notes overlay/search field=notes: overlay answers, base is a gap | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000001518 @ 6.427278; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8707 | 3371 | 86 / 212 | 96 | 1 / 16 | 9.0 | 0 / 0.0 |  |
| zipf/search field=body (store written before rm.text.fields) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002f48f @ 7.906268 | 144564 | 1764 | 34 / 547 | 361 | 10 / 496 | 26 | 0 / 0.0 |  |
| zipf/search field=descriptor description (no value anywhere; old store): no hits, not refused | pass: 0 hits, same order, max score difference 0 | 144564 | 1808 | 34 / 547 | 329 | 8 / 176 | 20 | 0 / 0.0 |  |
| mixed+unindexed overlay/text-stats (gaps) | pass: index true; docs 20040; 2 fields; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3319 | 83 / 201 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+unindexed overlay/search 2 terms (gaps) | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.054975; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3258 | 83 / 201 | 179 | 5 / 450 | 19 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 443 ids | 8580 | 2605 | 59 / 155 | 162 | 4 / 112 | 7.8 | 0 / 0.0 |  |
| mixed/date in one year (1450) | pass: 310 ids | 8580 | 2558 | 59 / 155 | 117 | 3 / 96 | 6.0 | 0 / 0.0 |  |
| mixed/date range before every closed value (0300 to 0400: only open starts match) | pass: 444 ids | 8580 | 2573 | 59 / 155 | 72 | 1 / 16 | 5.5 | 0 / 0.0 |  |
| mixed/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8580 | 2583 | 59 / 155 | 69 | 1 / 16 | 5.6 | 0 / 0.0 |  |
| mixed/date range, an interval as the endpoint (1000/1100) | pass: 1598 ids | 8580 | 2553 | 59 / 155 | 164 | 4 / 112 | 9.1 | 0 / 0.0 |  |
| mixed/date before 0700 (wholly before; no open end) | pass: 1200 ids | 8580 | 2583 | 59 / 155 | 112 | 3 / 96 | 4.1 | 0 / 0.0 |  |
| mixed/date after 1900 (wholly after; no open start) | pass: 1156 ids | 8580 | 2561 | 59 / 155 | 109 | 2 / 32 | 4.2 | 0 / 0.0 |  |
| mixed/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20000; 14 of 14 buckets (top 1777, missing 2312); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8580 | 2551 | 59 / 155 | 292 | 8 / 272 | 18 | 0 / 0.0 |  |
| mixed/facet ordered (dated, quarter centuries) + date filter | pass: total 6818; 6 of 6 buckets (top 1939, missing 800); keys -354285,-345154,-336023,-326892,-317761 | 8580 | 2601 | 59 / 155 | 310 | 11 / 416 | 21 | 0 / 0.0 |  |
| mixed+overlay/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 445 ids | 8701 | 3360 | 86 / 207 | 263 | 6 / 144 | 13 | 0 / 0.0 |  |
| mixed+overlay/date in one year (1450) | pass: 310 ids | 8701 | 3323 | 86 / 207 | 211 | 5 / 128 | 11 | 0 / 0.0 |  |
| mixed+overlay/date range before every closed value (0300 to 0400: only open starts match) | pass: 446 ids | 8701 | 3351 | 86 / 207 | 171 | 3 / 48 | 11 | 0 / 0.0 |  |
| mixed+overlay/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8701 | 3334 | 86 / 207 | 169 | 3 / 48 | 9.9 | 0 / 0.0 |  |
| mixed+overlay/date range, an interval as the endpoint (1000/1100) | pass: 1602 ids | 8701 | 3378 | 86 / 207 | 266 | 6 / 144 | 17 | 0 / 0.0 |  |
| mixed+overlay/date before 0700 (wholly before; no open end) | pass: 1116 ids | 8701 | 3372 | 86 / 207 | 211 | 5 / 128 | 7.6 | 0 / 0.0 |  |
| mixed+overlay/date after 1900 (wholly after; no open start) | pass: 1158 ids | 8701 | 3391 | 86 / 207 | 210 | 4 / 64 | 7.5 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20050; 14 of 14 buckets (top 1694, missing 2318); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8701 | 3367 | 86 / 207 | 452 | 13 / 468 | 28 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated, quarter centuries) + date filter | pass: total 6881; 6 of 6 buckets (top 1944, missing 804); keys -354285,-345154,-336023,-326892,-317761 | 8701 | 3364 | 86 / 207 | 405 | 13 / 448 | 29 | 0 / 0.0 |  |
