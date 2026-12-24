**Wrong particle and clip files say what is wrong.** A flat particle file with `area: 1.5` or
`gravity: [0]`, and a sprite clip with `durations` whose `frames` isn't a list, stopped the game
with an internal error. The check now names the key and what it takes.
