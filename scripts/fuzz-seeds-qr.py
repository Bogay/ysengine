#!/usr/bin/env python3
"""Write the qr fuzz seeds (fuzz/seeds/qr/): a small picture with a code in it, and codes as bits.

Usage: scripts/fuzz-seeds-qr.py   (from the repository's root, after cargo build --release)
The qr case (crates/fuzz-cases) reads an input as a picture file and as a square of dark and light, a bit
to each, lowest bit first."""
import json, os, struct, subprocess, tempfile, zlib

TEXTS = {"small": ("HELLO 123", "low"), "words": ("Þetta er lítið þorp, 小鎮", "medium"), "digits": ("31415926535897932384626433" * 4, "quartile"), "version-7": ("ABCDEFGH" * 20, "medium")}


def rows(text, level):
    """The code of a text, as the engine makes it."""
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, "code.ys")
        with open(path, "w") as f:
            f.write(f"!ys-0\ndefn config():: {{requires: [qr]}}\ndefn main(): say(join(\"\\n\" get(qr-encode({json.dumps(text, ensure_ascii=False)} \"{level}\") \"rows\")))\n")
        out = subprocess.run(["target/release/gay", "script", path], check=True, capture_output=True, text=True).stdout
    return [r for r in out.split() if set(r) <= {"#", "."}]


def png(code):
    """A grey PNG of the code, two pixels to a square."""
    n = len(code) + 8
    dark = lambda x, y: 0 <= x - 4 < len(code) and 0 <= y - 4 < len(code) and code[y - 4][x - 4] == "#"
    raw = b"".join(b"\0" + bytes(20 if dark(x // 2, y // 2) else 235 for x in range(2 * n)) for y in range(2 * n))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 2 * n, 2 * n, 8, 0, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


os.makedirs("fuzz/seeds/qr", exist_ok=True)
for name, (text, level) in TEXTS.items():
    code = rows(text, level)
    bits = [c == "#" for row in code for c in row]
    # The case takes the largest square that fits the bytes, so none are left over to make it larger.
    data = bytes(sum(b << k for k, b in enumerate(bits[i : i + 8])) for i in range(0, len(bits), 8))
    with open(f"fuzz/seeds/qr/{name}.bits", "wb") as f:
        f.write(data)
    if name == "small":
        with open("fuzz/seeds/qr/small.png", "wb") as f:
            f.write(png(code))
