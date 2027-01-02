//! The client side of the multiplayer protocol, with no networking: the
//! messages a client builds and reads, `Lockstep` and `Rollback` (which
//! inputs are here and which tick may run), the desync check, rejoin
//! secrets, the lobby's room names and the WebTransport datagrams' packing.
//! It is pure bookkeeping, so it is tested without a network, and the
//! browser compiles this same file into its wasm module (web/engine, used
//! by web/net.js), so a desktop and a browser player follow one
//! implementation. The sockets are crates/gay/src/network/net.rs's on the desktop (which
//! re-exports all of this as `net::...`) and the browser's own in web/net.js.
//!
//! The messages are listed at the top of crates/gay/src/network/net.rs; the wire format is
//! crates/gay-formats/src/wire.rs.

// The numbers here come from other players: plain `+`, `-` and `*` would panic or wrap on them.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::wire::{self, canon, encode, room_of_path, Message, VERSION};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Turn-based games (tick-rate 0) exchange input at this rate, and update
/// only on the network ticks where some player pressed something.
pub const TURN_RATE: u32 = 20;

//------------------------------------------------------------------ messages

/// The room named by a relay URL's path: `ws://host:7878/pong-1` is `pong-1`
/// (`lobby` when there is no path).
pub fn room_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    room_of_path(rest.split_once('/').map_or("", |(_, p)| p))
}

/// The `token` query parameter of a relay URL (`ws://host/room?token=X`),
/// sent in `hello` for relays started with `--token`.
pub fn token_of(url: &str) -> Option<String> {
    let query = url.split_once('?')?.1.split('#').next()?;
    query.split('&').find_map(|kv| kv.strip_prefix("token=")).map(str::to_string)
}

/// The `login` query parameter of a relay URL (`ws://host/room?login=JWT`):
/// the login token for relays with accounts. Without one, the desktop
/// takes `GAY_LOGIN` (`net::env_login`) and the browser its page's `?login=`.
pub fn login_param(url: &str) -> Option<String> {
    let query = url.split_once('?').and_then(|(_, q)| q.split('#').next())?;
    query.split('&').find_map(|kv| kv.strip_prefix("login=")).filter(|t| !t.is_empty()).map(str::to_string)
}

/// What init sees as env.net: `{"me" n "players" n}`, plus `accounts` (`[{"id" "name"} ...]` by
/// player number) when the relay has accounts, and `meta` (`[{...} ...]` by player number,
/// untrusted) when a player sent one. The same on every machine, key order too (`canon`).
///
/// A spectator's `me` is past the last seat: their env.net has no `me`
/// (so `net-me` reads 0, and views show player 0's side) and says
/// `watching: true`.
pub fn net_env(me: usize, players: usize, start: &Value) -> Value {
    let mut env = if me < players { json!({"me": me, "players": players}) } else { json!({"watching": true, "players": players}) };
    let start = wire::Start::of(start);
    let open = start.is_open();
    if let Some(a) = start.accounts {
        crate::set(&mut env, "accounts", json!(a));
    }
    if let Some(m) = start.meta {
        crate::set(&mut env, "meta", json!(m));
    }
    // An open room (#485): `players` is how many seats it may have, and
    // `seated` who sat when it started.
    if open {
        crate::set(&mut env, "seats", json!("open"));
        crate::set(&mut env, "seated", json!(start.seated));
    }
    canon(env)
}

/// Did player `p` send their input for the tick of `slot`?
fn has(slot: &[Option<Value>], p: usize) -> bool {
    slot.get(p).is_some_and(Option::is_some)
}

/// A hello with what the player says about themselves (`wire::check_meta`;
/// nothing when it is empty, as before meta).
pub fn with_meta(mut hello: Value, meta: &serde_json::Map<String, Value>) -> Value {
    if !meta.is_empty() {
        crate::set(&mut hello, "meta", Value::Object(meta.clone()));
    }
    hello
}

/// One player's input as it travels: the input map without `dt` and `tick`,
/// which the merged input carries once for everybody.
pub fn player_input(mut input: Value) -> Value {
    if let Value::Object(m) = &mut input {
        m.remove("dt");
        m.remove("tick");
        m.remove("music"); // each machine's own audio: not shared
        m.remove("audio");
        m.remove("press-times"); // on this machine's clock, and the tick runs later elsewhere
        m.remove("preedit"); // each machine's own IME: only what it commits (text) is shared
    }
    canon(input)
}

/// What a turn-based game updates on, in one player's input map (the same
/// rule as `Input::has_edge`).
pub fn has_edge(p: &Value) -> bool {
    let nonempty = |k: &str| p.get(k).and_then(Value::as_object).is_some_and(|m| !m.is_empty());
    nonempty("pressed")
        || nonempty("repeated")
        || p.get("text").and_then(Value::as_str).is_some_and(|t| !t.is_empty())
        || p.get("pads").and_then(Value::as_array).is_some_and(|ps| {
            ps.iter().any(|pad| pad.get("pressed").and_then(Value::as_object).is_some_and(|m| !m.is_empty()))
        })
        || touch_edge(p)
}

/// A touch went down or came up, in an input map's `touches`.
pub fn touch_edge(p: &Value) -> bool {
    let on = |t: &Value, k: &str| t.get(k) == Some(&Value::Bool(true));
    p.get("touches").and_then(Value::as_array).is_some_and(|ts| ts.iter().any(|t| on(t, "pressed") || on(t, "released")))
}

//------------------------------------------------------------------- desync

/// How often (in network ticks) the players compare state hashes: once a
/// second at 60 ticks/s.
pub const HASH_EVERY: u64 = 60;
/// How many hashes (and hashed states) to keep while the others' arrive.
pub const HASHES_KEPT: u64 = 10;
/// A `state` message bigger than this is not sent (the Cloudflare relay
/// takes messages up to 1 MiB).
pub const MAX_STATE_BYTES: usize = 512 * 1024;

/// Two machines that disagree: their states after `tick` hash differently.
#[derive(Debug, Clone, PartialEq)]
pub struct Desync {
    pub tick: u64,
    pub player: usize,
    pub mine: i64,
    pub theirs: i64,
}

impl std::fmt::Display for Desync {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "out of sync with player {} since tick {} or earlier", self.player.saturating_add(1), self.tick)
    }
}

/// The desync check: our state hashes and the others', compared as they
/// meet. Pure bookkeeping, so it is tested without a network.
#[derive(Default)]
pub struct DesyncCheck {
    mine: BTreeMap<u64, i64>,
    theirs: BTreeMap<u64, Vec<(usize, i64)>>,
    /// The first mismatch; later ones are not reported again.
    pub found: Option<Desync>,
    /// The last tick whose hash matched another player's.
    pub matched: Option<u64>,
}

impl DesyncCheck {
    /// Whether to hash after running up to network tick `next` (exclusive).
    pub fn due(next: u64) -> bool {
        Self::due_every(next, HASH_EVERY)
    }

    /// Whether to hash at `next` when hashing every `every` ticks.
    pub fn due_every(next: u64, every: u64) -> bool {
        every > 0 && next > 0 && next.is_multiple_of(every)
    }

    /// The hashed tick to forget when `tick` is hashed.
    pub fn forget(tick: u64) -> Option<u64> {
        tick.checked_sub(HASH_EVERY * HASHES_KEPT)
    }

    /// Our hash for `tick`. Returns the mismatch if this finds the first one.
    pub fn mine(&mut self, tick: u64, hash: i64) -> Option<Desync> {
        self.mine.insert(tick, hash);
        if let Some(old) = Self::forget(tick) {
            self.mine = self.mine.split_off(&old.saturating_add(1));
            self.theirs = self.theirs.split_off(&old.saturating_add(1));
        }
        let theirs = self.theirs.get(&tick).cloned().unwrap_or_default();
        theirs.into_iter().find_map(|(p, h)| self.compare(tick, p, h))
    }

    /// Another player's hash for `tick`.
    pub fn theirs(&mut self, player: usize, tick: u64, hash: i64) -> Option<Desync> {
        if self.mine.contains_key(&tick) {
            return self.compare(tick, player, hash);
        }
        // Not hashed here yet (they are ahead), or long gone (too old).
        if self.mine.keys().next().is_none_or(|&first| tick > first) {
            self.theirs.entry(tick).or_default().push((player, hash));
        }
        None
    }

    fn compare(&mut self, tick: u64, player: usize, theirs: i64) -> Option<Desync> {
        let mine = *self.mine.get(&tick)?;
        if mine == theirs {
            self.matched = self.matched.max(Some(tick));
        }
        if mine == theirs || self.found.is_some() {
            return None;
        }
        self.found = Some(Desync { tick, player, mine, theirs });
        self.found.clone()
    }
}

/// On ysc the state is hashed after every network tick, but the hashes go
/// out this many at a time, in one `hash` message: a message per tick would
/// double what the relay carries (the inputs are one per tick already). A
/// desync is still pinned to its tick, and found at most this many ticks
/// later (a sixth of a second at 60 ticks/s).
pub const HASH_BATCH: usize = 10;

/// Our hashes waiting to go out together. The message is a plain `hash` for
/// the newest tick, so clients from before batches still compare that one;
/// `earlier` holds the ones before it, oldest first, `every` ticks apart:
///
/// ```yaml
/// type: hash
/// tick: 120
/// hash: 2113240371
/// every: 1
/// earlier: [-81630917, 1180934411, ...]   # ticks 111 to 119
/// ```
#[derive(Default)]
pub struct HashBatch {
    pending: Vec<(u64, i64)>,
    every: u64,
}

impl HashBatch {
    /// Our hash for `tick`, hashed every `every` ticks and sent `batch` at a
    /// time. Returns the messages to send now: the batch once it is full,
    /// and the one before when `tick` does not follow on from it.
    pub fn push(&mut self, tick: u64, hash: i64, every: u64, batch: usize) -> Vec<Value> {
        let mut out = vec![];
        let follows = self.pending.last().is_none_or(|&(t, _)| t.checked_add(every) == Some(tick) && every == self.every);
        if !follows {
            out.extend(self.flush());
        }
        self.every = every;
        self.pending.push((tick, hash));
        if self.pending.len() >= batch.max(1) {
            out.extend(self.flush());
        }
        out
    }

    /// The message for the hashes still waiting, if any.
    pub fn flush(&mut self) -> Option<Value> {
        let (&(tick, hash), earlier) = self.pending.split_last()?;
        let earlier: Vec<i64> = earlier.iter().map(|&(_, h)| h).collect();
        let every = (!earlier.is_empty()).then_some(self.every);
        let msg = wire::write("hash", &wire::Hash { player: None, tick, hash, every, earlier, ack: None });
        self.pending.clear();
        msg
    }
}

/// The (tick, hash) pairs in a `hash` message, oldest first: the newest one
/// and, from a batch, the `earlier` ones.
pub fn hashes_in(m: &Value) -> Vec<(u64, i64)> {
    let Ok(wire::Hash { tick, hash, every, earlier, .. }) = crate::serde_read::read("relay", "hash", m) else { return vec![] };
    let every = every.unwrap_or(0);
    // `every` is the sender's word: a span that doesn't fit before `tick` is nonsense.
    let first = every.checked_mul(earlier.len() as u64).and_then(|span| tick.checked_sub(span));
    let Some(first) = first.filter(|_| every > 0) else { return vec![(tick, hash)] };
    (0u64..).zip(earlier).map(|(i, h)| (first.saturating_add(i.saturating_mul(every)), h)).chain([(tick, hash)]).collect()
}

/// Where two states differ, as paths like `ball.x: 1.5 vs 1.5000000000000002`,
/// at most `max` of them, to say what drifted.
pub fn state_diff(a: &Value, b: &Value, max: usize) -> Vec<String> {
    fn walk(a: &Value, b: &Value, path: &str, out: &mut Vec<String>, max: usize) {
        if out.len() >= max {
            return;
        }
        let at = |k: &str| if path.is_empty() { k.to_string() } else { format!("{path}.{k}") };
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                let keys: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
                for k in keys {
                    match (x.get(k), y.get(k)) {
                        (Some(p), Some(q)) => walk(p, q, &at(k), out, max),
                        (p, q) => out.push(format!("{}: {} vs {}", at(k), show(p), show(q))),
                    }
                    if out.len() >= max {
                        return;
                    }
                }
            }
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                for (i, (p, q)) in x.iter().zip(y).enumerate() {
                    walk(p, q, &at(&i.to_string()), out, max);
                }
            }
            _ if a == b => {}
            // A browser cannot tell 2 from 2.0 in JSON, so neither can this.
            (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => {}
            _ => out.push(format!("{}: {} vs {}", if path.is_empty() { "(the state)" } else { path }, short(a), short(b))),
        }
    }
    fn short(v: &Value) -> String {
        let s = v.to_string();
        if s.len() > 60 { format!("{}...", s.split_at(s.floor_char_boundary(57)).0) } else { s }
    }
    fn show(v: Option<&Value>) -> String {
        v.map_or("(missing)".into(), short)
    }
    let mut out = Vec::new();
    walk(a, b, "", &mut out, max);
    out
}

//-------------------------------------------------------------------- roster

/// Who sits in which seat on each tick. In a room with fixed seats that is
/// everyone, always. In an open room (#485) players come and go: the relay
/// says so with a `joined` or `left` for a tick (`stamped` in examples/server/relay/main.ys), which
/// no machine has run yet, so every machine runs that tick with the new
/// seats. A seat nobody sits in sends no input, and nobody waits for it;
/// its input in `input.players` is null.
///
/// For that promise to hold, a machine in an open room counts its own
/// input only once the relay sent it back (`echo` in `Lockstep` and
/// `Rollback`), like everyone else's: so no machine runs (or, by
/// rollback, settles) a tick the relay has not seen every input for.
#[derive(Debug, Clone, PartialEq)]
pub struct Roster {
    /// By seat: taken at the start.
    first: Vec<bool>,
    /// The changes by tick, in the order the relay sent them: the seat,
    /// whether it joined, and what `input.joined` says about them.
    changes: BTreeMap<u64, Vec<(usize, bool, Value)>>,
    /// The number (`n`) the next change from the relay has: one heard
    /// again (the log replayed after a rejoin) is skipped.
    next_n: u64,
    /// The first tick our own input is asked for, for a player who came in
    /// or back while the game played (the welcome's `resume`).
    sits: Option<u64>,
}

impl Roster {
    /// Every seat taken, for good: a room with fixed seats.
    pub fn fixed(players: usize) -> Roster {
        Roster { first: vec![true; players], changes: BTreeMap::new(), next_n: 0, sits: None }
    }

    /// The seats of a room as its `start` says: `seated` in an open room,
    /// every one of `players` otherwise.
    pub fn of_start(players: usize, start: &Value) -> Roster {
        let mut r = Roster::fixed(players);
        let start = wire::Start::of(start);
        if start.is_open() {
            r.first = (0..players).map(|p| start.seated.contains(&(p as u64))).collect();
        }
        r
    }

    /// Whether seat `p` is taken on `tick`.
    pub fn here(&self, p: usize, tick: u64) -> bool {
        let mut here = self.first.get(p).copied().unwrap_or(false);
        for (_, cs) in self.changes.range(..=tick) {
            for (q, joined, _) in cs {
                if *q == p {
                    here = *joined;
                }
            }
        }
        here
    }

    /// Whether we (seat `me`) make the input for `tick`. A player who came
    /// back doesn't for the ticks before the welcome's `resume`: the relay
    /// has those, and one sampled now would differ from what the others ran.
    fn ours(&self, me: usize, tick: u64) -> bool {
        self.here(me, tick) && self.sits.is_none_or(|t| tick >= t)
    }

    /// Whether we (seat `me`) owe an input for `tick` but the `joined` that
    /// says so is still on its way in the log. Running on would skip that
    /// input for good, and everyone would wait for it.
    fn seat_unheard(&self, me: usize, tick: u64) -> bool {
        self.sits.is_some_and(|s| tick >= s) && !self.here(me, tick)
    }

    /// The tick seat `p`'s player sat down on, when that is a change still
    /// kept (not yet folded into the seats by `forget_below`) and they are
    /// still here on `tick`. Inputs before it were somebody else's.
    pub fn sat_down(&self, p: usize, tick: u64) -> Option<u64> {
        let mut since = None;
        for (&t, cs) in self.changes.range(..=tick) {
            for (q, joined, _) in cs {
                if *q == p {
                    since = joined.then_some(t);
                }
            }
        }
        since
    }

    /// A `joined` or `left` from the relay: its tick, or None when it is not
    /// one, was heard before, or names no seat this room has.
    pub fn change(&mut self, msg: &Value) -> Option<u64> {
        let (joined, c) = match wire::parse(msg) {
            Ok(Message::Joined(c)) => (true, c),
            Ok(Message::Left(c)) => (false, c),
            _ => return None,
        };
        let (p, tick) = (c.player as usize, c.tick);
        if p >= self.first.len() {
            return None;
        }
        if let Some(n) = c.n {
            if n < self.next_n {
                return None;
            }
            self.next_n = n.saturating_add(1);
        }
        let mut who = json!({"player": p});
        if let Some(meta) = c.meta {
            crate::set(&mut who, "meta", Value::Object(meta));
        }
        if let Some(account) = c.account {
            crate::set(&mut who, "account", Value::Object(account));
        }
        self.changes.entry(tick).or_default().push((p, joined, who));
        Some(tick)
    }

    /// What `update` hears of the changes on `tick`: `joined`, the players
    /// who sat down (`{"player" p}`, with their `meta` and `account` when
    /// they have them), and `left`, the ones who stood up (`{"player" p}`).
    pub fn changes_at(&self, tick: u64) -> Option<Value> {
        let cs = self.changes.get(&tick)?;
        let pick = |j: bool| cs.iter().filter(|c| c.1 == j).map(|c| c.2.clone()).collect::<Vec<_>>();
        let mut out = serde_json::Map::new();
        for (k, v) in [("joined", pick(true)), ("left", pick(false))] {
            if !v.is_empty() {
                out.insert(k.into(), Value::Array(v));
            }
        }
        Some(canon(Value::Object(out)))
    }

    /// Fold the changes before `tick` into the seats (they ran, settled).
    pub fn forget_below(&mut self, tick: u64) {
        while let Some((&t, _)) = self.changes.first_key_value() {
            if t >= tick {
                break;
            }
            for (p, joined, _) in self.changes.remove(&t).unwrap_or_default() {
                if let Some(first) = self.first.get_mut(p) {
                    *first = joined;
                }
            }
        }
    }
}

/// An online update's input with what changed in the seats on its tick
/// (`Roster::changes_at`): `joined` and `left`, when anybody did.
pub fn with_changes(mut input: Value, changes: Option<Value>) -> Value {
    if let (Value::Object(m), Some(Value::Object(c))) = (&mut input, changes) {
        m.extend(c);
    }
    input
}

//------------------------------------------------------------------ lockstep

/// Which inputs have arrived and which tick may run next. Pure bookkeeping,
/// so it is tested without a network.
pub struct Lockstep {
    pub me: usize,
    pub players: usize,
    pub delay: u64,
    /// The next network tick to run.
    pub next: u64,
    inputs: BTreeMap<u64, Vec<Option<Value>>>,
    /// Who sits where, by tick (everyone, with fixed seats).
    pub roster: Roster,
    /// An open room: our own input counts once the relay echoes it back
    /// (see `Roster`); until then it waits in `own`.
    pub echo: bool,
    own: BTreeMap<u64, Value>,
}

impl Lockstep {
    /// The first `delay` ticks run on `neutral` (nothing pressed) for
    /// everybody, since nobody's input can be there yet.
    pub fn new(me: usize, players: usize, delay: u64, neutral: &Value) -> Lockstep {
        let mut l = Lockstep { me, players, delay, next: 0, inputs: BTreeMap::new(), roster: Roster::fixed(players), echo: false, own: BTreeMap::new() };
        for t in 0..delay {
            l.inputs.insert(t, vec![Some(neutral.clone()); players]);
        }
        l
    }

    /// Store a player's input for a tick (another player's from the relay,
    /// or our own from `local`). Inputs for ticks already run are dropped.
    pub fn receive(&mut self, player: usize, tick: u64, input: Value) {
        if player >= self.players || tick < self.next {
            return;
        }
        let slot = self.inputs.entry(tick).or_insert_with(|| vec![None; self.players]);
        if let Some(at) = slot.get_mut(player) {
            *at = Some(input);
        }
    }

    /// Take the seats from the room's `start`: an open room's (`Roster`),
    /// where our own input counts once the relay echoes it. `resume`: the
    /// welcome's, for a player who came in or back while the game played.
    pub fn seat(&mut self, start: &Value, resume: Option<u64>) {
        self.roster = Roster { sits: resume, ..Roster::of_start(self.players, start) };
        self.echo = wire::Start::of(start).is_open();
    }

    /// Every seated player's input for the next tick is here.
    pub fn ready(&self) -> bool {
        self.waiting_for().is_empty() && !self.roster.seat_unheard(self.me, self.next.saturating_add(self.delay))
    }

    /// The seated players whose input for the next tick has not arrived.
    pub fn waiting_for(&self) -> Vec<usize> {
        let slot = self.inputs.get(&self.next);
        (0..self.players).filter(|&p| self.roster.here(p, self.next) && slot.is_none_or(|s| !has(s, p))).collect()
    }

    /// A `joined` or `left` from the relay (see `Roster`). Its tick has not
    /// run yet, unless the relay broke its promise: then `Err`.
    pub fn change(&mut self, msg: &Value) -> Result<(), String> {
        match self.roster.change(msg) {
            Some(t) if t < self.next => Err(format!("the relay moved the seats on tick {t}, which already ran here")),
            _ => Ok(()),
        }
    }

    /// What changed in the seats on the next tick (`with_changes`).
    pub fn changes(&self) -> Option<Value> {
        self.roster.changes_at(self.next)
    }

    /// Whether `player`'s input for `tick` is here (ours: or sent, and not
    /// back from the relay yet).
    pub fn has(&self, player: usize, tick: u64) -> bool {
        (player == self.me && self.own.contains_key(&tick))
            || self.inputs.get(&tick).is_some_and(|s| s.get(player).is_some_and(Option::is_some))
    }

    /// Our own input, sampled now: it is for the tick `delay` ahead of the
    /// next one. Returns that tick, to send with it, or None when our input
    /// for it is already here, or is still to come from the relay's log (a
    /// player who rejoined replays their own inputs up to `resume`).
    /// In an open room, we send nothing for a tick our seat is not taken
    /// on (before we joined).
    pub fn local(&mut self, input: Value) -> Option<u64> {
        let tick = self.next.saturating_add(self.delay);
        if self.has(self.me, tick) || !self.roster.ours(self.me, tick) {
            return None;
        }
        if self.echo {
            self.own.insert(tick, input);
        } else {
            self.receive(self.me, tick, input);
        }
        Some(tick)
    }

    /// Take every player's input for the next tick and move on (null for
    /// an empty seat). Call only when `ready()`.
    pub fn take(&mut self) -> Vec<Value> {
        let slot = self.inputs.remove(&self.next).unwrap_or_default();
        let t = self.next;
        self.next = self.next.saturating_add(1);
        self.own.remove(&t);
        let taken: Vec<Value> = (0..self.players)
            .map(|p| if self.roster.here(p, t) { slot.get(p).cloned().flatten().unwrap_or(Value::Null) } else { Value::Null })
            .collect();
        self.roster.forget_below(self.next);
        taken
    }
}

//------------------------------------------------------------------ rollback

/// The input delay of a rollback game (plan D3): 2 ticks, 33 ms at 60/s.
pub const ROLLBACK_DELAY: u64 = 2;
/// How many ticks a rollback game may run on predicted inputs before it
/// stalls as lockstep does (plan D3): 8, 133 ms at 60/s.
pub const ROLLBACK_WINDOW: u64 = 8;
/// How many frame-advantage samples `Rollback::should_skip` averages.
pub const SKIP_SAMPLES: usize = 16;

/// What a player probably does next: their last input with every edge
/// cleared (plan D6). Held keys, buttons, sticks, the pointer and touches
/// that stay down are kept; `pressed`, `released`, `repeated`, typed and
/// pasted text, clicks, the wheel, mouse motion, and touches that begin or
/// end are not, because an edge is exactly what can't be guessed. The
/// result is canonical, like every input on the wire.
pub fn without_edges(input: &Value) -> Value {
    fn set(m: &mut serde_json::Map<String, Value>, keys: &[&str], to: Value) {
        for k in keys {
            if let Some(v) = m.get_mut(*k) {
                *v = to.clone();
            }
        }
    }
    let mut v = input.clone();
    let Value::Object(m) = &mut v else { return canon(v) };
    set(m, &["pressed", "released", "repeated"], json!({}));
    set(m, &["text"], json!(""));
    m.remove("paste");
    if let Some(Value::Object(mouse)) = m.get_mut("mouse") {
        set(mouse, &["pressed", "released"], json!(false));
        set(mouse, &["wheel", "wheel-x", "clicks", "dx", "dy"], json!(0));
    }
    if let Some(Value::Array(pads)) = m.get_mut("pads") {
        for pad in pads.iter_mut().filter_map(Value::as_object_mut) {
            set(pad, &["pressed", "released"], json!({}));
        }
    }
    if let Some(Value::Array(touches)) = m.get_mut("touches") {
        touches.retain(|t| t.get("released") != Some(&Value::Bool(true)));
        for t in touches.iter_mut().filter_map(Value::as_object_mut) {
            set(t, &["pressed"], json!(false));
        }
    }
    canon(v)
}

/// The inputs one tick runs on, by player, and which of them are guesses.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub tick: u64,
    pub inputs: Vec<Value>,
    pub predicted: Vec<bool>,
    /// What changed in the seats on this tick (`with_changes`): read before
    /// `run` settles the tick, which folds its changes into the seats (a
    /// newcomer catching up runs every tick settled, their own sit-down too).
    pub changes: Option<Value>,
}

/// Rollback bookkeeping (GGRS-style): which
/// inputs are real, what each tick ran on, the earliest tick that ran on a
/// wrong guess, and how far ahead of the others we may run. Pure, like
/// `Lockstep`: the caller keeps the snapshots and runs the ticks.
///
/// A frame goes: `receive` what arrived; if `rollback_to()` is `Some(t)`,
/// load the snapshot taken before `t` and `run(u)` every `u` in
/// `t..next` again (quietly); then, unless `should_skip`, when
/// `can_advance()` snapshot, `run(next)`, and send `local`'s tick.
/// Ticks below `settled()` ran on real inputs only and never run again:
/// they are the ones to hash and record. tests/net/rollback-vectors.yaml
/// pins the behaviour (the browser runs this same code, through web/engine).
pub struct Rollback {
    pub me: usize,
    pub players: usize,
    pub delay: u64,
    /// At most this many ticks run ahead of the confirmed frontier.
    pub window: u64,
    /// The next tick to run for the first time.
    pub next: u64,
    /// Ticks below this are settled and forgotten.
    base: u64,
    /// Each player's last real input below `base`: where predictions start.
    last: Vec<Value>,
    /// The input before anybody's first: what a newcomer is guessed to send.
    neutral: Value,
    /// Real inputs by tick, from `base` on.
    inputs: BTreeMap<u64, Vec<Option<Value>>>,
    /// What each tick in `base..next` last ran on.
    ran: BTreeMap<u64, Vec<Value>>,
    /// The latest tick each player's input was for.
    heard: Vec<Option<u64>>,
    /// Recent frame advantages, for `should_skip`.
    samples: std::collections::VecDeque<f64>,
    /// Who sits where, by tick (everyone, with fixed seats).
    pub roster: Roster,
    /// An open room: our own input is real for running ticks, but counts
    /// toward the confirmed frontier only once the relay echoes it back
    /// (see `Roster`); until then it waits in `own`.
    pub echo: bool,
    own: BTreeMap<u64, Value>,
}

impl Rollback {
    /// As `Lockstep::new`, the first `delay` ticks run on `neutral` for
    /// everybody. `window` 0 never guesses, so it plays lockstep.
    pub fn new(me: usize, players: usize, delay: u64, window: u64, neutral: &Value) -> Rollback {
        let mut r = Rollback {
            me,
            players,
            delay,
            window,
            next: 0,
            base: 0,
            last: vec![neutral.clone(); players],
            neutral: neutral.clone(),
            inputs: BTreeMap::new(),
            ran: BTreeMap::new(),
            heard: vec![None; players],
            samples: Default::default(),
            roster: Roster::fixed(players),
            echo: false,
            own: BTreeMap::new(),
        };
        for t in 0..delay {
            r.inputs.insert(t, vec![Some(neutral.clone()); players]);
        }
        r
    }

    /// Store a player's real input for a tick. The first copy wins (an
    /// input may come both as a datagram and on the WebSocket); inputs for
    /// settled ticks are dropped.
    pub fn receive(&mut self, player: usize, tick: u64, input: Value) {
        if player >= self.players || tick < self.base {
            return;
        }
        if let Some(heard) = self.heard.get_mut(player) {
            *heard = Some(heard.map_or(tick, |h| h.max(tick)));
        }
        let slot = self.inputs.entry(tick).or_insert_with(|| vec![None; self.players]);
        if let Some(at) = slot.get_mut(player) {
            at.get_or_insert(input);
        }
        self.forget();
    }

    /// Whether `player`'s real input for `tick` is here.
    pub fn has(&self, player: usize, tick: u64) -> bool {
        self.real(player, tick).is_some()
    }

    fn real(&self, player: usize, tick: u64) -> Option<&Value> {
        let echoed = self.inputs.get(&tick).and_then(|s| s.get(player)?.as_ref());
        echoed.or_else(|| if player == self.me { self.own.get(&tick) } else { None })
    }

    /// Take the seats from the room's `start` (see `Lockstep::seat`).
    pub fn seat(&mut self, start: &Value, resume: Option<u64>) {
        self.roster = Roster { sits: resume, ..Roster::of_start(self.players, start) };
        self.echo = wire::Start::of(start).is_open();
    }

    /// Our own input, sampled now, for the tick `delay` after the next one.
    /// Returns that tick, or None when our input for it is already here or
    /// comes from the relay's log (after a rejoin), as `Lockstep::local`.
    pub fn local(&mut self, input: Value) -> Option<u64> {
        let tick = self.next.saturating_add(self.delay);
        if self.has(self.me, tick) || !self.roster.ours(self.me, tick) {
            return None;
        }
        if self.echo {
            self.own.insert(tick, input);
        } else {
            self.receive(self.me, tick, input);
        }
        Some(tick)
    }

    /// A `joined` or `left` from the relay (see `Roster`). Ticks from its
    /// tick on that ran with the old seats run again (`rollback_to`); a
    /// tick that settled already can't, so that is an `Err` (the relay
    /// promises it never happens).
    pub fn change(&mut self, msg: &Value) -> Result<(), String> {
        match self.roster.change(msg) {
            Some(t) if t < self.base => Err(format!("the relay moved the seats on tick {t}, which already settled here")),
            Some(_) => {
                self.forget();
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// The guess for `player`'s input at `tick`: their latest real input
    /// before it, without edges. In an open room that is only an input sent
    /// since they sat down: until a newcomer's first one arrives, they are
    /// guessed to send the neutral input, not what the seat's previous
    /// player last sent. (A sit-down that settled is folded into `last`, which
    /// then holds the newcomer's own input: a settled tick has every input.)
    pub fn predicted(&self, player: usize, tick: u64) -> Value {
        let since = self.roster.sat_down(player, tick);
        let latest = self.inputs.range(since.unwrap_or(0)..tick).rev().find_map(|(_, s)| s.get(player)?.as_ref());
        without_edges(latest.or(if since.is_some() { None } else { self.last.get(player) }).unwrap_or(&self.neutral))
    }

    /// An empty seat's input is null, and not a guess.
    fn inputs_for(&self, tick: u64) -> (Vec<Value>, Vec<bool>) {
        (0..self.players)
            .map(|p| match self.real(p, tick) {
                _ if !self.roster.here(p, tick) => (Value::Null, false),
                Some(i) => (i.clone(), false),
                None => (self.predicted(p, tick), true),
            })
            .unzip()
    }

    /// The inputs to run `tick` on (`tick <= next`, and not settled), real
    /// or predicted, noted as what that tick ran on. Running `next` moves
    /// `next` on; running an earlier tick is a re-run after `rollback_to`.
    pub fn run(&mut self, tick: u64) -> Step {
        assert!(tick >= self.base && tick <= self.next, "run({tick}) outside {}..={}", self.base, self.next);
        let (inputs, predicted) = self.inputs_for(tick);
        let changes = self.roster.changes_at(tick);
        self.ran.insert(tick, inputs.clone());
        if tick == self.next {
            self.next = self.next.saturating_add(1);
        }
        // In the middle of a re-run, the ticks after this one still run
        // again (their state follows from this one's), even when their
        // inputs were guessed right: they don't settle before that.
        self.forget_below(Some(tick.saturating_add(1)).filter(|t| *t < self.next).unwrap_or(u64::MAX));
        Step { tick, inputs, predicted, changes }
    }

    /// The earliest tick that ran on inputs other than the ones it would
    /// run on now (a guess that turned out wrong, or a guess built from an
    /// input that has since changed): reload the state from before it and
    /// run it and every later tick again.
    pub fn rollback_to(&self) -> Option<u64> {
        self.ran.iter().find(|(t, ran)| self.inputs_for(**t).0 != **ran).map(|(t, _)| *t)
    }

    /// The confirmed frontier: the first tick some player's real input for
    /// is still missing. Every tick below it has every real input.
    pub fn confirmed(&self) -> u64 {
        let complete = |t: u64| self.inputs.get(&t).is_some_and(|s| (0..self.players).all(|p| has(s, p) || !self.roster.here(p, t)));
        (self.base..u64::MAX).find(|&t| !complete(t)).unwrap_or(u64::MAX)
    }

    /// Ticks below this ran on real inputs only and are done with: hash
    /// them, record them, apply their deferred effects, drop their snapshots.
    pub fn settled(&self) -> u64 {
        self.base
    }

    /// The players whose real input for the confirmed frontier is missing
    /// (whom a stalled game waits for).
    pub fn waiting_for(&self) -> Vec<usize> {
        let t = self.confirmed();
        (0..self.players).filter(|&p| self.roster.here(p, t) && !self.has(p, t)).collect()
    }

    /// Whether `next` may run: it is fewer than `window` ticks past the
    /// confirmed frontier. Otherwise the game stalls, as lockstep does.
    pub fn can_advance(&self) -> bool {
        self.next < self.confirmed().saturating_add(self.window) && !self.roster.seat_unheard(self.me, self.next.saturating_add(self.delay))
    }

    /// Frame advantage (GGRS's time sync): call once a frame, with the
    /// round trip in ticks. Each input says its tick, which was the
    /// sender's `next + delay`, half a round trip ago; so the furthest
    /// behind of the others is at about `heard - delay + rtt / 2` now.
    /// When we run more than a tick ahead of that on average over the last
    /// `SKIP_SAMPLES` frames, this says to skip one tick (run nothing this
    /// frame), and starts averaging afresh.
    pub fn should_skip(&mut self, rtt_ticks: f64) -> bool {
        let others: Option<Vec<u64>> =
            (0..self.players).filter(|&p| p != self.me && self.roster.here(p, self.next)).map(|p| self.heard.get(p).copied().flatten()).collect();
        let Some(theirs) = others.and_then(|h| h.into_iter().min()) else { return false };
        let theirs = theirs as f64 - self.delay as f64 + rtt_ticks / 2.0;
        self.samples.push_back(self.next as f64 - theirs);
        if self.samples.len() > SKIP_SAMPLES {
            self.samples.pop_front();
        }
        let ahead = self.samples.len() == SKIP_SAMPLES && self.samples.iter().sum::<f64>() / SKIP_SAMPLES as f64 > 1.0;
        if ahead {
            self.samples.clear();
        }
        ahead
    }

    /// Move `base` up to the first tick that may still change, forgetting
    /// the inputs below it (keeping each player's latest for predictions).
    fn forget(&mut self) {
        self.forget_below(u64::MAX);
    }

    /// `forget`, settling nothing at or past `limit`.
    fn forget_below(&mut self, limit: u64) {
        let settle = self.confirmed().min(self.next).min(self.rollback_to().unwrap_or(u64::MAX)).min(limit);
        while self.base < settle {
            // A confirmed tick has every input.
            for (last, i) in self.last.iter_mut().zip(self.inputs.remove(&self.base).unwrap_or_default()) {
                if let Some(i) = i {
                    *last = i;
                }
            }
            self.ran.remove(&self.base);
            self.own.remove(&self.base);
            self.base = self.base.saturating_add(1);
        }
        self.roster.forget_below(self.base);
    }
}

/// The input `update` gets in an online game: one input per player, in
/// player order, the same on every machine.
/// `dt` goes through `canon` like everything else (a whole dt, such as the
/// 0 of a turn-based game, is an integer in the browser too).
pub fn merged_input(dt: f64, tick: u64, players: Vec<Value>) -> Value {
    canon(json!({"dt": dt, "tick": tick, "players": players}))
}

//------------------------------------------------------------------ relay URLs

/// A relay URL without its query and fragment. The `token` and `login` in a
/// URL's query go to the relay in `hello`, never in the WebSocket request
/// line, where proxies and hosts (Cloudflare's request logs) would see them.
pub fn without_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

/// A relay URL with a room as its path: `ws://host:7878?token=T` with room
/// `pong-1` is `ws://host:7878/pong-1?token=T`. The relay's own path, if it
/// has one, is replaced.
pub fn room_url(relay: &str, room: &str) -> String {
    let (base, query) = match relay.split_once('?') {
        Some((b, q)) => (b, format!("?{q}")),
        None => (relay, String::new()),
    };
    let base = base.split('#').next().unwrap_or(base);
    let (scheme, rest) = base.split_once("://").unwrap_or(("ws", base));
    let host = rest.split('/').next().unwrap_or(rest);
    format!("{scheme}://{host}/{room}{query}")
}

/// A room name as the lobby uses it in a URL path: letters, digits, `-` and
/// `_`, at most 40 of them (anything else becomes `-`).
pub fn clean_room(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .take(40)
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    s.trim_matches('-').to_string()
}

/// What a `hello` or `list` for the relay at `url` carries besides itself:
/// our YS runtime (the relay keeps players on other runtimes out of a
/// room), the relay's `token` from the URL, and our login token: the URL's
/// `login`, or else `login`.
pub fn credentials(mut msg: Value, url: &str, runtime: &str, login: Option<&str>) -> Value {
    crate::set(&mut msg, "runtime", json!(runtime));
    if let Some(t) = token_of(url) {
        crate::set(&mut msg, "token", json!(t));
    }
    if let Some(l) = login_param(url).or_else(|| login.filter(|l| !l.is_empty()).map(str::to_string)) {
        crate::set(&mut msg, "login", json!(l));
    }
    msg
}

/// A `hello` for a room, for the relay at `url` (see `credentials`).
pub fn hello_message(room: &str, game: &str, players: usize, delay: u64, url: &str, runtime: &str, login: Option<&str>) -> Value {
    let msg = json!({"type": "hello", "room": room, "players": players, "delay": delay, "game": game, "version": VERSION});
    credentials(msg, url, runtime, login)
}

/// A hello for a rollback game says so (plan D7); a lockstep game's says
/// nothing, as before rollback.
pub fn with_netcode(mut hello: Value, rollback: bool) -> Value {
    if rollback {
        crate::set(&mut hello, "netcode", json!("rollback"));
    }
    hello
}

/// A hello for a game with open seats (`seats: open` in its `config()`,
/// #485) says so, with the most players it takes (`max-players`); a game
/// with fixed seats says nothing, as before.
pub fn with_seats(mut hello: Value, open: Option<usize>) -> Value {
    if let Some(max) = open {
        crate::set(&mut hello, "seats", json!("open"));
        crate::set(&mut hello, "max", json!(max));
    }
    hello
}

/// What the id of a game's package files is the SHA-256 of
/// (crates/gay-formats/src/package.rs `Lock::id`, which the desktop computes; web/engine.js
/// hashes this for the browser): each package's name and lock hash, one
/// per line, in name order. "" for no packages.
// The browser's (web/engine/src/net.rs); the desktop hashes its Lock.
pub fn packs_text<'a>(packages: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let mut v: Vec<(&str, &str)> = packages.into_iter().collect();
    v.sort();
    v.iter().map(|(n, h)| format!("{n} {h}\n")).collect()
}

/// A hello for a game with packages carries their id (crates/gay-formats/src/package.rs
/// `Lock::id`), so the relay keeps players with other package files out of
/// its room; a game without says nothing, as before.
pub fn with_packs(mut hello: Value, packs: Option<&str>) -> Value {
    if let Some(p) = packs.filter(|p| !p.is_empty()) {
        crate::set(&mut hello, "packs", json!(p));
    }
    hello
}

/// Whether a room's `start` says it plays by rollback.
pub fn starts_rollback(start: &Value) -> bool {
    wire::Start::of(start).netcode.as_deref() == Some("rollback")
}

/// The `hello` that takes our seat back over a new connection, after the
/// old one dropped mid-game. `from` is the first tick we still need inputs
/// for.
pub fn rejoin_message(url: &str, game: &str, secret: &str, from: u64, runtime: &str, login: Option<&str>) -> Value {
    let mut h = hello_message(&room_of(url), game, 0, 0, url, runtime, login);
    crate::set(&mut h, "rejoin", json!(secret));
    crate::set(&mut h, "from", json!(from));
    h
}

/// The lobby's `list`: which rooms of `game` are open.
pub fn list_message(game: &str, url: &str, runtime: &str, login: Option<&str>) -> Value {
    credentials(json!({"type": "list", "game": game, "version": VERSION}), url, runtime, login)
}

//------------------------------------------------------------------- rejoin

/// What the rejoin secrets of a room are kept under: the room's URL without
/// its token, and the game. The desktop hashes it into a file name in the
/// temporary directory (`net::Secrets`), the browser uses it in localStorage.
pub fn secrets_key(url: &str, game: &str) -> String {
    format!("{}\n{game}", without_query(url))
}

/// The rejoin secrets kept for one room, by seat: `{"0": secret, ...}` as
/// stored (several when more than one player on this machine sat in it).
#[derive(Default)]
pub struct Seats(serde_json::Map<String, Value>);

impl Seats {
    /// The seats in stored text (none when it is empty or unreadable).
    pub fn read(text: &str) -> Seats {
        Seats(crate::load::load::<crate::load::Json>(text.as_bytes()).ok().and_then(|v| v.0.as_object().cloned()).unwrap_or_default())
    }

    /// The text to store, or None when no seat is left (remove it then).
    pub fn text(&self) -> Option<String> {
        (!self.0.is_empty()).then(|| Value::Object(self.0.clone()).to_string())
    }

    /// Every secret kept.
    pub fn all(&self) -> Vec<String> {
        self.0.values().filter_map(Value::as_str).map(str::to_string).collect()
    }

    /// Keep our seat's secret.
    pub fn keep(&mut self, me: usize, secret: &str) {
        self.0.insert(me.to_string(), json!(secret));
    }

    /// Forget our seat (the game is over). Whether it was kept.
    pub fn forget(&mut self, me: usize) -> bool {
        self.0.remove(&me.to_string()).is_some()
    }
}

//------------------------------------------------------------------ datagrams

/// At most this many inputs go in one datagram (fewer when they do not fit).
pub const REPEAT: usize = 8;
/// The datagram size to assume when the connection does not say.
pub const DATAGRAM_BYTES: usize = 1150;

/// The `inputs` datagram for `entries` (tick and input, newest first),
/// holding as many of them as fit in `max` bytes. None when not even the
/// newest fits (that input then goes over the WebSocket only).
///
/// Inputs change little from one tick to the next, so only the newest is
/// sent whole; each older one holds just the top-level fields in which it
/// differs from the one after it (`changed`), and nothing when it is the
/// same. An input with other fields altogether is sent whole again.
pub fn pack(entries: &[(u64, Value)], player: Option<usize>, max: usize) -> Option<String> {
    let mut list: Vec<wire::Entry> = vec![];
    let mut before = None;
    for (tick, input) in entries.iter().take(REPEAT) {
        let newer = before.replace(input);
        let tick = *tick;
        list.push(match (input.as_object(), newer.and_then(Value::as_object)) {
            (Some(old), Some(new)) if old.keys().eq(new.keys()) => {
                let changed: serde_json::Map<String, Value> =
                    old.iter().filter(|(k, v)| new.get(*k) != Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
                wire::Entry { tick, input: None, changed: (!changed.is_empty()).then_some(changed) }
            }
            _ => wire::Entry { tick, input: Some(input.clone()), changed: None },
        });
    }
    while !list.is_empty() {
        let text = encode(&wire::write("inputs", &wire::Inputs { inputs: list.clone(), player: player.map(|p| p as u64) })?);
        if text.len() <= max {
            return Some(text);
        }
        list.pop();
    }
    None
}

/// The entries of an `inputs` datagram, each input whole again: (tick,
/// input), newest first. Stops at an entry it cannot read.
pub fn entries(msg: &Value) -> Vec<(u64, Value)> {
    match crate::serde_read::read::<wire::Inputs>("relay", "inputs", msg) {
        Ok(d) => expand(d.inputs),
        Err(_) => vec![],
    }
}

fn expand(inputs: Vec<wire::Entry>) -> Vec<(u64, Value)> {
    let mut out: Vec<(u64, Value)> = vec![];
    for e in inputs {
        let input = match (e.input, out.last()) {
            (Some(i), _) => i,
            (None, Some((_, newer))) => {
                let mut i = newer.clone();
                if let (Some(i), Some(changed)) = (i.as_object_mut(), e.changed) {
                    i.extend(changed);
                }
                i
            }
            (None, None) => break,
        };
        out.push((e.tick, input));
    }
    out
}

/// An `inputs` datagram from the relay as the `input` messages a WebSocket
/// would have brought, so the game loop handles both the same way.
pub fn unpack(msg: &Value) -> Vec<Value> {
    let Ok(Message::Inputs(wire::Inputs { player: Some(player), inputs })) = wire::parse(msg) else { return vec![] };
    expand(inputs)
        .into_iter()
        .filter_map(|(tick, input)| wire::write("input", &wire::Input { player: Some(player), tick, input }))
        .collect()
}

#[cfg(test)]
mod tests;
