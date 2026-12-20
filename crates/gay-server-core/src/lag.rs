//! Test lag for actors' sockets (`gay-server run --lag`, docs/server.md
//! "Actors"): pure, the caller passes the clock.

/// Test lag (`gay-server run --lag MS --jitter MS [--lag-seed N]`): the
/// server holds what it sends each actor's socket for `ms` give or take
/// `jitter` milliseconds, to try netcode on a bad network from one machine.
/// Off (both 0) by default.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Lag {
    pub ms: u64,
    pub jitter: u64,
    /// Seeds each connection's jitter (`LagRng`), so a run can be repeated.
    pub seed: u64,
}

/// The most `Lag::ms` and `Lag::jitter` may each be: a held message stays in
/// the relay's memory, so a typo like `--lag 100000` should not hold a
/// minute and a half of a room's traffic.
pub const MAX_LAG_MS: u64 = 10_000;

impl Lag {
    pub fn is_off(&self) -> bool {
        self.ms == 0 && self.jitter == 0
    }

    /// This lag with `ms` and `jitter` each at most `MAX_LAG_MS`.
    pub fn capped(self) -> Lag {
        Lag { ms: self.ms.min(MAX_LAG_MS), jitter: self.jitter.min(MAX_LAG_MS), ..self }
    }

    /// The jitter for one stream of messages (a connection, or a room's
    /// datagrams): `stream` keeps streams of one seed apart.
    pub fn rng(&self, stream: u64) -> LagRng {
        LagRng { lag: *self, state: self.seed ^ stream.wrapping_mul(0x9e37_79b9_7f4a_7c15) }
    }
}

/// The delays of one stream: each is `ms` plus a uniform pick in
/// `-jitter..=jitter`, never below 0 (splitmix64, no dependency).
#[derive(Debug, Clone)]
pub struct LagRng {
    lag: Lag,
    state: u64,
}

impl LagRng {
    /// The next message's delay, in ms.
    pub fn delay(&mut self) -> u64 {
        if self.lag.jitter == 0 {
            return self.lag.ms;
        }
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let pick = z % (2 * self.lag.jitter + 1);
        (self.lag.ms + pick).saturating_sub(self.lag.jitter)
    }
}

/// What the server holds for one socket under test lag: messages in the order
/// they were sent, each with the time it may go out. A message never goes
/// out before one sent earlier (as on a real TCP connection, jitter only
/// bunches them up), so a later message with a shorter delay waits for the
/// one before it. Pure: the caller passes the clock, in ms.
#[derive(Debug, Clone)]
pub struct Delayed<T> {
    queue: std::collections::VecDeque<(u64, T)>,
    /// When the newest message may go out.
    last: u64,
}

impl<T> Default for Delayed<T> {
    fn default() -> Self {
        Delayed { queue: Default::default(), last: 0 }
    }
}

impl<T> Delayed<T> {
    /// Hold `item`, sent at `now`, for `delay` ms (or until the message
    /// before it goes, if that is later).
    pub fn push(&mut self, now: u64, delay: u64, item: T) {
        self.last = self.last.max(now.saturating_add(delay));
        self.queue.push_back((self.last, item));
    }

    /// The oldest message whose time has come at `now`, if any.
    pub fn pop_due(&mut self, now: u64) -> Option<T> {
        if self.queue.front()?.0 <= now { self.queue.pop_front().map(|(_, t)| t) } else { None }
    }

    /// When the oldest message may go out (None: nothing held).
    pub fn next_due(&self) -> Option<u64> {
        self.queue.front().map(|&(due, _)| due)
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays_stay_in_order_and_in_range() {
        let lag = Lag { ms: 50, jitter: 20, seed: 7 };
        let mut rng = lag.rng(1);
        let mut held = Delayed::default();
        for i in 0..100u64 {
            let d = rng.delay();
            assert!((30..=70).contains(&d), "{d}");
            held.push(i, d, i);
        }
        let mut out = vec![];
        while let Some(t) = held.next_due() {
            out.push(held.pop_due(t).unwrap());
        }
        assert_eq!(out, (0..100).collect::<Vec<_>>());
        assert_eq!(Lag { ms: 99_999, jitter: 1, seed: 0 }.capped().ms, MAX_LAG_MS);
        assert!(Lag::default().is_off());
    }
}
