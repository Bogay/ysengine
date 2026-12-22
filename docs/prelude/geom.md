# geom: segments, rays and polygons

2D geometry beyond the [collide](collide.md) module's rects and circles: segments,
rays and polygons, for laser beams, line of sight, triggers that aren't boxes and
pushing shapes apart.
The code is in [`crates/gay-core/prelude/21-geom.ys`](../../crates/gay-core/prelude/21-geom.ys).

| Shape   | Written as |
| ------- | ---------- |
| point, vector | `[x y]`, like the [math](math.md) module's `v-*` helpers |
| segment | its two ends, `a b` |
| ray     | `origin` and `dir` (any length) |
| rect    | `{"x" "y" "w" "h"}`, as in collide |
| circle  | `{"x" "y" "r"}`, as in collide |
| polygon | a list of points, either winding, without repeating the first one at the end |

Everything is plain arithmetic (turning uses `det-sin`/`det-cos`), so results have the
same bits on the desktop and in the browser and can go in the state of an online game.
Screen coordinates have y growing down, so "clockwise" below means clockwise as you see it.

## Vectors

| Function | What it does |
| --- | --- |
| `v-dot(a b)` | The dot product. |
| `v-cross(a b)` | The 2D cross product, positive when `b` turns clockwise from `a`, negative when counter-clockwise, 0 when they are parallel. |
| `v-lerp(a b t)` | The point a fraction `t` of the way from `a` to `b`. |
| `v-perp(a)` | `a` turned a quarter turn, `[-y x]`. |
| `v-rotate(a angle)` | `a` turned by `angle` radians, clockwise like `rot` in draw commands. |

## Segments

| Function | What it does |
| --- | --- |
| `seg-hit(a b c d)` | Where segment `a`-`b` crosses `c`-`d`, as `[x y]`, or `nil`. Touching at an end counts; parallel (and collinear) segments never cross. |
| `seg-hit?(a b c d)` | The same as true or false. |
| `seg-closest(p a b)` | The point of the segment nearest to `p`. |
| `seg-dist(p a b)` | The distance from `p` to the segment. |
| `seg-circle?(a b c)`, `seg-rect?(a b r)` | Does the segment touch the circle or the rect? Line of sight is `not(some(\(seg-rect?(eye target _)) walls))`. |

## Rays

Hits return `t`, how far along the ray the first hit at or after the origin is, in units
of `dir`'s length (with a unit `dir`, pixels; with `dir = b - a`, `t = 1` is `b`), or `nil`.
Each takes an optional `max-t`, past which hits are ignored.

| Function | What it does |
| --- | --- |
| `ray-at(origin dir t)` | The point at `t`. |
| `ray-seg(origin dir a b [max-t])` | The first hit on segment `a`-`b`. |
| `ray-rect(origin dir r [max-t])`, `ray-circle(origin dir c [max-t])` | The first hit on the shape's outline, or 0 when the ray starts inside it. |
| `ray-poly(origin dir poly [max-t])` | The nearest hit on any edge of the polygon. |

```yaml
# A laser from the turret: where does it stop?
defn laser-end(s):
  o =: s.turret.pos
  dir =: v-from-angle(s.turret.angle)
  hits =: keep(\(ray-rect(o dir _ 600)) s.walls)
  =>: ray-at(o dir if(seq(hits) apply(min hits) 600))
```

## Polygons

| Function | What it does |
| --- | --- |
| `poly-edges(poly)` | The edges as `[[a b] ...]`, the last one closing the loop. |
| `point-in-poly?(p poly)` | Is `p` inside? Works for any simple polygon, convex or not. A point exactly on an edge may land either way. |
| `poly-area(poly)` | The area, always positive. |
| `poly-clockwise?(poly)` | Do the points go clockwise? |
| `poly-centroid(poly)` | The centre of the area. |
| `poly-bounds(poly)` | The smallest rect around it, `{"x" "y" "w" "h"}`. |
| `poly-convex?(poly)` | Is it convex? Three points in a straight line are fine. |
| `poly-transform(poly pos [rot] [scale])` | The polygon scaled (a number or `[sx sy]`), turned by `rot` radians around its own `[0 0]`, then moved to `pos`. Keep a shape's points around `[0 0]` and place it each tick with this. |
| `convex-hull(points)` | The smallest convex polygon around the points, clockwise, starting from the leftmost (then topmost) one. Points in a straight line on the hull are left out. |
| `polys-hit?(a b)` | Do two **convex** polygons overlap? (A separating axis test; edges that only touch don't count.) For a concave shape, test its convex parts. |
| `polys-push(a b)` | How far to move convex polygon `a` so it no longer overlaps `b`, the shortest way out, as `[dx dy]`, or `nil` when they don't overlap. |

```yaml
# Keep the player's ship (a triangle around [0 0]) out of the rocks.
defn ship-collide(s):
  ship =: poly-transform(ship-shape s.ship.pos s.ship.rot)
  push =: first(keep(\(polys-push(ship _)) s.rocks))
  =>: if(push update-in(s ["ship" "pos"] v-add push) s)
```

The `poly` draw command takes the same list of points, so a polygon kept in the state
draws with `{"poly" pts "color" "#8cf"}`. Physics bodies have their own shapes (see
[physics](physics.md)); these helpers are for shapes without a body.
