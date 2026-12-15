// node web/notify.test.mjs: the `notify` effect in the browser (web/notify.js),
// with a fake Notification API and fake timers.
import { Notifier, checkNotify, MAX_IN, MAX_TITLE, MAX_ID } from './notify.js';

let failed = 0;
const check = (what, got, want) => {
  if (JSON.stringify(got) === JSON.stringify(want)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want ${JSON.stringify(want)}`);
};
const throws = (what, f) => {
  try { f(); } catch { return; }
  failed++;
  console.log(`FAIL ${what}: no error`);
};

// --- checks, as crates/gay/src/desktop/notify/mod.rs's -------------------------------------
check('show', checkNotify({ notify: 'show', id: 'crops', title: 'Farm', body: 'Ready', in: 60 }),
  { op: 'show', id: 'crops', title: 'Farm', body: 'Ready', inSecs: 60 });
check('show default id', checkNotify({ notify: 'show', body: 'x' }).id, 'notify');
check('cancel all', checkNotify({ notify: 'cancel' }), { op: 'cancel', id: null });
check('ask', checkNotify({ notify: 'ask' }), { op: 'ask' });
check('login', checkNotify({ notify: 'login', on: true }), { op: 'login', on: true });
for (const bad of [
  { notify: 'show' },
  { notify: 'show', title: 'x', in: -1 },
  { notify: 'show', title: 'x', in: 'soon' },
  { notify: 'show', title: 'x', in: MAX_IN + 1 },
  { notify: 'show', title: 3 },
  { notify: 'show', title: 'x'.repeat(MAX_TITLE + 1) },
  { notify: 'show', title: 'x', id: 4 },
  { notify: 'show', title: 'x', id: 'i'.repeat(MAX_ID + 1) },
  { notify: 'toast' },
  { notify: 'login' },
  { notify: 'login', on: 'yes' },
]) throws(JSON.stringify(bad), () => checkNotify(bad));

// --- a fake browser -------------------------------------------------------
function fakeApi(permission, answer = permission) {
  const shown = [];
  class N {
    constructor(title, opts) { this.title = title; this.opts = opts; this.closed = false; shown.push(this); }
    close() { this.closed = true; }
    static permission = permission;
    static requestPermission() { N.asked = (N.asked ?? 0) + 1; N.permission = answer; return Promise.resolve(answer); }
  }
  return { N, shown };
}
function fakeTimers() {
  let t = 0, next = 1;
  const due = new Map();
  return {
    now: () => t,
    setTimeout(f, ms) { const id = next++; due.set(id, { f, at: t + ms }); return id; },
    clearTimeout(id) { due.delete(id); },
    advance(ms) {
      t += ms;
      for (;;) {
        const ready = [...due].filter(([, d]) => d.at <= t).sort((a, b) => a[1].at - b[1].at);
        if (!ready.length) return;
        const [id, d] = ready[0];
        due.delete(id);
        d.f();
      }
    },
  };
}
const op = (fx) => checkNotify(fx);

{
  const { N, shown } = fakeApi('granted');
  const clock = fakeTimers();
  const n = new Notifier({ api: N, timers: clock, now: clock.now });
  n.take(op({ notify: 'show', id: 'a', title: 'Farm', body: 'now' }), 'Farm');
  check('shown now', shown.map((s) => [s.title, s.opts.body, s.opts.tag]), [['Farm', 'now', 'Farm\na']]);
  n.take(op({ notify: 'show', id: 'b', body: 'later', in: 5 }), 'Farm');
  n.take(op({ notify: 'show', id: 'c', body: 'never', in: 5 }), 'Farm');
  n.take(op({ notify: 'cancel', id: 'c' }), 'Farm');
  clock.advance(4000);
  check('not yet', shown.length, 1);
  clock.advance(1000);
  check('after 5 s, with the game title', shown.map((s) => [s.title, s.opts.body]), [['Farm', 'now'], ['Farm', 'later']]);
  n.take(op({ notify: 'cancel' }), 'Farm');
  check('cancel all closes the shown', shown.map((s) => s.closed), [true, true]);
  // A wait longer than setTimeout's limit is re-armed.
  n.take(op({ notify: 'show', id: 'd', body: 'month', in: 40 * 24 * 3600 }), 'Farm');
  clock.advance(30 * 24 * 3600 * 1000);
  check('not after 30 days', shown.length, 2);
  clock.advance(10 * 24 * 3600 * 1000);
  check('after 40 days', shown.length, 3);
  n.ask();
  const input = {};
  n.answerInto(input);
  check('granted', input.notify, { allowed: true, schedule: 'running' });
  const kept = { notify: { allowed: false, schedule: 'none' } };
  n.ask();
  n.answerInto(kept);
  check('a recorded answer wins', kept.notify, { allowed: false, schedule: 'none' });
  check('answered once', n.pending(), false);
}

{
  const { N, shown } = fakeApi('default', 'granted');
  const n = new Notifier({ api: N });
  n.ask();
  n.ask();
  check('no answer before the player', n.pending(), false);
  await Promise.resolve();
  await Promise.resolve();
  check('asked once', N.asked, 1);
  const input = {};
  n.answerInto(input);
  check('the player allowed', input.notify, { allowed: true, schedule: 'running' });
  n.take(op({ notify: 'show', body: 'hi' }), 'G');
  check('shown after allowing', shown.length, 1);
}

{
  const { N, shown } = fakeApi('denied');
  const logs = [];
  const n = new Notifier({ api: N, log: (m) => logs.push(m) });
  n.ask();
  const input = {};
  n.answerInto(input);
  check('denied', input.notify, { allowed: false, schedule: 'none' });
  check('never asks again', N.asked, undefined);
  n.take(op({ notify: 'show', body: 'hi' }), 'G');
  check('not shown when denied', [shown.length, logs.length], [0, 1]);
}

{
  const n = new Notifier({ api: undefined });
  n.ask();
  const input = {};
  n.answerInto(input);
  check('no Notification API', input.notify, { allowed: false, schedule: 'none' });
}

{
  // A prompt nobody answers counts as a no after 30 s; a late yes still comes.
  let answer;
  class N {
    static permission = 'default';
    static requestPermission() { return new Promise((r) => { answer = r; }); }
  }
  const clock = fakeTimers();
  const n = new Notifier({ api: N, timers: clock, now: clock.now });
  n.ask();
  clock.advance(29_000);
  check('still asking', n.pending(), false);
  clock.advance(1_000);
  const input = {};
  n.answerInto(input);
  check('no answer is a no', input.notify, { allowed: false, schedule: 'none' });
  N.permission = 'granted';
  answer('granted');
  await Promise.resolve();
  await Promise.resolve();
  const later = {};
  n.answerInto(later);
  check('a late yes', later.notify, { allowed: true, schedule: 'running' });
}

{
  // Old Safari: requestPermission takes a callback and returns nothing.
  let call;
  class N {
    static permission = 'default';
    static requestPermission(cb) { call = cb; }
  }
  const clock = fakeTimers();
  const n = new Notifier({ api: N, timers: clock, now: clock.now });
  n.ask();
  await Promise.resolve();
  await Promise.resolve();
  check('waits for the callback', n.pending(), false);
  N.permission = 'granted';
  call('granted');
  await Promise.resolve();
  await Promise.resolve();
  check('the callback answers', n.pending(), true);
}

{
  // Android's Chrome: permission granted, but the constructor throws.
  class N {
    static permission = 'granted';
    constructor() { throw new TypeError('Illegal constructor'); }
  }
  const n = new Notifier({ api: N });
  n.take(op({ notify: 'show', body: 'hi' }), 'G');
  n.ask();
  const input = {};
  n.answerInto(input);
  check('a throwing constructor means off', input.notify, { allowed: false, schedule: 'none' });
}

{
  // A restart forgets the answer; another game stops the waiting notes.
  const { N, shown } = fakeApi('granted');
  const clock = fakeTimers();
  const n = new Notifier({ api: N, timers: clock, now: clock.now });
  n.ask();
  n.reset();
  check('reset forgets the answer', n.pending(), false);
  n.take(op({ notify: 'show', body: 'later', in: 5 }), 'G');
  n.dispose();
  clock.advance(10_000);
  check('dispose stops the waiting', shown.length, 0);
}

{
  // A restart while the prompt is open: its answer doesn't reach the
  // restarted game, and the prompt isn't shown twice.
  let answer;
  class N {
    static permission = 'default';
    static requestPermission() { N.asked = (N.asked ?? 0) + 1; return new Promise((r) => { answer = r; }); }
  }
  const clock = fakeTimers();
  const n = new Notifier({ api: N, timers: clock, now: clock.now });
  n.ask();
  n.reset();
  N.permission = 'granted';
  answer('granted');
  await Promise.resolve();
  await Promise.resolve();
  check('no answer for the restarted game', n.pending(), false);
  const c = fakeTimers();
  const m = new Notifier({ api: class { static permission = 'default'; static requestPermission() { m.calls = (m.calls ?? 0) + 1; return new Promise(() => {}); } }, timers: c, now: c.now });
  m.ask();
  c.advance(30_000);
  m.answerInto({});
  m.ask();
  check('the open prompt is not shown again', m.calls, 1);
  check('answered at once', m.pending(), true);
}

if (failed) { console.log(`${failed} failed`); process.exit(1); }
console.log('ok notify');
