# sound (`src/prelude/82-sound.ys`)

Builders for the `sound` and `music` effects. Return them from `update` with
`fx`, like any other effect:

```yaml
defn update(s in):
  if in.pressed.space:
    fx: s play-sound("jump" "pitch" 1.2) play-music("theme" 0.5)
    =>: s
```

Sounds and music are files in the game's `assets/` folder: `<name>.wav`,
`.ogg` or `.mp3`, tried in that order (or give the extension in the name).

## Helpers

- `play-sound(name & options)` plays a sound once. Options are key-value pairs:
  - `"volume"`: 1 plays it as recorded, 0.5 at half, up to 4.
  - `"pitch"`: 1 as recorded, 2 an octave up (and twice as fast), 0.5 an octave down.
  - `"pan"`: -1 is the left speaker only, 0 the middle, 1 the right.

  `play-sound("hit" "volume" 0.5 "pan" -0.3)` is `{"sound" "hit" "volume" 0.5 "pan" -0.3}`.
- `play-music(name [volume])` loops a track. There is one music track at a time:
  a new one replaces the old. The same track again only changes the volume, so
  it is fine to return it from every update (delve does).
- `stop-music()` stops the music.
- `sound-pan(x width)` is a pan for a screen position: -1 at x = 0, 0 in the
  middle, 1 at x = width.
- `sound-falloff(dist range)` is a volume for a distance: 1 at 0, fading to 0 at
  `range` and beyond.
- `roll-pitch(state spread)` returns `[pitch new-state]` with the pitch in
  `[1 - spread, 1 + spread)`, using the state's seed like the [rng](rng.md)
  helpers. A little pitch variety keeps repeated sounds from getting tiresome:

```yaml
defn on-hit(s enemy):
  p s =: roll-pitch(s 0.08)
  fx: s play-sound("hit" "pitch" p "pan" sound-pan(enemy.x 800) "volume" sound-falloff(abs(enemy.x - s.x) 600))
```

## Where sound plays

| | Sound |
|---|---|
| `gay-engine run` | the default audio device, through rodio |
| `run --mute`, `replay`, `shot` | silent; each effect prints `[sound] name` or `[music] name` |
| no audio device, or built with `--no-default-features` | the same as muted, with one note at start |
| browser | WebAudio, after the first click or key press on the page; `:mute` in the REPL toggles it |

Sound is output only, so it never changes what `update` sees, and record and
replay stay deterministic. A missing or broken file is reported once per name.
