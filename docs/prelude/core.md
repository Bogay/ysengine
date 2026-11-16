# core (`src/prelude/00-core.ys`)

- `fx(state effect...)`: return effects with the new state.
- `roll(state)` returns `[r state']`, a deterministic random float in [0, 1).
  It uses and advances `state.seed`, so put the seed into the state in `init`.
- `clamp(x lo hi)`, and `hit?(a b)` for overlap of maps that have `x y w h`.
- `System/exit` and `exit` don't quit: they stop the game with an error, because they
  would close the editor or a host with it. Quit with the `{"quit" true}` effect. The
  other `System/` functions (`getenv`, `nanoTime`, ...) work as before.
