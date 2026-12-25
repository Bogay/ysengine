#!/bin/sh
# The website's API reference: reads the prelude and the engine's plugins with
# `gay doc --json` and writes the pages' parts into website/content/api/, which
# website/main.ys shows under /doc/. The page renderer is this checkout's, the
# functions are those of the gay program it runs.
#   scripts/website-api.sh [GAY]     GAY is target/release/gay without it
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
gay=${1:-$root/target/release/gay}
out=$root/website/content/api
json=$(mktemp)
trap 'rm -f "$json"' EXIT
"$gay" doc --json > "$json"
rm -rf "$out"
"$gay" script "$root/crates/gay-devtools/src/doc/site.ys" --website "$out" "$json"
echo "API reference: $(find "$out" -name '*.json' | wc -l) pages of $("$gay" --version) in website/content/api."
