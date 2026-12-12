#!/usr/bin/env bash
# The register VM (crates/gay-ys/src/vm.rs, the default) against the tree
# evaluator (GAY_YSC_VM=0, kept for one release): the same results, errors,
# pictures and states.
#
#   scripts/vm-parity.sh [--ticks N] [--no-tests] [DIR[:INPUT.jsonl] ...]
#
# 1. ysc's own tests on the tree evaluator (cargo test runs them on the VM).
# 2. Every game, editor and plugin test suite (gay test) on the tree
#    evaluator.
# 3. Each game (DIR, default games/*) run headless for N ticks (default 300)
#    on both cores: the final picture and state must match byte for byte.
#    The input is INPUT, else the game's bench.jsonl or demo.jsonl, else none.
#
# Exits 1 if anything differs or fails. Logs go to out/vm-parity/.
set -u
cd "$(dirname "$0")/.."
ticks=300
tests=1
dirs=()
while [ $# -gt 0 ]; do
  case "$1" in
    --ticks) ticks=$2; shift 2 ;;
    --no-tests) tests=0; shift ;;
    -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
    *) dirs+=("$1"); shift ;;
  esac
done
[ ${#dirs[@]} = 0 ] && for d in games/*/; do dirs+=("${d%/}"); done

out=out/vm-parity
mkdir -p "$out"
rc=0
bin=target/release/gay
cargo build --release --quiet || exit 1

if [ $tests = 1 ]; then
  echo "== ysc tests on the tree evaluator"
  if ! GAY_YSC_VM=0 cargo test --release --quiet -p gay-ys --features cli >"$out/ysc-tests.log" 2>&1; then
    echo "FAIL ysc tests (see $out/ysc-tests.log)"; rc=1
  fi
  echo "== game and editor tests on the tree evaluator"
  for d in games/*/ editor/; do
    [ -d "$d/tests" ] || continue
    d=${d%/}
    log="$out/test-$(echo "$d" | tr / -).log"
    if ! GAY_YSC_VM=0 "$bin" test "$d" >"$log" 2>&1; then
      echo "FAIL $d (see $log)"; rc=1
    fi
  done
  echo "== built-in plugin tests on the tree evaluator"
  if ! GAY_YSC_VM=0 GAY_ENGINE="$bin" scripts/test-packages.sh >"$out/test-plugins.log" 2>&1; then
    echo "FAIL plugin tests (see $out/test-plugins.log)"; rc=1
  fi
fi

echo "== pictures and states, $ticks ticks, tree evaluator vs VM"
same=0
checked=0
for arg in "${dirs[@]}"; do
  dir=${arg%%:*}
  input=""
  if [ "$arg" != "$dir" ]; then input=${arg#*:}
  elif [ -f "$dir/bench.jsonl" ]; then input=$dir/bench.jsonl
  elif [ -f "$dir/demo.jsonl" ]; then input=$dir/demo.jsonl
  fi
  [ -f "$dir/main.ys" ] || continue
  name=$(basename "$dir")
  checked=$((checked + 1))
  for vm in 0 1; do
    args=(shot "$dir" --ticks "$ticks" --out "$out/$name-$vm.png" --state "$out/$name-$vm.json")
    [ -n "$input" ] && args+=(--input "$input")
    GAY_YSC_VM=$vm "$bin" "${args[@]}" >"$out/$name-$vm.log" 2>&1
    echo $? >"$out/$name-$vm.rc"
    # The run's own lines (errors and what it printed), without timings.
    grep -vE 'updates in|^saved ' "$out/$name-$vm.log" >"$out/$name-$vm.out" || true
  done
  diffs=()
  cmp -s "$out/$name-0.rc" "$out/$name-1.rc" || diffs+=(exit)
  cmp -s "$out/$name-0.png" "$out/$name-1.png" || diffs+=(picture)
  cmp -s "$out/$name-0.json" "$out/$name-1.json" || diffs+=(state)
  cmp -s "$out/$name-0.out" "$out/$name-1.out" || diffs+=(output)
  if [ ${#diffs[@]} = 0 ]; then
    same=$((same + 1))
  else
    echo "DIFF $dir: ${diffs[*]} (see $out/$name-*)"; rc=1
  fi
done
echo "$same of $checked games the same"
exit $rc
