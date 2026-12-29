//! Modelling tools, a native plugin: a line turned round an axis, an outline swept along a path,
//! a skin over rings, an outline pulled up with bevelled edges, and meshes moved and joined.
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

mod build;
mod faces;
mod place;

use build::{Skin, Stop};
use gay_plugin::mesh::{Mesh, V3, get, items, mesh, mesh_value, numbers, opts, v3};
use gay_plugin::{NativeFunction, NativePlugin, finite};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::Value;
use place::Place;
use std::rc::Rc;

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Shape;

/// The most points one shape is built from. Its mesh then has fewer vertices than `mesh-make`
/// takes, and a number with a zero too many is an error and not a game that hangs.
const MOST_POINTS: usize = 200_000;
const MOST_SIDES: f64 = 256.0;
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
        "Modelling tools: meshes from a line turned round an axis, an outline swept along a path, a skin over rings or an outline pulled up with bevelled edges, moved and joined (shape/lathe, shape/sweep, shape/loft, shape/extrude, shape/move, shape/join)."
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
            let color = match numbers(self.f, "color", v)?.as_slice() {
                [r, g, b] => [*r, *g, *b, 1.0],
                [r, g, b, a] => [*r, *g, *b, *a],
                _ => return err(format!("{}: color is [r g b] or [r g b a], each 0 to 1", self.f)),
            };
            m.colors = color.repeat(m.vertex_count());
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

const PLACE: &[&str] = &["pos", "rot", "scale"];

/// A mesh with the options of `shape/move` done to it.
fn placed(o: &Opts, mut m: Mesh) -> R<Mesh> {
    let mut place = Place { at: o.list("pos")?.unwrap_or([0.0; 3]), ..Place::default() };
    if let Some(v) = o.get("rot") {
        place.rot = match v {
            Value::Int(_) | Value::Float(_) => place::euler([0.0, finite(|| format!("{}: rot", o.f), v)?, 0.0]),
            v => match numbers(o.f, "rot", v)?.as_slice() {
                [x, y, z] => place::euler([*x, *y, *z]),
                [x, y, z, w] => place::quaternion([*x, *y, *z, *w]),
                _ => return err(format!("{}: rot is a yaw, [x y z] or a quaternion [x y z w]", o.f)),
            },
        };
    }
    if let Some(v) = o.get("scale") {
        place.scale = match v {
            Value::Int(_) | Value::Float(_) => [finite(|| format!("{}: scale", o.f), v)?; 3],
            v => v3(o.f, "scale", v)?,
        };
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
