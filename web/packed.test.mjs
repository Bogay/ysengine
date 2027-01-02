// node web/packed.test.mjs: the engine's module (web/engine/pkg) unpacks a
// view packed by crates/gay-ys-host/src/pack.rs (crates/gay/src/testdata/packed/view.bin,
// written and checked by `cargo test ysc_nodes_read_as_their_json`) into
// the same values as the view's JSON (view.json), for the page's code that
// reads a view. Skipped when web/engine/pkg is not built (scripts/build-web.sh).
//
// It also guards the module's map order: keys come out in the order they were
// packed in, as on the desktop (serde_json's preserve_order, crates/gay-ys/Cargo.toml).
import { existsSync, readFileSync } from 'node:fs';
import { skip } from './test-skip.mjs';

const pkg = new URL('engine/pkg/', import.meta.url);
if (!existsSync(new URL('gay_engine_web_bg.wasm', pkg))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
const m = await import(new URL('gay_engine_web.js', pkg).href);
await m.default({ module_or_path: readFileSync(new URL('gay_engine_web_bg.wasm', pkg)) });

const dir = new URL('../crates/gay/src/testdata/packed/', import.meta.url);
const bytes = new Uint8Array(readFileSync(new URL('view.bin', dir)));
const want = JSON.parse(readFileSync(new URL('view.json', dir), 'utf8'));
/** JSON with sorted keys, to compare values. */
const canon = (v) => JSON.stringify(v, (k, x) => (x && typeof x === 'object' && !Array.isArray(x)
  ? Object.fromEntries(Object.keys(x).sort().map((k) => [k, x[k]])) : x));
let failed = 0, cases = 0;
const check = (what, got, wanted) => {
  cases++;
  if (got === wanted) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${got}\n  want ${wanted}`);
};
const text = m.unpackView(bytes);
check('view.bin', canon(JSON.parse(text)), canon(want));
check('keys keep the packed order', text.startsWith('[{"rect":[1,2.5,3,4],"color":"red","fill":false}'), true);
check('nothing', m.unpackView(new Uint8Array(0)), '[]');
check('null', m.unpackView(new Uint8Array([0])), '[]');
check('one command', m.unpackView(new Uint8Array([2])), '[true]');
console.log(`${cases - failed}/${cases} packed view checks passed`);
process.exit(failed ? 1 : 0);
