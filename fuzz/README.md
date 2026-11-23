# Fuzzing the YS front end and ysc

The editor's Code tool, the LSP (`gay-engine lsp`), the REPL, plugins and
hosted games all hand YS to ys-front and ysc, often half-typed. A panic there
takes the editor or the language server down with it, so they should only
ever return errors. These cargo-fuzz targets look for inputs that panic:

| target | what it runs |
| --- | --- |
| `front` | `ys_front::read`, `compile` and `compile_blocks_mapped`: YAML scanner and parser, composer, resolver, Clojure output |
| `reader` | ysc's Clojure reader (`read_all_with_positions`, `read_all_with_offsets`) |
| `eval` | `ysc_host::Instance::eval_within`: compile and run on a fresh runtime, 20 ms limit |
| `code` | `ysc_host::code::request` with the prelude: `lint`, `complete`, `def-of`, `refs` |

## Running

```bash
scripts/fuzz.sh              # every target for 60 s (just fuzz)
scripts/fuzz.sh eval 600     # one target for 10 minutes
```

It needs nightly Rust and cargo-fuzz, and installs both when they are
missing. The first run seeds `fuzz/corpus/<target>/` with the repo's own YS
(games, prelude, editor, the front end's 945 golden cases; the reader gets
their Clojure) and `fuzz/ys.dict` gives libFuzzer YS tokens. Corpus, crashes
(`fuzz/artifacts/`) and builds stay out of git. The engine itself still
builds on stable: `fuzz/` is its own workspace.

There is no CI job; run it after changing the front end or the runtime.

## When it finds a crash

```bash
cd fuzz
cargo +nightly fuzz run eval artifacts/eval/crash-<hash>   # replay it
cargo +nightly fuzz tmin eval artifacts/eval/crash-<hash>  # make it smaller
```

Fix it, then add the input as a test beside the code it broke (the
`no_panic` tests in `crates/ys-front/tests/front.rs`, `crates/ysc/tests/runtime.rs`
and `crates/ysc-host/tests/`), so `cargo test` keeps it fixed on stable.

Expected and not bugs: errors, "stack overflow" errors (ysc's stack budget),
time-limit errors. A libFuzzer timeout or out-of-memory report is worth a
look: ysc should stop a runaway program with its time limit.
