// node web/packed.test.mjs: web/packed.js unpacks a view packed by
// crates/ysc-host/src/pack.rs (src/testdata/packed/view.bin, written and
// checked by `cargo test ysc_nodes_read_as_their_json`) into the same values
// as the view's JSON (view.json).
import { readFileSync } from 'node:fs';
import { unpackView } from './packed.js';

const dir = new URL('../src/testdata/packed/', import.meta.url);
const bytes = new Uint8Array(readFileSync(new URL('view.bin', dir)));
const want = JSON.parse(readFileSync(new URL('view.json', dir), 'utf8'));
/** JSON with sorted keys, to compare values. */
const canon = (v) => JSON.stringify(v, (k, x) => (x && typeof x === 'object' && !Array.isArray(x)
  ? Object.fromEntries(Object.keys(x).sort().map((k) => [k, x[k]])) : x));
let failed = 0, cases = 0;
const check = (what, got, wanted) => {
  cases++;
  if (canon(got) === canon(wanted)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${canon(got)}\n  want ${canon(wanted)}`);
};
check('view.bin', unpackView(bytes), want);
// At an offset in a bigger buffer, as a wasm-bindgen Uint8Array may be.
const big = new Uint8Array(bytes.length + 3);
big.set(bytes, 3);
check('view.bin at an offset', unpackView(big.subarray(3)), want);
check('nothing', unpackView(new Uint8Array(0)), []);
check('null', unpackView(new Uint8Array([0])), []);
check('one command', unpackView(new Uint8Array([2])), [true]);
console.log(`${cases - failed}/${cases} packed view checks passed`);
process.exit(failed ? 1 : 0);
