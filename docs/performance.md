# Performance at the YS boundary

Games run on ysc, the engine's own YS runtime ([On ysc](#on-ysc-the-engines-own-runtime)).
Until 0.3.0 the engine also ran them on `libys` (desktop) or `ys.wasm` (browser), which
only take YS source or JSON in and give JSON back, so whatever crossed the boundary
was encoded and parsed every tick. The sections measured on libys or ys.wasm say so
and are kept as history: they explain choices in the prelude and the engine.

## What it costs

*Measured on libys, before 0.3.0.* A bench test (`boundary_bench`, removed with libys) ran a game whose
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
`crates/gay-core/src/driver.ys`) and only the input goes in, so the tick cost no longer depends on
the size of the state.

What is left:

- **About 3 to 4 ms per call** is the fixed cost of compiling even `=>: 1` in libys.
  libys has no other entry point (`load_ys_to_json` and the `ys_evaluate` behind it
  both compile), so this is the floor for one tick on desktop.
- **The view** still crosses as JSON every tick: about 1.5 ms per 250 draw
  commands on top of building them. Building a map per shape costs more than
  sending it, so many shapes of one kind belong in one batch command (below).

### Batch commands for many shapes

`rects: [x y w h x y w h ...]` and `circles: [x y r ...]` draw many shapes in
one command, with one `color` or a `colors` list (one per shape). A game builds
one flat vector of numbers instead of a map per shape, and the engine gets one
command instead of hundreds. The swarm probe (1000 moving entities, one 4x4 rect
each, 4-core cloud box, median per tick):

| view | desktop (libys) | browser (ys.wasm, Chromium) |
|---|---|---|
| a map per rect: `mapv(fn([e] {"rect" [e.x e.y 4 4] "color" "red"}) s.ents)` | 14.3 ms | 57 ms |
| one batch: `vector({"rects" vec(mapcat(fn([e] [e.x e.y 4 4]) s.ents)) "color" "red"})` | 10.9 ms | 42 ms |
| no view at all (the floor for this update) | 9.7 ms | 29 ms |

The batch cuts the view part by about 75% on desktop and about half in the
browser. `particle-view` draws one batch per emitter; there the per-particle
colour and size math costs more than the maps did, so sparks gains only 5-10%.

A `rects` or [`riders`](drawing.md#moving-many-sprites-along-paths) command whose vectors are the ones
of the last frame isn't read again. Walls, belts and other things that seldom change are cheapest as
vectors kept in the state, made again only when something in them changes.

Particle files (`{particles: name, t, seed, x, y}`) skip YS altogether: the
engine works each particle out in Rust from its age, so the state and the view
stay a few numbers per effect. The `particles/circles-2000` and
`particles/sprites-5000` probes in `just perf --only particles` measure
the work out, the batch and the draw: about 1.8 ms for 2000 circles and 2.7 ms
for 5000 sprites on a 4-core cloud box, about 0.3 µs a particle for the maths.
`vfx-quality` cuts that in proportion.

Each particle case is also split into its three stages (`<case>/maths`,
`<case>/commands`, `<case>/batch`): working the particles out, turning them
into draw commands (JSON values), and reading those back into vertices. The
bigger probes show where the CPU path runs out (same box, median ms a frame,
before the GPU upload):

| case | maths | commands | batch | whole frame |
|---|---|---|---|---|
| `circles-2000` | 0.38 | 0.14 | 0.79 | 1.35 |
| `sprites-5000` | 0.95 | 0.48 | 0.45 | 1.97 |
| `circles-50k` | 10.1 | 4.2 | 28.5 | 44 |
| `sprites-100k` | 20.1 | 12.5 | 14.2 | 51 |

The maths is about 0.2 µs a particle, and the JSON round trip (commands plus
batch) costs one to two times that again; circles cost most in the batch,
where each becomes a many-sided polygon. Cutting the JSON alone would leave
100k sprites at about 20 ms a frame plus 19 MB of vertices to upload, so
past a few thousand particles the maths itself has to move to the GPU.

`perf.sh` prints the stages and the 50k/100k probes marked `info` but never
fails on them: stages under a millisecond are mostly noise, and the big probes
are bound by memory more than the floor is, so they read 15-25% apart between
cloud boxes of the same size. The `circles-2000` and `sprites-5000` totals
still fail the check as before.

### Particles on the GPU

On a real GPU the renderer works particle files out in a vertex shader
(crates/gay-render/src/particles_gpu.rs, crates/gay-particles `particles.wgsl`): each output
block of a `{particles ...}` command becomes a program of a few hundred words
in a uniform buffer and one quad instance per would-be particle, on the
desktop, WebGPU and WebGL2 alike. The CPU's share is the `<case>/gpu` stage:
about 10 µs a frame whatever the count (0.01 ms for 100k), against 51 ms for
100k sprites on the CPU path, and nothing per particle to upload. The GPU then
does the maths, so its cost shows in GPU time, not in these numbers.

A software adapter (lavapipe, SwiftShader: no GPU, as in the cloud
containers) runs that shader on the CPU too, where it is slower than the CPU
evaluator for sprites (100k: about 280 ms against 160 ms a frame on lavapipe,
4 cores), so the renderer keeps the CPU evaluator there. `GAY_PARTICLES=cpu`
or `gpu` (desktop) and `?particles=cpu|gpu` (browser) choose instead.

The shader is built as soon as a game has a particle file. A desktop window on Vulkan builds it on a
thread, and the CPU evaluator draws the particles until it is there, so no frame waits for the driver.

Some systems are always worked out on the CPU, because the shader can't do
them the same way (`gay_particles::gpu::plan`): a `capacity` that would cut
particles, more than 64 runs of particles (bursts every few milliseconds),
more than 16 attribute numbers, more than 4 `radial` blocks, an emitter path
over 64 points, a program over 8 KiB, several spawn blocks under
`blend: alpha` (the GPU draws them block by block, not in spawn order), and a
command with an `id` while picks are recorded. The shader works in f32, so
positions can differ from the CPU's by a small fraction of a pixel (the
cross-check test, `particles_gpu::tests`, keeps it under 0.05 px; it measures
about 5e-5); circles are smooth discs instead of polygons. The state,
replays and the desync check never see particles, so they are unaffected.

In the browser (`web/`), where calls skip the compiler, a Pong tick with an extra
3000-entry list in its state went from 294 ms to 3.9 ms (Chromium, ys.wasm 0.3.7).

## Reading the state

`Game::state()` (Rust) and `game.getState()` (web) fetch the state from YS when
something needs it, such as `shot --state`. That is a JSON round trip, so don't do
it every frame for a big state. `Game::set_state()` replaces it and redraws.
The studio's Console (the Code tool) binds `S` inside YS, so it never copies the state either.

Time travel (F2 in `run`) keeps its history inside YS too: each update keeps the
new state in `engine-kept` as part of the same call, persistent data structures
share most of their structure between ticks, and scrubbing recalls a state by id.
Only the F1 overlay's state view fetches the state, at most 4 times a second while
the game runs.

### Time-travel history

Keeping states is cheap; knowing how many bytes they hold is not. With the 64 MB cap on the
history, each update asks YS how many bytes the new state adds on top of the one before it,
which walks what changed. That is cheap for a small state (`examples/games/swarm`'s 1,000 dots:
about 0.4 ms per update with trimming) but grows with big states, so the engine measures
every Nth update, N growing from 1 up to 16 as a measure gets dearer; the updates in
between count the last measured growth, so the cap still holds.

To see its share, press F1 (`history 600 (0.12 ms)`: states kept and the time per update)
or use `run --profile`, which ends with `history: X ms per update`. To turn it down or off
for a game that doesn't need time travel, use `run --history N` (0 for none) or `run: {history: N}`
in `config()`. With no history, F2 has nothing to step back through.

## Inside YS: what is slow in the browser

*Measured on ys.wasm and libys, before 0.3.0.*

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
  Elsewhere, write whatever reads best. (On ysc this no longer holds: `a + b`, `p.x`
  and the comparisons are compiled in place, see "Operators in place" below.)

Measure with a loop like this in the studio's Console (the Code tool):

```yaml
t0 =: System/nanoTime()
dotimes [_ 1000]: clojure::math/sin(1)
=>: (System/nanoTime() - t0) / 1000000.0   # µs per call
```

## Load time

On libys, loading the prelude (`crates/gay-core/prelude/*.ys`, about 260 KB of YS) took about 3 s on
the desktop and about 19 s in the browser, so until 0.3.0 the engine kept the compiled
Clojure in a cache (`src/codecache.rs`, `web/codecache.js`, `gay prelude-clj`). ysc
compiles the prelude in well under a second, so 0.3.0 removed the cache with libys.

The prelude has since grown to about 730 KB, and compiling it took about 0.3 s on the
desktop and 0.4 s in the browser, on every load, hot reload and lint. Now the build
compiles it once (`build/precompile.rs`, for the engine and for web/engine): the YS
front end answers those exact sources from the built-in result
(gay-ys-front `precompiled`), and a prelude.ys that differs from the one the engine
was built with compiles as before. A load is then the game's own code plus about
60 ms (desktop) for the runtime to take in the prelude's definitions; `gay shot` on
a small game went from about 1.05 s to 0.42 s, and the browser's load from about
0.77 s to 0.30 s. The built-in bytes cost about 0.9 MB in each of the two forms (the
load's and the lint's), about 0.3 MB each gzipped.

## On ysc, the engine's own runtime

ysc (see [crates/gay-ys](../crates/gay-ys/README.md)) runs YS in the engine's
process, so none of the costs above apply in the same way:

- **No compile per tick.** Ticks call the driver's `engine-tick` (or `engine-tick-keep`
  with time travel on) directly with the input as a value (`Ys::call`), so the floor is
  about 0.02 ms instead of 3 to 4 ms.
- **No JSON for the view.** The renderer (crates/gay-render/src/draw/) reads draw commands through a
  small `Node` trait (crates/gay-render/src/node.rs), which ysc's own values implement
  (crates/gay-core/src/view.rs), so the view goes from `view` to triangles without becoming JSON on
  the desktop. Before this, turning the view into JSON and reading it back was about a third of the
  frame's view work: with 1000 rects, 0.30-0.38 ms `to_json` plus 0.23-0.38 ms drawing from JSON,
  against 0.30-0.41 ms drawing from the values now (5000 rects: 1.5-1.9 + 1.2-1.7 ms, against
  1.5-1.8 ms; `cargo test --release view_breakdown -- --ignored --nocapture` prints these).
  `boundary/*` now call the driver as the engine does (input as a ysc value, the view kept as one):
  `boundary/view-1000` went from about 1.4 ms to 0.95 ms.
  `games_draw_the_same_from_ysc_values_as_from_json` checks that every game draws the same triangles
  both ways.
- **No JSON for the view in the browser either.** ysc and the wgpu renderer were
  two wasm modules then (one since, web/engine), and the view used to cross four times: JSON text
  out of ysc, `JSON.parse`, `JSON.stringify`, and serde_json in the renderer. Now `callView` hands
  it over as packed bytes (crates/gay-render/src/packed.rs, written by
  crates/gay-ys-host/src/pack.rs) that the renderer reads in place through the same `Node` trait.
  With the swarm probe (1000 entities, a `{rect color}` map each, headless Chromium on WebGL2,
  median ms) a step went from 3.1-3.3 to 2.0-2.1 and a draw from 1.5-1.6 to 1.4-1.5. Editors that
  show hosted games still take JSON, since they read the view in JS, where `JSON.parse` beats
  unpacking it (the engine's `unpackView` does that when something asks for `game.view`).
- **The allocator.** ysc makes and frees many small values per tick, and glibc's malloc
  was about a fifth of a tick in a profile. The desktop binary uses mimalloc; in a
  back-to-back run of the swarm probe (1000 moving entities) that took the tick from
  about 3.1 ms to 2.6 ms, and the games' ticks from 5% to 25% (maze 1.05 to 0.78 ms).
  The browser build uses talc (web/engine/src/runtime.rs) instead of Rust's default wasm
  allocator (dlmalloc): in headless Chromium (WebGL2, mean ms per update over each stress
  run, 2 runs each) Nightglow went from 9.9 to 8.7 ms and Bramblekeep from 8.3 to 7.6;
  Tidecairn, which allocates less per tick, stayed within noise. The module is about
  150 KB bigger gzipped (4.48 to 4.61 MB).

Milliseconds per tick in a cloud container (libys: perf/baseline.json and the swarm
probe; ysc: this change, median of 5 runs):

| case | libys | ysc |
|---|---:|---:|
| floor (`=>: 1`) | 3.4 | 0.02 |
| swarm, 1000 entities | 14.3 | 2.6 |
| `boundary/view-1000` | 13.1 | 1.6 |
| `pong/tick` | 6.4 | 0.07 |
| `maze/tick` | 6.7 | 0.78 |

The compiler design's follow-ups F1 (no JSON for the view), F2 (input without
serde_json in between) and F3 (in-place edits for ticks that rewrite a whole entity
list) are done.

### Operators in place

ysc compiles a two-argument call of core's own `+ - * /` (`add+`, `sub+`, `mul+`,
`div+`, `add` ...), comparisons (`<`, `lt` ...) and `get+` with a field name (`p.x`) to
one node that answers two numbers (or a small map and a field name) where it stands,
reading locals and constants without copying them, and calls the native for anything
else, so the answers, errors included, are the native's (`crates/gay-ys/tests/prims.rs`
checks every operator against its native on a grid of values). A game that defines its
own `+` gets its own. Each value is also 24 bytes (it was 64 while a big vector's tree sat
inside it), so frames, map entries and vectors copy a third of the bytes.

Together, median ms per tick in the example games' stress tests (headless desktop, 3 runs
each, back to back; the same frames were drawn):

| stress test | before | after |
|---|---:|---:|
| Nightglow, about 1,300 gloom | 12.9 | 9.0 |
| Bramblekeep, about 1,300 bugs | 11.5 | 8.2 |
| Tidecairn, chunk streaming | 7.4 | 6.2 |

A `hash-map(...)` or `%` (a YAML mapping) whose keys are constants (`hash-map("x" x "y" y)`, or a
mapping block with fixed keys) is built from its pairs as they stand, without looking each key up
first, so per-entity maps cost about half: Nightglow's stress tick went from 9.6 to 8.9 ms and
Tidecairn's from 6.3 to 5.5 (5 runs each). Keys computed at run time, repeated keys and maps past 32
keys still go through `hash-map` itself.

In headless Chromium the same games got 30% to 40% faster (Nightglow 12.7 to 8.2 ms on
WebGL2), and every game in `gay bench` was as fast or faster. The operator advice
for libys above doesn't apply on ysc: write `a + b` and `p.x`.

### The register VM

ysc runs YS on a register VM (design: "A faster YS interpreter core"). Each function
compiles on its first call, and each top-level form as it loads, to a flat list of
operations over numbered registers; operators and compares work on registers in place,
calls pass their arguments as a slice of registers, and frames live on one stack of
register windows instead of a vector per call. A `try`'s body, handler and `finally` are
lists of their own on the same registers. The profiler (`--profile`, `--flame`, `--trace`)
counts each call, and with the debugger on, functions run a debug build of their code that
stops before each call.

`nth(v i)`, `v.0`, `[x y] =: v`, `get(m k)` and `a == b` are operations of the VM too: they read
their operands in place, where a call of a native first copies its arguments into a row of
registers. One costs 100 to 250 CPU instructions that way instead of 400 to 600. Updates take 23%
fewer instructions in Tidecairn, 13% fewer in horde, 9% fewer in Strideyard's battle, 6% fewer in
Bramblekeep and 5% fewer in Nightglow. In a browser the updates of the four big games are 6% to
20% shorter. What these operations do stays out of the VM's main loop (`run` in
`crates/gay-ys/src/vm.rs`): with it inside, the desktop is as fast, but a browser runs every
operation slower. Joining other operations that often follow each other gains little: no pair
makes up more than 6% of what runs, and which pairs are common differs from game to game.
A game's own `nth`, `get` or `==` is called as before. As with `+` and `<`, a change to the
engine's own one with `alter-var-root` isn't seen by code that calls it by name.

It replaced a tree evaluator, which walked the compiled expression tree: the default from
0.4.0, the only core from 0.5.0. `crates/gay-ys/tests/vm.rs` checks the VM against the
tree evaluator's answers, recorded before it went (`crates/gay-ys/tests/vm.golden`: values, errors and
their places, debugger stops, profiler counts). Before it went, the repo's and the
example games (85 of them, 600 ticks each, the stress replays for Nightglow, Bramblekeep
and Tidecairn) gave the same pictures, states and output on 0.4.0's tree evaluator and on
the VM alone.

A field read (`p.x`, `get+` with a symbol) remembers, per place in the code, the slot where
it found the key and the key's string. The next read there, on a small map whose key at
that slot is the very same string, takes the value without comparing keys. Maps made at the
same place in a game (an entity's `{x: .. y: ..}` and the `assoc`s on it) share their key
strings, so a read over many entities hits: 99.8% of Nightglow's field reads and 93% of
Bramblekeep's. A map with a key `get+` would prefer (a symbol `x` over the string `"x"`, a
string over a keyword) falls back to the search, so the answer is always the search's. On
its own the cache takes 3% to 5% off Nightglow's and Bramblekeep's updates.

What the VM gained over the tree evaluator, in median ms per update over 600 ticks of the
stress tests (headless desktop, 3 runs each, 0.4.0):

| stress test | tree evaluator | VM |
|---|---:|---:|
| Nightglow | 7.8 | 5.9 |
| Bramblekeep | 5.0 | 4.0 |
| Tidecairn | 8.0 | 5.0 |

In the browser (Chromium, WebGL2, mean ms per update over the same replays):

| stress test | tree evaluator | VM |
|---|---:|---:|
| Nightglow | 9.3 | 6.9 |
| Bramblekeep | 7.1 | 6.2 |
| Tidecairn | 9.1 | 6.6 |

`gay bench` was no slower on the VM for any game: ticks 24% faster at the median, load
times the same within noise. `web/limits.e2e.ys` (in `cargo xtask check --full`) checks
that recursion far too deep stops with the catchable "stack overflow" before the page's
~1 MB native stack runs out, and that the memory limit stops a call.

### Small vectors

A vector of up to 32 items is one shared slice in ysc (copied whole by a change); longer
ones are imbl trees of 64-item chunks. Before the small form, `[1 2 3]` cost a whole chunk,
about 4 KB (#429), so a state with many small vectors (positions, velocities, `[cx cz]`
keys, per-chunk lists) was large and its time-travel history filled fast. Measured with
`cargo run --release -p gay-ys --example vecbench` (the allocator's count, 10,000 vectors):

| 10,000 of | before | after |
|---|---:|---:|
| `[x y z]` | 41.9 MB (4194 B each) | 3.0 MB (298 B each) |
| `[x y]` | 41.9 MB | 2.3 MB |
| 8 items | 41.9 MB | 6.2 MB |
| 16 items | 41.9 MB | 11.3 MB |
| 32 items | 41.9 MB | 21.5 MB |
| 33 items | 41.9 MB | 41.9 MB |

Speed, ns per operation (loop of 200,000 in YS, empty loop subtracted, best of 5; includes
the interpreter's call cost; this container is noisy, so read differences under about 20%
as equal), before / after:

| items | conj | nth | assoc | pop | build by conj (per item) |
|---:|---:|---:|---:|---:|---:|
| 3 | 171 / 166 | 68 / 55 | 181 / 121 | 167 / 139 | 158 / 139 |
| 16 | 224 / 230 | 68 / 55 | 234 / 174 | 221 / 190 | 78 / 60 |
| 32 | 286 / 632 | 68 / 54 | 298 / 259 | 284 / 276 | 68 / 48 |
| 64 | 298 / 340 | 68 / 64 | 437 / 480 | 426 / 505 | 63 / 56 |
| 1000 | 372 / 434 | 106 / 110 | 847 / 867 | 418 / 494 | 63 / 51 |

The one real cost is the `conj` that takes a 32-item vector to 33: it builds the tree
(about 2x). The limit was picked by running the same table with 8, 16 and 32: 16 put that
cost at 16 items, and left 17 to 32 items at a whole chunk each; 32 matches the maps'.
Past 32 items a vector is a whole chunk again, so a game with many vectors of 33 to 64
items, or a big list of small numbers, should still prefer one flat vector of numbers
(as the batch `rects` do) over many medium ones. The small form is for the short ones
that are natural as vectors (`[x y]`, `[x y z]`, `[cx cz]`).

## What rollback costs: `bench --rollback`

[Rollback netcode](multiplayer.md#rollback) (`netcode: rollback`) runs a tick with a guess for
inputs that have not arrived, and when the guess was wrong goes back and runs the ticks
again. `gay bench --rollback` times the pieces for each game on ysc: an update without
`view` (`advance`), keeping a frame (`snap`: the state, which shares structure, plus a copy of
the physics world), going back to one (`load`), drawing once (`render`), and a whole rollback of
8 ticks (load, 8 x advance + snap, render). Median ms, desktop, cloud container:

| game | update (with view) | advance | snap | of it physics copy | load | render | rollback of 8 |
|---|---:|---:|---:|---:|---:|---:|---:|
| pong | 0.076 | 0.045 | 0.039 | 0 | 0.009 | 0.053 | 0.62 |
| tumble (2D physics) | 0.595 | 0.281 | 0.072 | 0.023 | 0.059 | 0.354 | 2.8 |
| dominoes (3D physics) | 0.088 | 0.032 | 0.046 | 0.013 | 0.026 | 0.084 | 0.70 |
| maze | 0.867 | 0.284 | 0.047 | 0 | 0.017 | 0.576 | 2.7 |
| sparks | 0.767 | 0.296 | 0.042 | 0 | 0.017 | 0.542 | 3.1 |
| inspector | 0.904 | 0.89 | 0.038 | 0 | 0.012 | 0.039 | 7.6 |
| outliner | 0.929 | 0.988 | 0.042 | 0 | 0.012 | 0.048 | 8.4 |

```bash
gay bench --rollback                              # every game folder in examples/games/
gay bench --rollback --games ../examples          # every game folder in that directory
gay bench --rollback --games ../examples/gloamwell --input match.jsonl
```

`--games DIR` (default `games`) is either a folder of game folders or one game folder (one with a
`main.ys`); `--only NAME,..` picks games by name. No baseline file is read or written. Each game is
timed on its `bench.jsonl`, else its `demo.jsonl`, else, with a warning, on empty input: for a game
with a title screen that is the title, which is much cheaper than a match. `--input FILE` times
every game on that recording (a `run --record` file, see [testing](testing.md#input-recordings-run---record-shot---input))
instead, so record a stretch of real play and pass it.

Every game in `examples/games/` rolls back 8 ticks in under 9 ms, about half a 60 Hz frame. Skipping
`view` is most of the saving for games with a big view (maze, sparks, typeset); the UI games
(inspector, outliner) spend their tick in `update` itself. The browser's ysc (wasm, measured
in Node on the same machine) runs `advance` at 1.0 to 1.3 times these numbers (pong 0.057,
snake 0.19, sparks 0.28, outliner 1.2 ms), and keeping or loading a frame costs about 0.01 to
0.02 ms there.

## Map size per entity (ysc)

A ysc map of up to 32 keys is a vector of pairs: a read scans it and an `assoc` of a shared map
copies it. Past 32 keys it is a hash index plus an ordered tree, built for big maps keyed by id,
and an `assoc` there costs about three times as much (`cargo run --release -p gay-ys --example mapbench`
times both sides; per-entity maps of 10 to 25 keys, common in games, used to fall on the slow
side at 9). The vector form is also the smaller one: a 32-key map holds about 1.5 KB and an `assoc`
copies those 1.5 KB, where the big form holds 25 to 140 KB for 9 to 32 keys and an `assoc` copies
about 10 KB of tree nodes (counted with a counting allocator, keyword keys and int values). Keep
per-entity maps at 32 keys or fewer, and hot fields in a small map of their own when an entity
has more.

## When updates are too slow

An update at `tick-rate: 60` stands for 16.7 ms. After a slow moment the engine runs up to five
updates before the next picture, so the game keeps its speed. When all of the last eight updates
were slow, only as many run as fit in 40 ms (`LONGEST` in `crates/gay-shell/src/clock.rs`), or in
the time two updates stand for when that is longer (`tick-rate` under 50): a game at 17 ms an
update shows about 25 pictures a second and runs a little slower than it should. Only the last
update before a picture runs `view`. The way back to 60 is to make `update` cheaper; the next
section finds what takes the time.

## Which functions take the time: `--profile`

On ysc, `run --profile` and `shot --profile` count every call of a YS function (each `defn`
and `fn`, in the game and in the prelude) and print a table when the run ends: self time,
total time and calls per tick, most self time first, with the file and line each function
is defined at.

```text
$ gay shot examples/games/pong --out out/pong.png --ticks 120 --profile
profile: 120 ticks, 0.06 ms in YS functions per tick
  self ms  total ms  self%     calls  function                     defined at
   0.0147    0.0147  23.6%        20  center-line/fn               main.ys:190
   0.0082    0.0183  13.2%         1  move-paddles                 main.ys:105
   0.0065    0.0065  10.3%         2  net-input                    prelude/85-net.ys:55
   ...
```

- **Self time** is the time in the function itself, including the built-ins it calls
  (`map`, `assoc-in`, `+` ... are not timed on their own). **Total time** adds the YS
  functions it calls; a recursive function counts its outermost calls only.
- An anonymous `fn` is named after the function it is written in (`center-line/fn`).
  `engine` is the engine's own YS (the driver).
- A [kernel](kernels.md) is marked `(kernel)`. `(kernel, 30% plain)` says that 30% of its calls
  ran as the plain function, which is slower: [Seeing what a kernel does](kernels.md#seeing-what-a-kernel-does)
  says what to look for.
- Off (the default), the profiler costs one flag check per call. On, it reads the clock
  twice per call, which makes small functions look a little slower than they are.

## Where the time goes, call by call: `--flame` and `--trace`

The table adds up each function wherever it was called from. Two more views keep the
calls apart; both come from the same profiler, so they cost what `--profile` costs.

```bash
gay shot examples/games/outliner --out out/o.png --ticks 120 --flame out/flame.svg
gay run examples/games/delve --flame out/delve.folded --trace out/delve-trace.json
```

- **`--flame FILE.svg`** writes a flame graph: every call path (`engine-tick` >
  `update` > `ui-list` > ...) is a box as wide as its time, the outermost calls at the
  bottom. Open it in a browser and hover a box for its time per tick, self time and
  calls. The game's own functions are bright, the prelude's and the engine's pale.
- **`--flame FILE.folded`** (any name not ending in `.svg`) writes the same tree as
  collapsed stacks, one line per path with its self time in microseconds
  (`engine-tick engine;update main.ys:64;move-paddles main.ys:106 864`). speedscope
  (drop the file on speedscope.app), inferno and `flamegraph.pl` read it.
- **`--trace FILE.json`** writes a timeline in Chrome's trace event format: one slice
  per tick (`tick 12`) and one per YS call inside it, each with its `file:line`. Open
  it at [ui.perfetto.dev](https://ui.perfetto.dev) (or `chrome://tracing`) to find the
  one slow tick and see what it called. It keeps the last 500,000 calls, so a long run
  keeps its end; the file says how many it dropped (`otherData.dropped-calls`).

Each of these turns the profiler on, so `--profile` isn't needed with them, and the
table is printed as well. A full restart (a macro changed) keeps counting, as with
`--profile`.

## The report for tools and agents

`--profile-out FILE.json` (on `run` and `shot`) writes everything the profiler counted
as one JSON object, so a script or an agent doesn't have to read the table. Keys are
kebab-case with the unit in the name, and times are totals over the run (divide by
`ticks` for per tick):

| Key | Has |
|---|---|
| `version` | 1; a key may be added, none removed or changed without a new version |
| `runtime`, `ticks` | `ysc 0.2.0`; the ticks the profile covers |
| `ys-ms` | the time in YS functions (all self time) |
| `functions` | every function, not only the table's 30: `[{name, file, line, calls, total-ms, self-ms}]`, most self time first; a [kernel](kernels.md) has `kernel-plain` too, the part of its calls (0 to 1) that ran as the plain function |
| `stacks` | the call tree: `[{id, parent, name, file, line, calls, total-ms, self-ms}]`, parents first; `parent` is another node's `id`, null at the top. A recursive call is its own node inside its caller |
| `gpu` | `{timed, frames, ms-per-frame}`; `timed: false` when the GPU has no timestamp queries; null when nothing was drawn |
| `frames` | each tick's times, a summary and the spikes ([`frames`](#frames)) |
| `memory` | the state, heap and history bytes, the state's largest parts and a growth warning ([`memory`](#for-agents-the-memory-section)) |

The file puts the short keys first, so its first lines are the summary, then `frames` and `memory`,
and each list has one item per line, so `head`, `grep` and line-based tools see whole rows. With `jq`:

```bash
jq '.functions[:10] | map({name, at: "\(.file):\(.line)", "self-ms"})' out/report.json  # where the time goes
jq '.ticks as $t | .stacks | sort_by(-."self-ms")[:10] | map({name, id, parent, "self-ms-per-tick": (."self-ms" / $t)})' out/report.json
```

The editor's command line gives the same report: `gay edit examples/games/pong --cmd
'{cmd: profile, ticks: 120, report: true}'` replies one JSON line with the rows
(`profile`), `frames`, `memory`, and the report (`report`, with `gpu: null`: the editor's GPU time is the
whole editor frame). Hosted games ask for it with `host-profile-take(id true)`
([host](prelude/host.md)).

In the browser, the editor's Profile tab in `edit.html` and `game.profileRequest` from script give
the same report (with `runtime: "ysc (browser)"`; its `memory` section is the page's, see [the
browser](#in-the-browser)), `flame.folded` and `trace.json` (the desktop's code,
[crates/gay-ys-host/src/profile.rs](../crates/gay-ys-host/src/profile.rs), in the engine module). As
on the desktop, places in the prelude name their module (`prelude/30-input.ys`), and the timeline
has a `tick N` slice around each update's calls (`advance N` online). A page whose
`crates/gay-core/prelude/` changed after its engine module was built keeps `prelude:LINE`, since the
module's list of prelude files no longer matches.

## What takes the memory

On ysc the profiler also watches the game's memory. While it is on (`--profile`, the F1
overlay, the editor's Profile tab or `{cmd: profile}`), it takes a sample once a game
second (every `tick-rate` ticks; every tick for a turn-based game): the bytes the state
retains, found by walking the state (no JSON, about 0.2 ms for a 3 MB state), the bytes
the whole program holds, and the bytes the time-travel history keeps.

```text
$ gay shot examples/games/horde --out out/horde.png --ticks 900 --profile
...
memory: state 2.8 MB (13517 values), heap 18.5 MB (peak 21.6 MB, limit 1.00 GB)
     bytes  share kind       items  largest parts of the state
    1.2 MB  43.0% vector       300  chasers
  833.6 KB  29.0% vector       202  reach
  297.5 KB  10.4% map            6  flow
  148.3 KB   5.2% vector      2304  nav.cost
    4.0 KB   0.1% vector         2  chasers[0]  (biggest of 300)
   ...
```

- **state** is what the current state retains, as ysc counts it: imbl keeps a vector's
  items in chunks of 64 values (1.5 KB) past 32 items, and a map has nodes of its own, so
  small vectors and maps cost more than their items. Parts the state shares with itself
  count once. **values** counts the maps, vectors, strings (map keys too), numbers, ... in it.
- **heap** is every byte the program has allocated and not freed (the engine's too), as
  ysc's counting allocator sees it ([the limit](troubleshooting.md));
  **peak** is the most it held since the profiler started, and **limit** the game's
  `memory-limit`. In `edit` it is the hosted game's own process.
- **history** is what the F2 time-travel history keeps on top of the current state
  (`run` and `edit` keep up to 600 states or 64 MB; `shot` keeps none).
- **largest parts** are the state's 20 biggest parts, up to 8 levels down, each with its
  path (`flow.dist`, `ents[3].pos`). A part counts everything under it, so a key and its
  biggest child are both listed. The items of a vector, and the entries of a map with more
  than 32 keys, are usually many things of one kind: the biggest one (three, for a map)
  stands for the rest, marked `(biggest of N)`.
- **memory warning**: the state grew in at least 8 of the last 10 samples, by 16 KB and a
  tenth of its size or more. A game that fills up and then holds steady, or goes up and
  down, gets no warning. The F1 overlay shows the same as `mem state growing +629 B/tick`.

F1 in a `run` window adds `mem state 2.8 MB  heap 521 MB  history 63.9 MB`.

### In the browser

The browser's profiler (the editor's Profile tab in `edit.html`, `game.profileRequest`) watches the
memory the same way, with the desktop's code
([crates/gay-ys-host/src/memory.rs](../crates/gay-ys-host/src/memory.rs)) and its report has the
same `memory` section, with `runtime: "ysc (browser)"`. Two numbers differ: **heap** is the page's
wasm memory, which every runtime on the page shares (the editor's and each hosted game's), and
**history** is always 0, as the browser keeps no time-travel history. F1 shows
the page's numbers over the game, without a history: `mem state 2.8 MB  heap 39.1 MB`.

### For agents: the `memory` section

`{cmd: profile, ticks: N}` in `gay edit --cmd` replies `memory` beside `profile`
(the hosted game's numbers; `host-memory-of` in [host](prelude/host.md)), and the
profile report (`run`/`shot --profile-out`, `{cmd: profile, report: true}`; see
[the report](#the-report-for-tools-and-agents)) has it as `memory`, beside `frames`.
Sizes are in bytes, and the keys say so:

| key | what |
| --- | --- |
| `runtime` | `ysc`, or `ysc (browser)` |
| `tick` | the tick the numbers are from |
| `state-bytes` | what the current state retains |
| `state-values` | `{total maps vectors lists sets strings keywords numbers other}` |
| `heap-bytes`, `heap-peak-bytes`, `heap-limit-bytes` | the program's allocations now, the most since the profiler started, the limit (`null`: none) |
| `history-bytes`, `history-states` | what the time-travel history keeps, and how many states |
| `sample-every-ticks` | ticks between samples |
| `samples` | `[{tick state-bytes heap-bytes history-bytes}]`, oldest first, up to 600 |
| `largest` | `[{path at bytes share kind items of}]`, biggest first: `path` is the keys and indexes (`["ents", 3]`), `at` the same as text (`ents[3]`), `share` of the state (0 to 1), `kind` (`map`, `vector`, `string`, ...), `items` (entries, items, or a string's bytes), `of` (null, or N when this item stands for N) |
| `growth` | `{window-ticks state-bytes-per-tick state-bytes-per-second growing warning}`: `warning` is a sentence, or null |

## GPU time

Where the GPU can time its own work, the engine measures how long each frame takes on
the GPU, not only on the CPU. It asks the device for timestamp queries
(`TIMESTAMP_QUERY`) when the adapter has them: Vulkan, Metal and DX12 on the desktop
(lavapipe too), and WebGPU in the browser. WebGL2 has none, so there the numbers are
simply missing and nothing else changes.

Each render pass of a frame (the 2D layers, each 3D scene, each `post` shader) writes a
timestamp when it starts and ends; a frame's GPU time is the sum of its passes, so time
the GPU sits idle between them doesn't count. The timestamps are read back without
waiting, so a frame's number arrives a frame or two later and the frame rate is not
affected.

It shows up in four places:

- **F1** in a `run` window or the browser: a `gpu` line under the tick time, a moving average.
  `not timed` means the adapter has no timestamp queries.
- **`--profile`**: `run --profile` and `shot --profile` end with
  `gpu: 0.412 ms per frame over 812 frames drawn` (`shot` only draws the frames it
  saves).
- **The editor's Profile tab**, beside Start and Reset while it counts: the window's
  GPU ms per frame. The game is drawn inside the editor's frame, so this is the whole
  editor frame, game included (`host-gpu-ms-of` in [host](prelude/host.md)).
- **The browser**: `window.game.stats.gpuMs` has it on WebGPU. Chrome rounds timestamps to 100 µs unless it is
  started with `--enable-webgpu-developer-features` (or that flag in chrome://flags), so
  very light frames read 0.

`just perf --gpu` adds a table after the regression check: each game drawn
headlessly at its logical size as it plays its bench input, median GPU ms per frame
(after the warmup, up to 60 frames a run). Those numbers depend on the GPU far more than
tick times depend on the CPU, and no floor scales them, so they are shown but never
compared with the baseline or written to it. On a software GPU (lavapipe in the cloud
containers) they mostly say how many pixels a game fills; compare them between
branches on the same machine.

```text
$ just perf --only pong,sparks,cubes --gpu
...
gpu (not compared)     ms per frame
cubes/gpu                     5.071
pong/gpu                      2.060
sparks/gpu                    1.473
```

## Spikes: each tick's time

Averages hide the one slow tick that makes a game stutter. The engine keeps the times of
the last 600 ticks (the same window F2's time travel keeps states for), one sample per
tick: `tick-ms` (the whole update), `ys-ms` (the part in YS), and in a window `frame-ms`
(the longest frame interval while that tick was the newest) and `gpu-ms` (see above;
it comes back a frame or two late, so it lands on a nearby tick).

A tick is a **spike** when its update took longer than one tick's budget
(`1000 / tick-rate` ms, 16.7 at 60; `why: "tick"`), or when a frame took longer than
1.5 budgets and twice the run's median frame (`why: "frame"`: a hitch outside the
update, such as the GPU or the OS; the "twice the median" part keeps a 30 Hz screen
from making every frame a spike).

- **F1**: under the numbers, a graph of those ticks, newest at the right: frame time
  behind, tick time in front, spikes red, a yellow line at the budget (the top is two
  budgets). The line under it gives the slowest tick and the number of spikes.
- **F2**: spikes are red marks on the timeline; `[` and `]` jump to the previous and
  next one, so time travel lands on the state right after the slow tick (the bar says
  `SPIKE (tick) tick 23.1 ms`). With F1 on, a white line marks it on the graph.
- **`--profile`**: `run` and `shot` end with `frames: last 120 ticks  tick ms p50 0.05  p95 0.08
  p99 0.12  max 0.40 (tick 1)  spikes 0 (budget 16.7 ms)`. `shot` draws no frames between ticks, so
  it has tick and YS times only.
- **The editor**: `{cmd: profile, ticks: N}` replies `frames` for those N ticks of the
  hosted game ([editor.md](editor.md)), and `host-frames-of` gives a hosting game the
  same ([host](prelude/host.md)).
- **The browser**: `window.game.stats.frames.report()` gives the same section, and
  `profileRequest({take: true})` answers `frames` beside `rows`.

## A record from a player

A game that runs badly runs badly on someone else's machine. With `run: {performance-record: true}` in
`config()`, a game can read `engine://performance.json`: how it has run where it is running now, in a
bundle and in the browser as well as in `gay run`. A menu entry reads it and hands it to the player to
save, as [`examples/games/sparks`](../examples/games/sparks/main.ys) does with P:

```yaml
!ys-0
defn config()::
  title: Embers
  run: {performance-record: true}

defn init(env)::
  ran: 0

defn update(s in):
  effects =: cond(
    in.pressed.p [fs-read("record" "engine://performance.json")]
    fs-ok?(in "record") [fs-save-as("saved" "embers-performance.json" fs-data(in "record"))]
    :else [])
  apply fx: s effects

defn view(s)::
- {text: 'p: save a performance record', x: 20, y: 20}
```

The record holds times and sizes only. It has nothing of the game's state, its saves or the player, and
the engine sends it nowhere: what happens to it is up to the game and the player.

| Key | Meaning |
| --- | --- |
| `performance-record` | the record's format, `1` |
| `engine` | the engine's version |
| `game` | the game's `title` and `version` from its config (`null` when it gives none) |
| `platform` | `desktop` or `web`, as `env.platform` |
| `tick-rate` | updates a second (0: turn-based) |
| `gpu` | `timed` and `ms-per-frame`, a moving average; `null` before a frame was drawn |
| `memory` | `state-bytes` and `heap-bytes` now |
| `frames` | the last 600 ticks and the spikes among them ([`frames`](#frames)) |

`shot`, `test` and a game without the key get an `error` answer instead. `replay` brings the answer
that was recorded.

## For agents

Everything above that people read as text or pixels is also JSON, with units in the key
names and `null` where something wasn't measured.

### `frames`

From `{cmd: profile}` (and `host-frames-of`), `game.stats.frames.report()` in the
browser, and the profile report (`--profile-out`, [the report](#the-report-for-tools-and-agents)):

| key | what |
|---|---|
| `budget-ms` | one tick's budget, `1000 / tick-rate` |
| `spike-frame-ms` | the frame time above which a frame counts as a spike |
| `count`, `first-tick`, `last-tick` | how many ticks are listed, and which |
| `summary` | for `tick-ms`, `ys-ms`, `frame-ms`, `gpu-ms`: `{avg, p50, p95, p99, max, max-tick}`, or `null` when none was measured |
| `spikes` | `[{tick, why, tick-ms, ys-ms, frame-ms, gpu-ms}]`, oldest first; `why` is `"tick"` or `"frame"` |
| `ticks` | `[{tick, tick-ms, ys-ms, frame-ms, gpu-ms}]`, every kept tick, oldest first |

To look at a spike, replay the run to that tick: `shot <game> --input FILE --ticks T
--state s.json` saves the state after it.

## Regression check

```bash
just perf --against ../old/gay # build in release mode, then compare with another engine
just perf --only pong,boundary # only cases whose name contains one of these
just perf --update             # keep this machine's numbers in out/perf-baseline.json
```

`gay bench` runs headless (no window, no GPU) and measures these cases:

- `<game>/load`: `Game::open` for every folder in `examples/games/` with a `main.ys`, which
  loads the prelude, compiles the game and the
  driver and calls `init`.
- `<game>/tick`: one `update` call as `shot` makes it, input in and view and effects out. The input
  is the game's `bench.jsonl` if it has one, else its `demo.jsonl` (a `run --record` file), else
  empty input (`bench --rollback` warns about that). Add a `bench.jsonl` to a game to measure it
  while something happens, not idle.
- `boundary/state-1000` and `boundary/view-1000`: the "kept in YS" columns of the
  table above at 1000 entities, without and with a view of 1000 rects.
- `boundary/tree-1000`: `scene-draw` of 1000 scene entities in 200 parent/child chains
  four deep, ten roots turning each tick, so every world pose is worked out again
  ([parent and child entities](prelude/scene.md#parent-and-child-entities)). About twice
  a flat scene's draw; entities without a parent cost what they did.
- With `--gpu`, also each game's GPU time per frame, for information only (see
  [GPU time](#gpu-time)).

`--against ENGINE` first has another `gay` measure the same cases, such as a build of `main` or the
last release's, and compares the two. A case more than the tolerance (25% by default,
`--tolerance PCT`) slower makes the command exit 1, and one that much faster is reported as `faster`.
A game the other engine can't run is `new` and does not fail.

Without `--against`, the numbers are compared with `out/perf-baseline.json` (or `--baseline FILE`),
which `--update` writes: measure, change the engine, measure again. When there is no such file they
are only printed. The repository holds no baseline, because one machine's numbers don't fit another:
the particle cases spend their time in memory and the floor below in the YS runtime, and how the two
compare depends on the processor.

### Dealing with noise

A machine is not equally fast from one minute to the next, so the check does not compare
milliseconds by default:

- **Relative to a floor.** Each run also
  times the cheapest YS call there is (`=>: 1`, the floor), and every
  case is stored and compared as a multiple of it (`x_floor` in the baseline). A
  machine that is twice as fast for a while makes both twice as fast, so the ratio stays.
  `--absolute` compares the milliseconds instead.
- **Medians and warmup.** A run ticks a game `--warmup` times (20) without counting
  them, then takes the median of the next `--ticks` (120). Each case runs `--runs`
  times (3), interleaved with the other cases so a slow patch on the machine is
  spread over all of them, and the median run counts.
- **A second look.** A case that comes out too slow is measured again, on the other engine
  too, and this engine's faster and the other's slower number count, so one noisy stretch
  does not fail the check.

In a cloud container, back-to-back runs stayed within about 10% of each other per
case (`load` up to about 17%), which is why the default tolerance is 25%. On a laptop,
plug it in and close busy programs first. The
`boundary/view-1000` case is the most sensitive to engine-side changes.

The floor is tiny (about 0.02 ms), so the ratios are large and the floor's own noise shows in them.
A change to the runtime itself (crates/gay-ys) is what moves these numbers.

## Numbers every night

The Performance workflow (`.github/workflows/perf.yml`) measures every night what heavy moments of
three [example games](https://github.com/Bogay/gay-engine-examples) cost: Eaveline's castle town, a
battle of 400 units in Saltmarch and the big works in Rulewright. `perf/scenes.yaml` lists them, each
with the input that leads there. To run it on your machine, with `valgrind` and `faketime` installed:

```bash
just perf-metrics --examples ../gay-engine-examples --reference ../gay-engine-0.7.0/gay
```

It takes about 15 minutes. Each scene plays on this engine and on the `--reference` one, which is the
last release's in the nightly run, so a new release starts the ratios at 1 again:

| Number | Meaning |
|---|---|
| `instructions`, `reference-instructions`, `ratio` | The machine instructions of the whole run, the game's load too, counted by valgrind on both engines. Two runs differ by about a millionth, whatever the machine's speed. A `ratio` of 1.1 is 10 % more than the reference. |
| `ms`, `reference-ms`, `time-ratio` | The mean time of an update over the scene's last updates, each with its quickest of 3 runs. The same engine twice differs by up to 25 % on a cloud machine, so only several nights in a row say something. |
| `calls` | The calls of YS functions in the whole run, the same on every machine. |
| `state-bytes`, `heap-peak-bytes` | The size of the state at the end, and the most memory the run took. |
| `wasm` | The browser engine's size in bytes, `raw` and as `gzip -9`. |

An instruction count sees no cache misses and no waiting, so the times are there to catch what it
misses. The summary page warns when a scene takes 3 % more instructions than the night before, when
it was 25 % slower than the reference for three nights, and when its state is so small that the input no longer
leads to the scene. None of these fails the run.

The games are the newest ones, so a game that already uses what the release doesn't have has no `ratio`
until the next release, and `reference-error` says what is missing. Its `instructions` are then compared
with the night before, when the games have not changed since.

Each night adds one line of JSON to `nightly.jsonl` on the `metrics` branch, which shares no history
with `main`. The website's [Speed page](https://gay-engine-website.bogay.workers.dev/speed/)
(`website/public/speed.js`) draws the last 90 nights. To read them in a terminal:

```bash
git fetch origin metrics
git show FETCH_HEAD:nightly.jsonl | jq -c '[.at, .commit[:8], (.scenes | map_values(.ratio))]'
```

## Memory over a long run (soak test)

```bash
scripts/soak.py                 # about an hour
scripts/soak.py --minutes 10    # a shorter look
scripts/soak.py --no-windows    # the relay and its bot rooms only
```

It is not part of `cargo xtask check`: it takes an hour. It runs, under a private
Xvfb display:

- the relay (`gay-server run examples/server/relay`, with `--metrics`), with bot rooms (Python
  WebSocket clients, no game) that play, end and start again, drop out and rejoin, drop out for good
  (the seat expires) or give up before the room starts, and a lobby that lists rooms every few
  seconds;
- Pong online: two windows in one room for the whole run, fed random keys;
- Tumble alone (Rapier physics): random keys and clicks, and R (a new physics world)
  about once a minute.

Every 10 seconds it samples each process's RSS, threads and open files into
`out/soak/samples.csv`, with the relay's actors, sockets and input-log bytes from its `/metrics`.
After a warm-up it compares the first and last tenth of the samples and fails a
process whose RSS grew more than `--budget-mb` (and `--budget-pct` of where it
started), or that died. The relay's input logs are meant to grow up to their cap
(`relay::MAX_LOG_BYTES`), so their size is subtracted first. `out/soak/report.txt`
has the verdict, the trend in MB an hour, and threads and file counts.

What the first runs found (libys 0.3.7), all in libys rather than in the engine:

- **libys kept every result.** Each `load_ys_to_json` call appends the value of
  its YS document to the YS stream (`stream()`, the atom
  `ys::v0::global/stream-values`) and never clears it, so every tick's view and
  effects stayed in memory: games grew by about 10 MB a second. `Ys::eval` now empties
  it every 16 calls.
- **The YS compiler keeps a little of everything it builds**, about 1.5 KB a call plus
  more for every node of a YS literal. Ticks now send their input as JSON inside a
  `!clj` block (`game::tick_source`), which keeps about 0.7 KB a tick instead of 4.7.
- **Glojure caches every `.method` lookup by the address of the object** (`fomCache`
  in its `pkg/lang/struct.go`) and never forgets one. Clojure walks vectors a chunk
  at a time with `(.nth chunk i)` on a fresh chunk each time, so `for` and `doseq`
  over a vector kept a few hundred bytes every time they ran. The engine (and the
  browser's `ys-worker.js`) redefine `chunked-seq?` to always say no, which sends
  them down the plain path. Core functions compiled into libys itself still go the
  chunked way: in game code that runs every tick, prefer `map`, `filter`, `reduce`,
  `mapv` and `into` over `keep`, `keep-indexed`, `map-indexed`, `group-by`,
  `frequencies` and `zipmap`, which leak 150 to 400 bytes a call.

What is left is about 1 KB a tick that the YS compiler keeps when it builds the
`=>:` of the tick program. It needs a fix in YAMLScript or Glojure.

### On ysc

Running `scripts/soak.py --minutes 8 --editor maze` (8-minute run,
120 s warm-up, 32 MB / 5% budget) confirmed the libys leak is gone on ysc:

- `relay`: `69.2 -> 47.5 MB` (`-21.7 MB`, trend `-164.3 MB/h`), 0 bot errors
- `online-a` (`pong`): `180.3 -> 179.8 MB` (`-0.5 MB`, trend `-4.7 MB/h`)
- `online-b` (`pong`): `181.1 -> 180.5 MB` (`-0.6 MB`, trend `-6.0 MB/h`)
- `solo` (`tumble`): `175.0 -> 169.6 MB` (`-5.4 MB`, trend `-19.3 MB/h`)
- `editor` (`maze`): `499.3 -> 513.1 MB` (`+13.8 MB`, trend `+125.4 MB/h`)

The editor's rise was not a leak but time travel filling up: the editor runs with the same 600-state
history as `run`, and the 64 MB cap on it measured kept states 4 to 25 times too small. ysc's big
vectors and big maps are imbl trees that allocate whole chunks (a vector chunk is 64 values, about 4
KB; vectors of up to 32 items have a small form now, see "Small vectors" below), and the estimate
counted only the items. It now counts chunks and nodes, each shared one once
(`crates/gay-ys/tests/retained.rs` checks it against the allocator to within 1.6x). Time travel
measures each kept state as what it adds on top of the one before it (#202), and that growth
estimate is checked against the allocator the same way. Driving the editor on `maze` with clicks and
drags for 8 minutes now levels off at about 300 MB (about 215 kept states) instead of about 600 MB;
idle, or with no history, it stays near 205 MB.

The libys leak workarounds (`FORGET_STREAM` and `NO_CHUNKS` in `crates/gay-core/src/ys.rs`,
`ysweb-nochunks` and `GOMEMLIMIT` in `web/ys-worker.js`) went with libys in 0.3.0.

#### An hour, desktop and browser

`scripts/soak.py --minutes 60 --editor maze` (4-core cloud container,
lavapipe, 2026-11-23):

| process | after warm-up | at 60 min | trend |
|---|---|---|---|
| relay (minus input logs) | 59 MB | flat | -96 MB/h; 0 bot errors, 164 rooms, 145 rejoins |
| pong online A | 198 MB | 211 MB | +5 MB/h |
| pong online B | 197 MB | 205 MB | +11 MB/h |
| tumble (physics) | 186 MB | 193 MB | +10 MB/h |
| editor (maze) and its hosted game | 721 MB (at 20 min) | 733 MB | -17 MB/h |

The editor's time-travel history fills over its first 15 to 20 minutes (441 MB at
6 minutes, 816 at 20, then between 690 and 850 while old states are dropped and
Play / Stop restarts the game) and then levels off. With the old 6-minute warm-up
the soak called that growth a failure, so the editor now gets a 20-minute warm-up
(the first third of a shorter run). The history still holds a few hundred MB more
than its 64 MB `HISTORY_BYTES` estimate; that is a size question, not a leak.
Judged over the remaining 40 minutes, a simulated editor leak of 100 MB/h on top
of the same ±80 MB swings still fails nearly every time (46 of 50 seeds), and
one of 60 MB/h about half the time.

The browser on ysc wasm (`web/engine/pkg`): one headless Chromium per page, driven by
Playwright for 60 minutes with random keys, clicks and drags. Wasm memory is the
sum of the pages' `WebAssembly.Memory` buffers; RSS is the renderer process's.

| page | wasm memory 2 -> 60 min | renderer RSS 2 -> 60 min |
|---|---|---|
| `play.html#pong` | 50.7 MB, flat | 201 -> 212 MB |
| `play.html#maze` | 50.7 MB, flat | 197 -> 205 MB |
| `play.html#tumble` | 52.1 -> 54.6 MB | 207 -> 220 MB |
| `edit.html#maze` | 71.1 -> 72.8 MB | 238 -> 422 MB |

Wasm memory stays far below the 4 GB wasm cap, so `GOMEMLIMIT` and the libys
browser leaks don't come into play on ysc. A wasm memory never shrinks, so
tumble's +2.5 MB is its high-water mark creeping up, about 60 MB a day.

The editor page's renderer grows about 3 MB a minute, even when idle, and none of it is in wasm or
the JS heap. It comes from the test harness: the idle editor polls its watched files with about 14
`fetch` calls a second (`Watches.poll` in `web/fs.js`), and the DevTools Network domain that
Playwright turns on keeps their response bodies. In headless Chromium with no DevTools attached the
same page levels off (370 -> 380 MB in 12 minutes), so don't read renderer growth under Playwright
as a leak without that check.

## Bundle size without libys

0.3.0 removed libys (#157), so a bundle no longer carries a second YS runtime.
`bundle examples/games/pong` on Linux x86_64 (release build; the web export with
`web/engine/pkg` built, 11.7 MB of wasm, uncompressed):

| | 0.2.0 on ysc | 0.2.0 with libys | 0.3.0 |
|---|---|---|---|
| desktop (`bundle`) | 55.0 MB | 83.8 MB (`--libys`) | 63.1 MB |
| web (`bundle --web`) | 16.6 MB, 34 files | 26.2 MB (`--wasm`) | 16.9 MB, 33 files |

What libys added and 0.3.0 no longer ships: `libys.so` (28.8 MB) on the desktop; in a
web export ys.wasm (`ys-gz.wasm`, 9.2 MB gzipped, 51 MB once unpacked), the compiled
prelude for it (`src/prelude.clj`, 441 KB) and its worker, WASI host and Clojure cache
(`ys-worker.js`, `wasi.js`, `codecache.js`, 20 KB; `ys.js` went from 5.0 KB to 0.9 KB).
The engine binary dropped `libloading` and the codecache. The rest of the difference
between the 0.2.0 and 0.3.0 columns is features added since 0.2.0 (the binary grew from
54.2 MB to 61.3 MB, the web export's JS and prelude by about 0.3 MB), not libys.
