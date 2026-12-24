// node tests/server/docs-colours.e2e.mjs: the colours the website puts in the
// docs' code blocks (website/main.ys, TOKENS), read from the site's export
// (`gay-server export website --out out/website`; cargo xtask check runs both).
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';
import { skip } from '../../web/test-skip.mjs';

const root = join(fileURLToPath(new URL('.', import.meta.url)), '../..');
const site = join(root, 'out/website');
if (!existsSync(join(site, 'docs/getting-started.html'))) {
  skip('website-export', 'no out/website/docs (gay-server export website --out out/website)');
  process.exit(0);
}

const plain = (html) => html.replace(/<[^>]*>/g, '').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&amp;/g, '&');
const blocks = (page) =>
  [...readFileSync(join(site, page), 'utf8').matchAll(/<pre><code class="language-([\w-]+)">(.*?)<\/code><\/pre>/gs)].map((m) => ({ lang: m[1], html: m[2] }));
const docs = (dir) => readdirSync(join(site, dir), { recursive: true }).filter((f) => f.endsWith('.html')).map((f) => join(dir, f));

// Colours change no text: each page's blocks are its file's fences.
let count = 0;
for (const page of docs('docs')) {
  const name = page.slice(0, -'.html'.length);
  const file = [`${name}.md`, name === 'docs/overview' ? 'README.md' : name.replace(/index$/, 'README.md')].find((f) => existsSync(join(root, f)));
  if (!file || page === 'docs/index.html') continue;
  const source = readFileSync(join(root, file), 'utf8');
  const fences = [...source.matchAll(/^( *)```([\w-]+)[^\n]*\n(.*?)^\1```/gms)].map((m) => ({ lang: m[2], text: m[3].replaceAll(new RegExp(`^${m[1]}`, 'gm'), '') }));
  const found = blocks(page);
  assert.deepEqual(found.map((b) => ({ lang: b.lang, text: plain(b.html) })), fences, page);
  for (const b of found) {
    if (['yaml', 'json', 'toml', 'bash', 'rust'].includes(b.lang)) assert.match(b.html, /<span class="c-/, `${page}: no colours in ${b.html}`);
    if (b.lang === 'text') assert.doesNotMatch(b.html, /<span/, page);
  }
  count += found.length;
}
assert.ok(count > 400, `only ${count} blocks`);

// The home page's game: a token of each kind.
const home = readFileSync(join(site, 'index.html'), 'utf8').match(/<pre class="code">(.*?)<\/pre>/s)[1];
const has = (kind, text) => assert.ok(home.includes(`<span class="c-${kind}">${text}</span>`), `${kind} ${text}: ${home}`);
has('kw', 'defn');
has('fn', 'update');
has('kw', 'for');
has('fn', 'vector');
has('key', 'title');
has('num', '480');
has('str', "'#ff7ab8'");
const notes = [...home.matchAll(/<span class="c-note">(.*?)<\/span>/gs)].map((m) => m[1]);
assert.ok(notes.length > 0 && notes.every((n) => n.startsWith('# ')), `a colour in quotes is not a comment: ${notes}`);

console.log(`docs-colours: ${count} code blocks ok`);
