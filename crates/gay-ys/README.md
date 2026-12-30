# ysc: GAY Engine's runtime for YS

ysc runs the Clojure that YS compiles to. It reads the forms, compiles each
one into a tree of slot-resolved expressions and runs the tree. The same Rust
builds natively, for the desktop engine, and as wasm, for the browser, so the
two run a game bit for bit alike. It replaced libys (desktop) and ys.wasm
(browser), which 0.3.0 removed. The design is in the project's `ys-compiler/design.md`. This
crate is PR 1 of that plan.

Status: the engine's only runtime, on the desktop (crates/gay-core/src/ysc_backend.rs) and
in the browser (web/engine), with the Rust YS front end (`crates/gay-ys-front`)
compiling the YS.

```
Clojure text ─▶ reader ─▶ built-in macros (Rust) + user defmacros ─▶ compiler ─▶ expression tree ─▶ evaluator
                 (positions)        (lexical slots, closures capture by value, recur → loop)
```

- `src/reader.rs`: the reader. It records where each list form was read, as
  file, line and column.
- `src/macros.rs`: the clojure.core macros YS output uses (`defn`, `let`
  destructuring, `cond`, `case`, `for` ...), written in Rust.
- `src/eval.rs`: calls, limits and the runtime's namespaces.
  `src/eval/compiler.rs` is the compiler (forms to `Expr` trees).
- `src/vm.rs`: the register VM that runs the code: function bodies compile to
  register ops on their first call, top-level forms as they load
  (docs/performance.md).
- `src/kernel.rs`: `defkernel` functions (docs/kernels.md). `src/kernel/compile.rs`
  runs a function's `Expr` tree with symbols for the arguments (`calls.rs` has the
  calls and natives, `seqs.rs` the lists), `lower.rs` tidies the steps that gives
  and `ops.rs` runs them.
- `src/core.rs`: about 330 natives from clojure.core, clojure.string,
  clojure.math and ys.std. The natives are in `src/core/`, a file for each
  kind; the helpers they share are in `src/core.rs`.
- `src/value.rs`: values. `src/map.rs` is the persistent insertion-ordered
  map.
- `src/lib.rs`: `Runtime`, the API. `src/main.rs` is the `ysc` command
  line.

## API

```rust
let mut rt = gay_ys::Runtime::new();            // one instance: its own vars, macros, log
rt.load_named("prelude.clj", &prelude)?;     // forms run in order; Err(gay_ys::Error)
rt.load_mapped("game", &clj, &line_map)?;    // errors name the YS file and line instead
let out = rt.start(&env)?;                   // defines engine-env, calls engine-start (JSON in/out)
let out = rt.tick(&input)?;                  // engine-tick
let v = rt.call("some-fn", &[gay_ys::value::Value::Int(1)])?;
rt.define("engine-fonts", value);            // (def engine-fonts value)
let lines = rt.take_log();                   // what say/out/println wrote
```

An `Error` has the message and the call sites the error passed through,
innermost first. Each call site has its file, line, column, the function
it is in and what it called:

```
Can't add+ to a nil value
  at main.ys:12 (in step-ball, calling add+)
  at main.ys:40 (in update, calling step-ball)
```

## Semantics, and where they differ from libys

What runs is "all of YS minus a named list" (design doc, section 5).

- **Namespaces** work as in Clojure. The natives live in `core`, and the
  game's defs go in `main`. A symbol resolves when its form is compiled, so
  a game's `(def first ...)` shadows `first` only for code compiled after
  it. The prelude, compiled before the game, keeps clojure.core's `first`.
- **Instances** are isolated. The editor and each game it hosts get their
  own `Runtime`. libys has one namespace per process.
- **Maps** keep insertion order at every size (decision D2). Up to 32 entries
  a map is a vector of pairs. Past that it is a hash index plus an order
  index, both persistent trees. libys reorders `hash-map` and `into {}`
  maps past 32 keys. Only code that depends on iteration order can tell.
- **Vectors** are persistent in two forms nothing can tell apart (equality,
  hash, order and every operation agree). Up to 32 items a vector is one
  shared slice, copied whole by a change: `[x y z]` costs about 300 bytes. Past
  that it is an imbl tree of 64-item chunks, where a change copies O(log n)
  nodes; one chunk is about 1.5 KB (4 KB before values went from 64 to 24
  bytes), which `[x y z]` used to cost. `subvec`, `empty`
  and `filter` of a big vector give a small one when the result fits; `pop`
  keeps the form. `Vector` (src/vector.rs) is the type, `SMALL` the limit, and
  `examples/vecbench.rs` measures it.
- **Laziness** applies to infinite seqs only: `(range)`, `iterate`,
  `repeat` and `cycle`, plus `map`, `filter`, `remove`, `keep`,
  `map-indexed`, `cons`, `concat`, `drop` and `rest` over them. `first`,
  `nth`, `take`, `take-while` and `some` consume them. Everything else is
  eager.
- **Strings**: characters are one-character strings. `subs`, `index-of` and
  `nth` count characters. Glojure counts bytes in `subs` and `index-of` but
  characters in `count`. The two agree on ASCII.
- **Splitting** follows Go's `regexp.Split`, as Glojure does: trailing
  empty strings stay.
- **Regexes** use RE2 syntax, as Go's do, compiled by Rust's `regex`.
  `\Q...\E` works. `\d \w \s \b` are ASCII-only, as in Go. `\p{..}` takes
  Go's names, spelled exactly: `Any`, the general categories (`L`, `Lu`,
  `C` without unassigned code points, ...) and the scripts (`Greek`, `Han`,
  ..., the Script property), with `\P` or `\p{^..}` for "not". ysc's tables
  are Unicode 16, Go's (libys) Unicode 15: a character new in 16, and the
  seven scripts added then (`Garay`, ...), match only on ysc.
- **Math**: `sin`, `cos`, `exp` and the other transcendental functions come
  from the `libm` crate on every target. They differ from Go's math in the
  last bit, which shows only in views: games keep these out of the state
  through the prelude's `det-*` functions.
- **`eval`, `read-string`, `load-string` and `defmacro`** work everywhere
  (decision D3).
- **Deep recursion**: calls may nest about 1,000 to 1,500 deep (a fixed
  budget, `eval::STACK_BUDGET`, the same on every target). Past it a call
  throws a catchable "stack overflow" error. libys allows far deeper
  recursion, but a tree-walking evaluator uses the native stack, and the
  browser's (about 1 MB in Chromium) is what sets the budget. On the
  desktop, run ysc on a thread with at least 8 MB of stack (the main
  thread has that); `scripts/build-web.sh` links the browser's wasm with a 16 MB shadow stack.
  Use `loop`/`recur` for long iterations.
- **Limits**: code run under `eval::with_time_limit` stops with an error
  `try` can't catch when it runs past the time (an endless loop; kind
  `Timeout`) or when the program's memory goes past `mem::set_limit`'s
  limit (a runaway allocation; kind `OutOfMemory`). The memory is what the
  program's global allocator, `mem::Counting`, has handed out and not taken
  back; a program without it has no memory limit. The step after the count
  crosses the limit stops, and `range`, `repeat` and string `mul+` check
  before they build a large result in one go. libys has neither limit.
- **Not supported**: host interop (`System/...`, `.method`, `new`, `import`,
  `Class.` are compile errors), protocols, records, types, multimethods,
  futures, agents, refs, dynamic `binding`, ratios and big numbers, and I/O.

## Compared with Babashka

`just babashka` runs random programs here and in Babashka and compares the answers, every night too.
[`examples/babashka/README.md`](examples/babashka/README.md) says how, and lists where our answers differ
from Clojure's on purpose.

## Parity with libys

Until shortly after 0.3.0, `scripts/parity.sh` ran every game, the editor and every
test file on ysc and on libys (fetched by `scripts/get-libys.sh`) and compared
their state and view hashes tick by tick, on the desktop and in the browser.
Both are removed; to compare with a new upstream release, restore them from
git history (commit d8922b0 has the last version). The expected values in
tests such as `tests/natives.rs` and `crates/gay-ys-host/tests/server_gaps.rs`
were checked on libys.

```bash
cargo test --release -p gay-ys --features cli
cargo build --release -p gay-ys --features cli   # the gay-ys binary (off by default, see Cargo.toml)
target/release/gay-ys run prelude.clj game.clj --env env.json --inputs inputs.jsonl --bench
```
