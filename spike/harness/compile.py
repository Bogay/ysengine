"""Front end for the spike: YS -> Clojure text with upstream YS (libys).

  python3 compile.py prelude OUT.clj            # src/prelude/*.ys
  python3 compile.py game GAME_DIR OUT.clj [N=1000]  # src/*.ys + main.ys + driver
The Rust compiler takes it from there. A Rust YS front end replaces this
step in the real build (see the design doc).
"""
import ctypes, json, sys, glob, os, time
ROOT = "/home/user/ysengine"
lib = ctypes.CDLL(ROOT + "/lib/libys.so.0.3.7")
lib.load_ys_to_json.restype = ctypes.c_void_p
lib.load_ys_to_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
iso = ctypes.c_void_p(); th = ctypes.c_void_p()
assert lib.graal_create_isolate(None, ctypes.byref(iso), ctypes.byref(th)) == 0
libc = ctypes.CDLL(None)
def ev(src):
    p = lib.load_ys_to_json(th, src.encode())
    s = ctypes.string_at(p).decode(); libc.free(ctypes.c_void_p(p))
    r = json.loads(s)
    if "error" in r: raise RuntimeError(r["error"].get("cause"))
    return r.get("data")
def comp(src):
    return ev("!ys-0\n=>: !clj |2\n  (yamlscript.compiler/compile %s)\n" % json.dumps(src))
def body(text):
    return text.replace("!ys-0\n", "", 1) if text.startswith("!ys-0\n") else text
t = time.perf_counter()
if sys.argv[1] == "prelude":
    src = "".join(body(open(f).read()).rstrip("\n") + "\n" for f in sorted(glob.glob(ROOT + "/src/prelude/*.ys")))
    out = sys.argv[2]
else:
    d = sys.argv[2]; out = sys.argv[3]
    files = sorted(glob.glob(d + "/src/*.ys")) + [d + "/main.ys"]
    src = "engine-plugins =:: []\n" + "".join(body(open(f).read()).rstrip("\n") + "\n" for f in files)
    src += open(ROOT + "/src/driver.ys").read()
    if len(sys.argv) > 4:
        import re
        src = re.sub(r"^N =: \d+", "N =: " + sys.argv[4], src, flags=re.M)
open(out, "w").write(comp("!ys-0\n" + src + "=>: nil\n"))
print("%s: %.0f ms" % (out, (time.perf_counter() - t) * 1000), file=sys.stderr)
