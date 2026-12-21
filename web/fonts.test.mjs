// node web/fonts.test.mjs: font metrics from the engine's module
// (crates/gay-render/src/fonts.rs through web/engine/pkg, what the page hands the prelude as
// engine-fonts) for tests/fonts/cjk-test.ttf (more than 1024 characters, so
// its advances come as runs) and examples/games/typeset's outfit.ttf, the same cases
// as crates/gay-render/src/fonts.rs. Skipped when web/engine/pkg is not built (scripts/build-web.sh).
import { existsSync, readFileSync } from 'node:fs';
import { skip } from './test-skip.mjs';

const pkg = new URL('engine/pkg/', import.meta.url);
if (!existsSync(new URL('gay_engine_web_bg.wasm', pkg))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
const mod = await import(new URL('gay_engine_web.js', pkg).href);
await mod.default({ module_or_path: readFileSync(new URL('gay_engine_web_bg.wasm', pkg)) });

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const load = (path) => JSON.parse(mod.fontMetrics(new Uint8Array(readFileSync(new URL(path, import.meta.url)))));

const m = load('../tests/fonts/cjk-test.ttf');
check('only characters below U+0100 in adv', Object.keys(m.adv).sort().join('') === ' ab');
check('adv', m.adv.b === 0.75);
check('missing', m.missing === 0.6);
check('runs as crates/gay-render/src/fonts.rs lists them', JSON.stringify(m.runs) === JSON.stringify([
  [0x3001, 0x3002, 0.5], [0x3041, 0x3096, 0.9], [0x4e00, 0x4e00, 1], [0x4e01, 0x4e01, 0.8], [0x4e02, 0x54af, 1],
]));
check('blocks as crates/gay-render/src/fonts.rs lists them', m.blocks.length === 0x55 && [0, 48, 49, 78, 79, 84].map((k) => m.blocks[k]).join() === '0,0,2,2,4,4');

const o = load('../examples/games/typeset/assets/outfit.ttf');
check('a small font has no runs', o.runs === undefined && o.adv.i < o.adv.m);

let err = '';
try { mod.fontMetrics(new Uint8Array([1, 2, 3])); } catch (e) { err = String(e.message ?? e); }
check('a file that is not a font is an error', err !== '');

console.log(`${cases - failed}/${cases} font cases pass`);
process.exit(failed ? 1 : 0);
