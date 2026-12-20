// node web/fallback-font.test.mjs: the font-fallback effect's styles and the
// CJK cell table (web/fallback-font.js), which must match crates/gay-render/src/fonts.rs
// cell_advance and crates/gay-core/prelude/75-text.ys text-impl-cell.
import { cellAdvance, fallbackStyle, styleOfLocale } from './fallback-font.js';

let failed = 0, cases = 0;
const check = (what, got, want) => {
  cases++;
  if (JSON.stringify(got) !== JSON.stringify(want)) { failed++; console.log(`FAIL ${what}: ${JSON.stringify(got)}, want ${JSON.stringify(want)}`); }
};

check('ja', styleOfLocale('ja-JP'), 'ja');
check('ko', styleOfLocale('ko'), 'ko');
check('zh-TW', styleOfLocale('zh-TW'), 'zh-hant');
check('zh-Hant-HK', styleOfLocale('zh-Hant-HK'), 'zh-hant');
check('zh_CN', styleOfLocale('zh_CN'), 'zh-hans');
check('en', styleOfLocale('en-US'), null);
check('auto follows languages', fallbackStyle('auto', ['en-US', 'ko-KR']), 'ko');
check('auto without CJK', fallbackStyle(true, ['en']), 'zh-hans');
check('named', fallbackStyle('zh-hant', []), 'zh-hant');
check('off', [fallbackStyle('off'), fallbackStyle(false), fallbackStyle(null)], [null, null, null]);
check('wrong', [fallbackStyle('fr'), fallbackStyle(3)], [undefined, undefined]);

// Every range edge, as crates/gay-core/src/game/ missing_cjk_measures_its_cell checks.
const edges = [
  0x1100, 0x115f, 0x2e80, 0x303e, 0x3041, 0x33ff, 0x3400, 0x4dbf, 0x4e00, 0x9fff, 0xa960, 0xa97f, 0xac00, 0xd7a3,
  0xf900, 0xfaff, 0xfe10, 0xfe19, 0xfe30, 0xfe6f, 0xff01, 0xff60, 0xff61, 0xffdc, 0xffe0, 0xffe6, 0x20000, 0x2fffd,
  0x30000, 0x3fffd,
];
const got = edges.flatMap((e) => [e - 1, e, e + 1]).map((n) => cellAdvance(String.fromCodePoint(n)));
// The ranges as crates/gay-render/src/fonts.rs cell_advance lists them.
const ranges = [
  [0x1100, 0x115f, 1], [0x2e80, 0x303e, 1], [0x3041, 0x33ff, 1], [0x3400, 0x4dbf, 1], [0x4e00, 0x9fff, 1],
  [0xa960, 0xa97f, 1], [0xac00, 0xd7a3, 1], [0xf900, 0xfaff, 1], [0xfe10, 0xfe19, 1], [0xfe30, 0xfe6f, 1],
  [0xff01, 0xff60, 1], [0xff61, 0xffdc, 0.5], [0xffe0, 0xffe6, 1], [0x20000, 0x2fffd, 1], [0x30000, 0x3fffd, 1],
];
const want = edges.flatMap((e) => [e - 1, e, e + 1]).map((n) => ranges.find(([a, b]) => n >= a && n <= b)?.[2] ?? null);
check('cell table', got, want);
check('latin', cellAdvance('a'), null);

console.log(`${cases - failed}/${cases} passed`);
process.exit(failed ? 1 : 0);
