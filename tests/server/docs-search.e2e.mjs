// node tests/server/docs-search.e2e.mjs: the website's docs search
// (website/public/search.ys) on its wasm module (web/search), over the index
// the website's export writes (out/website/docs/search.json, made by
// `gay-server export website --out out/website`; cargo xtask check runs both).
// Builds the module with `scripts/build-web.sh search --no-install`; without
// the wasm32 target or wasm-bindgen it says so and passes.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import assert from 'node:assert/strict';
import { skip } from '../../web/test-skip.mjs';

const root = join(fileURLToPath(new URL('.', import.meta.url)), '../..');
const indexFile = join(root, 'out/website/docs/search.json');
if (!existsSync(indexFile)) {
  skip('website-export', 'no out/website/docs/search.json (gay-server export website --out out/website)');
  process.exit(0);
}
try {
  execFileSync(join(root, 'scripts/build-web.sh'), ['search', '--no-install'], { cwd: root, stdio: 'pipe' });
} catch (e) {
  skip('web-search-pkg', `web/search did not build: ${String(e.stderr || e.message).trim().split('\n').pop()}`);
  process.exit(0);
}

const pkg = join(root, 'web/search/pkg');
const mod = await import(pathToFileURL(join(pkg, 'gay_search_web.js')));
await mod.default({ module_or_path: readFileSync(join(pkg, 'gay_search_web_bg.wasm')) });

function runtime(entries) {
  const ys = new mod.Ys();
  ys.load('search.ys', readFileSync(join(root, 'website/public/search.ys'), 'utf8'));
  assert.equal(JSON.parse(ys.call('search-load', JSON.stringify([entries]))), entries.length);
  return (q, limit = 20) => JSON.parse(ys.call('search', JSON.stringify([q, limit]))) || [];
}

// --- The real index --------------------------------------------------------

const index = JSON.parse(readFileSync(indexFile, 'utf8'));
assert.ok(index.length > 300, `only ${index.length} entries`);
for (const e of index) {
  for (const k of ['p', 'h', 'u', 'b']) assert.equal(typeof e[k], 'string', `${JSON.stringify(e)}: ${k}`);
  assert.ok(e.u.startsWith('/docs/') || e.u.startsWith('/doc/'), e.u);
}
const search = runtime(index);
const heads = (q, n = 3) => search(q).slice(0, n).map((r) => index[r.i].h);

// Fuzzy: md-page's letters, in order.
const mdpg = search('mdpg').map((r) => index[r.i]);
assert.ok(mdpg.length > 0, 'mdpg found nothing');
assert.match(mdpg[0].b + mdpg[0].h, /md-page/, `mdpg: ${mdpg[0].h}`);

// The camera sections come first, with the word marked in the heading.
const camera = search('camera');
for (const r of camera.slice(0, 3)) {
  assert.match(index[r.i].h.toLowerCase(), /camera/);
  assert.ok(r.h.length >= 6, `camera marks ${JSON.stringify(r.h)}`);
}
// Full-width letters fold to ASCII; case doesn't matter.
assert.deepEqual(heads('ＣＡＭＥＲＡ'), heads('camera'));
assert.deepEqual(heads('Camera'), heads('camera'));
// Every word must match.
for (const r of search('physics joint').slice(0, 2)) assert.match(index[r.i].h + index[r.i].p, /joint/i);
assert.deepEqual(search('zzzzqq'), []);
assert.deepEqual(search('   '), []);
// Scores come best first, and the limit holds.
const scores = search('sound').map((r) => r.s);
assert.deepEqual(scores, [...scores].sort((a, b) => b - a));
assert.equal(search('a', 7).length, 7);

const times = {};
for (const q of ['mdpg', 'camera', 'shader blend', 'sound', 'a']) {
  const t0 = performance.now();
  for (let i = 0; i < 5; i++) search(q);
  times[q] = +((performance.now() - t0) / 5).toFixed(1);
}
console.log(`docs search: ${index.length} entries, ms a query: ${JSON.stringify(times)}`);

// --- Chinese and full-width text --------------------------------------------

const notes = [
  { p: '茶', h: '綠茶的新芽', u: '/docs/tea#green', b: '春天的茶庭裡，綠茶的新芽。' },
  { p: 'Tea', h: 'Ｔｅａ ｔｉｍｅ', u: '/docs/tea#time', b: 'A pot of tea.' },
  { p: 'Coffee', h: 'Coffee', u: '/docs/coffee', b: 'No tea here, only coffee.' },
];
const cjk = runtime(notes);
assert.deepEqual(cjk('綠茶').map((r) => r.i), [0]);
assert.deepEqual(cjk('綠茶')[0].h, [0, 1]);
assert.deepEqual(cjk('新芽 茶庭').map((r) => r.i), [0]);
// The full-width heading folds to "tea time": it beats tea in a text.
assert.equal(cjk('tea')[0].i, 1);
assert.deepEqual(cjk('ｔｉｍｅ').map((r) => r.i), [1]);
assert.deepEqual(cjk('"only coffee"').map((r) => r.i), [2]);
console.log('docs search: ok');
