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
/// How often an idle link gets a `poll`. A page ends a link that brought
/// it nothing for 8 s (web/remote.js SILENT_MS; it sees no pings), and a
/// script may do something else for longer than that between two asks.
pub(crate) const KEEP_EVERY: Duration = Duration::from_secs(2);
/// How long the end of a client waits for its last message to go out.
const LAST_WORD: Duration = Duration::from_secs(1);
/// How long a `poll` waits for its reply.
const KEEP_WAIT: Duration = Duration::from_secs(5);

/// A listener and the link it has, if a game has made one.
pub(crate) struct Client {
    listener: Listener,
    link: Option<(Sender<String>, Receiver<Option<String>>)>,
    /// How many games have linked so far.
    links: u64,
}

impl Client {
    /// Listen on `port` (0: any free one) for a game. `dir` is the game's
    /// folder here: its changed text files go to the linked game, and with
    /// `web` a browser can play it from this port, linked.
    pub(crate) fn listen(port: u16, dir: Option<PathBuf>, web: bool) -> Result<Client, String> {
        let listener = Listener::start(port, dir, web).map_err(|e| format!("{e:#}"))?;
        Ok(Client { listener, link: None, links: 0 })
    }

    /// Listen for a game of `dir`, in a browser too, telling other devices `address` (see
    /// `Listener::start_as`).
    pub(crate) fn listen_as(address: &str, port: u16, dir: PathBuf) -> Result<Client, String> {
        let listener = Listener::start_as(address, port, Some(dir)).map_err(|e| format!("{e:#}"))?;
        Ok(Client { listener, link: None, links: 0 })
    }

    /// Listen on any free port for a game on this machine only.
    pub(crate) fn listen_here() -> Result<Client, String> {
        let listener = Listener::start_here().map_err(|e| format!("{e:#}"))?;
        Ok(Client { listener, link: None, links: 0 })
    }

    /// The number of the link there is now, taking one a game has made since: it changes when a
    /// game links again. None without one.
    pub(crate) fn linked(&mut self) -> Option<u64> {
        // A game that linked again (its page reloaded) takes the old link's place.
        if let Some(link) = self.listener.take() {
            self.link = Some(link);
            self.links += 1;
        }
        self.link.as_ref().map(|_| self.links)
    }

    /// See `Listener::changed_files`.
    pub(crate) fn changed_files(&mut self) -> Option<Value> {
        self.listener.changed_files()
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

    #[cfg(not(feature = "remote"))]
    pub(crate) fn qr(&self) -> Option<String> {
        None
    }

    /// The `play` address as a QR code to print, for a phone's camera.
    #[cfg(feature = "remote")]
    pub(crate) fn qr(&self) -> Option<String> {
        let s = self.listener.status();
        let rows: Vec<&str> = s["qr"].as_array()?.iter().filter_map(Value::as_str).collect();
        (!rows.is_empty()).then(|| super::qr::text(&rows))
    }

    /// Send `req` to the linked game and wait for its reply, first for a
    /// game to link when none has. A link that ends meanwhile, or no reply
    /// within `timeout`, is an error.
    pub(crate) fn ask(&mut self, req: &Value, timeout: Duration) -> Result<Value, String> {
        let until = Instant::now() + timeout;
        loop {
            if self.linked().is_some() {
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

    /// Keep an idle link alive: a `poll`, and its reply read here, so it is
    /// never taken for a later request's. Whoever owns a client calls this
    /// every [`KEEP_EVERY`] between asks; with no game linked it does nothing.
    pub(crate) fn keep(&mut self) {
        if self.linked().is_some() {
            let _ = self.ask(&serde_json::json!({"op": "poll"}), KEEP_WAIT);
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.end();
    }
}

impl Client {
    /// Tell the linked game that this end is done, so it doesn't dial again: the next listener has
    /// another token. The drop does it too.
    pub(crate) fn end(&mut self) {
        let Some((to, from)) = self.link.take() else { return };
        if to.send(serde_json::json!({"op": "close"}).to_string()).is_err() {
            return;
        }
        drop(to);
        // The link's thread sends it, and says None at its end: the process may be about to exit.
        let until = Instant::now() + LAST_WORD;
        while let Ok(Some(_)) = from.recv_timeout(until.saturating_duration_since(Instant::now())) {}
    }
}

/// The script's listener (one at a time).
static CLIENT: Mutex<Option<Client>> = Mutex::new(None);

/// Start the thread that keeps the script's link alive between its asks
/// (once). An ask holds the lock while it waits, so a poll never runs
/// beside one.
fn keep_alive() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(KEEP_EVERY);
            if let Ok(mut client) = CLIENT.try_lock()
                && let Some(c) = client.as_mut()
            {
                c.keep();
            }
        });
    });
}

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
                    keep_alive();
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An idle link gets a poll, and the poll's reply is read with it: the
    /// next request gets its own.
    #[test]
    fn an_idle_link_is_kept_with_a_poll() {
        let mut c = Client::listen(0, None, false).unwrap();
        // Nothing linked: nothing is sent.
        c.keep();
        assert!(c.link.is_none());
        let (to_game, game_in) = std::sync::mpsc::channel::<String>();
        let (game_out, from_game) = std::sync::mpsc::channel::<Option<String>>();
        c.link = Some((to_game, from_game));
        let game = std::thread::spawn(move || {
            let mut got = Vec::new();
            for (n, req) in game_in.iter().enumerate() {
                let req: Value = serde_json::from_str(&req).unwrap();
                got.push(req["op"].as_str().unwrap().to_string());
                game_out.send(Some(json!({"tick": n, "was": req["op"]}).to_string())).unwrap();
            }
            got
        });
        c.keep();
        let r = c.ask(&json!({"op": "state"}), Duration::from_secs(5)).unwrap();
        assert_eq!((r["tick"].as_u64(), r["was"].as_str()), (Some(1), Some("state")));
        drop(c);
        assert_eq!(game.join().unwrap(), ["poll", "state", "close"]);
    }
}
