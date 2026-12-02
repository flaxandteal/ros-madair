#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Absence scan of a head's DECODED Parquet rows (a byte grep cannot see into a
// compressed page): every value of every column of every file, as text.
//   node scan_absence.mjs <node_modules with @duckdb/node-api> <head dir> '{"phrases": […], "ids": […]}'
// Prints {"files", "values", "hits": [{file, column, term}]}.
import { createRequire } from 'node:module';
import fs from 'node:fs';
import path from 'node:path';
const [tools, dir, termsJson] = process.argv.slice(2);
const { phrases, ids } = JSON.parse(termsJson);
const { DuckDBInstance } = createRequire(path.join(path.resolve(tools), 'x.js'))('@duckdb/node-api');
const conn = await (await DuckDBInstance.create(':memory:')).connect();
const esc = s => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
const res = phrases.map(p => [p, new RegExp(`(?<![\\p{L}\\p{N}_])${esc(p)}(?![\\p{L}\\p{N}_])`, 'u')]);
const hits = []; let files = 0, values = 0;
for (const f of fs.readdirSync(dir).filter(f => f.endsWith('.parquet')).sort()) {
  files++;
  const rows = (await conn.runAndReadAll(`SELECT * FROM read_parquet('${path.join(dir, f).replace(/'/g, "''")}')`)).getRowObjectsJson();
  for (const row of rows) for (const [col, v] of Object.entries(row)) {
    if (v == null) continue;
    values++;
    const text = (typeof v === 'string' ? v : JSON.stringify(v)).toLowerCase();
    for (const [p, re] of res) if (re.test(text)) hits.push({ file: f, column: col, term: p });
    for (const id of ids) if (text.includes(id)) hits.push({ file: f, column: col, term: id });
  }
}
console.log(JSON.stringify({ files, values, hits }));
