// node web/code-intel.test.mjs: the studio's code intelligence helpers
// (web/code-intel.js); web/studio.e2e.mjs runs the analyser itself.
import { cmSeverity, isCodeFile, nameAt, problemRange } from './code-intel.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

const files = ['main.ys', 'src/a.ys', 'lint.yaml', 'lint/no-x.ys', 'plugins/hex/05-hex.ys', 'plugins/hex/plugin.yaml',
  'plugins/hex/lint.yaml', 'plugins/hex/lint/r.ys', 'scenes/a.yaml', 'src/deep/a.ys', 'data/a.json'];
check('isCodeFile', files.map(isCodeFile), [true, true, true, true, true, true, true, true, false, false, false]);

const text = 'x =: color-of(s) + hp?\nmerge s:: {}. 12';
check('nameAt: a name with dashes', nameAt(text, 8)?.name, 'color-of');
check('nameAt: at its end', nameAt(text, 13)?.name, 'color-of');
check('nameAt: with ?', nameAt(text, 20)?.name, 'hp?');
check('nameAt: not a number', nameAt(text, text.length), null);
check('nameAt: a sentence\'s dot is not the name', nameAt(text, 32)?.name, undefined);
check('nameAt: nothing at a space', nameAt('a  b', 2), null);

// A stand-in for CodeMirror's Text.
const doc = (s) => {
  const lines = s.split('\n');
  const starts = lines.map((_, i) => lines.slice(0, i).reduce((n, l) => n + l.length + 1, 0));
  return { lines: lines.length, line: (n) => ({ from: starts[n - 1], to: starts[n - 1] + lines[n - 1].length }) };
};
const d = doc('abc\ndefgh\n');
check('problemRange: col to end', problemRange(d, { line: 2, col: 2, end: 4 }), { from: 5, to: 7 });
check('problemRange: no end is one character', problemRange(d, { line: 2, col: 2, end: 0 }), { from: 5, to: 6 });
check('problemRange: past the line stays in it', problemRange(d, { line: 1, col: 9, end: 12 }), { from: 2, to: 3 });
check('problemRange: past the last line', problemRange(d, { line: 9, col: 1, end: 2 }), { from: 10, to: 10 });
check('problemRange: an empty line', problemRange(doc('a\n\nb'), { line: 2, col: 1, end: 1 }), { from: 2, to: 2 });
check('cmSeverity', ['error', 'warning', 'info', 'hint'].map(cmSeverity), ['error', 'warning', 'info', 'info']);

console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
