// Online multiplayer in the browser: the same lockstep protocol as
// src/net.rs, over the browser's WebSocket (and WebTransport datagrams for
// inputs, when the relay offers them; see src/wt.rs). Messages are YAML documents,
// one per text frame (js-yaml in web/vendor); see src/net.rs for the list.
import { load, dump } from './vendor/js-yaml.mjs';

export const VERSION = 1;
export const DEFAULT_DELAY = 4;
/** Turn-based games exchange input at this rate (as src/net.rs). */
export const TURN_RATE = 20;

/** A message as one YAML document. */
export const encode = (v) => dump(v, { noRefs: true });

/** Parse a message (YAML, so JSON works too). Keys come back sorted, as
 *  the desktop engine's maps are, so YS sees every input's keys in the same
 *  order on every machine. */
export function decode(text) {
  const v = load(text);
  if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('a message must be a map');
  return canon(v);
}

/** Objects with their keys sorted (by code unit, which for the ASCII key
 *  names of an input is the byte order serde_json's maps use). */
export function canon(v) {
  if (Array.isArray(v)) return v.map(canon);
  if (v && typeof v === 'object') {
    return Object.fromEntries(Object.keys(v).sort().map((k) => [k, canon(v[k])]));
  }
  return v;
}

/** The room named by a relay URL's path (`lobby` when there is none). */
export function roomOf(url) {
  const rest = url.includes('://') ? url.split('://')[1] : url;
  const i = rest.indexOf('/');
  const path = (i < 0 ? '' : rest.slice(i + 1)).split(/[?#]/)[0].replace(/^\/+|\/+$/g, '');
  return path || 'lobby';
}

/** The `token` query parameter of a relay URL, for relays started with --token. */
/** A relay URL without its query and fragment: the token and login token go
 *  in hello, not in the WebSocket request line where hosts and proxies log it. */
export function withoutQuery(url) { return url.split(/[?#]/)[0]; }

export function tokenOf(url) {
  const q = url.split('?')[1]?.split('#')[0];
  return q?.split('&').find((kv) => kv.startsWith('token='))?.slice(6) ?? null;
}

/** The login token for a relay with accounts (src/auth.rs): the `login`
 *  query parameter of its URL, or else the one given to setLogin (the play
 *  page takes it from its own ?login=). */
let defaultLogin = null;
export function setLogin(token) { defaultLogin = token || null; }
export function loginOf(url) {
  const q = url.split('?')[1]?.split('#')[0];
  return q?.split('&').find((kv) => kv.startsWith('login='))?.slice(6) || defaultLogin;
}

// The YS runtime this page runs games on, for the relay's runtime gate:
// players on different runtimes (libys/ys.wasm vs ysc) can't share a room,
// since their states would drift apart (src/relay.rs Hello::runtime).
let runtimeOf = () => 'libys';

/** Say which runtime games here run on: a function returning "libys" or
 *  "ysc <version>" (web/engine.js sets it from its Ys). */
export function setRuntime(f) { runtimeOf = f; }

// The netcode this page's game asks for: 'rollback', or null for lockstep
// (which sends nothing, so relays and engines from before rollback see the
// hello they always did). The relay keeps the first player's for the room.
let netcodeOf = () => null;
export function setNetcode(f) { netcodeOf = f; }
/** The input delay a room gets when nobody chose one. */
export const defaultDelay = () => (netcodeOf() === 'rollback' ? ROLLBACK_DELAY : DEFAULT_DELAY);

/** A hello or list with our YS runtime, the relay's token and our login
 *  token, if any. */
function credentials(msg, url) {
  msg.runtime = runtimeOf();
  if (msg.type === 'hello' && netcodeOf()) msg.netcode = netcodeOf();
  const token = tokenOf(url);
  if (token) msg.token = token;
  const login = loginOf(url);
  if (login) msg.login = login;
  return msg;
}

/** What init sees as env.net (src/net.rs net_env): me, players, and with
 *  accounts, every player's {id, name} from the start message. */
export function netEnv(me, players, start) {
  const env = { me, players };
  if (Array.isArray(start?.accounts)) env.accounts = start.accounts;
  return env;
}

/** One player's input as it travels: without dt and tick, and through the
 *  wire format, so every machine hands YS exactly the same values. */
export function playerInput(input) {
  const { dt, tick, ...rest } = input;
  return decode(encode(rest));
}

/** The input of the first `delay` ticks, for everybody: nothing held or
 *  pressed. Every machine must build exactly this (src/input.rs's
 *  Input::default() through player_input on the desktop). */
export const NEUTRAL = Object.freeze(canon({
  keys: {}, pressed: {}, released: {}, repeated: {},
  mouse: { x: 0, y: 0, down: false, pressed: false, released: false, wheel: 0, 'wheel-x': 0 },
  text: '', pads: [], touches: [],
}));

/** What a turn-based game updates on, in one player's input. */
export function hasEdge(p) {
  const some = (m) => m && Object.keys(m).length > 0;
  return some(p?.pressed) || some(p?.repeated) || !!p?.text ||
    (p?.pads ?? []).some((pad) => some(pad.pressed)) ||
    (p?.touches ?? []).some((t) => t.pressed === true || t.released === true);
}

/** The desync check (src/net.rs DesyncCheck): every HASH_EVERY network
 *  ticks (every tick on ysc, sent in batches) each machine hashes its state and sends the hash; the first
 *  mismatch is kept in `found` ({tick, player, mine, theirs}). */
export const HASH_EVERY = 60;
export const HASHES_KEPT = 10;
export const MAX_STATE_BYTES = 512 * 1024;

export class DesyncCheck {
  constructor() { this.mineAt = new Map(); this.theirsAt = new Map(); this.found = null; this.matched = null; }
  static due(next) { return DesyncCheck.dueEvery(next, HASH_EVERY); }
  static dueEvery(next, every) { return every > 0 && next > 0 && next % every === 0; }
  static forget(tick) { const old = tick - HASH_EVERY * HASHES_KEPT; return old >= 0 ? old : null; }
  mine(tick, hash) {
    this.mineAt.set(tick, hash);
    const old = DesyncCheck.forget(tick);
    if (old != null) {
      for (const m of [this.mineAt, this.theirsAt]) for (const t of m.keys()) if (t <= old) m.delete(t);
    }
    for (const [p, h] of this.theirsAt.get(tick) ?? []) {
      const d = this.compare(tick, p, h);
      if (d) return d;
    }
    return null;
  }
  theirs(player, tick, hash) {
    if (this.mineAt.has(tick)) return this.compare(tick, player, hash);
    const first = Math.min(...this.mineAt.keys());
    if (!this.mineAt.size || tick > first) {
      if (!this.theirsAt.has(tick)) this.theirsAt.set(tick, []);
      this.theirsAt.get(tick).push([player, hash]);
    }
    return null;
  }
  compare(tick, player, theirs) {
    const mine = this.mineAt.get(tick);
    if (mine !== undefined && mine === theirs) this.matched = Math.max(this.matched ?? 0, tick);
    if (mine === undefined || mine === theirs || this.found) return null;
    this.found = { tick, player, mine, theirs };
    return this.found;
  }
}

/** On ysc every tick is hashed, but the hashes go out HASH_BATCH at a time
 *  in one `hash` message (src/net.rs HashBatch): the newest as a plain
 *  `hash`, the ones before it in `earlier`, oldest first, `every` apart. */
export const HASH_BATCH = 10;

export class HashBatch {
  constructor() { this.pending = []; this.every = 0; }
  /** Our hash for `tick`; returns the messages to send now. */
  push(tick, hash, every, batch) {
    const out = [];
    const last = this.pending[this.pending.length - 1];
    if (last && (last[0] + every !== tick || every !== this.every)) {
      const m = this.flush();
      if (m) out.push(m);
    }
    this.every = every;
    this.pending.push([tick, hash]);
    if (this.pending.length >= Math.max(batch, 1)) out.push(this.flush());
    return out;
  }
  flush() {
    if (!this.pending.length) return null;
    const [tick, hash] = this.pending[this.pending.length - 1];
    const msg = { type: 'hash', tick, hash };
    if (this.pending.length > 1) {
      msg.every = this.every;
      msg.earlier = this.pending.slice(0, -1).map(([, h]) => h);
    }
    this.pending = [];
    return msg;
  }
}

/** The [tick, hash] pairs in a `hash` message, oldest first. */
export function hashesIn(m) {
  if (!Number.isInteger(m?.tick) || typeof m?.hash !== 'number') return [];
  const earlier = Array.isArray(m.earlier) ? m.earlier.filter((h) => typeof h === 'number') : [];
  const every = Number.isInteger(m.every) ? m.every : 0;
  if (every <= 0 || earlier.length * every > m.tick) return [[m.tick, m.hash]];
  const n = earlier.length;
  return [...earlier.map((h, i) => [m.tick - (n - i) * every, h]), [m.tick, m.hash]];
}

/** What to say about a desync (as src/net.rs's Display for Desync). */
export const desyncText = (d) => `out of sync with player ${d.player + 1} since tick ${d.tick} or earlier`;

/** Where two states differ, as `path: a vs b` lines (src/net.rs state_diff). */
export function stateDiff(a, b, max = 10) {
  const out = [];
  const short = (v) => { const s = v === undefined ? '(missing)' : JSON.stringify(v); return s.length > 60 ? `${s.slice(0, 57)}...` : s; };
  const walk = (x, y, path) => {
    if (out.length >= max) return;
    const at = (k) => (path ? `${path}.${k}` : `${k}`);
    const isMap = (v) => v && typeof v === 'object' && !Array.isArray(v);
    if (isMap(x) && isMap(y)) {
      for (const k of [...new Set([...Object.keys(x), ...Object.keys(y)])].sort()) {
        if (k in x && k in y) walk(x[k], y[k], at(k));
        else out.push(`${at(k)}: ${short(x[k])} vs ${short(y[k])}`);
        if (out.length >= max) return;
      }
    } else if (Array.isArray(x) && Array.isArray(y) && x.length === y.length) {
      x.forEach((v, i) => walk(v, y[i], at(i)));
    } else if (JSON.stringify(x) !== JSON.stringify(y)) {
      out.push(`${path || '(the state)'}: ${short(x)} vs ${short(y)}`);
    }
  };
  walk(a, b, '');
  return out;
}

/** Which inputs are here and which tick may run next (src/net.rs Lockstep). */
export class Lockstep {
  constructor(me, players, delay, neutral) {
    Object.assign(this, { me, players, delay, next: 0 });
    this.inputs = new Map();
    for (let t = 0; t < delay; t++) this.inputs.set(t, Array(players).fill(neutral));
  }
  receive(player, tick, input) {
    if (player >= this.players || tick < this.next) return;
    if (!this.inputs.has(tick)) this.inputs.set(tick, Array(this.players).fill(undefined));
    this.inputs.get(tick)[player] = input;
  }
  ready() {
    const s = this.inputs.get(this.next);
    return !!s && s.every((i) => i !== undefined);
  }
  waitingFor() {
    const s = this.inputs.get(this.next);
    return [...Array(this.players).keys()].filter((p) => !s || s[p] === undefined);
  }
  has(player, tick) { return this.inputs.get(tick)?.[player] !== undefined; }
  /** Our input, sampled now, is for the tick `delay` ahead. Returns that
   *  tick, or null when our input for it is already here (after rejoining,
   *  our own inputs replay from the relay's log until we reach the present). */
  local(input) {
    const tick = this.next + this.delay;
    if (this.has(this.me, tick)) return null;
    this.receive(this.me, tick, input);
    return tick;
  }
  take() {
    const s = this.inputs.get(this.next) ?? [];
    this.inputs.delete(this.next);
    this.next++;
    return s.map((i) => i ?? null);
  }
}

//------------------------------------------------------------------ rollback
// The same bookkeeping as src/net.rs Rollback (see there); the web-unify
// plan moves it into the wasm core, so this mirror stays as small as it can.
// tests/net/rollback-vectors.yaml holds both to the same behaviour.

export const ROLLBACK_DELAY = 2;
export const ROLLBACK_WINDOW = 8;
export const SKIP_SAMPLES = 16;

/** A player's last input with every edge cleared (src/net.rs without_edges). */
export function withoutEdges(input) {
  const v = structuredClone(input);
  if (!isMap(v)) return canon(v);
  const set = (m, keys, to) => { for (const k of keys) if (k in m) m[k] = structuredClone(to); };
  set(v, ['pressed', 'released', 'repeated'], {});
  set(v, ['text'], '');
  delete v.paste;
  if (isMap(v.mouse)) {
    set(v.mouse, ['pressed', 'released'], false);
    set(v.mouse, ['wheel', 'wheel-x', 'clicks', 'dx', 'dy'], 0);
  }
  if (Array.isArray(v.pads)) for (const pad of v.pads.filter(isMap)) set(pad, ['pressed', 'released'], {});
  if (Array.isArray(v.touches)) {
    v.touches = v.touches.filter((t) => t?.released !== true);
    for (const t of v.touches.filter(isMap)) set(t, ['pressed'], false);
  }
  return canon(v);
}

// Key order does not matter, as for serde_json values: a real input that
// equals the guess must not roll back just because its keys came in another order.
const sameValue = (a, b) => JSON.stringify(canon(a)) === JSON.stringify(canon(b));

export class Rollback {
  constructor(me, players, delay, window, neutral) {
    Object.assign(this, { me, players, delay, window, next: 0, base: 0 });
    this.last = Array(players).fill(neutral);
    this.inputs = new Map(); // tick -> [input | undefined] by player, from base on
    this.ran = new Map(); // tick -> what it last ran on, base..next
    this.heard = Array(players).fill(null);
    this.samples = [];
    for (let t = 0; t < delay; t++) this.inputs.set(t, Array(players).fill(neutral));
  }
  receive(player, tick, input) {
    if (player >= this.players || tick < this.base) return;
    this.heard[player] = Math.max(this.heard[player] ?? tick, tick);
    if (!this.inputs.has(tick)) this.inputs.set(tick, Array(this.players).fill(undefined));
    const slot = this.inputs.get(tick);
    if (slot[player] === undefined) slot[player] = input;
    this.forget();
  }
  has(player, tick) { return this.inputs.get(tick)?.[player] !== undefined; }
  local(input) {
    const tick = this.next + this.delay;
    if (this.has(this.me, tick)) return null;
    this.receive(this.me, tick, input);
    return tick;
  }
  predicted(player, tick) {
    // Ticks below `tick`, newest first (keys of `inputs` are in insertion order, not sorted).
    let best = null;
    for (const [t, s] of this.inputs) {
      if (t < tick && s[player] !== undefined && (best === null || t > best)) best = t;
    }
    return withoutEdges(best === null ? this.last[player] : this.inputs.get(best)[player]);
  }
  inputsFor(tick) {
    const inputs = [], predicted = [];
    for (let p = 0; p < this.players; p++) {
      const real = this.inputs.get(tick)?.[p];
      inputs.push(real !== undefined ? real : this.predicted(p, tick));
      predicted.push(real === undefined);
    }
    return { inputs, predicted };
  }
  run(tick) {
    if (tick < this.base || tick > this.next) throw new Error(`run(${tick}) outside ${this.base}..=${this.next}`);
    const { inputs, predicted } = this.inputsFor(tick);
    this.ran.set(tick, inputs);
    if (tick === this.next) this.next++;
    // A re-run (tick + 1 < next) goes on to every later tick, whose state
    // follows from this one, so none of those settles yet.
    this.forget(tick + 1 < this.next ? tick + 1 : Infinity);
    return { tick, inputs, predicted };
  }
  rollbackTo() {
    for (let t = this.base; t < this.next; t++) {
      if (!sameValue(this.inputsFor(t).inputs, this.ran.get(t))) return t;
    }
    return null;
  }
  confirmed() {
    let t = this.base;
    while (this.inputs.get(t)?.every((i) => i !== undefined)) t++;
    return t;
  }
  settled() { return this.base; }
  waitingFor() {
    const t = this.confirmed();
    return [...Array(this.players).keys()].filter((p) => !this.has(p, t));
  }
  canAdvance() { return this.next < this.confirmed() + this.window; }
  shouldSkip(rttTicks) {
    const others = this.heard.filter((_, p) => p !== this.me);
    if (!others.length || others.some((h) => h === null)) return false;
    const theirs = Math.min(...others) - this.delay + rttTicks / 2;
    this.samples.push(this.next - theirs);
    if (this.samples.length > SKIP_SAMPLES) this.samples.shift();
    const ahead = this.samples.length === SKIP_SAMPLES &&
      this.samples.reduce((a, b) => a + b, 0) / SKIP_SAMPLES > 1;
    if (ahead) this.samples = [];
    return ahead;
  }
  forget(limit = Infinity) {
    const settle = Math.min(this.confirmed(), this.next, this.rollbackTo() ?? Infinity, limit);
    for (; this.base < settle; this.base++) {
      const slot = this.inputs.get(this.base);
      if (slot) slot.forEach((i, p) => { if (i !== undefined) this.last[p] = i; });
      this.inputs.delete(this.base);
      this.ran.delete(this.base);
    }
  }
}

//-------------------------------------------------------------- WebTransport

// When the relay offers WebTransport in `welcome`, inputs also go out as
// datagrams that repeat the last few inputs (src/wt.rs has the details), so
// one lost packet stalls nobody. The WebSocket keeps carrying everything,
// inputs included, so a browser without WebTransport, or a network that
// blocks UDP, plays exactly as before. `?wt=0` in the page URL turns it off.

/** At most this many inputs go in one datagram (src/wt.rs REPEAT). */
export const REPEAT = 8;
/** The datagram size to assume when the browser does not say. */
export const DATAGRAM_BYTES = 1150;

const sameKeys = (a, b) => {
  const ka = Object.keys(a).sort(), kb = Object.keys(b).sort();
  return ka.length === kb.length && ka.every((k, i) => k === kb[i]);
};
const isMap = (v) => v && typeof v === 'object' && !Array.isArray(v);

/** The `inputs` datagram for [tick, input] entries (newest first), with as
 *  many as fit in `max` bytes; null when not even the newest fits. Older
 *  inputs hold only the fields that differ from the next one (src/wt.rs pack). */
export function packInputs(entries, player, max) {
  const list = entries.slice(0, REPEAT).map(([tick, input], i) => {
    const newer = i > 0 ? entries[i - 1][1] : null;
    if (!isMap(input) || !isMap(newer) || !sameKeys(input, newer)) return { tick, input };
    const changed = {};
    for (const k of Object.keys(input).sort()) {
      if (JSON.stringify(input[k]) !== JSON.stringify(newer[k])) changed[k] = input[k];
    }
    return Object.keys(changed).length ? { tick, changed } : { tick };
  });
  while (list.length) {
    const msg = { type: 'inputs', inputs: list };
    if (player != null) msg.player = player;
    const text = encode(msg);
    if (new TextEncoder().encode(text).length <= max) return text;
    list.pop();
  }
  return null;
}

/** The [tick, input] entries of an `inputs` datagram, each input whole again. */
export function inputEntries(msg) {
  const out = [];
  for (const e of Array.isArray(msg?.inputs) ? msg.inputs : []) {
    if (!Number.isInteger(e?.tick)) break;
    let input;
    if (e.input !== undefined) input = e.input;
    else if (out.length) input = canon({ ...out[out.length - 1][1], ...(isMap(e.changed) ? e.changed : {}) });
    else break;
    out.push([e.tick, input]);
  }
  return out;
}

/** An `inputs` datagram from the relay as the `input` messages a WebSocket brings. */
export function unpackInputs(msg) {
  if (msg?.type !== 'inputs' || !Number.isInteger(msg.player)) return [];
  return inputEntries(msg).map(([tick, input]) => ({ type: 'input', player: msg.player, tick, input }));
}

/** Take the relay's WebTransport offer (unless the page says ?wt=0). */
const wantWebTransport = () => typeof WebTransport !== 'undefined' &&
  (typeof location === 'undefined' || new URLSearchParams(location.search).get('wt') !== '0');

const hexBytes = (hex) => new Uint8Array((hex.match(/../g) ?? []).map((h) => parseInt(h, 16)));

async function readAll(readable) {
  const reader = readable.getReader();
  const parts = [];
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    parts.push(...value);
  }
  return new TextDecoder().decode(new Uint8Array(parts));
}

/** A connection to the relay: messages queue up in `inbox` until drained. */
export class NetClient {
  constructor(ws) {
    this.ws = ws;
    this.inbox = [];
    this.closed = null;
    this.waiters = [];
    /** True while inputs also travel as WebTransport datagrams. */
    this.datagrams = false;
    this.wt = null;
    this.recent = [];
    ws.onmessage = (e) => {
      try {
        const m = decode(e.data);
        // The relay offers WebTransport: open it alongside.
        if (m.type === 'welcome' && m.webtransport && wantWebTransport()) this.openWebTransport(m);
        this.inbox.push(m);
      } catch (err) { console.warn(`[net] ${err.message}`); }
      this.wake();
    };
    ws.onclose = (e) => { this.closed ??= e.reason || 'connection closed'; this.wake(); this.closeWebTransport(); };
    ws.onerror = () => { this.closed ??= 'could not reach the relay'; this.wake(); };
  }
  wake() { for (const w of this.waiters.splice(0)) w(); }
  send(msg) {
    // Nothing once the WebSocket is closing (the game is over), so no input
    // goes out as a datagram alone.
    if (this.ws.readyState !== WebSocket.OPEN) return;
    this.ws.send(encode(msg));
    if (msg.type === 'input' && this.datagrams) {
      this.recent.unshift([msg.tick, msg.input]);
      this.recent.length = Math.min(this.recent.length, REPEAT);
      const d = packInputs(this.recent, null, this.datagramMax);
      if (d) this.writer.write(new TextEncoder().encode(d)).catch(() => {});
    }
  }
  drain() { return this.inbox.splice(0); }
  /** The next message, waiting for it (for the handshake). */
  async next() {
    while (!this.inbox.length) {
      if (this.closed) throw new Error(`relay: ${this.closed}`);
      await new Promise((r) => this.waiters.push(r));
    }
    return this.inbox.shift();
  }
  close() { this.ws.close(); this.closeWebTransport(); }

  /** Open a WebTransport session for the offer in `welcome`, attach it to
   *  our seat, and read the others' inputs from its datagrams. */
  async openWebTransport(welcome) {
    const offer = welcome.webtransport;
    let host;
    try { host = new URL(this.ws.url).hostname; } catch { return; }
    // A pinned certificate is not checked against the name, and a relay on a
    // machine without IPv6 is not on ::1, which browsers may try first.
    if (host === 'localhost' && offer.hashes?.length) host = '127.0.0.1';
    const url = `https://${host}:${offer.port}/${welcome.room}`;
    const options = {};
    if (offer.hashes?.length) {
      options.serverCertificateHashes = offer.hashes.map((h) => ({ algorithm: 'sha-256', value: hexBytes(h) }));
    }
    try {
      const wt = new WebTransport(url, options);
      this.wt = wt;
      wt.closed.catch(() => {}).finally(() => { this.datagrams = false; });
      const timeout = new Promise((_, fail) => setTimeout(() => fail(new Error(`${url} did not answer`)), 5000));
      await Promise.race([wt.ready, timeout]);
      const stream = await wt.createBidirectionalStream();
      const out = stream.writable.getWriter();
      await out.write(new TextEncoder().encode(encode({ type: 'attach', room: welcome.room, player: welcome.player, key: offer.key })));
      await out.close();
      const answer = decode(await Promise.race([readAll(stream.readable), timeout]));
      if (answer.type !== 'attached') throw new Error(answer.message ?? 'the relay refused the session');
      if (this.wt !== wt) return;
      this.writer = wt.datagrams.writable.getWriter();
      this.datagramMax = Math.min(wt.datagrams.maxDatagramSize || DATAGRAM_BYTES, DATAGRAM_BYTES);
      this.datagrams = true;
      console.log(`[net] inputs also go as WebTransport datagrams (${url})`);
      const reader = wt.datagrams.readable.getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        try {
          const got = unpackInputs(decode(new TextDecoder().decode(value)));
          if (got.length) { this.inbox.push(...got); this.wake(); }
        } catch { /* a datagram we cannot read */ }
      }
    } catch (e) {
      if (this.wt) console.log(`[net] no WebTransport (${e.message ?? e}); inputs go over the WebSocket only`);
    }
    this.datagrams = false;
  }
  closeWebTransport() {
    const wt = this.wt;
    this.wt = null;
    this.datagrams = false;
    try { wt?.close(); } catch { /* already closed */ }
  }
}

/** Join a room and wait until it starts: {client, start, me, welcome}.
 *  `say` reports progress. `rejoin` holds secrets of seats this browser
 *  held in the room: the relay gives one back if its game is still on. */
export async function join(url, game, players, delay, say = () => {}, rejoin = []) {
  const ws = new WebSocket(withoutQuery(url));
  const client = new NetClient(ws);
  await new Promise((ok, fail) => {
    ws.addEventListener('open', ok, { once: true });
    ws.addEventListener('close', () => fail(new Error(`could not reach the relay at ${withoutQuery(url)}`)), { once: true });
  });
  const room = roomOf(url);
  const hello = credentials({ type: 'hello', room, players, delay, game, version: VERSION }, url);
  if (rejoin.length) hello.rejoin = rejoin;
  client.send(hello);
  let welcome = null;
  for (;;) {
    const m = await client.next();
    if (m.type === 'welcome') {
      welcome = m;
      const who = m.account ? ` (${m.account.name})` : '';
      say(m.rejoined ? `back in room ${room} as player ${m.player + 1}${who}; catching up…`
        : `joined room ${room} as player ${m.player + 1} of ${m.players}${who}; waiting for the others…`);
    } else if (m.type === 'start') {
      if (welcome == null) throw new Error('relay: start before welcome');
      return { client, start: m, me: welcome.player, welcome };
    } else if (m.type === 'error') {
      client.close();
      throw new Error(`relay: ${m.message}`);
    }
  }
}

/** The hello that takes our seat back over a new connection after the old
 *  one dropped (src/net.rs rejoin_hello). `from`: the first tick we still
 *  need inputs for. */
export function rejoinHello(url, game, secret, from) {
  return credentials({ type: 'hello', room: roomOf(url), players: 0, delay: 0, game, version: VERSION, rejoin: secret, from }, url);
}

/** The rejoin secrets this browser holds for a room (src/net.rs Secrets),
 *  in localStorage, so reloading the page takes the seat back. */
export class Secrets {
  constructor(url, game) { this.key = `gay-engine-rejoin:${url.split(/[?#]/)[0]}\n${game}`; }
  read() {
    try { return JSON.parse(localStorage.getItem(this.key)) ?? {}; } catch { return {}; }
  }
  write(seats) {
    try {
      if (Object.keys(seats).length) localStorage.setItem(this.key, JSON.stringify(seats));
      else localStorage.removeItem(this.key);
    } catch { /* storage off: no rejoining after a reload */ }
  }
  all() { return Object.values(this.read()).filter((s) => typeof s === 'string'); }
  keep(me, secret) { this.write({ ...this.read(), [me]: secret }); }
  forget(me) { const seats = this.read(); delete seats[me]; this.write(seats); }
}

//--------------------------------------------------------------------- lobby

/** The path of the relay's lobby (src/relay.rs LOBBY_PATH). */
export const LOBBY_PATH = '_rooms';

/** A relay URL with a room as its path, keeping the relay's ?token=. */
export function roomUrl(relay, room) {
  const [base, query] = relay.split('?');
  const [scheme, rest] = base.split('#')[0].includes('://') ? base.split('#')[0].split('://') : ['ws', base];
  const host = rest.split('/')[0];
  return `${scheme}://${host}/${room}${query !== undefined ? `?${query}` : ''}`;
}

/** A room name as it can go in a URL path (src/net.rs clean_room). */
export function cleanRoom(name) {
  return [...String(name ?? '').trim()].slice(0, 40)
    .map((c) => (/[A-Za-z0-9_-]/.test(c) ? c : '-')).join('').replace(/^-+|-+$/g, '');
}

/** Open a socket that never throws: failures arrive as client.closed. */
export function openClient(url) {
  let ws;
  try { ws = new WebSocket(withoutQuery(url)); } catch (e) {
    const c = new NetClient({ readyState: 3, send() {}, close() {} });
    c.closed = `could not reach the relay at ${withoutQuery(url)}: ${e.message}`;
    return c;
  }
  const client = new NetClient(ws);
  // Messages sent before the socket opens go out when it does.
  client.pending = [];
  const send = client.send.bind(client);
  client.send = (m) => (ws.readyState === WebSocket.CONNECTING ? client.pending.push(m) : send(m));
  ws.addEventListener('open', () => { for (const m of client.pending.splice(0)) send(m); }, { once: true });
  return client;
}

/** The relay's lobby, as src/net.rs Lobby: the game drives it with `lobby`
 *  effects (list, join, leave) and sees it as input.lobby. */
export class Lobby {
  constructor(relay, game) {
    Object.assign(this, { relay, game, lister: null, rooms: null, account: null, joining: null, error: null, notice: null, made: 0 });
  }
  shownRelay() { return this.relay.split(/[?#]/)[0].replace(/\/+$/, ''); }
  effect(fx) {
    const what = fx.lobby;
    if (what === 'list') this.list();
    else if (what === 'join') {
      const room = cleanRoom(fx.room) || this.madeUpName();
      this.join(room, fx.players ?? 2, fx.delay ?? defaultDelay(), !!fx.private, String(fx.password ?? ''));
    } else if (what === 'leave') this.leave();
    else console.warn(`[lobby] unknown lobby effect ${JSON.stringify(what)} (use list, join or leave)`);
  }
  madeUpName() {
    this.made++;
    const slug = cleanRoom(this.game.toLowerCase()) || 'room';
    return `${slug}-${String(crypto.getRandomValues(new Uint32Array(1))[0] % 10000).padStart(4, '0')}`;
  }
  list() {
    if (!this.lister || this.lister.closed) this.lister = openClient(roomUrl(this.relay, LOBBY_PATH));
    this.lister.send(credentials({ type: 'list', game: this.game, version: VERSION }, this.relay));
  }
  join(room, players, delay, priv, password) {
    this.leave();
    const client = openClient(roomUrl(this.relay, room));
    const hello = credentials({ type: 'hello', room, players, delay, game: this.game, version: VERSION }, this.relay);
    if (priv) hello.private = true;
    if (password) hello.password = password;
    client.send(hello);
    this.error = null;
    this.notice = null;
    this.joining = { client, room, players, delay, me: null };
  }
  leave() {
    this.joining?.client.close();
    this.joining = null;
  }
  /** Read what the relay said: {client, start, me, room} once the room starts. */
  poll() {
    const l = this.lister;
    if (l) {
      for (const m of l.drain()) {
        if (m.type === 'rooms') {
          this.rooms = m.rooms ?? [];
          this.account = m.account ?? null;
          if (!this.joining) this.error = null;
        }
        else if (m.type === 'error') this.error = m.message;
      }
      if (l.closed) {
        if (this.rooms == null && this.error == null) this.error = `cannot reach the relay: ${l.closed}`;
        this.lister = null;
      }
    }
    const j = this.joining;
    if (!j) return null;
    for (const m of j.client.drain()) {
      if (m.type === 'welcome') { j.me = m.player; j.players = m.players ?? j.players; j.welcome = m; }
      else if (m.type === 'start') {
        this.joining = null;
        if (j.me == null) { this.error = 'relay: start before welcome'; return null; }
        return { client: j.client, start: m, me: j.me, room: j.room, welcome: j.welcome };
      } else if (m.type === 'error') {
        this.error = m.message ?? 'error';
        this.leave();
        return null;
      }
    }
    if (j.client.closed) { this.error = `lost the relay: ${j.client.closed}`; this.joining = null; }
    return null;
  }
  /** What the game sees as input.lobby. */
  snapshot() {
    const v = { relay: this.shownRelay(), rooms: this.rooms };
    if (this.account) v.account = this.account;
    const j = this.joining;
    if (j) {
      Object.assign(v, { status: j.me == null ? 'joining' : 'waiting', room: j.room, players: j.players, delay: j.delay });
      if (j.me != null) v.me = j.me;
    } else v.status = 'idle';
    if (this.error) v.error = this.error;
    if (this.notice) v.notice = this.notice;
    return canon(v);
  }
  /** What init sees as env.lobby. */
  env(room) {
    const v = { relay: this.shownRelay() };
    if (this.notice) v.notice = this.notice;
    if (room) v.room = room;
    return v;
  }
  close() {
    this.lister?.close();
    this.lister = null;
    this.leave();
  }
}
