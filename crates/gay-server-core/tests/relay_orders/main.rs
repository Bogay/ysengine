//! Every order in which messages, lost connections and restarts can reach the relay
//! (examples/server/relay/main.ys), for a game of two players and a few ticks. Each test walks all
//! the states its `Setup` can get into, and in every one:
//!
//! - both players ran a tick on the same inputs,
//! - no game ended unless somebody was away for too long,
//! - a player who has heard everything knows who is away,
//! - and there is still a way for both to finish, or to hear why they can't (nobody hangs).
//!
//! The relay's rules and the netcode (`Lockstep`, `Rollback`) are the real ones. Two parts are
//! copies, to keep in step by hand: `client.rs` (what the desktop's online loop does) and the host
//! in `world.rs` (crates/gay-server/src/actors.rs).
//!
//! A failure prints the shortest way there, step by step. Before calling it the relay's bug, read
//! the steps: the copies can be wrong too. What no `Setup` allows isn't checked, so a new kind of
//! trouble needs a new one. docs/multiplayer.md has the rules of rejoining.

mod client;
mod search;
mod world;

use search::{Found, search};

/// What may happen in a game, and how much of it.
#[derive(Clone, Copy)]
pub struct Setup {
    /// Ticks each player runs.
    pub ticks: u64,
    /// Ticks of input delay.
    pub delay: u64,
    /// Connections lost, by either side, while the engines go on.
    pub cuts: u8,
    /// Engines killed. They start again, unless `quitters`.
    pub kills: u8,
    /// A killed engine may stay away for good.
    pub quitters: bool,
    /// Inputs that overtake the WebSocket in a WebTransport datagram.
    pub datagrams: u8,
    /// The rollback window; None plays by lockstep.
    pub rollback: Option<u64>,
    pub open_seats: bool,
    /// Entries the relay's log takes before it is dropped.
    pub log_cap: usize,
    /// Try each tick both at once and later, not only as soon as its inputs are there.
    pub slow_ticks: bool,
    /// An engine from before PR 1374: once restarted, it makes inputs again that the log has.
    pub forgets_resume: bool,
}

const QUIET: Setup = Setup {
    ticks: 3,
    delay: 1,
    cuts: 0,
    kills: 0,
    quitters: false,
    datagrams: 0,
    rollback: None,
    open_seats: false,
    log_cap: usize::MAX,
    slow_ticks: false,
    forgets_resume: false,
};

fn holds(setup: Setup) {
    let found = search(setup);
    println!("{found}");
    assert!(matches!(found, Found::Nothing { finished: 1.., .. }), "{found}");
}

#[test]
fn a_lost_connection() {
    holds(Setup { cuts: 1, slow_ticks: true, ..QUIET });
}

#[test]
fn a_restarted_engine() {
    holds(Setup { kills: 1, slow_ticks: true, ..QUIET });
}

#[test]
fn a_lost_connection_in_an_open_room() {
    holds(Setup { cuts: 1, open_seats: true, ..QUIET });
}

/// Finds a player who forgets who is away when the log that follows has their `joined` (PR 1531).
#[test]
fn two_lost_connections_in_an_open_room() {
    holds(Setup { ticks: 2, cuts: 2, open_seats: true, ..QUIET });
}

#[test]
fn a_restarted_engine_in_an_open_room() {
    holds(Setup { kills: 1, open_seats: true, ..QUIET });
}

#[test]
fn a_lost_connection_by_rollback() {
    holds(Setup { cuts: 1, rollback: Some(2), ..QUIET });
}

#[test]
fn a_restarted_engine_by_rollback() {
    holds(Setup { kills: 1, rollback: Some(2), ..QUIET });
}

/// Finds a player who waits for ever for a log that is gone (PR 1375).
#[test]
fn two_lost_connections_and_a_dropped_log() {
    holds(Setup { cuts: 2, log_cap: 2, ..QUIET });
}

/// Finds a seat held for a player who never comes back (PR 1377).
#[test]
fn a_lost_connection_and_a_player_who_quits() {
    holds(Setup { ticks: 2, cuts: 1, kills: 1, quitters: true, ..QUIET });
}

/// Finds a hole that a lost datagram left in the log (PR 1374).
#[test]
fn a_restarted_engine_and_a_datagram() {
    holds(Setup { kills: 1, datagrams: 1, ..QUIET });
}

/// The search does find a bug: two engines that ran a tick on different inputs.
#[test]
fn an_engine_that_makes_its_inputs_again_is_caught() {
    let found = search(Setup { kills: 1, forgets_resume: true, ..QUIET });
    assert!(matches!(&found, Found::Broken { why, .. } if why.starts_with("tick 1:")), "{found}");
}
