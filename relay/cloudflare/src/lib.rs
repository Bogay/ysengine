//! GAY Engine's multiplayer relay as a Cloudflare Worker.
//!
//! It speaks exactly the protocol of `gay-engine serve` (the messages are
//! listed at the top of src/net.rs), because the rules come from the same
//! file: `src/relay.rs`, included below. Players connect to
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
//! Secrets and variables (see docs/cloudflare.md):
//! - `RELAY_TOKEN` (secret, optional): players must send this token, like
//!   `gay-engine serve --token`.
//! - `JWT_KEY` (secret, optional): player accounts, like `gay-engine serve
//!   --jwt-key`: players must send a login token signed by one of these keys
//!   (src/auth.rs). `JWT_ISSUER` and `JWT_AUDIENCE` (variables, optional)
//!   are the `iss` and `aud` those tokens must name.

use serde_json::Value;
use std::cell::RefCell;
use worker::*;

#[path = "../../../src/relay.rs"]
mod relay;
#[path = "../../../src/auth.rs"]
mod auth;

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
             for example: gay-engine run games/pong --net wss://<this host>/pong-1, \
             or pick a room in its lobby: gay-engine run games/pong --relay wss://<this host>\n",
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
/// holds their number as its attachment, and a socket without one has not
/// said hello yet.
#[durable_object]
pub struct Room {
    state: State,
    env: Env,
    /// The room, read from storage once after each wake-up.
    room: RefCell<Option<relay::Room>>,
}

const KEY: &str = "room";
/// How often a listed room tells the lobby it is still there. The lobby
/// forgets rooms it has not heard from in `STALE_MS`.
const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(60);
/// The room's name, for telling the lobby about it.
const NAME: &str = "name";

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
        // event. A seat whose socket is gone is a ghost: free it and tell the
        // others, as if that player had left. After a plain hibernation wake
        // every seat still has its socket, and nothing changes.
        let seated = self.seated();
        let ghosts: Vec<usize> =
            (0..room.seats.len()).filter(|&i| room.seats[i] && !seated.iter().any(|(p, _)| *p == i)).collect();
        for i in &ghosts {
            if let Some(leave) = room.leave(*i) {
                for (_, other) in &seated {
                    Self::send(other, &leave);
                }
            }
        }
        let room = (!room.is_empty()).then_some(room);
        if !ghosts.is_empty() {
            self.save(room.clone()).await?;
        }
        *self.room.borrow_mut() = room.clone();
        Ok(room)
    }

    /// Remember the room, or forget it once everybody left (so the name can
    /// be used again with other settings), and tell the lobby.
    async fn save(&self, room: Option<relay::Room>) -> Result<()> {
        let name: Option<String> = self.state.storage().get(NAME).await?;
        match &room {
            Some(r) => self.state.storage().put(KEY, r.to_json().to_string()).await?,
            None => {
                self.state.storage().delete(KEY).await?;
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
            if listing.is_some() {
                self.state.storage().set_alarm(HEARTBEAT).await?;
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
            .collect()
    }

    fn send(ws: &WebSocket, v: &Value) {
        let _ = ws.send_with_str(relay::encode(v));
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
        let name = hello.room.clone();
        let mut room = self.load().await?.unwrap_or_else(|| relay::Room::new(&hello));
        let seed = || (js_sys::Math::random() * 2147483648.0) as u64;
        let seated = match room.seat(&name, &hello, seed) {
            Ok(s) => s,
            Err(refusal) => return Self::refuse(ws, &refusal),
        };
        ws.serialize_attachment(seated.me)?;
        self.state.storage().put(NAME, &name).await?;
        self.save(Some(room)).await?;
        Self::send(ws, &seated.welcome);
        if let Some(start) = &seated.start {
            for (_, other) in self.seated() {
                Self::send(&other, start);
            }
            console_log!("room {name} started");
        }
        Ok(())
    }

    /// A player's socket went away: free their seat and tell the others.
    async fn gone(&self, ws: &WebSocket) -> Result<()> {
        let Some(me) = ws.deserialize_attachment::<usize>().ok().flatten() else { return Ok(()) };
        // Only once per socket, whether it closed or failed.
        ws.serialize_attachment(Option::<usize>::None)?;
        let Some(mut room) = self.load().await? else { return Ok(()) };
        if let Some(leave) = room.leave(me) {
            for (p, other) in self.seated() {
                if p != me {
                    Self::send(&other, &leave);
                }
            }
        }
        self.save(if room.is_empty() { None } else { Some(room) }).await
    }
}

impl DurableObject for Room {
    fn new(state: State, env: Env) -> Self {
        Room { state, env, room: RefCell::new(None) }
    }

    /// A new player: accept their socket for hibernation and wait for hello.
    async fn fetch(&self, _req: Request) -> Result<Response> {
        let pair = WebSocketPair::new()?;
        self.state.accept_web_socket(&pair.server);
        Response::from_websocket(pair.client)
    }

    async fn websocket_message(&self, ws: WebSocket, message: WebSocketIncomingMessage) -> Result<()> {
        let WebSocketIncomingMessage::String(text) = message else { return Ok(()) };
        match ws.deserialize_attachment::<usize>()? {
            None => self.hello(&ws, &text).await,
            Some(me) => {
                if let Some(out) = relay::forward(&text, me) {
                    for (p, other) in self.seated() {
                        if p != me {
                            let _ = other.send_with_str(&out);
                        }
                    }
                }
                Ok(())
            }
        }
    }

    async fn websocket_close(&self, ws: WebSocket, _code: usize, _reason: String, _clean: bool) -> Result<()> {
        let _ = ws.close(Some(1000), Some("bye"));
        self.gone(&ws).await
    }

    async fn websocket_error(&self, ws: WebSocket, _error: Error) -> Result<()> {
        self.gone(&ws).await
    }

    /// The heartbeat of a listed room. Loading frees ghost seats (after a
    /// restart every seat is one, and the room tells the lobby it is gone);
    /// a room still listed reports again, which also sets the next alarm.
    async fn alarm(&self) -> Result<Response> {
        if let Some(room) = self.load().await? {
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
            let pair = WebSocketPair::new()?;
            self.state.accept_web_socket(&pair.server);
            return Response::from_websocket(pair.client);
        }
        let report: Value = serde_json::from_str(&req.text().await?).map_err(|e| Error::RustError(e.to_string()))?;
        let Some(name) = report.get("room").and_then(Value::as_str) else { return Response::error("no room", 400) };
        let mut rooms = self.rooms().await?;
        match report.get("listing").filter(|l| l.is_object()) {
            Some(l) => {
                rooms.insert(name.into(), serde_json::json!({"listing": l, "at": Date::now().as_millis()}));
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
        self.answer(&ws, &text).await
    }

    async fn websocket_close(&self, ws: WebSocket, _code: usize, _reason: String, _clean: bool) -> Result<()> {
        let _ = ws.close(Some(1000), Some("bye"));
        Ok(())
    }
}
