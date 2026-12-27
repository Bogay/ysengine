//! The audio buses on the desktop (#910): what crates/gay-formats/src/audio_buses.rs
//! decides, played with rodio. Each bus is a rodio mixer of its own whose
//! output runs through the bus's effects (highpass, lowpass, compressor,
//! delay, reverb, in that order), its gain and its ducking, into its parent's mixer; `master` goes
//! into the device's (or, for `movie`, the offline) mixer. A bus with sends
//! also plays, at each send's own amount, into the buses it names: the first
//! that asks for a frame of a bus (its parent, or a bus it sends to) has it
//! worked out, and the others take the same frame, so nothing is late. The filters and
//! the echo are crates/gay-dsp's, the same maths as the browser's Web Audio
//! nodes (web/audio.js).
//!
//! What the engine asks of a bus (a new gain or new effects, ramped over a
//! fade, now or at a time on the audio clock) reaches the audio thread
//! through the bus's [`BusCtl`], as a voice's changes do through its `Ctl`
//! (crates/gay-desktop/src/audio.rs). Every sound added to a bus counts
//! itself on that bus and the ones above it while it plays, which is what
//! a ducked bus listens for.

use crate::audio_record::{Recording, Tap};
use crate::audio_rules::{BusDef, BusSteer, EffectsChange, SOUND, Sends};
use gay_dsp::{Compressor, Delay, Ramp, Reverb, Room, Squash, Svf};
use gay_formats::audio_buses::{Level, MASTER, MAX_DELAY};
use rodio::mixer::{Mixer, MixerSource};
use rodio::source::Source;
use rodio::{ChannelCount, Sample, SampleRate};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The shortest ramp: a change this fast doesn't click.
const MIN_RAMP: f64 = 0.01;
/// Where a highpass does nothing: it opens (and closes) from here.
const HIGHPASS_OFF: f64 = 10.0;
/// Where a lowpass does nothing (then it stops), as a part of the sample
/// rate: also the highest cutoff either filter takes, as in the browser.
const LOWPASS_OFF: f64 = 0.45;

/// What the engine wants of a bus, read by the audio thread.
#[derive(Default)]
pub struct BusCtl {
    seq: AtomicU32,
    changes: Mutex<Vec<Msg>>,
    /// Sounds playing on this bus or a bus under it.
    active: AtomicU32,
    /// The game reads its level: the samples since it last did, and what it read.
    metered: AtomicBool,
    heard: Mutex<(Heard, Level)>,
    /// The bus was built again (another parent): this one ends.
    removed: AtomicBool,
}

/// The samples a meter has heard: the highest, the sum of their squares, how many.
#[derive(Default, Clone, Copy)]
struct Heard {
    peak: f64,
    sum: f64,
    n: u64,
}

/// A bus passes on what its meter heard every so many frames: a part of the
/// shortest tick (a 60th of a second is 800 frames at 48 kHz).
const METER_FRAMES: u64 = 16;

/// A change to a bus: new targets for what it names (the game's volume,
/// the player's level, effects, sends), ramped over `fade` from `at` on the audio
/// clock (None: at once), or its ducking, the buses that send to it,
/// or a recording to make of it.
enum Msg {
    /// `snap`: no ramp at all (a bus just built takes its settings at once).
    /// `lines` and `rooms`: a delay's lines and a reverb's state, made on
    /// the engine's thread the first time a bus needs them.
    Set { at: Option<f64>, to: BusSteer, fade: f32, snap: bool, lines: Option<Vec<Delay>>, rooms: Option<Vec<Reverb>> },
    Duck(Option<DuckLink>),
    From(Vec<Arc<Mutex<Bus>>>),
    Tap(Tap),
}

impl Msg {
    fn at(&self) -> f64 {
        match self {
            Msg::Set { at, .. } => at.unwrap_or(0.0),
            Msg::Duck(_) | Msg::From(_) | Msg::Tap(_) => 0.0,
        }
    }

    /// A newer change `m` that comes sooner takes what it sets out of this
    /// later one, as Web Audio's cancelAndHoldAtTime does in the browser.
    fn give_way(&mut self, m: &Msg) {
        if let (Msg::Set { to, .. }, Msg::Set { to: newer, .. }) = (self, m) {
            let BusSteer { volume, level, effects, sends } = to;
            let BusSteer { volume: v2, level: l2, effects: e2, sends: s2 } = newer;
            sends.retain(|bus, _| !s2.contains_key(bus));
            if v2.is_some() {
                *volume = None;
            }
            if l2.is_some() {
                *level = None;
            }
            if e2.highpass.is_some() {
                effects.highpass = None;
            }
            if e2.lowpass.is_some() {
                effects.lowpass = None;
            }
            if e2.delay.is_some() {
                effects.delay = None;
            }
            if e2.compressor.is_some() {
                effects.compressor = None;
            }
            if e2.reverb.is_some() {
                effects.reverb = None;
            }
        }
    }
}

/// A ducked bus's link to the bus it listens to.
struct DuckLink {
    by: Arc<BusCtl>,
    to: f32,
    attack: f32,
    release: f32,
}

impl BusCtl {
    fn send(&self, m: Msg) {
        self.changes.lock().unwrap_or_else(|e| e.into_inner()).push(m);
        self.seq.fetch_add(1, Ordering::Release);
    }

    /// How loud the bus was since the last call. When the mixer made nothing
    /// since (the device takes sound in bigger lots than a tick), as then.
    fn level(&self) -> Level {
        let mut h = self.heard.lock().unwrap_or_else(|e| e.into_inner());
        let (heard, last) = &mut *h;
        if heard.n > 0 {
            *last = Level::of(heard.peak, heard.sum, heard.n);
            *heard = Heard::default();
        }
        *last
    }

    /// Sounds playing on the bus or under it now.
    pub fn active(&self) -> u32 {
        self.active.load(Ordering::Relaxed)
    }
}

/// One bus as the engine keeps it.
struct Node {
    mixer: Mixer,
    ctl: Arc<BusCtl>,
    bus: Arc<Mutex<Bus>>,
    parent: Option<String>,
    /// The buses it sends to, or did since the buses were built.
    sends: Vec<String>,
    /// Delay lines, and a reverb's state, have been sent (once on, they stay).
    lines: bool,
    rooms: bool,
}

/// Every bus of one game's audio, by name.
pub struct Graph {
    nodes: HashMap<String, Node>,
    root: Mixer,
    channels: ChannelCount,
    rate: SampleRate,
    clock: Arc<AtomicU64>,
}

impl Graph {
    /// The built-in buses (master, and music and sound under it), into `root`.
    pub fn new(root: Mixer, channels: ChannelCount, rate: SampleRate, clock: Arc<AtomicU64>) -> Graph {
        let mut g = Graph { nodes: HashMap::new(), root, channels, rate, clock };
        g.define(&crate::audio_rules::Buses::default().defs());
        g
    }

    /// Delay lines for every channel, long enough for any `delay`.
    fn lines(&self) -> Vec<Delay> {
        (0..self.channels.get()).map(|_| Delay::new(f64::from(MAX_DELAY) + 0.01, f64::from(self.rate.get()))).collect()
    }

    /// Build the buses, parents first: a new one, or one with another
    /// parent, gets a new mixer (what played on the old one stops); the
    /// rest take the new gain and effects at once.
    pub fn define(&mut self, defs: &[BusDef]) {
        // A bus under one built again is built again too: its old output
        // went into the old one's mixer.
        let mut rebuilt: Vec<String> = Vec::new();
        for d in defs {
            let same = self.nodes.get(&d.name).is_some_and(|n| n.parent == d.parent)
                && !d.parent.as_ref().is_some_and(|p| rebuilt.contains(p));
            if !same {
                rebuilt.push(d.name.clone());
                if let Some(old) = self.nodes.remove(&d.name) {
                    old.ctl.removed.store(true, Ordering::Relaxed);
                }
                let into = match d.parent.as_deref().and_then(|p| self.nodes.get(p)) {
                    Some(p) => p.mixer.clone(),
                    None => self.root.clone(),
                };
                let (mixer, src) = rodio::mixer::mixer(self.channels, self.rate);
                let ctl = Arc::new(BusCtl::default());
                let now = Now { frames: self.clock.clone(), rate: self.rate.get() };
                let bus = Arc::new(Mutex::new(Bus::new(d.name.clone(), src, ctl.clone(), now)));
                into.add(BusOut { bus: bus.clone(), ctl: ctl.clone(), channels: self.channels, rate: self.rate, out: vec![0.0; usize::from(self.channels.get())], ch: 0 });
                self.nodes.insert(d.name.clone(), Node { mixer, ctl, bus, parent: d.parent.clone(), sends: Vec::new(), lines: false, rooms: false });
            }
            if let Some(n) = self.nodes.get(&d.name) {
                n.ctl.metered.store(d.meter, Ordering::Relaxed);
            }
            // A send this config doesn't have heads for none, where it starts if it comes back.
            let mut sends: Sends = self.nodes.get(&d.name).into_iter().flat_map(|n| &n.sends).map(|s| (s.clone(), 0.0)).collect();
            sends.extend(d.sends.clone());
            let to = BusSteer { volume: Some(d.volume), level: Some(d.level), effects: EffectsChange::all(&d.effects), sends };
            self.send(&d.name, to, 0.0, !same, None);
        }
        // Link every bus to the ones that send to it now (one dropped from
        // config plays on, but sends nowhere).
        for (name, n) in &mut self.nodes {
            n.sends = defs.iter().find(|d| d.name == *name).map(|d| d.sends.keys().cloned().collect()).unwrap_or_default();
        }
        for name in self.nodes.keys() {
            self.link(name);
        }
        // Link the ducked buses to the ones they listen to (rebuilt or not).
        for d in defs {
            let link = d.duck.as_ref().and_then(|k| {
                let by = self.nodes.get(&k.by)?.ctl.clone();
                Some(DuckLink { by, to: k.to, attack: k.attack, release: k.release })
            });
            if let Some(n) = self.nodes.get(&d.name) {
                n.ctl.send(Msg::Duck(link));
            }
        }
    }

    /// Record what bus `name` plays, from now, up to `secs` seconds.
    pub fn record(&self, name: &str, secs: f64) -> Option<Recording> {
        let n = self.nodes.get(name)?;
        let (tap, recording) = crate::audio_record::start(self.rate.get(), self.channels.get(), secs);
        n.ctl.send(Msg::Tap(tap));
        Some(recording)
    }

    /// How loud bus `name` was since the last call.
    pub fn level(&self, name: &str) -> Level {
        self.nodes.get(name).map(|n| n.ctl.level()).unwrap_or_default()
    }

    /// Tell bus `name` which buses send to it.
    fn link(&self, name: &str) {
        let Some(to) = self.nodes.get(name) else { return };
        let mut from: Vec<(&String, &Node)> = self.nodes.iter().filter(|(_, n)| n.sends.iter().any(|s| s == name)).collect();
        // Always added up in one order: a sum of floats depends on it.
        from.sort_by_key(|(from, _)| *from);
        to.ctl.send(Msg::From(from.into_iter().map(|(_, n)| n.bus.clone()).collect()));
    }

    /// Ramp what a bus change names (volume, level, effects, sends) over
    /// `fade` seconds, from `at` on the audio clock (None: now).
    pub fn steer(&mut self, name: &str, to: BusSteer, fade: f32, at: Option<f64>) {
        let Some(n) = self.nodes.get_mut(name) else { return };
        let new: Vec<String> = to.sends.keys().filter(|s| !n.sends.contains(s)).cloned().collect();
        n.sends.extend(new.iter().cloned());
        self.send(name, to, fade, false, at);
        for s in new {
            self.link(&s);
        }
    }

    fn send(&mut self, name: &str, to: BusSteer, fade: f32, snap: bool, at: Option<f64>) {
        let effects = &to.effects;
        let want_lines = matches!(effects.delay, Some(Some(_))) && self.nodes.get(name).is_some_and(|n| !n.lines);
        let lines = want_lines.then(|| self.lines());
        let want_rooms = matches!(effects.reverb, Some(Some(_))) && self.nodes.get(name).is_some_and(|n| !n.rooms);
        let rate = f64::from(self.rate.get());
        let rooms = want_rooms.then(|| (0..usize::from(self.channels.get())).map(|c| Reverb::new(rate, c)).collect());
        let Some(n) = self.nodes.get_mut(name) else { return };
        n.lines |= lines.is_some();
        n.rooms |= rooms.is_some();
        n.ctl.send(Msg::Set { at, to, fade, snap, lines, rooms });
    }

    /// Where a sound on `bus` goes: that bus's mixer, and the buses it
    /// counts itself on while it plays (that one and those above it). An
    /// unknown bus is `sound`.
    pub fn target(&self, bus: &str) -> (Mixer, Vec<Arc<BusCtl>>) {
        let name = if self.nodes.contains_key(bus) { bus } else { SOUND };
        let mut ctls = Vec::new();
        let mut cur = Some(name.to_string());
        while let Some(c) = cur {
            let Some(n) = self.nodes.get(&c) else { break };
            ctls.push(n.ctl.clone());
            cur = n.parent.clone();
        }
        let mixer = self.nodes.get(name).or_else(|| self.nodes.get(MASTER)).map_or_else(|| self.root.clone(), |n| n.mixer.clone());
        (mixer, ctls)
    }

    /// The bus's control, for tests.
    #[cfg(test)]
    pub fn ctl(&self, name: &str) -> Option<Arc<BusCtl>> {
        self.nodes.get(name).map(|n| n.ctl.clone())
    }
}

/// The audio clock as a bus reads it: the frame the mixer is making, at its rate.
#[derive(Clone)]
struct Now {
    frames: Arc<AtomicU64>,
    rate: u32,
}

impl Now {
    fn secs(&self) -> f64 {
        self.frames.load(Ordering::Relaxed) as f64 / f64::from(self.rate)
    }
}

/// A sound that counts itself on its bus and the buses above it while it
/// plays: from its first sample until it ends or is dropped.
pub struct Counted<S> {
    inner: S,
    ctls: Vec<Arc<BusCtl>>,
    counted: bool,
    done: bool,
}

impl<S> Counted<S> {
    pub fn new(inner: S, ctls: Vec<Arc<BusCtl>>) -> Counted<S> {
        Counted { inner, ctls, counted: false, done: false }
    }

    fn uncount(&mut self) {
        if self.counted {
            self.counted = false;
            for c in &self.ctls {
                c.active.fetch_sub(1, Ordering::Relaxed);
            }
        }
    }
}

impl<S> Drop for Counted<S> {
    fn drop(&mut self) {
        self.uncount();
    }
}

impl<S: Source> Iterator for Counted<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if self.done {
            return None;
        }
        if !self.counted {
            self.counted = true;
            for c in &self.ctls {
                c.active.fetch_add(1, Ordering::Relaxed);
            }
        }
        let s = self.inner.next();
        if s.is_none() {
            self.done = true;
            self.uncount();
        }
        s
    }
}

impl<S: Source> Source for Counted<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }
    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }
    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

/// A filter slot: its cutoff ramps (by ratio, as the ear hears it); it
/// runs while it is on, or while it still heads back to where it does
/// nothing.
struct FilterSlot {
    on: bool,
    running: bool,
    freq: Ramp,
    k: f64,
    /// Where it does nothing, and the highest cutoff it takes.
    off: f64,
    max: f64,
    svf: Vec<Svf>,
}

impl FilterSlot {
    fn new(off: f64, max: f64, channels: usize) -> FilterSlot {
        debug_assert!(off <= max);
        FilterSlot { on: false, running: false, freq: Ramp::new(off, true), k: 2f64.sqrt(), off, max, svf: vec![Svf::default(); channels] }
    }

    fn set(&mut self, f: Option<gay_formats::audio_buses::Filter>, steps: u64) {
        match f {
            Some(f) => {
                if !self.running {
                    self.svf.iter_mut().for_each(Svf::reset);
                    self.freq = Ramp::new(self.off, true);
                }
                self.on = true;
                self.running = true;
                self.k = 1.0 / f64::from(f.q);
                self.freq.to(f64::from(f.freq).clamp(HIGHPASS_OFF, self.max), steps);
            }
            None => {
                self.on = false;
                self.freq.to(self.off, steps);
            }
        }
    }

    fn step(&mut self) {
        self.freq.step();
        if !self.on && !self.freq.moving() {
            self.running = false;
        }
    }
}

/// The echo: its mix and feedback ramp in straight lines; its time changes at once.
struct DelaySlot {
    on: bool,
    running: bool,
    samples: usize,
    feedback: Ramp,
    mix: Ramp,
    lines: Vec<Delay>,
}

/// The compressor: its settings change at once; it fades in and out over
/// the change's fade (`amount`, 0 to 1) so it doesn't click.
struct CompSlot {
    on: bool,
    running: bool,
    squash: Squash,
    amount: Ramp,
    comp: Compressor,
}

/// The reverb: its room and damping ramp in straight lines, and its mix.
struct RoomSlot {
    on: bool,
    running: bool,
    room: Ramp,
    damp: Ramp,
    mix: Ramp,
    rooms: Vec<Reverb>,
}

/// A bus: its mixer, and what other buses send to it, through its effects,
/// gain and ducking, a frame at a time.
struct Bus {
    name: String,
    input: MixerSource,
    /// The buses that send to it, and its own sends' amounts.
    from: Vec<Arc<Mutex<Bus>>>,
    sends: Vec<(String, Ramp)>,
    /// What its meter heard since it last passed that on.
    heard: Heard,
    /// The recordings being made of it.
    taps: Vec<Tap>,
    /// The frame on the audio clock that `out` is.
    made: Option<u64>,
    ctl: Arc<BusCtl>,
    seq: u32,
    clock: Now,
    pending: Vec<Msg>,
    rate: f64,
    channels: usize,
    volume: Ramp,
    level: Ramp,
    highpass: FilterSlot,
    lowpass: FilterSlot,
    delay: DelaySlot,
    compressor: CompSlot,
    reverb: RoomSlot,
    /// The last frame, worked out whole (the compressor hears every channel).
    out: Vec<f64>,
    /// Per frame, the filters' coefficients: (highpass g, lowpass g).
    g: (f64, f64),
    duck: Option<DuckLink>,
    /// The ducking's gain now, where it heads, and its step a frame.
    ducked: f64,
    duck_to: f64,
    duck_step: f64,
}

impl Bus {
    fn new(name: String, input: MixerSource, ctl: Arc<BusCtl>, clock: Now) -> Bus {
        let rate = f64::from(input.sample_rate().get());
        let channels = usize::from(input.channels().get());
        Bus {
            name,
            input,
            from: Vec::new(),
            sends: Vec::new(),
            heard: Heard::default(),
            taps: Vec::new(),
            made: None,
            ctl,
            seq: 0,
            clock,
            pending: Vec::with_capacity(16),
            rate,
            channels,
            volume: Ramp::new(1.0, false),
            level: Ramp::new(1.0, false),
            highpass: FilterSlot::new(HIGHPASS_OFF, rate * LOWPASS_OFF, channels),
            lowpass: FilterSlot::new(rate * LOWPASS_OFF, rate * LOWPASS_OFF, channels),
            delay: DelaySlot { on: false, running: false, samples: 1, feedback: Ramp::new(0.0, false), mix: Ramp::new(0.0, false), lines: Vec::new() },
            compressor: CompSlot {
                on: false,
                running: false,
                squash: Squash::new(0.0, 0.0, 1.0, 0.0, 0.0, 48_000.0),
                amount: Ramp::new(0.0, false),
                comp: Compressor::default(),
            },
            reverb: RoomSlot { on: false, running: false, room: Ramp::new(0.5, false), damp: Ramp::new(0.5, false), mix: Ramp::new(0.0, false), rooms: Vec::new() },
            out: vec![0.0; channels],
            g: (0.0, 0.0),
            duck: None,
            ducked: 1.0,
            duck_to: 1.0,
            duck_step: 0.0,
        }
    }

    /// Take new changes (unless the engine holds the queue just now), and
    /// carry out those that are due, in time order. A newer change that
    /// comes sooner than one still waiting takes over what it sets.
    fn read_ctl(&mut self) {
        let seq = self.ctl.seq.load(Ordering::Acquire);
        if seq != self.seq
            && let Ok(mut q) = self.ctl.changes.try_lock()
        {
            self.seq = seq;
            for mut m in q.drain(..) {
                // Delay lines go in at once (a move): the change that brought
                // them may give way to a sooner one that needs them.
                if let Msg::Set { lines, rooms, .. } = &mut m {
                    if let Some(l) = lines.take() {
                        self.delay.lines = l;
                    }
                    if let Some(r) = rooms.take() {
                        self.reverb.rooms = r;
                    }
                }
                let t = m.at();
                for p in self.pending.iter_mut().filter(|p| p.at() > t) {
                    p.give_way(&m);
                }
                self.pending.push(m);
            }
            // Stable: changes for the same time keep the order they were sent in.
            self.pending.sort_by(|a, b| a.at().total_cmp(&b.at()));
        }
        let now = self.clock.secs();
        while self.pending.first().is_some_and(|m| m.at() <= now) {
            let m = self.pending.remove(0);
            self.apply(m);
        }
    }

    fn apply(&mut self, m: Msg) {
        match m {
            Msg::Duck(link) => self.duck = link,
            Msg::From(buses) => self.from = buses,
            Msg::Tap(tap) => self.taps.push(tap),
            Msg::Set { to: BusSteer { volume, level, effects, sends }, fade, snap, lines, rooms, .. } => {
                let steps = if snap { 0 } else { (f64::from(fade).max(MIN_RAMP) * self.rate) as u64 };
                if let Some(v) = volume {
                    self.volume.to(f64::from(v), steps);
                }
                if let Some(l) = level {
                    self.level.to(f64::from(l), steps);
                }
                self.send_at(sends, steps);
                if let Some(f) = effects.highpass {
                    self.highpass.set(f, steps);
                }
                if let Some(f) = effects.lowpass {
                    self.lowpass.set(f, steps);
                }
                debug_assert!(lines.is_none() && rooms.is_none(), "taken in read_ctl");
                if let Some(c) = effects.compressor {
                    self.compressor.set(c, steps, self.rate);
                }
                if let Some(r) = effects.reverb {
                    self.reverb.set(r, steps);
                }
                let Some(delay) = effects.delay else { return };
                let d = &mut self.delay;
                match delay {
                    Some(e) if !d.lines.is_empty() => {
                        if !d.running {
                            d.lines.iter_mut().for_each(Delay::clear);
                            d.mix = Ramp::new(0.0, false);
                            d.feedback = Ramp::new(f64::from(e.feedback), false);
                        }
                        d.on = true;
                        d.running = true;
                        d.samples = (f64::from(e.time) * self.rate).round().max(1.0) as usize;
                        d.feedback.to(f64::from(e.feedback), steps);
                        d.mix.to(f64::from(e.mix), steps);
                    }
                    _ => {
                        d.on = false;
                        d.mix.to(0.0, steps);
                    }
                }
            }
        }
    }

    /// Head the sends for their new amounts; a new one starts from none.
    fn send_at(&mut self, sends: Sends, steps: u64) {
        for (to, amount) in sends {
            let i = self.sends.iter().position(|(s, _)| *s == to).unwrap_or_else(|| {
                self.sends.push((to, Ramp::new(0.0, false)));
                self.sends.len() - 1
            });
            self.sends[i].1.to(f64::from(amount), steps);
        }
    }

    /// Once a frame: the ramps step, the ducking follows what plays on its bus.
    fn frame(&mut self) {
        self.read_ctl();
        self.volume.step();
        self.level.step();
        self.sends.iter_mut().for_each(|(_, amount)| {
            amount.step();
        });
        self.highpass.step();
        self.lowpass.step();
        self.g = (Svf::g(self.highpass.freq.value, self.rate), Svf::g(self.lowpass.freq.value, self.rate));
        let d = &mut self.delay;
        d.feedback.step();
        d.mix.step();
        if !d.on && !d.mix.moving() {
            d.running = false;
        }
        let c = &mut self.compressor;
        c.amount.step();
        if !c.on && !c.amount.moving() {
            c.running = false;
        }
        let r = &mut self.reverb;
        r.room.step();
        r.damp.step();
        r.mix.step();
        if !r.on && !r.mix.moving() {
            r.running = false;
        }
        // Ducking ramps from where it is to where it heads over its attack
        // or release, as the browser's does.
        let (to, secs) = match &self.duck {
            Some(k) if k.by.active() > 0 => (f64::from(k.to), k.attack),
            Some(k) => (1.0, k.release),
            None => (1.0, 0.0),
        };
        if to != self.duck_to {
            self.duck_to = to;
            self.duck_step = (to - self.ducked).abs() / (f64::from(secs).max(MIN_RAMP) * self.rate);
        }
        if self.ducked != to {
            let step = self.duck_step;
            self.ducked = if self.ducked < to { (self.ducked + step).min(to) } else { (self.ducked - step).max(to) };
        }
    }
}

impl Bus {
    /// Have `out` be the frame the mixer is making: the first to ask for it
    /// works it out.
    fn make(&mut self) {
        let now = self.clock.frames.load(Ordering::Relaxed);
        if self.made != Some(now) {
            self.made = Some(now);
            self.frame();
            self.work();
            if self.ctl.metered.load(Ordering::Relaxed) {
                self.meter();
            }
            let out = &self.out;
            self.taps.retain_mut(|t| t.frame(out));
        }
    }

    /// Hear the frame: its left and right channels, as the browser's meters do.
    fn meter(&mut self) {
        let h = &mut self.heard;
        for x in self.out.iter().take(2) {
            h.peak = h.peak.max(x.abs());
            h.sum += x * x;
            h.n += 1;
        }
        // While the engine reads the level, this waits for the next lot.
        if h.n >= METER_FRAMES * self.channels.min(2) as u64
            && let Ok(mut to) = self.ctl.heard.try_lock()
        {
            let to = &mut to.0;
            *to = Heard { peak: to.peak.max(h.peak), sum: to.sum + h.sum, n: to.n + h.n };
            *h = Heard::default();
        }
    }

    /// Take in what plays on the bus, and what other buses send to it.
    fn take_in(&mut self) {
        // An empty mixer says None; the bus stays, silent, for what comes.
        for x in &mut self.out {
            *x = f64::from(self.input.next().unwrap_or(0.0));
        }
        for from in &self.from {
            // Only the audio thread locks a bus, so one that is locked is
            // waiting for this one: a loop. The rules let none be, but two
            // buses that swap which sends to which may read their changes
            // a frame apart; that frame goes without the send.
            let Ok(mut from) = from.try_lock() else { continue };
            if from.ctl.removed.load(Ordering::Relaxed) {
                continue;
            }
            from.make();
            let Some(amount) = from.sends.iter().find(|(to, _)| *to == self.name).map(|(_, r)| r.value) else { continue };
            if amount != 0.0 {
                self.out.iter_mut().zip(&from.out).for_each(|(x, s)| *x += s * amount);
            }
        }
    }

    /// Work out the next frame: each channel through the filters, the
    /// compressor on the loudest of them, then the echo and the reverb.
    fn work(&mut self) {
        self.take_in();
        for c in 0..self.channels {
            let mut x = self.out[c];
            if self.highpass.running {
                x = self.highpass.svf[c].step(x, self.g.0, self.highpass.k).high;
            }
            if self.lowpass.running {
                x = self.lowpass.svf[c].step(x, self.g.1, self.lowpass.k).low;
            }
            self.out[c] = x;
        }
        let k = &mut self.compressor;
        if k.running {
            let peak = self.out.iter().fold(0.0f64, |m, x| m.max(x.abs()));
            let g = k.comp.gain(peak, &k.squash);
            let a = k.amount.value;
            self.out.iter_mut().for_each(|x| *x *= 1.0 + a * (g - 1.0));
        }
        let d = &mut self.delay;
        if d.running {
            for (x, line) in self.out.iter_mut().zip(d.lines.iter_mut()) {
                *x = line.run(*x, d.samples, d.feedback.value, d.mix.value);
            }
        }
        let r = &mut self.reverb;
        if r.running {
            let room = Room { room: r.room.value, damp: r.damp.value };
            let mix = r.mix.value;
            for (x, verb) in self.out.iter_mut().zip(r.rooms.iter_mut()) {
                *x = *x * (1.0 - mix) + verb.run(*x, room) * mix;
            }
        }
        let gain = self.volume.value * self.level.value * self.ducked;
        self.out.iter_mut().for_each(|x| *x *= gain);
    }
}

impl CompSlot {
    fn set(&mut self, c: Option<gay_formats::audio_buses::Squash>, steps: u64, rate: f64) {
        match c {
            Some(c) => {
                if !self.running {
                    self.comp.reset();
                }
                let f = f64::from;
                self.squash = Squash::new(f(c.threshold), f(c.knee), f(c.ratio), f(c.attack), f(c.release), rate);
                self.on = true;
                self.running = true;
                self.amount.to(1.0, steps);
            }
            None => {
                self.on = false;
                self.amount.to(0.0, steps);
            }
        }
    }
}

impl RoomSlot {
    fn set(&mut self, v: Option<gay_formats::audio_buses::Verb>, steps: u64) {
        match v {
            Some(v) if !self.rooms.is_empty() => {
                if !self.running {
                    self.rooms.iter_mut().for_each(Reverb::clear);
                    self.mix = Ramp::new(0.0, false);
                    self.room = Ramp::new(f64::from(v.room), false);
                    self.damp = Ramp::new(f64::from(v.damp), false);
                }
                self.on = true;
                self.running = true;
                self.room.to(f64::from(v.room), steps);
                self.damp.to(f64::from(v.damp), steps);
                self.mix.to(f64::from(v.mix), steps);
            }
            _ => {
                self.on = false;
                self.mix.to(0.0, steps);
            }
        }
    }
}

/// A bus's output, in its parent's mixer. Silent (never ended) while nothing
/// plays on it, so it stays there.
struct BusOut {
    bus: Arc<Mutex<Bus>>,
    ctl: Arc<BusCtl>,
    channels: ChannelCount,
    rate: SampleRate,
    /// The frame being given out.
    out: Vec<f64>,
    ch: usize,
}

impl Iterator for BusOut {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if self.ctl.removed.load(Ordering::Relaxed) {
            return None;
        }
        if self.ch == 0 {
            // Locked already: see `Bus::take_in`.
            match self.bus.try_lock() {
                Ok(mut bus) => {
                    bus.make();
                    self.out.copy_from_slice(&bus.out);
                }
                Err(_) => self.out.fill(0.0),
            }
        }
        let x = self.out[self.ch];
        self.ch = (self.ch + 1) % self.out.len();
        Some(x as Sample)
    }
}

impl Source for BusOut {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        self.channels
    }
    fn sample_rate(&self) -> SampleRate {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::audio::Audio;
    use serde_json::json;
    use std::f64::consts::PI;
    use std::path::PathBuf;

    /// An offline mix with a made sound: `secs` of a sine at `freq` Hz.
    fn with_tone(name: &str, freq: f64, secs: f64) -> Audio {
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        let n = (secs * 48_000.0) as usize;
        let samples: Vec<f64> = (0..n).map(|i| 0.5 * (2.0 * PI * freq * i as f64 / 48_000.0).sin()).collect();
        a.make(&json!({"sound-make": name, "rate": 48000, "samples": samples}));
        a
    }

    /// The RMS of the left channel of `frames` frames pulled from `a`.
    fn rms(a: &mut Audio, frames: usize) -> f64 {
        let mut buf = Vec::new();
        a.pull(frames, &mut buf);
        let left: Vec<f64> = buf.iter().step_by(2).map(|s| f64::from(*s)).collect();
        (left.iter().map(|x| x * x).sum::<f64>() / left.len() as f64).sqrt()
    }

    const SINE: f64 = 0.5 / std::f64::consts::SQRT_2;

    #[test]
    fn sounds_play_through_their_bus_and_its_level() {
        let mut a = with_tone("tone", 440.0, 2.0);
        a.buses(&json!({"voice": {"parent": "sound", "volume": 0.5}}));
        a.sound(&json!({"sound": "tone", "bus": "voice"}));
        let r = rms(&mut a, 4_800);
        assert!((r - SINE * 0.5).abs() < 0.01, "voice at half: {r}");
        // The player's level for the parent reaches it, ramped in 10 ms.
        a.volume(&json!({"volume": {"sound": 0.5}}));
        rms(&mut a, 960);
        let r = rms(&mut a, 4_800);
        assert!((r - SINE * 0.25).abs() < 0.01, "and sound at half: {r}");
        // A playing one-shot follows a level change too (it is the bus's).
        a.volume(&json!({"volume": {"master": 0.0}}));
        rms(&mut a, 960);
        assert!(rms(&mut a, 4_800) < 1e-6);
    }

    #[test]
    fn a_lowpass_muffles_and_opens_again() {
        let mut a = with_tone("hiss", 6_000.0, 3.0);
        a.buses(&json!({"world": {}}));
        a.sound(&json!({"sound": "hiss", "bus": "world"}));
        rms(&mut a, 960);
        let open = rms(&mut a, 4_800);
        assert!((open - SINE).abs() < 0.01, "no filter: {open}");
        a.bus(&json!({"bus": "world", "lowpass": 600, "fade": 0.1}));
        rms(&mut a, 9_600);
        let muffled = rms(&mut a, 4_800);
        assert!(muffled < open * 0.02, "6 kHz through a 600 Hz lowpass: {muffled}");
        a.bus(&json!({"bus": "world", "lowpass": null, "fade": 0.1}));
        rms(&mut a, 9_600);
        let back = rms(&mut a, 4_800);
        assert!((back - open).abs() < 0.01, "open again: {back}");
    }

    #[test]
    fn a_highpass_thins_low_sounds() {
        let mut a = with_tone("rumble", 60.0, 2.0);
        a.buses(&json!({"radio": {"effects": {"highpass": 1000}}}));
        a.sound(&json!({"sound": "rumble", "bus": "radio"}));
        rms(&mut a, 4_800);
        assert!(rms(&mut a, 9_600) < SINE * 0.01);
    }

    #[test]
    fn a_delay_echoes() {
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        a.make(&json!({"sound-make": "click", "rate": 48000, "samples": vec![1.0; 48]}));
        a.buses(&json!({"cave": {"effects": {"delay": {"time": 0.1, "feedback": 0.5, "mix": 0.5}}}}));
        a.sound(&json!({"sound": "click", "bus": "cave"}));
        let mut buf = Vec::new();
        a.pull(24_000, &mut buf);
        let at = |f: usize| buf[2 * f];
        assert!((at(10) - 0.5).abs() < 1e-6, "dry: {}", at(10));
        assert!((at(4_810) - 0.5).abs() < 1e-6, "the echo 0.1 s later: {}", at(4_810));
        assert!((at(9_610) - 0.25).abs() < 1e-6, "fed back once: {}", at(9_610));
        assert_eq!(at(2_000), 0.0);
    }

    /// `frames` frames of the left channel.
    fn left(a: &mut Audio, frames: usize) -> Vec<f32> {
        let mut buf = Vec::new();
        a.pull(frames, &mut buf);
        buf.iter().step_by(2).copied().collect()
    }

    #[test]
    fn a_send_adds_a_part_of_a_bus_to_another() {
        // Both ways round: the bus sent to is asked for before the one that
        // sends to it, and after. Neither is a frame late.
        for (from, to) in [("a", "z"), ("z", "a")] {
            let mut a = Audio::offline(PathBuf::from("/nonexistent"));
            a.make(&json!({"sound-make": "click", "rate": 48000, "samples": vec![0.5; 48]}));
            a.buses(&json!({from: {"volume": 0.5, "sends": {to: 0.4}}, to: {"effects": {"delay": {"time": 0.01, "feedback": 0, "mix": 1}}}}));
            a.sound(&json!({"sound": "click", "bus": from}));
            let l = left(&mut a, 960);
            assert!((l[0] - 0.25).abs() < 1e-6 && l[48] == 0.0, "dry: {}", l[0]);
            assert_eq!(l[479], 0.0, "{from} to {to}");
            // After the bus's gain: 0.5 * 0.5 * 0.4, exactly 480 frames on.
            assert!((l[480] - 0.1).abs() < 1e-6 && (l[527] - 0.1).abs() < 1e-6 && l[528] == 0.0, "{from} to {to}: {}", l[480]);
        }
    }

    #[test]
    fn sends_chain_and_change_live() {
        let mut a = with_tone("tone", 440.0, 4.0);
        a.buses(&json!({"tr": {"sends": {"mid": 0.5}}, "mid": {"volume": 0.5, "sends": {"far": 1}}, "far": {}}));
        a.sound(&json!({"sound": "tone", "bus": "tr"}));
        rms(&mut a, 960);
        let r = rms(&mut a, 4_800);
        assert!((r - SINE * 1.5).abs() < 0.01, "dry, mid's quarter and far's: {r}");
        // Off over 0.1 s, and one config didn't have.
        a.bus(&json!({"bus": "tr", "sends": {"mid": 0, "far": 1}, "fade": 0.1}));
        rms(&mut a, 5_760);
        let r = rms(&mut a, 4_800);
        assert!((r - SINE * 2.0).abs() < 0.01, "dry and far: {r}");
        // The player's level for the bus takes its sends down too.
        a.volume(&json!({"volume": {"tr": 0}}));
        rms(&mut a, 960);
        assert!(rms(&mut a, 4_800) < 1e-6);
    }

    #[test]
    fn sends_survive_buses_built_again() {
        let mut a = with_tone("tone", 440.0, 6.0);
        let sent = |a: &mut Audio| {
            a.sound(&json!({"sound": "tone", "id": "t", "bus": "tr"}));
            rms(a, 960);
            let r = rms(a, 4_800);
            a.stop(&json!({"sound-stop": "t"}));
            rms(a, 960);
            r / SINE
        };
        a.buses(&json!({"tr": {"sends": {"room": 0.5}}, "room": {}}));
        assert!((sent(&mut a) - 1.5).abs() < 0.02);
        // The bus sent to moves; then the one that sends; then they swap.
        a.buses(&json!({"tr": {"sends": {"room": 0.5}}, "room": {"parent": "sound"}}));
        assert!((sent(&mut a) - 1.5).abs() < 0.02);
        a.buses(&json!({"tr": {"parent": "sound", "sends": {"room": 0.5}}, "room": {"parent": "sound"}}));
        assert!((sent(&mut a) - 1.5).abs() < 0.02);
        a.buses(&json!({"tr": {"parent": "sound"}, "room": {"parent": "sound", "sends": {"tr": 0.5}}}));
        assert!((sent(&mut a) - 1.0).abs() < 0.02);
        a.buses(&json!({"tr": {"parent": "sound"}}));
        assert!((sent(&mut a) - 1.0).abs() < 0.02);
    }

    /// A send config dropped starts from none when it comes back, not from where it was.
    #[test]
    fn a_send_taken_out_of_config_starts_again_from_none() {
        let mut a = with_tone("tone", 440.0, 4.0);
        a.buses(&json!({"tr": {"sends": {"room": 1}}, "room": {}}));
        a.sound(&json!({"sound": "tone", "bus": "tr"}));
        rms(&mut a, 960);
        a.buses(&json!({"tr": {}, "room": {}}));
        rms(&mut a, 4_800);
        a.bus(&json!({"bus": "tr", "sends": {"room": 1}, "fade": 2}));
        let r = rms(&mut a, 2_400) / SINE;
        assert!((r - 1.0).abs() < 0.05, "a fade that has only begun: {r}");
    }

    #[test]
    fn a_bus_is_recorded_as_a_wav() {
        use crate::game::record_sound::Recorder;
        let mut a = with_tone("tone", 480.0, 1.0);
        a.buses(&json!({"tr": {"volume": 0.5}}));
        assert!(a.record("r", "ghost", 1.0).unwrap_err().contains("no bus"));
        a.record("tr", "tr", 0.01).unwrap();
        a.record("all", "master", 100.0).unwrap();
        a.sound(&json!({"sound": "tone", "bus": "tr"}));
        a.sound(&json!({"sound": "tone"}));
        let mut buf = Vec::new();
        a.pull(400, &mut buf);
        assert!(a.recorded().is_empty());
        a.pull(400, &mut buf);
        a.stop_recording("all");
        let got = a.recorded();
        assert!(matches!(&got[..], [(id, r)] if id == "tr" && r.secs == 0.01 && r.wav.len() == 44 + 480 * 4));
        a.pull(1, &mut buf);
        let all = a.recorded().remove(0).1;
        assert_eq!(all.wav.len(), 44 + 800 * 4, "up to the stop");
        // To the sample: what came out of the mix, and half of the tone.
        let at = |w: &[u8], i: usize| f32::from(i16::from_le_bytes([w[44 + 2 * i], w[45 + 2 * i]])) / 32767.0;
        for i in [0, 51, 202, 777] {
            assert!((at(&all.wav, i) - buf[i]).abs() < 1e-4 && (at(&got[0].1.wav, i) - buf[i] / 3.0).abs() < 1e-4, "{i}");
        }
        assert!(a.recorded().is_empty());
        // A restart drops them.
        a.record("old", "master", 0.001).unwrap();
        a.game_started(7, &json!({}));
        a.pull(100, &mut buf);
        assert!(a.recorded().is_empty());
        let mut silent = Audio::silent();
        assert!(silent.record("r", "master", 1.0).unwrap_err().contains("no sound here"));
    }

    #[test]
    fn a_meter_reads_what_comes_out_of_its_bus() {
        let mut a = with_tone("tone", 480.0, 1.0);
        assert!(a.levels_state().is_none(), "no meters");
        a.buses(&json!({"tr": {"volume": 0.5, "meter": true}, "master": {"meter": true}, "quiet": {}}));
        let levels = |a: &mut Audio| a.levels_state().unwrap();
        assert_eq!(levels(&mut a)["tr"], Default::default());
        a.sound(&json!({"sound": "tone", "bus": "tr"}));
        a.sound(&json!({"sound": "tone"}));
        rms(&mut a, 800); // a tick at 60 a second: 8 waves
        let l = levels(&mut a);
        assert_eq!(l.keys().collect::<Vec<_>>(), ["master", "tr"]);
        assert!((l["tr"].peak - 0.25).abs() < 1e-4 && (l["tr"].rms - SINE * 0.5).abs() < 1e-4, "after its volume: {l:?}");
        assert!((l["master"].peak - 0.75).abs() < 1e-4, "both sounds: {l:?}");
        assert_eq!(levels(&mut a), l, "nothing made since: as it was");
        a.volume(&json!({"volume": {"tr": 0}}));
        rms(&mut a, 960);
        levels(&mut a);
        rms(&mut a, 800);
        assert_eq!(levels(&mut a)["tr"], Default::default(), "only since the last read");
    }

    #[test]
    fn music_ducks_while_a_line_plays() {
        let mut a = with_tone("song", 220.0, 4.0);
        let n = 48_000; // a 1 s line
        a.make(&json!({"sound-make": "line", "rate": 48000, "samples": vec![0.0; n]}));
        a.buses(&json!({"voice": {"parent": "sound"}, "music": {"duck": {"by": "voice", "to": 0.25, "attack": 0.05, "release": 0.2}}}));
        a.music(&json!({"music": "song"}));
        rms(&mut a, 960);
        let full = rms(&mut a, 4_800);
        assert!((full - SINE).abs() < 0.01, "{full}");
        a.sound(&json!({"sound": "line", "bus": "voice"}));
        rms(&mut a, 4_800); // the attack
        let ducked = rms(&mut a, 4_800);
        assert!((ducked - SINE * 0.25).abs() < 0.01, "ducked while the line plays: {ducked}");
        rms(&mut a, 48_000); // the line ends, and the release
        let back = rms(&mut a, 4_800);
        assert!((back - SINE).abs() < 0.01, "back after the release: {back}");
    }

    #[test]
    fn a_bus_under_a_moved_bus_still_plays() {
        let mut a = with_tone("tone", 440.0, 3.0);
        a.buses(&json!({"fx": {}, "voice": {"parent": "fx"}}));
        a.buses(&json!({"fx": {"parent": "sound"}, "voice": {"parent": "fx"}}));
        a.sound(&json!({"sound": "tone", "bus": "voice"}));
        let r = rms(&mut a, 4_800);
        assert!((r - SINE).abs() < 0.01, "voice heard through the rebuilt fx: {r}");
    }

    #[test]
    fn a_level_now_and_a_volume_to_come_both_hold() {
        let mut a = with_tone("tone", 440.0, 3.0);
        a.buses(&json!({"voice": {}}));
        a.set_tick(Some(0.0));
        a.sound(&json!({"sound": "tone", "bus": "voice"}));
        a.bus(&json!({"bus": "voice", "volume": 0.5, "at": 0.5}));
        a.volume(&json!({"volume": {"voice": 0.5}}));
        rms(&mut a, 960);
        let early = rms(&mut a, 4_800);
        assert!((early - SINE * 0.5).abs() < 0.01, "the level now: {early}");
        rms(&mut a, 24_000);
        let late = rms(&mut a, 4_800);
        assert!((late - SINE * 0.25).abs() < 0.01, "then the volume as well: {late}");
    }

    #[test]
    fn an_echo_turned_on_sooner_than_a_timed_one_still_echoes() {
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        a.make(&json!({"sound-make": "click", "rate": 48000, "samples": vec![1.0; 48]}));
        a.buses(&json!({"cave": {}}));
        a.set_tick(Some(0.0));
        // The first delay (with the lines) is timed; a sooner one takes over.
        a.bus(&json!({"bus": "cave", "delay": {"time": 0.1, "feedback": 0.0, "mix": 0.5}, "at": 1.0}));
        a.bus(&json!({"bus": "cave", "delay": {"time": 0.1, "feedback": 0.0, "mix": 0.4}}));
        let mut buf = Vec::new();
        a.pull(4_800, &mut buf);
        a.sound(&json!({"sound": "click", "bus": "cave"}));
        buf.clear();
        a.pull(9_600, &mut buf);
        assert!((buf[2 * 4_810] - 0.4).abs() < 1e-6, "echoed: {}", buf[2 * 4_810]);
    }

    #[test]
    fn a_voice_on_a_moved_bus_has_ended() {
        let mut a = with_tone("tone", 440.0, 3.0);
        a.buses(&json!({"fx": {}}));
        a.sound(&json!({"sound": "tone", "id": "t", "loop": true, "bus": "fx"}));
        rms(&mut a, 480);
        assert_eq!(a.voice_names().len(), 1);
        a.buses(&json!({"fx": {"parent": "sound"}}));
        rms(&mut a, 480);
        // The next effect tells the rules what ended: the id plays again.
        a.stop(&json!({"sound-stop": "nothing"}));
        assert!(a.voice_names().is_empty(), "{:?}", a.voice_names());
    }

    #[test]
    fn a_reverb_is_its_impulse() {
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        a.make(&json!({"sound-make": "tick", "rate": 48000, "samples": [1.0]}));
        a.buses(&json!({"hall": {"effects": {"reverb": {"room": 0.7, "damp": 0.3, "mix": 0.5}}}}));
        a.sound(&json!({"sound": "tick", "bus": "hall"}));
        let mut buf = Vec::new();
        a.pull(48_000, &mut buf);
        let start = buf.iter().position(|x| *x != 0.0).unwrap() / 2;
        assert!((buf[2 * start] - 0.5).abs() < 1e-6, "dry at half: {}", buf[2 * start]);
        // What follows is the wet impulse at half: what the browser's convolver plays.
        let ir = gay_dsp::reverb_impulse(gay_dsp::Room { room: 0.7, damp: 0.3 }, 48_000.0, 0);
        for i in [1_500, 5_000, 20_000] {
            let want = 0.5 * f64::from(ir[i]);
            assert!((f64::from(buf[2 * (start + i)]) - want).abs() < 1e-5, "{i}: {} vs {want}", buf[2 * (start + i)]);
        }
        assert!(buf[2 * (start + 5_000)] != buf[2 * (start + 5_000) + 1], "the right channel rings differently");
    }

    #[test]
    fn a_compressor_turns_loud_sound_down() {
        let mut a = with_tone("loud", 220.0, 2.0);
        a.buses(&json!({"bus": {"effects": {"compressor": {"threshold": -30, "knee": 0, "ratio": 20, "attack": 0.001, "release": 0.1}}}}));
        a.sound(&json!({"sound": "loud", "bus": "bus"}));
        rms(&mut a, 4_800);
        let r = rms(&mut a, 4_800);
        // A -6 dB peak comes out at -28.8 dB (22.8 dB cut), and the makeup
        // (0.6 of the 28.5 dB a full-scale sound loses) adds 17.1 back: -5.7 dB.
        let want = SINE * 10f64.powf(-5.7 / 20.0);
        assert!((r / want - 1.0).abs() < 0.15, "{r} vs about {want}");
    }

    #[test]
    fn a_compressor_with_a_soft_knee() {
        // The docs' `compressor: -20` (knee 30, ratio 12): the knee runs
        // from -20 to +10 dB, so a -6 dB tone is in it; web/audio-bus.e2e.mjs
        // checks Chromium's compressor against the same figure.
        let mut a = with_tone("loud", 220.0, 2.0);
        a.buses(&json!({"bus": {"effects": {"compressor": -20}}}));
        a.sound(&json!({"sound": "loud", "bus": "bus"}));
        rms(&mut a, 24_000);
        let r = rms(&mut a, 4_800);
        let db = 20.0 * (r / SINE).log10();
        assert!((db - SOFT_KNEE_DB).abs() < 0.1, "{db} dB");
    }

    /// What the soft-knee test's tone comes out at, in dB.
    const SOFT_KNEE_DB: f64 = 0.76;

    #[test]
    fn counts_what_plays_under_a_bus() {
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        a.make(&json!({"sound-make": "blip", "rate": 48000, "samples": vec![0.1; 480]}));
        a.buses(&json!({"voice": {"parent": "sound"}}));
        a.sound(&json!({"sound": "blip", "bus": "voice"}));
        let mut buf = Vec::new();
        a.pull(10, &mut buf);
        let active = |a: &Audio, b: &str| a.bus_ctl(b).unwrap().active();
        assert_eq!((active(&a, "voice"), active(&a, "sound"), active(&a, "master"), active(&a, "music")), (1, 1, 1, 0));
        a.pull(1_000, &mut buf);
        assert_eq!((active(&a, "voice"), active(&a, "master")), (0, 0), "ended: uncounted");
    }
}
