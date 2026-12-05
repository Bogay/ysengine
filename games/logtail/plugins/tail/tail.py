#!/usr/bin/env python3
"""The tail source: one JSON object per line on stdin and stdout.

  {"n": 1, "call": "lines", "args": {"file": "log.txt", "n": 10}}
      -> {"n": 1, "ok": true, "value": ["...", ...]}
  {"n": 2, "open": "follow", "id": "f", "args": {"file": "log.txt"}}
      -> {"id": "f", "event": "a new line"}   (each line added, any time)
  {"close": "f"}

Files are relative to the game's folder ($GAY_GAME_DIR) and must be inside it.
"""
import json
import os
import sys
import threading
import time

GAME = os.path.realpath(os.environ.get("GAY_GAME_DIR", "."))
out_lock = threading.Lock()
follows = {}  # stream id -> threading.Event that stops it


def send(msg):
    with out_lock:
        sys.stdout.write(json.dumps(msg) + "\n")
        sys.stdout.flush()


def path_of(args):
    name = (args or {}).get("file")
    if not isinstance(name, str) or not name:
        raise ValueError("args wants a file, like {file: log.txt}")
    p = os.path.realpath(os.path.join(GAME, name))
    if os.path.commonpath([p, GAME]) != GAME:
        raise ValueError(f"{name} is outside the game's folder")
    return p


def lines(args):
    n = int((args or {}).get("n", 10))
    p = path_of(args)
    if not os.path.exists(p):
        return []
    with open(p, encoding="utf-8", errors="replace") as f:
        return [l.rstrip("\n") for l in f.readlines()[-n:]]


def follow(sid, args, stop):
    try:
        p = path_of(args)
    except ValueError as e:
        send({"id": sid, "error": str(e)})
        return
    pos = os.path.getsize(p) if os.path.exists(p) else 0
    part = ""
    while not stop.wait(0.2):
        try:
            size = os.path.getsize(p)
        except OSError:
            continue
        if size < pos:  # truncated: start over
            pos = 0
        if size == pos:
            continue
        with open(p, encoding="utf-8", errors="replace") as f:
            f.seek(pos)
            part += f.read()
            pos = f.tell()
        *done, part = part.split("\n")
        for line in done:
            send({"id": sid, "event": line})


for raw in sys.stdin:
    try:
        m = json.loads(raw)
    except ValueError:
        continue
    if "call" in m:
        try:
            if m["call"] != "lines":
                raise ValueError(f"tail has no call {m['call']}")
            send({"n": m["n"], "ok": True, "value": lines(m.get("args"))})
        except (ValueError, OSError) as e:
            send({"n": m["n"], "ok": False, "error": str(e)})
    elif "open" in m:
        sid = m["id"]
        if m["open"] != "follow":
            send({"id": sid, "error": f"tail has no stream {m['open']}"})
            continue
        stop = threading.Event()
        follows[sid] = stop
        threading.Thread(target=follow, args=(sid, m.get("args"), stop), daemon=True).start()
    elif "close" in m:
        stop = follows.pop(m["close"], None)
        if stop:
            stop.set()
