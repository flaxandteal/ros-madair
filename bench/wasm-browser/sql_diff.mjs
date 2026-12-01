#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Compile the same queries with two builds of the wasm package and say where
// the SQL differs; then list each build's exports.
//
//   node sql_diff.mjs <old pkg dir> <new pkg dir> <mixed graphs dir> [<geometry graph.json> <alias>]
//
// A pkg dir is wasm-pack's out-dir (or node_modules/ros-madair). The queries are
// the shapes cairn-world's explorer compiles, over gen_mixed.py's Site model;
// the optional geometry graph adds a `grid_box` over <alias>.

import fs from 'node:fs';
import path from 'node:path';

const [oldDir, newDir, graphsDir, geoGraph, geoAlias] = process.argv.slice(2);
if (!graphsDir) { console.error('usage: sql_diff.mjs <old pkg> <new pkg> <graphs dir> [<geometry graph.json> <alias>]'); process.exit(2); }
const load = async dir => {
  const m = await import(path.join(path.resolve(dir), 'ros_madair_wasm.js'));
  m.initSync({ module: fs.readFileSync(path.join(dir, 'ros_madair_wasm_bg.wasm')) });
  return m;
};
const [O, N] = [await load(oldDir), await load(newDir)];
const graphs = `[${fs.readdirSync(graphsDir).filter(f => f.endsWith('.json')).sort().map(f => fs.readFileSync(path.join(graphsDir, f), 'utf8')).join(',')}]`;
const SITE = 'b1000000-0000-4000-8000-0000000000a0';
const MEDIEVAL = 'd431713b-dba2-5ed4-97d5-ae87f20cfc68';
const q = (where, model = SITE) => ({ model, measures: ['select_ids'], ...(where ? { where } : {}) });
const is = { concept: { path: 'period', op: 'is', value: MEDIEVAL } };
const range = { range: { path: 'built', lo: 0, hi: 100000 } };
const cases = [
  ['no where', graphs, q()],
  ['concept is', graphs, q(is)],
  ['concept descendant_or_self_of', graphs, q({ concept: { path: 'period', op: 'descendant_or_self_of', value: MEDIEVAL } })],
  ['not concept', graphs, q({ not: is })],
  ['range', graphs, q(range)],
  ['has_link to one', graphs, q({ has_link: { path: 'parish', target: 'b2100000-0000-4000-8000-000000000001' } })],
  ['has_link any', graphs, q({ has_link: { path: 'parish' } })],
  ['not has_link', graphs, q({ not: { has_link: { path: 'parish' } } })],
  ['all', graphs, q({ all: [is, range] })],
  ['any', graphs, q({ any: [is, range] })],
];
if (geoGraph) {
  const text = fs.readFileSync(geoGraph, 'utf8');
  const doc = JSON.parse(text);
  const id = (doc.graph?.[0] ?? doc).graphid;
  cases.push(['grid_box', `[${text}]`, q({ grid_box: { path: geoAlias, min_lng: 80.25, min_lat: 13.06, max_lng: 80.29, max_lat: 13.1 } }, id)]);
}
const flat = sql => sql.replace(/\s+/g, ' ');
for (const [name, gs, query] of cases) {
  const run = M => { try { return flat(new M.Compiler(gs).compile(JSON.stringify(query), true, true, true, true, true, false)); } catch (e) { return `ERROR: ${e.message ?? e}`; } };
  const [a, b] = [run(O), run(N)];
  console.log(`${a === b ? 'same     ' : 'DIFFERENT'} ${name}`);
  if (a !== b) console.log(`  old: ${a}\n  new: ${b}`);
}
if (geoGraph) console.log(`${O.cells_in_box(80.25, 13.06, 80.29, 13.1) === N.cells_in_box(80.25, 13.06, 80.29, 13.1) ? 'same     ' : 'DIFFERENT'} cells_in_box`);
const names = M => Object.keys(M).sort();
console.log(`old exports: ${names(O).join(' ')}`);
console.log(`new exports: ${names(N).join(' ')}`);
console.log(`removed: ${names(O).filter(k => !(k in N)).join(' ') || 'none'}`);
