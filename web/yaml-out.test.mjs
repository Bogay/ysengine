// node web/yaml-out.test.mjs: web/yaml-out.js writes the same bytes as
// src/yaml_out.rs, on the expected files in src/testdata/yaml/ (which
// `cargo test yaml_out` checks against the Rust writer).
import { readFileSync, readdirSync } from 'node:fs';
import { toYaml, toJson, number } from './yaml-out.js';
import { load } from './vendor/js-yaml.mjs';

const dir = new URL('../src/testdata/yaml/', import.meta.url);
let failed = 0, cases = 0;
/** JSON with sorted keys, to compare values. */
const canon = (v) => JSON.stringify(v, (k, x) => (x && typeof x === 'object' && !Array.isArray(x)
  ? Object.fromEntries(Object.keys(x).sort().map((k) => [k, x[k]])) : x));
const check = (what, got, want) => {
  if (got === want) return;
  failed++;
  console.log(`FAIL ${what}\n--- got\n${got}--- want\n${want}`);
};
for (const f of readdirSync(dir).filter((f) => f.endsWith('.in.json')).sort()) {
  const stem = f.slice(0, -'.in.json'.length);
  const v = JSON.parse(readFileSync(new URL(f, dir), 'utf8'));
  const yaml = readFileSync(new URL(`${stem}.yaml`, dir), 'utf8');
  check(`${stem}.yaml`, toYaml(v), yaml);
  check(`${stem}.yaml reads back (js-yaml)`, canon(load(yaml)), canon(v));
  check(`${stem}.out.json`, toJson(v), readFileSync(new URL(`${stem}.out.json`, dir), 'utf8'));
  cases++;
}
for (const [x, want] of [[1.0, '1'], [-0, '0'], [1e-7, '1e-7'], [1e21, '1e+21'], [2 ** 60, '1152921504606847000'], [0.1 + 0.2, '0.30000000000000004']]) {
  check(`number ${x}`, number(x), want);
}
console.log(failed ? `${failed} failed` : `ok: ${cases} files`);
process.exit(failed ? 1 : 0);
