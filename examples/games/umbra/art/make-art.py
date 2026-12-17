#!/usr/bin/env python3
"""Draw examples/games/umbra's tile sheet (run from the repo root):

    python3 examples/games/umbra/art/make-art.py

assets/tiles.png is two 32 x 32 tiles: 0 a flagstone floor, 1 a brick wall.
"""

import os
import random

from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "assets", "tiles.png")
rng = random.Random(11)

img = Image.new("RGB", (64, 32))
d = ImageDraw.Draw(img)

# Floor: four flagstones with dark joints and a little speckle.
d.rectangle([0, 0, 31, 31], fill=(58, 52, 50))
for x0, y0 in [(0, 0), (16, 0), (0, 16), (16, 16)]:
    g = rng.randint(-6, 6)
    d.rectangle([x0 + 1, y0 + 1, x0 + 14, y0 + 14], fill=(150 + g, 138 + g, 120 + g))
for _ in range(60):
    x, y = rng.randrange(32), rng.randrange(32)
    v = rng.randint(110, 170)
    d.point((x, y), fill=(v, v - 10, v - 24))

# Wall: three rows of bricks, offset every other row.
d.rectangle([32, 0, 63, 31], fill=(40, 30, 34))
for row in range(3):
    y0 = row * 11
    off = 0 if row % 2 == 0 else -8
    for col in range(-1, 3):
        x0 = 32 + off + col * 16
        g = rng.randint(-10, 10)
        box = [max(x0 + 1, 32), y0 + 1, min(x0 + 15, 63), min(y0 + 9, 31)]
        if box[0] < box[2]:
            d.rectangle(box, fill=(132 + g, 70 + g // 2, 58 + g // 2))

img.save(OUT)
