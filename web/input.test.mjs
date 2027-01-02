// node web/input.test.mjs: the browser's input gathering (Game in
// web/engine.js) gives a press quicker than an update its own update with
// the button down, and quick repeated presses one update each.
import { isDeepStrictEqual } from 'node:util';
import { Game, typesWith } from './engine.js';
import { nodeEngine } from './node-engine.mjs';

await nodeEngine();

let failed = 0, cases = 0;
const check = (what, got, want) => {
  cases++;
  const g = JSON.stringify(got), w = JSON.stringify(want);
  if (isDeepStrictEqual(JSON.parse(g ?? 'null'), JSON.parse(w ?? 'null'))) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${g}\n  want ${w}`);
};

const newGame = (config = {}) => {
  const canvas = { getBoundingClientRect: () => ({ left: 0, top: 0, width: 800, height: 600 }) };
  const g = new Game({ canvas, gameUrl: new URL('http://localhost/games/t/'), srcUrl: new URL('http://localhost/src/'), headless: true, log: () => {} });
  Object.assign(g.config, config);
  return g;
};
const down = (g, x = 10, y = 20, button = 0) => g.mouseMove({ clientX: x, clientY: y, button }, true);
const up = (g, x = 10, y = 20, button = 0) => g.mouseMove({ clientX: x, clientY: y, button }, false);
const key = (k) => ({ key: k, repeat: false, ctrlKey: false, metaKey: false, altKey: false });
const tap = (g, k) => { g.keyDown(key(k)); g.keyUp(key(k)); };
const mouse = (i) => [i.mouse.down, i.mouse.pressed, i.mouse.released, i.mouse.clicks];
const names = (m) => Object.keys(m).sort().join(' ');

{
  // A click inside one update: down and pressed now, released next.
  const g = newGame();
  down(g); up(g);
  check('quick click, first update', mouse(g.takeInput(0)), [true, true, false, 1]);
  check('quick click wakes a turn-based game', g.hasEdge(), true);
  check('quick click, second update', mouse(g.takeInput(0)), [false, false, true, 0]);
  check('then nothing', g.hasEdge(), false);
  check('third update', mouse(g.takeInput(0)), [false, false, false, 0]);
}
{
  // A slow click (an update in between) is as before.
  const g = newGame();
  down(g);
  check('slow click, press', mouse(g.takeInput(0)), [true, true, false, 1]);
  up(g);
  check('slow click, release', mouse(g.takeInput(0)), [false, false, true, 0]);
  check('slow click, nothing held back', g.hasEdge(), false);
}
{
  // A double click inside one update: two presses, counted 1 then 2.
  const g = newGame();
  down(g); up(g); down(g); up(g);
  const ins = [0, 1, 2, 3].map(() => mouse(g.takeInput(0)));
  check('double click', ins, [[true, true, false, 1], [true, true, true, 2], [false, false, true, 0], [false, false, false, 0]]);
}
{
  // Four quick Backspaces are four presses, not one.
  const g = newGame({ 'tick-rate': 0 });
  for (let i = 0; i < 4; i++) tap(g, 'Backspace');
  let presses = 0, updates = 0;
  while (g.hasEdge() && updates < 10) {
    const i = g.takeInput(0);
    updates++;
    if (i.pressed.backspace) presses++;
  }
  check('four quick backspaces', [presses, updates], [4, 5]);
  check('no key left held', names(g.takeInput(0).keys), '');
}
{
  // Text stays in order with the keys: a, Backspace, b typed quickly.
  const g = newGame();
  tap(g, 'a'); tap(g, 'Backspace'); tap(g, 'b');
  const seen = [0, 1, 2, 3].map(() => {
    const i = g.takeInput(0);
    return [i.text, names(i.pressed), names(i.keys)];
  });
  check('text and keys in order', seen, [['a', 'a', 'a'], ['', 'backspace', 'backspace'], ['b', 'b', 'b'], ['', '', '']]);
}
{
  // Enter is typed text too, so it keeps its place among the letters (#522).
  const g = newGame();
  g.keyDown(key('a')); g.keyDown(key('Enter')); g.keyDown(key('b'));
  const i = g.takeInput(0);
  check('enter types a line break in order', [i.text, names(i.pressed)], ['a\nb', 'a b enter']);
}
{
  // Ctrl, Alt or Meta with a letter is a shortcut, not typing (#505).
  const g = newGame();
  g.keyDown({ ...key('f'), ctrlKey: true }); g.keyDown({ ...key('s'), metaKey: true }); g.keyDown({ ...key('x'), altKey: true });
  g.keyDown({ ...key('Enter'), ctrlKey: true });
  const i = g.takeInput(0);
  check('shortcuts type nothing but still press', [i.text, names(i.pressed)], ['', 'enter f s x']);
  const mod = (o) => ({ ctrlKey: false, altKey: false, metaKey: false, ...o });
  check('AltGr types', typesWith(mod({ ctrlKey: true, altKey: true }), false), true);
  check('AltGr by its own state types', typesWith({ ...mod({ altKey: true }), getModifierState: (k) => k === 'AltGraph' }, false), true);
  check('Option types on macOS', typesWith(mod({ altKey: true }), true), true);
  check('Alt does not elsewhere', typesWith(mod({ altKey: true }), false), false);
}
{
  // Keys held together are not held back: a down, b down, a up, b up.
  const g = newGame();
  g.keyDown(key('a')); g.keyDown(key('b')); g.keyUp(key('a')); g.keyUp(key('b'));
  const i = g.takeInput(0);
  check('overlapping keys, first update', [names(i.pressed), names(i.keys)], ['a b', 'a b']);
  const j = g.takeInput(0);
  check('overlapping keys, second update', [names(j.released), names(j.keys)], ['a b', '']);
}
{
  // Nothing updating (paused): the backlog stays short and is carried out
  // at once, as presses always were.
  const g = newGame();
  for (let i = 0; i < 200; i++) tap(g, 'x');
  let updates = 0;
  while (g.hasEdge() && updates < 100) { g.takeInput(0); updates++; }
  check('backlog is capped', updates <= 66, true);
}
{
  // Forgotten input (a held game plays on, web/remote.js): none of several quick taps comes later.
  const g = newGame();
  tap(g, 'a'); tap(g, 'a'); g.keyDown(key('b'));
  g.forgetInput();
  const i = g.takeInput(0);
  check('forgotten: only what is held', [g.hasEdge(), names(i.pressed), i.text, names(i.keys)], [false, '', '', 'b']);
}
{
  // The mouse position is not held back.
  const g = newGame();
  down(g, 10, 20); up(g, 10, 20);
  g.mouseMove({ clientX: 50, clientY: 60, button: 0 });
  const i = g.takeInput(0);
  check('position is the latest', [i.mouse.x, i.mouse.y, i.mouse.down], [50, 60, true]);
}

{
  // Shift+, is still ',' (by e.code), and its release without Shift matches.
  const g = newGame();
  g.keyDown({ ...key('<'), code: 'Comma' });
  check('shifted punctuation', names(g.takeInput(0).pressed), ',');
  g.keyUp({ ...key(','), code: 'Comma' });
  check('shifted punctuation released', [names(g.takeInput(0).keys)], ['']);
  // F5, F11 and F12 reach the game, but the browser keeps them (reload, fullscreen, dev tools).
  check('F3 is the game\'s', g.keyDown(key('F3')), true);
  check('F5 the browser\'s too', [g.keyDown(key('F5')), g.keyUp(key('F5'))], [false, false]);
  check('F3 and F5 still pressed', names(g.takeInput(0).pressed), 'f3 f5');
  check('F12 the browser\'s too', g.keyDown(key('F12')), false);
  check('F12 still pressed', names(g.takeInput(0).pressed), 'f12');
}

{
  // A held key: one press, repeats while held, the release after the last
  // update that saw it down, nothing left held.
  const g = newGame();
  g.keyDown(key('a'));
  const a = g.takeInput(0);
  g.keyDown({ ...key('a'), repeat: true });
  const b = g.takeInput(0);
  g.keyDown({ ...key('a'), repeat: true }); g.keyUp(key('a'));
  const c = g.takeInput(0);
  const row = (i) => [names(i.keys), names(i.pressed), names(i.repeated), names(i.released)];
  check('held key', [row(a), row(b), row(c)], [['a', 'a', '', ''], ['a', '', 'a', ''], ['', '', 'a', 'a']]);
  check('held key, nothing held back', g.hasEdge(), false);
}
{
  // A drag: down across several updates while the mouse moves, released
  // once, with no button left held.
  const g = newGame();
  down(g, 10, 20);
  const ins = [g.takeInput(0)];
  for (const x of [30, 60, 90]) { g.mouseMove({ clientX: x, clientY: 20, button: 0 }); ins.push(g.takeInput(0)); }
  up(g, 90, 20);
  ins.push(g.takeInput(0), g.takeInput(0));
  check('drag', ins.map((i) => [i.mouse.x, ...mouse(i)]),
    [[10, true, true, false, 1], [30, true, false, false, 0], [60, true, false, false, 0], [90, true, false, false, 0],
     [90, false, false, true, 0], [90, false, false, false, 0]]);
}

{
  // Touches: small ids, a tap inside one update is pressed and released
  // together, an ended touch shows once, released, then is gone.
  const g = newGame();
  const t = (id, phase, x, y) => g.touch({ pointerId: id, clientX: x, clientY: y }, phase);
  const ts = (i) => i.touches.map((t) => [t.id, t.x, t.y, t.pressed, t.released]);
  check('no touches', ts(g.takeInput(0)), []);
  t(57, 'start', 10, 20); t(91, 'start', 30, 40);
  check('two fingers wake a turn-based game', g.hasEdge(), true);
  check('two fingers', ts(g.takeInput(0)), [[0, 10, 20, true, false], [1, 30, 40, true, false]]);
  check('held fingers are no edge', g.hasEdge(), false);
  t(57, 'move', 11, 21); t(57, 'end', 12, 22);
  check('lift', ts(g.takeInput(0)), [[0, 12, 22, false, true], [1, 30, 40, false, false]]);
  t(3, 'start', 5, 5); t(3, 'end', 5, 5); t(999, 'end', 0, 0);
  check('tap takes the lowest free id', ts(g.takeInput(0)), [[0, 5, 5, true, true], [1, 30, 40, false, false]]);
  t(91, 'end', 30, 40);
  check('last finger lifts', ts(g.takeInput(0)), [[1, 30, 40, false, true]]);
  check('then none', [ts(g.takeInput(0)), g.hasEdge()], [[], false]);
}

{
  // Focus loss lets go of held keys, buttons and touches.
  const g = newGame();
  g.keyDown(key('Alt')); g.keyDown(key('ArrowRight')); down(g);
  g.touch({ clientX: 5, clientY: 6, pointerId: 3 }, 'start');
  g.takeInput(0);
  g.releaseAll();
  const i = g.takeInput(0);
  check('focus loss: nothing held', [names(i.keys), i.mouse.down], ['', false]);
  check('focus loss: released', names(i.released), 'alt mouse-left right');
  check('focus loss: touch ended', i.touches.map((t) => t.released), [true]);
  check('focus loss: then nothing', [g.hasEdge(), names(g.takeInput(0).released), g.takeInput(0).touches.length], [false, '', 0]);
}
{
  // A press the game has not seen yet still gets its update first.
  const g = newGame();
  g.keyDown(key('a'));
  g.releaseAll();
  const seen = [0, 1, 2].map(() => {
    const i = g.takeInput(0);
    return [names(i.keys), names(i.pressed), names(i.released)];
  });
  check('focus loss after a quick press', seen, [['a', 'a', ''], ['', '', 'a'], ['', '', '']]);
}
{
  // content-scale: a resizable game's canvas is the room over the zoom;
  // integer mode ignores it. (effects.test.mjs: a number out of range.)
  const g = newGame({ resizable: true, scale: 'fit', width: 640, height: 400 });
  g.canvas.style = {};
  g.render = () => {};
  g.layout(1200, 720);
  check('content-scale 1', g.screen, { width: 1200, height: 720 });
  g.setContentScale(1.5);
  check('content-scale 1.5', [g.screen, g.resized, g.canvas.style.width], [{ width: 800, height: 480 }, true, '1200px']);
  g.config.scale = 'integer';
  g.layout(1200, 720);
  check('integer mode ignores content-scale', g.screen, { width: 1200, height: 720 });
}

{
  // IME: composition is input.preedit (a level), a commit is typed text, the ime effect is stored.
  const g = newGame();
  g.input.imePreedit('ni');
  check('preedit wakes a turn-based game', g.hasEdge(), true);
  check('preedit in the input', g.takeInput(0).preedit, { cursor: [2, 2], text: 'ni' });
  check('preedit is a level', [g.hasEdge(), g.takeInput(0).preedit], [false, { cursor: [2, 2], text: 'ni' }]);
  g.input.imePreedit('ni');
  check('same preedit is no change', g.hasEdge(), false);
  g.imeCommit('\u4f60\u597d\n');
  const i = g.takeInput(0);
  check('commit is typed text and ends the preedit', [i.text, 'preedit' in i], ['\u4f60\u597d', false]);
  g.input.imePreedit('');
  check('ending no preedit changes nothing', g.hasEdge(), false);
  check('ime effect stores the caret rect', (g.setIme({ x: 1, y: 2, w: 2, h: 16 }), g.ime), { x: 1, y: 2, w: 2, h: 16 });
  check('ime false clears it', (g.setIme(false), g.ime), null);
}

console.log(`${cases - failed}/${cases} input checks passed`);
process.exit(failed ? 1 : 0);
