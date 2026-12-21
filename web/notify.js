// The `notify` effect in the browser (crates/gay-core/src/notify.rs on the desktop): the
// Notification API. The page asks the player once, on the first `ask` (a
// browser lets a page ask only soon after a click or key press), and `in`
// waits while the page is open (`schedule: running`): a closed tab shows
// nothing, since a page's timers stop with it. The sender the browser shows
// is the site, not the game.

/** The longest `in`, title and body, and how many may wait (crates/gay-core/src/notify.rs). */
export const MAX_IN = 366 * 24 * 3600;
export const MAX_TITLE = 200;
export const MAX_BODY = 2000;
export const MAX_WAITING = 64;
export const MAX_ID = 200;
/** A waiting note looks at the clock at least this often, so one that came
 *  due while the computer slept shows when it wakes (timers may not count
 *  sleep), as the desktop's thread does. */
const WAKE_EVERY_MS = 30_000;
/** A prompt the player never answers counts as a no after this long, as the
 *  desktop gives up on a system that doesn't answer. */
const ASK_TIMEOUT_MS = 30_000;

const text = (fx, key, max) => {
  const v = fx[key];
  if (v == null) return '';
  if (typeof v !== 'string') throw new Error(`notify: ${key} wants text, not ${JSON.stringify(v)}`);
  if ([...v].length > max) throw new Error(`notify: ${key} is longer than ${max} characters`);
  return v;
};

const idOf = (fx) => {
  const v = fx.id;
  if (v == null) return null;
  if (typeof v === 'string' && v !== '' && [...v].length <= MAX_ID) return v;
  throw new Error(`notify: id wants text of 1 to ${MAX_ID} characters, not ${JSON.stringify(v)}`);
};

/** Check a `notify` effect as crates/gay-core/src/notify.rs check does: `{op: 'show', id,
 *  title, body, inSecs}`, `{op: 'cancel', id}`, `{op: 'ask'}` or `{op: 'login',
 *  on}`; throws an
 *  Error with the log line for a bad one. */
export function checkNotify(fx) {
  switch (fx.notify) {
    case 'show': {
      const title = text(fx, 'title', MAX_TITLE);
      const body = text(fx, 'body', MAX_BODY);
      if (!title && !body) throw new Error('notify: show wants a title or a body');
      let inSecs = 0;
      if (fx.in != null) {
        if (typeof fx.in !== 'number' || !Number.isFinite(fx.in) || fx.in < 0 || fx.in > MAX_IN) {
          throw new Error(`notify: in wants seconds from 0 to ${MAX_IN} (a year and a day), not ${JSON.stringify(fx.in)}`);
        }
        inSecs = fx.in;
      }
      return { op: 'show', id: idOf(fx) ?? 'notify', title, body, inSecs };
    }
    case 'cancel': return { op: 'cancel', id: idOf(fx) };
    case 'ask': return { op: 'ask' };
    case 'login':
      if (typeof fx.on !== 'boolean') throw new Error(`notify: login wants on: true or false, not ${JSON.stringify(fx.on ?? null)}`);
      return { op: 'login', on: fx.on };
    default: throw new Error(`notify: ${JSON.stringify(fx.notify)} is not show, cancel, ask or login`);
  }
}

const NONE = { allowed: false, schedule: 'none' };

/** A page's notifications. `api` is the Notification constructor (absent in
 *  browsers without it), `timers` setTimeout and clearTimeout, `now` a clock
 *  in ms: the tests pass their own. */
export class Notifier {
  /** @param {{api?: any, timers?: any, now?: () => number, log?: (msg: string) => void}} [opts] */
  constructor({ api = globalThis.Notification, timers = globalThis, now = () => Date.now(), log = () => {} } = {}) {
    this.api = api;
    this.timers = timers;
    this.now = now;
    this.log = log;
    this.waiting = new Map(); // id -> {note, at, timer}
    this.shown = new Map();   // id -> Notification
    this.answer = undefined;  // ask's answer for the next input
    this.asking = null;       // the open prompt's give-up timer
    this.prompt = null;       // the browser's prompt while it is open, given up on or not
    this.round = 0;           // moves on at a restart: a prompt's answer from before it is dropped
    this.broken = false;      // the constructor throws (Android: only a service worker may show them)
  }

  status() {
    if (typeof this.api !== 'function' || this.broken) return NONE;
    return this.api.permission === 'granted' ? { allowed: true, schedule: 'running' } : NONE;
  }

  /** Carry out a checked effect from the game titled `app`. */
  take(op, app) {
    if (op.op === 'ask') return this.ask();
    // A browser never shows a page's notifications after a restart.
    if (op.op === 'login') return;
    if (op.op === 'cancel') return this.cancel(op.id);
    const note = { id: op.id, title: op.title, body: op.body, app };
    this.unwait(note.id);
    if (op.inSecs <= 0) return this.show(note);
    if (this.waiting.size >= MAX_WAITING) { this.log(`[notify] ${MAX_WAITING} already wait: ${note.id} refused`); return; }
    const w = { note, at: this.now() + op.inSecs * 1000, timer: null };
    this.waiting.set(note.id, w);
    this.arm(w);
  }

  arm(w) {
    const left = w.at - this.now();
    w.timer = this.timers.setTimeout(() => {
      if (this.waiting.get(w.note.id) !== w) return;
      if (w.at > this.now()) { this.arm(w); return; }
      this.waiting.delete(w.note.id);
      this.show(w.note);
    }, Math.max(0, Math.min(left, WAKE_EVERY_MS)));
  }

  unwait(id) {
    const w = this.waiting.get(id);
    if (w) { this.timers.clearTimeout(w.timer); this.waiting.delete(id); }
  }

  show(note) {
    if (this.status().allowed !== true) { this.log(`[notify] ${note.id}: notifications are off here`); return; }
    try {
      // The title is the game's when the note has none; tag replaces one
      // with the same id, as the desktop does (the game's title goes in it,
      // since tags are shared by every game on the site).
      const n = new this.api(note.title || note.app, { body: note.body, tag: `${note.app}\n${note.id}` });
      this.shown.set(note.id, n);
      n.addEventListener?.('close', () => { if (this.shown.get(note.id) === n) this.shown.delete(note.id); });
    } catch (e) {
      // Android's Chrome allows notifications yet throws here: say they're
      // off from now on, so `ask` doesn't promise what never shows.
      if (e instanceof TypeError) this.broken = true;
      this.log(`[notify] ${note.id} not shown: ${e.message}`);
    }
  }

  cancel(id) {
    const ids = id == null ? [...new Set([...this.waiting.keys(), ...this.shown.keys()])] : [id];
    for (const i of ids) {
      this.unwait(i);
      this.shown.get(i)?.close?.();
      this.shown.delete(i);
    }
  }

  /** `ask`: the answer now, or once the player answered the browser's
   *  prompt (asked only while the permission is undecided), or a no after
   *  [`ASK_TIMEOUT_MS`] if they never do (a late answer comes after it). */
  ask() {
    if (this.asking != null) return;
    const api = this.api;
    // A prompt given up on and still open is not shown twice: answer as now.
    if (typeof api !== 'function' || this.broken || this.prompt || api.permission !== 'default' || typeof api.requestPermission !== 'function') {
      this.answer = this.status();
      return;
    }
    let timedOut = false;
    const round = this.round;
    const timer = this.timers.setTimeout(() => {
      timedOut = true;
      this.asking = null;
      this.log("[notify] ask: no answer to the browser's prompt");
      this.answer = NONE;
    }, ASK_TIMEOUT_MS);
    this.asking = timer;
    const settled = () => {
      this.prompt = null;
      if (round !== this.round) return; // the game restarted meanwhile
      if (!timedOut) {
        this.timers.clearTimeout(timer);
        this.asking = null;
        this.answer = this.status();
      } else if (this.status().allowed) {
        this.answer = this.status(); // a late yes still reaches the game
      }
    };
    // Called while the update runs, soon after the click or key press that
    // led to it: a browser lets a page prompt only within a few seconds of one.
    // Old Safari takes a callback and returns nothing; newer browsers return
    // a promise.
    this.prompt = new Promise((resolve, reject) => {
      const r = api.requestPermission(resolve);
      if (r && typeof r.then === 'function') r.then(resolve, reject);
    }).then(settled, (e) => { this.log(`[notify] ask: ${e.message}`); settled(); });
  }

  /** Is an answer ready for the next input? */
  pending() { return this.answer !== undefined; }

  /** A restart: forget an answer not delivered yet (waiting notes stay, as
   *  on the desktop). */
  reset() {
    this.answer = undefined;
    this.round++;
    this.timers.clearTimeout(this.asking);
    this.asking = null;
  }

  /** Another game opens: stop the waiting notes. */
  dispose() {
    for (const w of this.waiting.values()) this.timers.clearTimeout(w.timer);
    this.waiting.clear();
    this.timers.clearTimeout(this.asking);
    this.asking = null;
  }

  /** Put ask's answer into input.notify (an input that has one keeps it). */
  answerInto(input) {
    if (this.answer === undefined) return;
    if (input.notify === undefined) input.notify = this.answer;
    this.answer = undefined;
  }
}
