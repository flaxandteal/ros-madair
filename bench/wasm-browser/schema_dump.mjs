#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// What a head's Parquet files are: columns, rows, row groups, writer, Bloom
// filters and footer keys, as JSON. Run it on two heads and diff the output to
// see what changed between two emitters.
//
//   node schema_dump.mjs --tools <node_modules with @duckdb/node-api> <head dir>
//
// Graph ids in file names are replaced by <gid>; a head's second and later
// models are skipped (their files have the first's shape).

import { createRequire } from 'node:module';
import fs from 'node:fs';
import path from 'node:path';

const at = process.argv.indexOf('--tools');
const dir = process.argv.filter((a, i) => i > 1 && i !== at && i !== at + 1)[0];
if (at < 0 || !dir) { console.error('usage: schema_dump.mjs --tools <node_modules> <head dir>'); process.exit(2); }
const { DuckDBInstance } = createRequire(path.join(path.resolve(process.argv[at + 1]), 'x.js'))('@duckdb/node-api');
const conn = await (await DuckDBInstance.create(':memory:')).connect();
const rows = async sql => (await conn.runAndReadAll(sql)).getRowObjectsJson();
const out = {};
for (const f of fs.readdirSync(dir).filter(f => f.endsWith('.parquet')).sort()) {
  const name = f.replace(/_[0-9a-f]{8}-[0-9a-f-]{27}/, '_<gid>');
  if (out[name]) continue;
  const p = path.join(dir, f).replace(/'/g, "''");
  const columns = (await rows(`DESCRIBE SELECT * FROM read_parquet('${p}')`)).map(r => `${r.column_name} ${r.column_type}`);
  const [meta] = await rows(`SELECT created_by, num_rows, num_row_groups FROM parquet_file_metadata('${p}')`);
  const [bloom] = await rows(`SELECT count(*) FILTER (WHERE bloom_filter_offset IS NOT NULL) AS filters,
    coalesce(sum(bloom_filter_length), 0) AS bytes FROM parquet_metadata('${p}')`);
  const footer_keys = (await rows(`SELECT decode(key) AS k FROM parquet_kv_metadata('${p}')`)).map(r => r.k);
  out[name] = { bytes: fs.statSync(path.join(dir, f)).size, columns, writer: meta.created_by, rows: Number(meta.num_rows),
    row_groups: Number(meta.num_row_groups), bloom_filters: Number(bloom.filters), bloom_bytes: Number(bloom.bytes), footer_keys };
}
console.log(JSON.stringify(out, null, 1));
