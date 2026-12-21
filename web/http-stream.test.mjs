// node --test web/http-stream.test.mjs: web/http.js reads a response's
// stream a chunk at a time into the engine's HttpDownload (crates/gay-http
// download.rs), which counts, keeps progress and stops past the limit.
// Skipped when web/engine/pkg is not built (scripts/build-web.sh).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { send } from './http.js';
import { skip } from './test-skip.mjs';

const pkg = new URL('engine/pkg/', import.meta.url);
const built = existsSync(new URL('gay_engine_web_bg.wasm', pkg));
if (!built) skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
let engine = null;
if (built) {
  engine = await import(new URL('gay_engine_web.js', pkg).href);
  await engine.default({ module_or_path: await readFile(new URL('gay_engine_web_bg.wasm', pkg)) });
}
// The engine with small limits, so a test can go past them.
const SMALL = JSON.stringify({ response: 4, image: 4, pack: 2, game_pack: 4 });
const m = engine && { ...engine, HttpDownload: function (r) { return new engine.HttpDownload(r, SMALL); } };
const request = { id: 'level', url: 'https://example.test/game', timeout: 5, headers: [], image: null, pack: { name: 'level', hash: null, game: true } };
const stream = (chunks, cancel) => new ReadableStream({ start(c) { for (const x of chunks) c.enqueue(new Uint8Array(x)); c.close(); }, cancel });

test('stream reports progress and mounts complete bytes', { skip: !built }, async () => {
  const steps = [];
  const response = new Response(stream([[1, 2], [3, 4]]), { headers: { 'content-length': '4' } });
  const result = await send(m, request, async () => response, null, (_s, _n, _h, bytes) => JSON.stringify({ bytes: [...bytes] }), (p) => steps.push(p));
  assert.deepEqual(result, { bytes: [1, 2, 3, 4] });
  assert.deepEqual(steps, [{ got: 2, size: 4 }, { got: 4, size: 4 }]);
});

test('stream aborts when actual bytes exceed limit', { skip: !built }, async () => {
  let canceled = false, mounted = false;
  const response = new Response(new ReadableStream({ pull(c) { c.enqueue(new Uint8Array(3)); }, cancel() { canceled = true; } }));
  const result = await send(m, request, async () => response, null, () => { mounted = true; });
  assert.equal(result.error, 'http: reading the response: more than 4 bytes');
  assert.equal(canceled, true);
  assert.equal(mounted, false);
});

test('a content-length past the limit fails before the body', { skip: !built }, async () => {
  let canceled = false;
  const response = new Response(new ReadableStream({ cancel() { canceled = true; } }), { headers: { 'content-length': '5' } });
  const result = await send(m, request, async () => response, null, () => JSON.stringify({}));
  assert.equal(result.error, 'http: reading the response: more than 4 bytes');
  assert.equal(canceled, true);
});

test('text counts bytes, not characters, as on the desktop', { skip: !built }, async () => {
  const text = { ...request, pack: null };
  // "éé" is 4 bytes: at the limit. "ééé" is 6: past it.
  assert.deepEqual(await send(m, text, async () => new Response('éé')), { body: null, ok: true, status: 200, text: 'éé' });
  assert.equal((await send(m, text, async () => new Response('ééé'))).error, 'http: reading the response: more than 4 bytes');
});

test('an error status keeps its body for the answer, not the pack handler', { skip: !built }, async () => {
  let mounted = false;
  const result = await send(m, request, async () => new Response('nope', { status: 404 }), null, () => { mounted = true; });
  assert.deepEqual(result, { body: null, ok: false, status: 404, text: 'nope' });
  assert.equal(mounted, false);
});

test('a stream that breaks says why, and a timeout says so', { skip: !built }, async () => {
  const text = { ...request, pack: null };
  const broken = new Response(new ReadableStream({ start(c) { c.enqueue(new Uint8Array([49])); c.error(new Error('connection reset')); } }));
  assert.equal((await send(m, text, async () => broken)).error, 'http: reading the response: connection reset');
  const slow = { ...text, timeout: 0.05 };
  const hang = async (_url, init) => new Response(new ReadableStream({ start(c) { init.signal.addEventListener('abort', () => c.error(new Error('aborted'))); } }));
  assert.equal((await send(m, slow, hang)).error, 'http: timed out after 0.05 s');
});
