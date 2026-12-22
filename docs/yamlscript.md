# YAMLScript in GAY Engine

How the engine runs a game's YS, and the YAMLScript traps worth knowing before you write one.

## How the engine runs YS

The engine has its own YS runtime, ysc: `crates/gay-ys-front` compiles YS to Clojure (a Rust
port of YAMLScript 0.3.7's compiler) and `crates/gay-ys` runs it, in the engine's process on
the desktop and, built to wasm, on the page in the browser. The engine loads
`prelude + main.ys + driver` once (and again on hot reload). The state never leaves the
runtime: `crates/gay-core/src/driver.ys` keeps it in an atom, `engine-current`. Each tick the engine calls
the driver's `engine-tick` with the input and gets back the view and the effects, so a
tick costs about the same whatever the size of the state.

The renderer reads draw commands straight from the runtime's values, with no JSON in
between (in the browser, as packed bytes; see crates/gay-render/src/packed.rs). The engine reads the state
back only when it needs it (`shot --state`, the F1 overlay). Every game gets its own
instance, so a game an editor hosts can't see the editor's names. A pong tick takes about
0.07 ms and the prelude loads in about 50 ms; [performance.md](performance.md)
has the measurements. Runtime errors name the function they happened in and the line of
its `defn`. Where ysc differs from stock YAMLScript (maps keep insertion order at every
size, about 1,000 calls of recursion, no Java or Go interop, a tick stops after 5 s) is in
[crates/gay-ys/README.md](../crates/gay-ys/README.md). One addition to the language: a
definition's name may take a `prefix/`, `defn trail/push(t p): ...`, which plugins use for
their names ([plugins.md](plugins.md#names)); stock YAMLScript takes only plain names there.

### libys (removed in 0.3.0)

Until 0.3.0 the engine could also run games on libys, the stock YAMLScript shared library
(`--runtime libys`, `GAY_ENGINE_RUNTIME=libys`, `?runtime=libys` with ys.wasm in the browser,
`bundle --libys` and `bundle --web --wasm`). 0.2.0 was the last release with it. Those flags now
stop with a message that says so (`?runtime=libys` only logs a warning). What ysc does differently
from libys, and what to change, is in [crates/gay-ys/README.md](../crates/gay-ys/README.md)
("Semantics, and where they differ from libys"). The tools that compared ysc with libys
(`scripts/parity.sh`, `get-libys.sh`) are gone too.

## YAMLScript tips (things that bit me while writing the samples)

`gay lint` (and the editor and the LSP) flags the traps below that compile without a word: mixed
operators, `%` in `\(...)`, core `update`, `clojure.string/...` and others ([lint.md](lint.md)).

- Use `==` / `!=` / `&&` / `||` infix. Inside `( )` paren forms, `=` and `not=`
  are not valid (`(not= 1 1)` misbehaves).
- There is no operator precedence. Parenthesize mixed operators: `(a * 2) + 1`.
  Negate with `(- x)`.
- In code mode use `vector(...)` instead of `[ ]`. Flow maps such as `{"x" 1}` work inside
  call parentheses: `merge(s {"x" 1})`.
- Data mode (`::`) is the most readable way to build maps and lists:
  `merge s::` with `x:: s.x + 1` lines, or `defn view(s)::` returning a `- rect:: ...` list.
- A function body can't end with a bare expression line. Write `=>: expr` or
  use the `name: args` call form.
- Multi-line `if` branches need `then:` / `else:`.
- In a short function `\(...)`, the argument is `_` (or `_1`, `_2`), not Clojure's `%`:
  `mapv(\(drop-coin(_ dt)) s.coins)`. A `%` there is the remainder operator.
- Don't use `update` (Clojure's) inside a game: the game's `update` shadows it.
  Use `assoc`, `assoc-in` or `update-in`.
- There is no automatic partial application: `update-in(s ["log"] conj(a))` calls `conj(a)`,
  which is just `a`, and passes it as the function (the log becomes nil). Write
  `update-in(s ["log"] conj a)` or `swap!(q conj e)`.
- Mouse positions are floats, so `quot((y - top) 44)` is `2.0`. `get(rows 2.0)` and `nth` find
  nothing, and `2 == 2.0` is false (so is `0.0 == 0`; use `zero?`). Make an index whole first:
  `int(floor((y - top) / 44))`.
- Use `clojure::math/sin`, `clojure::math/sqrt`, `clojure::math/PI` and so on (or YS's own
  `floor`, `sqrt`, `pow`, `abs`). The JVM-style `Math/sin` gives the same answers, but in the
  browser each `Math/...` costs about 170 µs, against 2 µs for `clojure::math/...` (see
  [performance.md](performance.md)). Inside `defshader`, `Math/sin` is fine.
  Keys that come from JSON or data mode are strings, and `s.x` works on them.
