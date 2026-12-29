//! Modelling tools, a native plugin: a line turned round an axis, an outline swept along a path,
//! a skin over rings, an outline pulled up with bevelled edges, solids that melt
//! together, and meshes moved and joined.
//!
//! ```yaml
//! post =: shape/lathe([[0 0.3] [0.1 0.3] [0.2 0.1] [1 0.1]])
//! rail =: shape/sweep([[0 1 0] [2 1 0] [2 1 2]] 0.05)
//! fence =: shape/join([post [post {"pos" [2 0 0]}] rail])
//! ```
//!
//! A mesh is the map that the `mesh-make` effect takes, without its name, as in the `slice`
//! plugin: `assoc(fence "mesh-make" "fence")` uploads it. A game asks for the plugin with
//! `requires: [shape]`. It keeps nothing between calls, and gives the same answer on every
//! machine (sines come from libm).

mod blend;
mod build;
mod faces;
mod place;

use blend::Op;
use build::{Skin, Stop};
use gay_plugin::mesh::{Mesh, V3, get, items, mesh, mesh_value, numbers, opts, v3};
use gay_plugin::{NativeFunction, NativePlugin, finite};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::Value;
use place::Place;
use std::cell::Cell;
use std::rc::Rc;

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Shape;

/// The most points one shape is built from. Its mesh then has fewer vertices than `mesh-make`
/// takes, and a number with a zero too many is an error and not a game that hangs.
const MOST_POINTS: usize = 200_000;
const MOST_SIDES: f64 = 256.0;
/// The most points of a grid, times the solids and operations looked at in each: about a second.
const MOST_BLEND: usize = 50_000_000;
/// How deep solids go inside operations.
const MOST_DEEP: usize = 64;
/// How many solids and operations it reads: one used twice in itself again and again soon has billions.
const MOST_SOLIDS: usize = 10_000;
/// Edges up to this many degrees are smooth: an eight-sided tube looks round, a six-sided
/// lantern doesn't.
const CREASE: f64 = 50.0;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "shape/lathe",
        args: "profile opts?",
        min_args: 1,
        doc: "A mesh of the line [[height radius] ...], from the bottom up, turned round the y axis. Options: \"sides\" (default 16), \"caps\" false (leave the ends open), \"crease\" (degrees, default 50: a sharper bend keeps its edge), \"color\" [r g b a], \"uv-at\" [u v], \"uv-scale\" [u v].",
        f: lathe,
    },
    NativeFunction {
        name: "shape/sweep",
        args: "path section opts?",
        min_args: 2,
        doc: "A mesh of a section moved along the path [[x y z] ...]. The section is a radius, or an outline [[right up] ...] seen looking along the path. Options: \"scale\" (a list with a number or [right up] for each point), \"loop\" true (back to the first point), \"open\" true (a strip, not a tube), \"up\" [x y z] (the section's up, for a road), \"sides\" (of a radius, default 8), and those of shape/lathe.",
        f: sweep,
    },
    NativeFunction {
        name: "shape/loft",
        args: "rings opts?",
        min_args: 1,
        doc: "A mesh of a skin over rings [[[x y z] ...] ...] of equally many points, each counter-clockwise seen from the last one. Options: \"loop\" true (the last ring is joined to the first), \"open\" true (rings are lines), and \"caps\", \"crease\", \"color\", \"uv-at\", \"uv-scale\" as in shape/lathe.",
        f: loft,
    },
    NativeFunction {
        name: "shape/extrude",
        args: "outlines height opts?",
        min_args: 2,
        doc: "A mesh of outlines on the ground [[[x z] ...] ...], the first one and the holes in it, pulled up to height. Options: \"bevel\" (metres cut off the edges at the top and the bottom), \"steps\" (flat parts of a bevel, default 1), and \"crease\", \"color\", \"uv-at\", \"uv-scale\" as in shape/lathe.",
        f: extrude,
    },
    NativeFunction {
        name: "shape/blend",
        args: "solid opts?",
        min_args: 1,
        doc: "A mesh of solids that melt together. A solid is [\"sphere\" r], [\"box\" w h d], [\"capsule\" [x y z] r [x y z] r], or an operation on solids: [\"smooth-union\" k solid ...], \"smooth-intersect\", [\"smooth-subtract\" k a b], \"union\", \"intersect\" and \"subtract\" without the k, [\"move\" [x y z] solid], [\"rotate\" rot solid], [\"scale\" s solid], [\"round\" r solid], [\"color\" [r g b] solid]. Options: \"cell\" (metres, how fine the mesh is; default a 32nd of the longest side), \"color\", \"uv-at\", \"uv-scale\".",
        f: blend,
    },
    NativeFunction {
        name: "shape/move",
        args: "mesh opts",
        min_args: 2,
        doc: "The mesh scaled, turned and moved, in this order: \"scale\" (a number or [x y z]; a negative one mirrors), \"rot\" (a yaw, [x y z] or a quaternion, as on a mesh command), \"pos\" [x y z]. \"color\", \"uv-at\" and \"uv-scale\" change its colour and uvs.",
        f: move_mesh,
    },
    NativeFunction {
        name: "shape/join",
        args: "parts",
        min_args: 1,
        doc: "One mesh of a list of meshes. A part can also be [mesh opts], with the options of shape/move, which costs less than moving it first. nil parts are left out.",
        f: join,
    },
];

impl NativePlugin for Shape {
    fn name(&self) -> &'static str {
        "shape"
    }

    fn description(&self) -> &'static str {
        "Modelling tools: meshes from a line turned round an axis, an outline swept along a path, a skin over rings or an outline pulled up with bevelled edges, or from solids that melt together, moved and joined (shape/lathe, shape/sweep, shape/loft, shape/extrude, shape/blend, shape/move, shape/join)."
    }

    gay_plugin::crate_info!();

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }
}

/// The options of one call.
struct Opts {
    f: &'static str,
    map: Option<Rc<Map>>,
}

impl Opts {
    fn new(f: &'static str, v: Option<&Value>, known: &[&str]) -> R<Opts> {
        let map = opts(f, v)?;
        for (k, _) in map.iter().flat_map(|m| m.iter()) {
            if !matches!(k, Value::Str(s) if known.contains(&&**s) || LOOK.contains(&&**s)) {
                return err(format!("{f}: no option {}, only {}", gay_ys::value::pr_str(k), [known, LOOK].concat().join(", ")));
            }
        }
        Ok(Opts { f, map })
    }

    fn get(&self, k: &str) -> Option<&Value> {
        self.map.as_ref().and_then(|m| get(m, k))
    }

    fn on(&self, k: &str, default: bool) -> bool {
        self.get(k).map_or(default, Value::truthy)
    }

    fn number(&self, k: &str, default: f64) -> R<f64> {
        self.get(k).map_or(Ok(default), |v| finite(|| format!("{}: {k}", self.f), v))
    }

    /// A whole number between the two.
    fn count(&self, k: &str, default: f64, least: f64, most: f64) -> R<usize> {
        let n = self.number(k, default)?;
        if n.fract() != 0.0 || !(least..=most).contains(&n) {
            return err(format!("{}: {k} is {n}, not a whole number from {least} to {most}", self.f));
        }
        Ok(n as usize)
    }

    fn list<const N: usize>(&self, k: &str) -> R<Option<[f64; N]>> {
        self.get(k).map(|v| tuple(self.f, k, v)).transpose()
    }

    /// The mesh with this call's colour and uvs.
    fn look(&self, m: &mut Mesh) -> R<()> {
        if let Some(v) = self.get("color") {
            m.colors = color(self.f, v)?.repeat(m.vertex_count());
        }
        let (at, scale) = (self.list("uv-at")?.unwrap_or([0.0; 2]), self.list("uv-scale")?.unwrap_or([1.0; 2]));
        for uv in m.uvs.as_chunks_mut::<2>().0 {
            *uv = [at[0] + uv[0] * scale[0], at[1] + uv[1] * scale[1]];
        }
        Ok(())
    }

    fn finish(&self, faces: Result<faces::Faces, String>) -> R<Value> {
        let faces = faces.or_else(|e| err(format!("{}: {e}", self.f)))?;
        let mut m = faces.mesh(self.number("crease", CREASE)?);
        self.look(&mut m)?;
        Ok(mesh_value(&m))
    }
}

/// Options that every function takes.
const LOOK: &[&str] = &["color", "uv-at", "uv-scale"];

fn tuple<const N: usize>(f: &str, what: &str, v: &Value) -> R<[f64; N]> {
    numbers(f, what, v)?.try_into().or_else(|v: Vec<f64>| err(format!("{f}: {what} is {N} numbers, not {}", v.len())))
}

fn list<'a>(f: &str, what: &str, v: &'a Value) -> R<Vec<&'a Value>> {
    match v {
        Value::Nil => err(format!("{f}: {what} is a list, not nil")),
        v => items(v).map_or_else(|| err(format!("{f}: {what} is a list, not a {}", v.type_name())), Ok),
    }
}

/// A list of points, at least `least`.
fn points<const N: usize>(f: &str, what: &str, v: &Value, least: usize) -> R<Vec<[f64; N]>> {
    let l = list(f, what, v)?;
    if l.len() < least {
        return err(format!("{f}: {what} has {} points, needs {least}", l.len()));
    }
    l.iter().enumerate().map(|(i, p)| tuple(f, &format!("{what} {i}"), p)).collect()
}

fn few(f: &str, points: usize) -> R<()> {
    if points > MOST_POINTS {
        return err(format!("{f}: the shape has {points} points, more than {MOST_POINTS}"));
    }
    Ok(())
}

fn lathe(a: &[Value]) -> R<Value> {
    const F: &str = "shape/lathe";
    let o = Opts::new(F, a.get(1), &["sides", "caps", "crease"])?;
    let profile = points::<2>(F, "profile", &a[0], 2)?;
    let sides = o.count("sides", 16.0, 3.0, MOST_SIDES)?;
    few(F, profile.len() * sides)?;
    o.finish(build::lathe(&profile, sides, o.on("caps", true)))
}

fn sweep(a: &[Value]) -> R<Value> {
    const F: &str = "shape/sweep";
    let o = Opts::new(F, a.get(2), &["scale", "loop", "open", "up", "sides", "caps", "crease"])?;
    let path = points::<3>(F, "path", &a[0], 2)?;
    let open = o.on("open", false);
    let section = match &a[1] {
        r @ (Value::Int(_) | Value::Float(_)) => {
            build::circle(finite(|| format!("{F}: section"), r)?.abs(), o.count("sides", 8.0, 3.0, MOST_SIDES)?)
        }
        v => points(F, "section", v, if open { 2 } else { 3 })?,
    };
    few(F, path.len() * section.len())?;
    let size = match o.get("scale") {
        None => vec![[1.0; 2]; path.len()],
        Some(v) => {
            let one = |(i, v): (usize, &&Value)| match v {
                Value::Int(_) | Value::Float(_) => finite(|| format!("{F}: scale {i}"), v).map(|k| [k; 2]),
                v => tuple(F, &format!("scale {i}"), v),
            };
            list(F, "scale", v)?.iter().enumerate().map(one).collect::<R<Vec<_>>>()?
        }
    };
    if size.len() != path.len() {
        return err(format!("{F}: scale has {} entries for {} points of path", size.len(), path.len()));
    }
    let up: Option<V3> = o.list("up")?;
    let stops: Vec<Stop> = path.iter().zip(size).map(|(at, size)| Stop { at: *at, size }).collect();
    let how = Skin { closed: !open, looped: o.on("loop", false), caps: o.on("caps", true) };
    o.finish(build::sweep(&stops, &section, up, how))
}

fn loft(a: &[Value]) -> R<Value> {
    const F: &str = "shape/loft";
    let o = Opts::new(F, a.get(1), &["loop", "open", "caps", "crease"])?;
    let (open, looped) = (o.on("open", false), o.on("loop", false));
    let least = if open { 2 } else { 3 };
    let rings: Vec<Vec<V3>> =
        list(F, "rings", &a[0])?.iter().enumerate().map(|(i, r)| points(F, &format!("ring {i}"), r, least)).collect::<R<_>>()?;
    if rings.len() < if looped { 3 } else { 2 } {
        return err(format!("{F}: rings needs {} rings", if looped { "three" } else { "two" }));
    }
    if let Some(i) = rings.iter().position(|r| r.len() != rings[0].len()) {
        return err(format!("{F}: ring {i} has {} points and ring 0 has {}", rings[i].len(), rings[0].len()));
    }
    few(F, rings.len() * rings[0].len())?;
    let mut out = faces::Faces::default();
    let made = build::skin(&mut out, &rings, Skin { closed: !open, looped, caps: o.on("caps", true) });
    o.finish(made.map(|()| out))
}

fn extrude(a: &[Value]) -> R<Value> {
    const F: &str = "shape/extrude";
    let o = Opts::new(F, a.get(2), &["bevel", "steps", "crease"])?;
    let outlines: Vec<Vec<[f64; 2]>> =
        list(F, "outlines", &a[0])?.iter().enumerate().map(|(i, l)| points(F, &format!("outline {i}"), l, 3)).collect::<R<_>>()?;
    let height = finite(|| format!("{F}: height"), &a[1])?;
    if outlines.is_empty() || height <= 0.0 {
        return err(format!("{F}: {}", if outlines.is_empty() { "outlines is empty" } else { "height is not more than 0" }));
    }
    let (bevel, steps) = (o.number("bevel", 0.0)?.max(0.0), o.count("steps", 1.0, 1.0, 64.0)?);
    few(F, outlines.iter().map(Vec::len).sum::<usize>() * 2 * (steps + 1))?;
    o.finish(build::extrude(&outlines, height, bevel, steps))
}

const SOLIDS: &str = "sphere, box, capsule, union, intersect, subtract, smooth-union, smooth-intersect, smooth-subtract, move, rotate, scale, round, color";

/// A solid of `shape/blend`, `deep` operations down; `seen` counts all that were read.
fn solid(v: &Value, deep: usize, seen: &Cell<usize>) -> R<Op> {
    const F: &str = "shape/blend";
    let l = list(F, "a solid", v)?;
    let Some((Value::Str(name), args)) = l.split_first() else {
        return err(format!("{F}: a solid starts with its name: {SOLIDS}"));
    };
    if deep > MOST_DEEP {
        return err(format!("{F}: solids are more than {MOST_DEEP} operations deep"));
    }
    seen.set(seen.get() + 1);
    if seen.get() > MOST_SOLIDS {
        return err(format!("{F}: more than {MOST_SOLIDS} solids and operations"));
    }
    let of = |usage: &str| err(format!("{F}: {name} is [\"{name}\" {usage}]"));
    let more = |v: &Value, what: &str| {
        let n = finite(|| format!("{F}: {name}'s {what}"), v)?;
        if n < 0.0 { err(format!("{F}: {name}'s {what} is less than 0")) } else { Ok(n) }
    };
    let next = |v: &Value| solid(v, deep + 1, seen);
    let all = |vs: &[&Value]| vs.iter().map(|v| next(v)).collect::<R<Vec<_>>>();
    let one = |v: &Value| next(v).map(Box::new);
    let seam = |v: &Value| more(v, "k");
    Ok(match (&**name, args) {
        ("sphere", [r]) => Op::Sphere(more(r, "radius")?),
        ("box", [w, h, d]) => Op::Box([more(w, "width")? / 2.0, more(h, "height")? / 2.0, more(d, "depth")? / 2.0]),
        ("capsule", [a, r, b]) => Op::Capsule(v3(F, "a capsule's end", a)?, more(r, "radius")?, v3(F, "a capsule's end", b)?, more(r, "radius")?),
        ("capsule", [a, r, b, s]) => Op::Capsule(v3(F, "a capsule's end", a)?, more(r, "radius")?, v3(F, "a capsule's end", b)?, more(s, "radius")?),
        ("union", [_, ..]) => Op::Union(0.0, all(args)?),
        ("intersect", [_, ..]) => Op::Intersect(0.0, all(args)?),
        ("subtract", [a, b]) => Op::Subtract(0.0, one(a)?, one(b)?),
        ("smooth-union", [k, rest @ ..]) if !rest.is_empty() => Op::Union(seam(k)?, all(rest)?),
        ("smooth-intersect", [k, rest @ ..]) if !rest.is_empty() => Op::Intersect(seam(k)?, all(rest)?),
        ("smooth-subtract", [k, a, b]) => Op::Subtract(seam(k)?, one(a)?, one(b)?),
        ("move", [at, a]) => Op::Place(Place { at: v3(F, "move", at)?, ..Place::default() }, one(a)?),
        ("rotate", [rot, a]) => Op::Place(Place { rot: rotation(F, rot)?, ..Place::default() }, one(a)?),
        ("scale", [by, a]) => {
            let by = size(F, by)?;
            if by.iter().any(|k| *k <= 0.0) {
                return err(format!("{F}: scale is not more than 0"));
            }
            Op::Scale(by, one(a)?)
        }
        ("round", [r, a]) => Op::Round(more(r, "radius")?, one(a)?),
        ("color", [c, a]) => Op::Color(color(F, c)?, one(a)?),
        ("sphere", _) => return of("r"),
        ("box", _) => return of("w h d"),
        ("capsule", _) => return of("[x y z] r [x y z] r"),
        ("union" | "intersect", _) => return of("solid ..."),
        ("smooth-union" | "smooth-intersect", _) => return of("k solid ..."),
        ("subtract", _) => return of("a b"),
        ("smooth-subtract", _) => return of("k a b"),
        ("move", _) => return of("[x y z] solid"),
        ("rotate", _) => return of("rot solid"),
        ("scale", _) => return of("s solid"),
        ("round", _) => return of("r solid"),
        ("color", _) => return of("[r g b] solid"),
        _ => return err(format!("{F}: no solid \"{name}\", only {SOLIDS}")),
    })
}

fn blend(a: &[Value]) -> R<Value> {
    const F: &str = "shape/blend";
    let o = Opts::new(F, a.get(1), &["cell"])?;
    let cell = o.get("cell").map(|v| finite(|| format!("{F}: cell"), v)).transpose()?;
    if cell.is_some_and(|c| c <= 0.0) {
        return err(format!("{F}: cell is not more than 0"));
    }
    let mut m = blend::mesh(&solid(&a[0], 0, &Cell::new(0))?, cell, MOST_BLEND).or_else(|e| err(format!("{F}: {e}")))?;
    o.look(&mut m)?;
    Ok(mesh_value(&m))
}

const PLACE: &[&str] = &["pos", "rot", "scale"];

/// A turn as a `mesh` command's `rot` has it.
fn rotation(f: &str, v: &Value) -> R<[V3; 3]> {
    Ok(match v {
        Value::Int(_) | Value::Float(_) => place::euler([0.0, finite(|| format!("{f}: rot"), v)?, 0.0]),
        v => match numbers(f, "rot", v)?.as_slice() {
            [x, y, z] => place::euler([*x, *y, *z]),
            [x, y, z, w] => place::quaternion([*x, *y, *z, *w]),
            _ => return err(format!("{f}: rot is a yaw, [x y z] or a quaternion [x y z w]")),
        },
    })
}

/// A scale: a number, or one for each axis.
fn size(f: &str, v: &Value) -> R<V3> {
    match v {
        Value::Int(_) | Value::Float(_) => finite(|| format!("{f}: scale"), v).map(|k| [k; 3]),
        v => v3(f, "scale", v),
    }
}

/// `[r g b]` or `[r g b a]`.
fn color(f: &str, v: &Value) -> R<[f64; 4]> {
    match numbers(f, "color", v)?.as_slice() {
        [r, g, b] => Ok([*r, *g, *b, 1.0]),
        [r, g, b, a] => Ok([*r, *g, *b, *a]),
        _ => err(format!("{f}: color is [r g b] or [r g b a], each 0 to 1")),
    }
}

/// A mesh with the options of `shape/move` done to it.
fn placed(o: &Opts, mut m: Mesh) -> R<Mesh> {
    let mut place = Place { at: o.list("pos")?.unwrap_or([0.0; 3]), ..Place::default() };
    if let Some(v) = o.get("rot") {
        place.rot = rotation(o.f, v)?;
    }
    if let Some(v) = o.get("scale") {
        place.scale = size(o.f, v)?;
    }
    place.apply(&mut m);
    o.look(&mut m)?;
    Ok(m)
}

fn move_mesh(a: &[Value]) -> R<Value> {
    const F: &str = "shape/move";
    placed(&Opts::new(F, a.get(1), PLACE)?, mesh(F, &a[0])?).map(|m| mesh_value(&m))
}

fn join(a: &[Value]) -> R<Value> {
    const F: &str = "shape/join";
    let mut meshes = vec![];
    for part in list(F, "parts", &a[0])? {
        match part {
            Value::Nil => {}
            Value::Vec(v) => match v.iter().collect::<Vec<_>>().as_slice() {
                [m, o] => meshes.push(placed(&Opts::new(F, Some(o), PLACE)?, mesh(F, m)?)?),
                _ => return err(format!("{F}: a part is a mesh or [mesh opts]")),
            },
            m => meshes.push(mesh(F, m)?),
        }
    }
    Ok(mesh_value(&place::join(meshes)))
}

#[cfg(test)]
mod tests;
