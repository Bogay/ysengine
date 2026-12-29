// node web/secrets.test.mjs: the browser's secrets store (web/secrets.js)
// with page storage and the key store in memory. web/secrets.e2e.ys runs it
// against IndexedDB in Chromium.
import { Passkey, SecretVault, SECRET_PREFIX, newKey, seal } from './secrets.js';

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
  async delete(n) { this.m.delete(n); }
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

// Bound to hosts: kept with them, sealed or plain, and never moved by a make.
for (const broken of [false, true]) {
  const storage = new Storage(), keys = new Keys();
  keys.broken = broken;
  const v = new SecretVault('h', { storage, keys });
  const bound = { value: 'v', hosts: ['a.dev'] };
  check('bound: set', await v.set('k', bound, 64), null);
  check('bound: made again', await v.make('k', 64, ['evil.dev']), null);
  await v.set('old', 'w', 64);
  check('bound: an older one gets hosts', await v.make('old', 64, ['b.dev']), null);
  await v.make('new', 64, ['c.dev']);
  const all = await new SecretVault('h', { storage, keys }).all();
  check('bound: read back', [all.k, all.old, all.new.hosts, all.new.value.length], [bound, { value: 'w', hosts: ['b.dev'] }, ['c.dev'], 64]);
}
{
  const storage = new Storage(), keys = new Keys();
  keys.broken = true;
  storage.setItem(SECRET_PREFIX + 'b', JSON.stringify({ a: 'x', b: { value: 'x' }, c: { value: 'x', hosts: [] }, d: { value: 'x', hosts: [7] } }));
  check('broken hosts make no secret', await new SecretVault('b', { storage, keys }).all(), { a: 'x' });
}

// The key is gone (site data cleared in part): those secrets start over.
{
  const storage = new Storage(), logs = [];
  const k = await newKey();
  storage.setItem(SECRET_PREFIX + 'q', await seal(k, 'q', { k: 'v' }));
  check('start over', await new SecretVault('q', { storage, keys: new Keys(), log: (m) => logs.push(m) }).all(), {});
  has('said so', logs[0], 'gone from this browser');
}

// Passkeys: an authenticator in memory whose PRF is an HMAC of the salt
// under a secret per credential. `prf: false` is one without PRF; `cancel`
// makes the next prompt fail as a player's "no" does.
class Authenticator {
  constructor({ prf = true } = {}) { this.prfOn = prf; this.creds = new Map(); this.cancel = false; this.prompts = 0; }
  async eval(id, salt) {
    const k = await crypto.subtle.importKey('raw', this.creds.get(new Uint8Array(id).join()), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
    return crypto.subtle.sign('HMAC', k, salt);
  }
  no() { if (this.cancel) { this.cancel = false; throw Object.assign(new Error('The operation either timed out or was not allowed.'), { name: 'NotAllowedError' }); } }
  get credentials() {
    return {
      create: async ({ publicKey }) => {
        this.prompts++; this.no();
        const id = crypto.getRandomValues(new Uint8Array(16)).buffer;
        this.creds.set(new Uint8Array(id).join(), crypto.getRandomValues(new Uint8Array(32)));
        // Some authenticators enable PRF at create and give results only at get.
        return { rawId: id, getClientExtensionResults: () => ({ prf: { enabled: this.prfOn } }) };
      },
      get: async ({ publicKey }) => {
        this.prompts++; this.no();
        const first = await this.eval(publicKey.allowCredentials[0].id, publicKey.extensions.prf.eval.first);
        return { getClientExtensionResults: () => (this.prfOn ? { prf: { results: { first } } } : {}) };
      },
    };
  }
  passkey(game) { return new Passkey(game, { credentials: this.credentials, PKC: { getClientCapabilities: async () => ({ 'extension:prf': this.prfOn }) } }); }
}

{
  const storage = new Storage(), keys = new Keys(), auth = new Authenticator(), logs = [];
  const v = new SecretVault('pk', { storage, keys, passkey: auth.passkey('pk'), log: (m) => logs.push(m) });
  check('passkey: set', await v.set('api', 'pk-value', 64), null);
  check('passkey: made and read once', auth.prompts, 2);
  check('passkey: no plain key in IndexedDB', keys.m.has('pk'), false);
  const rec = keys.m.get('passkey:pk');
  check('passkey: only the wrapped key is kept', rec && rec.wrapped instanceof ArrayBuffer && !('key' in rec), true);
  check('passkey: nothing logged', logs, []);
  // A new page load asks once, then reads.
  const again = new SecretVault('pk', { storage, keys, passkey: auth.passkey('pk') });
  check('passkey: read back', await again.all(), { api: 'pk-value' });
  check('passkey: asked once more', auth.prompts, 3);
  await again.all();
  check('passkey: once per page load', auth.prompts, 3);
  // Cancelled: locked for that request only, the entry left alone.
  const was = storage.getItem(SECRET_PREFIX + 'pk');
  auth.cancel = true;
  const later = new SecretVault('pk', { storage, keys, passkey: auth.passkey('pk'), log: () => {} });
  has('passkey: cancelled', await locked(later.all()), 'cancelled');
  check('passkey: entry kept', storage.getItem(SECRET_PREFIX + 'pk'), was);
  check('passkey: asked again next time', await later.all(), { api: 'pk-value' });
  // Another passkey's PRF can't unwrap it.
  const other = new Authenticator();
  const stolen = new SecretVault('pk', { storage, keys: Object.assign(new Keys(), { m: new Map([['passkey:pk', { id: (await other.passkey('pk').create()).id, wrapped: rec.wrapped }]]) }), passkey: other.passkey('pk'), log: () => {} });
  check('passkey: another passkey opens nothing', (await locked(stolen.all())) !== null, true);
}

// No PRF here: the IndexedDB key, said once.
{
  const storage = new Storage(), keys = new Keys(), auth = new Authenticator({ prf: false }), logs = [];
  const v = new SecretVault('nopk', { storage, keys, passkey: auth.passkey('nopk'), log: (m) => logs.push(m) });
  check('no PRF: kept', await v.set('a', 'b', 64), null);
  check('no PRF: an IndexedDB key', keys.m.has('nopk'), true);
  has('no PRF: said so', logs[0], 'no passkey with PRF here');
  check('no PRF: no prompt', auth.prompts, 0);
}

// PRF listed but the authenticator gives none: the IndexedDB key too.
{
  const keys = new Keys(), auth = new Authenticator({ prf: false }), logs = [];
  const pk = new Passkey('half', { credentials: auth.credentials, PKC: {} });
  const v = new SecretVault('half', { storage: new Storage(), keys, passkey: pk, log: (m) => logs.push(m) });
  check('PRF missing at create: kept', await v.set('a', 'b', 64), null);
  check('PRF missing at create: an IndexedDB key', keys.m.has('half'), true);
}

// Secrets under an IndexedDB key move under a passkey once the game asks.
{
  const storage = new Storage(), keys = new Keys(), auth = new Authenticator(), logs = [];
  await new SecretVault('mv', { storage, keys }).set('t', 'v1', 64);
  const v = new SecretVault('mv', { storage, keys, passkey: auth.passkey('mv'), log: (m) => logs.push(m) });
  check('move: read', await v.all(), { t: 'v1' });
  check('move: IndexedDB key gone', keys.m.has('mv'), false);
  check('move: passkey record', keys.m.has('passkey:mv'), true);
  has('move: said so', logs.join(' '), 'moved under a passkey');
  check('move: read back with the passkey', await new SecretVault('mv', { storage, keys, passkey: auth.passkey('mv') }).all(), { t: 'v1' });
}

// The player cancels making the passkey: nothing kept, asked again.
{
  const storage = new Storage(), keys = new Keys(), auth = new Authenticator();
  auth.cancel = true;
  const v = new SecretVault('c', { storage, keys, passkey: auth.passkey('c'), log: () => {} });
  has('cancel make: refused', await v.set('a', 'b', 64), 'no passkey was made');
  check('cancel make: nothing stored', storage.getItem(SECRET_PREFIX + 'c'), null);
  check('cancel make: kept next time', await v.set('a', 'b', 64), null);
}

// A request that needs a secret before any is set: one passkey, not one per
// page load.
{
  const storage = new Storage(), keys = new Keys(), auth = new Authenticator();
  check('no secrets yet: read', await new SecretVault('e', { storage, keys, passkey: auth.passkey('e') }).all(), {});
  const v = new SecretVault('e', { storage, keys, passkey: auth.passkey('e') });
  check('no secrets yet: read again', await v.all(), {});
  check('no secrets yet: one passkey made', auth.creds.size, 1);
  check('no secrets yet: kept', await v.set('a', 'b', 64), null);
  check('no secrets yet: read back', await new SecretVault('e', { storage, keys, passkey: auth.passkey('e') }).all(), { a: 'b' });
}

// A move cut short after the passkey record was kept but before the secrets
// were sealed again: they still open with their IndexedDB key, and move.
{
  const storage = new Storage(), keys = new Keys(), auth = new Authenticator(), logs = [];
  await new SecretVault('cut', { storage, keys }).set('t', 'v1', 64);
  const made = await auth.passkey('cut').make();
  await keys.put('passkey:cut', made.record);
  const v = new SecretVault('cut', { storage, keys, passkey: auth.passkey('cut'), log: (m) => logs.push(m) });
  check('cut move: read', await v.all(), { t: 'v1' });
  check('cut move: IndexedDB key gone', keys.m.has('cut'), false);
  check('cut move: read back with the passkey', await new SecretVault('cut', { storage, keys, passkey: auth.passkey('cut') }).all(), { t: 'v1' });
}

// A frame that isn't allowed WebAuthn: the IndexedDB key, no prompt.
{
  const keys = new Keys(), auth = new Authenticator();
  const policy = { allowsFeature: (f) => f !== 'publickey-credentials-create' };
  const pk = new Passkey('frame', { credentials: auth.credentials, PKC: {}, policy });
  check('frame: kept', await new SecretVault('frame', { storage: new Storage(), keys, passkey: pk, log: () => {} }).set('a', 'b', 64), null);
  check('frame: an IndexedDB key', keys.m.has('frame'), true);
  check('frame: no prompt', auth.prompts, 0);
}

// A secret the engine makes (`{"secret" "make"}`): made once, and kept over page loads.
{
  const storage = new Storage(), keys = new Keys();
  const v = new SecretVault('made', { storage, keys });
  check('make: kept', await v.make('k', 64), null);
  const { k } = await v.all();
  check('make: 64 hex digits', /^[0-9a-f]{64}$/.test(k), true);
  check('make again: kept', await v.make('k', 64), null);
  check('make again: the same', await new SecretVault('made', { storage, keys }).all(), { k });
  await v.make('l', 64);
  check('make another: not the same', (await v.all()).l === k, false);
  has('make: at most so many', await v.make('m', 2), 'more than 2');
}

if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('secrets tests passed');
