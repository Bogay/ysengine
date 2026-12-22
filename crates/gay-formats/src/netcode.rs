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

/// What init sees as env.net: `{"me" n "players" n}`, plus `accounts`
/// (`[{"id" "name"} ...]` by player number) when the relay has accounts,
/// and `meta` (`[{...} ...]` by player number, untrusted) when a player
/// sent one in their hello. Every machine gets the same from `start`.
///
/// A spectator's `me` is past the last seat: their env.net has no `me`
/// (so `net-me` reads 0, and views show player 0's side) and says
/// `watching: true`.
pub fn net_env(me: usize, players: usize, start: &Value) -> Value {
    let mut env = if me < players { json!({"me": me, "players": players}) } else { json!({"watching": true, "players": players}) };
    let start = wire::Start::of(start);
    let open = start.is_open();
    if let Some(a) = start.accounts {
        env["accounts"] = json!(a);
    }
    if let Some(m) = start.meta {
        env["meta"] = json!(m);
    }
    // An open room (#485): `players` is how many seats it may have, and
    // `seated` who sat when it started.
    if open {
        env["seats"] = json!("open");
        env["seated"] = json!(start.seated);
    }
    env
}

/// A hello with what the player says about themselves (`wire::check_meta`;
/// nothing when it is empty, as before meta).
pub fn with_meta(mut hello: Value, meta: &serde_json::Map<String, Value>) -> Value {
    if !meta.is_empty() {
        hello["meta"] = Value::Object(meta.clone());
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
        write!(f, "out of sync with player {} since tick {} or earlier", self.player + 1, self.tick)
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
            self.mine = self.mine.split_off(&(old + 1));
            self.theirs = self.theirs.split_off(&(old + 1));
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
        let follows = self.pending.last().is_none_or(|&(t, _)| t + every == tick && every == self.every);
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
    if every == 0 || earlier.len() as u64 * every > tick {
        return vec![(tick, hash)];
    }
    let n = earlier.len() as u64;
    earlier.into_iter().enumerate().map(|(i, h)| (tick - (n - i as u64) * every, h)).chain([(tick, hash)]).collect()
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
        if s.len() > 60 { format!("{}...", &s[..s.floor_char_boundary(57)]) } else { s }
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
    /// The tick our own seat counts from, for a player who came in while
    /// the game played (the welcome's `resume`).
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
            self.next_n = n + 1;
        }
        let mut who = json!({"player": p});
        if let Some(meta) = c.meta {
            who["meta"] = Value::Object(meta);
        }
        if let Some(account) = c.account {
            who["account"] = Value::Object(account);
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
            let (_, cs) = self.changes.pop_first().expect("there is one");
            for (p, joined, _) in cs {
                self.first[p] = joined;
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
        slot[player] = Some(input);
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
        self.waiting_for().is_empty() && !self.roster.seat_unheard(self.me, self.next + self.delay)
    }

    /// The seated players whose input for the next tick has not arrived.
    pub fn waiting_for(&self) -> Vec<usize> {
        let slot = self.inputs.get(&self.next);
        (0..self.players).filter(|&p| self.roster.here(p, self.next) && slot.is_none_or(|s| s[p].is_none())).collect()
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
    /// for it is already here (a player who rejoined replays their own
    /// inputs from the relay's log until they reach the present).
    /// In an open room, we send nothing for a tick our seat is not taken
    /// on (before we joined).
    pub fn local(&mut self, input: Value) -> Option<u64> {
        let tick = self.next + self.delay;
        if self.has(self.me, tick) || !self.roster.here(self.me, tick) {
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
        self.next += 1;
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
        self.heard[player] = Some(self.heard[player].map_or(tick, |h| h.max(tick)));
        let slot = self.inputs.entry(tick).or_insert_with(|| vec![None; self.players]);
        if slot[player].is_none() {
            slot[player] = Some(input);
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
    /// Returns that tick, or None when our input for it is already here
    /// (replayed from the relay's log after a rejoin), as `Lockstep::local`.
    pub fn local(&mut self, input: Value) -> Option<u64> {
        let tick = self.next + self.delay;
        if self.has(self.me, tick) || !self.roster.here(self.me, tick) {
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
        without_edges(latest.unwrap_or(if since.is_some() { &self.neutral } else { &self.last[player] }))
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
            self.next += 1;
        }
        // In the middle of a re-run, the ticks after this one still run
        // again (their state follows from this one's), even when their
        // inputs were guessed right: they don't settle before that.
        self.forget_below(if tick + 1 < self.next { tick + 1 } else { u64::MAX });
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
        let mut t = self.base;
        while self.inputs.get(&t).is_some_and(|s| (0..self.players).all(|p| s[p].is_some() || !self.roster.here(p, t))) {
            t += 1;
        }
        t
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
        self.next < self.confirmed() + self.window && !self.roster.seat_unheard(self.me, self.next + self.delay)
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
            (0..self.players).filter(|&p| p != self.me && self.roster.here(p, self.next)).map(|p| self.heard[p]).collect();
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
            self.base += 1;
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
    msg["runtime"] = json!(runtime);
    if let Some(t) = token_of(url) {
        msg["token"] = json!(t);
    }
    if let Some(l) = login_param(url).or_else(|| login.filter(|l| !l.is_empty()).map(str::to_string)) {
        msg["login"] = json!(l);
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
        hello["netcode"] = json!("rollback");
    }
    hello
}

/// A hello for a game with open seats (`seats: open` in its `config()`,
/// #485) says so, with the most players it takes (`max-players`); a game
/// with fixed seats says nothing, as before.
pub fn with_seats(mut hello: Value, open: Option<usize>) -> Value {
    if let Some(max) = open {
        hello["seats"] = json!("open");
        hello["max"] = json!(max);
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
        hello["packs"] = json!(p);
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
    h["rejoin"] = json!(secret);
    h["from"] = json!(from);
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
    for (i, (tick, input)) in entries.iter().take(REPEAT).enumerate() {
        let newer = i.checked_sub(1).map(|j| &entries[j].1);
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
mod tests {
    use super::*;
    use crate::wire::decode;

    #[test]
    fn desync_check_compares_hashes_as_they_meet() {
        assert!(!DesyncCheck::due(0) && DesyncCheck::due(HASH_EVERY) && !DesyncCheck::due(HASH_EVERY + 1));
        let mut c = DesyncCheck::default();
        // Theirs before ours, then ours: equal, nothing to say.
        assert_eq!(c.theirs(1, 60, 7), None);
        assert_eq!(c.mine(60, 7), None);
        assert_eq!(c.matched, Some(60));
        // Ours first, then a different one of theirs: found, once.
        assert_eq!(c.mine(120, 8), None);
        let d = c.theirs(1, 120, 9).unwrap();
        assert_eq!(d, Desync { tick: 120, player: 1, mine: 8, theirs: 9 });
        assert!(d.to_string().contains("player 2 since tick 120"));
        assert_eq!(c.theirs(2, 120, 10), None, "only the first mismatch is reported");
        // A mismatch found when ours arrives last.
        let mut c = DesyncCheck::default();
        c.theirs(0, 60, 1);
        assert_eq!(c.mine(60, 2).map(|d| d.player), Some(0));
        // Old hashes are forgotten.
        let mut c = DesyncCheck::default();
        for i in 1..=20 {
            c.mine(i * HASH_EVERY, 5);
        }
        assert_eq!(c.mine.len() as u64, HASHES_KEPT);
        assert_eq!(c.theirs(1, HASH_EVERY, 6), None, "too old to compare");

        // Per-tick cadence (`every = 1` on ysc) keeps the 600-tick retention window.
        assert!(!DesyncCheck::due_every(0, 1));
        assert!(DesyncCheck::due_every(1, 1) && DesyncCheck::due_every(2, 1));
        assert!(!DesyncCheck::due_every(60, 0));
        assert_eq!(DesyncCheck::forget(650), Some(50));

        let mut c = DesyncCheck::default();
        for t in 1..=650 {
            assert_eq!(c.mine(t, t as i64 * 10), None);
        }
        assert_eq!(c.mine.len() as u64, HASH_EVERY * HASHES_KEPT);
        assert_eq!(c.theirs(1, 50, 999), None, "tick 50 forgotten at tick 650");
        assert_eq!(
            c.theirs(1, 51, 999),
            Some(Desync { tick: 51, player: 1, mine: 510, theirs: 999 }),
            "tick 51 still retained within 600-tick window"
        );
    }

    /// On ysc, hashes go out HASH_BATCH at a time, and every one of them
    /// arrives with its own tick, so a desync is still pinned to its tick.
    #[test]
    fn hashes_go_out_in_batches() {
        let mut b = HashBatch::default();
        let mut sent = vec![];
        for t in 1..=25 {
            sent.extend(b.push(t, t as i64 * 3, 1, HASH_BATCH));
        }
        assert_eq!(sent.len(), 2, "25 ticks are two full batches so far");
        assert_eq!(sent[0]["tick"], json!(10));
        assert_eq!(sent[0]["hash"], json!(30), "the newest is a plain hash, for older clients");
        assert_eq!(sent[0]["earlier"].as_array().unwrap().len(), HASH_BATCH - 1);
        let got: Vec<(u64, i64)> = sent.iter().flat_map(hashes_in).collect();
        assert_eq!(got, (1..=20).map(|t| (t, t as i64 * 3)).collect::<Vec<_>>());
        // A gap sends what was waiting first, so ticks never shift.
        let gap = b.push(30, 90, 1, HASH_BATCH);
        assert_eq!(gap.len(), 1);
        assert_eq!(hashes_in(&gap[0]), (21..=25).map(|t| (t, t as i64 * 3)).collect::<Vec<_>>());
        let last = b.flush().unwrap();
        assert_eq!(last, json!({"type": "hash", "tick": 30, "hash": 90}), "a lone hash is the old message");
        assert_eq!(b.flush(), None);
        // Every 60 ticks, one at a time (0.2 clients on libys hashed so).
        assert_eq!(b.push(60, 1, HASH_EVERY, 1), vec![json!({"type": "hash", "tick": 60, "hash": 1})]);
        // Batches from players compare like single hashes.
        let mut c = DesyncCheck::default();
        for t in 1..=10 {
            c.mine(t, t as i64);
        }
        let theirs = json!({"type": "hash", "tick": 10, "hash": 10, "every": 1, "earlier": [1, 2, 3, 4, 5, 6, 77, 8, 9]});
        let found: Vec<Desync> = hashes_in(&theirs).into_iter().filter_map(|(t, h)| c.theirs(1, t, h)).collect();
        assert_eq!(found, vec![Desync { tick: 7, player: 1, mine: 7, theirs: 77 }]);
        // Nonsense batches fall back to the newest hash alone.
        assert_eq!(hashes_in(&json!({"tick": 2, "hash": 5, "every": 1, "earlier": [1, 2, 3]})), vec![(2, 5)]);
        assert_eq!(hashes_in(&json!({"tick": 2})), vec![]);
    }

    #[test]
    fn state_diff_names_the_paths_that_differ() {
        let a = json!({"ball": {"x": 1.5, "y": 2}, "score": [1, 2], "mode": "play"});
        let b = json!({"ball": {"x": 1.5000000000000002, "y": 2}, "score": [1, 3], "extra": true, "mode": "play"});
        assert_eq!(
            state_diff(&a, &b, 10),
            vec!["ball.x: 1.5 vs 1.5000000000000002", "extra: (missing) vs true", "score.1: 2 vs 3"]
        );
        assert_eq!(state_diff(&a, &b, 1).len(), 1);
        assert!(state_diff(&a, &a, 10).is_empty());
        assert!(state_diff(&json!({"p": 255.0}), &json!({"p": 255}), 10).is_empty());
    }

    /// The typed messages write the bytes the `json!` ones did.
    #[test]
    fn typed_messages_keep_their_bytes() {
        let mut b = HashBatch { pending: vec![(1, 7), (2, 8), (3, 9)], every: 1 };
        let old = json!({"type": "hash", "tick": 3, "hash": 9, "every": 1, "earlier": [7, 8]});
        assert_eq!(encode(&b.flush().unwrap()), encode(&old));
        b.pending = vec![(4, 1)];
        assert_eq!(encode(&b.flush().unwrap()), encode(&json!({"type": "hash", "tick": 4, "hash": 1})));
        let e = [(3, json!({"a": 1, "b": 2})), (2, json!({"a": 1, "b": 3})), (1, json!({"a": 1, "b": 3})), (0, json!({"c": 1}))];
        let old = json!({"type": "inputs", "inputs": [{"tick": 3, "input": {"a": 1, "b": 2}}, {"tick": 2, "changed": {"b": 3}}, {"tick": 1}, {"tick": 0, "input": {"c": 1}}], "player": 1});
        let text = pack(&e, Some(1), 10_000).unwrap();
        assert_eq!(text, encode(&old));
        let got = unpack(&decode(&text).unwrap());
        assert_eq!(got.len(), 4);
        assert_eq!(encode(&got[1]), encode(&json!({"type": "input", "player": 1, "tick": 2, "input": {"a": 1, "b": 3}})));
        assert!(unpack(&json!({"type": "inputs", "inputs": []})).is_empty(), "no player");
    }

    #[test]
    fn messages_are_kyaml_and_json_is_accepted() {
        let m = json!({"type": "input", "tick": 3, "input": {"keys": {"up": true}, "mouse": {"x": 12.0, "y": 0.5}}});
        let text = encode(&m);
        assert!(text.contains("type: \"input\"") && text.starts_with('{') && !text.contains('\n'), "not KYAML: {text}");
        assert!(decode("type: input\ntick: 3").is_err(), "block YAML is version 1");
        let back = decode(&text).unwrap();
        assert_eq!(back["input"]["mouse"]["x"], json!(12), "whole floats become integers");
        assert_eq!(back["input"]["mouse"]["y"], json!(0.5));
        assert_eq!(decode(r#"{"type": "leave", "player": 1}"#).unwrap()["player"], json!(1));
        assert!(decode("- not a map").is_err());
    }

    #[test]
    fn room_names_come_from_the_path() {
        assert_eq!(room_of("ws://localhost:7878/pong-1"), "pong-1");
        assert_eq!(room_of("ws://localhost:7878/a/b?x=1"), "a/b");
        assert_eq!(room_of("ws://localhost:7878"), "lobby");
        assert_eq!(room_of("ws://localhost:7878/"), "lobby");
    }

    #[test]
    fn lockstep_waits_for_every_player() {
        let neutral = json!({"keys": {}});
        let mut l = Lockstep::new(0, 2, 2, &neutral);
        // The first `delay` ticks are neutral for everyone.
        for t in 0..2 {
            assert!(l.ready());
            assert_eq!(l.local(json!({"me": t})), Some(t + 2));
            assert_eq!(l.take(), vec![neutral.clone(), neutral.clone()]);
        }
        // Tick 2 has our input but not player 1's.
        assert!(!l.ready());
        assert_eq!(l.waiting_for(), vec![1]);
        l.receive(1, 3, json!({"them": 3}));
        assert!(!l.ready());
        l.receive(1, 2, json!({"them": 2}));
        assert!(l.ready());
        assert_eq!(l.take(), vec![json!({"me": 0}), json!({"them": 2})]);
        l.receive(1, 0, json!("late")); // already run: dropped
        assert_eq!(l.take(), vec![json!({"me": 1}), json!({"them": 3})]);
        // Our input for a tick that is already here (replayed from the
        // relay's log) is not sampled again.
        l.receive(0, 6, json!({"me": "logged"}));
        assert_eq!(l.local(json!({"me": "now"})), None);
        assert!(l.has(0, 6) && !l.has(1, 6));
    }

    /// tests/net/rollback-vectors.yaml.
    #[test]
    fn rollback_vectors() {
        let v = decode(include_str!("../../../tests/net/rollback-vectors.yaml")).unwrap();
        let cases = v["without-edges"].as_array().unwrap();
        for c in cases {
            assert_eq!(without_edges(&c["in"]), c["out"], "without_edges({})", c["in"]);
        }
        let mut checked = cases.len();
        for case in v["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let n = |k: &str| case[k].as_u64().unwrap();
            let mut r = Rollback::new(n("me") as usize, n("players") as usize, n("delay"), n("window"), &case["neutral"]);
            for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
                let at = format!("{name}, step {i}: {step}");
                let tick = |v: &Value| v.as_u64().unwrap();
                if let Some(input) = step.get("local") {
                    assert_eq!(json!(r.local(input.clone())), step["tick"], "{at}");
                } else if let Some(m) = step.get("receive") {
                    r.receive(m["player"].as_u64().unwrap() as usize, tick(&m["tick"]), m["input"].clone());
                } else if let Some(t) = step.get("run") {
                    let s = r.run(tick(t));
                    assert_eq!(s.tick, tick(t), "{at}");
                    if let Some(want) = step.get("inputs") {
                        assert_eq!(&json!(s.inputs), want, "{at}");
                    }
                    if let Some(want) = step.get("predicted") {
                        assert_eq!(&json!(s.predicted), want, "{at}");
                    }
                } else if let Some(times) = step.get("advance") {
                    for _ in 0..tick(times) {
                        r.run(r.next);
                    }
                } else if let Some(m) = step.get("predicted") {
                    assert_eq!(r.predicted(m["player"].as_u64().unwrap() as usize, tick(&m["tick"])), step["input"], "{at}");
                } else if let Some(m) = step.get("skip") {
                    let rtt = m["rtt"].as_f64().unwrap();
                    let said: Vec<u64> = (0..tick(&m["times"])).filter(|_| r.should_skip(rtt)).collect();
                    assert_eq!(json!(said), step["skipped"], "{at}");
                } else if let Some(want) = step.get("expect").and_then(Value::as_object) {
                    let got = json!({
                        "next": r.next,
                        "confirmed": r.confirmed(),
                        "settled": r.settled(),
                        "rollback_to": r.rollback_to(),
                        "can_advance": r.can_advance(),
                        "waiting_for": r.waiting_for(),
                    });
                    for (k, w) in want {
                        assert_eq!(&got[k], w, "{at}: {k}");
                    }
                } else {
                    panic!("{at}: unknown step");
                }
                checked += 1;
            }
        }
        assert!(checked > 50, "only {checked} checks ran");
    }

    fn open_start(seated: &[usize]) -> Value {
        json!({"type": "start", "seed": 1, "players": 3, "delay": 2, "seats": "open", "seated": seated})
    }

    /// In an open room (#485) a seat counts from its `joined` tick to its
    /// `left` tick: nobody waits for an empty seat, its input is null, and
    /// `update` hears who came and went on the tick it happened.
    #[test]
    fn open_seats_change_on_their_tick() {
        let n = json!("n");
        let mut l = Lockstep::new(0, 3, 2, &n);
        l.roster = Roster::of_start(3, &open_start(&[0]));
        assert_eq!(net_env(0, 3, &open_start(&[0])), json!({"me": 0, "players": 3, "seats": "open", "seated": [0]}));
        assert!(l.ready());
        assert_eq!(l.take(), vec![json!("n"), Value::Null, Value::Null]);
        l.take();
        l.receive(0, 2, json!("a2"));
        l.receive(0, 3, json!("a3"));
        let joined = json!({"type": "joined", "player": 2, "tick": 3, "n": 0, "meta": {"name": "Cy"}});
        l.change(&joined).unwrap();
        l.change(&joined).unwrap(); // heard again (a replayed log): once only
        assert!(l.ready());
        assert_eq!(l.changes(), None);
        assert_eq!(l.take(), vec![json!("a2"), Value::Null, Value::Null]);
        assert_eq!(l.waiting_for(), vec![2], "tick 3 waits for the newcomer");
        assert_eq!(l.changes(), Some(json!({"joined": [{"player": 2, "meta": {"name": "Cy"}}]})));
        l.receive(2, 3, json!("c3"));
        let changes = l.changes();
        assert_eq!(with_changes(merged_input(0.0, 3, l.take()), changes), json!({"dt": 0, "tick": 3, "players": ["a3", null, "c3"], "joined": [{"player": 2, "meta": {"name": "Cy"}}]}));
        // Player 0 leaves on 5: only player 2 counts from there.
        l.change(&json!({"type": "left", "player": 0, "tick": 5, "n": 1})).unwrap();
        l.receive(0, 4, json!("a4"));
        l.receive(2, 4, json!("c4"));
        l.receive(2, 5, json!("c5"));
        assert_eq!(l.take(), vec![json!("a4"), Value::Null, json!("c4")]);
        assert_eq!(l.changes(), Some(json!({"left": [{"player": 0}]})));
        assert_eq!(l.take(), vec![Value::Null, Value::Null, json!("c5")]);
        assert!(l.change(&json!({"type": "joined", "player": 1, "tick": 4, "n": 2})).is_err(), "a tick that ran can't change");
        // The newcomer's side: nothing to send before its seat counts.
        let mut me = Lockstep::new(2, 3, 2, &n);
        me.roster = Roster::of_start(3, &open_start(&[0]));
        me.change(&joined).unwrap();
        assert_eq!(me.local(json!("c")), None, "tick 2: not seated yet");
        me.receive(0, 2, json!("a2"));
        me.take();
        assert_eq!(me.local(json!("c3")), Some(3));
    }

    /// A newcomer whose `joined` is late in the log waits for it before the
    /// tick it first sends on: run without it, that input was never sent.
    #[test]
    fn a_newcomer_waits_for_its_own_seat() {
        let n = json!("n");
        let joined = json!({"type": "joined", "player": 1, "tick": 4, "n": 0});
        let mut l = Lockstep::new(1, 2, 2, &n);
        l.seat(&open_start(&[0]), Some(4));
        let mut r = Rollback::new(1, 2, 2, 8, &n);
        r.seat(&open_start(&[0]), Some(4));
        for t in 2..4 {
            l.receive(0, t, json!("a"));
            r.receive(0, t, json!("a"));
        }
        for t in 0..2 {
            assert!(l.ready() && r.can_advance(), "tick {t} needs no input of ours");
            assert_eq!((l.local(n.clone()), r.local(n.clone())), (None, None));
            l.take();
            r.run(t);
        }
        assert!(!l.ready() && !r.can_advance());
        l.change(&joined).unwrap();
        r.change(&joined).unwrap();
        assert!(l.ready() && r.can_advance());
        assert_eq!((l.local(n.clone()), r.local(n)), (Some(4), Some(4)));
    }

    /// Rollback in an open room: ticks that ran on the old seats run again
    /// once a `joined` says the newcomer counts from an earlier tick.
    #[test]
    fn rollback_reruns_ticks_a_join_changes() {
        let n = json!("n");
        let mut r = Rollback::new(0, 3, 2, 8, &n);
        r.roster = Roster::of_start(3, &open_start(&[0, 1]));
        for t in 2..10 {
            r.receive(0, t, json!(format!("a{t}")));
        }
        for t in 2..6 {
            r.receive(1, t, json!(format!("b{t}")));
        }
        for t in 0..10 {
            let step = r.run(t);
            assert_eq!((step.inputs[2].clone(), step.predicted[2]), (Value::Null, false), "an empty seat is not guessed");
        }
        assert_eq!((r.settled(), r.confirmed(), r.rollback_to()), (6, 6, None));
        // The relay has every input up to 5: player 2 counts from 6.
        r.change(&json!({"type": "joined", "player": 2, "tick": 6, "n": 0})).unwrap();
        assert_eq!(r.rollback_to(), Some(6), "6 to 9 ran without them");
        assert_eq!(r.waiting_for(), vec![1, 2]);
        for t in 6..10 {
            let step = r.run(t);
            assert!(step.predicted[2], "a guess for the newcomer");
            assert_eq!(step.changes, (t == 6).then(|| json!({"joined": [{"player": 2}]})));
        }
        assert_eq!(r.rollback_to(), None);
        assert!(r.change(&json!({"type": "left", "player": 0, "tick": 3, "n": 1})).is_err(), "3 settled long ago");
    }

    /// A newcomer catching up runs every tick on real inputs, so each one
    /// settles as it runs: the step still says who sat down on it (their own
    /// sit-down too), though the seats have folded it in by then.
    #[test]
    fn rollback_step_keeps_a_settled_ticks_changes() {
        let n = json!("n");
        let mut r = Rollback::new(1, 2, 2, 8, &n);
        r.seat(&open_start(&[0]), None);
        r.change(&json!({"type": "joined", "player": 1, "tick": 5, "n": 0, "meta": {"name": "Bob"}})).unwrap();
        for t in 2..9 {
            r.receive(0, t, json!(format!("a{t}")));
        }
        for t in 5..9 {
            r.receive(1, t, json!(format!("b{t}")));
        }
        for t in 0..9 {
            let step = r.run(t);
            assert_eq!(r.settled(), t + 1, "{t} settles as it runs");
            assert_eq!(step.changes, (t == 5).then(|| json!({"joined": [{"player": 1, "meta": {"name": "Bob"}}]})), "tick {t}");
        }
    }

    /// A tick a join landed on that runs again in a re-run, and settles as
    /// it does, still hands its `joined` to that run (#638: the re-run lost
    /// it, so every machine agreed on a state that never saw the join).
    #[test]
    fn rollback_rerun_keeps_a_joins_changes() {
        let n = json!("n");
        let mut r = Rollback::new(0, 2, 2, 8, &n);
        r.seat(&open_start(&[0]), None);
        r.change(&json!({"type": "joined", "player": 1, "tick": 4, "n": 0, "meta": {"name": "Bo"}})).unwrap();
        for t in 2..8 {
            r.local(json!(format!("a{t}")));
            r.receive(0, t, json!(format!("a{t}")));
            assert_eq!(r.run(t.saturating_sub(2)).changes.is_some(), t == 6, "first runs: only 4 has the join");
        }
        // Bo's real inputs arrive: 4 and 5 ran on guesses that were wrong.
        for t in 4..8 {
            r.receive(1, t, json!(format!("b{t}")));
        }
        assert_eq!(r.rollback_to(), Some(4));
        let to = r.next;
        for t in 4..to {
            let step = r.run(t);
            assert_eq!(step.changes, (t == 4).then(|| json!({"joined": [{"player": 1, "meta": {"name": "Bo"}}]})), "re-run of {t}");
        }
        assert!(r.settled() > 4, "4 settled during the re-run");
    }

    /// A newcomer in a seat somebody left is guessed from the neutral input
    /// until their own arrives, not from what the seat's last player sent.
    #[test]
    fn rollback_guesses_a_newcomer_from_neutral() {
        let n = json!("n");
        let mut r = Rollback::new(0, 2, 2, 8, &n);
        r.roster = Roster::of_start(2, &open_start(&[0, 1]));
        for t in 2..8 {
            r.receive(0, t, json!(format!("a{t}")));
        }
        for t in 2..4 {
            r.receive(1, t, json!(format!("b{t}")));
        }
        r.change(&json!({"type": "left", "player": 1, "tick": 4, "n": 0})).unwrap();
        for t in 0..6 {
            r.run(t);
        }
        assert_eq!(r.settled(), 6, "4 and 5 need nobody in seat 1");
        // Somebody else takes seat 1 on 6 (the left on 4 has settled: folded).
        r.change(&json!({"type": "joined", "player": 1, "tick": 6, "n": 1})).unwrap();
        let step = r.run(6);
        assert_eq!((step.inputs[1].clone(), step.predicted[1]), (n.clone(), true), "not b3");
        assert_eq!(r.predicted(1, 7), n);
        r.receive(1, 6, json!("c6"));
        assert_eq!(r.predicted(1, 7), json!("c6"));
        assert_eq!(r.rollback_to(), Some(6), "6 ran on the guess");

        // A seat that changes hands within the unsettled ticks: the old
        // player's inputs before the join are not the newcomer's.
        let mut r = Rollback::new(0, 2, 0, 8, &n);
        r.roster = Roster::of_start(2, &open_start(&[0, 1]));
        r.receive(1, 0, json!("b0"));
        r.receive(1, 1, json!("b1"));
        r.change(&json!({"type": "left", "player": 1, "tick": 2, "n": 0})).unwrap();
        r.change(&json!({"type": "joined", "player": 1, "tick": 3, "n": 1})).unwrap();
        assert_eq!(r.settled(), 0, "player 0 sent nothing yet");
        assert_eq!(r.predicted(1, 3), n);
        r.receive(1, 3, json!("c3"));
        assert_eq!(r.predicted(1, 5), json!("c3"));
    }

    #[test]
    fn rollback_forgets_settled_inputs() {
        let n = json!({"keys": {}});
        let mut r = Rollback::new(0, 2, 2, ROLLBACK_WINDOW, &n);
        for t in 0..1000u64 {
            r.local(n.clone());
            if t >= 2 {
                r.receive(1, t, n.clone());
            }
            r.run(r.next);
            assert!(r.inputs.len() <= 4 && r.ran.len() <= 1, "tick {t}: {} inputs, {} ran", r.inputs.len(), r.ran.len());
        }
        assert_eq!(r.settled(), 1000);
    }

    #[test]
    fn player_input_leaves_out_the_music() {
        let p = player_input(json!({
            "dt": 0.1, "tick": 3, "keys": ["a"],
            "music": {"name": "waltz", "pos": 1.5, "playing": true},
            "preedit": {"text": "ni", "cursor": null}
        }));
        assert!(p.get("preedit").is_none() && p.get("music").is_none() && p.get("dt").is_none() && p.get("tick").is_none());
        assert_eq!(p["keys"], json!(["a"]));
    }

    #[test]
    fn merged_dt_is_canonical() {
        assert_eq!(merged_input(0.0, 5, vec![])["dt"], json!(0));
        assert_eq!(merged_input(1.0 / 60.0, 5, vec![])["dt"], json!(1.0 / 60.0));
    }

    #[test]
    fn edges() {
        assert!(!has_edge(&json!({"pressed": {}, "text": "", "pads": []})));
        assert!(has_edge(&json!({"pressed": {"space": true}})));
        assert!(has_edge(&json!({"text": "a"})));
        assert!(has_edge(&json!({"pads": [{"pressed": {"a": true}}]})));
        assert!(!has_edge(&json!({"touches": [{"id": 0, "pressed": false, "released": false}]})));
        assert!(has_edge(&json!({"touches": [{"id": 0, "pressed": false, "released": true}]})));
    }

    #[test]
    fn relay_urls() {
        assert_eq!(token_of("ws://h:1/room?token=abc&x=1").as_deref(), Some("abc"));
        assert_eq!(token_of("ws://h:1/room"), None);
        assert_eq!(login_param("ws://h:1/room?token=t&login=abc.def.ghi").as_deref(), Some("abc.def.ghi"));
        assert_eq!(login_param("ws://h:1/room?login=#x"), None);
        assert_eq!(room_url("ws://h:7878", "pong-1"), "ws://h:7878/pong-1");
        assert_eq!(room_url("wss://h/old/?token=t", "r"), "wss://h/r?token=t");
        assert_eq!(clean_room("  My room #2! "), "My-room--2");
        assert_eq!(without_query("wss://h/r?token=t&login=a.b.c#x"), "wss://h/r");
    }

    #[test]
    fn hellos_carry_the_runtime_token_and_login() {
        let h = hello_message("r", "G", 2, 4, "ws://h/r?token=t", "ysc 1", Some("from-env"));
        assert_eq!(
            h,
            json!({"type": "hello", "room": "r", "game": "G", "players": 2, "delay": 4, "version": VERSION,
                "runtime": "ysc 1", "token": "t", "login": "from-env"})
        );
        // The URL's login wins; no login, no key.
        assert_eq!(hello_message("r", "G", 2, 4, "ws://h/r?login=url", "ysc", Some("env"))["login"], json!("url"));
        assert!(hello_message("r", "G", 2, 4, "ws://h/r", "ysc", Some("")).get("login").is_none());
        let r = rejoin_message("ws://h/room-1?token=t", "G", "s3cret", 120, "libys", None);
        assert_eq!((&r["room"], &r["rejoin"], &r["from"], &r["players"]), (&json!("room-1"), &json!("s3cret"), &json!(120), &json!(0)));
        let l = list_message("G", "ws://h?token=t", "ysc", None);
        assert_eq!(l, json!({"type": "list", "game": "G", "version": VERSION, "runtime": "ysc", "token": "t"}));
    }

    #[test]
    fn seats_keep_their_secrets() {
        assert_eq!(secrets_key("ws://h:1/r?token=x", "G"), "ws://h:1/r\nG");
        let mut s = Seats::read("");
        assert_eq!(s.text(), None);
        s.keep(0, "a");
        s.keep(1, "b");
        let text = s.text().unwrap();
        let mut back = Seats::read(&text);
        assert_eq!(back.all(), vec!["a", "b"]);
        assert!(back.forget(0) && !back.forget(0));
        assert_eq!(back.all(), vec!["b"]);
        assert!(back.forget(1));
        assert_eq!(back.text(), None);
        assert!(Seats::read("not json").all().is_empty());
        assert!(Seats::read("[1, 2]").all().is_empty());
    }
}
