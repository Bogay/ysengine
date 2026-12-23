//! The controlling end of a remote link for a program: a script's `remote`
//! asks (`gay script`, docs/scripts.md) listen for a game on another
//! device or in a browser, send it requests and wait for each reply. The
//! editor's hosts do the same from a game's effects (src/host/remote.rs).

use super::Listener;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long an ask waits for a game to link and answer, unless it says.
const TIMEOUT: Duration = Duration::from_secs(30);
/// The longest an ask may say.
const MAX_TIMEOUT: f64 = 3600.0;

/// A listener and the link it has, if a game has made one.
pub(crate) struct Client {
    listener: Listener,
    link: Option<(Sender<String>, Receiver<Option<String>>)>,
}

impl Client {
    /// Listen on `port` (0: any free one) for a game. `dir` is the game's
    /// folder here: its changed text files go to the linked game, and with
    /// `web` a browser can play it from this port, linked.
    pub(crate) fn listen(port: u16, dir: Option<PathBuf>, web: bool) -> Result<Client, String> {
        let listener = Listener::start(port, dir, web).map_err(|e| format!("{e:#}"))?;
        Ok(Client { listener, link: None })
    }

    /// How a game reaches it: `{"port" "token" "urls" [..] "linked"}`, with
    /// `"play"` (the page's address) when it serves the browser build.
    pub(crate) fn status(&self) -> Value {
        let mut s = self.listener.status();
        if let Some(o) = s.as_object_mut() {
            o.remove("qr");
        }
        s
    }

    /// Send `req` to the linked game and wait for its reply, first for a
    /// game to link when none has. A link that ends meanwhile, or no reply
    /// within `timeout`, is an error.
    pub(crate) fn ask(&mut self, req: &Value, timeout: Duration) -> Result<Value, String> {
        let until = Instant::now() + timeout;
        loop {
            // A game that linked again (its page reloaded) takes the old link's place.
            if let Some(link) = self.listener.take() {
                self.link = Some(link);
            }
            if self.link.is_some() {
                break;
            }
            if Instant::now() >= until {
                return Err(format!("no game linked within {} s", timeout.as_secs_f64()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let (to, from) = self.link.as_ref().expect("a link");
        // What an older request left unread is not this one's reply.
        while from.try_recv().is_ok() {}
        if to.send(req.to_string()).is_err() {
            self.link = None;
            return Err("the link to the game ended".into());
        }
        match from.recv_timeout(until.saturating_duration_since(Instant::now())) {
            // The game is on another machine: outside input.
            Ok(Some(text)) => gay_formats::load::load::<gay_formats::load::RemoteMessage>(&text).map(|m| Value::Object(m.0)).map_err(|e| format!("the game's reply: {e}")),
            Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                self.link = None;
                Err("the link to the game ended".into())
            }
            Err(RecvTimeoutError::Timeout) => Err(format!("the game did not answer within {} s", timeout.as_secs_f64())),
        }
    }
}

/// The script's listener (one at a time).
static CLIENT: Mutex<Option<Client>> = Mutex::new(None);

/// A script's `{"remote" {"op" ..}}` ask (crates/gay-devtools/src/script.rs
/// leaves the kind to the binary): None for another kind of ask.
///
///   {"op" "listen" "port" p "dir" d "web" true}   start listening: the status
///   {"op" "status"}                                the status now
///   {"op" "ask" "req" {..} "timeout" secs}         the game's reply to `req`
///   {"op" "close"}                                 stop listening: nil
pub(crate) fn script_ask(kind: &str, body: &Value) -> Option<Result<Value, String>> {
    if kind != "remote" {
        return None;
    }
    let mut client = CLIENT.lock().unwrap_or_else(|e| e.into_inner());
    let op = body.get("op").and_then(Value::as_str).unwrap_or("");
    Some(match op {
        "listen" => {
            // The old listener goes first, so its port is free again.
            *client = None;
            let port = match body.get("port") {
                None | Some(Value::Null) => Ok(0),
                Some(p) => p.as_u64().and_then(|p| u16::try_from(p).ok()).ok_or_else(|| format!("remote-listen: port is a number up to 65535, not {p}")),
            };
            let dir = body.get("dir").and_then(Value::as_str).map(PathBuf::from);
            let web = body.get("web") == Some(&Value::Bool(true));
            match (port, web && dir.is_none()) {
                (Err(e), _) => Err(e),
                (_, true) => Err("remote-listen: web wants the game's dir".into()),
                (Ok(port), _) => Client::listen(port, dir, web).map(|c| {
                    let s = c.status();
                    *client = Some(c);
                    s
                }),
            }
        }
        "status" => client.as_ref().map(Client::status).ok_or_else(|| "remote: nothing listens (remote-listen first)".into()),
        "ask" => {
            let secs = match body.get("timeout") {
                None | Some(Value::Null) => Ok(TIMEOUT.as_secs_f64()),
                Some(t) => t.as_f64().filter(|t| *t > 0.0 && *t <= MAX_TIMEOUT).ok_or_else(|| format!("remote-ask: timeout is seconds, up to {MAX_TIMEOUT}, not {t}")),
            };
            match (client.as_mut(), secs, body.get("req")) {
                (None, _, _) => Err("remote: nothing listens (remote-listen first)".into()),
                (_, Err(e), _) => Err(e),
                (Some(c), Ok(secs), Some(req @ Value::Object(_))) => c.ask(req, Duration::from_secs_f64(secs)),
                (_, _, other) => Err(format!("remote-ask: a request is a map like {{\"op\" \"state\"}}, not {}", other.unwrap_or(&Value::Null))),
            }
        }
        "close" => {
            *client = None;
            Ok(Value::Null)
        }
        other => Err(format!("remote: unknown op {other:?} (listen, status, ask, close)")),
    })
}
