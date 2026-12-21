#!/usr/bin/env bash
# Bundle the browser studio (the REPL page) into out/artifact/ as one folder: the page, its
# scripts, the engine's wasm module (web/engine/pkg: ysc, the YS runtime; the
# wgpu renderer), the physics (web/physics/pkg),
# src/{prelude,driver}.ys, examples/games/*/main.ys and the scene editor (editor/, edit.html).
# The page is written as a fragment (no <html>/<head>/<body>) for hosts that
# wrap it in their own document skeleton.
#
#   web/build-artifact.sh          # out/artifact/, the page as a fragment
#   web/build-artifact.sh --site   # out/site-repl/: the studio (edit.html) as its
#                                  # index.html, the classic studio in classic/ (its
#                                  # title links to the site's home): the project
#                                  # website's /repl/ (the Website workflow copies it there)
set -euo pipefail
cd "$(dirname "$0")/.."
site=0
for a in "$@"; do
  case "$a" in
    --site) site=1 ;;
    *) echo "usage: web/build-artifact.sh [--site]" >&2; exit 2 ;;
  esac
done
# The engine's module and the physics; the REPL's games need both.
scripts/build-web.sh
out=out/artifact
[ "$site" = 0 ] || out=out/site-repl
rm -rf "$out" && mkdir -p "$out/src"
cp web/*.js web/style.css "$out/"
# Not the remote-debugging link: only the editor's own page for a phone has it (crates/gay/src/remote/web.rs).
rm "$out/remote.js"
# The vendored modules and their licences (not codemirror-src/, which only builds codemirror.mjs).
mkdir -p "$out/vendor" && cp web/vendor/*.mjs web/vendor/*.LICENSE "$out/vendor/"
mkdir -p "$out/engine/pkg" && cp web/engine/pkg/* "$out/engine/pkg/"
mkdir -p "$out/physics/pkg" && cp web/physics/pkg/* "$out/physics/pkg/"
# Same as build.rs: the prelude modules joined in file-name order.
for f in crates/gay-core/prelude/*.ys; do cat "$f"; [ -z "$(tail -c1 "$f")" ] || echo; done > "$out/src/prelude.ys"
cp crates/gay-core/src/driver.ys "$out/src/"
# editor/ is the scene editor game, for edit.html#<game>; examples/sketch/ the sketch, for sketch.html.
for g in examples/games/*/ editor/ examples/sketch/; do
  mkdir -p "$out/$g"
  cp "$g/main.ys" "$out/$g"
  # src/*.ys and plugins/<name>/*.ys load before main.ys, in the order
  # sources.json lists them (serve.py game_sources).
  python3 -c 'import json, sys; sys.path.insert(0, "web"); from sources import game_sources
print(json.dumps(game_sources(sys.argv[1])))' "$g" > "$out/$g/sources.json"
  python3 -c 'import json, sys; print("\n".join(json.load(open(sys.argv[1]))))' "$out/$g/sources.json" | while read -r f; do
    [ -n "$f" ] || continue
    mkdir -p "$(dirname "$out/$g/$f")" && cp "$(python3 -c 'import sys; sys.path.insert(0, "web"); from sources import source_path; print(source_path(sys.argv[1], sys.argv[2]))' "$g" "$f")" "$out/$g/$f"
  done
  [ -d "$g/assets" ] && cp -r "$g/assets" "$out/$g"
  # data/*.json joined into one data.json, as serve.py does (data/*.yaml travel in scenes.json).
  python3 -c 'import json, os, sys; d = os.path.join(sys.argv[1], "data")
print(json.dumps({f[:-5]: json.load(open(os.path.join(d, f)))
                  for f in sorted(os.listdir(d)) if f.endswith(".json")} if os.path.isdir(d) else {}))' "$g" > "$out/$g/data.json"
  # Each package's assets/ (pack://<name>/<path>), where web/engine.js assetUrl looks.
  python3 -c 'import sys; sys.path.insert(0, "web"); from sources import game_packs
for n, d, rel in game_packs(sys.argv[1]): print(d + "\t" + rel)' "$g" | while IFS=$'\t' read -r d rel; do
    if [ -d "$d/assets" ]; then mkdir -p "$out/$g/$rel" && cp -r "$d/assets" "$out/$g/$rel/"; fi
  done
  # scenes/, prefabs/, animations/, tilesets/, particles/, vfx/, lang/ and input.yaml (and the
  # packages' data files) as YAML text in one scenes.json, as serve.py does.
  python3 -c 'import json, sys; sys.path.insert(0, "web"); from sources import game_scenes
print(json.dumps(game_scenes(sys.argv[1])))' "$g" > "$out/$g/scenes.json"
  # The rest of the game folder, listed in files.json for fs reads in the page's
  # in-memory folder, as `gay bundle --web` ships it (crates/gay/src/packages/bundle.rs web).
  python3 -c 'import json, sys; sys.path.insert(0, "web"); from sources import game_files
print(json.dumps(game_files(sys.argv[1])))' "$g" > "$out/$g/files.json"
  python3 -c 'import json, sys; print("\n".join(f for f, _ in json.load(open(sys.argv[1]))))' "$out/$g/files.json" | while read -r f; do
    [ -e "$out/$g/$f" ] || { mkdir -p "$(dirname "$out/$g/$f")" && cp "$g/$f" "$out/$g/$f"; }
  done
done
# The studio's game list: each game's title and about from its config (web/sources.py games_list).
python3 -c 'import json, sys; sys.path.insert(0, "web"); from sources import games_list
print(json.dumps(games_list("examples/games")))' > "$out/games.json"
python3 - "$out/index.html" "$site" <<'PY'
import re, sys
html = open('web/index.html').read()
if sys.argv[2] == '1':
    # A whole page on the website, in classic/ (the studio itself, edit.html,
    # is the folder's index.html, below): its links and scripts are the
    # folder's, and the header's name goes back to the site's home.
    for a, b in [('</title>', '</title>\n<base href="../">\n<meta name="ysweb-root" content="./">'),
                 ('<strong>GAY Engine</strong>', '<a href="/" class="home"><strong>GAY Engine</strong></a>')]:
        assert a in html, f'web/index.html has no {a}'
        html = html.replace(a, b, 1)
    import os
    os.makedirs(os.path.join(os.path.dirname(sys.argv[1]), 'classic'), exist_ok=True)
    open(os.path.join(os.path.dirname(sys.argv[1]), 'classic', 'index.html'), 'w').write(html)
    sys.exit()
head = re.search(r'<head>(.*)</head>', html, re.S).group(1)
body = re.search(r'<body>(.*)</body>', html, re.S).group(1)
head = '\n'.join(l for l in head.strip().splitlines()
                 if 'charset' not in l and 'name="viewport"' not in l)
head += '\n<meta name="claude:viewport-fit-sides" content="cover">\n<meta name="ysweb-root" content="./">'
open(sys.argv[1], 'w').write(head + '\n' + body.strip() + '\n')
PY
# The studio (edit.html#tumble: the scene editor as a whole page), and the
# classic studio's Scene mode (edit.html?studio). On the website it is also
# the folder's index.html, with the classic studio in classic/ for one
# release (docs/commands.md).
python3 - "$out/edit.html" "$site" <<'PY'
import os, sys
html = open('web/edit.html').read()
html = html.replace('</title>', '</title>\n<meta name="ysweb-root" content="./">', 1)
if sys.argv[2] == '1':
    a = 'id="classic" href="index.html"'
    assert a in html, f'web/edit.html has no {a}'
    html = html.replace(a, 'id="classic" href="classic/"', 1)
    open(os.path.join(os.path.dirname(sys.argv[1]), 'index.html'), 'w').write(html)
open(sys.argv[1], 'w').write(html)
PY
# The sketch (sketch.html, examples/sketch/main.ys): one main.ys beside its running game.
python3 - "$out/sketch.html" <<'PY'
import sys
html = open('web/sketch.html').read()
open(sys.argv[1], 'w').write(html.replace('</title>', '</title>\n<meta name="ysweb-root" content="./">', 1))
PY
find "$out" -type f | sort
