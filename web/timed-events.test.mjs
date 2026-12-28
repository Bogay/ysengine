// node web/timed-events.test.mjs: the cases of tests/input/events.json in the
// browser. Each is a list of events with their times, sent to a canvas as a
// browser sends them, and what each update of the game then gets as its input.
// The desktop runs the same cases (crates/gay-core/tests/timed_events.rs), so a rule
// that changes on one side only fails here. Recorded games can't show that:
// a recording keeps the input these rules made.
import { readFileSync } from 'node:fs';
import { attachInput, Game } from './engine.js';
import { nodeEngine } from './node-engine.mjs';

await nodeEngine();

const CASES = JSON.parse(readFileSync(new URL('../tests/input/events.json', import.meta.url), 'utf8'));
const KEYS = { backspace: 'Backspace', right: 'ArrowRight' };
const BUTTONS = ['left', 'middle', 'right'];
/** A finger that moves less than this and lifts within TAP_MS is a tap, for which browsers send mouse events too. */
const TAP_SLOP = 10, TAP_MS = 500;

/** Something with event listeners; `send` answers whether one of them prevented the event's default. */
const target = (more) => {
  const listeners = {};
  return {
    ...more,
    addEventListener: (type, f) => (listeners[type] ??= []).push(f),
    removeEventListener: () => {},
    send(type, e = {}) {
      let prevented = false;
      const event = { type, target: this, preventDefault: () => { prevented = true; }, ...e };
      for (const f of listeners[type] ?? []) f(event);
      return prevented;
    },
  };
};

let now = 0;
Object.defineProperty(globalThis, 'performance', { value: { now: () => now } });

/** The parts of an update's input the cases compare, without what is empty. */
function row(i) {
  const names = (m) => Object.keys(m).sort().join(' ');
  const m = i.mouse;
  const all = {
    keys: names(i.keys), pressed: names(i.pressed), released: names(i.released), repeated: names(i.repeated),
    'press-times': i['press-times'] ?? '', text: i.text, mouse: [m.x, m.y], motion: [m.dx, m.dy], clicks: m.clicks, wheel: m.wheel,
    touches: i.touches.map((t) => [t.id, t.x, t.y, ...(t.pressed ? ['pressed'] : []), ...(t.released ? ['released'] : [])]),
  };
  const empty = (v) => v === '' || v === 0 || (Array.isArray(v) && v.every((x) => x === 0));
  return Object.fromEntries(Object.entries(all).filter(([, v]) => !empty(v)));
}

function run({ events, 'tick-rate': rate }) {
  globalThis.window = target({});
  globalThis.document = target({ hidden: false });
  const canvas = target({
    style: {}, focus: () => {}, setPointerCapture: () => {},
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 800, height: 600 }),
  });
  const game = new Game({ canvas, gameUrl: new URL('http://localhost/games/t/'), srcUrl: new URL('http://localhost/src/'), headless: true, log: () => {} });
  Object.assign(game.config, { width: 800, height: 600, 'tick-rate': rate });
  attachInput(canvas, () => game);
  const updates = [];
  const fingers = new Map();
  let at = [0, 0];
  const mouse = (type, x, y, button = 0) => {
    const e = { clientX: x, clientY: y, movementX: x - at[0], movementY: y - at[1], button };
    // The first position is where the pointer was all along.
    if (!at.known) e.movementX = e.movementY = 0;
    at = Object.assign([x, y], { known: true });
    canvas.send(type, e);
  };
  const key = (type, name, repeat = false) => canvas.send(type, { key: KEYS[name] ?? name, repeat, ctrlKey: false, altKey: false, metaKey: false });
  const pointer = (type, id, x, y) => canvas.send(type, { pointerType: 'touch', pointerId: id, clientX: x, clientY: y });
  const DO = {
    down: (k) => key('keydown', k),
    repeat: (k) => key('keydown', k, true),
    up: (k) => key('keyup', k),
    mouse: (x, y) => mouse('mousemove', x, y),
    press: (b) => mouse('mousedown', at[0], at[1], BUTTONS.indexOf(b)),
    release: (b) => mouse('mouseup', at[0], at[1], BUTTONS.indexOf(b)),
    wheel: (x, y) => canvas.send('wheel', { deltaMode: 1, deltaX: x, deltaY: y }),
    touch: (id, x, y) => {
      pointer('pointerdown', id, x, y);
      for (const f of fingers.values()) f.tap = false;
      fingers.set(id, { x, y, at: now, tap: fingers.size === 0 && !canvas.send('touchstart') });
    },
    drag: (id, x, y) => {
      pointer('pointermove', id, x, y);
      const f = fingers.get(id);
      if (Math.hypot(x - f.x, y - f.y) > TAP_SLOP) f.tap = false;
    },
    lift: (id, x, y) => {
      pointer('pointerup', id, x, y);
      const f = fingers.get(id);
      fingers.delete(id);
      if (f.tap && now - f.at < TAP_MS) for (const type of ['mousemove', 'mousedown', 'mouseup']) mouse(type, x, y);
    },
    blur: () => canvas.send('blur'),
    update: (start) => { game.tickStart = start; updates.push(row(JSON.parse(JSON.stringify(game.takeInput(0))))); },
  };
  for (const [t, what, ...args] of events) {
    now = t;
    DO[what](...args);
  }
  return updates;
}

let failed = 0;
for (const c of CASES) {
  const got = JSON.stringify(run(c)), want = JSON.stringify(c.updates);
  if (got === want) continue;
  failed++;
  console.log(`FAIL ${c.name}\n  got  ${got}\n  want ${want}`);
}
console.log(`timed-events: ${CASES.length - failed} of ${CASES.length} pass`);
process.exit(failed ? 1 : 0);
