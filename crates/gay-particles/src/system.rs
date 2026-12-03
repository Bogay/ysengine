//! A particle system in the stage form (src/prelude/56-particle-file.ys
//! `particle-stages`), its `$params` already filled in, read into the shape
//! the evaluator walks.

use crate::math::{Ease, color, name_hash};
use serde_json::{Map, Value};

pub type R<T> = Result<T, String>;

/// A number, or a `[lo hi]` range each particle (or burst) picks in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum V {
    C(f64),
    R(f64, f64),
}

impl V {
    pub fn pick(self, u: f64) -> f64 {
        match self {
            V::C(x) => x,
            V::R(lo, hi) => lo + (hi - lo) * u,
        }
    }
    pub fn hi(self) -> f64 {
        match self {
            V::C(x) => x,
            V::R(lo, hi) => lo.max(hi),
        }
    }
}

/// A colour, or a `[from to]` pair each particle picks between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Col {
    C([f64; 4]),
    R([f64; 4], [f64; 4]),
}

impl Col {
    pub fn pick(self, u: f64) -> [f64; 4] {
        match self {
            Col::C(c) => c,
            Col::R(a, b) => lerp4(a, b, u),
        }
    }
}

pub fn lerp4(a: [f64; 4], b: [f64; 4], k: f64) -> [f64; 4] {
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
        a[3] + (b[3] - a[3]) * k,
    ]
}

/// What a custom attribute holds: how many numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Num,
    Vec,
    Color,
}

impl Kind {
    pub fn width(self) -> usize {
        match self {
            Kind::Num => 1,
            Kind::Vec => 2,
            Kind::Color => 4,
        }
    }
}

/// Values over a particle's life (or over another value): evenly spread
/// stops with one ease over the whole span, or timeline-style keys.
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    Stops(Vec<[f64; 4]>, Ease),
    Keys(Vec<(f64, [f64; 4], Ease)>),
}

impl Curve {
    pub fn at(&self, u: f64) -> [f64; 4] {
        match self {
            Curve::Stops(s, ease) => {
                if s.len() < 2 {
                    return s.first().copied().unwrap_or([0.0; 4]);
                }
                let seg = ease.at(u) * (s.len() - 1) as f64;
                let i = (libm::floor(seg) as usize).min(s.len() - 2);
                lerp4(s[i], s[i + 1], seg - i as f64)
            }
            Curve::Keys(ks) => {
                let Some(first) = ks.first() else {
                    return [0.0; 4];
                };
                if u < first.0 {
                    return first.1;
                }
                // The last key at or before u, and the one after it.
                let i = ks.iter().rposition(|k| k.0 <= u).unwrap_or(0);
                let Some(next) = ks.get(i + 1) else {
                    return ks[i].1;
                };
                let span = next.0 - ks[i].0;
                let k = if span <= 0.0 {
                    1.0
                } else {
                    next.2.at((u - ks[i].0) / span)
                };
                if k == 0.0 {
                    ks[i].1
                } else {
                    lerp4(ks[i].1, next.1, k)
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Spawn {
    Rate(V),
    Burst {
        count: V,
        at: f64,
        repeat: u64,
        every: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pos {
    Point(f64, f64),
    Box(f64, f64),
    Circle(V),
    Ring(V),
    Line([f64; 4]),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Init {
    Position(Pos),
    Velocity {
        angle: V,
        spread: V,
        speed: V,
    },
    Radial(V),
    Life(V),
    Size(V),
    Color(Col),
    Rotation(V),
    Spin(V),
    /// (attr index, value)
    Set(Vec<(usize, AttrInit)>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum AttrInit {
    Num(V),
    Vec(f64, f64),
    Color(Col),
}

/// What an over block drives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Size,
    Color,
    Alpha,
    Rot,
    Attr(usize),
}

/// What an over block follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum By {
    /// The share of its life lived, 0..1 (`-over-life`).
    LifeShare,
    Age,
    Life,
    Size,
    Speed,
    Attr(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Orbit(V),
    Noise {
        strength: f64,
        freq: f64,
    },
    /// (attr index, change a second, one per number of the attr)
    RateOf(Vec<(usize, [f64; 2])>),
    Over {
        target: Target,
        by: By,
        lo: f64,
        hi: f64,
        curve: Curve,
    },
}

/// A number an output reads: fixed, keys over life, or a number attr.
#[derive(Clone, Debug, PartialEq)]
pub enum OutNum {
    C(f64),
    Curve(Curve),
    Attr(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    Circle,
    Rect,
    Sprite {
        image: String,
        region: Option<String>,
        clip: Option<Clip>,
        facing: bool,
    },
    Line {
        width: Option<OutNum>,
        stretch: f64,
    },
    /// A ribbon through where the particle was over the last `length`
    /// seconds, sampled from its formula at `points` earlier ages; `width`
    /// at the head (its size by default) narrowing to `taper` times that at
    /// the tail, fading out along it when `fade`.
    Trail {
        length: f64,
        points: usize,
        width: Option<OutNum>,
        taper: f64,
        fade: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub look: Look,
    pub blend: Option<String>,
    pub alpha: Option<OutNum>,
    pub size: Option<OutNum>,
}

/// An `on-death` events block: when a particle dies, system `name` plays
/// where it died, as a `{particles ...}` command with `with`, `burst` and
/// `rate` would, spawning until `until` seconds in (0 by default: only
/// what goes off at the start). Its seed is the dead particle's.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub tag: u64,
    pub name: String,
    pub with: Option<Map<String, Value>>,
    pub burst: Option<Value>,
    pub rate: Option<Value>,
    pub until: f64,
}

/// A frame clip (src/prelude/70-sprite.ys): regions and their timing.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub frames: Vec<String>,
    pub fps: f64,
    pub durations: Option<Vec<f64>>,
    pub looping: bool,
}

impl Clip {
    /// The frame showing `t` seconds in, as `anim-index` works it out.
    pub fn index(&self, t: f64) -> usize {
        let n = self.frames.len();
        if n == 0 {
            return 0;
        }
        let i = match &self.durations {
            Some(ds) => {
                let total: f64 = ds.iter().sum();
                if total <= 0.0 {
                    0
                } else {
                    let t = if self.looping {
                        t - libm::floor(t / total) * total
                    } else {
                        t
                    };
                    let mut acc = 0.0;
                    let mut i = 0;
                    for d in ds {
                        acc += d;
                        if t >= acc {
                            i += 1;
                        }
                    }
                    i
                }
            }
            None => {
                let f = libm::floor(t * self.fps).max(0.0) as usize;
                if self.looping { f % n } else { f }
            }
        };
        i.min(n - 1)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub name: String,
    pub kind: Kind,
    /// Where its numbers start in a particle's attribute slots.
    pub slot: usize,
    pub start: [f64; 4],
}

/// A system ready to evaluate. Blocks carry a tag (their name hashed with
/// how many blocks of that name came before), so adding or turning off one
/// block doesn't change the random numbers of the others.
#[derive(Clone, Debug, PartialEq)]
pub struct Sys {
    pub capacity: Option<usize>,
    pub local: bool,
    pub spawn: Vec<(u64, Spawn)>,
    pub for_secs: Option<f64>,
    pub init: Vec<(u64, Init)>,
    pub gravity: [f64; 2],
    pub drag: Vec<(u64, V)>,
    pub update: Vec<(u64, Update)>,
    /// (attr slot, the value where the particle dies)
    pub kill: Vec<(usize, f64)>,
    pub outputs: Vec<Output>,
    pub events: Vec<Event>,
    pub attrs: Vec<Attr>,
    pub slots: usize,
    /// No particle lives longer than this (seconds): the spawn window.
    pub max_life: f64,
}

impl Sys {
    /// Has it a `trail` output (whose particles carry where they were)?
    pub fn has_trail(&self) -> bool {
        self.outputs
            .iter()
            .any(|o| matches!(o.look, Look::Trail { .. }))
    }

    /// Seconds from its start until nothing of it is left, with spawning
    /// stopped at `until`: the last spawn plus the longest life. Infinite
    /// while a rate runs for ever.
    pub fn span(&self, until: f64) -> f64 {
        let mut last: f64 = 0.0;
        for (_, sp) in &self.spawn {
            match sp {
                Spawn::Rate(r) => {
                    if r.hi() > 0.0 {
                        last = last.max(self.for_secs.unwrap_or(f64::INFINITY).min(until));
                    }
                }
                Spawn::Burst {
                    at, repeat, every, ..
                } => {
                    last = last.max((at + repeat.saturating_sub(1) as f64 * every).min(until));
                }
            }
        }
        last + self.max_life
    }
}

/// Every particle lives this long when the system has no `life` block.
pub const DEFAULT_LIFE: f64 = 1.0;

fn num(v: &Value, what: &str) -> R<f64> {
    v.as_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{what} should be a number, got {v}"))
}

fn val(v: &Value, what: &str) -> R<V> {
    match v {
        Value::Array(a) if a.len() == 2 => Ok(V::R(num(&a[0], what)?, num(&a[1], what)?)),
        _ => Ok(V::C(num(v, what)?)),
    }
}

fn pair(v: &Value, what: &str) -> R<[f64; 2]> {
    match v.as_array().map(Vec::as_slice) {
        Some([x, y]) => Ok([num(x, what)?, num(y, what)?]),
        _ => Err(format!("{what} should be [x y], got {v}")),
    }
}

fn col(v: &Value, what: &str) -> R<[f64; 4]> {
    color(v).ok_or_else(|| format!("{what}: not a colour: {v}"))
}

fn col_val(v: &Value, what: &str) -> R<Col> {
    if let Some(c) = color(v) {
        return Ok(Col::C(c));
    }
    match v.as_array().map(Vec::as_slice) {
        Some([a, b]) => Ok(Col::R(col(a, what)?, col(b, what)?)),
        _ => Err(format!("{what}: not a colour: {v}")),
    }
}

fn ease(v: Option<&Value>) -> R<Ease> {
    match v {
        None | Some(Value::Null) => Ok(Ease::Linear),
        Some(e) => e
            .as_str()
            .and_then(Ease::named)
            .ok_or_else(|| format!("unknown ease {e}")),
    }
}

/// One value of a curve, as 4 numbers.
fn slot_val(v: &Value, kind: Kind, what: &str) -> R<[f64; 4]> {
    match kind {
        Kind::Num => Ok([num(v, what)?, 0.0, 0.0, 0.0]),
        Kind::Vec => {
            let [x, y] = pair(v, what)?;
            Ok([x, y, 0.0, 0.0])
        }
        Kind::Color => col(v, what),
    }
}

fn curve(v: &Value, kind: Kind, keys_ok: bool, what: &str) -> R<Curve> {
    let stops = |list: &[Value], e: Ease| -> R<Curve> {
        if list.is_empty() {
            return Err(format!("{what}: stops should not be empty"));
        }
        Ok(Curve::Stops(
            list.iter()
                .map(|s| slot_val(s, kind, what))
                .collect::<R<_>>()?,
            e,
        ))
    };
    match v {
        Value::Array(a) if keys_ok && !a.is_empty() && a.iter().all(Value::is_object) => {
            let mut ks = a
                .iter()
                .map(|k| {
                    Ok((
                        num(k.get("t").unwrap_or(&Value::Null), what)?,
                        slot_val(k.get("v").unwrap_or(&Value::Null), kind, what)?,
                        ease(k.get("ease"))?,
                    ))
                })
                .collect::<R<Vec<_>>>()?;
            ks.sort_by(|a, b| a.0.total_cmp(&b.0));
            Ok(Curve::Keys(ks))
        }
        Value::Array(a) => stops(a, Ease::Linear),
        Value::Object(m) => match m.get("stops") {
            Some(Value::Array(a)) => stops(a, ease(m.get("ease"))?),
            _ => Err(format!("{what} needs stops")),
        },
        _ => Err(format!("{what} should be a list of stops")),
    }
}

/// The blocks of a stage that are on, as (name, argument).
fn blocks<'a>(sys: &'a Map<String, Value>, stage: &str) -> R<Vec<(&'a str, &'a Value)>> {
    let Some(list) = sys.get(stage).filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let Some(list) = list.as_array() else {
        return Err(format!("{stage} should be a list of blocks"));
    };
    let mut out = Vec::new();
    for b in list {
        let Some(m) = b.as_object() else {
            return Err(format!("{stage}: a block should be a map, got {b}"));
        };
        if m.get("off") == Some(&Value::Bool(true)) {
            continue;
        }
        let mut names = m.iter().filter(|(k, _)| *k != "off");
        let Some((name, arg)) = names.next() else {
            continue;
        };
        if names.next().is_some() {
            return Err(format!("{stage}: a block should have one name"));
        }
        out.push((name.as_str(), arg));
    }
    Ok(out)
}

/// Tags blocks by name and occurrence (see `Sys`).
#[derive(Default)]
struct Tags(std::collections::HashMap<String, u64>);

impl Tags {
    fn tag(&mut self, stage: &str, name: &str) -> u64 {
        let key = format!("{stage}/{name}");
        let n = self.0.entry(key.clone()).or_insert(0);
        *n += 1;
        crate::math::hash(name_hash(&key), *n - 1)
    }
}

/// The target of `<x>-over-life` or `<x>-over`, and whether it is over life.
fn over_name(name: &str) -> Option<(&str, bool)> {
    if let Some(t) = name.strip_suffix("-over-life").filter(|t| !t.is_empty()) {
        return Some((t, true));
    }
    name.strip_suffix("-over")
        .filter(|t| !t.is_empty())
        .map(|t| (t, false))
}

impl Sys {
    /// Read a system in the stage form, `$params` already filled in.
    pub fn from_json(v: &Value) -> R<Sys> {
        let Some(sys) = v.as_object() else {
            return Err("a particle system should be a map of stages".into());
        };
        let mut tags = Tags::default();
        let capacity = match sys.get("capacity").filter(|c| !c.is_null()) {
            None => None,
            Some(c) => Some(
                c.as_u64()
                    .filter(|&c| c > 0)
                    .ok_or_else(|| format!("capacity should be a whole number above 0, got {c}"))?
                    as usize,
            ),
        };
        let local = match sys.get("space").and_then(Value::as_str) {
            None | Some("world") => false,
            Some("local") => true,
            Some(s) => return Err(format!("space should be world or local, got {s}")),
        };
        // Custom attributes, in name order (a JSON map's order).
        let mut attrs = Vec::new();
        let mut slots = 0;
        if let Some(m) = sys.get("attrs").and_then(Value::as_object) {
            for (name, start) in m {
                let (kind, s) = if let Some(x) = start.as_f64() {
                    (Kind::Num, [x, 0.0, 0.0, 0.0])
                } else if let Ok([x, y]) = pair(start, name) {
                    (Kind::Vec, [x, y, 0.0, 0.0])
                } else {
                    (Kind::Color, col(start, &format!("attr {name}"))?)
                };
                attrs.push(Attr {
                    name: name.clone(),
                    kind,
                    slot: slots,
                    start: s,
                });
                slots += kind.width();
            }
        }
        let attr = |name: &str| attrs.iter().find(|a| a.name == name);

        let mut spawn = Vec::new();
        let mut for_secs = None;
        for (name, arg) in blocks(sys, "spawn")? {
            let tag = tags.tag("spawn", name);
            match name {
                "rate" => spawn.push((tag, Spawn::Rate(val(arg, "rate")?))),
                "for" => for_secs = Some(num(arg, "for")?),
                "burst" => {
                    let b = match arg {
                        Value::Object(m) => {
                            let g = |k: &str| m.get(k).filter(|v| !v.is_null());
                            Spawn::Burst {
                                count: val(g("count").unwrap_or(&Value::Null), "burst count")?,
                                at: g("at")
                                    .map(|v| num(v, "burst at"))
                                    .transpose()?
                                    .unwrap_or(0.0),
                                repeat: g("repeat")
                                    .map(|v| {
                                        v.as_u64().filter(|&r| r >= 1).ok_or(
                                            "burst repeat should be a whole number, 1 or more",
                                        )
                                    })
                                    .transpose()?
                                    .unwrap_or(1),
                                every: g("every")
                                    .map(|v| num(v, "burst every"))
                                    .transpose()?
                                    .unwrap_or(0.0),
                            }
                        }
                        _ => Spawn::Burst {
                            count: val(arg, "burst")?,
                            at: 0.0,
                            repeat: 1,
                            every: 0.0,
                        },
                    };
                    spawn.push((tag, b));
                }
                _ => return Err(format!("spawn has no block {name}")),
            }
        }

        let mut init = Vec::new();
        let mut max_life = None::<f64>;
        for (name, arg) in blocks(sys, "init")? {
            let tag = tags.tag("init", name);
            let b = match name {
                "position" => {
                    let Some(m) = arg.as_object() else {
                        return Err("position takes point, box, circle, ring or line".into());
                    };
                    let p = if let Some(v) = m.get("point") {
                        let [x, y] = pair(v, "point")?;
                        Pos::Point(x, y)
                    } else if let Some(v) = m.get("box") {
                        let [w, h] = pair(v, "box")?;
                        Pos::Box(w, h)
                    } else if let Some(v) = m.get("circle") {
                        Pos::Circle(val(v, "circle")?)
                    } else if let Some(v) = m.get("ring") {
                        Pos::Ring(val(v, "ring")?)
                    } else if let Some(v) = m.get("line") {
                        match v.as_array().map(Vec::as_slice) {
                            Some([a, b, c, d]) => Pos::Line([
                                num(a, "line")?,
                                num(b, "line")?,
                                num(c, "line")?,
                                num(d, "line")?,
                            ]),
                            _ => return Err("line should be [x1 y1 x2 y2]".into()),
                        }
                    } else {
                        return Err("position takes point, box, circle, ring or line".into());
                    };
                    Init::Position(p)
                }
                "velocity" => {
                    let Some(m) = arg.as_object() else {
                        return Err("velocity should be a map".into());
                    };
                    let g = |k: &str| m.get(k).filter(|v| !v.is_null());
                    if let Some(r) = g("radial") {
                        Init::Radial(val(r, "radial")?)
                    } else {
                        let angle = g("angle").map(|a| val(a, "angle")).transpose()?;
                        // No angle: every way. An angle: straight that way
                        // unless a spread widens it.
                        let spread = match (g("spread"), angle) {
                            (Some(s), _) => val(s, "spread")?,
                            (None, Some(_)) => V::C(0.0),
                            (None, None) => V::C(std::f64::consts::TAU),
                        };
                        Init::Velocity {
                            angle: angle.unwrap_or(V::C(-std::f64::consts::FRAC_PI_2)),
                            spread,
                            speed: val(g("speed").unwrap_or(&Value::Null), "speed")?,
                        }
                    }
                }
                "life" => {
                    let l = val(arg, "life")?;
                    max_life = Some(max_life.unwrap_or(0.0).max(l.hi()));
                    Init::Life(l)
                }
                "size" => Init::Size(val(arg, "size")?),
                "color" => Init::Color(col_val(arg, "color")?),
                "rotation" => Init::Rotation(val(arg, "rotation")?),
                "spin" => Init::Spin(val(arg, "spin")?),
                "set" => {
                    let Some(m) = arg.as_object() else {
                        return Err("set should map attrs to values".into());
                    };
                    let mut out = Vec::new();
                    for (k, v) in m {
                        let Some(a) = attr(k) else {
                            return Err(format!("set: {k} is not in attrs"));
                        };
                        let i = match a.kind {
                            Kind::Num => AttrInit::Num(val(v, k)?),
                            Kind::Vec => {
                                let [x, y] = pair(v, k)?;
                                AttrInit::Vec(x, y)
                            }
                            Kind::Color => AttrInit::Color(col_val(v, k)?),
                        };
                        out.push((attrs.iter().position(|x| x.name == *k).unwrap(), i));
                    }
                    Init::Set(out)
                }
                _ => return Err(format!("init has no block {name}")),
            };
            init.push((tag, b));
        }

        let mut gravity = [0.0, 0.0];
        let mut drag = Vec::new();
        let mut update = Vec::new();
        let mut kill = Vec::new();
        for (name, arg) in blocks(sys, "update")? {
            let tag = tags.tag("update", name);
            match name {
                "gravity" => {
                    let [x, y] = if let Some(g) = arg.as_f64() {
                        [0.0, g]
                    } else {
                        pair(arg, "gravity")?
                    };
                    gravity = [gravity[0] + x, gravity[1] + y];
                }
                "force" => {
                    let [x, y] = pair(arg, "force")?;
                    gravity = [gravity[0] + x, gravity[1] + y];
                }
                "drag" => drag.push((tag, val(arg, "drag")?)),
                "orbit" => {
                    let sp = arg.as_object().and_then(|m| m.get("speed")).unwrap_or(arg);
                    update.push((tag, Update::Orbit(val(sp, "orbit speed")?)));
                }
                "noise" => {
                    let m = arg
                        .as_object()
                        .ok_or("noise should be a map with strength and freq")?;
                    let strength =
                        num(m.get("strength").unwrap_or(&Value::Null), "noise strength")?;
                    let freq = m
                        .get("freq")
                        .map(|f| num(f, "noise freq"))
                        .transpose()?
                        .unwrap_or(1.0);
                    update.push((tag, Update::Noise { strength, freq }));
                }
                "rate-of" => {
                    let m = arg
                        .as_object()
                        .ok_or("rate-of should map attrs to a change a second")?;
                    let mut out = Vec::new();
                    for (k, v) in m {
                        let Some(i) = attrs.iter().position(|a| a.name == *k) else {
                            return Err(format!("rate-of: {k} is not in attrs"));
                        };
                        let r = match attrs[i].kind {
                            Kind::Num => [num(v, k)?, 0.0],
                            Kind::Vec => pair(v, k)?,
                            Kind::Color => return Err(format!("rate-of: {k} is a colour")),
                        };
                        out.push((i, r));
                    }
                    update.push((tag, Update::RateOf(out)));
                }
                "kill" => {
                    let m = arg
                        .as_object()
                        .ok_or("kill should map an attr to a value")?;
                    for (k, v) in m {
                        let Some(a) = attr(k).filter(|a| a.kind == Kind::Num) else {
                            return Err(format!("kill: {k} is not a number attr"));
                        };
                        kill.push((a.slot, num(v, k)?));
                    }
                }
                _ => {
                    let Some((target, life)) = over_name(name) else {
                        return Err(format!("update has no block {name}"));
                    };
                    let (target, kind) = match target {
                        "size" => (Target::Size, Kind::Num),
                        "color" => (Target::Color, Kind::Color),
                        "alpha" => (Target::Alpha, Kind::Num),
                        "rot" => (Target::Rot, Kind::Num),
                        t => match attrs.iter().position(|a| a.name == t) {
                            Some(i) => (Target::Attr(i), attrs[i].kind),
                            None => {
                                return Err(format!(
                                    "{name}: {t} is not size, color, alpha, rot or an attr"
                                ));
                            }
                        },
                    };
                    let (by, lo, hi, curve) = if life {
                        (By::LifeShare, 0.0, 1.0, curve(arg, kind, true, name)?)
                    } else {
                        let m = arg
                            .as_object()
                            .ok_or_else(|| format!("{name} should be a map with by and stops"))?;
                        let by = match m.get("by").and_then(Value::as_str) {
                            Some("age") => By::Age,
                            Some("life") => By::Life,
                            Some("size") => By::Size,
                            Some("speed") => By::Speed,
                            Some(a) => {
                                match attrs.iter().find(|x| x.name == a && x.kind == Kind::Num) {
                                    Some(x) => By::Attr(x.slot),
                                    None => {
                                        return Err(format!(
                                            "{name}: by {a} is not age, life, size, speed or a number attr"
                                        ));
                                    }
                                }
                            }
                            None => return Err(format!("{name} needs by")),
                        };
                        let [lo, hi] = match m.get("range") {
                            Some(r) => pair(r, "range")?,
                            None => [0.0, 1.0],
                        };
                        let mut stops = m.clone();
                        stops.remove("by");
                        stops.remove("range");
                        (by, lo, hi, curve(&Value::Object(stops), kind, false, name)?)
                    };
                    update.push((
                        tag,
                        Update::Over {
                            target,
                            by,
                            lo,
                            hi,
                            curve,
                        },
                    ));
                }
            }
        }

        let out_num = |v: &Value, what: &str| -> R<OutNum> {
            if let Some(x) = v.as_f64() {
                return Ok(OutNum::C(x));
            }
            if let Some(s) = v.as_str() {
                return match attrs.iter().find(|a| a.name == s && a.kind == Kind::Num) {
                    Some(a) => Ok(OutNum::Attr(a.slot)),
                    None => Err(format!("{what} {s} is not a number attr")),
                };
            }
            Ok(OutNum::Curve(curve(v, Kind::Num, true, what)?))
        };
        let mut outputs = Vec::new();
        for (name, arg) in blocks(sys, "output")? {
            let m = arg.as_object();
            let g = |k: &str| m.and_then(|m| m.get(k)).filter(|v| !v.is_null());
            let look = match name {
                "shape" => match g("kind")
                    .or(m.is_none().then_some(arg))
                    .and_then(Value::as_str)
                    .unwrap_or("circle")
                {
                    "circle" => Look::Circle,
                    "rect" => Look::Rect,
                    k => return Err(format!("shape should be circle or rect, got {k}")),
                },
                "sprite" => {
                    let image = g("image")
                        .or(m.is_none().then_some(arg))
                        .and_then(Value::as_str)
                        .ok_or("sprite needs an image")?
                        .to_string();
                    let clip = g("clip").map(|c| Clip {
                        frames: c
                            .get("frames")
                            .and_then(Value::as_array)
                            .map(|f| {
                                f.iter()
                                    .filter_map(|x| x.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        fps: c.get("fps").and_then(Value::as_f64).unwrap_or(10.0),
                        durations: c
                            .get("durations")
                            .and_then(Value::as_array)
                            .map(|d| d.iter().filter_map(Value::as_f64).collect()),
                        looping: c.get("loop").and_then(Value::as_bool).unwrap_or(true),
                    });
                    if g("anim").is_some() && clip.is_none() {
                        return Err(format!(
                            "sprite anim {} is not a frame clip in animations/",
                            g("anim").unwrap()
                        ));
                    }
                    Look::Sprite {
                        image,
                        region: g("region").and_then(Value::as_str).map(String::from),
                        clip,
                        facing: g("facing").and_then(Value::as_str) == Some("velocity"),
                    }
                }
                "line" => Look::Line {
                    width: g("width").map(|w| out_num(w, "line width")).transpose()?,
                    stretch: g("stretch")
                        .map(|s| num(s, "line stretch"))
                        .transpose()?
                        .unwrap_or(0.05),
                },
                "trail" => {
                    let points = match g("points") {
                        None => 8,
                        Some(p) => p.as_u64().filter(|p| (2..=64).contains(p)).ok_or_else(|| {
                            format!("trail points should be a whole number from 2 to 64, got {p}")
                        })? as usize,
                    };
                    let length = g("length")
                        .map(|l| num(l, "trail length"))
                        .transpose()?
                        .unwrap_or(0.2);
                    if !(length > 0.0) {
                        return Err(format!(
                            "trail length should be above 0 (seconds), got {length}"
                        ));
                    }
                    Look::Trail {
                        length,
                        points,
                        width: g("width").map(|w| out_num(w, "trail width")).transpose()?,
                        taper: g("taper")
                            .map(|t| num(t, "trail taper"))
                            .transpose()?
                            .unwrap_or(0.0),
                        fade: g("fade")
                            .map(|f| {
                                f.as_bool().ok_or_else(|| {
                                    format!("trail fade should be true or false, got {f}")
                                })
                            })
                            .transpose()?
                            .unwrap_or(true),
                    }
                }
                _ => return Err(format!("output has no block {name}")),
            };
            outputs.push(Output {
                look,
                blend: g("blend").and_then(Value::as_str).map(String::from),
                alpha: g("alpha").map(|a| out_num(a, "alpha")).transpose()?,
                size: g("size").map(|s| out_num(s, "size")).transpose()?,
            });
        }
        let mut events = Vec::new();
        for (name, arg) in blocks(sys, "events")? {
            if name != "on-death" {
                return Err(format!("events has no block {name}"));
            }
            let tag = tags.tag("events", name);
            let m = arg
                .as_object()
                .ok_or("on-death should be a map with particles")?;
            let g = |k: &str| m.get(k).filter(|v| !v.is_null());
            let until = g("for")
                .map(|f| num(f, "on-death for"))
                .transpose()?
                .unwrap_or(0.0);
            events.push(Event {
                tag,
                name: g("particles")
                    .and_then(Value::as_str)
                    .ok_or("on-death needs particles, a system's name")?
                    .to_string(),
                with: g("with").and_then(Value::as_object).cloned(),
                burst: g("burst").cloned(),
                rate: g("rate").cloned(),
                until,
            });
        }
        Ok(Sys {
            capacity,
            local,
            spawn,
            for_secs,
            init,
            gravity,
            drag,
            update,
            kill,
            outputs,
            events,
            attrs,
            slots,
            max_life: max_life.unwrap_or(DEFAULT_LIFE),
        })
    }
}

/// A copy of `v` with every `$name` string replaced by its param's value:
/// from `with` (what an effect passes), else the system's own default.
pub fn fill_params(
    v: &Value,
    with: Option<&Map<String, Value>>,
    params: &Map<String, Value>,
) -> R<Value> {
    Ok(match v {
        Value::String(s) if s.len() > 1 && s.starts_with('$') => {
            let name = &s[1..];
            if let Some(x) = with.and_then(|w| w.get(name)) {
                x.clone()
            } else {
                match params.get(name) {
                    Some(Value::Object(p)) => p.get("value").cloned().unwrap_or(Value::Null),
                    Some(x) => x.clone(),
                    None => return Err(format!("${name} is not a param")),
                }
            }
        }
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|x| fill_params(x, with, params))
                .collect::<R<_>>()?,
        ),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| Ok((k.clone(), fill_params(x, with, params)?)))
                .collect::<R<_>>()?,
        ),
        _ => v.clone(),
    })
}
