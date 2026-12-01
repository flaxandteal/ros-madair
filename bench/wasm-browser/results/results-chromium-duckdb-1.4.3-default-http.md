# Browser harness results: chromium-duckdb-1.4.3-default-http

- chromium 156.0.8078.4 (Playwright 1.64.0), headless
- duckdb-wasm 1.32.0 = DuckDB v1.4.3; `duckdb-eh.wasm` 33440 KiB
- ros-madair wasm package 0.1.0-alpha.34, `ros_madair_wasm_bg.wasm` 1862 KiB; tokeniser `rm-fold-1`
- HTTP: duckdb-wasm's defaults; files named to DuckDB by registered name (`registerFileURL`, HTTP); Parquet metadata cache: on; extensions fetched this run: none
- 4 of 4 cases agree with the native reader

Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads' files only, from the server log.

| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |
|---|---|--:|--:|--:|--:|--:|--:|--:|---|
| zipf/search 2 terms | pass: 20 hits, same order, max score difference 0; top 9d100000-0000-4000-8000-000000037a40 @ 13.490399 | 144564 | 1122 | 8 / 144562 | 275 | 0 / 0.0 | 51 | 0 / 0.0 |  |
| mixed/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-000000000000 @ 10.007579 | 7150 | 1192 | 18 / 7147 | 60 | 0 / 0.0 | 13 | 0 / 0.0 |  |
| mixed+overlay/search 2 terms | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.067043 | 7252 | 1597 | 27 / 7243 | 75 | 0 / 0.0 | 20 | 0 / 0.0 |  |
| mixed+unindexed overlay/search 2 terms (gaps) | pass: 20 hits, same order, max score difference 0; top b1100000-0000-4000-8000-00000000004e @ 10.054975; gaps [{"layer":1,"store":"b1000000-0000-4000-8000-0000000000a0"}] | 7246 | 1569 | 26 / 7237 | 74 | 0 / 0.0 | 20 | 0 / 0.0 |  |
