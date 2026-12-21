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
