# atmosphere: a sky that follows the sun

An optional plugin for outdoor 3D scenes: the game says where the sun stands, and the plugin works
out the sky's colours, the sunlight, the haze over what is far away, the sun and the stars. A game
wants it when time passes in it, or when one sunset has to look right without picking a dozen
colours by hand. It is plain YS in [`plugins/atmosphere/`](../../plugins/atmosphere/): the sky is a
[canvas](../drawing.md#canvases) that a shader draws, and the haze a
[post pass](../drawing.md#post-processing).

## Using it

`atmosphere/scene` takes the commands that draw the 3D and gives them back with the sky, the light
and the haze. Put them in a `group`, and draw the HUD after it:

```yaml
defn config():: {title: Evening, engine: '0.8', requires: [atmosphere]}

defn world(s)::
- camera3d: [0, 2, 12]
  target: [0, 3, 0]
- {mesh: plane, scale: 800, color: '#6f8a55'}
- {mesh: cube, pos: [-4, 1.5, 0], scale: 3}
- {mesh: cube, pos: [30, 10, -120], scale: [16, 20, 16]}
- {mesh: cube, pos: [-60, 15, -260], scale: [30, 30, 30]}

defn init(env):: {t: 0}
defn update(s input): assoc(s "t" (s.t + input.dt))

defn view(s):
  sun =: hash-map("height" (30 * det-cos(s.t * 0.2)) "heading" 20)
  =>: vector(hash-map("group" atmosphere/scene(world(s) sun)) {"text" "Score 0" "x" 10 "y" 10})
```

`examples/games/atmosphere` is a mountain valley with a clock to drag through the day.

## Moving the sun

- `height` is in degrees: 90 is overhead, 0 on the horizon, and below 0 the sun has set. The sky
  glows for a while after that. The stars come out from -4 and are all there at -12.
- `heading` is in degrees too: 0 is toward -z, 90 toward +x.
- At night the light is the moon's: dim, in the colour of `moon`, and from the side where the sun
  isn't. There is no moon to see in the sky.

A day from the time in hours, with the sun up in the east (+x) at six and down in the west at
eighteen:

```yaml
defn sun(hour): hash-map(
  "height" (50 * det-sin(((hour - 6) * clojure::math/PI) / 12))
  "heading" (hour * 15))
```

## Giving the sun shadows

The plugin makes the sun's `light3d`. When the scene has one of its own, a `light3d` with a direction,
its other keys stay, such as [`shadows`](../3d.md#sun-shadows), and its direction, `color` and
`ambient` are replaced. Lamps (`light3d` with a `pos`) stay as they are.

```yaml
- light3d: [0, -1, 0]
  shadows: {distance: 60}
```

## Colouring what has no light

An `unlit` mesh or billboard, such as a cloud, is as bright at night as by day. `atmosphere/light`
gives a colour for it, `tint`:

```yaml
defn cloud(at sun):
  =>: hash-map("billboard" "cloud" "pos" at "w" 18 "unlit" true "color" atmosphere/light(sun).tint)
```

Its `night`, 0 by day to 1 in the dark, says when to light the lamps.

## Using it with postfx

The commands of `atmosphere/scene` go into the [postfx](postfx.md) plugin's scene, which puts its
effects after the haze:

```yaml
defn view(s): vector(postfx/scene(atmosphere/scene(world(s) sun(s.hour)) {"bloom" true "fxaa" true}))
```

## Functions

| Function | What it does |
|---|---|
| `atmosphere/scene(commands options=nil)` | A list for a `group`: `commands`, which need a `camera3d`, with the sky behind them, the sun's light in them and the haze over them. It replaces the camera's `sky`. |
| `atmosphere/light(options=nil)` | The light alone, a map: `sun` (the way to the sun), `light` (the `light3d` command), `tint` (a colour for unlit things) and `night` (0 to 1). |

Both take the same options, and `atmosphere/defaults` holds them. An option the plugin doesn't know
stops the game with an error that names it.

| Key | Default | Meaning |
|---|---|---|
| `height` | 45 | How high the sun stands, in degrees. |
| `heading` | 0 | Where it stands, in degrees round from -z toward +x. |
| `haze` | 0.004 | How fast far things fade into the sky, for each world unit. At 0.004 half of a thing's blue is gone after 140 units and half of its red after 315. |
| `dust` | 1 | How much dust and moisture is in the air. 0 is a clear sky; 3 is whitish with a wide glow round the sun. |
| `power` | 1 | How bright the sky and the light are. |
| `ambient` | 1 | How much light comes from the sky. |
| `size` | 3 | How big the sun is, 1 as in the real sky. |
| `stars` | 1 | How bright the stars are, 0 for none. |
| `night` | `[0.012, 0.02, 0.045]` | The colour of the sky at night (linear, 0 to 1). |
| `moon` | `[0.16, 0.22, 0.36]` | The colour of the light at night (linear). |

## Cost

The sky is an image of 512 by 256 pixels, drawn again only when the sun has moved by a tenth of a
degree or an option changes. The haze is one post pass over the picture. Neither grows with the
scene.

On a GTX 1060 at 1920x1080, `examples/games/atmosphere` takes 0.9 ms of GPU time a frame without the
plugin, and with it:

| Frame | ms of GPU time | Added |
|---|---|---|
| The sun stands still | 1.7 | 0.8 |
| The sky is drawn again | 2.8 | 1.9 |

A sun that sinks half a degree a second has the sky drawn again about five times a second, so most
frames cost the first row. At the sample's clock, a day in 96 seconds, more than half of them cost
the second. The plugin's own code adds about 0.1 ms to an update.

## Limits

- The sky is the Earth's, seen from near sea level. The game's own `y` doesn't change it.
- There is no moon to see, and no clouds. Billboards or meshes make clouds, and the haze and the sun
  behind them work.
- The camera's own `fog` stays and is drawn under the haze. Leave it out, or use it for a mist that
  stays close.
- The haze covers what the depth holds: see-through meshes and those with a `shader` are hazed as far as
  what is behind them.
- The sun and the stars show where nothing was drawn, so a see-through thing in front of them, such as
  a soft edge of a cloud, doesn't hide them.
- A frame has one atmosphere: two scenes with different suns in one view share one sky.
- It is for a camera with a `fov`. With `ortho` the whole picture looks one way and gets one colour.
