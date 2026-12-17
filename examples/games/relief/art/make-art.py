#!/usr/bin/env python3
"""Draw examples/games/relief's images and their normal maps (run from the repo root):

    python3 examples/games/relief/art/make-art.py

Each image is drawn with a height map beside it, and scripts/normal-map.py's
`normals` turns that into the image's normal map (assets/<name>-n.png).
"""

import importlib.util
import os

import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "assets")
spec = importlib.util.spec_from_file_location("normal_map", os.path.join(HERE, "..", "..", "..", "scripts", "normal-map.py"))
nm = importlib.util.module_from_spec(spec)
spec.loader.exec_module(nm)
rng = np.random.default_rng(7)


def blur(a, n=1):
    for _ in range(n):
        p = np.pad(a, 1, mode="edge")
        a = (p[:-2, 1:-1] + p[2:, 1:-1] + p[1:-1, :-2] + p[1:-1, 2:] + 4 * a) / 8
    return a


def save(name, rgb, alpha, height, strength):
    img = np.dstack([np.clip(rgb, 0, 255), alpha * 255]).round().astype(np.uint8)
    Image.fromarray(img, "RGBA").save(os.path.join(ASSETS, f"{name}.png"))
    n = nm.normals(height, strength)
    n[alpha < 0.5] = (128, 128, 255)
    Image.fromarray(n, "RGB").save(os.path.join(ASSETS, f"{name}-n.png"))


def bricks():
    """Two 32x32 tiles side by side: plain bricks, and bricks with a crack."""
    T = 32
    h = np.zeros((T, 2 * T))
    rgb = np.zeros((T, 2 * T, 3))
    for t in range(2):
        for row in range(2):
            y0 = row * 16
            shift = 0 if row == 0 else 8
            for b in range(-1, 2):
                x0 = t * T + shift + b * 16
                for y in range(y0 + 1, y0 + 15):
                    for x in range(max(x0 + 1, t * T), min(x0 + 15, t * T + T)):
                        # Bricks are raised with rounded edges; mortar is low.
                        e = min(y - y0 - 1, y0 + 14 - y, x - x0 - 1, x0 + 14 - x)
                        h[y, x] = 0.55 + 0.45 * min(e, 3) / 3
        tone = rng.uniform(0.85, 1.1, size=(T, T))
        rgb[:, t * T:(t + 1) * T] = np.array([150, 82, 60]) * tone[..., None]
    h += blur(rng.normal(0, 0.06, size=h.shape), 1)
    mortar = h < 0.5
    rgb[mortar] = (96, 90, 84)
    # The second tile's crack: a jagged groove across a brick.
    x, y = T + 4, 20
    while x < 2 * T - 4:
        h[y, x] = h[y, x + 1] = 0.25
        rgb[y, x] = rgb[y, x + 1] = (70, 40, 32)
        x += 1
        y = int(np.clip(y + rng.integers(-1, 2), 17, 29))
    save("bricks", rgb, np.ones(h.shape), blur(h, 1), 3.0)


def shield():
    """A round shield: a rim, a domed face, a boss, rivets and a raised arrow
    pointing right (so a flipped shield's arrow points left)."""
    S = 64
    yy, xx = np.mgrid[0:S, 0:S] + 0.5
    cx = cy = S / 2
    r = np.hypot(xx - cx, yy - cy)
    alpha = (r < 30).astype(float)
    dome = np.sqrt(np.clip(1 - (r / 34) ** 2, 0, 1)) * 0.35
    h = dome.copy()
    rgb = np.zeros((S, S, 3))
    rgb[:] = (46, 86, 160)
    rim = (r > 25.5) & (r < 30)
    h[rim] += 0.25 * np.sin((r[rim] - 25.5) / 4.5 * np.pi)
    rgb[rim] = (176, 180, 190)
    # The arrow: a shaft from the left and a head on the right.
    shaft = (np.abs(yy - cy) < 2.5) & (xx > 12) & (xx < 38)
    head = (xx >= 36) & (xx < 50) & (np.abs(yy - cy) < (50 - xx) * 0.75)
    arrow = shaft | head
    h[arrow] += 0.3
    rgb[arrow] = (222, 184, 74)
    for a in np.linspace(0, 2 * np.pi, 8, endpoint=False):
        rx, ry = cx + 27.7 * np.cos(a), cy + 27.7 * np.sin(a)
        d = np.hypot(xx - rx, yy - ry)
        h += 0.2 * np.sqrt(np.clip(1 - (d / 1.8) ** 2, 0, 1))
        rgb[d < 1.8] = (220, 220, 228)
    h = blur(h, 1)
    save("shield", rgb, alpha, h, 6.0)


if __name__ == "__main__":
    os.makedirs(ASSETS, exist_ok=True)
    bricks()
    shield()
