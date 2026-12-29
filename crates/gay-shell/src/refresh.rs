//! Which updates wait for the screen's refresh.
//!
//! A loop on timers lands on either side of a refresh by chance when an
//! update is due just beside it, and then one refresh shows two frames and
//! the next none. So an update due just before a refresh waits for it.
//!
//! It needs the times of the refreshes. The browser's page gives them
//! (web/pace.js, from its animation frames); a window gives none, and none of
//! its updates waits.

use std::time::Duration;

/// An update due less than this before a refresh waits for it, in ms:
/// browsers run a timer up to 4 ms late.
const NEAR: f64 = 5.0;
/// And, once updates wait, until they are due this much before one.
const NEAR_STILL: f64 = 7.0;
/// So does one due this little after it.
const AFTER: f64 = 1.0;
/// Gaps between refreshes the screen's rate is taken from.
const GAPS: usize = 15;
/// A gap this many ms off the usual one is uneven.
const UNEVEN: f64 = 1.0;

/// The screen's ms from one refresh to the next, or None when its refreshes
/// come unevenly (a computer that can't keep up, a variable refresh rate):
/// then nobody knows when the next one is, and waiting for it does harm.
fn steady(gaps: &[f64]) -> Option<f64> {
    let mut sorted = gaps.to_vec();
    sorted.sort_by(f64::total_cmp);
    let period = *sorted.get(gaps.len() / 2)?;
    let off = gaps.iter().filter(|g| (*g - period).abs() > UNEVEN).count();
    (off * 10 <= gaps.len()).then_some(period)
}

fn ms(t: Duration) -> f64 {
    t.as_secs_f64() * 1000.0
}

#[derive(Debug, Default)]
pub struct Refresh {
    /// When the last refresh came, in ms.
    last: Option<f64>,
    /// From one refresh to the next, in ms, once it is known.
    period: Option<f64>,
    gaps: Vec<f64>,
    /// Updates are waiting for the refresh.
    beside: bool,
}

impl Refresh {
    /// The screen refreshed at `now`.
    pub fn came(&mut self, now: Duration) {
        let now = ms(now);
        if let Some(last) = self.last {
            if self.gaps.len() == GAPS {
                self.gaps.remove(0);
            }
            self.gaps.push(now - last);
            self.period = if self.gaps.len() < GAPS { None } else { steady(&self.gaps) };
        }
        self.last = Some(now);
    }

    /// Nobody watches the refreshes any more: the next that comes is the first.
    pub fn stop(&mut self) {
        *self = Refresh { beside: self.beside, ..Refresh::default() };
    }

    /// When the refresh comes that the update due at `due` waits for, or None
    /// when it waits for none. It goes by when the update was due, which is
    /// steady, not by when its timer ran. `dt` is the seconds from one update
    /// to the next: with several updates to a refresh none waits, since each
    /// refresh has a new frame anyway.
    pub fn near(&mut self, due: Duration, dt: f64) -> Option<Duration> {
        let (Some(last), Some(period)) = (self.last, self.period.filter(|p| *p <= 1.2 * dt * 1000.0)) else {
            self.beside = false;
            return None;
        };
        let due = ms(due);
        let next = last + period * ((due - AFTER - last) / period).ceil();
        self.beside = next - due < (if self.beside { NEAR_STILL } else { NEAR }).min(period / 2.0);
        // It may have come already.
        (self.beside && next > last + AFTER).then(|| Duration::from_secs_f64(next / 1000.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen whose last refresh was at `last` ms.
    fn screen(last: f64, period: f64) -> Refresh {
        Refresh { last: Some(last), period: Some(period), ..Refresh::default() }
    }

    fn at(r: &mut Refresh, due: f64, tick: f64) -> f64 {
        r.near(Duration::from_secs_f64(due / 1000.0), tick / 1000.0).map_or(0.0, |t| (ms(t) * 10.0).round() / 10.0)
    }

    #[test]
    fn updates_beside_a_refresh_wait_for_it() {
        assert_eq!(at(&mut Refresh::default(), 1015.0, 16.7), 0.0, "before the rate is known");
        // 60 Hz.
        let mut r = screen(1000.0, 16.7);
        assert_eq!([at(&mut r, 1003.0, 16.7), at(&mut r, 1008.0, 16.7)], [0.0, 0.0], "well clear of a refresh");
        assert_eq!(at(&mut r, 1015.0, 16.7), 1016.7, "just before one");
        assert_eq!(at(&mut r, 1017.2, 16.7), 1016.7, "a hair after one that has not been seen");
        r.last = Some(1016.7);
        assert_eq!([at(&mut r, 1015.0, 16.7), at(&mut r, 1017.2, 16.7)], [0.0, 0.0], "not when it has come");
        r.last = Some(1000.0);
        assert_eq!([at(&mut r, 1008.0, 16.7), at(&mut r, 1011.0, 16.7)], [0.0, 0.0], "waiting starts at 5 ms");
        assert_eq!([1013.0, 1011.0, 1009.0, 1011.0].map(|t| at(&mut r, t, 16.7)), [1016.7, 1016.7, 0.0, 0.0], "and goes on until 7 ms");
        // 144 Hz: at most half a period.
        let mut r = screen(1000.0, 6.9);
        assert_eq!([at(&mut r, 1003.0, 16.7), at(&mut r, 1005.0, 16.7)], [0.0, 1006.9]);
        // Two updates to a refresh: each refresh has a frame without waiting.
        let mut r = screen(1000.0, 33.3);
        assert_eq!([at(&mut r, 1030.0, 16.7), at(&mut r, 1030.0, 33.3)], [0.0, 1033.3]);
    }

    #[test]
    fn the_screens_rate_needs_even_refreshes() {
        let mut at60 = vec![16.7; 14];
        at60.push(16.6);
        assert_eq!(steady(&at60), Some(16.7));
        for missed_or_late in [33.4, 21.0] {
            at60[14] = missed_or_late;
            assert_eq!(steady(&at60), Some(16.7));
        }
        assert_eq!(steady(&[16.7, 16.7, 33.4].repeat(5)), None, "one that misses every third");
        let uneven = [8, 25, 17, 12, 21, 16, 17, 9, 24, 17, 14, 19, 17, 11, 22].map(f64::from);
        assert_eq!(steady(&uneven), None);
    }

    #[test]
    fn the_rate_comes_from_the_refreshes_and_goes_when_nobody_watches() {
        let mut r = Refresh::default();
        for i in 0..=GAPS {
            assert_eq!(r.period, None);
            r.came(Duration::from_millis(20 * i as u64));
        }
        assert!((r.period.unwrap() - 20.0).abs() < 1e-6);
        r.stop();
        assert_eq!((r.period, r.last), (None, None));
    }
}
