// A game's secrets in the browser (the `secret` effect, #493 and #535): API
// tokens a player gave the game, which `http` headers name. The desktop keeps
// them under a key in the OS keychain (crates/gay-desktop/src/secrets.rs); the page does the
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
//
// Passkeys (`config` `secrets: passkey`, opt-in): the game's data key is kept
// in IndexedDB only wrapped (AES-KW) under a key derived (HKDF) from a
// passkey's WebAuthn PRF output, so it comes back only after Touch ID, Windows
// Hello, a security key's PIN or the like: once per page load, the first time
// a secret is needed. Where PRF isn't there the game gets the IndexedDB key
// above, said once in the log. Secrets already sealed with an IndexedDB key
// move under the passkey the first time they open. A passkey is bound to the
// site's host name: a game moved to another host can't unlock its old
// secrets, and the player gives them again (they are tokens, not saves). A
// cancelled prompt leaves the secrets locked for that request only; the next
// one asks again.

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
      if (mode === 'readwrite') t.commit?.();   // kept without one more answer from the page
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

const PRF_SALT = new TextEncoder().encode('gay secrets v1');
const WRAP_INFO = new TextEncoder().encode('gay secrets wrap v1');

/** A passkey that unlocks one game's data key through the PRF extension. */
export class Passkey {
  constructor(game, { credentials = globalThis.navigator?.credentials, PKC = globalThis.PublicKeyCredential, crypto = globalThis.crypto, policy = globalThis.document?.featurePolicy } = {}) {
    Object.assign(this, { game, credentials, PKC, crypto, policy });
  }

  /** Could PRF be here? Only a real create() and get() say for sure: some
   *  browsers list it and then give nothing. */
  async maybe() {
    if (!this.credentials?.create || !this.PKC) return false;
    // A frame (an artifact, an itch.io embed) that isn't allowed WebAuthn
    // would refuse every prompt: the IndexedDB key instead.
    const allows = (f) => this.policy?.allowsFeature?.(f) !== false;
    if (!allows('publickey-credentials-create') || !allows('publickey-credentials-get')) return false;
    if (typeof this.PKC.getClientCapabilities === 'function') {
      try {
        const c = await this.PKC.getClientCapabilities();
        if (c?.['extension:prf'] === false) return false;
      } catch { /* go on and try */ }
    }
    return true;
  }

  /** Make a passkey: {id, prf}, or null when the browser or authenticator
   *  has no PRF. Throws when the player says no. */
  async create() {
    const cred = await this.credentials.create({
      publicKey: {
        rp: { name: 'GAY Engine' },
        user: { id: this.crypto.getRandomValues(new Uint8Array(16)), name: this.game, displayName: `${this.game} (game secrets)` },
        challenge: this.crypto.getRandomValues(new Uint8Array(32)),
        pubKeyCredParams: [{ type: 'public-key', alg: -7 }, { type: 'public-key', alg: -257 }],
        authenticatorSelection: { userVerification: 'required', residentKey: 'discouraged' },
        timeout: 120000,
        extensions: { prf: { eval: { first: PRF_SALT } } },
      },
    });
    const prf = cred?.getClientExtensionResults?.()?.prf;
    if (!prf?.enabled) return null;
    const id = cred.rawId;
    const first = prf.results?.first ?? (await this.prf(id));
    return first ? { id, prf: first } : null;
  }

  /** The PRF output of passkey `id` (after the player's check), or null. */
  async prf(id) {
    const a = await this.credentials.get({
      publicKey: {
        challenge: this.crypto.getRandomValues(new Uint8Array(32)),
        allowCredentials: [{ type: 'public-key', id }],
        userVerification: 'required',
        timeout: 120000,
        extensions: { prf: { eval: { first: PRF_SALT } } },
      },
    });
    return a?.getClientExtensionResults?.()?.prf?.results?.first ?? null;
  }

  /** The key that wraps the data key, from a PRF output. */
  async wrapping(prf) {
    const base = await this.crypto.subtle.importKey('raw', prf, 'HKDF', false, ['deriveKey']);
    return this.crypto.subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(32), info: WRAP_INFO }, base, { name: 'AES-KW', length: 256 }, false, ['wrapKey', 'unwrapKey']);
  }

  unwrap(wrapped, wk) {
    return this.crypto.subtle.unwrapKey('raw', wrapped, wk, 'AES-KW', 'AES-GCM', false, ['encrypt', 'decrypt']);
  }

  /** A new data key under a new passkey: {key, record} (record goes in
   *  IndexedDB), or null without PRF. */
  async make() {
    const made = await this.create();
    if (!made) return null;
    const wk = await this.wrapping(made.prf);
    const raw = await this.crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, true, ['encrypt', 'decrypt']);
    const wrapped = await this.crypto.subtle.wrapKey('raw', raw, wk, 'AES-KW');
    return { key: await this.unwrap(wrapped, wk), record: { id: made.id, wrapped } };
  }

  /** The data key in `record`, after the player's check. */
  async open(record) {
    const prf = await this.prf(record.id);
    if (!prf) throw new Error('the passkey gave no PRF result');
    return this.unwrap(record.wrapped, await this.wrapping(prf));
  }
}

/** The secret that a `secret` `make` effect keeps: 32 random bytes as hex
 *  digits, as on the desktop (crates/gay-http/src/secrets.rs). */
export function randomSecret(crypto = globalThis.crypto) {
  return [...crypto.getRandomValues(new Uint8Array(32))].map((b) => b.toString(16).padStart(2, '0')).join('');
}

/** What a refused or cancelled WebAuthn prompt says. */
const promptError = (e) => (e?.name === 'NotAllowedError' ? 'the passkey prompt was cancelled or timed out' : `${e?.name ?? 'Error'}: ${e?.message ?? e}`);

export async function seal(key, game, secrets, crypto = globalThis.crypto) {
  const nonce = crypto.getRandomValues(new Uint8Array(12));
  const plain = new TextEncoder().encode(JSON.stringify(secrets));
  const data = await crypto.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: new TextEncoder().encode(game) }, key, plain);
  return JSON.stringify({ v: 1, nonce: b64(nonce), data: b64(data) });
}

export async function unseal(key, game, env, crypto = globalThis.crypto) {
  const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: unb64(env.nonce), additionalData: new TextEncoder().encode(game) }, key, unb64(env.data));
  return kept(JSON.parse(new TextDecoder().decode(plain)));
}

/** A secret as it is kept: its value alone, or with the hosts it may go to
 *  (crates/gay-formats/src/secret.rs, whose checks run on it again).
 *  @typedef {string | {value: string, hosts: string[]}} Secret */

/** Is `s` a secret? Broken hosts make it none, never one that goes anywhere. */
const isSecret = (s) => typeof s === 'string'
  || (typeof s?.value === 'string' && Array.isArray(s.hosts) && s.hosts.length > 0 && s.hosts.every((h) => typeof h === 'string' && h));

/** A map's secrets (anything else is dropped, as on the desktop). */
function kept(v) {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return {};
  return Object.fromEntries(Object.entries(v).filter(([, s]) => isSecret(s)));
}

/** What a `secret` `make` effect leaves, with the secret kept now
 *  (undefined: none): a random one, or the kept one, bound to `hosts` when it
 *  was bound to none. One that is bound stays as it is.
 *  @param {Secret | undefined} now @param {string[]} hosts @returns {Secret} */
export function madeSecret(now, hosts = [], crypto = globalThis.crypto) {
  if (now !== undefined && typeof now !== 'string') return now;
  const value = now ?? randomSecret(crypto);
  return hosts.length ? { value, hosts } : value;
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
  return { plain: kept(v) };
}

export class SecretVault {
  /** `game`: the game's name (its storage and key name). `keys`: where keys
   *  live (IdbKeys, or a stand-in in tests; null: none).
   *  @param {string} game
   *  @param {{storage?: Storage, keys?: any, crypto?: Crypto, log?: (msg: string) => void, passkey?: any}} [opts] */
  constructor(game, { storage = globalThis.localStorage, keys = new IdbKeys(), crypto = globalThis.crypto, log = () => {}, passkey = null } = {}) {
    Object.assign(this, { game, storage, keys, crypto, log, passkey });
    this.queue = Promise.resolve();
    this.opened = null;   // {secrets, key} once open; key null: plain
    this.locked = null;   // why, once the store can't be read
  }

  /** Run `f` after everything queued before it.
   *  @template T @param {() => T | PromiseLike<T>} f @returns {Promise<T>} */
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
    const viaPasskey = await this.passkeyKey();
    if (viaPasskey) return viaPasskey;
    let k = await this.keys.get(this.game);
    if (!k) {
      k = await newKey(this.crypto);
      await this.keys.put(this.game, k);
    }
    return k;
  }

  /** The data key under the game's passkey, when it asks for one and the
   *  browser has PRF: the passkey already made (a request may have needed
   *  the secrets before any was kept), else a new one. Null without PRF
   *  (said once). Throws when the player cancels, so nothing is kept without
   *  the passkey they asked for. */
  async passkeyKey() {
    if (!this.passkey) return null;
    const record = await this.keys.get(`passkey:${this.game}`);
    if (record) {
      try {
        return await this.passkey.open(record);
      } catch (e) {
        throw Object.assign(new Error(`their passkey didn't unlock them (${promptError(e)})`), { again: true });
      }
    }
    let made = null;
    if (await this.passkey.maybe()) {
      try {
        made = await this.passkey.make();
      } catch (e) {
        throw Object.assign(new Error(`no passkey was made (${promptError(e)})`), { again: true });
      }
    }
    if (!made) {
      this.log('[secret] no passkey with PRF here; the secrets use a key in IndexedDB instead');
      this.passkey = null;
      return null;
    }
    await this.keys.put(`passkey:${this.game}`, made.record);
    return made.key;
  }

  /** The key of a sealed entry: under its passkey when it has one (asks the
   *  player), else in IndexedDB. Throws why it can't be had. */
  async sealedKey() {
    const record = await this.keys.get(`passkey:${this.game}`);
    if (!record) return { key: await this.keys.get(this.game), passkey: false };
    if (!this.passkey) this.passkey = new Passkey(this.game, { crypto: this.crypto });
    try {
      return { key: await this.passkey.open(record), passkey: true };
    } catch (e) {
      throw Object.assign(new Error(`their passkey didn't unlock them (${promptError(e)})`), { again: true });
    }
  }

  /** Open the store: once, the first time a secret is needed. */
  async open() {
    if (this.opened) return this.opened;
    if (this.locked) throw new Error(this.locked);
    const found = parse(this.read());
    if (found.bad) return this.lock(found.bad);
    if (found.sealed) {
      let key, underPasskey = false;
      try {
        if (this.keys) ({ key, passkey: underPasskey } = await this.sealedKey());
      } catch (e) {
        // A cancelled passkey prompt: locked for now, asked again next time.
        if (e.again) return this.lock(e.message, true);
        return this.lock(`their key can't be read (${e.message ?? e})`);
      }
      if (key) {
        try {
          this.opened = { secrets: await unseal(key, this.game, found.sealed, this.crypto), key };
        } catch {
          // A move cut short (the passkey record kept, the secrets not yet
          // sealed again): they still open with their IndexedDB key.
          const old = underPasskey && (await this.keys.get(this.game).catch(() => null));
          const secrets = old && (await unseal(old, this.game, found.sealed, this.crypto).catch(() => null));
          if (!secrets) return this.lock("they don't open with their key (changed or damaged)");
          this.opened = { secrets, key };
          await this.finishMove();
          return this.opened;
        }
        if (this.passkey && !underPasskey) await this.movePasskey();
        return this.opened;
      }
      if (!this.keys) return this.lock('their key is in IndexedDB, which this page has none of');
      this.log('[secret] the key of these secrets is gone from this browser (site data cleared?): they start over');
      found.plain = {};
    }
    let key = null;
    try {
      key = await this.key();
    } catch (e) {
      if (e.again) return this.lock(e.message, true);
      this.log(`[secret] no key store here (${e.message ?? e}); keeping secrets in plain page storage`);
    }
    this.opened = { secrets: found.plain, key };
    if (key && Object.keys(found.plain).length) {
      await this.save();
      this.log('[secret] sealed the secrets in page storage with a key of their own');
    }
    return this.opened;
  }

  /** Secrets sealed with an IndexedDB key, in a game that asks for a
   *  passkey: seal them again under one, once. A cancelled prompt leaves them
   *  as they are, asked again on the next page load. */
  async movePasskey() {
    let key;
    try {
      key = await this.passkeyKey();
    } catch (e) {
      this.log(`[secret] the secrets stay under their IndexedDB key: ${e.message}`);
      return;
    }
    if (!key) return;
    this.opened.key = key;
    await this.finishMove();
  }

  /** Seal the secrets under the passkey's key, then forget the IndexedDB
   *  key (in that order, so a move cut short loses nothing). */
  async finishMove() {
    await this.save();
    await this.keys.delete?.(this.game);
    this.log('[secret] the secrets moved under a passkey');
  }

  /** Locked: why. `again`: only this time (a cancelled prompt), so the next
   *  request asks again. */
  lock(why, again = false) {
    if (!again) this.locked = why;
    this.log(`[secret] secrets are locked: ${why}`);
    throw new Error(why);
  }

  async save() {
    const { secrets, key } = this.opened;
    this.write(key ? await seal(key, this.game, secrets, this.crypto) : JSON.stringify(secrets));
  }

  /** The game's secrets, {name: Secret}. Throws why when they are locked. */
  all() {
    return this.then(async () => ({ ...(await this.open()).secrets }));
  }

  /** Keep (value null: forget) one secret, a Secret; `most` is the game's limit.
   *  Resolves to an error message, or null when kept. */
  set(name, value, most) {
    return this.change(name, () => value, most);
  }

  /** Keep a random secret for `hosts`, unless the game keeps one by that
   *  name (madeSecret). Resolves as set does. */
  make(name, most, hosts = []) {
    return this.change(name, (now) => madeSecret(now, hosts, this.crypto), most);
  }

  /** Keep what `f` gives for the secret kept now (undefined: none).
   *  @param {string} name @param {(now: Secret | undefined) => Secret | null | undefined} f
   *  @param {number} most @returns {Promise<string | null>} */
  change(name, f, most) {
    return this.then(async () => {
      let o;
      try { o = await this.open(); } catch (e) { return `${JSON.stringify(name)} not kept: secrets are locked: ${e.message}`; }
      const kept = Object.hasOwn(o.secrets, name) ? o.secrets[name] : undefined;
      const value = f(kept);
      if (value === kept) return null;
      const next = { ...o.secrets };
      if (value == null) delete next[name];
      else if (kept === undefined && Object.keys(next).length >= most) return `more than ${most} secrets`;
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
