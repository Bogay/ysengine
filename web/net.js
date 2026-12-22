// Online multiplayer in the browser. The protocol is the desktop's own:
// crates/gay-formats/src/netcode.rs (lockstep, rollback, the desync check, messages, rejoin
// secrets, datagram packing) and crates/gay-formats/src/wire.rs (KYAML messages), compiled
// into the engine's wasm module (web/engine/src/net.rs). This file only does
// the browser's IO: the WebSocket, WebTransport datagrams (when the relay
// offers them; see crates/gay/src/network/wt.rs) and localStorage. See crates/gay/src/network/net.rs for the
// messages.
//
// Call `await ready()` before anything else here (it loads the module, if
// nothing has yet); values cross into it as JSON.
import { loadEngine } from './wasm.js';

let wasm = null;

export let VERSION, DEFAULT_DELAY, TURN_RATE, HASH_EVERY, HASHES_KEPT, HASH_BATCH, MAX_STATE_BYTES,
  REPEAT, DATAGRAM_BYTES, LOBBY_PATH, ROLLBACK_DELAY, ROLLBACK_WINDOW;

/** Load the protocol: the engine's wasm module, or `module` when given (an
 *  already loaded one, as in web/net.test.mjs under node). */
export async function ready(module = null) {
  if (wasm) return;
  const m = module ?? await loadEngine();
  const c = JSON.parse(m.netConstants());
  VERSION = m.netVersion();
  DEFAULT_DELAY = m.netDefaultDelay();
  TURN_RATE = m.netTurnRate();
  HASH_EVERY = c['hash-every'];
  HASHES_KEPT = c['hashes-kept'];
  HASH_BATCH = c['hash-batch'];
  MAX_STATE_BYTES = c['max-state-bytes'];
  REPEAT = c.repeat;
  DATAGRAM_BYTES = c['datagram-bytes'];
  LOBBY_PATH = c['lobby-path'];
  ROLLBACK_DELAY = c['rollback-delay'];
  ROLLBACK_WINDOW = c['rollback-window'];
  wasm = m;
}

const json = (v) => JSON.stringify(v);
const parse = (text) => (text == null ? null : JSON.parse(text));

/** A message as one KYAML map (wire.rs, kyaml.rs). */
export const encode = (v) => wasm.netEncode(json(v));

/** Parse a message (KYAML, so JSON works too), canonical: keys sorted, as
 *  the desktop engine's maps are. Throws on anything but a map. */
export const decode = (text) => JSON.parse(wasm.netDecode(text));

/** A value with its keys sorted (crates/gay-formats/src/wire.rs canon). */
export const canon = (v) => JSON.parse(wasm.netCanon(json(v)));

/** The room named by a relay URL's path (`lobby` when there is none). */
export const roomOf = (url) => wasm.netRoomOf(url);

/** A relay URL without its query and fragment: the token and login token go
 *  in hello, not in the WebSocket request line where hosts and proxies log it. */
export const withoutQuery = (url) => wasm.netWithoutQuery(url);

/** The login token for a relay with accounts when its URL has no `login`:
 *  the one given here (the play page takes it from its own ?login=). */
let defaultLogin = null;
export function setLogin(token) { defaultLogin = token || null; }

/** What this player tells the others in every hello (env.net.meta, #486):
 *  a flat map such as {name: 'Ann'} (the play page's &name= and &meta=).
 *  The relay checks its shape (meta-problem in examples/server/relay/main.ys). */
let defaultMeta = {};
export function setMeta(meta) { defaultMeta = meta && typeof meta === 'object' && !Array.isArray(meta) ? meta : {}; }
/** A hello with `meta` over the default one; none when both are empty. */
export function withMeta(msg, meta = null) {
  const m = { ...defaultMeta, ...(meta && typeof meta === 'object' && !Array.isArray(meta) ? meta : {}) };
  if (Object.keys(m).length) msg.meta = m;
  return msg;
}

// The YS runtime this page runs games on, for the relay's runtime gate:
// players on different runtimes (ysc versions, or an old libys client) can't
// share a room, since their states would drift apart (runtime-of in
// examples/server/relay/main.ys).
let runtimeOf = () => 'ysc';

/** Say which runtime games here run on: a function returning
 *  "ysc <version>" (web/engine.js sets it from its Ys). */
export function setRuntime(f) { runtimeOf = f; }

// The netcode this page's game asks for: 'rollback', or null for lockstep
// (which sends nothing, so relays and engines from before rollback see the
// hello they always did). The relay keeps the first player's for the room
// and echoes it in `start` (crates/gay-formats/src/netcode.rs with_netcode, plan D7).
let netcodeOf = () => null;
export function setNetcode(f) { netcodeOf = f; }
const rollback = () => netcodeOf() === 'rollback';

// The id of this page's game's package files (crates/gay-formats/src/package.rs Lock::id), or
// null for a game without packages, which sends nothing. The relay keeps
// players with other package files out of the room (other-packs? in examples/server/relay/main.ys).
let packsOf = () => null;
export function setPacks(f) { packsOf = f; }

// The most players of this page's game when it has open seats (`seats:
// open` and `max-players` in its config, #485), or null for fixed seats,
// which sends nothing (crates/gay-formats/src/netcode.rs with_seats).
let seatsOf = () => null;
export function setSeats(f) { seatsOf = f; }

/** The id of a game's package files from its plugins.lock text: the first
 *  8 bytes of SHA-256 over netPacksText, in hex, as the desktop computes it,
 *  over the plugins the game loads (`loaded`, their names; all when not
 *  given). null when it has no packages. */
export async function packsId(lockText, loaded) {
  await ready();   // at load, before the game goes online
  const text = wasm.netPacksText(lockText ?? '', loaded ? JSON.stringify(loaded) : undefined);
  if (!text) return null;
  const d = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text)));
  return [...d.slice(0, 8)].map((b) => b.toString(16).padStart(2, '0')).join('');
}
/** The input delay a room gets when nobody chose one. */
export const defaultDelay = () => (rollback() ? ROLLBACK_DELAY : DEFAULT_DELAY);
/** Whether a room's `start` says it plays by rollback (none from an old relay). */
export const startsRollback = (start) => wasm.netStartsRollback(json(start ?? {}));

/** A hello for `room` at the relay `url`, with our runtime, the relay's
 *  token, our login token and the netcode. */
const hello = (room, game, players, delay, url) =>
  JSON.parse(wasm.netHello(room, game, players, delay, url, runtimeOf(), defaultLogin, rollback(), packsOf() ?? undefined, seatsOf() ?? undefined));

/** What init sees as env.net: me, players, and with accounts, every
 *  player's {id, name} from the start message. */
export const netEnv = (me, players, start) => JSON.parse(wasm.netEnv(me, players, json(start ?? {})));

/** One player's input as it travels: without dt and tick, canonical, so
 *  every machine hands YS exactly the same values. */
export const playerInput = (input) => JSON.parse(wasm.netPlayerInput(json(input)));

/** The input of the first `delay` ticks, for everybody: nothing held or
 *  pressed. Every machine must build exactly this (crates/gay-core/src/input.rs's
 *  Input::default() through player_input on the desktop; it moves to Rust
 *  with the input model, web-unify G2). */
export const NEUTRAL = Object.freeze({
  keys: {}, mouse: { down: false, pressed: false, released: false, wheel: 0, 'wheel-x': 0, x: 0, y: 0 },
  pads: [], pressed: {}, released: {}, repeated: {}, text: '', touches: [],
});

/** What a turn-based game updates on, in one player's input. */
export const hasEdge = (p) => wasm.netHasEdge(json(p ?? {}));

/** A player's last input with every edge cleared: rollback's guess. */
export const withoutEdges = (input) => JSON.parse(wasm.netWithoutEdges(json(input)));

/** What to say about a desync. */
export const desyncText = (d) => d.text;

/** Where two states differ, as `path: a vs b` lines. */
export const stateDiff = (a, b, max = 10) => JSON.parse(wasm.netStateDiff(json(a), json(b), max));

/** The [tick, hash] pairs in a `hash` message, oldest first. */
export const hashesIn = (m) => JSON.parse(wasm.netHashesIn(json(m ?? {})));

/** The desync check (crates/gay-formats/src/netcode.rs DesyncCheck). A desync found is
 *  {tick, player, mine, theirs, text}. */
export class DesyncCheck {
  constructor() { this.w = new wasm.NetDesyncCheck(); }
  static dueEvery(next, every) { return wasm.netHashDue(next, every); }
  static forget(tick) { return wasm.netHashForget(tick) ?? null; }
  mine(tick, hash) { return parse(this.w.mine(tick, hash)); }
  theirs(player, tick, hash) { return parse(this.w.theirs(player, tick, hash)); }
  get matched() { return this.w.matched ?? null; }
  get found() { return parse(this.w.found); }
}

/** Our hashes waiting to go out together (crates/gay-formats/src/netcode.rs HashBatch). */
export class HashBatch {
  constructor() { this.w = new wasm.NetHashBatch(); }
  /** Our hash for `tick`; returns the messages to send now. */
  push(tick, hash, every, batch) { return JSON.parse(this.w.push(tick, hash, every, batch)); }
  flush() { return parse(this.w.flush()); }
}

/** Which inputs are here and which tick may run next (crates/gay-formats/src/netcode.rs Lockstep). */
export class Lockstep {
  constructor(me, players, delay, neutral) { this.w = new wasm.NetLockstep(me, players, delay, json(neutral)); }
  get me() { return this.w.me; }
  get players() { return this.w.players; }
  get delay() { return this.w.delay; }
  get next() { return this.w.next; }
  receive(player, tick, input) { this.w.receive(player, tick, json(input)); }
  ready() { return this.w.ready(); }
  waitingFor() { return Array.from(this.w.waitingFor()); }
  has(player, tick) { return this.w.has(player, tick); }
  /** Our input, sampled now: the tick it is for, or null when ours for it
   *  is already here (replayed from the relay's log after rejoining). */
  local(input) { return this.w.local(json(input)) ?? null; }
  take() { return JSON.parse(this.w.take()); }
  /** The seats from the room's `start` (an open room's, #485); `resume`: the
   *  welcome's, for a player who came in or back while the game played. */
  seat(start, resume = null) { this.w.seat(json(start ?? {}), resume); }
  /** A `joined` or `left` from the relay; throws when its tick already ran. */
  change(msg) { this.w.change(json(msg)); }
  /** {joined, left} for the next tick's input, or null. */
  changes() { return parse(this.w.changes()); }
}

/** Rollback bookkeeping (crates/gay-formats/src/netcode.rs Rollback; see there). */
export class Rollback {
  constructor(me, players, delay, window, neutral) {
    this.w = new wasm.NetRollback(me, players, delay, window, json(neutral));
  }
  get me() { return this.w.me; }
  get players() { return this.w.players; }
  get delay() { return this.w.delay; }
  get window() { return this.w.window; }
  get next() { return this.w.next; }
  receive(player, tick, input) { this.w.receive(player, tick, json(input)); }
  has(player, tick) { return this.w.has(player, tick); }
  local(input) { return this.w.local(json(input)) ?? null; }
  predicted(player, tick) { return JSON.parse(this.w.predicted(player, tick)); }
  /** {tick, inputs, predicted, changes}: changes is {joined, left} or null. */
  run(tick) { return JSON.parse(this.w.run(tick)); }
  rollbackTo() { return this.w.rollbackTo() ?? null; }
  confirmed() { return this.w.confirmed(); }
  settled() { return this.w.settled(); }
  waitingFor() { return Array.from(this.w.waitingFor()); }
  canAdvance() { return this.w.canAdvance(); }
  shouldSkip(rttTicks) { return this.w.shouldSkip(rttTicks); }
  seat(start, resume = null) { this.w.seat(json(start ?? {}), resume); }
  change(msg) { this.w.change(json(msg)); }
}

//-------------------------------------------------------------- WebTransport

// When the relay offers WebTransport in `welcome`, inputs also go out as
// datagrams that repeat the last few inputs (crates/gay/src/network/wt.rs has the details), so
// one lost packet stalls nobody. The WebSocket keeps carrying everything,
// inputs included, so a browser without WebTransport, or a network that
// blocks UDP, plays exactly as before. `?wt=0` in the page URL turns it off.

/** The `inputs` datagram for [tick, input] entries (newest first), with as
 *  many as fit in `max` bytes; null when not even the newest fits. */
export const packInputs = (entries, player, max) => wasm.netPackInputs(json(entries), player, max) ?? null;

/** An `inputs` datagram from the relay as the `input` messages a WebSocket brings. */
export const unpackInputs = (msg) => JSON.parse(wasm.netUnpackInputs(json(msg)));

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
    // A spectator's client says nothing to the players (the relay would
    // drop it anyway).
    if (this.watching && ['input', 'hash', 'state'].includes(msg.type)) return;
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
 *  held in the room: the relay gives one back if its game is still on.
 *  `watch`: watch the room's game without a seat (crates/gay/src/network/net.rs watch_with). */
export async function join(url, game, players, delay, say = () => {}, rejoin = [], { watch = false } = {}) {
  const ws = new WebSocket(withoutQuery(url));
  const client = new NetClient(ws);
  await new Promise((ok, fail) => {
    ws.addEventListener('open', ok, { once: true });
    ws.addEventListener('close', () => fail(new Error(`could not reach the relay at ${withoutQuery(url)}`)), { once: true });
  });
  const room = roomOf(url);
  const msg = watch ? watchHello(url, game, 0) : withMeta(hello(room, game, players, delay, url));
  if (rejoin.length) msg.rejoin = rejoin;
  client.send(msg);
  let welcome = null;
  for (;;) {
    const m = await client.next();
    if (m.type === 'welcome' && watch !== !!m.watching) {
      // A relay from before spectators seats a spectator.
      client.send({ type: 'leave' });
      client.close();
      throw new Error('this relay does not take spectators; it needs a newer gay-engine (or Worker)');
    } else if (m.type === 'welcome' && watch) {
      welcome = m;
      client.watching = true;
      say(`watching room ${room}${m.resume != null ? '; catching up…' : '; waiting for it to start…'}`);
    } else if (m.type === 'welcome') {
      welcome = m;
      const who = m.account ? ` (${m.account.name})` : '';
      say(m.rejoined ? `back in room ${room} as player ${m.player + 1}${who}; catching up…`
        : m.joined ? `joined room ${room}'s game as player ${m.player + 1}${who}; catching up…`
        : `joined room ${room} as player ${m.player + 1} of ${m.players}${who}; waiting for the others…`);
    } else if (m.type === 'start') {
      if (welcome == null) throw new Error('relay: start before welcome');
      // A spectator's place is one past the last seat: no input is theirs.
      return { client, start: m, me: watch ? m.players : welcome.player, welcome };
    } else if (m.type === 'error') {
      client.close();
      throw new Error(`relay: ${m.message}`);
    }
  }
}

/** A spectator's hello for the room at `url` (crates/gay/src/network/net.rs watch_hello);
 *  `from`: the first tick whose inputs we still need, past 0 after a drop. */
export function watchHello(url, game, from = 0) {
  const msg = withMeta(hello(roomOf(url), game, 0, 0, url));
  msg.watch = true;
  if (from > 0) msg.from = from;
  return msg;
}

/** The hello that takes our seat back over a new connection after the old
 *  one dropped (crates/gay/src/network/net.rs rejoin_hello). `from`: the first tick we still
 *  need inputs for. */
export function rejoinHello(url, game, secret, from) {
  return JSON.parse(wasm.netRejoinHello(url, game, secret, from, runtimeOf(), defaultLogin, rollback(), packsOf() ?? undefined, seatsOf() ?? undefined));
}

/** The rejoin secrets this browser holds for a room (crates/gay/src/network/net.rs Secrets),
 *  in localStorage, so reloading the page takes the seat back. What is kept
 *  and how is crates/gay-formats/src/netcode.rs's (Seats); this only reads and writes it. */
export class Secrets {
  constructor(url, game) { this.key = wasm.netSecretsKey(url, game); }
  read() {
    try { return localStorage.getItem(this.key) ?? ''; } catch { return ''; }
  }
  write(text) {
    try {
      if (text != null) localStorage.setItem(this.key, text);
      else localStorage.removeItem(this.key);
    } catch { /* storage off: no rejoining after a reload */ }
  }
  all() { return JSON.parse(wasm.netSecretsAll(this.read())); }
  keep(me, secret) { this.write(wasm.netSecretsKeep(this.read(), me, secret)); }
  forget(me) { this.write(wasm.netSecretsForget(this.read(), me)); }
}

//--------------------------------------------------------------------- lobby

/** A relay URL with a room as its path, keeping the relay's ?token=. */
export const roomUrl = (relay, room) => wasm.netRoomUrl(relay, room);

/** A room name as it can go in a URL path (crates/gay-formats/src/netcode.rs clean_room). */
export const cleanRoom = (name) => wasm.netCleanRoom(String(name ?? ''));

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

/** The relay's lobby, as crates/gay/src/network/net.rs Lobby: the game drives it with `lobby`
 *  effects (list, join, leave) and sees it as input.lobby. */
export class Lobby {
  constructor(relay, game) {
    this.relay = relay;
    this.game = game;
    this.lister = null;
    this.rooms = null;
    this.account = null;
    this.joining = null;
    this.error = null;
    this.notice = null;
    this.made = 0;
  }
  shownRelay() { return this.relay.split(/[?#]/)[0].replace(/\/+$/, ''); }
  effect(fx) {
    const what = fx.lobby;
    if (what === 'list') this.list(!!fx.watch);
    else if (what === 'watch') {
      const room = cleanRoom(fx.room);
      if (!room) { this.error = 'lobby watch: which room?'; return; }
      if (fx.meta != null && (typeof fx.meta !== 'object' || Array.isArray(fx.meta))) {
        this.error = `meta must be a map, not ${JSON.stringify(fx.meta)}`;
        return;
      }
      this.watch(room, String(fx.password ?? ''), fx.meta);
    }
    else if (what === 'join') {
      const room = cleanRoom(fx.room) || this.madeUpName();
      if (fx.meta != null && (typeof fx.meta !== 'object' || Array.isArray(fx.meta))) {
        this.error = `meta must be a map, not ${JSON.stringify(fx.meta)}`;
        return;
      }
      // A game with open seats starts its rooms with one player.
      this.join(room, fx.players ?? (seatsOf() ? 1 : 2), fx.delay ?? defaultDelay(), !!fx.private, String(fx.password ?? ''), fx.meta);
    } else if (what === 'leave') this.leave();
    else console.warn(`[lobby] unknown lobby effect ${JSON.stringify(what)} (use list, join, watch or leave)`);
  }
  madeUpName() {
    this.made++;
    const slug = cleanRoom(this.game.toLowerCase()) || 'room';
    return `${slug}-${String(crypto.getRandomValues(new Uint32Array(1))[0] % 10000).padStart(4, '0')}`;
  }
  /** Ask for the open rooms; `watch`: the rooms to watch too (`full`). */
  list(watch = false) {
    if (!this.lister || this.lister.closed) this.lister = openClient(roomUrl(this.relay, LOBBY_PATH));
    const msg = JSON.parse(wasm.netList(this.game, this.relay, runtimeOf(), defaultLogin, packsOf() ?? undefined));
    if (watch) msg.watch = true;
    this.lister.send(msg);
  }
  /** Watch a room's game without a seat (crates/gay/src/network/net.rs Lobby::watch). */
  watch(room, password, meta = null) {
    this.leave();
    const url = roomUrl(this.relay, room);
    const client = openClient(url);
    client.watching = true;
    const msg = withMeta(watchHello(url, this.game, 0), meta);
    if (password) msg.password = password;
    client.send(msg);
    this.error = null;
    this.notice = null;
    this.joining = { client, room, players: null, delay: null, me: null, watching: true };
  }
  join(room, players, delay, priv, password, meta = null) {
    this.leave();
    const client = openClient(roomUrl(this.relay, room));
    const msg = withMeta(hello(room, this.game, players, delay, this.relay), meta);
    if (priv) msg.private = true;
    if (password) msg.password = password;
    client.send(msg);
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
    // One message at a time, as crates/gay/src/network/net.rs Lobby::poll: what comes after
    // `start` (the others' first inputs, when this page polled late, say in
    // a background tab) stays in the inbox for the online game. Draining it
    // all here lost those inputs, and the game stalled at tick `delay`.
    while (j.client.inbox.length) {
      const m = j.client.inbox.shift();
      if (m.type === 'welcome' && j.watching && !m.watching) {
        // A relay from before spectators seats a spectator.
        j.client.send({ type: 'leave' });
        this.error = 'this relay does not take spectators; it needs a newer gay-engine (or Worker)';
        this.leave();
        return null;
      }
      if (m.type === 'welcome') { j.me = j.watching ? null : m.player; j.players = m.players ?? j.players; j.welcome = m; }
      else if (m.type === 'start') {
        this.joining = null;
        // A spectator's place is one past the last seat.
        const me = j.watching ? m.players : j.me;
        if (me == null || !j.welcome) { this.error = 'relay: start before welcome'; return null; }
        return { client: j.client, start: m, me, room: j.room, welcome: j.welcome };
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
    if (j?.watching) {
      // A spectator waiting for the room to start: `watching`, no seat.
      Object.assign(v, { status: j.welcome ? 'waiting' : 'joining', room: j.room, watching: true });
      if (j.players != null) v.players = j.players;
    } else if (j) {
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
