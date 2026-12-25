//! `gay mcp --window` and `--listen`: the session's game is one that links to this process
//! (src/remote/), in a window that this starts or on another device. The session speaks to it as to
//! the process of [`super::play`]; this turns its requests into the link's.
//!
//! The linked game is started again with `"record" true` (src/remote/kept.rs), so it stands still
//! between calls and gives the input of every update, also of those a person plays. A recording is
//! checked on a game without a window here, begun with the saves and languages of the linked one.

use crate::remote::client::{Client, KEEP_EVERY};
use base64::Engine as _;
use gay_mcp::child::{LastWords, Processes};
use gay_mcp::{Host, Link, Place};
use serde_json::{Map, Value, json};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

/// The longest wait for a reply, besides the time a step takes at the game's own speed.
const PATIENCE: Duration = Duration::from_secs(120);
/// The longest wait for the window's game to link.
const OPENING: Duration = Duration::from_secs(60);

pub(super) struct Linked {
    /// Starts games without a window, to check recordings and to look into the game's files.
    here: Processes,
    far: Arc<Mutex<Far>>,
    place: Place,
}

impl Linked {
    pub(super) fn new(here: Processes, place: Place, port: u16, address: Option<&str>) -> Result<Linked, String> {
        let client = match (place, address) {
            (Place::Away, Some(a)) => Client::listen_as(a, port, here.dir.clone())?,
            (Place::Away, None) => Client::listen(port, Some(here.dir.clone()), true)?,
            _ => Client::listen_here()?,
        };
        let far = Far { client, window: None, place, live: here.live, seed: 1, link: None, start: Value::Null, agent: Value::Null, rate: 0, crashed: false, idle: Map::new() };
        let linked = Linked { here, far: Arc::new(Mutex::new(far)), place };
        if place == Place::Away {
            // For who starts it by hand; an agent has the `link` tool.
            let at = linked.address(true);
            let text = |k: &str| at[k].as_str().unwrap_or("").to_string();
            eprintln!("{}\nopen {}\nor start the game on the other device with: {}", text("qr"), text("page"), text("run"));
            keep_alive(Arc::downgrade(&linked.far));
        }
        Ok(linked)
    }

    fn far(&self) -> MutexGuard<'_, Far> {
        self.far.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The game's process in a window, unless it is there.
    fn window(&self) -> Result<(), String> {
        let mut far = self.far();
        if far.window.as_mut().is_some_and(Window::runs) {
            return Ok(());
        }
        far.window = None;
        let url = own_url(&far.client);
        let mut child = Command::new(&self.here.program)
            .arg("run")
            .arg(&self.here.dir)
            .args(["--remote", &url])
            // As a game launched by another: it ends when its stdin does, so with this process.
            .env(crate::window_link::ENV, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("opening the game's window: {e}"))?;
        let (Some(stdin), Some(err)) = (child.stdin.take(), child.stderr.take()) else {
            return Err("opening the game's window: no pipes to it".into());
        };
        let mut w = Window { child, stdin: Some(stdin), said: LastWords::of(err) };
        let (was, since) = (far.link, Instant::now());
        while far.client.linked().is_none_or(|l| Some(l) == was) {
            if !w.runs() {
                return Err(w.ended());
            }
            if since.elapsed() > OPENING {
                return Err(format!("the game's window did not answer for {} seconds", OPENING.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        far.window = Some(w);
        Ok(())
    }
}

impl Host for Linked {
    fn open(&mut self, seed: u64, again: bool) -> Result<Box<dyn Link>, String> {
        if again {
            let mut game = self.here.open(seed, true)?;
            let start = self.far().start.clone();
            game.ask(&json!({"op": "begin", "saves": start["saves"], "locales": start["locales"], "platform": start["platform"], "params": start["params"]}))?;
            return Ok(game);
        }
        // What the files here say of the game: its title, its keys and the names of its tools.
        let about = self.here.open(seed, true)?.ask(&json!({"op": "about"}))?;
        if self.place == Place::Window {
            self.window()?;
        }
        let mut far = self.far();
        (far.seed, far.link, far.agent) = (seed, None, about["agent"].clone());
        drop(far);
        Ok(Box::new(Game { far: self.far.clone(), about: Some(about) }))
    }

    fn dir(&self) -> &Path {
        &self.here.dir
    }

    fn place(&self) -> Place {
        self.place
    }

    fn address(&self, qr: bool) -> Value {
        let far = self.far();
        let s = far.client.status();
        let mut out = json!({"linked": s["linked"], "run": format!("gay run . --remote '{}'", s["urls"][0].as_str().unwrap_or(""))});
        for (k, v) in [("page", s.get("play").cloned()), ("refused", s.get("refused").cloned()), ("qr", far.client.qr().filter(|_| qr).map(Value::from))] {
            if let Some(v) = v {
                out[k] = v;
            }
        }
        out
    }
}

impl Drop for Linked {
    /// Say goodbye here, not when the last `Arc` goes: [`keep_alive`]'s thread may hold one for its
    /// `poll`, and the process would end before that thread had told the game.
    fn drop(&mut self) {
        self.far().client.end();
    }
}

/// The address for a game on this machine, the last one.
fn own_url(client: &Client) -> String {
    client.status()["urls"].as_array().and_then(|u| u.last()).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Ask the linked game something every few seconds while the agent thinks: a page ends a link that
/// is silent (web/remote.js). A request holds the lock, so nothing goes out beside one.
fn keep_alive(far: Weak<Mutex<Far>>) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(KEEP_EVERY);
            let Some(far) = far.upgrade() else { return };
            if let Ok(mut far) = far.try_lock() {
                far.keep();
            }
        }
    });
}

struct Window {
    child: Child,
    stdin: Option<ChildStdin>,
    said: LastWords,
}

impl Window {
    fn runs(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn ended(&mut self) -> String {
        match self.child.wait() {
            Ok(s) if s.success() => "the game's window was closed".into(),
            how => format!("the game's window ended ({}): {}", how.map_or_else(|e| e.to_string(), |s| s.to_string()), self.said.take()),
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The session's link to the game: `about` is what its files here said, for the first answer.
struct Game {
    far: Arc<Mutex<Far>>,
    about: Option<Value>,
}

impl Link for Game {
    fn ask(&mut self, req: &Value) -> Result<Value, String> {
        let mut far = self.far.lock().unwrap_or_else(|e| e.into_inner());
        let now = far.ask(req)?;
        let Some(mut about) = self.about.take() else { return Ok(now) };
        for (k, v) in now.as_object().into_iter().flatten().filter(|(k, _)| *k != "problem") {
            about[k] = v.clone();
        }
        Ok(about)
    }

    fn crashed(&self) -> bool {
        self.far.lock().unwrap_or_else(|e| e.into_inner()).crashed
    }
}

/// The other end of the link.
struct Far {
    client: Client,
    window: Option<Window>,
    place: Place,
    live: bool,
    seed: u64,
    /// The link on which the game was started for this session; None when it has to be.
    link: Option<u64>,
    /// The first line of its recording: the saves and languages it started with.
    start: Value,
    /// What its config says to the agent now (plugins/agent).
    agent: Value,
    rate: u64,
    /// The window ended with an error the last time it did, and was not closed.
    crashed: bool,
    /// What the game told [`Far::keep`], for the next reply to the session.
    idle: Map<String, Value>,
}

impl Far {
    /// One request of the session (src/mcp/play.rs lists them). An error means that the window is
    /// gone; a device that is not linked is a `problem`, and may come back.
    fn ask(&mut self, req: &Value) -> Result<Value, String> {
        let mut out = std::mem::take(&mut self.idle);
        if let Err(why) = self.answer(req, &mut out) {
            if let Some(w) = &mut self.window {
                // Its link ends a moment before the process does.
                for _ in 0..100 {
                    if !w.runs() {
                        let why = w.ended();
                        self.crashed = !matches!(w.child.wait(), Ok(s) if s.success());
                        self.window = None;
                        return Err(why);
                    }
                    if self.link.is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            out.insert("problem".into(), json!(why));
        }
        Ok(Value::Object(out))
    }

    /// A `poll` between two requests of the session. What its reply tells goes with the next one.
    fn keep(&mut self) {
        let link = self.client.linked();
        if link.is_none() || self.link != link {
            // Not started for the session yet: nothing it says counts.
            return self.client.keep();
        }
        let mut told = std::mem::take(&mut self.idle);
        // A link that ends here is told by the next request.
        let _ = self.send(&json!({"op": "poll"}), &mut told);
        self.idle = told;
    }

    fn answer(&mut self, req: &Value, out: &mut Map<String, Value>) -> Result<(), String> {
        self.ready(out)?;
        match req["op"].as_str().unwrap_or("") {
            "about" => drop(self.send(&json!({"op": "poll"}), out)?),
            "step" => {
                let mut sent = req.clone();
                sent["pace"] = json!(true);
                sent["exact"] = json!(false);
                let r = self.send(&sent, out)?;
                for k in ["done", "answer"] {
                    if let Some(v) = r.get(k) {
                        out.insert(k.into(), v.clone());
                    }
                }
            }
            "hash" => drop(self.send(&json!({"op": "hash"}), out)?),
            "play" => drop(self.send(&json!({"op": "play"}), out)?),
            "hold" => {
                self.send(&json!({"op": "pause"}), out)?;
                self.send(&json!({"op": "hash"}), out)?;
            }
            "state" => {
                let paths = &req["paths"];
                let r = self.send(&json!({"op": "state", "paths": paths}), out)?;
                if paths.is_object() {
                    let notes = super::play::astray(paths, &r["state"], &mut |p| self.send(&json!({"op": "state", "paths": {"at": p}}), &mut Map::new()).map_or(Value::Null, |r| r["state"]["at"].clone()));
                    if !notes.is_empty() {
                        out.insert("notes".into(), json!(notes));
                    }
                }
                out.insert("state".into(), super::play::shown(r["state"].clone(), req));
            }
            "eval" => {
                let v = super::play::eval(req["code"].as_str().unwrap_or(""), req["set"] == true, &mut |code, set| {
                    let r = self.send(&json!({"op": "eval", "code": code, "set": set}), out)?;
                    match r["eval"]["error"].as_str() {
                        Some(e) => Err(e.to_string()),
                        None => Ok(r["eval"]["value"].clone()),
                    }
                })?;
                out.insert("value".into(), v);
            }
            "picture" => {
                let r = self.send(&json!({"op": "shot", "width": req["width"]}), out)?;
                let png = r["shot"]["png"].as_str().unwrap_or("");
                if let Some((w, h)) = png_size(png) {
                    out.insert("width".into(), json!(w));
                    out.insert("height".into(), json!(h));
                }
                out.insert("png".into(), json!(png));
            }
            other => return Err(format!("a linked game can't do {other:?}")),
        }
        Ok(())
    }

    /// See that a game is linked and was started for this session, with the files as they are here.
    fn ready(&mut self, out: &mut Map<String, Value>) -> Result<(), String> {
        let link = self.client.linked();
        if link.is_none() {
            self.link = None;
            return Err(self.no_game());
        }
        if let Some(files) = self.client.changed_files() {
            // A page takes them in at once and says so. What a new link says counts from its start.
            let r = self.one(&json!({"op": "files", "files": files}))?;
            if self.link == link {
                self.hear(r, out);
            }
        }
        if self.link != link {
            let r = self.one(&json!({"op": "restart", "seed": self.seed, "record": true, "live": self.live}))?;
            if r["recording"] != true {
                return Err("the game runs on an older engine, which keeps no recording: update it there".into());
            }
            self.link = link;
            self.hear(r, out);
            out.insert("restarted".into(), json!(true));
        }
        Ok(())
    }

    fn no_game(&self) -> String {
        match self.place {
            Place::Away => "no game is linked: start it on the other device (`link` says how). A game that was linked before does it again by itself, and starts over.".into(),
            _ => "the game's window does not answer".into(),
        }
    }

    /// One request on the link, and its reply without what [`Far::hear`] took to `out`.
    fn send(&mut self, req: &Value, out: &mut Map<String, Value>) -> Result<Map<String, Value>, String> {
        let mut r = self.one(req)?;
        let mut more = r.get("more").is_some();
        let first = r.clone();
        self.hear(std::mem::take(&mut r), out);
        while more {
            let r = self.one(&json!({"op": "poll"}))?;
            more = r.get("more").is_some();
            self.hear(r, out);
        }
        match first.get("problem").and_then(Value::as_str) {
            Some(p) => Err(p.to_string()),
            None => Ok(first),
        }
    }

    fn one(&mut self, req: &Value) -> Result<Map<String, Value>, String> {
        let updates = req["inputs"].as_array().map_or(0, Vec::len) as u64;
        let wait = PATIENCE + Duration::from_secs(updates / self.rate.max(1));
        let link = self.client.linked();
        let r = self.client.ask(req, wait);
        if link.is_none() || self.client.linked() != link {
            self.link = None;
            let why = r.err().filter(|_| self.place == Place::Away).map(|e| format!("{e}: ")).unwrap_or_default();
            return Err(format!("{why}{}", self.no_game()));
        }
        Ok(r?.as_object().cloned().unwrap_or_default())
    }

    /// Take from a reply of the link what every reply to the session has.
    fn hear(&mut self, r: Map<String, Value>, out: &mut Map<String, Value>) {
        if r.get("restarted").is_some() {
            // What ran before is no longer part of the recording.
            out.remove("ran");
        }
        self.rate = r.get("rate").and_then(Value::as_u64).unwrap_or(0);
        if let Some(s) = r.get("start") {
            self.start = s.clone();
        }
        let agent = &r.get("config").unwrap_or(&Value::Null)["plugins"]["agent"];
        if *agent != self.agent {
            self.agent = agent.clone();
            out.insert("agent".into(), agent.clone());
        }
        for k in ["tick", "error", "quit", "restarted", "reloaded", "wake-in", "hash"] {
            if let Some(v) = r.get(k) {
                out.insert(k.into(), v.clone());
            }
        }
        let logs = r.get("logs").and_then(Value::as_array).into_iter().flatten().map(|l| l["text"].clone());
        for (k, new) in [("logs", logs.collect::<Vec<_>>()), ("ran", r.get("ran").and_then(Value::as_array).cloned().unwrap_or_default())] {
            if let Value::Array(all) = out.entry(k).or_insert(json!([])) {
                all.extend(new);
            }
        }
    }
}

/// A PNG's size, from the start of it in base64.
fn png_size(b64: &str) -> Option<(u32, u32)> {
    let head = base64::engine::general_purpose::STANDARD.decode(b64.get(..32)?).ok()?;
    let n = |at: usize| head.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_be_bytes);
    Some((n(16)?, n(20)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::Remote;

    /// The process ends right after the session, so the game has to hear of it before the drop
    /// returns, also while another thread (`keep_alive`'s, in a `poll`) still holds the client.
    #[test]
    fn the_games_page_hears_that_the_session_ended() {
        let here = Processes { program: "gay".into(), args: vec![], live: true, dir: std::env::temp_dir(), what: "game", patience: PATIENCE };
        let linked = Linked::new(here, Place::Window, 0, None).unwrap();
        let far = linked.far.clone();
        let mut game = Remote::connect(&own_url(&linked.far().client)).unwrap();
        let since = Instant::now();
        while linked.far().client.linked().is_none() {
            assert!(since.elapsed() < Duration::from_secs(20), "no link");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(linked);
        let (since, mut heard) = (Instant::now(), Vec::new());
        while !game.over() && since.elapsed() < Duration::from_secs(5) {
            heard.extend(game.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(game.over(), "{heard:?}");
        drop(far);
    }
}
