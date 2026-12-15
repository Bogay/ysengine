// node web/desk.test.mjs: the browser's `window` effect reads its value as
// the desktop does (crates/gay/src/desktop/desk.rs parse_window), and the desk's input keys
// have the desktop's shape.
import { Desk, deskMode, parseWindow } from './desk.js';

let failed = 0, cases = 0;
const check = (what, got, want) => {
  cases++;
  const g = JSON.stringify(got), w = JSON.stringify(want);
  if (g === w) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${g}\n  want ${w}`);
};

const all = parseWindow({ id: 'pond', canvas: 'pond', xy: [10, 20.5], size: [240, 180], title: 'Pond', transparent: true, decorations: false, 'always-on-top': true, 'click-through': false, focus: true });
check('every key', all, { id: 'pond', canvas: 'pond', xy: [10, 20.5], size: [240, 180], title: 'Pond', transparent: true, decorations: false, alwaysOnTop: true, clickThrough: false, focus: true });
const bare = parseWindow({ id: 'a' });
check('only an id', [bare.xy, bare.size, bare.canvas, bare.focus], [null, null, undefined, false]);
check('a null xy', parseWindow({ id: 'a', xy: null }).xy, null);
check('no id', parseWindow({ canvas: 'c' }).error?.startsWith('window needs an id'), true);
check('an empty id', parseWindow({ id: '' }).error?.startsWith('window needs an id'), true);
check('not a map', parseWindow('pond').error?.startsWith('window needs an id'), true);
check('a bad xy', parseWindow({ id: 'a', xy: [1] }).error, 'window xy needs [x y], not [1]');
check('a text size', parseWindow({ id: 'a', size: ['1', 2] }).error, 'window size needs [x y], not ["1",2]');
check('a tiny size', parseWindow({ id: 'a', size: [0, 5] }).error, 'window size needs at least 1 x 1, not [0,5]');

check('mode default', deskMode(''), 'auto');
check('mode desk', deskMode('?windows=desk'), 'desk');
check('mode popup', deskMode('?a=1&windows=popup'), 'popup');
check('mode other', deskMode('?windows=tabs'), 'auto');

// A page whose popups are blocked, asked for popups only: nothing opens.
const logs = [];
const canvas = { getBoundingClientRect: () => ({ left: 8, top: 30, width: 400, height: 300 }) };
const doc = { activeElement: canvas, hasFocus: () => true, title: 't' };
const win = { open: () => null, innerWidth: 1280, innerHeight: 720, devicePixelRatio: 2, screen: {} };
const game = { log: (m) => logs.push(m), canvas, view: [] };
const d = new Desk(game, { mode: 'popup', doc, win });
check('unused: no input', d.input(), null);
d.effect({ window: { id: 'pond', canvas: 'pond' } });
check('blocked', logs.at(-1), 'window pond: the browser blocked the popup (popups open just after a click or key)');
d.effect({ window: { id: 'pond' } });
check('a new window needs a canvas', logs.at(-1), 'window pond: a new window needs the canvas it shows');
d.effect({ 'window-close': 'main' });
check('main closes by quitting', logs.at(-1), 'window-close: the main window closes with a quit effect');
d.effect({ window: { id: 'main', title: 'Ponds' } });
check('main retitles the page', doc.title, 'Ponds');
d.closed.push('gone');
d.mode = 'desk';
check('input', d.input(), {
  windows: { main: { xy: [8, 30], size: [400, 300], focused: true } },
  monitors: [{ xy: [0, 0], size: [1280, 720], scale: 2, primary: true }],
  'window-moves': true,
  'window-closed': ['gone'],
});
check('closed once', 'window-closed' in d.input(), false);
check('changed clears', d.changed, false);

console.log(`${cases - failed}/${cases} window checks passed`);
process.exit(failed ? 1 : 0);
