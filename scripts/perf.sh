#!/usr/bin/env bash
# Performance regression check: build the engine in release mode, then time
# every game in games/ and the boundary cases headlessly and compare them with
# perf/baseline.json. Exits 1 if a case got slower than the tolerance.
#
#   scripts/perf.sh                     # check (about 2 minutes)
#   scripts/perf.sh --only pong,sparks  # only cases whose name contains these
#   scripts/perf.sh --update            # re-measure and rewrite the baseline
#
# Any other `gay-engine bench` flag works too: --tolerance PCT, --runs N,
# --ticks N, --warmup N, --absolute, --baseline FILE. See docs/performance.md.
# --runtime ysc measures the engine's own runtime against perf/baseline-ysc.json
# (libys: perf/baseline.json).
set -euo pipefail
cd "$(dirname "$0")/.."
ysc=0
for a in "$@"; do [ "$a" = ysc ] && ysc=1; done
[ "${GAY_ENGINE_RUNTIME:-}" = ysc ] && ysc=1
if [ $ysc = 0 ] && ! ls lib/libys.* >/dev/null 2>&1 && [ -z "${YS_LIBYS:-}" ]; then
  echo "no libys in ./lib: run scripts/get-libys.sh first" >&2
  exit 2
fi
cargo build --release --quiet
exec ./target/release/gay-engine bench "$@"
