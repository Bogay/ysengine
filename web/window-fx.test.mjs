// node web/window-fx.test.mjs: the browser's cursor and rumble effects
// (web/engine.js) read their values as the desktop does (crates/gay-desktop/src/windowfx.rs,
// crates/gay-desktop/src/gamepad.rs).
import { cursorCss, openUrl, parseRumble } from './engine.js';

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

for (const ok of ['https://example.com/a?b=1&c=2', 'http://x', 'HTTPS://Example.com', 'mailto:me@example.com']) check(`open ${ok}`, openUrl(ok), ok);
const openErr = (v) => openUrl(v).error ?? '';
for (const bad of ['file:///etc/passwd', 'javascript:alert(1)', 'https://', '/home/me/notes.md']) check(`open refuses ${bad}`, openErr(bad).includes('http, https and mailto'), true);
check('open refuses a space', openErr('https://x.com/a b').includes('space'), true);
check('open refuses a newline', openErr('https://x.com/\n').includes('control'), true);
check('open refuses a number', openErr(3).includes('wants an address'), true);
check('open refuses a long address', openErr('https://' + 'a'.repeat(2048)).includes('longer than'), true);

console.log(`${cases - failed}/${cases} window effect checks passed`);
process.exit(failed ? 1 : 0);
