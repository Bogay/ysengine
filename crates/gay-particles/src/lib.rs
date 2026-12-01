//! Cosmetic particles in closed form (VFX design, section 5.5).
//!
//! A particle system (`particles/<name>.yaml`, in the stage form that
//! src/prelude/56-particle-file.ys `particle-stages` makes) is registered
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
        let inst = instance(cmd)?;
        let sys = self.system_for(cmd)?;
        Ok(commands(&sys, &particles(&sys, &inst, quality)))
    }

    /// How many particles a `{particles ...}` command has alive: at its own
    /// `t` (`"live"`), at each of `times` (`"counts"`, in order) and the most
    /// of those (`"peak"`, with `"live"`), at full quality. For tools (the
    /// editor's Effects tab, `host-particles`); the game never reads it.
    pub fn info(&self, cmd: &Value, times: &[f64]) -> Result<Value, String> {
        let sys = self.system_for(cmd)?;
        let mut inst = instance(cmd)?;
        let live = particles(&sys, &inst, 1.0).len();
        let mut counts = Vec::with_capacity(times.len());
        for &t in times.iter().filter(|t| t.is_finite()) {
            inst.t = t;
            counts.push(particles(&sys, &inst, 1.0).len());
        }
        let peak = counts.iter().copied().chain([live]).max().unwrap_or(0);
        Ok(json!({"live": live, "counts": counts, "peak": peak, "outputs": sys.outputs.len()}))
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
            let n = b.as_f64().filter(|n| *n >= 0.0).ok_or_else(|| format!("particles burst should be a count, got {b}"))?;
            let tag = math::hash(math::name_hash("command/burst"), 0);
            Arc::make_mut(&mut sys).spawn.push((tag, system::Spawn::Burst { count: system::V::C(n), at: 0.0, repeat: 1, every: 0.0 }));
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
    let path = match cmd.get("path") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            let flat: Vec<f64> = if a.iter().all(Value::is_array) {
                a.iter().flat_map(|p| p.as_array().unwrap().iter().map(Value::as_f64)).collect::<Option<_>>()
            } else {
                a.iter().map(Value::as_f64).collect::<Option<_>>()
            }
            .ok_or("particles path should be [t x y ...] numbers")?;
            if !flat.len().is_multiple_of(3) {
                return Err("particles path should be [t x y ...], three numbers a point".into());
            }
            flat.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()
        }
        Some(v) => return Err(format!("particles path should be a list, got {v}")),
    };
    Ok(Instance { t: n("t", 0.0)?, seed, x: n("x", 0.0)?, y: n("y", 0.0)?, rot: n("rot", 0.0)?, scale: n("scale", 1.0)?, path, until: n("until", f64::INFINITY)? })
}

fn rgba(c: [f64; 4]) -> Value {
    json!([c[0], c[1], c[2], c[3].clamp(0.0, 1.0)])
}

/// One draw command per output block, particles oldest first (so the newest
/// draw on top). Particles with no size or no alpha are left out.
pub fn commands(sys: &Sys, ps: &[Particle]) -> Vec<Value> {
    let mut out = Vec::new();
    for o in &sys.outputs {
        let mut nums = Vec::with_capacity(ps.len() * 4);
        let mut colors = Vec::with_capacity(ps.len());
        let mut rots = Vec::with_capacity(ps.len());
        let mut regions = Vec::new();
        for p in ps {
            let size = p.size * o.size.as_ref().map_or(1.0, |n| eval::out_num(n, p));
            let a = p.color[3] * o.alpha.as_ref().map_or(1.0, |n| eval::out_num(n, p));
            if !(a > 0.0) || !(size > 0.0) && !matches!(o.look, Look::Line { .. }) {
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
            Look::Rect | Look::Line { .. } => {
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

#[cfg(test)]
mod tests;
