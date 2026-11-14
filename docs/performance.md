# Performance at the YS boundary

The engine and the game talk through `libys` (desktop) or `ys.wasm` (browser).
Both only take YS source or JSON in and give JSON back, so whatever crosses
the boundary is encoded and parsed every tick.

## What it costs

`cargo test --release boundary_bench -- --ignored --nocapture` runs a game whose
state holds `n` entities (6-key maps) and whose `update` only bumps a counter.
Milliseconds per tick, Linux x86_64 in a cloud container, libys 0.3.7:

| entities | state JSON | state as a YS literal (before) | state via `json/load` | state kept in YS (now) | now, plus a view of `n` rects |
|---:|---:|---:|---:|---:|---:|
| 10 | 0.6 KB | 13.5 | 11.2 | 4.8 | 5.0 |
| 100 | 6 KB | 41.4 | 20.9 | 5.4 | 5.9 |
| 1000 | 62 KB | 310.5 | 107.6 | 5.0 | 12.8 |
| 5000 | 314 KB | 1437.4 | 487.7 | 4.5 | 32.8 |

Before this change the engine sent the state into YS as a literal and read it back as
JSON every tick. Parsing the literal costs about 20 µs per value, so 100 entities
already overran a 60 Hz frame. Now the state stays in YS (`engine-current` in
`src/driver.ys`) and only the input goes in, so the tick cost no longer depends on
the size of the state.

What is left:

- **About 3 to 4 ms per call** is the fixed cost of compiling even `=>: 1` in libys.
  libys has no other entry point (`load_ys_to_json` and the `ys_evaluate` behind it
  both compile), so this is the floor for one tick on desktop.
- **The view** still crosses as JSON every tick: about 1.5 ms per 250 draw
  commands on top of building them.

In the browser (`web/`), where calls skip the compiler, a Pong tick with an extra
3000-entry list in its state went from 294 ms to 3.9 ms (Chromium, ys.wasm 0.3.7).

## Reading the state

`Game::state()` (Rust) and `game.getState()` (web) fetch the state from YS when
something needs it, such as `shot --state`. That is a JSON round trip, so don't do
it every frame for a big state. `Game::set_state()` replaces it and redraws.
The browser REPL binds `S` inside YS, so it never copies the state either.

Time travel (F2 in `run`) keeps its history inside YS too: each update keeps the
new state in `engine-kept` as part of the same call, persistent data structures
share most of their structure between ticks, and scrubbing recalls a state by id.
Only the F1 overlay's state view fetches the state, at most 4 times a second while
the game runs.

## Inside YS: what is slow in the browser

`ys.wasm` (YAMLScript 0.3.7) is Glojure, a Clojure interpreter written in Go and
built for WASI, so game code is interpreted. Desktop libys 0.3.7 is the same
interpreter compiled natively. Most operations cost 3 to 7 times more in the
browser than on desktop, but a few cost far more. Microseconds per call, measured
in a 20 000-iteration loop (Node 22 runs ys.wasm, Python's ctypes runs libys):

| expression | ys.wasm | libys |
|---|---:|---:|
| `Math/floor(2.5)`, `Math/sin(x)`, even `Math/PI` | 170–200 | 0.9 |
| `clojure::math/floor(2.5)`, `floor(2.5)` | 2 | 0.45 |
| `a + b` (`add+`) | 3 | 0.45 |
| `add(a b)` | 0.3–1 | 0.2 |
| `p.2` on a vector (`get+`) | 2–3 | 0.2 |
| `nth(p 2)` | 0.7–2 | 0.1 |
| `mapv(fn([a b] (a + ((b - a) * 0.5))) p q)`, 6 items | 40 | 6 |
| the same as six explicit `add(...)` calls | 6 | 0.8 |
| `json/dump` of 200 draw commands | 5000 | |

So:

- **Never write `Math/...` in game code.** Use `clojure::math/sin`, `clojure::math/PI`
  and so on, which return the same values. This alone took sparks from 99 to 26 ms
  a tick in ys.wasm, and cubes from 33 to 7 ms. (`defshader` bodies are translated to
  WGSL, not run, so `Math/` is fine there.)
- In code that runs for every particle or entity on every tick, `add`/`sub`/`mul`/`div`
  and `nth` beat the `+ - * /` operators and `p.0`, and an explicit vector beats `mapv`
  with a `fn`. The particle module does this; sparks went on from 26 to about 15 ms.
  Elsewhere, write whatever reads best.

Measure with a loop like this in the browser REPL:

```yaml
t0 =: System/nanoTime()
dotimes [_ 1000]: clojure::math/sin(1)
=>: (System/nanoTime() - t0) / 1000000.0   # µs per call
```
