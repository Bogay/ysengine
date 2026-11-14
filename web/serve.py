#!/usr/bin/env python3
"""Serve the repo root with the headers the browser REPL needs.

SharedArrayBuffer (used to give ys.wasm a blocking stdin) only exists on
cross-origin isolated pages, which requires COOP/COEP headers.

    python3 web/serve.py [port]      # then open http://localhost:8000/web/

Browsers with WebAssembly JSPI (Chrome/Edge 137+) don't need the headers;
--plain leaves them out, to test that path.
"""
import http.server, json, os, re, sys

def game_data(game_dir):
    d = os.path.join(game_dir, 'data')
    if not os.path.isdir(d):
        return {}
    return {f[:-5]: json.load(open(os.path.join(d, f)))
            for f in sorted(os.listdir(d)) if f.endswith('.json')}

def game_scenes(game_dir):
    """scenes/*.yaml and prefabs/*.yaml as text, {"yaml": {kind: {name: text}}}:
    the page parses them with js-yaml (src/scenes.rs reads them natively)."""
    out = {}
    for kind in ('scenes', 'prefabs'):
        d = os.path.join(game_dir, kind)
        files = sorted(os.listdir(d)) if os.path.isdir(d) else []
        out[kind] = {os.path.splitext(f)[0]: open(os.path.join(d, f), encoding='utf-8').read()
                     for f in files if f.endswith(('.yaml', '.yml'))}
    return {'yaml': out}

def game_sources(game_dir):
    """The game's src/*.ys files in load order (src/game.rs `sources`), as
    paths relative to the game folder; main.ys loads after them."""
    d = os.path.join(game_dir, 'src')
    files = sorted(os.listdir(d)) if os.path.isdir(d) else []
    return [f'src/{f}' for f in files if f.endswith('.ys') and os.path.isfile(os.path.join(d, f))]

class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map,
                      '.wasm': 'application/wasm', '.js': 'text/javascript',
                      '.ys': 'text/plain; charset=utf-8'}

    def do_GET(self):
        # The prelude lives in src/prelude/*.ys; serve them joined in
        # file-name order, the same way build.rs does for the native engine.
        if self.path.split('?')[0] == '/src/prelude.ys':
            d = 'src/prelude'
            body = ''.join(open(os.path.join(d, f)).read().rstrip('\n') + '\n'
                           for f in sorted(os.listdir(d)) if f.endswith('.ys')).encode()
            self.send_response(200)
            self.send_header('Content-Type', 'text/plain; charset=utf-8')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        # data/*.json of a game, joined into {name: data} the way
        # src/save.rs reads them (the browser can't list a folder), and
        # scenes/ + prefabs/ as scenes.json (see game_scenes).
        m = re.fullmatch(r'/games/([\w-]+)/(data|scenes|sources)\.json', self.path.split('?')[0])
        if m and os.path.isdir(os.path.join('games', m.group(1))):
            try:
                read = {'data': game_data, 'scenes': game_scenes, 'sources': game_sources}[m.group(2)]
                body = json.dumps(read(os.path.join('games', m.group(1)))).encode()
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
        # ys.wasm.gz goes out as gzip-encoded wasm: the browser gunzips it
        # natively while it downloads (the worker handles either form).
        if self.path.split('?')[0] == '/web/ys.wasm.gz' and os.path.isfile('web/ys.wasm.gz'):
            body = open('web/ys.wasm.gz', 'rb').read()
            self.send_response(200)
            self.send_header('Content-Type', 'application/wasm')
            self.send_header('Content-Encoding', 'gzip')
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        super().do_GET()

    def end_headers(self):
        if not PLAIN:
            self.send_header('Cross-Origin-Opener-Policy', 'same-origin')
            self.send_header('Cross-Origin-Embedder-Policy', 'require-corp')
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
