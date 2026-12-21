//! The rules of the `sound`, `sound-stop`, `music` and `volume` effects,
//! without any playback: parsing the effects, the voices by id, the music
//! track, fades and the volume levels. The desktop (crates/gay-desktop/src/audio.rs, with
//! rodio) and the browser (web/engine/src/audio.rs, with Web Audio through
//! web/audio.js) both run a [`Mixer`] and carry out the [`Cmd`]s it gives
//! back, so both play the same sounds the same way. See crates/gay-desktop/src/audio.rs for
//! the effects themselves.
//!
//! The mixer only decides. Whoever plays the sounds tells it what happened:
//! a voice that ended or could not be loaded ([`Mixer::ended`]), one that
//! loaded while audio could not play ([`Mixer::unstarted`]), and whether
//! audio can play at all ([`Mixer::set_running`]: a browser allows audio
//! only after a key or mouse press).

pub use crate::audio_buses::{BusDef, Buses, Effects, EffectsChange, MUSIC, SOUND};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// File types tried, in order, for a sound name without an extension.
pub const EXTENSIONS: [&str; 3] = ["wav", "ogg", "mp3"];

/// A WebM file's own sound (a video's, #908): played when named with its
/// extension (`videos/intro.webm`), never guessed for a bare name.
pub const WEBM: &str = "webm";

/// The longest fade, in seconds.
pub const MAX_FADE: f32 = 600.0;

/// The latest a sound's `at` may be, in seconds after its tick.
pub const MAX_AT: f32 = 10.0;

/// The most a sound's `from` (seconds into its file) may be: a day.
pub const MAX_FROM: f32 = 86_400.0;

/// How long after its tick's nominal time a sound with `at` starts (plus its
/// `at`): the fixed latency that lets a tick run a little late, or in a burst
/// with others, and still sound on time. Sounds without `at` start at once.
pub const AT_LATENCY: f64 = 0.05;

/// A tick whose sounds would start further ahead of the audio clock than this
/// (seconds) means the game's time and the audio's have parted (a restart, a
/// `tick-rate` change, an audio device that started late): the timeline is
/// set again. It leaves room for the tick the timeline was set from to have
/// run late.
pub const MAX_LEAD: f64 = AT_LATENCY + 0.1;

/// How long (seconds of audio clock) ticks may keep arriving too late for the
/// timeline before it is set again, and the most a tick may be late and
/// still be one the game loop will catch up on. A stall that the game loop catches up on
/// (it runs a few ticks in one go) is late only for that one frame, and the
/// timeline stays where it was, in step with the game's own clock. When the
/// loop drops time instead, or the game was paused, ticks stay late and the
/// timeline follows them after this long.
pub const LATE_GRACE: f64 = 0.25;

/// A parsed `sound` effect.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub name: String,
    pub volume: f32,
    pub pitch: f32,
    pub pan: f32,
    /// The voice's id, when it has one.
    pub id: Option<String>,
    /// Loop until stopped.
    pub looping: bool,
    /// Seconds to fade in (a new voice) or to ramp to the new volume.
    pub fade: f32,
    /// Seconds after its tick's nominal time to start (see [`Timeline`]);
    /// None starts it at once. On a voice already playing it times the
    /// steer (volume, pitch, pan and the ramp's start) the same way, and on
    /// another sound under a playing voice's id, the old one's stop.
    pub at: Option<f32>,
    /// The bus it names, if any (the mixer checks it; `sound` by default).
    pub bus: Option<String>,
    /// Seconds into its file to start from (`from`; 0: its start). A loop
    /// plays on from there and then from its start each time round.
    pub from: f32,
    /// Where it sounds from (`pos`, with `near` and `range`): quieter with
    /// distance from the [`Listener`] and panned to its side. None: as is.
    pub place: Option<Place>,
}

/// The bus a sound or music plays on (crates/gay-formats/src/audio_buses.rs),
/// as the effect names it; the mixer checks it.
fn bus_of(e: &Value) -> Option<String> {
    e.get("bus").and_then(Value::as_str).map(str::to_string)
}

/// Where a positioned sound is: `pos` (x y, or x y z), full volume within
/// `near` of the listener, then `near / distance`, fading out over the last
/// fifth of `range` to silence past it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub pos: [f32; 3],
    pub near: f32,
    pub range: f32,
}

/// A positioned sound's `near` when it gives none.
pub const NEAR: f32 = 1.0;
/// A positioned sound's `range` when it gives none.
pub const RANGE: f32 = 50.0;

/// Who hears the positioned sounds (a `listener` effect): its position and
/// the way to its right, which pans a sound on that side to that ear.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listener {
    pub pos: [f32; 3],
    pub right: [f32; 3],
}

impl Default for Listener {
    /// At the origin, looking down -z with +y up (as a 2D game's screen).
    fn default() -> Listener {
        Listener { pos: [0.0; 3], right: [1.0, 0.0, 0.0] }
    }
}

/// How long a voice takes to follow a listener that moved (seconds): a
/// short ramp, so a change every tick doesn't click.
pub const FOLLOW: f32 = 0.05;

/// A point from 2 or 3 numbers (z 0); None for anything else.
fn point(v: Option<&Value>) -> Option<[f32; 3]> {
    let a = v?.as_array()?;
    let n: Vec<f32> = a.iter().map(|x| x.as_f64().map(|x| x as f32).filter(|x| x.is_finite())).collect::<Option<_>>()?;
    match n[..] {
        [x, y] => Some([x, y, 0.0]),
        [x, y, z] => Some([x, y, z]),
        _ => None,
    }
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit3(a: [f32; 3]) -> Option<[f32; 3]> {
    let l = dot3(a, a).sqrt();
    (l > 1e-6 && l.is_finite()).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

impl Listener {
    /// A `listener` effect: `{"listener" [x y z] "target" [x y z] "up" [x y z]}`
    /// (target and up as on `camera3d`; target defaults to straight down -z,
    /// up to +y). Err says what is wrong.
    pub fn parse(e: &Value) -> Option<Result<Listener, String>> {
        let v = e.get("listener")?;
        let Some(pos) = point(Some(v)) else {
            return Some(Err(format!("listener wants a position [x y z] (or [x y]), not {v}")));
        };
        let target = match e.get("target") {
            None => [pos[0], pos[1], pos[2] - 1.0],
            Some(t) => match point(Some(t)) {
                Some(t) => t,
                None => return Some(Err(format!("listener target wants [x y z], not {t}"))),
            },
        };
        let up = match e.get("up") {
            None => [0.0, 1.0, 0.0],
            Some(u) => match point(Some(u)) {
                Some(u) => u,
                None => return Some(Err(format!("listener up wants [x y z], not {u}"))),
            },
        };
        let f = sub3(target, pos);
        // right = forward x up; a listener facing straight along `up` keeps +x.
        let right = unit3([f[1] * up[2] - f[2] * up[1], f[2] * up[0] - f[0] * up[2], f[0] * up[1] - f[1] * up[0]]).unwrap_or([1.0, 0.0, 0.0]);
        Some(Ok(Listener { pos, right }))
    }

    /// How loud (0 to 1) and where (pan -1 to 1) a sound at `p` is heard.
    pub fn hear(&self, p: &Place) -> (f32, f32) {
        let d = sub3(p.pos, self.pos);
        let dist = dot3(d, d).sqrt();
        let mut gain = p.near / dist.max(p.near);
        let edge = p.range * 0.2;
        if dist > p.range - edge {
            gain *= ((p.range - dist) / edge).clamp(0.0, 1.0);
        }
        // Full left or right only when it is all to one side; above, below,
        // ahead or behind is in the middle.
        let pan = unit3(d).map_or(0.0, |u| dot3(u, self.right));
        (gain, pan)
    }
}

/// The most samples a `sound-make` may hold, over all its channels: about
/// three minutes of mono at 44.1 kHz.
pub const MAX_MADE_SAMPLES: usize = 1 << 23;

/// The sample rates a `sound-make` may have.
pub const MADE_RATES: std::ops::RangeInclusive<u32> = 1000..=192_000;

/// A parsed `sound-make` effect: a sound from samples, which `sound` then
/// plays under `name` as it would a file (instead of a file of that name).
/// `samples` are from -1 to 1, interleaved when there are 2 channels.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundMake {
    pub name: String,
    pub rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl SoundMake {
    /// None when `e` is no `sound-make` effect; Err says what is wrong with one.
    pub fn parse(e: &Value) -> Option<Result<SoundMake, String>> {
        let name = e.get("sound-make")?;
        Some(Self::parse_fields(name, e))
    }

    fn parse_fields(name: &Value, e: &Value) -> Result<SoundMake, String> {
        let bad = |why: String| Err(format!("sound-make: {why}"));
        let Some(name) = name.as_str().filter(|n| !n.is_empty()) else {
            return bad(format!("wants a name, not {name}"));
        };
        let rate = match e.get("rate") {
            None => 44_100,
            Some(r) => match r.as_u64().and_then(|r| u32::try_from(r).ok()).filter(|r| MADE_RATES.contains(r)) {
                Some(r) => r,
                None => return bad(format!("{name:?}: rate wants a whole number from 1000 to 192000, not {r}")),
            },
        };
        let channels = match e.get("channels") {
            None => 1,
            Some(c) => match c.as_u64() {
                Some(1) => 1,
                Some(2) => 2,
                _ => return bad(format!("{name:?}: channels is 1 or 2 (interleaved), not {c}")),
            },
        };
        let Some(list) = e.get("samples").and_then(Value::as_array) else {
            return bad(format!("{name:?} wants \"samples\", a list of numbers from -1 to 1"));
        };
        if list.is_empty() || list.len() > MAX_MADE_SAMPLES || list.len() % usize::from(channels) != 0 {
            return bad(format!(
                "{name:?} has {} samples: it wants 1 to {MAX_MADE_SAMPLES}, a whole number of frames of {channels}",
                list.len()
            ));
        }
        let mut samples = Vec::with_capacity(list.len());
        for (i, v) in list.iter().enumerate() {
            match v.as_f64() {
                Some(x) => samples.push(if x.is_finite() { (x as f32).clamp(-1.0, 1.0) } else { 0.0 }),
                None => return bad(format!("{name:?}: sample {i} is {v}, not a number")),
            }
        }
        Ok(SoundMake { name: name.to_string(), rate, channels, samples })
    }
}

/// A parsed `music` effect: `None` stops the music.
#[derive(Debug, Clone, PartialEq)]
pub struct Music {
    pub track: Option<String>,
    pub volume: f32,
    /// The bus it names, if any (the mixer checks it; `music` by default).
    pub bus: Option<String>,
    /// Seconds to crossfade from the old track (or to fade out, or to ramp the volume).
    pub fade: f32,
}

/// A parsed `sound-stop` effect: `id` None stops every voice.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundStop {
    pub id: Option<String>,
    pub fade: f32,
    /// When the stop (and its fade) begins, as a sound's `at`; None: at once.
    pub at: Option<f32>,
}

/// An effect's `at`: seconds from 0 to [`MAX_AT`], None when it has none.
fn at_of(e: &Value) -> Option<f32> {
    e.get("at").and_then(Value::as_f64).filter(|v| v.is_finite()).map(|v| (v as f32).clamp(0.0, MAX_AT))
}

/// An id from a string or a number (a game may number its voices).
fn id_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn num(e: &Value, key: &str, default: f32, lo: f32, hi: f32) -> f32 {
    let v = e.get(key).and_then(Value::as_f64).map(|v| v as f32).unwrap_or(default);
    if v.is_finite() { v.clamp(lo, hi) } else { default }
}

impl Sound {
    pub fn parse(e: &Value) -> Option<Sound> {
        Some(Sound {
            name: e.get("sound")?.as_str()?.to_string(),
            volume: num(e, "volume", 1.0, 0.0, 4.0),
            pitch: num(e, "pitch", 1.0, 0.05, 8.0),
            pan: num(e, "pan", 0.0, -1.0, 1.0),
            id: id_of(e.get("id")),
            looping: e.get("loop").and_then(Value::as_bool).unwrap_or(false),
            fade: num(e, "fade", 0.0, 0.0, MAX_FADE),
            at: at_of(e),
            bus: bus_of(e),
            from: num(e, "from", 0.0, 0.0, MAX_FROM),
            place: point(e.get("pos")).map(|pos| {
                let near = num(e, "near", NEAR, 0.001, 1e6);
                Place { pos, near, range: num(e, "range", RANGE, near * 1.01, 1e7) }
            }),
        })
    }

    /// The voice this sound is: its id, or its name when it loops without
    /// one. None for a plain one-shot.
    pub fn voice(&self) -> Option<&str> {
        self.id.as_deref().or(self.looping.then_some(self.name.as_str()))
    }
}

impl Music {
    pub fn parse(e: &Value) -> Option<Music> {
        let m = e.get("music")?;
        let track = match m {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            _ => return None,
        };
        Some(Music { track, volume: num(e, "volume", 1.0, 0.0, 4.0), bus: bus_of(e), fade: num(e, "fade", 0.0, 0.0, MAX_FADE) })
    }
}

impl SoundStop {
    pub fn parse(e: &Value) -> Option<SoundStop> {
        let v = e.get("sound-stop")?;
        let id = match v {
            Value::Null => None,
            _ => Some(id_of(Some(v))?),
        };
        Some(SoundStop { id, fade: num(e, "fade", 0.0, 0.0, MAX_FADE), at: at_of(e) })
    }
}

/// Is this a one-shot `sound` effect (not a voice)? A game catching up on
/// past ticks skips these.
pub fn is_one_shot(e: &Value) -> bool {
    Sound::parse(e).is_some_and(|s| s.voice().is_none())
}

/// Is this a `listener` effect?
pub fn is_listener_effect(e: &Value) -> bool {
    e.get("listener").is_some()
}

/// Is this a `volume` effect (and not a sound, music or bus with a volume)?
pub fn is_volume_effect(e: &Value) -> bool {
    e.get("volume").is_some() && e.get("sound").is_none() && e.get("music").is_none() && e.get("bus").is_none()
}

/// Is this a `bus` effect (and not a sound or music naming its bus)?
pub fn is_bus_effect(e: &Value) -> bool {
    e.get("bus").is_some() && e.get("sound").is_none() && e.get("music").is_none()
}

/// Left and right gains for `pan`: centre is full volume on both sides,
/// hard left (-1) silences the right channel.
pub fn pan_gains(pan: f32) -> [f32; 2] {
    [(1.0 - pan).min(1.0), (1.0 + pan).min(1.0)]
}

/// The files under assets/ that a sound name may be, in the order to try
/// them: `<name>.wav`, `.ogg` and `.mp3`, or the name itself when it already
/// has one of those extensions. None for a name that may not be a file (empty,
/// or with `..` in it).
pub fn file_names(name: &str) -> Option<Vec<String>> {
    if name.is_empty() || name.contains("..") {
        return None;
    }
    let ext = name.rsplit_once('.').map(|(_, x)| x).filter(|x| !x.contains('/'));
    Some(match ext {
        Some(x) if EXTENSIONS.contains(&x) || x == WEBM => vec![name.to_string()],
        _ => EXTENSIONS.iter().map(|x| format!("{name}.{x}")).collect(),
    })
}

/// The note for a sound none of whose files is there.
pub fn missing_note(what: &str, name: &str) -> String {
    format!("{what} {name:?}: no assets/{name}.(wav|ogg|mp3)")
}

/// Places sounds with `at` on a player's audio clock. A tick stands for a
/// time (its nominal time: ticks times dt since the game started), which the
/// timeline maps onto the audio clock [`AT_LATENCY`] ahead of when it first
/// sees a tick, so every later tick's sounds keep their spacing however late
/// or bunched the ticks run. A tick whose sounds would start in the past (it
/// ran late by more than the latency: a stall, a slow frame) plays them at
/// once and leaves the mapping alone, so the ticks after the game has caught
/// up are on time again (#751). Only when ticks stay late for [`LATE_GRACE`]
/// (the game dropped time), or one is later than that (a pause, a restart) or
/// would start more than [`MAX_LEAD`] ahead, is the mapping set again from
/// that tick.
#[derive(Debug, Clone, Default)]
pub struct Timeline {
    /// The audio clock's time at nominal time 0.
    offset: Option<f64>,
    /// The audio clock's time when ticks began to arrive late, while they do.
    late_since: Option<f64>,
}

impl Timeline {
    /// When to start a sound `at` seconds after the tick whose nominal time is
    /// `tick` (None in a turn-based game, which has none: the sound is
    /// placed from now), `now` being the audio clock's time now, in seconds.
    pub fn when(&mut self, tick: Option<f64>, at: f32, now: f64) -> f64 {
        let at = f64::from(at);
        let Some(t) = tick else { return now + AT_LATENCY + at };
        let base = self.offset.map_or(f64::NAN, |o| o + t);
        let lead = base - now;
        if (0.0..=MAX_LEAD).contains(&lead) {
            self.late_since = None;
            return base + at;
        }
        if (-LATE_GRACE..0.0).contains(&lead) && now - *self.late_since.get_or_insert(now) < LATE_GRACE {
            // Late: what is due already plays at once, the rest on time.
            return (base + at).max(now);
        }
        self.late_since = None;
        self.offset = Some(now + AT_LATENCY - t);
        now + AT_LATENCY + at
    }
}

/// What the player does next. A sound's gain is its own volume (and, with a
/// place, how the listener hears it); its bus adds the bus's gain, which
/// holds the player's levels (crates/gay-formats/src/audio_buses.rs). `key` names one playing voice or track; a voice that stops
/// and starts again (after a mute, say) gets a new key.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// A one-shot: nothing steers it once it plays. `at`: the sound's `at`,
    /// which the player places on its audio clock with a [`Timeline`].
    /// `from`: seconds into the sound to start from.
    Play { name: String, bus: String, gain: f32, pitch: f32, pan: f32, at: Option<f32>, from: f32 },
    /// Start a voice, or the music (`music`: it loops, and is streamed
    /// rather than decoded whole), fading in over `fade`. `id` is the
    /// voice's id (empty for the music). `at` and `from` as for Play.
    Start { key: u32, id: String, name: String, bus: String, looping: bool, music: bool, gain: f32, pitch: f32, pan: f32, fade: f32, at: Option<f32>, from: f32 },
    /// Steer a playing voice: ramp to `gain` over `fade`; pitch and pan at
    /// once. `at` as for Play: the change (and the ramp) begins then.
    Set { key: u32, gain: f32, pitch: f32, pan: f32, fade: f32, at: Option<f32> },
    /// Fade out over `fade`, then stop for good. `at` as for Play: the fade begins then.
    Stop { key: u32, fade: f32, at: Option<f32> },
    /// Keep this sound from samples under its name (a `sound-make`), in
    /// place of any file or earlier one of that name, for later plays.
    Make(SoundMake),
    /// Build the buses, parents first: new ones, and changes to those there
    /// (a bus no longer listed stays for what plays on it).
    Buses(Vec<BusDef>),
    /// Steer a bus: ramp what it names (the game's volume, the player's
    /// level, effects) over `fade`, leaving the rest; an effect taken out
    /// heads for where it does nothing, then stops. `at` as for Play.
    Bus { name: String, volume: Option<f32>, level: Option<f32>, effects: EffectsChange, fade: f32, at: Option<f32> },
    /// A note about a bad effect, given once.
    Note(String),
}

impl Cmd {
    /// As JSON for the page (web/audio.js): `{"op" ...}` with the fields
    /// above, and for Play and Start the files under assets/ to try
    /// (`files`, empty for a name that can't be a file) and the note to give
    /// when none of them is there (`missing`).
    pub fn to_json(&self) -> Value {
        let files = |name: &str| file_names(name).unwrap_or_default();
        match self {
            Cmd::Play { name, bus, gain, pitch, pan, at, from } => json!({
                "op": "play", "name": name, "bus": bus, "files": files(name), "missing": missing_note("sound", name),
                "gain": gain, "pitch": pitch, "pan": pan, "at": at, "from": from,
            }),
            Cmd::Start { key, id, name, bus, looping, music, gain, pitch, pan, fade, at, from } => json!({
                "op": "start", "key": key, "id": id, "name": name, "bus": bus, "files": files(name),
                "missing": missing_note(if *music { "music" } else { "sound" }, name),
                "loop": looping, "music": music, "gain": gain, "pitch": pitch, "pan": pan, "fade": fade, "at": at, "from": from,
            }),
            Cmd::Set { key, gain, pitch, pan, fade, at } => {
                json!({"op": "set", "key": key, "gain": gain, "pitch": pitch, "pan": pan, "fade": fade, "at": at})
            }
            Cmd::Stop { key, fade, at } => json!({"op": "stop", "key": key, "fade": fade, "at": at}),
            Cmd::Make(m) => json!({
                "op": "make", "name": m.name, "rate": m.rate, "channels": m.channels, "samples": m.samples,
            }),
            Cmd::Buses(list) => json!({"op": "buses", "buses": list.iter().map(BusDef::json).collect::<Vec<_>>()}),
            Cmd::Bus { name, volume, level, effects, fade, at } => {
                json!({"op": "bus", "name": name, "volume": volume, "level": level, "effects": effects.json(), "fade": fade, "at": at})
            }
            Cmd::Note(text) => json!({"op": "note", "text": text}),
        }
    }
}

/// A voice: a sound with an id, or a looping one.
#[derive(Debug, Clone)]
struct Voice {
    name: String,
    bus: String,
    looping: bool,
    volume: f32,
    pitch: f32,
    pan: f32,
    place: Option<Place>,
    /// The fade in it started (or will start) with.
    fade: f32,
    /// Seconds into its file it starts from.
    from: f32,
    /// The key it plays under, or None while it waits for audio (a loop
    /// before the first key press, or while muted).
    key: Option<u32>,
}

/// The music track.
#[derive(Debug, Clone)]
struct Track {
    name: String,
    bus: String,
    volume: f32,
    fade: f32,
    key: Option<u32>,
}

/// The voices, the music and the levels of one game. Each call returns the
/// commands to carry out, in order.
#[derive(Debug, Clone)]
pub struct Mixer {
    buses: Buses,
    listener: Listener,
    voices: HashMap<String, Voice>,
    track: Option<Track>,
    next_key: u32,
    /// Audio can play (always on the desktop; in a browser once unlocked).
    running: bool,
    muted: bool,
    closed: bool,
    /// Notes already given, so a bad effect sent every tick is noted once.
    noted: HashSet<String>,
}

impl Default for Mixer {
    fn default() -> Mixer {
        Mixer::new()
    }
}

impl Mixer {
    pub fn new() -> Mixer {
        Mixer {
            buses: Buses::default(),
            listener: Listener::default(),
            voices: HashMap::new(),
            track: None,
            next_key: 1,
            running: true,
            muted: false,
            closed: false,
            noted: HashSet::new(),
        }
    }

    /// Can audio play now? A sound that loads while it can't is dropped,
    /// or for a loop or the music, waits ([`Mixer::unstarted`]).
    pub fn audible(&self) -> bool {
        self.running && !self.muted && !self.closed
    }

    /// The buses and the player's levels for them.
    pub fn buses(&self) -> &Buses {
        &self.buses
    }

    /// A sound's gain and pan: its volume and, when it has a place, how the
    /// listener hears it there. (Its bus adds the levels.)
    fn mix(&self, volume: f32, pan: f32, place: Option<&Place>) -> (f32, f32) {
        let gain = volume;
        match place {
            None => (gain, pan),
            Some(p) => {
                let (g, side) = self.listener.hear(p);
                (gain * g, (pan + side).clamp(-1.0, 1.0))
            }
        }
    }

    /// The voices now, as (id, name), sorted.
    pub fn voice_names(&self) -> Vec<(String, String)> {
        let mut v: Vec<_> = self.voices.iter().map(|(k, v)| (k.clone(), v.name.clone())).collect();
        v.sort();
        v
    }

    /// The music track now, if any.
    pub fn track(&self) -> Option<&str> {
        self.track.as_ref().map(|t| t.name.as_str())
    }

    /// The key the music track plays under, None while it waits or when
    /// there is no music.
    pub fn track_key(&self) -> Option<u32> {
        self.track.as_ref().and_then(|t| t.key)
    }

    /// Forget the notes given, so they are given again (hot reload).
    pub fn forget_notes(&mut self) {
        self.noted.clear();
    }

    fn note(&mut self, text: String, out: &mut Vec<Cmd>) {
        if self.noted.insert(text.clone()) {
            out.push(Cmd::Note(text));
        }
    }

    fn key(&mut self) -> u32 {
        let k = self.next_key;
        self.next_key = self.next_key.wrapping_add(1).max(1);
        k
    }

    /// A `sound-make` effect: a sound from samples, made whether or not
    /// audio can play yet, so it is there when it can.
    pub fn make(&mut self, e: &Value) -> Vec<Cmd> {
        let mut out = Vec::new();
        match SoundMake::parse(e) {
            None => {}
            Some(Ok(m)) => out.push(Cmd::Make(m)),
            Some(Err(why)) => self.note(why, &mut out),
        }
        out
    }

    /// A `sound` effect: a one-shot, or a voice (an id, or a loop).
    pub fn sound(&mut self, e: &Value) -> Vec<Cmd> {
        let mut out = Vec::new();
        let Some(s) = Sound::parse(e) else { return out };
        let (bus, note) = self.buses.route(e, SOUND);
        if let Some(n) = note {
            self.note(n, &mut out);
        }
        match s.voice() {
            Some(id) => {
                let id = id.to_string();
                self.voice(id, s, bus, &mut out);
            }
            None if self.audible() => {
                let (gain, pan) = self.mix(s.volume, s.pan, s.place.as_ref());
                // Out of earshot: nothing to play.
                if gain > 0.0 || s.place.is_none() {
                    out.push(Cmd::Play { gain, name: s.name, bus, pitch: s.pitch, pan, at: s.at, from: s.from });
                }
            }
            None => {} // a one-shot before audio can play is dropped
        }
        out
    }

    /// Start a voice, or steer the one under this id.
    fn voice(&mut self, id: String, s: Sound, bus: String, out: &mut Vec<Cmd>) {
        let (gain, pan) = self.mix(s.volume, s.pan, s.place.as_ref());
        if let Some(v) = self.voices.get_mut(&id)
            && v.name == s.name
            && v.looping == s.looping
            && v.bus == bus
        {
            (v.volume, v.pitch, v.pan, v.place) = (s.volume, s.pitch, s.pan, s.place);
            if let Some(key) = v.key {
                out.push(Cmd::Set { key, gain, pitch: s.pitch, pan, fade: s.fade, at: s.at });
            }
            return;
        }
        // Another sound under this id: it stops when the new one starts.
        if let Some(key) = self.voices.remove(&id).and_then(|v| v.key) {
            out.push(Cmd::Stop { key, fade: 0.0, at: s.at });
        }
        let v = Voice { name: s.name, bus, looping: s.looping, volume: s.volume, pitch: s.pitch, pan: s.pan, place: s.place, fade: s.fade, from: s.from, key: None };
        self.voices.insert(id.clone(), v);
        let from = out.len();
        self.start_voice(&id, out);
        // Only this effect's start is timed: a loop that waits for audio
        // starts at once when it can.
        for c in &mut out[from..] {
            if let Cmd::Start { at, .. } = c {
                *at = s.at;
            }
        }
    }

    /// Start a waiting voice if audio can play. Otherwise a loop waits for it,
    /// and any other voice is dropped.
    fn start_voice(&mut self, id: &str, out: &mut Vec<Cmd>) {
        let Some(v) = self.voices.get(id) else { return };
        if v.key.is_some() {
            return;
        }
        if !self.audible() {
            if !v.looping {
                self.voices.remove(id);
            }
            return;
        }
        let (gain, pan) = self.mix(v.volume, v.pan, v.place.as_ref());
        let key = self.key();
        let v = self.voices.get_mut(id).expect("checked above");
        v.key = Some(key);
        out.push(Cmd::Start {
            key,
            id: id.to_string(),
            name: v.name.clone(),
            bus: v.bus.clone(),
            looping: v.looping,
            music: false,
            gain,
            pitch: v.pitch,
            pan,
            fade: v.fade,
            at: None,
            from: v.from,
        });
    }

    /// A `sound-stop` effect: stop a voice, or every voice, fading out over
    /// `fade`. The second value is how many voices it stopped.
    pub fn stop(&mut self, e: &Value) -> (Vec<Cmd>, usize) {
        let mut out = Vec::new();
        let Some(st) = SoundStop::parse(e) else {
            self.note(format!("bad sound-stop effect: {e} (use a voice id, or nil for every voice)"), &mut out);
            return (out, 0);
        };
        let stopped: Vec<Voice> = match &st.id {
            Some(id) => self.voices.remove(id).into_iter().collect(),
            None => self.voices.drain().map(|(_, v)| v).collect(),
        };
        let n = stopped.len();
        out.extend(stopped.into_iter().filter_map(|v| v.key).map(|key| Cmd::Stop { key, fade: st.fade, at: st.at }));
        (out, n)
    }

    /// Stop every voice at once (the game restarts or goes away). The music plays on.
    pub fn stop_voices(&mut self) -> Vec<Cmd> {
        self.voices.drain().filter_map(|(_, v)| v.key).map(|key| Cmd::Stop { key, fade: 0.0, at: None }).collect()
    }

    /// Start, change or stop the music. The same track again only changes
    /// its volume; another one crossfades over `fade`.
    pub fn music(&mut self, e: &Value) -> Vec<Cmd> {
        let mut out = Vec::new();
        let Some(m) = Music::parse(e) else {
            self.note(format!("bad music effect: {e} (use a track name, or nil to stop)"), &mut out);
            return out;
        };
        let Some(name) = m.track else {
            self.stop_music(m.fade, &mut out);
            return out;
        };
        let (bus, note) = self.buses.route(e, MUSIC);
        if let Some(n) = note {
            self.note(n, &mut out);
        }
        if let Some(t) = &mut self.track
            && t.name == name
            && t.bus == bus
        {
            t.volume = m.volume;
            if let Some(key) = t.key {
                out.push(Cmd::Set { key, gain: m.volume, pitch: 1.0, pan: 0.0, fade: m.fade, at: None });
            }
            return out;
        }
        self.stop_music(m.fade, &mut out);
        self.track = Some(Track { name, bus, volume: m.volume, fade: m.fade, key: None });
        self.start_music(&mut out);
        out
    }

    fn stop_music(&mut self, fade: f32, out: &mut Vec<Cmd>) {
        if let Some(key) = self.track.take().and_then(|t| t.key) {
            out.push(Cmd::Stop { key, fade, at: None });
        }
    }

    /// Start the music if it waits and audio can play.
    fn start_music(&mut self, out: &mut Vec<Cmd>) {
        if !self.audible() || self.track.as_ref().is_none_or(|t| t.key.is_some()) {
            return;
        }
        let key = self.key();
        let t = self.track.as_mut().expect("checked above");
        t.key = Some(key);
        out.push(Cmd::Start {
            key,
            id: String::new(),
            name: t.name.clone(),
            bus: t.bus.clone(),
            looping: true,
            music: true,
            gain: t.volume,
            pitch: 1.0,
            pan: 0.0,
            fade: t.fade,
            at: None,
            from: 0.0,
        });
    }

    /// Start the music and the loops that wait for audio.
    fn start_waiting(&mut self, out: &mut Vec<Cmd>) {
        self.start_music(out);
        let mut waiting: Vec<String> = self.voices.iter().filter(|(_, v)| v.key.is_none()).map(|(k, _)| k.clone()).collect();
        waiting.sort(); // the same order every time
        for id in waiting {
            self.start_voice(&id, out);
        }
    }

    /// A `volume` effect: change the player's levels, which are the buses'
    /// (master, music, sound or a game's); everything on them follows at
    /// once. The second value is true when a level changed.
    pub fn volume(&mut self, e: &Value) -> (Vec<Cmd>, bool) {
        let mut out = Vec::new();
        let (cmds, note) = self.buses.volume(e.get("volume").unwrap_or(&Value::Null));
        if let Some(n) = note {
            self.note(n, &mut out);
        }
        let changed = !cmds.is_empty();
        out.extend(cmds);
        (out, changed)
    }

    /// config()'s `buses:` (crates/gay-formats/src/audio_buses.rs): build
    /// them, or change them on a hot reload. The same value again does nothing.
    pub fn configure_buses(&mut self, v: &Value) -> Vec<Cmd> {
        let mut out = Vec::new();
        let (cmds, notes) = self.buses.configure(v);
        for n in notes {
            self.note(n, &mut out);
        }
        out.extend(cmds);
        out
    }

    /// A `bus` effect: change a bus's volume and effects live. The second
    /// value says what changed, for a log (`world lowpass=600`).
    pub fn bus(&mut self, e: &Value) -> (Vec<Cmd>, Option<String>) {
        let mut out = Vec::new();
        match self.buses.change(e) {
            Ok(Some((c, log))) => {
                out.push(c);
                return (out, Some(log));
            }
            Ok(None) => {}
            Err(why) => self.note(why, &mut out),
        }
        (out, None)
    }

    /// Steer the playing voices (only the positioned ones when `placed`) to
    /// their gain and pan now, ramping over `fade`.
    fn steer_all(&self, placed: bool, fade: f32, out: &mut Vec<Cmd>) {
        let mut playing: Vec<&Voice> = self.voices.values().filter(|v| v.key.is_some() && (!placed || v.place.is_some())).collect();
        playing.sort_by_key(|v| v.key);
        for v in playing {
            let key = v.key.expect("filtered");
            let (gain, pan) = self.mix(v.volume, v.pan, v.place.as_ref());
            out.push(Cmd::Set { key, gain, pitch: v.pitch, pan, fade, at: None });
        }
    }

    /// A `listener` effect: who hears the positioned sounds moved or turned.
    /// The positioned voices follow over [`FOLLOW`]; the second value is
    /// true when it changed.
    pub fn listener(&mut self, e: &Value) -> (Vec<Cmd>, bool) {
        let mut out = Vec::new();
        match Listener::parse(e) {
            None => {}
            Some(Err(why)) => self.note(why, &mut out),
            Some(Ok(l)) if l == self.listener => {}
            Some(Ok(l)) => {
                self.listener = l;
                self.steer_all(true, FOLLOW, &mut out);
                return (out, true);
            }
        }
        (out, false)
    }

    /// Whether audio can play (a browser: the AudioContext runs). When it
    /// starts to, the music and the loops that wait start.
    pub fn set_running(&mut self, running: bool) -> Vec<Cmd> {
        let mut out = Vec::new();
        let was = self.audible();
        self.running = running;
        if !was && self.audible() {
            self.start_waiting(&mut out);
        }
        out
    }

    /// Mute (the REPL's `:mute`): every voice and the music stop at once; the
    /// loops and the music wait and start again on unmute.
    pub fn set_muted(&mut self, muted: bool) -> Vec<Cmd> {
        let mut out = Vec::new();
        self.muted = muted;
        if muted {
            let mut ids: Vec<String> = self.voices.keys().cloned().collect();
            ids.sort();
            for id in ids {
                let v = self.voices.get_mut(&id).expect("listed");
                let Some(key) = v.key.take() else { continue };
                out.push(Cmd::Stop { key, fade: 0.0, at: None });
                if !v.looping {
                    self.voices.remove(&id);
                }
            }
            if let Some(key) = self.track.as_mut().and_then(|t| t.key.take()) {
                out.push(Cmd::Stop { key, fade: 0.0, at: None });
            }
        } else {
            self.start_waiting(&mut out);
        }
        out
    }

    /// The game is going away: stop its music and voices for good.
    pub fn close(&mut self) -> Vec<Cmd> {
        let mut out = self.stop_voices();
        self.stop_music(0.0, &mut out);
        self.closed = true;
        out
    }

    /// The voice or track under `key` ended, or its sound could not be
    /// loaded: it is forgotten, so its id (or the same track) plays again.
    pub fn ended(&mut self, key: u32) {
        self.voices.retain(|_, v| v.key != Some(key));
        if self.track.as_ref().is_some_and(|t| t.key == Some(key)) {
            self.track = None;
        }
    }

    /// The sound under `key` loaded while audio could not play: a loop or
    /// the music waits to start again, any other voice is dropped.
    pub fn unstarted(&mut self, key: u32) {
        let id = self.voices.iter().find(|(_, v)| v.key == Some(key)).map(|(k, _)| k.clone());
        if let Some(id) = id {
            let v = self.voices.get_mut(&id).expect("found");
            if v.looping {
                v.key = None;
            } else {
                self.voices.remove(&id);
            }
        }
        if let Some(t) = self.track.as_mut().filter(|t| t.key == Some(key)) {
            t.key = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_sound() {
        let s = Sound::parse(&json!({"sound": "hit"})).unwrap();
        assert_eq!(s, Sound { name: "hit".into(), volume: 1.0, pitch: 1.0, pan: 0.0, id: None, looping: false, fade: 0.0, at: None, bus: None, from: 0.0, place: None });
        assert_eq!(s.voice(), None);
        let s = Sound::parse(&json!({"sound": "hit", "volume": 9, "pitch": 0, "pan": -3, "from": -2})).unwrap();
        assert_eq!((s.volume, s.pitch, s.pan, s.from), (4.0, 0.05, -1.0, 0.0));
        assert_eq!(Sound::parse(&json!({"sound": "hit", "from": 2.5})).unwrap().from, 2.5);
        assert!(Sound::parse(&json!({"sound": 3})).is_none());
    }

    #[test]
    fn parse_sound_make() {
        let m = |e: Value| SoundMake::parse(&e).unwrap();
        let ok = m(json!({"sound-make": "blip", "rate": 8000, "samples": [0, 0.5, -2, 1]})).unwrap();
        assert_eq!(ok, SoundMake { name: "blip".into(), rate: 8000, channels: 1, samples: vec![0.0, 0.5, -1.0, 1.0] });
        let st = m(json!({"sound-make": "st", "channels": 2, "samples": [0.1, 0.2]})).unwrap();
        assert_eq!((st.rate, st.channels), (44_100, 2));
        assert!(SoundMake::parse(&json!({"sound": "x"})).is_none());
        for (e, why) in [
            (json!({"sound-make": "", "samples": [0]}), "wants a name"),
            (json!({"sound-make": "a", "rate": 10, "samples": [0]}), "rate wants"),
            (json!({"sound-make": "a", "channels": 3, "samples": [0]}), "channels is 1 or 2"),
            (json!({"sound-make": "a", "samples": []}), "has 0 samples"),
            (json!({"sound-make": "a", "channels": 2, "samples": [0, 0, 0]}), "has 3 samples"),
            (json!({"sound-make": "a", "samples": [0, "x"]}), "sample 1 is"),
            (json!({"sound-make": "a"}), "wants \"samples\""),
        ] {
            let err = m(e).unwrap_err();
            assert!(err.contains(why), "{err}");
        }
    }

    #[test]
    fn make_before_audio_runs() {
        let mut m = Mixer::new();
        m.set_running(false);
        let c = m.make(&json!({"sound-make": "blip", "samples": [0.5]}));
        assert!(matches!(&c[..], [Cmd::Make(s)] if s.name == "blip"), "{c:?}");
        assert_eq!(c[0].to_json()["samples"], json!([0.5]));
        let bad = json!({"sound-make": "blip"});
        assert!(matches!(&m.make(&bad)[..], [Cmd::Note(_)]));
        assert!(m.make(&bad).is_empty(), "noted once");
    }

    #[test]
    fn parse_at() {
        let at = |e: Value| Sound::parse(&e).unwrap().at;
        assert_eq!(at(json!({"sound": "kick", "at": 0.0042})), Some(0.0042));
        assert_eq!(at(json!({"sound": "kick", "at": -1})), Some(0.0));
        assert_eq!(at(json!({"sound": "kick", "at": 99})), Some(MAX_AT));
        assert_eq!(at(json!({"sound": "kick", "at": "soon"})), None);
        assert_eq!(at(json!({"sound": "kick"})), None);
    }

    #[test]
    fn timeline_keeps_ticks_apart() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let mut tl = Timeline::default();
        // The first tick (nominal 2.0 s) is placed the latency after now.
        assert!(close(tl.when(Some(2.0), 0.0, 10.0), 10.0 + AT_LATENCY));
        // Later ticks keep their spacing however late they run: the tick at
        // 2.1 s plays 0.1 s after the first, though it runs 0.13 s after it.
        assert!(close(tl.when(Some(2.1), 0.004, 10.13), 10.1 + AT_LATENCY + 0.004));
        // A stall: the tick at 2.2 s runs at 10.4, 0.15 s late. Its sound
        // plays at once (one with a later `at` still on time), and the
        // timeline stays: the ticks the game catches up on are back on time,
        // not shifted by the stall for good (#751).
        assert!(close(tl.when(Some(2.2), 0.0, 10.4), 10.4));
        assert!(close(tl.when(Some(2.2), 0.25, 10.4), 10.25 + 0.25));
        assert!(close(tl.when(Some(2.4), 0.0, 10.41), 10.4 + AT_LATENCY));
        // Late for longer than LATE_GRACE (the loop dropped 0.1 s): placed
        // again from now, and kept from there.
        assert!(close(tl.when(Some(2.5), 0.0, 10.65), 10.65));
        assert!(close(tl.when(Some(2.6), 0.0, 10.75), 10.75));
        assert!(close(tl.when(Some(2.8), 0.0, 10.95), 10.95 + AT_LATENCY));
        assert!(close(tl.when(Some(2.9), 0.0, 10.97), 11.05 + AT_LATENCY));
        // A restart (nominal time back to 0), later than LATE_GRACE at once,
        // is placed again too.
        assert!(close(tl.when(Some(0.0), 0.0, 11.0), 11.0 + AT_LATENCY));
        // A turn-based game has no nominal time: from now.
        assert!(close(tl.when(None, 0.01, 20.0), 20.0 + AT_LATENCY + 0.01));
    }

    /// `from` starts a one-shot, a voice or a loop that waited for audio
    /// that far into its file, and the page hears it too.
    #[test]
    fn from_starts_part_way_through() {
        let mut m = Mixer::new();
        let c = m.sound(&json!({"sound": "talk", "from": 1.5}));
        assert!(matches!(&c[..], [Cmd::Play { from, .. }] if *from == 1.5), "{c:?}");
        assert_eq!(c[0].to_json()["from"], json!(1.5f32));
        let c = m.sound(&json!({"sound": "talk", "id": "t", "from": 2.0}));
        assert!(matches!(&c[..], [Cmd::Start { from, .. }] if *from == 2.0), "{c:?}");
        assert_eq!(c[0].to_json()["from"], json!(2.0f32));
        let mut m = Mixer::new();
        m.set_running(false);
        assert!(m.sound(&json!({"sound": "hum", "loop": true, "from": 0.5})).is_empty());
        let c = m.set_running(true);
        assert!(matches!(&c[..], [Cmd::Start { from, looping: true, .. }] if *from == 0.5), "{c:?}");
        let c = m.music(&json!({"music": "theme"}));
        assert!(matches!(&c[..], [Cmd::Start { from, music: true, .. }] if *from == 0.0), "{c:?}");
    }

    #[test]
    fn at_times_starts_steers_and_stops() {
        let near = |a: &Option<f32>, b: f32| a.is_some_and(|a| (a - b).abs() < 1e-6);
        let mut m = Mixer::new();
        let c = m.sound(&json!({"sound": "kick", "at": 0.01}));
        assert!(matches!(&c[..], [Cmd::Play { at, .. }] if near(at, 0.01)), "{c:?}");
        let c = m.sound(&json!({"sound": "pad", "id": "p", "at": 0.02}));
        assert!(matches!(&c[..], [Cmd::Start { at, .. }] if near(at, 0.02)), "{c:?}");
        // A steer with `at` is timed like a start; without, it is at once.
        let c = m.sound(&json!({"sound": "pad", "id": "p", "volume": 0.5, "fade": 0.1, "at": 0.03}));
        assert!(matches!(&c[..], [Cmd::Set { at, fade, .. }] if near(at, 0.03) && *fade == 0.1), "{c:?}");
        let c = m.sound(&json!({"sound": "pad", "id": "p", "volume": 0.4}));
        assert!(matches!(&c[..], [Cmd::Set { at: None, .. }]), "{c:?}");
        // Another sound under the id: the old one stops when the new one starts.
        let c = m.sound(&json!({"sound": "lead", "id": "p", "at": 0.04}));
        assert!(matches!(&c[..], [Cmd::Stop { at: a, fade, .. }, Cmd::Start { at: b, .. }]
            if near(a, 0.04) && near(b, 0.04) && *fade == 0.0), "{c:?}");
        // sound-stop with `at` (and a fade that begins then).
        let (c, n) = m.stop(&json!({"sound-stop": "p", "fade": 0.2, "at": 0.05}));
        assert_eq!(n, 1);
        assert!(matches!(&c[..], [Cmd::Stop { at, fade, .. }] if near(at, 0.05) && *fade == 0.2), "{c:?}");
        assert_eq!(c[0].to_json()["at"], json!(0.05f32));
        // A loop that waited for audio starts at once when it can.
        let mut m = Mixer::new();
        m.set_running(false);
        assert!(m.sound(&json!({"sound": "rain", "loop": true, "at": 0.03})).is_empty());
        let c = m.set_running(true);
        assert!(matches!(&c[..], [Cmd::Start { at: None, .. }]), "{c:?}");
    }

    #[test]
    fn pan_gains_by_side() {
        assert_eq!(pan_gains(0.0), [1.0, 1.0]);
        assert_eq!(pan_gains(0.5), [0.5, 1.0]);
        assert_eq!(pan_gains(-1.0), [1.0, 0.0]);
    }

    #[test]
    fn parse_music() {
        assert_eq!(Music::parse(&json!({"music": "theme", "volume": 0.5})).unwrap(),
            Music { track: Some("theme".into()), volume: 0.5, bus: None, fade: 0.0 });
        assert_eq!(Music::parse(&json!({"music": "boss", "fade": 1.5})).unwrap().fade, 1.5);
        assert_eq!(Music::parse(&json!({"music": "boss", "fade": -1})).unwrap().fade, 0.0);
        assert_eq!(Music::parse(&json!({"music": null})).unwrap().track, None);
        assert!(Music::parse(&json!({"music": 1})).is_none());
    }

    #[test]
    fn parse_voices() {
        let s = Sound::parse(&json!({"sound": "engine", "id": "car", "loop": true, "fade": 0.5})).unwrap();
        assert_eq!((s.id.as_deref(), s.looping, s.fade, s.voice()), (Some("car"), true, 0.5, Some("car")));
        // A loop without an id is its own voice; a number is an id too.
        assert_eq!(Sound::parse(&json!({"sound": "rain", "loop": true})).unwrap().voice(), Some("rain"));
        assert_eq!(Sound::parse(&json!({"sound": "hit", "id": 3})).unwrap().voice(), Some("3"));
        assert_eq!(Sound::parse(&json!({"sound": "hit", "loop": "yes"})).unwrap().voice(), None);
        assert_eq!(SoundStop::parse(&json!({"sound-stop": "car", "fade": 0.3})).unwrap(),
            SoundStop { id: Some("car".into()), fade: 0.3, at: None });
        assert_eq!(SoundStop::parse(&json!({"sound-stop": null, "at": 0.02})).unwrap().at, Some(0.02));
        assert_eq!(SoundStop::parse(&json!({"sound-stop": null})).unwrap().id, None);
        assert!(SoundStop::parse(&json!({"sound-stop": [1]})).is_none());
        assert!(is_one_shot(&json!({"sound": "hit"})));
        assert!(!is_one_shot(&json!({"sound": "hit", "id": "x"})));
    }

    #[test]
    fn volume_effects() {
        assert!(is_volume_effect(&json!({"volume": {"music": 0.5}})));
        assert!(!is_volume_effect(&json!({"sound": "hit", "volume": 0.5})));
        assert!(!is_volume_effect(&json!({"music": "theme", "volume": 0.5})));
    }

    #[test]
    fn files_to_try() {
        let v = |a: &[&str]| Some(a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(file_names("hit"), v(&["hit.wav", "hit.ogg", "hit.mp3"]));
        assert_eq!(file_names("hit.mp3"), v(&["hit.mp3"]));
        assert_eq!(file_names("videos/intro.webm"), v(&["videos/intro.webm"]));
        assert_eq!(file_names("sfx/hit"), v(&["sfx/hit.wav", "sfx/hit.ogg", "sfx/hit.mp3"]));
        assert_eq!(file_names("v1.2/hit"), v(&["v1.2/hit.wav", "v1.2/hit.ogg", "v1.2/hit.mp3"]));
        assert_eq!(file_names("../a"), None);
        assert_eq!(file_names(""), None);
    }

    fn keys(cmds: &[Cmd]) -> Vec<(&'static str, u32)> {
        cmds.iter()
            .filter_map(|c| match c {
                Cmd::Start { key, .. } => Some(("start", *key)),
                Cmd::Set { key, .. } => Some(("set", *key)),
                Cmd::Stop { key, .. } => Some(("stop", *key)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn voices_by_id() {
        let mut a = Mixer::new();
        let pair = |id: &str, n: &str| (id.to_string(), n.to_string());
        let c = a.sound(&json!({"sound": "engine", "id": "car", "loop": true}));
        assert_eq!(keys(&c), [("start", 1)]);
        let c = a.sound(&json!({"sound": "engine", "id": "car", "loop": true, "pitch": 1.5, "pan": -0.5, "volume": 0.5}));
        assert_eq!(c, [Cmd::Set { key: 1, gain: 0.5, pitch: 1.5, pan: -0.5, fade: 0.0, at: None }], "the same id steers it live");
        a.sound(&json!({"sound": "rain", "loop": true}));
        let c = a.sound(&json!({"sound": "hit"}));
        assert_eq!(c, [Cmd::Play { name: "hit".into(), bus: "sound".into(), gain: 1.0, pitch: 1.0, pan: 0.0, at: None, from: 0.0 }], "a one-shot is no voice");
        assert_eq!(a.voice_names(), [pair("car", "engine"), pair("rain", "rain")]);
        // Another sound under the same id replaces it.
        let c = a.sound(&json!({"sound": "horn", "id": "car"}));
        assert_eq!(keys(&c), [("stop", 1), ("start", 3)]);
        assert_eq!(a.voice_names(), [pair("car", "horn"), pair("rain", "rain")]);
        let (c, n) = a.stop(&json!({"sound-stop": "car", "fade": 0.3}));
        assert_eq!((c, n), (vec![Cmd::Stop { key: 3, fade: 0.3, at: None }], 1));
        assert_eq!(a.voice_names(), [pair("rain", "rain")]);
        assert_eq!(a.stop(&json!({"sound-stop": "nothing"})).1, 0);
        a.sound(&json!({"sound": "engine", "id": "car", "loop": true}));
        assert_eq!(a.stop(&json!({"sound-stop": null})).1, 2);
        assert!(a.voice_names().is_empty());
        // A bad sound-stop is noted once.
        let (c, _) = a.stop(&json!({"sound-stop": [1]}));
        assert!(matches!(&c[..], [Cmd::Note(n)] if n.contains("bad sound-stop")));
        assert!(a.stop(&json!({"sound-stop": [1]})).0.is_empty());
    }

    #[test]
    fn an_ended_voice_plays_again() {
        let mut a = Mixer::new();
        a.sound(&json!({"sound": "hit", "id": "h"}));
        assert_eq!(a.voice_names().len(), 1);
        // Steering it while it plays changes it; once it ends, the id starts anew.
        assert_eq!(keys(&a.sound(&json!({"sound": "hit", "id": "h"}))), [("set", 1)]);
        a.ended(1);
        assert!(a.voice_names().is_empty());
        assert_eq!(keys(&a.sound(&json!({"sound": "hit", "id": "h"}))), [("start", 2)]);
        a.ended(99); // an old key: nothing
        assert_eq!(a.voice_names().len(), 1);
    }

    #[test]
    fn levels_are_bus_gains_and_sounds_keep_their_own() {
        let mut a = Mixer::new();
        a.volume(&json!({"volume": {"music": 0.5}}));
        let (c, changed) = a.volume(&json!({"volume": {"master": 0.8}}));
        assert!(changed);
        assert!(matches!(&c[..], [Cmd::Bus { name, level: Some(l), volume: None, fade, .. }] if name == "master" && (l - 0.8).abs() < 1e-6 && *fade == 0.0));
        assert_eq!(a.buses().show_levels(), "master 0.8 music 0.5 sound 1");
        // A sound's own gain is its volume: the bus holds the levels.
        let c = a.music(&json!({"music": "theme", "volume": 0.5}));
        assert!(matches!(&c[..], [Cmd::Start { music: true, looping: true, gain, bus, .. }] if *gain == 0.5 && bus == "music"));
        let c = a.sound(&json!({"sound": "engine", "id": "car", "loop": true, "volume": 0.5}));
        assert!(matches!(&c[..], [Cmd::Start { gain, bus, .. }] if *gain == 0.5 && bus == "sound"));
        // The same levels again change nothing; a bad one is noted once.
        assert_eq!(a.volume(&json!({"volume": {"master": 0.8}})), (vec![], false));
        assert_eq!(a.volume(&json!({"volume": {"sfx": 1}})).0.len(), 1);
        assert_eq!(a.volume(&json!({"volume": {"sfx": 1}})).0.len(), 0);
    }

    #[test]
    fn sounds_and_music_play_on_their_buses() {
        let mut a = Mixer::new();
        let c = a.configure_buses(&json!({"voice": {"parent": "sound"}, "score": {}}));
        assert!(matches!(&c[..], [Cmd::Buses(b)] if b.len() == 5));
        assert!(a.configure_buses(&json!({"voice": {"parent": "sound"}, "score": {}})).is_empty(), "same again: nothing");
        let c = a.sound(&json!({"sound": "line", "bus": "voice"}));
        assert!(matches!(&c[..], [Cmd::Play { bus, .. }] if bus == "voice"));
        let c = a.sound(&json!({"sound": "hum", "bus": "nowhere"}));
        assert!(matches!(&c[..], [Cmd::Note(n), Cmd::Play { bus, .. }] if n.contains("\"nowhere\"") && bus == "sound"), "{c:?}");
        // A voice moved to another bus starts again there.
        assert_eq!(keys(&a.sound(&json!({"sound": "hum", "id": "h", "loop": true}))), [("start", 1)]);
        assert_eq!(keys(&a.sound(&json!({"sound": "hum", "id": "h", "loop": true}))), [("set", 1)]);
        assert_eq!(keys(&a.sound(&json!({"sound": "hum", "id": "h", "loop": true, "bus": "voice"}))), [("stop", 1), ("start", 2)]);
        let c = a.music(&json!({"music": "theme", "bus": "score"}));
        assert!(matches!(&c[..], [Cmd::Start { music: true, bus, .. }] if bus == "score"));
        // The bus effect steers a bus; a bus or sound effect is no volume effect.
        let (c, log) = a.bus(&json!({"bus": "score", "volume": 0.5, "fade": 1}));
        assert!(matches!(&c[..], [Cmd::Bus { name, volume: Some(v), level: None, fade, .. }] if name == "score" && *v == 0.5 && *fade == 1.0));
        assert_eq!(log.as_deref(), Some("score volume=0.5 fade=1"));
        assert!(!is_volume_effect(&json!({"bus": "score", "volume": 0.5})) && is_bus_effect(&json!({"bus": "score", "volume": 0.5})));
        assert!(!is_bus_effect(&json!({"sound": "x", "bus": "score"})));
        let (c, log) = a.bus(&json!({"bus": "ghost"}));
        assert!(matches!(&c[..], [Cmd::Note(_)]) && log.is_none());
    }

    #[test]
    fn music_crossfades() {
        let mut a = Mixer::new();
        a.music(&json!({"music": "theme"}));
        let c = a.music(&json!({"music": "theme", "volume": 0.5, "fade": 2}));
        assert_eq!(c, [Cmd::Set { key: 1, gain: 0.5, pitch: 1.0, pan: 0.0, fade: 2.0, at: None }], "same track: only the volume");
        let c = a.music(&json!({"music": "boss", "fade": 1.5}));
        assert!(matches!(&c[..], [Cmd::Stop { key: 1, fade: 1.5, .. }, Cmd::Start { key: 2, fade: 1.5, .. }]), "{c:?}");
        assert_eq!(a.track(), Some("boss"));
        assert_eq!(a.music(&json!({"music": null, "fade": 1})), [Cmd::Stop { key: 2, fade: 1.0, at: None }]);
        assert_eq!(a.track(), None);
        assert!(matches!(&a.music(&json!({"music": 1}))[..], [Cmd::Note(_)]));
        // A track that can't load is forgotten, so the same effect tries again.
        a.music(&json!({"music": "gone"}));
        a.ended(3);
        assert_eq!(a.track(), None);
        assert_eq!(keys(&a.music(&json!({"music": "gone"}))), [("start", 4)]);
    }

    #[test]
    fn waits_for_audio() {
        let mut a = Mixer::new();
        a.set_running(false); // a browser before the first key press
        assert!(a.sound(&json!({"sound": "rain", "loop": true})).is_empty(), "a loop waits");
        assert!(a.sound(&json!({"sound": "hit"})).is_empty(), "a one-shot is dropped");
        assert!(a.sound(&json!({"sound": "hit", "id": "h"})).is_empty(), "so is a one-shot voice");
        assert!(a.music(&json!({"music": "theme", "fade": 1})).is_empty(), "the music waits");
        assert_eq!(a.voice_names(), [("rain".to_string(), "rain".to_string())]);
        let c = a.set_running(true);
        assert!(matches!(&c[..], [Cmd::Start { music: true, fade: 1.0, .. }, Cmd::Start { looping: true, music: false, .. }]), "{c:?}");
        assert!(a.set_running(true).is_empty(), "only once");
        // A loop that loads while audio can't play waits again; a one-shot voice goes.
        a.sound(&json!({"sound": "hit", "id": "h"}));
        a.unstarted(2);
        a.unstarted(3);
        assert_eq!(a.voice_names(), [("rain".to_string(), "rain".to_string())]);
        assert_eq!(keys(&a.set_running(false)), []);
        assert_eq!(keys(&a.set_running(true)), [("start", 4)]);
    }

    #[test]
    fn mute_and_close() {
        let mut a = Mixer::new();
        a.music(&json!({"music": "theme"}));
        a.sound(&json!({"sound": "rain", "loop": true}));
        a.sound(&json!({"sound": "hit", "id": "h"}));
        let c = a.set_muted(true);
        assert_eq!(keys(&c), [("stop", 3), ("stop", 2), ("stop", 1)]);
        assert!(!a.audible());
        assert!(a.sound(&json!({"sound": "hit"})).is_empty());
        assert_eq!(a.voice_names(), [("rain".to_string(), "rain".to_string())], "the loop waits");
        assert_eq!(keys(&a.set_muted(false)), [("start", 4), ("start", 5)], "music and loops start again");
        let c = a.close();
        assert_eq!(keys(&c), [("stop", 5), ("stop", 4)]);
        assert!(a.music(&json!({"music": "theme"})).is_empty(), "closed for good");
        assert!(a.set_running(true).is_empty());
    }

    #[test]
    fn commands_as_json() {
        let c = Cmd::Start { key: 7, id: "car".into(), name: "engine".into(), bus: "sound".into(), looping: true, music: false, gain: 0.5, pitch: 1.0, pan: 0.0, fade: 0.0, at: None, from: 0.0 };
        let j = c.to_json();
        assert_eq!(j["op"], "start");
        assert_eq!(j["files"], json!(["engine.wav", "engine.ogg", "engine.mp3"]));
        assert_eq!(j["loop"], true);
        assert_eq!(j["missing"], "sound \"engine\": no assets/engine.(wav|ogg|mp3)");
        assert_eq!(j["bus"], "sound");
        assert_eq!(Cmd::Play { name: "../x".into(), bus: "sound".into(), gain: 1.0, pitch: 1.0, pan: 0.0, at: None, from: 0.0 }.to_json()["files"], json!([]));
        assert_eq!(Cmd::Stop { key: 1, fade: 0.5, at: None }.to_json(), json!({"op": "stop", "key": 1, "fade": 0.5, "at": null}));
    }
    /// A sound with `pos` is quieter with distance from the listener and
    /// panned to its side; a `listener` effect moves who hears it, and the
    /// positioned voices (only those) follow over a short ramp.
    #[test]
    fn positioned_sounds_follow_the_listener() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let play = |c: &[Cmd]| match c {
            [Cmd::Play { gain, pan, .. }] => (*gain, *pan),
            _ => panic!("one play, not {c:?}"),
        };
        let mut a = Mixer::new();
        // The default listener: at the origin facing -z, so +x is its right.
        let (g, p) = play(&a.sound(&json!({"sound": "hit", "pos": [0.5, 0, 0]})));
        assert!(close(g, 1.0) && close(p, 1.0), "within near: full volume, right ear: {g} {p}");
        let (g, p) = play(&a.sound(&json!({"sound": "hit", "pos": [0, 0, -4], "volume": 0.5})));
        assert!(close(g, 0.125) && close(p, 0.0), "4 ahead: near / 4, centred: {g} {p}");
        let (g, p) = play(&a.sound(&json!({"sound": "hit", "pos": [-3, 4], "near": 2, "pan": 0.1})));
        assert!(close(g, 0.4) && close(p, -0.5), "[x y] at 5: 2 / 5, pan -0.6 + 0.1: {g} {p}");
        let (g, _) = play(&a.sound(&json!({"sound": "hit", "pos": [0, 0, 9], "range": 10})));
        assert!(close(g, 1.0 / 9.0 * 0.5), "fading over the last fifth of range: {g}");
        assert!(a.sound(&json!({"sound": "hit", "pos": [0, 0, 11], "range": 10})).is_empty(), "out of earshot");
        assert_eq!(Sound::parse(&json!({"sound": "hit", "pos": [1, 2, 3, 4]})).unwrap().place, None);
        // Voices: one placed, one not.
        a.sound(&json!({"sound": "fire", "id": "fire", "loop": true, "pos": [2, 0, 0]}));
        a.sound(&json!({"sound": "rain", "loop": true}));
        // Turned to face +x (fire straight ahead) and stepped back 2: fire at 4, centred.
        let (c, moved) = a.listener(&json!({"listener": [-2, 0, 0], "target": [5, 0, 0]}));
        assert!(moved);
        match &c[..] {
            [Cmd::Set { key, gain, pan, fade, .. }] => {
                assert_eq!(*key, 1, "only the placed voice");
                assert!(close(*gain, 0.25) && close(*pan, 0.0) && close(*fade, FOLLOW), "{c:?}");
            }
            _ => panic!("one set, not {c:?}"),
        }
        assert!(a.listener(&json!({"listener": [-2, 0, 0], "target": [5, 0, 0]})).0.is_empty(), "the same listener: nothing");
        // A volume change is the bus's: the voice keeps where it is heard.
        let (c, _) = a.volume(&json!({"volume": {"sound": 0.5}}));
        assert!(matches!(&c[..], [Cmd::Bus { name, level: Some(l), .. }] if name == "sound" && close(*l, 0.5)), "{c:?}");
        // Facing -x now, the fire (at +x) is behind: centred; one at +z is on the left.
        a.listener(&json!({"listener": [0, 0, 0], "target": [-1, 0, 0]}));
        let (_, p) = play(&a.sound(&json!({"sound": "hit", "pos": [0, 0, 3]})));
        assert!(close(p, -1.0), "facing -x, +z is to the left: {p}");
        // Bad listeners are noted, and change nothing.
        let (c, moved) = a.listener(&json!({"listener": "here"}));
        assert!(!moved && matches!(&c[..], [Cmd::Note(_)]), "{c:?}");
    }
}
