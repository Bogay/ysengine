//! A game launched in a window of its own (crates/gay/src/launch.rs) talks with the
//! game that launched it over its stdin and stdout, as a hosted game does
//! (crates/gay/src/host.rs), but keeps its own window, clock and input.
//!
//! Requests come on stdin, one JSON object a line:
//! - `{"op" "send" "message" m}`: `m` goes to its next update as
//!   `input.from-host` (a list, as for a hosted game);
//! - `{"op" "pause"}` / `{"op" "play"}`: it stops updating and starts again;
//! - `{"op" "state"}` (or with `"paths" {name path ..}`): it replies with its
//!   state;
//! - `{"op" "close"}`: it quits, as a `quit` effect would.
//!
//! Replies go to stdout as lines starting with [`MARK`] then a JSON object:
//! `{"messages" [..]}` with its `to-host` effects, `{"state" s}`, `{"error"
//! why}`. Every other stdout line is the game's own output, which the
//! launcher shows. When stdin closes (the launcher quit, crashed or was
//! killed) the game ends, on every system.

use serde_json::{Value, json};
use std::io::BufRead;
use std::sync::mpsc;

/// Set in a launched game's environment: it reads requests on stdin.
pub const ENV: &str = "GAY_LAUNCHED";

/// The start of a reply line on stdout.
pub const MARK: &str = "@gay-window ";

/// What the app does for a request (see [`Link::poll`]).
#[derive(Debug, PartialEq)]
pub enum Ask {
    /// Reply with the state (all of it, or these paths).
    State(Option<Value>),
    Close,
}

/// The launched game's end of the link.
pub struct Link {
    rx: mpsc::Receiver<Value>,
    /// Messages for the next update's `from-host`.
    pub inbox: Vec<Value>,
    /// Paused by the launcher.
    pub held: bool,
}

impl Link {
    /// In a launched game ([`ENV`] set): read requests from stdin on a
    /// thread, and end the process when stdin closes. None otherwise.
    pub fn start() -> Option<Link> {
        std::env::var_os(ENV)?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if line.trim().is_empty() {
                    continue;
                }
                match gay_formats::load::trusted_json(&line) {
                    Ok(v) => {
                        if tx.send(v).is_err() {
                            break;
                        }
                    }
                    Err(e) => reply(&json!({"error": format!("a request that is not JSON: {e}")})),
                }
            }
            eprintln!("[launch] the launcher is gone: closing");
            std::process::exit(0);
        });
        Some(Link::from(rx))
    }

    fn from(rx: mpsc::Receiver<Value>) -> Link {
        Link { rx, inbox: Vec::new(), held: false }
    }

    /// Take the requests that came: messages go to the inbox and pauses
    /// to `held` here; what the app must answer comes back.
    pub fn poll(&mut self) -> Vec<Ask> {
        let mut out = Vec::new();
        while let Ok(req) = self.rx.try_recv() {
            match req.get("op").and_then(Value::as_str).unwrap_or("") {
                "send" => self.inbox.push(req.get("message").cloned().unwrap_or(Value::Null)),
                "pause" => self.held = true,
                "play" => self.held = false,
                "state" => out.push(Ask::State(req.get("paths").filter(|p| p.is_object()).cloned())),
                "close" => out.push(Ask::Close),
                other => reply(&json!({"error": format!("a launched game answers send, pause, play, state and close, not {other:?}")})),
            }
        }
        out
    }

    /// The `to-host` effects of an update, sent to the launcher.
    pub fn send_messages(&self, fx: &[Value]) {
        let msgs: Vec<Value> = fx.iter().filter_map(|e| e.get("to-host").cloned()).collect();
        if !msgs.is_empty() {
            reply(&json!({"messages": msgs}));
        }
    }
}

/// Write one reply line.
pub fn reply(v: &Value) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{MARK}{v}");
    let _ = out.flush();
}

/// A reply in a line of a launched game's stdout, if it is one.
pub fn read_reply(line: &str) -> Option<Value> {
    gay_formats::load::trusted_json(line.strip_prefix(MARK)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_become_inbox_pauses_and_asks() {
        let (tx, rx) = mpsc::channel();
        let mut l = Link::from(rx);
        for r in [
            json!({"op": "send", "message": "ping"}),
            json!({"op": "pause"}),
            json!({"op": "state", "paths": {"x": ["x"]}}),
            json!({"op": "send", "message": {"n": 2}}),
            json!({"op": "close"}),
        ] {
            tx.send(r).unwrap();
        }
        assert_eq!(l.poll(), vec![Ask::State(Some(json!({"x": ["x"]}))), Ask::Close]);
        assert_eq!(l.inbox, vec![json!("ping"), json!({"n": 2})]);
        assert!(l.held);
        tx.send(json!({"op": "play"})).unwrap();
        tx.send(json!({"op": "state"})).unwrap();
        assert_eq!(l.poll(), vec![Ask::State(None)]);
        assert!(!l.held);
    }

    #[test]
    fn replies_are_marked_lines() {
        assert_eq!(read_reply(&format!("{MARK}{}", json!({"messages": [1]}))), Some(json!({"messages": [1]})));
        assert_eq!(read_reply("[log] hello"), None);
    }
}
