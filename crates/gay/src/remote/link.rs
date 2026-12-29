//! The game's end of a remote link (`gay run <game> --remote URL`, src/remote/mod.rs):
//! a thread dials the editor, again every few seconds while it can't or
//! after the link drops, and the app answers what comes (src/app/remote.rs).

use super::wire;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

/// How long to wait before dialling again, and for the editor to answer a dial.
const AGAIN: Duration = Duration::from_secs(3);

/// The most log lines kept between two of the editor's requests.
const MAX_LOGS: usize = 1000;

pub(crate) struct Remote {
    /// The editor's requests, by the link they came on; None when a link ended.
    requests: Receiver<(u64, Option<String>)>,
    /// Replies, by the link of the request they answer: one for an older
    /// link is dropped, so the editor pairs each reply with its request.
    replies: Sender<(u64, String)>,
    /// The link the last request came on.
    link: u64,
    /// The editor is done (`close`): the thread dials no more.
    over: Arc<AtomicBool>,
    /// Linked now.
    linked: bool,
    /// Paused by the editor.
    held: bool,
    /// Its `log` effects since the last reply (while linked).
    logs: Vec<Value>,
    /// The files the editor sent (src/remote/sync.rs), laid over its folder.
    files: serde_json::Map<String, Value>,
}

impl Remote {
    /// Dial the editor at `url` (ws://PC:PORT/?token=TOKEN) on a thread of
    /// its own; the game starts at once, linked or not.
    pub(crate) fn connect(url: &str) -> Result<Remote> {
        let Some(rest) = url.strip_prefix("ws://") else {
            bail!("--remote wants the address the editor shows (ws://PC:PORT/?token=...), not {url:?}")
        };
        let shown = rest.split(['/', '?']).next().unwrap_or(rest).to_string();
        if shown.is_empty() {
            bail!("--remote {url:?} names no machine");
        }
        let url = url.to_string();
        let (incoming, requests) = mpsc::channel();
        let (replies, outgoing) = mpsc::channel::<(u64, String)>();
        let over = Arc::new(AtomicBool::new(false));
        let done = over.clone();
        std::thread::Builder::new().name("remote-link".into()).spawn(move || {
            let mut said = String::new();
            for n in 1u64.. {
                match dial(&url, &shown) {
                    Ok(ws) => {
                        println!("[remote] linked to the editor at {shown}");
                        said.clear();
                        let send = |m: Option<String>| incoming.send((n, m)).is_ok();
                        wire::pump(ws, &outgoing, |(link, line)| (link == n).then_some(line), send);
                    }
                    Err(e) => {
                        let why = format!("{e:#}");
                        if why != said {
                            eprintln!("[remote] can't link to {shown}: {why}; trying again every {} s", AGAIN.as_secs());
                            said = why;
                        }
                    }
                }
                // Nobody holds the game now; and when the game has closed, stop.
                if incoming.send((n, None)).is_err() {
                    break;
                }
                std::thread::sleep(AGAIN);
                if done.load(Ordering::Relaxed) {
                    println!("[remote] the session with {shown} has ended: the game is all yours");
                    break;
                }
                if said.is_empty() {
                    println!("[remote] the link to {shown} ended; dialling again");
                }
            }
        })?;
        Ok(Remote { requests, replies, link: 0, over, linked: false, held: false, logs: Vec::new(), files: Default::default() })
    }

    /// The requests that came, parsed (in crates/gay-formats/src/load.rs: they
    /// come from another machine). When a link ends the game goes on playing,
    /// unheld, and its requests not yet taken are dropped. A request that is
    /// not JSON is answered here.
    pub(crate) fn poll(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok((link, msg)) = self.requests.try_recv() {
            self.link = link;
            let Some(text) = msg else {
                self.linked = false;
                self.held = false;
                self.logs.clear();
                out.clear();
                continue;
            };
            self.linked = true;
            match gay_formats::load::load::<gay_formats::load::RemoteMessage>(&text) {
                Ok(m) => {
                    // Here, since the link's end may follow at once and drop what is in `out`.
                    if m.0.get("op").and_then(Value::as_str) == Some("close") {
                        self.finish();
                    }
                    out.push(Value::Object(m.0));
                }
                Err(e) => self.reply(json!({"problem": format!("bad request: {e}")})),
            }
        }
        out
    }

    pub(crate) fn reply(&self, reply: Value) {
        let _ = self.replies.send((self.link, reply.to_string()));
    }

    /// The number of the link the last request came on; None once it ended.
    pub(crate) fn link(&self) -> Option<u64> {
        self.linked.then_some(self.link)
    }

    /// Did the editor say that it is done (`close`)?
    #[cfg(test)]
    pub(crate) fn over(&self) -> bool {
        self.over.load(Ordering::Relaxed)
    }

    pub(crate) fn held(&self) -> bool {
        self.held
    }

    /// The editor is done: don't dial again once the link ends.
    fn finish(&mut self) {
        self.held = false;
        self.over.store(true, Ordering::Relaxed);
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

    /// Every file the editor has sent, with these (`{"path" "text"}`) over
    /// the ones before. They stay when a link ends: the game keeps the code
    /// it runs.
    /// They are checked first (paths in the folder, text, 16 MB in all), and
    /// a plugin's manifest is refused: a source plugin's names a program for
    /// this machine to run, which an editor must not change.
    pub(crate) fn merge_files(&mut self, files: &Value) -> Result<Value, String> {
        let new = gay_core::platform::parse_mem_files(files)?;
        if let Some(p) = new.keys().find(|p| runs_a_program(p)) {
            return Err(format!("files: {p} isn't taken over a link (a plugin's manifest can name a program to run)"));
        }
        let mut all = self.files.clone();
        all.extend(new.into_iter().map(|(k, v)| (k, Value::String(v))));
        let all = Value::Object(all);
        gay_core::platform::parse_mem_files(&all)?;
        self.files = all.as_object().cloned().unwrap_or_default();
        Ok(all)
    }
}

/// A plugin's manifest (`plugins/<name>/plugin.yaml`), which sent files never replace.
pub(crate) fn runs_a_program(path: &str) -> bool {
    path.strip_prefix("plugins/").and_then(|p| p.strip_suffix(gay_formats::plugin_manifest::FILE)).is_some_and(|name| name.ends_with('/'))
}

/// One dial: a TCP connection that gives up after `AGAIN` (a firewall that
/// drops it would otherwise hold the dial for minutes), then the handshake.
fn dial(url: &str, shown: &str) -> Result<tungstenite::WebSocket<TcpStream>> {
    let addr = shown.to_socket_addrs()?.next().context("no address for that name")?;
    let tcp = TcpStream::connect_timeout(&addr, AGAIN)?;
    tcp.set_read_timeout(Some(AGAIN))?;
    let (ws, _) = tungstenite::client(url, tcp).map_err(|e| match &e {
        tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) if r.status() == 403 => {
            anyhow!("the editor turned the token away (a wrong or old one: use the address it shows now)")
        }
        tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) if r.status() == 409 => anyhow!("another game is linked to that editor"),
        e => anyhow!("{e}"),
    })?;
    ws.get_ref().set_read_timeout(Some(wire::TICK))?;
    Ok(ws)
}

/// What came of dialling an editor window on this machine.
pub(crate) enum Join {
    /// Requests go out on the sender, replies (None when the link ends) come in on the receiver.
    Linked(Sender<String>, Receiver<Option<String>>),
    /// Nothing listens on that port.
    Gone,
    Refused(String),
}

/// Dial the editor window that listens on `port` of this machine (src/app/agent.rs), once.
pub(crate) fn join(port: u16, token: &str) -> Join {
    let addr = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
    let linked = TcpStream::connect_timeout(&addr, AGAIN).and_then(|tcp| tcp.set_read_timeout(Some(AGAIN)).map(|()| tcp));
    let tcp = match linked {
        Ok(tcp) => tcp,
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Join::Gone,
        Err(e) => return Join::Refused(format!("the editor's window can't be reached: {e}")),
    };
    let ws = match tungstenite::client(format!("ws://{addr}/?token={token}"), tcp) {
        Ok((ws, _)) => ws,
        Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r))) if r.status() == 409 => {
            return Join::Refused("another agent is connected to the editor's window, which takes one at a time".into());
        }
        // Another program may have the port now.
        Err(e) => return Join::Refused(format!("the editor's window turned the link away: {e}")),
    };
    if let Err(e) = ws.get_ref().set_read_timeout(Some(wire::TICK)) {
        return Join::Refused(e.to_string());
    }
    let (requests, outgoing) = mpsc::channel::<String>();
    let (incoming, replies) = mpsc::channel();
    let run = move || wire::pump(ws, &outgoing, Some, |m| incoming.send(m).is_ok());
    std::thread::spawn(run);
    Join::Linked(requests, replies)
}
