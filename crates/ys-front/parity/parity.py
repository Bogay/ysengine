#!/usr/bin/env python3
"""Compare the Rust YS front end (crates/ys-front) with upstream YS (libys).

Both sides print every document's composed tree and resolved AST in the same
canonical text (see crates/ys-front/src/canon.rs and oracle.clj here), and
the texts must be equal, YAML syntax error messages included.

  crates/ys-front/parity/parity.py                  # every .ys file in the repo
  crates/ys-front/parity/parity.py FILE...          # just these
  crates/ys-front/parity/parity.py --upstream DIR   # also YAMLScript 0.3.7's test
                                              # inputs (core/test/*.yaml) and
                                              # its .ys files, from a checkout
  ... --golden crates/ys-front/tests/upstream.json
                                              # write the upstream cases and
                                              # libys's answers for cargo test
  ... --fuzz N [--seed S]                     # also N random mutants of the
                                              # cases (YAML edge cases, errors)

Needs ./lib/libys.so.0.3.7 (scripts/get-libys.sh).
"""
import argparse, ctypes, re, glob, json, os, subprocess, sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
HERE = os.path.dirname(os.path.abspath(__file__))


class Libys:
    def __init__(self):
        lib = ctypes.CDLL(os.path.join(ROOT, "lib", "libys.so.0.3.7"))
        lib.load_ys_to_json.restype = ctypes.c_void_p
        lib.load_ys_to_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        iso, self.th = ctypes.c_void_p(), ctypes.c_void_p()
        assert lib.graal_create_isolate(None, ctypes.byref(iso), ctypes.byref(self.th)) == 0
        self.lib, self.libc = lib, ctypes.CDLL(None)
        clj = open(os.path.join(HERE, "oracle.clj")).read()
        self.ev("!ys-0\n=>: !clj |2\n" + "".join("  " + l + "\n" for l in clj.splitlines()) + "=>: nil\n")

    def ev(self, src):
        p = self.lib.load_ys_to_json(self.th, src.encode())
        s = ctypes.string_at(p).decode()
        self.libc.free(ctypes.c_void_p(p))
        r = json.loads(s)
        if "error" in r:
            raise RuntimeError(r["error"].get("cause"))
        return r.get("data")

    def front(self, src):
        return self.ev("!ys-0\n=>: !clj |2\n  (front-oracle %s)\n" % json.dumps(src))

    def compile(self, src):
        return self.ev("!ys-0\n=>: !clj |2\n  (compile-oracle %s)\n" % json.dumps(src))


def repo_files():
    out = subprocess.run(["git", "ls-files", "*.ys"], cwd=ROOT, capture_output=True, text=True, check=True)
    return [os.path.join(ROOT, f) for f in out.stdout.split()]


def upstream_cases(updir):
    """(name, source) for each YS input in upstream's core tests and .ys files."""
    import yaml
    cases = []
    for path in sorted(glob.glob(os.path.join(updir, "core", "test", "*.yaml"))):
        base = os.path.basename(path)[:-5]
        for i, block in enumerate(yaml.safe_load(open(path)) or []):
            if not isinstance(block, dict) or block.get("TEMPLATE"):
                continue
            name = "%s #%d %s" % (base, i, block.get("name", ""))
            if isinstance(block.get("yamlscript"), str):
                cases.append((name, block["yamlscript"]))
            if isinstance(block.get("ys"), str):
                src = block["ys"] if block.get("raw") else "!ys-0\n" + block["ys"]
                cases.append((name + " (ys)", src))
    for path in sorted(glob.glob(os.path.join(updir, "**", "*.ys"), recursive=True)):
        rel = os.path.relpath(path, updir)
        try:
            cases.append((rel, open(path, encoding="utf-8").read()))
        except UnicodeDecodeError:
            pass
    return cases


TOKENS = ["*", "&", "!", "!!", ":", "::", ":?", ":??", " ", "\t", "'", '"', "-", "- ", "? ",
          "[", "]", "{", "}", ",", "#", "|", ">", "%", "@", "`", "=>", " =", "~", "*~",
          "&a'b ", "*a'b", "\n", "\n  ", "---\n", "...\n", "!ys-0\n", "!ys-0:\n", "!yaml\n",
          "!clj ", "! ", "!:", "+", "<<: ", "\\", "é", "😀", "\r\n", ":-", "defn f(x): ", "fn(x): "]


def mutants(cases, n, seed):
    """Small random edits of the cases: insert, delete or swap tokens."""
    import random
    rnd = random.Random(seed)
    seeds = []
    for name, src in cases:
        lines = src.splitlines(keepends=True)
        if len(lines) > 12:  # big files: a window of lines
            i = rnd.randrange(len(lines) - 8)
            src = "".join(lines[:1] + lines[i:i + rnd.randint(2, 12)])
        seeds.append((name, src))
    out = []
    for k in range(n):
        name, src = rnd.choice(seeds)
        for _ in range(rnd.randint(1, 3)):
            at = rnd.randint(0, len(src))
            op = rnd.random()
            if op < 0.6:
                src = src[:at] + rnd.choice(TOKENS) + src[at:]
            elif op < 0.85:
                src = src[:at] + src[at + rnd.randint(1, 3):]
            else:
                tok = rnd.choice(TOKENS)
                src = src[:at] + tok + src[at + len(tok):]
        out.append(("fuzz %d of %s" % (k, name), src))
    return out


def rust_canon(paths, example="canon"):
    manifest = os.path.join(ROOT, "crates", "ys-front", "Cargo.toml")
    subprocess.run(["cargo", "build", "-q", "--release", "--example", example, "--manifest-path", manifest], check=True)
    exe = os.path.join(ROOT, "crates", "ys-front", "target", "release", "examples", example)
    out, results = "", {}
    for i in range(0, len(paths), 200):
        out += subprocess.run([exe] + paths[i:i + 200], capture_output=True, text=True, check=True).stdout
    for block in out.split("=== ")[1:]:
        path, _, text = block.partition("\n")
        results[path] = text.rstrip("\n")
    return results


GENSYM = re.compile(r"\b((?:container|value|condition|values)__)[0-9]+")


def normalize(text):
    """Number gensyms by first appearance: their counter is global upstream."""
    seen = {}
    return GENSYM.sub(lambda m: m.group(1) + str(seen.setdefault(m.group(0), len(seen))), text)


def same(want, got):
    return normalize(want) == normalize(got)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("files", nargs="*")
    ap.add_argument("--upstream", help="a YAMLScript 0.3.7 checkout")
    ap.add_argument("--golden", help="write upstream cases and libys's answers here (JSON)")
    ap.add_argument("--fuzz", type=int, default=0, metavar="N",
                    help="also N random mutants of the cases (YAML edge cases)")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--compile", action="store_true",
                    help="compare the Clojure text compile returns instead of the stages")
    ap.add_argument("-v", "--verbose", action="store_true", help="print each mismatch in full")
    args = ap.parse_args()

    cases = [(os.path.relpath(f, ROOT), open(f).read()) for f in (args.files or repo_files())]
    if args.upstream:
        cases += [("upstream: " + n, s) for n, s in upstream_cases(args.upstream)]

    if args.fuzz:
        cases += mutants(cases, args.fuzz, args.seed)

    tmp = os.path.join(ROOT, "out", "ys-front", "cases")
    os.makedirs(tmp, exist_ok=True)
    paths = []
    for i, (_, src) in enumerate(cases):
        p = os.path.join(tmp, "%04d.ys" % i)
        with open(p, "w") as f:
            f.write(src)
        paths.append(p)

    ys = Libys()
    got = rust_canon(paths, "compile" if args.compile else "canon")
    oracle = ys.compile if args.compile else ys.front
    bad, golden = [], []
    for (name, src), p in zip(cases, paths):
        try:
            want = oracle(src)
        except Exception as e:  # libys itself failed on this input
            want = "ORACLE FAILED " + str(e)
        if name.startswith("upstream: ") or name.startswith("fuzz "):
            golden.append({"name": name.removeprefix("upstream: "), "src": src, "want": want})
        if want.startswith("ORACLE FAILED"):
            continue
        if not same(want, got.get(p, "(no output)")):
            bad.append((name, p, want, got.get(p)))
    for name, p, want, have in bad:
        print("MISMATCH %s (%s)" % (name, p))
        if args.verbose:
            print("  libys: " + want.replace("\n", "\n         "))
            print("  rust:  " + (have or "").replace("\n", "\n         "))
    print("%d cases, %d match, %d differ" % (len(cases), len(cases) - len(bad), len(bad)))
    if args.golden:
        golden = [g for g in golden if not g["want"].startswith("ORACLE FAILED")]
        with open(args.golden, "w") as f:
            json.dump(golden, f, indent=0, ensure_ascii=False)
            f.write("\n")
        print("wrote %d cases to %s" % (len(golden), args.golden))
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
