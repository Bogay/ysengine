#!/usr/bin/env bash
# Run each built-in package's tests (packages/<name>/tests/*.ys), and check
# that games which vendor a copy (games/*/plugins/<name>/) match it.
#
#   scripts/test-packages.sh                  every package
#   scripts/test-packages.sh procgen          one package
#
# `gay-engine test` runs a game folder, so each package is copied into a
# throwaway game (a stub main.ys, the package in plugins/<name>/ and its
# tests in tests/), the way a game that uses it would load it.
set -euo pipefail
cd "$(dirname "$0")/.."
bin=${GAY_ENGINE:-./target/release/gay-engine}
names=("$@")
if [ ${#names[@]} = 0 ]; then
  for d in packages/*/; do [ -d "$d" ] && names+=("$(basename "$d")"); done
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
status=0
for name in "${names[@]}"; do
  pkg=packages/$name
  [ -d "$pkg" ] || { echo "FAIL $name: no $pkg"; status=1; continue; }
  # Vendored copies must be the package as it is here.
  for copy in games/*/plugins/"$name"; do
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
  cp -r "$pkg" "$game/plugins/$name"
  rm -rf "$game/plugins/$name/tests"
  # The built-in packages its plugin.yaml requires (one line: requires: [a, b]).
  for dep in $(sed -n 's/^requires: *\[\(.*\)\].*/\1/p' "$pkg/plugin.yaml" | tr ',' ' '); do
    [ -d "packages/$dep" ] && [ ! -d "$game/plugins/$dep" ] || continue
    cp -r "packages/$dep" "$game/plugins/$dep"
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
  if "$bin" test "$game"; then
    echo "ok $name"
  else
    echo "FAIL $name"
    status=1
  fi
done
exit $status
