//! Sound from numbers, a native plugin (#476): sfxr-style one-shot effects
//! (a coin, a laser, an explosion from a few parameters), notes for
//! instruments (oscillators, unison, FM, an ADSR envelope, a resonant
//! filter, glide and vibrato), and mixing and echo. Each function gives
//! back samples from -1 to 1, which `make-sound` (the `sound-make` effect)
//! turns into a sound that `play-sound` then plays like a file, on the
//! desktop and in the browser:
//!
//! ```yaml
//! BASS =:: {wave: saw, note: A2, secs: 0.4, cutoff: 600, filter-env: 2000}
//!
//! defn init(env):
//!   fx: hash-map() make-sound("coin" synth-sfx(synth-preset("coin" 3)))
//!     make-sound("bass" synth-tone(BASS))
//! ```
//!
//! A game asks for it with `requires: [synth]`. Rendering happens when the
//! game calls a function, not in the mixer, so a sound is made once (in
//! `init`, or when a player changes it) and played many times. Nothing is
//! kept between calls; the same parameters give the same samples
//! everywhere (noise is seeded, and the maths is `libm`'s on every target).
//! The parameters are physical (seconds, Hz, octaves a second), after
//! DrPetter's sfxr, not its 0-to-1 sliders. docs/synth.md has them all.

mod dsp;
mod presets;

use dsp::{Part, Rng, Sfx, Tone, Vowel, Wave};
use gay_plugin::{NativeFunction, NativePlugin};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Synth;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "synth-sfx",
        args: "params",
        min_args: 1,
        doc: "Samples of an sfxr-style effect for make-sound: params \"wave\" (square saw sine triangle noise), \"freq\" Hz, \"slide\" octaves a second, \"attack\" \"sustain\" \"decay\" seconds, \"punch\", \"lowpass\"/\"highpass\" Hz and more (docs/synth.md); synth-preset makes them.",
        f: synth_sfx,
    },
    NativeFunction {
        name: "synth-preset",
        args: "kind seed?",
        min_args: 1,
        doc: "Parameters for synth-sfx that sound like kind (coin laser explosion powerup hit jump blip kick snare hat random), picked from seed (0): the same seed gives the same sound.",
        f: synth_preset,
    },
    NativeFunction {
        name: "synth-mutate",
        args: "params amount? seed?",
        min_args: 1,
        doc: "synth-sfx parameters with each number nudged by up to amount (0.1, a tenth) of itself, picked from seed (0): a sound like it but not the same.",
        f: synth_mutate,
    },
    NativeFunction {
        name: "synth-tone",
        args: "opts",
        min_args: 1,
        doc: "Samples of a note for make-sound: opts \"wave\", \"note\" (\"A4\", or a MIDI number) or \"freq\" Hz, \"secs\" held, \"attack\" \"decay\" \"sustain\" \"release\", \"voices\" + \"detune\" cents, \"fm-ratio\" + \"fm-depth\", \"cutoff\" + \"resonance\" + \"filter-env\", \"formant\" vowels, \"glide-from\" + \"glide\", \"vibrato\" (docs/synth.md).",
        f: synth_tone,
    },
    NativeFunction {
        name: "synth-mix",
        args: "parts opts?",
        min_args: 1,
        doc: "Samples adding up parts, each samples or a map {\"samples\" s \"at\" seconds \"gain\" g}; opts \"rate\" (44100) is what \"at\" counts in.",
        f: synth_mix,
    },
    NativeFunction {
        name: "synth-echo",
        args: "samples opts?",
        min_args: 1,
        doc: "The samples with echoes: opts \"delay\" seconds (0.25), \"feedback\" (0.4) how loud each echo is from the one before, \"wet\" (0.5) how loud they are, \"tail\" most seconds added (2), \"rate\" (44100).",
        f: synth_echo,
    },
    NativeFunction {
        name: "synth-freq",
        args: "note",
        min_args: 1,
        doc: "The frequency in Hz of a note: a name such as \"A4\", \"C#3\" or \"Eb5\", or a MIDI number (69 is A4, 440 Hz).",
        f: synth_freq,
    },
];

impl NativePlugin for Synth {
    fn name(&self) -> &'static str {
        "synth"
    }

    fn description(&self) -> &'static str {
        "Sound from numbers, for make-sound: sfxr-style effects (synth-sfx, synth-preset, synth-mutate), notes (synth-tone), synth-mix and synth-echo."
    }

    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }

    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }
}

// ---------------------------------------------------------------- limits

/// The longest effect, in seconds.
const MAX_SFX_SECS: f64 = 10.0;
/// The longest note (held plus release), in seconds.
const MAX_TONE_SECS: f64 = 30.0;
/// The most samples any function gives, as `sound-make` takes.
const MAX_SAMPLES: usize = 1 << 23;
/// The most unison voices in a note.
const MAX_VOICES: i64 = 16;

// ---------------------------------------------------------------- reading arguments

fn show(v: &Value) -> String {
    let s = pr_str(v);
    match s.char_indices().nth(80) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s,
    }
}

fn key(k: &str) -> Value {
    Value::str(k)
}

/// A finite number.
fn num(fname: &str, what: &str, v: &Value) -> R<f64> {
    match v {
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) if f.is_finite() => Ok(*f),
        other => err(format!("{fname}: {what} wants a number, got {} ({})", other.type_name(), show(other))),
    }
}

/// A number from lo to hi, inclusive.
fn num_in(fname: &str, what: &str, v: &Value, lo: f64, hi: f64) -> R<f64> {
    let x = num(fname, what, v)?;
    if x < lo || x > hi {
        return err(format!("{fname}: {what} wants a number from {lo} to {hi}, got {}", show(v)));
    }
    Ok(x)
}

/// A whole number (a float that is whole counts).
fn int(fname: &str, what: &str, v: &Value) -> R<i64> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9e15 => Ok(*f as i64),
        other => err(format!("{fname}: {what} wants a whole number, got {} ({})", other.type_name(), show(other))),
    }
}

fn seed_of(fname: &str, v: &Value) -> R<u64> {
    Ok(int(fname, "seed", v)? as u64)
}

fn rate_of(fname: &str, v: &Value) -> R<f64> {
    let r = int(fname, "rate", v)?;
    if !(1000..=192_000).contains(&r) {
        return err(format!("{fname}: rate wants a whole number from 1000 to 192000, got {r}"));
    }
    Ok(r as f64)
}

fn name_of(v: &Value) -> Option<&str> {
    match v {
        Value::Str(s) | Value::Kw(s) => Some(s),
        _ => None,
    }
}

fn wave_of(fname: &str, v: &Value) -> R<Wave> {
    match name_of(v).and_then(Wave::from_name) {
        Some(w) => Ok(w),
        None => err(format!("{fname}: wave is {}, got {}", Wave::NAMES, show(v))),
    }
}

/// Each key of an options map (nil: none), checked against the keys the
/// function takes. A nil value counts as left out.
fn each_opt(fname: &str, v: Option<&Value>, takes: &[&str], mut f: impl FnMut(&str, &Value) -> R<()>) -> R<()> {
    let m = match v {
        None | Some(Value::Nil) => return Ok(()),
        Some(Value::Map(m)) => m,
        Some(other) => return err(format!("{fname}: wants a map of options, got {} ({})", other.type_name(), show(other))),
    };
    for (k, v) in m.iter() {
        match name_of(k) {
            Some(name) if takes.contains(&name) => {
                if !v.is_nil() {
                    f(name, v)?
                }
            }
            _ => return err(format!("{fname}: unknown option {} (it takes {})", show(k), takes.join(", "))),
        }
    }
    Ok(())
}

/// A list of numbers as samples.
fn samples_of(fname: &str, what: &str, v: &Value) -> R<Vec<f64>> {
    let items: Vec<&Value> = match v {
        Value::Vec(x) => x.iter().collect(),
        Value::List(l) => l.as_slice().iter().collect(),
        other => return err(format!("{fname}: {what} wants a list of samples, got {} ({})", other.type_name(), show(other))),
    };
    if items.len() > MAX_SAMPLES {
        return err(format!("{fname}: {what} has {} samples, more than {MAX_SAMPLES}", items.len()));
    }
    items.into_iter().enumerate().map(|(i, s)| num(fname, &format!("{what} sample {i}"), s)).collect()
}

/// Samples as YS numbers. They are rounded to what the mixer keeps (32-bit
/// floats), which also keeps them short when printed.
fn samples_value(s: Vec<f64>) -> Value {
    Value::Vec(s.into_iter().map(|x| Value::Float(x as f32 as f64)).collect())
}

// ---------------------------------------------------------------- notes

/// A note's frequency: a MIDI number (69 is A4, 440 Hz; fractions bend
/// it) or a name such as "A4", "C#3", "Eb5" or "c-1".
fn note_freq(fname: &str, v: &Value) -> R<f64> {
    let midi = match v {
        Value::Int(_) | Value::Float(_) => num_in(fname, "note", v, -24.0, 160.0)?,
        Value::Str(s) | Value::Kw(s) => match midi_of(s) {
            Some(m) if (-24.0..=160.0).contains(&m) => m,
            _ => return err(format!("{fname}: note wants a name such as \"A4\", \"C#3\" or \"Eb5\", got {}", show(v))),
        },
        other => return err(format!("{fname}: note wants a name or a MIDI number, got {} ({})", other.type_name(), show(other))),
    };
    Ok(440.0 * libm::exp2((midi - 69.0) / 12.0))
}

fn midi_of(s: &str) -> Option<f64> {
    let mut cs = s.chars().peekable();
    let base: i64 = match cs.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let mut shift = 0;
    while let Some(&c) = cs.peek() {
        match c {
            '#' | '♯' => shift += 1,
            'b' | '♭' => shift -= 1,
            _ => break,
        }
        cs.next();
    }
    let rest: String = cs.collect();
    let octave: i64 = rest.parse().ok()?;
    Some((12 * (octave + 1) + base + shift) as f64)
}

fn synth_freq(a: &[Value]) -> R<Value> {
    Ok(Value::Float(note_freq("synth-freq", &a[0])?))
}

// ---------------------------------------------------------------- effects

const SFX_KEYS: &[&str] = &[
    "wave",
    "freq",
    "freq-min",
    "slide",
    "slide-accel",
    "vibrato",
    "vibrato-rate",
    "arp",
    "arp-at",
    "duty",
    "duty-slide",
    "attack",
    "sustain",
    "decay",
    "punch",
    "lowpass",
    "lowpass-slide",
    "resonance",
    "highpass",
    "highpass-slide",
    "phaser",
    "phaser-slide",
    "repeat",
    "volume",
    "seed",
    "rate",
];

fn sfx_of(fname: &str, v: &Value) -> R<Sfx> {
    let mut p = Sfx::default();
    if !matches!(v, Value::Map(_) | Value::Nil) {
        return err(format!("{fname}: wants a map of parameters, got {} ({})", v.type_name(), show(v)));
    }
    each_opt(fname, Some(v), SFX_KEYS, |k, v| {
        let n = |lo, hi| num_in(fname, k, v, lo, hi);
        match k {
            "wave" => p.wave = wave_of(fname, v)?,
            "freq" => p.freq = n(1.0, 40000.0)?,
            "freq-min" => p.freq_min = n(0.0, 40000.0)?,
            "slide" => p.slide = n(-100.0, 100.0)?,
            "slide-accel" => p.slide_accel = n(-1000.0, 1000.0)?,
            "vibrato" => p.vibrato = n(0.0, 24.0)?,
            "vibrato-rate" => p.vibrato_rate = n(0.0, 1000.0)?,
            "arp" => p.arp = n(0.01, 100.0)?,
            "arp-at" => p.arp_at = n(0.0, MAX_SFX_SECS)?,
            "duty" => p.duty = n(0.0, 1.0)?,
            "duty-slide" => p.duty_slide = n(-100.0, 100.0)?,
            "attack" => p.attack = n(0.0, MAX_SFX_SECS)?,
            "sustain" => p.sustain = n(0.0, MAX_SFX_SECS)?,
            "decay" => p.decay = n(0.0, MAX_SFX_SECS)?,
            "punch" => p.punch = n(0.0, 10.0)?,
            "lowpass" => p.lowpass = Some(n(10.0, 100000.0)?),
            "lowpass-slide" => p.lowpass_slide = n(-100.0, 100.0)?,
            "resonance" => p.resonance = n(0.0, 1.0)?,
            "highpass" => p.highpass = Some(n(1.0, 100000.0)?),
            "highpass-slide" => p.highpass_slide = n(-100.0, 100.0)?,
            "phaser" => p.phaser = n(0.0, 0.05)?,
            "phaser-slide" => p.phaser_slide = n(-10.0, 10.0)?,
            "repeat" => p.repeat = n(0.0, MAX_SFX_SECS)?,
            "volume" => p.volume = n(0.0, 1.0)?,
            "seed" => p.seed = seed_of(fname, v)?,
            "rate" => p.rate = rate_of(fname, v)?,
            _ => unreachable!("each_opt checked the keys"),
        }
        Ok(())
    })?;
    if p.attack + p.sustain + p.decay > MAX_SFX_SECS {
        return err(format!("{fname}: attack + sustain + decay is at most {MAX_SFX_SECS} seconds"));
    }
    Ok(p)
}

/// The parameters as a map, every key but a filter that is off.
fn sfx_value(p: &Sfx) -> Value {
    let f = Value::Float;
    let mut kv = vec![
        (key("wave"), Value::str(p.wave.name())),
        (key("freq"), f(p.freq)),
        (key("freq-min"), f(p.freq_min)),
        (key("slide"), f(p.slide)),
        (key("slide-accel"), f(p.slide_accel)),
        (key("vibrato"), f(p.vibrato)),
        (key("vibrato-rate"), f(p.vibrato_rate)),
        (key("arp"), f(p.arp)),
        (key("arp-at"), f(p.arp_at)),
        (key("duty"), f(p.duty)),
        (key("duty-slide"), f(p.duty_slide)),
        (key("attack"), f(p.attack)),
        (key("sustain"), f(p.sustain)),
        (key("decay"), f(p.decay)),
        (key("punch"), f(p.punch)),
        (key("resonance"), f(p.resonance)),
        (key("phaser"), f(p.phaser)),
        (key("phaser-slide"), f(p.phaser_slide)),
        (key("repeat"), f(p.repeat)),
        (key("volume"), f(p.volume)),
        (key("seed"), Value::Int(p.seed as i64)),
    ];
    if let Some(c) = p.lowpass {
        kv.push((key("lowpass"), f(c)));
        kv.push((key("lowpass-slide"), f(p.lowpass_slide)));
    }
    if let Some(c) = p.highpass {
        kv.push((key("highpass"), f(c)));
        kv.push((key("highpass-slide"), f(p.highpass_slide)));
    }
    if p.rate != 44100.0 {
        kv.push((key("rate"), Value::Int(p.rate as i64)));
    }
    Value::map(Map::from_distinct(kv))
}

fn synth_sfx(a: &[Value]) -> R<Value> {
    let p = sfx_of("synth-sfx", &a[0])?;
    Ok(samples_value(dsp::render_sfx(&p)))
}

fn synth_preset(a: &[Value]) -> R<Value> {
    const F: &str = "synth-preset";
    let seed = match a.get(1) {
        None | Some(Value::Nil) => 0,
        Some(v) => seed_of(F, v)?,
    };
    match name_of(&a[0]).and_then(|k| presets::preset(k, seed)) {
        Some(p) => Ok(sfx_value(&p)),
        None => err(format!("{F}: kind is one of {}, got {}", presets::KINDS.join(" "), show(&a[0]))),
    }
}

fn synth_mutate(a: &[Value]) -> R<Value> {
    const F: &str = "synth-mutate";
    let mut p = sfx_of(F, &a[0])?;
    let amount = match a.get(1) {
        None | Some(Value::Nil) => 0.1,
        Some(v) => num_in(F, "amount", v, 0.0, 1.0)?,
    };
    let seed = match a.get(2) {
        None | Some(Value::Nil) => 0,
        Some(v) => seed_of(F, v)?,
    };
    let mut r = Rng::new(seed ^ 0xA11CE);
    let mut nudge = |x: &mut f64, lo: f64, hi: f64| {
        *x = (*x * (1.0 + amount * r.range(-1.0, 1.0))).clamp(lo, hi);
    };
    nudge(&mut p.freq, 1.0, 40000.0);
    nudge(&mut p.freq_min, 0.0, 40000.0);
    nudge(&mut p.slide, -100.0, 100.0);
    nudge(&mut p.slide_accel, -1000.0, 1000.0);
    nudge(&mut p.vibrato, 0.0, 24.0);
    nudge(&mut p.vibrato_rate, 0.0, 1000.0);
    nudge(&mut p.arp, 0.01, 100.0);
    nudge(&mut p.arp_at, 0.0, MAX_SFX_SECS);
    nudge(&mut p.duty, 0.0, 1.0);
    nudge(&mut p.duty_slide, -100.0, 100.0);
    nudge(&mut p.attack, 0.0, 3.0);
    nudge(&mut p.sustain, 0.0, 3.0);
    nudge(&mut p.decay, 0.0, 3.0);
    nudge(&mut p.punch, 0.0, 10.0);
    if let Some(c) = p.lowpass.as_mut() {
        nudge(c, 10.0, 100000.0);
    }
    nudge(&mut p.lowpass_slide, -100.0, 100.0);
    nudge(&mut p.resonance, 0.0, 1.0);
    if let Some(c) = p.highpass.as_mut() {
        nudge(c, 1.0, 100000.0);
    }
    nudge(&mut p.highpass_slide, -100.0, 100.0);
    nudge(&mut p.phaser, 0.0, 0.05);
    nudge(&mut p.phaser_slide, -10.0, 10.0);
    nudge(&mut p.repeat, 0.0, 3.0);
    Ok(sfx_value(&p))
}

// ---------------------------------------------------------------- notes

const TONE_KEYS: &[&str] = &[
    "wave",
    "note",
    "freq",
    "secs",
    "attack",
    "decay",
    "sustain",
    "release",
    "duty",
    "voices",
    "detune",
    "fm-ratio",
    "fm-depth",
    "glide-from",
    "glide",
    "vibrato",
    "vibrato-rate",
    "cutoff",
    "resonance",
    "filter-env",
    "formant",
    "volume",
    "seed",
    "rate",
];

/// The most vowels one note can blend through.
const MAX_VOWELS: usize = 16;

/// A vowel (`"a"`) or a list of them (`["a" "o"]`) for a note's formants.
fn vowels_of(fname: &str, v: &Value) -> R<Vec<Vowel>> {
    let bad = || format!("{fname}: formant is a vowel ({}) or a list of them, got {}", Vowel::NAMES, show(v));
    let names: Vec<Value> = match v {
        Value::Str(_) | Value::Kw(_) => vec![v.clone()],
        Value::Vec(_) | Value::List(_) => gay_ys::core::seq_vec(v)?,
        _ => return err(bad()),
    };
    if names.is_empty() || names.len() > MAX_VOWELS {
        return err(format!("{fname}: formant wants 1 to {MAX_VOWELS} vowels, got {}", names.len()));
    }
    let mut out = Vec::with_capacity(names.len());
    for n in &names {
        match name_of(n).and_then(Vowel::from_name) {
            Some(vowel) => out.push(vowel),
            None => return err(bad()),
        }
    }
    Ok(out)
}

fn synth_tone(a: &[Value]) -> R<Value> {
    const F: &str = "synth-tone";
    let mut p = Tone::default();
    let (mut has_note, mut has_freq) = (false, false);
    if !matches!(&a[0], Value::Map(_) | Value::Nil) {
        return err(format!("{F}: wants a map of options, got {} ({})", a[0].type_name(), show(&a[0])));
    }
    each_opt(F, a.first(), TONE_KEYS, |k, v| {
        let n = |lo, hi| num_in(F, k, v, lo, hi);
        match k {
            "wave" => p.wave = wave_of(F, v)?,
            "note" => {
                p.freq = note_freq(F, v)?;
                has_note = true;
            }
            "freq" => {
                p.freq = n(1.0, 40000.0)?;
                has_freq = true;
            }
            "secs" => p.secs = n(0.0, MAX_TONE_SECS)?,
            "attack" => p.attack = n(0.0, MAX_TONE_SECS)?,
            "decay" => p.decay = n(0.0, MAX_TONE_SECS)?,
            "sustain" => p.sustain = n(0.0, 1.0)?,
            "release" => p.release = n(0.0, MAX_TONE_SECS)?,
            "duty" => p.duty = n(0.0, 1.0)?,
            "voices" => {
                let v = int(F, "voices", v)?;
                if !(1..=MAX_VOICES).contains(&v) {
                    return err(format!("{F}: voices wants 1 to {MAX_VOICES}, got {v}"));
                }
                p.voices = v as usize;
            }
            "detune" => p.detune = n(0.0, 1200.0)?,
            "fm-ratio" => p.fm_ratio = n(0.0, 64.0)?,
            "fm-depth" => p.fm_depth = n(0.0, 100.0)?,
            "glide-from" => {
                p.glide_from = Some(match v {
                    Value::Str(_) | Value::Kw(_) => note_freq(F, v)?,
                    _ => n(1.0, 40000.0)?,
                })
            }
            "glide" => p.glide = n(0.0, MAX_TONE_SECS)?,
            "vibrato" => p.vibrato = n(0.0, 24.0)?,
            "vibrato-rate" => p.vibrato_rate = n(0.0, 1000.0)?,
            "cutoff" => p.cutoff = Some(n(10.0, 100000.0)?),
            "resonance" => p.resonance = n(0.0, 1.0)?,
            "filter-env" => p.filter_env = n(-100000.0, 100000.0)?,
            "formant" => p.formant = vowels_of(F, v)?,
            "volume" => p.volume = n(0.0, 1.0)?,
            "seed" => p.seed = seed_of(F, v)?,
            "rate" => p.rate = rate_of(F, v)?,
            _ => unreachable!("each_opt checked the keys"),
        }
        Ok(())
    })?;
    if has_note && has_freq {
        return err(format!("{F}: give note or freq, not both"));
    }
    if p.secs + p.release > MAX_TONE_SECS {
        return err(format!("{F}: secs + release is at most {MAX_TONE_SECS} seconds"));
    }
    if p.glide_from.is_some() && p.glide == 0.0 {
        p.glide = 0.1;
    }
    Ok(samples_value(dsp::render_tone(&p)))
}

// ---------------------------------------------------------------- mixing

fn synth_mix(a: &[Value]) -> R<Value> {
    const F: &str = "synth-mix";
    let mut rate = 44100.0;
    each_opt(F, a.get(1), &["rate"], |_, v| {
        rate = rate_of(F, v)?;
        Ok(())
    })?;
    let list: Vec<Value> = match &a[0] {
        v @ (Value::Vec(_) | Value::List(_)) => gay_ys::core::seq_vec(v)?,
        other => return err(format!("{F}: wants a list of parts, got {} ({})", other.type_name(), show(other))),
    };
    let mut parts = Vec::with_capacity(list.len());
    for (i, part) in list.iter().enumerate() {
        let what = format!("part {i}");
        let p = match part {
            Value::Map(_) => {
                let mut p = Part { samples: vec![], at: 0, gain: 1.0 };
                let mut got = false;
                each_opt(F, Some(part), &["samples", "at", "gain"], |k, v| {
                    match k {
                        "samples" => {
                            p.samples = samples_of(F, &what, v)?;
                            got = true;
                        }
                        "at" => p.at = (num_in(F, &format!("{what} at"), v, 0.0, 600.0)? * rate).round() as usize,
                        "gain" => p.gain = num_in(F, &format!("{what} gain"), v, -16.0, 16.0)?,
                        _ => unreachable!("each_opt checked the keys"),
                    }
                    Ok(())
                })?;
                if !got {
                    return err(format!("{F}: {what} wants \"samples\""));
                }
                p
            }
            _ => Part { samples: samples_of(F, &what, part)?, at: 0, gain: 1.0 },
        };
        if p.at + p.samples.len() > MAX_SAMPLES {
            return err(format!("{F}: the mix would be longer than {MAX_SAMPLES} samples"));
        }
        parts.push(p);
    }
    Ok(samples_value(dsp::mix(&parts)))
}

fn synth_echo(a: &[Value]) -> R<Value> {
    const F: &str = "synth-echo";
    let x = samples_of(F, "samples", &a[0])?;
    let (mut delay, mut feedback, mut wet, mut tail, mut rate) = (0.25, 0.4, 0.5, 2.0, 44100.0);
    each_opt(F, a.get(1), &["delay", "feedback", "wet", "tail", "rate"], |k, v| {
        match k {
            "delay" => delay = num_in(F, k, v, 0.001, 10.0)?,
            "feedback" => feedback = num_in(F, k, v, 0.0, 0.95)?,
            "wet" => wet = num_in(F, k, v, 0.0, 2.0)?,
            "tail" => tail = num_in(F, k, v, 0.0, 60.0)?,
            "rate" => rate = rate_of(F, v)?,
            _ => unreachable!("each_opt checked the keys"),
        }
        Ok(())
    })?;
    let tail = ((tail * rate) as usize).min(MAX_SAMPLES.saturating_sub(x.len()));
    Ok(samples_value(dsp::echo(&x, (delay * rate).round() as usize, feedback, wet, tail)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pairs: &[(&str, Value)]) -> Value {
        Value::map(Map::from_distinct(pairs.iter().map(|(k, v)| (key(k), v.clone())).collect()))
    }

    fn len(v: &Value) -> usize {
        match v {
            Value::Vec(x) => x.len(),
            _ => panic!("not samples: {}", show(v)),
        }
    }

    #[test]
    fn every_preset_renders_and_round_trips() {
        for kind in presets::KINDS {
            for seed in 0..5 {
                let p = synth_preset(&[Value::str(kind), Value::Int(seed)]).ok().unwrap();
                let s = synth_sfx(std::slice::from_ref(&p)).ok().unwrap();
                assert!(len(&s) > 100, "{kind} {seed}");
                // The map it gives is the effect it was made from.
                assert_eq!(sfx_value(&sfx_of("t", &p).ok().unwrap()), p, "{kind}");
                // A mutation is still a good effect.
                let q = synth_mutate(&[p.clone(), Value::Float(0.3), Value::Int(seed)]).ok().unwrap();
                assert!(synth_sfx(&[q]).is_ok(), "{kind}");
            }
        }
    }

    #[test]
    fn presets_follow_their_seed() {
        let a = synth_preset(&[Value::str("laser"), Value::Int(1)]).ok().unwrap();
        let b = synth_preset(&[Value::str("laser"), Value::Int(1)]).ok().unwrap();
        let c = synth_preset(&[Value::str("laser"), Value::Int(2)]).ok().unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn bad_arguments_say_what_is_wrong() {
        let e = |r: R<Value>| match r {
            Err(gay_ys::eval::Flow::Throw(t)) => pr_str(&t.value),
            Err(_) => panic!("not an error"),
            Ok(v) => panic!("no error: {}", show(&v)),
        };
        assert!(e(synth_sfx(&[m(&[("wvae", Value::str("saw"))])])).contains("unknown option"));
        assert!(e(synth_sfx(&[m(&[("wave", Value::str("organ"))])])).contains("wave is"));
        assert!(e(synth_sfx(&[m(&[("sustain", Value::Int(20))])])).contains("sustain"));
        assert!(e(synth_preset(&[Value::str("moo")])).contains("kind is one of"));
        assert!(e(synth_tone(&[m(&[("note", Value::str("H4"))])])).contains("note"));
        assert!(e(synth_tone(&[m(&[("note", Value::Int(60)), ("freq", Value::Int(3))])])).contains("not both"));
        assert!(e(synth_tone(&[m(&[("rate", Value::Int(5))])])).contains("rate"));
        assert!(e(synth_tone(&[m(&[("formant", Value::str("y"))])])).contains("formant is a vowel"));
        assert!(e(synth_tone(&[m(&[("formant", Value::vec(vec![]))])])).contains("1 to 16 vowels"));
    }

    #[test]
    fn formant_takes_a_vowel_or_a_list() {
        let one = synth_tone(&[m(&[("formant", Value::str("a")), ("rate", Value::Int(8000))])]).ok().unwrap();
        let two = synth_tone(&[m(&[("formant", Value::vec(vec![Value::str("a"), Value::str("o")])), ("rate", Value::Int(8000))])]).ok().unwrap();
        let none = synth_tone(&[m(&[("rate", Value::Int(8000))])]).ok().unwrap();
        assert_eq!(len(&one), len(&none));
        assert_ne!(one, none);
        assert_ne!(one, two);
    }

    #[test]
    fn note_names() {
        let f = |s: &str| note_freq("t", &Value::str(s)).ok().unwrap();
        assert!((f("A4") - 440.0).abs() < 1e-9);
        assert!((f("A3") - 220.0).abs() < 1e-9);
        assert!((f("C4") - 261.6256).abs() < 1e-3);
        assert!((f("C#4") - f("Db4")).abs() < 1e-9);
        assert!((note_freq("t", &Value::Int(69)).ok().unwrap() - 440.0).abs() < 1e-9);
    }

    #[test]
    fn tone_length_is_held_plus_release() {
        let s = synth_tone(&[m(&[("secs", Value::Float(0.5)), ("release", Value::Float(0.25)), ("rate", Value::Int(1000))])]).ok().unwrap();
        assert_eq!(len(&s), 750);
    }

    #[test]
    fn mix_and_echo_lengths() {
        let one = Value::vec(vec![Value::Float(0.5); 10]);
        let mixed = synth_mix(&[
            Value::vec(vec![one.clone(), m(&[("samples", one.clone()), ("at", Value::Float(0.01)), ("gain", Value::Float(0.5))])]),
            m(&[("rate", Value::Int(1000))]),
        ])
        .ok()
        .unwrap();
        assert_eq!(len(&mixed), 20);
        let echoed = synth_echo(&[one, m(&[("delay", Value::Float(0.005)), ("feedback", Value::Int(0)), ("rate", Value::Int(1000))])]).ok().unwrap();
        assert_eq!(len(&echoed), 15);
    }
}
