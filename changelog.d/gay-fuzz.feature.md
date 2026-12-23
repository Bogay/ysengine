**`gay fuzz` plays a game on random input to find what breaks it.** `gay fuzz <game-dir>` runs
the game without a window, holds random sets of the keys the game reads, and looks for errors,
updates that never end, NaN in the state and engine panics. A game that defines
`fuzz-key(state)` guides it: each new value is a place later runs start from, so they get ever
farther in. `fuzz-check(state)` states the game's own rules, and `--input FILE` starts from a
recording. A problem that happens again from a fresh start is shortened to the inputs it takes
and saved as a recording for `gay replay` and `gay shot --input`; `--json` prints it all for a
script ([docs/testing.md](docs/testing.md#random-input-gay-fuzz)).
