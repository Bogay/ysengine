// node web/text-fx.test.mjs: text outline and shadow on Canvas 2D in
// web/engine.js, read and layered as src/draw.rs does (text_outline_and_shadow).
import { readFileSync } from 'node:fs';
import { Game, bitmapRing, fontMetrics, textFx } from './engine.js';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};

// A canvas context that logs each draw call with the style it used.
const fakeCtx = () => {
  const calls = [];
  return {
    calls, fillStyle: 'white', strokeStyle: 'white', lineWidth: 1, lineJoin: 'miter',
    font: '', textBaseline: '', textAlign: '',
    fillText(ch, x, y) { calls.push(['fill', ch, x, y, this.fillStyle]); },
    strokeText(ch, x, y) { calls.push(['stroke', ch, x, y, this.strokeStyle, this.lineWidth, this.lineJoin]); },
    save() {}, restore() {},
    transform(...m) { calls.push(['transform', ...m]); },
  };
};

const fx = textFx({ outline: [1.5, 'red'], shadow: [2, 3, '#00000080'] });
check('outline read', fx.outline[0] === 1.5 && fx.outline[1] === 'rgba(229.5,51,51,1)');
check('shadow read', fx.shadow.join() === '2,3,rgba(0,0,0,0.5019607843137255)');
check('colour defaults to black', textFx({ outline: [1] }).outline[1] === 'rgba(0,0,0,1)');
check('outline 0 is none', textFx({ outline: [0, 'red'] }).outline === null);
check('bad shapes are left out', JSON.stringify(textFx({ outline: 'red', shadow: [1, 'red'] })) === '{"outline":null,"shadow":null,"bold":false,"italic":false}');
check('nothing asked, nothing drawn', JSON.stringify(textFx({})) === '{"outline":null,"shadow":null,"bold":false,"italic":false}');
check('ring of 8 one pixel out', bitmapRing(1, 1).length === 8 && bitmapRing(1, 1).every(([x, y]) => Math.max(Math.abs(x), Math.abs(y)) === 1));
check('ring capped at 4 copies out', bitmapRing(100, 1).length === 80 && Math.max(...bitmapRing(100, 1).map((p) => p[0])) === 100);

// Bitmap font: shadow copies (ring and centre), outline ring, then the text.
{
  const ctx = fakeCtx();
  ctx.fillStyle = 'ink';
  Game.prototype.text.call({ ctx }, 'A', 10, 10, 1, undefined, textFx({ outline: [1, 'red'], shadow: [2, 2, 'blue'] }));
  const styles = ctx.calls.map((c) => c[4]);
  check('bitmap pass count', ctx.calls.length === 9 + 8 + 1);
  check('bitmap pass order', styles.slice(0, 9).every((s) => s.includes('63.75'))
    && styles.slice(9, 17).every((s) => s.includes('229.5')) && styles[17] === 'ink');
  check('bitmap shadow centre offset', ctx.calls[8][2] === 12 + 0.8 && ctx.calls[8][3] === 12);
  check('bitmap text in place', ctx.calls[17][2] === 10 + 0.8 && ctx.calls[17][3] === 10);
}

// TTF: shadow (stroked and filled when outlined), outline stroke, then fill.
{
  const b = readFileSync(new URL('../games/typeset/assets/outfit.ttf', import.meta.url));
  const fonts = new Map([['outfit', fontMetrics(b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength))]]);
  const ctx = fakeCtx();
  ctx.fillStyle = 'ink';
  Game.prototype.fontText.call({ ctx, fonts }, 'ab', 'outfit', 0, 0, 20, undefined, textFx({ outline: [2, 'red'], shadow: [3, 4, 'blue'] }));
  const kinds = ctx.calls.map((c) => `${c[0]}:${c[1]}`).join(' ');
  check('ttf pass order', kinds === 'stroke:a fill:a stroke:b fill:b stroke:a fill:a stroke:b fill:b fill:a fill:b');
  check('ttf outline twice the width, round joins', ctx.calls[4][5] === 4 && ctx.calls[4][6] === 'round');
  check('ttf shadow offset', ctx.calls[0][2] === 3 && ctx.calls[0][3] === ctx.calls[8][3] + 4);
  check('ttf text last in its colour', ctx.calls[8][4] === 'ink' && ctx.calls[9][4] === 'ink');
  const plain = fakeCtx();
  Game.prototype.fontText.call({ ctx: plain, fonts }, 'ab', 'outfit', 0, 0, 20);
  check('no fx draws the text once', plain.calls.length === 2 && plain.calls.every((c) => c[0] === 'fill'));
}

// Faux bold: each glyph again (one font pixel right, or size/16 for TTF);
// italic: the line slanted about its baseline.
{
  const ctx = fakeCtx();
  Game.prototype.text.call({ ctx }, 'A', 10, 10, 2, undefined, textFx({ bold: true, italic: true }));
  const [t, a, b] = ctx.calls;
  check('bitmap italic slants about the cell bottom', t[0] === 'transform' && t[3] === -0.2 && t[5] === 0.2 * (10 + 16));
  check('bitmap bold copy one font pixel right', a[0] === 'fill' && b[0] === 'fill' && b[2] - a[2] === 2);
  const f = readFileSync(new URL('../games/typeset/assets/outfit.ttf', import.meta.url));
  const fonts = new Map([['outfit', fontMetrics(f.buffer.slice(f.byteOffset, f.byteOffset + f.byteLength))]]);
  const c2 = fakeCtx();
  Game.prototype.fontText.call({ ctx: c2, fonts }, 'a', 'outfit', 0, 0, 32, undefined, textFx({ bold: true }));
  check('ttf bold copy size/16 right', c2.calls.length === 2 && c2.calls[1][2] - c2.calls[0][2] === 2);
}

console.log(`${cases - failed}/${cases} text fx cases pass`);
process.exit(failed ? 1 : 0);
