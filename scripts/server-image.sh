#!/usr/bin/env bash
# gay-server's image (crates/gay-server/release.Dockerfile), for the release workflow and by hand.
#
#   scripts/server-image.sh DIR IMAGE [docker build options]
#       Build IMAGE from DIR, a gay-server download unpacked, and try it: an app mounted, one
#       copied in with FROM and COPY that keeps its data over a restart, and a clean stop.
#   scripts/server-image.sh --push VERSION IMAGE REPOSITORY
#       Push IMAGE as REPOSITORY:X.Y.Z, and as :X.Y and :latest unless git has a tag of a newer
#       version there: a fix for an old version doesn't move them back. Prints `pushed NAME`.
set -euo pipefail
cd "$(dirname "$0")/.."

# Is VERSION the newest of itself and the tags vX.Y.Z that match the pattern?
newest() {
  local tags
  tags=$(git tag --list "$2" | sed -n 's/^v\([0-9]*\.[0-9]*\.[0-9]*\)$/\1/p')
  [ "$(printf '%s\n' "$1" "$tags" | sort -V | tail -1)" = "$1" ]
}

if [ "${1:-}" = --push ]; then
  version=$2 image=$3 repository=$4 minor=${2%.*}
  tags=("$version")
  if newest "$version" "v$minor.*"; then tags+=("$minor"); fi
  if newest "$version" "v*"; then tags+=(latest); fi
  for t in "${tags[@]}"; do
    docker tag "$image" "$repository:$t"
    docker push --quiet "$repository:$t" >&2
    echo "pushed $repository:$t"
  done
  exit
fi

[ $# -ge 2 ] || { sed -n '2,/^set/p' "$0" | sed '$d; s/^# \{0,1\}//' >&2; exit 2; }
dir=$1 image=$2
shift 2
# No provenance from buildx: the release signs its own attestation of the image.
docker build --provenance=false -f crates/gay-server/release.Dockerfile -t "$image" "$@" "$dir"

name=gay-server-try-$$
trap 'docker rm -fv "$name" >/dev/null 2>&1 || true; docker volume rm -f "$name" >/dev/null 2>&1 || true; docker rmi -f "$name" >/dev/null 2>&1 || true' EXIT
fail() { echo "::error::$1"; docker logs "$name" 2>&1 | tail -20; exit 1; }
# start OPTIONS.. IMAGE: run it on a free port, and wait until it listens.
start() {
  docker run -d --name "$name" -p 127.0.0.1::8787 "$@" >/dev/null
  url=http://$(docker port "$name" 8787/tcp | head -1)
  for _ in $(seq 50); do
    docker logs "$name" 2>&1 | grep ' on http://' >/dev/null && return
    sleep 0.2
  done
  fail "the image doesn't start"
}
stop() {
  docker stop "$name" >/dev/null
  [ "$(docker inspect "$name" --format '{{.State.ExitCode}}')" = 0 ] || fail "it doesn't stop cleanly"
  docker rm -v "$name" >/dev/null
}

docker run --rm --entrypoint gay-server "$image" --version
docker run --rm --entrypoint gay-server "$image" licenses | grep 'THIRD-PARTY NOTICES' >/dev/null || fail "no notices"

start --read-only --tmpfs /tmp -v "$PWD/examples/server/hello:/app:ro" "$image"
[ "$(curl -fsS "$url/")" = "hello from YS" ] || fail "the mounted app doesn't answer"
stop
echo "ok: an app mounted at /app"

printf 'FROM %s\nCOPY . /app\n' "$image" | docker build -q -t "$name" -f - examples/server/server-leaderboard >/dev/null
start -e 'BOARDS={"*": {}}' -v "$name:/data" "$name"
curl -fsS -H 'content-type: application/json' -d '{"name": "ann", "score": 7}' "$url/boards/try/scores" >/dev/null || fail "no score taken"
stop
start -e 'BOARDS={"*": {}}' -v "$name:/data" "$name"
[[ "$(curl -fsS "$url/boards/try")" == *'"ann"'* ]] || fail "the score is gone after a restart"
stop
echo "ok: an app copied in, its data kept in /data"
