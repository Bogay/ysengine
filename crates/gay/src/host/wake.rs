//! A hosted turn-based game's wakes (docs/prelude/host.md, "Playing"): it
//! updates when its input has an event or an answer for it, and, as in a
//! window, once more when it asked (`update-again`, `wake-in`), and once
//! when it starts to play, as a window's first events give it. Its own
//! process knows what it asked, so each
//! reply says when the next update is due (`"wake"`: seconds from now,
//! or null to call a `wake-in` off) and the hosting process keeps the time.

use super::*;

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
    /// Keep a reply's `wake`.
    pub(super) fn wake_from(&mut self, r: &Value) {
        match r.get("wake") {
            Some(Value::Null) => self.wake_at = None,
            Some(v) => {
                if let Some(secs) = v.as_f64().filter(|s| s.is_finite() && *s >= 0.0) {
                    let at = Instant::now() + Duration::from_secs_f64(secs.min(MAX_WAKE_IN));
                    self.wake_at = Some(at);
                }
            }
            None => {}
        }
    }

    /// Is an update due without an event? A wake is taken when it is.
    pub(super) fn wake_due(&mut self) -> bool {
        let due = self.wake_at.is_some_and(|t| Instant::now() >= t);
        if due {
            self.wake_at = None;
        }
        // Its first update needs no event.
        due || self.tick == 0
    }
}

impl Hosts {
    /// When the next hosted game that plays wants its wake, for the
    /// window's loop to come back by then.
    pub fn next_wake(&self) -> Option<Instant> {
        self.games.values().filter(|h| h.playing && h.error.is_none()).filter_map(|h| h.wake_at).min()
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
