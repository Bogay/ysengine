#!/usr/bin/env python3
"""Pictures of the standard terrain layouts (docs/prelude/terrain.md), and
the grass block of examples/games/maze/assets/tiles.png.

    scripts/assets/terrain-layouts.py docs            # docs/prelude/terrain-*.png
    scripts/assets/terrain-layouts.py template OUT.png LAYOUT   # an empty-art guide sheet, 16px tiles
    scripts/assets/terrain-layouts.py maze            # redraw the maze's grass block

Masks use the bits of crates/gay-core/prelude/66-terrain.ys: n 1, ne 2, e 4, se 8, s 16,
sw 32, w 64, nw 128. Needs Pillow.
"""
import math
import os
import sys

from PIL import Image, ImageDraw, ImageFont

T = 16
DIRS = {1: (0, -1), 2: (1, -1), 4: (1, 0), 8: (1, 1), 16: (0, 1), 32: (-1, 1), 64: (-1, 0), 128: (-1, -1)}
NAMES = [(1, 'n'), (2, 'ne'), (4, 'e'), (8, 'se'), (16, 's'), (32, 'sw'), (64, 'w'), (128, 'nw')]
CORNERS = ((2, 1, 4), (8, 16, 4), (32, 16, 64), (128, 1, 64))   # corner, its two sides
FLOOR = (32, 36, 58, 255)
GRASS = (52, 108, 76, 255)
GRASS_DARK = (44, 92, 66, 255)
RIM = (98, 168, 106, 255)
TUFT = (78, 146, 96, 255)
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def blob_masks():
    """The 47 blob masks in increasing order (the blob-47 layout's order)."""
    return [m for m in range(256) if all(not m & c or (m & a and m & b) for c, a, b in CORNERS)]


def sides_mask(i):
    """sides-4x4 index (n 1, e 2, s 4, w 8) to a mask, diagonals filled in where both sides are."""
    m = sum(b for k, b in enumerate((1, 4, 16, 64)) if i >> k & 1)
    return m | sum(c for c, a, b in CORNERS if m & a and m & b)


def wang_mask(i):
    """wang-4x4 index (ne 1, se 2, sw 4, nw 8) to a mask: a corner that is in brings its sides."""
    m = 0
    for k, (c, a, b) in enumerate(CORNERS):
        if i >> k & 1:
            m |= c | a | b
    return m


def letters(m, used=255):
    out = [n for b, n in NAMES if m & b & used]
    return ' '.join(out) if out else 'none'


def shape(mask, M=3.0, r=3.0):
    """Grass pixels over the 3x3 cells around a tile (48x48): a margin M
    from every cell that isn't grass, convex corners rounded by r."""
    cells = {(0, 0)} | {d for b, d in DIRS.items() if mask & b}
    absent = [(cx, cy) for cy in (-1, 0, 1) for cx in (-1, 0, 1) if (cx, cy) not in cells]
    N = 3 * T

    def dist(x, y):
        best = 99.0
        for cx, cy in absent:
            x0, y0 = (cx + 1) * T, (cy + 1) * T
            dx, dy = max(x0 - x, 0, x - x0 - T), max(y0 - y, 0, y - y0 - T)
            best = min(best, math.hypot(dx, dy))
        return best

    d = {(x, y): dist(x + 0.5, y + 0.5) for y in range(N) for x in range(N)}
    ri = int(math.ceil(r))
    disc = [(dx, dy) for dy in range(-ri, ri + 1) for dx in range(-ri, ri + 1) if dx * dx + dy * dy <= r * r + 0.5]
    grown = {(x + dx, y + dy) for (x, y), v in d.items() if v >= M + r for dx, dy in disc}
    return {p for p in grown if p in d and d[p] >= M - 0.01}


def tile(mask, floor=None, seed=0):
    g = shape(mask)
    img = Image.new('RGBA', (T, T))
    for y in range(T):
        for x in range(T):
            X, Y = x + T, y + T
            if (X, Y) in g:
                edge = any((X + dx, Y + dy) not in g for dx, dy in ((0, -1), (1, 0), (0, 1), (-1, 0)))
                lower = (X, Y + 1) not in g or (X, Y + 2) not in g
                c = (GRASS_DARK if lower else RIM) if edge else GRASS
                if not edge and (x * 7 + y * 13 + seed * 5) % 23 == 0:
                    c = TUFT
            else:
                c = floor.getpixel((x, y)) if floor else FLOOR
            img.putpixel((x, y), c)
    return img


LAYOUTS = {
    # name: (columns, [mask per index], bits the mode looks at, how the index is counted)
    'sides-4x4': (4, [sides_mask(i) for i in range(16)], 85, 'index = n 1 + e 2 + s 4 + w 8'),
    'wang-4x4': (4, [wang_mask(i) for i in range(16)], 170, 'index = ne 1 + se 2 + sw 4 + nw 8'),
    'blob-47': (8, blob_masks(), 255, 'the 47 masks in increasing order (n 1 ne 2 e 4 se 8 s 16 sw 32 w 64 nw 128)'),
}


def picture(name, out):
    cols, masks, used, _ = LAYOUTS[name]
    Z, CW, CH = 4, 104, 104
    rows = (len(masks) + cols - 1) // cols
    img = Image.new('RGBA', (cols * CW + 8, rows * CH + 8), (255, 255, 255, 255))
    dr = ImageDraw.Draw(img)
    try:
        font = ImageFont.truetype('DejaVuSansMono.ttf', 11)
    except OSError:
        font = ImageFont.load_default(size=11)
    for i, m in enumerate(masks):
        x, y = 4 + (i % cols) * CW, 4 + (i // cols) * CH
        img.paste(tile(m).resize((T * Z, T * Z), Image.NEAREST), (x + (CW - T * Z) // 2, y))
        words = letters(m, used).split(' ')
        lines = [' '.join(words[:4]), ' '.join(words[4:])] if len(words) > 4 else [' '.join(words)]
        dr.text((x + 4, y + T * Z + 2), f'{i % cols},{i // cols}', fill=(120, 120, 120), font=font)
        for k, line in enumerate(lines):
            dr.text((x + 28, y + T * Z + 2 + k * 12), line, fill=(20, 20, 20), font=font)
    img.convert('RGB').save(out)


def template(name, out):
    cols, masks, _, _ = LAYOUTS[name]
    rows = (len(masks) + cols - 1) // cols
    sheet = Image.new('RGBA', (cols * T, rows * T))
    for i, m in enumerate(masks):
        sheet.paste(tile(m), ((i % cols) * T, (i // cols) * T))
    sheet.save(out)


def maze():
    """Row 0 of the maze sheet stays; the blob-47 block goes at [0 1], and a
    second full tile (a variant) at [7 6]."""
    path = os.path.join(ROOT, 'examples/games/maze/assets/tiles.png')
    old = Image.open(path).convert('RGBA')
    floor = old.crop((0, 0, T, T))
    sheet = Image.new('RGBA', (8 * T, 7 * T))
    sheet.paste(old.crop((0, 0, 4 * T, T)), (0, 0))
    for i, m in enumerate(blob_masks()):
        sheet.paste(tile(m, floor), ((i % 8) * T, (1 + i // 8) * T))
    sheet.paste(tile(255, floor, seed=3), (7 * T, 6 * T))
    sheet.save(path)


if __name__ == '__main__':
    what = sys.argv[1] if len(sys.argv) > 1 else 'docs'
    if what == 'docs':
        for n in LAYOUTS:
            picture(n, os.path.join(ROOT, f'docs/prelude/terrain-{n}.png'))
    elif what == 'template':
        template(sys.argv[3], sys.argv[2])
    elif what == 'maze':
        maze()
    else:
        sys.exit(__doc__)
