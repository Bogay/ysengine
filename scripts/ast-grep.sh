#!/usr/bin/env bash
# ast-grep with the repo's YS grammar (crates/tree-sitter-ys/README.md):
#   scripts/ast-grep.sh run -l ys -p 'get($M "hp")'
# Not a just recipe: just would let the shell expand the pattern's $NAME.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
src="$root/crates/tree-sitter-ys/src"
lib="$root/out/tree-sitter-ys.so"

command -v ast-grep >/dev/null || { echo "ast-grep.sh: no ast-grep (npm i -g @ast-grep/cli)" >&2; exit 1; }
[ $# -gt 0 ] || { echo "usage: scripts/ast-grep.sh run|scan ARGS.. (ast-grep's own)" >&2; exit 2; }
if [ "$src/parser.c" -nt "$lib" ] || [ "$src/scanner.c" -nt "$lib" ]; then
    mkdir -p "$root/out"
    "${CC:-cc}" -shared -fPIC -O2 -I "$src" "$src/parser.c" "$src/scanner.c" -o "$lib"
fi

command="$1"
shift
# ast-grep loads a custom language only when told to: this one is built from the source above.
exec ast-grep "$command" --config "$root/sgconfig.yml" --custom-languages allow "$@"
