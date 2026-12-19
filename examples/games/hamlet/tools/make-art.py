#!/usr/bin/env python3
"""Draws hamlet's art: assets/iso.png (32 x 32 isometric tiles) and
assets/folk.png (a tree and the walker), with atlas files naming them.
Run from anywhere: python3 tools/make-art.py (needs Pillow)."""
import json
import os
from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "assets")


def diamond(d, ox, oy, w, h, fill, edge=None):
    pts = [(ox + w / 2, oy), (ox + w - 1, oy + h / 2), (ox + w / 2, oy + h - 1), (ox, oy + h / 2)]
    d.polygon(pts, fill=fill, outline=edge)


def shade(c, k):
    return tuple(max(0, min(255, int(v * k))) for v in c[:3]) + (255,)


def block(d, ox, top, colour):
    """A 32-wide cube whose top diamond starts at y=top and whose foot
    diamond fills the tile's bottom 16 px."""
    w, h = 32, 16
    bottom = 31
    # Left and right faces.
    d.polygon([(ox, top + h / 2), (ox + w / 2, top + h - 1), (ox + w / 2, bottom), (ox, bottom - h / 2)], fill=shade(colour, 0.7))
    d.polygon([(ox + w / 2, top + h - 1), (ox + w - 1, top + h / 2), (ox + w - 1, bottom - h / 2), (ox + w / 2, bottom)], fill=shade(colour, 0.5))
    diamond(d, ox, top, w, h, shade(colour, 1.0), shade(colour, 0.85))


def tiles():
    img = Image.new("RGBA", (128, 32), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    regions = {}
    # grass, path, water: flat diamonds at the bottom of the tile.
    for i, (name, colour, edge) in enumerate([
        ("grass", (96, 160, 72), (80, 138, 60)),
        ("path", (196, 168, 112), (170, 144, 94)),
        ("water", (64, 120, 196), (90, 150, 220)),
    ]):
        diamond(d, i * 32, 16, 32, 16, colour + (255,), edge + (255,))
        regions[name] = [i * 32, 0, 32, 32]
    # stone: a block standing up out of its diamond.
    block(d, 96, 0, (150, 150, 160))
    regions["stone"] = [96, 0, 32, 32]
    img.save(os.path.join(ASSETS, "iso.png"))
    with open(os.path.join(ASSETS, "iso.atlas.json"), "w") as f:
        json.dump({"regions": regions}, f, indent=1)
        f.write("\n")


def folk():
    img = Image.new("RGBA", (48, 48), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # tree: 32 x 48, trunk at the bottom middle.
    d.ellipse([10, 40, 22, 46], fill=(0, 0, 0, 70))
    d.rectangle([14, 30, 17, 43], fill=(110, 72, 40, 255))
    d.ellipse([3, 4, 28, 34], fill=(46, 112, 58, 255), outline=(30, 84, 44, 255))
    d.ellipse([9, 8, 20, 18], fill=(70, 142, 76, 255))
    # walker: 16 x 24 at x 32, feet at the bottom middle.
    d.ellipse([34, 41, 45, 46], fill=(0, 0, 0, 80))
    d.rectangle([36, 30, 43, 43], fill=(190, 70, 70, 255))
    d.ellipse([35, 22, 44, 31], fill=(240, 205, 170, 255))
    d.rectangle([36, 22, 43, 24], fill=(90, 60, 30, 255))
    img.save(os.path.join(ASSETS, "folk.png"))
    with open(os.path.join(ASSETS, "folk.atlas.json"), "w") as f:
        json.dump({"regions": {
            "tree": {"rect": [0, 0, 32, 48], "pivot": [0.5, 0.92]},
            "walker": {"rect": [32, 20, 16, 28], "pivot": [0.5, 0.93]},
        }}, f, indent=1)
        f.write("\n")


if __name__ == "__main__":
    tiles()
    folk()
