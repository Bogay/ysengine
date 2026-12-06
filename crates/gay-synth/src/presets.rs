//! Ready-made effects, sfxr's buttons: each kind picks its parameters at
//! random within a range that sounds like that kind, from a seed, so
//! `synth-preset("coin" 3)` is the same coin everywhere.

use crate::dsp::{Rng, Sfx, Wave};

pub const KINDS: &[&str] =
    &["coin", "laser", "explosion", "powerup", "hit", "jump", "blip", "kick", "snare", "hat", "random"];

pub fn preset(kind: &str, seed: u64) -> Option<Sfx> {
    let mut r = Rng::new(seed.wrapping_mul(31).wrapping_add(kind.len() as u64));
    let mut p = Sfx { seed, ..Sfx::default() };
    match kind {
        "coin" | "pickup" => {
            p.wave = r.pick(&[Wave::Square, Wave::Saw, Wave::Square]);
            p.freq = r.range(600.0, 1400.0);
            p.sustain = r.range(0.02, 0.1);
            p.decay = r.range(0.1, 0.35);
            p.punch = r.range(0.3, 0.6);
            if r.chance(0.7) {
                p.arp = r.range(1.25, 1.6);
                p.arp_at = r.range(0.04, 0.1);
            }
        }
        "laser" | "shoot" => {
            p.wave = r.pick(&[Wave::Square, Wave::Saw, Wave::Sine]);
            p.freq = r.range(500.0, 1800.0);
            p.freq_min = p.freq * r.range(0.05, 0.25);
            p.slide = -r.range(3.0, 9.0);
            if p.wave == Wave::Square {
                p.duty = r.range(0.2, 0.8);
                p.duty_slide = r.range(-0.8, 0.8);
            }
            p.sustain = r.range(0.05, 0.15);
            p.decay = r.range(0.05, 0.25);
            p.punch = r.range(0.0, 0.4);
            if r.chance(0.3) {
                p.phaser = r.range(0.001, 0.006);
                p.phaser_slide = -r.range(0.0, 0.02);
            }
            if r.chance(0.3) {
                p.highpass = Some(r.range(100.0, 800.0));
            }
        }
        "explosion" => {
            p.wave = Wave::Noise;
            p.freq = r.range(40.0, 180.0);
            p.slide = if r.chance(0.8) { -r.range(0.3, 2.0) } else { r.range(0.0, 1.0) };
            p.sustain = r.range(0.1, 0.35);
            p.decay = r.range(0.3, 0.8);
            p.punch = r.range(0.2, 0.8);
            if r.chance(0.3) {
                p.repeat = r.range(0.15, 0.4);
            }
            if r.chance(0.4) {
                p.phaser = r.range(0.002, 0.01);
                p.phaser_slide = -r.range(0.0, 0.01);
            }
            if r.chance(0.5) {
                p.lowpass = Some(r.range(800.0, 4000.0));
                p.lowpass_slide = -r.range(0.0, 2.0);
            }
            if r.chance(0.3) {
                p.vibrato = r.range(0.5, 3.0);
                p.vibrato_rate = r.range(4.0, 15.0);
            }
        }
        "powerup" => {
            p.wave = r.pick(&[Wave::Square, Wave::Saw]);
            p.freq = r.range(250.0, 700.0);
            p.slide = r.range(1.0, 4.0);
            if r.chance(0.5) {
                p.repeat = r.range(0.08, 0.2);
            } else if r.chance(0.6) {
                p.vibrato = r.range(0.3, 1.5);
                p.vibrato_rate = r.range(8.0, 20.0);
            }
            p.sustain = r.range(0.1, 0.3);
            p.decay = r.range(0.1, 0.4);
        }
        "hit" | "hurt" => {
            p.wave = r.pick(&[Wave::Square, Wave::Saw, Wave::Noise]);
            p.freq = r.range(150.0, 600.0);
            p.slide = -r.range(2.0, 6.0);
            p.sustain = r.range(0.0, 0.05);
            p.decay = r.range(0.08, 0.25);
            p.punch = r.range(0.0, 0.5);
            if r.chance(0.5) {
                p.highpass = Some(r.range(200.0, 1000.0));
            }
        }
        "jump" => {
            p.wave = Wave::Square;
            p.duty = r.range(0.3, 0.7);
            p.freq = r.range(250.0, 600.0);
            p.slide = r.range(1.5, 4.0);
            p.sustain = r.range(0.05, 0.15);
            p.decay = r.range(0.1, 0.25);
            if r.chance(0.5) {
                p.highpass = Some(r.range(100.0, 600.0));
            }
            if r.chance(0.5) {
                p.lowpass = Some(r.range(2000.0, 6000.0));
            }
        }
        "blip" | "select" => {
            p.wave = r.pick(&[Wave::Square, Wave::Saw]);
            p.duty = r.range(0.2, 0.8);
            p.freq = r.range(500.0, 1500.0);
            p.sustain = r.range(0.02, 0.08);
            p.decay = r.range(0.01, 0.06);
            p.highpass = Some(100.0);
        }
        "kick" => {
            p.wave = Wave::Sine;
            p.freq = r.range(120.0, 180.0);
            p.slide = -r.range(5.0, 9.0);
            p.freq_min = r.range(35.0, 50.0);
            p.sustain = 0.02;
            p.decay = r.range(0.25, 0.4);
            p.punch = r.range(0.3, 0.6);
            p.volume = 0.65;
        }
        "snare" => {
            p.wave = Wave::Noise;
            p.freq = r.range(2000.0, 5000.0);
            p.sustain = 0.01;
            p.decay = r.range(0.12, 0.25);
            p.punch = r.range(0.2, 0.5);
            p.highpass = Some(r.range(400.0, 1200.0));
            p.volume = 0.7;
        }
        "hat" => {
            p.wave = Wave::Noise;
            p.freq = r.range(6000.0, 10000.0);
            p.sustain = 0.0;
            p.decay = r.range(0.03, 0.08);
            p.highpass = Some(r.range(5000.0, 8000.0));
            p.volume = 0.6;
        }
        "random" => {
            p.wave = r.pick(&[Wave::Square, Wave::Saw, Wave::Sine, Wave::Triangle, Wave::Noise]);
            p.freq = 80.0 * libm::exp2(r.range(0.0, 5.0));
            p.slide = r.range(-6.0, 6.0) * r.unit();
            p.slide_accel = if r.chance(0.3) { r.range(-10.0, 10.0) } else { 0.0 };
            if p.slide < 0.0 {
                p.freq_min = p.freq * r.range(0.0, 0.3);
            }
            if r.chance(0.3) {
                p.vibrato = r.range(0.0, 3.0);
                p.vibrato_rate = r.range(2.0, 20.0);
            }
            if r.chance(0.3) {
                p.arp = r.range(0.5, 2.0);
                p.arp_at = r.range(0.02, 0.3);
            }
            p.duty = r.range(0.1, 0.9);
            p.duty_slide = r.range(-0.5, 0.5);
            p.attack = r.range(0.0, 0.1) * r.unit();
            p.sustain = r.range(0.02, 0.4);
            p.decay = r.range(0.05, 0.6);
            p.punch = r.range(0.0, 0.6);
            if r.chance(0.4) {
                p.lowpass = Some(r.range(500.0, 8000.0));
                p.lowpass_slide = r.range(-2.0, 2.0);
                p.resonance = r.range(0.0, 0.8);
            }
            if r.chance(0.3) {
                p.highpass = Some(r.range(50.0, 1500.0));
            }
            if r.chance(0.2) {
                p.phaser = r.range(0.0, 0.01);
                p.phaser_slide = r.range(-0.01, 0.01);
            }
            if r.chance(0.2) {
                p.repeat = r.range(0.05, 0.3);
            }
        }
        _ => return None,
    }
    Some(p)
}
