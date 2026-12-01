# Browser harness results: chromium-duckdb-1.5.4-urls

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.33.1-dev57.0 = DuckDB v1.5.4; `duckdb-eh.wasm` 35072 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1862 KiB; tokeniser `rm-fold-1`
- HTTP: `forceFullHTTPReads: false` (range reads); files named to DuckDB by URL; Parquet metadata cache: on; extensions fetched this run: none
- 9 of 9 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/search rare (1 term) | pass: 3 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000008be0 @ 8.667354 | 144564 | 2045 | 43 / 547 | 120 | 4 / 336 | 22 | 3 / 0.0 |  |
| zipf/search medium (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-00000002abc3 @ 13.224066 | 144564 | 1801 | 43 / 547 | 314 | 9 / 416 | 30 | 3 / 0.0 |  |
| zipf/search common (1 term) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000383a5 @ 5.802403 | 144564 | 1865 | 43 / 547 | 178 | 5 / 1360 | 56 | 3 / 0.0 |  |
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144564 | 1678 | 43 / 547 | 441 | 14 / 1776 | 58 | 6 / 0.0 |  |
| zipf/search 3 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.616484 | 144564 | 1653 | 43 / 547 | 651 | 20 / 7232 | 183 | 9 / 0.0 |  |
| zipf/search prefix (as-you-type) | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000039494 @ 14.69074 | 144564 | 1771 | 43 / 547 | 414 | 14 / 1776 | 69 | 6 / 0.0 |  |
| zipf/search field=title | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000032fc5 @ 5.731984 | 144564 | 1728 | 43 / 547 | 241 | 9 / 1520 | 31 | 3 / 0.0 |  |
| zipf/search field=descriptor name | pass: 8 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000310b9 @ 10.475329 | 144564 | 1734 | 43 / 547 | 555 | 20 / 2016 | 43 | 6 / 0.0 |  |
| zipf/search with concept filter | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-0000000075b7 @ 11.576397 | 144564 | 1746 | 43 / 547 | 679 | 25 / 992 | 38 | 6 / 0.0 |  |
