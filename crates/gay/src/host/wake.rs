//! A hosted turn-based game's wakes (docs/prelude/host.md, "Playing"): it
//! updates when its input has an event or an answer for it, and, as in a
//! window, once more when it asked (`update-again`, `wake-in`), and once
//! when it starts to play, as a window's first events give it. Its own
//! process knows what it asked, so each
//! reply says when the next update is due (`"wake"`: seconds from now,
//! or null to call a `wake-in` off; `Child_::wake` holds it until then),
//! and the hosting process counts it down by its game's `dt`.

use super::*;
use super::child::Child_;

/// The longest a `wake-in` waits, as in a window.
const MAX_WAKE_IN: f64 = 3600.0;

/// What these effects ask of the next reply's `wake`: Some(Some(secs))
/// to wake, Some(None) to cancel, None when they say nothing.
pub(super) fn of_effects(fx: &[Value]) -> Option<Option<f64>> {
    let mut out = None;
    for e in fx {
        if e.get("update-again").is_some_and(|v| v.as_bool() != Some(false)) {
            out = Some(Some(0.0));
        }
        if let Some(v) = e.get("wake-in") {
            match v.as_f64() {
                Some(secs) if secs.is_finite() && secs >= 0.0 => {
                    // An update-again of the same update comes first.
                    if out != Some(Some(0.0)) {
                        out = Some(Some(secs.min(MAX_WAKE_IN)));
                    }
                }
                _ if v.is_null() || v.as_bool() == Some(false) => out = out.or(Some(None)),
                _ => gay_formats::note!("wake-in wants seconds (0 or more), or null to cancel, not {v}"),
            }
        }
    }
    out
}

impl Child_ {
    /// Put the reply's `wake` in: what the updates asked, or init's own
    /// effects.
    pub(super) fn wake_reply(&mut self, extra: &mut Map<String, Value>) {
        let Some(g) = &mut self.game else { return };
        if g.config.tick_rate != 0 || g.error.is_some() {
            self.wake = None;
            g.init_wake.clear();
            return;
        }
        if !g.init_wake.is_empty() {
            let w = std::mem::take(&mut g.init_wake);
            self.wake = of_effects(&w).or(self.wake);
        }
        if let Some(w) = self.wake.take() {
            extra.insert("wake".into(), json!(w));
        }
    }
}

impl Host {
    /// Keep a reply's `wake` (`Host::wake_in`: the seconds until a
    /// turn-based game's next update without an event).
    pub(super) fn wake_from(&mut self, r: &Value) {
        match r.get("wake") {
            Some(Value::Null) => self.wake_in = None,
            Some(v) => {
                if let Some(secs) = v.as_f64().filter(|s| s.is_finite() && *s >= 0.0) {
                    self.wake_in = Some(secs.min(MAX_WAKE_IN));
                }
            }
            None => {}
        }
    }

    /// Is an update due without an event, `dt` of the hosting game's
    /// time on? A wake is taken when it is. The hosting game's time and
    /// not the clock's, as a hosted game's own ticks are, so a shot, a
    /// replay and a test wake it at the same updates as a window does. A
    /// turn-based host has `dt` 0: there only an `update-again` is due.
    pub(super) fn wake_due(&mut self, dt: f64) -> bool {
        let due = match &mut self.wake_in {
            Some(left) => {
                *left -= dt;
                *left <= 1e-9
            }
            None => false,
        };
        if due {
            self.wake_in = None;
        }
        // Its first update needs no event.
        due || self.tick == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_say_when_the_next_update_is_due() {
        assert_eq!(of_effects(&[json!({"log": "x"})]), None);
        assert_eq!(of_effects(&[json!({"update-again": true})]), Some(Some(0.0)));
        assert_eq!(of_effects(&[json!({"wake-in": 2.5})]), Some(Some(2.5)));
        assert_eq!(of_effects(&[json!({"wake-in": null})]), Some(None));
        // update-again comes first, whichever order they are in.
        assert_eq!(of_effects(&[json!({"wake-in": 5}), json!({"update-again": true})]), Some(Some(0.0)));
        assert_eq!(of_effects(&[json!({"update-again": true}), json!({"wake-in": 5})]), Some(Some(0.0)));
    }
}
