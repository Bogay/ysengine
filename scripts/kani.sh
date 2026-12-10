#!/usr/bin/env bash
# Kani proofs: the model checker tries every input up to a size, so a proof
# that passes holds for all of them, not just the ones a test or the fuzzer
# picked. The proofs live beside the code, in `#[cfg(kani)] mod proofs`:
#
#   crates/gay-ys/src/reader.rs     a \u escape never panics and reads hex right
#
#   scripts/kani.sh                 # every proof (scripts/check.sh --full)
#   scripts/kani.sh gay-ys unicode  # one crate's proofs matching a name
#
# Needs Kani (installed when missing, about 2 minutes):
#   cargo install --locked kani-verifier && cargo kani setup
# Keep each proof small (a few bytes of input): CBMC's time and memory grow
# fast with loop bounds. See fuzz/README.md, "Proofs".
set -euo pipefail
cd "$(dirname "$0")/.."

if ! cargo kani --version >/dev/null 2>&1; then
    cargo install --locked kani-verifier
    cargo kani setup
fi

crates=(gay-ys)
filter=()
if [ $# -gt 0 ]; then
    crates=("$1")
    [ $# -gt 1 ] && filter=(--harness "$2")
fi
mkdir -p out/kani
rc=0
for c in "${crates[@]}"; do
    echo "== $c"
    log="out/kani/$c.log"
    ok=1
    cargo kani -p "$c" --lib "${filter[@]}" --output-format terse >"$log" 2>&1 || ok=0
    grep -E "Checking harness|VERIFICATION:|Complete -|^error|out of memory" "$log" || true
    [ $ok = 1 ] || { rc=1; echo "(full output: $log)"; }
done
exit $rc
