#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Which of a run's range requests fetched Parquet Bloom filters?
//
//   node bloom_reads.mjs --site <dir> --tools <node_modules> --results <detail-*.json>
//
// --tools needs `@duckdb/node-api` (to read each file's column-chunk metadata).
// For every case it reports the requests whose byte range overlaps a Bloom
// filter of the file, and the bytes of those requests; and, per file, how many
// Bloom filters it carries and their size.

import { createRequire } from 'node:module';
import fs from 'node:fs';
import path from 'node:path';

const args = Object.fromEntries(process.argv.slice(2).flatMap((a, i, all) => (a.startsWith('--') ? [[a.slice(2), all[i + 1]]] : [])));
const { DuckDBInstance } = createRequire(path.join(path.resolve(args.tools), 'x.js'))('@duckdb/node-api');
const conn = await (await DuckDBInstance.create(':memory:')).connect();
const doc = JSON.parse(fs.readFileSync(args.results, 'utf8'));

const blooms = {};   // "<layer>/<file>" -> [[start, end], ...]
const files = [];
for (const [layer, list] of Object.entries(doc.layers)) {
  for (const f of list) {
    const p = path.join(path.resolve(args.site), 'heads', layer, f.path).replace(/'/g, "''");
    const rows = (await conn.runAndReadAll(`SELECT path_in_schema AS col, bloom_filter_offset AS o, bloom_filter_length AS n
      FROM parquet_metadata('${p}') WHERE bloom_filter_offset IS NOT NULL`)).getRowObjectsJson();
    blooms[`${layer}/${f.path}`] = rows.map(r => [Number(r.o), Number(r.o) + Number(r.n ?? 0)]);
    const [meta] = (await conn.runAndReadAll(`SELECT created_by, num_row_groups FROM parquet_file_metadata('${p}')`)).getRowObjectsJson();
    files.push({ file: `${layer}/${f.path}`, bytes: f.bytes, writer: meta.created_by, row_groups: Number(meta.num_row_groups),
      bloom_filters: rows.length, bloom_bytes: rows.reduce((n, r) => n + Number(r.n ?? 0), 0), columns: [...new Set(rows.map(r => r.col))] });
  }
}
const cases = [];
for (const r of doc.results) {
  if (!r.requests) continue;
  const row = { id: r.id };
  for (const phase of ['open', 'cold']) {
    let hits = 0, bytes = 0;
    for (const line of r.requests[phase]) {
      const m = /^GET (\S+) bytes=(\d+)-(\d+) 206 (\d+)$/.exec(line);
      if (!m) continue;
      const [a, b] = [Number(m[2]), Number(m[3])];
      if ((blooms[m[1]] ?? []).some(([s, e]) => a < e && b >= s)) { hits += 1; bytes += Number(m[4]); }
    }
    row[phase] = { requests: r.requests[phase].length, bloom_requests: hits, bloom_request_bytes: bytes };
  }
  cases.push(row);
}
console.log(JSON.stringify({ files: files.filter(f => f.bloom_filters), cases: cases.filter(c => c.open.bloom_requests || c.cold.bloom_requests) }, null, 1));
