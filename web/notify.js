// The `notify` effect in the browser (src/notify/ on the desktop): the
// Notification API. The page asks the player once, on the first `ask` (a
// browser lets a page ask only soon after a click or key press), and `in`
// waits while the page is open (`schedule: running`): a closed tab shows
// nothing, since a page's timers stop with it.

/** The longest `in`, title and body, and how many may wait (src/notify/mod.rs). */
export const MAX_IN = 366 * 24 * 3600;
export const MAX_TITLE = 200;
export const MAX_BODY = 2000;
export const MAX_WAITING = 64;
/** setTimeout's longest delay; a longer wait is re-armed. */
const MAX_TIMEOUT_MS = 2 ** 31 - 1;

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
  if (typeof v === 'string' && v !== '') return v;
  throw new Error(`notify: id wants text, not ${JSON.stringify(v)}`);
};

/** Check a `notify` effect as src/notify/mod.rs check does: `{op: 'show', id,
 *  title, body, inSecs}`, `{op: 'cancel', id}` or `{op: 'ask'}`; throws an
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
    default: throw new Error(`notify: ${JSON.stringify(fx.notify)} is not show, cancel or ask`);
  }
}

const NONE = { allowed: false, schedule: 'none' };

/** A page's notifications. `api` is the Notification constructor (absent in
 *  browsers without it), `timers` setTimeout and clearTimeout, `now` a clock
 *  in ms: the tests pass their own. */
export class Notifier {
  constructor({ api = globalThis.Notification, timers = globalThis, now = () => Date.now(), log = () => {} } = {}) {
    this.api = api;
    this.timers = timers;
    this.now = now;
    this.log = log;
    this.waiting = new Map(); // id -> {note, at, timer}
    this.shown = new Map();   // id -> Notification
    this.answer = undefined;  // ask's answer for the next input
    this.asking = false;
  }

  status() {
    if (typeof this.api !== 'function') return NONE;
    return this.api.permission === 'granted' ? { allowed: true, schedule: 'running' } : NONE;
  }

  /** Carry out a checked effect from the game titled `app`. */
  take(op, app) {
    if (op.op === 'ask') return this.ask();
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
    }, Math.max(0, Math.min(left, MAX_TIMEOUT_MS)));
  }

  unwait(id) {
    const w = this.waiting.get(id);
    if (w) { this.timers.clearTimeout(w.timer); this.waiting.delete(id); }
  }

  show(note) {
    if (this.status().allowed !== true) { this.log(`[notify] ${note.id}: notifications are off here`); return; }
    try {
      // The title is the game's when the note has none; tag replaces one
      // with the same id, as the desktop does.
      const n = new this.api(note.title || note.app, { body: note.body, tag: note.id });
      this.shown.set(note.id, n);
    } catch (e) {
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
   *  prompt (asked only while the permission is undecided). */
  ask() {
    if (this.asking) return;
    const api = this.api;
    if (typeof api !== 'function' || api.permission !== 'default' || typeof api.requestPermission !== 'function') {
      this.answer = this.status();
      return;
    }
    this.asking = true;
    const done = () => { this.asking = false; this.answer = this.status(); };
    // Called straight away, not in a later task, so the browser still counts
    // the click or key press that led to this update.
    let asked;
    try { asked = api.requestPermission(); } catch (e) { asked = Promise.reject(e); }
    Promise.resolve(asked).then(done, (e) => { this.log(`[notify] ask: ${e.message}`); done(); });
  }

  /** Is an answer ready, or coming? */
  pending() { return this.answer !== undefined; }

  /** Put ask's answer into input.notify (an input that has one keeps it). */
  answerInto(input) {
    if (this.answer === undefined) return;
    if (input.notify === undefined) input.notify = this.answer;
    this.answer = undefined;
  }
}
