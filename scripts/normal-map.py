#!/usr/bin/env python3
"""Make a normal map for 2D lights from a height map (docs/drawing.md, "Normal maps").

    scripts/normal-map.py HEIGHT.png OUT.png [--strength 2] [--alpha FROM.png]

HEIGHT.png is a grey image laid out like the sprite: white is high, black is
low (colour images use their brightness). OUT.png is OpenGL style, as the
engine reads it: red points right, green up, blue out of the screen. Where
the sprite is see-through (--alpha, or HEIGHT.png's own alpha) the normal
is flat; the map itself is opaque. --strength scales how steep the slopes are.

Needs Pillow and NumPy (pip install pillow numpy). Tools such as Laigter or
SpriteIlluminator make normal maps from a sprite directly; export OpenGL
style (Y+), or flip the green channel.
"""

import argparse
import sys

try:
    import numpy as np
    from PIL import Image
except ImportError:
    sys.exit("normal-map.py needs Pillow and NumPy: pip install pillow numpy")


def normals(height, strength=2.0):
    """An RGB normal map (uint8, H x W x 3) for a height map (floats 0..1)."""
    h = np.pad(height, 1, mode="edge")
    dx = (h[1:-1, 2:] - h[1:-1, :-2]) / 2.0
    dy = (h[2:, 1:-1] - h[:-2, 1:-1]) / 2.0
    # The surface's normal in image space (x right, y down) is
    # (-dh/dx, -dh/dy, 1); green points up, so it stores +dh/dy.
    n = np.stack([-dx * strength, dy * strength, np.ones_like(height)], axis=-1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    return np.round((n * 0.5 + 0.5) * 255).astype(np.uint8)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("height")
    ap.add_argument("out")
    ap.add_argument("--strength", type=float, default=2.0, help="how steep the slopes are (default 2)")
    ap.add_argument("--alpha", help="copy the see-through parts from this image (the sprite)")
    a = ap.parse_args()
    img = Image.open(a.height).convert("RGBA")
    rgba = np.asarray(img, dtype=np.float32) / 255.0
    height = rgba[..., :3].mean(axis=-1)
    alpha = rgba[..., 3]
    if a.alpha:
        alpha = np.asarray(Image.open(a.alpha).convert("RGBA").resize(img.size), dtype=np.float32)[..., 3] / 255.0
    rgb = normals(height, a.strength)
    rgb[alpha < 0.5] = (128, 128, 255)
    Image.fromarray(rgb, "RGB").save(a.out)


if __name__ == "__main__":
    main()
