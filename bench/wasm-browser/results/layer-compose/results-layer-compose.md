# Browser harness results: layer-compose

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.33.1-dev57.0 = DuckDB v1.5.4; `duckdb-eh.wasm` 35072 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1968 KiB; tokeniser `rm-fold-1`
- unfiltered facets take their base set from `tiles`
- HTTP: `forceFullHTTPReads: false` (range reads); files named to DuckDB by registered name (`registerFileURL`, HTTP); Parquet metadata cache: on; extensions fetched this run: none
- 100 of 100 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/text-stats | pass: index true; docs 250000; 3 fields; gaps [] | 144584 | 1803 | 34 / 556 | 0.7 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| zipf/search rare (1 term) | pass: 3 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000008be0 @ 8.667354 | 144584 | 1838 | 34 / 556 | 92 | 3 / 336 | 25 | 0 / 0.0 |  |
| zipf/search medium (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002abc3 @ 13.224066 | 144584 | 1849 | 34 / 556 | 308 | 9 / 480 | 26 | 0 / 0.0 |  |
| zipf/search common (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000383a5 @ 5.802403 | 144584 | 1838 | 34 / 556 | 199 | 4 / 1360 | 64 | 0 / 0.0 |  |
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144584 | 1845 | 34 / 556 | 402 | 13 / 1840 | 62 | 0 / 0.0 |  |
| zipf/search 3 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.616484 | 144584 | 1831 | 34 / 556 | 690 | 18 / 7296 | 205 | 0 / 0.0 |  |
| zipf/search prefix (as-you-type) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000039494 @ 14.69074 | 144584 | 1837 | 34 / 556 | 423 | 13 / 1840 | 71 | 0 / 0.0 |  |
| zipf/search field=title | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000032fc5 @ 5.731984 | 144584 | 1826 | 34 / 556 | 236 | 9 / 1776 | 47 | 0 / 0.0 |  |
| zipf/search field=descriptor name | pass: 8 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000310b9 @ 10.475329 | 144584 | 2177 | 34 / 556 | 557 | 20 / 2336 | 61 | 0 / 0.0 |  |
| zipf/search with concept filter | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000075b7 @ 11.576397 | 144584 | 2218 | 34 / 556 | 711 | 24 / 1056 | 49 | 0 / 0.0 |  |
| zipf/ids text filter | pass: 2501 ids | 144584 | 2193 | 34 / 556 | 363 | 10 / 496 | 22 | 0 / 0.0 |  |
| zipf/ids text AND concept | pass: 509 ids | 144584 | 1999 | 34 / 556 | 742 | 25 / 1072 | 34 | 0 / 0.0 |  |
| zipf/facet concept own-values, all docs | pass: total 250000; 5 of 5 buckets (top 50000, missing 0) | 144584 | 2088 | 34 / 556 | 10124 | 339 / 11376 | 181 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 339 requests |
| zipf/facet concept + text filter | pass: total 2501; 5 of 5 buckets (top 514, missing 0) | 144584 | 1786 | 34 / 556 | 1808 | 72 / 2976 | 58 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 72 requests |
| zipf/facet model + text filter | pass: total 62645; 1 of 1 buckets (top 62645, missing 0) | 144584 | 1780 | 34 / 556 | 1670 | 68 / 3872 | 84 | 0 / 0.0 | 68 requests |
| aat/facet concept roll-up (material) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1545 | 1591 | 27 / 39 | 543 | 9 / 478 | 217 | 0 / 0.0 |  |
| aat/facet concept own-values (material) | pass: total 2000; 20 of 3540 buckets (top 2, missing 0) | 1545 | 1627 | 27 / 39 | 436 | 11 / 558 | 14 | 0 / 0.0 |  |
| aat/facet concept roll-up (colour) | pass: total 2000; 594 of 594 buckets (top 1333, missing 667) | 1545 | 1631 | 27 / 39 | 383 | 9 / 478 | 31 | 0 / 0.0 |  |
| aat/labels of one concept | pass: 6 rows; languages en; kinds alt, note, pref | 1545 | 1584 | 27 / 39 | 92 | 3 / 336 | 4.8 | 0 / 0.0 |  |
| aat/search refused (no text index) | pass: refused by both | 1545 | 1681 | 27 / 39 | 0.5 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat/text-stats (no index) | pass: index false; docs 0; 0 fields; gaps [{"layer":0,"store":"aa700000-0000-4000-8000-000000000001"}] | 1545 | 1610 | 27 / 39 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat+synonyms/labels, preferred label replaced by the overlay | pass: 6 rows; languages en; kinds alt, note, pref | 1556 | 1745 | 30 / 50 | 107 | 3 / 336 | 12 | 0 / 0.0 |  |
| aat+synonyms/labels, hidden label added by the overlay | pass: 12 rows; languages en; kinds alt, hidden, note, pref | 1556 | 1706 | 30 / 50 | 109 | 3 / 336 | 15 | 0 / 0.0 |  |
| aat+synonyms/facet concept roll-up (2 layers) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1556 | 1743 | 30 / 50 | 566 | 9 / 478 | 201 | 0 / 0.0 |  |
| mixed/text-stats | pass: index true; docs 20040; 2 fields; gaps [] | 8581 | 2684 | 59 / 156 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 10.007579 | 8581 | 2659 | 59 / 156 | 117 | 4 / 434 | 17 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.50291 | 8581 | 2653 | 59 / 156 | 152 | 4 / 226 | 16 | 0 / 0.0 |  |
| mixed/search overlay-only term | pass: 0 hits, same order, max score difference 0 | 8581 | 2938 | 59 / 156 | 89 | 1 / 16 | 8.0 | 0 / 0.0 |  |
| mixed/facet concept roll-up | pass: total 20000; 8 of 8 buckets (top 6818, missing 1819) | 8581 | 3013 | 59 / 156 | 1592 | 34 / 688 | 67 | 0 / 0.0 |  |
| mixed/facet concept own-values | pass: total 20000; 8 of 8 buckets (top 2273, missing 1819) | 8581 | 3417 | 59 / 156 | 1497 | 34 / 688 | 36 | 0 / 0.0 |  |
| mixed/facet concept roll-up under Medieval | pass: total 20000; 3 of 3 buckets (top 6817, missing 1819) | 8581 | 3340 | 59 / 156 | 1545 | 34 / 688 | 75 | 0 / 0.0 |  |
| mixed/facet ordered (date boundaries) | pass: total 20000; 5 of 5 buckets (top 3685, missing 2858); keys -390809,-281237,-171664,-62091 | 8581 | 3365 | 59 / 156 | 1561 | 36 / 768 | 38 | 0 / 0.0 |  |
| mixed/facet link (parish, top 10) | pass: total 20000; 10 of 32 buckets (top 4038, missing 4000) | 8581 | 3273 | 59 / 156 | 1544 | 36 / 720 | 25 | 0 / 0.0 |  |
| mixed/facet model | pass: total 20000; 1 of 1 buckets (top 20000, missing 0) | 8581 | 2700 | 59 / 156 | 1355 | 32 / 628 | 27 | 0 / 0.0 |  |
| mixed/facet concept roll-up + text filter | pass: total 2309; 8 of 8 buckets (top 788, missing 209) | 8581 | 2769 | 59 / 156 | 338 | 9 / 528 | 21 | 0 / 0.0 |  |
| mixed/4 facets + text AND concept filter, one request | pass: total 786; 5 of 5 buckets (top 124, missing 115); 3 of 3 buckets (top 786, missing 0); 5 of 6 buckets (top 144, missing 155); 1 of 1 buckets (top 786, missing 0); keys -390809,-281237,-171664,-62091 | 8581 | 2741 | 59 / 156 | 748 | 22 / 804 | 56 | 0 / 0.0 |  |
| mixed/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8581 | 2795 | 59 / 156 | 41 | 0 / 0.0 | 3.4 | 0 / 0.0 |  |
| mixed+overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 8702 | 3748 | 86 / 207 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 8702 | 3838 | 86 / 207 | 201 | 5 / 450 | 38 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 8702 | 4431 | 86 / 207 | 238 | 5 / 242 | 38 | 0 / 0.0 |  |
| mixed+overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 8702 | 4455 | 86 / 207 | 172 | 2 / 32 | 29 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 8702 | 4127 | 86 / 207 | 1687 | 35 / 704 | 102 | 0 / 0.0 |  |
| mixed+overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 8702 | 4343 | 86 / 207 | 1649 | 35 / 704 | 63 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 8702 | 3643 | 86 / 207 | 1544 | 35 / 704 | 63 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 8702 | 3556 | 86 / 207 | 1613 | 38 / 800 | 52 | 0 / 0.0 |  |
| mixed+overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 8702 | 3576 | 86 / 207 | 1647 | 37 / 736 | 49 | 0 / 0.0 |  |
| mixed+overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 8702 | 3559 | 86 / 207 | 1503 | 33 / 644 | 56 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 8702 | 3537 | 86 / 207 | 373 | 10 / 544 | 30 | 0 / 0.0 |  |
| mixed+overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 8702 | 3593 | 86 / 207 | 930 | 24 / 836 | 123 | 0 / 0.0 |  |
| mixed+overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8702 | 4256 | 86 / 207 | 101 | 0 / 0.0 | 13 | 0 / 0.0 |  |
| mixed/search field=notes (not indexed): refused | pass: refused by both | 8581 | 3001 | 59 / 156 | 0.5 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search fields=title+notes (notes not indexed): answered, gap reported | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 2.501907; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8581 | 3441 | 59 / 156 | 168 | 4 / 352 | 30 | 0 / 0.0 |  |
| mixed/ids text filter on notes (not indexed): refused | pass: refused by both | 8581 | 3108 | 59 / 156 | 0.6 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/facet + NOT text filter on notes (not indexed): refused | pass: refused by both | 8581 | 2981 | 59 / 156 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search field=nonesuch (no such field): its own error | pass: refused by both | 8581 | 3041 | 59 / 156 | 0.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+notes overlay/search field=notes: overlay answers, base is a gap | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000001518 @ 6.427278; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8707 | 3662 | 86 / 213 | 101 | 1 / 16 | 12 | 0 / 0.0 |  |
| zipf/search field=body (store written before rm.text.fields) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002f48f @ 7.906268 | 144584 | 1863 | 34 / 556 | 397 | 11 / 560 | 27 | 0 / 0.0 |  |
| zipf/search field=descriptor description (no value anywhere; old store): no hits, not refused | pass: 0 hits, same order, max score difference 0 | 144584 | 1787 | 34 / 556 | 341 | 9 / 240 | 21 | 0 / 0.0 |  |
| mixed+unindexed overlay/text-stats (gaps) | pass: index true; docs 20040; 2 fields; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3343 | 83 / 202 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+unindexed overlay/search 2 terms (gaps) | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.054975; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3311 | 83 / 202 | 162 | 5 / 450 | 19 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 443 ids | 8581 | 2634 | 59 / 156 | 161 | 4 / 112 | 6.7 | 0 / 0.0 |  |
| mixed/date in one year (1450) | pass: 310 ids | 8581 | 2623 | 59 / 156 | 121 | 3 / 96 | 7.1 | 0 / 0.0 |  |
| mixed/date range before every closed value (0300 to 0400: only open starts match) | pass: 444 ids | 8581 | 2660 | 59 / 156 | 69 | 1 / 16 | 6.5 | 0 / 0.0 |  |
| mixed/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8581 | 2650 | 59 / 156 | 72 | 1 / 16 | 5.0 | 0 / 0.0 |  |
| mixed/date range, an interval as the endpoint (1000/1100) | pass: 1598 ids | 8581 | 2687 | 59 / 156 | 189 | 4 / 112 | 13 | 0 / 0.0 |  |
| mixed/date before 0700 (wholly before; no open end) | pass: 1200 ids | 8581 | 3113 | 59 / 156 | 139 | 3 / 96 | 7.1 | 0 / 0.0 |  |
| mixed/date after 1900 (wholly after; no open start) | pass: 1156 ids | 8581 | 3082 | 59 / 156 | 120 | 2 / 32 | 5.9 | 0 / 0.0 |  |
| mixed/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20000; 14 of 14 buckets (top 1777, missing 2312); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8581 | 3026 | 59 / 156 | 1501 | 35 / 752 | 35 | 0 / 0.0 |  |
| mixed/facet ordered (dated, quarter centuries) + date filter | pass: total 6818; 6 of 6 buckets (top 1939, missing 800); keys -354285,-345154,-336023,-326892,-317761 | 8581 | 2975 | 59 / 156 | 313 | 11 / 416 | 18 | 0 / 0.0 |  |
| mixed+overlay/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 445 ids | 8702 | 3468 | 86 / 207 | 278 | 6 / 144 | 19 | 0 / 0.0 |  |
| mixed+overlay/date in one year (1450) | pass: 310 ids | 8702 | 3579 | 86 / 207 | 221 | 5 / 128 | 13 | 0 / 0.0 |  |
| mixed+overlay/date range before every closed value (0300 to 0400: only open starts match) | pass: 446 ids | 8702 | 3472 | 86 / 207 | 176 | 3 / 48 | 12 | 0 / 0.0 |  |
| mixed+overlay/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8702 | 3487 | 86 / 207 | 176 | 3 / 48 | 10 | 0 / 0.0 |  |
| mixed+overlay/date range, an interval as the endpoint (1000/1100) | pass: 1602 ids | 8702 | 3435 | 86 / 207 | 263 | 6 / 144 | 17 | 0 / 0.0 |  |
| mixed+overlay/date before 0700 (wholly before; no open end) | pass: 1116 ids | 8702 | 3387 | 86 / 207 | 212 | 5 / 128 | 8.2 | 0 / 0.0 |  |
| mixed+overlay/date after 1900 (wholly after; no open start) | pass: 1158 ids | 8702 | 3532 | 86 / 207 | 214 | 4 / 64 | 9.2 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20050; 14 of 14 buckets (top 1694, missing 2318); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8702 | 3447 | 86 / 207 | 1562 | 37 / 784 | 52 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated, quarter centuries) + date filter | pass: total 6881; 6 of 6 buckets (top 1944, missing 804); keys -354285,-345154,-336023,-326892,-317761 | 8702 | 3477 | 86 / 207 | 437 | 13 / 448 | 40 | 0 / 0.0 |  |
| mixed+contributing overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 8702 | 3549 | 86 / 207 | 0.0 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+contributing overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 8702 | 3550 | 86 / 207 | 294 | 7 / 478 | 75 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 8702 | 3809 | 86 / 207 | 258 | 6 / 287 | 30 | 0 / 0.0 |  |
| mixed+contributing overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 8702 | 3846 | 86 / 207 | 182 | 3 / 78 | 20 | 0 / 0.0 |  |
| mixed+contributing overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 8702 | 4011 | 86 / 207 | 571 | 16 / 5239 | 73 | 0 / 0.0 | read in full: mixed-base/tiles_b1000000-0000-4000-8000-0000000000a0.parquet, mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 8702 | 3433 | 86 / 207 | 509 | 16 / 5239 | 55 | 0 / 0.0 | read in full: mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet, mixed-base/tiles_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 8702 | 3446 | 86 / 207 | 532 | 16 / 5239 | 68 | 0 / 0.0 | read in full: mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet, mixed-base/tiles_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 8702 | 3506 | 86 / 207 | 503 | 19 / 6313 | 62 | 0 / 0.0 | read in full: mixed-base/ordered_b1000000-0000-4000-8000-0000000000a0.parquet, mixed-base/tiles_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 8702 | 3441 | 86 / 207 | 483 | 16 / 5312 | 57 | 0 / 0.0 | read in full: mixed-base/edges_b1000000-0000-4000-8000-0000000000a0.parquet, mixed-base/tiles_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 8702 | 3553 | 86 / 207 | 430 | 11 / 4603 | 57 | 0 / 0.0 | read in full: mixed-base/tiles_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 8702 | 3576 | 86 / 207 | 452 | 14 / 1165 | 64 | 0 / 0.0 | read in full: mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 8702 | 3492 | 86 / 207 | 893 | 34 / 3659 | 88 | 0 / 0.0 | read in full: mixed-base/ordered_b1000000-0000-4000-8000-0000000000a0.parquet, mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet, mixed-base/edges_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8702 | 3534 | 86 / 207 | 42 | 0 / 0.0 | 8.2 | 0 / 0.0 |  |
| mixed+contributing overlay/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 445 ids | 8702 | 3514 | 86 / 207 | 330 | 9 / 510 | 22 | 0 / 0.0 |  |
| mixed+contributing overlay/date in one year (1450) | pass: 310 ids | 8702 | 3531 | 86 / 207 | 306 | 7 / 207 | 34 | 0 / 0.0 |  |
| mixed+contributing overlay/date range before every closed value (0300 to 0400: only open starts match) | pass: 446 ids | 8702 | 3774 | 86 / 207 | 234 | 5 / 158 | 23 | 0 / 0.0 |  |
| mixed+contributing overlay/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8702 | 3750 | 86 / 207 | 234 | 5 / 158 | 20 | 0 / 0.0 |  |
| mixed+contributing overlay/date range, an interval as the endpoint (1000/1100) | pass: 1602 ids | 8702 | 3669 | 86 / 207 | 337 | 9 / 510 | 31 | 0 / 0.0 |  |
| mixed+contributing overlay/date before 0700 (wholly before; no open end) | pass: 1116 ids | 8702 | 3703 | 86 / 207 | 276 | 7 / 430 | 16 | 0 / 0.0 |  |
| mixed+contributing overlay/date after 1900 (wholly after; no open start) | pass: 1158 ids | 8702 | 3665 | 86 / 207 | 267 | 6 / 174 | 12 | 0 / 0.0 |  |
| mixed+contributing overlay/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20050; 14 of 14 buckets (top 1694, missing 2318); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8702 | 3434 | 86 / 207 | 575 | 18 / 5289 | 58 | 0 / 0.0 | read in full: mixed-base/tiles_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+contributing overlay/facet ordered (dated, quarter centuries) + date filter | pass: total 6881; 6 of 6 buckets (top 1944, missing 804); keys -354285,-345154,-336023,-326892,-317761 | 8702 | 3377 | 86 / 207 | 580 | 20 / 1615 | 44 | 0 / 0.0 | read in full: mixed-base/concepts_b1000000-0000-4000-8000-0000000000a0.parquet |
