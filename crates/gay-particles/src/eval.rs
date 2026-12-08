//! Every live particle of one instance, worked out from the system, the
//! instance (seed, position, transform, the emitter's path) and the
//! instance's age. Nothing is kept between frames.

use crate::math::{hash, hash3, noise, unit};
use crate::system::{AttrInit, By, Init, Look, OutNum, Pos, Spawn, Sys, Target, Update, V};

/// One drawing of a particle system: where, when and which.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    /// Seconds since the instance started.
    pub t: f64,
    pub seed: u64,
    /// Where the emitter is now (z: 3D systems only).
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// The emitter's turn (radians) and size, fixed when it started.
    pub rot: f64,
    pub scale: f64,
    /// Where a world-space emitter was: `[t x y]` samples in instance time,
    /// oldest first. Between samples it moved in a straight line; after the
    /// last it moved straight to (x, y) at t. Empty: it never moved.
    pub path: Vec<[f64; 3]>,
    /// A 3D emitter's z at each `path` sample (empty in 2D: z stays `z`).
    pub path_z: Vec<f64>,
    /// No particle spawns after this instance time (an effect that was
    /// stopped, or a cue that streams `for` a while); infinity: no limit.
    pub until: f64,
}

impl Default for Instance {
    fn default() -> Self {
        Instance { t: 0.0, seed: 0, x: 0.0, y: 0.0, z: 0.0, rot: 0.0, scale: 1.0, path: Vec::new(), path_z: Vec::new(), until: f64::INFINITY }
    }
}

impl Instance {
    /// Where the emitter was at instance time `s`.
    pub fn at(&self, s: f64) -> [f64; 2] {
        let p = &self.path;
        let Some(first) = p.first() else { return [self.x, self.y] };
        if s <= first[0] {
            return [first[1], first[2]];
        }
        let now = [self.t, self.x, self.y];
        let mut prev = *first;
        for q in p.iter().skip(1).chain(std::iter::once(&now)) {
            if s <= q[0] {
                let span = q[0] - prev[0];
                let k = if span <= 0.0 { 1.0 } else { (s - prev[0]) / span };
                return [prev[1] + (q[1] - prev[1]) * k, prev[2] + (q[2] - prev[2]) * k];
            }
            prev = *q;
        }
        [self.x, self.y]
    }

    /// Where the emitter was at instance time `s`, with z (3D systems).
    pub fn at3(&self, s: f64) -> [f64; 3] {
        let [x, y] = self.at(s);
        if self.path.is_empty() || self.path_z.len() != self.path.len() {
            return [x, y, self.z];
        }
        // z moves between the same samples as x and y.
        let p = &self.path;
        if s <= p[0][0] {
            return [x, y, self.path_z[0]];
        }
        let mut prev = (p[0][0], self.path_z[0]);
        for (q, &qz) in p.iter().zip(&self.path_z).skip(1).map(|(q, z)| (q[0], z)).chain(std::iter::once((self.t, &self.z))) {
            if s <= q {
                let span = q - prev.0;
                let k = if span <= 0.0 { 1.0 } else { (s - prev.0) / span };
                return [x, y, prev.1 + (qz - prev.1) * k];
            }
            prev = (q, qz);
        }
        [x, y, self.z]
    }
}

/// One particle as it is drawn: world position, velocity, size, colour
/// (sRGB, alpha folded in), turn and its custom attributes.
#[derive(Clone, Debug, PartialEq)]
pub struct Particle {
    pub x: f64,
    pub y: f64,
    /// 0 in a 2D system.
    pub z: f64,
    pub vx: f64,
    pub vy: f64,
    pub vz: f64,
    pub size: f64,
    pub rot: f64,
    pub color: [f64; 4],
    pub age: f64,
    pub life: f64,
    pub attrs: Vec<f64>,
    /// Where it was before, head first, one list per `trail` output (empty
    /// when the system has none): its formula at earlier ages, back to its
    /// birth at most.
    pub trails: Vec<Vec<[f64; 3]>>,
}

/// More would-be particles than this in one spawn block's window are not
/// looked at (the oldest go): a guard against a rate of millions.
pub const MAX_WINDOW: u64 = 200_000;

// Field tags: which random number of a block a pick is.
pub const F_A: u64 = 1;
pub const F_B: u64 = 2;
pub const F_C: u64 = 3;
pub const F_COUNT: u64 = 4;
const F_RATE: u64 = 5;
pub const F_QUALITY: u64 = 6;
pub const F_X: u64 = 7;
pub const F_Y: u64 = 8;
pub const F_Z: u64 = 9;

/// A would-be particle: when it spawned and who it is.
#[derive(Clone, Copy)]
struct Born {
    s: f64,
    block: usize,
    n: u64,
    key: u64,
}

/// A run of would-be particles of one spawn block, in spawn order: particle
/// `j` (of `count`) is `hash(base, first + j)`, spawned at `s0` (a burst) or
/// at `(first + j) / rate` (a rate). The CPU expands these into particles;
/// the GPU (crate::gpu) draws one instance per particle of a run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub block: usize,
    pub base: u64,
    pub first: u64,
    pub count: u64,
    /// Particles a second (a rate), or 0 (a burst: all at `s0`).
    pub rate: f64,
    pub s0: f64,
    /// A burst's index, for spawn order (`Born::n`).
    pub k: u64,
}

impl Run {
    /// When particle `j` of the run spawned.
    pub fn s(&self, j: u64) -> f64 {
        if self.rate > 0.0 { (self.first + j) as f64 / self.rate } else { self.s0 }
    }
}

/// The runs of particles spawned in (t - max_life, t], block by block.
pub fn runs(sys: &Sys, inst: &Instance) -> Vec<Run> {
    runs_since(sys, inst, inst.t - sys.max_life)
}

/// The runs of particles spawned in (from, t].
fn runs_since(sys: &Sys, inst: &Instance, from: f64) -> Vec<Run> {
    let t = inst.t;
    let mut out = Vec::new();
    if !(t >= 0.0) {
        return out;
    }
    for (b, (tag, sp)) in sys.spawn.iter().enumerate() {
        let bkey = hash(inst.seed, *tag);
        match sp {
            Spawn::Rate(r) => {
                let rate = r.pick(unit(hash(bkey, F_RATE)));
                if !(rate > 0.0) {
                    continue;
                }
                // Particle i spawns at i / rate, while the rate runs.
                let mut end = t.min(inst.until);
                if let Some(f) = sys.for_secs {
                    end = end.min(f);
                }
                // Past 2^53 a particle index is no longer exact in f64, and an
                // index near i64::MAX would overflow the steps below (a rate
                // of 1e44, found by fuzzing).
                const TOP: f64 = 9_007_199_254_740_992.0;
                let mut hi = libm::floor(end * rate).clamp(-1.0, TOP) as i64;
                let mut lo = (libm::floor(from * rate).min(TOP) as i64).max(0).max(hi - MAX_WINDOW as i64);
                // Every bound is monotone in s, so only the ends can fall outside.
                let live = |i: i64| {
                    let s = i as f64 / rate;
                    s <= t && s > from && s <= inst.until && sys.for_secs.is_none_or(|f| s < f)
                };
                while lo <= hi && !live(lo) {
                    lo += 1;
                }
                while hi >= lo && !live(hi) {
                    hi -= 1;
                }
                if lo <= hi {
                    out.push(Run { block: b, base: bkey, first: lo as u64, count: (hi - lo + 1) as u64, rate, s0: 0.0, k: 0 });
                }
            }
            Spawn::Burst { count, at, repeat, every } => {
                // Burst k (of repeat) goes off at at + k * every.
                let (k_lo, k_hi) = if *every > 0.0 {
                    let lo = libm::floor((from - at) / every).max(0.0) as u64;
                    let hi = if t < *at { 0 } else { (libm::floor((t - at) / every) as u64).saturating_add(1).min(*repeat) };
                    (lo, hi)
                } else {
                    (0, *repeat)
                };
                for k in k_lo..k_hi {
                    let s = at + k as f64 * every;
                    if !(s <= t && s > from && s <= inst.until) {
                        continue;
                    }
                    let kkey = hash(bkey, k);
                    let n = count_of(*count, unit(hash(kkey, F_COUNT))).min(MAX_WINDOW);
                    if n > 0 {
                        out.push(Run { block: b, base: kkey, first: 0, count: n, rate: 0.0, s0: s, k });
                    }
                }
            }
        }
    }
    out
}

/// The particles spawned in (from, t], in spawn order.
fn schedule(sys: &Sys, inst: &Instance, from: f64) -> Vec<Born> {
    let mut out = Vec::new();
    for r in runs_since(sys, inst, from) {
        for j in 0..r.count {
            let i = r.first + j;
            out.push(Born { s: r.s(j), block: r.block, n: (r.k << 32) | i, key: hash(r.base, i) });
        }
    }
    if sys.spawn.len() > 1 {
        out.sort_by(|a, b| a.s.total_cmp(&b.s).then(a.block.cmp(&b.block)).then(a.n.cmp(&b.n)));
    }
    out
}

/// A burst count from a number or range: whole particles, every count in a
/// range about as likely.
fn count_of(v: V, u: f64) -> u64 {
    let n = match v {
        V::C(c) => libm::floor(c),
        V::R(lo, hi) => {
            let (lo, hi) = (lo.min(hi), lo.max(hi));
            libm::floor(lo + (libm::floor(hi) - lo + 1.0) * u).min(libm::floor(hi))
        }
    };
    if n > 0.0 { n as u64 } else { 0 }
}

fn rotate([x, y]: [f64; 2], a: f64) -> [f64; 2] {
    if a == 0.0 {
        return [x, y];
    }
    let (s, c) = libm::sincos(a);
    [x * c - y * s, x * s + y * c]
}

/// Turn `v` by `a` radians: in the x y plane, or (3D) about the y axis,
/// as a mesh's yaw turns.
fn turn(v: [f64; 3], a: f64, three: bool) -> [f64; 3] {
    if !three {
        let [x, y] = rotate([v[0], v[1]], a);
        return [x, y, v[2]];
    }
    if a == 0.0 {
        return v;
    }
    let (s, c) = libm::sincos(a);
    [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c]
}

/// A direction picked evenly over the sphere from two unit randoms.
fn sphere_dir(u1: f64, u2: f64) -> [f64; 3] {
    let z = 2.0 * u1 - 1.0;
    let r = libm::sqrt((1.0 - z * z).max(0.0));
    let (s, c) = libm::sincos(u2 * std::f64::consts::TAU);
    [r * c, z, r * s]
}

/// A direction within `half` radians of the unit vector `d`, evenly over
/// that cap of the sphere.
fn cone_dir(d: [f64; 3], half: f64, u1: f64, u2: f64) -> [f64; 3] {
    let half = half.clamp(0.0, std::f64::consts::PI);
    let cos_t = 1.0 - u1 * (1.0 - libm::cos(half));
    let sin_t = libm::sqrt((1.0 - cos_t * cos_t).max(0.0));
    let (s, c) = libm::sincos(u2 * std::f64::consts::TAU);
    // Two axes across d.
    let a = if d[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let e1 = norm3(cross3(d, a));
    let e2 = cross3(d, e1);
    [0, 1, 2].map(|k| d[k] * cos_t + (e1[k] * c + e2[k] * s) * sin_t)
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm3(a: [f64; 3]) -> [f64; 3] {
    let l = libm::sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
    if l > 0.0 { [a[0] / l, a[1] / l, a[2] / l] } else { [0.0; 3] }
}

/// What `init` gave one particle.
struct Start {
    off: [f64; 3],
    vel: [f64; 3],
    life: f64,
    size: f64,
    color: [f64; 4],
    rot: f64,
    spin: f64,
    attrs: Vec<f64>,
}

fn start(sys: &Sys, key: u64) -> Start {
    let mut st = Start {
        off: [0.0; 3],
        vel: [0.0; 3],
        life: crate::system::DEFAULT_LIFE,
        size: 1.0,
        color: [1.0; 4],
        rot: 0.0,
        spin: 0.0,
        attrs: vec![0.0; sys.slots],
    };
    for a in &sys.attrs {
        st.attrs[a.slot..a.slot + a.kind.width()].copy_from_slice(&a.start[..a.kind.width()]);
    }
    let mut radial = Vec::new();
    for (tag, b) in &sys.init {
        let k = hash(key, *tag);
        let u = |f: u64| unit(hash(k, f));
        match b {
            Init::Position(p) => {
                let ground = |[a, b]: [f64; 2]| if sys.three { [a, 0.0, b] } else { [a, b, 0.0] };
                let o: [f64; 3] = match p {
                    Pos::Point(x, y) => [*x, *y, 0.0],
                    Pos::Box(w, h) => [(u(F_A) - 0.5) * w, (u(F_B) - 0.5) * h, 0.0],
                    Pos::Circle(r) => {
                        let (r, a) = (r.pick(u(F_C)) * libm::sqrt(u(F_A)), u(F_B) * std::f64::consts::TAU);
                        {
                            let (s, c) = libm::sincos(a);
                            ground([r * c, r * s])
                        }
                    }
                    Pos::Ring(r) => {
                        let (r, a) = (r.pick(u(F_A)), u(F_B) * std::f64::consts::TAU);
                        {
                            let (s, c) = libm::sincos(a);
                            ground([r * c, r * s])
                        }
                    }
                    Pos::Line([x1, y1, x2, y2]) => {
                        let f = u(F_A);
                        [x1 + (x2 - x1) * f, y1 + (y2 - y1) * f, 0.0]
                    }
                    Pos::Point3(p) => *p,
                    Pos::Box3([w, h, d]) => [(u(F_A) - 0.5) * w, (u(F_B) - 0.5) * h, (u(F_COUNT) - 0.5) * d],
                    Pos::Line3(l) => {
                        let f = u(F_A);
                        [0, 1, 2].map(|k| l[k] + (l[k + 3] - l[k]) * f)
                    }
                    Pos::Sphere(r) => {
                        let d = sphere_dir(u(F_A), u(F_B));
                        let r = r.pick(u(F_C)) * libm::cbrt(u(F_COUNT));
                        d.map(|x| x * r)
                    }
                    Pos::Shell(r) => {
                        let d = sphere_dir(u(F_A), u(F_B));
                        let r = r.pick(u(F_C));
                        d.map(|x| x * r)
                    }
                };
                st.off = [st.off[0] + o[0], st.off[1] + o[1], st.off[2] + o[2]];
            }
            Init::Velocity { angle, spread, speed } => {
                let a = angle.pick(u(F_A)) + (u(F_B) - 0.5) * spread.pick(u(F_COUNT));
                let sp = speed.pick(u(F_C));
                let (s, c) = libm::sincos(a);
                st.vel = [st.vel[0] + c * sp, st.vel[1] + s * sp, st.vel[2]];
            }
            Init::Velocity3 { dir, spread, speed } => {
                let d = cone_dir(norm3(*dir), spread.pick(u(F_COUNT)) / 2.0, u(F_A), u(F_B));
                let sp = speed.pick(u(F_C));
                st.vel = [0, 1, 2].map(|k| st.vel[k] + d[k] * sp);
            }
            // Out from the emitter, once the position is known.
            Init::Radial(sp) => radial.push((sp.pick(u(F_C)), u(F_B), u(F_A))),
            Init::Life(l) => st.life = l.pick(u(F_A)),
            Init::Size(s) => st.size = s.pick(u(F_A)),
            Init::Color(c) => st.color = c.pick(u(F_A)),
            Init::Rotation(r) => st.rot = r.pick(u(F_A)),
            Init::Spin(s) => st.spin = s.pick(u(F_A)),
            Init::Set(sets) => {
                for (i, v) in sets {
                    let a = &sys.attrs[*i];
                    let uu = unit(hash3(k, F_A, *i as u64));
                    let vals = match v {
                        AttrInit::Num(n) => [n.pick(uu), 0.0, 0.0, 0.0],
                        AttrInit::Vec(x, y) => [*x, *y, 0.0, 0.0],
                        AttrInit::Color(c) => c.pick(uu),
                    };
                    st.attrs[a.slot..a.slot + a.kind.width()].copy_from_slice(&vals[..a.kind.width()]);
                }
            }
        }
    }
    for (sp, u, u2) in radial {
        if sys.three {
            let d = libm::sqrt(st.off[0] * st.off[0] + st.off[1] * st.off[1] + st.off[2] * st.off[2]);
            let dir = if d > 1e-9 { st.off.map(|x| x / d) } else { sphere_dir(u2, u) };
            st.vel = [0, 1, 2].map(|k| st.vel[k] + dir[k] * sp);
            continue;
        }
        let d = libm::sqrt(st.off[0] * st.off[0] + st.off[1] * st.off[1]);
        let dir = if d > 1e-9 {
            [st.off[0] / d, st.off[1] / d]
        } else {
            let a = u * std::f64::consts::TAU;
            let (s, c) = libm::sincos(a);
            [c, s]
        };
        st.vel = [st.vel[0] + dir[0] * sp, st.vel[1] + dir[1] * sp, st.vel[2]];
    }
    st
}

/// The age a particle dies at: its life, or sooner where a `kill` attr
/// reaches its value (changing at the summed `rate-of` rate).
fn death(sys: &Sys, st: &Start) -> f64 {
    let mut d = st.life;
    for &(slot, at) in &sys.kill {
        let mut rate = 0.0;
        for (_, u) in &sys.update {
            if let Update::RateOf(rs) = u {
                for (i, r) in rs {
                    if sys.attrs[*i].slot == slot {
                        rate += r[0];
                    }
                }
            }
        }
        let a0 = st.attrs[slot];
        if rate == 0.0 {
            continue;
        }
        let when = (at - a0) / rate;
        d = d.min(when.max(0.0));
    }
    d
}

/// Where a particle born at instance time `s` is anchored: (0 0 0) in a
/// local system, else where the emitter was then.
fn anchor_of(sys: &Sys, inst: &Instance, s: f64) -> [f64; 3] {
    match (sys.local, sys.three) {
        (true, _) => [0.0; 3],
        (false, true) => inst.at3(s),
        (false, false) => {
            let [x, y] = inst.at(s);
            [x, y, 0.0]
        }
    }
}

/// Work out one particle at age `a`. `anchor` is where the emitter was at
/// its birth (world space), or (0, 0) in a local system.
fn particle(sys: &Sys, inst: &Instance, key: u64, st: &Start, a: f64, anchor: [f64; 3]) -> Particle {
    // World-space particles take the emitter's turn at birth; local ones
    // turn with it as they are placed (below).
    let three = sys.three;
    let (turn_in, turn_out) = if sys.local { (0.0, inst.rot) } else { (inst.rot, 0.0) };
    let off = turn(st.off, turn_in, three);
    let v0 = turn(st.vel, turn_in, three);
    let g = [sys.gravity[0], sys.gravity[1], sys.gravity_z];
    let d: f64 = sys.drag.iter().map(|(tag, v)| v.pick(unit(hash3(key, *tag, F_A)))).sum();
    // One solved motion of velocity, gravity + force and drag.
    let (p, v) = if d.abs() < 1e-9 {
        (
            [v0[0] * a + g[0] * a * a / 2.0, v0[1] * a + g[1] * a * a / 2.0, v0[2] * a + g[2] * a * a / 2.0],
            [v0[0] + g[0] * a, v0[1] + g[1] * a, v0[2] + g[2] * a],
        )
    } else {
        let e = libm::exp(-d * a);
        let k = -libm::expm1(-d * a) / d;
        let term = |v0: f64, g: f64| (g / d) * a + (v0 - g / d) * k;
        let vel = |v0: f64, g: f64| g / d + (v0 - g / d) * e;
        ([term(v0[0], g[0]), term(v0[1], g[1]), term(v0[2], g[2])], [vel(v0[0], g[0]), vel(v0[1], g[1]), vel(v0[2], g[2])])
    };
    let mut rel = [off[0] + p[0], off[1] + p[1], off[2] + p[2]];
    let mut size = st.size;
    let mut color = st.color;
    let mut alpha = 1.0;
    let mut rot = st.rot + st.spin * a;
    let mut attrs = st.attrs.clone();
    let speed = if three { libm::sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]) } else { libm::sqrt(v[0] * v[0] + v[1] * v[1]) };
    let life_share = if st.life > 0.0 { a / st.life } else { 1.0 };
    for (tag, u) in &sys.update {
        match u {
            // 3D: about the vertical through the emitter.
            Update::Orbit(sp) => rel = turn(rel, sp.pick(unit(hash3(key, *tag, F_A))) * a, three),
            Update::Noise { strength, freq } => {
                let k = hash(key, *tag);
                let (kx, ky) = (hash(k, F_X), hash(k, F_Y));
                let x = a * freq;
                // Starts at 0, so a particle doesn't jump at birth.
                rel[0] += (noise(kx, x) - noise(kx, 0.0)) * 0.5 * strength;
                rel[1] += (noise(ky, x) - noise(ky, 0.0)) * 0.5 * strength;
                if three {
                    let kz = hash(k, F_Z);
                    rel[2] += (noise(kz, x) - noise(kz, 0.0)) * 0.5 * strength;
                }
            }
            Update::RateOf(rs) => {
                for (i, r) in rs {
                    let at = &sys.attrs[*i];
                    for c in 0..at.kind.width() {
                        attrs[at.slot + c] += r[c] * a;
                    }
                }
            }
            Update::Over { target, by, lo, hi, curve } => {
                let x = match by {
                    By::LifeShare => life_share,
                    By::Age => a,
                    By::Life => st.life,
                    By::Size => size,
                    By::Speed => speed,
                    By::Attr(slot) => attrs[*slot],
                };
                let f = if hi == lo { 0.0 } else { ((x - lo) / (hi - lo)).clamp(0.0, 1.0) };
                let val = curve.at(f);
                match target {
                    Target::Size => size *= val[0],
                    Target::Alpha => alpha *= val[0],
                    Target::Color => color = val,
                    Target::Rot => rot += val[0],
                    Target::Attr(i) => {
                        let at = &sys.attrs[*i];
                        attrs[at.slot..at.slot + at.kind.width()].copy_from_slice(&val[..at.kind.width()]);
                    }
                }
            }
        }
    }
    let s = inst.scale;
    let rel = turn(rel, turn_out, three);
    let v = turn(v, turn_out, three);
    let base = if sys.local { [inst.x, inst.y, if three { inst.z } else { 0.0 }] } else { anchor };
    color[3] *= alpha;
    Particle {
        x: base[0] + rel[0] * s,
        y: base[1] + rel[1] * s,
        z: if three { base[2] + rel[2] * s } else { 0.0 },
        vx: v[0] * s,
        vy: v[1] * s,
        vz: if three { v[2] * s } else { 0.0 },
        size: size * s,
        rot: rot + inst.rot,
        color,
        age: a,
        life: st.life,
        attrs,
        trails: Vec::new(),
    }
}

/// Where a particle was over each `trail` output's length, head first.
fn trails(sys: &Sys, inst: &Instance, key: u64, st: &Start, a: f64, anchor: [f64; 3], head: &Particle) -> Vec<Vec<[f64; 3]>> {
    let mut out = Vec::new();
    for o in &sys.outputs {
        if let Look::Trail { length, points, .. } = o.look {
            let mut pts = vec![[head.x, head.y, head.z]];
            for k in 1..points {
                let back = a - length * k as f64 / (points - 1) as f64;
                let p = particle(sys, inst, key, st, back.max(0.0), anchor);
                pts.push([p.x, p.y, p.z]);
                if back <= 0.0 {
                    break;
                }
            }
            out.push(pts);
        }
    }
    out
}

/// Every particle of `sys` alive at `inst.t`, oldest first, at `quality`
/// (0..1: the share drawn, picked by hash so the rest stay evenly spread).
pub fn particles(sys: &Sys, inst: &Instance, quality: f64) -> Vec<Particle> {
    let q = quality.clamp(0.0, 1.0);
    // Which particles quality keeps doesn't depend on the rest, so without a
    // capacity (which counts every live particle) the rest are never worked out.
    let kept = |b: &Born| q >= 1.0 || unit(hash(b.key, F_QUALITY)) < q;
    let mut born = schedule(sys, inst, inst.t - sys.max_life);
    if sys.capacity.is_none() {
        born.retain(kept);
    }
    let mut live: Vec<(Born, Start, f64)> = Vec::with_capacity(born.len());
    for b in born {
        let st = start(sys, b.key);
        let a = inst.t - b.s;
        if a < death(sys, &st) {
            live.push((b, st, a));
        }
    }
    // capacity: of those alive, only the most recently spawned.
    if let Some(cap) = sys.capacity
        && live.len() > cap
    {
        live.drain(..live.len() - cap);
    }
    let mut out = Vec::with_capacity(live.len());
    for (b, st, a) in live {
        if sys.capacity.is_some() && !kept(&b) {
            continue;
        }
        let anchor = anchor_of(sys, inst, b.s);
        let mut p = particle(sys, inst, b.key, &st, a, anchor);
        if sys.has_trail() {
            p.trails = trails(sys, inst, b.key, &st, a, anchor, &p);
        }
        out.push(p);
    }
    out
}

/// A particle that died: when (instance time), where and who.
#[derive(Clone, Debug, PartialEq)]
pub struct Death {
    pub key: u64,
    pub at: f64,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// The particles of `sys` that died less than `span` seconds before
/// `inst.t`, in spawn order, at `quality` (the ones quality leaves out
/// don't die visibly either). `on-death` events play where these died.
pub fn deaths(sys: &Sys, inst: &Instance, quality: f64, span: f64) -> Vec<Death> {
    let q = quality.clamp(0.0, 1.0);
    let span = if span.is_finite() { span.max(0.0) } else { 0.0 };
    let mut out = Vec::new();
    for b in schedule(sys, inst, inst.t - sys.max_life - span) {
        if !(q >= 1.0 || unit(hash(b.key, F_QUALITY)) < q) {
            continue;
        }
        let st = start(sys, b.key);
        let d = death(sys, &st);
        let at = b.s + d;
        if !(at <= inst.t && inst.t - at < span) {
            continue;
        }
        let anchor = anchor_of(sys, inst, b.s);
        let p = particle(sys, inst, b.key, &st, d, anchor);
        out.push(Death { key: b.key, at, x: p.x, y: p.y, z: p.z });
    }
    out
}

/// Would-be particle `j` of run `r`, worked out as `particles` does (but
/// without `capacity`): None when quality leaves it out or it is dead. The
/// GPU draws instance by instance like this; the cross-check compares them.
pub fn one(sys: &Sys, inst: &Instance, r: &Run, j: u64, quality: f64) -> Option<Particle> {
    let q = quality.clamp(0.0, 1.0);
    let key = hash(r.base, r.first + j);
    if !(q >= 1.0 || unit(hash(key, F_QUALITY)) < q) {
        return None;
    }
    let st = start(sys, key);
    let s = r.s(j);
    let a = inst.t - s;
    if !(a < death(sys, &st)) {
        return None;
    }
    let anchor = anchor_of(sys, inst, s);
    Some(particle(sys, inst, key, &st, a, anchor))
}

/// An output's number for one particle: fixed, keys over its life, or a
/// number attr.
pub fn out_num(n: &OutNum, p: &Particle) -> f64 {
    match n {
        OutNum::C(x) => *x,
        OutNum::Curve(c) => c.at(if p.life > 0.0 { p.age / p.life } else { 1.0 })[0],
        OutNum::Attr(slot) => p.attrs[*slot],
    }
}

/// The region a sprite output shows for a particle.
pub fn region_of<'a>(look: &'a Look, p: &Particle) -> Option<&'a str> {
    match look {
        Look::Sprite { clip: Some(c), .. } if !c.frames.is_empty() => Some(c.frames[c.index(p.age)].as_str()),
        Look::Sprite { region, .. } => region.as_deref(),
        _ => None,
    }
}
