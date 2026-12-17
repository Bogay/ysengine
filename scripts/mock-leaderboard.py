#!/usr/bin/env python3
"""A tiny leaderboard server for trying the `http` effect (examples/games/leaderboard).

    scripts/mock-leaderboard.py [--port 8787] [--host 127.0.0.1]

It keeps scores in memory (they are gone when it stops) and sends CORS
headers, so the browser build can call it too:

    GET  /boards/<board>?limit=N        -> [{"name": n, "score": s}, ...], best first
    POST /boards/<board>/scores         {"name": n, "score": s} -> {"rank": r, "of": total}

This is a stand-in for a real backend, not one: no accounts, no limits worth
the name. examples/server/server-leaderboard is the real one, a gay-server app with the
same API to host yourself (docs/leaderboard.md).
"""

import argparse
import json
import re
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

BOARDS = {}
BOARD = re.compile(r"^/boards/([A-Za-z0-9_-]{1,40})(/scores)?$")


class Handler(BaseHTTPRequestHandler):
    def cors(self):
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        self.send_header("Access-Control-Allow-Headers", "content-type, authorization")

    def reply(self, status, data):
        body = json.dumps(data).encode()
        self.send_response(status)
        self.cors()
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_OPTIONS(self):
        self.send_response(204)
        self.cors()
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self):
        url = urlparse(self.path)
        m = BOARD.match(url.path)
        if not m or m.group(2):
            return self.reply(404, {"error": "no such path"})
        try:
            limit = max(1, min(100, int(parse_qs(url.query).get("limit", ["10"])[0])))
        except ValueError:
            return self.reply(400, {"error": "limit wants a number"})
        self.reply(200, BOARDS.get(m.group(1), [])[:limit])

    def do_POST(self):
        m = BOARD.match(urlparse(self.path).path)
        if not m or not m.group(2):
            return self.reply(404, {"error": "no such path"})
        length = int(self.headers.get("Content-Length") or 0)
        if length > 4096:
            return self.reply(413, {"error": "too big"})
        try:
            entry = json.loads(self.rfile.read(length) or b"null")
            name = str(entry["name"]).strip()[:16] or "anon"
            score = int(entry["score"])
        except (ValueError, KeyError, TypeError):
            return self.reply(400, {"error": "want {\"name\": text, \"score\": number}"})
        board = BOARDS.setdefault(m.group(1), [])
        board.append({"name": name, "score": score})
        # Best first; ties keep the earlier score ahead (a stable sort).
        board.sort(key=lambda e: -e["score"])
        rank = sum(1 for e in board if e["score"] >= score)
        self.reply(201, {"rank": rank, "of": len(board)})

    def log_message(self, fmt, *args):
        print(f"[mock-leaderboard] {self.command} {self.path} {args[1] if len(args) > 1 else ''}", flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--port", type=int, default=8787)
    ap.add_argument("--host", default="127.0.0.1")
    a = ap.parse_args()
    print(f"[mock-leaderboard] http://{a.host}:{a.port}/boards/<board>", flush=True)
    ThreadingHTTPServer((a.host, a.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
