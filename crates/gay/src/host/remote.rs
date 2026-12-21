//! A game on another device in the hosts (src/remote/): `{"game" "listen"
//! "id" id}` makes a host that waits for a game to link (`gay run <game>
//! --remote URL`), then talks with it as with a hosted game's process. It
//! updates itself, so the host only polls it and passes on pause, play,
//! step and scene edits; the other effects go as they would to a hosted game.

use super::{Host, Hosts, Proc};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// How often a linked game is asked how it is.
const POLL_EVERY: Duration = Duration::from_millis(100);

impl Hosts {
    /// `{"game" "listen" "id" id "port" p "dir" d "web" true}`: wait for a
    /// remote game on port `p` (src/remote/mod.rs's DEFAULT_PORT; 0 for any).
    /// `dir` is its folder here, when it has one; with `web`, a browser on
    /// the network can play it from there, linked (src/remote/web.rs).
    pub(super) fn listen(&mut self, id: &str, e: &Value) {
        self.dirty = true;
        self.games.remove(id);
        let dir = e.get("dir").and_then(Value::as_str).map(|d| self.resolve(d, true));
        let mut h = Host::new(self.root.join("-"), false, e.clone());
        match &dir {
            Some(Ok(d)) => h.dir = d.clone(),
            Some(Err(problem)) => h.error = Some(problem.clone()),
            None => {}
        }
        let port = match e.get("port") {
            None | Some(Value::Null) => Ok(crate::remote::DEFAULT_PORT),
            Some(p) => p.as_u64().and_then(|p| u16::try_from(p).ok()).ok_or_else(|| format!("game listen: port is a number up to 65535, not {p}")),
        };
        let web = match (e.get("web") == Some(&Value::Bool(true)), &dir) {
            (true, Some(Ok(d))) => Ok(Some(d.clone())),
            (true, _) => Err("game listen: web wants the game's dir".to_string()),
            (false, _) => Ok(None),
        };
        if h.error.is_none() {
            match port.and_then(|p| web.and_then(|w| crate::remote::Listener::start(p, w).map_err(|e| format!("{e:#}")))) {
                Ok(l) => h.remote = Some(l),
                Err(problem) => h.error = Some(problem),
            }
        }
        self.games.insert(id.to_string(), h);
    }
}

impl Host {
    /// A game effect for a remote game. The ones that move a game go to it
    /// as requests; the rest as for a hosted game.
    pub(super) fn remote_effect(&mut self, what: &str, e: &Value) -> bool {
        match what {
            "play" | "pause" => self.send(json!({"op": what})),
            "step" => {
                let n = e.get("ticks").and_then(Value::as_u64).unwrap_or(1);
                self.send(json!({"op": "step", "ticks": n}));
            }
            "scene-edit" => self.send(json!({"op": "scene-edit", "edit": e.get("edit").cloned().unwrap_or(Value::Null)})),
            "state" | "set-state" | "debug" | "profile" | "eval" | "close" => return false,
            other => eprintln!("[host] a remote game can't {other} (it runs on its own device)"),
        }
        true
    }

    /// Take a link the listener got, and ask a linked game how it is (each
    /// time the hosts look, so a turn-based host sees it too: an answer wakes
    /// it). Whether anything changed.
    pub(super) fn remote_advance(&mut self) -> bool {
        let Some(l) = &mut self.remote else { return false };
        if self.proc.is_none() {
            let Some((tx, rx)) = l.take() else { return false };
            self.proc = Some(Proc { child: None, tx: Some(tx), rx });
            self.error = None;
            self.news = true;
            self.polled = None;
        }
        if self.busy() || self.polled.is_some_and(|t| t.elapsed() < POLL_EVERY) {
            return false;
        }
        self.polled = Some(Instant::now());
        self.send(json!({"op": "poll"}));
        true
    }

    /// Its link ended: it waits for the game to link again.
    pub(super) fn unlinked(&mut self) {
        self.proc = None;
        self.playing = false;
        self.sent.clear();
        self.debug = None;
        self.error = None;
        self.news = true;
        self.note(None);
    }

    /// What `input.games` says about a remote game: `remote` (see
    /// `Listener::status`), and "waiting" until a game links.
    pub(super) fn remote_status(&self, s: &mut Value) {
        let Some(l) = &self.remote else { return };
        s["remote"] = l.status();
        if self.proc.is_none() && self.error.is_none() {
            s["status"] = json!("waiting");
        }
    }
}
