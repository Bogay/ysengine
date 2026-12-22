**`gay fuzz` plays a game on random input to find what breaks it.** `gay fuzz <game-dir>` runs
the game without a window, holds random sets of the keys the game reads, and looks for errors,
updates that never end, NaN in the state and engine panics. A problem that happens again from a
fresh start is saved as a recording for `gay replay` and `gay shot --input`
([docs/testing.md](docs/testing.md#random-input-gay-fuzz)).
