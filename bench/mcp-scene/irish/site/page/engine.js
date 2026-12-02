// SPDX-License-Identifier: AGPL-3.0-or-later
// The engines behind the review site, and nothing about how it looks:
//
//   duckdb-wasm      reads the head's Parquet files from this site by HTTP range
//   ros-madair wasm  composes the views and compiles search / facets / queries;
//                    `Compiler.setLanguages` is its language argument
//   alizarin wasm    renders a record's values in a language
//                    (`forDisplayJson(cascade, lang)`, `WasmRdmCache.lookupLabel(…, lang)`),
//                    reading tiles and vocabulary THROUGH the two above
//
// Every statement run is kept in `log` (the page shows it), marked with who wrote it.

import * as duckdb from './vendor/duckdb/duckdb.bundle.js';
import initRm, {
  Compiler, LayerStack, TextIndex, conceptLabelsViewSql, entryRowsSql, preferredLabelsSql, tokenize, textTokenizerId,
} from './pkg/ros_madair_wasm.js';
import * as alizarin from './vendor/alizarin/alizarin.js';

const here = p => new URL(p, document.baseURI).href;
export const lit = s => `'${String(s).replace(/'/g, "''")}'`;
const plain = v => (typeof v === 'bigint' ? (Number.isSafeInteger(Number(v)) ? Number(v) : String(v))
  : v && typeof v.toArray === 'function' ? [...v.toArray()].map(plain) : v);
const rowsOf = t => t.toArray().map(r => Object.fromEntries(Object.entries(r.toJSON()).map(([k, v]) => [k, plain(v)])));

export const log = [];          // {by: 'rm' | 'page', what, sql, ms, rows}
export { tokenize, textTokenizerId, preferredLabelsSql };

export async function open(view, site) {
  const v = site.views[view];
  const base = `${view}/head/`;
  await initRm({ module_or_path: here('pkg/ros_madair_wasm_bg.wasm') });

  const worker = new Worker(here('vendor/duckdb/duckdb-browser-eh.worker.js'));
  const db = new duckdb.AsyncDuckDB(new duckdb.VoidLogger(), worker);
  await db.instantiate(here('vendor/duckdb/duckdb-eh.wasm'));
  // Range reads have to be asked for: duckdb-wasm's default fetches each file whole.
  await db.open({ filesystem: { forceFullHTTPReads: false } });
  const conn = await db.connect();
  const q = async (sql, by = 'page', what = '') => {
    const t = performance.now();
    const rows = rowsOf(await conn.query(sql));
    log.push({ by, what, sql, ms: Math.round(performance.now() - t), rows: rows.length });
    return rows;
  };
  // The Parquet reader is an extension in duckdb-wasm: served from this site.
  for (const k of ['custom_extension_repository', 'autoinstall_extension_repository']) {
    await conn.query(`SET ${k} = ${lit(here('vendor/ext'))}`);
  }
  await conn.query('SET parquet_metadata_cache = true');
  const duckVersion = (await q('SELECT version() AS v', 'page', 'engine version'))[0].v;

  for (const f of v.files) await db.registerFileURL(base + f, here(base + f), duckdb.DuckDBDataProtocol.HTTP, false);
  const of = prefix => v.files.filter(f => f.startsWith(prefix) && f.endsWith('.parquet')).map(f => base + f);
  const manifestText = await (await fetch(here(base + 'manifest.json'))).text();
  const manifest = JSON.parse(manifestText);

  // The layered views, composed by the RM package (one layer here).
  const stack = new LayerStack(JSON.stringify([{
    compose: manifest.compose ?? null, tiles: of('tiles_'), edges: of('edges_'), redges: of('redges_'),
    concepts: of('concepts_'), ordered: of('ordered_'), grid: of('grid_'), resources: of('resources_'),
  }]));
  const views = {};
  for (const sql of JSON.parse(stack.prepareSql)) await q(sql, 'rm', 'LayerStack.prepareSql');
  for (const sql of JSON.parse(stack.viewsSql)) { await q(sql, 'rm', 'LayerStack.viewsSql'); views[/^CREATE VIEW (\w+) /.exec(sql)[1]] = true; }
  if (of('concept_catalog').length) {
    await q(`CREATE VIEW concepts AS SELECT concept_id, dfs_enter, dfs_leave, label, value_ids FROM read_parquet([${of('concept_catalog').map(lit)}])`, 'page', 'the concept catalogue');
    views.concepts = true;
  }
  const labelsSql = conceptLabelsViewSql(JSON.stringify([of('concept_labels')]));
  if (labelsSql) { await q(labelsSql, 'rm', 'conceptLabelsViewSql'); views.concept_labels = true; }
  const textIndex = new TextIndex(JSON.stringify([{ text: of('text_'), tiles: of('tiles_'), resources: of('resources_'), compose: manifest.compose ?? null }]));
  for (let i = 0; i < textIndex.layerCount; i++) {
    const sql = textIndex.tileIdSql(i);
    if (sql) { const [r] = await q(sql, 'rm', 'TextIndex.tileIdSql'); textIndex.setTileId(i, r.has_column === true, r.any_set === true); }
  }
  for (const sql of JSON.parse(textIndex.prepareSql)) await q(sql, 'rm', 'TextIndex.prepareSql');
  if (textIndex.viewSql) { await q(textIndex.viewSql, 'rm', 'TextIndex.viewSql'); views.text_index = true; }
  for (let i = 0; i < textIndex.layerCount; i++) {
    const sql = textIndex.footerSql(i);
    if (sql) textIndex.addFooters(i, JSON.stringify(await q(sql, 'rm', 'TextIndex.footerSql')));
  }

  const graphTexts = await Promise.all(v.graphs.map(f => fetch(here(`${view}/graphs/${f}`)).then(r => r.text())));
  const graphs = Object.fromEntries(graphTexts.map(t => { const g = JSON.parse(t); const x = g.graph ? g.graph[0] : g; return [x.graphid, x]; }));
  const compiler = new Compiler(`[${graphTexts.join(',')}]`);
  const entry = entryRowsSql(JSON.stringify(of('resources_')));
  compiler.setLayers(JSON.stringify([{ manifest: manifestText, entryRows: entry ? String((await q(entry, 'rm', 'entryRowsSql'))[0].n) : 0 }]));
  const caps = [!!views.concepts, !!views.edges, !!views.concept_index, !!views.ordered_index, !!views.grid, false];

  // ---- the head's records, for alizarin ------------------------------------
  // One read of the entry table and the tiles (the world is 20 records; a real
  // head would read a record's tiles when it is asked for).
  const entries = await q('SELECT resource_id, graph_id, descriptor, descriptor_description FROM resources ORDER BY graph_id, resource_id', 'page', 'the entry table');
  const tiles = await q('SELECT resource_id, tileid, nodegroup_id, parenttile_id, sortorder, data FROM tiles ORDER BY resource_id, nodegroup_id, sortorder, tileid', 'page', 'every tile');
  const records = new Map(entries.map(e => [e.resource_id, {
    resourceinstance: { resourceinstanceid: e.resource_id, graph_id: e.graph_id, name: e.descriptor ?? '', legacyid: null,
      descriptors: { name: e.descriptor ?? '', description: e.descriptor_description ?? '', map_popup: '' } },
    tiles: [],
  }]));
  for (const t of tiles) {
    records.get(t.resource_id)?.tiles.push({ tileid: t.tileid, nodegroup_id: t.nodegroup_id, parenttile_id: t.parenttile_id ?? null,
      resourceinstance_id: t.resource_id, sortorder: t.sortorder ?? 0, provisionaledits: null, data: JSON.parse(t.data) });
  }
  // ---- the vocabulary, for alizarin -----------------------------------------
  const labelRows = views.concept_labels
    ? await q('SELECT concept_id, collection_id, lang, kind, text, value_id, parent_id FROM concept_labels ORDER BY collection_id, concept_id, kind, lang, text', 'page', 'every vocabulary label')
    : [];
  const collections = new Map();
  const coll = id => collections.get(id) ?? collections.set(id, { id, prefLabels: {}, concepts: {} }).get(id);
  for (const r of labelRows) {
    const lang = r.lang || 'und';
    if (r.kind === 'collection') { coll(r.concept_id).prefLabels[lang] = { id: '', value: r.text }; continue; }
    const c = coll(r.collection_id);
    const k = c.concepts[r.concept_id] ??= { id: r.concept_id, prefLabels: {}, altLabels: {}, scopeNotes: {}, children: null, source: null, sortOrder: null };
    if (r.kind === 'pref') k.prefLabels[lang] = { id: r.value_id ?? '', value: r.text };
    else if (r.kind === 'alt') (k.altLabels[lang] ??= []).push({ id: '', value: r.text });
    else if (r.kind === 'note') (k.scopeNotes[lang] ??= []).push({ id: '', value: r.text });
  }

  // ---- alizarin, reading through the above -----------------------------------
  // (alizarin starts its own wasm, beside its module, when it is imported.)
  await alizarin.wasmReady;
  class HeadClient extends alizarin.client.ArchesClient {
    async getGraphs() {
      return new alizarin.client.GraphResult({ models: Object.fromEntries(Object.values(graphs).map(g => [g.graphid, { graphid: g.graphid, name: g.name, isresource: true }])) });
    }
    async getGraph(meta) { return this.getGraphByIdOnly(meta.graphid); }
    async getGraphByIdOnly(id) { return graphs[id] ? alizarin.parseStaticGraph(JSON.stringify(graphs[id])) : null; }
    async getResource(id) {
      if (!records.has(id)) throw new Error(`record ${id} is not in this head`);
      return new alizarin.staticTypes.StaticResource(records.get(id));
    }
    async getResources(gid) { return [...records.values()].filter(r => r.resourceinstance.graph_id === gid).map(r => new alizarin.staticTypes.StaticResource(r)); }
    async getResourceSummaries() { return []; }
    async getResourceTiles(id) { return records.get(id)?.tiles ?? []; }
    async getCollection(id) {
      if (!collections.has(id)) throw new Error(`collection ${id} is not in this head`);
      return collections.get(id);
    }
  }
  const client = new HeadClient();
  alizarin.graphManager.archesClient = client; alizarin.staticStore.archesClient = client; alizarin.RDM.archesClient = client;
  await alizarin.graphManager.initialize({ defaultAllowAllNodegroups: true });
  const rdmCache = await alizarin.ensureWasmRdmCache();
  // The vocabulary goes into alizarin's cache as alizarin's own StaticCollection writes it.
  for (const id of collections.keys()) {
    if (!rdmCache.hasCollection(id)) rdmCache.addCollectionFromJson(id, JSON.stringify((await alizarin.RDM.retrieveCollection(id))._toRustCacheFormat()));
  }

  const models = new Map(), instances = new Map(), displays = new Map();
  /** A record's values as alizarin displays them in `lang`: `{<group alias>: [{<alias>: value}]}`. */
  async function display(id, lang) {
    const key = `${id}|${lang}`;
    if (displays.has(key)) return displays.get(key);
    const rec = records.get(id);
    if (!rec) return null;
    const gid = rec.resourceinstance.graph_id;
    if (!models.has(gid)) models.set(gid, await alizarin.graphManager.loadGraph(gid));
    if (!instances.has(id)) instances.set(id, await models.get(gid).find(id));
    alizarin.setCurrentLanguage(lang);
    const out = (await instances.get(id).forDisplayJson(true, lang)).root ?? {};
    displays.set(key, out);
    return out;
  }
  /** A concept's label as alizarin's vocabulary cache gives it for `lang` (its own fallback: English, then its first). */
  const conceptLabel = (collection, concept, lang) => rdmCache.lookupLabel(collection, concept, lang) ?? null;

  /** RM's names of models, fields and field groups in `lang` (`Compiler.schemaLabels`). */
  const schemaCache = new Map();
  function schema(lang) {
    if (!schemaCache.has(lang)) { compiler.setLanguages(JSON.stringify([lang]), !!views.concept_labels); schemaCache.set(lang, JSON.parse(compiler.schemaLabels())); }
    return schemaCache.get(lang);
  }
  /** Run `fn(compiler)` with RM's language preference set to `lang`. */
  function inLanguage(lang, fn) { compiler.setLanguages(JSON.stringify([lang]), !!views.concept_labels); return fn(compiler); }

  return {
    view, q, compiler, textIndex, caps, views, graphs, manifest, records, collections, labelRows, display, conceptLabel, schema, inLanguage,
    hasResources: !!views.resources,
    versions: { duckdb: duckVersion, alizarin: alizarin.version, tokenizer: textTokenizerId() },
    files: v.files.map(f => base + f),
  };
}
