import { test } from 'node:test';
import assert from 'node:assert/strict';
import { send, packLimit } from './http.js';

const m = {
  httpLimits: () => JSON.stringify({ 'max-pack': 4, 'max-image': 4, 'max-response': 4 }),
  httpFailed: (error) => JSON.stringify({ error }),
};
const request = { id: 'level', url: 'https://example.test/game', timeout: 5, headers: [], pack: { name: 'level', game: true } };

test('deployment limit is bounded and defaults safely', () => {
  assert.equal(packLimit(32, '64'), 64 * 1024 * 1024);
  for (const s of ['0', '65', '-1', '1.5', 'garbage']) assert.equal(packLimit(32, s), 32);
});

test('stream reports progress and mounts complete bytes', async () => {
  const steps = [];
  const response = new Response(new ReadableStream({ start(c) { c.enqueue(new Uint8Array([1, 2])); c.enqueue(new Uint8Array([3, 4])); c.close(); } }), { headers: { 'content-length': '4' } });
  const result = await send(m, request, async () => response, null, (_s, _n, _h, bytes) => JSON.stringify({ bytes: [...bytes] }), (p) => steps.push(p));
  assert.deepEqual(result, { bytes: [1, 2, 3, 4] });
  assert.deepEqual(steps, [{ got: 2, size: 4 }, { got: 4, size: 4 }]);
});

test('stream aborts when actual bytes exceed limit', async () => {
  let canceled = false, mounted = false;
  const response = new Response(new ReadableStream({ pull(c) { c.enqueue(new Uint8Array(3)); }, cancel() { canceled = true; } }));
  const result = await send(m, request, async () => response, null, () => { mounted = true; });
  assert.match(result.error, /more than 4 bytes/);
  assert.equal(canceled, true);
  assert.equal(mounted, false);
});
