// node web/fonts.test.mjs: font metrics in web/engine.js against
// tests/fonts/cjk-test.ttf (more than 1024 characters, so its advances come
// as runs) and games/typeset's outfit.ttf, the same cases as src/fonts.rs.
import { readFileSync } from 'node:fs';
import { fontAdvance, fontMetrics } from './engine.js';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const load = (path) => {
  const b = readFileSync(new URL(path, import.meta.url));
  return fontMetrics(b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength));
};

const m = load('../tests/fonts/cjk-test.ttf');
check('only characters below U+0100 in adv', Object.keys(m.adv).join('') === ' ab');
check('missing', m.missing === 0.6);
check('runs as src/fonts.rs lists them', JSON.stringify(m.runs) === JSON.stringify([
  [0x3001, 0x3002, 0.5], [0x3041, 0x3096, 0.9], [0x4e00, 0x4e00, 1], [0x4e01, 0x4e01, 0.8], [0x4e02, 0x54af, 1],
]));
check('blocks as src/fonts.rs lists them', m.blocks.length === 0x55 && [0, 48, 49, 78, 79, 84].map((k) => m.blocks[k]).join() === '0,0,2,2,4,4');
check('adv', fontAdvance(m, 'b') === 0.75);
check('a run', fontAdvance(m, '中') === 1);
check('a one-character run', fontAdvance(m, '丁') === 0.8);
check('first and last runs', fontAdvance(m, '、') === 0.5 && fontAdvance(m, '咯') === 1);
check('kana', fontAdvance(m, 'あ') === 0.9);
check('between runs is missing', fontAdvance(m, '〃') === 0.6);
check('past the runs is missing', fontAdvance(m, '四') === 0.6);
check('outside the BMP is missing', fontAdvance(m, '𠀀') === 0.6);

const o = load('../games/typeset/assets/outfit.ttf');
check('a small font has no runs', o.runs === undefined && fontAdvance(o, 'i') < fontAdvance(o, 'm'));

console.log(`${cases - failed}/${cases} font cases pass`);
process.exit(failed ? 1 : 0);
