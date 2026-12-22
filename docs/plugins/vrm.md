# vrm: VRM avatars

An optional package, not part of the prelude: it reads a VRM avatar's extension
(the humanoid bones, expressions, MToon materials, spring bones and look-at) and turns it into
keys for the `mesh` draw command. It is plain YS in [`plugins/vrm/`](../../plugins/vrm/) and
needs the [toon](toon.md) package, which it loads itself. VRM 0.x (`extensions.VRM`) and
1.0 (`extensions.VRMC_vrm`) files both work, and names follow 1.0: expression `happy`,
humanoid bone `leftUpperArm`.

A VRM file is a glTF binary: save `avatar.vrm` as `assets/avatar.glb`. Free avatars
under CC0 include VRoid's sample avatars (Sendagaya Shibu, AvatarSample A to Z). An
avatar has no clips of its own; [vrm-retarget](#borrowing-clips) borrows them from an
animation library such as Quaternius' Universal Animation Library (CC0).

## Using it

```yaml
defn config()::
  title: My game
  engine: '0.6'
  requires: [vrm]

defn init(env): fx(hash-map("t" 0) vrm-pick("shibu"))

defn update(s input):
  answer =: get-in(input ["picks" "shibu"])
  av =: vrm-loaded(s.av answer)
  =>: apply(fx merge(s hash-map("t" (s.t + input.dt) "av" av)) vrm-asks(av answer "shibu"))

defn view(s):
  =>: concat(
    [{"camera3d" [0 1.3 -1.6] "target" [0 1.2 0]} {"light3d" [-0.5 -1 0.7] "shadows" true}]
    if(s.av
       vrm-toon("shibu" s.av {"anim" "Idle_Loop" "time" s.t
                               "retarget" vrm-retarget(s.av "moves")
                               "morph" vrm-face(s.av {"happy" 1})})
       []))
```

| Function | What it does |
| --- | --- |
| `vrm-pick(mesh tag?)` | The pick that answers the file's glTF JSON (`input.picks[tag].gltf`, docs/3d.md), from `init` or any update. |
| `vrm-loaded(av answer)` | The avatar once an answer has the file, else `av`. |
| `vrm-asks(av answer mesh)` | The effects that ask again: `[vrm-pick(mesh)]` while there is no avatar and the answer was an error, else `[]`. |
| `vrm-avatar(gltf)` | The file read into a map: see below. Keep it in the state; reading the JSON is slow, so do it once. |

In the browser a big model may still be loading when the pick is answered: the answer is then
`{"error" "... still loading"}`, and `vrm-asks` asks again until the file comes.

The avatar map holds `"version"` (0 or 1), `"facing"` (-1: the avatar faces -z, as 0.x avatars
do; 1: +z), `"bones"` (humanoid bone to node name), `"expressions"` (expression to
`{morph-target weight}`), `"looks"` and `"outlines"` (per material, from MToon), `"springs"` and
`"colliders"`, `"look-at"`, `"head"` (the head bone's rest position) and `"meta"` (title, author,
licence).

## Expressions

`vrm-face(avatar {"happy" 1 "blink" 0.5})` gives the draw's `morph`: each expression's
morph targets at its weight, added up and kept in 0..1. Presets take 1.0 names (`happy`,
`angry`, `sad`, `relaxed`, `surprised`, `aa` `ih` `ou` `ee` `oh`, `blink`, `blinkLeft`,
`blinkRight`, `lookUp`, ...); 0.x names (`joy`, `a`, `blink_l`) work too, and a custom
expression goes by its own name. An unknown name is an error that lists them. Expressions
that change materials, and 1.0's overrides (blinking held off while happy), are not read.

## Borrowing clips

`vrm-retarget(avatar moves opts?)` is a draw's `retarget` (docs/3d.md) that plays mesh
`moves`' clips on the avatar, humanoid bone by humanoid bone. By default `moves` is the
Universal Animation Library (`vrm-ual-bones` maps its `DEF-` bones; rest clip `A_TPose`).
For another library give `"bones"` (humanoid bone to the library's node name) and `"rest"`
(its T-pose clip, if its rest pose isn't one), and `"facing" -1` if it faces -z. The turn
between the two facings is worked out from the avatar's.

## Toon looks

`vrm-toon(mesh avatar opts?)` is [toon-mesh](toon.md) with the file's MToon settings: each
material's shade colour (as a share of its lit colour) and its edge (MToon's shading shift
and toony), the rim colour if it has one, the widest outline width and its colour, with
materials that have no outline left out of the outline's hull, and faces rounded about the
head. The look comes from the material's name: `HAIR` is `hair`, `FACE` is `face`, `EYE` is
`plain`, the rest `toon` (`vrm-material-look`). `opts` are toon-mesh's: the draw's own keys,
`"parts"` merged over the file's looks to change some, `"outline"` one width for all.
MToon's textures beyond the base colour (shade map, rim map, matcap, emission) are not read.

## Looking

`vrm-look(avatar yaw pitch opts?)` looks `yaw` radians to the avatar's left and `pitch` up.
It returns `{"pose" {...} "face" {...}}`: put `"pose"` in the draw's `pose`; `"face"` has
`lookLeft` and friends for avatars whose eyes move by expressions (add them to
`vrm-face`'s weights). Eyes turn up to the file's ranges (linearly; the curves are not
read). `{"head" 0.5}` lets the head take that share of the turn.
`vrm-look-angles(avatar head target)` gives `[yaw pitch]` from the head to a point, `head`
being the head bone's world matrix (a mesh pick's joint through
`m4-compose(pos rot scale)`).

## Spring bones

Hair, skirts and anything the file makes springy swing as the avatar moves. The game keeps
the tails in its state and steps them each update, from the joints a mesh pick answers:

```yaml
MODEL =: hash-map("pos" [0 0 0] "rot" 0)

defn update(s input):
  t =: s.t + input.dt
  hair =: vrm-spring-step(s.hair s.av get-in(input ["picks" "hair" "joints"]) MODEL input.dt)
  =>: fx(merge(s hash-map("t" t "hair" hair))
         vrm-spring-pick(s.av "shibu" "hair" hash-map("anim" "Walk_Loop" "time" (t + input.dt)
                                                       "retarget" vrm-retarget(s.av "moves"))))

# view: the draw's "pose" is get(s.hair "pose") (merged with a look's)
```

- `vrm-spring-pick(avatar mesh tag opts)` asks for the joints at the pose in `opts` (the
  draw's `anim`, `time`, `loop`, `retarget`, and a `pose` without the springs' own turns).
  Ask with the next tick's time: the answer comes to the next update, which then steps the
  pose it draws.
- `vrm-spring-step(state avatar joints model dt)` moves each tail on (Verlet) from where
  it was, pulled back toward where the animation points it (stiffness) and by gravity,
  slowed by drag, kept at its length and out of the colliders (balls, and 1.0's capsules),
  and turns each joint to its tail. `model` is the draw's `pos`, `rot` and a uniform `scale`, so
  walking and turning swing the hair. The state is `{"tails" ... "pose" ...}`; `nil` starts
  at rest, and a tick without joints (before the first answer) keeps it.
- 0.x files keep collider offsets and gravity in Unity's axes; they are turned around
  (z negated) as three-vrm does. VRM's `center` node is not read.
- Cost: Sendagaya Shibu's 58 joints take about 3 ms a step on one desktop core. Step
  far avatars less often, or not at all.

Tests run with `scripts/test-packages.sh vrm`.
