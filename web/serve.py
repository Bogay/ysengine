#!/usr/bin/env python3
"""Serve the repo root with the headers the browser REPL needs.

SharedArrayBuffer (used to give ys.wasm a blocking stdin) only exists on
cross-origin isolated pages, which requires COOP/COEP headers.

    python3 web/serve.py [port]      # then open http://localhost:8000/web/

Browsers with WebAssembly JSPI (Chrome/Edge 137+) don't need the headers;
--plain leaves them out, to test that path.
"""
import http.server, os, sys

class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map,
                      '.wasm': 'application/wasm', '.js': 'text/javascript',
                      '.ys': 'text/plain; charset=utf-8'}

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
