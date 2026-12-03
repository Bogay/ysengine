//! Gamepads on the desktop, through gilrs (the `gamepad` feature).
//!
//! Button names follow the browser's "standard" gamepad layout, so a game
//! sees the same names on both: `a b x y` (bottom, right, left, top face
//! buttons), `lb rb lt rt`, `back start guide`, `l3 r3` (stick clicks) and
//! `up down left right` (the d-pad). Stick y is +1 down, like the screen.
//!
//! Without the feature, or when gilrs cannot start (no udev in a container),
//! there are no gamepads and nothing else changes.
//!
//! The `rumble` effect shakes pads through gilrs force feedback. It is output
//! only (nothing a game sees changes), so replays are unaffected.

use crate::input::Pad;
use serde_json::Value;
use std::collections::BTreeMap;

/// A `{"rumble" pad "strong" s "weak" w "secs" t}` effect.
#[derive(Debug, Clone, PartialEq)]
pub struct Rumble {
    /// The pad's id (input.pads[i].id); None is every pad (`"all"`).
    pub pad: Option<usize>,
    /// The low-frequency (big, left) motor, 0 to 1.
    pub strong: f32,
    /// The high-frequency (small, right) motor, 0 to 1.
    pub weak: f32,
    /// How long, in seconds (at most [`RUMBLE_MAX_SECS`]). 0 stops it.
    pub secs: f32,
}

/// The longest rumble: browsers stop at 5 s too.
pub const RUMBLE_MAX_SECS: f64 = 5.0;

impl Rumble {
    /// The rumble effect `e` is, if it is one: Err says what is wrong with it.
    pub fn parse(e: &Value) -> Option<Result<Rumble, String>> {
        let pad = e.get("rumble")?;
        let pad = match pad {
            Value::String(s) if s == "all" => None,
            _ => match pad.as_u64() {
                Some(n) => Some(n as usize),
                None => return Some(Err(format!("rumble wants a pad id or \"all\": {e}"))),
            },
        };
        let num = |k: &str, d: f64, hi: f64| -> Result<f32, String> {
            match e.get(k) {
                None | Some(Value::Null) => Ok(d as f32),
                Some(v) => v
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .map(|n| n.clamp(0.0, hi) as f32)
                    .ok_or_else(|| format!("rumble {k} wants a number: {e}")),
            }
        };
        Some((|| {
            Ok(Rumble {
                pad,
                strong: num("strong", 0.0, 1.0)?,
                weak: num("weak", 0.0, 1.0)?,
                secs: num("secs", 0.2, RUMBLE_MAX_SECS)?,
            })
        })())
    }

    /// Whether it shakes at all (otherwise it stops what is shaking).
    pub fn is_on(&self) -> bool {
        self.secs > 0.0 && (self.strong > 0.0 || self.weak > 0.0)
    }

    /// The line headless runs print instead.
    pub fn log_line(&self) -> String {
        let pad = self.pad.map_or("all".to_string(), |p| p.to_string());
        format!(
            "[rumble] pad {pad} strong {} weak {} secs {}",
            self.strong, self.weak, self.secs
        )
    }
}

#[cfg(feature = "gamepad")]
pub struct Gamepads {
    gilrs: Option<gilrs::Gilrs>,
    /// Pads connected before the first poll have to be listed once.
    listed: bool,
    /// Rumbles playing, by pad id, until when. Dropping one stops it.
    rumbles: BTreeMap<usize, (gilrs::ff::Effect, std::time::Instant)>,
    /// A rumble failed once already (say so once, not on every hit).
    rumble_failed: bool,
}

#[cfg(feature = "gamepad")]
impl Gamepads {
    pub fn open() -> Gamepads {
        let gilrs = match gilrs::Gilrs::new() {
            Ok(g) => Some(g),
            Err(gilrs::Error::NotImplemented(_)) => None,
            Err(e) => {
                eprintln!("[gamepad] off: {e}");
                None
            }
        };
        Gamepads {
            gilrs,
            listed: false,
            rumbles: BTreeMap::new(),
            rumble_failed: false,
        }
    }

    /// Start (or stop) a rumble. False when there is no gamepad support at
    /// all, so the caller logs it, as sound does without an audio device.
    pub fn rumble(&mut self, r: &Rumble) -> bool {
        use gilrs::ff::{BaseEffect, BaseEffectType, EffectBuilder, Repeat, Replay, Ticks};
        let Some(g) = &mut self.gilrs else {
            return false;
        };
        let ids: Vec<gilrs::GamepadId> = g
            .gamepads()
            .filter(|(id, gp)| r.pad.is_none_or(|p| usize::from(*id) == p) && gp.is_ff_supported())
            .map(|(id, _)| id)
            .collect();
        for id in ids {
            // A new rumble replaces the one playing, as in the browser.
            self.rumbles.remove(&usize::from(id));
            if !r.is_on() {
                continue;
            }
            let ms = (r.secs as f64 * 1000.0).ceil() as u32;
            let scheduling = Replay {
                play_for: Ticks::from_ms(ms),
                ..Default::default()
            };
            let motor = |m: f32| (m.clamp(0.0, 1.0) * u16::MAX as f32) as u16;
            let made = EffectBuilder::new()
                .add_effect(BaseEffect {
                    kind: BaseEffectType::Strong {
                        magnitude: motor(r.strong),
                    },
                    scheduling,
                    ..Default::default()
                })
                .add_effect(BaseEffect {
                    kind: BaseEffectType::Weak {
                        magnitude: motor(r.weak),
                    },
                    scheduling,
                    ..Default::default()
                })
                .gamepads(&[id])
                .repeat(Repeat::For(Ticks::from_ms(ms)))
                .finish(g)
                .and_then(|e| e.play().map(|()| e));
            match made {
                Ok(e) => {
                    let until =
                        std::time::Instant::now() + std::time::Duration::from_millis(ms as u64);
                    self.rumbles.insert(id.into(), (e, until));
                }
                Err(e) if !self.rumble_failed => {
                    self.rumble_failed = true;
                    eprintln!("[rumble] pad {id}: {e}");
                }
                Err(_) => {}
            }
        }
        true
    }

    /// Bring `pads` up to date with what happened since the last poll.
    pub fn poll(&mut self, pads: &mut BTreeMap<usize, Pad>) {
        use gilrs::EventType::*;
        let Some(g) = &mut self.gilrs else { return };
        let now = std::time::Instant::now();
        self.rumbles.retain(|_, (_, until)| *until > now);
        if !self.listed {
            self.listed = true;
            for (id, gp) in g.gamepads() {
                pads.entry(id.into()).or_insert_with(|| Pad {
                    name: gp.name().to_string(),
                    ..Pad::default()
                });
            }
        }
        while let Some(ev) = g.next_event() {
            let id: usize = ev.id.into();
            if let Disconnected = ev.event {
                pads.remove(&id);
                self.rumbles.remove(&id);
                println!("[gamepad] {id} disconnected");
                continue;
            }
            let pad = pads.entry(id).or_insert_with(|| {
                let name = g.gamepad(ev.id).name().to_string();
                println!("[gamepad] {id}: {name}");
                Pad {
                    name,
                    ..Pad::default()
                }
            });
            match ev.event {
                ButtonPressed(b, _) => {
                    if let Some(n) = button_name(b) {
                        pad.press(n);
                    }
                }
                ButtonReleased(b, _) => {
                    if let Some(n) = button_name(b) {
                        pad.release(n);
                    }
                }
                ButtonChanged(gilrs::Button::LeftTrigger2, v, _) => pad.set_axis(4, v),
                ButtonChanged(gilrs::Button::RightTrigger2, v, _) => pad.set_axis(5, v),
                AxisChanged(a, v, _) => {
                    // gilrs has +y up; games get +y down, like the screen.
                    let (i, v) = match a {
                        gilrs::Axis::LeftStickX => (0, v),
                        gilrs::Axis::LeftStickY => (1, -v),
                        gilrs::Axis::RightStickX => (2, v),
                        gilrs::Axis::RightStickY => (3, -v),
                        _ => continue,
                    };
                    pad.set_axis(i, v);
                }
                _ => {}
            }
        }
    }
}

#[cfg(feature = "gamepad")]
fn button_name(b: gilrs::Button) -> Option<&'static str> {
    use gilrs::Button::*;
    Some(match b {
        South => "a",
        East => "b",
        West => "x",
        North => "y",
        LeftTrigger => "lb",
        RightTrigger => "rb",
        LeftTrigger2 => "lt",
        RightTrigger2 => "rt",
        Select => "back",
        Start => "start",
        Mode => "guide",
        LeftThumb => "l3",
        RightThumb => "r3",
        DPadUp => "up",
        DPadDown => "down",
        DPadLeft => "left",
        DPadRight => "right",
        _ => return None,
    })
}

#[cfg(not(feature = "gamepad"))]
pub struct Gamepads;

#[cfg(not(feature = "gamepad"))]
impl Gamepads {
    pub fn open() -> Gamepads {
        Gamepads
    }
    pub fn poll(&mut self, _pads: &mut BTreeMap<usize, Pad>) {}
    pub fn rumble(&mut self, _r: &Rumble) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rumble_effects() {
        assert_eq!(Rumble::parse(&json!({"sound": "hit"})), None);
        let r = Rumble::parse(&json!({"rumble": 0, "strong": 0.8, "weak": 0.3, "secs": 0.2}))
            .unwrap()
            .unwrap();
        assert_eq!(
            r,
            Rumble {
                pad: Some(0),
                strong: 0.8,
                weak: 0.3,
                secs: 0.2
            }
        );
        assert!(r.is_on());
        assert_eq!(r.log_line(), "[rumble] pad 0 strong 0.8 weak 0.3 secs 0.2");
        // Defaults, "all", and clamping.
        let r = Rumble::parse(&json!({"rumble": "all", "strong": 2, "secs": 60}))
            .unwrap()
            .unwrap();
        assert_eq!(
            r,
            Rumble {
                pad: None,
                strong: 1.0,
                weak: 0.0,
                secs: 5.0
            }
        );
        // Nothing to shake: it stops the pad.
        assert!(
            !Rumble::parse(&json!({"rumble": 1}))
                .unwrap()
                .unwrap()
                .is_on()
        );
        assert!(
            !Rumble::parse(&json!({"rumble": 1, "strong": 1, "secs": 0}))
                .unwrap()
                .unwrap()
                .is_on()
        );
        assert!(Rumble::parse(&json!({"rumble": "left"})).unwrap().is_err());
        assert!(Rumble::parse(&json!({"rumble": -1})).unwrap().is_err());
        assert!(
            Rumble::parse(&json!({"rumble": 0, "weak": "x"}))
                .unwrap()
                .is_err()
        );
    }
}
