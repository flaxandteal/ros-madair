#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Headless-browser runner for the wasm package + duckdb-wasm over HTTP.
//
//   node run.mjs --site <dir> --tools <node_modules> --duckdb-wasm <pkg dir>
//                --native <native.json> --out <dir> [--label <name>]
//                [--only <text in case id>] [--port 8765] [--no-metadata-cache]
//                [--browser chromium|firefox|webkit] [--files register|url]
//                [--http range|default] [--facet-base auto|tiles|entry]
//
// --site         the directory `make_site.sh` laid out (heads/, graphs/, pkg/)
// --tools        a node_modules holding `playwright` and `esbuild` (nothing is
//                installed; the browser must already be in Playwright's cache)
// --duckdb-wasm  an installed `@duckdb/duckdb-wasm` package directory (its
//                `apache-arrow` is resolved from the same node_modules)
// --native       the native reader's answers (examples/wasm_browser_native)
// --facet-base   where an unfiltered facet takes its base set from. `auto` (the
//                default): the page gives the compiler each layer's manifest and
//                entry-row count (Compiler.setLayers) and omits compileFacets'
//                `entry_universe`, so the compiler decides (the entry table for
//                a stack of full heads). `tiles` / `entry`: no setLayers, and
//                `entry_universe` passed as false / true (the override).
//                (`--entry-universe` is the old spelling of `--facet-base entry`.)
//
// It bundles page/harness.js, serves the site with
// bench/multihop/range_log_server.py (every request logged), runs each case of
// cases.json in the page and writes <out>/results-<label>.json and .md, plus
// detail-<label>.json (every request and answer) and requests-<label>.jsonl (the server's log).
//
// DuckDB's Parquet reader is an extension in duckdb-wasm. The page is pointed at
// <site>/ext; an extension it asks for and does not find there is fetched once
// from extensions.duckdb.org into that directory (reported), and the case rerun.

import { createRequire } from 'node:module';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const args = Object.fromEntries(process.argv.slice(2).flatMap((a, i, all) => (a.startsWith('--')
  ? [[a.slice(2), all[i + 1] && !all[i + 1].startsWith('--') ? all[i + 1] : true]] : [])));
for (const k of ['site', 'tools', 'duckdb-wasm', 'native', 'out']) {
  if (!args[k]) { console.error(`missing --${k} (see the header of run.mjs)`); process.exit(2); }
}
const SITE = path.resolve(args.site);
const OUT = path.resolve(args.out);
const PORT = Number(args.port ?? 8765);
const LABEL = String(args.label ?? 'run');
const BROWSER = String(args.browser ?? 'chromium');
const HTTP = String(args.http ?? 'range');          // 'range', or 'default': duckdb-wasm's own HTTP settings
const FILES = String(args.files ?? 'register');   // how the page names files to DuckDB
const FACET_BASE = String(args['facet-base'] ?? (args['entry-universe'] ? 'entry' : 'auto'));
if (!['auto', 'tiles', 'entry'].includes(FACET_BASE)) { console.error(`--facet-base ${FACET_BASE}: auto, tiles or entry`); process.exit(2); }
const DUCKDB_PKG = path.resolve(args['duckdb-wasm']);
const tools = createRequire(path.join(path.resolve(args.tools), 'x.js'));
const esbuild = tools('esbuild');
const playwright = tools('playwright');
const sleep = ms => new Promise(r => setTimeout(r, ms));
const WHOLE_FILE_MIN = 256 * 1024;   // a file this large read in full is flagged
const MANY_REQUESTS = 40;            // more data requests than this for one query is flagged

// ---- the site: generated files -------------------------------------------
const spec = JSON.parse(fs.readFileSync(path.join(HERE, 'cases.json'), 'utf8'));
const native = JSON.parse(fs.readFileSync(path.resolve(args.native), 'utf8'));
const layerNames = [...new Set(Object.values(spec.datasets).flatMap(d => d.layers))];
const layers = Object.fromEntries(layerNames.map(l => [l, fs.readdirSync(path.join(SITE, 'heads', l))
  .filter(f => f.endsWith('.parquet')).sort()
  .map(f => ({ path: f, bytes: fs.statSync(path.join(SITE, 'heads', l, f)).size }))]));
const datasets = Object.fromEntries(Object.entries(spec.datasets).map(([k, d]) => [k, {
  ...d, graphFiles: fs.readdirSync(path.join(SITE, 'graphs', d.graphs)).filter(f => f.endsWith('.json')).sort(),
}]));
// Each layer's composition declaration (`manifest.compose`; absent = edit).
const compose = Object.fromEntries(layerNames.map(l => {
  const m = path.join(SITE, 'heads', l, 'manifest.json');
  return [l, fs.existsSync(m) ? (JSON.parse(fs.readFileSync(m, 'utf8')).compose ?? null) : null];
}));
fs.writeFileSync(path.join(SITE, 'site.json'), JSON.stringify({ datasets, layers, compose, metadataCache: !args['no-metadata-cache'], files: FILES, http: HTTP, facetBase: FACET_BASE }));
fs.copyFileSync(path.join(HERE, 'page', 'index.html'), path.join(SITE, 'index.html'));
try { fs.unlinkSync(path.join(SITE, 'duckdb')); } catch { /* not there yet */ }
fs.symlinkSync(path.join(DUCKDB_PKG, 'dist'), path.join(SITE, 'duckdb'));
fs.mkdirSync(path.join(SITE, 'ext'), { recursive: true });
fs.mkdirSync(OUT, { recursive: true });
await esbuild.build({
  entryPoints: [path.join(HERE, 'page', 'harness.js')], bundle: true, format: 'esm', platform: 'browser',
  outfile: path.join(SITE, 'harness.bundle.js'), logLevel: 'warning',
  alias: { '@duckdb/duckdb-wasm': path.join(DUCKDB_PKG, 'dist', 'duckdb-browser.mjs'), 'ros-madair': path.join(SITE, 'pkg', 'ros_madair_wasm.js') },
  nodePaths: [path.dirname(path.dirname(DUCKDB_PKG))],
});
const pkgJson = p => JSON.parse(fs.readFileSync(path.join(p, 'package.json'), 'utf8'));
const size = p => fs.statSync(p).size;
const versions = {
  duckdb_wasm: pkgJson(DUCKDB_PKG).version,
  ros_madair_pkg: pkgJson(path.join(SITE, 'pkg')).version,
  ros_madair_wasm_bytes: size(path.join(SITE, 'pkg', 'ros_madair_wasm_bg.wasm')),
  duckdb_eh_wasm_bytes: size(path.join(DUCKDB_PKG, 'dist', 'duckdb-eh.wasm')),
  playwright: tools('playwright/package.json').version,
  browser: BROWSER,
  files: FILES,
  http: HTTP,
  facet_base: FACET_BASE,
};

// ---- the server and its log ----------------------------------------------
const logPath = path.join(OUT, `requests-${LABEL}.jsonl`);
fs.rmSync(logPath, { force: true });
const server = spawn('python3', ['-I', path.join(HERE, '..', 'multihop', 'range_log_server.py'), String(PORT), SITE, logPath],
  { stdio: ['ignore', 'pipe', 'inherit'] });
await new Promise((resolve, reject) => {
  server.stdout.once('data', resolve);
  server.once('exit', code => reject(new Error(`range_log_server.py exited (${code})`)));
});
const readLog = () => (fs.existsSync(logPath) ? fs.readFileSync(logPath, 'utf8').split('\n').filter(Boolean).map(l => JSON.parse(l)) : []);

// The requests of one case, cut into phases by the page's marks.
function phasesOf(log, id) {
  const at = label => log.findIndex(r => r.mark === `${label}:${id}`);
  const cut = (a, b) => log.slice(at(a) + 1, at(b)).filter(r => !r.mark);
  if (at('begin') < 0 || at('warm') < 0) return null;
  return { open: cut('begin', 'opened'), cold: cut('opened', 'cold'), warm: cut('cold', 'warm') };
}
// What a phase cost, counting only the heads' files (not the page, the engine or the extension).
function cost(requests) {
  const data = requests.filter(r => r.path.startsWith('/heads/'));
  const files = {};
  for (const r of data) {
    const f = (files[decodeURIComponent(r.path.slice('/heads/'.length))] ??= { requests: 0, head: 0, bytes: 0, size: r.file_size });
    f.requests += 1;
    if (r.method === 'HEAD') f.head += 1;
    f.bytes += r.bytes;
  }
  return {
    requests: data.length, head: data.filter(r => r.method === 'HEAD').length,
    bytes: data.reduce((n, r) => n + r.bytes, 0),
    errors: data.filter(r => r.status >= 400).length,
    files,
    whole: Object.entries(files).filter(([, f]) => f.size >= WHOLE_FILE_MIN && f.bytes >= 0.9 * f.size).map(([f]) => f),
  };
}

// ---- comparing with the native reader ------------------------------------
// Deep equality, whatever order the keys were written in.
const canon = v => (Array.isArray(v) ? v.map(canon) : v && typeof v === 'object'
  ? Object.fromEntries(Object.keys(v).sort().map(k => [k, canon(v[k])])) : v);
const same = (a, b) => JSON.stringify(canon(a)) === JSON.stringify(canon(b));
function compare(c, browser, want) {
  if (!want) return { pass: false, why: 'no native answer for this case' };
  if (want.error || browser.error) {
    if (want.error && browser.error) return { pass: true, why: 'refused by both', nativeError: want.error, browserError: browser.error };
    return { pass: false, why: want.error ? `native refused (${want.error}) but the browser answered` : `the browser failed: ${browser.error}` };
  }
  switch (c.kind) {
    case 'search': {
      const [b, n] = [browser.hits, want.hits];
      if (b.length !== n.length) return { pass: false, why: `${b.length} hits, native ${n.length}` };
      let worst = 0;
      for (let i = 0; i < n.length; i++) {
        if (b[i].resource_id !== n[i].resource_id || b[i].graph_id !== n[i].graph_id) return { pass: false, why: `hit ${i}: ${b[i].resource_id}, native ${n[i].resource_id}` };
        worst = Math.max(worst, Math.abs(b[i].score - n[i].score));
      }
      if (worst > 1e-9) return { pass: false, why: `scores differ by up to ${worst}` };
      if (!same(browser.gaps, want.gaps)) return { pass: false, why: `gaps ${JSON.stringify(browser.gaps)}, native ${JSON.stringify(want.gaps)}` };
      if (!same(browser.field_gaps, want.field_gaps)) return { pass: false, why: `field gaps ${JSON.stringify(browser.field_gaps)}, native ${JSON.stringify(want.field_gaps)}` };
      return { pass: true, why: `${n.length} hits, same order, max score difference ${worst}${n.length ? `; top ${n[0].resource_id} @ ${n[0].score}` : ''}${want.gaps.length ? `; gaps ${JSON.stringify(want.gaps)}` : ''}${want.field_gaps.length ? `; field gaps ${JSON.stringify(want.field_gaps)}` : ''}` };
    }
    case 'ids':
      if (!same(browser.field_gaps, want.field_gaps)) return { pass: false, why: `field gaps ${JSON.stringify(browser.field_gaps)}, native ${JSON.stringify(want.field_gaps)}` };
      return same(browser.ids, want.ids) ? { pass: true, why: `${want.ids.length} ids` } : { pass: false, why: `${browser.ids.length} ids, native ${want.ids.length}` };
    case 'facets': {
      if (!same(browser.field_gaps, want.field_gaps)) return { pass: false, why: `field gaps ${JSON.stringify(browser.field_gaps)}, native ${JSON.stringify(want.field_gaps)}` };
      if (!same(browser.boundaries ?? null, want.boundaries ?? null)) return { pass: false, why: `boundaries ${JSON.stringify(browser.boundaries)}, native ${JSON.stringify(want.boundaries)}` };
      if (!same(browser.results, want.results)) return { pass: false, why: 'facet results differ' };
      const r = want.results;
      return { pass: true, why: `total ${r.total}; ${r.facets.map(f => `${f.buckets.length} of ${f.bucket_count} buckets (top ${f.buckets[0]?.count ?? 0}, missing ${f.missing})`).join('; ')}${want.boundaries ? `; keys ${want.boundaries.join(',')}` : ''}` };
    }
    case 'labels': {
      if (!same(browser, want)) return { pass: false, why: `labels differ: ${JSON.stringify(browser.rows)} vs native ${JSON.stringify(want.rows)}` };
      const langs = [...new Set(want.rows.map(r => r.lang).filter(Boolean))].sort();
      return { pass: true, why: `${want.rows.length} rows; languages ${langs.join(', ') || 'none'}; kinds ${[...new Set(want.rows.map(r => r.kind))].sort().join(', ')}`, langs };
    }
    case 'text_stats':
      return same(browser, want) ? { pass: true, why: `index ${want.has_index}; docs ${want.stats.docs}; ${Object.keys(want.stats.fields).length} fields; gaps ${JSON.stringify(want.gaps)}` }
        : { pass: false, why: `${JSON.stringify(browser)} vs native ${JSON.stringify(want)}` };
    default:
      return { pass: false, why: `unknown kind ${c.kind}` };
  }
}
// What the case itself expects, beyond agreeing with native.
function expectation(c, verdict, browser, run) {
  const e = c.expect ?? {};
  const out = [];
  if (e.refused && !browser.error) out.push('expected a refusal');
  if (e.refused && typeof e.refused === 'string' && !String(browser.error ?? '').includes(e.refused)) out.push(`expected the refusal to say "${e.refused}"`);
  if (e.indexRefused && !run.refusal) out.push('expected TextIndex.refusal');
  if (e.fieldGaps != null && browser.field_gaps?.length !== e.fieldGaps) out.push(`expected ${e.fieldGaps} field gap(s)`);
  if (e.gaps && !(browser.gaps?.length)) out.push('expected text gaps');
  if (e.langs && !same(verdict.langs, e.langs)) out.push(`expected languages ${e.langs.join(', ')}`);
  if (e.text && !browser.rows?.some(r => r.text === e.text)) out.push(`expected a label "${e.text}"`);
  if (e.hits === 0 && browser.hits?.length !== 0) out.push('expected no hits');
  if (e.minHits && !(browser.hits?.length >= e.minHits)) out.push(`expected at least ${e.minHits} hits`);
  if (e.minIds && !(browser.ids?.length >= e.minIds)) out.push(`expected at least ${e.minIds} ids`);
  if (e.spans) {
    // An ordered facet over a dated field: it says so, and it shows (the counts
    // add up to more than the records that have a value).
    const [r, f] = [browser.results, browser.results?.facets?.[0]];
    if (!f?.spans) out.push('expected the facet to carry `spans`');
    else if (!(f.buckets.reduce((n, b) => n + b.count, 0) > r.total - f.missing)) out.push('expected bucket counts to sum to more than the records with a value');
  }
  return out;
}

// ---- run ------------------------------------------------------------------
const fetched = [];
async function fetchMissingExtensions(since) {
  const missing = [...new Set(readLog().slice(since).filter(r => r.status === 404 && r.path?.startsWith('/ext/')).map(r => r.path))];
  for (const p of missing) {
    const url = `https://extensions.duckdb.org/${p.slice('/ext/'.length)}`;
    const res = await fetch(url);
    if (!res.ok) throw new Error(`${url}: HTTP ${res.status}`);
    const body = Buffer.from(await res.arrayBuffer());
    const to = path.join(SITE, p);
    fs.mkdirSync(path.dirname(to), { recursive: true });
    fs.writeFileSync(to, body);
    fetched.push({ url, bytes: body.length });
    console.error(`fetched ${url} (${body.length} bytes) into ${to}`);
  }
  return missing.length;
}

const browser = await playwright[BROWSER].launch({ headless: true });
versions.browser_version = browser.version();
const results = [];
let failed = false;
try {
  const page = await (await browser.newContext()).newPage();
  page.on('console', m => { if (m.type() === 'error') console.error(`[page] ${m.text()}`); });
  page.on('pageerror', e => console.error(`[page error] ${e.message}`));
  await page.goto(`http://127.0.0.1:${PORT}/index.html`);
  await page.waitForFunction(() => !!window.rmHarness);
  versions.page = await page.evaluate(() => window.rmHarness.init());
  const cases = spec.cases.filter(c => !args.only || c.id.includes(String(args.only)));
  for (const c of cases) {
    let run;
    for (let tries = 0; ; tries++) {
      const since = readLog().length;
      run = await page.evaluate(k => window.rmHarness.runCase(k).catch(e => ({ id: k.id, fatal: String(e?.message ?? e) })), c);
      await sleep(60);
      if (tries < 3 && await fetchMissingExtensions(since)) continue;
      break;
    }
    if (run.fatal) {
      results.push({ id: c.id, dataset: c.dataset, kind: c.kind, pass: false, why: `the page could not open the dataset: ${run.fatal}` });
      console.error(`FAIL ${c.id}: ${run.fatal}`);
      failed = true;
      continue;
    }
    versions.duckdb = run.duckdb;
    const phases = phasesOf(readLog(), c.id);
    const verdict = compare(c, run.answer, native[c.id]);
    const unmet = expectation(c, verdict, run.answer, run);
    const pass = verdict.pass && !unmet.length && run.warmSame;
    const coldCost = cost(phases.cold);
    const flags = [];
    if (coldCost.whole.length) flags.push(`read in full: ${coldCost.whole.join(', ')}`);
    if (coldCost.requests > MANY_REQUESTS) flags.push(`${coldCost.requests} requests`);
    if (coldCost.errors) flags.push(`${coldCost.errors} failed requests`);
    const dataBytes = spec.datasets[c.dataset].layers.flatMap(l => layers[l]).reduce((n, f) => n + f.bytes, 0);
    results.push({
      id: c.id, dataset: c.dataset, kind: c.kind, pass,
      why: [verdict.why, ...unmet, ...(run.warmSame ? [] : ['a warm run answered differently'])].join('; '),
      nativeError: verdict.nativeError, browserError: verdict.browserError, refusal: run.refusal,
      entryUniverse: run.entryUniverse, entryUniverseRefusal: run.entryUniverseRefusal,
      views: run.views, datasetBytes: dataBytes,
      openMs: run.openMs, coldMs: run.coldMs, warmMs: Math.min(...run.warmMs), warmRuns: run.warmMs,
      open: cost(phases.open), cold: coldCost, warm: cost(phases.warm), flags,
      requests: Object.fromEntries(Object.entries(phases).map(([k, rs]) => [k, rs.filter(r => r.path.startsWith('/heads/'))
        .map(r => `${r.method} ${decodeURIComponent(r.path.slice('/heads/'.length))} ${r.range ?? '-'} ${r.status} ${r.bytes}`)])),
      answer: run.answer,
    });
    if (!pass) failed = true;
    console.error(`${pass ? 'ok  ' : 'FAIL'} ${c.id}: ${results.at(-1).why}`);
  }
} finally {
  await browser.close();
  server.kill();
}

// ---- report ---------------------------------------------------------------
const log = readLog();
const engine = { '/duckdb/': 0, '/pkg/': 0, '/ext/': 0 };
const once = new Map(log.filter(r => r.path && r.status === 200).map(r => [r.path, r.bytes]));
for (const [p, b] of once) for (const k of Object.keys(engine)) if (p.startsWith(k)) engine[k] += b;
const doc = { label: LABEL, when: new Date().toISOString(), versions, extensionsFetched: fetched, engineBytesOnce: engine, layers, results };
const lessFiles = ({ files, ...phase }) => phase;
const slim = ({ requests, answer, open, warm, ...r }) => (open ? { ...r, open: lessFiles(open), warm: lessFiles(warm) } : r);
// detail-*: everything, with each request and each answer (bloom_reads.mjs reads it).
// results-*: without those, and with the per-file breakdown only for the cold run: small
// enough to keep in the repository.
fs.writeFileSync(path.join(OUT, `detail-${LABEL}.json`), JSON.stringify(doc));
fs.writeFileSync(path.join(OUT, `results-${LABEL}.json`), JSON.stringify({ ...doc, results: results.map(slim) }, null, 1));
const kb = n => (n / 1024).toFixed(n < 10240 ? 1 : 0);
const ms = n => n.toFixed(n < 10 ? 1 : 0);
const md = [
  `# Browser harness results: ${LABEL}`, '',
  `- ${versions.browser} ${versions.browser_version} (Playwright ${versions.playwright}), headless`,
  `- duckdb-wasm ${versions.duckdb_wasm} = DuckDB ${versions.duckdb}; \`duckdb-eh.wasm\` ${kb(versions.duckdb_eh_wasm_bytes)} KiB`,
  `- ros-madair wasm package ${versions.ros_madair_pkg}, \`ros_madair_wasm_bg.wasm\` ${kb(versions.ros_madair_wasm_bytes)} KiB; tokeniser \`${versions.page?.tokenizer}\``,
  `- unfiltered facets take their base set from ${FACET_BASE === 'entry' ? 'the entry table (`entry_universe = true`, the override)' : FACET_BASE === 'tiles' ? '`tiles` (`entry_universe = false`, the override)'
    : `what the compiler decides from the layers (\`Compiler.setLayers\`): ${[...new Set(results.filter(r => r.entryUniverse != null).map(r => `${r.dataset}: ${r.entryUniverse ? 'the entry table' : `\`tiles\` (${r.entryUniverseRefusal})`}`))].join('; ')}`}`,
  `- HTTP: ${HTTP === 'range' ? '`forceFullHTTPReads: false` (range reads)' : "duckdb-wasm's defaults"}; files named to DuckDB by ${FILES === 'url' ? 'URL' : 'registered name (`registerFileURL`, HTTP)'}; Parquet metadata cache: ${args['no-metadata-cache'] ? 'off' : 'on'}; extensions fetched this run: ${fetched.length ? fetched.map(f => `${f.url} (${kb(f.bytes)} KiB)`).join(', ') : 'none'}`,
  `- ${results.filter(r => r.pass).length} of ${results.length} cases agree with the native reader`, '',
  'Times are wall ms in the page. `open` builds the views and reads the text footers in a new database; `cold` is the first run of the query there; `warm` the best of 3 more. Requests and KiB count the heads\' files only, from the server log.', '',
  '| case | result | data KiB | open ms | open req / KiB | cold ms | cold req / KiB | warm ms | warm req / KiB | flags |',
  '|---|---|--:|--:|--:|--:|--:|--:|--:|---|',
  ...results.map(r => (r.open ? `| ${r.id} | ${r.pass ? 'pass' : '**FAIL**'}: ${r.why} | ${kb(r.datasetBytes)} | ${ms(r.openMs)} | ${r.open.requests} / ${kb(r.open.bytes)} | ${ms(r.coldMs)} | ${r.cold.requests} / ${kb(r.cold.bytes)} | ${ms(r.warmMs)} | ${r.warm.requests} / ${kb(r.warm.bytes)} | ${r.flags.join('; ')} |`
    : `| ${r.id} | **FAIL**: ${r.why} | | | | | | | | |`)), '',
];
fs.writeFileSync(path.join(OUT, `results-${LABEL}.md`), md.join('\n'));
console.error(`wrote ${path.join(OUT, `results-${LABEL}.json`)} and .md`);
process.exit(failed ? 1 : 0);
