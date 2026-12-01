// SPDX-License-Identifier: AGPL-3.0-or-later
// The page side of the browser harness: duckdb-wasm + the `ros-madair` wasm
// package over heads served by HTTP. `run.mjs` bundles this file, drives
// `window.rmHarness.runCase` one case at a time and compares the answers with
// the native reader's (crates/ros-madair-duck/examples/wasm_browser_native.rs).
//
// Each case gets a database of its own (a new worker), so its first run is
// cold: nothing read, no Parquet footer cached. The server marks
// (`/__mark/<phase>:<case id>`) cut its request log into phases.

import * as duckdb from '@duckdb/duckdb-wasm';
import initCompiler, {
  Compiler, LayerStack, TextIndex, conceptLabelsViewSql, entryRowsSql, tokenize, textTokenizerId,
} from 'ros-madair';

const WARM_RUNS = 3;
const here = path => new URL(path, location.href).href;
const lit = s => `'${String(s).replace(/'/g, "''")}'`;
const mark = label => fetch(`/__mark/${encodeURIComponent(label)}`, { cache: 'no-store' });

let site;        // site.json: datasets, layers' files, duckdb settings
let ready;       // the compiler's wasm, initialised once

async function init() {
  site = await (await fetch('site.json', { cache: 'no-store' })).json();
  await initCompiler({ module_or_path: here('pkg/ros_madair_wasm_bg.wasm') });
  return { tokenizer: textTokenizerId(), tokens: tokenize('Ógseth  FODI, ráth-mór') };
}

// DuckDB's 64-bit integers arrive as BigInt and its lists as Arrow vectors.
const plain = v => (typeof v === 'bigint' ? (Number.isSafeInteger(Number(v)) ? Number(v) : String(v))
  : v && typeof v.toArray === 'function' ? [...v.toArray()].map(plain) : v);
const rowsOf = table => table.toArray().map(r => Object.fromEntries(Object.entries(r.toJSON()).map(([k, v]) => [k, plain(v)])));

// ---- Layer composition ----------------------------------------------------
// The wasm package composes every layered view: `LayerStack` the structured
// stores (tiles, edges, edges_rev, concept_index, ordered_index, grid,
// resources), `TextIndex` the text postings, `conceptLabelsViewSql` the
// vocabulary labels. Each takes the layer's `compose` block from its manifest
// (absent = an edit layer), so a contributing overlay composes here as it does
// in the native reader. (This page used to carry hand ports of the native
// `shadow_set_union` / `shadow_set_union_under` for the structured stores.)

// Open one dataset in a database of its own.
async function openDataset(name) {
  const ds = site.datasets[name];
  const worker = new Worker(here('duckdb/duckdb-browser-eh.worker.js'));
  const db = new duckdb.AsyncDuckDB(new duckdb.VoidLogger(), worker);
  await db.instantiate(here('duckdb/duckdb-eh.wasm'));
  // duckdb-wasm's default (measured at 1.32.0 and 1.33.1-dev57.0) is to fetch
  // every HTTP file WHOLE when it is first opened. Range reads have to be asked for.
  if (site.http === 'range') await db.open({ filesystem: { forceFullHTTPReads: false } });
  const conn = await db.connect();
  const q = async sql => rowsOf(await conn.query(sql));
  const version = (await q('SELECT version() AS v'))[0].v;
  // The Parquet reader (and JSON functions) are extensions in duckdb-wasm:
  // served from the harness's own copy, never extensions.duckdb.org.
  for (const k of ['custom_extension_repository', 'autoinstall_extension_repository']) {
    await conn.query(`SET ${k} = ${lit(here('ext'))}`);
  }
  // Each layer's files, read by range.
  const layers = [];
  for (const layer of ds.layers) {
    const files = site.layers[layer].map(f => f.path);
    // `register`: under a name, as cairn-world's explorer does; `url`: by URL.
    const name = f => (site.files === 'url' ? here(`heads/${layer}/${f}`) : `${layer}/${f}`);
    if (site.files !== 'url') {
      for (const f of files) await db.registerFileURL(name(f), here(`heads/${layer}/${f}`), duckdb.DuckDBDataProtocol.HTTP, false);
    }
    const of = prefix => files.filter(f => f.startsWith(prefix) && f.endsWith('.parquet')).map(name);
    // How the layer composes with those below it: its manifest's `compose`
    // (read by run.mjs into site.json, so the page's requests are the stores').
    layers.push({ name: layer, of, compose: site.compose?.[layer] ?? null });
  }
  const src = files => `read_parquet([${files.map(lit).join(', ')}], union_by_name=true)`;
  const ranked = prefix => layers.map((l, rank) => ({ rank, files: l.of(prefix) }))
    .filter(l => l.files.length).map(l => ({ rank: l.rank, src: src(l.files) }));
  if (site.metadataCache) await conn.query('SET parquet_metadata_cache = true');
  // The structured stores, composed by the package from each layer's files and
  // its declared mode.
  const stack = new LayerStack(JSON.stringify(layers.map(l => ({
    compose: l.compose,
    tiles: l.of('tiles_'), edges: l.of('edges_'), redges: l.of('redges_'),
    concepts: l.of('concepts_'), ordered: l.of('ordered_'),
    grid: l.of('grid_'), resources: l.of('resources_'),
  }))));
  for (const sql of JSON.parse(stack.prepareSql)) await conn.query(sql);
  const views = {};
  for (const sql of JSON.parse(stack.viewsSql)) {
    await conn.query(sql);
    views[/^CREATE VIEW (\w+) /.exec(sql)[1]] = true;
  }
  // The interval catalogue. The native reader composes several layers'
  // catalogues into bands (`register_layered_concepts`); that is not ported
  // here, so the harness only stacks layers whose catalogues are identical and
  // reads the topmost.
  const catalogs = ranked('concept_catalog');
  if (catalogs.length) {
    await conn.query(`CREATE VIEW concepts AS SELECT concept_id, dfs_enter, dfs_leave, label, value_ids FROM ${catalogs.at(-1).src}`);
    views.concepts = true;
  }
  // The vocabulary detail, composed by the package.
  const labelsSql = conceptLabelsViewSql(JSON.stringify(layers.map(l => l.of('concept_labels'))));
  if (labelsSql) { await conn.query(labelsSql); views.concept_labels = true; }
  // The text index, composed by the package; its footers checked.
  const textIndex = new TextIndex(JSON.stringify(layers.map(l => ({
    text: l.of('text_'), tiles: l.of('tiles_'), resources: l.of('resources_'), compose: l.compose,
  }))));
  // Whether each layer's postings carry `tile_id` (what a contributing layer
  // above hides them by), then anything the stack has to prepare.
  for (let i = 0; i < textIndex.layerCount; i++) {
    const sql = textIndex.tileIdSql(i);
    if (!sql) continue;
    const [row] = await q(sql);
    textIndex.setTileId(i, row.has_column === true, row.any_set === true);
  }
  for (const sql of JSON.parse(textIndex.prepareSql)) await conn.query(sql);
  const textSql = textIndex.viewSql;
  if (textSql) { await conn.query(textSql); views.text_index = true; }
  for (let i = 0; i < textIndex.layerCount; i++) {
    const sql = textIndex.footerSql(i);
    if (sql) textIndex.addFooters(i, JSON.stringify(await q(sql)));
  }
  const graphs = await Promise.all(ds.graphFiles.map(f => fetch(here(`graphs/${ds.graphs}/${f}`)).then(r => r.text())));
  const compiler = new Compiler(`[${graphs.join(',')}]`);
  // The stack, for the base set of an unfiltered facet (site.facetBase 'auto'):
  // each layer's manifest and the row count of its entry table (one count(*)
  // per layer, answered from the Parquet footers). The harness serves heads it
  // emitted itself; a real page passes the manifest it has verified.
  if (site.facetBase === 'auto') {
    const facts = [];
    for (const l of layers) {
      // A layer with none of the stores a facet reads (a labels-only overlay)
      // cannot change the answer: leave it out, as the native reader does.
      if (!['tiles_', 'resources_', 'edges_', 'redges_', 'concepts_', 'ordered_'].some(p => l.of(p).length)) continue;
      const res = await fetch(here(`heads/${l.name}/manifest.json`), { cache: 'no-store' });
      const sql = entryRowsSql(JSON.stringify(l.of('resources_')));
      facts.push({ manifest: res.ok ? await res.text() : null, entryRows: sql ? String((await q(sql))[0].n) : 0 });
    }
    compiler.setLayers(JSON.stringify(facts));
  }
  // has_catalog, has_edges, has_concept_index, has_ordered, has_grid, spatial
  const caps = [!!views.concepts, !!views.edges, !!views.concept_index, !!views.ordered_index, !!views.grid, false];
  return { db, conn, worker, q, version, views, textIndex, compiler, caps, hasResources: !!views.resources };
}

// A case's `date`: a condition on a dated field given as the person would say
// it, turned into the query's `where` with `Compiler.quantizeOrdered` (format 8:
// a dated value has two keys, its first day and — `"upper"` — its last).
//   {op: "range", alias, from, to}   lo = lower(from), hi = upper(to)
//   {op: "before", alias, value}     key = lower(value)
//   {op: "after", alias, value}      key = upper(value)
// The keys are i64: spliced into the JSON text as decimal strings.
function dateQuery(c, o) {
  const d = c.date;
  if (!d) return null;
  const key = (raw, end) => o.compiler.quantizeOrdered(c.query.model, d.alias, raw, end);
  const path = JSON.stringify(d.alias);
  const where = d.op === 'range' ? `{"range":{"path":${path},"lo":${key(d.from)},"hi":${key(d.to, 'upper')}}}`
    : d.op === 'before' ? `{"before":{"path":${path},"key":${key(d.value, 'lower')}}}`
      : `{"after":{"path":${path},"key":${key(d.value, 'upper')}}}`;
  return JSON.stringify({ ...c.query, where: '@@W@@' }).replace('"@@W@@"', where);
}

// One case's answer, in the shape the native example writes.
async function answer(c, o) {
  const gaps = () => JSON.parse(o.textIndex.gaps);
  switch (c.kind) {
    case 'search': {
      const sql = o.compiler.compileSearch(c.text, JSON.stringify(c.options ?? {}), o.textIndex, ...o.caps);
      const hits = sql ? await o.q(sql) : [];
      // The fields named that some layer's text store does not index.
      const fieldGaps = JSON.parse(o.compiler.searchGaps(JSON.stringify(c.options ?? {}), o.textIndex));
      return { hits, gaps: gaps(), field_gaps: fieldGaps };
    }
    case 'ids': {
      // `compile` does not see the text index: textGaps refuses what it cannot
      // answer (no index; a condition on fields no layer indexes).
      const query = dateQuery(c, o) ?? JSON.stringify(c.query);
      const fieldGaps = JSON.parse(o.compiler.textGaps(query, o.textIndex));
      const sql = o.compiler.compile(query, ...o.caps);
      return { ids: (await o.q(sql)).map(r => r.resource_id).sort(), field_gaps: fieldGaps };
    }
    case 'facets': {
      const fieldGaps = JSON.parse(o.compiler.textGaps(JSON.stringify(c.query), o.textIndex));
      let facets = JSON.stringify(c.facets);
      let boundaries = null;
      if (c.quantize) {
        // The keys are i64: kept as decimal strings and spliced into the JSON
        // text, never through a JS number.
        const z = c.quantize;
        boundaries = z.raw.map(raw => o.compiler.quantizeOrdered(z.model ?? c.query.model, z.alias, raw));
        const specs = structuredClone(c.facets);
        specs[z.facet ?? 0].ordered.boundaries = '@@B@@';
        facets = JSON.stringify(specs).replace('"@@B@@"', `[${boundaries.join(',')}]`);
      }
      const [cat, edges, cidx, ord, grid, spatial] = o.caps;
      // For a query with no `where`, "every resource of the model" comes from
      // the entry table or from the tiles. site.facetBase 'auto' (the default):
      // the compiler decides from the layers it was given (setLayers, above);
      // 'entry' / 'tiles' pass the override.
      const base = site.facetBase === 'auto' ? undefined : site.facetBase === 'entry';
      const plan = o.compiler.compileFacets(JSON.stringify(c.query), facets, cat, edges, cidx, ord, grid, o.hasResources, spatial, base);
      const rows = (await o.conn.query(plan.sql)).toArray().map(r => {
        const j = r.toJSON();
        return { facet: String(j.facet), row_kind: j.row_kind, key: j.key ?? null, label: j.label ?? null, n: String(j.n) };
      });
      return { results: JSON.parse(plan.assemble(JSON.stringify(rows))), boundaries, field_gaps: fieldGaps };
    }
    case 'labels': {
      if (!o.views.concept_labels) return { has_labels_view: false, rows: [] };
      // The statement and the normalising `DuckReader::vocabulary` applies.
      const rows = await o.q(`SELECT concept_id, collection_id, lang, kind, text, parent_id FROM concept_labels
        WHERE concept_id = ${lit(c.concept)} ORDER BY concept_id, collection_id, kind, lang, text`);
      const some = v => (v == null || v === '' ? null : v);
      return {
        has_labels_view: true,
        rows: rows.map(r => ({ concept_id: r.concept_id, collection_id: some(r.collection_id), lang: some(r.lang),
          kind: r.kind ?? 'pref', text: r.text ?? '', parent_id: some(r.parent_id) })),
      };
    }
    case 'text_stats':
      return { has_index: !!o.views.text_index, stats: JSON.parse(o.textIndex.stats), gaps: gaps() };
    default:
      throw new Error(`unknown kind ${c.kind}`);
  }
}

async function attempt(c, o) {
  const t = performance.now();
  try {
    const a = await answer(c, o);
    return { ms: performance.now() - t, answer: a };
  } catch (err) {
    return { ms: performance.now() - t, answer: { error: String(err?.message ?? err) } };
  }
}

async function runCase(c) {
  ready ??= init();
  await ready;
  await mark(`begin:${c.id}`);
  const t0 = performance.now();
  const o = await openDataset(c.dataset);
  const openMs = performance.now() - t0;
  await mark(`opened:${c.id}`);
  const cold = await attempt(c, o);
  await mark(`cold:${c.id}`);
  const warm = [];
  for (let i = 0; i < WARM_RUNS; i++) warm.push(await attempt(c, o));
  await mark(`warm:${c.id}`);
  const out = {
    id: c.id, duckdb: o.version, views: Object.keys(o.views), openMs, coldMs: cold.ms,
    warmMs: warm.map(w => w.ms), answer: cold.answer,
    warmSame: warm.every(w => JSON.stringify(w.answer) === JSON.stringify(cold.answer)),
    refusal: o.textIndex.refusal ?? null,
    entryUniverse: o.compiler.entryUniverse, entryUniverseRefusal: o.compiler.entryUniverseRefusal ?? null,
  };
  await o.conn.close();
  await o.db.terminate();
  return out;
}

window.rmHarness = { init: () => (ready ??= init()), runCase };
