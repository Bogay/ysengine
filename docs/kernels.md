# Kernels: faster functions on numbers

A function that does arithmetic on numbers, vectors and small maps spends most of its time looking
up fields and making values it throws away a line later. Write `defkernel` for `defn` and the
engine compiles it to a flat list of steps on plain numbers. It is called in the same way and gives
the same answers. Use it for the functions that
[`--profile`](performance.md#which-functions-take-the-time---profile) puts at the top: legs,
springs, aiming, steering.

```yaml
!ys-0

# How far `other` pushes `me` away: nothing from 40 pixels on.
defn away(me other):
  dx =: me.x - other.x
  dy =: me.y - other.y
  far =: sqrt((dx * dx) + (dy * dy))
  k =: if(((far > 0) && (far < 40)) ((40 - far) / far) 0)
  =>: vector((dx * k) (dy * k))

# Where `me` goes next, kept apart from the others.
defkernel step(me others dt):
  push =: reduce(fn([sum o] let([p away(me o)] vector((sum.0 + p.0) (sum.1 + p.1)))) [0.0 0.0] others)
  =>: assoc(me "x" (me.x + (push.0 * dt)) "y" (me.y + (push.1 * dt)))

defn init(env): hash-map("bugs" mapv(\(hash-map("x" (100.0 + (7.3 * _)) "y" (50.0 + (3.1 * (_ % 5))))) range(40)))
defn update(s in): assoc(s "bugs" mapv(\(step(_ s.bugs in.dt)) s.bugs))
defn view(s): mapv(\(hash-map("circle" vector(_.x _.y 3) "color" "#ffd24a")) s.bugs)
```

With 40 bugs a `step` takes about 28 µs as a `defn` and 3 µs as a kernel.

## Picking the functions

- **Make the outermost one the kernel.** The calls in a kernel are written out in place, so `away`
  above needs no mark of its own. The vectors and maps that go from one to the other are never made.
- **Leave short ones alone.** Reading the arguments and making the answer cost the same as in a
  `defn`. A function of one or two operations gets no faster as a kernel, and may get slower.
- **Split off the effects.** A function that works something out and then fires a gun is two
  functions: a kernel gives the numbers and a flag, and a `defn` around it fires.
- `defkernel-` is private to its plugin, as [`defn-`](plugins.md#names) is.

## What a kernel can do

A kernel is a function of its arguments that gives numbers, true or false, nil, and vectors, lists
and maps of those and of values from its arguments.

| In a kernel | Works |
|---|---|
| Numbers | `+ - * /`, `quot`, `rem`, `mod`, comparisons, `max`, `min`, `abs`, `int`, `round`, `floor`, `sqrt`, `pow`, the `clojure::math/` functions |
| Choices | `if`, `cond`, `when`, `and`, `or`, `not`, `==`, `=`, questions such as `nil?` and `empty?` |
| Reading | `p.x`, `v.0`, `get`, `nth`, `get-in`, `first`, `last`, `count` |
| Making | vectors, `hash-map`, `assoc`, `assoc-in`, `update`, `merge`, `conj`, `concat` |
| Lists | `map`, `mapv`, `mapcat`, `map-indexed`, `filter`, `remove`, `keep`, `for`, `range`, `reduce`, `some`, `every?`, `apply` |
| Calls | the game's, the plugins' and the prelude's functions that keep to this table, the `v3-*`, `m4-mul`, `m4-compose` and `m4-apply` functions, `partial` |

Anything else is an error when the game loads, with the function and the place in it:

```text
src/20-grow.ys:3:7: grow can't be a kernel: it can't use str
```

These are the usual reasons:

- It makes text, prints, uses an atom or calls a native function of a plugin.
- It has `loop` and `recur`, or a function in it calls itself. Write `reduce` over a `range`.
- The accumulator of a `reduce` changes its shape. It can hold numbers and values, and vectors and
  maps that keep their size and keys. A list that grows is a `map` or a `filter`.
- It calls a function it gets as an argument.

## The same answers

A kernel works with numbers alone, and a step that meets something else (a nil, text, a division by
zero, a whole number past 2^53) stops it. The plain function then answers that call, with its own
answer or its own error. So the answers are the function's to the last bit, `1` stays apart from
`1.0`, and replays and online games agree.

One thing differs: the kernel leaves out a value that nothing uses. When working that value out
would be an error, the function stops with the error and the kernel goes on. A `map` over text whose
list nobody reads is one, and so are the items of a `map` after the one where `some` or `every?`
stops.

`gay test` runs every call of a kernel in both ways and fails when they differ, so a mistake in the
engine shows in the game's tests. The message says when the difference is such an unused error.

## Seeing what a kernel does

`--profile` marks kernels in its table. `(kernel, 30% plain)` says that the plain function answered
30% of the calls, which costs more than having no kernel:

```text
  self ms  total ms  self%     calls  function                     defined at
   0.2027    0.2028   2.1%      44.1  lay (kernel)                 src/47-arms.ys:129
   0.0912    0.1430   1.0%      12.0  aim (kernel, 30% plain)      src/45-gun.ys:60
```

Look for an argument that is often nil or empty, and test for it before the call:
`if(goal aim(gun goal) gun)`. A few plain calls at the start are normal. A field that is a whole
number in some calls and not in others makes the kernel compile again to allow for both.

A hot reload compiles the kernels that use a changed function again. While the
[debugger](editor.md#debug-and-profile) is on, the plain functions run, so breakpoints and steps work in them.

## In the browser

Kernels work the same way in the browser, with the same answers.

## Cost

A kernel compiles when the game loads (58 of them add no load time that can be measured), and
again when it first meets a whole number where it expected another. These are functions of one game, a
battle of walking machines, with the time of a call on a cloud machine:

| Function | `defn` | `defkernel` |
|---|---:|---:|
| a crab's four legs | 47 µs | 7.0 µs |
| the lean of 385 trees | 863 µs | 144 µs |
| two-bone leg (`knee-of`) | 6.9 µs | 2.2 µs |
| height of the ground at a point | 2.9 µs | 1.1 µs |
| the shorter turn between two angles | 0.39 µs | 0.55 µs |

With 58 functions as kernels, an update of that whole battle runs 49 million CPU instructions, down
from 68 million.

## Limits

- A kernel runs one call at a time on one thread. It doesn't use the GPU or several cores.
- A kernel holds at most 60,000 steps with its calls written out.
- Reading at an index only known at run time works in a value from the arguments, and in a vector
  of up to 16 items made in the kernel.
