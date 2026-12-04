// A game's secrets in the browser (the `secret` effect, #493 and #535): API
// tokens a player gave the game, which `http` headers name. The desktop keeps
// them under a key in the OS keychain (src/secrets.rs); the page does the
// same with a non-extractable AES-GCM key in IndexedDB ("gay-engine-keys"),
// one per game, and keeps only the sealed envelope in localStorage under
// "gay-engine-secrets:<game>": {"v":1,"nonce":..,"data":..}, the game's name
// as associated data. Script can use the key but never read it out, so a
// localStorage dump, a devtools copy or a save shows only ciphertext. Any
// script on the same origin can still use it: games that share an origin
// (one itch.io host, one Pages site) share keys, as they share storage.
//
// Without IndexedDB (some private windows) the secrets stay in plain
// localStorage, as #493 kept them, and the log says so once. A plain entry
// found while a key can be made is sealed, once. When IndexedDB can't be
// opened the store is locked and nothing is overwritten; a key that is gone
// while its envelope is still there (the site's data was cleared in part)
// can never open it again, so those secrets start over, with a log line.
//
// The crypto is async, so every call goes through one queue: a `secret-set`
// is kept before a later request reads the secrets.

export const SECRET_PREFIX = 'gay-engine-secrets:';
const DB = 'gay-engine-keys';
const KEYS = 'keys';

const b64 = (bytes) => btoa(String.fromCharCode(...new Uint8Array(bytes)));
const unb64 = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));

/** Keys in IndexedDB, by game name: CryptoKey objects, stored by structured
 *  clone, so non-extractable keys stay non-extractable. */
export class IdbKeys {
  constructor(idb = globalThis.indexedDB) {
    this.idb = idb;
    this.db = null;
  }

  open() {
    if (!this.idb) return Promise.reject(new Error('no IndexedDB here'));
    this.db ??= new Promise((resolve, reject) => {
      const r = this.idb.open(DB, 1);
      r.onupgradeneeded = () => r.result.createObjectStore(KEYS);
      r.onsuccess = () => resolve(r.result);
      r.onerror = () => reject(r.error ?? new Error('IndexedDB did not open'));
      r.onblocked = () => reject(new Error('IndexedDB is blocked by another tab'));
    });
    this.db.catch(() => { this.db = null; });
    return this.db;
  }

  async run(mode, f) {
    const db = await this.open();
    return new Promise((resolve, reject) => {
      const t = db.transaction(KEYS, mode);
      const r = f(t.objectStore(KEYS));
      t.oncomplete = () => resolve(r.result);
      t.onerror = () => reject(t.error ?? new Error('IndexedDB failed'));
      t.onabort = () => reject(t.error ?? new Error('IndexedDB aborted'));
    });
  }

  get(name) { return this.run('readonly', (s) => s.get(name)); }
  put(name, key) { return this.run('readwrite', (s) => s.put(key, name)); }
  delete(name) { return this.run('readwrite', (s) => s.delete(name)); }
}

/** A key made fresh: AES-256-GCM, not extractable. */
export function newKey(crypto = globalThis.crypto) {
  return crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
}

export async function seal(key, game, secrets, crypto = globalThis.crypto) {
  const nonce = crypto.getRandomValues(new Uint8Array(12));
  const plain = new TextEncoder().encode(JSON.stringify(secrets));
  const data = await crypto.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: new TextEncoder().encode(game) }, key, plain);
  return JSON.stringify({ v: 1, nonce: b64(nonce), data: b64(data) });
}

export async function unseal(key, game, env, crypto = globalThis.crypto) {
  const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: unb64(env.nonce), additionalData: new TextEncoder().encode(game) }, key, unb64(env.data));
  return strings(JSON.parse(new TextDecoder().decode(plain)));
}

/** A map's string values (anything else is dropped, as on the desktop). */
function strings(v) {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {};
  return Object.fromEntries(Object.entries(v).filter(([, s]) => typeof s === 'string'));
}

/** What localStorage holds: {sealed: envelope} or {plain: map}. */
function parse(text) {
  if (text == null) return { plain: {} };
  let v;
  try { v = JSON.parse(text); } catch { return { plain: {} }; }
  if (v && typeof v === 'object' && typeof v.v === 'number') {
    if (v.v !== 1 || typeof v.nonce !== 'string' || typeof v.data !== 'string') return { bad: `a sealed secrets entry of version ${v.v}, which this engine doesn't know` };
    return { sealed: v };
  }
  return { plain: strings(v) };
}

export class SecretVault {
  /** `game`: the game's name (its storage and key name). `keys`: where keys
   *  live (IdbKeys, or a stand-in in tests; null: none). */
  constructor(game, { storage = globalThis.localStorage, keys = new IdbKeys(), crypto = globalThis.crypto, log = () => {} } = {}) {
    Object.assign(this, { game, storage, keys, crypto, log });
    this.queue = Promise.resolve();
    this.opened = null;   // {secrets, key} once open; key null: plain
    this.locked = null;   // why, once the store can't be read
  }

  /** Run `f` after everything queued before it. */
  then(f) {
    const r = this.queue.then(f);
    this.queue = r.catch(() => {});
    return r;
  }

  read() {
    try { return this.storage?.getItem(SECRET_PREFIX + this.game) ?? null; } catch { return null; }
  }

  write(text) {
    this.storage.setItem(SECRET_PREFIX + this.game, text);
  }

  async key() {
    if (!this.keys) throw new Error('no key store here');
    let k = await this.keys.get(this.game);
    if (!k) {
      k = await newKey(this.crypto);
      await this.keys.put(this.game, k);
    }
    return k;
  }

  /** Open the store: once, the first time a secret is needed. */
  async open() {
    if (this.opened) return this.opened;
    if (this.locked) throw new Error(this.locked);
    const found = parse(this.read());
    if (found.bad) return this.lock(found.bad);
    if (found.sealed) {
      let key;
      try {
        key = this.keys && (await this.keys.get(this.game));
      } catch (e) {
        return this.lock(`their key can't be read (${e.message ?? e})`);
      }
      if (key) {
        try {
          this.opened = { secrets: await unseal(key, this.game, found.sealed, this.crypto), key };
          return this.opened;
        } catch {
          return this.lock("they don't open with their key (changed or damaged)");
        }
      }
      if (!this.keys) return this.lock('their key is in IndexedDB, which this page has none of');
      this.log('[secret] the key of these secrets is gone from this browser (site data cleared?): they start over');
      found.plain = {};
    }
    let key = null;
    try {
      key = await this.key();
    } catch (e) {
      this.log(`[secret] no key store here (${e.message ?? e}); keeping secrets in plain page storage`);
    }
    this.opened = { secrets: found.plain, key };
    if (key && Object.keys(found.plain).length) {
      await this.save();
      this.log('[secret] sealed the secrets in page storage with a key of their own');
    }
    return this.opened;
  }

  lock(why) {
    this.locked = why;
    this.log(`[secret] secrets are locked: ${why}`);
    throw new Error(why);
  }

  async save() {
    const { secrets, key } = this.opened;
    this.write(key ? await seal(key, this.game, secrets, this.crypto) : JSON.stringify(secrets));
  }

  /** The game's secrets, {name: value}. Throws why when they are locked. */
  all() {
    return this.then(async () => ({ ...(await this.open()).secrets }));
  }

  /** Keep (value null: forget) one secret; `most` is the game's limit.
   *  Resolves to an error message, or null when kept. */
  set(name, value, most) {
    return this.then(async () => {
      let o;
      try { o = await this.open(); } catch (e) { return `${JSON.stringify(name)} not kept: secrets are locked: ${e.message}`; }
      const next = { ...o.secrets };
      if (value == null) delete next[name];
      else if (!(name in next) && Object.keys(next).length >= most) return `more than ${most} secrets`;
      else next[name] = value;
      const was = o.secrets;
      o.secrets = next;
      try {
        await this.save();
      } catch (e) {
        o.secrets = was;
        return e.message ?? String(e);
      }
      return null;
    });
  }
}
