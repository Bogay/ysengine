# core: effects, dice and the basics every game uses

The functions every game leans on: returning effects with a state, dice, overlap tests and reading
JSON and YAML. The code is in
[`crates/gay-core/prelude/00-core.ys`](../../crates/gay-core/prelude/00-core.ys).

## Functions

| Function | What it does |
| --- | --- |
| `fx(state effect...)` | The state with effects to return from `init` or `update`. `state` may itself be an fx result: then the new effects go after its own, so a helper that returns `fx(...)` can be given more by its caller (`fx(save-and-leave(s) {"sound" "coin"})`). |
| `fx-split(r)` | `[state effects]` from what `init`, `update` or a helper returned; a plain state gives `[state []]`. See [Changing an fx result](#changing-an-fx-result). |
| `roll(state)` | `[r state']`, a deterministic random float in [0, 1). It uses and advances `state.seed`, so put the seed into the state in `init`. |
| `clamp(x lo hi)` | `x` kept between `lo` and `hi`. |
| `hit?(a b)` | Do two rects overlap? Each is a map with `x y w h` or a `[x y w h]` vector. |
| `json/load(text)`, `json/dump(data)` | Read and write JSON text. |
| `yaml/load(text)` | YAML text read the way `data/*.yaml` is read: map keys become strings, an empty text is nil, and bad YAML is a catchable error that gives the line. |
| `yaml/dump(data)` | YAML text exactly as the `fs` effect's `yaml` writes a file, so a "copy as YAML" panel shows what a save would hold. |

The JSON and YAML functions run on the desktop and in the browser, not in a lint rule function.

## Changing an fx result

`fx-split` takes an fx result apart so you can change its state: `s effects =: fx-split(r)`, then
`apply(fx changed effects)`. An fx result with a key added by hand (`assoc(r "score" 1)`) or
holding another fx result as its state stops with an error, because the state would otherwise be
lost without a word. `engine-split` is the same function under its old name. In tests,
`test-update` and `test-effects` give the effects of one update ([testing](../testing.md)).

## Quitting

`System/exit` and `exit` don't quit: they stop the game with an error, because they would close the
editor or a host with it. Quit with the `{"quit" true}` effect. The other `System/` functions
(`getenv`, `nanoTime`, ...) work as before.
