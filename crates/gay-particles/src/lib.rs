//! Cosmetic particles in closed form (VFX design, section 5.5).
//!
//! A particle system (`particles/<name>.yaml`, in the stage form that
//! crates/gay-core/prelude/56-particle-file.ys `particle-stages` makes) is registered
//! with the renderer the way `defshader` shaders are. A view then draws one
//! with a small command:
//!
//! ```yaml
//! {particles: fire, t: 1.25, seed: 7, x: 120, y: 200,
//!  rot: 0, scale: 1, with: {color: '#ff4040'}, path: [t x y ...], burst: n,
//!  rate: r, until: secs}
//! ```
//!
//! and every live particle is worked out from that alone: its spawn time from
//! the `spawn` blocks, its random numbers from a counter hash of
//! `(seed, block, index)`, its place from the solved motion, then the offsets
//! and attribute blocks in list order. Nothing is kept between frames, so a
//! replay, a `shot` from a state, F2 and rejoin draw the same particles. The
//! maths is software maths (`libm`), so the desktop, WebGPU and WebGL2 (the
//! browser's renderer, through `web/engine`) give the same numbers.
//!
//! [`Library::expand`] turns the command into ordinary draw commands
//! (`circles`, `rects` with `rots`, `sprites`), one per output block.

// NaN-safe tests (`!(x > 0.0)` is true for NaN) are meant.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod eval;
pub mod gpu;
pub mod math;
pub mod system;

pub use eval::{particles, Instance, Particle};
pub use system::Sys;

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use system::{fill_params, Look};

/// What [`Library::live`] returns: each system a command shows, with its particles.
pub type Live = Vec<(Arc<Sys>, Vec<Particle>)>;

/// The systems a renderer knows, by name.
#[derive(Default)]
pub struct Library {
    source: Value,
    entries: HashMap<String, Entry>,
    /// Systems read with a command's `with`, `burst` and `rate`, by those
    /// values: an effect that passes params draws the same command every
    /// frame, and reading the system again each time is most of the cost.
    made: Mutex<HashMap<String, Arc<Sys>>>,
}

/// Past this many systems made for commands, the cache starts over.
const MADE_MAX: usize = 256;

struct Entry {
    /// The system without its params, `$names` still in it.
    raw: Value,
    params: Map<String, Value>,
    /// Read with every param at its default (what a play without `with` uses).
    plain: Result<Arc<Sys>, String>,
}

impl Library {
    pub fn new() -> Library {
        Library::default()
    }

    /// Take the game's systems: `{name system}` in the stage form, or
    /// `{name {"error" why}}` for a file that is wrong. Returns false when
    /// nothing changed.
    pub fn set(&mut self, systems: &Value) -> bool {
        if *systems == self.source {
            return false;
        }
        self.source = systems.clone();
        self.entries.clear();
        self.made.lock().unwrap_or_else(|e| e.into_inner()).clear();
        if let Some(m) = systems.as_object() {
            for (name, v) in m {
                let mut raw = v.clone();
                let params = raw.as_object_mut().and_then(|m| m.remove("params")).and_then(|p| p.as_object().cloned()).unwrap_or_default();
                let plain = match v.get("error").and_then(Value::as_str) {
                    Some(e) => Err(e.to_string()),
                    None => fill_params(&raw, None, &params).and_then(|s| Sys::from_json(&s)).map(Arc::new),
                };
                self.entries.insert(name.clone(), Entry { raw, params, plain });
            }
        }
        true
    }

    /// No systems at all.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    pub fn names(&self) -> Vec<String> {
        let mut n: Vec<String> = self.entries.keys().cloned().collect();
        n.sort();
        n
    }

    /// The system `name` with `with`'s params in place of the defaults.
    pub fn system(&self, name: &str, with: Option<&Map<String, Value>>) -> Result<Arc<Sys>, String> {
        let Some(e) = self.entries.get(name) else {
            return Err(format!("no particle system {name:?}; particles/ has {:?}", self.names()));
        };
        let with = with.filter(|w| !w.is_empty());
        let r = match with {
            None => e.plain.clone(),
            Some(w) => fill_params(&e.raw, Some(w), &e.params).and_then(|s| Sys::from_json(&s)).map(Arc::new),
        };
        r.map_err(|why| format!("particles/{name}.yaml: {why}"))
    }

    /// Draw commands for a `{particles: name, ...}` command at `quality`.
    pub fn expand(&self, cmd: &Value, quality: f64) -> Result<Vec<Value>, String> {
        Ok(self.live(cmd, quality)?.iter().flat_map(|(sys, ps)| commands(sys, ps)).collect())
    }

    /// The particles a command shows: its system's, then each `on-death`
    /// event's (the system it plays, with every particle of every death).
    pub fn live(&self, cmd: &Value, quality: f64) -> Result<Live, String> {
        let inst = instance(cmd)?;
        let sys = self.system_for(cmd)?;
        let mut out = vec![(sys.clone(), particles(&sys, &inst, quality))];
        let name = cmd.get("particles").and_then(Value::as_str).unwrap_or("");
        for ev in &sys.events {
            let sub = self.event_system(name, ev)?;
            let span = sub.span(ev.until);
            let mut ps = Vec::new();
            for d in eval::deaths(&sys, &inst, quality, span) {
                let at = Instance {
                    t: inst.t - d.at,
                    seed: math::hash(d.key, ev.tag),
                    x: d.x,
                    y: d.y,
                    z: d.z,
                    rot: 0.0,
                    scale: inst.scale,
                    path: Vec::new(),
                    path_z: Vec::new(),
                    until: ev.until,
                };
                ps.extend(particles(&sub, &at, quality));
            }
            out.push((sub, ps));
        }
        Ok(out)
    }

    /// The system an `on-death` event of system `parent` plays: named as
    /// `parent`'s own files are (a hosted game's under its scope), with the
    /// event's `with`, `burst` and `rate`. Its own events don't play.
    fn event_system(&self, parent: &str, ev: &system::Event) -> Result<Arc<Sys>, String> {
        let scope = parent.strip_prefix('\u{1}').and_then(|r| r.find('\u{1}')).map_or("", |i| &parent[..i + 2]);
        let mut cmd = Map::new();
        cmd.insert("particles".into(), json!(format!("{scope}{}", ev.name)));
        if let Some(w) = &ev.with {
            cmd.insert("with".into(), Value::Object(w.clone()));
        }
        if let Some(b) = &ev.burst {
            cmd.insert("burst".into(), b.clone());
        }
        if let Some(r) = &ev.rate {
            cmd.insert("rate".into(), r.clone());
        }
        self.system_for(&Value::Object(cmd)).map_err(|e| format!("on-death in {parent}: {e}"))
    }

    /// How many particles a `{particles ...}` command has alive: at its own
    /// `t` (`"live"`), at each of `times` (`"counts"`, in order) and the most
    /// of those (`"peak"`, with `"live"`), at full quality; and per output
    /// block whether a GPU draw takes it at all of those times (`"gpu"`, see
    /// `gpu_fit`). For tools (the editor's Effects tab, `host-particles`);
    /// the game never reads it.
    pub fn info(&self, cmd: &Value, times: &[f64]) -> Result<Value, String> {
        let sys = self.system_for(cmd)?;
        // Every particle drawn: the system's and its on-death systems'.
        let count = |cmd: &Value| -> Result<usize, String> { Ok(self.live(cmd, 1.0)?.iter().map(|(_, ps)| ps.len()).sum()) };
        let live = count(cmd)?;
        let mut at = cmd.clone();
        let mut counts = Vec::with_capacity(times.len());
        for &t in times.iter().filter(|t| t.is_finite()) {
            at["t"] = json!(t);
            counts.push(count(&at)?);
        }
        let peak = counts.iter().copied().chain([live]).max().unwrap_or(0);
        let mut insts = vec![instance(cmd)?];
        for &t in times.iter().filter(|t| t.is_finite()) {
            insts.push(Instance { t, ..insts[0].clone() });
        }
        Ok(json!({"live": live, "counts": counts, "peak": peak, "outputs": sys.outputs.len(), "gpu": gpu_fit(&sys, &insts, cmd.get("blend").and_then(Value::as_str))}))
    }

    /// The system a `{particles: name, with, burst}` command draws: its
    /// params from `with`, and `burst: n` as n more particles at the start
    /// (for a system without spawn blocks of its own, such as a firework
    /// from flat settings).
    ///
    /// `rate: r` streams r more particles a second (until the command's
    /// `until`, or the system's `for`). Systems made with `with`, `burst` or
    /// `rate` are kept, so drawing the same command every frame reads the
    /// system once.
    pub fn system_for(&self, cmd: &Value) -> Result<Arc<Sys>, String> {
        let Some(name) = cmd.get("particles").and_then(Value::as_str) else { return Err("particles needs a system name".into()) };
        let with = cmd.get("with").and_then(Value::as_object).filter(|w| !w.is_empty());
        let burst = cmd.get("burst").filter(|v| !v.is_null());
        let rate = cmd.get("rate").filter(|v| !v.is_null());
        if with.is_none() && burst.is_none() && rate.is_none() {
            return self.system(name, None);
        }
        let key = format!("{name}\u{0}{}\u{0}{}\u{0}{}", with.map_or(String::new(), |w| Value::Object(w.clone()).to_string()), burst.map_or(String::new(), Value::to_string), rate.map_or(String::new(), Value::to_string));
        if let Some(s) = self.made.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Ok(s.clone());
        }
        let mut sys = self.system(name, with)?;
        if let Some(b) = burst {
            let n = |v: &Value| v.as_f64().filter(|n| *n >= 0.0 && n.is_finite());
            let count = match b.as_array().map(Vec::as_slice) {
                Some([lo, hi]) => n(lo).zip(n(hi)).map(|(lo, hi)| system::V::R(lo, hi)),
                _ => n(b).map(system::V::C),
            }
            .ok_or_else(|| format!("particles burst should be a count or a [lo hi] range, got {b}"))?;
            let tag = math::hash(math::name_hash("command/burst"), 0);
            Arc::make_mut(&mut sys).spawn.push((tag, system::Spawn::Burst { count, at: 0.0, repeat: 1, every: 0.0 }));
        }
        if let Some(r) = rate {
            let n = r.as_f64().filter(|n| *n >= 0.0 && n.is_finite()).ok_or_else(|| format!("particles rate should be particles a second, got {r}"))?;
            let tag = math::hash(math::name_hash("command/rate"), 0);
            Arc::make_mut(&mut sys).spawn.push((tag, system::Spawn::Rate(system::V::C(n))));
        }
        let mut made = self.made.lock().unwrap_or_else(|e| e.into_inner());
        if made.len() >= MADE_MAX {
            made.clear();
        }
        made.insert(key, sys.clone());
        Ok(sys)
    }
}

/// Per output block of `sys`, whether a GPU draw (`gpu::plan`,
/// `gpu::program`) takes it at each of `insts`: `{"ok" true "runs" "slots"
/// "radial" "path" "words" "limits"}` with the most each needs, or `{"ok"
/// false "why"}` with the first reason it is drawn on the CPU. `blend` is
/// the blend an output without its own draws with (the command's; alpha
/// when None), as the renderer does. Says nothing of the renderer: a
/// software adapter draws everything on the CPU, as do lit or picked draws.
pub fn gpu_fit(sys: &Sys, insts: &[Instance], blend: Option<&str>) -> Vec<Value> {
    let limits = json!({"runs": gpu::MAX_RUNS, "slots": gpu::MAX_SLOTS, "radial": gpu::MAX_RADIAL, "path": gpu::MAX_PATH, "words": gpu::MAX_WORDS});
    let radial = sys.init.iter().filter(|(_, b)| matches!(b, system::Init::Radial(_))).count();
    let no = |why: String| json!({"ok": false, "why": why});
    let mut plans = Vec::with_capacity(insts.len());
    for inst in insts {
        match gpu::plan(sys, inst) {
            Ok(rs) => plans.push((inst, rs)),
            Err(why) => return vec![no(why); sys.outputs.len()],
        }
    }
    let runs = plans.iter().map(|(_, rs)| rs.len()).max().unwrap_or(0);
    let path = insts.iter().map(|i| i.path.len()).max().unwrap_or(0);
    let xf = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    (0..sys.outputs.len())
        .map(|o| {
            // The renderer draws several spawn blocks block by block, so
            // their order would show under alpha blending (the default).
            if gpu::order_differs(sys) && sys.outputs[o].blend.as_deref().or(blend) != Some("add") {
                return no("several spawn blocks draw in another order on the GPU, so with blend alpha they are drawn on the CPU".into());
            }
            // Texture rects don't change the program's size: one per frame.
            let frames = match &sys.outputs[o].look {
                Look::Sprite { clip: Some(c), .. } if !c.frames.is_empty() => c.frames.len(),
                _ => 1,
            };
            let uvs = vec![[0.0, 0.0, 1.0, 1.0]; frames];
            let mut words = 0;
            for (inst, rs) in &plans {
                match gpu::program(sys, rs, inst, 1.0, xf, o, &uvs) {
                    Ok(p) => words = words.max(p.words.len()),
                    Err(why) => return no(why),
                }
            }
            json!({"ok": true, "runs": runs, "slots": sys.slots, "radial": radial, "path": path, "words": words, "limits": limits})
        })
        .collect()
}

/// The instance a `{particles ...}` command describes.
pub fn instance(cmd: &Value) -> Result<Instance, String> {
    let n = |k: &str, d: f64| -> Result<f64, String> {
        match cmd.get(k) {
            None | Some(Value::Null) => Ok(d),
            Some(v) => v.as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("particles {k} should be a number, got {v}")),
        }
    };
    let seed = match cmd.get("seed") {
        None | Some(Value::Null) => 0,
        Some(Value::String(s)) => math::name_hash(s),
        Some(v) => match (v.as_u64(), v.as_i64(), v.as_f64()) {
            (Some(u), _, _) => u,
            (_, Some(i), _) => i as u64,
            (_, _, Some(f)) => f.to_bits(),
            _ => return Err(format!("particles seed should be a number, got {v}")),
        },
    };
    // A 3D play: `pos: [x y z]` and a path of [t x y z] points.
    let pos = match cmd.get("pos") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_array().map(Vec::as_slice) {
            Some([x, y, z]) => Some([x, y, z].map(Value::as_f64).into_iter().collect::<Option<Vec<f64>>>().filter(|p| p.iter().all(|x| x.is_finite())).ok_or_else(|| format!("particles pos should be [x y z], got {v}"))?),
            _ => return Err(format!("particles pos should be [x y z], got {v}")),
        },
    };
    let per = if pos.is_some() { 4 } else { 3 };
    let mut path_z = Vec::new();
    let path = match cmd.get("path") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            let flat: Vec<f64> = if a.iter().all(Value::is_array) {
                a.iter().flat_map(|p| p.as_array().unwrap().iter().map(Value::as_f64)).collect::<Option<_>>()
            } else {
                a.iter().map(Value::as_f64).collect::<Option<_>>()
            }
            .ok_or("particles path should be [t x y ...] numbers")?;
            if per == 4 {
                if !flat.len().is_multiple_of(4) {
                    return Err("particles path with pos should be [t x y z ...], four numbers a point".into());
                }
                path_z = flat.chunks_exact(4).map(|c| c[3]).collect();
                flat.chunks_exact(4).map(|c| [c[0], c[1], c[2]]).collect()
            } else {
                if !flat.len().is_multiple_of(3) {
                    return Err("particles path should be [t x y ...], three numbers a point".into());
                }
                flat.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()
            }
        }
        Some(v) => return Err(format!("particles path should be a list, got {v}")),
    };
    let [x, y, z] = match pos {
        Some(p) => [p[0], p[1], p[2]],
        None => [n("x", 0.0)?, n("y", 0.0)?, 0.0],
    };
    Ok(Instance { t: n("t", 0.0)?, seed, x, y, z, rot: n("rot", 0.0)?, scale: n("scale", 1.0)?, path, path_z, until: n("until", f64::INFINITY)? })
}

fn rgba(c: [f64; 4]) -> Value {
    json!([c[0], c[1], c[2], c[3].clamp(0.0, 1.0)])
}

/// One draw command per output block, particles oldest first (so the newest
/// draw on top). Particles with no size or no alpha are left out.
pub fn commands(sys: &Sys, ps: &[Particle]) -> Vec<Value> {
    if sys.three {
        return commands3d(sys, ps);
    }
    let mut out = Vec::new();
    let mut trail_n = 0;
    for o in &sys.outputs {
        let trail = matches!(o.look, Look::Trail { .. }).then(|| {
            trail_n += 1;
            trail_n - 1
        });
        let mut nums = Vec::with_capacity(ps.len() * 4);
        let mut colors = Vec::with_capacity(ps.len());
        let mut rots = Vec::with_capacity(ps.len());
        let mut regions = Vec::new();
        for p in ps {
            let size = p.size * o.size.as_ref().map_or(1.0, |n| eval::out_num(n, p));
            let a = p.color[3] * o.alpha.as_ref().map_or(1.0, |n| eval::out_num(n, p));
            if !(a > 0.0) || !(size > 0.0) && !matches!(o.look, Look::Line { .. } | Look::Trail { .. }) {
                continue;
            }
            let c = [p.color[0], p.color[1], p.color[2], a];
            match &o.look {
                Look::Circle => nums.extend([p.x, p.y, size / 2.0]),
                Look::Rect => {
                    nums.extend([p.x - size / 2.0, p.y - size / 2.0, size, size]);
                    rots.push(p.rot);
                }
                Look::Sprite { facing, .. } => {
                    nums.extend([p.x, p.y, size, size]);
                    rots.push(if *facing { libm::atan2(p.vy, p.vx) + p.rot } else { p.rot });
                    if let Some(r) = eval::region_of(&o.look, p) {
                        regions.push(Value::String(r.to_string()));
                    }
                }
                Look::Line { width, stretch } => {
                    let w = width.as_ref().map_or(p.size, |n| eval::out_num(n, p));
                    if !(w > 0.0) {
                        continue;
                    }
                    // Along its velocity: from where it was `stretch` seconds ago.
                    let speed = libm::sqrt(p.vx * p.vx + p.vy * p.vy);
                    let len = (speed * stretch).max(w);
                    let (cx, cy) = (p.x - p.vx * stretch / 2.0, p.y - p.vy * stretch / 2.0);
                    nums.extend([cx - len / 2.0, cy - w / 2.0, len, w]);
                    rots.push(libm::atan2(p.vy, p.vx));
                }
                Look::Trail { points, width, taper, fade, .. } => {
                    let w = width.as_ref().map_or(size, |n| eval::out_num(n, p));
                    let Some(pts) = trail.and_then(|i| p.trails.get(i)) else { continue };
                    if !(w > 0.0) {
                        continue;
                    }
                    // A rect a segment, narrowing and fading towards the tail.
                    for (k, seg) in pts.windows(2).enumerate() {
                        let (dx, dy) = (seg[0][0] - seg[1][0], seg[0][1] - seg[1][1]);
                        let len = libm::sqrt(dx * dx + dy * dy);
                        if !(len > 1e-6) {
                            continue;
                        }
                        let f = (k as f64 + 0.5) / (*points - 1) as f64;
                        let wk = w * (1.0 - f * (1.0 - taper));
                        let ak = if *fade { a * (1.0 - f) } else { a };
                        if !(wk > 0.0) || !(ak > 0.0) {
                            continue;
                        }
                        let (cx, cy) = ((seg[0][0] + seg[1][0]) / 2.0, (seg[0][1] + seg[1][1]) / 2.0);
                        nums.extend([cx - len / 2.0, cy - wk / 2.0, len, wk]);
                        rots.push(libm::atan2(dy, dx));
                        colors.push(rgba([c[0], c[1], c[2], ak]));
                    }
                    continue;
                }
            }
            colors.push(rgba(c));
        }
        if colors.is_empty() {
            continue;
        }
        let mut cmd = Map::new();
        match &o.look {
            Look::Circle => {
                cmd.insert("circles".into(), json!(nums));
            }
            Look::Rect | Look::Line { .. } | Look::Trail { .. } => {
                cmd.insert("rects".into(), json!(nums));
                cmd.insert("rots".into(), json!(rots));
            }
            Look::Sprite { image, clip, region, .. } => {
                cmd.insert("sprites".into(), json!(nums));
                cmd.insert("sprite".into(), json!(image));
                cmd.insert("pivot".into(), json!([0.5, 0.5]));
                cmd.insert("rots".into(), json!(rots));
                if clip.as_ref().is_some_and(|c| !c.frames.is_empty()) {
                    cmd.insert("regions".into(), Value::Array(regions));
                } else if let Some(r) = region {
                    cmd.insert("region".into(), json!(r));
                }
            }
        }
        cmd.insert("colors".into(), Value::Array(colors));
        if let Some(b) = &o.blend {
            cmd.insert("blend".into(), json!(b));
        }
        out.push(Value::Object(cmd));
    }
    out
}

/// A 3D system's draw commands, one or more per output block, particles
/// oldest first; all unlit. `circle`: a `meshes` batch of spheres, `rect`:
/// of cubes turned by `rot` (a yaw), `sprite`: a `billboards` batch (square,
/// `rot` and `facing` not drawn), `line`: a `ribbon` each along its
/// velocity, `trail`: a `ribbon` each through where it was.
pub fn commands3d(sys: &Sys, ps: &[Particle]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut trail_n = 0;
    for o in &sys.outputs {
        let trail = matches!(o.look, Look::Trail { .. }).then(|| {
            trail_n += 1;
            trail_n - 1
        });
        let mut nums = Vec::with_capacity(ps.len() * 3);
        let mut sizes = Vec::with_capacity(ps.len());
        let mut colors = Vec::with_capacity(ps.len());
        let mut rots = Vec::with_capacity(ps.len());
        let mut regions = Vec::new();
        let mut ribbons = Vec::new();
        for p in ps {
            let size = p.size * o.size.as_ref().map_or(1.0, |n| eval::out_num(n, p));
            let a = p.color[3] * o.alpha.as_ref().map_or(1.0, |n| eval::out_num(n, p));
            if !(a > 0.0) || !(size > 0.0) && !matches!(o.look, Look::Line { .. } | Look::Trail { .. }) {
                continue;
            }
            let c = [p.color[0], p.color[1], p.color[2], a];
            match &o.look {
                Look::Circle | Look::Rect | Look::Sprite { .. } => {
                    nums.extend([p.x, p.y, p.z]);
                    sizes.push(size);
                    rots.push(p.rot);
                    colors.push(rgba(c));
                    if let Some(r) = eval::region_of(&o.look, p) {
                        regions.push(Value::String(r.to_string()));
                    }
                }
                Look::Line { width, stretch } => {
                    let w = width.as_ref().map_or(p.size, |n| eval::out_num(n, p));
                    let speed = libm::sqrt(p.vx * p.vx + p.vy * p.vy + p.vz * p.vz);
                    if !(w > 0.0) || !(speed * stretch > 1e-9) {
                        continue;
                    }
                    let tail = [p.x - p.vx * stretch, p.y - p.vy * stretch, p.z - p.vz * stretch];
                    ribbons.push(json!({"ribbon": [tail[0], tail[1], tail[2], p.x, p.y, p.z], "width": w, "color": rgba(c)}));
                }
                Look::Trail { points, width, taper, fade, .. } => {
                    let w = width.as_ref().map_or(size, |n| eval::out_num(n, p));
                    let Some(pts) = trail.and_then(|i| p.trails.get(i)) else { continue };
                    if !(w > 0.0) || pts.len() < 2 {
                        continue;
                    }
                    let mut flat = Vec::with_capacity(pts.len() * 3);
                    let mut ws = Vec::with_capacity(pts.len());
                    let mut cs = Vec::with_capacity(pts.len());
                    for (k, q) in pts.iter().enumerate() {
                        let f = k as f64 / (*points - 1) as f64;
                        flat.extend([q[0], q[1], q[2]]);
                        ws.push(w * (1.0 - f * (1.0 - taper)));
                        cs.push(rgba([c[0], c[1], c[2], if *fade { a * (1.0 - f) } else { a }]));
                    }
                    ribbons.push(json!({"ribbon": flat, "widths": ws, "colors": cs}));
                }
            }
        }
        let blend = o.blend.as_ref().map(|b| json!(b));
        for mut r in ribbons {
            if let Some(b) = &blend {
                r["blend"] = b.clone();
            }
            out.push(r);
        }
        if colors.is_empty() {
            continue;
        }
        let mut cmd = Map::new();
        match &o.look {
            Look::Circle | Look::Rect => {
                cmd.insert("meshes".into(), json!(nums));
                cmd.insert("mesh".into(), json!(if matches!(o.look, Look::Circle) { "sphere" } else { "cube" }));
                cmd.insert("scales".into(), json!(sizes));
                if matches!(o.look, Look::Rect) {
                    cmd.insert("rots".into(), json!(rots));
                }
            }
            Look::Sprite { image, clip, region, .. } => {
                cmd.insert("billboards".into(), json!(nums));
                cmd.insert("billboard".into(), json!(image));
                cmd.insert("ws".into(), json!(sizes));
                cmd.insert("hs".into(), json!(sizes));
                if clip.as_ref().is_some_and(|c| !c.frames.is_empty()) {
                    cmd.insert("regions".into(), Value::Array(regions));
                } else if let Some(r) = region {
                    cmd.insert("region".into(), json!(r));
                }
            }
            Look::Line { .. } | Look::Trail { .. } => continue,
        }
        cmd.insert("colors".into(), Value::Array(colors));
        cmd.insert("unlit".into(), json!(true));
        if let Some(b) = blend {
            cmd.insert("blend".into(), b);
        }
        out.push(Value::Object(cmd));
    }
    out
}

#[cfg(test)]
mod tests;
