"""Write a deterministic input script (one engine input JSON per line) and env.json."""
import json, sys
n = int(sys.argv[1]) if len(sys.argv) > 1 else 3000
out = sys.argv[2] if len(sys.argv) > 2 else "inputs.jsonl"
seed = 12345
def rnd():
    global seed
    seed = (seed * 1103515245 + 12345) % 2147483648
    return seed / 2147483648.0
held = set()
lines = []
for t in range(n):
    pressed = {}
    released = {}
    if t % 90 == 30:
        pressed["space"] = True
    if t % 20 == 0:
        new = set()
        r = rnd()
        if r < 0.35: new.add("up")
        elif r < 0.7: new.add("down")
        for k in held - new: released[k] = True
        for k in new - held: pressed[k] = True
        held = new
    keys = {k: True for k in held}
    if "space" in pressed: keys["space"] = True
    lines.append(json.dumps({
        "dt": 1/60, "tick": t,
        "keys": keys, "pressed": pressed, "released": released, "repeated": {},
        "mouse": {"x": 400, "y": 300, "down": False, "pressed": False, "released": False, "wheel": 0, "wheel-x": 0},
        "text": "", "pads": [], "touches": [],
    }, separators=(",", ":")))
open(out, "w").write("\n".join(lines) + "\n")
env = {"seed": 42, "engine": "0.1.0", "width": 800, "height": 600, "saves": {}, "data": {},
       "scenes": {}, "prefabs": {}, "animations": {}, "tilesets": {}, "input": {}}
open("env.json", "w").write(json.dumps(env))
