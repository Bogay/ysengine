# chunk: streaming a world made of chunks

A big world doesn't fit in one mesh or one state: it is a grid of chunks, and the game makes
the ones near the player and drops the ones far behind, a little each update so the frame
rate holds. The chunk package in [`plugins/chunk/`](../../plugins/chunk/) says which chunks to
make and drop; the game keeps its chunks in a map and makes them its own way (blocks, a
heightfield, props).

This whole game drives along x over an endless floor of tiles, a chunk each, made as the
camera nears them and dropped behind it:

```yaml
defn config()::
  title: Endless
  engine: "0.6"
  requires: [chunk]

COLORS =: vector("#6a8f5a" "#7a9a62" "#5f8450")

defn init(env): hash-map("x" 0 "chunks" hash-map())

defn make-tile(key): hash-map("color" nth(COLORS mod((key.0 + key.1) 3)))

defn update(s input):
  x =: s.x + (input.dt * 8)
  st =: chunk-step(s.chunks chunk-key(x 0 16) {"radius" 3} make-tile)
  =>: assoc(s "x" x "chunks" st.chunks)

defn tile-view(s key):
  x z =: chunk-centre(key 16)
  =>: hash-map("mesh" "cube" "pos" vector(x -0.5 z) "scale" [15.5 1 15.5] "color" get-in(s.chunks [key "color"]))

defn view(s):
  cam =: hash-map("camera3d" vector(s.x 30 40) "target" vector(s.x 0 0))
  =>: cons(cam map(partial(tile-view s) keys(s.chunks)))
```

## Using it

Name it in `config()`'s `requires:` (`requires: [chunk]`). It loads like any
[plugin](../plugins.md#built-in-plugins), on the desktop, in the browser and in bundles.
Every name starts with `chunk-`, and everything is plain data: a chunk is its key `[cx cz]`,
two whole numbers, so the state replays and stays in step online like any other value.

## Saving the world

A map keyed by `[cx cz]` doesn't survive a save slot: slots are JSON, and JSON turns the key
`[0 1]` into the string `"[0 1]"`, so after a load no chunk counts as made. Save what the
chunks are made from instead, such as the player's place and their edits as a list of
`[cx cz edits]`, and leave the chunks out of the saved data. After loading, `chunk-step`
makes them again around the player, the edits applied as each one is made
(`examples/games/tidecairn` in the examples repository does this).

## Making and dropping

Each update, `chunk-plan(have here opts)` looks at the chunks made so far (a map keyed by
chunk, or a set of keys) and the chunk the player is in:

1. It lists the chunks within `radius` that are not made yet, nearest first, and keeps the
   first `per-tick` of them as `"make"`.
2. It lists the made chunks farther than `radius` + `keep` as `"drop"`.

The gap of `keep` chunks between the two means a player walking back and forth over a chunk's
edge doesn't make and drop the same chunks again and again. `chunk-step` does both to a map,
and the game sends effects for what changed (`ground-mesh` and `ground-name` are its own):

```yaml
defn update(s input):
  st =: chunk-step(s.chunks chunk-key(s.x s.z 16) {"radius" 4 "keep" 2 "per-tick" 1} make-chunk)
  made =: map(\(ground-mesh(_ get(st.chunks _))) st.made)
  freed =: map(\(hash-map("mesh-free" ground-name(_))) st.dropped)
  =>: apply(fx assoc(s "chunks" st.chunks) concat(made freed))
```

A chunk drawn as a mesh made at run time ([`mesh-make`](../3d.md#meshes-made-at-run-time)) is
made for each key in `made` and freed with `mesh-free` for each key in `dropped`, as above. To draw far chunks
more simply, give their draws a [`lod`](../3d.md#simpler-meshes-far-away) list, or pick a
mesh by `chunk-dist(here key)`.

A chunk whose faces depend on its neighbours (voxels meshed against the next chunk's
blocks) wants its neighbours made first: make within `radius` + 1 and draw within `radius`.

## Functions

| Function | What it does |
|---|---|
| `chunk-key(x z size)` | The chunk under world `x`, `z` in a grid of chunks `size` wide: `[cx cz]`, so chunk `[0 0]` covers 0 ≤ x < `size` and 0 ≤ z < `size`. |
| `chunk-centre(key size)` | The world `[x z]` at the middle of a chunk. |
| `chunk-dist(a b)` | Steps between two chunks, a diagonal counting as one: the larger of the differences along x and z. |
| `chunk-around(key r opts={})` | The chunks within `r` steps of `key`, nearest first by straight-line distance, ties in a fixed order: a square `r` out on each side, or a circle of radius `r` with `{"round" true}`. `r` need not be whole (4.5 makes a rounder circle). |
| `chunk-plan(have here opts={})` | What to do this update: `{"make" [...] "drop" [...]}`, as in [Making and dropping](#making-and-dropping). `have` is a map keyed by chunk or a set of keys. |
| `chunk-step(chunks here opts={} make)` | `chunk-plan` done to a map: `make(key)` gives each new chunk's value and far chunks leave it. Returns `{"chunks" map "made" keys "dropped" keys}`. |

`chunk-plan` and `chunk-step` take these keys:

| Key | Default | Meaning |
|---|---|---|
| `radius` | `4` | Chunks this many steps from the player's are made. |
| `keep` | `2` | Made chunks are dropped once they are farther than `radius` + `keep`. |
| `per-tick` | `1` | The most chunks made in one update, nearest first. |
| `round` | `false` | Measure `radius` and `keep` as circles (straight-line distance) instead of squares. |

## Cost

`chunk-around` works out the offsets for each `r` (and `round`) once and keeps them, so a
ring is a map over a list. `chunk-plan` with a radius of 6 and 169 chunks made takes about
0.3 ms (a 4-core container): most of it is checking each nearby chunk against `have`. The
making itself is the game's, and is usually what costs: `per-tick` keeps it to a few chunks
an update.

## Limits

- Chunks are a flat grid along x and z. A world stacked in y too keeps its own y index
  inside each chunk.
- It decides what to make; it doesn't make anything in the background. A chunk made in an
  update costs that update.

## Tests

`scripts/test-packages.sh chunk` runs `plugins/chunk/tests/chunk.ys`.
