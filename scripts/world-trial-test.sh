#!/usr/bin/env bash
# scripts/world-trial-test.sh: trying a new version of a world beside the old
# one (docs/prelude/host.md, "Trying a new version"), with signed game
# packages downloaded and kept as a hub's are, and their saves on disk
# (crates/gay-packages/src/sandbox_storage.rs, crates/gay/src/host_saves.rs).
#
#   run 1: 1.0.0 opens and saves; a broken 3.0.0 tried beside it fails and
#          leaves the version floor alone; 2.0.0 tried beside it starts from
#          1.0.0's slots, both save, 2.0.0 is confirmed and saves again
#   run 2: 1.0.0 is refused (2.0.0 is the floor), then opens once with
#          "rollback" and finds the slots from before the update
#   run 3: the release statement gay bundle --sign wrote is read with http
#          "as" "release" and checked with the key 1.0.0 pinned; the one
#          written with 1.0.0 alone is refused as older
#          (docs/release-statements.md)
#   run 4: the world-update package (plugins/world-update) keeps 1.0.0 up to
#          date: 3.0.0 fails as it is tried and 1.0.0 plays on, then 2.0.0
#          takes 1.0.0's state over live and becomes the floor
#
# Signs with a test key (GAY_SIGNING_KEY) for example.org, whose DID document
# a local server gives (GAY_DID_WEB). Needs xvfb-run and python3; skips with
# a SKIP line without them (fails under CI, GAY_CI). xtask check --full runs it.
set -uo pipefail
cd "$(dirname "$0")/.."
bin=$(realpath "${GAY_ENGINE:-target/release/gay}")
skip() {
  echo "SKIP $1: $2"
  if [ -n "${GAY_CI:-}" ] && [ "$GAY_CI" != 0 ] && ! sed 's/#.*//' scripts/ci-skips.txt | awk '$1 != "ignored" {print $1}' | grep -qxF "$1"; then
    echo "FAIL $1: $2: under CI (GAY_CI) a missing prerequisite fails instead of skipping (scripts/ci-skips.txt)"
    exit 1
  fi
  exit 0
}
for t in xvfb-run python3; do
  command -v "$t" >/dev/null || skip world-trial "no $t (apt-get install xvfb python3)"
done
[ -x "$bin" ] || { echo "FAIL world-trial: no $bin (cargo build --release)"; exit 1; }

src=$(pwd)/scripts/world-trial-test
tmp=$(mktemp -d)
server=
cleanup() { [ -n "$server" ] && kill "$server" 2>/dev/null; rm -rf "$tmp"; }
trap cleanup EXIT
fails=0
check() { # check WHAT CONDITION...
  local what=$1; shift
  if "$@"; then echo "ok   $what"; else echo "FAIL $what"; fails=$((fails + 1)); fi
}

GAY_SIGNING_KEY=$(python3 -c 'import base64; print(base64.urlsafe_b64encode(bytes([7] * 32)).decode().rstrip("="))')
export GAY_SIGNING_KEY
mkdir -p "$tmp/srv/did/example.org"
for v in 1 2 3; do
  mkdir -p "$tmp/world$v"
  sed "s/'VERSION'/'$v.0.0'/" "$src/world.ys" > "$tmp/world$v/main.ys"
done
# 3.0.0 fails as it starts.
python3 - "$tmp/world3/main.ys" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
s = s.replace('defn init(env):\n  =>: hash-map("saves" get(env "saves" {}) "told" false)', "defn init(env):\n  die: 'v3 is broken'")
open(p, 'w').write(s)
PY
for v in 1 2 3; do
  from=; [ $v != 1 ] && from="--migrates-from 1.0.0"
  "$bin" bundle "$tmp/world$v" --out "$tmp/srv/v$v.gay" --sign $from >/dev/null || { echo "FAIL world-trial: bundling $v.0.0"; exit 1; }
  [ $v = 1 ] && cp "$tmp/srv/world.release.json" "$tmp/srv/old.release.json"
done
"$bin" pkg key show example.org > "$tmp/srv/did/example.org/did.json" 2>/dev/null
port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
python3 -m http.server -b 127.0.0.1 -d "$tmp/srv" "$port" >/dev/null 2>&1 &
server=$!
for _ in $(seq 50); do python3 -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:$port/v1.gay')" 2>/dev/null && break; sleep 0.1; done

export XDG_DATA_HOME=$tmp/data GAY_DID_WEB=http://127.0.0.1:$port/did
run() { # run MODE: the hub in that mode, under Xvfb
  mkdir -p "$tmp/hub$1"
  sed "s/PORT/$port/g; s/^MODE =: 1/MODE =: $1/" "$src/hub.ys" > "$tmp/hub$1/main.ys"
  timeout 60 xvfb-run -a "$bin" run "$tmp/hub$1" --mute > "$tmp/run$1.log" 2>&1
  check "run $1 quits by itself" [ $? = 0 ]
}
has() { grep -qF -- "$2" "$tmp/run$1.log"; }
slot() { tr -d '\n ' < "$store/saves/$1.json" 2>/dev/null; }

run 1
store=$(ls -d "$tmp/data/GAY Engine games"/*/ 2>/dev/null | head -1)
check "3.0.0 failed as it was tried" has 1 'w3 failed init()'
check "2.0.0 was tried after 3.0.0 failed (the floor stayed at 1.0.0)" has 1 'w2 hello {"hello" "2.0.0", "saves" {"a" "v1", "d" "v1"}}'
check "the confirm went through" has 1 'w2 confirm {"ok" true}'
check "what 1.0.0 saved while 2.0.0 was tried stays" [ "$(slot b)" = '"old"' ]
check "what 2.0.0 saved while tried is kept" [ "$(slot c)" = '"new"' ]
check "what 2.0.0 deleted while tried is gone" [ ! -e "$store/saves/d.json" ]
check "what 2.0.0 saved after the confirm is in the game's own folder" [ "$(slot e)" = '"after"' ]
check "no trial slots are left" [ -z "$(find "$store" -path '*/trial/*' -type f)" ]
check "2.0.0 is the floor, 1.0.0 the version to go back to" grep -q '"previous": *"1.0.0"' "$store/identity.json"

run 2
check "1.0.0 is refused once 2.0.0 is confirmed" has 2 'w1 refused game open: its saves: example.org/world 1.0.0 is older than 2.0.0'
check "1.0.0 comes back once, with the slots from before the update" has 2 'w1b hello {"hello" "1.0.0", "saves" {"a" "v1", "b" "old", "d" "v1"}}'
check "the floor is 1.0.0 again" grep -q '"version": *"1.0.0"' "$store/identity.json"
check "no rollback is left" bash -c "! grep -q previous '$store/identity.json'"

run 3
check "the release statement lists the three versions, checked with the pinned key" has 3 'world release {"did" "did:web:example.org", "key" "z'
check "newest first" has 3 '["3.0.0" "2.0.0" "1.0.0"]'
check "an older statement is refused" has 3 'old release http: the release statement: the release statement is older'

run 4
check "3.0.0 failed as it was tried, and 1.0.0 played on" has 4 'event {"world" "w", "event" "failed", "why" "init(): main.ys:22:3: v3 is broken'
check "2.0.0 took 1.0.0's state over" has 4 'event {"world" "w", "event" "switched", "shown" "w@2.0.0"}'
check "and was kept" has 4 'event {"world" "w", "event" "updated", "version" "2.0.0", "from" "1.0.0"}'
check "the shown world is 2.0.0, migrated from 1.0.0" has 4 '"migrated" "1.0.0"'
check "2.0.0 is the floor" grep -q '"version": *"2.0.0"' "$store/identity.json"
if [ "$fails" != 0 ]; then
  echo "--- run logs"; cat "$tmp"/run*.log | grep -v '^ALSA'
  exit 1
fi
echo "world-trial: all checks passed"
