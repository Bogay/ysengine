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

## Regression check

```bash
scripts/perf.sh                      # build in release mode, then gay-engine bench
scripts/perf.sh --only pong,boundary # only cases whose name contains one of these
scripts/perf.sh --update             # re-measure and rewrite perf/baseline.json
```

`gay-engine bench` runs headless (no window, no GPU) and measures these cases:

- `<game>/load`: `Game::open` for every folder in `games/` with a `main.ys`, which
  compiles the prelude, the game and the driver and calls `init`.
- `<game>/tick`: one `update` call as `shot` makes it, input in and view and effects
  out. The input is the game's `bench.jsonl` if it has one, else its `demo.jsonl`
  (a `run --record` file), else empty input. Add a `bench.jsonl` to a game to measure
  it while something happens, not idle.
- `boundary/state-1000` and `boundary/view-1000`: the "kept in YS" columns of the
  table above at 1000 entities, without and with a view of 1000 rects.

It compares them with `perf/baseline.json` and exits 1 if any case is more than the
tolerance (25% by default, `--tolerance PCT`) slower. A new game is reported as `new`
and does not fail. A case more than the tolerance faster is reported as `faster`; run
`--update` to lock that in. After an intended slowdown, run `--update` too and commit
the new baseline with the change that caused it.

### Dealing with noise and different machines

Tick times differ a lot from one machine to the next, so the check does not compare
milliseconds by default:

- **Relative to a floor.** Almost all of a tick is spent inside libys. Each run also
  times the cheapest libys call there is (`=>: 1`, about 3 ms, the floor), and every
  case is stored and compared as a multiple of it (`x_floor` in the baseline). A
  machine that is twice as fast makes both twice as fast, so the ratio stays. The
  milliseconds are kept in the baseline for reference; `--absolute` compares them
  instead, which only makes sense on the machine that wrote the baseline.
- **Medians and warmup.** A run ticks a game `--warmup` times (20) without counting
  them, then takes the median of the next `--ticks` (120). Each case runs `--runs`
  times (3), interleaved with the other cases so a slow patch on the machine is
  spread over all of them, and the median run counts.
- **A second look.** A case that comes out too slow is measured again and the faster
  of the two counts, so one noisy stretch does not fail the check.

In a cloud container, back-to-back runs stayed within about 10% of each other per
case (`load` up to about 17%), which is why the default tolerance is 25%. On a laptop,
plug it in and close busy programs first. A fixed cost per tick limits how much a
change in game code shows: `pong/tick` is about 1.8 floors, of which 1 is the floor
itself, so a game's own update has to get noticeably slower to cross 25%. The
`boundary/view-1000` case is the most sensitive to engine-side changes.

The baseline in the repository was written in a cloud container (Linux x86_64,
libys 0.3.7) with `--runs 5`. Updating libys changes the floor and the ratios, so
rewrite the baseline when you do.
