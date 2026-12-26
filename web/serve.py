#!/usr/bin/env python3
"""Serve the repo root with the headers the browser REPL needs.

It sends COOP/COEP headers, so pages are cross-origin isolated, as a host
that ships a bundle with SharedArrayBuffer-dependent features would be.

    python3 web/serve.py [port]      # then open http://localhost:8000/web/

--plain leaves the headers out, to test a page without them.

/fs/<path> is the examples/games/ folder for `fs` effects (web/fs.js): GET reads a
file (?list lists a folder, ?stat says whether it exists), PUT writes one,
and POST {"op": "rename", "to": "/fs/<path>"} / {"op": "delete"} / {"op":
"mkdir"} do the rest. The server only listens on 127.0.0.1.
"""
from sources import game_files, game_scenes, game_sources, games_list
import http.server, json, os, re, sys, urllib.parse

FS_ROOT = 'examples/games'

def fs_path(url_path):
    """The file a /fs/ URL path names, inside examples/games/, or raise ValueError."""
    p = urllib.parse.unquote(url_path[len('/fs/'):])
    parts = [] if p in ('', '.') else p.rstrip('/').split('/')
    # A drive ("C:x") in any part would leave examples/games/ on Windows.
    if p.startswith('/') or '\\' in p or '\0' in p or any(s in ('', '.', '..') or re.match(r'[A-Za-z]:', s) for s in parts):
        raise ValueError(f'{p!r}: paths are relative and use /, with no empty, . or .. parts')
    full = os.path.join(FS_ROOT, *parts)
    # The deepest part that exists must be inside examples/games/ (no symlinks out).
    root = os.path.realpath(FS_ROOT)
    probe = full
    while not os.path.lexists(probe) and probe != FS_ROOT:
        probe = os.path.dirname(probe)
    real = os.path.realpath(probe)
    if real != root and not real.startswith(root + os.sep):
        raise ValueError(f'{p!r} leaves the folder')
    return full, parts

def write_atomic(path, data):
    os.makedirs(os.path.dirname(path) or '.', exist_ok=True)
    tmp = os.path.join(os.path.dirname(path), f'.{os.path.basename(path)}.{os.getpid()}.tmp')
    with open(tmp, 'wb') as f:
        f.write(data)
    os.replace(tmp, path)

def game_data(game_dir):
    d = os.path.join(game_dir, 'data')
    if not os.path.isdir(d):
        return {}
    return {f[:-5]: json.load(open(os.path.join(d, f)))
            for f in sorted(os.listdir(d)) if f.endswith('.json')}

class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map,
                      '.wasm': 'application/wasm', '.js': 'text/javascript',
                      '.ys': 'text/plain; charset=utf-8'}

    def reply(self, code, body=b'', ctype='text/plain; charset=utf-8'):
        if isinstance(body, str):
            body = body.encode()
        self.send_response(code)
        self.send_header('Content-Type', ctype)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def fs_same_origin(self):
        """Only this page may use /fs/: other sites open in the browser can
        send it simple POSTs, and DNS rebinding can point another name at
        127.0.0.1, so the Host must be local and an Origin must match it."""
        host = self.headers.get('Host', '')
        name = host.rsplit(':', 1)[0] if not host.endswith(']') else host
        if name not in ('127.0.0.1', 'localhost', '[::1]'):
            return False
        origin = self.headers.get('Origin')
        if origin is not None and origin != f'http://{host}':
            return False
        return self.headers.get('Sec-Fetch-Site') in (None, 'same-origin', 'none')

    def fs(self, method):
        """The /fs/ endpoints (see the docstring at the top)."""
        if not self.fs_same_origin():
            return self.reply(403, 'fs: only pages served from this server may use /fs/')
        url = urllib.parse.urlsplit(self.path)
        try:
            full, parts = fs_path(url.path)
        except ValueError as e:
            return self.reply(400, str(e))
        try:
            if method == 'GET':
                if url.query == 'stat':
                    return self.reply(200 if os.path.lexists(full) else 404, '')
                if url.query == 'list':
                    if not os.path.isdir(full):
                        return self.reply(404 if not os.path.exists(full) else 400, 'not a folder')
                    entries = []
                    for name in sorted(os.listdir(full)):
                        f = os.path.join(full, name)
                        d = os.path.isdir(f)
                        entries.append({'name': name, 'dir': d, 'size': 0 if d or not os.path.isfile(f) else os.path.getsize(f)})
                    return self.reply(200, json.dumps({'entries': entries}), 'application/json')
                if not os.path.isfile(full):
                    return self.reply(404, 'not found')
                return self.reply(200, open(full, 'rb').read(), 'application/octet-stream')
            if len(parts) < 2:
                return self.reply(400, "can't change examples/games/ or a game's folder itself")
            if method == 'PUT':
                if os.path.isdir(full):
                    return self.reply(400, 'is a folder')
                n = int(self.headers.get('Content-Length') or 0)
                write_atomic(full, self.rfile.read(n))
                return self.reply(200, '{"ok": true}', 'application/json')
            n = int(self.headers.get('Content-Length') or 0)
            req = json.loads(self.rfile.read(n) or b'{}')
            op = req.get('op')
            if op == 'mkdir':
                os.makedirs(full, exist_ok=True)
            elif op == 'delete':
                if not os.path.lexists(full):
                    return self.reply(404, 'not found')
                if os.path.isdir(full) and not os.path.islink(full):
                    if os.listdir(full):
                        return self.reply(400, 'the folder is not empty')
                    os.rmdir(full)
                else:
                    os.remove(full)
            elif op == 'rename':
                to = req.get('to')
                if not isinstance(to, str) or not to.startswith('/fs/'):
                    return self.reply(400, 'rename needs "to": "/fs/<path>"')
                dest, dparts = fs_path(to)
                if len(dparts) < 2 or dparts[0] != parts[0]:
                    return self.reply(400, "rename stays inside the game's folder")
                if os.path.lexists(dest):
                    return self.reply(400, f'{to} already exists')
                if not os.path.lexists(full):
                    return self.reply(404, 'not found')
                os.makedirs(os.path.dirname(dest), exist_ok=True)
                os.rename(full, dest)
            else:
                return self.reply(400, f'unknown op {op!r}')
            return self.reply(200, '{"ok": true}', 'application/json')
        except ValueError as e:
            return self.reply(400, str(e))
        except OSError as e:
            return self.reply(500, e.strerror or str(e))

    def do_PUT(self):
        if self.path.startswith('/fs/'):
            return self.fs('PUT')
        self.send_error(405)

    def do_POST(self):
        if self.path.startswith('/fs/'):
            return self.fs('POST')
        self.send_error(405)

    def do_GET(self):
        if self.path.startswith('/fs/'):
            return self.fs('GET')
        # The prelude lives in crates/gay-core/prelude/*.ys; serve them joined in
        # file-name order, the same way build.rs does for the native engine.
        if self.path.split('?')[0] == '/src/prelude.ys':
            d = 'crates/gay-core/prelude'
            body = ''.join(open(os.path.join(d, f)).read().rstrip('\n') + '\n'
                           for f in sorted(os.listdir(d)) if f.endswith('.ys')).encode()
            self.send_response(200)
            self.send_header('Content-Type', 'text/plain; charset=utf-8')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        # The engine's other YS files (driver.ys ...) live in crates/gay-core/src/.
        m = re.fullmatch(r'/src/([\w-]+\.ys)', self.path.split('?')[0])
        if m and os.path.isfile(os.path.join('crates/gay-core/src', m.group(1))):
            body = open(os.path.join('crates/gay-core/src', m.group(1)), 'rb').read()
            self.send_response(200)
            self.send_header('Content-Type', 'text/plain; charset=utf-8')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        # data/*.json of a game (its .yaml files go as text in scenes.json), joined into {name: data} the way
        # crates/gay-core/src/save.rs reads them (the browser can't list a folder), and
        # scenes/ + prefabs/ + animations/ + tilesets/ + particles/ + vfx/ + lang/ as scenes.json (see game_scenes).
        # The editor game (editor/, for web/edit.html) is served the same way, and so is a game nested
        # in another's folder (gay-engine-examples has wickline/machine/, which wickline hosts): any folder under games/.
        # A built-in plugin's file, as a game's sources.json names it
        # (plugins/<name>/..., when the game has no plugins/<name>/ of its own), or
        # one of its assets (pack://<name>/<path>, web/engine.js assetUrl).
        m = re.fullmatch(r'/(examples/games(?:/[\w-]+)+|editor|examples/sketch)/plugins/([\w.-]+)/((?:assets/[\w./ -]+)|[\w.-]+\.(?:ys|yaml))', urllib.parse.unquote(self.path.split('?')[0]))
        if (m and m.group(2) not in ('.', '..') and '..' not in m.group(3).split('/')
                and not os.path.isdir(os.path.join(m.group(1), 'plugins', m.group(2)))
                and os.path.isfile(os.path.join('plugins', m.group(2), m.group(3)))):
            body = open(os.path.join('plugins', m.group(2), m.group(3)), 'rb').read()
            self.send_response(200)
            self.send_header('Content-Type', self.guess_type(m.group(3)) if m.group(3).startswith('assets/') else 'text/plain; charset=utf-8')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        # The studio's game list (web/edit.js): each game's title and about from its config.
        if self.path.split('?')[0] == '/games.json':
            body = json.dumps(games_list('examples/games')).encode()
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        m = re.fullmatch(r'/(examples/games(?:/[\w-]+)+|editor|examples/sketch)/(data|scenes|sources|files)\.json', self.path.split('?')[0])
        if m and os.path.isdir(m.group(1)):
            try:
                read = {'data': game_data, 'scenes': game_scenes, 'sources': game_sources, 'files': game_files}[m.group(2)]
                body = json.dumps(read(m.group(1))).encode()
            except (OSError, ValueError) as e:
                # A bad data file is an error, as it is in the native engine.
                self.send_error(500, f'{m.group(2)}.json: {e}')
                return
            self.send_response(200)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        super().do_GET()

    def end_headers(self):
        if not PLAIN:
            self.send_header('Cross-Origin-Opener-Policy', 'same-origin')
            self.send_header('Cross-Origin-Embedder-Policy', 'require-corp')
        # A launcher's sandboxed frame (web/frame.html) has an opaque origin,
        # so the engine's own files, which it loads, are readable from any
        # origin. Game folders and /fs/ are not.
        if self.command in ('GET', 'HEAD') and self.path.startswith(('/web/', '/src/', '/plugins/')):
            self.send_header('Access-Control-Allow-Origin', '*')
            self.send_header('Cross-Origin-Resource-Policy', 'cross-origin')
        self.send_header('Cache-Control', 'no-cache')
        super().end_headers()

    def log_message(self, *args):
        pass

os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
PLAIN = '--plain' in sys.argv
args = [a for a in sys.argv[1:] if a != '--plain']
port = int(args[0]) if args else 8000
print(f'serving http://localhost:{port}/web/')
http.server.ThreadingHTTPServer(('127.0.0.1', port), Handler).serve_forever()
