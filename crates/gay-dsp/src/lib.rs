//! Sound maths shared by the synth plugin (crates/gay-synth, which renders
//! sounds from numbers) and the desktop mixer's buses
//! (crates/gay-desktop/src/audio_bus.rs, which filters what plays live).
//! Plain `f64`, no allocation per sample, and `libm`'s maths, so every
//! target works out the same bits.
//!
//! The browser plays its buses with Web Audio's own nodes (web/audio.js).
//! The filters here are the ones those nodes use: Simper's state-variable
//! filter is the bilinear transform of the same two-pole analogue filter as
//! the RBJ cookbook biquad that `BiquadFilterNode` runs, so a bus's
//! `lowpass` or `highpass` sounds the same on both, and [`Delay`] is the
//! same feedback loop as a `DelayNode` with a gain fed back into it.

use std::f64::consts::PI;

/// Simper's state-variable filter (the trapezoidal integrator form), stable
/// at any cutoff and resonance and cheap to sweep: its low-pass, band-pass
/// and high-pass outputs come from one step.
#[derive(Debug, Default, Clone, Copy)]
pub struct Svf {
    ic1: f64,
    ic2: f64,
}

/// One step of an [`Svf`]: its three outputs for one input sample.
#[derive(Debug, Clone, Copy)]
pub struct SvfOut {
    pub low: f64,
    pub band: f64,
    pub high: f64,
}

impl Svf {
    /// The filter's `g` for a cutoff of `fc` Hz at sample rate `rate`
    /// (pre-warped, so the cutoff lands where asked).
    pub fn g(fc: f64, rate: f64) -> f64 {
        libm::tan(PI * fc / rate)
    }

    /// Filter one sample with coefficient `g` ([`Svf::g`]) and damping `k`
    /// (`1 / q`: 2 is no resonance, smaller rings).
    pub fn step(&mut self, x: f64, g: f64, k: f64) -> SvfOut {
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        SvfOut { low: v2, band: v1, high: x - k * v1 - v2 }
    }

    /// Forget what it has heard (a bus's filter switched back on after
    /// it was left out).
    pub fn reset(&mut self) {
        *self = Svf::default();
    }
}

/// A resonant low-pass filter, the synth's: `res` from 0 (none) to 1 (sings).
#[derive(Debug, Default, Clone, Copy)]
pub struct LowPass(Svf);

impl LowPass {
    /// Filter one sample: `cutoff` in Hz at sample rate `rate`.
    pub fn run(&mut self, x: f64, cutoff: f64, res: f64, rate: f64) -> f64 {
        let fc = cutoff.clamp(10.0, rate * 0.45);
        self.0.step(x, Svf::g(fc, rate), 2.0 - 1.95 * res.clamp(0.0, 1.0)).low
    }
}

/// A band-pass filter (the same state-variable filter), with a gain of 1 at
/// its centre.
#[derive(Debug, Default, Clone, Copy)]
pub struct BandPass(Svf);

impl BandPass {
    /// Filter one sample around `centre` Hz, `width` Hz wide.
    pub fn run(&mut self, x: f64, centre: f64, width: f64, rate: f64) -> f64 {
        let fc = centre.clamp(10.0, rate * 0.45);
        let k = (width / fc).clamp(0.01, 2.0);
        k * self.0.step(x, Svf::g(fc, rate), k).band
    }
}

/// A one-pole high-pass filter (the synth's sfxr-style one).
#[derive(Debug, Default, Clone, Copy)]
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

/// A feedback delay (an echo): what comes out is the input `1 - mix`
/// plus, `mix`, what went into the loop `time` seconds ago; the loop takes
/// the input plus `feedback` times what comes back out of it. Web Audio's
/// `DelayNode` with a `GainNode` from its output back to its input is the
/// same loop.
#[derive(Debug, Clone)]
pub struct Delay {
    buf: Vec<f64>,
    pos: usize,
}

impl Delay {
    /// A delay line that holds up to `max_secs` at `rate`.
    pub fn new(max_secs: f64, rate: f64) -> Delay {
        let n = (max_secs * rate).ceil().max(1.0) as usize + 1;
        Delay { buf: vec![0.0; n], pos: 0 }
    }

    /// One sample through the loop, `samples` long (1 to the line's length).
    pub fn run(&mut self, x: f64, samples: usize, feedback: f64, mix: f64) -> f64 {
        let n = self.buf.len();
        let d = samples.clamp(1, n - 1);
        let back = self.buf[(self.pos + n - d) % n];
        self.buf[self.pos] = x + feedback * back;
        self.pos = (self.pos + 1) % n;
        x * (1.0 - mix) + back * mix
    }

    /// Empty the loop (the echo left out, then back).
    pub fn clear(&mut self) {
        self.buf.iter_mut().for_each(|s| *s = 0.0);
    }
}

/// A value that moves to a target over a number of steps: in a straight
/// line, or (for a frequency, which the ear hears by ratio) along a
/// geometric curve, as Web Audio's `linearRampToValueAtTime` and
/// `exponentialRampToValueAtTime` do.
#[derive(Debug, Clone, Copy)]
pub struct Ramp {
    pub value: f64,
    target: f64,
    left: u64,
    geometric: bool,
}

impl Ramp {
    pub fn new(value: f64, geometric: bool) -> Ramp {
        Ramp { value, target: value, left: 0, geometric }
    }

    /// Head for `target`, getting there in `steps` steps (0: at once).
    /// A geometric ramp needs both ends above 0; it goes in a straight line
    /// otherwise.
    pub fn to(&mut self, target: f64, steps: u64) {
        self.target = target;
        self.left = steps;
        if steps == 0 {
            self.value = target;
        }
    }

    /// The target it heads for.
    pub fn target(&self) -> f64 {
        self.target
    }

    /// Still moving?
    pub fn moving(&self) -> bool {
        self.left > 0
    }

    /// One step along; the value after it.
    pub fn step(&mut self) -> f64 {
        if self.left == 0 {
            return self.value;
        }
        let n = self.left as f64;
        self.value = if self.geometric && self.value > 0.0 && self.target > 0.0 {
            self.value * libm::pow(self.target / self.value, 1.0 / n)
        } else {
            self.value + (self.target - self.value) / n
        };
        self.left -= 1;
        if self.left == 0 {
            self.value = self.target;
        }
        self.value
    }
}

/// Freeverb's comb filter lengths at 44.1 kHz (Jezar's public-domain
/// tuning); a second channel adds [`STEREO_SPREAD`].
const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: usize = 23;
/// The wet path's gain: Freeverb's input gain (0.015) times its wet scale (3).
const REVERB_GAIN: f64 = 0.045;

/// A comb filter with a one-pole low-pass in its loop (damping).
#[derive(Debug, Clone)]
struct Comb {
    buf: Vec<f64>,
    pos: usize,
    store: f64,
}

impl Comb {
    fn run(&mut self, x: f64, feedback: f64, damp: f64) -> f64 {
        let y = self.buf[self.pos];
        self.store = y * (1.0 - damp) + self.store * damp;
        self.buf[self.pos] = x + self.store * feedback;
        self.pos = (self.pos + 1) % self.buf.len();
        y
    }
}

#[derive(Debug, Clone)]
struct Allpass {
    buf: Vec<f64>,
    pos: usize,
}

impl Allpass {
    fn run(&mut self, x: f64) -> f64 {
        let b = self.buf[self.pos];
        self.buf[self.pos] = x + b * 0.5;
        self.pos = (self.pos + 1) % self.buf.len();
        b - x
    }
}

/// One channel of a Freeverb-style reverb (Schroeder-Moorer: eight damped
/// combs side by side, then four allpasses), only the wet sound: the
/// caller mixes it with the dry. With its settings held it is a linear,
/// time-invariant filter, so [`reverb_impulse`] is all of it: the browser
/// plays a bus's reverb as a `ConvolverNode` of that impulse, and sounds
/// the same.
#[derive(Debug, Clone)]
pub struct Reverb {
    combs: Vec<Comb>,
    allpasses: Vec<Allpass>,
}

/// A reverb's settings: `room` 0 (small) to 1 (a hall), `damp` 0 (bright)
/// to 1 (dull).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub room: f64,
    pub damp: f64,
}

impl Room {
    /// The combs' feedback: 0.7 to 0.95, so a reverb dies away within
    /// [`REVERB_TAIL`] seconds.
    pub fn feedback(&self) -> f64 {
        0.7 + 0.25 * self.room.clamp(0.0, 1.0)
    }

    pub fn damping(&self) -> f64 {
        0.4 * self.damp.clamp(0.0, 1.0)
    }
}

/// How long a reverb rings, at most, in seconds: by then even the biggest
/// room is 60 dB down.
pub const REVERB_TAIL: f64 = 5.0;

impl Reverb {
    /// A reverb for channel `channel` (0 left, 1 right: the right's delays
    /// are a little longer, which spreads the sound) at sample rate `rate`.
    pub fn new(rate: f64, channel: usize) -> Reverb {
        let scale = rate / 44_100.0;
        let spread = if channel % 2 == 1 { STEREO_SPREAD } else { 0 };
        let len = |n: usize| (((n + spread) as f64 * scale).round() as usize).max(1);
        Reverb {
            combs: COMBS.iter().map(|&n| Comb { buf: vec![0.0; len(n)], pos: 0, store: 0.0 }).collect(),
            allpasses: ALLPASSES.iter().map(|&n| Allpass { buf: vec![0.0; len(n)], pos: 0 }).collect(),
        }
    }

    /// One sample in, the wet sound out.
    pub fn run(&mut self, x: f64, room: Room) -> f64 {
        let (fb, damp) = (room.feedback(), room.damping());
        let input = x * REVERB_GAIN;
        let mut y: f64 = self.combs.iter_mut().map(|c| c.run(input, fb, damp)).sum();
        for a in &mut self.allpasses {
            y = a.run(y);
        }
        y
    }

    /// Forget what it has heard.
    pub fn clear(&mut self) {
        for c in &mut self.combs {
            c.buf.iter_mut().for_each(|s| *s = 0.0);
            c.store = 0.0;
        }
        for a in &mut self.allpasses {
            a.buf.iter_mut().for_each(|s| *s = 0.0);
        }
    }
}

/// A reverb's whole wet sound for one sample of 1 on `channel`, at `rate`:
/// [`REVERB_TAIL`] seconds of it, for a convolver.
pub fn reverb_impulse(room: Room, rate: f64, channel: usize) -> Vec<f32> {
    let mut r = Reverb::new(rate, channel);
    let n = (REVERB_TAIL * rate) as usize;
    (0..n).map(|i| r.run(if i == 0 { 1.0 } else { 0.0 }, room) as f32).collect()
}

/// A compressor's settings, prepared: Web Audio's `DynamicsCompressorNode`'s
/// `threshold` and `knee` in dB, `ratio`, `attack` and `release` in seconds,
/// turned into its static curve, the same as Chromium's (and Firefox's,
/// which share the code): flat up to the threshold, a soft knee from there
/// to `threshold + knee` (an exponential, bent to meet the ratio's slope),
/// then `ratio` dB in for 1 out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Squash {
    /// The threshold, as a level (not dB).
    linear_threshold: f64,
    /// How sharply the knee bends.
    k: f64,
    /// Where the knee ends, as a level and in dB, and what comes out there (dB).
    knee_end: f64,
    knee_end_db: f64,
    knee_end_out_db: f64,
    slope: f64,
    makeup: f64,
    attack: f64,
    release: f64,
}

fn db_to_level(db: f64) -> f64 {
    libm::pow(10.0, db / 20.0)
}

fn level_to_db(x: f64) -> f64 {
    if x > 1e-9 { 20.0 * libm::log10(x) } else { -180.0 }
}

impl Squash {
    /// Prepared for sample rate `rate`. Attack is 1 ms at least, as in Web
    /// Audio; release too, so it never follows each sample.
    pub fn new(threshold: f64, knee: f64, ratio: f64, attack: f64, release: f64, rate: f64) -> Squash {
        let knee = knee.max(0.0);
        let slope = 1.0 / ratio.max(1.0);
        let coeff = |secs: f64| 1.0 - libm::exp(-1.0 / (secs.max(0.001) * rate));
        let mut s = Squash {
            linear_threshold: db_to_level(threshold),
            k: 1.0,
            knee_end: db_to_level(threshold + knee),
            knee_end_db: threshold + knee,
            knee_end_out_db: 0.0,
            slope,
            makeup: 1.0,
            attack: coeff(attack),
            release: coeff(release),
        };
        s.k = s.k_at_slope();
        s.knee_end_out_db = level_to_db(s.knee_curve(s.knee_end));
        // Web Audio's makeup gain: what the curve makes of full scale, to the power -0.6.
        s.makeup = libm::pow(1.0 / s.saturate(1.0), 0.6);
        s
    }

    fn knee_curve(&self, x: f64) -> f64 {
        let t = self.linear_threshold;
        if x < t { x } else { t + (1.0 - libm::exp(-self.k * (x - t))) / self.k }
    }

    fn saturate(&self, x: f64) -> f64 {
        if x < self.knee_end {
            self.knee_curve(x)
        } else {
            db_to_level(self.knee_end_out_db + self.slope * (level_to_db(x) - self.knee_end_db))
        }
    }

    /// The knee's slope (dB out per dB in) at `x`, near enough.
    fn slope_at(&self, x: f64) -> f64 {
        if x < self.linear_threshold {
            return 1.0;
        }
        let x2 = x * 1.001;
        (level_to_db(self.knee_curve(x2)) - level_to_db(self.knee_curve(x))) / (level_to_db(x2) - level_to_db(x))
    }

    /// The `k` that makes the knee end at the ratio's slope: Chromium's
    /// search, 15 halvings between 0.1 and 10000 by geometric mean.
    fn k_at_slope(&mut self) -> f64 {
        let (mut lo, mut hi) = (0.1, 10_000.0);
        self.k = 5.0;
        for _ in 0..15 {
            if self.slope_at(self.knee_end) < self.slope {
                hi = self.k;
            } else {
                lo = self.k;
            }
            self.k = libm::sqrt(lo * hi);
        }
        self.k
    }

    /// The level out (dB) for a level in (dB).
    pub fn curve(&self, db: f64) -> f64 {
        level_to_db(self.saturate(db_to_level(db)))
    }

    /// The gain it adds back after compressing, as Web Audio does.
    pub fn makeup(&self) -> f64 {
        self.makeup
    }
}

/// A feed-forward compressor: it follows the loudest channel's level and
/// turns the sound down by the curve, attacking and releasing in dB.
#[derive(Debug, Clone, Copy, Default)]
pub struct Compressor {
    /// The gain cut now, in dB (0 or less).
    cut: f64,
}

impl Compressor {
    /// The gain for a frame whose loudest sample is `peak`.
    pub fn gain(&mut self, peak: f64, s: &Squash) -> f64 {
        let db = level_to_db(peak);
        let want = s.curve(db) - db;
        let k = if want < self.cut { s.attack } else { s.release };
        self.cut += (want - self.cut) * k;
        db_to_level(self.cut) * s.makeup
    }

    pub fn reset(&mut self) {
        self.cut = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The gain (RMS out over RMS in, once it settles) at `f` Hz through `run`.
    fn level(f: f64, mut run: impl FnMut(f64) -> f64) -> f64 {
        let rate = 48_000.0;
        let (mut out, mut inp) = (0.0, 0.0);
        for i in 0..48_000 {
            let x = libm::sin(2.0 * PI * f * i as f64 / rate);
            let y = run(x);
            if i >= 24_000 {
                out += y * y;
                inp += x * x;
            }
        }
        libm::sqrt(out / inp)
    }

    #[test]
    fn svf_low_and_high_pass_split_at_the_cutoff() {
        let (g, k) = (Svf::g(1000.0, 48_000.0), 2f64.sqrt()); // Butterworth: q = 0.707
        let low = |f| {
            let mut s = Svf::default();
            level(f, |x| s.step(x, g, k).low)
        };
        let high = |f| {
            let mut s = Svf::default();
            level(f, |x| s.step(x, g, k).high)
        };
        assert!(low(100.0) > 0.99 && low(8000.0) < 0.02, "{} {}", low(100.0), low(8000.0));
        assert!(high(8000.0) > 0.99 && high(100.0) < 0.02, "{} {}", high(8000.0), high(100.0));
        // -3 dB at the cutoff, as a Butterworth filter (and a biquad of q 0.707) has.
        assert!((low(1000.0) - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.01, "{}", low(1000.0));
        assert!((high(1000.0) - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.01, "{}", high(1000.0));
    }

    #[test]
    fn delay_echoes_and_feeds_back() {
        let mut d = Delay::new(0.01, 1000.0); // 10 samples at most
        let out: Vec<f64> = (0..12).map(|i| d.run(if i == 0 { 1.0 } else { 0.0 }, 4, 0.5, 0.5)).collect();
        assert_eq!(out[0], 0.5); // dry
        assert_eq!(out[4], 0.5); // the echo
        assert_eq!(out[8], 0.25); // fed back once
        assert_eq!(out[1] + out[2] + out[3] + out[5], 0.0);
        d.clear();
        assert_eq!(d.run(0.0, 4, 0.5, 1.0), 0.0);
    }

    #[test]
    fn reverb_rings_and_dies_away() {
        let room = Room { room: 0.5, damp: 0.5 };
        let ir = reverb_impulse(room, 48_000.0, 0);
        let energy = |a: usize, b: usize| ir[a..b].iter().map(|x| f64::from(*x).powi(2)).sum::<f64>();
        assert_eq!(ir[..1000].iter().filter(|x| **x != 0.0).count(), 0, "nothing before the shortest comb");
        assert!(energy(0, 24_000) > 1e-3, "it rings");
        assert!(energy(200_000, 240_000) < energy(0, 24_000) * 1e-6, "60 dB down by the end");
        // Linear: twice the input, twice the output; the right channel differs.
        let mut r = Reverb::new(48_000.0, 0);
        let twice: Vec<f64> = (0..3000).map(|i| r.run(if i == 0 { 2.0 } else { 0.0 }, room)).collect();
        assert!((twice[2500] - 2.0 * f64::from(ir[2500])).abs() < 1e-6);
        assert_ne!(reverb_impulse(room, 48_000.0, 1)[..3000], ir[..3000]);
        // A bigger room rings longer.
        let big = reverb_impulse(Room { room: 1.0, damp: 0.5 }, 48_000.0, 0);
        let late = |v: &[f32]| v[96_000..144_000].iter().map(|x| f64::from(*x).powi(2)).sum::<f64>();
        assert!(late(&big) > late(&ir) * 10.0);
    }

    #[test]
    fn compressor_follows_its_curve() {
        let rate = 48_000.0;
        let s = Squash::new(-24.0, 0.0, 4.0, 0.0, 0.0, rate);
        assert!((s.curve(-30.0) + 30.0).abs() < 1e-9);
        assert!((s.curve(-12.0) + 21.0).abs() < 1e-6, "{}", s.curve(-12.0));
        // Makeup: 0 dB comes out at -18 dB, so it adds back 0.6 of that.
        assert!((s.makeup() - libm::pow(10.0, 0.6 * 18.0 / 20.0)).abs() < 1e-6);
        // A soft knee as Chromium's: flat to the threshold, bending above it,
        // the ratio's slope past threshold + knee. Web Audio's defaults
        // (-24, 30, 12) add 3.7 dB back, Chromium's figure.
        let soft = Squash::new(-24.0, 30.0, 12.0, 0.003, 0.25, rate);
        assert!((soft.curve(-40.0) + 40.0).abs() < 1e-9 && (soft.curve(-24.0) + 24.0).abs() < 1e-6);
        assert!(soft.curve(-20.0) < -20.0 && soft.curve(-20.0) > -21.0, "{}", soft.curve(-20.0));
        let past = (soft.curve(13.0) - soft.curve(10.0)) / 3.0; // the knee ends at +6 dB
        assert!((past - 1.0 / 12.0).abs() < 0.01, "{past}");
        assert!((20.0 * libm::log10(soft.makeup()) - 3.7).abs() < 0.1, "{}", 20.0 * libm::log10(soft.makeup()));
        // Attack and release at 1 ms at least: no following each sample.
        let mut c = Compressor::default();
        let g = c.gain(libm::pow(10.0, -12.0 / 20.0), &s) / s.makeup();
        assert!(g > 0.95, "{g}");
        for _ in 0..480 {
            c.gain(libm::pow(10.0, -12.0 / 20.0), &s);
        }
        let g = c.gain(libm::pow(10.0, -12.0 / 20.0), &s);
        assert!((20.0 * libm::log10(g / s.makeup()) + 9.0).abs() < 0.01, "-12 dB in, -21 out: 9 dB cut");
        // With a longer attack it gets there over its time.
        let slow = Squash::new(-24.0, 0.0, 4.0, 0.01, 0.0, rate);
        let mut c = Compressor::default();
        assert!(c.gain(1.0, &slow) / slow.makeup() > 0.99);
        for _ in 0..4_800 {
            c.gain(1.0, &slow);
        }
        assert!((20.0 * libm::log10(c.gain(1.0, &slow) / slow.makeup()) + 18.0).abs() < 0.01);
    }

    #[test]
    fn ramps_land_on_their_target() {
        let mut r = Ramp::new(1.0, false);
        r.to(0.0, 4);
        let v: Vec<f64> = (0..5).map(|_| r.step()).collect();
        assert_eq!(v, vec![0.75, 0.5, 0.25, 0.0, 0.0]);
        let mut f = Ramp::new(100.0, true);
        f.to(10_000.0, 2);
        assert!((f.step() - 1000.0).abs() < 1e-9);
        assert_eq!(f.step(), 10_000.0);
        assert!(!f.moving());
        f.to(5.0, 0);
        assert_eq!(f.value, 5.0);
    }
}
