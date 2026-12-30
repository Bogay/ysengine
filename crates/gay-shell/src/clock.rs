//! When a game updates. The loop calls [`Clock::look`] each time round, then
//! [`Clock::tick`] until it says None for a game that ticks, or
//! [`Clock::turn`] once for a turn-based one, and then waits for
//! [`Clock::wait`].

use crate::effects::Effect;
use serde_json::Value;
use std::time::Duration;

/// Updates that run in one go to catch up before time is dropped.
pub const CATCH_UP: u32 = 5;
/// The longest that updates run in one go to catch up, when all of them are slow: a game whose
/// every update takes longer than it stands for would else run five before each picture.
pub const LONGEST: Duration = Duration::from_millis(40);
/// How many of the last updates tell whether all are slow. One slow update alone doesn't.
const RECENT: usize = 8;
/// The shortest gap between two `update-again` updates in a row (#477): a
/// game that asks every time runs about 60 a second, not as fast as it can.
pub const AGAIN_EVERY: Duration = Duration::from_millis(16);
/// How often the loop of a turn-based game looks at what tells it nothing by
/// itself: gamepads, files, answers.
pub const IDLE_POLL: Duration = Duration::from_millis(16);
/// The longest `wake-in`, in seconds (a day).
pub const MAX_WAKE_IN: f64 = 86_400.0;

/// What an effect asks of the clock.
#[derive(Debug, Default, PartialEq)]
pub struct Asked {
    /// `update-again`: one more update straight away.
    pub again: bool,
    /// `wake-in`: one after these seconds, or with Some(None) no more.
    pub wake: Option<Option<f64>>,
}

/// What `effect` asks of the clock (#477, #492), or what is wrong with it.
pub fn asked(effect: &Value) -> Result<Asked, String> {
    if !matches!(Effect::of(effect), Some(Effect::UpdateAgain | Effect::WakeIn)) {
        return Ok(Asked::default());
    }
    let again = effect.get("update-again").is_some_and(|v| v.as_bool() != Some(false));
    let wake = match effect.get("wake-in") {
        None => None,
        Some(v) => match v.as_f64() {
            Some(secs) if secs.is_finite() && secs >= 0.0 => Some(Some(secs.min(MAX_WAKE_IN))),
            _ if v.is_null() || v.as_bool() == Some(false) => Some(None),
            _ => return Err(format!("wake-in wants seconds (0 or more), or null to cancel, not {v}")),
        },
    };
    Ok(Asked { again, wake })
}

/// Why a turn-based game updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Woke {
    /// Something happened: a press, an answer.
    Event,
    /// It asked with `update-again`.
    Again,
    /// Its `wake-in` is over.
    Timer,
}

impl Woke {
    /// `input.woke`.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Woke::Event => None,
            Woke::Again => Some("again"),
            Woke::Timer => Some("timer"),
        }
    }
}

#[derive(Debug, Default)]
pub struct Clock {
    /// When the loop last looked.
    looked: Option<Duration>,
    /// Real time not yet run as updates, in seconds.
    pub behind: f64,
    /// Updates since the loop looked.
    steps: u32,
    /// How long the last updates took, in seconds, in a ring; 0 where none ran yet.
    took: [f64; RECENT],
    took_next: usize,
    /// `update-again` was asked for.
    again: bool,
    /// When the last `update-again` update ran, if the last update was one.
    again_last: Option<Duration>,
    wake_at: Option<Duration>,
}

impl Clock {
    /// The loop looks at `now`: the seconds since it last did, 0 the first time.
    pub fn look(&mut self, now: Duration) -> f64 {
        let elapsed = self.looked.map_or(0.0, |t| now.saturating_sub(t).as_secs_f64());
        self.looked = Some(now);
        self.steps = 0;
        elapsed
    }

    /// The next update of a game that ticks every `dt` seconds, while one is
    /// due: when the time it stands for began. None when the game is up to
    /// date, or has caught up as much as it may in one go; then the time left
    /// is dropped, or a slow game would fall behind more and more.
    pub fn tick(&mut self, dt: f64) -> Option<Duration> {
        if self.steps >= self.most(dt) {
            // Less than an update's time is only a late timer: the next look adds to it.
            if self.behind >= dt {
                self.behind = 0.0;
            }
            return None;
        }
        if self.behind < dt {
            return None;
        }
        let looked = self.looked.unwrap_or_default();
        let began = looked.saturating_sub(Duration::from_secs_f64(self.behind));
        self.behind -= dt;
        self.steps += 1;
        Some(began)
    }

    /// Whether [`tick`](Self::tick) has another update now.
    pub fn more(&self, dt: f64) -> bool {
        self.steps < self.most(dt) && self.behind >= dt
    }

    /// An update of a game that ticks took this long.
    pub fn took(&mut self, time: Duration) {
        if let Some(at) = self.took.get_mut(self.took_next % RECENT) {
            *at = time.as_secs_f64();
        }
        self.took_next = (self.took_next + 1) % RECENT;
    }

    /// The updates that may run in one go: as many as fit in [`LONGEST`], or in the time two
    /// updates stand for, when even the fastest of the last few was slow, and at least one.
    fn most(&self, dt: f64) -> u32 {
        let fastest = self.took.iter().copied().fold(f64::INFINITY, f64::min);
        let fit = LONGEST.as_secs_f64().max(2.0 * dt) / fastest;
        if fit >= f64::from(CATCH_UP) { CATCH_UP } else { (fit as u32).max(1) }
    }

    /// Whether a turn-based game updates now, and why: something happened
    /// (`event`), or it asked for this update.
    pub fn turn(&mut self, event: bool) -> Option<Woke> {
        let now = self.looked.unwrap_or_default();
        let again = self.again && self.again_last.is_none_or(|t| now.saturating_sub(t) >= AGAIN_EVERY);
        let timer = self.wake_at.is_some_and(|t| now >= t);
        if !event && !again && !timer {
            return None;
        }
        if timer {
            self.wake_at = None;
        }
        self.again_last = again.then_some(now);
        self.again = false;
        Some(if again {
            Woke::Again
        } else if timer {
            Woke::Timer
        } else {
            Woke::Event
        })
    }

    /// How long until a game that ticks every `dt` seconds is due again, at `now`.
    pub fn wait(&self, dt: f64, now: Duration) -> Duration {
        self.due(dt).saturating_sub(now)
    }

    /// When a game that ticks every `dt` seconds is due again.
    pub fn due(&self, dt: f64) -> Duration {
        self.looked.unwrap_or_default() + Duration::from_secs_f64((dt - self.behind).max(0.0))
    }

    /// How long until the loop of a turn-based game looks again, at `now`.
    pub fn wait_turn(&self, now: Duration) -> Duration {
        let mut at = self.looked.unwrap_or_default() + IDLE_POLL;
        if self.again {
            at = at.min(self.again_last.map_or(now, |t| t + AGAIN_EVERY));
        }
        if let Some(t) = self.wake_at {
            at = at.min(t);
        }
        at.saturating_sub(now)
    }

    /// What a turn-based game's effect asks, at `now`. The error is for the game's author.
    pub fn schedule(&mut self, effect: &Value, now: Duration) -> Result<(), String> {
        let Asked { again, wake } = asked(effect)?;
        self.again |= again;
        if let Some(wake) = wake {
            self.wake_at = wake.map(|secs| now + Duration::from_secs_f64(secs));
        }
        Ok(())
    }

    /// `update-again` was asked for, and that update has not run.
    pub fn again(&self) -> bool {
        self.again
    }

    /// Another update did what `update-again` asked.
    pub fn clear_again(&mut self) {
        self.again = false;
    }

    /// The seconds left of a `wake-in`, at `now`.
    pub fn wake_left(&self, now: Duration) -> Option<f64> {
        self.wake_at.map(|t| t.saturating_sub(now).as_secs_f64())
    }

    /// No `wake-in` any more.
    pub fn clear_wake(&mut self) {
        self.wake_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_effects_ask() {
        assert_eq!(asked(&json!({"sound": "hit"})), Ok(Asked::default()));
        assert_eq!(asked(&json!({"update-again": true})), Ok(Asked { again: true, wake: None }));
        assert_eq!(asked(&json!({"update-again": false})), Ok(Asked::default()));
        assert_eq!(asked(&json!({"wake-in": 2})), Ok(Asked { again: false, wake: Some(Some(2.0)) }));
        assert_eq!(asked(&json!({"wake-in": 1e9})), Ok(Asked { again: false, wake: Some(Some(MAX_WAKE_IN)) }));
        assert_eq!(asked(&json!({"wake-in": null})), Ok(Asked { again: false, wake: Some(None) }));
        assert!(asked(&json!({"wake-in": -1})).is_err() && asked(&json!({"wake-in": "soon"})).is_err());
    }

    #[test]
    fn an_update_says_when_its_time_began() {
        let ms = Duration::from_millis;
        let mut c = Clock::default();
        c.look(ms(1000));
        c.behind += c.look(ms(1050));
        assert!(c.more(0.02));
        let round = |t: Option<Duration>| t.map(|t| (t.as_secs_f64() * 1e6).round() / 1e3);
        assert_eq!([c.tick(0.02), c.tick(0.02), c.tick(0.02)].map(round), [Some(1000.0), Some(1020.0), None]);
        assert!(!c.more(0.02));
        assert_eq!(round(Some(c.due(0.02))), Some(1060.0));
        assert_eq!(round(Some(c.wait(0.02, ms(1055)))), Some(5.0));
        assert_eq!(c.wait(0.02, ms(1070)), ms(0));
    }
}
