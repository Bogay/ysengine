//! Online play: the connection, lockstep and rollback sync, desync reports.

use super::*;

/// An online game in progress (`run --net`).
pub(crate) struct NetPlay {
    pub(crate) client: net::Client,
    pub(crate) sync: Sync,
    /// Why the game cannot go on (a player left, the relay went away).
    pub(crate) gone: Option<String>,
    /// When the game started waiting for someone's input, to say so.
    pub(crate) stalled: Option<Instant>,
    /// State hashes, ours and the others', compared as they meet.
    pub(crate) check: net::DesyncCheck,
    /// Our state hashes waiting to go out together.
    pub(crate) hashes: net::HashBatch,
    /// What to say once the check found a mismatch.
    pub(crate) desync: Option<String>,
    /// The room, when the game came here from the lobby (it goes back
    /// there when the game ends).
    pub(crate) room: Option<String>,
    /// When `gone` was set.
    pub(crate) gone_at: Option<Instant>,
    /// The room's URL and the game's title, to come back after a drop.
    pub(crate) url: String,
    pub(crate) title: String,
    /// Our seat's rejoin secret (None from a relay that has no rejoining).
    pub(crate) secret: Option<String>,
    /// Where the secret is kept on disk (`--net` games), so starting the
    /// engine again with the same URL takes the seat back.
    pub(crate) secrets: Option<net::Secrets>,
    /// Our recent inputs, to send again over a new connection whatever the
    /// old one lost.
    pub(crate) sent: VecDeque<(u64, Value)>,
    /// After rejoining: the first tick of ours the relay did not have.
    /// Until our input is due for it, the game replays the relay's log
    /// as fast as it can, without sound.
    pub(crate) catch_up: u64,
    /// Players the relay says dropped out, and since when.
    pub(crate) away: std::collections::BTreeMap<usize, Instant>,
    /// While we are getting our own seat back over a new connection: since
    /// when, and when to try again.
    pub(crate) reconnect: Option<(Instant, Instant)>,
    /// After rejoining, the desync check confirmed we match the others.
    pub(crate) confirmed: bool,
    /// GAY_NET_SYNC_LOG=1: print each tick whose state hash matched the
    /// others' (scripts/net-physics.sh reads it); the last one printed.
    pub(crate) sync_log: Option<Option<u64>>,
    /// The room has open seats (#485): players come and go while it plays.
    pub(crate) open: bool,
    /// We only watch (`run --net URL --watch`): no seat, no input, nothing
    /// sent, and the game runs only ticks every player's input is in for.
    pub(crate) watching: bool,
}

impl Drop for NetPlay {
    /// Quitting an open room's game is leaving it: the relay frees the seat
    /// at once, and the others play on without waiting for us to come
    /// back. (In a room with fixed seats the seat is held, so a closed
    /// window or tab can come back to the match.)
    fn drop(&mut self) {
        if self.open && self.gone.is_none() && !self.watching {
            // The engine may be about to exit: see the message out.
            let client = std::mem::replace(&mut self.client, net::Client::gone());
            client.finish(json!({"type": "leave"}), Duration::from_millis(500));
        }
    }
}

/// How the machines keep in step: lockstep, or rollback for a game that
/// says `netcode: rollback` (src/network/rollplay.rs).
pub(crate) enum Sync {
    Lock(net::Lockstep),
    Roll(Box<rollplay::RollPlay>),
}

impl Sync {
    pub(crate) fn me(&self) -> usize {
        match self {
            Sync::Lock(l) => l.me,
            Sync::Roll(r) => r.r.me,
        }
    }
    pub(crate) fn players(&self) -> usize {
        match self {
            Sync::Lock(l) => l.players,
            Sync::Roll(r) => r.r.players,
        }
    }
    pub(crate) fn delay(&self) -> u64 {
        match self {
            Sync::Lock(l) => l.delay,
            Sync::Roll(r) => r.r.delay,
        }
    }
    /// The next tick to run (for the first time).
    pub(crate) fn next(&self) -> u64 {
        match self {
            Sync::Lock(l) => l.next,
            Sync::Roll(r) => r.r.next,
        }
    }
    pub(crate) fn receive(&mut self, player: usize, tick: u64, input: Value) {
        match self {
            Sync::Lock(l) => l.receive(player, tick, input),
            Sync::Roll(r) => r.receive(player, tick, input),
        }
    }
    /// A `joined` or `left` from the relay (an open room).
    pub(crate) fn change(&mut self, msg: &Value) -> Result<(), String> {
        match self {
            Sync::Lock(l) => l.change(msg),
            Sync::Roll(r) => r.r.change(msg),
        }
    }
    /// The seats as the room's `start` says (open rooms: see net::Roster).
    pub(crate) fn seat(&mut self, start: &Value, resume: Option<u64>) {
        match self {
            Sync::Lock(l) => l.seat(start, resume),
            Sync::Roll(r) => r.r.seat(start, resume),
        }
    }
    pub(crate) fn waiting_for(&self) -> Vec<usize> {
        match self {
            Sync::Lock(l) => l.waiting_for(),
            Sync::Roll(r) => r.r.waiting_for(),
        }
    }
    /// The next tick can run on real inputs only (after a player left, or
    /// while catching up, nothing runs on a guess).
    pub(crate) fn ready(&self) -> bool {
        match self {
            Sync::Lock(l) => l.ready(),
            Sync::Roll(r) => r.r.next < r.r.confirmed(),
        }
    }
    pub(crate) fn rollback(&self) -> bool {
        matches!(self, Sync::Roll(_))
    }
    /// The first tick whose inputs we still need from the relay's log after
    /// a drop: rollback has run past ticks it lacks others' inputs for, so
    /// it asks from its confirmed frontier, not `next` (as web/engine.js).
    pub(crate) fn rejoin_from(&self) -> u64 {
        match self {
            Sync::Lock(l) => l.next,
            Sync::Roll(r) => r.r.confirmed(),
        }
    }
}

/// The rollback window of a game whose `config()` says `netcode: rollback`
/// and that can play that way (ysc, real time: plan D2); None for
/// lockstep. `say`: tell the player when the game asks for rollback but
/// plays lockstep.
pub(crate) fn wanted_rollback(game: &Game, say: bool) -> Option<u64> {
    if !game.config.rollback {
        return None;
    }
    let why = if game.config.tick_rate == 0 {
        "a turn-based game has nothing to predict"
    } else {
        return Some(game.config.rollback_window.unwrap_or(net::ROLLBACK_WINDOW));
    };
    if say {
        gay_formats::note_out!("[net] netcode: rollback, but {why}: playing lockstep");
    }
    None
}

/// How the room plays: what the game wants, if the room's `start` agrees.
/// A relay from before rollback says nothing, so every player there plays
/// lockstep.
pub(crate) fn rollback_mode(game: &Game, start: &Value) -> Option<u64> {
    match (wanted_rollback(game, false), net::starts_rollback(start)) {
        (Some(w), true) => Some(w),
        (Some(_), false) => {
            gay_formats::note_out!("[net] the relay does not know rollback: playing lockstep");
            None
        }
        (None, true) => {
            gay_formats::note!("[net] the room plays by rollback, which this game can't here: playing lockstep (expect a desync)");
            None
        }
        (None, false) => None,
    }
}

/// How many of our own inputs to keep for sending again (10 s at 60 ticks/s).
pub(crate) const SENT_KEPT: usize = 600;
/// How long to keep trying to get back to the relay after a drop.
pub(crate) const RECONNECT_FOR: Duration = Duration::from_secs(60);
/// How long after dialling to dial again when that failed.
const REDIAL_AFTER: Duration = Duration::from_secs(1);
/// How long a dial may take to give us our seat back: a slow line needs
/// seconds for the handshakes, so an attempt under way is left alone.
const DIAL_FOR: Duration = Duration::from_secs(10);

/// Whether to dial the relay now. `dialled`: how long ago we last did, if we
/// are reconnecting; `closed`: the connection (or that dial) has failed.
pub(crate) fn dial_now(dialled: Option<Duration>, closed: bool) -> bool {
    match dialled {
        None => closed,
        Some(t) => t >= if closed { REDIAL_AFTER } else { DIAL_FOR },
    }
}

impl NetPlay {
    /// `rollback`: the window of a game that plays by rollback, when the
    /// room's `start` agrees (`rollback_mode`); None for lockstep.
    pub(crate) fn new(j: net::Joined, url: String, title: String, room: Option<String>, secrets: Option<net::Secrets>, rollback: Option<u64>) -> NetPlay {
        let players = j.start.get("players").and_then(Value::as_u64).unwrap_or(2) as usize;
        let delay = j.start.get("delay").and_then(Value::as_u64).unwrap_or(net::DEFAULT_DELAY);
        let neutral = gay_core::input::neutral();
        let secret = j.secret();
        if let (Some(s), Some(store)) = (&secret, &secrets) {
            store.keep(j.me, s);
        }
        let mut sync = match rollback {
            Some(window) => Sync::Roll(Box::new(rollplay::RollPlay::new(net::Rollback::new(j.me, players, delay, window, &neutral)))),
            None => Sync::Lock(net::Lockstep::new(j.me, players, delay, &neutral)),
        };
        sync.seat(&j.start, j.resume().filter(|_| !j.watching()));
        NetPlay {
            open: j.start.get("seats").and_then(Value::as_str) == Some("open"),
            watching: j.watching(),
            sync,
            gone: None,
            stalled: None,
            check: net::DesyncCheck::default(),
            hashes: net::HashBatch::default(),
            desync: None,
            room,
            gone_at: None,
            url,
            title,
            secret,
            secrets,
            sent: VecDeque::new(),
            catch_up: j.resume().unwrap_or(0),
            away: Default::default(),
            reconnect: None,
            confirmed: false,
            sync_log: std::env::var_os("GAY_NET_SYNC_LOG").map(|_| None),
            client: j.client,
        }
    }

    /// Replaying the relay's log after rejoining: our next input is one
    /// the log already had.
    pub(crate) fn catching_up(&self) -> bool {
        self.sync.next() + self.sync.delay() < self.catch_up
    }

    /// The game cannot go on: say why, and forget our seat.
    pub(crate) fn end(&mut self, why: String) {
        if self.gone.is_none() {
            if let Some(s) = &self.secrets {
                s.forget(self.sync.me());
            }
            self.gone = Some(why);
        }
    }

    /// Get our seat back over a new connection (the old one dropped); a
    /// spectator asks for the log from where they are.
    pub(crate) fn reconnect(&mut self) {
        let hello = match &self.secret {
            _ if self.watching => net::watch_hello(&self.url, &self.title, self.sync.rejoin_from(), self.sync.rollback(), &Default::default()),
            Some(secret) => net::rejoin_hello(&self.url, &self.title, secret, self.sync.rejoin_from(), self.sync.rollback()),
            None => return,
        };
        let now = Instant::now();
        let since = self.reconnect.map_or(now, |r| r.0);
        if now - since > RECONNECT_FOR {
            self.end("lost the relay".into());
            return;
        }
        if since == now {
            gay_formats::note_out!("[net] lost the relay; reconnecting");
        }
        self.reconnect = Some((since, now));
        self.client = net::Client::open(&self.url);
        self.client.send(hello);
    }

    /// Back in our seat over the new connection: send again the inputs the
    /// relay never got. Who is away we hear anew, after the welcome.
    pub(crate) fn reconnected(&mut self, welcome: &gay_formats::wire::Welcome) {
        let resume = welcome.resume.unwrap_or(0);
        self.away.clear();
        if let Some((since, _)) = self.reconnect.take() {
            gay_formats::note_out!("[net] back in the room after {:.1} s", since.elapsed().as_secs_f64());
        }
        for (tick, input) in self.sent.iter().filter(|(t, _)| *t >= resume) {
            self.client.send(json!({"type": "input", "tick": tick, "input": input}));
        }
    }

    /// Send the desync check's hashes or state (a spectator keeps them).
    pub(crate) fn send_check(&self, msg: Value) {
        if self.reconnect.is_none() && !self.watching {
            self.client.send(msg);
        }
    }

    /// Send our input for a tick (kept, in case the connection drops).
    pub(crate) fn send_input(&mut self, tick: u64, input: Value) {
        if self.reconnect.is_none() {
            self.client.send(json!({"type": "input", "tick": tick, "input": input}));
        }
        self.sent.push_back((tick, input));
        if self.sent.len() > SENT_KEPT {
            self.sent.pop_front();
        }
    }

    /// What to show over the game, if anything.
    pub(crate) fn problem(&self) -> Option<String> {
        if let Some(g) = &self.gone {
            return Some(format!("[net] {g}"));
        }
        if let Some(d) = &self.desync {
            return Some(format!("[net] {d}"));
        }
        if let Some((since, _)) = self.reconnect {
            return Some(format!("[net] lost the relay; reconnecting ({:.0} s)", since.elapsed().as_secs_f64()));
        }
        let waiting = self.stalled.filter(|t| t.elapsed() > Duration::from_millis(500));
        let who = if waiting.is_some() { self.sync.waiting_for() } else { vec![] };
        // Before "catching up": the log may end at a tick a player who is away never sent.
        if let Some(t) = who.iter().filter_map(|p| self.away.get(p)).min() {
            let names: Vec<String> = who.iter().filter(|p| self.away.contains_key(p)).map(|p| (p + 1).to_string()).collect();
            return Some(format!(
                "[net] waiting for player {} to come back ({:.0} s)",
                names.join(", "),
                t.elapsed().as_secs_f64()
            ));
        }
        if self.catching_up() {
            return Some(format!("[net] catching up: tick {} of {}", self.sync.next(), self.catch_up));
        }
        let waiting = waiting?;
        let who: Vec<String> = who.iter().map(|p| (p + 1).to_string()).collect();
        Some(format!("[net] waiting for player {} ({:.0} s)", who.join(", "), waiting.elapsed().as_secs_f64()))
    }
}

/// Where a desync dump goes: `desync-tick120-player1.json` in the current
/// directory.
pub(crate) fn desync_file(tick: u64, player: usize) -> String {
    format!("desync-tick{tick}-player{}.json", player + 1)
}

/// The hashes disagree: say so, save our state as it was at that tick, and
/// send it to the others so they can save it and show where the two differ.
pub(crate) fn desync_found(np: &mut NetPlay, game: &Game, d: net::Desync) {
    let me = np.sync.me();
    let state = game.hashed_state(d.tick);
    let file = desync_file(d.tick, me);
    let saved = std::fs::write(&file, serde_json::to_string_pretty(&state).unwrap_or_default());
    gay_formats::note!("[net] {d}: hash {} here, {} there", d.mine, d.theirs);
    match saved {
        Ok(()) => gay_formats::note!("[net] this machine's state at tick {} is in {file}", d.tick),
        Err(e) => gay_formats::note!("[net] could not save {file}: {e}"),
    }
    np.desync = Some(format!("{d}; states saved as desync-tick{}-player*.json", d.tick));
    // Our hashes still waiting go first, so the others find it too.
    if let Some(msg) = np.hashes.flush() {
        np.send_check(msg);
    }
    let msg = json!({"type": "state", "tick": d.tick, "state": state});
    if net::encode(&msg).len() <= net::MAX_STATE_BYTES {
        np.send_check(msg);
    } else if !np.watching {
        gay_formats::note!("[net] the state is too big to send to the other players");
    }
}

/// Another player's state, sent when the hashes disagreed: save it next to
/// ours and print where they differ.
pub(crate) fn their_state(game: &Game, player: usize, tick: u64, theirs: &Value) {
    let file = desync_file(tick, player);
    if let Err(e) = std::fs::write(&file, serde_json::to_string_pretty(theirs).unwrap_or_default()) {
        gay_formats::note!("[net] could not save {file}: {e}");
        return;
    }
    gay_formats::note!("[net] player {}'s state at tick {tick} is in {file}", player + 1);
    let mine = game.hashed_state(tick);
    if mine.is_null() {
        return;
    }
    let diff = net::state_diff(&mine, theirs, 10);
    if diff.is_empty() {
        gay_formats::note!("[net] the states look the same in JSON: they differ in number types (2 here, 2.0 there) or in something JSON cannot show");
    }
    for line in diff {
        eprintln!("[net]   {line} (here vs player {})", player + 1);
    }
}

//------------------------------------------------------------------ window

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dial_under_way_is_left_alone() {
        let secs = |s: f64| Some(Duration::from_secs_f64(s));
        assert!(dial_now(None, true) && !dial_now(None, false));
        // Failed: again a second after it started.
        assert!(!dial_now(secs(0.3), true) && dial_now(secs(1.0), true));
        // Still at its handshakes: not cut off, until it takes far too long.
        assert!(!dial_now(secs(1.0), false) && !dial_now(secs(6.0), false) && dial_now(secs(10.0), false));
    }

    /// A player who was away when our connection dropped may be back by now:
    /// the relay says after the welcome who still is.
    #[test]
    fn back_in_our_seat_nobody_is_away_until_the_relay_says_so() {
        let j = net::Joined {
            client: net::Client::open("ws://127.0.0.1:1/r"),
            start: json!({"seed": 1, "players": 2, "delay": 2}),
            me: 0,
            welcome: json!({"type": "welcome", "player": 0, "players": 2, "rejoin": "s"}),
        };
        let mut np = NetPlay::new(j, "ws://127.0.0.1:1/r".into(), "G".into(), None, None, None);
        np.away.insert(1, Instant::now());
        let Ok(gay_formats::wire::Message::Welcome(w)) = gay_formats::wire::parse(&json!({"type": "welcome", "player": 0, "players": 2, "rejoined": true, "resume": 2})) else {
            panic!("a welcome")
        };
        np.reconnected(&w);
        assert!(np.away.is_empty());
    }
}
