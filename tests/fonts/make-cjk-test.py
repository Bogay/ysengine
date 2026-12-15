#!/usr/bin/env python3
"""Writes cjk-test.ttf: a made-up font with more than 1024 characters, so
crates/gay-render/src/fonts.rs lists its advances as runs (pip install fonttools; run from
this folder). Every glyph is a box; the advances, per 1000-unit em:

  .notdef 600, space 250, a 500, b 750
  U+3001 、 and U+3002 。 500, hiragana U+3041..U+3096 900
  U+4E00..U+54AF 1000, except U+4E01 丁 800
"""
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen

adv = {0x20: 250, ord("a"): 500, ord("b"): 750, 0x3001: 500, 0x3002: 500}
adv.update({c: 900 for c in range(0x3041, 0x3097)})
adv.update({c: 1000 for c in range(0x4E00, 0x54B0)})
adv[0x4E01] = 800


def box(w):
    pen = TTGlyphPen(None)
    if w:
        pen.moveTo((50, 0)); pen.lineTo((50, 700)); pen.lineTo((w - 50, 700)); pen.lineTo((w - 50, 0)); pen.closePath()
    return pen.glyph()


names = [".notdef"] + [f"u{c:04X}" for c in sorted(adv)]
fb = FontBuilder(1000, isTTF=True)
fb.setupGlyphOrder(names)
fb.setupCharacterMap({c: f"u{c:04X}" for c in adv})
fb.setupGlyf({".notdef": box(600), **{f"u{c:04X}": box(0 if c == 0x20 else a) for c, a in adv.items()}})
fb.setupHorizontalMetrics({".notdef": (600, 50), **{f"u{c:04X}": (a, 50) for c, a in adv.items()}})
fb.setupHorizontalHeader(ascent=800, descent=-200)
fb.setupNameTable({"familyName": "CJK Test", "styleName": "Regular"})
fb.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200)
fb.setupPost()
fb.save("cjk-test.ttf")
