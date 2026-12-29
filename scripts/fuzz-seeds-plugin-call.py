#!/usr/bin/env python3
"""Write the plugin-call fuzz seeds (fuzz/seeds/plugin-call/) and the
wasm-answer ones (fuzz/seeds/wasm-answer/): chains of native plugin calls,
and values in gay-guest-abi bytes (crates/gay-guest-abi encode).

Usage: scripts/fuzz-seeds-plugin-call.py   (from the repository's root)
A plugin-call input is calls one after another: the function's name, a 0
byte, its arguments as one encoded vector. The keyword :$ is the previous
call's answer, :$0 to :$7 that call's (crates/fuzz-cases plugin_call)."""
import os, struct
class Kw(str): pass
def enc(v):
    if v is None: return b'\0'
    if v is False: return b'\1'
    if v is True: return b'\2'
    if isinstance(v, int): return b'\3' + struct.pack('<q', v)
    if isinstance(v, float): return b'\4' + struct.pack('<d', v)
    if isinstance(v, Kw):
        b = v.encode(); return b'\6' + struct.pack('<I', len(b)) + b
    if isinstance(v, str):
        b = v.encode(); return b'\5' + struct.pack('<I', len(b)) + b
    if isinstance(v, (list, tuple)):
        return b'\7' + struct.pack('<I', len(v)) + b''.join(enc(x) for x in v)
    if isinstance(v, dict):
        return b'\x08' + struct.pack('<I', len(v)) + b''.join(enc(k) + enc(x) for k, x in v.items())
    raise TypeError(v)
def calls(*cs):
    return b''.join(n.encode() + b'\0' + enc(list(a)) for n, a in cs)
P = Kw('$'); A = lambda i: Kw('$%d' % i)
CSV = "name,region,pop\nA,north,1200\nB,south,300\nC,north,\n"
ROWS = ["....~", ".##.~", "....."]
UI = {"rows": [1, "fill"], "children": [{"paragraph": "Items: 2 綠茶"},
      {"list": ["a", "b"], "id": "bag", "selected": 0, "symbol": "> ", "block": {"borders": "all", "title": "Bag"}}]}
with open("crates/gay-avg/tests/avgc/zh.ir.json", encoding="utf-8") as f:
    IR = f.read()
seeds = {
 'nav': calls(('nav/grid', [ROWS, [".", "~"], {"cost": {"~": 3}}]), ('nav/path', [A(0), [0, 0], [4, 2]]), ('nav/flow', [A(0), [[4, 2]]]),
              ('nav/move', [A(0), A(2), 1.5, 0.5, 0.25, {"cell": 16}]), ('nav/reach', [A(0), [0, 0], 4]), ('nav/dist', [A(2), [1, 0]]), ('nav/step', [A(2), [0, 0]]), ('nav/set', [A(0), [[2, 0]], None])),
 'nav-cuts': calls(('nav/grid', [ROWS]), ('nav/cuts?', [A(0), [[2, 2]], [[4, 2]], [[0, 0]]]), ('nav/cost', [A(0), [1, 1]])),
 'spatial': calls(('spatial/grid', [[{"x": 1, "y": 2}, {"pos": [5.5, 3]}, [9, 9]], 4]), ('spatial/near', [A(0), 2, 2, 5]), ('spatial/pairs', [A(0), 6]), ('spatial/separate', [A(0), 3, {}])),
 'table': calls(('table/csv', [CSV]), ('table/query', [A(0), {"where": [["pop", ">", 100]], "sort": ["pop", "desc"]}]), ('table/page', [A(0), A(1), 0, 30]),
                ('table/stats', [A(0), "pop", A(1)]), ('table/group', [A(0), A(1), "region", {"value": "pop", "agg": "sum", "limit": 10}]), ('table/hist', [A(0), "pop", A(1), {}]),
                ('table/xy', [A(0), A(1), "pop", "pop"]), ('table/csv-out', [A(0), A(1)])),
 'table-of': calls(('table/of', [[{"a": 1, "b": "x"}, {"a": 2.5}]]), ('table/row', [P, 1]), ('table/column', [A(0), "a"]), ('table/text', [1.25])),
 'synth': calls(('synth/preset', ["laser", 4]), ('synth/mutate', [P, 0.15, 3]), ('synth/sfx', [P]), ('synth/tone', [{"wave": "square", "duty": 0.3, "note": "A4", "secs": 0.2}]),
                ('synth/mix', [[A(2), A(3)]]), ('synth/echo', [P, {}]), ('synth/freq', ["C#5"])),
 'tui': calls(('tui/buffer', [UI, {"cols": 14, "rows": 6}]), ('tui/view', [P]), ('tui/text', [A(0)]),
              ('tui/draw', [UI, {"cols": 14, "rows": 6, "x": 8, "y": 8}]), ('tui/hit', [P, 10, 12]), ('tui/row', [A(3), "bag", 10, 12])),
 'yarn': calls(('yarn/compile', [{"a.yarn": "title: Start\n---\n<<declare $name = \"Ann\">>\nHi {$name}!\n-> Yes\n    <<jump Start>>\n===\n"}]), ('yarn/line', ["Hi {0}!", ["Ann"], "en"]), ('yarn/command', ["wait {0}", [2]]), ('yarn/str', [1.5])),
 'avg': calls(('avg/story', [IR]), ('avg/start', [IR]), ('avg/step', [IR, P, None, {}]), ('avg/step', [IR, P, "advance"])),
 'markdown': calls(('md/parse', ["# Hi\n\n- a\n- [b](c.md)\n"]), ('md/outline', ["# A\n## B\n"]), ('md/plain', ["*x*"]), ('md/html', ["<b>x</b> `y`"]),
                   ('md/page', ["# T\n\ntext", {"raw-html": True}]), ('md/search', [{"a.md": "garden tea", "b.md": "綠茶"}, "tea"]), ('md/words', ["one two"])),
}
answers = {
    'number': b'\0' + enc(1.5),
    'error': b'\1' + enc("bad grid"),
    'map': b'\0' + enc({"cells": [[0, 1], [2, 3]], Kw("k"): None, "ok": True}),
    'nested': b'\0' + enc([[[[["deep"]]]]]),
    'exports': enc(["noise", "hull", "centroid"]),
}
for folder, files in [("fuzz/seeds/plugin-call", seeds), ("fuzz/seeds/wasm-answer", answers)]:
    os.makedirs(folder, exist_ok=True)
    for n, b in files.items():
        with open(os.path.join(folder, n), 'wb') as f:
            f.write(b)
    print(f"{folder}: {len(files)} seeds")
