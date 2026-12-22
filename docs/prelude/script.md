# script: scripts that belong to an entity

Scripts that belong to an entity, the way other engines attach a script to a node. An
entity names its script (`"script": "chaser"`); the script is code, declared once with
`defscript`, with its props, the events it sends and its hooks in one place. Every tick,
`scripts-step` runs each scripted entity's `step` hook.
The code is in [`crates/gay-core/prelude/46-script.ys`](../../crates/gay-core/prelude/46-script.ys).
[Hollowpane](https://github.com/Bogay/gay-engine-examples/tree/main/hollowpane) is a whole puzzle
game made this way, its things wired in scene files.

The rule that makes it work: **a hook reads the state as it was when the step began, and
returns only its own entity.** No hook sees what another hook did this tick, so the
scripts can run in any order (and one day in parallel) and give the same result. To
change anything else, a hook sends an event.

```yaml
defscript chaser:
  props::
    speed: {type: number, default: 60, min: 0, max: 200}
    reach: {type: number, default: 6}
  emits:: [hit]
  defn step(e ctx in):
    hero =: get(ctx.s.entities "hero")
    e2 =: assoc(e "pos" v-approach(e.pos hero.pos (e.props.speed * in.dt)))
    =>: if((v-dist(e2.pos hero.pos) < e.props.reach) emit(e2 "hit" {"to" "hero" "damage" 1}) e2)
  defn draw(e ctx): vector(hash-map("circle" vector(e.pos.0 e.pos.1 4) "color" "#e0556a"))

defscript hero:
  props::
    hp: {type: int, default: 100, min: 0}
  defn on-hit(e ev ctx): update-in(e ["props" "hp"] \(_ - ev.damage))

defn on-hit(s ev): update-in(s ["hits"] inc)     # a global handler, as with events-run

pipeline =:
  tick-stages:
    vector("scripts" tick-scripts(scripts-table() nil))
    vector("events" tick-events(scripts-table() hash-map("hit" on-hit)))

defn update(s in): tick-run(s in pipeline)
defn view(s): scripts-draw(s scripts-table())
```

The same `update` without the pipeline:

```yaml
defn update(s in):
  r =: scripts-step(s in scripts-table())                  # [s events effects]
  d =: scripts-deliver(events-add(r.0 r.1) scripts-table() {})   # [s effects]
  ev =: events-run(d.0 handlers)
  =>: apply(fx ev.0 concat(r.2 d.1 ev.1))
```

## defscript

```yaml
defscript NAME:
  props:: {...}      # optional: the props the script reads, with types and defaults
  emits:: [...]      # optional: the events it sends (a list, or name -> payload)
  listens:: {...}    # optional: who its entities listen to, by default
  defn step(e ctx in): ...
  defn spawn(e ctx): ...
  defn draw(e ctx): ...
  defn on-EVENT(e ev ctx): ...
```

`props::`, `emits::` and `listens::` are plain YAML data, so a tool (the editor, `gay lint`) reads
them without running the game. The editor's Inspector picks an entity's script from them, gives each
prop a field by its type and edits `listens` ([editor](../editor.md)). Prop types it knows: `number`
(or `float`), `int`, `bool`, `string`, `entity` (an id in the scene), `point` (`[x, y]`), `size` (`[w, h]`), `list`, and any type with
`options: [...]`; `min`, `max`, `step` and `doc` are shown too, and
[`show`](#showing-a-prop-in-the-editor) draws a prop in the view. A `default` is what the hooks see
when the scene leaves the prop out. The hooks are named by what they do; any other
name, or anything that is not one of these forms, stops the game at load with a message saying so.
`gay lint` and the LSP check the hooks' bodies like any other code, and report a wrong hook name
too.

| Hook | When it runs |
|---|---|
| `step(e ctx in)` | Every `scripts-step`. Returns the entity. |
| `spawn(e ctx)` | Once, before the entity's first `step`; the entity is then marked `"spawned"`. |
| `draw(e ctx)` | In `scripts-draw`. Returns draw commands. |
| `on-NAME(e ev ctx)` | In `scripts-deliver`, for each event called NAME the entity hears. |

A hook returns its entity, `nil` (the entity as it was), or `fx(e effect...)` to send
effects too. `emit(e name data)` on the entity queues an event: `scripts-step` takes it off
the entity and stamps it with `"from"`, the entity's id. If the script has `emits::`, an
event it doesn't name stops the game with a message (a script without `emits::` isn't
checked). `ctx.s` is the state the step began with; `in` is `update`'s input.

A plain table works as well as `defscript`: `hash-map("swap" swap-step)` (a bare fn is a
step hook) or `hash-map("door" hash-map("step" f "on" hash-map("opened" g)))`.

### Showing a prop in the editor

`show` on a prop draws it on every entity of that script in the editor's 2D view, so the ground a
door covers or how far a guard sees is there to look at while you place things. The game itself
draws none of it.

```yaml
defscript door:
  props::
    size: {type: size, default: [16, 7], show: box, at: [0.5, 1]}   # the door stands at its bottom
    sight: {type: number, default: 40, show: circle}
    arrive: {type: point, default: [0, 12], show: point}
```

| `show` | The value | What is drawn |
|---|---|---|
| `box` | `[w, h]` | The box. `at` is where in it the entity stands, from `[0, 0]` (top left) to `[1, 1]`; the middle by default. |
| `circle` | a number | A circle of that radius round the entity. |
| `point` | `[x, y]` | A line to that place, counted from the entity. |

| Function | What it does |
|---|---|
| `defscript name: ...` | Declare a script and add it to `scripts-table`. |
| `scripts-table()` | The scripts `defscript` declared, name -> script. Pass it to the functions below. |
| `script-schema(name)` | The props a script declares, `{name {"type" .. "default" ..}}`. |
| `script-emits(name)` | The event names a script declares, as a set, or nil. |
| `script-with-defaults(e)` | The entity with its script's prop defaults under `"props"` (its own values win). Entities from a scene file or `scene-instance` have them already; use it on the ones your code makes. |
| `scripts-check(s scripts)` | Problems as strings: an entity whose script isn't in `scripts`, or that listens to a sender that isn't there. |

## Stepping

| Function | What it does |
|---|---|
| `scripts-step(s in scripts)`, `(s in scripts ctx)`, `(s in scripts ctx only)` | Step every scripted entity. Returns `[s events effects]`: the events in the senders' id order, with `"from"` and their `"to"` resolved. `ctx` is data shared by every hook this tick (a spatial grid, totals); `"s"` is added to it. With `only` (a set of ids) only those entities step. |
| `scripts-step-tree(s in scripts gather)` | `scripts-step` one level of the parent tree at a time, parents first. `gather(s in)` builds `ctx` again for each level, so a child sees its parent's new pose this tick. |
| `scripts-depths(s)` | `{id depth}` in the parent tree, roots 0. |
| `scripts-deliver(s scripts ctx)` | Hand each queued event to the `on-NAME` hooks of the entities that hear it (below). The events stay queued for `events-run`; what the hooks emit joins the queue (its `"to"` resolved) and is handed out too, at most 1000 events in one call. Returns `[s effects]`, the effects the hooks sent. |
| `scripts-draw(s scripts)` | The draw commands of every `draw` hook, in id order. |
| `scene-scan(s ids init f)` | A pass over `ids` in that order, carrying a value: `f(carry e)` returns `[carry e2]`. Returns `[s carry]`. |

**Shared data.** A hook that needs to look at many other entities (who is near me?)
shouldn't search the whole state each time. Build what they need once a tick and pass it
as `ctx`: `scripts-step(s in scripts hash-map("grid" spatial-grid(chasers 16)))`, or the
`gather` fn of `tick-scripts`.

**Same-tick chains.** Since a hook sees last tick's neighbours, a follower lags one tick
behind its leader. Where that matters: children already ride their parents with no lag
(world poses are composed when read, see [scene](scene.md)); `scripts-step-tree` gives a
child its parent's pose of this tick; and an algorithm that really needs the entity
before it, such as error diffusion, is a `scene-scan` in the order it needs.

```yaml
# Dither a row of lamps, left to right: each passes its rounding error on.
defn dither(err e):
  want =: e.props.level + err
  on =: want >= 0.5
  vector: (want - if(on 1 0)) assoc-in(e ["props" "on"] on)
s =: first(scene-scan(s lamp-ids 0 dither))
```

## Events between entities

An event a hook sends has `"from"` (the sender). Who gets it:

- **`"to"`** names the receiver: `emit(e "hit" {"to" "hero"})`. Its `on-hit` hook gets it.
  `"to"` can be relative: `".."` is the sender's parent (none: the event is dropped), `"*"`
  is each of its children (one copy each), and a plain name means the nearest entity of
  that name: the sender's own child `<id>/<name>`, then a sibling in the same prefab
  instance, then the entity with that id. So names written in a prefab work in every
  instance, as timeline targets do.
- **No `"to"`**: entities that **listen** to the sender hear it. `listens` is data on the
  receiver, by event name:

```yaml
# scenes/hall.yaml
- id: lamp1
  script: lamp
  listens: {opened: [door1, door2]}     # door1's and door2's "opened"
- id: bell
  script: bell
  listens: {opened: [{from: door1, as: ring}]}   # door1's "opened", to on-ring
```

A sender is an id (the nearest of that name), `..` (the parent), `*` (the children) or
`all` (anyone but the listener). `{from: door1, as: ring}` hands that sender's events to
the `on-ring` hook instead; the event keeps its name. A script's `listens::` is a default
its entities add to (per event name, both lists). The sender names no one, so the same
door works in any level.

To subscribe while the game runs, a hook changes its own entity: `listen(e "opened"
"door3")`, `listen(e "opened" "door3" "ring")` (with `as`) and `unlisten(e "opened"
"door3")`. A subscription made in `spawn` or `step` counts for this tick's events.

Every event, with or without `"to"`, stays in the queue for `events-run`, so global
handlers see them too. An `on-NAME` hook can run several times a tick (several chasers hit
the hero), so write it to cope; often the entity can instead read the others in its own
`step` (count the chasers touching me) and need no event at all.

| Function | What it does |
|---|---|
| `listen(e name sender)`, `listen(e name sender as)` | The entity, also listening to `sender` for event `name`. |
| `unlisten(e name sender)` | The entity, no longer listening to `sender` (its script's default stays). |

## The tick pipeline

`tick-run` runs `update` as a list of named stages, so the order of the steps is written
in one place and a stage can be added or removed by name. A stage is `fn(s in)` returning
`s` or `fx(s effect...)`. There is no scheduler: the stages run in list order.

| Function | What it does |
|---|---|
| `tick-stages(stage...)` | A pipeline: each stage is `vector(name fn)`. |
| `tick-run(s in pipeline)` | Run the stages in order. Returns `fx(s effects)`, the effects in stage order. |
| `tick-before(pipeline name stage)`, `tick-after(pipeline name stage)` | The pipeline with a stage put before or after the one called `name` (a missing name is an error). |
| `tick-without(pipeline name)` | The pipeline without that stage. |
| `tick-scripts(scripts gather)` | A stage: `scripts-step`, its events queued. `gather(s in)` builds `ctx` (nil: none). |
| `tick-events(scripts handlers)` | A stage: `scripts-deliver`, then `events-run(s handlers)`. |

A module's own stage adapter lives next to its step helper: `tick-tweens` (in
[tween](tween.md)) runs `tweens-step` and queues its events as `tween.NAME`. Any other step
helper becomes a stage with a line of glue:

```yaml
defn vfx-stage(s in):
  r =: vfx-step(s in.dt)                 # [s events effects]
  =>: apply(fx events-add(r.0 r.1 "vfx") r.2)
pipeline =: tick-after(pipeline "scripts" vector("tweens" tick-tweens))
pipeline =: tick-after(pipeline "tweens" vector("vfx" vfx-stage))
```

## Saves, cost and seeds

- The state holds only script names; the functions stay in code. So a script's state
  saves, replays and rolls back like the rest, and changing a hook needs no migration.
- A step-only script returning a plain entity costs one call per entity. Entities that
  sent events or effects, or whose `spawn` hook hasn't run yet, take a second, cheaper pass.
- Seeds: a hook that rolls dice should not share `s.seed` (the order would matter). Derive
  one from the entity's id and the tick instead.
