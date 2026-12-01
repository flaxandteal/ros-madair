# Browser harness results: merged-auto

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.33.1-dev57.0 = DuckDB v1.5.4; `duckdb-eh.wasm` 35072 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1974 KiB; tokeniser `rm-fold-1`
- unfiltered facets take their base set from what the compiler decides from the layers (`Compiler.setLayers`): zipf: the entry table; aat: the entry table; aat2: the entry table; mixed: the entry table; mixed2: the entry table; mixed-notes: the entry table; mixed-gap: the entry table; mixed2c: the entry table
- HTTP: `forceFullHTTPReads: false` (range reads); files named to DuckDB by registered name (`registerFileURL`, HTTP); Parquet metadata cache: on; extensions fetched this run: none
- 100 of 100 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/text-stats | pass: index true; docs 250000; 3 fields; gaps [] | 144584 | 1706 | 35 / 558 | 0.5 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| zipf/search rare (1 term) | pass: 3 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000008be0 @ 8.667354 | 144584 | 1694 | 35 / 558 | 104 | 3 / 336 | 19 | 0 / 0.0 |  |
| zipf/search medium (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002abc3 @ 13.224066 | 144584 | 1668 | 35 / 558 | 304 | 9 / 480 | 27 | 0 / 0.0 |  |
| zipf/search common (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000383a5 @ 5.802403 | 144584 | 1747 | 35 / 558 | 159 | 4 / 1360 | 57 | 0 / 0.0 |  |
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144584 | 1792 | 35 / 558 | 425 | 13 / 1840 | 53 | 0 / 0.0 |  |
| zipf/search 3 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.616484 | 144584 | 1695 | 35 / 558 | 645 | 18 / 7296 | 163 | 0 / 0.0 |  |
| zipf/search prefix (as-you-type) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000039494 @ 14.69074 | 144584 | 1728 | 35 / 558 | 428 | 13 / 1840 | 54 | 0 / 0.0 |  |
| zipf/search field=title | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000032fc5 @ 5.731984 | 144584 | 1684 | 35 / 558 | 223 | 9 / 1776 | 28 | 0 / 0.0 |  |
| zipf/search field=descriptor name | pass: 8 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000310b9 @ 10.475329 | 144584 | 1685 | 35 / 558 | 528 | 20 / 2336 | 35 | 0 / 0.0 |  |
| zipf/search with concept filter | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000075b7 @ 11.576397 | 144584 | 1718 | 35 / 558 | 672 | 24 / 1056 | 34 | 0 / 0.0 |  |
| zipf/ids text filter | pass: 2501 ids | 144584 | 1734 | 35 / 558 | 347 | 10 / 496 | 19 | 0 / 0.0 |  |
| zipf/ids text AND concept | pass: 509 ids | 144584 | 1799 | 35 / 558 | 724 | 25 / 1072 | 28 | 0 / 0.0 |  |
| zipf/facet concept own-values, all docs | pass: total 250000; 5 of 5 buckets (top 50000, missing 0) | 144584 | 1764 | 35 / 558 | 2926 | 95 / 3056 | 68 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 95 requests |
| zipf/facet concept + text filter | pass: total 2501; 5 of 5 buckets (top 514, missing 0) | 144584 | 1780 | 35 / 558 | 1840 | 72 / 2976 | 61 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 72 requests |
| zipf/facet model + text filter | pass: total 62645; 1 of 1 buckets (top 62645, missing 0) | 144584 | 1819 | 35 / 558 | 1745 | 68 / 3872 | 80 | 0 / 0.0 | 68 requests |
| aat/facet concept roll-up (material) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1545 | 2025 | 28 / 42 | 513 | 8 / 462 | 202 | 0 / 0.0 |  |
| aat/facet concept own-values (material) | pass: total 2000; 20 of 3540 buckets (top 2, missing 0) | 1545 | 1591 | 28 / 42 | 382 | 10 / 542 | 12 | 0 / 0.0 |  |
| aat/facet concept roll-up (colour) | pass: total 2000; 594 of 594 buckets (top 1333, missing 667) | 1545 | 1591 | 28 / 42 | 356 | 8 / 462 | 23 | 0 / 0.0 |  |
| aat/labels of one concept | pass: 6 rows; languages en; kinds alt, note, pref | 1545 | 1599 | 28 / 42 | 78 | 3 / 336 | 4.5 | 0 / 0.0 |  |
| aat/search refused (no text index) | pass: refused by both | 1545 | 1567 | 28 / 42 | 0.6 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat/text-stats (no index) | pass: index false; docs 0; 0 fields; gaps [{"layer":0,"store":"aa700000-0000-4000-8000-000000000001"}] | 1545 | 1600 | 28 / 42 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat+synonyms/labels, preferred label replaced by the overlay | pass: 6 rows; languages en; kinds alt, note, pref | 1556 | 1679 | 31 / 52 | 98 | 3 / 336 | 11 | 0 / 0.0 |  |
| aat+synonyms/labels, hidden label added by the overlay | pass: 12 rows; languages en; kinds alt, hidden, note, pref | 1556 | 1731 | 31 / 52 | 109 | 3 / 336 | 13 | 0 / 0.0 |  |
| aat+synonyms/facet concept roll-up (2 layers) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1556 | 1890 | 31 / 52 | 510 | 8 / 462 | 188 | 0 / 0.0 |  |
| mixed/text-stats | pass: index true; docs 20040; 2 fields; gaps [] | 8581 | 2503 | 60 / 161 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 10.007579 | 8581 | 2488 | 60 / 161 | 98 | 4 / 434 | 13 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.50291 | 8581 | 2481 | 60 / 161 | 146 | 4 / 226 | 11 | 0 / 0.0 |  |
| mixed/search overlay-only term | pass: 0 hits, same order, max score difference 0 | 8581 | 2475 | 60 / 161 | 72 | 1 / 16 | 4.2 | 0 / 0.0 |  |
| mixed/facet concept roll-up | pass: total 20000; 8 of 8 buckets (top 6818, missing 1819) | 8581 | 2495 | 60 / 161 | 293 | 7 / 208 | 19 | 0 / 0.0 |  |
| mixed/facet concept own-values | pass: total 20000; 8 of 8 buckets (top 2273, missing 1819) | 8581 | 2630 | 60 / 161 | 277 | 7 / 208 | 12 | 0 / 0.0 |  |
| mixed/facet concept roll-up under Medieval | pass: total 20000; 3 of 3 buckets (top 6817, missing 1819) | 8581 | 2643 | 60 / 161 | 310 | 7 / 208 | 23 | 0 / 0.0 |  |
| mixed/facet ordered (date boundaries) | pass: total 20000; 5 of 5 buckets (top 3685, missing 2858); keys -390809,-281237,-171664,-62091 | 8581 | 2594 | 60 / 161 | 324 | 9 / 288 | 14 | 0 / 0.0 |  |
| mixed/facet link (parish, top 10) | pass: total 20000; 10 of 32 buckets (top 4038, missing 4000) | 8581 | 2643 | 60 / 161 | 357 | 9 / 240 | 11 | 0 / 0.0 |  |
| mixed/facet model | pass: total 20000; 1 of 1 buckets (top 20000, missing 0) | 8581 | 2581 | 60 / 161 | 179 | 5 / 196 | 12 | 0 / 0.0 |  |
| mixed/facet concept roll-up + text filter | pass: total 2309; 8 of 8 buckets (top 788, missing 209) | 8581 | 2666 | 60 / 161 | 300 | 9 / 528 | 17 | 0 / 0.0 |  |
| mixed/4 facets + text AND concept filter, one request | pass: total 786; 5 of 5 buckets (top 124, missing 115); 3 of 3 buckets (top 786, missing 0); 5 of 6 buckets (top 144, missing 155); 1 of 1 buckets (top 786, missing 0); keys -390809,-281237,-171664,-62091 | 8581 | 2617 | 60 / 161 | 662 | 22 / 804 | 46 | 0 / 0.0 |  |
| mixed/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8581 | 2614 | 60 / 161 | 21 | 0 / 0.0 | 2.5 | 0 / 0.0 |  |
| mixed+overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 8702 | 3479 | 88 / 215 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 8702 | 3539 | 88 / 215 | 179 | 5 / 450 | 24 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 8702 | 3520 | 88 / 215 | 202 | 5 / 242 | 15 | 0 / 0.0 |  |
| mixed+overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 8702 | 3539 | 88 / 215 | 146 | 2 / 32 | 11 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 8702 | 3549 | 88 / 215 | 405 | 11 / 388 | 28 | 0 / 0.0 |  |
| mixed+overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 8702 | 3527 | 88 / 215 | 384 | 11 / 388 | 31 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 8702 | 3537 | 88 / 215 | 415 | 11 / 388 | 31 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 8702 | 3553 | 88 / 215 | 483 | 14 / 484 | 28 | 0 / 0.0 |  |
| mixed+overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 8702 | 3504 | 88 / 215 | 486 | 13 / 420 | 23 | 0 / 0.0 |  |
| mixed+overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 8702 | 3592 | 88 / 215 | 215 | 5 / 196 | 26 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 8702 | 3519 | 88 / 215 | 358 | 10 / 544 | 30 | 0 / 0.0 |  |
| mixed+overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 8702 | 3477 | 88 / 215 | 776 | 24 / 836 | 62 | 0 / 0.0 |  |
| mixed+overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8702 | 3535 | 88 / 215 | 38 | 0 / 0.0 | 8.4 | 0 / 0.0 |  |
| mixed/search field=notes (not indexed): refused | pass: refused by both | 8581 | 2696 | 60 / 161 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search fields=title+notes (notes not indexed): answered, gap reported | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 2.501907; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8581 | 2785 | 60 / 161 | 173 | 4 / 352 | 27 | 0 / 0.0 |  |
| mixed/ids text filter on notes (not indexed): refused | pass: refused by both | 8581 | 2696 | 60 / 161 | 0.4 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/facet + NOT text filter on notes (not indexed): refused | pass: refused by both | 8581 | 2761 | 60 / 161 | 0.7 | 0 / 0.0 | 0.1 | 0 / 0.0 |  |
| mixed/search field=nonesuch (no such field): its own error | pass: refused by both | 8581 | 3113 | 60 / 161 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+notes overlay/search field=notes: overlay answers, base is a gap | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000001518 @ 6.427278; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8707 | 3638 | 88 / 221 | 97 | 1 / 16 | 14 | 0 / 0.0 |  |
| zipf/search field=body (store written before rm.text.fields) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002f48f @ 7.906268 | 144584 | 2093 | 35 / 558 | 487 | 11 / 560 | 26 | 0 / 0.0 |  |
| zipf/search field=descriptor description (no value anywhere; old store): no hits, not refused | pass: 0 hits, same order, max score difference 0 | 144584 | 2613 | 35 / 558 | 391 | 9 / 240 | 23 | 0 / 0.0 |  |
| mixed+unindexed overlay/text-stats (gaps) | pass: index true; docs 20040; 2 fields; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3695 | 85 / 209 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+unindexed overlay/search 2 terms (gaps) | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.054975; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3332 | 85 / 209 | 151 | 5 / 450 | 17 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 443 ids | 8581 | 2540 | 60 / 161 | 160 | 4 / 112 | 5.9 | 0 / 0.0 |  |
| mixed/date in one year (1450) | pass: 310 ids | 8581 | 2620 | 60 / 161 | 115 | 3 / 96 | 6.3 | 0 / 0.0 |  |
| mixed/date range before every closed value (0300 to 0400: only open starts match) | pass: 444 ids | 8581 | 2677 | 60 / 161 | 75 | 1 / 16 | 6.4 | 0 / 0.0 |  |
| mixed/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8581 | 2719 | 60 / 161 | 69 | 1 / 16 | 5.5 | 0 / 0.0 |  |
| mixed/date range, an interval as the endpoint (1000/1100) | pass: 1598 ids | 8581 | 2690 | 60 / 161 | 162 | 4 / 112 | 9.4 | 0 / 0.0 |  |
| mixed/date before 0700 (wholly before; no open end) | pass: 1200 ids | 8581 | 2928 | 60 / 161 | 113 | 3 / 96 | 5.9 | 0 / 0.0 |  |
| mixed/date after 1900 (wholly after; no open start) | pass: 1156 ids | 8581 | 2888 | 60 / 161 | 115 | 2 / 32 | 5.2 | 0 / 0.0 |  |
| mixed/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20000; 14 of 14 buckets (top 1777, missing 2312); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8581 | 2990 | 60 / 161 | 318 | 8 / 272 | 24 | 0 / 0.0 |  |
| mixed/facet ordered (dated, quarter centuries) + date filter | pass: total 6818; 6 of 6 buckets (top 1939, missing 800); keys -354285,-345154,-336023,-326892,-317761 | 8581 | 2909 | 60 / 161 | 323 | 11 / 416 | 21 | 0 / 0.0 |  |
| mixed+overlay/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 445 ids | 8702 | 3734 | 88 / 215 | 254 | 6 / 144 | 13 | 0 / 0.0 |  |
| mixed+overlay/date in one year (1450) | pass: 310 ids | 8702 | 3508 | 88 / 215 | 209 | 5 / 128 | 11 | 0 / 0.0 |  |
| mixed+overlay/date range before every closed value (0300 to 0400: only open starts match) | pass: 446 ids | 8702 | 3550 | 88 / 215 | 166 | 3 / 48 | 11 | 0 / 0.0 |  |
| mixed+overlay/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8702 | 3532 | 88 / 215 | 162 | 3 / 48 | 7.8 | 0 / 0.0 |  |
| mixed+overlay/date range, an interval as the endpoint (1000/1100) | pass: 1602 ids | 8702 | 3446 | 88 / 215 | 250 | 6 / 144 | 15 | 0 / 0.0 |  |
| mixed+overlay/date before 0700 (wholly before; no open end) | pass: 1116 ids | 8702 | 3421 | 88 / 215 | 201 | 5 / 128 | 6.6 | 0 / 0.0 |  |
| mixed+overlay/date after 1900 (wholly after; no open start) | pass: 1158 ids | 8702 | 3390 | 88 / 215 | 196 | 4 / 64 | 5.7 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20050; 14 of 14 buckets (top 1694, missing 2318); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8702 | 3435 | 88 / 215 | 500 | 13 / 468 | 27 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated, quarter centuries) + date filter | pass: total 6881; 6 of 6 buckets (top 1944, missing 804); keys -354285,-345154,-336023,-326892,-317761 | 8702 | 3657 | 88 / 215 | 516 | 13 / 448 | 65 | 0 / 0.0 |  |
| mixed+contributing overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 8702 | 3735 | 88 / 216 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+contributing overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 8702 | 3669 | 88 / 216 | 281 | 7 / 478 | 37 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 8702 | 3716 | 88 / 216 | 445 | 6 / 287 | 44 | 0 / 0.0 |  |
| mixed+contributing overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 8702 | 3898 | 88 / 216 | 249 | 3 / 78 | 24 | 0 / 0.0 |  |
| mixed+contributing overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 8702 | 3485 | 88 / 216 | 514 | 15 / 1009 | 35 | 0 / 0.0 | read in full: mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 8702 | 3400 | 88 / 216 | 496 | 15 / 1009 | 30 | 0 / 0.0 | read in full: mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 8702 | 3508 | 88 / 216 | 468 | 15 / 1009 | 41 | 0 / 0.0 | read in full: mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 8702 | 3556 | 88 / 216 | 491 | 18 / 2083 | 38 | 0 / 0.0 | read in full: mixed-base/ordered_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 8702 | 3553 | 88 / 216 | 428 | 15 / 1081 | 31 | 0 / 0.0 | read in full: mixed-base/edges_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 8702 | 3338 | 88 / 216 | 199 | 5 / 196 | 19 | 0 / 0.0 |  |
| mixed+contributing overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 8702 | 3381 | 88 / 216 | 443 | 14 / 1165 | 34 | 0 / 0.0 | read in full: mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 8702 | 3319 | 88 / 216 | 825 | 34 / 3659 | 68 | 0 / 0.0 | read in full: mixed-base/ordered_b1000000-0000-4000-8000-0000000000a0.parquet, mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet, mixed-base/edges_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8702 | 3348 | 88 / 216 | 30 | 0 / 0.0 | 6.7 | 0 / 0.0 |  |
| mixed+contributing overlay/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 445 ids | 8702 | 3298 | 88 / 216 | 310 | 9 / 510 | 18 | 0 / 0.0 |  |
| mixed+contributing overlay/date in one year (1450) | pass: 310 ids | 8702 | 3320 | 88 / 216 | 294 | 7 / 190 | 18 | 0 / 0.0 |  |
| mixed+contributing overlay/date range before every closed value (0300 to 0400: only open starts match) | pass: 446 ids | 8702 | 3344 | 88 / 216 | 209 | 5 / 158 | 18 | 0 / 0.0 |  |
| mixed+contributing overlay/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8702 | 3289 | 88 / 216 | 206 | 5 / 158 | 14 | 0 / 0.0 |  |
| mixed+contributing overlay/date range, an interval as the endpoint (1000/1100) | pass: 1602 ids | 8702 | 3287 | 88 / 216 | 305 | 9 / 510 | 22 | 0 / 0.0 |  |
| mixed+contributing overlay/date before 0700 (wholly before; no open end) | pass: 1116 ids | 8702 | 3295 | 88 / 216 | 247 | 7 / 430 | 13 | 0 / 0.0 |  |
| mixed+contributing overlay/date after 1900 (wholly after; no open start) | pass: 1158 ids | 8702 | 3286 | 88 / 216 | 247 | 6 / 174 | 9.3 | 0 / 0.0 |  |
| mixed+contributing overlay/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20050; 14 of 14 buckets (top 1694, missing 2318); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8702 | 3308 | 88 / 216 | 514 | 17 / 1059 | 27 | 0 / 0.0 |  |
| mixed+contributing overlay/facet ordered (dated, quarter centuries) + date filter | pass: total 6881; 6 of 6 buckets (top 1944, missing 804); keys -354285,-345154,-336023,-326892,-317761 | 8702 | 3290 | 88 / 216 | 583 | 20 / 1615 | 34 | 0 / 0.0 | read in full: mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet |
