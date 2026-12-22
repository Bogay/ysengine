# core: effects, dice and the basics every game uses

The functions every game leans on: returning effects with a state, dice, overlap tests and reading
JSON and YAML. The code is in
[`crates/gay-core/prelude/00-core.ys`](../../crates/gay-core/prelude/00-core.ys).

- `fx(state effect...)`: return effects with the new state. `state` may itself be an fx
  result: then the new effects go after its own, so a helper that returns `fx(...)` can be
  given more by its caller (`fx(save-and-leave(s) {"sound" "coin"})`).
- `fx-split(r)` takes what `init`, `update` or a helper returned apart into
  `[state effects]`; a plain state gives `[state []]`. Use it to change the state inside an
  fx result (`s effects =: fx-split(r)`, then `apply(fx changed effects)`). An fx result with a
  key added by hand (`assoc(r "score" 1)`) or holding another fx result as its state stops
  with an error, because the state would otherwise be lost without a word. `engine-split` is
  the same function under its old name. In tests, `test-update` and `test-effects` give the
  effects of one update (docs/testing.md).
- `roll(state)` returns `[r state']`, a deterministic random float in [0, 1).
  It uses and advances `state.seed`, so put the seed into the state in `init`.
- `clamp(x lo hi)`, and `hit?(a b)` for overlap of rects, maps that have `x y w h` or `[x y w h]` vectors.
- `json/load(text)` and `json/dump(data)` read and write JSON text. `yaml/load(text)` reads
  YAML text the way `data/*.yaml` is read (map keys become strings, an empty text is nil, bad
  YAML is a catchable error that gives the line), and `yaml/dump(data)` writes it exactly as the
  `fs` effect's `yaml` writes a file, so a "copy as YAML" panel shows what a save would hold.
  They run on the desktop and in the browser, not in a lint rule function.
- `System/exit` and `exit` don't quit: they stop the game with an error, because they
  would close the editor or a host with it. Quit with the `{"quit" true}` effect. The
  other `System/` functions (`getenv`, `nanoTime`, ...) work as before.
