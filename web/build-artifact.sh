#!/usr/bin/env bash
# Bundle the browser REPL into out/artifact/ as one folder: the page, its
# scripts, the wgpu renderer (web/render/pkg), the physics (web/physics/pkg), ysc (web/ysc/pkg), ys.wasm.gz, src/{prelude,driver}.ys, games/*/main.ys and the scene editor (editor/, edit.html).
# The page is written as a fragment (no <html>/<head>/<body>) for hosts that
# wrap it in their own document skeleton.
set -euo pipefail
cd "$(dirname "$0")/.."
# ys.wasm, the wgpu renderer and the physics; the REPL's games need all three.
scripts/build-web.sh
out=out/artifact
rm -rf "$out" && mkdir -p "$out/src"
cp web/{app.js,edit.js,audio.js,engine.js,host.js,net.js,fs.js,yaml-out.js,codecache.js,gpu.js,ys.js,ysc.js,ys-worker.js,wasi.js,style.css} "$out/"
mkdir -p "$out/vendor" && cp web/vendor/* "$out/vendor/"
mkdir -p "$out/render/pkg" && cp web/render/pkg/* "$out/render/pkg/"
mkdir -p "$out/physics/pkg" && cp web/physics/pkg/* "$out/physics/pkg/"
# The engine's own YS runtime (web/ysc.js; ?runtime=ysc picks it).
mkdir -p "$out/ysc/pkg" && cp web/ysc/pkg/* "$out/ysc/pkg/"
# Hosts that only serve web types get the gzipped bytes under a .wasm name;
# the worker checks for the gzip header either way.
cp web/ys.wasm.gz "$out/ys-gz.wasm"
# Same as build.rs: the prelude modules joined in file-name order.
for f in src/prelude/*.ys; do cat "$f"; [ -z "$(tail -c1 "$f")" ] || echo; done > "$out/src/prelude.ys"
# The compiled prelude (src/codecache.rs), so a first visit skips compiling
# it in the page. Needs libys; without it the page compiles the prelude.
cargo run --release --quiet -- prelude-clj "$out/src/prelude.clj" \
  || echo "warning: no src/prelude.clj; the page compiles the prelude on first load" >&2
cp src/driver.ys "$out/src/"
# editor/ is the scene editor game, for edit.html#<game>.
for g in games/*/ editor/; do
  mkdir -p "$out/$g"
  cp "$g/main.ys" "$out/$g"
  # src/*.ys and plugins/<name>/*.ys load before main.ys, in the order
  # sources.json lists them (serve.py game_sources).
  python3 -c 'import json, sys; sys.path.insert(0, "web"); from sources import game_sources
print(json.dumps(game_sources(sys.argv[1])))' "$g" > "$out/$g/sources.json"
  python3 -c 'import json, sys; print("\n".join(json.load(open(sys.argv[1]))))' "$out/$g/sources.json" | while read -r f; do
    [ -n "$f" ] || continue
    mkdir -p "$(dirname "$out/$g/$f")" && cp "$g/$f" "$out/$g/$f"
  done
  [ -d "$g/assets" ] && cp -r "$g/assets" "$out/$g"
  # data/*.json joined into one data.json, as serve.py does.
  python3 -c 'import json, os, sys; d = os.path.join(sys.argv[1], "data")
print(json.dumps({f[:-5]: json.load(open(os.path.join(d, f)))
                  for f in sorted(os.listdir(d)) if f.endswith(".json")} if os.path.isdir(d) else {}))' "$g" > "$out/$g/data.json"
  # scenes/, prefabs/, animations/, tilesets/ and input.yaml as YAML text in one scenes.json, as serve.py does.
  python3 -c 'import json, os, sys
def texts(d): return {os.path.splitext(f)[0]: open(os.path.join(d, f), encoding="utf-8").read()
                      for f in (sorted(os.listdir(d)) if os.path.isdir(d) else []) if f.endswith((".yaml", ".yml"))}
y = {k: texts(os.path.join(sys.argv[1], k)) for k in ("scenes", "prefabs", "animations", "tilesets")}
for f in ("input.yaml", "input.yml"):
    if os.path.isfile(os.path.join(sys.argv[1], f)):
        y["input"] = open(os.path.join(sys.argv[1], f), encoding="utf-8").read()
        break
print(json.dumps({"yaml": y}))' "$g" > "$out/$g/scenes.json"
done
python3 - "$out/index.html" <<'PY'
import re, sys
html = open('web/index.html').read()
head = re.search(r'<head>(.*)</head>', html, re.S).group(1)
body = re.search(r'<body>(.*)</body>', html, re.S).group(1)
head = '\n'.join(l for l in head.strip().splitlines()
                 if 'charset' not in l and 'name="viewport"' not in l)
head += '\n<meta name="claude:viewport-fit-sides" content="cover">\n<meta name="ysweb-root" content="./">\n<meta name="ysweb-wasm" content="ys-gz.wasm">'
open(sys.argv[1], 'w').write(head + '\n' + body.strip() + '\n')
PY
# The scene editor page (edit.html#tumble), a whole page of its own.
python3 - "$out/edit.html" <<'PY'
import sys
html = open('web/edit.html').read()
html = html.replace('</title>', '</title>\n<meta name="ysweb-root" content="./">\n<meta name="ysweb-wasm" content="ys-gz.wasm">', 1)
open(sys.argv[1], 'w').write(html)
PY
find "$out" -type f | sort
