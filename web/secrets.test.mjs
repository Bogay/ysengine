// node web/secrets.test.mjs: the browser's secrets store (web/secrets.js)
// with page storage and the key store in memory. web/secrets.e2e.mjs runs it
// against IndexedDB in Chromium.
import { SecretVault, SECRET_PREFIX, newKey, seal } from './secrets.js';

let failed = 0;
const check = (what, got, want) => {
  if (JSON.stringify(got) === JSON.stringify(want)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want ${JSON.stringify(want)}`);
};
const has = (what, got, part) => {
  if (typeof got === 'string' && got.includes(part)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want something with ${JSON.stringify(part)}`);
};

class Storage {
  constructor() { this.m = new Map(); }
  getItem(k) { return this.m.has(k) ? this.m.get(k) : null; }
  setItem(k, v) { this.m.set(k, String(v)); }
}
class Keys {
  constructor() { this.m = new Map(); this.broken = false; }
  async get(n) { if (this.broken) throw new Error('IndexedDB is blocked'); return this.m.get(n); }
  async put(n, k) { if (this.broken) throw new Error('IndexedDB is blocked'); this.m.set(n, k); }
}
const locked = async (p) => { try { await p; return null; } catch (e) { return e.message; } };

// Sealed: the entry holds no value, and a new page reads it back.
{
  const storage = new Storage(), keys = new Keys(), logs = [];
  const v = new SecretVault('gauge', { storage, keys, log: (m) => logs.push(m) });
  check('set', await v.set('github', 'ghp_value', 64), null);
  const entry = storage.getItem(SECRET_PREFIX + 'gauge');
  check('no value in storage', entry.includes('ghp_value'), false);
  check('an envelope', Object.keys(JSON.parse(entry)), ['v', 'nonce', 'data']);
  check('the key is not extractable', keys.m.get('gauge').extractable, false);
  check('read back', await new SecretVault('gauge', { storage, keys }).all(), { github: 'ghp_value' });
  check('limit', await v.set('more', 'x', 1), 'more than 1 secrets');
  check('forget', await v.set('github', null, 64), null);
  check('forgotten', await v.all(), {});
  check('nothing logged', logs, []);
}

// Order: a set is kept before a later read, even while the store opens.
{
  const v = new SecretVault('order', { storage: new Storage(), keys: new Keys() });
  v.set('a', '1', 64);
  check('set then read', await v.all(), { a: '1' });
}

// Another game's envelope, or a changed one, doesn't open; nothing is
// overwritten.
{
  const storage = new Storage(), keys = new Keys();
  await new SecretVault('a', { storage, keys }).set('k', 'v', 64);
  await new SecretVault('b', { storage, keys }).set('k', 'w', 64);
  storage.setItem(SECRET_PREFIX + 'a', storage.getItem(SECRET_PREFIX + 'b'));
  const swapped = new SecretVault('a', { storage, keys, log: () => {} });
  has('swapped', await locked(swapped.all()), "don't open with their key");
  has('set on locked', await swapped.set('k', 'x', 64), 'secrets are locked');
  check('left alone', storage.getItem(SECRET_PREFIX + 'a'), storage.getItem(SECRET_PREFIX + 'b'));
}

// IndexedDB that can't be opened: a sealed entry is locked, not overwritten.
{
  const storage = new Storage(), keys = new Keys();
  await new SecretVault('g', { storage, keys }).set('k', 'v', 64);
  const was = storage.getItem(SECRET_PREFIX + 'g');
  keys.broken = true;
  const v = new SecretVault('g', { storage, keys, log: () => {} });
  has('locked', await locked(v.all()), "can't be read (IndexedDB is blocked)");
  has('set locked', await v.set('k', 'x', 64), 'secrets are locked');
  check('kept', storage.getItem(SECRET_PREFIX + 'g'), was);
}

// No key store: plain storage, said once; with one later, sealed once.
{
  const storage = new Storage(), logs = [];
  const plain = new SecretVault('p', { storage, keys: null, log: (m) => logs.push(m) });
  await plain.set('k', 'plain-v', 64);
  await plain.set('j', 'w', 64);
  check('plain', JSON.parse(storage.getItem(SECRET_PREFIX + 'p')), { k: 'plain-v', j: 'w' });
  check('said once', logs.length, 1);
  has('said why', logs[0], 'keeping secrets in plain page storage');
  const keys = new Keys(), up = [];
  check('upgraded', await new SecretVault('p', { storage, keys, log: (m) => up.push(m) }).all(), { k: 'plain-v', j: 'w' });
  check('sealed now', storage.getItem(SECRET_PREFIX + 'p').includes('plain-v'), false);
  has('said so', up[0], 'sealed');
}

// The key is gone (site data cleared in part): those secrets start over.
{
  const storage = new Storage(), logs = [];
  const k = await newKey();
  storage.setItem(SECRET_PREFIX + 'q', await seal(k, 'q', { k: 'v' }));
  check('start over', await new SecretVault('q', { storage, keys: new Keys(), log: (m) => logs.push(m) }).all(), {});
  has('said so', logs[0], 'gone from this browser');
}

if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('secrets tests passed');
