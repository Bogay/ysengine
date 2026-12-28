#!/usr/bin/env python3
"""Soak test for gay-server (docs/server.md): the leaderboard app under
steady load for a long time, and its memory must stay flat. Not part of
cargo xtask check: a run takes an hour.

    scripts/soak-server.py                 # 60 minutes
    scripts/soak-server.py --minutes 10    # a shorter run

It runs `gay-server run examples/server/server-leaderboard` (a board that keeps
1000 rows, so storage stops growing, and no rate limit) with metrics on, and
keeps load on it: wrk with a mix of reads and scores when wrk is installed,
else Python threads. Every --every seconds it samples the server's RSS,
threads and open files, and its metrics (requests, 5xx, memory the counting
allocator sees) into out/soak-server/samples.csv. After a warm-up (the first
10% of the run, at least 2 minutes, or the first third of a shorter run) it
compares the median RSS of the first and last tenth of the samples: growth
over --budget-mb (and --budget-pct) fails, as does any 5xx or the server
dying. Exits 1 on a failure, 2 if it could not start.
"""

import argparse
import atexit
import csv
import os
import random
import re
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
APP = os.path.join(ROOT, "backend", "server-leaderboard")
BOARDS = '{"soak": {"rows": 1000, "per_minute": 1000000000}, "best": {"keep": "best", "rows": 1000, "per_minute": 1000000000}}'

WRK_LUA = r"""
-- Reads and scores, mixed: 3 GETs for each POST.
local n = 0
request = function()
  n = n + 1
  if n % 4 == 0 then
    local board = (n % 8 == 0) and "best" or "soak"
    local body = string.format('{"name": "p%d", "score": %d}', math.random(1, 500), math.random(0, 1000000))
    return wrk.format("POST", "/boards/" .. board .. "/scores", {["Content-Type"] = "application/json"}, body)
  end
  return wrk.format("GET", "/boards/soak?limit=" .. math.random(1, 100))
end
"""


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def proc_stats(pid):
    try:
        st = open(f"/proc/{pid}/status").read()
        rss = int(re.search(r"VmRSS:\s+(\d+)", st).group(1)) / 1024
        threads = int(re.search(r"Threads:\s+(\d+)", st).group(1))
        fds = len(os.listdir(f"/proc/{pid}/fd"))
        return rss, threads, fds
    except (OSError, AttributeError):
        return None


def metrics(port):
    try:
        text = urllib.request.urlopen(f"http://127.0.0.1:{port}/metrics", timeout=5).read().decode()
    except OSError:
        return {}
    out = {}
    for line in text.splitlines():
        if line.startswith("#") or " " not in line:
            continue
        k, v = line.rsplit(" ", 1)
        out[k] = float(v)
    return out


def python_load(port, stop, threads=8):
    """Load without wrk: threads doing the same mix as WRK_LUA."""
    def run(seed):
        rng = random.Random(seed)
        n = 0
        while not stop.is_set():
            n += 1
            try:
                if n % 4 == 0:
                    board = "best" if n % 8 == 0 else "soak"
                    body = f'{{"name": "p{rng.randint(1, 500)}", "score": {rng.randint(0, 1000000)}}}'.encode()
                    req = urllib.request.Request(f"http://127.0.0.1:{port}/boards/{board}/scores", data=body,
                                                 headers={"Content-Type": "application/json"})
                else:
                    req = f"http://127.0.0.1:{port}/boards/soak?limit={rng.randint(1, 100)}"
                urllib.request.urlopen(req, timeout=10).read()
            except OSError:
                time.sleep(0.05)
    ts = [threading.Thread(target=run, args=(i,), daemon=True) for i in range(threads)]
    for t in ts:
        t.start()
    return ts


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--minutes", type=float, default=60)
    ap.add_argument("--every", type=float, default=10, help="seconds between samples")
    ap.add_argument("--connections", type=int, default=16, help="wrk connections")
    ap.add_argument("--isolates", type=int, default=0, help="gay-server isolates (0: one per core)")
    ap.add_argument("--budget-mb", type=float, default=32)
    ap.add_argument("--budget-pct", type=float, default=5)
    ap.add_argument("--out", default=os.path.join(ROOT, "out", "soak-server"))
    ap.add_argument("--no-build", action="store_true")
    a = ap.parse_args()

    os.makedirs(a.out, exist_ok=True)
    if not a.no_build:
        if subprocess.run(["cargo", "build", "--release", "--quiet", "-p", "gay-server"], cwd=ROOT).returncode != 0:
            return 2
    exe = os.path.join(ROOT, "target", "release", "gay-server")
    state = tempfile.mkdtemp(prefix="gay-server-soak-")
    atexit.register(shutil.rmtree, state, ignore_errors=True)  # also when it stops midway
    port, mport = free_port(), free_port()
    log = open(os.path.join(a.out, "server.log"), "w")
    env = {**os.environ, "BOARDS": BOARDS, "ALLOW_ORIGIN": "*"}
    args = [exe, "run", APP, "--port", str(port), "--quiet", "--db", os.path.join(state, "soak.sqlite"),
            "--metrics", f"127.0.0.1:{mport}"]
    if a.isolates:
        args += ["--isolates", str(a.isolates)]
    server = subprocess.Popen(args, stdout=log, stderr=log, env=env)
    for _ in range(100):
        if metrics(mport):
            break
        time.sleep(0.1)
    else:
        print("the server didn't start; see", os.path.join(a.out, "server.log"))
        server.kill()
        return 2

    stop = threading.Event()
    seconds = a.minutes * 60
    wrk = shutil.which("wrk")
    if wrk:
        lua = os.path.join(state, "mix.lua")
        open(lua, "w").write(WRK_LUA)
        load = subprocess.Popen([wrk, "-t2", f"-c{a.connections}", f"-d{int(seconds) + 5}s", "-s", lua,
                                 f"http://127.0.0.1:{port}"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        print(f"load: wrk, {a.connections} connections")
    else:
        load = None
        python_load(port, stop)
        print("load: Python threads (install wrk for more)")

    rows, t0 = [], time.time()
    path = os.path.join(a.out, "samples.csv")
    fields = ["t", "rss_mb", "threads", "fds", "requests", "errors", "heap_mb", "rps"]
    with open(path, "w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=fields)
        w.writeheader()
        last_req, last_t = 0, t0
        while time.time() - t0 < seconds:
            time.sleep(a.every)
            if server.poll() is not None:
                print("FAIL: the server died; see", os.path.join(a.out, "server.log"))
                stop.set()
                if load:
                    load.kill()
                return 1
            now = time.time()
            ps, m = proc_stats(server.pid), metrics(mport)
            req = sum(v for k, v in m.items() if k.startswith("gay_server_requests_total"))
            row = {"t": round(now - t0, 1), "rss_mb": round(ps[0], 1) if ps else "", "threads": ps[1] if ps else "",
                   "fds": ps[2] if ps else "", "requests": int(req),
                   "errors": int(m.get('gay_server_requests_total{class="5xx"}', 0)),
                   "heap_mb": round(m.get("gay_server_memory_bytes", 0) / 2**20, 1),
                   "rps": round((req - last_req) / (now - last_t))}
            last_req, last_t = req, now
            rows.append(row)
            w.writerow(row)
            f.flush()
            print(f"{row['t']:7.0f} s  rss {row['rss_mb']} MB  heap {row['heap_mb']} MB  {row['rps']} req/s  "
                  f"threads {row['threads']}  fds {row['fds']}  5xx {row['errors']}", flush=True)

    stop.set()
    if load:
        load.terminate()
        out, _ = load.communicate(timeout=30)
        open(os.path.join(a.out, "wrk.txt"), "w").write(out)
    server.terminate()
    try:
        server.wait(timeout=30)
    except subprocess.TimeoutExpired:
        server.kill()

    warm = max(120, seconds * 0.1) if seconds >= 1200 else seconds / 3
    series = [r for r in rows if r["t"] >= warm and r["rss_mb"] != ""]
    if len(series) < 6:
        print(f"FAIL: too few samples after the warm-up ({len(series)})")
        return 1
    k = max(3, len(series) // 10)
    first = statistics.median(r["rss_mb"] for r in series[:k])
    last = statistics.median(r["rss_mb"] for r in series[-k:])
    heap0 = statistics.median(r["heap_mb"] for r in series[:k])
    heap1 = statistics.median(r["heap_mb"] for r in series[-k:])
    grew = last - first
    errors = rows[-1]["errors"]
    bad = grew > a.budget_mb and grew > first * a.budget_pct / 100
    total = rows[-1]["requests"]
    report = [
        f"gay-server  {'FAIL' if bad else 'ok  '}  RSS {first:.1f} -> {last:.1f} MB ({grew:+.1f} MB), "
        f"heap {heap0:.1f} -> {heap1:.1f} MB, threads {series[0]['threads']}->{series[-1]['threads']}, "
        f"fds {series[0]['fds']}->{series[-1]['fds']}",
        f"requests    {total} in {rows[-1]['t']:.0f} s ({total / max(rows[-1]['t'], 1):.0f}/s), 5xx: {errors}",
    ]
    print("\n".join(report))
    open(os.path.join(a.out, "report.txt"), "w").write("\n".join(report) + "\n")
    return 1 if bad or errors else 0


if __name__ == "__main__":
    sys.exit(main())
