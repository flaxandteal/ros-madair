// SPDX-License-Identifier: AGPL-3.0-or-later
// The review site's pages. Language is ONE argument, `?lang=ga|en|both` in the
// URL: it is handed to alizarin (record values, concept labels) and to RM
// (`Compiler.setLanguages`: model / field names, facet labels). "both" is two
// renders, one per language. What neither library selects by language is picked
// here and marked `page` beside it; each page ends with how it was rendered.

import * as engine from './engine.js';

const $ = (sel, root = document) => root.querySelector(sel);
function el(tag, attrs, ...kids) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs ?? {})) {
    if (v == null || v === false) continue;
    if (k === 'class') n.className = v;
    else if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else if (k === 'value') n.value = v;
    else n.setAttribute(k, v === true ? '' : v);
  }
  for (const k of kids.flat(Infinity)) if (k != null && k !== false) n.append(k.nodeType ? k : document.createTextNode(String(k)));
  return n;
}
/** `node.append` that skips what is absent (the DOM's own writes "null"). */
const add = (node, ...kids) => node.append(...kids.flat(Infinity).filter(k => k != null && k !== false));
const getJson = async p => (await fetch(new URL(p, document.baseURI))).json();

// ---- state: the URL is the source of truth ---------------------------------
const params = new URLSearchParams(location.search);
const state = {
  lang: ['ga', 'en', 'both'].includes(params.get('lang')) ? params.get('lang') : 'both',
  view: params.get('view') === 'keeper' ? 'keeper' : 'player',
};
const langs = () => (state.lang === 'both' ? ['en', 'ga'] : [state.lang]);
function setLang(lang) {
  state.lang = lang;
  const p = new URLSearchParams(location.search); p.set('lang', lang);
  history.replaceState(null, '', `?${p}${location.hash}`);
  document.documentElement.lang = lang === 'en' ? 'en' : 'ga';
  render();
}
function setView(view) {            // a different head: alizarin and duckdb start again
  const p = new URLSearchParams(location.search); p.set('lang', state.lang);
  if (view === 'keeper') p.set('view', 'keeper'); else p.delete('view');
  location.href = `?${p}${location.hash}`;
}
let ui = {}, site = {}, H = null, strings = [], questions = [], samples = {}, used = new Map();

// ---- one value, once per language -------------------------------------------
/** Chrome text: the interface string `key` in the language(s) shown. */
function T(key, ...subs) {
  const s = ui[key] ?? { en: key, ga: key };
  const text = l => subs.reduce((t, v, i) => t.replaceAll(`{${i}}`, v), s[l] ?? s.en);
  return el('span', { class: 'chrome' }, langs().map((l, i) => [i ? el('span', { class: 'sep' }, ' · ') : null, el('span', { lang: l }, text(l))]));
}
/** A data value rendered once per language: `fn(lang)` gives a node, a string or null. */
function perLang(fn, cls = '') {
  const both = state.lang === 'both';
  return el('div', { class: `bi ${both ? 'bi-both' : ''} ${cls}` }, langs().map(l => {
    const v = fn(l);
    return el('div', { class: 'bi-cell', lang: l }, both ? el('span', { class: 'tag' }, l.toUpperCase()) : null,
      v == null || v === '' ? el('span', { class: 'none' }, '—') : v);
  }));
}
/** Who chose the language of what is beside it. */
function by(who, note) {
  used.set(`${who}|${note}`, { who, note });
  return who === 'page' ? el('sup', { class: 'by by-page', title: note }, 'page') : null;
}
const BY = {
  tileString: () => by('alizarin', 'Text values of a record: alizarin, forDisplayJson(cascade, lang), over tiles read from the head by SQL.'),
  concept: () => by('alizarin', 'Concept values of a record: alizarin, WasmRdmCache.lookupLabel(collection, concept, lang), over the head\'s concept_labels.'),
  schema: () => by('rm', 'Model, field and field-group names: RM, Compiler.setLanguages([lang]) then Compiler.schemaLabels() (graph name, widget label, card name).'),
  facet: () => by('rm', 'Facet bucket labels and counts: RM, Compiler.setLanguages([lang]) then Compiler.compileFacets(); the statement runs in duckdb-wasm.'),
  vocab: () => by('rm', 'Preferred labels in vocabulary lists: RM, preferredLabelsSql([lang]) over the concept_labels view.'),
  name: () => by('page', 'Record names (headings, lists, link targets). The head holds ONE display name per record with no language tag (here the Irish one). The page shows instead the record\'s "label" field as alizarin renders it in the language asked: the page chose the field, alizarin the language.'),
  description: () => by('page', 'Record descriptions. The head holds ONE description per record (Irish). An English one, where the fixture has it, is taken by the page from the translator\'s string table; it is not in the head.'),
  vocabExtra: () => by('page', 'Collection names, alternative labels and scope notes: stored per language in concept_labels; the page filters the lang column itself (plain SQL).'),
  search: () => by('page', 'Search: the text index records no language per word, so a search matches both languages whatever lang is. The page works out which language a matched word is in by looking for it in each language\'s value.'),
};

// ---- names -------------------------------------------------------------------
const nodeBy = (gid, pred) => H.graphs[gid]?.nodes.find(pred);
async function recordName(id, lang) {
  const d = await H.display(id, lang);
  const v = d?.label_group?.[0]?.label;
  return (typeof v === 'string' && v) || H.records.get(id)?.resourceinstance.name || id;
}
async function names(ids) {       // {id: {en, ga}} for the languages shown
  const out = {};
  for (const id of ids) { out[id] = {}; for (const l of langs()) out[id][l] = H.records.has(id) ? await recordName(id, l) : null; }
  return out;
}
const recLink = (id, nm) => (H.records.has(id)
  ? el('a', { href: `#/r/${id}` }, perLang(l => nm[id]?.[l], 'inline'))
  : el('span', { class: 'none' }, T('rec.absent')));
const modelName = (gid, l) => H.schema(l)[gid]?.name ?? gid;
const fieldName = (gid, alias, l) => H.schema(l)[gid]?.fields?.[alias]?.name ?? alias;

// ---- pages ---------------------------------------------------------------------
const pages = {};

pages.about = async () => {
  const m = H.manifest;
  const sizes = site.size;
  return el('section', {},
    el('h1', {}, T('about.title')),
    ['about.draft', 'about.tier', 'about.engine', 'about.single'].map(k => el('p', { class: 'prose' }, T(k))),
    el('div', { class: 'trust' },
      el('h2', {}, T('trust.title')),
      el('p', { class: 'prose' }, el('strong', {}, T('trust.unsigned')), ' ', T('trust.unsigned.more')),
      el('dl', { class: 'facts' },
        el('dt', {}, T('trust.head')), el('dd', {}, state.view === 'keeper' ? T('view.keeper') : T('view.player')),
        el('dt', {}, 'snapshot_id'), el('dd', {}, el('code', {}, m.snapshot_id)),
        el('dt', {}, 'format_version'), el('dd', {}, String(m.format_version)),
        el('dt', {}, T('trust.tier')), el('dd', {}, m.tier ? el('code', {}, `${m.tier.name}: −${m.tier.exclude_models.length} model, −${m.tier.exclude_nodegroups.length} nodegroups`) : T('trust.notier')),
        el('dt', {}, T('trust.engines')), el('dd', {}, `DuckDB ${H.versions.duckdb} (duckdb-wasm ${site.build.duckdb_wasm}) · ros-madair ${site.build.ros_madair} (${H.versions.tokenizer}) · alizarin ${H.versions.alizarin}`),
        el('dt', {}, T('trust.build')), el('dd', {}, el('code', {}, `${site.build.commit} · ${site.build.date}`))),
      el('button', { id: 'hashcheck', onclick: checkHashes }, T('trust.check')),
      el('p', { id: 'hashresult', class: 'prose small' })),
    el('p', { class: 'small' }, T('about.size', String(sizes.files), (sizes.bytes / 1048576).toFixed(1))));
};
async function checkHashes() {
  const out = $('#hashresult'); out.textContent = '…';
  const arts = H.manifest.artifacts ?? [];
  let ok = 0; const bad = [];
  for (const a of arts) {
    const buf = await (await fetch(new URL(`${state.view}/head/${a.path}`, document.baseURI), { cache: 'no-store' })).arrayBuffer();
    const hex = [...new Uint8Array(await crypto.subtle.digest('SHA-256', buf))].map(b => b.toString(16).padStart(2, '0')).join('');
    if (hex === a.sha256 && buf.byteLength === a.bytes) ok++; else bad.push(a.path);
  }
  out.replaceChildren(T('trust.checked', String(ok), String(arts.length)), bad.length ? ` ✗ ${bad.join(', ')}` : '');
}

pages.browse = async () => {
  const counts = Object.fromEntries((await H.q('SELECT graph_id, count(*)::INT AS n FROM resources GROUP BY graph_id', 'page', 'records per model')).map(r => [r.graph_id, r.n]));
  const pref = {};
  for (const l of langs()) pref[l] = Object.fromEntries((await H.q(engine.preferredLabelsSql(JSON.stringify([l])), 'rm', `preferredLabelsSql(["${l}"])`)).map(r => [r.concept_id, r]));
  const rows = H.labelRows;
  const pick = (cid, kind, l, coll) => rows.filter(r => r.concept_id === cid && r.kind === kind && r.lang === l && (!coll || r.collection_id === coll)).map(r => r.text);
  const colls = [...H.collections.values()];
  return el('section', {},
    el('h1', {}, T('browse.models'), BY.schema()),
    el('ul', { class: 'cards' }, Object.keys(H.graphs).map(gid => el('li', {},
      el('a', { href: `#/m/${gid}`, class: 'card' }, perLang(l => modelName(gid, l), 'title'), el('span', { class: 'count' }, String(counts[gid] ?? 0)))))),
    el('h1', {}, T('browse.vocab')),
    colls.map(c => el('div', { class: 'vocab' },
      el('h2', {}, perLang(l => pick(c.id, 'collection', l)[0], 'inline'), BY.vocabExtra()),
      el('table', { class: 'terms' }, Object.keys(c.concepts).map(cid => el('tr', {},
        el('th', {}, perLang(l => pref[l][cid]?.label, 'title'), BY.vocab()),
        el('td', {}, perLang(l => {
          const alts = pick(cid, 'alt', l, c.id), note = pick(cid, 'note', l, c.id);
          return alts.length || note.length ? el('span', {}, alts.length ? el('span', { class: 'alt' }, alts.join(', ')) : null, note.map(n => el('span', { class: 'note' }, n))) : null;
        }))))))));
};

pages.m = async gid => {
  const g = H.graphs[gid];
  if (!g) return el('p', {}, T('rec.absent'));
  const ids = [...H.records.values()].filter(r => r.resourceinstance.graph_id === gid).map(r => r.resourceinstance.resourceinstanceid);
  const nm = await names(ids);
  const list = el('ul', { class: 'records' });
  const fill = keep => list.replaceChildren(...ids.filter(id => !keep || keep.has(id)).map(id => el('li', {}, recLink(id, nm))));
  fill(null);
  // Facets: RM compiles them, once per language shown.
  const facetBox = el('div', { class: 'facets' });
  for (const n of g.nodes.filter(n => n.datatype === 'reference')) {
    const res = {};
    for (const l of langs()) {
      const plan = H.inLanguage(l, c => c.compileFacets(JSON.stringify({ model: gid, measures: ['select_ids'] }), JSON.stringify([{ concept: { field: n.alias } }]), ...H.caps.slice(0, 5), H.hasResources, false));
      const raw = await H.q(plan.sql, 'rm', `compileFacets (${n.alias}, lang ${l})`);
      res[l] = JSON.parse(plan.assemble(JSON.stringify(raw.map(r => ({ facet: String(r.facet), row_kind: r.row_kind, key: r.key ?? null, label: r.label ?? null, n: String(r.n) }))))).facets[0];
    }
    const first = res[langs()[0]];
    facetBox.append(el('div', { class: 'facet' },
      el('h3', {}, perLang(l => fieldName(gid, n.alias, l), 'inline'), BY.facet()),
      el('div', { class: 'chips' }, first.buckets.map((b, i) => {
        const key = b.key?.concept ?? b.key;
        return el('button', { class: 'chip', onclick: async ev => {
          const on = ev.currentTarget.classList.toggle('on');
          facetBox.querySelectorAll('.chip.on').forEach(x => x !== ev.currentTarget && x.classList.remove('on'));
          if (!on) return fill(null);
          const sql = H.compiler.compile(JSON.stringify({ model: gid, measures: ['select_ids'], where: { concept: { path: n.alias, op: 'descendant_or_self_of', value: key } } }), ...H.caps);
          fill(new Set((await H.q(sql, 'rm', `compile (${n.alias} = concept)`)).map(r => r.resource_id)));
        } }, perLang(l => res[l].buckets[i]?.label, 'inline'), el('span', { class: 'count' }, String(b.count)));
      }))));
  }
  return el('section', {},
    el('p', { class: 'crumbs' }, el('a', { href: '#/browse' }, T('nav.browse'))),
    el('h1', {}, perLang(l => modelName(gid, l), 'inline'), BY.schema()),
    facetBox, el('h2', {}, T('browse.records'), BY.name()), list);
};

pages.r = async id => {
  const rec = H.records.get(id);
  if (!rec) return el('section', {}, el('h1', {}, T('rec.absent')), el('p', { class: 'prose' }, T('rec.absent.more')));
  const gid = rec.resourceinstance.graph_id, g = H.graphs[gid];
  const disp = {}; for (const l of langs()) disp[l] = await H.display(id, l);
  // What it points at and what points at it: from the tiles and the edge store.
  const out = [];
  for (const t of rec.tiles) for (const [nodeId, v] of Object.entries(t.data)) {
    const n = nodeBy(gid, x => x.nodeid === nodeId);
    if (n && n.datatype.startsWith('resource-instance')) for (const x of [].concat(v ?? [])) if (x?.resourceId) out.push({ alias: n.alias, to: x.resourceId });
  }
  const inn = await H.q(`SELECT src_resource, src_node FROM edges WHERE target_resource = ${engine.lit(id)} ORDER BY src_node, src_resource`, 'page', 'what points at this record');
  const srcOf = r => { const gg = H.records.get(r.src_resource)?.resourceinstance.graph_id; return { gid: gg, alias: nodeBy(gg, x => x.nodeid === r.src_node)?.alias }; };
  // Timeline: this record's dates and those of the events one link away.
  const isEvent = x => (H.graphs[H.records.get(x)?.resourceinstance.graph_id]?.root?.ontologyclass ?? []).some(c => /E5_Event/.test(c));
  const near = [...new Set([id, ...out.map(o => o.to), ...inn.map(r => r.src_resource)].filter(x => x === id || isEvent(x)))];
  const ordered = await H.q(`SELECT resource_id, node_id, q_lo, q_hi, approximate, uncertain FROM ordered_index WHERE resource_id IN (${near.map(engine.lit)})`, 'page', 'dated values');
  const dated = [];
  for (const rid of near) {
    const r = H.records.get(rid); if (!r) continue;
    for (const t of r.tiles) for (const [nodeId, v] of Object.entries(t.data)) {
      const n = nodeBy(r.resourceinstance.graph_id, x => x.nodeid === nodeId);
      if (!n || !['edtf', 'date'].includes(n.datatype) || v == null) continue;
      const o = ordered.find(x => x.resource_id === rid && x.node_id === nodeId);
      const tie = rid === id ? null : (out.find(x => x.to === rid) ? { dir: 'out', alias: out.find(x => x.to === rid).alias, gid } : (() => { const s = srcOf(inn.find(x => x.src_resource === rid)); return { dir: 'in', ...s }; })());
      dated.push({ rid, raw: String(v), lo: o?.q_lo ?? null, gid: r.resourceinstance.graph_id, alias: n.alias, tie });
    }
  }
  dated.sort((a, b) => (a.lo == null) - (b.lo == null) || a.lo - b.lo);
  const nm = await names([id, ...out.map(o => o.to), ...inn.map(r => r.src_resource), ...near]);
  const tableDesc = strings.find(s => s.id.startsWith('record/') && s.id.endsWith('/description') && s.where?.some(w => w.resource === id));

  const fields = el('dl', { class: 'fields' });
  for (const n of g.nodes.filter(n => n.datatype !== 'semantic' && n.alias)) {
    const groupAlias = nodeBy(gid, x => x.nodeid === n.nodegroup_id)?.alias;
    const vals = l => (disp[l]?.[groupAlias] ?? []).map(t => t?.[n.alias]).filter(v => v != null && v !== '');
    if (!langs().some(l => vals(l).length)) continue;
    let dd;
    if (n.datatype === 'reference' || n.datatype.startsWith('concept')) {
      const coll = n.config?.controlledList ?? n.config?.rdmCollection;
      dd = el('dd', {}, perLang(l => vals(l).flat().map(c => H.conceptLabel(coll, c, l) ?? c).join(', ')), BY.concept());
    } else if (n.datatype.startsWith('resource-instance')) {
      dd = el('dd', {}, out.filter(o => o.alias === n.alias).map(o => recLink(o.to, nm)), BY.name());
    } else if (n.datatype === 'string') {
      dd = el('dd', { class: 'text' }, perLang(l => vals(l).join(' · ')), BY.tileString());
    } else dd = el('dd', {}, el('code', {}, vals(langs()[0]).join(', ')));
    fields.append(el('dt', {}, perLang(l => fieldName(gid, n.alias, l), 'inline'), BY.schema()), dd);
  }
  return el('section', {},
    el('p', { class: 'crumbs' }, el('a', { href: '#/browse' }, T('nav.browse')), ' › ', el('a', { href: `#/m/${gid}` }, perLang(l => modelName(gid, l), 'inline'))),
    el('h1', { class: 'recname' }, perLang(l => nm[id][l], 'title'), BY.name()),
    el('div', { class: 'desc' }, perLang(l => (l === 'ga' ? rec.resourceinstance.descriptors.description : (tableDesc && !tableDesc.new ? tableDesc.source : null)) || null), BY.description()),
    el('h2', {}, T('rec.fields')), fields,
    el('h2', {}, T('rec.linkedfrom')),
    inn.length ? el('ul', { class: 'links' }, inn.map(r => { const s = srcOf(r); return el('li', {}, recLink(r.src_resource, nm), el('span', { class: 'pred' }, ' —', perLang(l => fieldName(s.gid, s.alias, l), 'inline'), '→ ', T('rec.this'))); })) : el('p', { class: 'none' }, '—'),
    el('h2', {}, T('rec.timeline')),
    dated.length ? el('ol', { class: 'timeline' }, dated.map(d => el('li', { class: d.lo == null ? 'undated' : '' },
      el('code', { class: 'when' }, d.raw), d.lo == null ? el('span', { class: 'tag warn' }, T('rec.undated')) : null,
      el('span', {}, d.rid === id ? perLang(l => fieldName(d.gid, d.alias, l), 'inline') : recLink(d.rid, nm)),
      d.tie ? el('span', { class: 'pred' }, d.tie.dir === 'out' ? [T('rec.this'), ' —', perLang(l => fieldName(d.tie.gid, d.tie.alias, l), 'inline'), '→'] : ['—', perLang(l => fieldName(d.tie.gid, d.tie.alias, l), 'inline'), '→ ', T('rec.this')]) : null))) : el('p', { class: 'none' }, '—'),
    el('p', { class: 'small' }, el('code', {}, id), ' · ', T('rec.rmname'), ' ', el('q', {}, rec.resourceinstance.name)));
};

// Undo an initial mutation, crudely (lenition, eclipsis, h- and t-prefixes). PAGE-SIDE: RM does not do this.
function demutate(t) {
  return t.replace(/^(bhf)(?=.)/, 'f').replace(/^(mb|gc|nd|ng|bp|dt)(?=.)/, m => m[1]).replace(/^ts(?=.)/, 's')
    .replace(/^([bcdfgmpst])h(?=.)/, '$1').replace(/^[hn](?=[aeiou])/, '');
}
function lev(a, b) {
  const d = Array.from({ length: a.length + 1 }, (_, i) => [i, ...Array(b.length).fill(0)]);
  for (let j = 1; j <= b.length; j++) d[0][j] = j;
  for (let i = 1; i <= a.length; i++) for (let j = 1; j <= b.length; j++) d[i][j] = Math.min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + (a[i - 1] !== b[j - 1]));
  return d[a.length][b.length];
}
let allTerms = null;
pages.search = async arg => {
  const q0 = decodeURIComponent(arg ?? '');
  const input = el('input', { type: 'search', id: 'q', value: q0, placeholder: 'bhFarantóirí, láimh, Thúr Chaeil…', autocomplete: 'off', autocapitalize: 'off', spellcheck: 'false', lang: 'ga' });
  const prefix = el('input', { type: 'checkbox', id: 'prefix' });
  const namesOnly = el('input', { type: 'checkbox', id: 'namesonly' });
  const results = el('div', { id: 'results' });
  const go = async () => {
    const text = input.value.trim();
    history.replaceState(null, '', `${location.search}#/search/${encodeURIComponent(text)}`);
    results.replaceChildren();
    if (!text) return;
    const toks = engine.tokenize(text);
    const opts = { limit: 30, prefix: prefix.checked, ...(namesOnly.checked ? { fields: [{ descriptor: 'name' }] } : {}) };
    let hits = [], err = null;
    try {
      const sql = H.compiler.compileSearch(text, JSON.stringify(opts), H.textIndex, ...H.caps);
      hits = sql ? await H.q(sql, 'rm', `compileSearch(${JSON.stringify(text)})`) : [];
    } catch (e) { err = String(e.message ?? e); }
    allTerms ??= await H.q('SELECT term, count(DISTINCT resource_id)::INT AS n FROM text_index GROUP BY term', 'page', 'every term of the index (for the near-form hints)');
    const termN = Object.fromEntries(allTerms.map(r => [r.term, r.n]));
    // Per word: is it in the index as written; what is near it (page-side guess).
    const diag = el('table', { class: 'diag' }, el('tr', {}, el('th', {}, T('search.word')), el('th', {}, T('search.inindex')), el('th', {}, T('search.near'))),
      toks.map(t => {
        const near = allTerms.filter(r => r.term !== t && (demutate(r.term) === demutate(t) || (t.length > 3 && lev(demutate(r.term), demutate(t)) <= (t.length > 6 ? 2 : 1)))).slice(0, 8);
        return el('tr', {}, el('td', {}, el('code', {}, t)), el('td', { class: termN[t] ? 'yes' : 'no' }, termN[t] ? T('search.records', String(termN[t])) : T('search.notthere')),
          el('td', {}, near.map(r => el('button', { class: 'chip', onclick: () => { input.value = r.term; go(); } }, el('code', {}, r.term), el('span', { class: 'count' }, String(r.n))))));
      }));
    const post = hits.length ? await H.q(`SELECT resource_id, term, nodegroup_id, node_id FROM text_index WHERE resource_id IN (${hits.map(h => engine.lit(h.resource_id))}) AND (${toks.map(t => (prefix.checked ? `starts_with(term, ${engine.lit(t)})` : `term = ${engine.lit(t)}`)).join(' OR ')})`, 'page', 'which postings matched') : [];
    const nm = await names(hits.map(h => h.resource_id));
    const where = [];
    for (const h of hits) {
      const rec = H.records.get(h.resource_id), gid = rec.resourceinstance.graph_id, found = [];
      for (const p of post.filter(p => p.resource_id === h.resource_id)) {
        // The stored words that fold to the matched term, per language.
        const sources = p.nodegroup_id === '__descriptor'
          ? [{ lang: 'ga', text: p.node_id === '__name' ? rec.resourceinstance.name : rec.resourceinstance.descriptors.description, field: null, what: p.node_id === '__name' ? 'search.inname' : 'search.indesc' }]
          : rec.tiles.flatMap(t => Object.entries(t.data).filter(([k]) => k === p.node_id).flatMap(([k, v]) => Object.entries(v ?? {}).map(([lang, x]) => ({ lang, text: x?.value, field: nodeBy(gid, n => n.nodeid === k)?.alias }))));
        for (const s of sources) for (const w of String(s.text ?? '').split(/[^\p{L}\p{N}]+/u)) if (w && engine.tokenize(w)[0] === p.term && !found.some(f => f.w === w && f.lang === s.lang && f.field === s.field)) found.push({ ...s, w, term: p.term });
      }
      where.push(found);
    }
    add(results,
      el('p', { class: 'small' }, T('search.tokens'), ' ', toks.map(t => el('code', { class: 'tok' }, t)), ' · ', T('search.and')),
      diag, el('p', { class: 'small hint' }, T('search.nearnote')),
      err ? el('p', { class: 'warn' }, err) : null,
      el('h2', {}, T('search.hits', String(hits.length)), BY.search()),
      el('ol', { class: 'hits' }, hits.map((h, i) => el('li', {}, recLink(h.resource_id, nm), el('span', { class: 'score' }, `BM25 ${Number(h.score).toFixed(3)}`),
        el('ul', { class: 'matched' }, where[i].map(f => el('li', {}, el('mark', { lang: f.lang }, f.w), el('span', { class: 'tag' }, f.lang.toUpperCase()), ' ',
          f.field ? perLang(l => fieldName(H.records.get(h.resource_id).resourceinstance.graph_id, f.field, l), 'inline') : T(f.what), ' ', el('code', { class: 'tok' }, f.term))))))));
    renderHow();
  };
  input.addEventListener('keydown', e => e.key === 'Enter' && go());
  const tries = ['bhFarantóirí', 'Farantóirí', 'theitheadh', 'teitheadh', 'láimh', 'lámh', 'harm', 'claímh', 'Thúr Chaeil', 'mBaile', 'hEascainne', 'eascann', 'tSráid', 'tsruth', 'Áit', 'ferrymen'];
  const page = el('section', {},
    el('h1', {}, T('search.title')),
    el('p', { class: 'prose' }, T('search.what')),
    el('div', { class: 'searchbar' }, input, el('button', { onclick: go }, T('nav.search'))),
    el('p', { class: 'opts' }, el('label', {}, prefix, ' ', T('search.prefix')), ' ', el('label', {}, namesOnly, ' ', T('search.namesonly'))),
    el('p', { class: 'chips' }, T('search.try'), ' ', tries.map(w => el('button', { class: 'chip', lang: 'ga', onclick: () => { input.value = w; go(); } }, w))),
    results);
  if (q0) queueMicrotask(go);
  return page;
};

// ---- review --------------------------------------------------------------------
const STORE = 'rm-irish-review/1';
let review = { items: {}, reviewer: '' };
try { review = { ...review, ...JSON.parse(localStorage.getItem(STORE) ?? '{}') }; } catch { /* private mode: nothing kept */ }
let saveFailed = false;
function save() { try { localStorage.setItem(STORE, JSON.stringify(review)); saveFailed = false; } catch { saveFailed = true; } const w = $('#savewarn'); if (w) w.hidden = !saveFailed; }
function touch(item, patch) {
  const cur = review.items[item.id] ?? {};
  const next = { ...cur, ...patch, was: item.ga, source: item.source, updated: new Date().toISOString() };
  if (!next.status && !next.ga && !next.note) delete review.items[item.id]; else review.items[item.id] = next;
  save(); progress();
}
function progress() {
  const p = $('#progress'); if (!p) return;
  const all = reviewables();
  const done = all.filter(s => review.items[s.id]?.status).length, change = all.filter(s => review.items[s.id]?.status === 'change').length;
  p.replaceChildren(T('review.progress', String(done), String(all.length), String(change)));
}
const reviewables = () => [...strings, ...questions, ...Object.entries(ui).map(([k, v]) => ({ id: `ui/${k}`, group: 'ui', source: v.en, ga: v.ga, doubt: v.doubt ?? '' })), ...(samples.runs ?? []).flatMap(r => r.items)];
function reviewCard(item, extra) {
  const cur = () => review.items[item.id] ?? {};
  const stale = cur().was != null && cur().was !== item.ga;
  const card = el('article', { class: `rv ${item.doubt ? 'flagged' : ''} ${cur().status ?? ''}`, 'data-id': item.id });
  const radio = (val, key) => el('label', { class: `pill ${val}` }, el('input', { type: 'radio', name: `st-${item.id}`, value: val, checked: cur().status === val,
    onclick: e => { const on = cur().status !== val; e.target.checked = on; touch(item, { status: on ? val : undefined }); card.classList.remove('ok', 'change'); if (on) card.classList.add(val); } }), ' ', T(key));
  const fix = el('textarea', { rows: '2', lang: 'ga', placeholder: item.ga, spellcheck: 'false', oninput: e => touch(item, { ga: e.target.value || undefined }) }); fix.value = cur().ga ?? '';
  const note = el('textarea', { rows: '1', class: 'notebox', oninput: e => touch(item, { note: e.target.value || undefined }) }); note.value = cur().note ?? '';
  add(card,
    el('div', { class: 'rv-pair' },
      el('div', { class: 'rv-src', lang: 'en' }, el('span', { class: 'tag' }, item.new ? 'EN gloss' : (item.meant ? 'meant' : 'EN')), item.new ? item.source.replace(/^NEW: /, '') : (item.meant ?? item.source)),
      el('div', { class: 'rv-ga', lang: 'ga' }, el('span', { class: 'tag' }, 'GA'), item.ga)),
    item.new ? el('p', { class: 'small' }, T('review.new')) : null,
    item.withheld ? el('p', { class: 'small' }, el('span', { class: 'tag warn' }, T('review.withheld'))) : null,
    item.doubt ? el('p', { class: 'doubt' }, el('strong', {}, T('review.doubt')), ' ', item.doubt) : null,
    item.reviewed ? el('p', { class: 'small' }, el('span', { class: 'tag' }, `reviewed: ${item.reviewed.status}`), ' ', item.reviewed.note) : null,
    stale ? el('p', { class: 'warn small' }, T('review.stale'), ' ', el('q', {}, cur().was)) : null,
    extra ?? null,
    el('div', { class: 'rv-controls' }, radio('ok', 'review.ok'), radio('change', 'review.change'),
      el('button', { class: 'linkish', onclick: () => { fix.value = item.ga; touch(item, { ga: item.ga }); fix.focus(); } }, T('review.copy'))),
    el('label', { class: 'fld' }, T('review.corrected'), fix), el('label', { class: 'fld' }, T('review.note'), note),
    el('p', { class: 'rv-id' }, el('code', {}, item.id), (item.where ?? []).filter(w => w.resource && H.records.has(w.resource)).slice(0, 1).map(w => el('a', { href: `#/r/${w.resource}` }, ' ↗'))));
  return card;
}
const GROUPS = [['schema', 'review.g.schema'], ['vocabulary', 'review.g.vocab'], ['records', 'review.g.records'], ['rules', 'review.g.rules'], ['questions', 'review.g.questions'], ['ui', 'review.g.ui']];
let filter = { mode: 'all', text: '' };
pages.review = async () => {
  const items = reviewables().filter(s => !s.id.startsWith('sample/'));
  const nm = await names([...new Set(items.filter(s => s.group?.startsWith('record:')).map(s => s.group.slice(7)))].filter(id => H.records.has(id)));
  const body = el('div', {});
  const draw = () => {
    const keep = s => (filter.mode === 'all' || (filter.mode === 'flagged' && s.doubt) || (filter.mode === 'todo' && !review.items[s.id]?.status) || (filter.mode === 'change' && review.items[s.id]?.status === 'change'))
      && (!filter.text || `${s.source} ${s.ga} ${s.id} ${s.doubt}`.toLowerCase().includes(filter.text.toLowerCase()));
    body.replaceChildren(...GROUPS.map(([g, key]) => {
      const mine = items.filter(s => (g === 'records' ? s.group?.startsWith('record:') : s.group === g)).filter(keep);
      if (!mine.length) return null;
      const subs = g === 'records' ? [...new Set(mine.map(s => s.group))] : [null];
      return el('details', { class: 'group', open: true }, el('summary', {}, T(key), el('span', { class: 'count' }, String(mine.length))),
        subs.map(sub => [sub ? el('h3', {}, H.records.has(sub.slice(7)) ? recLink(sub.slice(7), nm) : el('code', {}, sub.slice(7))) : null, mine.filter(s => !sub || s.group === sub).map(s => reviewCard(s))]));
    }).filter(Boolean));
    if (!body.children.length) body.append(el('p', { class: 'none' }, '—'));
  };
  const modeBtn = (m, key) => el('button', { class: `chip ${filter.mode === m ? 'on' : ''}`, 'data-mode': m, onclick: e => { filter.mode = m; e.currentTarget.parentNode.querySelectorAll('.chip').forEach(c => c.classList.toggle('on', c === e.currentTarget)); draw(); } }, T(key));
  const reviewer = el('input', { type: 'text', id: 'reviewer', value: review.reviewer ?? '', oninput: e => { review.reviewer = e.target.value; save(); } });
  const file = el('input', { type: 'file', id: 'importfile', accept: 'application/json,.json', hidden: true, onchange: async e => { const f = e.target.files[0]; if (f) { importReview(await f.text()); render(); } } });
  queueMicrotask(() => { draw(); progress(); });
  return el('section', {},
    el('h1', {}, T('review.title')), el('p', { class: 'prose' }, T('review.what')),
    state.view === 'player' && site.withheld_strings ? el('p', { class: 'small' }, T('review.more', String(site.withheld_strings)), ' ', el('button', { class: 'linkish', onclick: () => setView('keeper') }, T('view.keeper'))) : null,
    el('div', { class: 'toolbar' },
      el('div', { class: 'chips' }, modeBtn('all', 'review.f.all'), modeBtn('flagged', 'review.f.flagged'), modeBtn('todo', 'review.f.todo'), modeBtn('change', 'review.f.change')),
      el('input', { type: 'search', id: 'rvfilter', placeholder: '…', oninput: e => { filter.text = e.target.value; draw(); } }),
      el('p', { id: 'progress', class: 'small' }), el('p', { id: 'savewarn', class: 'warn small', hidden: !saveFailed }, T('review.nosave')),
      el('div', { class: 'io' }, el('label', { class: 'fld inline' }, T('review.reviewer'), reviewer),
        el('button', { id: 'export-json', onclick: () => download('irish-review.json', JSON.stringify(exportReview(), null, 1), 'application/json') }, T('review.export.json')),
        el('button', { id: 'export-md', onclick: () => download('irish-review.md', exportMarkdown(), 'text/markdown') }, T('review.export.md')),
        el('button', { id: 'import', onclick: () => file.click() }, T('review.import')), file)),
    body);
};
pages.samples = async () => {
  const qById = Object.fromEntries(questions.map(q => [q.id.slice(9), q]));
  queueMicrotask(progress);
  return el('section', {},
    el('h1', {}, T('samples.title')), el('p', { class: 'prose' }, T('samples.what')),
    el('details', { class: 'group' }, el('summary', {}, T('samples.impression')), el('ul', { class: 'prose', lang: 'en' }, (samples.impression ?? []).map(t => el('li', {}, t)))),
    el('p', { id: 'progress', class: 'small' }),
    (samples.runs ?? []).map(r => el('details', { class: 'group', open: true }, el('summary', {}, el('code', {}, r.run), ' ', el('span', { class: 'small' }, r.model)),
      r.items.map(s => reviewCard(s, qById[s.q] ? el('p', { class: 'small asked' }, el('strong', {}, s.q), ' ', el('span', { lang: 'ga' }, qById[s.q].ga)) : null)))));
};
function exportReview() {
  const known = Object.fromEntries(reviewables().map(s => [s.id, s]));
  return { format: 'rm-irish-review/1', exported_at: new Date().toISOString(), reviewer: review.reviewer ?? '',
    world: { build: site.build.commit, built: site.build.date, snapshot_player: site.views.player.snapshot_id, strings: strings.length + (site.withheld_strings ?? 0) },
    items: Object.fromEntries(Object.entries(review.items).sort().map(([id, r]) => [id, { status: r.status ?? null, ga: r.ga ?? null, note: r.note ?? '', was: r.was ?? known[id]?.ga ?? null, source: r.source ?? known[id]?.source ?? null, updated: r.updated }])) };
}
function exportMarkdown() {
  const x = exportReview(), esc = s => String(s ?? '').replace(/\|/g, '\\|').replace(/\n/g, ' ');
  const rows = Object.entries(x.items).map(([id, r]) => `| \`${id}\` | ${r.status ?? ''} | ${esc(r.source)} | ${esc(r.was)} | ${esc(r.ga)} | ${esc(r.note)} |`);
  return `# Irish review\n\nReviewer: ${x.reviewer || '—'} · exported ${x.exported_at} · build ${x.world.build}\n\n${rows.length} strings marked (${rows.filter(r => r.includes('| change |')).length} need a change).\n\n| id | status | source | draft | corrected | note |\n|---|---|---|---|---|---|\n${rows.join('\n')}\n`;
}
function importReview(text) {
  const x = JSON.parse(text);
  if (x.format !== 'rm-irish-review/1') return alert('not a review export (format)');
  let n = 0;
  for (const [id, r] of Object.entries(x.items ?? {})) {
    const cur = review.items[id];
    if (cur && cur.updated && r.updated && cur.updated >= r.updated) continue;   // the newer mark wins
    review.items[id] = { status: r.status ?? undefined, ga: r.ga ?? undefined, note: r.note || undefined, was: r.was, source: r.source, updated: r.updated };
    n++;
  }
  if (x.reviewer && !review.reviewer) review.reviewer = x.reviewer;
  save();
  document.body.dataset.imported = String(n);
}
function download(name, text, type) {
  const a = el('a', { href: URL.createObjectURL(new Blob([text], { type: `${type};charset=utf-8` })), download: name });
  document.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}
window.rmReview = { exportReview, exportMarkdown, importReview, get state() { return review; } };

// ---- shell -----------------------------------------------------------------------
function renderHow() {
  const box = $('#how'); if (!box) return;
  const order = { alizarin: 0, rm: 1, page: 2 };
  box.replaceChildren(el('summary', {}, T('how.title')),
    el('p', { class: 'small' }, T('how.lang'), ' ', el('code', {}, `?lang=${state.lang}`), ' → ', langs().map(l => el('code', { class: 'tok' }, l))),
    el('ul', {}, [...used.values()].sort((a, b) => order[a.who] - order[b.who]).map(u => el('li', {}, el('span', { class: `by by-${u.who}` }, u.who === 'rm' ? 'RM' : u.who), ' ', u.note))),
    el('details', {}, el('summary', {}, T('how.sql', String(engine.log.length))),
      el('ol', { class: 'sql' }, engine.log.slice(-40).map(s => el('li', {}, el('span', { class: `by by-${s.by}` }, s.by === 'rm' ? 'RM' : 'page'), ' ', s.what, ` · ${s.ms} ms · ${s.rows} rows`, el('pre', {}, s.sql.length > 1500 ? `${s.sql.slice(0, 1500)} …` : s.sql))))));
}
let rendering = 0;
async function render() {
  const mine = ++rendering;
  const [, name = 'about', ...rest] = location.hash.split('/');
  const page = pages[name] ?? pages.about;
  used = new Map();
  const nav = $('#nav');
  nav.replaceChildren(...[['about', 'nav.about'], ['browse', 'nav.browse'], ['search', 'nav.search'], ['review', 'nav.review'], ['samples', 'nav.samples']].map(([p, k]) =>
    el('a', { href: `#/${p}`, class: (p === name || (p === 'browse' && ['m', 'r'].includes(name))) ? 'on' : '' }, T(k))));
  $('#banner').replaceChildren(el('span', { lang: 'ga' }, ui['banner.draft'].ga), el('span', { lang: 'en' }, ui['banner.draft'].en));
  $('#langs').replaceChildren(...['en', 'ga', 'both'].map(l => el('button', { class: state.lang === l ? 'on' : '', 'data-lang': l, onclick: () => setLang(l) }, l === 'both' ? 'EN + GA' : l.toUpperCase())));
  $('#views').replaceChildren(el('button', { class: state.view === 'player' ? 'on' : '', 'data-view': 'player', onclick: () => state.view !== 'player' && setView('player') }, T('view.player')),
    el('button', { class: state.view === 'keeper' ? 'on' : '', 'data-view': 'keeper', onclick: () => state.view !== 'keeper' && setView('keeper') }, T('view.keeper')));
  $('#trustline').replaceChildren(T(state.view === 'keeper' ? 'trust.line.keeper' : 'trust.line.player'), ' ', el('code', {}, H.manifest.snapshot_id));
  const main = $('#main');
  main.setAttribute('aria-busy', 'true');
  let node;
  try { node = await page(rest.join('/')); } catch (e) { console.error(e); node = el('pre', { class: 'warn' }, String(e.stack ?? e)); }
  if (mine !== rendering) return;
  main.replaceChildren(node, el('details', { id: 'how', class: 'how' }));
  renderHow();
  main.removeAttribute('aria-busy');
  document.body.dataset.ready = `${name}|${state.lang}|${rest.join('/')}`;
}
async function start() {
  try {
    [ui, site, questions, samples] = await Promise.all(['data/ui.json', 'site.json', 'data/questions.json', 'data/samples.json'].map(getJson));
    strings = await getJson('data/strings.json');
    if (state.view === 'keeper') { strings = strings.concat(await getJson('keeper/strings.json')); site.views.keeper = await getJson('keeper/view.json'); }
    document.documentElement.lang = state.lang === 'en' ? 'en' : 'ga';
    $('#loading').replaceChildren(el('span', { lang: 'ga' }, ui['loading'].ga), ' · ', el('span', { lang: 'en' }, ui['loading'].en));
    H = await engine.open(state.view, site);
    window.rmSite = { H, engine, state };
    $('#loading').remove();
    window.addEventListener('hashchange', render);
    $('#theme').addEventListener('click', () => { const r = document.documentElement; const dark = r.dataset.theme ? r.dataset.theme === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches; r.dataset.theme = dark ? 'light' : 'dark'; try { localStorage.setItem('rm-theme', r.dataset.theme); } catch { /* not kept */ } });
    await render();
  } catch (e) {
    console.error(e);
    $('#loading').replaceChildren(el('pre', { class: 'warn' }, `The page could not start.\n${e.stack ?? e}`));
  }
}
start();
