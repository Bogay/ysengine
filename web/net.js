// Online multiplayer in the browser: the same lockstep protocol as
// src/net.rs, over the browser's WebSocket. Messages are YAML documents,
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
export function tokenOf(url) {
  const q = url.split('?')[1]?.split('#')[0];
  return q?.split('&').find((kv) => kv.startsWith('token='))?.slice(6) ?? null;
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
  text: '', pads: [],
}));

/** What a turn-based game updates on, in one player's input. */
export function hasEdge(p) {
  const some = (m) => m && Object.keys(m).length > 0;
  return some(p?.pressed) || some(p?.repeated) || !!p?.text ||
    (p?.pads ?? []).some((pad) => some(pad.pressed));
}

/** The desync check (src/net.rs DesyncCheck): every HASH_EVERY network
 *  ticks each machine hashes its state and sends the hash; the first
 *  mismatch is kept in `found` ({tick, player, mine, theirs}). */
export const HASH_EVERY = 60;
export const HASHES_KEPT = 10;
export const MAX_STATE_BYTES = 512 * 1024;

export class DesyncCheck {
  constructor() { this.mineAt = new Map(); this.theirsAt = new Map(); this.found = null; }
  static due(next) { return next > 0 && next % HASH_EVERY === 0; }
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
    if (mine === undefined || mine === theirs || this.found) return null;
    this.found = { tick, player, mine, theirs };
    return this.found;
  }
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
  /** Our input, sampled now, is for the tick `delay` ahead. Returns it. */
  local(input) {
    const tick = this.next + this.delay;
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

/** A connection to the relay: messages queue up in `inbox` until drained. */
export class NetClient {
  constructor(ws) {
    this.ws = ws;
    this.inbox = [];
    this.closed = null;
    this.waiters = [];
    ws.onmessage = (e) => {
      try { this.inbox.push(decode(e.data)); } catch (err) { console.warn(`[net] ${err.message}`); }
      this.wake();
    };
    ws.onclose = (e) => { this.closed ??= e.reason || 'connection closed'; this.wake(); };
    ws.onerror = () => { this.closed ??= 'could not reach the relay'; this.wake(); };
  }
  wake() { for (const w of this.waiters.splice(0)) w(); }
  send(msg) { if (this.ws.readyState === WebSocket.OPEN) this.ws.send(encode(msg)); }
  drain() { return this.inbox.splice(0); }
  /** The next message, waiting for it (for the handshake). */
  async next() {
    while (!this.inbox.length) {
      if (this.closed) throw new Error(`relay: ${this.closed}`);
      await new Promise((r) => this.waiters.push(r));
    }
    return this.inbox.shift();
  }
  close() { this.ws.close(); }
}

/** Join a room and wait until it starts: {client, start, me}. `say` reports progress. */
export async function join(url, game, players, delay, say = () => {}) {
  const ws = new WebSocket(url);
  const client = new NetClient(ws);
  await new Promise((ok, fail) => {
    ws.addEventListener('open', ok, { once: true });
    ws.addEventListener('close', () => fail(new Error(`could not reach the relay at ${url}`)), { once: true });
  });
  const room = roomOf(url);
  const hello = { type: 'hello', room, players, delay, game, version: VERSION };
  const token = tokenOf(url);
  if (token) hello.token = token;
  client.send(hello);
  let me = null;
  for (;;) {
    const m = await client.next();
    if (m.type === 'welcome') {
      me = m.player;
      say(`joined room ${room} as player ${me + 1} of ${m.players}; waiting for the others…`);
    } else if (m.type === 'start') {
      if (me == null) throw new Error('relay: start before welcome');
      return { client, start: m, me };
    } else if (m.type === 'error') {
      client.close();
      throw new Error(`relay: ${m.message}`);
    }
  }
}
