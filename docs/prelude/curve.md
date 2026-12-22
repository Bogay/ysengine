# curve: Bézier and Catmull-Rom curves

Smooth paths for things that move along a curve: moving platforms, enemy waves in a
shooter, a camera on rails, a car on a track. A curve becomes a list of points once,
then is baked so you can ask for the point at any distance along it, or walk it with
`path-follow`. Points are `[x y]` pairs, and everything is plain arithmetic (angles come
from `det-atan2`), so the same curve gives the same bits everywhere.
The code is in [`crates/gay-core/prelude/23-curve.ys`](../../crates/gay-core/prelude/23-curve.ys).

## Making points

| Function | What it does |
| --- | --- |
| `bezier-at(p0 c0 c1 p1 t)` | The point at `t` (0 to 1) on the cubic Bézier from `p0` to `p1` with control points `c0` and `c1`. |
| `bezier2-at(p0 c p1 t)` | The same for a quadratic Bézier with one control point. |
| `curve-bezier-points(nodes [opts])` | Points along a path of Bézier nodes, like Godot's Path2D. A node is a point `[x y]`, or `{"pos" [x y] "in" [dx dy] "out" [dx dy]}` where `in` and `out` are its handles, relative to `pos` (a missing handle is `[0 0]`). A segment with no handles at either end is a straight line with evenly spaced points. |
| `curve-catmull-points(points [opts])` | Points along a smooth curve through every given point (a centripetal Catmull-Rom spline, so it doesn't loop or overshoot at sharp turns). With fewer than three points, they are returned as they are. |

Options for both: `"n"`, points per segment (default 16), and `"closed" true`, which
joins the end back to the start. The last point is always included.

## Measuring and following

| Function | What it does |
| --- | --- |
| `curve-bake(points)` | `{"points" pts "dists" [0 ...] "length" L}`, where `dists` holds the distance along the curve to each point. Takes any list of points. |
| `curve-length(curve)` | The length of a baked curve, or of a list of points. |
| `curve-at(curve d [opts])` | The point at distance `d` along a baked curve, and the direction it heads there: `{"pos" [x y] "angle" radians}`. `d` is clamped to the curve; `{"loop" true}` wraps it instead, for closed curves. `nil` for an empty curve. |
| `curve-nearest(curve [x y])` | The point on a baked curve closest to a spot: `{"pos" [x y] "d" distance-along "gap" distance-from-the-spot "angle" radians}`, or `nil` for an empty curve. `curve-at(curve d)` with its `d` is the same point, so a mover can step onto the curve where it is nearest. |
| `path-follow(pos path speed dt)` | Also takes a baked curve, and walks its points (in [tilemap](tilemap.md#following-a-path)). |

Keep the baked curve in the state (or make it in `init`) and only a distance per mover:

```yaml
defn init(env):
  pts =: curve-catmull-points([[40 200] [200 60] [440 80] [600 220] [320 300]] {"closed" true})
  cars =: vector(hash-map("d" 0 "speed" 120) hash-map("d" 300 "speed" 90))
  =>: hash-map("track" curve-bake(pts) "cars" cars)

defn drive(dt car): assoc(car "d" (car.d + (car.speed * dt)))

defn update(s in):
  assoc: s "cars" mapv(partial(drive in.dt) s.cars)

defn car-view(track car):
  at =: curve-at(track car.d {"loop" true})
  =>: hash-map("rect" vector((at.pos.0 - 8) (at.pos.1 - 4) 16 8) "rot" at.angle "color" "#fc4")

defn view(s):
  concat:
    curve-lines(s.track)
    map(partial(car-view s.track) s.cars)

# The curve as line segments, to see it.
defn curve-lines(track):
  pairs =: partition(2 1 get(track "points"))
  =>: map(\(hash-map("line" vector(_.0.0 _.0.1 _.1.0 _.1.1) "color" "#556")) pairs)
```

`rot` turns a rect around its centre, so the car faces the way the curve heads.

A path drawn in the scene editor is an entity's `path:`, in the same node format;
`scene-curve(s id)` bakes it in world space ([scene](scene.md#paths)).
