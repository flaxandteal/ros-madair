#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# The build as run on this machine: the paths are arguments, nothing is installed.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
: "${DATA:?rm-bench-data}" "${TOOLS:?node_modules with esbuild, playwright, @duckdb/node-api}" "${DUCKDB_WASM:?@duckdb/duckdb-wasm 1.33.1-dev57.0}" "${ALIZARIN:?alizarin npm package 2.0.0-alpha.153, unpacked}"
python3 "$here/build_site.py" --src "$DATA/blind-rerun/world/input" --data "$DATA/irish-blind" \
  --emit "${EMIT:-$here/../../../../target/release/ros-madair-emit}" --tools "$TOOLS" --duckdb-wasm "$DUCKDB_WASM" \
  --alizarin "$ALIZARIN" --parquet-ext "${PARQUET_EXT:-$DATA/wasm-browser/site/ext/v1.5.4/wasm_eh/parquet.duckdb_extension.wasm}" "$@"
