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
//! Secrets and variables (see docs/cloudflare.md):
//! - `RELAY_TOKEN` (secret, optional): players must send this token, like
//!   `gay-engine serve --token`.

use serde_json::Value;
use std::cell::RefCell;
use worker::*;

#[path = "../../../src/relay.rs"]
mod relay;

/// The Worker: route `/<room>` to that room's Durable Object.
#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let upgrade = req.headers().get("Upgrade")?.unwrap_or_default();
    if !upgrade.eq_ignore_ascii_case("websocket") {
        return Response::ok(
            "GAY Engine relay. Players connect with a WebSocket to wss://<this host>/<room>, \
             for example: gay-engine run games/pong --net wss://<this host>/pong-1\n",
        );
    }
    let room = relay::room_of_path(&req.path());
    let stub = env.durable_object("ROOMS")?.id_from_name(&room)?.get_stub()?;
    stub.fetch_with_request(req).await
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
    /// be used again with other settings).
    async fn save(&self, room: Option<relay::Room>) -> Result<()> {
        match &room {
            Some(r) => self.state.storage().put(KEY, r.to_json().to_string()).await?,
            None => {
                self.state.storage().delete(KEY).await?;
            }
        }
        *self.room.borrow_mut() = room;
        Ok(())
    }

    fn token(&self) -> Option<String> {
        self.env.secret("RELAY_TOKEN").ok().map(|s| s.to_string()).filter(|t| !t.is_empty())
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
        let hello = match relay::check_hello(&hello, self.token().as_deref()) {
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
}
