//! The game's end of a remote link (`gay run <game> --remote URL`, src/remote/mod.rs):
//! a thread dials the editor, again every few seconds while it can't or
//! after the link drops, and the app answers what comes (src/app/remote.rs).

use super::wire;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

/// How long to wait before dialling again.
const AGAIN: Duration = Duration::from_secs(3);

/// The most log lines kept between two of the editor's requests.
const MAX_LOGS: usize = 1000;

pub(crate) struct Remote {
    /// The editor's requests; None when a link ended.
    requests: Receiver<Option<String>>,
    replies: Sender<String>,
    /// Linked now.
    linked: bool,
    /// Paused by the editor.
    held: bool,
    /// Its `log` effects since the last reply (while linked).
    logs: Vec<Value>,
}

impl Remote {
    /// Dial the editor at `url` (ws://PC:PORT/?token=TOKEN) on a thread of
    /// its own; the game starts at once, linked or not.
    pub(crate) fn connect(url: &str) -> Result<Remote> {
        let Some(rest) = url.strip_prefix("ws://").or_else(|| url.strip_prefix("wss://")) else {
            bail!("--remote wants the address the editor shows (ws://PC:PORT/?token=...), not {url:?}")
        };
        let shown = rest.split(['/', '?']).next().unwrap_or(rest).to_string();
        let url = url.to_string();
        let (incoming, requests) = mpsc::channel();
        let (replies, outgoing) = mpsc::channel::<String>();
        std::thread::Builder::new().name("remote-link".into()).spawn(move || {
            let mut said = String::new();
            loop {
                match tungstenite::connect(&url) {
                    Ok((ws, _)) => {
                        let tcp = match ws.get_ref() {
                            tungstenite::stream::MaybeTlsStream::Plain(s) => s,
                            tungstenite::stream::MaybeTlsStream::Rustls(s) => s.get_ref(),
                            _ => break,
                        };
                        if tcp.set_read_timeout(Some(wire::TICK)).is_ok() {
                            println!("[remote] linked to the editor at {shown}");
                            said.clear();
                            // Replies for a link that ended don't go to the next.
                            while outgoing.try_recv().is_ok() {}
                            wire::pump(ws, &outgoing, &incoming);
                            println!("[remote] the link to {shown} ended; dialling again");
                        }
                    }
                    Err(e) => {
                        let why = match &e {
                            tungstenite::Error::Http(r) if r.status() == 403 => "the editor turned the token away (a wrong or old one: use the address it shows now)".to_string(),
                            tungstenite::Error::Http(r) if r.status() == 409 => "another game is linked to that editor".to_string(),
                            e => e.to_string(),
                        };
                        if why != said {
                            eprintln!("[remote] can't link to {shown}: {why}; trying again every {} s", AGAIN.as_secs());
                            said = why;
                        }
                    }
                }
                // The game closed: stop dialling.
                if incoming.send(None).is_err() {
                    break;
                }
                std::thread::sleep(AGAIN);
            }
        })?;
        Ok(Remote { requests, replies, linked: false, held: false, logs: Vec::new() })
    }

    /// The requests that came, parsed. When a link ends the game goes on
    /// playing. A request that is not JSON is answered here.
    pub(crate) fn poll(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(msg) = self.requests.try_recv() {
            let Some(text) = msg else {
                // Its end, or a dial that failed: nobody holds the game now.
                self.linked = false;
                self.held = false;
                self.logs.clear();
                continue;
            };
            self.linked = true;
            // The editor's requests: GAY Engine itself on the other end.
            match crate::load::trusted_json(&text) {
                Ok(v) => out.push(v),
                Err(e) => self.reply(json!({"problem": format!("bad request: {e}")})),
            }
        }
        out
    }

    pub(crate) fn reply(&self, reply: Value) {
        let _ = self.replies.send(reply.to_string());
    }

    pub(crate) fn held(&self) -> bool {
        self.held
    }

    pub(crate) fn set_held(&mut self, held: bool) {
        self.held = held;
    }

    /// Keep an update's `log` effects for the editor, while linked.
    pub(crate) fn note(&mut self, fx: &[Value], tick: u64) {
        if !self.linked {
            return;
        }
        for m in fx.iter().filter_map(|e| e.get("log")) {
            self.logs.push(json!({"tick": tick, "text": crate::host::ops::log_text(m)}));
        }
        if self.logs.len() > MAX_LOGS {
            self.logs.drain(..self.logs.len() - MAX_LOGS);
        }
    }

    pub(crate) fn take_logs(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.logs)
    }
}
