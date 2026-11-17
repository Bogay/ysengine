"""Reference run on libys: same .clj files, same env and inputs, one state hash per tick.

  python3 libys_ref.py PRELUDE.clj GAME.clj env.json inputs.jsonl out-hashes.txt [every]
"""
import ctypes, json, sys, time, hashlib, os
LIB = "/home/user/ysengine/lib/libys.so.0.3.7"
lib = ctypes.CDLL(LIB)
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
def clj(code):
    body = "\n".join("  " + l for l in code.splitlines())
    return ev("!ys-0\n=>: !clj |\n" + body + "\n")
prelude, game, envf, inputs, out = sys.argv[1:6]
every = int(sys.argv[6]) if len(sys.argv) > 6 else 1
ev("!ys-0\n=>: !clj |\n  (do (alter-var-root (var clojure.core/chunked-seq?) (constantly (fn [s] false))) nil)\n")
t = time.perf_counter()
clj("(do " + open(prelude).read() + " nil)")
clj("(do " + open(game).read() + " nil)")
load_s = time.perf_counter() - t
clj(r'''(do (defn spike-canon [x]
  (cond (map? x) (str "{" (apply str (map (fn [[k v]] (str k " " (spike-canon v) ",")) (sort-by first (map (fn [[k v]] [(spike-canon k) v]) x)))) "}")
        (set? x) (str "#{" (apply str (map (fn [s] (str s ",")) (sort (map spike-canon x)))) "}")
        (or (vector? x) (seq? x)) (str "[" (apply str (map (fn [e] (str (spike-canon e) ",")) x)) "]")
        (fn? x) "#fn"
        :else (pr-str x))) nil)''')
def h(s): return hashlib.sha256(s.encode()).hexdigest()[:16]
env = open(envf).read()
ev("!ys-0\n=>: !clj |\n  (do (engine-start (ys.v0.json/load %s)) nil)\n" % json.dumps(env))
hashes = ["0 " + h(clj("(spike-canon (engine-get-state))"))]
times = []
for i, line in enumerate(open(inputs)):
    line = line.strip()
    if not line: continue
    t = time.perf_counter()
    if every == 0:  # benchmark: the engine's own call, JSON out
        ev("!ys-0\n=>: !clj |\n  (let [engine-input (ys.v0.json/load %s)] (engine-tick engine-input))\n" % json.dumps(line))
        times.append((time.perf_counter() - t) * 1000)
        continue
    tick_out = clj("(let [engine-input (ys.v0.json/load %s)] (spike-canon (engine-tick engine-input)))" % json.dumps(line))
    times.append((time.perf_counter() - t) * 1000)
    if os.environ.get("DUMP_TICK") == str(i + 1):
        print(tick_out)
    if (i + 1) % every == 0:
        hashes.append("%d %s %s" % (i + 1, h(clj("(spike-canon (engine-get-state))")), h(tick_out)))
open(out, "w").write("\n".join(hashes) + "\n")
times.sort()
print("libys: load %.0f ms; %d ticks, median %.3f ms, p90 %.3f ms" % (load_s * 1000, len(times), times[len(times)//2], times[len(times)*9//10]), file=sys.stderr)
if len(sys.argv) > 7:
    print(clj("(spike-canon (engine-get-state))"))
