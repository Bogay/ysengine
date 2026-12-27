//! Audio buses (#910): the rules of `config()`'s `buses:`, the `"bus"` a
//! `sound` or `music` effect plays on, the `bus` effect that changes a bus
//! live, and the player's `volume` levels, which are the buses' own levels.
//! Like the rest of crates/gay-formats/src/audio_rules.rs this only decides:
//! the desktop (crates/gay-desktop/src/audio_bus.rs) and the browser
//! (web/audio.js) build and steer the buses as the [`Cmd`]s say.
//!
//! ```yaml
//! defn config()::
//!   buses:
//!     voice: {parent: sound}
//!     world: {parent: sound, effects: {lowpass: 20000}}
//!     music: {duck: {by: voice, to: 0.35}}
//! ```
//!
//! There are always three buses: `master`, and `music` and `sound` under it.
//! A sound plays on `sound` and the music on `music` unless it names
//! another. A game's buses hang under `master` unless they name a `parent`;
//! a built-in one may be named too, to give it effects or ducking. Each bus
//! runs what reaches it through its effects, in a fixed order (highpass,
//! lowpass, compressor, delay, reverb), then its gain: its `volume` times the player's level for
//! it (the `volume` effect, 1 at start), then on to its parent.
//!
//! A bus with `duck` gets quieter (to `to` of its gain, over `attack`
//! seconds) while anything plays on the bus it names or on one under that,
//! and comes back over `release` once nothing does.
//!
//! A bus with `sends` also plays, at an amount of its own for each, into the
//! buses it names: one shared reverb for eight tracks, say. A send is taken
//! after the bus's effects, gain and ducking. Parents and sends together never
//! make a loop: a send that would is refused.
//!
//! A bus with `meter: true` is metered: how loud it comes out reaches the
//! game in its input ([`Level`], `in.audio.levels`).
//!
//! The `bus` effect changes a bus's volume and effects live, ramping over
//! `fade`: `{"bus" "world" "lowpass" 600 "fade" 0.4}` muffles it,
//! `"lowpass" nil` takes the filter out again (it opens up over the fade),
//! and `"sends" {"room" 0.5}` turns one send up.

use crate::audio_rules::{Cmd, MAX_AT, MAX_FADE};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};

/// The bus everything plays through last.
pub const MASTER: &str = "master";
/// Where the music plays unless it names a bus.
pub const MUSIC: &str = "music";
/// Where a sound plays unless it names a bus.
pub const SOUND: &str = "sound";

/// The longest echo a `delay` may have, in seconds.
pub const MAX_DELAY: f32 = 2.0;
/// The shortest: a little more than Web Audio's 128 frames at 48 kHz, the
/// least a delay in a feedback loop can be there.
pub const MIN_DELAY: f32 = 0.003;

/// A filter's resonance when it gives none: 1/sqrt(2), no bump at the cutoff.
pub const DEFAULT_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The effects a bus may run, in the order it runs them.
pub const EFFECTS: [&str; 5] = ["highpass", "lowpass", "compressor", "delay", "reverb"];

/// A `lowpass` or `highpass`: the cutoff (Hz) and the resonance (`q`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Filter {
    pub freq: f32,
    pub q: f32,
}

/// A `delay` (an echo): `time` seconds back, `feedback` of it fed round
/// again, heard at `mix` (0 dry, 1 only the echo).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Echo {
    pub time: f32,
    pub feedback: f32,
    pub mix: f32,
}

/// A `compressor`: above `threshold` (dB), louder sound is turned down by
/// `ratio` to 1, bending in over `knee` dB, reacting in `attack` seconds and
/// letting go in `release`; then, as Web Audio's compressor does, the whole
/// is turned up by 0.6 (in dB) of what it takes off a sound at full level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Squash {
    pub threshold: f32,
    pub knee: f32,
    pub ratio: f32,
    pub attack: f32,
    pub release: f32,
}

/// A `reverb`: the sound of a `room` (0 small to 1 a hall), `damp` (0
/// bright to 1 dull), heard at `mix` (0 dry, 1 only the reverb).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Verb {
    pub room: f32,
    pub damp: f32,
    pub mix: f32,
}

/// A bus's effects; None leaves one out.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Effects {
    pub highpass: Option<Filter>,
    pub lowpass: Option<Filter>,
    pub compressor: Option<Squash>,
    pub delay: Option<Echo>,
    pub reverb: Option<Verb>,
}

/// A bus's `duck`: quieter (to `to` of its gain) while something plays on
/// bus `by` or under it.
#[derive(Debug, Clone, PartialEq)]
pub struct Duck {
    pub by: String,
    pub to: f32,
    pub attack: f32,
    pub release: f32,
}

/// One bus as the player builds it. Its gain is `volume` (the game's)
/// times `level` (the player's): two gains, so a change to one never
/// undoes a change to the other still to come.
#[derive(Debug, Clone, PartialEq)]
pub struct BusDef {
    pub name: String,
    /// None only for `master`.
    pub parent: Option<String>,
    pub volume: f32,
    pub level: f32,
    pub effects: Effects,
    pub duck: Option<Duck>,
    pub sends: Sends,
    /// The game reads how loud it is.
    pub meter: bool,
}

/// How loud a metered bus came out since the update before: its highest
/// sample, and the RMS of them all, over the left and right channels, after
/// its effects, gain and ducking. Over 1 is louder than the speakers take.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Level {
    pub peak: f64,
    pub rms: f64,
}

impl Level {
    /// From the highest sample and the sum of the squares of `n` of them.
    /// Rounded, so a recording doesn't carry digits nobody hears.
    pub fn of(peak: f64, sum: f64, n: u64) -> Level {
        let round = |x: f64| (x * 1e4).round() / 1e4;
        Level { peak: round(peak), rms: if n == 0 { 0.0 } else { round((sum / n as f64).sqrt()) } }
    }
}

/// The buses a bus also plays into, by name, and how much of it reaches
/// each. One turned down to 0 live stays here at 0: it may still be fading.
pub type Sends = BTreeMap<String, f32>;

fn num_of(v: &Value, what: &str, lo: f32, hi: f32) -> Result<f32, String> {
    match v.as_f64().filter(|x| x.is_finite()) {
        Some(x) => Ok((x as f32).clamp(lo, hi)),
        None => Err(format!("{what} wants a number, not {v}")),
    }
}

/// A field of a map, clamped, or its default when it is left out.
fn field(m: &Map<String, Value>, key: &str, default: f32, lo: f32, hi: f32) -> Result<f32, String> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => num_of(v, key, lo, hi),
    }
}

/// Keys of `m` that are not in `known`, as a note.
fn unknown_keys(m: &Map<String, Value>, known: &[&str], what: &str) -> Option<String> {
    let bad: Vec<&str> = m.keys().map(String::as_str).filter(|k| !known.contains(k)).collect();
    (!bad.is_empty()).then(|| format!("{what}: unknown {} (use {})", bad.join(", "), known.join(", ")))
}

impl Filter {
    /// `800`, or `{freq: 800, q: 2}`.
    fn parse(v: &Value, kind: &str) -> Result<Filter, String> {
        if let Some(m) = v.as_object() {
            if let Some(n) = unknown_keys(m, &["freq", "q"], kind) {
                return Err(n);
            }
            let Some(f) = m.get("freq") else { return Err(format!("{kind} wants \"freq\" (Hz)")) };
            return Ok(Filter { freq: num_of(f, kind, 10.0, 24_000.0)?, q: field(m, "q", DEFAULT_Q, 0.1, 30.0)? });
        }
        Ok(Filter { freq: num_of(v, kind, 10.0, 24_000.0)?, q: DEFAULT_Q })
    }

    fn json(&self) -> Value {
        json!({"freq": self.freq, "q": self.q})
    }
}

impl Echo {
    /// `0.3` (seconds), or `{time: 0.3, feedback: 0.4, mix: 0.3}`.
    fn parse(v: &Value) -> Result<Echo, String> {
        let d = Echo { time: 0.25, feedback: 0.3, mix: 0.3 };
        if let Some(m) = v.as_object() {
            if let Some(n) = unknown_keys(m, &["time", "feedback", "mix"], "delay") {
                return Err(n);
            }
            return Ok(Echo {
                time: field(m, "time", d.time, MIN_DELAY, MAX_DELAY)?,
                feedback: field(m, "feedback", d.feedback, 0.0, 0.95)?,
                mix: field(m, "mix", d.mix, 0.0, 1.0)?,
            });
        }
        Ok(Echo { time: num_of(v, "delay", MIN_DELAY, MAX_DELAY)?, ..d })
    }

    fn json(&self) -> Value {
        json!({"time": self.time, "feedback": self.feedback, "mix": self.mix})
    }
}

impl Squash {
    /// `-24` (the threshold), or `{threshold: -24, knee: 30, ratio: 12,
    /// attack: 0.003, release: 0.25}` (Web Audio's defaults).
    fn parse(v: &Value) -> Result<Squash, String> {
        let d = Squash { threshold: -24.0, knee: 30.0, ratio: 12.0, attack: 0.003, release: 0.25 };
        let Some(m) = v.as_object() else {
            return Ok(Squash { threshold: num_of(v, "compressor", -100.0, 0.0)?, ..d });
        };
        if let Some(n) = unknown_keys(m, &["threshold", "knee", "ratio", "attack", "release"], "compressor") {
            return Err(n);
        }
        Ok(Squash {
            threshold: field(m, "threshold", d.threshold, -100.0, 0.0)?,
            knee: field(m, "knee", d.knee, 0.0, 40.0)?,
            ratio: field(m, "ratio", d.ratio, 1.0, 20.0)?,
            attack: field(m, "attack", d.attack, 0.0, 1.0)?,
            release: field(m, "release", d.release, 0.0, 1.0)?,
        })
    }

    fn json(&self) -> Value {
        json!({"threshold": self.threshold, "knee": self.knee, "ratio": self.ratio, "attack": self.attack, "release": self.release})
    }
}

impl Verb {
    /// `0.5` (the room), or `{room: 0.5, damp: 0.5, mix: 0.25}`.
    fn parse(v: &Value) -> Result<Verb, String> {
        let d = Verb { room: 0.5, damp: 0.5, mix: 0.25 };
        let Some(m) = v.as_object() else {
            return Ok(Verb { room: num_of(v, "reverb", 0.0, 1.0)?, ..d });
        };
        if let Some(n) = unknown_keys(m, &["room", "damp", "mix"], "reverb") {
            return Err(n);
        }
        Ok(Verb { room: field(m, "room", d.room, 0.0, 1.0)?, damp: field(m, "damp", d.damp, 0.0, 1.0)?, mix: field(m, "mix", d.mix, 0.0, 1.0)? })
    }

    fn json(&self) -> Value {
        json!({"room": self.room, "damp": self.damp, "mix": self.mix})
    }
}

impl Effects {
    /// Set one effect from its value (`nil` takes it out). Err for a kind it
    /// doesn't know or a value it can't use.
    fn set(&mut self, kind: &str, v: &Value) -> Result<(), String> {
        let off = v.is_null();
        match kind {
            "lowpass" => self.lowpass = if off { None } else { Some(Filter::parse(v, kind)?) },
            "highpass" => self.highpass = if off { None } else { Some(Filter::parse(v, kind)?) },
            "delay" => self.delay = if off { None } else { Some(Echo::parse(v)?) },
            "compressor" => self.compressor = if off { None } else { Some(Squash::parse(v)?) },
            "reverb" => self.reverb = if off { None } else { Some(Verb::parse(v)?) },
            _ => return Err(format!("unknown effect {kind:?} (use {})", EFFECTS.join(", "))),
        }
        Ok(())
    }

    /// `effects:` as written in config: a map of effect to its settings.
    /// (Only a map so far; a list, for effects in an order of the game's
    /// own, could be read here later.)
    fn parse(v: &Value) -> Result<(Effects, Vec<String>), String> {
        let Some(m) = v.as_object() else {
            return Err(format!("effects wants a map of effects, like {{lowpass: 800}}, not {v}"));
        };
        let mut fx = Effects::default();
        let mut notes = Vec::new();
        for (k, v) in m {
            if let Err(e) = fx.set(k, v) {
                notes.push(e);
            }
        }
        Ok((fx, notes))
    }

    pub fn json(&self) -> Value {
        json!({
            "highpass": self.highpass.map(|f| f.json()),
            "lowpass": self.lowpass.map(|f| f.json()),
            "compressor": self.compressor.map(|c| c.json()),
            "delay": self.delay.map(|d| d.json()),
            "reverb": self.reverb.map(|r| r.json()),
        })
    }

    /// The effects that are on, as `lowpass=600 delay=0.25` for the log.
    pub fn show(&self) -> String {
        let mut s = Vec::new();
        if let Some(f) = self.highpass {
            s.push(format!("highpass={}", f.freq));
        }
        if let Some(f) = self.lowpass {
            s.push(format!("lowpass={}", f.freq));
        }
        if let Some(c) = self.compressor {
            s.push(format!("compressor={}", c.threshold));
        }
        if let Some(d) = self.delay {
            s.push(format!("delay={}", d.time));
        }
        if let Some(r) = self.reverb {
            s.push(format!("reverb={}", r.room));
        }
        s.join(" ")
    }
}

/// The effects a `bus` change sets: for each, None leaves it as it is,
/// `Some(None)` takes it out and `Some(Some(..))` sets it. A change sets
/// only what it names, so it never undoes another still to come.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EffectsChange {
    pub highpass: Option<Option<Filter>>,
    pub lowpass: Option<Option<Filter>>,
    pub compressor: Option<Option<Squash>>,
    pub delay: Option<Option<Echo>>,
    pub reverb: Option<Option<Verb>>,
}

/// What a change to a bus sets, for the player that steers it: None (or a
/// send it doesn't name) stays as it is.
#[derive(Debug, Clone, Default)]
pub struct BusSteer {
    pub volume: Option<f32>,
    pub level: Option<f32>,
    pub effects: EffectsChange,
    pub sends: Sends,
}

impl EffectsChange {
    /// Every effect, as `fx` has it (a bus built or set again whole).
    pub fn all(fx: &Effects) -> EffectsChange {
        EffectsChange {
            highpass: Some(fx.highpass),
            lowpass: Some(fx.lowpass),
            compressor: Some(fx.compressor),
            delay: Some(fx.delay),
            reverb: Some(fx.reverb),
        }
    }

    /// For the page: only the effects it sets, null for one taken out.
    pub fn json(&self) -> Value {
        let mut m = Map::new();
        if let Some(f) = self.highpass {
            m.insert("highpass".into(), f.map_or(Value::Null, |f| f.json()));
        }
        if let Some(f) = self.lowpass {
            m.insert("lowpass".into(), f.map_or(Value::Null, |f| f.json()));
        }
        if let Some(c) = self.compressor {
            m.insert("compressor".into(), c.map_or(Value::Null, |c| c.json()));
        }
        if let Some(d) = self.delay {
            m.insert("delay".into(), d.map_or(Value::Null, |d| d.json()));
        }
        if let Some(r) = self.reverb {
            m.insert("reverb".into(), r.map_or(Value::Null, |r| r.json()));
        }
        Value::Object(m)
    }

    /// What `kinds` of `fx` are.
    fn of(fx: &Effects, kinds: &[String]) -> EffectsChange {
        let has = |k: &str| kinds.iter().any(|x| x == k);
        EffectsChange {
            highpass: has("highpass").then_some(fx.highpass),
            lowpass: has("lowpass").then_some(fx.lowpass),
            compressor: has("compressor").then_some(fx.compressor),
            delay: has("delay").then_some(fx.delay),
            reverb: has("reverb").then_some(fx.reverb),
        }
    }
}

impl Duck {
    fn parse(v: &Value) -> Result<Duck, String> {
        let m = match v {
            Value::String(by) => return Ok(Duck { by: by.clone(), to: 0.35, attack: 0.1, release: 0.6 }),
            Value::Object(m) => m,
            _ => return Err(format!("duck wants a bus name or {{by: voice, to: 0.35}}, not {v}")),
        };
        if let Some(n) = unknown_keys(m, &["by", "to", "attack", "release"], "duck") {
            return Err(n);
        }
        let Some(by) = m.get("by").and_then(Value::as_str) else { return Err("duck wants \"by\", the bus that makes it duck".into()) };
        Ok(Duck {
            by: by.to_string(),
            to: field(m, "to", 0.35, 0.0, 1.0)?,
            attack: field(m, "attack", 0.1, 0.0, MAX_FADE)?,
            release: field(m, "release", 0.6, 0.0, MAX_FADE)?,
        })
    }

    pub fn json(&self) -> Value {
        json!({"by": self.by, "to": self.to, "attack": self.attack, "release": self.release})
    }
}

impl BusDef {
    pub fn json(&self) -> Value {
        json!({
            "name": self.name, "parent": self.parent, "volume": self.volume, "level": self.level,
            "effects": self.effects.json(), "duck": self.duck.as_ref().map(Duck::json), "sends": self.sends, "meter": self.meter,
        })
    }
}

/// A bus as config declared it, and as the `bus` effect has changed it since.
#[derive(Debug, Clone, PartialEq)]
struct Bus {
    name: String,
    parent: Option<String>,
    volume: f32,
    effects: Effects,
    duck: Option<Duck>,
    sends: Sends,
    meter: bool,
}

/// The buses of one game, parents before their children, and the player's
/// levels for them.
#[derive(Debug, Clone)]
pub struct Buses {
    list: Vec<Bus>,
    levels: BTreeMap<String, f32>,
    /// The `buses:` value they came from, so the same one again changes nothing.
    from: Value,
}

impl Default for Buses {
    fn default() -> Buses {
        let mut b = Buses { list: Vec::new(), levels: BTreeMap::new(), from: Value::Null };
        b.list = built_in();
        b
    }
}

fn built_in() -> Vec<Bus> {
    let bus = |name: &str, parent: Option<&str>| Bus {
        name: name.into(),
        parent: parent.map(Into::into),
        volume: 1.0,
        effects: Effects::default(),
        duck: None,
        sends: Sends::new(),
        meter: false,
    };
    vec![bus(MASTER, None), bus(MUSIC, Some(MASTER)), bus(SOUND, Some(MASTER))]
}

/// `sends` as written: a map of bus name to its amount, 0 to 4 (`nil` is 0).
fn parse_sends(v: &Value) -> Result<Sends, String> {
    let Some(m) = v.as_object() else {
        return Err(format!("sends wants a map of bus names to amounts, like {{room: 0.3}}, not {v}"));
    };
    m.iter().map(|(k, v)| Ok((k.clone(), if v.is_null() { 0.0 } else { num_of(v, &format!("sends to {k:?}"), 0.0, 4.0)? }))).collect()
}

/// The bus changes a `bus` effect asks for: the volume, the effects and the sends it names.
struct Change {
    name: String,
    volume: Option<f32>,
    effects: Vec<(String, Value)>,
    sends: Sends,
    fade: f32,
    at: Option<f32>,
}

impl Buses {
    pub fn has(&self, name: &str) -> bool {
        self.list.iter().any(|b| b.name == name)
    }

    fn get(&self, name: &str) -> Option<&Bus> {
        self.list.iter().find(|b| b.name == name)
    }

    /// The player's level for a bus (1 until a `volume` effect sets it).
    pub fn level(&self, name: &str) -> f32 {
        self.levels.get(name).copied().unwrap_or(1.0)
    }

    /// The levels a `volume` effect has set, as `master 0.8 music 0.5` (the
    /// three built-in ones always, then any others set).
    pub fn show_levels(&self) -> String {
        let mut names: Vec<&str> = vec![MASTER, MUSIC, SOUND];
        names.extend(self.levels.keys().map(String::as_str).filter(|k| ![MASTER, MUSIC, SOUND].contains(k)));
        names.iter().map(|n| format!("{n} {}", self.level(n))).collect::<Vec<_>>().join(" ")
    }

    fn def(&self, b: &Bus) -> BusDef {
        BusDef { name: b.name.clone(), parent: b.parent.clone(), volume: b.volume, level: self.level(&b.name), effects: b.effects, duck: b.duck.clone(), sends: b.sends.clone(), meter: b.meter }
    }

    /// The buses whose levels the game reads.
    pub fn metered(&self) -> impl Iterator<Item = &str> {
        self.list.iter().filter(|b| b.meter).map(|b| b.name.as_str())
    }

    /// Every bus, parents first, as the player builds them.
    pub fn defs(&self) -> Vec<BusDef> {
        self.list.iter().map(|b| self.def(b)).collect()
    }

    /// Is `a` the bus `b`, or under it?
    fn under(&self, a: &str, b: &str) -> bool {
        let mut cur = Some(a.to_string());
        while let Some(c) = cur {
            if c == b {
                return true;
            }
            cur = self.get(&c).and_then(|x| x.parent.clone());
        }
        false
    }

    /// Does what plays on `a` reach `b`, through parents and sends?
    fn reaches(&self, a: &str, b: &str) -> bool {
        let mut seen: Vec<&str> = Vec::new();
        let mut next = vec![a];
        while let Some(n) = next.pop() {
            if n == b {
                return true;
            }
            if seen.contains(&n) {
                continue;
            }
            seen.push(n);
            if let Some(x) = self.get(n) {
                next.extend(x.parent.as_deref());
                next.extend(x.sends.keys().map(String::as_str));
            }
        }
        false
    }

    /// Why bus `from` can't send to `to`, if it can't.
    fn bad_send(&self, from: &str, to: &str) -> Option<String> {
        if from == to {
            Some("can't send to itself".into())
        } else if !self.has(to) {
            Some(format!("sends to {to:?}, which is no bus (use one of config's buses)"))
        } else if self.reaches(to, from) {
            Some(format!("can't send to {to:?}, which plays into it (the sound would go round in a loop)"))
        } else {
            None
        }
    }

    /// config()'s `buses:` (nil or a map of bus name to `{parent volume
    /// effects duck sends meter}`). Returns the commands (the whole set of buses, when
    /// it changed) and notes for whatever it could not use. The buses start
    /// again from config (the `bus` effect's changes go); the player's
    /// levels stay.
    pub fn configure(&mut self, v: &Value) -> (Vec<Cmd>, Vec<String>) {
        if *v == self.from {
            return (Vec::new(), Vec::new());
        }
        let mut notes = Vec::new();
        let mut decl: Vec<(String, Map<String, Value>)> = Vec::new();
        match v {
            Value::Null => {}
            Value::Object(m) => {
                for (name, spec) in m {
                    match spec {
                        Value::Object(s) => decl.push((name.clone(), s.clone())),
                        Value::Null => decl.push((name.clone(), Map::new())),
                        _ => notes.push(format!("buses: {name:?} wants a map like {{parent: sound}}, not {spec}")),
                    }
                }
            }
            _ => notes.push(format!("buses wants a map of bus names, like {{voice: {{parent: sound}}}}, not {v}")),
        }
        let mut list = built_in();
        let names: Vec<String> = decl.iter().map(|(n, _)| n.clone()).collect();
        let known = |n: &str| [MASTER, MUSIC, SOUND].contains(&n) || names.iter().any(|x| x == n);
        // Read each bus, then place them parents first; a bus whose parent
        // is unknown, or one of its own children, hangs under master.
        let mut read: Vec<Bus> = Vec::new();
        for (name, s) in &decl {
            let what = format!("bus {name:?}");
            if let Some(n) = unknown_keys(s, &["parent", "volume", "effects", "duck", "sends", "meter"], &what) {
                notes.push(n);
            }
            let built = [MASTER, MUSIC, SOUND].contains(&name.as_str());
            let parent = match s.get("parent") {
                None | Some(Value::Null) => None,
                Some(_) if built => {
                    notes.push(format!("{what}: a built-in bus keeps its parent"));
                    None
                }
                Some(Value::String(p)) if known(p) && p != name => Some(p.clone()),
                Some(Value::String(p)) if p == name => {
                    notes.push(format!("{what}: a bus can't be its own parent; it hangs under master"));
                    None
                }
                Some(p) => {
                    notes.push(format!("{what}: parent {p} is no bus (use master, music, sound or one of buses)"));
                    None
                }
            };
            let volume = field(s, "volume", 1.0, 0.0, 4.0).unwrap_or_else(|e| {
                notes.push(format!("{what}: {e}"));
                1.0
            });
            let effects = match s.get("effects") {
                None | Some(Value::Null) => Effects::default(),
                Some(e) => match Effects::parse(e) {
                    Ok((fx, ns)) => {
                        notes.extend(ns.into_iter().map(|n| format!("{what}: {n}")));
                        fx
                    }
                    Err(e) => {
                        notes.push(format!("{what}: {e}"));
                        Effects::default()
                    }
                },
            };
            let duck = match s.get("duck") {
                None | Some(Value::Null) => None,
                Some(d) => match Duck::parse(d) {
                    Ok(d) if known(&d.by) => Some(d),
                    Ok(d) => {
                        notes.push(format!("{what}: duck by {:?}, which is no bus", d.by));
                        None
                    }
                    Err(e) => {
                        notes.push(format!("{what}: {e}"));
                        None
                    }
                },
            };
            let sends = match s.get("sends") {
                None | Some(Value::Null) => Sends::new(),
                Some(v) => parse_sends(v).unwrap_or_else(|e| {
                    notes.push(format!("{what}: {e}"));
                    Sends::new()
                }),
            };
            let meter = match s.get("meter") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                Some(v) => {
                    notes.push(format!("{what}: meter wants true or false, not {v}"));
                    false
                }
            };
            let parent = if built { list.iter().find(|b| b.name == *name).and_then(|b| b.parent.clone()) } else { Some(parent.unwrap_or_else(|| MASTER.into())) };
            read.push(Bus { name: name.clone(), parent, volume, effects, duck, sends, meter });
        }
        // Built-in ones in place, then the game's, each after its parent.
        for b in read.iter().filter(|b| [MASTER, MUSIC, SOUND].contains(&b.name.as_str())) {
            if let Some(slot) = list.iter_mut().find(|x| x.name == b.name) {
                *slot = b.clone();
            }
        }
        let mut rest: Vec<Bus> = read.into_iter().filter(|b| ![MASTER, MUSIC, SOUND].contains(&b.name.as_str())).collect();
        rest.sort_by(|a, b| a.name.cmp(&b.name));
        while !rest.is_empty() {
            let i = rest.iter().position(|b| list.iter().any(|x| Some(&x.name) == b.parent.as_ref()));
            match i {
                Some(i) => list.push(rest.remove(i)),
                None => {
                    // What is left hangs from each other in a loop.
                    let mut b = rest.remove(0);
                    notes.push(format!("bus {:?}: its parents go round in a loop; it hangs under master", b.name));
                    b.parent = Some(MASTER.into());
                    list.push(b);
                }
            }
        }
        self.list = list;
        // A bus ducked by itself, or by one above it, would never come back;
        // one ducked by a bus under it would duck what ducks it.
        let bad: Vec<(String, String, &str)> = self
            .list
            .iter()
            .filter_map(|b| {
                let d = b.duck.as_ref()?;
                let why = if self.under(&b.name, &d.by) {
                    "which it plays through"
                } else if self.under(&d.by, &b.name) {
                    "which plays through it"
                } else {
                    return None;
                };
                Some((b.name.clone(), d.by.clone(), why))
            })
            .collect();
        for (name, by, why) in bad {
            notes.push(format!("bus {name:?}: can't duck by {by:?}, {why}"));
            if let Some(b) = self.list.iter_mut().find(|b| b.name == name) {
                b.duck = None;
            }
        }
        // The sends go in one by one, so the one that would close a loop is the one refused.
        let sends: Vec<(String, Sends)> = self.list.iter_mut().map(|b| (b.name.clone(), std::mem::take(&mut b.sends))).collect();
        for (name, sends) in sends {
            for (to, amount) in sends {
                if let Some(why) = self.bad_send(&name, &to) {
                    notes.push(format!("bus {name:?}: {why}"));
                } else if let Some(b) = self.list.iter_mut().find(|b| b.name == name) {
                    b.sends.insert(to, amount);
                }
            }
        }
        self.from = v.clone();
        (vec![Cmd::Buses(self.defs())], notes)
    }

    /// A `volume` effect's map: the player's levels for the buses it names
    /// (0 to 1). Returns the commands for the buses that changed and a note
    /// for anything it could not use.
    pub fn volume(&mut self, m: &Value) -> (Vec<Cmd>, Option<String>) {
        let Some(m) = m.as_object() else {
            return (Vec::new(), Some(format!("volume wants a map of levels, like {{\"music\" 0.5}}: {m}")));
        };
        let mut bad = Vec::new();
        let mut changed = Vec::new();
        for (k, v) in m {
            if !self.has(k) {
                bad.push(format!("{k:?} (use master, music, sound or a bus from config's buses)"));
                continue;
            }
            match v.as_f64().filter(|v| v.is_finite()) {
                Some(v) => {
                    let v = (v as f32).clamp(0.0, 1.0);
                    if self.level(k) != v {
                        self.levels.insert(k.clone(), v);
                        changed.push(k.clone());
                    }
                }
                None => bad.push(format!("{k:?} wants a number from 0 to 1, not {v}")),
            }
        }
        let out = self
            .list
            .iter()
            .filter(|b| changed.contains(&b.name))
            .map(|b| Cmd::Bus { name: b.name.clone(), volume: None, level: Some(self.level(&b.name)), effects: EffectsChange::default(), sends: Sends::new(), fade: 0.0, at: None })
            .collect();
        (out, (!bad.is_empty()).then(|| format!("volume: {}", bad.join("; "))))
    }

    fn change_of(e: &Value) -> Result<Change, String> {
        let name = match e.get("bus") {
            Some(Value::String(s)) => s.clone(),
            v => return Err(format!("bus wants a bus name, not {}", v.unwrap_or(&Value::Null))),
        };
        let m = e.as_object().into_iter().flatten();
        let mut c = Change { name, volume: None, effects: Vec::new(), sends: Sends::new(), fade: 0.0, at: None };
        for (k, v) in m {
            match k.as_str() {
                "bus" => {}
                "volume" => c.volume = Some(num_of(v, "volume", 0.0, 4.0)?),
                "fade" => c.fade = num_of(v, "fade", 0.0, MAX_FADE)?,
                "at" => c.at = Some(num_of(v, "at", 0.0, MAX_AT)?),
                "sends" => c.sends = parse_sends(v)?,
                kind if EFFECTS.contains(&kind) => c.effects.push((kind.to_string(), v.clone())),
                other => return Err(format!("bus: unknown {other:?} (use volume, {}, sends, fade or at)", EFFECTS.join(", "))),
            }
        }
        Ok(c)
    }

    /// A `bus` effect: change a bus's volume, effects and sends live. Returns the
    /// command, when something changed, and what changed for the log
    /// (`world lowpass=600`); Err says what is wrong with the effect.
    pub fn change(&mut self, e: &Value) -> Result<Option<(Cmd, String)>, String> {
        let c = Self::change_of(e)?;
        if let Some(why) = c.sends.keys().filter(|_| self.has(&c.name)).find_map(|to| self.bad_send(&c.name, to)) {
            return Err(format!("bus {:?}: {why}", c.name));
        }
        let Some(was) = self.list.iter_mut().find(|b| b.name == c.name) else {
            return Err(format!("bus {:?} is no bus (use master, music, sound or one of config's buses)", c.name));
        };
        let mut b = was.clone();
        if let Some(v) = c.volume {
            b.volume = v;
        }
        for (k, v) in &c.effects {
            b.effects.set(k, v).map_err(|e| format!("bus {:?}: {e}", c.name))?;
        }
        b.sends.extend(c.sends.clone());
        if b == *was {
            return Ok(None);
        }
        let mut log = vec![b.name.clone()];
        if c.volume.is_some() {
            log.push(format!("volume={}", b.volume));
        }
        for (k, _) in &c.effects {
            let on = b.effects.show();
            let shown = on.split(' ').find(|s| s.starts_with(&format!("{k}="))).map_or(format!("{k}=off"), str::to_string);
            log.push(shown);
        }
        log.extend(c.sends.iter().map(|(to, amount)| format!("sends.{to}={amount}")));
        if c.fade > 0.0 {
            log.push(format!("fade={}", c.fade));
        }
        let kinds: Vec<String> = c.effects.iter().map(|(k, _)| k.clone()).collect();
        let cmd = Cmd::Bus { name: b.name.clone(), volume: c.volume.map(|_| b.volume), level: None, effects: EffectsChange::of(&b.effects, &kinds), sends: c.sends, fade: c.fade, at: c.at };
        *was = b;
        Ok(Some((cmd, log.join(" "))))
    }

    /// The bus a sound or music names, or its default; a note when it names
    /// one that isn't there (it then plays on the default).
    pub fn route(&self, e: &Value, default: &str) -> (String, Option<String>) {
        match e.get("bus") {
            None | Some(Value::Null) => (default.into(), None),
            Some(Value::String(b)) if self.has(b) => (b.clone(), None),
            Some(b) => (default.into(), Some(format!("bus {b} is no bus (use master, music, sound or one of config's buses); it plays on {default}"))),
        }
    }

    /// Every level the player set, by bus (for tests and logs).
    pub fn levels(&self) -> &BTreeMap<String, f32> {
        &self.levels
    }

    /// The bus each bus hangs from, by name (for players that count what
    /// plays under a bus).
    pub fn parents(&self) -> HashMap<String, Option<String>> {
        self.list.iter().map(|b| (b.name.clone(), b.parent.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(b: &Buses) -> Vec<(String, Option<String>)> {
        b.defs().into_iter().map(|d| (d.name, d.parent)).collect()
    }

    #[test]
    fn built_in_buses_are_always_there() {
        let b = Buses::default();
        let n = names(&b);
        assert_eq!(n[0], ("master".into(), None));
        assert!(n.contains(&("music".into(), Some("master".into()))) && n.contains(&("sound".into(), Some("master".into()))));
    }

    #[test]
    fn config_buses_hang_parents_first() {
        let mut b = Buses::default();
        let (cmds, notes) = b.configure(&json!({
            "zz": {"parent": "voice"},
            "voice": {"parent": "sound", "volume": 0.5},
            "world": {"effects": {"lowpass": 800, "delay": {"time": 0.5}}},
        }));
        assert!(notes.is_empty(), "{notes:?}");
        assert!(matches!(&cmds[..], [Cmd::Buses(_)]));
        let n = names(&b);
        let pos = |x: &str| n.iter().position(|(a, _)| a == x).unwrap();
        assert!(pos("sound") < pos("voice") && pos("voice") < pos("zz"));
        assert_eq!(n[pos("world")].1.as_deref(), Some("master"), "a bus with no parent hangs under master");
        let w = b.defs().into_iter().find(|d| d.name == "world").unwrap();
        assert_eq!(w.effects.lowpass, Some(Filter { freq: 800.0, q: DEFAULT_Q }));
        assert_eq!(w.effects.delay, Some(Echo { time: 0.5, feedback: 0.3, mix: 0.3 }));
        let mut c = Buses::default();
        let (_, notes) = c.configure(&json!({"hall": {"effects": {"reverb": {"room": 0.8, "mix": 0.4}, "compressor": -18}}}));
        assert!(notes.is_empty(), "{notes:?}");
        let h = c.defs().into_iter().find(|d| d.name == "hall").unwrap();
        assert_eq!(h.effects.reverb, Some(Verb { room: 0.8, damp: 0.5, mix: 0.4 }));
        assert_eq!(h.effects.compressor, Some(Squash { threshold: -18.0, knee: 30.0, ratio: 12.0, attack: 0.003, release: 0.25 }));
        assert_eq!(h.effects.show(), "compressor=-18 reverb=0.8");
        // The same buses again: nothing to do.
        let (cmds, _) = b.configure(&json!({
            "zz": {"parent": "voice"},
            "voice": {"parent": "sound", "volume": 0.5},
            "world": {"effects": {"lowpass": 800, "delay": {"time": 0.5}}},
        }));
        assert!(cmds.is_empty());
    }

    #[test]
    fn bad_config_is_noted_and_the_rest_kept() {
        let mut b = Buses::default();
        let (_, notes) = b.configure(&json!({
            "a": {"parent": "nowhere", "fx": 1},
            "b": {"parent": "c"}, "c": {"parent": "b"},
            "d": {"effects": [{"lowpass": 800}]},
            "e": {"effects": {"wobble": 3}},
            "music": {"parent": "sound", "duck": {"by": "master"}},
            "sound": {"duck": {"by": "ghost"}},
            "f": {"parent": "f"},
            "g": {"duck": "h"}, "h": {"parent": "g"},
        }));
        let all = notes.join("\n");
        for want in ["unknown fx", "parent \"nowhere\" is no bus", "loop", "effects wants a map", "unknown effect \"wobble\"", "keeps its parent", "which it plays through", "\"ghost\", which is no bus", "own parent", "which plays through it"] {
            assert!(all.contains(want), "{want}: {all}");
        }
        let n = names(&b);
        for x in ["a", "b", "c", "d", "e"] {
            assert!(n.iter().any(|(a, _)| a == x), "{x} kept");
        }
        assert!(b.defs().iter().all(|d| d.duck.is_none()));
    }

    #[test]
    fn levels_are_bus_gains() {
        let mut b = Buses::default();
        b.configure(&json!({"voice": {"volume": 0.5}}));
        let (cmds, note) = b.volume(&json!({"voice": 0.5, "music": 0.25, "nope": 1}));
        assert!(note.unwrap().contains("\"nope\""));
        assert_eq!(cmds.len(), 2);
        assert!(cmds.iter().any(|c| matches!(c, Cmd::Bus { name, level: Some(l), volume: None, .. } if name == "voice" && *l == 0.5)));
        assert!(cmds.iter().any(|c| matches!(c, Cmd::Bus { name, level: Some(l), .. } if name == "music" && *l == 0.25)));
        assert!(cmds.iter().all(|c| matches!(c, Cmd::Bus { effects, .. } if *effects == EffectsChange::default())), "a level changes no effect");
        let v = b.defs().into_iter().find(|d| d.name == "voice").unwrap();
        assert_eq!((v.volume, v.level), (0.5, 0.5));
        // Out of range clamps: music at 2 is 1, a change back.
        assert!(matches!(&b.volume(&json!({"music": 2})).0[..], [Cmd::Bus { level: Some(l), .. }] if *l == 1.0));
        assert_eq!(b.show_levels(), "master 1 music 1 sound 1 voice 0.5");
        assert!(b.volume(&json!({"voice": 0.5})).0.is_empty(), "the same level again changes nothing");
    }

    #[test]
    fn bus_effect_changes_live() {
        let mut b = Buses::default();
        b.configure(&json!({"world": {}}));
        let (c, log) = b.change(&json!({"bus": "world", "lowpass": 600, "fade": 0.4})).unwrap().unwrap();
        assert_eq!(log, "world lowpass=600 fade=0.4");
        match c {
            Cmd::Bus { name, effects, fade, volume, level, .. } => {
                assert_eq!((name.as_str(), fade), ("world", 0.4));
                assert_eq!(effects.lowpass.unwrap().unwrap().freq, 600.0);
                assert_eq!((effects.highpass, effects.delay, volume, level), (None, None, None, None), "only what it names");
                assert_eq!(effects.json(), json!({"lowpass": {"freq": 600.0, "q": DEFAULT_Q}}));
            }
            _ => panic!("{c:?}"),
        }
        assert!(b.change(&json!({"bus": "world", "lowpass": 600})).unwrap().is_none(), "no change");
        let (c, log) = b.change(&json!({"bus": "world", "lowpass": null, "volume": 0.5})).unwrap().unwrap();
        assert_eq!(log, "world volume=0.5 lowpass=off");
        assert!(matches!(c, Cmd::Bus { volume: Some(v), effects, .. } if v == 0.5 && effects.lowpass == Some(None) && effects.json() == json!({"lowpass": null})));
        assert!(b.change(&json!({"bus": "ghost", "volume": 1})).unwrap_err().contains("no bus"));
        assert!(b.change(&json!({"bus": "world", "wobble": 1})).unwrap_err().contains("unknown \"wobble\""));
        assert!(b.change(&json!({"bus": "world", "lowpass": "low"})).unwrap_err().contains("lowpass wants a number"));
    }

    #[test]
    fn routes_to_named_buses() {
        let mut b = Buses::default();
        b.configure(&json!({"voice": {}}));
        assert_eq!(b.route(&json!({"sound": "x", "bus": "voice"}), SOUND), ("voice".into(), None));
        assert_eq!(b.route(&json!({"sound": "x"}), SOUND), ("sound".into(), None));
        let (bus, note) = b.route(&json!({"sound": "x", "bus": "nope"}), SOUND);
        assert_eq!(bus, "sound");
        assert!(note.unwrap().contains("plays on sound"));
    }

    #[test]
    fn sends_never_make_a_loop() {
        let mut b = Buses::default();
        let (_, notes) = b.configure(&json!({
            "room": {"parent": "sound", "sends": {"echo": 0.5, "a": 1}},
            "echo": {},
            "a": {"parent": "sound", "sends": {"room": 0.3, "a": 1, "ghost": 1}},
            "b": {"parent": "a", "sends": {"room": 9, "a": 0.5}},
            "c": {"sends": "room"},
            "sound": {"sends": {"b": 1}},
        }));
        let all = notes.join("\n");
        // A bus and the ones under it, itself, one that isn't there; and of a
        // and room, each sending to the other, the second is refused.
        for want in ["\"sound\": can't send to \"b\"", "\"a\": can't send to itself", "\"ghost\", which is no bus", "\"room\": can't send to \"a\"", "\"c\": sends wants a map"] {
            assert!(all.contains(want), "{want}: {all}");
        }
        assert_eq!(notes.len(), 5, "{all}");
        let sends = |b: &Buses, n: &str| b.get(n).unwrap().sends.clone();
        assert_eq!(sends(&b, "a"), Sends::from([("room".into(), 0.3)]));
        assert_eq!(sends(&b, "b"), Sends::from([("a".into(), 0.5), ("room".into(), 4.0)]), "clamped; its parent is fine");
        let room = b.defs().into_iter().find(|d| d.name == "room").unwrap();
        assert_eq!(room.json()["sends"], json!({"echo": 0.5}));
        // Live: only what it names, and never round.
        let (c, log) = b.change(&json!({"bus": "a", "sends": {"echo": 0.25}, "fade": 0.5})).unwrap().unwrap();
        assert_eq!(log, "a sends.echo=0.25 fade=0.5");
        assert!(matches!(&c, Cmd::Bus { sends, volume: None, .. } if *sends == Sends::from([("echo".into(), 0.25)])));
        assert_eq!(c.to_json()["sends"], json!({"echo": 0.25}));
        assert!(b.change(&json!({"bus": "a", "sends": {"echo": 0.25}})).unwrap().is_none(), "no change");
        assert!(b.change(&json!({"bus": "echo", "sends": {"b": 1}})).unwrap_err().contains("loop"));
        // Turned off, it may still be fading: the way back stays closed.
        b.change(&json!({"bus": "a", "sends": {"echo": null}})).unwrap().unwrap();
        assert_eq!(sends(&b, "a")["echo"], 0.0);
        assert!(b.change(&json!({"bus": "echo", "sends": {"a": 1}})).unwrap_err().contains("loop"));
        assert!(b.change(&json!({"bus": "ghost", "sends": {"a": 1}})).unwrap_err().contains("\"ghost\" is no bus"));
    }

    #[test]
    fn meters_are_opt_in() {
        let mut b = Buses::default();
        assert_eq!(b.metered().count(), 0);
        let (_, notes) = b.configure(&json!({"voice": {"meter": true}, "master": {"meter": true}, "world": {"meter": false}, "x": {"meter": 3}}));
        assert_eq!(notes, ["bus \"x\": meter wants true or false, not 3"]);
        assert_eq!(b.metered().collect::<Vec<_>>(), ["master", "voice"]);
        assert!(b.defs().iter().all(|d| d.json()["meter"] == d.meter));
        assert_eq!(Level::of(0.5, 2.0, 8), Level { peak: 0.5, rms: 0.5 });
        assert_eq!(Level::of(0.0, 0.0, 0), Level::default());
    }

    #[test]
    fn json_for_the_page() {
        let mut b = Buses::default();
        b.configure(&json!({"music": {"duck": "voice"}, "voice": {"effects": {"highpass": {"freq": 200, "q": 2}}}}));
        let defs: Vec<Value> = b.defs().iter().map(BusDef::json).collect();
        let music = defs.iter().find(|d| d["name"] == "music").unwrap();
        assert_eq!(music["duck"], json!({"by": "voice", "to": 0.35f32, "attack": 0.1f32, "release": 0.6f32}));
        let voice = defs.iter().find(|d| d["name"] == "voice").unwrap();
        assert_eq!(voice["effects"]["highpass"], json!({"freq": 200.0, "q": 2.0}));
        assert_eq!(voice["effects"]["lowpass"], Value::Null);
    }
}
