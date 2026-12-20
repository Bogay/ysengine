# anim-graph: animation state machines as data

An optional package, not part of the prelude: a file in `animations/` says which clip
plays in which state and when the state changes, and changes crossfade without ever
snapping. It works the same for glTF clips on meshes, [timeline](../prelude/timeline.md)
clips and sprite frame clips. It is plain YS in
[`plugins/anim-graph/`](../../plugins/anim-graph/), loaded with `requires: [anim-graph]`.

A graph is data and a player is a plain map in the game state, and every step is a pure
function of the graph, the player, the params and `dt`, so players save, rewind (F2), roll
back and travel online with the rest of the state.

## A graph file

A file in `animations/` with a `states` key is a graph, the way `frames` marks a frame
clip and `tracks` a timeline clip.

```yaml
# animations/hero.yaml: the Gearyard robot
start: idle
fade: 0.15                    # default crossfade, seconds
params: {speed: 0, grounded: true}   # names a condition may read, with defaults
lengths: {Jump: 0.71, Punch: 0.54}   # glTF clip seconds (see "Clip lengths")
states:
  idle: {clip: Idle}
  move:                       # a 1D blend space on props.speed
    blend: speed
    clips: [[0.5, Walking], [4, Running]]
    sync: true                # both clips share one phase, so feet line up
    events: [{at: 0.25, name: step, vfx: dust}, {at: 0.75, name: step, vfx: dust}]
  jump: {clip: Jump, loop: false}
  punch: {clip: Punch, loop: false, then: idle, fade: 0.05}
  death: {clip: Death, loop: false}
go:                           # tried top to bottom, first match wins
- {from: '*', to: death, on: die}
- {from: [idle, move], to: punch, on: punch}
- {from: [idle, move], to: jump, on: jump, buffer: 0.15}
- {from: jump, to: idle, when: {grounded: true}, after: 0.2}
- {from: idle, to: move, when: {speed: {above: 0.1}}}
- {from: move, to: idle, when: {speed: {below: 0.1}}, fade: 0.25}
```

States:

| Key | Meaning |
|---|---|
| `clip` | The clip the state plays: a frame or timeline clip in `animations/`, or a clip of the entity's glTF file. A state has one of `clip`, `blend` and `by`. |
| `blend: param`, `clips` | A 1D blend space: `clips` is `[[value clip] ...]`, values rising. The two clips either side of the param's value share the weight; at or past an end, that end's clip plays alone. `sync: true` runs them on one phase (a pass is their lengths mixed by weight), for walk and run cycles of different lengths. |
| `by: param`, `clips` | Picks one clip by the param's value: `clips: {n: walk-n, e: walk-e, s: walk-s, w: walk-w}` (a value is looked up as it is, then as a string, so `{true: jump, false: fall}` works for a boolean; an unknown value plays the first clip by key). Changing the value keeps the state's time, so a sprite turns mid-stride without restarting. The 2D answer to directional blend trees. |
| `events` | Notifies the state owns: `[{at, name, ...}]`, `at` a fraction (0 to 1) of a pass. They give glTF clips footsteps and hit frames, which the files can't carry. They come only from the current state, and in a blend without `sync` they follow its heaviest clip, so a blend never steps twice. A `vfx` key plays an effect at the entity under `ag-animate`, as a [timeline](../prelude/timeline.md) event's does. |
| `loop` | Overrides the clip's loop. |
| `speed` | How fast the state's clock runs: a number, or the name of a param. |
| `then: state` | Short for a transition to that state at the clip's end. |
| `fade` | Seconds to fade into this state, when the transition doesn't say. |

Transitions (`go`), tried in file order; at most one fires per step:

| Key | Meaning |
|---|---|
| `from`, `to` | `from` is a state, a list of states, or `'*'` (any). A transition to the state it is already in is skipped unless `restart: true`. |
| `on: name` | A trigger the game fired (`ag-fire`). A trigger lasts one step and is then gone, so it can't fire late; `buffer: 0.15` keeps it that many seconds (input buffering). |
| `when` | Conditions on params that must all hold: `{grounded: true}` equals, `{mode: [run, dash]}` one of, `{speed: {above: 0.1}}` with `above`, `below`, `at-least`, `at-most`, `not`. A list of such maps means any one of them. |
| `after: secs` | Only once the state has run this long. |
| `at: end` or `at: 0.8` | Only when the clip reaches its end, or that fraction of a pass (exit time). A looping state passes it once per pass; one that doesn't loop stays past it. Needs the clip's length. |
| `fade`, `ease` | Crossfade seconds (default the target state's `fade`, then the file's) and an [ease](../prelude/ease.md) curve name (default linear). |
| `sync: true` | Start the target at the phase the source is at (walk to run with the feet in step). |
| `hold: true` | Nothing may interrupt this fade until it is done. |

### Following the game's own state

Many games already keep a state for the player, such as `fsm`. `follow: mode` puts the
graph in the state named by the `mode` param, and `go` then only says how pairs fade or
when they may change:

```yaml
# animations/fox.yaml
follow: mode                  # props.mode is "idle", "run" or "hurt"
params: {mode: idle, rate: 1}
states:
  idle: {clip: fox-idle}
  run: {clip: fox-run, speed: rate}
  hurt: {clip: fox-hurt, loop: false}
go:
- {from: run, to: idle, at: end}     # finish the stride before stopping
```

## Crossfades

The player keeps a short list of the states it is fading from, each with its own clock
and a frozen share. On a transition the current state joins that list with the weight
it had reached, so interrupting a fade never snaps: punching half way through a fade
from idle to walking gives punch 0.5, idle 0.25 and walking 0.25 half way into the punch.
The list holds at most three states, and shares under 1% are dropped. Old states keep
running while they fade out.

`ag-layers` turns a player into `[[clip time weight loop] ...]`, heaviest first, weights
summing to 1, at most 8. What that means depends on the clip:

- **glTF clips**: a real pose blend; the list is the mesh command's `anim` as it is.
- **Timeline clips**: numbers and colours mix by weight ([`tl-mix`](../prelude/timeline.md#mixing-clips)).
- **Frame clips**: the heaviest one's frame shows, a cut half way through the fade;
  `dissolve: true` on a scene look draws the two heaviest with their weights as alpha.

## In a scene game

Give the entity `anim: {graph: hero}` and its params in `props`, and call `ag-animate`
in place of `scene-animate`:

```yaml
# scenes/yard.yaml
entities:
- id: hero
  scale: 0.5
  look: {mesh: robot, anim: Idle}
  anim: {graph: hero}
  props: {speed: 0, grounded: true}
```

```yaml
defn config():: {title: Gearyard, requires: [anim-graph]}

defn update(s in):
  s =: scene-take-picks(s in.picks)
  s =: move-hero(s in)                     # the game's own code writes props.speed, props.grounded
  s =: if(in.pressed.j ag-scene-fire(s "hero" "punch") s)
  r =: ag-animate(s in.dt)                 # [s events]
  hits =: filter(\((get(_ "name") == "enter") && (get(_ "state") == "punch")) r.1)
  =>: reduce(start-hitbox r.0 hits)
```

`ag-animate` steps every entity whose `anim` has a `graph`, writes the layers into its
player (a player with [`layers`](../prelude/scene.md)), then calls `scene-animate`. The
player's `speed` and `paused` work as for clips.

## Without scenes

```yaml
defn init(env)::
  clips:: env.animations
  fox:: {x: 40, y: 200, mode: idle, anim:: ag-new(env.animations.fox)}

defn update(s in):
  fox =: fox-move(s.fox in)                # sets mode
  g =: ag-compile(s.clips.fox s.clips)     # kept, so cheap every tick
  r =: ag-step(g fox.anim fox in.dt)       # the fox map itself is the params
  =>: assoc(s "fox" assoc(fox "anim" r.0))

defn view(s)::
  top =: first(ag-layers(s.clips.fox s.fox.anim s.fox))   # [clip time weight loop]
  - sprite: fox
    region:: anim-frame(anim-clip(s.clips top.0) top.1)
    x:: s.fox.x
    y:: s.fox.y
```

## Functions

| Function | What it does |
|---|---|
| `ag-new(graph)` | A player in the `start` state (with `follow` and no start, the follow param's default). |
| `ag-step(graph player params dt)` | `[player events]`. `params` is any map (an entity's `props`), over the graph's `params` defaults. Events: the state's own `events` the clock passed (each with `"state"`), `{"name" "end" "state" s}` when a state that doesn't loop reaches its clip's end, and on a switch `{"name" "leave" "state" s}` then `{"name" "enter" "state" s "from" p}`. |
| `ag-fire(player name)` | Sets a trigger for the next step. |
| `ag-go(graph player state)`, `(... opts)` | Switches to `state` on the next step, whatever the transitions say (even during a fade that holds), with the target's or the file's fade, or `opts` (`fade`, `ease`, `sync`, `hold`). The way out for anything conditions can't say. |
| `ag-layers(graph player params)` | `[[clip time weight loop] ...]`, heaviest first. `loop` is there only when the state sets one. |
| `ag-state(player)`, `ag-time(player)`, `ag-in?(player state ...)`, `ag-fading?(player)` | Reads for game logic. |
| `ag-compile(graph)`, `(graph clips)`, `(graph clips lengths)` | The graph ready to step, with the lengths and loops of its clips from `clips` (the game's animations) and `lengths`. Kept by identity, so calling it every tick with the same maps costs a lookup. The other functions take a raw graph too. |
| `ag-check(graph)`, `(graph clips)` | What is wrong with a graph, as messages: unknown states, a `to` with no state, params the graph doesn't declare, blends whose values don't rise, events outside 0..1, states nothing reaches, and keys with the wrong kind of value. With `clips` (the game's animations) also clips that are graphs, and states that need a clip's length (a one-shot, `then`, `at`, `events`, `sync`) when the clip is neither in `clips` nor in `lengths`. `ag-animate` stops the game on a graph with problems, naming the file (but not for states nothing reaches: `ag-go` may reach them). |
| `ag-weights(player)` | Each state's share of the pose, `{state weight}`: the current state's eased fade progress, the rest split among the states fading out. |
| `ag-clips(graph)` | The clip names the graph's states can play, sorted. |
| `ag-trace(graph player steps)` | The players after each of `steps`, `[[dt params trigger] ...]` (trigger optional), for tests. |
| `ag-animate(s dt)` | For scene games, in place of `scene-animate`: `[s events]`, the graphs' events (each with `"id"`) then `scene-animate`'s. |
| `ag-scene-fire(s id name)`, `ag-scene-go(s id state)`, `ag-scene-state(s id)` | The same by entity id. |

## Clip lengths

`then`, `at` and `end` events need a clip's length. Frame and timeline clips have theirs.
glTF clips don't reach YS until a mesh pick answers, a tick or two after load, and online
peers might not get the answer on the same tick, so write them into the graph's
`lengths:`. In scene games `ag-animate` falls back to the lengths `scene-take-picks` keeps
(return `scene-mesh-picks(s)` among an update's effects). Without a length, `at` and
`then` never fire.

The editor writes them for you: in the **Graphs** tool, **Bake mesh lengths** asks the engine
for the mesh's clips (of an entity in the open scene that plays the graph) and writes the
clips the graph plays into its `lengths:` line, leaving the rest of the file as it is. Agents
and scripts run the same as `gay edit . --cmd '{cmd: graph-bake, graph: hero}'` (add
`mesh: robot` when no entity shows one). See [the editor](../editor.md#graphs).

## Testing a graph

```yaml
# tests/hero.ys
=>: check(
  expect("a punch returns to idle" map(ag-state ag-trace(HERO ag-new(HERO) [[0.1 {} "punch"] [0.3 {}] [0.3 {}]])) ["punch" "punch" "idle"]))
```

## Cost

Stepping a player and working out its layers takes about 15 µs per entity per tick for clip
states, and about 27 µs for a graph with a synced blend space and footstep events (release
build, a 4-core cloud container, 200 and 1,000 players with fades always running): about 1.5 ms
for 50 characters and 5 to 6 ms for 200 at 60 Hz. Fine for a cast of characters, heavy for a
crowd of hundreds.
