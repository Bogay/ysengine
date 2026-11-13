# scene (`src/prelude/45-scene.ys`)

Split a game into scenes (title, play, game over, ...) without a big `cond`
in `update` and `view`. The current scene is the string in `s["scene"]`; set
it in `init`.

```yaml
defn init(env):
  =>: {"scene" "title" "score" 0}

defn title-update(s input):
  if input.pressed.enter: scene-go(s "play") s

defn update(s input):
  scene-update: s input hash-map("title" title-update "play" play-update)

defn view(s):
  scene-view: s hash-map("title" title-view "play" play-view)
```

| Function | What it does |
|---|---|
| `scene-go(s name)` | Switch scenes. The old scene is kept in `s["scene-prev"]`. |
| `scene-is?(s name)` | Is `name` the current scene? |
| `scene-update(s input table)` | Call `table[scene](s input)`. Whatever it returns, including `fx(...)`, is passed through. |
| `scene-view(s table)` | Call `table[scene](s)`. |

A scene with no entry in the table is an error that names the scene and the
known ones. Build the table with `hash-map(...)`: a bare `{...}` flow map on
its own line is parsed as YAML, not code.

Setup for a new scene (resetting a level, starting a timer) is ordinary code
next to the switch: `start-level(scene-go(s "play"))`.
