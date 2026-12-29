#!/usr/bin/env python3
"""scripts/mcp-remote-test.py: `gay mcp --window` and `gay mcp --listen` (docs/mcp.md) play a small
game in a real window, under Xvfb: the agent's steps go at the game's speed, a person's keys
(xdotool) end up in the recording, which plays back the same without a window, and an edited file,
an error, a quit and a closed window leave the session usable. `gay mcp --edit --window` looks into the
window of a `gay edit` that a person opened.

Needs xvfb-run and xdotool; skips with a SKIP line without them (fails under CI, GAY_CI).
`cargo xtask check --full` runs it. GAY_ENGINE names another build than target/release/gay."""

import base64
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
GAY = os.path.abspath(os.environ.get("GAY_ENGINE", ROOT / "target/release/gay"))

GAME = """!ys-0
defn config()::
  title: Mover
  width: 320
  height: 180
  tick-rate: 60

defn init(env):
  =>: hash-map("x" 0 "seed" env.seed "score" get(env.saves "score"))

defn update(s in):
  cond:
    in.pressed.l: fx(s {"log" "hello"})
    in.pressed.q: fx(s {"quit" true})
    in.pressed.k: fx(s {"save" {"score" s.x}})
    in.keys.right: assoc(s "x" (s.x + 1))
    else: s

defn view(s)::
- rect:: vector(s.x 80 10 10)
  color: '#ff0000'
"""

TURNS = """!ys-0
defn config()::
  title: Turns
  width: 320
  height: 180
  tick-rate: 0

defn init(env):
  =>: hash-map("moves" 0 "slides" 0)

defn update(s in):
  cond:
    in.pressed.right: fx(assoc(s "moves" (s.moves + 1)) {"update-again" true})
    ((in.woke == "again") && (s.slides < 3)): fx(assoc(s "slides" (s.slides + 1)) {"update-again" true})
    else: s

defn view(s)::
- text:: vector(8 8 str(s.moves))
"""


def skip(why):
    print(f"SKIP mcp-remote: {why}")
    if os.environ.get("GAY_CI", "0") not in ("", "0"):
        sys.exit("FAIL mcp-remote: under CI (GAY_CI) a missing prerequisite fails instead of skipping")
    sys.exit(0)


class Session:
    """An MCP client of one `gay mcp`."""

    def __init__(self, *args):
        self.p = subprocess.Popen([GAY, "mcp", *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.said = []
        threading.Thread(target=lambda: self.said.extend(self.p.stderr), daemon=True).start()
        self.n = 0
        hello = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}
        self.about = self.ask("initialize", hello)["result"]["instructions"]
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message):
        self.p.stdin.write(json.dumps(message) + "\n")
        self.p.stdin.flush()

    def ask(self, method, params):
        self.n += 1
        self.send({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params})
        while True:
            line = self.p.stdout.readline()
            if not line:
                sys.exit("FAIL mcp-remote: the server ended\n" + "".join(self.said))
            reply = json.loads(line)
            if reply.get("id") == self.n:
                return reply

    def raw(self, tool, **args):
        return self.ask("tools/call", {"name": tool, "arguments": args})["result"]

    def call(self, tool, **args):
        r = self.raw(tool, **args)
        if r.get("isError"):
            sys.exit(f"FAIL mcp-remote: {tool} {args}: {r['content'][0]['text']}\n" + "".join(self.said))
        return r["structuredContent"]

    def refused(self, tool, **args):
        r = self.raw(tool, **args)
        return r["content"][0]["text"] if r.get("isError") else f"not refused: {r}"

    def close(self):
        self.p.stdin.close()
        self.p.wait(20)


fails = 0


def check(what, ok, saw=""):
    global fails
    print(f"ok   {what}" if ok else f"FAIL {what}: {saw}", flush=True)
    fails += not ok


def write(folder, text):
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / "main.ys"
    path.write_text(text)
    # A time of its own: the reload goes by it, and a file system can keep whole seconds.
    write.later += 2
    os.utime(path, (time.time() + write.later,) * 2)


write.later = 0


def x_window(title):
    for _ in range(100):
        got = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", title], capture_output=True, text=True).stdout.split()
        if got:
            return got[0]
        time.sleep(0.1)
    sys.exit(f"FAIL mcp-remote: no window named {title}")


def games(folder):
    """The `gay run` processes of this folder."""
    out = subprocess.run(["pgrep", "-f", f"gay run {re.escape(str(folder))}( |$)"], capture_output=True, text=True).stdout
    return [int(p) for p in out.split()]


def window(tmp):
    game = tmp / "mover"
    write(game, GAME)
    s = Session("--window", str(game))
    names = [t["name"] for t in s.ask("tools/list", {})["result"]["tools"]]
    check("a window's tools: play, and no checkpoint", names == ["step", "picture", "state", "eval", "recording", "restart", "play"], names)
    check("the instructions have the game and its keys", "Mover, 320 x 180" in s.about and "right" in s.about and "in a window" in s.about, s.about)

    began = time.time()
    r = s.call("step", ticks=60, keys=["right"], paths={"x": "x"})
    took = time.time() - began
    check("60 updates move it by 60", (r["ran"], r["tick"], r["values"]["x"]) == (60, 60, 60), r)
    check("and take about a second", 0.9 < took < 3, took)
    r = s.call("step", ticks=1, keys=["l"], picture=True)
    check("logs come, the edge once", r.get("logs") == ["hello"], r)
    r = s.call("picture", width=160)
    check("a picture has its size", (r["width"], r["height"]) == (160, 90), r)
    r = s.call("state", paths={"a": "xx"})
    check("a misspelt path is told", r["state"] == {"a": None} and 'the state has no "xx"' in r["notes"][0], r)
    check("eval reads the state", s.call("eval", code="S.x + 1").get("value") == 61)
    check("eval refuses what lint does", "wrong value" in s.refused("eval", code="fn([e] e.x > 0)"))
    time.sleep(0.5)
    check("it stands still between calls", s.call("state")["tick"] == 61)

    # A person plays: xdotool is their hands.
    at = x_window("Mover")
    subprocess.run(["xdotool", "windowfocus", "--sync", at])

    def hands():
        time.sleep(0.7)
        subprocess.run(["xdotool", "keydown", "Right"])
        time.sleep(0.6)
        subprocess.run(["xdotool", "keyup", "Right"])

    person = threading.Thread(target=hands)
    person.start()
    r = s.call("play", seconds=2)
    person.join()
    x = s.call("state", paths={"x": "x"})["state"]["x"]
    check("a person's keys move it", 70 < x < 140, x)
    check("play says what ran and what was pressed", 100 < r["ran"] < 140 and r["pressed"] == ["right"], r)
    subprocess.run(["xdotool", "key", "Right"])
    time.sleep(0.3)
    check("their keys do nothing once it is held", s.call("step", ticks=5, paths={"x": "x"})["values"]["x"] == x)
    r = s.call("recording", out="tests/person.jsonl")
    check("the recording with the person plays back the same", r.get("same") is True, r)

    # What it saves stays in memory, and the recording starts from the slots there were.
    s.call("step", keys=["k"])
    check("a save doesn't reach the disk", not list(game.rglob("score.json")), list(game.rglob("*")))
    s.call("restart", seed=7)
    r = s.call("state")["state"]
    check("a restart takes a seed and the slots of before", (r["seed"], r["score"], r["x"]) == (7, None, 0), r)

    s.call("step", ticks=5, keys=["right"])
    write(game, GAME.replace("s.x + 1)", "s.x + 5)"))
    r = s.call("step", ticks=2, keys=["right"], paths={"x": "x"})
    check("an edit is taken in before the next step", r.get("reloaded") is True and r["values"]["x"] == 15, r)
    write(game, GAME.replace("s.x + 1)", "s.x + S.y)"))
    r = s.call("step", ticks=2, keys=["right"])
    check("a mistake is told", bool(r.get("error")), r)
    write(game, GAME)
    r = s.call("step", ticks=2, keys=["right"], paths={"x": "x"})
    check("and gone once fixed", "error" not in r and r["values"]["x"] == 17, r)

    r = s.call("step", ticks=5, keys=["q"])
    check("a quit is told and stops the step", r.get("quit") is True and r["ran"] == 1, r)
    check("and leaves the window", len(games(game)) == 1, games(game))
    check("after which nothing runs", "has quit" in s.refused("step"))
    s.call("restart")
    check("until a restart", s.call("step", ticks=3)["tick"] == 3)

    os.kill(games(game)[0], 15)
    time.sleep(0.3)
    check("a window that went away is told", "window ended" in s.refused("step"), s.refused("step"))
    check("its inputs are still saved", s.call("recording", out="tests/gone.jsonl").get("same") is True)
    s.call("restart")
    s.call("step", ticks=10)
    subprocess.run(["xdotool", "windowclose", x_window("Mover")])
    time.sleep(0.3)
    refused = s.refused("step", ticks=5) + s.refused("step", ticks=5)
    r = s.call("recording", out="tests/closed.jsonl")
    check("a step on a closed window is not in the recording", r["updates"] == 10 and r["same"] is True, [refused, r])
    s.call("restart")
    check("restart opens another", s.call("step", ticks=3)["tick"] == 3 and len(games(game)) == 1)
    s.close()
    for _ in range(50):
        if not games(game):
            break
        time.sleep(0.1)
    check("the window closes with the session", not games(game), games(game))

    write(tmp / "turns", TURNS)
    s = Session("--window", str(tmp / "turns"))
    r = s.call("step", keys=["right"], paths={"all": "slides", "moves": "moves"})
    check("a turn runs with the updates it asks for", r["values"] == {"all": 3, "moves": 1} and r["ran"] == 1, r)
    r = s.call("recording", out="turns.jsonl")
    check("and plays back", r.get("same") is True and r["updates"] == 5, r)
    s.close()


def listen(tmp):
    here, there = tmp / "here", tmp / "there"
    write(here, GAME)
    write(there, GAME)
    s = Session("--listen", "0", str(here))
    r = s.call("link")
    check("nothing is linked yet", r["linked"] is False and r["run"].startswith("gay run . --remote 'ws://"), r)
    check("a step says how to link", "no game is linked" in s.refused("step"))
    url = r["run"].split("'")[1]
    log = open(tmp / "device.log", "w")
    device = subprocess.Popen([GAY, "run", str(there), "--remote", url], stdout=log, stderr=log)
    for _ in range(100):
        if s.call("link")["linked"]:
            break
        time.sleep(0.1)
    r = s.call("step", ticks=30, keys=["right"], paths={"x": "x"})
    check("a linked game starts over and steps", r.get("restarted") is True and r["tick"] == 30 and r["values"]["x"] == 30, r)
    write(here, GAME.replace("s.x + 1)", "s.x + 2)"))
    time.sleep(0.6)
    r = s.call("step", ticks=10, keys=["right"], paths={"x": "x"})
    check("a file edited here reaches it", r["values"]["x"] == 50, r)
    s.call("restart")
    s.call("step", ticks=10, keys=["right"])
    r = s.call("recording", out="there.jsonl")
    check("its recording plays back here", r.get("same") is True, r)
    device.kill()
    device.wait()
    time.sleep(0.5)
    check("a device that went away is told", "no game is linked" in s.refused("step"), s.refused("step"))
    check("what it did can still be saved", s.call("recording", out="gone.jsonl")["updates"] == 10)
    device = subprocess.Popen([GAY, "run", str(there), "--remote", url], stdout=log, stderr=log)
    for _ in range(100):
        if s.call("link")["linked"]:
            break
        time.sleep(0.1)
    s.call("step")
    s.close()
    time.sleep(4)
    said = (tmp / "device.log").read_text()
    check("the device is told that the session ended, and plays on", "has ended" in said and "can't link" not in said and device.poll() is None, said)
    device.kill()
    device.wait()


SCENE = """entities:
- {id: box, pos: [40, 60], look: {rect: [20, 20], color: '#ff0000'}}
- {id: ball, pos: [120, 60], look: {circle: 12, color: '#00ff00'}}
"""


def editor(tmp):
    game = tmp / "level"
    write(game, GAME)
    (game / "scenes").mkdir()
    (game / "scenes/main.yaml").write_text(SCENE)
    notes = tmp / "data" / "GAY Engine editor" / "windows"
    os.environ["XDG_DATA_HOME"] = str(tmp / "data")
    s = Session("--edit", "--window", str(game))
    check("without a window the agent is told what to ask for", "Agent" in s.about and "Aa menu" in s.about and "gay edit" in s.refused("run", commands=[{"cmd": "view"}]), s.about)

    log = open(tmp / "editor.log", "w")
    person = subprocess.Popen([GAY, "edit", str(game), "--mute"], stdout=log, stderr=log)
    at = x_window("GAY Engine")
    time.sleep(3)
    check("an open window lets no agent in by itself", not notes.exists() and "No editor window" in s.refused("run", commands=[{"cmd": "view"}]))
    size = dict(line.split("=") for line in subprocess.run(["xdotool", "getwindowgeometry", "--shell", at], capture_output=True, text=True).stdout.split())
    subprocess.run(["xdotool", "windowfocus", "--sync", at])

    def menu(up=2):
        """The person opens the Aa menu and picks "Agent may only look", or with 1 "may edit"."""
        subprocess.run(["xdotool", "mousemove", "--window", at, str(int(size["WIDTH"]) - 30), "20", "sleep", "0.2", "click", "1", "sleep", "0.5"] + ["key", "Up", "sleep", "0.2"] * up + [ "key", "Return", "sleep", "1"])

    menu()
    check("the menu lets one in", len(list(notes.glob("*.json"))) == 1, (tmp / "editor.log").read_text())

    def run(*commands):
        r = s.call("run", commands=list(commands))
        return r["replies"][-1] if "error" not in r else r["error"]

    def shown(s):
        return base64.b64decode(next(c["data"] for c in s.raw("picture")["content"] if c["type"] == "image"))

    was = [run({"cmd": "get", "id": i})["entity"]["pos"] for i in ("box", "ball")]
    began = time.time()
    r = run({"cmd": "view"})
    check("the agent sees the open scene", r["scene"] == "main" and r["selection"] == [] and r["mode"] == "edit", r)
    # In the list of entities: box, and ball with ctrl.
    subprocess.run(["xdotool", "mousemove", "--window", at, "40", "320", "sleep", "0.2", "click", "1", "sleep", "0.2", "mousemove", "--window", at, "40", "347", "sleep", "0.2",
                    "keydown", "ctrl", "sleep", "0.1", "click", "1", "sleep", "0.1", "keyup", "ctrl", "sleep", "0.3"])
    r = run({"cmd": "view"})
    check("and what the person selects", sorted(r["selection"]) == ["ball", "box"], r)
    began = time.time()
    s.call("run", commands=[{"cmd": "get", "id": "box"}] * 50)
    check("50 commands take no time to speak of", time.time() - began < 5, time.time() - began)
    began = time.time()
    r = s.raw("picture")
    png = next(c["data"] for c in r["content"] if c["type"] == "image")
    (tmp / "seen.png").write_bytes(base64.b64decode(png))
    if os.environ.get("GAY_KEEP"):
        shutil.copy(tmp / "seen.png", os.environ["GAY_KEEP"])
    check("a picture of the window comes", len(png) > 5000 and time.time() - began < 6, [len(png), time.time() - began])
    check("a change is refused", "may only look" in run({"cmd": "set", "id": "box", "path": "pos", "value": [0, 0]}))
    lint = run({"cmd": "lint"})
    check("an answer that takes the engine a moment comes", lint.get("problems") == [], lint)
    names = s.call("commands")["commands"]
    check("only what it may do is listed", "view" in names and "set" not in names, sorted(names))
    other = Session("--edit", "--window", str(game))
    check("a second agent is told that there is one", "another agent" in other.refused("commands"), other.refused("commands"))
    other.close()

    menu(1)
    names = s.call("commands")["commands"]
    check("then it may edit, not save", "set" in names and "save" not in names and "the person's to do" in run({"cmd": "save"}), sorted(names))
    s.call("picture")
    before = shown(s)
    run({"cmd": "set", "id": "box", "path": "pos", "value": [40, 40]}, {"cmd": "set", "id": "ball", "path": "pos", "value": [80, 40]})
    where = lambda: [run({"cmd": "get", "id": i})["entity"]["pos"] for i in ("box", "ball")]
    check("it moves two things in one call", where() == [[40, 40], [80, 40]], where())
    after = shown(s)
    check("the picture right after shows it", before != after)
    if os.environ.get("GAY_KEEP"):
        pathlib.Path(os.environ["GAY_KEEP"]).write_bytes(after)
    check("the selection stays", sorted(run({"cmd": "view"})["selection"]) == ["ball", "box"])
    # As a hand does it: all within one update, ctrl is up again when the z is read.
    subprocess.run(["xdotool", "keydown", "ctrl", "sleep", "0.2", "key", "z", "sleep", "0.2", "keyup", "ctrl", "sleep", "0.5"])
    check("one ctrl+z takes both back", where() == was, [where(), was])

    # The person drags while a command comes.
    subprocess.run(["xdotool", "mousemove", "--window", at, "640", "600", "mousedown", "1", "sleep", "0.3"])
    subprocess.Popen(["sh", "-c", "sleep 2; xdotool mouseup 1"])
    began = time.time()
    r = run({"cmd": "set", "id": "box", "path": "pos", "value": [40, 40]})
    check("a change waits for the mouse button", r["ok"] is True and 1 < time.time() - began < 6, [r, time.time() - began])

    menu(1)
    check("turned off, it ends", "turned the agent off" in s.refused("commands") and not list(notes.glob("*.json")))
    menu()
    check("and on again, the next call finds it", run({"cmd": "view"})["ok"] is True)
    person.kill()
    person.wait()
    refused = s.refused("commands") + s.refused("commands")
    check("a window that died is told, and its note goes", "has closed" in refused and "No editor window" in refused and not list(notes.glob("*.json")), refused)
    s.close()
    check("the scene file is as it was", (game / "scenes/main.yaml").read_text() == SCENE)


def main():
    for t in ("xvfb-run", "xdotool"):
        if not shutil.which(t):
            skip(f"no {t} (apt-get install xvfb xdotool)")
    if not os.path.exists(GAY):
        sys.exit(f"FAIL mcp-remote: no {GAY} (cargo build --release)")
    if "GAY_MCP_REMOTE_TEST" not in os.environ:
        # On a display of its own, so that the keys go nowhere else.
        env = {**os.environ, "GAY_MCP_REMOTE_TEST": "1"}
        env.pop("WAYLAND_DISPLAY", None)
        sys.exit(subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1280x720x24", sys.executable, __file__, *sys.argv[1:]], env=env).returncode)
    with tempfile.TemporaryDirectory() as tmp:
        for part in (window, listen, editor):
            if part.__name__ in (sys.argv[1:] or part.__name__):
                part(pathlib.Path(tmp))
    if fails:
        sys.exit(f"mcp-remote: {fails} checks failed")
    print("mcp-remote: all checks passed")


main()
