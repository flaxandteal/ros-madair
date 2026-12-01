# Browser harness results: facet-default-tiles

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.33.1-dev57.0 = DuckDB v1.5.4; `duckdb-eh.wasm` 35072 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1924 KiB; tokeniser `rm-fold-1`
- unfiltered facets take their base set from `tiles` (`entry_universe = false`, the override)
- HTTP: `forceFullHTTPReads: false` (range reads); files named to DuckDB by registered name (`registerFileURL`, HTTP); Parquet metadata cache: on; extensions fetched this run: none
- 78 of 78 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/text-stats | pass: index true; docs 250000; 3 fields; gaps [] | 144564 | 2187 | 34 / 547 | 1.2 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| zipf/search rare (1 term) | pass: 3 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000008be0 @ 8.667354 | 144564 | 1949 | 34 / 547 | 122 | 3 / 336 | 33 | 0 / 0.0 |  |
| zipf/search medium (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002abc3 @ 13.224066 | 144564 | 2127 | 34 / 547 | 315 | 8 / 416 | 35 | 0 / 0.0 |  |
| zipf/search common (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000383a5 @ 5.802403 | 144564 | 2163 | 34 / 547 | 209 | 4 / 1360 | 90 | 0 / 0.0 |  |
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144564 | 1789 | 34 / 547 | 409 | 12 / 1776 | 58 | 0 / 0.0 |  |
| zipf/search 3 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.616484 | 144564 | 1743 | 34 / 547 | 646 | 17 / 7232 | 185 | 0 / 0.0 |  |
| zipf/search prefix (as-you-type) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000039494 @ 14.69074 | 144564 | 1770 | 34 / 547 | 425 | 12 / 1776 | 66 | 0 / 0.0 |  |
| zipf/search field=title | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000032fc5 @ 5.731984 | 144564 | 1811 | 34 / 547 | 205 | 8 / 1520 | 32 | 0 / 0.0 |  |
| zipf/search field=descriptor name | pass: 8 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000310b9 @ 10.475329 | 144564 | 1780 | 34 / 547 | 515 | 18 / 2016 | 45 | 0 / 0.0 |  |
| zipf/search with concept filter | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000075b7 @ 11.576397 | 144564 | 1792 | 34 / 547 | 713 | 23 / 992 | 45 | 0 / 0.0 |  |
| zipf/ids text filter | pass: 2501 ids | 144564 | 1763 | 34 / 547 | 352 | 9 / 432 | 19 | 0 / 0.0 |  |
| zipf/ids text AND concept | pass: 509 ids | 144564 | 1836 | 34 / 547 | 727 | 24 / 1008 | 31 | 0 / 0.0 |  |
| zipf/facet concept own-values, all docs | pass: total 250000; 5 of 5 buckets (top 50000, missing 0) | 144564 | 1822 | 34 / 547 | 9886 | 339 / 11376 | 215 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 339 requests |
| zipf/facet concept + text filter | pass: total 2501; 5 of 5 buckets (top 514, missing 0) | 144564 | 1970 | 34 / 547 | 1862 | 71 / 2912 | 67 | 0 / 0.0 | read in full: zipf/concepts_9d000000-0000-4000-8000-000000000000.parquet; 71 requests |
| zipf/facet model + text filter | pass: total 62645; 1 of 1 buckets (top 62645, missing 0) | 144564 | 1882 | 34 / 547 | 1772 | 68 / 3872 | 82 | 0 / 0.0 | 68 requests |
| aat/facet concept roll-up (material) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1545 | 2167 | 27 / 39 | 819 | 9 / 478 | 326 | 0 / 0.0 |  |
| aat/facet concept own-values (material) | pass: total 2000; 20 of 3540 buckets (top 2, missing 0) | 1545 | 2194 | 27 / 39 | 473 | 11 / 558 | 23 | 0 / 0.0 |  |
| aat/facet concept roll-up (colour) | pass: total 2000; 594 of 594 buckets (top 1333, missing 667) | 1545 | 1827 | 27 / 39 | 384 | 9 / 478 | 37 | 0 / 0.0 |  |
| aat/labels of one concept | pass: 6 rows; languages en; kinds alt, note, pref | 1545 | 1937 | 27 / 39 | 100 | 3 / 336 | 7.1 | 0 / 0.0 |  |
| aat/search refused (no text index) | pass: refused by both | 1545 | 1791 | 27 / 39 | 0.5 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat/text-stats (no index) | pass: index false; docs 0; 0 fields; gaps [{"layer":0,"store":"aa700000-0000-4000-8000-000000000001"}] | 1545 | 1732 | 27 / 39 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| aat+synonyms/labels, preferred label replaced by the overlay | pass: 6 rows; languages en; kinds alt, note, pref | 1556 | 2005 | 30 / 50 | 116 | 3 / 336 | 13 | 0 / 0.0 |  |
| aat+synonyms/labels, hidden label added by the overlay | pass: 12 rows; languages en; kinds alt, hidden, note, pref | 1556 | 1915 | 30 / 50 | 132 | 3 / 336 | 16 | 0 / 0.0 |  |
| aat+synonyms/facet concept roll-up (2 layers) | pass: total 2000; 20 of 4015 buckets (top 2000, missing 0) | 1556 | 1977 | 30 / 50 | 540 | 9 / 478 | 196 | 0 / 0.0 |  |
| mixed/text-stats | pass: index true; docs 20040; 2 fields; gaps [] | 8580 | 2779 | 59 / 155 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 10.007579 | 8580 | 2701 | 59 / 155 | 125 | 4 / 434 | 16 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.50291 | 8580 | 2675 | 59 / 155 | 166 | 4 / 226 | 12 | 0 / 0.0 |  |
| mixed/search overlay-only term | pass: 0 hits, same order, max score difference 0 | 8580 | 2681 | 59 / 155 | 105 | 1 / 16 | 11 | 0 / 0.0 |  |
| mixed/facet concept roll-up | pass: total 20000; 8 of 8 buckets (top 6818, missing 1819) | 8580 | 2910 | 59 / 155 | 1442 | 34 / 688 | 34 | 0 / 0.0 |  |
| mixed/facet concept own-values | pass: total 20000; 8 of 8 buckets (top 2273, missing 1819) | 8580 | 2942 | 59 / 155 | 1600 | 34 / 688 | 50 | 0 / 0.0 |  |
| mixed/facet concept roll-up under Medieval | pass: total 20000; 3 of 3 buckets (top 6817, missing 1819) | 8580 | 4101 | 59 / 155 | 1596 | 34 / 688 | 58 | 0 / 0.0 |  |
| mixed/facet ordered (date boundaries) | pass: total 20000; 5 of 5 buckets (top 3685, missing 2858); keys -390809,-281237,-171664,-62091 | 8580 | 3400 | 59 / 155 | 1581 | 36 / 768 | 44 | 0 / 0.0 |  |
| mixed/facet link (parish, top 10) | pass: total 20000; 10 of 32 buckets (top 4038, missing 4000) | 8580 | 4293 | 59 / 155 | 1545 | 36 / 720 | 23 | 0 / 0.0 |  |
| mixed/facet model | pass: total 20000; 1 of 1 buckets (top 20000, missing 0) | 8580 | 2693 | 59 / 155 | 1427 | 32 / 628 | 42 | 0 / 0.0 |  |
| mixed/facet concept roll-up + text filter | pass: total 2309; 8 of 8 buckets (top 788, missing 209) | 8580 | 2690 | 59 / 155 | 298 | 9 / 528 | 27 | 0 / 0.0 |  |
| mixed/4 facets + text AND concept filter, one request | pass: total 786; 5 of 5 buckets (top 124, missing 115); 3 of 3 buckets (top 786, missing 0); 5 of 6 buckets (top 144, missing 155); 1 of 1 buckets (top 786, missing 0); keys -390809,-281237,-171664,-62091 | 8580 | 3100 | 59 / 155 | 759 | 22 / 804 | 49 | 0 / 0.0 |  |
| mixed/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8580 | 3274 | 59 / 155 | 50 | 0 / 0.0 | 4.6 | 0 / 0.0 |  |
| mixed+overlay/text-stats | pass: index true; docs 20290; 2 fields; gaps [] | 8701 | 4104 | 86 / 207 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 8701 | 3831 | 86 / 207 | 169 | 5 / 450 | 56 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed+overlay/search field=title, model | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000000f @ 2.509015 | 8701 | 3850 | 86 / 207 | 206 | 5 / 242 | 21 | 0 / 0.0 |  |
| mixed+overlay/search overlay-only term | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 8.8024 | 8701 | 3737 | 86 / 207 | 140 | 2 / 32 | 16 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up | pass: total 20050; 8 of 8 buckets (top 6881, missing 1823) | 8701 | 4413 | 86 / 207 | 1572 | 35 / 704 | 58 | 0 / 0.0 |  |
| mixed+overlay/facet concept own-values | pass: total 20050; 8 of 8 buckets (top 2324, missing 1823) | 8701 | 3625 | 86 / 207 | 1765 | 35 / 704 | 84 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up under Medieval | pass: total 20050; 3 of 3 buckets (top 6790, missing 1823) | 8701 | 4118 | 86 / 207 | 1537 | 35 / 704 | 64 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (date boundaries) | pass: total 20050; 5 of 5 buckets (top 3694, missing 2865); keys -390809,-281237,-171664,-62091 | 8701 | 3729 | 86 / 207 | 1634 | 38 / 800 | 79 | 0 / 0.0 |  |
| mixed+overlay/facet link (parish, top 10) | pass: total 20050; 10 of 33 buckets (top 4048, missing 4010) | 8701 | 3880 | 86 / 207 | 1589 | 37 / 736 | 49 | 0 / 0.0 |  |
| mixed+overlay/facet model | pass: total 20050; 1 of 1 buckets (top 20050, missing 0) | 8701 | 3570 | 86 / 207 | 1502 | 33 / 644 | 55 | 0 / 0.0 |  |
| mixed+overlay/facet concept roll-up + text filter | pass: total 2300; 8 of 8 buckets (top 789, missing 207) | 8701 | 3721 | 86 / 207 | 368 | 10 / 544 | 46 | 0 / 0.0 |  |
| mixed+overlay/4 facets + text AND concept filter, one request | pass: total 789; 5 of 5 buckets (top 122, missing 115); 3 of 3 buckets (top 789, missing 0); 5 of 6 buckets (top 144, missing 157); 1 of 1 buckets (top 789, missing 0); keys -390809,-281237,-171664,-62091 | 8701 | 3717 | 86 / 207 | 848 | 24 / 836 | 72 | 0 / 0.0 |  |
| mixed+overlay/labels in two languages | pass: 3 rows; languages en, ga; kinds alt, pref | 8701 | 3881 | 86 / 207 | 52 | 0 / 0.0 | 9.1 | 0 / 0.0 |  |
| mixed/search field=notes (not indexed): refused | pass: refused by both | 8580 | 2901 | 59 / 155 | 0.4 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search fields=title+notes (notes not indexed): answered, gap reported | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 2.501907; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8580 | 2979 | 59 / 155 | 211 | 4 / 352 | 32 | 0 / 0.0 |  |
| mixed/ids text filter on notes (not indexed): refused | pass: refused by both | 8580 | 3371 | 59 / 155 | 0.7 | 0 / 0.0 | 0.1 | 0 / 0.0 |  |
| mixed/facet + NOT text filter on notes (not indexed): refused | pass: refused by both | 8580 | 3294 | 59 / 155 | 0.3 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed/search field=nonesuch (no such field): its own error | pass: refused by both | 8580 | 3687 | 59 / 155 | 0.3 | 0 / 0.0 | 0.1 | 0 / 0.0 |  |
| mixed+notes overlay/search field=notes: overlay answers, base is a gap | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000001518 @ 6.427278; field gaps [{"field":"notes","layer":0,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8707 | 4263 | 86 / 212 | 133 | 1 / 16 | 21 | 0 / 0.0 |  |
| zipf/search field=body (store written before rm.text.fields) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002f48f @ 7.906268 | 144564 | 2482 | 34 / 547 | 440 | 10 / 496 | 44 | 0 / 0.0 |  |
| zipf/search field=descriptor description (no value anywhere; old store): no hits, not refused | pass: 0 hits, same order, max score difference 0 | 144564 | 2434 | 34 / 547 | 337 | 8 / 176 | 23 | 0 / 0.0 |  |
| mixed+unindexed overlay/text-stats (gaps) | pass: index true; docs 20040; 2 fields; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3785 | 83 / 201 | 0.1 | 0 / 0.0 | 0.0 | 0 / 0.0 |  |
| mixed+unindexed overlay/search 2 terms (gaps) | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.054975; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 8696 | 3527 | 83 / 201 | 141 | 5 / 450 | 21 | 0 / 0.0 | read in full: mixed-base/text_b1000000-0000-4000-8000-0000000000a0.parquet |
| mixed/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 443 ids | 8580 | 2645 | 59 / 155 | 166 | 4 / 112 | 8.9 | 0 / 0.0 |  |
| mixed/date in one year (1450) | pass: 310 ids | 8580 | 2693 | 59 / 155 | 126 | 3 / 96 | 8.5 | 0 / 0.0 |  |
| mixed/date range before every closed value (0300 to 0400: only open starts match) | pass: 444 ids | 8580 | 2768 | 59 / 155 | 82 | 1 / 16 | 7.0 | 0 / 0.0 |  |
| mixed/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8580 | 2793 | 59 / 155 | 79 | 1 / 16 | 7.1 | 0 / 0.0 |  |
| mixed/date range, an interval as the endpoint (1000/1100) | pass: 1598 ids | 8580 | 2735 | 59 / 155 | 185 | 4 / 112 | 11 | 0 / 0.0 |  |
| mixed/date before 0700 (wholly before; no open end) | pass: 1200 ids | 8580 | 2804 | 59 / 155 | 126 | 3 / 96 | 8.4 | 0 / 0.0 |  |
| mixed/date after 1900 (wholly after; no open start) | pass: 1156 ids | 8580 | 2872 | 59 / 155 | 151 | 2 / 32 | 8.8 | 0 / 0.0 |  |
| mixed/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20000; 14 of 14 buckets (top 1777, missing 2312); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8580 | 3371 | 59 / 155 | 1524 | 35 / 752 | 41 | 0 / 0.0 |  |
| mixed/facet ordered (dated, quarter centuries) + date filter | pass: total 6818; 6 of 6 buckets (top 1939, missing 800); keys -354285,-345154,-336023,-326892,-317761 | 8580 | 3115 | 59 / 155 | 391 | 11 / 416 | 32 | 0 / 0.0 |  |
| mixed+overlay/date range, overlap (March to June 1200: years, seasons and intervals that cover it) | pass: 445 ids | 8701 | 4208 | 86 / 207 | 299 | 6 / 144 | 30 | 0 / 0.0 |  |
| mixed+overlay/date in one year (1450) | pass: 310 ids | 8701 | 4073 | 86 / 207 | 262 | 5 / 128 | 22 | 0 / 0.0 |  |
| mixed+overlay/date range before every closed value (0300 to 0400: only open starts match) | pass: 446 ids | 8701 | 4065 | 86 / 207 | 195 | 3 / 48 | 17 | 0 / 0.0 |  |
| mixed+overlay/date range after every closed value (2100: only open ends match) | pass: 223 ids | 8701 | 3481 | 86 / 207 | 179 | 3 / 48 | 12 | 0 / 0.0 |  |
| mixed+overlay/date range, an interval as the endpoint (1000/1100) | pass: 1602 ids | 8701 | 3559 | 86 / 207 | 298 | 6 / 144 | 18 | 0 / 0.0 |  |
| mixed+overlay/date before 0700 (wholly before; no open end) | pass: 1116 ids | 8701 | 3558 | 86 / 207 | 220 | 5 / 128 | 10 | 0 / 0.0 |  |
| mixed+overlay/date after 1900 (wholly after; no open start) | pass: 1158 ids | 8701 | 3594 | 86 / 207 | 219 | 4 / 64 | 13 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated by century: a value counts in every bucket it overlaps) | pass: total 20050; 14 of 14 buckets (top 1694, missing 2318); keys -463858,-427334,-390809,-354285,-317761,-281237,-244712,-208188,-171664,-135140,-98615,-62091,-25567 | 8701 | 3542 | 86 / 207 | 1616 | 37 / 784 | 67 | 0 / 0.0 |  |
| mixed+overlay/facet ordered (dated, quarter centuries) + date filter | pass: total 6881; 6 of 6 buckets (top 1944, missing 804); keys -354285,-345154,-336023,-326892,-317761 | 8701 | 3548 | 86 / 207 | 472 | 13 / 448 | 57 | 0 / 0.0 |  |
