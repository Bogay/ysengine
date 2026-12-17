# structure: walls and towers that break apart

An optional package, not part of the prelude: 3D structures built from box
bricks, each welded to its neighbours with a weld that breaks past a force
([joints that break](../prelude/physics.md#joints-that-break)). A hit, or the
weight of what falls on it, snaps the welds it overloads, and what they held
comes down. It is plain YS in [`plugins/structure/`](../../plugins/structure/).

## Using it

```yaml
defn config()::
  title: My fort
  engine: '0.3'
  requires: [physics, structure]

defn init(env):
  world =: phys-world({"dim" 3 "gravity" [0 -9.81 0]})
  ground =: phys-add("ground" {"type" "fixed" "shape" "box" "size" [80 1 80] "pos" [0 -0.5 0]})
  =>: apply(fx {} concat([world ground] structure-wall("wall" {"cols" 12 "rows" 8})
        structure-tower("keep" {"at" [8 0 0] "rows" 20})))

defn update(s in): phys-sync(s in)

defn view(s):
  =>: concat([cam3([0 6 24] [0 3 0]) {"light3d" [-0.5 -1 -0.4]}]
        keep(identity [structure-view(s "wall" {"scale" [1 0.4 0.5] "color" "#b5643c"})
                       structure-view(s "keep" {"scale" structure-tower-brick({"rows" 20}) "color" "#a99a86"})]))
```

Each function returns the effects that add the bricks and their welds. A brick's
id is `name/i/j` (column or place round the ring, then row), and a weld's is
`a>b` from its two bricks' ids, so `phys-broke?(s "wall/3/2>wall/4/2")` asks
after one weld. All of a structure's bricks are in the [pack](../prelude/physics.md#many-bodies-packs)
named after it, so `phys-body` doesn't know them; `phys-pack(s name)` has their
poses, and `structure-view` draws them as one batch.

| Function | What it does |
|---|---|
| `structure-wall(name opts)` | a straight wall in running bond (each row shifted half a brick), its bottom middle at `at`, turned `yaw` radians about y. Each brick is welded to the next in its row and the two over it. |
| `structure-tower(name opts)` | a round tower: rings of `sides` bricks round `at` at `radius`, each ring turned half a brick from the one under it. Bricks are as wide as the ring's side at their inner face (less `gap`), so neighbours meet without overlapping. |
| `structure-fx(name bricks pairs opts)` | any structure: `bricks` is `[{"id" "pos" [x y z] "yaw" a "size" [w h d]} ...]` and `pairs` the ids to weld `[[a b] ...]`. Each weld sits halfway between its two bricks' middles. |
| `structure-view(s name cmd)` | the structure as one `meshes` batch: `cmd` gives the mesh (default `cube`), `scale` (the brick size; default `[1 0.4 0.5]`), `color` and the like. |
| `structure-tower-brick(opts)` | the size a tower's bricks are, to pass as `scale` to `structure-view`. |
| `structure-id(name i j)` | a brick's id. |

Options, with their defaults:

| Option | Default | |
|---|---|---|
| `at` | `[0 0 0]` | where the structure stands (the bottom middle of a wall, the centre of a tower) |
| `yaw` | `0` | a wall's turn about y |
| `brick` | `[1 0.4 0.5]` | a brick's width, height and depth (a tower takes its width from the ring) |
| `cols`, `rows` | `10`, `8` | a wall's bricks per row and rows; a tower's rows |
| `radius`, `sides` | `2.5`, `16` | a tower's radius (to the bricks' middles) and bricks per ring |
| `gap` | `0.02` | taken off each brick's width, so neighbours don't touch |
| `break-force` | `600` | newtons a weld holds before it breaks |
| `density`, `friction` | `2`, `0.8` | the bricks' material |
| `pack` | the name | the pack the bricks go in |

## Strength and speed

- Bricks rest on each other, so the welds carry little while a structure
  stands; what breaks them is a blow, or a part swinging on the welds left. A
  `examples/games/rampart`'s towers (welds of 250 N) and walls (200 N) stand on their own
  and break open under a 57 kg boulder at 34 m/s; with 700 N welds the same
  boulder tips a tower over whole.
- Structures that touch at the start (a wall running into a tower) push each
  other apart and break welds before anything hits them: leave a gap.
- `examples/games/rampart` (2,000 bricks and about 5,700 welds) runs its physics in
  about 12 to 16 ms per update on a 4-core cloud container with no GPU, of
  which YS takes 0.2 ms. Almost all of it is the Rapier step.
- In the browser the same physics is wasm, on one thread: there the step of
  Rampart's fort took about 47 ms (headless Chromium on the same machine),
  so about 20 updates a second. Keep browser structures to a few hundred
  bricks, or expect slow motion.
