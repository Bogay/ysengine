// The leaderboard's rules, with no Worker APIs in them, so `node --test`
// checks them (rules.test.mjs) without wrangler: what a board allows, what a
// score must look like, and how a login token is checked. index.js is the
// Worker and its Durable Object, which use these.

/** A board name: letters, digits, `_` and `-`, at most 40 of them. */
export const BOARD_NAME = /^[A-Za-z0-9_-]{1,40}$/;
/** The most entries one GET returns. */
export const MAX_LIMIT = 100;
/** The largest POST body read, in bytes. */
export const MAX_BODY = 4096;
/** How far the Worker's clock may be off from a token issuer's, in seconds. */
export const LEEWAY = 60;
/** The longest account id (`sub`) a login token may carry. */
export const MAX_ID = 128;

/** What a board gets for every setting it leaves out. */
export const DEFAULTS = Object.freeze({
  min: 0, // the lowest score taken
  max: 1_000_000_000, // the highest score taken
  order: 'high', // 'high': bigger is better; 'low': smaller is better (times)
  keep: 'all', // 'all': every score; 'best': each player's best only
  name_max: 16, // the longest name, in characters
  rows: 10_000, // the most entries a board keeps; the worst go first
  per_minute: 10, // scores one address may send to the board in a minute
});

const fail = (status, error) => ({ ok: false, status, error });

/**
 * The settings of `board` from the BOARDS variable (an object of board name
 * to settings, `*` for every board it doesn't name), or an error answer:
 * 404 for a board BOARDS doesn't allow, 500 for settings that make no sense.
 */
export function boardConfig(boards, board) {
  if (!BOARD_NAME.test(board)) return fail(404, 'no such board');
  let all = boards;
  if (typeof all === 'string') {
    try { all = JSON.parse(all); } catch { return fail(500, 'BOARDS is not JSON'); }
  }
  if (all == null || typeof all !== 'object') return fail(404, 'no such board');
  const own = Object.hasOwn(all, board) ? all[board] : Object.hasOwn(all, '*') ? all['*'] : undefined;
  if (own == null || typeof own !== 'object') return fail(404, 'no such board');
  const c = { ...DEFAULTS, ...own };
  const int = (k, lo) => Number.isSafeInteger(c[k]) && c[k] >= lo;
  if (!Number.isSafeInteger(c.min) || !Number.isSafeInteger(c.max) || c.min > c.max) {
    return fail(500, `board ${board}: min and max must be whole numbers, min <= max`);
  }
  if (c.order !== 'high' && c.order !== 'low') return fail(500, `board ${board}: order is high or low`);
  if (c.keep !== 'all' && c.keep !== 'best') return fail(500, `board ${board}: keep is all or best`);
  if (!int('name_max', 1) || !int('rows', 1) || !int('per_minute', 0)) {
    return fail(500, `board ${board}: name_max, rows and per_minute are whole numbers`);
  }
  return { ok: true, config: c };
}

/** `?limit=N`: 10 when left out, 1 to MAX_LIMIT, else null. */
export function parseLimit(text) {
  if (text == null || text === '') return 10;
  if (!/^\d{1,4}$/.test(text)) return null;
  const n = Number(text);
  return n >= 1 && n <= MAX_LIMIT ? n : null;
}

// Characters a name can't have: control characters, and the invisible and
// text-direction ones that let one name pose as another (as src/auth.rs).
const HIDDEN = /[\p{Cc}\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFEFF]/gu;

/** A name as everyone sees it: hidden characters gone, trimmed. */
export function cleanName(name, max) {
  const chars = [...String(name).replace(HIDDEN, '').trim()];
  return chars.slice(0, max).join('').trim();
}

/**
 * A POSTed score, checked against the board's settings: `{name, score}`
 * (`account`, from a login token, names the player instead of `name`).
 * Gives `{ok, entry: {player, name, score}}` or an error answer.
 */
export function checkEntry(body, config, account = null) {
  if (body == null || typeof body !== 'object' || Array.isArray(body)) {
    return fail(400, 'send {"name": text, "score": number}');
  }
  const { score } = body;
  if (typeof score !== 'number' || !Number.isSafeInteger(score)) return fail(400, 'score must be a whole number');
  if (score < config.min || score > config.max) return fail(422, `score must be ${config.min} to ${config.max}`);
  if (account) {
    const name = cleanName(account.name, config.name_max) || cleanName(account.id, config.name_max);
    return { ok: true, entry: { player: `id:${account.id}`, name, score } };
  }
  if (typeof body.name !== 'string') return fail(400, 'name must be text');
  const cut = cleanName(body.name, Infinity);
  if (cut === '') return fail(400, 'name is empty');
  if ([...cut].length > config.name_max) return fail(422, `name is longer than ${config.name_max} characters`);
  return { ok: true, entry: { player: `name:${cut}`, name: cut, score } };
}

/** Does `a` beat `b` on a board with this order? (A tie doesn't.) */
export const beats = (order, a, b) => (order === 'low' ? a < b : a > b);

// ---- shared secret

/** Compare two strings in time that doesn't depend on where they differ. */
export function sameText(a, b) {
  const x = new TextEncoder().encode(String(a));
  const y = new TextEncoder().encode(String(b));
  let diff = x.length ^ y.length;
  for (let i = 0; i < Math.max(x.length, y.length); i++) diff |= (x[i] ?? 0) ^ (y[i] ?? 0);
  return diff === 0;
}

/** The token in `Authorization: Bearer <token>`, or null. */
export function bearer(header) {
  const m = /^Bearer\s+(\S+)\s*$/i.exec(header ?? '');
  return m ? m[1] : null;
}

// ---- login tokens (the accounts of src/auth.rs: JWTs signed hs256 or EdDSA)

const b64url = (text) => {
  if (!/^[A-Za-z0-9_-]*$/.test(text)) throw new Error('not base64url');
  const s = text.replace(/-/g, '+').replace(/_/g, '/');
  const bin = atob(s + '='.repeat((4 - (s.length % 4)) % 4));
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
};

/**
 * The keys in JWT_KEY, the same text as `gay-engine serve --jwt-key`:
 * `hs256:<secret>` (at least 32 characters) or `ed25519:<public key>`
 * (base64url), several separated by commas or spaces. Throws on a key
 * it can't use.
 */
export async function parseKeys(text) {
  const keys = [];
  for (const part of String(text ?? '').split(/[\s,]+/).filter(Boolean)) {
    const at = part.indexOf(':');
    const kind = at < 0 ? '' : part.slice(0, at);
    const body = part.slice(at + 1);
    if (kind === 'hs256') {
      if (body.length < 32) throw new Error('an hs256 secret must be at least 32 characters');
      const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(body), { name: 'HMAC', hash: 'SHA-256' }, false, ['verify']);
      keys.push({ alg: 'HS256', key, algorithm: 'HMAC' });
    } else if (kind === 'ed25519') {
      let raw;
      try { raw = b64url(body); } catch { throw new Error('an ed25519 public key is base64url'); }
      if (raw.length !== 32) throw new Error('an ed25519 public key is 32 bytes');
      const key = await crypto.subtle.importKey('raw', raw, { name: 'Ed25519' }, false, ['verify']);
      keys.push({ alg: 'EdDSA', key, algorithm: 'Ed25519' });
    } else if (kind === 'ed25519-secret') {
      throw new Error('JWT_KEY takes the public ed25519:... key; keep the ed25519-secret one where tokens are made');
    } else {
      throw new Error('a key looks like hs256:<secret> or ed25519:<public key>');
    }
  }
  if (keys.length === 0) throw new Error('no keys given');
  return keys;
}

/**
 * Check a login token at `now` (seconds): signature, expiry, issuer and
 * audience, as src/auth.rs does. Gives `{ok, account: {id, name}}` or an
 * error answer (401).
 */
export async function verifyToken(token, keys, now, { issuer, audience } = {}) {
  const bad = (why) => fail(401, `login token: ${why}`);
  const parts = String(token).trim().split('.');
  if (parts.length !== 3) return bad('not a JWT');
  let header, claims, sig;
  try {
    header = JSON.parse(new TextDecoder().decode(b64url(parts[0])));
    claims = JSON.parse(new TextDecoder().decode(b64url(parts[1])));
    sig = b64url(parts[2]);
  } catch {
    return bad('not a JWT');
  }
  const signed = new TextEncoder().encode(`${parts[0]}.${parts[1]}`);
  let trusted = false;
  for (const k of keys) {
    if (header?.alg !== k.alg) continue;
    // A signature of the wrong length throws (Ed25519) rather than failing.
    const ok = await crypto.subtle.verify(k.algorithm, k.key, sig, signed).catch(() => false);
    if (ok) { trusted = true; break; }
  }
  if (!trusted) return bad(`not signed by a key this board trusts (${header?.alg})`);
  if (claims == null || typeof claims !== 'object' || Array.isArray(claims)) return bad('not a JWT');
  if (typeof claims.exp !== 'number') return bad('no expiry (exp)');
  if (claims.exp + LEEWAY <= now) return bad('expired; sign in again');
  if (typeof claims.nbf === 'number' && claims.nbf > now + LEEWAY) return bad('not valid yet (nbf)');
  if (issuer && claims.iss !== issuer) return bad(`not from ${JSON.stringify(issuer)} (iss)`);
  if (audience) {
    const aud = Array.isArray(claims.aud) ? claims.aud : [claims.aud];
    if (!aud.includes(audience)) return bad(`not for ${JSON.stringify(audience)} (aud)`);
  }
  const id = typeof claims.sub === 'string' ? claims.sub.trim() : '';
  if (!id) return bad('names no account (sub)');
  if ([...id].length > MAX_ID || /\p{Cc}/u.test(id)) return bad('account id (sub) too long or has control characters');
  const name = typeof claims.name === 'string' ? claims.name : typeof claims.preferred_username === 'string' ? claims.preferred_username : '';
  return { ok: true, account: { id, name } };
}
