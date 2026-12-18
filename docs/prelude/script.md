# script (`crates/gay/src/prelude/46-script.ys`)

Behaviour attached to scene entities, the Godot way — attach a script to
an object in the scene, set its exported properties there, connect its
signals — in this engine's data model: the entity stays a plain map, the
functions stay in code, and the editor edits the same fields the game
reads.

A scene entity names its script; a prefab can carry one too (with its
default props and connections), and an instance overrides its props
like any other field - `examples/games/portals`' cube prefab is
one:

```yaml
# scenes/level1.yaml
entities:
- id: door1
  pos: [2, 0, -3]
  look: {mesh: door}
  body: {type: kinematic, shape: box, size: [1, 2.2, 0.1]}
  script: door
  props: {speed: 2}              # exported properties (see below)
- id: sw1
  pos: [0, 1, 0]
  look: {mesh: switch}
  script: switch
  signals: {switched: [door1]}   # signal connections, as data
```

The game keeps a registry of function groups under the name
`entity-scripts`. Each group may hold hooks, an exported-property schema
and the signal names it emits:

```yaml
defn door-spawn(s e in): s
defn door-update(s e in):
  open =: get(e.props "open")
  =>: if(open slide-open(s e in.dt) s)
defn door-on-switch(s e ev in):
  assoc-in: s ["entities" e.id "props" "open"] get(ev.data "on")

entity-scripts =: hash-map(
  "door" {"props" {"open" {"type" "boolean" "default" false}
                   "speed" {"type" "number" "default" 1 "min" 0 "max" 4}
                   "mode" {"type" "string" "default" "slide"
                           "options" ["slide" "swing"]}}
          "signals" ["opened"]
          "spawn" door-spawn "update" door-update
          "on" {"switched" door-on-switch}})
```

Wire it in once:

```yaml
defn init(env):
  s =: script-init(hash-map("seed" env.seed))
  r =: fx-split(scene-spawn(s scene-file(env "level1")))
  apply fx: r.0 phys-world({"dim" 3 "gravity" [0 -9.8 0]}) r.1

defn update(s in):
  s =: phys-sync(s in)
  =>: script-step(s in)
```

| Function | What it does |
|---|---|
| `script-init(s)` | Puts the registry's names, prop schemas and signal names into `s["scripts"]` as data — what the editor reads for attach menus and property controls. Keeps spawned ids and queued signals. Call in `init`. |
| `script-step(s in)` | One tick: spawn/despawn, contact hooks, `input` hooks, `update` hooks, then queued signals. Returns the state or `fx(state effect...)`. |
| `script-sync(s in)` | Only spawn/despawn. Call after `scene-spawn` when scripts must run before the first update. |
| `script-emit(s from name data)` | Queue a signal from entity `from` (`data` optional). Delivered at the end of the step. |
| `script-queue(s)` | The queued signals, oldest first. |
| `script-order(s)` | Scripted entity ids in run order. |
| `script-props(e)`, `script-prop(e field)` | An entity's props with schema defaults filled in and numbers clamped to range. |
| `script-names()`, `script-of(name)`, `script-schema(name)`, `script-signals(name)` | The registry, read. An unknown name is an error listing the known ones. |
| `script-check(s)` | Problems as strings: unknown scripts, a registry group of the wrong shape (props/signals/`on` of the wrong kind, a hook that is not a function), props of the wrong type or outside their options, and signal connections that are unknown, dangling, duplicated, to the emitter itself, or to nobody (see Signals). |

## Hooks

| Hook | Signature | When |
|---|---|---|
| `spawn` | `fn(s e in)` | The entity appears (scene spawn, instance, live edit adding it). Its props already hold the schema defaults. |
| `despawn` | `fn(s e in)` | The entity goes away, or its `script:` changes. `e` is the entity, or `{id, script}` when it is already gone. |
| `input` | `fn(s e in)` | Every `script-step`, before `update` (Godot's `_input`). |
| `update` | `fn(s e in)` | Every `script-step` (Godot's `_process`). |
| `contact` | `fn(s e ev in)` | A body started or stopped touching this entity's body; `ev` is `{"name" "contact" "phase" "begin"\|"end" "other" id}`. Sensors count, so a sensor body is a trigger zone. |
| `on` | `{signal fn(s e ev in)}` | A signal arrives; `ev` is `{"name" "from" "data"}`. `"*"` catches signals without their own handler. |

A hook returns the new state, `fx(state effect...)` to also send effects
(sounds, physics, saves), or nil to keep the state. The entity `e` is the
entity as it is at that moment; write changes back into
`s["entities"][e.id]` (with `assoc-in`), where `scene-draw`, physics sync
and the live inspector all see them. Script state lives in the entity
(its `props` or fields of your own), never in closures, so saves, replay,
hot reload and rollback keep working.

**Order is fixed**: parents before children, then by id; despawn runs
the other way (children first). Signals deliver oldest first, and a
signal a handler emits runs in the same step, after the ones already
queued (at most 1000 per step; the rest wait).

## Exported properties

The `props` schema is what the editor's inspector turns into controls and
what spawn uses for defaults:

| Key | Meaning |
|---|---|
| `type` | `number`, `integer`, `boolean`, `string`, `color` (a colour string), or `vector` (a list of numbers, edited as fields). |
| `default` | The value when the scene sets none. A bare value instead of a map is a default with no type. |
| `min`, `max` | Range for numbers: the inspector slider's ends, and spawn clamps to it. |
| `step` | The inspector number control's step (default 0.1). |
| `options` | The allowed values; the inspector shows a menu. |
| `label` | The inspector row's name, when the field name is not it. |

Values live in the entity's `props`, so a prefab sets defaults, a scene
instance overrides them, and the game reads `e.props.speed`. A prop of
the wrong type is reported by `script-check` and shown in the editor; it
is not silently rewritten.

## Signals

`script-emit(s "sw1" "switched" {"on" true})` queues a signal. Who hears
it is data, written in the scene:

- With a connection — `signals: {switched: [door1]}` on the emitter —
  exactly those entities, in the order written.
- Without one, every other scripted entity whose script handles the
  signal, in run order (a broadcast).

A connection is checked against the script's declared `"signals"` list
when it declares one: a name it does not declare is a problem (a script
that declares none may emit anything, and `script-init` records that as
`nil`, not `[]`, in `s["scripts"]`). `script-check` and the editor also
name connections to missing entities, the same target twice, a
connection to the emitter itself, and an empty target list (which would
deliver to nobody; remove the connection to broadcast). Connections are
checked even on an entity with no script. Checking never rewrites the
scene: delivery is as written, duplicates delivered once.

The editor's inspector shows a scripted entity's outgoing connections as
text (`opened>door1,door2; closed>door1`), who connects to it on a
**From** row, and any of the problems above in red under **Signals** as
soon as the text is edited; there is no visual signal editor yet.

## In the editor

Select an entity and the inspector's Script section offers attach/detach
and a menu of the registry's names (read from the hosted game's
`s["scripts"]`, so the game must call `script-init`), the exported
properties as controls, and the signal connections (problems in red,
incoming connections on the **From** row). Attaching writes
`script:` (and the schema defaults into `props:`) into the scene file;
detaching removes `script:` and `signals:` and leaves `props:` (over a
prefab's script or signals it writes `{$delete: true}`, so a prefab
instance can detach without editing the prefab).
`gay edit <dir> --cmd '{cmd: attach-script, id: door1, script: door}'`
does the same from a script, and `{cmd: script-check}` lists problems.

Hot reload keeps the state, so editing a hook in the Code tool changes
behaviour without losing the world. `script-step` also refreshes the
registry data in `s["scripts"]` every tick (spawned ids and queued
signals kept), so a renamed or new script, a new prop or changed
declared signals appear in the attach menu and inspector without a
restart.

## Godot mapping

| Godot | Here |
|---|---|
| Node in the scene tree | Entity in `scenes/<name>.yaml` (`parent:` for the tree) |
| Attach Script | `script: name` + the `entity-scripts` registry |
| `@export var speed` | `"props" {"speed" {"type" "number" ...}}`, value in `props:` |
| `_ready` / `_process` / `_input` / `_exit_tree` | `spawn` / `update` / `input` / `despawn` hooks |
| Signal + Connect dialog | `script-emit` + `signals: {name: [ids]}` in the scene file |
| CollisionShape3D child | `body:` on the entity (see [physics](physics.md)) |
| PackedScene instance | `prefab:` (children, overrides, script and props included) |
| Groups | `tags:` + `scene-find` |
