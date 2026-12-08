//! The sound maths: oscillators, envelopes, filters and the two renderers
//! (`render_sfx` for sfxr-style one-shot effects, `render_tone` for notes),
//! plus mixing and echo. Plain `f64` in, samples from -1 to 1 out; the
//! YS side (argument checks, defaults) is in `lib.rs`.
//!
//! Every function is pure: the same parameters give the same samples on
//! every machine and in the browser. Randomness (noise, unison phases)
//! comes from a seeded generator, and the trigonometry from `libm`, the
//! same code on every target.

use std::f64::consts::PI;

/// Steps an oscillator takes per output sample. The average of the four
/// keeps the sharp edges of square, saw and noise from aliasing much.
const OVERSAMPLE: usize = 4;

/// A small, fast, seeded random number generator (SplitMix64).
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x5DEE_CE66_D1CE_F00D)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// A number from 0 (included) to 1.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// A number from lo to hi.
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    /// True one time in `1 / p`.
    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    /// One of `xs`.
    pub fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[(self.next_u64() % xs.len() as u64) as usize]
    }
}

/// An oscillator's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wave {
    Square,
    Saw,
    Sine,
    Triangle,
    Noise,
}

impl Wave {
    pub const NAMES: &'static str = "square, saw, sine, triangle or noise";

    pub fn from_name(s: &str) -> Option<Wave> {
        Some(match s {
            "square" | "pulse" => Wave::Square,
            "saw" | "sawtooth" => Wave::Saw,
            "sine" => Wave::Sine,
            "triangle" => Wave::Triangle,
            "noise" => Wave::Noise,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Wave::Square => "square",
            Wave::Saw => "saw",
            Wave::Sine => "sine",
            Wave::Triangle => "triangle",
            Wave::Noise => "noise",
        }
    }
}

/// One oscillator: a phase from 0 to 1 and, for noise, 32 random values
/// per cycle (as sfxr's), new each cycle, so noise has a pitch too.
pub struct Osc {
    wave: Wave,
    phase: f64,
    noise: [f64; 32],
    rng: Rng,
}

impl Osc {
    pub fn new(wave: Wave, phase: f64, seed: u64) -> Osc {
        let mut o = Osc { wave, phase: phase.rem_euclid(1.0), noise: [0.0; 32], rng: Rng::new(seed) };
        o.refill();
        o
    }

    fn refill(&mut self) {
        for n in self.noise.iter_mut() {
            *n = self.rng.unit() * 2.0 - 1.0;
        }
    }

    pub fn reset_phase(&mut self) {
        self.phase = 0.0;
    }

    /// Move on by `step` cycles and give the value there; `shift` (cycles)
    /// moves where it is read without moving the oscillator (phase
    /// modulation).
    pub fn step(&mut self, step: f64, duty: f64, shift: f64) -> f64 {
        self.phase += step;
        if self.phase >= 1.0 {
            self.phase -= libm::floor(self.phase);
            if self.wave == Wave::Noise {
                self.refill();
            }
        }
        let p = if shift == 0.0 { self.phase } else { (self.phase + shift).rem_euclid(1.0) };
        match self.wave {
            Wave::Square => {
                // 0.7, not 1: as loud (RMS) as a sine of 1.
                if p < duty {
                    0.7
                } else {
                    -0.7
                }
            }
            Wave::Saw => 1.0 - 2.0 * p,
            Wave::Sine => libm::sin(2.0 * PI * p),
            Wave::Triangle => 1.0 - 4.0 * libm::fabs(p - 0.5),
            Wave::Noise => self.noise[((p * 32.0) as usize).min(31)],
        }
    }
}

/// A resonant low-pass filter (a state-variable filter, Simper's form),
/// stable at any cutoff.
#[derive(Default)]
pub struct LowPass {
    ic1: f64,
    ic2: f64,
}

impl LowPass {
    /// Filter one sample: `cutoff` in Hz at sample rate `rate`, `res` from
    /// 0 (none) to 1 (sings).
    pub fn run(&mut self, x: f64, cutoff: f64, res: f64, rate: f64) -> f64 {
        let fc = cutoff.clamp(10.0, rate * 0.45);
        let g = libm::tan(PI * fc / rate);
        let k = 2.0 - 1.95 * res.clamp(0.0, 1.0);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        v2
    }
}

/// A band-pass filter (the same state-variable filter), with a gain of 1 at
/// its centre.
#[derive(Default)]
pub struct BandPass {
    ic1: f64,
    ic2: f64,
}

impl BandPass {
    /// Filter one sample around `centre` Hz, `width` Hz wide.
    pub fn run(&mut self, x: f64, centre: f64, width: f64, rate: f64) -> f64 {
        let fc = centre.clamp(10.0, rate * 0.45);
        let g = libm::tan(PI * fc / rate);
        let k = (width / fc).clamp(0.01, 2.0);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        k * v1
    }
}

/// A sung vowel: three formants, each a centre (Hz), a width (Hz) and a
/// gain. An alto's, from the usual tables (Csound's formant table).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vowel(pub [[f64; 3]; 3]);

impl Vowel {
    pub const NAMES: &'static str = "a, e, i, o or u";

    pub fn from_name(s: &str) -> Option<Vowel> {
        // dB to gain: 10^(dB/20).
        let db = |d: f64| libm::pow(10.0, d / 20.0);
        let v = |f: [f64; 3], w: [f64; 3], g: [f64; 3]| Vowel([[f[0], w[0], db(g[0])], [f[1], w[1], db(g[1])], [f[2], w[2], db(g[2])]]);
        Some(match s {
            "a" => v([800.0, 1150.0, 2800.0], [80.0, 90.0, 120.0], [0.0, -4.0, -20.0]),
            "e" => v([400.0, 1600.0, 2700.0], [60.0, 80.0, 120.0], [0.0, -24.0, -30.0]),
            "i" => v([350.0, 1700.0, 2700.0], [50.0, 100.0, 120.0], [0.0, -20.0, -30.0]),
            "o" => v([450.0, 800.0, 2830.0], [70.0, 80.0, 100.0], [0.0, -9.0, -16.0]),
            "u" => v([325.0, 700.0, 2530.0], [50.0, 60.0, 170.0], [0.0, -12.0, -30.0]),
            _ => return None,
        })
    }

    /// The vowel `k` of the way (0 to 1) from `self` to `b`.
    pub fn lerp(&self, b: &Vowel, k: f64) -> Vowel {
        let mut out = self.0;
        for (o, (x, y)) in out.iter_mut().zip(self.0.iter().zip(b.0.iter())) {
            for j in 0..3 {
                o[j] = x[j] + (y[j] - x[j]) * k;
            }
        }
        Vowel(out)
    }
}

/// The vowel at fraction `k` (0 to 1) of a list of vowels spread evenly
/// over a note.
pub fn vowel_at(vowels: &[Vowel], k: f64) -> Vowel {
    match vowels.len() {
        0 => Vowel([[0.0; 3]; 3]),
        1 => vowels[0],
        n => {
            let x = k.clamp(0.0, 1.0) * (n - 1) as f64;
            let i = (x as usize).min(n - 2);
            vowels[i].lerp(&vowels[i + 1], x - i as f64)
        }
    }
}

/// Formants lose most of a wave's energy; this brings a saw back to about
/// its loudness without them.
const FORMANT_GAIN: f64 = 6.0;

/// A one-pole high-pass filter.
#[derive(Default)]
pub struct HighPass {
    x1: f64,
    y1: f64,
}

impl HighPass {
    pub fn run(&mut self, x: f64, cutoff: f64, rate: f64) -> f64 {
        let fc = cutoff.clamp(1.0, rate * 0.45);
        let rc = 1.0 / (2.0 * PI * fc);
        let a = rc / (rc + 1.0 / rate);
        let y = a * (self.y1 + x - self.x1);
        self.x1 = x;
        self.y1 = y;
        y
    }
}

/// 2 to the power `x`.
fn exp2(x: f64) -> f64 {
    libm::exp2(x)
}

/// An sfxr-style effect, in seconds, Hz and octaves (see docs/synth.md).
#[derive(Clone, Debug)]
pub struct Sfx {
    pub wave: Wave,
    pub freq: f64,
    pub freq_min: f64,
    pub slide: f64,
    pub slide_accel: f64,
    pub vibrato: f64,
    pub vibrato_rate: f64,
    pub arp: f64,
    pub arp_at: f64,
    pub duty: f64,
    pub duty_slide: f64,
    pub attack: f64,
    pub sustain: f64,
    pub decay: f64,
    pub punch: f64,
    pub lowpass: Option<f64>,
    pub lowpass_slide: f64,
    pub resonance: f64,
    pub highpass: Option<f64>,
    pub highpass_slide: f64,
    pub phaser: f64,
    pub phaser_slide: f64,
    pub repeat: f64,
    pub volume: f64,
    pub seed: u64,
    pub rate: f64,
}

impl Default for Sfx {
    fn default() -> Sfx {
        Sfx {
            wave: Wave::Square,
            freq: 440.0,
            freq_min: 0.0,
            slide: 0.0,
            slide_accel: 0.0,
            vibrato: 0.0,
            vibrato_rate: 6.0,
            arp: 1.0,
            arp_at: 0.1,
            duty: 0.5,
            duty_slide: 0.0,
            attack: 0.0,
            sustain: 0.15,
            decay: 0.2,
            punch: 0.0,
            lowpass: None,
            lowpass_slide: 0.0,
            resonance: 0.0,
            highpass: None,
            highpass_slide: 0.0,
            phaser: 0.0,
            phaser_slide: 0.0,
            repeat: 0.0,
            volume: 0.5,
            seed: 0,
            rate: 44100.0,
        }
    }
}

/// Render an effect. It ends after attack + sustain + decay, or sooner
/// when a falling slide takes the pitch under `freq_min`.
pub fn render_sfx(p: &Sfx) -> Vec<f64> {
    let rate = p.rate;
    let dt = 1.0 / rate;
    let len = ((p.attack + p.sustain + p.decay) * rate).ceil() as usize;
    let mut out = Vec::with_capacity(len);
    let mut osc = Osc::new(p.wave, 0.0, p.seed);
    let mut lp = LowPass::default();
    let mut hp = HighPass::default();
    let mut lp_cut = p.lowpass.unwrap_or(0.0);
    let mut hp_cut = p.highpass.unwrap_or(0.0);
    let mut duty = p.duty;
    // The phaser adds a copy of the sound a few milliseconds late.
    let ring_len = (0.05 * rate) as usize + 2;
    let mut ring = vec![0.0; ring_len];
    let mut phaser = p.phaser;
    // Pitch state, which `repeat` starts again.
    let mut freq = p.freq;
    let mut slide = p.slide;
    let mut arp_done = false;
    let mut since = 0.0;
    for i in 0..len {
        let t = i as f64 * dt;
        if p.repeat > 0.0 && since >= p.repeat {
            since = 0.0;
            freq = p.freq;
            slide = p.slide;
            arp_done = false;
            osc.reset_phase();
        }
        slide += p.slide_accel * dt;
        freq *= exp2(slide * dt);
        if p.freq_min > 0.0 && freq < p.freq_min {
            break;
        }
        if !arp_done && p.arp != 1.0 && since >= p.arp_at {
            freq *= p.arp;
            arp_done = true;
        }
        since += dt;
        let mut f = freq;
        if p.vibrato != 0.0 {
            f *= exp2(p.vibrato * libm::sin(2.0 * PI * p.vibrato_rate * t) / 12.0);
        }
        f = f.clamp(0.0, rate * 0.5 * OVERSAMPLE as f64);
        duty = (duty + p.duty_slide * dt).clamp(0.01, 0.99);
        let step = f / (rate * OVERSAMPLE as f64);
        let mut s = 0.0;
        for _ in 0..OVERSAMPLE {
            s += osc.step(step, duty, 0.0);
        }
        s /= OVERSAMPLE as f64;
        if p.lowpass.is_some() {
            lp_cut *= exp2(p.lowpass_slide * dt);
            s = lp.run(s, lp_cut, p.resonance, rate);
        }
        if p.highpass.is_some() {
            hp_cut *= exp2(p.highpass_slide * dt);
            s = hp.run(s, hp_cut, rate);
        }
        if p.phaser != 0.0 || p.phaser_slide != 0.0 {
            ring[i % ring_len] = s;
            phaser = (phaser + p.phaser_slide * dt).clamp(0.0, 0.05);
            let back = ((phaser * rate) as usize).min(ring_len - 1);
            if i >= back {
                s = (s + ring[(i - back) % ring_len]) * 0.6;
            }
        }
        let env = if t < p.attack {
            t / p.attack
        } else if t < p.attack + p.sustain {
            1.0 + p.punch * (1.0 - (t - p.attack) / p.sustain)
        } else if p.decay > 0.0 {
            (1.0 - (t - p.attack - p.sustain) / p.decay).max(0.0)
        } else {
            0.0
        };
        out.push((s * env * p.volume).clamp(-1.0, 1.0));
    }
    out
}

/// A note for an instrument (see docs/synth.md).
#[derive(Clone, Debug)]
pub struct Tone {
    pub wave: Wave,
    pub freq: f64,
    pub secs: f64,
    pub attack: f64,
    pub decay: f64,
    pub sustain: f64,
    pub release: f64,
    pub duty: f64,
    pub voices: usize,
    pub detune: f64,
    pub fm_ratio: f64,
    pub fm_depth: f64,
    pub glide_from: Option<f64>,
    pub glide: f64,
    pub vibrato: f64,
    pub vibrato_rate: f64,
    pub cutoff: Option<f64>,
    pub resonance: f64,
    pub filter_env: f64,
    /// Sung vowels, spread evenly from the start to the end of the note.
    pub formant: Vec<Vowel>,
    pub volume: f64,
    pub seed: u64,
    pub rate: f64,
}

impl Default for Tone {
    fn default() -> Tone {
        Tone {
            wave: Wave::Sine,
            freq: 440.0,
            secs: 0.5,
            attack: 0.01,
            decay: 0.1,
            sustain: 0.7,
            release: 0.2,
            duty: 0.5,
            voices: 1,
            detune: 0.0,
            fm_ratio: 1.0,
            fm_depth: 0.0,
            glide_from: None,
            glide: 0.0,
            vibrato: 0.0,
            vibrato_rate: 5.0,
            cutoff: None,
            resonance: 0.0,
            filter_env: 0.0,
            formant: Vec::new(),
            volume: 0.5,
            seed: 0,
            rate: 44100.0,
        }
    }
}

/// An ADSR envelope's level at `t`, with the key held for `gate` seconds.
pub fn adsr(t: f64, gate: f64, a: f64, d: f64, s: f64, r: f64) -> f64 {
    let held = |t: f64| {
        if t < a {
            t / a
        } else if t < a + d {
            1.0 - (1.0 - s) * (t - a) / d
        } else {
            s
        }
    };
    if t < gate {
        held(t)
    } else if r > 0.0 {
        held(gate) * (1.0 - (t - gate) / r).max(0.0)
    } else {
        0.0
    }
}

/// Render a note: held for `secs`, then released.
pub fn render_tone(p: &Tone) -> Vec<f64> {
    let rate = p.rate;
    let dt = 1.0 / rate;
    let len = ((p.secs + p.release) * rate).ceil() as usize;
    let mut out = Vec::with_capacity(len);
    let mut rng = Rng::new(p.seed);
    let n = p.voices.max(1);
    // Unison voices spread evenly over `detune` cents, each starting at
    // its own phase so they don't add up into one click.
    let mut voices: Vec<(Osc, f64)> = (0..n)
        .map(|i| {
            let cents = if n == 1 { 0.0 } else { p.detune * (i as f64 / (n - 1) as f64 - 0.5) };
            let phase = if n == 1 { 0.0 } else { rng.unit() };
            (Osc::new(p.wave, phase, rng.next_u64()), exp2(cents / 1200.0))
        })
        .collect();
    let mut fm = Osc::new(Wave::Sine, 0.0, 0);
    let mut lp = LowPass::default();
    let mut bands: [BandPass; 3] = Default::default();
    let gain = p.volume / (n as f64).sqrt();
    for i in 0..len {
        let t = i as f64 * dt;
        let mut f = match p.glide_from {
            Some(from) if p.glide > 0.0 && t < p.glide => from * libm::pow(p.freq / from, t / p.glide),
            _ => p.freq,
        };
        if p.vibrato != 0.0 {
            f *= exp2(p.vibrato * libm::sin(2.0 * PI * p.vibrato_rate * t) / 12.0);
        }
        let env = adsr(t, p.secs, p.attack, p.decay, p.sustain, p.release);
        let mut s = 0.0;
        for _ in 0..OVERSAMPLE {
            let step = f / (rate * OVERSAMPLE as f64);
            let shift = if p.fm_depth != 0.0 { p.fm_depth * fm.step(step * p.fm_ratio, 0.5, 0.0) / (2.0 * PI) } else { 0.0 };
            for (o, mult) in voices.iter_mut() {
                s += o.step((step * *mult).min(0.5), p.duty, shift);
            }
        }
        s /= OVERSAMPLE as f64;
        if let Some(c) = p.cutoff {
            s = lp.run(s, c + p.filter_env * env, p.resonance, rate);
        }
        if !p.formant.is_empty() {
            let v = vowel_at(&p.formant, i as f64 / len.max(1) as f64);
            let x = s;
            s = 0.0;
            for (b, [f, w, g]) in bands.iter_mut().zip(v.0) {
                s += g * b.run(x, f, w, rate);
            }
            s *= FORMANT_GAIN;
        }
        out.push((s * env * gain).clamp(-1.0, 1.0));
    }
    out
}

/// One part of a mix: samples, where they start (in samples) and how loud.
pub struct Part {
    pub samples: Vec<f64>,
    pub at: usize,
    pub gain: f64,
}

/// The parts added up, clipped to -1..1.
pub fn mix(parts: &[Part]) -> Vec<f64> {
    let len = parts.iter().map(|p| p.at + p.samples.len()).max().unwrap_or(0);
    let mut out = vec![0.0; len];
    for p in parts {
        for (o, s) in out[p.at..].iter_mut().zip(&p.samples) {
            *o += s * p.gain;
        }
    }
    for o in out.iter_mut() {
        *o = o.clamp(-1.0, 1.0);
    }
    out
}

/// Echoes: each `delay` samples later, `feedback` times as loud, added at
/// `wet`, with up to `tail` more samples so the echoes can die away.
pub fn echo(x: &[f64], delay: usize, feedback: f64, wet: f64, tail: usize) -> Vec<f64> {
    let delay = delay.max(1);
    let fb = feedback.clamp(0.0, 0.95);
    // Echoes stop mattering under 1/1000 of the sound.
    let repeats = if fb > 0.0 { (libm::log(0.001) / libm::log(fb)).ceil() as usize + 1 } else { 1 };
    let extra = (repeats * delay).min(tail);
    let len = x.len() + extra;
    let mut line = vec![0.0; len];
    let mut out = vec![0.0; len];
    for i in 0..len {
        let dry = x.get(i).copied().unwrap_or(0.0);
        let back = if i >= delay { line[i - delay] } else { 0.0 };
        line[i] = dry + fb * back;
        out[i] = (dry + wet * back).clamp(-1.0, 1.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(x: &[f64]) -> f64 {
        (x.iter().map(|s| s * s).sum::<f64>() / x.len().max(1) as f64).sqrt()
    }

    #[test]
    fn sfx_length_is_its_envelope() {
        let p = Sfx { attack: 0.01, sustain: 0.1, decay: 0.09, ..Sfx::default() };
        assert_eq!(render_sfx(&p).len(), 8820);
    }

    #[test]
    fn falling_slide_stops_at_freq_min() {
        let p = Sfx { freq: 800.0, slide: -4.0, freq_min: 200.0, sustain: 1.0, decay: 1.0, ..Sfx::default() };
        // 800 -> 200 is two octaves, half a second at 4 octaves a second.
        let n = render_sfx(&p).len();
        assert!((n as f64 - 22050.0).abs() < 50.0, "{n}");
    }

    #[test]
    fn samples_stay_in_range_and_are_heard() {
        for wave in [Wave::Square, Wave::Saw, Wave::Sine, Wave::Triangle, Wave::Noise] {
            let p = Sfx { wave, punch: 1.0, volume: 1.0, lowpass: Some(2000.0), resonance: 1.0, phaser: 0.002, ..Sfx::default() };
            let s = render_sfx(&p);
            assert!(s.iter().all(|x| (-1.0..=1.0).contains(x)), "{wave:?}");
            assert!(rms(&s) > 0.05, "{wave:?} {}", rms(&s));
        }
    }

    #[test]
    fn same_seed_same_noise() {
        let p = Sfx { wave: Wave::Noise, seed: 7, ..Sfx::default() };
        assert_eq!(render_sfx(&p), render_sfx(&p));
        let q = Sfx { seed: 8, ..p.clone() };
        assert_ne!(render_sfx(&p), render_sfx(&q));
    }

    #[test]
    fn sine_tone_has_its_pitch() {
        // Count rising zero crossings over the held part: 440 a second.
        let p = Tone { freq: 440.0, secs: 1.0, release: 0.0, attack: 0.0, decay: 0.0, sustain: 1.0, ..Tone::default() };
        let s = render_tone(&p);
        let ups = s.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((ups as i64 - 440).abs() <= 1, "{ups}");
    }

    #[test]
    fn envelope_shape() {
        assert_eq!(adsr(0.0, 1.0, 0.1, 0.1, 0.5, 0.2), 0.0);
        assert!((adsr(0.1, 1.0, 0.1, 0.1, 0.5, 0.2) - 1.0).abs() < 1e-9);
        assert!((adsr(0.5, 1.0, 0.1, 0.1, 0.5, 0.2) - 0.5).abs() < 1e-9);
        assert!((adsr(1.1, 1.0, 0.1, 0.1, 0.5, 0.2) - 0.25).abs() < 1e-9);
        assert_eq!(adsr(1.3, 1.0, 0.1, 0.1, 0.5, 0.2), 0.0);
    }

    #[test]
    fn lowpass_takes_the_highs_out() {
        let saw = |cut: Option<f64>| render_tone(&Tone { wave: Wave::Saw, freq: 2000.0, cutoff: cut, ..Tone::default() });
        // Differences between neighbours measure the high frequencies.
        let hi = |x: &[f64]| x.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>();
        assert!(hi(&saw(Some(300.0))) < hi(&saw(None)) * 0.3);
    }

    #[test]
    fn echo_repeats_and_dies_away() {
        let mut x = vec![0.0; 10];
        x[0] = 1.0;
        let y = echo(&x, 100, 0.5, 0.5, 100_000);
        assert_eq!(y[0], 1.0);
        assert!((y[100] - 0.5).abs() < 1e-9);
        assert!((y[200] - 0.25).abs() < 1e-9);
        assert!(y.len() < 2000);
    }

    #[test]
    fn mix_places_parts() {
        let m = mix(&[Part { samples: vec![0.5; 4], at: 0, gain: 1.0 }, Part { samples: vec![0.25; 4], at: 2, gain: 2.0 }]);
        assert_eq!(m, vec![0.5, 0.5, 1.0, 1.0, 0.5, 0.5]);
    }

    /// The power of `x` at `f` Hz (a Goertzel filter).
    fn power_at(x: &[f64], f: f64, rate: f64) -> f64 {
        let w = 2.0 * PI * f / rate;
        let c = 2.0 * libm::cos(w);
        let (mut s1, mut s2) = (0.0, 0.0);
        for v in x {
            let s0 = v + c * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        (s1 * s1 + s2 * s2 - c * s1 * s2) / (x.len() as f64 * x.len() as f64)
    }

    #[test]
    fn formants_shape_the_vowel() {
        let sing = |v: &[&str]| {
            let formant = v.iter().map(|n| Vowel::from_name(n).unwrap()).collect();
            render_tone(&Tone { wave: Wave::Saw, freq: 100.0, secs: 1.0, release: 0.0, formant, ..Tone::default() })
        };
        let (a, u) = (sing(&["a"]), sing(&["u"]));
        // "a" is open (800 Hz strong), "u" closed (300 Hz strong, 800 weak).
        assert!(power_at(&a, 800.0, 44100.0) > power_at(&u, 800.0, 44100.0) * 4.0);
        assert!(power_at(&u, 300.0, 44100.0) > power_at(&a, 300.0, 44100.0) * 2.0);
        // About as loud as the plain saw.
        let plain = render_tone(&Tone { wave: Wave::Saw, freq: 100.0, secs: 1.0, release: 0.0, ..Tone::default() });
        let k = rms(&a) / rms(&plain);
        assert!((0.3..2.0).contains(&k), "{k}");
        // Two vowels: the start is the first, the end the second.
        let au = sing(&["a", "u"]);
        let (start, end) = (&au[..8000], &au[au.len() - 8000..]);
        assert!(power_at(start, 800.0, 44100.0) > power_at(end, 800.0, 44100.0) * 4.0);
        assert!(Vowel::from_name("y").is_none());
    }
}
