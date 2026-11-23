#!/usr/bin/env bash
# Fuzz the YS front end and ysc with cargo-fuzz (libFuzzer), seeded with the
# repo's own YS: the games, the prelude, the editor, the front end's tests.
#
#   scripts/fuzz.sh                 # every target, 60 s each
#   scripts/fuzz.sh front 600       # one target for 10 minutes
#   scripts/fuzz.sh --seed-only     # just (re)build fuzz/corpus/
#
# Targets (fuzz/fuzz_targets/): front (ys-front: YAML, AST, Clojure),
# reader (ysc's Clojure reader), eval (YS compiled and run on ysc) and code
# (the Code tool's and LSP's lint/complete/def-of/refs).
#
# Needs a nightly toolchain and cargo-fuzz (installed when missing):
#   rustup toolchain install nightly --profile minimal
#   cargo install cargo-fuzz --locked
# A crash leaves its input in fuzz/artifacts/<target>/; replay it with
#   cargo +nightly fuzz run <target> fuzz/artifacts/<target>/crash-...
# then add it as a test next to the code it broke. See fuzz/README.md.
set -euo pipefail
cd "$(dirname "$0")/.."

if ! rustup run nightly rustc --version >/dev/null 2>&1; then
    rustup toolchain install nightly --profile minimal
fi
if ! cargo fuzz --version >/dev/null 2>&1; then
    cargo install cargo-fuzz --locked
fi

seed() {
    local c=fuzz/corpus
    mkdir -p "$c"/{front,eval,code,reader}
    local files
    files=$(ls games/*/*.ys games/*/src/*.ys src/prelude/*.ys editor/src/*.ys \
        src/*.ys crates/ys-front/tests/*.ys 2>/dev/null || true)
    for f in $files; do
        local name
        name=$(echo "$f" | tr '/' '_')
        for t in front eval code; do cp "$f" "$c/$t/$name"; done
    done
    # Small YS cases from the front end's golden tests.
    python3 - "$c" <<'PY'
import json, sys, hashlib, pathlib
c = pathlib.Path(sys.argv[1])
for g in ["crates/ys-front/tests/upstream.json", "crates/ys-front/tests/compile.json"]:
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
    # The reader gets the Clojure the front end makes of them.
    cargo run -q -p ys-front --example compile -- $files | python3 -c '
import sys, hashlib, pathlib
out = pathlib.Path(sys.argv[1])
for block in sys.stdin.read().split("=== ")[1:]:
    name, _, code = block.partition("\n")
    if not code.startswith("ERROR"):
        (out / (name.replace("/", "_") + ".clj")).write_text(code)
' "$c/reader"
}

if [[ "${1:-}" == "--seed-only" ]]; then seed; exit 0; fi
[[ -d fuzz/corpus/front ]] || seed

targets=(front reader eval code)
secs=60
if [[ $# -ge 1 ]]; then targets=("$1"); fi
if [[ $# -ge 2 ]]; then secs=$2; fi

for t in "${targets[@]}"; do
    echo "== fuzz $t for ${secs}s"
    (cd fuzz && cargo +nightly fuzz run "$t" "corpus/$t" -- \
        -max_total_time="$secs" -timeout=10 -rss_limit_mb=4096 -max_len=8192 \
        -dict=ys.dict -print_final_stats=1)
done
