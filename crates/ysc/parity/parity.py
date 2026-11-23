#!/usr/bin/env python3
"""Parity runs: the same YS on libys (upstream, the reference) and on ysc.

Run it through scripts/parity.sh, which builds both binaries first.

  parity.py [--games a,b] [--ticks N] [--no-games] [--no-tests] [--out DIR]

For each game in games/, the editor and crates/ysc/parity/games/:
  1. `gay-engine dump <game>` gives the YS programs the engine loads (prelude,
     the game with the driver), init's env and the font metrics.
  2. libys compiles the YS to Clojure (yamlscript.compiler/compile). Until
     ysc has its own front end, both runtimes run this same Clojure.
  3. A scripted input (keys, mouse moves, clicks, wheel, typing) runs N
     ticks on both. Each tick both write a hash of the canonical state and of
     the tick's {fx view}; the first tick that differs is reported.
Then every test file (src/prelude/tests/*.ys and games/*/tests/*.ys) runs on
both, and the check(...) results must match (and be empty on ysc).

Each libys run is its own process: libys shares one namespace per process.
"""
import argparse, codecs, ctypes, glob, hashlib, json, os, re, subprocess, sys, time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
ENGINE = os.path.join(ROOT, "target/release/gay-engine")
YSC = os.path.join(ROOT, "target/release/ysc")
HERE = os.path.abspath(__file__)


# ---------------------------------------------------------------- libys

codecs.register_error("latin1-fallback", lambda e: (e.object[e.start:e.end].decode("latin-1"), e.end))


class LibYS:
    def __init__(self):
        path = os.environ.get("YS_LIBYS") or sorted(glob.glob(os.path.join(ROOT, "lib/libys.so*")))[-1]
        self.lib = ctypes.CDLL(path)
        self.lib.load_ys_to_json.restype = ctypes.c_void_p
        self.lib.load_ys_to_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        iso = ctypes.c_void_p()
        self.th = ctypes.c_void_p()
        assert self.lib.graal_create_isolate(None, ctypes.byref(iso), ctypes.byref(self.th)) == 0
        self.libc = ctypes.CDLL(None)

    def ev(self, src):
        p = self.lib.load_ys_to_json(self.th, src.encode())
        # libys sometimes prints a non-ASCII character below U+0100 inside a
        # printed string as one Latin-1 byte ("Espa\xf1ol"); read such bytes as
        # Latin-1 and the rest as UTF-8.
        s = ctypes.string_at(p).decode("utf-8", "latin1-fallback")
        self.libc.free(ctypes.c_void_p(p))
        r = json.loads(s)
        if "error" in r:
            raise RuntimeError(r["error"].get("cause") or r["error"])
        return r.get("data")

    def clj(self, code):
        body = "\n".join("  " + l for l in code.splitlines())
        return self.ev("!ys-0\n=>: !clj |\n" + body + "\n")

    def compile(self, ys):
        return self.ev("!ys-0\n=>: !clj |2\n  (yamlscript.compiler/compile %s)\n" % json.dumps(ys))


CANON = r'''(do (defn parity-canon [x]
  (cond (map? x) (str "{" (apply str (map (fn [[k v]] (str k " " (parity-canon v) ",")) (sort-by first (map (fn [[k v]] [(parity-canon k) v]) x)))) "}")
        (set? x) (str "#{" (apply str (map (fn [s] (str s ",")) (sort (map parity-canon x)))) "}")
        (or (vector? x) (seq? x)) (str "[" (apply str (map (fn [e] (str (parity-canon e) ",")) x)) "]")
        (fn? x) "#fn"
        :else (pr-str x))) nil)'''


def sha(s):
    return hashlib.sha256(s.encode()).hexdigest()[:16]


def ref_main(argv):
    """The libys side of one run (in its own process): parity.py ref run|eval FILES... [opts]"""
    mode = argv[0]
    files, opts, i = [], {}, 1
    while i < len(argv):
        if argv[i].startswith("--"):
            opts[argv[i]] = argv[i + 1]
            i += 2
        else:
            files.append(argv[i])
            i += 1
    ys = LibYS()
    # As in the spike: no chunked seqs, so lazy seqs realize one at a time.
    ys.ev("!ys-0\n=>: !clj |\n  (do (alter-var-root (var clojure.core/chunked-seq?) (constantly (fn [s] false))) nil)\n")
    t = time.perf_counter()
    last = None
    for f in files:
        text = open(f).read()
        if mode == "eval" and f == files[-1]:
            last = ys.clj(text)
        else:
            ys.clj("(do " + text + "\nnil)")
    load_ms = (time.perf_counter() - t) * 1000
    if mode == "eval":
        print(json.dumps(last))
        return
    ys.clj(CANON)
    env = open(opts["--env"]).read()
    ys.ev("!ys-0\n=>: !clj |\n  (do (def engine-env (ys.v0.json/load %s)) (engine-start engine-env) nil)\n" % json.dumps(env))
    hashes = ["0 " + sha(ys.clj("(parity-canon (engine-get-state))"))]
    outs = []
    times = []
    for n, line in enumerate(open(opts["--inputs"])):
        line = line.strip()
        if not line:
            continue
        t = time.perf_counter()
        out = ys.clj("(let [engine-input (ys.v0.json/load %s)] (parity-canon (engine-tick engine-input)))" % json.dumps(line))
        times.append((time.perf_counter() - t) * 1000)
        if os.environ.get("DUMP_TICK") == str(n + 1):
            print(out)
        hashes.append("%d %s %s" % (n + 1, sha(ys.clj("(parity-canon (engine-get-state))")), sha(out)))
        outs.append(out)
    open(opts["--hashes"], "w").write("\n".join(hashes) + "\n")
    if "--outs" in opts:
        open(opts["--outs"], "w").write("\n".join(outs) + "\n")
    times.sort()
    med = times[len(times) // 2] if times else 0
    print("libys: load %.0f ms; %d ticks, median %.3f ms" % (load_ms, len(times), med), file=sys.stderr)


# ---------------------------------------------------------------- inputs

KEYS = ["left", "right", "up", "down", "space", "enter", "z", "x", "a", "d", "w", "s", "escape", "tab", "backspace"]


def make_inputs(n, width, height, dt, seed=12345):
    """A deterministic input script: keys held and tapped, the mouse
    wandering with presses, double clicks, drags and wheel turns, some typing."""
    state = [seed]

    def rnd():
        state[0] = (state[0] * 1103515245 + 12345) % 2147483648
        return state[0] / 2147483648.0

    held, mouse_down = set(), False
    mx, my = width / 2, height / 2
    tx, ty = mx, my
    out = []
    for t in range(n):
        pressed, released, repeated = set(), set(), set()
        if t % 15 == 0:
            new = set(k for k in KEYS[:4] if rnd() < 0.3)
            if rnd() < 0.1:
                new.add(KEYS[4 + int(rnd() * (len(KEYS) - 4))])
            released |= held - new
            pressed |= new - held
            held = new
        if t % 45 == 20:
            tx, ty = int(rnd() * width), int(rnd() * height)
        mx += (tx - mx) * 0.25
        my += (ty - my) * 0.25
        mpressed = mreleased = False
        clicks = 0
        if t % 37 == 5 and not mouse_down:
            mouse_down, mpressed, clicks = True, True, (2 if t % 111 == 5 else 1)
        elif mouse_down and t % 37 == (12 if t % 74 < 37 else 6):
            mouse_down, mreleased = False, True
        keys = set(held)
        if mouse_down:
            keys.add("mouse-left")
        if mpressed:
            pressed.add("mouse-left")
        if mreleased:
            released.add("mouse-left")
        wheel = (1.0 if rnd() < 0.5 else -1.0) if t % 53 == 30 else 0.0
        text = "ab" if t % 97 == 60 else ""
        for k in held:
            if t % 15 == 10:
                repeated.add(k)
        out.append(json.dumps({
            "dt": dt, "tick": t,
            "keys": {k: True for k in sorted(keys)},
            "pressed": {k: True for k in sorted(pressed)},
            "released": {k: True for k in sorted(released)},
            "repeated": {k: True for k in sorted(repeated)},
            "mouse": {"x": round(mx, 2), "y": round(my, 2), "down": mouse_down, "pressed": mpressed,
                      "released": mreleased, "wheel": wheel, "wheel-x": 0.0, "clicks": clicks},
            "text": text, "pads": [], "touches": [],
        }, separators=(",", ":")))
    return "\n".join(out) + "\n"


# ---------------------------------------------------------------- driver

def strip_header(text):
    """The engine's strip_header: drop a leading `!ys...` line."""
    t = text.lstrip("﻿")
    first, _, rest = t.partition("\n")
    return rest if first.strip().startswith("!ys") else t


FLOAT = re.compile(r"-?\d+\.\d+(?:[eE][-+]?\d+)?|-?\d+[eE][-+]?\d+")


def loose_equal(a, b):
    """Equal but for floats that differ in their last bits (relative 1e-12):
    what clojure.math's sin, cos, exp ... give on Go's math vs Rust's libm.
    Games keep those out of the state (the prelude's det-* functions)."""
    if FLOAT.sub("F", a) != FLOAT.sub("F", b):
        return False
    for x, y in zip(FLOAT.findall(a), FLOAT.findall(b)):
        x, y = float(x), float(y)
        if x != y and abs(x - y) > 1e-12 * max(abs(x), abs(y)):
            return False
    return True


def compare(ref_h, ysc_h, ref_o, ysc_o):
    """None when identical; else (ok, message). The state must match on
    every tick; {fx view} may differ only by float noise (loose_equal)."""
    la, lb = open(ref_h).read().splitlines(), open(ysc_h).read().splitlines()
    oa, ob = open(ref_o).read().splitlines(), open(ysc_o).read().splitlines()
    noisy = 0
    for x, y in zip(la, lb):
        if x == y:
            continue
        xs, ys_ = x.split(), y.split()
        if xs[1] != ys_[1]:
            return False, "tick %s: state differs" % xs[0]
        t = int(xs[0])
        if not loose_equal(oa[t - 1], ob[t - 1]):
            return False, "tick %s: view/fx differs" % xs[0]
        noisy += 1
    if len(la) != len(lb):
        return False, "different tick counts (%d vs %d)" % (len(la), len(lb))
    if noisy:
        return True, "view floats differ in the last bits on %d ticks (sin/cos/exp...: Go math vs libm)" % noisy
    return None


def limit_memory():
    """A ysc run gets at most 3 GB, so a runaway (an infinite seq realized)
    fails alone instead of taking the machine down. (Not libys: its runtime
    reserves far more address space than it uses.)"""
    import resource
    resource.setrlimit(resource.RLIMIT_AS, (3 << 30, 3 << 30))


def run(cmd, timeout=900):
    try:
        limit = limit_memory if cmd[0] == YSC else None
        return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, preexec_fn=limit)
    except subprocess.TimeoutExpired:
        return subprocess.CompletedProcess(cmd, 1, "", "timed out after %d s" % timeout)


class Parity:
    def __init__(self, out):
        self.out = out
        self.ys = LibYS()
        self.compiled = {}
        self.results = []
        self.jobs = []

    def comp(self, name, ys_text):
        path = os.path.join(self.out, name.replace("/", "--") + ".clj")
        if ys_text not in self.compiled:
            self.compiled[ys_text] = self.ys.compile(ys_text)
        open(path, "w").write(self.compiled[ys_text])
        return path

    def report(self, ok, name, msg):
        return (ok, name, msg)

    def later(self, fn):
        """Queue a run (subprocesses only) for the thread pool."""
        self.jobs.append(fn)

    def run_jobs(self, workers):
        from concurrent.futures import ThreadPoolExecutor
        with ThreadPoolExecutor(max_workers=workers) as pool:
            for r in pool.map(lambda f: f(), self.jobs):
                if r:
                    self.results.append(r)
                    print("%-5s %-36s %s" % r, flush=True)
        self.jobs = []

    def dump(self, game_dir):
        r = run([ENGINE, "dump", game_dir])
        if r.returncode != 0:
            raise RuntimeError(r.stderr.strip().splitlines()[-1] if r.stderr.strip() else "dump failed")
        return json.loads(r.stdout)

    def game_files(self, label, d):
        """Compile the prelude and the game (plus font metrics and string tables) to Clojure."""
        files = [self.comp("prelude", d["prelude"]), self.comp(label + ".game", d["source"])]
        if d.get("fonts"):
            files.append(self.comp(label + ".fonts", "!ys-0\nengine-fonts =:: %s\n=>: nil\n" % json.dumps(d["fonts"])))
        if d.get("lang", {}).get("files"):
            # lang/*.yaml, handed to the prelude as the engine does (src/game.rs apply_lang).
            files.append(self.comp(label + ".lang", "!ys-0\nengine-lang-in =:: %s\nengine-lang =: lang-impl-load(engine-lang-in)\n=>: nil\n" % json.dumps(d["lang"])))
        return files

    def game(self, game_dir, ticks):
        label = os.path.basename(game_dir.rstrip("/"))
        try:
            d = self.dump(game_dir)
            files = self.game_files(label, d)
        except Exception as e:
            return self.later(lambda: self.report("SKIP", label, "load: %s" % str(e).splitlines()[0][:120]))
        json.dump([os.path.basename(f) for f in files], open(os.path.join(self.out, label + ".files.json"), "w"))
        env = os.path.join(self.out, label + ".env.json")
        json.dump(d["env"], open(env, "w"))
        rate = d.get("tick_rate") or 60
        inputs = os.path.join(self.out, label + ".inputs.jsonl")
        open(inputs, "w").write(make_inputs(ticks, d["env"].get("width", 800), d["env"].get("height", 600), 1 / rate))
        ref_h, ysc_h, ref_o, ysc_o = [os.path.join(self.out, "%s.%s.txt" % (label, k))
                                      for k in ("libys", "ysc", "libys-out", "ysc-out")]
        opts = ["--env", env, "--inputs", inputs]
        self.later(lambda: self.game_run(label, ticks, files, opts, ref_h, ysc_h, ref_o, ysc_o))

    def game_run(self, label, ticks, files, opts, ref_h, ysc_h, ref_o, ysc_o):
        r1 = run([sys.executable, HERE, "ref", "run"] + files + opts + ["--hashes", ref_h, "--outs", ref_o])
        r2 = run([YSC, "run"] + files + opts + ["--hashes", ysc_h, "--outs", ysc_o, "--quiet"])
        if r1.returncode != 0:
            return self.report("SKIP", label, "libys failed: %s" % last_line(r1.stderr))
        if r2.returncode != 0:
            return self.report("FAIL", label, "ysc failed: %s" % last_line(r2.stderr, 300))
        diff = compare(ref_h, ysc_h, ref_o, ysc_o)
        speed = "libys %s / ysc %s" % (timing(r1.stderr), timing(r2.stderr))
        if diff and not diff[0]:
            return self.report("FAIL", label, "%s (%s)" % (diff[1], speed))
        if diff:
            return self.report("ok", label, "%d ticks, state identical; %s (median tick: %s)" % (ticks, diff[1], speed))
        return self.report("ok", label, "%d ticks identical (median tick: %s)" % (ticks, speed))

    def test_file(self, label, files, prefix_ys, test_path):
        body = open(test_path).read()
        rest = strip_header(body)
        blank = "\n" if len(rest) < len(body) else ""
        test_clj = self.comp(label, "!ys-0\n" + prefix_ys + blank + rest + "\n")
        self.later(lambda: self.test_run(label, files + [test_clj]))

    def test_run(self, label, files):
        r1 = run([sys.executable, HERE, "ref", "eval"] + files)
        r2 = run([YSC, "eval"] + files)
        if r1.returncode != 0:
            return self.report("SKIP", label, "libys failed: %s" % last_line(r1.stderr))
        if r2.returncode != 0:
            return self.report("FAIL", label, "ysc failed: %s" % last_line(r2.stderr, 300))
        a, b = json.loads(r1.stdout), json.loads(r2.stdout)
        if a != b:
            return self.report("FAIL", label, "results differ: libys %s / ysc %s" % (short(a), short(b)))
        if b:
            return self.report("FAIL", label, "both fail the same way: %s" % short(b))
        return self.report("ok", label, "same result (passes)")

    def prelude_tests(self):
        d = self.dump(os.path.join(ROOT, "games/hello"))
        prelude = self.comp("prelude", d["prelude"])
        for t in sorted(glob.glob(os.path.join(ROOT, "src/prelude/tests/*.ys"))):
            name = os.path.basename(t)
            self.test_file("prelude-tests/" + name[:-3], [prelude], strip_header(d["test_assert"]) + "\n", t)

    def game_tests(self, game_dir):
        label = os.path.basename(game_dir.rstrip("/"))
        tests = sorted(glob.glob(os.path.join(game_dir, "tests/*.ys")))
        if not tests:
            return
        try:
            d = self.dump(game_dir)
            files = self.game_files(label, d)
        except Exception as e:
            return self.later(lambda: self.report("SKIP", label + "/tests", "load: %s" % str(e).splitlines()[0][:120]))
        rate = d.get("tick_rate") or 60
        dt = 0.0 if rate == 0 else 1 / rate
        start = self.comp(label + ".start", "!ys-0\nengine-env =:: %s\n=>: engine-start(engine-env)\n" % json.dumps(d["env"]))
        prefix = "engine-test-dt =: %s\n%s\n%s\n" % (json.dumps(dt), strip_header(d["test_assert"]), strip_header(d["test_game"]))
        for t in tests:
            self.test_file("%s/tests/%s" % (label, os.path.basename(t)[:-3]), files + [start], prefix, t)


def last_line(s, n=160):
    """An error's message and where it happened (the first two lines)."""
    lines = [l.strip() for l in s.strip().splitlines() if l.strip()]
    msg = [l for l in lines if not l.startswith("WARNING:")][:2] or ["?"]
    return " | ".join(msg)[:n]


def short(v, n=160):
    s = json.dumps(v)
    return s if len(s) <= n else s[:n] + "..."


def timing(stderr):
    for l in stderr.splitlines():
        if "median" in l:
            return l.split("median ")[1].split(" ms")[0] + " ms"
    return "?"


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "ref":
        return ref_main(sys.argv[2:])
    ap = argparse.ArgumentParser()
    ap.add_argument("--games", help="comma-separated game names (default: all)")
    ap.add_argument("--ticks", type=int, default=300)
    ap.add_argument("--no-games", action="store_true")
    ap.add_argument("--no-tests", action="store_true")
    ap.add_argument("--out", default=os.path.join(ROOT, "out/parity"))
    ap.add_argument("-j", "--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2),
                    help="runs side by side (each libys run takes ~0.5 GB)")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    p = Parity(a.out)
    # The games, the editor (a game too) and the runtime's own bench games.
    games = sorted(glob.glob(os.path.join(ROOT, "games/*/main.ys")))
    games += [os.path.join(ROOT, "editor/main.ys")]
    games += sorted(glob.glob(os.path.join(ROOT, "crates/ysc/parity/games/*/main.ys")))
    games = [os.path.dirname(g) for g in games]
    if a.games:
        want = a.games.split(",")
        games = [g for g in games if os.path.basename(g) in want]
    if not a.no_games:
        for g in games:
            p.game(g, a.ticks)
    if not a.no_tests:
        if not a.games:
            p.prelude_tests()
        for g in games:
            p.game_tests(g)
    p.run_jobs(a.jobs)
    fails = [r for r in p.results if r[0] == "FAIL"]
    skips = [r for r in p.results if r[0] == "SKIP"]
    print("\n%d ok, %d failed, %d skipped" % (len(p.results) - len(fails) - len(skips), len(fails), len(skips)))
    sys.exit(1 if fails else 0)


if __name__ == "__main__":
    main()
