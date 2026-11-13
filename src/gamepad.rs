//! Gamepads on the desktop, through gilrs (the `gamepad` feature).
//!
//! Button names follow the browser's "standard" gamepad layout, so a game
//! sees the same names on both: `a b x y` (bottom, right, left, top face
//! buttons), `lb rb lt rt`, `back start guide`, `l3 r3` (stick clicks) and
//! `up down left right` (the d-pad). Stick y is +1 down, like the screen.
//!
//! Without the feature, or when gilrs cannot start (no udev in a container),
//! there are no gamepads and nothing else changes.

use crate::input::Pad;
use std::collections::BTreeMap;

#[cfg(feature = "gamepad")]
pub struct Gamepads {
    gilrs: Option<gilrs::Gilrs>,
    /// Pads connected before the first poll have to be listed once.
    listed: bool,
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
        Gamepads { gilrs, listed: false }
    }

    /// Bring `pads` up to date with what happened since the last poll.
    pub fn poll(&mut self, pads: &mut BTreeMap<usize, Pad>) {
        use gilrs::EventType::*;
        let Some(g) = &mut self.gilrs else { return };
        if !self.listed {
            self.listed = true;
            for (id, gp) in g.gamepads() {
                pads.entry(id.into()).or_insert_with(|| Pad { name: gp.name().to_string(), ..Pad::default() });
            }
        }
        while let Some(ev) = g.next_event() {
            let id: usize = ev.id.into();
            if let Disconnected = ev.event {
                pads.remove(&id);
                println!("[gamepad] {id} disconnected");
                continue;
            }
            let pad = pads.entry(id).or_insert_with(|| {
                let name = g.gamepad(ev.id).name().to_string();
                println!("[gamepad] {id}: {name}");
                Pad { name, ..Pad::default() }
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
}
