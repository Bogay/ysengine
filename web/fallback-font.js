// The `font-fallback` effect in the browser: CJK characters a game's font
// lacks are drawn with the browser's own fonts through Canvas 2D, and handed
// to the renderer as bitmaps (web/engine/src/render.rs setFontFallback). The
// desktop uses an installed font file instead (crates/gay-desktop/src/sysfont.rs).
//
// Han characters look different in Chinese, Japanese and Korean, so each
// style lists the fonts the systems ship for it, best first.

const FAMILIES = {
  'zh-hans': ['PingFang SC', 'Microsoft YaHei UI', 'Microsoft YaHei', 'Noto Sans CJK SC', 'Noto Sans SC', 'Source Han Sans SC', 'WenQuanYi Zen Hei'],
  'zh-hant': ['PingFang TC', 'Microsoft JhengHei UI', 'Microsoft JhengHei', 'Noto Sans CJK TC', 'Noto Sans TC', 'Source Han Sans TC'],
  ja: ['Hiragino Sans', 'Hiragino Kaku Gothic ProN', 'Yu Gothic UI', 'Yu Gothic', 'Meiryo', 'Noto Sans CJK JP', 'Noto Sans JP', 'Source Han Sans JP'],
  ko: ['Apple SD Gothic Neo', 'Malgun Gothic', 'Noto Sans CJK KR', 'Noto Sans KR', 'Source Han Sans KR'],
};

/** The style an effect value asks for, or null for off; undefined when the
 *  value is wrong. "auto" (or true) follows the browser's languages. */
export function fallbackStyle(v, languages = globalThis.navigator?.languages ?? []) {
  if (v === false || v === null || v === 'off') return null;
  if (v === true || v === 'auto') {
    for (const l of languages) {
      const s = styleOfLocale(l);
      if (s) return s;
    }
    return 'zh-hans';
  }
  return typeof v === 'string' && v in FAMILIES ? v : undefined;
}

/** The CJK style of a BCP 47 language ("ja-JP", "zh-TW"), or null. */
export function styleOfLocale(code) {
  const parts = String(code).toLowerCase().replace(/_/g, '-').split('-');
  if (parts[0] === 'ja') return 'ja';
  if (parts[0] === 'ko') return 'ko';
  if (parts[0] === 'zh' || parts[0] === 'yue') {
    return parts.slice(1).some((p) => ['hant', 'tw', 'hk', 'mo'].includes(p)) ? 'zh-hant' : 'zh-hans';
  }
  return null;
}

/** The advance per em of a CJK character a font lacks (crates/gay-render/src/fonts.rs
 *  cell_advance), or null: 1 for wide ones, 0.5 for halfwidth forms. */
export function cellAdvance(ch) {
  const n = ch.codePointAt(0);
  const wide = [
    [0x1100, 0x115f], [0x2e80, 0x303e], [0x3041, 0x33ff], [0x3400, 0x4dbf], [0x4e00, 0x9fff],
    [0xa960, 0xa97f], [0xac00, 0xd7a3], [0xf900, 0xfaff], [0xfe10, 0xfe19], [0xfe30, 0xfe6f],
    [0xff01, 0xff60], [0xffe0, 0xffe6], [0x20000, 0x2fffd], [0x30000, 0x3fffd],
  ];
  if (wide.some(([a, b]) => n >= a && n <= b)) return 1;
  if (n >= 0xff61 && n <= 0xffdc) return 0.5;
  return null;
}

/** A rasterizer for the renderer's setFontFallback: (char, emPx) -> null or
 *  {w, h, x, y, data}, the glyph centred in its cell like the desktop's. */
export function fallbackRasterizer(style) {
  const family = [...FAMILIES[style], 'sans-serif'].map((f) => (f === 'sans-serif' ? f : `"${f}"`)).join(', ');
  let canvas = null, ctx = null;
  return (ch, em) => {
    const cell = cellAdvance(ch);
    if (cell === null || !(em > 0)) return null;
    // Room for the glyph around the pen at (pad, base).
    const pad = Math.ceil(em * 0.5), base = Math.ceil(em * 1.5);
    const size = Math.ceil(em * 2.5);
    if (!canvas || canvas.width < size) {
      canvas = typeof OffscreenCanvas !== 'undefined' ? new OffscreenCanvas(size, size) : document.createElement('canvas');
      canvas.width = canvas.height = size;
      ctx = canvas.getContext('2d', { willReadFrequently: true });
    }
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.font = `${em}px ${family}`;
    ctx.textBaseline = 'alphabetic';
    ctx.fillStyle = '#fff';
    const own = ctx.measureText(ch).width;
    const shift = (cell * em - own) / 2;
    ctx.fillText(ch, pad + shift, base);
    const img = ctx.getImageData(0, 0, canvas.width, canvas.height);
    // Trim to the inked pixels.
    let x0 = canvas.width, y0 = canvas.height, x1 = -1, y1 = -1;
    const W = canvas.width;
    for (let y = 0; y < canvas.height; y++) {
      for (let x = 0; x < W; x++) {
        if (img.data[(y * W + x) * 4 + 3]) {
          if (x < x0) x0 = x;
          if (x > x1) x1 = x;
          if (y < y0) y0 = y;
          if (y > y1) y1 = y;
        }
      }
    }
    if (x1 < 0) return null;
    const w = x1 - x0 + 1, h = y1 - y0 + 1;
    const data = new Uint8Array(w * h * 4);
    for (let y = 0; y < h; y++) {
      for (let x = 0; x < w; x++) {
        const i = ((y + y0) * W + x + x0) * 4, o = (y * w + x) * 4;
        data[o] = data[o + 1] = data[o + 2] = 255;
        data[o + 3] = img.data[i + 3];
      }
    }
    return { w, h, x: x0 - pad, y: y0 - base, data };
  };
}
