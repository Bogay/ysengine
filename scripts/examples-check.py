#!/usr/bin/env python3
"""Check the games and apps of Bogay/gay-engine-examples against this engine.

    scripts/examples-check.py                       # clone the examples' main, check everything
    scripts/examples-check.py --examples ../ex      # an examples checkout you already have
    scripts/examples-check.py --ref my-branch --only hollowpane,sprout

The examples repo is the engine used the way an outsider uses it, so a change
here that breaks a game there shows up here, in the nightly check run, instead
of the next time someone opens that game. Not part of `cargo xtask check`: it
takes a while and needs the other repo.

For each folder of the examples repo (tools/ aside):
  * a game or app (it has main.ys and no app.yaml): `gay test` (when it has
    tests/), `gay lint`, and `gay shot` for --ticks updates with no input (it
    starts, runs and draws without an error),
  * a gay-server app (it has app.yaml): `gay-server lint` and, when it has a
    test/ folder, `gay-server test --db` (a missing `static:` folder, made by a
    tool and not in git, is made empty first),
  * a folder with native/build-engine.sh (Gaugeloft) is skipped: it runs on an
    engine with its own native plugin compiled in.

It uses target/release/gay and target/release/gay-server (build them first:
`cargo build --release -p gay-engine -p gay-server`, or `just build`). Every
check's output goes to out/examples-check/<game>/<check>.log and the results
to out/examples-check/summary.md, a table with one row per folder. Exits 1
when any check failed.

A failure doesn't always mean the engine broke: breaking changes are allowed,
so the example may simply need updating to the new API. The log says which.
"""

import argparse
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "https://github.com/Bogay/gay-engine-examples"


def clone(ref, dest):
    # The examples repo uses SHA-256 object names; a fresh clone handles that.
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    subprocess.run(["git", "init", "-q", "--object-format=sha256", str(dest)], check=True)
    subprocess.run(["git", "-C", str(dest), "fetch", "-q", "--depth", "1", REPO, ref], check=True)
    subprocess.run(["git", "-C", str(dest), "checkout", "-q", "FETCH_HEAD"], check=True)
    rev = subprocess.run(["git", "-C", str(dest), "rev-parse", "--short", "HEAD"],
                         capture_output=True, text=True, check=True).stdout.strip()
    return rev


def run(cmd, log, cwd, timeout):
    """Run cmd, writing its output to log. Returns (ok, seconds, last line)."""
    start = time.monotonic()
    try:
        p = subprocess.run(cmd, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           text=True, timeout=timeout)
        out, ok = p.stdout, p.returncode == 0
    except subprocess.TimeoutExpired as e:
        out = (e.stdout or b"").decode("utf-8", "replace") if isinstance(e.stdout, bytes) else (e.stdout or "")
        out += f"\n(stopped after {timeout} s)\n"
        ok = False
    took = time.monotonic() - start
    log.write_text("$ " + " ".join(str(c) for c in cmd) + "\n" + out)
    lines = [l.strip() for l in out.splitlines() if l.strip()]
    return ok, took, (lines[-1] if lines else "")


def skip_reason(folder):
    """Why a folder can't be checked with this engine, or None."""
    if (folder / "native" / "build-engine.sh").exists():
        return "needs its own engine build (native/build-engine.sh compiles its native plugin in)"
    return None


def static_dir(folder):
    """A server app's `static:` folder when it is missing: it is made by a tool and not in
    git (wayglass-atlas's map tiles), so the tests get an empty one."""
    for line in (folder / "app.yaml").read_text().splitlines():
        if line.startswith("static:"):
            d = folder / line.split(":", 1)[1].split("#")[0].strip().strip("'\"")
            if not d.exists():
                d.mkdir(parents=True)
                return d
    return None


def checks(folder, gay, server, shots, ticks):
    """The checks for one examples folder: a list of (name, cmd)."""
    if (folder / "app.yaml").exists():
        static_dir(folder)
        out = [("lint", [server, "lint", str(folder)])]
        if (folder / "test").is_dir():
            out.append(("test", [server, "test", str(folder), "--db"]))
        return out
    if not (folder / "main.ys").exists():
        return []
    out = []
    if (folder / "tests").is_dir():
        out.append(("test", [gay, "test", str(folder)]))
    out.append(("lint", [gay, "lint", str(folder)]))
    out.append(("shot", [gay, "shot", str(folder), "--out", str(shots / f"{folder.name}.png"),
                         "--ticks", str(ticks)]))
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--examples", type=Path, help="an examples checkout (default: clone --ref)")
    ap.add_argument("--ref", default="main", help="the examples branch, tag or commit to clone (default main)")
    ap.add_argument("--only", help="comma-separated folder names")
    ap.add_argument("--out", type=Path, default=ROOT / "out" / "examples-check")
    ap.add_argument("--ticks", type=int, default=120, help="updates per shot (default 120)")
    ap.add_argument("--timeout", type=int, default=600, help="seconds per check (default 600)")
    a = ap.parse_args()

    gay = ROOT / "target" / "release" / "gay"
    server = ROOT / "target" / "release" / "gay-server"
    for b in (gay, server):
        if not b.exists():
            sys.exit(f"examples-check: {b} is missing; run `cargo build --release -p gay-engine -p gay-server`")

    out = a.out.resolve()
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    if a.examples:
        ex = a.examples.resolve()
        rev = subprocess.run(["git", "-C", str(ex), "rev-parse", "--short", "HEAD"],
                             capture_output=True, text=True).stdout.strip() or "?"
    else:
        ex = out / "examples"
        rev = clone(a.ref, ex)
    engine = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--short", "HEAD"],
                            capture_output=True, text=True).stdout.strip() or "?"
    shots = out / "shots"
    shots.mkdir()

    only = set(a.only.split(",")) if a.only else None
    folders = sorted(p for p in ex.iterdir()
                     if p.is_dir() and not p.name.startswith(".") and p.name != "tools"
                     and (only is None or p.name in only))
    if only and len(folders) != len(only):
        sys.exit(f"examples-check: no folder called {', '.join(sorted(only - {p.name for p in folders}))}")

    rows, failed = [], []
    for folder in folders:
        why = skip_reason(folder)
        if why:
            print(f"skip  {folder.name:18} {why}", flush=True)
            rows.append(f"| {folder.name} | skipped: {why} | | | |")
            continue
        todo = checks(folder, gay, server, shots, a.ticks)
        if not todo:
            continue
        logs = out / folder.name
        logs.mkdir()
        cells = {}
        for name, cmd in todo:
            ok, took, last = run(cmd, logs / f"{name}.log", ex, a.timeout)
            cells[name] = f"{'ok' if ok else 'FAIL'} {took:.0f}s"
            print(f"{'ok  ' if ok else 'FAIL'}  {folder.name:18} {name:5} {took:5.1f}s  {'' if ok else last[:120]}",
                  flush=True)
            if not ok:
                failed.append(f"{folder.name} {name}: {last[:200]}")
        kind = "server app" if (folder / "app.yaml").exists() else "game"
        rows.append(f"| {folder.name} | {kind} | " + " | ".join(cells.get(c, "") for c in ("test", "lint", "shot")) + " |")

    summary = [f"### Examples check: engine {engine}, examples {rev}", "",
               f"{len(rows)} folders, {len(failed)} failed checks. Logs: out/examples-check/<folder>/<check>.log.", ""]
    if failed:
        summary += ["Failed:", ""] + [f"- {f}" for f in failed] + [""]
    summary += ["| folder | kind | test | lint | shot |", "|---|---|---|---|---|"] + rows
    (out / "summary.md").write_text("\n".join(summary) + "\n")
    print(f"\n{len(rows)} folders, {len(failed)} failed checks; summary in {out / 'summary.md'}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
