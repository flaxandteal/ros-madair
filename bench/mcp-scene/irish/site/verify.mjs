#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Serve the built site from a SUBPATH (as github.io/<repo>/ does) with the
// range-capable logging server (serve.py), drive it in headless Chromium, and check it.
//   node verify.mjs --site <site dir> --tools <node_modules with playwright> --out <dir for results> --shots <dir>
//                   [--port 8791] [--subpath rm-irish-review]
// Exits 1 if any check fails. Writes <out>/verify.json and <out>/sample-export.json.
import { createRequire } from 'node:module';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const args = Object.fromEntries(process.argv.slice(2).reduce((a, x, i, all) => (x.startsWith('--') ? [...a, [x.slice(2), all[i + 1]]] : a), []));
const HERE = path.dirname(fileURLToPath(import.meta.url));
const SITE = path.resolve(args.site), OUT = path.resolve(args.out), SHOTS = path.resolve(args.shots);
const PORT = Number(args.port ?? 8791), SUB = args.subpath ?? 'rm-irish-review';
const playwright = createRequire(path.join(path.resolve(args.tools), 'x.js'))('playwright');
fs.mkdirSync(OUT, { recursive: true }); fs.mkdirSync(SHOTS, { recursive: true });
const root = path.join(OUT, 'serve-root');
fs.rmSync(root, { recursive: true, force: true }); fs.mkdirSync(root, { recursive: true });
fs.symlinkSync(SITE, path.join(root, SUB));
const logFile = path.join(OUT, 'requests.jsonl');
fs.rmSync(logFile, { force: true });
const server = spawn('python3', [path.join(HERE, 'serve.py'), String(PORT), root, logFile], { stdio: 'ignore' });
const readLog = () => (fs.existsSync(logFile) ? fs.readFileSync(logFile, 'utf8').split('\n').filter(Boolean).map(l => JSON.parse(l)).filter(r => !r.mark) : []);
const base = `http://127.0.0.1:${PORT}/${SUB}/`;
const checks = [], problems = [];
const check = (name, ok, detail = '') => { checks.push({ name, ok: !!ok, detail }); console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${detail ? ` — ${detail}` : ''}`); };
const result = { base, checks };
let browser;
try {
  for (let i = 0; i < 50; i++) { try { await fetch(base); break; } catch { await new Promise(r => setTimeout(r, 100)); } }
  browser = await playwright.chromium.launch({ headless: true });
  result.browser = browser.version();
  const watch = page => {
    page.on('console', m => { if (m.type() === 'error') problems.push(`console: ${m.text()}`); });
    page.on('pageerror', e => problems.push(`pageerror: ${e.message}`));
    page.on('requestfailed', r => problems.push(`requestfailed: ${r.url()} ${r.failure()?.errorText}`));
    page.on('request', r => { if (!r.url().startsWith(`http://127.0.0.1:${PORT}/${SUB}/`) && !r.url().startsWith('blob:') && !r.url().startsWith('data:')) problems.push(`request outside the site: ${r.url()}`); });
  };
  const ready = (page, want) => page.waitForFunction(w => document.body.dataset.ready === w && !document.querySelector('#main[aria-busy]'), want, { timeout: 120000 });
  const go = async (page, hash, lang) => { await page.evaluate(h => { location.hash = h; }, hash); const [, name, ...rest] = hash.split('/'); await ready(page, `${name}|${lang}|${rest.join('/')}`); };

  // ---- desktop -------------------------------------------------------------
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 }, acceptDownloads: true });
  const page = await ctx.newPage(); watch(page);
  const t0 = Date.now();
  await page.goto(`${base}?lang=both`);
  await ready(page, 'about|both|');
  await page.waitForTimeout(300);
  const first = readLog();
  result.firstLoad = { ms: Date.now() - t0, requests: first.length, bytes: first.reduce((n, r) => n + (r.bytes ?? 0), 0),
    ranged: first.filter(r => r.status === 206).length, notFound: first.filter(r => r.status === 404).map(r => r.path),
    byKind: Object.fromEntries(['head/', 'vendor/', 'pkg/', 'data/'].map(k => [k, first.filter(r => r.path.includes(`/${k}`)).length])) };
  check('page loads from a subpath', true, `${result.firstLoad.requests} requests, ${(result.firstLoad.bytes / 1048576).toFixed(1)} MiB, ${result.firstLoad.ranged} ranged`);
  check('no 404 on first load', result.firstLoad.notFound.length === 0, result.firstLoad.notFound.join(' '));
  check('persistent banner in both languages', await page.evaluate(() => { const b = document.querySelector('#banner'); return !!b.querySelector('[lang=ga]')?.textContent.includes('Dréacht meaisín') && !!b.querySelector('[lang=en]')?.textContent.includes('unchecked machine draft'); }));
  check('trust line says unsigned', (await page.textContent('#trustline')).includes('Unsigned'));
  await page.click('#hashcheck'); await page.waitForFunction(() => /\d+ of \d+ files/.test(document.querySelector('#hashresult').textContent), null, { timeout: 60000 });
  const hash = await page.textContent('#hashresult'); const hm = /(\d+) of (\d+) files/.exec(hash);
  check('file hashes match the manifest', hm && hm[1] === hm[2] && Number(hm[2]) > 0, hm?.[0]);
  await page.screenshot({ path: path.join(SHOTS, 'desktop-about-both.png'), fullPage: true });

  // ---- the language argument -------------------------------------------------
  const versions = await page.evaluate(() => window.rmSite.H.versions);
  result.versions = versions;
  const person1 = '61000000-0000-4000-8000-000000000001';
  const seen = {};
  for (const lang of ['en', 'ga', 'both']) {
    await page.click(`#langs [data-lang="${lang}"]`);
    await go(page, `#/r/${person1}`, lang);
    seen[lang] = await page.evaluate(() => ({ url: location.search, h1: document.querySelector('h1.recname').innerText, fields: document.querySelector('.fields').innerText, nav: document.querySelector('#nav').innerText, htmlLang: document.documentElement.lang }));
  }
  check('toggle sets ?lang= in the URL', seen.en.url.includes('lang=en') && seen.ga.url.includes('lang=ga') && seen.both.url.includes('lang=both'));
  check('EN shows the English name and values (alizarin, lang=en)', seen.en.h1.includes('Brannoc Reed') && !seen.en.h1.includes('Ó Riada') && seen.en.fields.includes('Old Bran') && seen.en.fields.includes('Innkeeper') && seen.en.fields.includes('Role'), seen.en.h1);
  check('GA shows the Irish name and values (alizarin, lang=ga)', seen.ga.h1.includes('Brannoc Ó Riada') && !seen.ga.h1.includes('Reed') && seen.ga.fields.includes('Sean-Bhran') && seen.ga.fields.includes('Óstóir') && seen.ga.fields.includes('Ról'), seen.ga.h1);
  check('both shows two renders side by side', seen.both.h1.includes('Brannoc Reed') && seen.both.h1.includes('Brannoc Ó Riada') && seen.both.fields.includes('Old Bran') && seen.both.fields.includes('Sean-Bhran'));
  check('chrome follows the language', seen.en.nav.includes('Browse') && !seen.en.nav.includes('Brabhsáil') && seen.ga.nav.includes('Brabhsáil') && !seen.ga.nav.includes('Browse'));
  await page.reload(); await ready(page, `r|both|${person1}`);
  check('the language survives a reload (URL is the state)', (await page.evaluate(() => document.querySelector('h1.recname').innerText)).includes('Ó Riada'));
  const p2 = await ctx.newPage(); watch(p2);
  await p2.goto(`${base}?lang=ga#/m/b1000000-0000-4000-8000-0000000000a0`); await ready(p2, 'm|ga|b1000000-0000-4000-8000-0000000000a0');
  const gaFacet = await p2.evaluate(() => ({ chips: document.querySelector('.facets').innerText, h1: document.querySelector('h1').innerText }));
  await p2.goto(`${base}?lang=en#/m/b1000000-0000-4000-8000-0000000000a0`); await p2.reload(); await ready(p2, 'm|en|b1000000-0000-4000-8000-0000000000a0');
  const enFacet = await p2.evaluate(() => ({ chips: document.querySelector('.facets').innerText, h1: document.querySelector('h1').innerText }));
  check('RM facet labels follow lang (Compiler.setLanguages)', gaFacet.chips.includes('Óstóir') && !gaFacet.chips.includes('Innkeeper') && enFacet.chips.includes('Innkeeper') && !enFacet.chips.includes('Óstóir'), `${gaFacet.chips.replace(/\s+/g, ' ')} / ${enFacet.chips.replace(/\s+/g, ' ')}`);
  check('RM model names follow lang (Compiler.schemaLabels)', gaFacet.h1.includes('Duine') && enFacet.h1.includes('Person'));
  await p2.click('.chip'); await p2.waitForTimeout(600);
  check('a facet chip filters the list (Compiler.compile)', (await p2.locator('.records li').count()) < 5);
  await p2.close();

  // ---- every page of the browse ------------------------------------------------
  await go(page, '#/browse', 'both');
  const fadas = await page.evaluate(() => document.querySelector('#main').innerText);
  check('fadas render (Áit, Róil, Cineálacha Áite)', ['Áit', 'Róil', 'Cineálacha Áite', 'Óstóir'].every(w => fadas.includes(w)));
  await page.screenshot({ path: path.join(SHOTS, 'desktop-browse-both.png'), fullPage: true });
  const world = await page.evaluate(() => ({ models: Object.keys(window.rmSite.H.graphs), records: [...window.rmSite.H.records.keys()] }));
  check('player view: 5 models, 20 records', world.models.length === 5 && world.records.length === 20, `${world.models.length} models, ${world.records.length} records`);
  let bad = [];
  for (const g of world.models) { await go(page, `#/m/${g}`, 'both'); if (!(await page.locator('.records li').count())) bad.push(g); }
  check('every model page lists records', bad.length === 0, bad.join(' '));
  bad = [];
  for (const r of world.records) {
    await go(page, `#/r/${r}`, 'both');
    const s = await page.evaluate(() => ({ h1: document.querySelector('h1.recname')?.innerText ?? '', fields: document.querySelectorAll('.fields dt').length, err: !!document.querySelector('#main pre.warn'), how: document.querySelectorAll('#how li').length }));
    if (!s.h1.trim() || !s.fields || s.err || !s.how || /\bnull\b|\bundefined\b|\[object /.test(await page.evaluate(() => document.querySelector('#main').innerText))) bad.push(r);
  }
  check(`every record page renders (${world.records.length})`, bad.length === 0, bad.join(' '));
  await go(page, '#/r/62000000-0000-4000-8000-000000000002', 'both');
  const eel = await page.evaluate(() => document.querySelector('#main').innerText);
  check('record page: links in, timeline, undated value', eel.includes('Féasta an Bhunaithe') && eel.includes('0812-03') && eel.includes('some night after rain') && eel.includes('Brannoc'));
  await page.evaluate(() => document.querySelector('#how').setAttribute('open', ''));
  await page.screenshot({ path: path.join(SHOTS, 'desktop-record-both.png'), fullPage: true });
  await go(page, '#/r/63000000-0000-4000-8000-000000000002', 'both');
  await page.screenshot({ path: path.join(SHOTS, 'desktop-event-both.png'), fullPage: true });

  // ---- search --------------------------------------------------------------------
  const forms = ['bhFarantóirí', 'Farantóirí', 'theitheadh', 'teitheadh', 'láimh', 'lámh', 'harm', 'arm', 'claímh', 'claíomh', 'Thúr Chaeil', 'mBaile', 'hEascainne', 'eascann', 'tSráid', 'tsruth', 'Áit', 'áth', 'ferrymen'];
  result.search = {};
  for (const f of forms) {
    await go(page, `#/search/${encodeURIComponent(f)}`, 'both');
    await page.waitForFunction(() => document.querySelector('#results h2'), null, { timeout: 30000 });
    result.search[f] = await page.evaluate(() => ({ tokens: [...document.querySelectorAll('#results > p .tok')].map(x => x.textContent), hits: document.querySelectorAll('.hits > li').length,
      matched: [...document.querySelectorAll('.matched mark')].slice(0, 4).map(x => x.textContent), near: [...document.querySelectorAll('.diag .chip code')].slice(0, 5).map(x => x.textContent) }));
  }
  const irishHits = forms.filter(f => f !== 'ferrymen' && result.search[f].hits > 0);
  check('search returns records for at least five Irish forms', irishHits.length >= 5, irishHits.map(f => `${f}:${result.search[f].hits}`).join(' '));
  check('a stored mutated form matches only as written', result.search['bhFarantóirí'].hits > 0 && result.search['bhFarantóirí'].matched.includes('bhFarantóirí'), JSON.stringify(result.search['bhFarantóirí']));
  check('an unstored inflected form misses and the page offers the near form', result.search['láimh'].hits === 0 && result.search['láimh'].near.includes('lamh'), JSON.stringify(result.search['láimh']));
  check('tokeniser folds fadas and keeps the mutation', JSON.stringify(result.search['tSráid'].tokens) === '["tsraid"]' && JSON.stringify(result.search['Áit'].tokens) === '["ait"]');
  await go(page, `#/search/${encodeURIComponent('láimh')}`, 'both'); await page.waitForSelector('#results h2');
  check('no stray null / undefined text on the search page', !/\bnull\b|\bundefined\b|\[object /.test(await page.evaluate(() => document.querySelector('#main').innerText)));
  await page.screenshot({ path: path.join(SHOTS, 'desktop-search-miss.png'), fullPage: true });
  await go(page, `#/search/${encodeURIComponent('bhFarantóirí')}`, 'both'); await page.waitForSelector('#results .hits li');
  await page.screenshot({ path: path.join(SHOTS, 'desktop-search-hit.png'), fullPage: true });

  // ---- review: mark, export, wipe, import -------------------------------------------
  await go(page, '#/review', 'both');
  const counts = await page.evaluate(() => ({ cards: document.querySelectorAll('.rv').length, flagged: document.querySelectorAll('.rv.flagged').length }));
  check('review lists every player-tier string, question and interface string', counts.cards === 82 + 26 + 88, `${counts.cards} cards, ${counts.flagged} flagged`);
  check('no stray null / undefined text on the review page', !/\bnull\b|\bundefined\b|\[object /.test(await page.evaluate(() => document.querySelector('#main').innerText)));
  await page.click('[data-mode="flagged"]');
  const onlyFlagged = await page.evaluate(() => ({ cards: document.querySelectorAll('.rv').length, flagged: document.querySelectorAll('.rv.flagged').length }));
  check('"flagged only" filter', onlyFlagged.cards === counts.flagged && onlyFlagged.cards > 0, `${onlyFlagged.cards}`);
  await page.click('[data-mode="all"]');
  const card = id => page.locator(`.rv[data-id="${id}"]`);
  await card('concept/Ferryman').locator('.pill.change input').check();
  await card('concept/Ferryman').locator('textarea').first().fill('Fear farantóireachta');
  await card('concept/Ferryman').locator('textarea.notebox').fill('rare word; this is what we say');
  await card('model/Place').locator('.pill.ok input').check();
  await card('record/place/03/name').locator('.pill.change input').check();
  await card('record/place/03/name').locator('textarea').first().fill('Túr Caeil');
  await card('string/299ae85410').locator('.pill.change input').check();
  await card('string/299ae85410').locator('textarea').first().fill('Le háth a thrasnú agus tuile ann, tá sábháil STR de dhíth; má theipeann ar an charachtar, scuabtar ar shiúl leis an tsruth é.');
  await card('question/C10').locator('.pill.change input').check();
  await card('question/C10').locator('textarea').first().fill('Cad iad na túir atá ann, agus cé acu atá ina fhothrach?');
  await card('ui/nav.browse').locator('.pill.change input').check();
  await card('ui/nav.browse').locator('textarea').first().fill('Amharc thart');
  await page.fill('#reviewer', 'verify.mjs');
  await go(page, '#/samples', 'both');
  check('samples page lists the players\' Irish', (await page.locator('.rv').count()) === 32);
  await card('sample/on-h/C12').locator('.pill.change input').check();
  await card('sample/on-h/C12').locator('textarea.notebox').fill("'gur bhí' should be 'go raibh'");
  await page.screenshot({ path: path.join(SHOTS, 'desktop-samples-both.png'), fullPage: false });
  await go(page, '#/review', 'both');
  const [dl] = await Promise.all([page.waitForEvent('download'), page.click('#export-json')]);
  const exportPath = path.join(OUT, 'sample-export.json'); await dl.saveAs(exportPath);
  const [dlm] = await Promise.all([page.waitForEvent('download'), page.click('#export-md')]);
  await dlm.saveAs(path.join(OUT, 'sample-export.md'));
  const exported = JSON.parse(fs.readFileSync(exportPath, 'utf8'));
  check('export holds the marks with ids, drafts and corrections', exported.format === 'rm-irish-review/1' && Object.keys(exported.items).length === 7 && exported.items['concept/Ferryman'].ga === 'Fear farantóireachta' && exported.items['concept/Ferryman'].was === 'Farantóir' && exported.items['model/Place'].status === 'ok', Object.keys(exported.items).join(' '));
  check('markdown export is readable', fs.readFileSync(path.join(OUT, 'sample-export.md'), 'utf8').includes('| `concept/Ferryman` | change | Ferryman | Farantóir | Fear farantóireachta |'));
  await page.screenshot({ path: path.join(SHOTS, 'desktop-review-both.png'), fullPage: false });
  const before = await page.evaluate(() => JSON.stringify(window.rmReview.exportReview().items));
  // "another device": a new context has empty storage
  const ctx2 = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const other = await ctx2.newPage(); watch(other);
  await other.goto(`${base}?lang=both#/review`); await ready(other, 'review|both|');
  check('a new device starts empty', (await other.evaluate(() => Object.keys(window.rmReview.state.items).length)) === 0);
  const [chooser] = await Promise.all([other.waitForEvent('filechooser'), other.click('#import')]);
  await chooser.setFiles(exportPath);
  await other.waitForFunction(() => document.body.dataset.imported === '7', null, { timeout: 20000 });
  await ready(other, 'review|both|');
  const after = await other.evaluate(() => JSON.stringify(window.rmReview.exportReview().items));
  check('export → import round-trips exactly', before === after);
  check('imported marks show on the cards', await other.evaluate(() => document.querySelector('.rv[data-id="concept/Ferryman"]').classList.contains('change') && document.querySelector('.rv[data-id="concept/Ferryman"] textarea').value === 'Fear farantóireachta'));
  await other.reload(); await ready(other, 'review|both|');
  check('review persists across a reload (localStorage)', (await other.evaluate(() => Object.keys(window.rmReview.state.items).length)) === 7);
  await ctx2.close();

  // ---- tiers ---------------------------------------------------------------------------
  const playerText = await page.evaluate(async () => { const out = []; for (const h of ['#/browse', '#/review']) { location.hash = h; await new Promise(r => setTimeout(r, 1500)); out.push(document.body.innerText); } return out.join('\n'); });
  check('player view shows nothing of the withheld model', !/sable|dreoilín|wren|saltpetre|sailpítir|brathadóir|informant|láimhseálaí/i.test(playerText));
  const k = await ctx.newPage(); watch(k);
  await k.goto(`${base}?lang=both&view=keeper#/browse`); await ready(k, 'browse|both|');
  const keeper = await k.evaluate(() => ({ models: Object.keys(window.rmSite.H.graphs).length, records: window.rmSite.H.records.size, text: document.body.innerText, trust: document.querySelector('#trustline').innerText }));
  check('keeper view is labelled and holds the full head', keeper.models === 6 && keeper.records === 21 && keeper.text.includes('Brathadóir') && keeper.trust.includes('FULL'));
  await k.evaluate(() => { location.hash = '#/r/66000000-0000-4000-8000-000000000001'; }); await ready(k, 'r|both|66000000-0000-4000-8000-000000000001');
  await k.screenshot({ path: path.join(SHOTS, 'desktop-keeper-record.png'), fullPage: true });
  await k.close();

  // ---- phone, and dark ------------------------------------------------------------------
  const phone = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true, colorScheme: 'dark' });
  const m = await phone.newPage(); watch(m);
  await m.goto(`${base}?lang=both`); await ready(m, 'about|both|');
  for (const [hash, name, full] of [['#/about', 'about', true], ['#/browse', 'browse', true], [`#/r/${person1}`, 'record', true], [`#/search/${encodeURIComponent('theitheadh')}`, 'search', true], ['#/review', 'review', false], ['#/samples', 'samples', false]]) {
    await go(m, hash, 'both');
    if (name === 'search') await m.waitForSelector('#results h2');
    const wide = await m.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    check(`phone: ${name} has no sideways scroll`, wide <= 1, `${wide}px`);
    await m.screenshot({ path: path.join(SHOTS, `phone-dark-${name}.png`), fullPage: full });
  }
  await m.click('#langs [data-lang="ga"]'); await go(m, `#/r/${person1}`, 'ga');
  await m.screenshot({ path: path.join(SHOTS, 'phone-dark-record-ga.png'), fullPage: true });
  await phone.close();
  const light = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true, colorScheme: 'light' });
  const ml = await light.newPage(); watch(ml);
  await ml.goto(`${base}?lang=ga#/review`); await ready(ml, 'review|ga|');
  await ml.screenshot({ path: path.join(SHOTS, 'phone-light-review-ga.png'), fullPage: false });
  await light.close();

  check('no console errors, page errors, failed or off-site requests', problems.length === 0, problems.slice(0, 5).join(' | '));
  result.problems = problems;
  const all = readLog();
  result.session = { requests: all.length, notFound: [...new Set(all.filter(r => r.status === 404).map(r => r.path))] };
} catch (e) {
  check('the run completed', false, String(e.stack ?? e));
} finally {
  await browser?.close();
  server.kill();
}
result.passed = checks.filter(c => c.ok).length; result.failed = checks.filter(c => !c.ok).length;
fs.writeFileSync(path.join(OUT, 'verify.json'), JSON.stringify(result, null, 1));
console.log(`\n${result.passed} passed, ${result.failed} failed; first load ${JSON.stringify(result.firstLoad)}`);
process.exit(result.failed ? 1 : 0);
