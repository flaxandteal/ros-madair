# Browser harness results: facet-default-auto

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.33.1-dev57.0 = DuckDB v1.5.4; `duckdb-eh.wasm` 35072 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1924 KiB; tokeniser `rm-fold-1`
- unfiltered facets take their base set from what the compiler decides from the layers (`Compiler.setLayers`): zipf: the entry table; aat: the entry table; aat2: the entry table; mixed: the entry table; mixed2: the entry table; mixed-notes: the entry table; mixed-gap: the entry table
- HTTP: `forceFullHTTPReads: false` (range reads); files named to DuckDB by registered name (`registerFileURL`, HTTP); Parquet metadata cache: on; extensions fetched this run: none
- 78 of 78 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/text-stats | pass: index true; docs 250000; 3 fields; gaps [] | 144564 | 2604 | 35 / 549 | 1.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| zipf/search rare (1 term) | pass: 3 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000008be0 @ 8.667354 | 144564 | 2434 | 35 / 549 | 191 | 3 / 336 | 50 | 0 / 0.0 |  |
| zipf/search medium (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002abc3 @ 13.224066 | 144564 | 2569 | 35 / 549 | 406 | 8 / 416 | 45 | 0 / 0.0 |  |
| zipf/search common (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000383a5 @ 5.802403 | 144564 | 2499 | 35 / 549 | 241 | 4 / 1360 | 108 | 0 / 0.0 |  |
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144564 | 2314 | 35 / 549 | 516 | 12 / 1776 | 102 | 0 / 0.0 |  |
| zipf/search 3 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.616484 | 144564 | 2340 | 35 / 549 | 896 | 17 / 7232 | 297 | 0 / 0.0 |  |
| zipf/search prefix (as-you-type) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000039494 @ 14.69074 | 144564 | 2274 | 35 / 549 | 464 | 12 / 1776 | 81 | 0 / 0.0 |  |
| zipf/search field=title | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000032fc5 @ 5.731984 | 144564 | 2013 | 35 / 549 | 246 | 8 / 1520 | 36 | 0 / 0.0 |  |
| zipf/search field=descriptor name | pass: 8 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000310b9 @ 10.475329 | 144564 | 2035 | 35 / 549 | 566 | 18 / 2016 | 42 | 0 / 0.0 |  |
| zipf/search with concept filter | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000075b7 @ 11.576397 | 144564 | 1855 | 35 / 549 | 671 | 23 / 992 | 43 | 0 / 0.0 |  |
| zipf/ids text filter | pass: 2501 ids | 144564 | 1856 | 35 / 549 | 352 | 9 / 432 | 19 | 0 / 0.0 |  |
| zipf/ids text AND concept | pass: 509 ids | 144564 | 1850 | 35 / 549 | 731 | 24 / 1008 | 31 | 0 / 0.0 |  |
| zipf/facet concept own-values, all docs | pass: total 250000; 5 of 5 buckets (top 50000, missing 0) | 144564 | 1865 | 35 / 549 | 3023 | 95 / 3056 | 83 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 95 requests |
| zipf/facet concept + text filter | pass: total 2501; 5 of 5 buckets (top 514, missing 0) | 144564 | 1928 | 35 / 549 | 1778 | 71 / 2912 | 62 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 71 requests |
| zipf/facet model + text filter | pass: total 62645; 1 of 1 buckets (top 62645, missing 0) | 144564 | 1859 | 35 / 549 | 1688 | 68 / 3872 | 84 | 0 / 0.0 | 68 requests |
| aat/facet concept roll-up (material) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1545 | 1717 | 28 / 42 | 574 | 8 / 462 | 212 | 0 / 0.0 |  |
| aat/facet concept own-values (material) | pass: total 2000; 20 of 3540 buckets (top 2, missing 0) | 1545 | 1626 | 28 / 42 | 393 | 10 / 542 | 17 | 0 / 0.0 |  |
| aat/facet concept roll-up (colour) | pass: total 2000; 594 of 594 buckets (top 1333, missing 667) | 1545 | 1639 | 28 / 42 | 369 | 8 / 462 | 29 | 0 / 0.0 |  |
| aat/labels of one concept | pass: 6 rows; languages en; kinds alt, note, pref | 1545 | 1683 | 28 / 42 | 84 | 3 / 336 | 6.3 | 0 / 0.0 |  |
| aat/search refused (no text index) | pass: refused by both | 1545 | 1660 | 28 / 42 | 0.4 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat/text-stats (no index) | pass: index false; docs 0; 0 fields; gaps [{"layer":0,"store":"aa700000-0000-4000-8000-000000000001"}] | 1545 | 1713 | 28 / 42 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat+synonyms/labels, preferred label replaced by the overlay | pass: 6 rows; languages en; kinds alt, note, pref | 1556 | 1826 | 31 / 52 | 103 | 3 / 336 | 11 | 0 / 0.0 |  |
| aat+synonyms/labels, hidden label added by the overlay | pass: 12 rows; languages en; kinds alt, hidden, note, pref | 1556 | 1817 | 31 / 52 | 103 | 3 / 336 | 12 | 0 / 0.0 |  |
| aat+synonyms/facet concept roll-up (2 layers) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1556 | 2055 | 31 / 52 | 561 | 8 / 462 | 246 | 0 / 0.0 |  |
| mixed/text-stats | pass: index true; docs 20040; 2 fields; gaps [] | 8580 | 3112 | 60 / 160 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 10.007579 | 8580 | 3047 | 60 / 160 | 129 | 4 / 434 | 19 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.50291 | 8580 | 3005 | 60 / 160 | 147 | 4 / 226 | 19 | 0 / 0.0 |  |
| mixed/search overlay-only term | pass: 0 hits, same order, max score difference 0 | 8580 | 3069 | 60 / 160 | 98 | 1 / 16 | 7.4 | 0 / 0.0 |  |
| mixed/facet concept roll-up | pass: total 20000; 8 of 8 buckets (top 6818, missing 1819) | 8580 | 3006 | 60 / 160 | 294 | 7 / 208 | 32 | 0 / 0.0 |  |
| mixed/facet concept own-values | pass: total 20000; 8 of 8 buckets (top 2273, missing 1819) | 8580 | 2975 | 60 / 160 | 291 | 7 / 208 | 12 | 0 / 0.0 |  |
| mixed/facet concept roll-up under Medieval | pass: total 20000; 3 of 3 buckets (top 6817, missing 1819) | 8580 | 2646 | 60 / 160 | 319 | 7 / 208 | 21 | 0 / 0.0 |  |
| mixed/facet ordered (date boundaries) | pass: total 20000; 5 of 5 buckets (top 3685, missing 2858); keys -390809,-281237,-171664,-62091 | 8580 | 2589 | 60 / 160 | 341 | 9 / 288 | 14 | 0 / 0.0 |  |
| mixed/facet link (parish, top 10) | pass: total 20000; 10 of 32 buckets (top 4038, missing 4000) | 8580 | 2712 | 60 / 160 | 364 | 9 / 240 | 12 | 0 / 0.0 |  |
| mixed/facet model | pass: total 20000; 1 of 1 buckets (top 20000, missing 0) | 8580 | 2675 | 60 / 160 | 202 | 5 / 196 | 14 | 0 / 0.0 |  |
| mixed/facet concept roll-up + text filter | pass: total 2309; 8 of 8 buckets (top 788, missing 209) | 8580 | 2724 | 60 / 160 | 311 | 9 / 528 | 21 | 0 / 0.0 |  |
| mixed/4 facets + text AND concept filter, one request | pass: total 786; 5 of 5 buckets (top 124, missing 115); 3 of 3 buckets (top 786, missing 0); 5 of 6 buckets (top 144, missing 155); 1 of 1 buckets (top 786, missing 0); keys -390809,-281237,-171664,-62091 | 8580 | 2720 | 60 / 160 | 700 | 22 / 804 | 48 | 0 / 0.0 |  |
| mixed/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8580 | 2709 | 60 / 160 | 23 | 0 / 0.0 | 3.6 | 0 / 0.0 |  |
| mixed+overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 8701 | 3627 | 88 / 215 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 8701 | 3596 | 88 / 215 | 185 | 5 / 450 | 23 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 8701 | 3560 | 88 / 215 | 201 | 5 / 242 | 18 | 0 / 0.0 |  |
| mixed+overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 8701 | 3594 | 88 / 215 | 149 | 2 / 32 | 12 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 8701 | 3974 | 88 / 215 | 411 | 11 / 388 | 64 | 0 / 0.0 |  |
| mixed+overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 8701 | 4389 | 88 / 215 | 458 | 11 / 388 | 48 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 8701 | 4323 | 88 / 215 | 543 | 11 / 388 | 62 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 8701 | 4299 | 88 / 215 | 616 | 14 / 484 | 59 | 0 / 0.0 |  |
| mixed+overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 8701 | 4460 | 88 / 215 | 529 | 13 / 420 | 42 | 0 / 0.0 |  |
| mixed+overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 8701 | 4158 | 88 / 215 | 213 | 5 / 196 | 21 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 8701 | 3592 | 88 / 215 | 363 | 10 / 544 | 32 | 0 / 0.0 |  |
| mixed+overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 8701 | 3610 | 88 / 215 | 838 | 24 / 836 | 70 | 0 / 0.0 |  |
| mixed+overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8701 | 3694 | 88 / 215 | 47 | 0 / 0.0 | 11 | 0 / 0.0 |  |
| mixed/search field=notes (not indexed): refused | pass: refused by both | 8580 | 2839 | 60 / 160 | 0.5 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search fields=title+notes (notes not indexed): answered, gap reported | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 2.501907; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8580 | 2951 | 60 / 160 | 182 | 4 / 352 | 21 | 0 / 0.0 |  |
| mixed/ids text filter on notes (not indexed): refused | pass: refused by both | 8580 | 2953 | 60 / 160 | 0.7 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/facet + NOT text filter on notes (not indexed): refused | pass: refused by both | 8580 | 3510 | 60 / 160 | 0.4 | 0 / 0.0 | 0.1 | 0 / 0.0 |  |
| mixed/search field=nonesuch (no such field): its own error | pass: refused by both | 8580 | 3556 | 60 / 160 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+notes overlay/search field=notes: overlay answers, base is a gap | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000001518 @ 6.427278; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8707 | 4181 | 88 / 220 | 84 | 1 / 16 | 17 | 0 / 0.0 |  |
| zipf/search field=body (store written before rm.text.fields) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002f48f @ 7.906268 | 144564 | 2531 | 35 / 549 | 464 | 10 / 496 | 53 | 0 / 0.0 |  |
| zipf/search field=descriptor description (no value anywhere; old store): no hits, not refused | pass: 0 hits, same order, max score difference 0 | 144564 | 2753 | 35 / 549 | 372 | 8 / 176 | 32 | 0 / 0.0 |  |
| mixed+unindexed overlay/text-stats (gaps) | pass: index true; docs 20040; 2 fields; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 4202 | 85 / 209 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+unindexed overlay/search 2 terms (gaps) | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.054975; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3757 | 85 / 209 | 178 | 5 / 450 | 23 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 443 ids | 8580 | 2761 | 60 / 160 | 169 | 4 / 112 | 7.7 | 0 / 0.0 |  |
| mixed/date in one year (1450) | pass: 310 ids | 8580 | 2746 | 60 / 160 | 128 | 3 / 96 | 7.8 | 0 / 0.0 |  |
| mixed/date range before every closed value (0300 to 0400: only open starts match) | pass: 444 ids | 8580 | 2767 | 60 / 160 | 71 | 1 / 16 | 5.9 | 0 / 0.0 |  |
| mixed/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8580 | 2783 | 60 / 160 | 76 | 1 / 16 | 5.7 | 0 / 0.0 |  |
| mixed/date range, an interval as the endpoint (1000/1100) | pass: 1598 ids | 8580 | 2806 | 60 / 160 | 168 | 4 / 112 | 9.2 | 0 / 0.0 |  |
| mixed/date before 0700 (wholly before; no open end) | pass: 1200 ids | 8580 | 2776 | 60 / 160 | 115 | 3 / 96 | 6.0 | 0 / 0.0 |  |
| mixed/date after 1900 (wholly after; no open start) | pass: 1156 ids | 8580 | 2838 | 60 / 160 | 120 | 2 / 32 | 4.9 | 0 / 0.0 |  |
| mixed/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20000; 14 of 14 buckets (top 1777, missing 2312); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8580 | 2857 | 60 / 160 | 306 | 8 / 272 | 29 | 0 / 0.0 |  |
| mixed/facet ordered (dated, quarter centuries) + date filter | pass: total 6818; 6 of 6 buckets (top 1939, missing 800); keys -354285,-345154,-336023,-326892,-317761 | 8580 | 3428 | 60 / 160 | 382 | 11 / 416 | 31 | 0 / 0.0 |  |
| mixed+overlay/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 445 ids | 8701 | 4188 | 88 / 215 | 298 | 6 / 144 | 24 | 0 / 0.0 |  |
| mixed+overlay/date in one year (1450) | pass: 310 ids | 8701 | 4289 | 88 / 215 | 226 | 5 / 128 | 18 | 0 / 0.0 |  |
| mixed+overlay/date range before every closed value (0300 to 0400: only open starts match) | pass: 446 ids | 8701 | 3958 | 88 / 215 | 187 | 3 / 48 | 15 | 0 / 0.0 |  |
| mixed+overlay/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8701 | 3957 | 88 / 215 | 188 | 3 / 48 | 15 | 0 / 0.0 |  |
| mixed+overlay/date range, an interval as the endpoint (1000/1100) | pass: 1602 ids | 8701 | 3658 | 88 / 215 | 283 | 6 / 144 | 27 | 0 / 0.0 |  |
| mixed+overlay/date before 0700 (wholly before; no open end) | pass: 1116 ids | 8701 | 3606 | 88 / 215 | 212 | 5 / 128 | 7.7 | 0 / 0.0 |  |
| mixed+overlay/date after 1900 (wholly after; no open start) | pass: 1158 ids | 8701 | 3566 | 88 / 215 | 213 | 4 / 64 | 9.4 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20050; 14 of 14 buckets (top 1694, missing 2318); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8701 | 3512 | 88 / 215 | 459 | 13 / 468 | 38 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated, quarter centuries) + date filter | pass: total 6881; 6 of 6 buckets (top 1944, missing 804); keys -354285,-345154,-336023,-326892,-317761 | 8701 | 3488 | 88 / 215 | 412 | 13 / 448 | 31 | 0 / 0.0 |  |
