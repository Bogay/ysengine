#!/usr/bin/env bash
# Performance regression check: build the engine in release mode, then time
# every game in games/ and the boundary cases headlessly and compare them with
# the baseline (perf/baseline-ysc.json, or perf/baseline.json on libys). Exits 1 if a case got slower than the tolerance.
#
#   scripts/perf.sh                     # check (about 2 minutes)
#   scripts/perf.sh --only pong,sparks  # only cases whose name contains these
#   scripts/perf.sh --only particles    # the particle evaluator probe (no YS)
#   scripts/perf.sh --update            # re-measure and rewrite the baseline
#   scripts/perf.sh --gpu               # also GPU ms per frame per game (shown, not compared)
#
# Any other `gay-engine bench` flag works too: --tolerance PCT, --runs N,
# --ticks N, --warmup N, --absolute, --baseline FILE. See docs/performance.md.
# On ysc (the default) it compares with perf/baseline-ysc.json; --runtime libys
# measures libys against perf/baseline.json.
set -euo pipefail
cd "$(dirname "$0")/.."
libys=0
for a in "$@"; do if [ "$a" = libys ] || [ "$a" = --runtime=libys ]; then libys=1; fi; done
if [ "${GAY_ENGINE_RUNTIME:-}" = libys ]; then libys=1; fi
if [ $libys = 1 ] && ! ls lib/libys.* >/dev/null 2>&1 && [ -z "${YS_LIBYS:-}" ]; then
  echo "no libys in ./lib: run scripts/get-libys.sh first" >&2
  exit 2
fi
cargo build --release --quiet
exec ./target/release/gay-engine bench "$@"
