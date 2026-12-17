#!/usr/bin/env bash
# Run each built-in plugin's tests (plugins/<name>/tests/*.ys), and check
# that games which vendor a copy (examples/games/*/plugins/<name>/) match it.
#
#   scripts/test-packages.sh                  every package
#   scripts/test-packages.sh procgen          one package
#
# `gay test` runs a game folder, so each package is copied into a
# throwaway game (a stub main.ys, the package in plugins/<name>/ and its
# tests in tests/), the way a game that uses it would load it.
set -euo pipefail
cd "$(dirname "$0")/.."
bin=${GAY_ENGINE:-./target/release/gay}
names=("$@")
if [ ${#names[@]} = 0 ]; then
  for d in plugins/*/; do [ -d "$d" ] && names+=("$(basename "$d")"); done
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
status=0
for name in "${names[@]}"; do
  pkg=plugins/$name
  [ -d "$pkg" ] || { echo "FAIL $name: no $pkg"; status=1; continue; }
  # Vendored copies must be the package as it is here.
  for copy in examples/games/*/plugins/"$name"; do
    [ -d "$copy" ] || continue
    if ! diff -r -x tests "$pkg" "$copy" >/dev/null; then
      echo "FAIL $name: $copy differs from $pkg (copy it again: rm -r $copy && cp -r $pkg $copy && rm -r $copy/tests)"
      diff -r -x tests "$pkg" "$copy" | head -n 20
      status=1
    fi
  done
  [ -d "$pkg/tests" ] || continue
  game=$tmp/$name
  mkdir -p "$game/plugins"
  # The YS half of a native plugin (crates/gay-<name>) can't be a game's own folder of that name:
  # the stub asks for the built-in one, which is this folder as the engine was built with it.
  native=0
  [ -d "crates/gay-$name" ] && native=1
  if [ $native = 0 ]; then
    cp -r "$pkg" "$game/plugins/$name"
    rm -rf "$game/plugins/$name/tests"
  fi
  # The built-in plugins its plugin.yaml requires (one line: requires: [a, b]).
  deps=$(sed -n 's/^requires: *\[\(.*\)\].*/\1/p' "$pkg/plugin.yaml" | tr ',' ' ')
  for dep in $deps; do
    [ -d "plugins/$dep" ] && [ ! -d "$game/plugins/$dep" ] || continue
    cp -r "plugins/$dep" "$game/plugins/$dep"
    rm -rf "$game/plugins/$dep/tests"
  done
  cp -r "$pkg/tests" "$game/tests"
  cat > "$game/main.ys" <<'YS'
!ys-0
# A stub game for a package's tests (scripts/test-packages.sh).
defn init(env): hash-map("seed" env.seed)
defn update(s in): s
defn view(s): vector()
YS
  # A game loads only the plugins its config requires.
  printf 'defn config()::\n  engine: "0.3"\n  requires: [%s]\n' "$(echo "$name" $deps | tr -s ' ' | sed 's/ /, /g')" >> "$game/main.ys"
  if "$bin" test "$game"; then
    echo "ok $name"
  else
    echo "FAIL $name"
    status=1
  fi
done
exit $status
