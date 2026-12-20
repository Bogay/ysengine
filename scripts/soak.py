#!/usr/bin/env python3
"""Soak test: run games and the relay for a long time and check that their
memory stays flat. Not part of cargo xtask check: a run takes an hour.

    scripts/soak.py                  # 60 minutes
    scripts/soak.py --minutes 10     # a shorter run
    scripts/soak.py --no-windows     # the relay and its bot rooms only

What runs (under a private Xvfb display, rendering with lavapipe):
  * the relay (examples/server/relay on gay-server, with --metrics),
  * an online game (pong by default): two windowed clients in one room for
    the whole run, fed random keys with xdotool,
  * a solo game (tumble by default, Rapier physics): random keys and clicks,
    and R (reset, a new physics world) about once a minute,
  * with --editor GAME, the scene editor on a copy of examples/games/GAME (in the
    output folder), whose game runs in a hosted process: random clicks in
    the view, and Play / Stop about once a minute (its RSS includes the
    hosted processes),
  * bot rooms on the relay (Python WebSocket clients, no game): rooms that
    play, end and start again, players who drop out and rejoin (replaying
    the log), drop out for good (the seat expires), or give up before the
    room starts, and a lobby that lists rooms every few seconds.

Every --every seconds it samples each process's RSS, threads and open files
into out/soak/samples.csv, and the relay's /metrics (actors, sockets, log
bytes). After a warm-up (the first 10% of the run, at least 2 minutes;
for the editor 20 minutes, while its time-travel history fills up, or the
first third of a shorter run) it compares the median of the first and last
tenth of the samples. A process fails if its RSS grew by more than
--budget-mb (and more than --budget-pct of where it started), or if it died. For the relay, the input logs are by
design: their largest size so far is subtracted first (they are capped by
the relay's app.yaml limits).

--fuzz N also fuzzes every kind of outside input (cargo xtask fuzz --all,
N targets at a time) for the length of the run, a longer pass than the
30 s one in `cargo xtask check --full`. A crash fails the soak and is kept
in fuzz/regressions/ (see fuzz/README.md). It needs nightly and cargo-fuzz.

Logs and the report go to out/soak/. Exits 1 on a failure, 2 if it could
not start. Needs Xvfb and xdotool (not with --no-windows).
"""

import argparse
import base64
import csv
import json
import os
import random
import re
import shutil
import socket
import statistics
import struct
import subprocess
import sys
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.path.join(ROOT, "target", "release", "gay")
SERVER = os.path.join(ROOT, "target", "release", "gay-server")
VERSION = 2  # the wire's protocol version (docs/multiplayer.md, Messages)
stop = threading.Event()
counts = {"rooms": 0, "rejoins": 0, "abandoned": 0, "lonely": 0, "lists": 0, "errors": 0}
counts_lock = threading.Lock()


def count(key):
    with counts_lock:
        counts[key] += 1


# --------------------------------------------------------------- WebSocket


class Closed(Exception):
    pass


class WS:
    """Just enough of a WebSocket client (RFC 6455) for the relay."""

    def __init__(self, port, path):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=10)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(
            (f"GET /{path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n"
             f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode())
        buf = b""
        while b"\r\n\r\n" not in buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise Closed("handshake")
            buf += chunk
        head, self.buf = buf.split(b"\r\n\r\n", 1)
        if b" 101 " not in head.split(b"\r\n")[0]:
            raise Closed(head.split(b"\r\n")[0].decode())
        self.parts = b""

    def send(self, text, opcode=1):
        data = text.encode() if isinstance(text, str) else text
        n = len(data)
        head = bytes([0x80 | opcode])
        if n < 126:
            head += bytes([0x80 | n])
        elif n < 65536:
            head += bytes([0x80 | 126]) + struct.pack(">H", n)
        else:
            head += bytes([0x80 | 127]) + struct.pack(">Q", n)
        mask = os.urandom(4)
        masked = (int.from_bytes(data, "big") ^ int.from_bytes((mask * (n // 4 + 1))[:n], "big")).to_bytes(n, "big") if n else b""
        self.sock.sendall(head + mask + masked)

    def send_json(self, v):
        self.send(json.dumps(v, separators=(",", ":")))

    def _frame(self):
        b = self.buf
        if len(b) < 2:
            return None
        n, at = b[1] & 0x7F, 2
        if n == 126:
            if len(b) < 4:
                return None
            n, at = struct.unpack(">H", b[2:4])[0], 4
        elif n == 127:
            if len(b) < 10:
                return None
            n, at = struct.unpack(">Q", b[2:10])[0], 10
        if len(b) < at + n:
            return None
        self.buf = b[at + n:]
        return b[0] & 0x80, b[0] & 0x0F, b[at:at + n]

    def recv(self, timeout):
        """The text messages that arrive within `timeout` seconds (all that
        are already here when it is 0)."""
        out = []
        self.sock.settimeout(timeout if timeout > 0 else 0.0)
        while True:
            f = self._frame()
            if f is None:
                try:
                    chunk = self.sock.recv(65536)
                except (BlockingIOError, socket.timeout):
                    return out
                if not chunk:
                    raise Closed("eof")
                self.buf += chunk
                self.sock.settimeout(0.0)
                continue
            fin, op, data = f
            if op == 9:
                self.send(data, 10)
            elif op == 8:
                raise Closed("close")
            elif op in (0, 1):
                self.parts += data
                if fin:
                    out.append(self.parts.decode())
                    self.parts = b""

    def close(self, clean=True):
        try:
            if clean:
                self.send(b"\x03\xe8", 8)
            self.sock.close()
        except OSError:
            pass


def parse(text):
    """A relay message: KYAML, which the YS relay writes as JSON."""
    try:
        m = json.loads(text)
    except ValueError:
        return {}
    return m if isinstance(m, dict) else {}


# -------------------------------------------------------------------- bots

KEYS = ["up", "down", "left", "right", "space", "a", "d", "w", "s"]


def bot_input(rng):
    """About the size of a real input (the relay logs every one)."""
    down = {k: True for k in rng.sample(KEYS, rng.randint(0, 2))}
    return {"dt": 0.016666666666666666, "keys": down, "pressed": {}, "released": {},
            "mouse": {"x": rng.randint(0, 800), "y": rng.randint(0, 600), "down": False,
                      "pressed": False, "released": False, "wheel": 0, "clicks": 0}}


class Bot:
    def __init__(self, port, room, rng):
        self.port, self.room, self.rng = port, room, rng
        self.ws, self.secret, self.tick, self.delay, self.started = None, None, 0, 4, False

    def join(self, rejoin=False, start_from=0):
        self.ws = WS(self.port, self.room)
        hello = {"type": "hello", "room": self.room, "players": 2, "delay": 4, "game": "soak-bot", "version": VERSION}
        if rejoin:
            hello.update(rejoin=self.secret, **{"from": start_from})
        self.ws.send_json(hello)

    def pump(self, timeout=0.0):
        for text in self.ws.recv(timeout):
            m = parse(text)
            t = m.get("type")
            if t == "welcome":
                self.secret = m.get("rejoin", self.secret)
                if "resume" in m:
                    self.tick = int(m["resume"])
            elif t == "start":
                self.started = True
            elif t == "leave":
                raise Closed("a player left")
            elif t == "error":
                count("errors")
                raise Closed("relay: " + m.get("message", text))

    def wait_start(self, deadline):
        while not self.started and time.time() < deadline and not stop.is_set():
            self.pump(0.2)
        return self.started

    def step(self):
        if self.tick < self.delay:
            self.tick = self.delay
        self.ws.send_json({"type": "input", "tick": self.tick, "input": bot_input(self.rng)})
        if self.tick % 120 == 0:
            self.ws.send_json({"type": "hash", "tick": self.tick, "hash": self.tick * 7919 % 1000003})
        self.tick += 1
        self.pump()


def play(bots, seconds):
    """Both bots send an input a tick, at 60 ticks a second."""
    end = time.time() + seconds
    next_t = time.time()
    while time.time() < end and not stop.is_set():
        for b in bots:
            if b.ws:
                b.step()
        next_t += 1 / 60
        time.sleep(max(0, next_t - time.time()))


def room_slot(port, slot, life, rejoin_timeout, seed):
    """Rooms one after another, each in a random way to end."""
    rng = random.Random(seed)
    gen = 0
    while not stop.is_set():
        gen += 1
        name = f"soak-bot-{slot}-{gen}"
        kind = rng.choice(["normal", "normal", "rejoin", "rejoin", "abandon", "lonely"])
        bots = [Bot(port, name, rng), Bot(port, name, rng)]
        try:
            if kind == "lonely":
                bots[0].join()
                bots[0].wait_start(time.time() + rng.uniform(1, 5))
                bots[0].ws.close(clean=rng.random() < 0.5)
                count("lonely")
                continue
            for b in bots:
                b.join()
            for b in bots:
                if not b.wait_start(time.time() + 10):
                    raise Closed("room did not start")
            count("rooms")
            seconds = rng.uniform(life / 2, life * 1.5)
            if kind == "normal":
                play(bots, seconds)
            elif kind == "rejoin":
                for _ in range(rng.randint(1, 3)):
                    play(bots, seconds / 4)
                    gone = rng.choice(bots)
                    gone.ws.close(clean=rng.random() < 0.5)
                    gone.ws, gone.started = None, False
                    play(bots, rng.uniform(0.2, min(2.0, rejoin_timeout / 2)))
                    gone.join(rejoin=True, start_from=rng.choice([0, max(0, gone.tick - 120)]))
                    gone.wait_start(time.time() + 10)
                    gone.pump(0.2)
                    count("rejoins")
                play(bots, seconds / 4)
            else:  # abandon: one drops out for good, the other waits for `leave`
                play(bots, seconds)
                bots[0].ws.close(clean=False)
                bots[0].ws = None
                try:
                    end = time.time() + rejoin_timeout + 5
                    while time.time() < end and not stop.is_set():
                        bots[1].step()
                        time.sleep(1 / 60)
                except Closed:
                    count("abandoned")
        except (Closed, OSError) as e:
            if not stop.is_set() and "left" not in str(e):
                print(f"[soak] {name} ({kind}): {e}", flush=True)
        finally:
            for b in bots:
                if b.ws:
                    b.ws.close(clean=rng.random() < 0.7)


def lobby(port, every):
    while not stop.wait(every):
        try:
            ws = WS(port, "_rooms")
            for _ in range(3):
                ws.send_json({"type": "list", "game": "", "version": VERSION})
                ws.recv(1.0)
                count("lists")
            ws.close()
        except (Closed, OSError) as e:
            print(f"[soak] lobby: {e}", flush=True)


# ---------------------------------------------------------------- processes


def relay_stats(relay, metrics, every):
    """The relay's actors (its rooms and the lobby), sockets and log bytes,
    from gay-server's /metrics, into relay.stats."""
    names = {"gay_server_actors": "rooms", "gay_server_actor_sockets": "connections", "gay_server_actor_log_bytes": "logs"}
    while not stop.wait(every / 2):
        try:
            with socket.create_connection(tuple([metrics.split(":")[0], int(metrics.split(":")[1])]), timeout=2) as c:
                c.sendall(b"GET /metrics HTTP/1.0\r\nHost: relay\r\n\r\n")
                data = b""
                while chunk := c.recv(65536):
                    data += chunk
        except OSError:
            continue
        stats = {}
        for line in data.decode(errors="replace").splitlines():
            k, _, v = line.partition(" ")
            if k in names and v.strip().isdigit():
                stats[names[k]] = int(v)
        relay.stats = stats


class Proc:
    def __init__(self, name, args, out, env=None, with_children=False):
        self.name = name
        self.with_children = with_children
        self.log = open(os.path.join(out, f"{name}.log"), "w")
        self.p = subprocess.Popen(args, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                  env=env, text=True, bufsize=1)
        self.stats = {}
        self.lines = 0
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.p.stdout:
            self.lines += 1
            self.log.write(line)
            self.log.flush()

    def sample(self):
        pid = self.p.pid
        try:
            status = open(f"/proc/{pid}/status").read()
            rss = int(re.search(r"VmRSS:\s+(\d+)", status).group(1)) / 1024
            if self.with_children:
                rss += sum(child_rss(pid))
            threads = int(re.search(r"Threads:\s+(\d+)", status).group(1))
            fds = len(os.listdir(f"/proc/{pid}/fd"))
            return rss, threads, fds
        except (OSError, AttributeError):
            return None

    def stop(self):
        if self.p.poll() is None:
            self.p.terminate()
            try:
                self.p.wait(5)
            except subprocess.TimeoutExpired:
                self.p.kill()


def child_rss(pid):
    """RSS in MB of each process below pid (hosted games)."""
    try:
        kids = open(f"/proc/{pid}/task/{pid}/children").read().split()
    except OSError:
        return []
    out = []
    for k in kids:
        try:
            st = open(f"/proc/{k}/status").read()
            out.append(int(re.search(r"VmRSS:\s+(\d+)", st).group(1)) / 1024)
        except (OSError, AttributeError):
            continue
        out.extend(child_rss(int(k)))
    return out


def windows(display, name):
    r = subprocess.run(["xdotool", "search", "--name", name], env=dict(os.environ, DISPLAY=display),
                       capture_output=True, text=True)
    return r.stdout.split()


def driver(display, targets, seed):
    """Random keys (and clicks) for each window, one window at a time."""
    rng = random.Random(seed)
    env = dict(os.environ, DISPLAY=display)
    x = lambda *a: subprocess.run(["xdotool", *a], env=env, capture_output=True)
    last_reset = time.time()
    while not stop.is_set():
        win, keys, clicks = rng.choice(targets)
        x("windowfocus", "--sync", win)
        if clicks == "editor":
            # Clicks in the view (select, drag), and the Play/Stop button
            # (top left) about once a minute.
            if time.time() - last_reset > 60:
                x("mousemove", "--window", win, "40", "20", "click", "1")
                last_reset = time.time()
            else:
                x("mousemove", "--window", win, str(rng.randint(240, 880)), str(rng.randint(130, 600)),
                  "mousedown", "1")
                stop.wait(rng.uniform(0.05, 0.3))
                x("mousemove", "--window", win, str(rng.randint(240, 880)), str(rng.randint(130, 600)), "mouseup", "1")
        elif clicks and rng.random() < 0.3:
            x("mousemove", "--window", win, str(rng.randint(50, 600)), str(rng.randint(40, 200)), "click", rng.choice(["1", "1", "3"]))
        elif clicks and time.time() - last_reset > 60:
            x("key", "r")
            last_reset = time.time()
        else:
            k = rng.choice(keys)
            x("keydown", k)
            stop.wait(rng.uniform(0.05, 0.5))
            x("keyup", k)
        stop.wait(rng.uniform(0.05, 0.3))


def start_xvfb(out):
    r, w = os.pipe()
    xvfb = subprocess.Popen(["Xvfb", "-displayfd", str(w), "-screen", "0", "1920x1080x24"],
                            pass_fds=(w,), stdout=subprocess.DEVNULL, stderr=open(os.path.join(out, "xvfb.log"), "w"))
    os.close(w)
    num = os.read(r, 16).decode().strip()
    os.close(r)
    return xvfb, f":{num}"


# ------------------------------------------------------------------ verdict


# The editor keeps F2 time-travel history up to devtools::HISTORY_BYTES. Filling
# it takes the editor's RSS up by a few hundred MB over its first 15-20 minutes,
# then it levels off, so its growth is only judged after this (or the last two
# thirds of a shorter run, which then still sees the history filling).
EDITOR_WARM = 20 * 60


def warm_up(name, warm, elapsed):
    if name == "editor":
        return max(warm, min(EDITOR_WARM, elapsed / 3))
    return warm


def verdict(rows, names, warm, budget_mb, budget_pct):
    """Per process: RSS where it settled, where it ended, the growth, and
    whether that is within budget."""
    lines, failed = [], False
    elapsed = rows[-1]["t"] if rows else 0
    for name in names:
        start = warm_up(name, warm, elapsed)
        series = [(r["t"], r[f"{name}_mem"], r[f"{name}_threads"], r[f"{name}_fds"]) for r in rows
                  if r["t"] >= start and r.get(f"{name}_mem") not in (None, "")]
        if len(series) < 6:
            lines.append(f"{name:14} too few samples after the warm-up ({len(series)})")
            failed = True
            continue
        k = max(3, len(series) // 10)
        first = statistics.median(s[1] for s in series[:k])
        last = statistics.median(s[1] for s in series[-k:])
        grew = last - first
        # Least squares slope, in MB an hour.
        ts = [s[0] for s in series]
        ms = [s[1] for s in series]
        mt, mm = statistics.fmean(ts), statistics.fmean(ms)
        var = sum((t - mt) ** 2 for t in ts)
        slope = sum((t - mt) * (m - mm) for t, m in zip(ts, ms)) / var * 3600 if var else 0.0
        threads = (series[0][2], series[-1][2], max(s[2] for s in series))
        fds = (series[0][3], series[-1][3], max(s[3] for s in series))
        bad = grew > budget_mb and grew > first * budget_pct / 100
        failed |= bad
        lines.append(f"{name:14} {'FAIL' if bad else 'ok  '}  {first:8.1f} -> {last:8.1f} MB  ({grew:+7.1f} MB, "
                     f"trend {slope:+7.1f} MB/h)  threads {threads[0]}->{threads[1]} (max {threads[2]})  "
                     f"fds {fds[0]}->{fds[1]} (max {fds[2]})")
    return lines, failed


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--minutes", type=float, default=60)
    ap.add_argument("--every", type=float, default=10, help="seconds between samples")
    ap.add_argument("--rooms", type=int, default=4, help="bot rooms at once")
    ap.add_argument("--room-life", type=float, default=90, help="average seconds a bot room plays")
    ap.add_argument("--online", default="pong", help="game played online by two windows ('' for none)")
    ap.add_argument("--solo", default="tumble", help="game played alone in a window ('' for none)")
    ap.add_argument("--editor", default="", help="also run the scene editor on a copy of this game")
    ap.add_argument("--no-windows", action="store_true", help="no game windows: the relay and bots only")
    ap.add_argument("--budget-mb", type=float, default=32)
    ap.add_argument("--budget-pct", type=float, default=5)
    ap.add_argument("--port", type=int, default=0, help="relay port (default: a free one)")
    ap.add_argument("--seed", type=int, default=None)
    ap.add_argument("--out", default=os.path.join(ROOT, "out", "soak"))
    ap.add_argument("--fuzz", type=int, default=0, metavar="N", help="also fuzz every input kind, N targets at a time (0: none)")
    ap.add_argument("--no-build", action="store_true")
    args = ap.parse_args()
    seed = args.seed if args.seed is not None else random.randrange(1 << 30)
    if args.no_windows:
        args.online = args.solo = args.editor = ""
    for tool in (["Xvfb", "xdotool"] if args.online or args.solo or args.editor else []):
        if not shutil.which(tool):
            sys.exit(f"{tool} is missing (apt-get install xvfb xdotool), or use --no-windows")
    if not args.no_build:
        for build in (["cargo", "build", "--release", "--quiet"], ["cargo", "build", "--release", "--quiet", "-p", "gay-server"]):
            if subprocess.run(build, cwd=ROOT).returncode:
                sys.exit(2)
    os.makedirs(args.out, exist_ok=True)
    port = args.port
    if not port:
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]

    rejoin_timeout = 3
    procs, threads, xvfb = [], [], None
    fuzz = None
    print(f"[soak] {args.minutes:g} minutes, seed {seed}, relay on port {port}, logs in {args.out}", flush=True)
    try:
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            metrics = f"127.0.0.1:{s.getsockname()[1]}"
        env_relay = dict(os.environ, REJOIN_TIMEOUT=str(rejoin_timeout), RELAY_TOKEN="")
        relay = Proc("relay", [SERVER, "run", "examples/server/relay", "--host", "127.0.0.1", "--port", str(port),
                               "--metrics", metrics, "--db", os.path.join(args.out, "relay.sqlite"), "--quiet"],
                     args.out, env_relay)
        threading.Thread(target=relay_stats, args=(relay, metrics, args.every), daemon=True).start()
        procs.append(relay)
        time.sleep(1)
        targets = []
        if args.online or args.solo or args.editor:
            xvfb, display = start_xvfb(args.out)
            env = dict(os.environ, DISPLAY=display)
            env.pop("WAYLAND_DISPLAY", None)
            if args.online:
                for who in ("online-a", "online-b"):
                    procs.append(Proc(who, [BIN, "run", f"examples/games/{args.online}", "--mute",
                                            "--net", f"ws://127.0.0.1:{port}/soak-{args.online}"], args.out, env))
            if args.solo:
                procs.append(Proc("solo", [BIN, "run", f"examples/games/{args.solo}", "--mute", "--seed", str(seed)], args.out, env))
            if args.editor:
                # A copy: the clicks may move things and Save.
                copy = os.path.join(args.out, "edited", args.editor)
                shutil.rmtree(copy, ignore_errors=True)
                shutil.copytree(os.path.join(ROOT, "examples", "games", args.editor), copy)
                procs.append(Proc("editor", [BIN, "edit", copy, "--mute"], args.out, env, with_children=True))
            time.sleep(8)
            for p in procs[1:]:
                ws = []
                deadline = time.time() + 30
                while not ws and time.time() < deadline:
                    ws = [w for w in windows(display, ".") if subprocess.run(
                        ["xdotool", "getwindowpid", w], env=env, capture_output=True, text=True).stdout.strip() == str(p.p.pid)]
                    time.sleep(0.5)
                if not ws:
                    print(f"[soak] no window for {p.name}", flush=True)
                    continue
                if p.name == "solo":
                    targets.append((ws[0], ["Left", "Right", "space", "Up", "a", "d"], True))
                elif p.name == "editor":
                    targets.append((ws[0], [], "editor"))
                else:
                    targets.append((ws[0], ["Up", "Down", "w", "s", "space"], False))
            if targets:
                threads.append(threading.Thread(target=driver, args=(display, targets, seed), daemon=True))
        for i in range(args.rooms):
            threads.append(threading.Thread(target=room_slot, args=(port, i, args.room_life, rejoin_timeout, seed + i), daemon=True))
        threads.append(threading.Thread(target=lobby, args=(port, 5), daemon=True))
        for t in threads:
            t.start()

        if args.fuzz > 0:
            n = len(subprocess.run(["cargo", "xtask", "fuzz", "--list"], cwd=ROOT, capture_output=True, text=True).stdout.split())
            secs = max(30, int(args.minutes * 60 * args.fuzz / max(n, 1)))
            print(f"[soak] fuzzing {n} targets for {secs} s each, {args.fuzz} at a time (out/fuzz/)", flush=True)
            fuzz = subprocess.Popen(["cargo", "xtask", "fuzz", "--all", str(secs), "--jobs", str(args.fuzz)], cwd=ROOT,
                                    stdout=open(os.path.join(args.out, "fuzz.log"), "w"), stderr=subprocess.STDOUT)

        names = [p.name for p in procs]
        rows = []
        died = {}
        t0 = time.time()
        end = t0 + args.minutes * 60
        csv_path = os.path.join(args.out, "samples.csv")
        fields = ["t"] + [f"{n}_{k}" for n in names for k in ("rss", "mem", "threads", "fds")] + ["rooms", "logs_mb", "connections"]
        with open(csv_path, "w", newline="") as f:
            w = csv.DictWriter(f, fieldnames=fields)
            w.writeheader()
            last_print = 0
            logs_peak = 0.0
            while time.time() < end:
                time.sleep(args.every)
                row = {"t": round(time.time() - t0, 1)}
                logs_mb = relay.stats.get("logs", 0) / (1 << 20)
                logs_peak = max(logs_peak, logs_mb)
                row.update(rooms=relay.stats.get("rooms"), logs_mb=round(logs_mb, 2),
                           connections=relay.stats.get("connections"))
                for p in procs:
                    s = p.sample() if p.p.poll() is None else None
                    if s is None:
                        if p.name not in died:
                            died[p.name] = row["t"]
                            print(f"[soak] {p.name} exited (code {p.p.poll()}) after {row['t']:.0f} s; see {p.name}.log", flush=True)
                        continue
                    rss, th, fd = s
                    # The relay's input logs are meant to grow (up to their cap).
                    # Their peak counts: a dropped log need not give its
                    # memory back to the system.
                    mem = rss - logs_peak if p.name == "relay" else rss
                    row.update({f"{p.name}_rss": round(rss, 1), f"{p.name}_mem": round(mem, 1),
                                f"{p.name}_threads": th, f"{p.name}_fds": fd})
                rows.append(row)
                w.writerow(row)
                f.flush()
                if time.time() - last_print > 60:
                    last_print = time.time()
                    mems = "  ".join(f"{n} {row.get(n + '_rss', '-')}" for n in names)
                    print(f"[soak] {row['t'] / 60:5.1f} min  RSS MB: {mems}  rooms {row['rooms']} logs {row['logs_mb']} MB  {counts}", flush=True)
    except KeyboardInterrupt:
        print("[soak] interrupted: reporting what ran", flush=True)
    finally:
        stop.set()
        time.sleep(0.5)
        for p in procs:
            p.stop()
        if xvfb:
            xvfb.terminate()

    if not rows:
        sys.exit(2)
    elapsed = rows[-1]["t"]
    warm = max(min(120, elapsed / 4), elapsed / 10)
    lines, failed = verdict(rows, names, warm, args.budget_mb, args.budget_pct)
    report = [f"soak: {elapsed / 60:.1f} minutes, seed {seed}, warm-up {warm:.0f} s"
              + (f" (editor {warm_up('editor', warm, elapsed):.0f} s)" if "editor" in names else "")
              + f", budget {args.budget_mb:g} MB and {args.budget_pct:g}%",
              f"bots: {counts}",
              f"relay at the end: {relay.stats}",
              "(relay memory is RSS minus the most its input logs held)", ""] + lines
    if "editor" in names and warm_up("editor", warm, elapsed) < EDITOR_WARM:
        report.append(f"(editor: under {3 * EDITOR_WARM // 60} minutes its time-travel history may still be filling)")
    for name, t in died.items():
        report.append(f"{name:14} FAIL  exited after {t:.0f} s")
        failed = True
    if fuzz is not None:
        print("[soak] waiting for the fuzz run to finish", flush=True)
        code = fuzz.wait()
        report.append(f"{'fuzz':14} {'FAIL' if code else 'ok'}  see {os.path.join(args.out, 'fuzz.log')}")
        failed = failed or code != 0
    report += ["", "FAIL" if failed else "ok", f"samples: {csv_path}"]
    text = "\n".join(report)
    print("\n" + text)
    with open(os.path.join(args.out, "report.txt"), "w") as f:
        f.write(text + "\n")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
