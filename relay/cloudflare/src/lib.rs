//! GAY Engine's multiplayer relay as a Cloudflare Worker.
//!
//! It speaks exactly the protocol of `gay serve` (the messages are
//! listed at the top of src/network/net.rs), because the rules come from the same
//! file: `src/network/relay.rs`, included below. Players connect to
//! `wss://<worker>/<room>`; the Worker sends each room to its own Durable
//! Object (`Room`), which seats the players and forwards their inputs.
//!
//! The Durable Object accepts sockets with the WebSocket Hibernation API, so
//! a room whose players are between messages can be evicted from memory and
//! costs no duration charge. Everything it must remember survives that: the
//! room's settings and seats are in its storage, and each socket carries its
//! player number as an attachment.
//!
//! The lobby (`wss://<worker>/_rooms`, see `relay::LOBBY_PATH`) is one more
//! Durable Object, `Lobby`. Each room tells it how it looks (`listing`)
//! whenever a player sits down or leaves, and it answers `list` messages
//! from what it was told.
//!
//! A started room keeps every input it forwards (`relay::Log`) so a player
//! who drops out can come back and replay the game. The log lives in memory
//! and goes to storage in parts (`log:000000`, ...): when a player drops out,
//! and otherwise a couple of seconds after the last part (an alarm), so a
//! room evicted from memory while it waits for a player still has it.
//!
//! Secrets and variables (see docs/cloudflare.md):
//! - `RELAY_TOKEN` (secret, optional): players must send this token, like
//!   `gay serve --token`.
//! - `REJOIN_TIMEOUT` (variable, optional): seconds a started room holds a
//!   dropped player's seat, like `gay serve --rejoin-timeout`
//!   (default 30, 0 for none).
//! - `JWT_KEY` (secret, optional): player accounts, like `gay serve
//!   --jwt-key`: players must send a login token signed by one of these keys
//!   (src/network/auth.rs). `JWT_ISSUER` and `JWT_AUDIENCE` (variables, optional)
//!   are the `iss` and `aud` those tokens must name.
//! - `LAG_MS`, `JITTER_MS` and `LAG_SEED` (variables, optional; for
//!   `wrangler dev` only): test lag, like `gay serve --lag MS --jitter
//!   MS`. What the room passes on to a player waits LAG_MS give or take
//!   JITTER_MS, in order (`relay::Delayed`). A waiting message keeps the
//!   Durable Object awake, so leave these unset on a deployed relay.
//!
//! Limits (the same as `gay serve` where they apply, from
//! `src/network/relay.rs`): messages over `relay::MAX_MESSAGE_BYTES`, or faster than
//! `relay::check_message` allows, close the socket; a room takes at most
//! `ROOM_SOCKETS` sockets, and the lobby `relay::MAX_PER_IP` from one
//! address and lists at most `LISTED_ROOMS` rooms. A limit across every
//! room (connections or new rooms per address) needs Cloudflare's own
//! rate limiting rules in front of the Worker; see docs/cloudflare.md.

use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use worker::wasm_bindgen::JsCast;
use worker::*;

#[path = "../../../src/network/relay.rs"]
mod relay;
// The wire format relay.rs speaks (YAML messages, the protocol version).
#[path = "../../../src/network/wire.rs"]
mod wire;
#[path = "../../../src/network/auth.rs"]
mod auth;
// relay.rs reads messages and auth.rs token parts with the loader.
#[path = "../../../src/data/load.rs"]
mod load;

/// Who may come in: the token and account keys from the Worker's secrets.
/// A bad `JWT_KEY` lets nobody in (and says why in the log), rather than
/// letting everybody in.
fn gate(env: &Env) -> std::result::Result<relay::Gate, String> {
    let get = |k: &str| {
        env.secret(k).map(|s| s.to_string()).or_else(|_| env.var(k).map(|v| v.to_string())).ok().filter(|t| !t.trim().is_empty())
    };
    let accounts = match get("JWT_KEY") {
        Some(keys) => Some(auth::Verifier::new(&keys, get("JWT_ISSUER"), get("JWT_AUDIENCE")).map_err(|e| {
            console_log!("JWT_KEY: {e}");
            format!("this relay's account keys are broken: {e}")
        })?),
        None => None,
    };
    Ok(relay::Gate { token: get("RELAY_TOKEN"), accounts })
}

/// Seconds since 1970.
fn now_secs() -> u64 {
    (Date::now().as_millis() / 1000) as u64
}

/// The Worker: route `/<room>` to that room's Durable Object.
#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let upgrade = req.headers().get("Upgrade")?.unwrap_or_default();
    if !upgrade.eq_ignore_ascii_case("websocket") {
        return Response::ok(
            "GAY Engine relay. Players connect with a WebSocket to wss://<this host>/<room>, \
             for example: gay run games/pong --net wss://<this host>/pong-1, \
             or pick a room in its lobby: gay run games/pong --relay wss://<this host>\n",
        );
    }
    let room = relay::room_of_path(&req.path());
    let stub = if room == relay::LOBBY_PATH {
        lobby_stub(&env)?
    } else {
        env.durable_object("ROOMS")?.id_from_name(&room)?.get_stub()?
    };
    stub.fetch_with_request(req).await
}

/// The one lobby.
fn lobby_stub(env: &Env) -> Result<Stub> {
    env.durable_object("LOBBY")?.id_from_name("lobby")?.get_stub()
}

/// One room. Its sockets are tagged with nothing; a seated player's socket
/// holds their number as its attachment, a spectator's `WATCHER`, and a
/// socket without one has not said hello yet.
#[durable_object]
pub struct Room {
    state: State,
    env: Env,
    /// The room, read from storage once after each wake-up.
    room: RefCell<Option<relay::Room>>,
    /// The input log, read from storage once after each wake-up (None
    /// until then).
    log: RefCell<Option<relay::Log>>,
    /// How many of the log's entries are in storage, and in how many parts.
    stored: Cell<(usize, u64)>,
    /// An alarm will store the rest of the log.
    flush_due: Cell<bool>,
    /// When this room last told the lobby how it looks (ms; 0 since a
    /// wake-up), so a room that plays reports once a `HEARTBEAT`, not on
    /// every alarm that stores its log.
    reported: Cell<f64>,
    /// How fast each seat is sending (see `relay::Rate`). Kept in memory
    /// only: a socket that floods never hibernates.
    rates: RefCell<HashMap<usize, relay::Rate>>,
    /// Test lag (`LAG_MS`, `JITTER_MS`): None when off.
    lag: RefCell<Option<relay::LagRng>>,
    /// What each seat is waiting for under test lag, with the socket it
    /// goes to (a rejoin starts a new queue; a dropped socket's is lost).
    held: Held,
}

/// Sockets one room takes at once: its seats (at most 16), its spectators
/// (at most `relay::MAX_WATCHERS`, 32) and players who have not said hello
/// yet, with room to spare.
const ROOM_SOCKETS: usize = 64;
/// A spectator's socket attachment (no seat has this number).
const WATCHER: usize = u32::MAX as usize;
/// Rooms the lobby lists at once. The list is one stored value, which may
/// be at most 128 KiB, and a listing takes up to about 250 bytes. A room it
/// does not list still works for players who know its name.
const LISTED_ROOMS: usize = 400;

/// The address a request came from, as Cloudflare saw it.
fn client_ip(req: &Request) -> String {
    req.headers().get("CF-Connecting-IP").ok().flatten().unwrap_or_default()
}

const KEY: &str = "room";
/// How often a listed room tells the lobby it is still there. The lobby
/// forgets rooms it has not heard from in `STALE_MS`.
const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(60);
/// How long new log entries may stay in memory only.
const FLUSH_AFTER_MS: f64 = 2000.0;
/// The room's name, for telling the lobby about it.
const NAME: &str = "name";
/// The log's parts in storage: `log:000000`, `log:000001`, ...
const LOG_PREFIX: &str = "log:";
/// About how big a part of the log may be (a stored value is at most 128 KiB).
const PART_BYTES: usize = 96 << 10;

type Held = Rc<RefCell<HashMap<usize, (WebSocket, relay::Delayed<String>)>>>;

/// Test lag from `LAG_MS`, `JITTER_MS` and `LAG_SEED` (None when off).
fn test_lag(env: &Env) -> Option<relay::LagRng> {
    let var = |k: &str| env.var(k).ok().and_then(|v| v.to_string().trim().parse::<u64>().ok());
    let seed = var("LAG_SEED").unwrap_or_else(|| (js_sys::Math::random() * 4294967296.0) as u64);
    let lag = relay::Lag { ms: var("LAG_MS").unwrap_or(0), jitter: var("JITTER_MS").unwrap_or(0), seed };
    let lag = lag.capped();
    (!lag.is_off()).then(|| lag.rng(0))
}

fn now_ms() -> u64 {
    Date::now().as_millis()
}

/// A rejoin secret: 128 bits from the runtime's `crypto.getRandomValues`.
fn secret() -> String {
    let bytes = js_sys::Uint8Array::new_with_length(16);
    let crypto = js_sys::Reflect::get(&js_sys::global(), &"crypto".into()).ok();
    if let Some(crypto) = crypto
        && let Ok(f) = js_sys::Reflect::get(&crypto, &"getRandomValues".into()) {
        let _ = f.unchecked_into::<js_sys::Function>().call1(&crypto, &bytes);
    }
    bytes.to_vec().iter().map(|b| format!("{b:02x}")).collect()
}

impl Room {
    async fn load(&self) -> Result<Option<relay::Room>> {
        if let Some(r) = self.room.borrow().clone() {
            return Ok(Some(r));
        }
        let stored: Option<String> = self.state.storage().get(KEY).await?;
        let Some(mut room) =
            stored.and_then(|s| serde_json::from_str(&s).ok()).and_then(|v: Value| relay::Room::from_json(&v))
        else {
            return Ok(None);
        };
        // Storage outlives the sockets: when the object restarts (a deploy,
        // or the runtime moving it), its sockets are dropped without a close
        // event. A seat whose socket is gone is a ghost: treat it as a
        // player who dropped out (a started game holds their seat; one that
        // has not started frees it). After a plain hibernation wake every
        // seat still has its socket, and nothing changes.
        let seated = self.seated();
        let ghosts: Vec<usize> = (0..room.seats.len())
            .filter(|&i| room.seats[i].connected && !seated.iter().any(|(p, _)| *p == i))
            .collect();
        if !ghosts.is_empty() {
            self.load_log().await?;
        }
        for i in &ghosts {
            if let Some(mut msg) = room.disconnect(*i, now_ms(), self.grace_ms()) {
                if let Some(log) = self.log.borrow_mut().as_mut() {
                    room.stamp(log, &mut msg);
                }
                for (_, other) in &seated {
                    Self::send(other, &msg);
                }
                self.tell_watchers(&relay::encode(&msg));
            }
        }
        let room = (!room.is_empty()).then_some(room);
        if !ghosts.is_empty() {
            self.save(room.clone()).await?;
            if let Some(r) = &room {
                self.schedule(r).await?;
            }
        }
        *self.room.borrow_mut() = room.clone();
        Ok(room)
    }

    /// The input log, read from storage after a wake-up.
    async fn load_log(&self) -> Result<()> {
        if self.log.borrow().is_some() {
            return Ok(());
        }
        let parts = self.state.storage().list_with_options(ListOptions::new().prefix(LOG_PREFIX)).await?;
        let mut log = relay::Log::default();
        let mut count = 0;
        // A Map lists its keys in storage order, which the zero-padded part
        // numbers keep in log order.
        parts.for_each(&mut |value, _key| {
            if let Some(part) = value.as_string().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
                log.extend_json(&part);
            }
            count += 1;
        });
        self.stored.set((log.len(), count));
        *self.log.borrow_mut() = Some(log);
        Ok(())
    }

    /// Store the log entries that are only in memory, as more parts (each
    /// under the storage's limit for one value).
    async fn flush(&self) -> Result<()> {
        self.flush_due.set(false);
        loop {
            let (done, parts) = self.stored.get();
            let part = match &*self.log.borrow() {
                Some(log) if log.len() > done => log.part(done, PART_BYTES),
                _ => return Ok(()),
            };
            self.state.storage().put(&format!("{LOG_PREFIX}{parts:06}"), part.0.to_string()).await?;
            self.stored.set((done + part.1, parts + 1));
        }
    }

    /// Forget the log (the room is gone, so its name can start over).
    async fn drop_log(&self) -> Result<()> {
        self.load_log().await?;
        let (_, parts) = self.stored.get();
        let keys: Vec<String> = (0..parts).map(|i| format!("{LOG_PREFIX}{i:06}")).collect();
        for chunk in keys.chunks(128) {
            self.state.storage().delete_multiple(chunk.to_vec()).await?;
        }
        *self.log.borrow_mut() = Some(relay::Log::default());
        self.stored.set((0, 0));
        Ok(())
    }

    /// Wake up when the log needs storing or a held seat runs out,
    /// whichever comes first (or, for a listed room, for its heartbeat).
    async fn schedule(&self, room: &relay::Room) -> Result<()> {
        let flush = self.flush_due.get().then(|| now_ms() as f64 + FLUSH_AFTER_MS);
        let deadline = room.next_deadline().map(|t| t as f64);
        // A started room that is listed (to watch) keeps its heartbeat.
        let name: Option<String> = self.state.storage().get(NAME).await?;
        let listed = room.started && name.is_some_and(|n| room.listing(&n).is_some());
        let heartbeat = listed.then(|| now_ms() as f64 + HEARTBEAT.as_millis() as f64);
        let at = [flush, deadline, heartbeat].into_iter().flatten().reduce(f64::min);
        if let Some(at) = at {
            let when = js_sys::Date::new(&at.into());
            self.state.storage().set_alarm(ScheduledTime::new(when)).await?;
        }
        Ok(())
    }

    /// Seconds a started room holds a dropped player's seat, in ms (0 once
    /// the log is too big to replay).
    fn grace_ms(&self) -> u64 {
        if self.log.borrow().as_ref().is_some_and(|l| l.full) {
            return 0;
        }
        let secs = self.env.var("REJOIN_TIMEOUT").ok().and_then(|v| v.to_string().parse().ok());
        secs.unwrap_or(relay::DEFAULT_REJOIN_TIMEOUT) * 1000
    }

    /// Remember the room, or forget it once everybody left (so the name can
    /// be used again with other settings), and tell the lobby.
    async fn save(&self, room: Option<relay::Room>) -> Result<()> {
        let name: Option<String> = self.state.storage().get(NAME).await?;
        match &room {
            Some(r) => self.state.storage().put(KEY, r.to_json().to_string()).await?,
            None => {
                self.state.storage().delete(KEY).await?;
                self.drop_log().await?;
                // Nobody is left to watch.
                for ws in self.watchers() {
                    let _ = ws.close(Some(1000), Some("the room closed"));
                }
            }
        }
        // Update the cached room before telling the lobby: the input gate
        // opens while that request is out, so another player's hello may run
        // meanwhile, and it must see this seat taken.
        *self.room.borrow_mut() = room.clone();
        if let Some(name) = name {
            let listing = room.as_ref().and_then(|r| r.listing(&name));
            // A listed room checks in now and then (see `alarm`), so the
            // lobby drops it soon if it dies without a word.
            // A started room has deadlines and a log to store too, so
            // `schedule` picks the earliest; a plain heartbeat alarm here
            // would put off an away seat's grace (the room would stall).
            if listing.is_some() {
                match room.as_ref().filter(|r| r.started) {
                    Some(r) => self.schedule(r).await?,
                    None => self.state.storage().set_alarm(HEARTBEAT).await?,
                }
                self.reported.set(now_ms() as f64);
            }
            if let Err(e) = self.report(&name, listing).await {
                console_log!("room {name}: could not tell the lobby: {e}");
            }
        }
        Ok(())
    }

    /// Tell the lobby how this room looks now (None: not listed).
    async fn report(&self, name: &str, listing: Option<Value>) -> Result<()> {
        let body = serde_json::json!({"room": name, "listing": listing}).to_string();
        let init = RequestInit { method: Method::Post, body: Some(body.into()), ..Default::default() };
        let req = Request::new_with_init("https://lobby/report", &init)?;
        lobby_stub(&self.env)?.fetch_with_request(req).await?;
        Ok(())
    }

    /// Every seated player's socket, with their number.
    fn seated(&self) -> Vec<(usize, WebSocket)> {
        self.state
            .get_websockets()
            .into_iter()
            .filter_map(|ws| Some((ws.deserialize_attachment::<usize>().ok()??, ws)))
            .filter(|(p, _)| *p != WATCHER)
            .collect()
    }

    /// Every spectator's socket.
    fn watchers(&self) -> Vec<WebSocket> {
        self.state
            .get_websockets()
            .into_iter()
            .filter(|ws| ws.deserialize_attachment::<usize>().ok().flatten() == Some(WATCHER))
            .collect()
    }

    /// Pass `text` on to every spectator. (Test lag holds only what the
    /// players are sent.)
    fn tell_watchers(&self, text: &str) {
        for ws in self.watchers() {
            let _ = ws.send_with_str(text);
        }
    }

    /// A spectator's hello (`relay::Room::watch`): send them what they
    /// missed, and from then on what the players are sent.
    async fn watch(&self, ws: &WebSocket, hello: &relay::Hello) -> Result<()> {
        let name = hello.room.clone();
        let Some(room) = self.load().await? else {
            return Self::refuse(ws, &relay::error(format!("room {name} has no game to watch")));
        };
        self.load_log().await?;
        let watching = {
            let log = self.log.borrow();
            match room.watch(&name, hello, log.as_ref().expect("loaded above"), self.watchers().len()) {
                Ok(w) => w,
                Err(refusal) => return Self::refuse(ws, &refusal),
            }
        };
        // All of it before the next await, so no live message slips in
        // before the log ends.
        ws.serialize_attachment(WATCHER)?;
        Self::send(ws, &watching.welcome);
        if let Some(start) = &watching.start {
            Self::send(ws, start);
            let log = self.log.borrow();
            for text in log.as_ref().expect("loaded above").replay(watching.from) {
                let _ = ws.send_with_str(text);
            }
        }
        console_log!("room {name}: a spectator came in");
        Ok(())
    }

    /// What a spectator sends: nothing goes on, but `leave` hangs up, and
    /// so does sending too much (`relay::check_message`, as for players;
    /// the spectators of a room share one budget, since they have no seat
    /// to keep it by and send nearly nothing).
    fn watcher_says(&self, ws: &WebSocket, text: &str) -> Result<()> {
        let checked = relay::check_message(self.rates.borrow_mut().entry(WATCHER).or_default(), now_ms(), text.len());
        if let Err(refusal) = checked {
            console_log!("a spectator: {}", refusal["message"].as_str().unwrap_or(""));
            return Self::refuse(ws, &refusal);
        }
        if relay::says_leave(text) {
            let _ = ws.close(Some(1000), Some("bye"));
        }
        Ok(())
    }

    fn send(ws: &WebSocket, v: &Value) {
        let _ = ws.send_with_str(relay::encode(v));
    }

    /// Pass `text` on to player `p`: now, or under test lag after its
    /// delay and after everything sent to them before it.
    fn deliver(&self, p: usize, ws: &WebSocket, text: String) {
        let Some(wait) = self.lag.borrow_mut().as_mut().map(relay::LagRng::delay) else {
            let _ = ws.send_with_str(&text);
            return;
        };
        let now = now_ms();
        {
            let mut held = self.held.borrow_mut();
            // A new socket for this seat (a rejoin) starts a new queue.
            if held.get(&p).is_none_or(|(to, _)| to != ws) {
                held.insert(p, (ws.clone(), relay::Delayed::default()));
            }
            held.get_mut(&p).expect("just put there").1.push(now, wait, text);
        }
        let held = self.held.clone();
        wasm_bindgen_futures::spawn_local(async move {
            Delay::from(std::time::Duration::from_millis(wait)).await;
            // The clock may lag the timer; a message held behind an earlier
            // one goes when that one's timer fires.
            let now = now_ms().max(now + wait);
            let mut held = held.borrow_mut();
            let Some((ws, q)) = held.get_mut(&p) else { return };
            while let Some(text) = q.pop_due(now) {
                let _ = ws.send_with_str(&text);
            }
        });
    }

    /// Say why not, and hang up.
    fn refuse(ws: &WebSocket, refusal: &Value) -> Result<()> {
        Self::send(ws, refusal);
        let _ = ws.close(Some(1000), Some("refused"));
        Ok(())
    }

    /// The first message on a socket: seat the player, or refuse them.
    async fn hello(&self, ws: &WebSocket, text: &str) -> Result<()> {
        let hello = match relay::decode(text) {
            Ok(h) => h,
            Err(e) => return Self::refuse(ws, &relay::error(e)),
        };
        let gate = match gate(&self.env) {
            Ok(g) => g,
            Err(e) => return Self::refuse(ws, &relay::error(e)),
        };
        let hello = match relay::check_hello(&hello, &gate, now_secs()) {
            Ok(h) => h,
            Err(refusal) => return Self::refuse(ws, &refusal),
        };
        if hello.watch {
            return self.watch(ws, &hello).await;
        }
        let name = hello.room.clone();
        let mut room = self.load().await?.unwrap_or_else(|| relay::Room::new(&hello));
        self.load_log().await?;
        let seed = || (js_sys::Math::random() * 2147483648.0) as u64;
        let seated = {
            let mut log = self.log.borrow_mut();
            match room.seat_logged(&name, &hello, log.as_mut().expect("loaded above"), seed, secret) {
                Ok(s) => s,
                Err(refusal) => return Self::refuse(ws, &refusal),
            }
        };
        let me = seated.me;
        // Everything a returning player must get (welcome, start, the log)
        // goes out before the next await, so no live input slips in between.
        if let Some(r) = &seated.rejoined
            && r.took_over {
            for (p, old) in self.seated() {
                if p == me {
                    old.serialize_attachment(Option::<usize>::None)?;
                    let _ = old.close(Some(1000), Some("replaced by a new connection"));
                }
            }
        }
        ws.serialize_attachment(me)?;
        *self.room.borrow_mut() = Some(room.clone());
        let welcome = seated.welcome;
        if let Some(r) = &seated.rejoined {
            let log = self.log.borrow();
            let log = log.as_ref().expect("loaded above");
            Self::send(ws, &welcome);
            Self::send(ws, &r.start);
            for text in log.replay(r.from) {
                let _ = ws.send_with_str(text);
            }
            if let Some(back) = &r.back {
                for (p, other) in self.seated() {
                    if p != me {
                        self.deliver(p, &other, relay::encode(back));
                    }
                }
                self.tell_watchers(&relay::encode(back));
            }
            let verb = if r.joined { "joined the game" } else { "is back" };
            console_log!("room {name}: player {} {verb}", me + 1);
        } else {
            Self::send(ws, &welcome);
        }
        if let Some(start) = &seated.start {
            for (p, other) in self.seated() {
                self.deliver(p, &other, relay::encode(start));
            }
            self.tell_watchers(&relay::encode(start));
            console_log!("room {name} started");
        }
        // A `joined` is in the log now: store it with the room.
        if seated.rejoined.as_ref().is_some_and(|r| r.joined) {
            self.flush().await?;
        }
        self.state.storage().put(NAME, &name).await?;
        self.save(Some(room.clone())).await?;
        self.schedule(&room).await
    }

    /// A seated player's input (or hash, or state): pass it on, and log
    /// inputs for players who come back.
    async fn forward(&self, ws: &WebSocket, me: usize, text: &str) -> Result<()> {
        let checked = relay::check_message(self.rates.borrow_mut().entry(me).or_default(), now_ms(), text.len());
        if let Err(refusal) = checked {
            console_log!("player {}: {}", me + 1, refusal["message"].as_str().unwrap_or(""));
            Self::refuse(ws, &refusal)?;
            return self.gone(ws).await;
        }
        if relay::says_leave(text) {
            let _ = ws.close(Some(1000), Some("bye"));
            return self.gone_for(ws, true).await;
        }
        let Some(out) = relay::forward(text, me) else { return Ok(()) };
        // An open room sends each input back to its sender too: it counts
        // there only once the relay has it (src/network/netcode.rs `Roster`).
        let echo = out.input_tick.is_some() && self.room.borrow().as_ref().is_some_and(|r| r.open.is_some());
        for (p, other) in self.seated() {
            if p != me || echo {
                self.deliver(p, &other, out.text.clone());
            }
        }
        self.tell_watchers(&out.text);
        let Some(tick) = out.input_tick else { return Ok(()) };
        self.load_log().await?;
        if let Some(log) = self.log.borrow_mut().as_mut() {
            log.record(me, tick, out.text);
        }
        // While someone is away, every input goes to storage at once (they
        // are few: the others are waiting); otherwise a couple of seconds on.
        let Some(room) = self.load().await? else { return Ok(()) };
        if room.next_deadline().is_some() {
            self.flush().await?;
        } else if !self.flush_due.get() {
            self.flush_due.set(true);
            self.schedule(&room).await?;
        }
        Ok(())
    }

    /// A player's socket went away: hold their seat or free it, and tell
    /// the others.
    async fn gone(&self, ws: &WebSocket) -> Result<()> {
        self.gone_for(ws, false).await
    }

    /// `gone`; `left`: the player said `leave`, so no seat is held.
    async fn gone_for(&self, ws: &WebSocket, left: bool) -> Result<()> {
        let Some(me) = ws.deserialize_attachment::<usize>().ok().flatten() else { return Ok(()) };
        // A spectator going leaves nothing behind.
        if me == WATCHER {
            return Ok(());
        }
        // Only once per socket, whether it closed or failed.
        ws.serialize_attachment(Option::<usize>::None)?;
        // What was still on its way to this socket is lost with it.
        if self.held.borrow().get(&me).is_some_and(|(to, _)| to == ws) {
            self.held.borrow_mut().remove(&me);
        }
        let Some(mut room) = self.load().await? else { return Ok(()) };
        self.load_log().await?;
        let grace = if left { 0 } else { self.grace_ms() };
        if let Some(mut msg) = room.disconnect(me, now_ms(), grace) {
            if let Some(log) = self.log.borrow_mut().as_mut() {
                room.stamp(log, &mut msg);
            }
            for (p, other) in self.seated() {
                if p != me {
                    self.deliver(p, &other, relay::encode(&msg));
                }
            }
            self.tell_watchers(&relay::encode(&msg));
        }
        // A `left` goes to storage at once, like inputs while someone is away.
        if room.open.is_some() && room.started {
            self.flush().await?;
        }
        if room.next_deadline().is_some() {
            self.flush().await?;
        }
        let empty = room.is_empty();
        self.save(if empty { None } else { Some(room.clone()) }).await?;
        if !empty {
            self.schedule(&room).await?;
        }
        Ok(())
    }
}

impl DurableObject for Room {
    fn new(state: State, env: Env) -> Self {
        let lag = test_lag(&env);
        Room {
            state,
            env,
            room: RefCell::new(None),
            log: RefCell::new(None),
            stored: Cell::new((0, 0)),
            flush_due: Cell::new(false),
            reported: Cell::new(0.0),
            rates: RefCell::new(HashMap::new()),
            lag: RefCell::new(lag),
            held: Rc::default(),
        }
    }

    /// A new player: accept their socket for hibernation and wait for hello.
    async fn fetch(&self, _req: Request) -> Result<Response> {
        if self.state.get_websockets().len() >= ROOM_SOCKETS {
            return Response::error("this room has too many connections", 429);
        }
        let pair = WebSocketPair::new()?;
        self.state.accept_web_socket(&pair.server);
        Response::from_websocket(pair.client)
    }

    async fn websocket_message(&self, ws: WebSocket, message: WebSocketIncomingMessage) -> Result<()> {
        let WebSocketIncomingMessage::String(text) = message else { return Ok(()) };
        match ws.deserialize_attachment::<usize>()? {
            // The hello is checked for size only: it is the socket's one
            // message before a seat (or a refusal).
            None if text.len() > relay::MAX_MESSAGE_BYTES => {
                Self::refuse(&ws, &relay::check_message(&mut relay::Rate::default(), 0, text.len()).unwrap_err())
            }
            None => self.hello(&ws, &text).await,
            Some(WATCHER) => self.watcher_says(&ws, &text),
            Some(me) => self.forward(&ws, me, &text).await,
        }
    }

    async fn websocket_close(&self, ws: WebSocket, _code: usize, _reason: String, _clean: bool) -> Result<()> {
        let _ = ws.close(Some(1000), Some("bye"));
        self.gone(&ws).await
    }

    async fn websocket_error(&self, ws: WebSocket, _error: Error) -> Result<()> {
        self.gone(&ws).await
    }

    /// Loading frees ghost seats (after a restart every seat is one, and
    /// the room tells the lobby it is gone). Then: a started room stores
    /// its log and gives up on players who did not come back in time; a
    /// room still listed reports again (its heartbeat), which also sets
    /// the next alarm.
    async fn alarm(&self) -> Result<Response> {
        let Some(mut room) = self.load().await? else { return Response::ok("") };
        if room.started {
            self.load_log().await?;
            self.flush().await?;
            let mut leaves = room.expire(now_ms());
            if let Some(log) = self.log.borrow_mut().as_mut() {
                for leave in &mut leaves {
                    room.stamp(log, leave);
                }
            }
            // A listed room that plays (spectators find it in the lobby)
            // checks in too; `schedule` may then set an earlier alarm.
            let name: Option<String> = self.state.storage().get(NAME).await?;
            let due = now_ms() as f64 - self.reported.get() >= HEARTBEAT.as_millis() as f64;
            if leaves.is_empty() && due && name.is_some_and(|n| room.listing(&n).is_some()) {
                self.save(Some(room.clone())).await?;
            }
            if !leaves.is_empty() {
                self.flush().await?;
                for (p, other) in self.seated() {
                    for leave in &leaves {
                        self.deliver(p, &other, relay::encode(leave));
                    }
                }
                for leave in &leaves {
                    self.tell_watchers(&relay::encode(leave));
                }
                let empty = room.is_empty();
                self.save(if empty { None } else { Some(room.clone()) }).await?;
            }
            self.schedule(&room).await?;
        } else {
            let name: Option<String> = self.state.storage().get(NAME).await?;
            if name.is_some_and(|n| room.listing(&n).is_some()) {
                self.save(Some(room)).await?;
            }
        }
        Response::ok("")
    }
}

/// The lobby: what every room last reported, by name, in its storage as one
/// JSON map `{name: {"listing": .., "at": ms}}`. A listed room reports every
/// `HEARTBEAT`; one not heard from in `STALE_MS` is dropped (it went away
/// without a word, say in a restart, and nobody has woken it since).
#[durable_object]
pub struct Lobby {
    state: State,
    env: Env,
}

const ROOMS: &str = "rooms";
const STALE_MS: f64 = 3.0 * 60.0 * 1000.0;

impl Lobby {
    async fn rooms(&self) -> Result<serde_json::Map<String, Value>> {
        let stored: Option<String> = self.state.storage().get(ROOMS).await?;
        Ok(stored.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
    }

    async fn answer(&self, ws: &WebSocket, text: &str) -> Result<()> {
        let gate = match gate(&self.env) {
            Ok(g) => g,
            Err(e) => return Room::refuse(ws, &relay::error(e)),
        };
        let list = match relay::decode(text) {
            Ok(l) => l,
            Err(e) => return Room::refuse(ws, &relay::error(e)),
        };
        let list = match relay::check_list(&list, &gate, now_secs()) {
            Ok(l) => l,
            Err(refusal) => return Room::refuse(ws, &refusal),
        };
        let now = Date::now().as_millis() as f64;
        let mut rooms = self.rooms().await?;
        let before = rooms.len();
        rooms.retain(|_, r| now - r.get("at").and_then(Value::as_f64).unwrap_or(0.0) < STALE_MS);
        if rooms.len() != before {
            self.state.storage().put(ROOMS, Value::Object(rooms.clone()).to_string()).await?;
        }
        let listed = rooms.values().filter_map(|r| r.get("listing").cloned());
        Room::send(ws, &relay::rooms_message(listed, &list));
        Ok(())
    }
}

impl DurableObject for Lobby {
    fn new(state: State, env: Env) -> Self {
        Lobby { state, env }
    }

    /// A lobby socket from a player, or a report from a room.
    async fn fetch(&self, mut req: Request) -> Result<Response> {
        let upgrade = req.headers().get("Upgrade")?.unwrap_or_default();
        if upgrade.eq_ignore_ascii_case("websocket") {
            // Every lobby socket is in this one object: cap them in all and
            // by address (each is tagged with its address).
            let ip = client_ip(&req);
            if self.state.get_websockets().len() >= relay::MAX_CONNECTIONS {
                return Response::error("the lobby has too many connections; try again later", 503);
            }
            if !ip.is_empty() && self.state.get_websockets_with_tag(&ip).len() >= relay::MAX_PER_IP {
                return Response::error("the lobby has too many connections from your address", 429);
            }
            let pair = WebSocketPair::new()?;
            if ip.is_empty() {
                self.state.accept_web_socket(&pair.server);
            } else {
                self.state.accept_websocket_with_tags(&pair.server, &[&ip]);
            }
            return Response::from_websocket(pair.client);
        }
        let report: Value = serde_json::from_str(&req.text().await?).map_err(|e| Error::RustError(e.to_string()))?;
        let Some(name) = report.get("room").and_then(Value::as_str) else { return Response::error("no room", 400) };
        let mut rooms = self.rooms().await?;
        match report.get("listing").filter(|l| l.is_object()) {
            Some(l) if rooms.contains_key(name) || rooms.len() < LISTED_ROOMS => {
                rooms.insert(name.into(), serde_json::json!({"listing": l, "at": Date::now().as_millis()}));
            }
            Some(_) => {
                console_log!("lobby: not listing room {name}: already {LISTED_ROOMS} rooms");
                return Response::ok("");
            }
            None => {
                rooms.remove(name);
            }
        }
        self.state.storage().put(ROOMS, Value::Object(rooms).to_string()).await?;
        Response::ok("")
    }

    async fn websocket_message(&self, ws: WebSocket, message: WebSocketIncomingMessage) -> Result<()> {
        let WebSocketIncomingMessage::String(text) = message else { return Ok(()) };
        // How fast this socket asks, kept with it (the lobby hibernates
        // between questions).
        let mut rate = ws.deserialize_attachment::<Value>().ok().flatten().map_or_else(relay::Rate::default, |v| relay::Rate::from_json(&v));
        let checked = relay::check_message(&mut rate, now_ms(), text.len());
        ws.serialize_attachment(rate.to_json())?;
        if let Err(refusal) = checked {
            return Room::refuse(&ws, &refusal);
        }
        self.answer(&ws, &text).await
    }

    async fn websocket_close(&self, ws: WebSocket, _code: usize, _reason: String, _clean: bool) -> Result<()> {
        let _ = ws.close(Some(1000), Some("bye"));
        Ok(())
    }
}
