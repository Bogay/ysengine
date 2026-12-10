#!/usr/bin/env bash
# Rebuild web/vendor/codemirror.mjs (the studio page's code editor, CodeMirror 6)
# from the versions pinned in web/vendor/codemirror-src/package.json, as one
# minified ES module, and gather the packages' licences into
# web/vendor/codemirror.LICENSE. Only needed when those versions change:
# the built file is checked in, so building the pages needs no npm.
set -euo pipefail
cd "$(dirname "$0")/../web/vendor/codemirror-src"
npm ci --no-audit --no-fund
npx esbuild entry.mjs --bundle --format=esm --minify --legal-comments=none \
  --outfile=../codemirror.mjs
{
  echo "web/vendor/codemirror.mjs bundles these packages (scripts/vendor-codemirror.sh):"
  for d in node_modules/@codemirror/* node_modules/@lezer/* node_modules/crelt node_modules/style-mod node_modules/w3c-keyname node_modules/@marijn/*; do
    [ -f "$d/package.json" ] || continue
    node -p "const p=require('./$d/package.json'); p.name+' '+p.version+' ('+p.license+')'"
  done
  for d in node_modules/@codemirror/* node_modules/@lezer/* node_modules/crelt node_modules/style-mod node_modules/w3c-keyname node_modules/@marijn/*; do
    [ -f "$d/LICENSE" ] || continue
    echo; echo "---- $(basename "$d") ----"; cat "$d/LICENSE"
  done
} > ../codemirror.LICENSE
ls -l ../codemirror.mjs
