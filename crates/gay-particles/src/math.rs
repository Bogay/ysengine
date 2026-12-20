//! The maths every particle is made of: a counter-based hash for its random
//! numbers, the ease curves, smooth noise and colours. Software maths only
//! (`libm`, plain `+ - * /`), so every machine and the browser give the
//! same bits.

/// SplitMix64's finaliser: a good 64-bit mix of one number.
pub fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Hash two numbers into one (order matters).
pub fn hash(a: u64, b: u64) -> u64 {
    mix(a ^ mix(b))
}

pub fn hash3(a: u64, b: u64, c: u64) -> u64 {
    hash(hash(a, b), c)
}

/// A hash as a number in [0, 1).
pub fn unit(h: u64) -> f64 {
    (h >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// FNV-1a of a name, for block and field tags.
pub fn name_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Smooth value noise in [-1, 1]: hashed values on whole numbers, eased
/// between them. `key` picks the particle and axis.
pub fn noise(key: u64, x: f64) -> f64 {
    let i = libm::floor(x);
    let f = x - i;
    let at = |n: f64| unit(hash(key, n as i64 as u64)) * 2.0 - 1.0;
    let (a, b) = (at(i), at(i + 1.0));
    let s = f * f * (3.0 - 2.0 * f);
    a + (b - a) * s
}

/// The back curves' overshoot (about 10%), as in the prelude's 15-ease.ys.
const BACK_C1: f64 = 1.70158;
const BACK_C3: f64 = BACK_C1 + 1.0;

/// The ease curves of crates/gay-core/prelude/15-ease.ys (and the timeline's `step`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Linear,
    Step,
    InSine,
    OutSine,
    InOutSine,
    InQuad,
    OutQuad,
    InOutQuad,
    InCirc,
    OutCirc,
    InOutCirc,
    InExpo,
    OutExpo,
    InOutExpo,
    // Numbered after the first ones: the GPU program (particles.wgsl `ease`)
    // knows each curve by its place here.
    InCubic,
    OutCubic,
    InOutCubic,
    InBack,
    OutBack,
    InOutBack,
}

impl Ease {
    pub fn named(s: &str) -> Option<Ease> {
        Some(match s {
            "linear" => Ease::Linear,
            "step" => Ease::Step,
            "in-sine" => Ease::InSine,
            "out-sine" => Ease::OutSine,
            "in-out-sine" => Ease::InOutSine,
            "in-quad" => Ease::InQuad,
            "out-quad" => Ease::OutQuad,
            "in-out-quad" => Ease::InOutQuad,
            "in-cubic" => Ease::InCubic,
            "out-cubic" => Ease::OutCubic,
            "in-out-cubic" => Ease::InOutCubic,
            "in-circ" => Ease::InCirc,
            "out-circ" => Ease::OutCirc,
            "in-out-circ" => Ease::InOutCirc,
            "in-expo" => Ease::InExpo,
            "out-expo" => Ease::OutExpo,
            "in-out-expo" => Ease::InOutExpo,
            "in-back" => Ease::InBack,
            "out-back" => Ease::OutBack,
            "in-out-back" => Ease::InOutBack,
            _ => return None,
        })
    }

    /// The curve at t, clamped to [0, 1]. `step` holds 0 until the end.
    pub fn at(self, t: f64) -> f64 {
        use std::f64::consts::PI;
        let t = t.clamp(0.0, 1.0);
        let sqrt = libm::sqrt;
        match self {
            Ease::Linear => t,
            Ease::Step => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Ease::InSine => 1.0 - libm::cos(t * PI / 2.0),
            Ease::OutSine => libm::sin(t * PI / 2.0),
            Ease::InOutSine => (1.0 - libm::cos(PI * t)) / 2.0,
            Ease::InQuad => t * t,
            Ease::OutQuad => 1.0 - (1.0 - t) * (1.0 - t),
            Ease::InOutQuad => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    1.0 - (2.0 - 2.0 * t) * (2.0 - 2.0 * t) / 2.0
                }
            }
            Ease::InCubic => t * t * t,
            Ease::OutCubic => 1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t),
            Ease::InOutCubic => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (2.0 - 2.0 * t) * (2.0 - 2.0 * t) * (2.0 - 2.0 * t) / 2.0
                }
            }
            Ease::InBack => BACK_C3 * t * t * t - BACK_C1 * t * t,
            Ease::OutBack => {
                let u = t - 1.0;
                1.0 + BACK_C3 * u * u * u + BACK_C1 * u * u
            }
            Ease::InOutBack => {
                let c2 = BACK_C1 * 1.525;
                if t < 0.5 {
                    (2.0 * t) * (2.0 * t) * ((c2 + 1.0) * 2.0 * t - c2) / 2.0
                } else {
                    ((2.0 * t - 2.0) * (2.0 * t - 2.0) * ((c2 + 1.0) * (t * 2.0 - 2.0) + c2) + 2.0) / 2.0
                }
            }
            Ease::InCirc => 1.0 - sqrt(1.0 - t * t),
            Ease::OutCirc => sqrt(1.0 - (t - 1.0) * (t - 1.0)),
            Ease::InOutCirc => {
                if t < 0.5 {
                    (1.0 - sqrt(1.0 - (2.0 * t) * (2.0 * t))) / 2.0
                } else {
                    (sqrt(1.0 - (2.0 - 2.0 * t) * (2.0 - 2.0 * t)) + 1.0) / 2.0
                }
            }
            Ease::InExpo => {
                if t <= 0.0 {
                    0.0
                } else {
                    libm::pow(2.0, 10.0 * t - 10.0)
                }
            }
            Ease::OutExpo => {
                if t >= 1.0 {
                    1.0
                } else {
                    1.0 - libm::pow(2.0, -10.0 * t)
                }
            }
            Ease::InOutExpo => {
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else if t < 0.5 {
                    libm::pow(2.0, 20.0 * t - 10.0) / 2.0
                } else {
                    (2.0 - libm::pow(2.0, 10.0 - 20.0 * t)) / 2.0
                }
            }
        }
    }
}

/// A colour string: a name or `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`. Gives sRGB
/// `[r g b a]` in 0..1, or None for anything else (non-ASCII text included).
pub fn color_str(s: &str) -> Option<[f64; 4]> {
    let named = match s {
        "white" => Some([1.0, 1.0, 1.0, 1.0]),
        "black" => Some([0.0, 0.0, 0.0, 1.0]),
        "red" => Some([0.9, 0.2, 0.2, 1.0]),
        "green" => Some([0.2, 0.8, 0.3, 1.0]),
        "blue" => Some([0.25, 0.45, 0.95, 1.0]),
        "yellow" => Some([0.95, 0.85, 0.2, 1.0]),
        "gray" | "grey" => Some([0.5, 0.5, 0.5, 1.0]),
        "transparent" => Some([0.0; 4]),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    let h = s.strip_prefix('#')?;
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as f64);
    let b = h.as_bytes();
    let c: Vec<f64> = match b.len() {
        3 | 4 => b.iter().map(|&c| digit(c).map(|d| d * 17.0 / 255.0)).collect::<Option<_>>()?,
        6 | 8 => b.chunks(2).map(|p| Some((digit(p[0])? * 16.0 + digit(p[1])?) / 255.0)).collect::<Option<_>>()?,
        _ => return None,
    };
    Some([c[0], c[1], c[2], *c.get(3).unwrap_or(&1.0)])
}

/// A colour as the engine writes it (crates/gay-core/prelude/50-color.ys): `#rgb`,
/// `#rgba`, `#rrggbb`, `#rrggbbaa`, a name, or `[r g b a]` in 0..1. Gives
/// sRGB `[r g b a]` in 0..1.
pub fn color(v: &serde_json::Value) -> Option<[f64; 4]> {
    if let Some(s) = v.as_str() {
        return color_str(s);
    }
    let a = v.as_array()?;
    if a.len() < 3 || a.len() > 4 {
        return None;
    }
    let n: Vec<f64> = a.iter().map(serde_json::Value::as_f64).collect::<Option<_>>()?;
    Some([n[0], n[1], n[2], *n.get(3).unwrap_or(&1.0)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn color_str_parses_and_rejects() {
        assert_eq!(color_str("white"), Some([1.0; 4]));
        assert_eq!(color_str("#fff"), Some([1.0; 4]));
        assert_eq!(color_str("#00000080").map(|c| c[3] > 0.49 && c[3] < 0.51), Some(true));
        for bad in ["#a\u{e9}123", "#\u{e9}\u{e9}\u{e9}", "#12345\u{e9}", "#", "#xyz", "\u{1f600}", "#\u{1f600}", "nope"] {
            assert_eq!(color_str(bad), None, "{bad}");
        }
    }

    #[test]
    fn hashes_are_fixed() {
        // These numbers are the particles' identity: changing them changes
        // every effect's picture, so they are pinned.
        assert_eq!(mix(0), 0xe220_a839_7b1d_cdaf);
        assert_eq!(hash(1, 2), hash(1, 2));
        assert_ne!(hash(1, 2), hash(2, 1));
        let u = unit(hash(7, 9));
        assert!((0.0..1.0).contains(&u));
        assert_eq!(name_hash("rate"), name_hash("rate"));
    }

    #[test]
    fn eases_end_at_0_and_1() {
        for e in ["linear", "in-sine", "out-sine", "in-out-sine", "in-quad", "out-quad", "in-out-quad", "in-circ", "out-circ", "in-out-circ", "in-expo", "out-expo", "in-out-expo", "in-cubic", "out-cubic", "in-out-cubic", "in-back", "out-back", "in-out-back"] {
            let e = Ease::named(e).unwrap();
            assert!(e.at(0.0).abs() < 1e-9, "{e:?}");
            assert!((e.at(1.0) - 1.0).abs() < 1e-9, "{e:?}");
        }
        assert_eq!(Ease::Step.at(0.99), 0.0);
        assert_eq!(Ease::OutQuad.at(0.5), 0.75);
        assert_eq!(Ease::OutCubic.at(0.5), 0.875);
        assert!(Ease::OutBack.at(0.6) > 1.05, "out-back overshoots");
        assert!(Ease::InBack.at(0.3) < -0.05, "in-back dips first");
        // The GPU program numbers the curves by their place in the enum.
        assert_eq!((Ease::InOutExpo as u32, Ease::InCubic as u32, Ease::InOutBack as u32), (13, 14, 19));
    }

    #[test]
    fn noise_is_smooth_and_bounded() {
        let mut last = noise(3, 0.0);
        for i in 1..400 {
            let n = noise(3, i as f64 * 0.01);
            assert!((-1.0..=1.0).contains(&n));
            assert!((n - last).abs() < 0.05);
            last = n;
        }
    }

    #[test]
    fn colours() {
        assert_eq!(color(&json!("#fff")), Some([1.0, 1.0, 1.0, 1.0]));
        assert_eq!(color(&json!("#ff000080")).map(|c| (c[0], (c[3] * 255.0).round())), Some((1.0, 128.0)));
        assert_eq!(color(&json!("red")), Some([0.9, 0.2, 0.2, 1.0]));
        assert_eq!(color(&json!([0.5, 0.5, 0.5])), Some([0.5, 0.5, 0.5, 1.0]));
        assert_eq!(color(&json!("#ggg")), None);
        assert_eq!(color(&json!(3)), None);
    }
}
