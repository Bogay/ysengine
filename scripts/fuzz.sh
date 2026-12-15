#!/usr/bin/env bash
# Fuzz every kind of outside input with cargo-fuzz (libFuzzer): one target
# per crates/gay-formats/src/load.rs InputKind, each a case in crates/fuzz-cases.
#
#   scripts/fuzz.sh                    # every target, 60 s each
#   scripts/fuzz.sh front 600          # one target for 10 minutes
#   scripts/fuzz.sh --all 30 --jobs 4  # every target 30 s, 4 at a time
#   scripts/fuzz.sh --all 30 lang fs   # only these, 30 s each
#   scripts/fuzz.sh --seed-only        # just (re)build fuzz/corpus/
#   scripts/fuzz.sh --list             # the targets
#
# A crash (a panic, or a case's check that failed) leaves its input in
# fuzz/artifacts/<target>/. With --all it is also copied to
# fuzz/regressions/<target>/ and the script exits 1: fix the bug, then
# commit that file, and `cargo test -p gay-fuzz-cases` keeps it fixed.
# Timeouts and out-of-memory reports are kept the same way. Logs go to
# out/fuzz/<target>.log.
#
# Needs a nightly toolchain and cargo-fuzz (installed when missing):
#   rustup toolchain install nightly --profile minimal
#   cargo install cargo-fuzz --locked
# See fuzz/README.md.
set -euo pipefail
cd "$(dirname "$0")/.."

if ! rustup run nightly rustc --version >/dev/null 2>&1; then
    rustup toolchain install nightly --profile minimal
fi
if ! cargo fuzz --version >/dev/null 2>&1; then
    cargo install cargo-fuzz --locked
fi

targets() { cargo run -q --release -p gay-fuzz-cases --example seed -- --list; }

seed() {
    local c=fuzz/corpus
    mkdir -p "$c"
    cargo run -q --release -p gay-fuzz-cases --example seed -- "$c" "$@"
    # The reader also gets the Clojure the front end makes of the repo's YS.
    local files
    files=$(ls games/*/*.ys games/*/src/*.ys src/prelude/*.ys editor/src/*.ys \
        src/*.ys crates/gay-ys-front/tests/*.ys 2>/dev/null || true)
    cargo run -q -p gay-ys-front --example compile -- $files | python3 -c '
import sys, pathlib
out = pathlib.Path(sys.argv[1])
for block in sys.stdin.read().split("=== ")[1:]:
    name, _, code = block.partition("\n")
    if not code.startswith("ERROR"):
        (out / (name.replace("/", "_") + ".clj")).write_text(code)
' "$c/reader"
    # Small YS cases from the front end's golden tests.
    python3 - "$c" <<'PY'
import json, sys, hashlib, pathlib
c = pathlib.Path(sys.argv[1])
for g in ["crates/gay-ys-front/tests/upstream.json", "crates/gay-ys-front/tests/compile.json"]:
    p = pathlib.Path(g)
    if not p.exists():
        continue
    data = json.loads(p.read_text())
    items = data.values() if isinstance(data, dict) else data
    for it in items:
        src = it.get("ys") or it.get("src") or it.get("input") if isinstance(it, dict) else None
        if isinstance(src, str):
            h = hashlib.sha1(src.encode()).hexdigest()[:16]
            for t in ["front", "eval"]:
                (c / t / f"golden-{h}").write_text(src)
PY
}

all=0
jobs=1
secs=60
args=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --seed-only) seed; exit 0 ;;
        --list) targets; exit 0 ;;
        --all) all=1; if [[ "${2:-}" =~ ^[0-9]+$ ]]; then secs=$2; shift; fi ;;
        --jobs) jobs=$2; shift ;;
        -h|--help) sed -n '2,22p' "$0"; exit 0 ;;
        *) args+=("$1") ;;
    esac
    shift
done
mapfile -t list < <(targets)
if [[ $all = 1 && ${#args[@]} -ge 1 ]]; then
    list=("${args[@]}")
else
    if [[ ${#args[@]} -ge 1 ]]; then list=("${args[0]}"); fi
    if [[ ${#args[@]} -ge 2 ]]; then secs=${args[1]}; fi
fi
[[ -d fuzz/corpus/front ]] || seed
for t in "${list[@]}"; do
    [[ -d fuzz/corpus/$t ]] || seed "$t"
done

# Build every target first (one cargo build), so the runs only fuzz.
(cd fuzz && cargo +nightly fuzz build -O --debug-assertions -s none >/dev/null)

mkdir -p out/fuzz
# fuzz_one TARGET: run it for $secs; on a crash keep the input.
fuzz_one() {
    local t=$1 dict=() log="out/fuzz/$1.log"
    case "$t" in front|eval|code|reader) dict=(-dict=ys.dict) ;; esac
    if (cd fuzz && cargo +nightly fuzz run -O --debug-assertions -s none "$t" "corpus/$t" -- \
        -max_total_time="$secs" -timeout=10 -rss_limit_mb=4096 -max_len=65536 \
        "${dict[@]}" -print_final_stats=1) >"$log" 2>&1; then
        echo "ok    $t"
    else
        local crash
        crash=$(grep -oE 'artifacts/[^ ]+/(crash|timeout|oom|leak)-[0-9a-f]+' "$log" | tail -n 1 || true)
        if [[ -n "$crash" && -f "fuzz/$crash" ]]; then
            mkdir -p "fuzz/regressions/$t"
            cp "fuzz/$crash" "fuzz/regressions/$t/"
            echo "FAIL  $t: fuzz/regressions/$t/$(basename "$crash") (log $log)"
        else
            echo "FAIL  $t (log $log)"
        fi
        return 1
    fi
}
export -f fuzz_one
export secs

if [[ $all = 1 || ${#args[@]} = 0 ]]; then
    rm -f out/fuzz/*.log
    echo "fuzzing ${#list[@]} targets for ${secs}s each, $jobs at a time"
    printf '%s\n' "${list[@]}" | xargs -P "$jobs" -I{} bash -c 'fuzz_one "$1"' _ {}
else
    fuzz_one "${list[0]}"
    tail -n 20 "out/fuzz/${list[0]}.log"
fi
