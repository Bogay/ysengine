**When a press came, finer than a tick.** `input.press-times` gives each key, mouse button and
gamepad button in `pressed` its time in seconds within the update's `dt`, such as
`{"space" 0.0071}`, so a rhythm game no longer rounds a press to a tick
([docs/game-api.md](docs/game-api.md)).
