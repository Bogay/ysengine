// node web/window-fx.test.mjs: the browser's cursor and rumble effects
// (web/engine.js) read their values as the desktop does (src/windowfx.rs,
// src/gamepad.rs).
import { cursorCss, parseRumble } from './engine.js';

let failed = 0, cases = 0;
const check = (what, got, want) => {
  cases++;
  const g = JSON.stringify(got), w = JSON.stringify(want);
  if (g === w) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${g}\n  want ${w}`);
};

const url = (name) => `http://localhost/games/t/assets/${name}.png`;
check('a shape', cursorCss('pointer', url), 'pointer');
check('none', cursorCss('none', url), 'none');
check('an image', cursorCss({ image: 'hand', hot: [4, 2] }, url), 'url("http://localhost/games/t/assets/hand.png") 4 2, auto');
check('an image without hot', cursorCss({ image: 'hand' }, url), 'url("http://localhost/games/t/assets/hand.png") 0 0, auto');
for (const bad of ['hand', 3, null, [], { image: '' }, { image: 'hand', hot: [-1, 0] }, { image: 'hand', hot: 4 }]) {
  check(`not a cursor: ${JSON.stringify(bad)}`, cursorCss(bad, url), null);
}

check('a rumble', parseRumble({ rumble: 0, strong: 0.8, weak: 0.3, secs: 0.2 }), { pad: 0, strong: 0.8, weak: 0.3, secs: 0.2 });
check('defaults, all, clamped', parseRumble({ rumble: 'all', strong: 2, secs: 60 }), { pad: 'all', strong: 1, weak: 0, secs: 5 });
check('a bad pad', parseRumble({ rumble: 'left' }), null);
check('a negative pad', parseRumble({ rumble: -1 }), null);
check('a bad number', parseRumble({ rumble: 0, weak: 'x' }), null);

console.log(`${cases - failed}/${cases} window effect checks passed`);
process.exit(failed ? 1 : 0);
