// node --test web/window-store.test.mjs: who gets a kept game's storage
// (web/window-store.js), as crates/gay-packages/src/sandbox_storage.rs tests it.
import test from 'node:test';
import assert from 'node:assert/strict';
import { MemoryStore, folderName, older, pin } from './window-store.js';

test('versions compare by number', () => {
  assert.ok(older('1.9.2', '1.10.0'));
  assert.ok(older('1.2.0-beta', '1.2.0'));
  assert.ok(!older('1.2.0', '1.2.0'));
  assert.ok(!older('2.0', '1.99.99'));
  assert.ok(older('1.2', '1.2.1'));
  assert.ok(older('v1.0.0-alpha', '1.0.0-beta'));
});

test('the first key and the newest version are kept', () => {
  const v = { verified: true, did: 'did:web:example.org', id: 'example.org/farm', key: 'k1', version: '1.2.0' };
  assert.deepEqual(pin(null, v), { did: v.did, id: v.id, key: 'k1', version: '1.2.0' });
  const kept = pin(null, v);
  assert.deepEqual(pin(kept, { ...v, version: '1.3.0' }).version, '1.3.0');
  assert.match(pin(kept, { ...v, key: 'k2' }).message, /signed with another key now \(k2, was k1\)/);
  assert.match(pin(kept, { ...v, version: '1.1.9' }).message, /1\.1\.9 is older than 1\.2\.0/);
  assert.ok(!(pin(kept, v) instanceof Error));
});

test('a folder is named as the desktop names it', async () => {
  const name = await folderName('hash sha256-abc');
  assert.match(name, /^[0-9a-f]{32}$/);
  assert.notEqual(name, await folderName('hash sha256-abd'));
});

test('memory storage keeps each game its own', async () => {
  const s = new MemoryStore();
  const a = await s.open('hash a');
  a.saves.main = 1;
  assert.equal((await s.open('hash a')).saves.main, 1);
  assert.deepEqual((await s.open('hash b')).saves, {});
});
