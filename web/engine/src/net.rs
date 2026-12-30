//! The multiplayer protocol for web/net.js: crates/gay-formats/src/netcode.rs (and the wire
//! format, crates/gay-formats/src/wire.rs) compiled unchanged, so a browser player follows the
//! same rules as a desktop one. The page keeps only the sockets (WebSocket,
//! WebTransport) and localStorage.
//!
//! Values cross as JSON text, as everywhere in this module; ticks and
//! hashes as numbers (JS numbers hold every tick and every YS hash exactly).

use crate::{netcode, wire};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

/// JSON from the page.
fn value(json: &str) -> Result<Value, JsError> {
    serde_json::from_str(json).map_err(|e| JsError::new(&format!("net: {e}")))
}

/// A tick from the page (a whole number; anything else is 0).
fn tick(t: f64) -> u64 {
    if t.is_finite() && t >= 0.0 { t as u64 } else { 0 }
}

fn some_tick(t: Option<u64>) -> Option<f64> {
    t.map(|t| t as f64)
}

//------------------------------------------------------------------ messages

/// The protocol version in `hello`.
#[wasm_bindgen(js_name = netVersion)]
pub fn version() -> f64 {
    wire::VERSION as f64
}

/// Ticks of input delay when nobody chooses.
#[wasm_bindgen(js_name = netDefaultDelay)]
pub fn default_delay() -> f64 {
    wire::DEFAULT_DELAY as f64
}

/// The tick rate turn-based games exchange input at.
#[wasm_bindgen(js_name = netTurnRate)]
pub fn turn_rate() -> f64 {
    netcode::TURN_RATE as f64
}

/// The desync check's numbers: `{"hash-every", "hashes-kept", "hash-batch",
/// "max-state-bytes", "repeat", "datagram-bytes", "lobby-path", "rollback-delay", "rollback-window"}`.
#[wasm_bindgen(js_name = netConstants)]
pub fn constants() -> String {
    json!({
        "hash-every": netcode::HASH_EVERY,
        "hashes-kept": netcode::HASHES_KEPT,
        "hash-batch": netcode::HASH_BATCH,
        "max-state-bytes": netcode::MAX_STATE_BYTES,
        "repeat": netcode::REPEAT,
        "datagram-bytes": netcode::DATAGRAM_BYTES,
        "lobby-path": wire::LOBBY_PATH,
        "rollback-delay": netcode::ROLLBACK_DELAY,
        "rollback-window": netcode::ROLLBACK_WINDOW,
    })
    .to_string()
}

/// A message (JSON) as the YAML document that goes on the wire.
#[wasm_bindgen(js_name = netEncode)]
pub fn encode(json: &str) -> Result<String, JsError> {
    Ok(wire::encode(&value(json)?))
}

/// A message from the wire (YAML or JSON) as JSON, canonical (see
/// `wire::canon`). Throws on a message that is not a map.
#[wasm_bindgen(js_name = netDecode)]
pub fn decode(text: &str) -> Result<String, JsError> {
    wire::decode(text).map(|v| v.to_string()).map_err(|e| JsError::new(&e.to_string()))
}

/// A value (JSON) in its canonical form (`wire::canon`): sorted keys, and
/// whole-number floats as integers.
#[wasm_bindgen(js_name = netCanon)]
pub fn canon(json: &str) -> Result<String, JsError> {
    Ok(wire::canon(value(json)?).to_string())
}

/// The room a relay URL names.
#[wasm_bindgen(js_name = netRoomOf)]
pub fn room_of(url: &str) -> String {
    netcode::room_of(url)
}

/// A relay URL without its query and fragment.
#[wasm_bindgen(js_name = netWithoutQuery)]
pub fn without_query(url: &str) -> String {
    netcode::without_query(url).to_string()
}

/// A relay URL with `room` as its path, keeping its query.
#[wasm_bindgen(js_name = netRoomUrl)]
pub fn room_url(relay: &str, room: &str) -> String {
    netcode::room_url(relay, room)
}

/// A room name as it can go in a URL path.
#[wasm_bindgen(js_name = netCleanRoom)]
pub fn clean_room(name: &str) -> String {
    netcode::clean_room(name)
}

/// A `hello` for `room` at the relay `url` (JSON). `login`: the login
/// token to send when the URL has none. `rollback`: the game plays by
/// rollback (netcode::with_netcode). `packs`: the id of the game's package
/// files, when it has some (netcode::with_packs). `seats`: the most
/// players of a game with open seats (netcode::with_seats), none for fixed.
#[wasm_bindgen(js_name = netHello)]
#[allow(clippy::too_many_arguments, reason = "web/engine.js calls it with plain values")]
pub fn hello(room: &str, game: &str, players: u32, delay: f64, url: &str, runtime: &str, login: Option<String>, rollback: bool, packs: Option<String>, seats: Option<u32>) -> String {
    let h = netcode::hello_message(room, game, players as usize, tick(delay), url, runtime, login.as_deref());
    let h = netcode::with_packs(netcode::with_netcode(h, rollback), packs.as_deref());
    netcode::with_seats(h, seats.map(|s| s as usize)).to_string()
}

/// What the id of the game's package files is the SHA-256 of, from its
/// plugins.lock text (netcode::packs_text) over the plugins it loads
/// (`loaded_json`, a JSON list of names; all when absent): "" when it has
/// no packages or the lock doesn't read.
#[wasm_bindgen(js_name = netPacksText)]
pub fn packs_text(lock: &str, loaded_json: Option<String>) -> String {
    let Ok(v) = crate::load::load::<crate::load::Yaml>(lock) else { return String::new() };
    let Some(m) = v.0.get("packages").and_then(Value::as_object) else { return String::new() };
    // Only the plugins the game loads (crates/gay-formats/src/package.rs Lock::id_of), when given.
    let loaded: Option<Vec<String>> = loaded_json.and_then(|j| serde_json::from_str(&j).ok());
    let on = |n: &String| loaded.as_ref().is_none_or(|l| l.contains(n));
    netcode::packs_text(m.iter().filter(|(n, _)| on(n)).filter_map(|(n, e)| Some((n.as_str(), e.get("hash")?.as_str()?))))
}

/// The `hello` that takes our seat back (JSON).
#[wasm_bindgen(js_name = netRejoinHello)]
#[allow(clippy::too_many_arguments, reason = "web/engine.js calls it with plain values")]
pub fn rejoin_hello(url: &str, game: &str, secret: &str, from: f64, runtime: &str, login: Option<String>, rollback: bool, packs: Option<String>, seats: Option<u32>) -> String {
    let h = netcode::rejoin_message(url, game, secret, tick(from), runtime, login.as_deref());
    let h = netcode::with_packs(netcode::with_netcode(h, rollback), packs.as_deref());
    netcode::with_seats(h, seats.map(|s| s as usize)).to_string()
}

/// Whether a room's `start` (JSON) says it plays by rollback.
#[wasm_bindgen(js_name = netStartsRollback)]
pub fn starts_rollback(start: &str) -> Result<bool, JsError> {
    Ok(netcode::starts_rollback(&value(start)?))
}

/// The lobby's `list` (JSON). `packs` as for `hello`: the relay leaves out
/// rooms with other package files.
#[wasm_bindgen(js_name = netList)]
pub fn list(game: &str, url: &str, runtime: &str, login: Option<String>, packs: Option<String>) -> String {
    netcode::with_packs(netcode::list_message(game, url, runtime, login.as_deref()), packs.as_deref()).to_string()
}

/// What init sees as env.net, from the `start` message (JSON).
#[wasm_bindgen(js_name = netEnv)]
pub fn env(me: u32, players: u32, start: &str) -> Result<String, JsError> {
    Ok(netcode::net_env(me as usize, players as usize, &value(start)?).to_string())
}

/// One player's input as it travels (JSON in, JSON out).
#[wasm_bindgen(js_name = netPlayerInput)]
pub fn player_input(input: &str) -> Result<String, JsError> {
    Ok(netcode::player_input(value(input)?).to_string())
}

/// The input of the first ticks: nothing held or pressed (JSON out).
#[wasm_bindgen(js_name = netNeutral)]
pub fn neutral() -> String {
    gay_core::input::neutral().to_string()
}

/// Whether a turn-based game updates on this player's input.
#[wasm_bindgen(js_name = netHasEdge)]
pub fn has_edge(input: &str) -> Result<bool, JsError> {
    Ok(netcode::has_edge(&value(input)?))
}

/// A player's last input with every edge cleared: rollback's guess.
#[wasm_bindgen(js_name = netWithoutEdges)]
pub fn without_edges(input: &str) -> Result<String, JsError> {
    Ok(netcode::without_edges(&value(input)?).to_string())
}

//------------------------------------------------------------------- desync

/// Whether to hash after running up to `next`, hashing every `every` ticks.
#[wasm_bindgen(js_name = netHashDue)]
pub fn hash_due(next: f64, every: f64) -> bool {
    netcode::DesyncCheck::due_every(tick(next), tick(every))
}

/// The hashed tick to forget when `tick` is hashed (null: none).
#[wasm_bindgen(js_name = netHashForget)]
pub fn hash_forget(at: f64) -> Option<f64> {
    some_tick(netcode::DesyncCheck::forget(tick(at)))
}

/// The `[tick, hash]` pairs in a `hash` message (JSON), oldest first.
#[wasm_bindgen(js_name = netHashesIn)]
pub fn hashes_in(msg: &str) -> Result<String, JsError> {
    Ok(json!(netcode::hashes_in(&value(msg)?)).to_string())
}

/// Where two states differ, as `path: a vs b` lines (a JSON array).
#[wasm_bindgen(js_name = netStateDiff)]
pub fn state_diff(a: &str, b: &str, max: u32) -> Result<String, JsError> {
    Ok(json!(netcode::state_diff(&value(a)?, &value(b)?, max as usize)).to_string())
}

/// A desync as `{tick, player, mine, theirs, text}` JSON.
fn desync(d: Option<netcode::Desync>) -> Option<String> {
    d.map(|d| json!({"tick": d.tick, "player": d.player, "mine": d.mine, "theirs": d.theirs, "text": d.to_string()}).to_string())
}

/// The desync check (`netcode::DesyncCheck`).
#[wasm_bindgen]
pub struct NetDesyncCheck(netcode::DesyncCheck);

#[wasm_bindgen]
impl NetDesyncCheck {
    #[wasm_bindgen(constructor)]
    pub fn new() -> NetDesyncCheck {
        NetDesyncCheck(netcode::DesyncCheck::default())
    }

    /// Our hash for `tick`: the desync it finds, if any (JSON).
    pub fn mine(&mut self, at: f64, hash: f64) -> Option<String> {
        desync(self.0.mine(tick(at), hash as i64))
    }

    /// Another player's hash for `tick`: the desync it finds, if any (JSON).
    pub fn theirs(&mut self, player: u32, at: f64, hash: f64) -> Option<String> {
        desync(self.0.theirs(player as usize, tick(at), hash as i64))
    }

    /// The last tick whose hash matched another player's.
    #[wasm_bindgen(getter)]
    pub fn matched(&self) -> Option<f64> {
        some_tick(self.0.matched)
    }

    /// The first desync found (JSON), if any.
    #[wasm_bindgen(getter)]
    pub fn found(&self) -> Option<String> {
        desync(self.0.found.clone())
    }
}

impl Default for NetDesyncCheck {
    fn default() -> Self {
        Self::new()
    }
}

/// Our hashes waiting to go out together (`netcode::HashBatch`).
#[wasm_bindgen]
pub struct NetHashBatch(netcode::HashBatch);

#[wasm_bindgen]
impl NetHashBatch {
    #[wasm_bindgen(constructor)]
    pub fn new() -> NetHashBatch {
        NetHashBatch(netcode::HashBatch::default())
    }

    /// Our hash for `tick`: the `hash` messages to send now (a JSON array).
    pub fn push(&mut self, at: f64, hash: f64, every: f64, batch: u32) -> String {
        json!(self.0.push(tick(at), hash as i64, tick(every), batch as usize)).to_string()
    }

    /// The message for the hashes still waiting (JSON), if any.
    pub fn flush(&mut self) -> Option<String> {
        self.0.flush().map(|m| m.to_string())
    }
}

impl Default for NetHashBatch {
    fn default() -> Self {
        Self::new()
    }
}

//------------------------------------------------------------------ lockstep

/// Which inputs are here and which tick may run next (`netcode::Lockstep`).
#[wasm_bindgen]
pub struct NetLockstep(netcode::Lockstep);

#[wasm_bindgen]
impl NetLockstep {
    /// `neutral`: the input of the first `delay` ticks (JSON).
    #[wasm_bindgen(constructor)]
    pub fn new(me: u32, players: u32, delay: f64, neutral: &str) -> Result<NetLockstep, JsError> {
        Ok(NetLockstep(netcode::Lockstep::new(me as usize, players as usize, tick(delay), &value(neutral)?)))
    }

    #[wasm_bindgen(getter)]
    pub fn me(&self) -> u32 {
        self.0.me as u32
    }

    #[wasm_bindgen(getter)]
    pub fn players(&self) -> u32 {
        self.0.players as u32
    }

    #[wasm_bindgen(getter)]
    pub fn delay(&self) -> f64 {
        self.0.delay as f64
    }

    /// The next network tick to run.
    #[wasm_bindgen(getter)]
    pub fn next(&self) -> f64 {
        self.0.next as f64
    }

    /// A player's input (JSON) for a tick.
    pub fn receive(&mut self, player: u32, at: f64, input: &str) -> Result<(), JsError> {
        self.0.receive(player as usize, tick(at), value(input)?);
        Ok(())
    }

    pub fn ready(&self) -> bool {
        self.0.ready()
    }

    #[wasm_bindgen(js_name = waitingFor)]
    pub fn waiting_for(&self) -> Vec<u32> {
        self.0.waiting_for().into_iter().map(|p| p as u32).collect()
    }

    pub fn has(&self, player: u32, at: f64) -> bool {
        self.0.has(player as usize, tick(at))
    }

    /// Our input (JSON), sampled now: the tick it is for, or null.
    pub fn local(&mut self, input: &str) -> Result<Option<f64>, JsError> {
        Ok(some_tick(self.0.local(value(input)?)))
    }

    /// Every player's input for the next tick (a JSON array); moves on.
    pub fn take(&mut self) -> String {
        json!(self.0.take()).to_string()
    }

    /// The seats from the room's `start` (JSON): an open room's. `resume`:
    /// the welcome's, for a player who came in or back while it played.
    pub fn seat(&mut self, start: &str, resume: Option<f64>) -> Result<(), JsError> {
        self.0.seat(&value(start)?, resume.map(tick));
        Ok(())
    }

    /// A `joined` or `left` from the relay (JSON); throws when its tick
    /// already ran here.
    pub fn change(&mut self, msg: &str) -> Result<(), JsError> {
        self.0.change(&value(msg)?).map_err(|e| JsError::new(&e))
    }

    /// What changed in the seats on the next tick: `{joined, left}` (JSON)
    /// to add to its input, or null.
    pub fn changes(&self) -> Option<String> {
        self.0.changes().map(|c| c.to_string())
    }
}

//------------------------------------------------------------------ rollback

/// Rollback bookkeeping (`netcode::Rollback`).
#[wasm_bindgen]
pub struct NetRollback(netcode::Rollback);

#[wasm_bindgen]
impl NetRollback {
    #[wasm_bindgen(constructor)]
    pub fn new(me: u32, players: u32, delay: f64, window: f64, neutral: &str) -> Result<NetRollback, JsError> {
        Ok(NetRollback(netcode::Rollback::new(me as usize, players as usize, tick(delay), tick(window), &value(neutral)?)))
    }

    #[wasm_bindgen(getter)]
    pub fn me(&self) -> u32 {
        self.0.me as u32
    }

    #[wasm_bindgen(getter)]
    pub fn players(&self) -> u32 {
        self.0.players as u32
    }

    #[wasm_bindgen(getter)]
    pub fn delay(&self) -> f64 {
        self.0.delay as f64
    }

    #[wasm_bindgen(getter)]
    pub fn window(&self) -> f64 {
        self.0.window as f64
    }

    /// The next tick to run for the first time.
    #[wasm_bindgen(getter)]
    pub fn next(&self) -> f64 {
        self.0.next as f64
    }

    pub fn receive(&mut self, player: u32, at: f64, input: &str) -> Result<(), JsError> {
        self.0.receive(player as usize, tick(at), value(input)?);
        Ok(())
    }

    pub fn has(&self, player: u32, at: f64) -> bool {
        self.0.has(player as usize, tick(at))
    }

    pub fn local(&mut self, input: &str) -> Result<Option<f64>, JsError> {
        Ok(some_tick(self.0.local(value(input)?)))
    }

    /// The guess for `player`'s input at `tick` (JSON).
    pub fn predicted(&self, player: u32, at: f64) -> String {
        self.0.predicted(player as usize, tick(at)).to_string()
    }

    /// Run `tick`: `{tick, inputs, predicted, changes}` (JSON; `changes` is
    /// `{joined, left}` or null). Throws outside the
    /// ticks that may run.
    pub fn run(&mut self, at: f64) -> Result<String, JsError> {
        let at = tick(at);
        if at < self.0.settled() || at > self.0.next {
            return Err(JsError::new(&format!("run({at}) outside {}..={}", self.0.settled(), self.0.next)));
        }
        let s = self.0.run(at);
        Ok(json!({"tick": s.tick, "inputs": s.inputs, "predicted": s.predicted, "changes": s.changes}).to_string())
    }

    #[wasm_bindgen(js_name = rollbackTo)]
    pub fn rollback_to(&self) -> Option<f64> {
        some_tick(self.0.rollback_to())
    }

    pub fn confirmed(&self) -> f64 {
        self.0.confirmed() as f64
    }

    pub fn settled(&self) -> f64 {
        self.0.settled() as f64
    }

    #[wasm_bindgen(js_name = waitingFor)]
    pub fn waiting_for(&self) -> Vec<u32> {
        self.0.waiting_for().into_iter().map(|p| p as u32).collect()
    }

    #[wasm_bindgen(js_name = canAdvance)]
    pub fn can_advance(&self) -> bool {
        self.0.can_advance()
    }

    #[wasm_bindgen(js_name = shouldSkip)]
    pub fn should_skip(&mut self, rtt_ticks: f64) -> bool {
        self.0.should_skip(rtt_ticks)
    }

    /// The seats from the room's `start` (JSON): an open room's. `resume`:
    /// the welcome's, for a player who came in or back while it played.
    pub fn seat(&mut self, start: &str, resume: Option<f64>) -> Result<(), JsError> {
        self.0.seat(&value(start)?, resume.map(tick));
        Ok(())
    }

    /// A `joined` or `left` from the relay (JSON); throws when its tick
    /// already settled here.
    pub fn change(&mut self, msg: &str) -> Result<(), JsError> {
        self.0.change(&value(msg)?).map_err(|e| JsError::new(&e))
    }
}

//------------------------------------------------------------------- rejoin

/// The localStorage key of a room's rejoin secrets.
#[wasm_bindgen(js_name = netSecretsKey)]
pub fn secrets_key(url: &str, game: &str) -> String {
    format!("gay-engine-rejoin:{}", netcode::secrets_key(url, game))
}

/// Every secret in the stored text (a JSON array).
#[wasm_bindgen(js_name = netSecretsAll)]
pub fn secrets_all(stored: &str) -> String {
    json!(netcode::Seats::read(stored).all()).to_string()
}

/// The stored text with our seat's secret kept.
#[wasm_bindgen(js_name = netSecretsKeep)]
pub fn secrets_keep(stored: &str, me: u32, secret: &str) -> Option<String> {
    let mut seats = netcode::Seats::read(stored);
    seats.keep(me as usize, secret);
    seats.text()
}

/// The stored text without our seat (null: nothing left; remove it).
#[wasm_bindgen(js_name = netSecretsForget)]
pub fn secrets_forget(stored: &str, me: u32) -> Option<String> {
    let mut seats = netcode::Seats::read(stored);
    seats.forget(me as usize);
    seats.text()
}

//--------------------------------------------------------------- datagrams

/// The `inputs` datagram for `[[tick, input], ...]` (JSON, newest first)
/// that fits in `max` bytes, or null.
#[wasm_bindgen(js_name = netPackInputs)]
pub fn pack_inputs(entries: &str, player: Option<u32>, max: u32) -> Result<Option<String>, JsError> {
    let entries: Vec<(u64, Value)> = match value(entries)? {
        Value::Array(a) => a.into_iter().filter_map(|e| Some((e.get(0)?.as_u64()?, e.get(1)?.clone()))).collect(),
        _ => return Err(JsError::new("net: entries must be an array")),
    };
    Ok(netcode::pack(&entries, player.map(|p| p as usize), max as usize))
}

/// An `inputs` datagram from the relay (JSON) as the `input` messages a
/// WebSocket brings (a JSON array).
#[wasm_bindgen(js_name = netUnpackInputs)]
pub fn unpack_inputs(msg: &str) -> Result<String, JsError> {
    Ok(json!(netcode::unpack(&value(msg)?)).to_string())
}
