#!/usr/bin/env bash
# The tree-sitter grammar for YS (tree-sitter-ys/, docs/lsp.md "Syntax trees").
#
#   scripts/ys-grammar.sh build      # tree-sitter-ys/ys.so for ast-grep (sgconfig.yml): only a C compiler
#   scripts/ys-grammar.sh generate   # src/parser.c again after a change to grammar.js
#   scripts/ys-grammar.sh test       # the corpus tests, and every tracked .ys file parses with no error
#   scripts/ys-grammar.sh fix [PATHS]  # ast-grep's rules (tree-sitter-ys/rules) rewrite the files
#
# generate, test and fix run the tree-sitter and ast-grep command-line tools
# through npx (tree-sitter-cli and @ast-grep/cli from npm) unless they are installed.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=tree-sitter-ys
ts() { if command -v tree-sitter >/dev/null; then tree-sitter "$@"; else npx --yes tree-sitter-cli@0.25 "$@"; fi; }
sg() { if command -v ast-grep >/dev/null; then ast-grep "$@"; else npx --yes --package @ast-grep/cli ast-grep "$@"; fi; }
build() {
  "${CC:-cc}" -shared -fPIC -O2 -I "$dir/src" "$dir/src/parser.c" "$dir/src/scanner.c" -o "$dir/ys.so"
  echo "$dir/ys.so"
}
case "${1:-build}" in
  build) build ;;
  generate) (cd "$dir" && ts generate --abi 14) && build ;;
  test)
    (cd "$dir" && ts test)
    list=$(mktemp)
    git ls-files '*.ys' | sed "s|^|$PWD/|" > "$list"
    out=$(cd "$dir" && ts parse -q -s --paths "$list" 2>/dev/null || true)
    rm -f "$list"
    echo "$out" | grep -E 'ERROR|MISSING' || true
    echo "$out" | tail -1
    echo "$out" | tail -1 | grep -q 'failed parses: 0;'
    ;;
  fix)
    shift
    [ -f "$dir/ys.so" ] || build
    # Overlapping matches (a fix inside a fix) take another pass.
    for _ in 1 2 3; do sg scan --custom-languages allow -U "${@:-.}" | tail -1; done
    ;;
  *) sed -n '2,11p' "$0"; exit 2 ;;
esac
