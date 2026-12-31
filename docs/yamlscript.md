# YAMLScript in GAY Engine

How the engine runs a game's YS, where that YS differs from upstream
[YAMLScript](https://yamlscript.org), and the traps worth knowing before you write a game.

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
its `defn`.

## Differences from upstream YAMLScript

The engine follows YAMLScript 0.3.7. Its compiler gives the same Clojure as upstream's for
upstream's own test inputs, so YS learnt elsewhere reads the same here. The differences are what
the engine adds to the language and what its runtime leaves out or does its own way.

**Added to the language.** Upstream's `ys` doesn't run a file that uses these.

| Syntax | What it means | Upstream |
|---|---|---|
| `defn trail/push(t p): ...` | a definition's name may take a `prefix/`, which plugins use for their names ([plugins.md](plugins.md#names)) | refuses the name |
| `defkernel step(me others): ...`, `defkernel- ...` | `defn` (`defn-`) compiled to steps on plain numbers ([kernels.md](kernels.md)) | reads a call of `defkernel`, which it doesn't have |
| `defasks load(path): ...`, `defasks- ...` | in servers and scripts, `defn` (`defn-`) with the whole body in an `asks:` block ([server.md](server.md#asks-blocks-steps-in-order)) | reads a call of `defasks`, which it doesn't have |

`asks:`, `defscript` and `defshader` are no new syntax: they are macros the engine defines in
YS, so upstream compiles them and fails only because the names are missing.

**Left out.** Using one stops the game with an error, most of them when it loads.

- There is no host interop: `Math/sin(x)`, `System/...`, `.method`, `new` and `import`. Use
  `clojure::math/sin(x)` and YS's own functions.
- There are no protocols, records, types, multimethods, futures, agents, refs or dynamic
  `binding`.
- There are no ratios or big numbers. A whole number has 64 bits, and going past them is an
  `integer overflow` error.
- There is no direct file, network or process access. A game returns effects
  ([game-api.md](game-api.md)); a script and a server ask ([scripts.md](scripts.md)).

**Done differently.** The same code runs, with another result or another limit.

- Maps keep the order their keys were added in, at every size. Upstream reorders a big map.
- `defn-` in a plugin makes a function that only that plugin's files see
  ([plugins.md](plugins.md#names)).
- `subs` and `index-of` count characters, where upstream counts bytes. They agree on ASCII.
- Calls nest about 1,000 deep, then stop with a `stack overflow` error. Use `loop` and `recur`
  for long repetition.
- Only `range`, `iterate`, `repeat`, `cycle` and what `map`, `filter` and their like make from
  them are lazy, and only when they are endless. Everything else is computed at once.
- A tick stops with an error after 5 s, and a program that uses too much memory stops too.

[crates/gay-ys/README.md](../crates/gay-ys/README.md) has the runtime's details and
[crates/gay-ys-front/README.md](../crates/gay-ys-front/README.md) the compiler's, down to broken
input that fails with another message.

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
- Dividing by 0 is an error, by 0.0 too: `/`, `quot`, `rem` and `mod`. Every comparison with a NaN
  (`sqrt(-1)`) is false, `==` with itself included.
- Use `clojure::math/sin`, `clojure::math/sqrt`, `clojure::math/PI` and so on (or YS's own
  `floor`, `sqrt`, `pow`, `abs`). The JVM-style `Math/sin` stops the game with an error, except
  inside `defshader`.
- Keys that come from JSON or data mode are strings, and `s.x` works on them.
