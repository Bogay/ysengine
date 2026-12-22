# tween: one-line tweens of fields and values

One-line tweens: "move this entity's field to that value over this long",
decided while the game runs. Slide a door open, pop a score, fade a banner
in, shake it when it lands, slide it out again. Running tweens live in
`s["tweens"]` as plain data, so they save, replay, show in the state
inspector and come out the same on every machine. `examples/games/juice` moves its
HUD with them.
The code is in [`crates/gay-core/prelude/74-tween.ys`](../../crates/gay-core/prelude/74-tween.ys).

```yaml
# slide the door up over 0.4 s
s =: tween-to(s "door" "pos" [320 96] 0.4 "out-quad")

# in update, once per tick
r =: tweens-step(s in.dt)    # writes the values into the state
s =: r.0                     # r.1: events, e.g. {"tween" "door pos" "name" "done"}
```

## Targets and paths

A tween writes one value in the state. You name it with a **target** and a
**path**:

- **An entity id** (a string): the tween writes `s["entities"][id]`, and the
  path is a [timeline](timeline.md) path: `pos`, `rot`, `scale`, `tint`,
  `look.<field>` (`look.color`, `look.alpha`, ...) or `props.<field>`
  (`props.hp`). Any other path throws, naming it. An id that isn't in
  `s["entities"]` throws when the tween starts.
- **A state path** (a list of keys): the tween writes there, with the path
  added on the end as keys split on dots. `["hud"] "alpha"` writes
  `s["hud"]["alpha"]`; `["hud" "alpha"] nil` writes the same.

Values blend like timeline keys: numbers and number lists (of the same
length) interpolate, colours (`'#rrggbb'`, with alpha as `'#rrggbbaa'`, or a
name) blend in RGB, and anything else jumps to the end value when the tween
ends.

The start value (`from`) is the value in the state when that step starts, so
a step after another starts where the first one ended. A value that isn't
set starts at `[0 0]` for `pos`, 0 for `rot`, 1 for `scale`, white for `tint`, and otherwise at
0 (or a list of zeros) when the end value is a number (or a list). Anything
else starts at the end value.

**Tweens write the stored value**, so game logic sees it: a tweened `pos`
is where the entity is. That is the difference from timeline clips played
with `scene-animate`, which pose the entity only when it is drawn.

**Physics bodies.** A tween on `pos` or `rot` of an entity with a `body`
throws (`tween can't move "box" pos: it has a physics body ...`), since the
physics world owns those. Move bodies with the [physics](physics.md)
effects (`phys-set`, `phys-impulse`, a kinematic body's velocity). Other
fields of such an entity (`look.color`, `props.*`) tween fine.

## Steps

A tween plays a **step**. A step is a plain map built by these functions:

| Function | What it does |
|---|---|
| `tween-prop(target path to dur [ease-or-opts])` | Move one value to `to` over `dur` seconds. |
| `tween-seq(step ...)` | Steps one after another. |
| `tween-par(step ...)` | Steps at the same time; it ends when the longest one does. |
| `tween-delay(secs)` | Wait (in a `tween-seq`). |
| `tween-call(name)` | An event `{"tween" <tween name> "name" name}` when playback passes it. |

`ease-or-opts` is an ease name or a map:

- **`ease`**: any curve name from the [ease](ease.md) module (`out-quad`,
  `in-out-sine`, ...) or `step` (hold, then jump at the end). Default
  `linear`. An unknown name throws.
- **`delay`**: seconds to wait before this step starts.
- **`by`**: `true` adds `to` to the start value instead of going to it
  (`[0 -24]` means "24 px up from where it is"), like a timeline track's
  `add`. Needs numbers.

Build bigger steps in variables, one level at a time:

```yaml
defn coin-pop(s):
  rise =: tween-par(tween-prop("coin" "pos" [0 -24] 0.3 {"ease" "out-quad" "by" true}) tween-prop("coin" "look.color" "#ffffff00" 0.3))
  steps =: tween-seq(tween-prop("coin" "scale" 1.4 0.1 "out-sine") rise tween-delay(0.1) tween-call("collected"))
  tween-run: s "coin-pop" steps
```

(A `tween-seq:` block whose lines mix plain calls and a nested `tween-par:`
block isn't valid YAML, so name the inner steps first, as above.)

## Running

| Function | What it does |
|---|---|
| `tween-to(s target path to dur [ease-or-opts])` | One line: `tween-run` of one `tween-prop`. The options map takes the options of both. Its name is `"<target> <path>"` unless you pass `"name"`, so a new `tween-to` on the same value replaces the old one. |
| `tween-run(s name step [opts])` | Start `step` as the tween called `name`. A running tween with the same name is replaced. |
| `tweens-step(s dt)` | Advance every tween by `dt` (usually `in.dt`) and write their values. Returns `[s events]`. Call it once per update. |
| `tick-tweens` | `tweens-step` as a [tick-run](script.md#the-tick-pipeline) stage: its events are queued as `tween.NAME`. |
| `tween-running?(s name)` | True while the tween called `name` runs. |
| `tween-stop(s name)` | Stop it where it is (no `done` event). |
| `tween-stop-target(s target)` | Stop every tween that moves anything of `target` (an entity id or a state path, as given to `tween-prop`). |
| `tween-pause(s name paused)` | Pause (`true`) or resume (`false`). |

Run options (`tween-run`'s `opts`, or `tween-to`'s map):

- **`loops`**: how many passes to play, default 1; `-1` plays forever (no
  `done` event). Each pass replays the same values: start values are
  captured once, on the first pass.
- **`yoyo`**: `true` plays every second pass backwards, so `{"loops" 2
  "yoyo" true}` goes there and back.
- **`speed`**: time scale, default 1.
- **`replace`**: default `true`: starting a tween stops every other running
  tween that moves one of the same values (like Godot's `kill()`), so a new
  "fade out" cuts off a running "fade in". Pass `false` to let both run; the
  later one wins where they overlap.

## Events

`tweens-step` returns `[s events]`. Each event is a map `{"tween" name "name"
ev}`: one per `tween-call` that playback passed during the step (in time
order, on every pass, and on a `yoyo` pass when playing backwards passes it),
then `{"name" "done"}` when a tween ends. A finished tween is removed from
`s["tweens"]`. One big `dt` that jumps over several calls still fires each
of them, in order.

```yaml
defn update(s in):
  r =: tweens-step(s in.dt)
  s =: reduce(on-tween r.0 r.1)
  ...

defn on-tween(s ev):
  cond:
    (get(ev "name") == "collected"): update-in(s ["score"] inc)
    ((ev.tween == "coin-pop") && (ev.name == "done")): update-in(s ["entities"] dissoc "coin")
    else: s
```

A tween whose entity was removed stops quietly, with no event. A paused tween
keeps its place and waits.

## Tween or timeline clip?

- **Timeline clip** ([timeline](timeline.md), [animation guide](../animation.md)):
  motion you author ahead of time and tune by eye, in `animations/<name>.yaml`
  or the editor's Timeline panel. A platform's loop, a coin's bob, a door's
  "open" animation. Played on scene entities with `anim: {clip: ...}`; it
  poses the entity when drawn and leaves the stored entity alone.
- **Tween**: motion decided while the game runs, with values only the game
  knows: slide to where the player clicked, pop the counter that just
  changed, fade this banner out now. It writes the stored value.

Both use the same paths, value blending and ease names. Under the hood a
tween step is a one-track timeline clip from the captured start value to the
end value.

The low-level tween of the [ease](ease.md) module (`tween`, `tween-step`,
`tween-value`: one number or list the game stores and steps itself) is still
there; this module is for moving values in the state without stepping each
one by hand.

## Determinism

Tweens are plain arithmetic and the `det-*` eases, driven by the `dt` you
pass, so the same steps give the same state on every machine, in replays and
online. Pass `in.dt` (or a fixed step); never a wall-clock time.

## Limits

- No tweening of physics bodies (see above).
- No custom curves (Bézier handles); use the ease names.
- From values are captured once, so a looping `by` tween repeats the same
  motion rather than drifting further each pass.
