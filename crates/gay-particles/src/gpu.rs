//! Particles on the GPU: a draw of one output block of one instance, encoded
//! as a program of 32-bit words that `particles.wgsl` reads. The renderer
//! puts the program in a uniform buffer and draws one quad instance per
//! would-be particle (`Program::count`); each vertex works its particle out
//! from the program and its instance index, as `eval::particles` does on the
//! CPU. So the CPU's work per frame is the program, a few hundred words,
//! whatever the number of particles.
//!
//! The shader works in f32, so positions and colours can differ from the CPU
//! evaluator by rounding (a small fraction of a pixel for usual effects); the
//! random numbers are the same, since the 64-bit hashes are done exactly.
//! The CPU evaluator stays the reference: it draws what the GPU can't
//! (`plan` says why), and the cross-check test in the engine compares the two.

use crate::eval::{Instance, MAX_WINDOW, Run, runs};
use crate::system::{AttrInit, By, Col, Curve, Init, Look, OutNum, Pos, Sys, Target, Update, V};

/// The shader library (see the top of the file for what it needs).
pub const WGSL: &str = include_str!("particles.wgsl");

/// The most words a program has: the size of the shader's uniform array
/// (`array<vec4<u32>, 512>`, 8 KiB, within WebGL2's 16 KiB).
pub const MAX_WORDS: usize = 2048;
/// Most runs a GPU draw walks per vertex; more (bursts every few
/// milliseconds) are drawn on the CPU.
pub const MAX_RUNS: usize = 64;
/// Custom attribute numbers the shader keeps per particle.
pub const MAX_SLOTS: usize = 16;
/// `radial` velocity blocks the shader keeps.
pub const MAX_RADIAL: usize = 4;
/// Emitter path samples (the prelude keeps 64 at most).
pub const MAX_PATH: usize = 64;

const HEADER: usize = 32;

/// One GPU draw: an output block of an instance.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub words: Vec<u32>,
    /// Instances to draw: every would-be particle, dead or alive (the
    /// shader drops the dead ones).
    pub count: u32,
}

/// The runs of particles a GPU draw of `inst` covers, or why it has to be
/// drawn on the CPU.
pub fn plan(sys: &Sys, inst: &Instance) -> Result<Vec<Run>, String> {
    if sys.has_trail() || !sys.events.is_empty() {
        return Err("trail outputs and on-death events are drawn on the CPU".into());
    }
    let rs = runs(sys, inst);
    let total: u64 = rs.iter().map(|r| r.count).sum();
    if let Some(cap) = sys.capacity
        && total > cap as u64
    {
        // Capacity keeps the newest live ones, which needs them all counted.
        return Err(format!("capacity {cap} may cut {total} particles"));
    }
    if rs.len() > MAX_RUNS {
        return Err(format!(
            "{} runs of particles (GPU draws take {MAX_RUNS})",
            rs.len()
        ));
    }
    if total > MAX_WINDOW * MAX_RUNS as u64 || total > u32::MAX as u64 {
        return Err(format!("{total} particles"));
    }
    if sys.slots > MAX_SLOTS {
        return Err(format!(
            "{} attribute numbers (GPU draws take {MAX_SLOTS})",
            sys.slots
        ));
    }
    if inst.path.len() > MAX_PATH {
        return Err(format!("a path of {} points", inst.path.len()));
    }
    let radial = sys
        .init
        .iter()
        .filter(|(_, b)| matches!(b, Init::Radial(_)))
        .count();
    if radial > MAX_RADIAL {
        return Err(format!("{radial} radial blocks"));
    }
    Ok(rs)
}

/// Whether the draw order of a GPU draw can differ from the CPU's: with
/// several spawn blocks the CPU interleaves their particles by spawn time,
/// the GPU draws them block by block. Only `blend: alpha` shows it.
pub fn order_differs(sys: &Sys) -> bool {
    sys.spawn.len() > 1
}

struct W(Vec<u32>);

impl W {
    fn u(&mut self, x: u32) {
        self.0.push(x);
    }
    fn f(&mut self, x: f64) {
        self.0.push((x as f32).to_bits());
    }
    fn k(&mut self, x: u64) {
        self.0.push(x as u32);
        self.0.push((x >> 32) as u32);
    }
    fn v(&mut self, v: V) {
        let (lo, hi) = match v {
            V::C(c) => (c, c),
            V::R(lo, hi) => (lo, hi),
        };
        self.f(lo);
        self.f(hi);
    }
    fn c4(&mut self, c: [f64; 4]) {
        for x in c {
            self.f(x);
        }
    }
    fn col(&mut self, c: Col) {
        let (a, b) = match c {
            Col::C(c) => (c, c),
            Col::R(a, b) => (a, b),
        };
        self.c4(a);
        self.c4(b);
    }
    /// [length kind n ease data...]
    fn curve(&mut self, c: &Curve) {
        let at = self.0.len();
        self.u(0);
        match c {
            Curve::Stops(s, e) => {
                self.u(0);
                self.u(s.len() as u32);
                self.u(*e as u32);
                for v in s {
                    self.c4(*v);
                }
            }
            Curve::Keys(ks) => {
                self.u(1);
                self.u(ks.len() as u32);
                self.u(0);
                for (t, v, e) in ks {
                    self.f(*t);
                    self.c4(*v);
                    self.u(*e as u32);
                }
            }
        }
        self.0[at] = (self.0.len() - at) as u32;
    }
    fn out_num(&mut self, n: Option<&OutNum>) {
        match n {
            None => self.u(0),
            Some(OutNum::C(x)) => {
                self.u(1);
                self.f(*x);
            }
            Some(OutNum::Curve(c)) => {
                self.u(2);
                self.curve(c);
            }
            Some(OutNum::Attr(s)) => {
                self.u(3);
                self.u(*s as u32);
            }
        }
    }
    fn set(&mut self, h: usize, x: u32) {
        self.0[h] = x;
    }
    fn here(&self) -> u32 {
        self.0.len() as u32
    }
}

/// The program that draws output block `output` of `sys` for `inst` at
/// `quality`, through the group transform `xf` ([a b c d e f]: x' = a x +
/// c y + e). `runs` come from `plan`. `uvs` are the sprite's texture rects
/// (u0 v0 u1 v1): one per frame of its clip, else one; ignored for shapes.
pub fn program(
    sys: &Sys,
    runs: &[Run],
    inst: &Instance,
    quality: f64,
    xf: [f32; 6],
    output: usize,
    uvs: &[[f32; 4]],
) -> Result<Program, String> {
    let o = sys.outputs.get(output).ok_or("no such output")?;
    let mut w = W(vec![0; HEADER]);
    let mut count: u64 = 0;
    // Runs: [start count base first age0 dage]
    w.set(0, runs.len() as u32);
    w.set(1, w.here());
    for r in runs {
        w.u(count as u32);
        w.u(r.count as u32);
        w.k(r.base);
        w.k(r.first);
        w.f(inst.t - r.s(0));
        w.f(if r.rate > 0.0 { 1.0 / r.rate } else { 0.0 });
        count += r.count;
    }
    // Attribute starts.
    let mut starts = vec![0.0; sys.slots];
    for a in &sys.attrs {
        starts[a.slot..a.slot + a.kind.width()].copy_from_slice(&a.start[..a.kind.width()]);
    }
    w.set(12, w.here());
    w.set(13, sys.slots as u32);
    for s in starts {
        w.f(s);
    }
    // Init blocks: [op tag args...]
    w.set(2, w.here());
    w.set(3, sys.init.len() as u32);
    for (tag, b) in &sys.init {
        let op = match b {
            Init::Position(Pos::Point(..)) => 1,
            Init::Position(Pos::Box(..)) => 2,
            Init::Position(Pos::Circle(_)) => 3,
            Init::Position(Pos::Ring(_)) => 4,
            Init::Position(Pos::Line(_)) => 5,
            Init::Velocity { .. } => 6,
            Init::Radial(_) => 7,
            Init::Life(_) => 8,
            Init::Size(_) => 9,
            Init::Color(_) => 10,
            Init::Rotation(_) => 11,
            Init::Spin(_) => 12,
            Init::Set(_) => 13,
        };
        w.u(op);
        w.k(*tag);
        match b {
            Init::Position(Pos::Point(x, y)) | Init::Position(Pos::Box(x, y)) => {
                w.f(*x);
                w.f(*y);
            }
            Init::Position(Pos::Circle(r)) | Init::Position(Pos::Ring(r)) => w.v(*r),
            Init::Position(Pos::Line(l)) => {
                for x in l {
                    w.f(*x);
                }
            }
            Init::Velocity {
                angle,
                spread,
                speed,
            } => {
                w.v(*angle);
                w.v(*spread);
                w.v(*speed);
            }
            Init::Radial(v) | Init::Life(v) | Init::Size(v) | Init::Rotation(v) | Init::Spin(v) => {
                w.v(*v)
            }
            Init::Color(c) => w.col(*c),
            Init::Set(sets) => {
                w.u(sets.len() as u32);
                for (i, v) in sets {
                    let a = &sys.attrs[*i];
                    w.u(*i as u32);
                    w.u(a.slot as u32);
                    w.u(a.kind.width() as u32);
                    match v {
                        AttrInit::Num(n) => {
                            w.u(0);
                            w.v(*n);
                        }
                        AttrInit::Vec(x, y) => {
                            w.u(1);
                            w.f(*x);
                            w.f(*y);
                        }
                        AttrInit::Color(c) => {
                            w.u(2);
                            w.col(*c);
                        }
                    }
                }
            }
        }
    }
    // Kills: [slot at rate], rates summed as eval::death does.
    let kills: Vec<(usize, f64, f64)> = sys
        .kill
        .iter()
        .filter_map(|&(slot, at)| {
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
            (rate != 0.0).then_some((slot, at, rate))
        })
        .collect();
    w.set(4, w.here());
    w.set(5, kills.len() as u32);
    for (slot, at, rate) in kills {
        w.u(slot as u32);
        w.f(at);
        w.f(rate);
    }
    // Update blocks: [op tag args...]
    w.set(6, w.here());
    w.set(7, sys.update.len() as u32);
    for (tag, u) in &sys.update {
        match u {
            Update::Orbit(v) => {
                w.u(1);
                w.k(*tag);
                w.v(*v);
            }
            Update::Noise { strength, freq } => {
                w.u(2);
                w.k(*tag);
                w.f(*strength);
                w.f(*freq);
            }
            Update::RateOf(rs) => {
                w.u(3);
                w.k(*tag);
                w.u(rs.len() as u32);
                for (i, r) in rs {
                    let a = &sys.attrs[*i];
                    w.u(a.slot as u32);
                    w.u(a.kind.width() as u32);
                    w.f(r[0]);
                    w.f(r[1]);
                }
            }
            Update::Over {
                target,
                by,
                lo,
                hi,
                curve,
            } => {
                w.u(4);
                w.k(*tag);
                let (t, slot, width) = match target {
                    Target::Size => (0, 0, 1),
                    Target::Color => (1, 0, 4),
                    Target::Alpha => (2, 0, 1),
                    Target::Rot => (3, 0, 1),
                    Target::Attr(i) => (4, sys.attrs[*i].slot, sys.attrs[*i].kind.width()),
                };
                w.u(t);
                w.u(slot as u32);
                w.u(width as u32);
                let (b, bslot) = match by {
                    By::LifeShare => (0, 0),
                    By::Age => (1, 0),
                    By::Life => (2, 0),
                    By::Size => (3, 0),
                    By::Speed => (4, 0),
                    By::Attr(s) => (5, *s),
                };
                w.u(b);
                w.u(bslot as u32);
                w.f(*lo);
                w.f(*hi);
                w.curve(curve);
            }
        }
    }
    // Drag: [tag V]
    w.set(10, w.here());
    w.set(11, sys.drag.len() as u32);
    for (tag, v) in &sys.drag {
        w.k(*tag);
        w.v(*v);
    }
    // The emitter's path: [t x y]
    w.set(8, w.here());
    w.set(9, inst.path.len() as u32);
    for p in &inst.path {
        w.f(p[0]);
        w.f(p[1]);
        w.f(p[2]);
    }
    // The instance.
    w.set(14, sys.local as u32);
    w.set(15, sys.spawn.len() as u32);
    for (h, x) in [
        (16, inst.t),
        (17, inst.x),
        (18, inst.y),
        (19, inst.rot),
        (20, inst.scale),
        (21, quality.clamp(0.0, 1.0)),
        (22, sys.gravity[0]),
        (23, sys.gravity[1]),
    ] {
        w.set(h, (x as f32).to_bits());
    }
    for (i, m) in xf.iter().enumerate() {
        w.set(24 + i, m.to_bits());
    }
    // The output: [look facing stretch size_at alpha_at width_at frames fps
    // looping durations_at uvs_at]
    let out = w.here() as usize;
    w.set(30, out as u32);
    w.set(31, count as u32);
    w.0.extend([0; 11]);
    let (look, facing, stretch, width, clip) = match &o.look {
        Look::Circle => (0, false, 0.0, None, None),
        Look::Rect => (1, false, 0.0, None, None),
        Look::Sprite { facing, clip, .. } => (
            2,
            *facing,
            0.0,
            None,
            clip.as_ref().filter(|c| !c.frames.is_empty()),
        ),
        Look::Line { width, stretch } => (3, false, *stretch, width.as_ref(), None),
        // `plan` sends trails to the CPU.
        Look::Trail { .. } => (1, false, 0.0, None, None),
    };
    w.set(out, look);
    w.set(out + 1, facing as u32);
    w.set(out + 2, (stretch as f32).to_bits());
    w.set(out + 3, w.here());
    w.out_num(o.size.as_ref());
    w.set(out + 4, w.here());
    w.out_num(o.alpha.as_ref());
    w.set(out + 5, w.here());
    w.out_num(width);
    let frames = clip.map_or(1, |c| c.frames.len());
    if look == 2 && uvs.len() != frames {
        return Err(format!("{frames} frames but {} texture rects", uvs.len()));
    }
    w.set(out + 6, frames as u32);
    w.set(out + 7, (clip.map_or(0.0, |c| c.fps) as f32).to_bits());
    w.set(out + 8, clip.is_some_and(|c| c.looping) as u32);
    match clip.and_then(|c| c.durations.as_ref()) {
        Some(ds) => {
            if ds.len() != frames {
                return Err(format!("{frames} frames but {} durations", ds.len()));
            }
            w.set(out + 9, w.here());
            for d in ds {
                w.f(*d);
            }
        }
        None => w.set(out + 9, u32::MAX),
    }
    w.set(out + 10, w.here());
    if look == 2 {
        for uv in uvs {
            w.0.extend(uv.map(f32::to_bits));
        }
    } else {
        w.0.extend([0; 4]);
    }
    if w.0.len() > MAX_WORDS {
        return Err(format!(
            "the system needs {} words (GPU draws take {MAX_WORDS})",
            w.0.len()
        ));
    }
    Ok(Program {
        words: w.0,
        count: count as u32,
    })
}
