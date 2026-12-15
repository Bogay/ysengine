# Fuzzing every kind of outside input

Everything the engine reads from outside (YS source, game files, saves, `fs`
reads, HTTP answers, relay messages, tokens, assets, rich text...) should
only ever give an error, never a panic, a hang or a wrong answer. Each kind is
one variant of `InputKind` in `crates/gay-formats/src/load.rs`, and each has a fuzz case:

| piece | what it does |
| --- | --- |
| `crates/gay-formats/src/load.rs`, `crates/gay-formats/src/load_media.rs`, `crates/gay-formats/src/load_archive.rs` | the loader: the only code that parses outside input. Each parser is a `Fuzzable` type, read with `load::<T>(input)`. |
| `clippy.toml` | the raw parsers (`serde_json::from_*`, `serde_yaml_ng::from_*`, image, font and sound decoding, zip and tar archives) are `disallowed_methods`: `scripts/check.sh --full` (the parse-guard step) fails on a call outside the loader, on an `allow` of that lint outside the files it lists, and on the parses clippy can't see (`str::parse::<Value>()`, rodio's `Decoder::try_from`). JSON the engine wrote itself goes through `load::trusted_json`. |
| `crates/fuzz-cases` | `run(kind, bytes)`: one case per kind, in a `match` with no `_` arm, so a new `InputKind` doesn't compile until it has a case. It runs the engine's own loader and then what the engine does next: the prelude for scenes, prefabs, clips, tilesets, particles, effect files, input maps, lang tables, plugin manifests (and the lines that hand them to the game), package lock files (read, written, read again) and package archives (every path stays inside the package), saves, fs and http answers and rich text; the relay's decoder; the mesh (and `mesh-make` vertex data), atlas, font and sound loaders; particle files also through the renderer's `gay-particles`. `seeds(kind)` lists its seed files. |
| `fuzz/fuzz_targets/<name>.rs` | one cargo-fuzz target per kind, named `InputKind::name()`; each calls `run`. |
| `fuzz/seeds/<name>/` | hand-written seeds, for kinds the repo has no files of. |
| `fuzz/regressions/<name>/` | crashes the fuzzer found, kept once fixed. |

`cargo test -p gay-fuzz-cases` (part of `scripts/check.sh`, on stable) checks
that every kind has a target and seeds, runs a dozen seeds of each through
its case, and runs every saved crash again.

Besides panics, some cases check answers (a failed check is reported like a
crash):

- checkers are total: `particle-check`, `anim-check`, `tl-check` and
  `tileset-check` list problems for any data and never throw, and a file they
  pass then runs (an emitter steps, a clip samples, a grid resolves);
- rich text never throws (an unknown tag stays text), and
  `rich-plain(rich-escape(s))` is `s`;
- reading an `fs` or `http` answer in YS never throws;
- a relay message comes back the same through `encode` and `decode`, as every
  machine's own input does;
- bytes a wasm plugin hands back (`wasm-answer`) that decode encode back to the
  same bytes, and become a YS value and back.

Plugins have three cases: `plugin-call` chains calls to the native plugins'
functions (each a name, a 0 byte and its arguments in gay-guest-abi bytes; `:$`
is the previous answer, `:$0`..`:$7` an earlier one), `wasm-module` loads any
module as a `kind: wasm` plugin and calls what it exports, and `wasm-answer`
reads the bytes such a module answers with. Each call has a 250 ms limit, as a
game's update does. `scripts/fuzz-seeds-plugin-call.py` writes the
`plugin-call` and `wasm-answer` seeds.

## Running

```bash
scripts/fuzz.sh                    # every target for 60 s, one after another (just fuzz)
scripts/fuzz.sh particles 600      # one target for 10 minutes
scripts/fuzz.sh --all 30 --jobs 4  # every target 30 s, 4 at a time (check.sh --full does this)
scripts/fuzz.sh --list             # the targets
scripts/soak.py --fuzz 2           # the soak test, fuzzing 2 targets at a time all along
```

It needs nightly Rust and cargo-fuzz, and installs both when they are
missing. The first run seeds `fuzz/corpus/<target>/` from `seeds(kind)`
(games, the prelude, the editor, assets, `fuzz/seeds/`), compiles the repo's
YS to Clojure for the `reader` target, and adds the front end's golden cases.
`fuzz/ys.dict` gives libFuzzer YS tokens for the YS targets. Corpus, crashes
(`fuzz/artifacts/`), coverage and builds stay out of git. The engine itself
still builds on stable: `fuzz/` is its own workspace.

`FUZZ_SECS=120 scripts/check.sh --full` fuzzes longer in the check.
`FUZZ_CASES_VERBOSE=1 cargo test -p gay-fuzz-cases -- --nocapture` prints
what each YS call answered, to see that a case gets past the first errors.

## When it finds a crash

`scripts/fuzz.sh --all` copies the input to `fuzz/regressions/<target>/` and
fails. Then:

```bash
cd fuzz
cargo +nightly fuzz run particles regressions/particles/crash-<hash>   # replay it
cargo +nightly fuzz tmin particles regressions/particles/crash-<hash>  # make it smaller
```

Fix the bug and commit the file: `cargo test -p gay-fuzz-cases` keeps it
fixed on stable. For a bug in gay-ys-front or ysc, also add the input as a test
beside the code it broke (the `no_panic` tests in
`crates/gay-ys-front/tests/front.rs`, `crates/gay-ys/tests/runtime.rs` and
`crates/gay-ys-host/tests/`).

A panic inside a third-party decoder (symphonia, behind rodio) is caught by
wrapping the call in `load::catching`, which makes it a load error and keeps
it out of crash.log; prefer a real check before the call where one is easy.

Expected and not bugs: errors, "stack overflow" errors (ysc's stack budget),
time-limit errors from code the fuzzer wrote (the `eval` and `code` targets).
A libFuzzer timeout or out-of-memory report is worth a look: ysc should stop a
runaway program with its time limit, and a loader should refuse a size it
can't hold (as the LSP's Content-Length does).

## Adding a kind of input

1. Add a variant to `InputKind` in `crates/gay-formats/src/load.rs`, and read the input with a
   `Fuzzable` type there (or in `crates/gay-formats/src/load_media.rs`).
2. `crates/fuzz-cases` no longer compiles: add its case to `run` and its
   seeds to `seeds`.
3. Add `fuzz/fuzz_targets/<name>.rs` and its `[[bin]]` in `fuzz/Cargo.toml`
   (copy another one), and seeds in `fuzz/seeds/<name>/` if the repo has no
   files of it. `cargo test -p gay-fuzz-cases` says what is missing.

## The browser's side

The page's own JavaScript around the engine's checks, `web/fs.js` and
`web/http.js`, is fuzzed by `web/fuzz.test.mjs`: random `fs` and `http`
effects with a fake fetch, checking that it never throws, answers every
request, keeps folder paths clean and only fetches the hosts config() lists.
check.sh runs it with the other `web/*.test.mjs` (3000 rounds); for longer,
`FUZZ_ROUNDS=50000 FUZZ_SEED=7 node web/fuzz.test.mjs` (about a minute). It
needs `scripts/build-web.sh engine`.

## Proofs, Miri and model tests

The fuzzer tries many inputs; a few small pieces are checked for all of them:

- **Kani** (`scripts/kani.sh`, `just kani`, in `scripts/check.sh --full`, about a
  minute): proofs beside the code, in `#[cfg(kani)] mod proofs`. A proof tries
  every input up to a size: ysc's reader on any `\u` escape in any bytes
  (`crates/gay-ys/src/reader.rs`; the first try found a panic the fuzzer had
  missed). Keep a proof to a few bytes of input and a pure function that
  doesn't allocate: CBMC ran out of memory on gay-ys-front's radix numbers even
  at two digits (a test tries every value below 40 000 in every radix
  instead), and code that reaches ysc's `Value` comparisons hits a Kani
  compiler bug (an intrinsic it doesn't support yet), so ysc's map has a
  model test instead.
- **Model test** (`crates/gay-ys/tests/map_model.rs`, proptest, in the normal
  tests): any run of inserts and removes on ysc's map, across the switch from
  the small form to the big one (#252), gives what a vector of pairs gives.
- **Sandbox properties** (`src/sandbox_tests.rs`, proptest, in the normal
  tests): any path a game sends to `fs` (plain or `user://`, with dots,
  backslashes, drive letters, NULs, encodings, and symlinks leading out to a
  folder, a file, the folder above or a target that does not exist yet)
  changes and shows nothing outside its folder, and any url the `http` check
  lets through reaches a listed host as ureq's own `http::Uri` reads it.
- **loom** (`scripts/loom.sh`, in `--full`): `crates/loom-tests` includes
  `crates/gay-formats/src/slots.rs` (the relay's count of open connections, taken by the accept
  loop and dropped by connection threads) and runs it under every
  interleaving loom tries. The rest of the relay's shared state is one
  `Mutex` around the rooms; no code holds it and the slot count's at once.
- **Miri** (`scripts/miri.sh`, `just miri`, in `--full`, about a minute): the
  only `unsafe` we own is ysc's counting allocator; `crates/gay-ys/tests/miri.rs`
  runs it and a small program in Miri, which stops on undefined behaviour.

## Coverage

To see which parts of a loader the corpus reaches (and which parsers the
fuzzer barely touches), build the targets with coverage and run the corpus
through them. cargo-fuzz does both:

```bash
rustup component add llvm-tools-preview --toolchain nightly
cd fuzz
cargo +nightly fuzz coverage particles corpus/particles
# The report: per file, then line by line for one file.
LLVM=$(rustc +nightly --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin
$LLVM/llvm-cov report target/x86_64-unknown-linux-gnu/coverage/x86_64-unknown-linux-gnu/release/particles \
    -instr-profile=coverage/particles/coverage.profdata -ignore-filename-regex='/.cargo/|rustc/'
$LLVM/llvm-cov show target/x86_64-unknown-linux-gnu/coverage/x86_64-unknown-linux-gnu/release/particles \
    -instr-profile=coverage/particles/coverage.profdata -format=html -output-dir=coverage/particles/html \
    ../src/data/load.rs ../crates/fuzz-cases/src/lib.rs
```

`cargo llvm-cov` gives the same for the stable tests, which run the seeds and
saved crashes: `cargo install cargo-llvm-cov`, then
`cargo llvm-cov -p gay-fuzz-cases --html` (report in `target/llvm-cov/html/`).
Coverage of the YS-side cases shows as lines of ysc's evaluator, not of the
prelude: for those, a case's `FUZZ_CASES_VERBOSE` output says more.

There is no CI job; run it after changing a loader, the front end, the
runtime or a prelude module that reads files.
