//! The hosting side's hold on one hosted game: its process, the requests sent to it and what
//! its replies said.

use super::{remote, replay, MAX_LOGS, SLOW, SLOW_OPEN};
use anyhow::{Context, Result};
use gay_render::draw::HostedView;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::Child;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

pub(super) struct Host {
    pub(super) dir: PathBuf,
    pub(super) proc: Option<Proc>,
    pub(super) playing: bool,
    pub(super) tick: u64,
    history: Option<[u64; 2]>,
    pub(super) config: Value,
    pub(super) error: Option<String>,
    /// The answer to a `state` request, for the next input.
    state: Option<Value>,
    /// The debugger's state as the last reply gave it (while it is on).
    pub(super) debug: Option<Value>,
    /// Answers to a `debug` value request and a `profile` take, for the
    /// next input.
    debug_value: Option<Value>,
    /// The answer to an `eval` (the Console), for the next input.
    eval: Option<Value>,
    profile: Option<Value>,
    profile_report: Option<Value>,
    /// The memory section that came with the profile rows (crates/gay-core/src/memprof.rs).
    memory: Option<Value>,
    /// The per-tick times that came with the profile take (crates/gay-ys-host/src/frames.rs).
    frames: Option<Value>,
    /// Its profiler is on: its status carries the GPU's frame time.
    pub(super) profiling: bool,
    pub(super) view: Arc<HostedView>,
    pub(super) shaders: Value,
    /// Its particle systems (src/game/ `particles`).
    pub(super) particles: Value,
    /// The last `mesh-make` or `mesh-free` effect for each mesh name that the
    /// renderer has not had yet (`Hosts::sync`).
    pub(super) meshes: BTreeMap<String, Value>,
    /// The `mesh-free`s of its last update, by name: they wait for the next
    /// one, because a viewport's `between` still draws the view before.
    pub(super) leaving: BTreeMap<String, Value>,
    /// Opened since the last `sync`: what an earlier game under its id made goes.
    pub(super) new: bool,
    /// Unspent time (seconds) toward the next update.
    pub(super) acc: f64,
    /// The game's own pick effects, answered in its next input.
    pub(super) picks: Vec<Value>,
    /// A scene edit for its next update.
    pub(super) scene_edit: Option<Value>,
    /// Messages from the hosting game (`host-send`), for its next update's
    /// `from-host`.
    pub(super) inbox: Vec<Value>,
    /// Its `to-host` messages, for the hosting game's next input.
    messages: Vec<Value>,
    /// Its log lines, for the hosting game's next input.
    logs: Vec<Value>,
    /// Answers to its requests: for the hosting game's next input, and
    /// (from that input) for its own next update (src/host_answers.rs).
    answers: Value,
    pub(super) deliver: Value,
    /// It hot-reloaded: the renderer should reload its assets.
    pub(super) reloaded: bool,
    /// Its tick rate as it last said (a `tick-rate` effect changes it).
    rate: Option<u64>,
    /// Requests sent and not answered yet: their ops, and when they went.
    pub(super) sent: VecDeque<(String, Instant)>,
    /// Wait for each answer (`Hosts::wait`).
    wait: bool,
    /// The open effect, for starting it again when it is stuck.
    pub(super) opened: Value,
    /// Input that came while it was busy, gathered for its next update.
    pub(super) held: Option<Value>,
    pub(super) wake_in: Option<f64>,
    /// Whole seconds it has not answered for, as its viewport says.
    slow: u64,
    /// An effect of the hosting game was answered (or the game died) since
    /// the hosting game's last input: a turn-based host updates to see it.
    pub(super) news: bool,
    /// Its movie's progress as the last reply gave it, and when that
    /// progress was last asked for while the game doesn't update.
    pub(super) movie: Option<Value>,
    pub(super) movie_asked: Option<Instant>,
    /// A game on another device: listening for it, or linked (host/remote.rs).
    pub(super) remote: Option<crate::remote::Listener>,
    pub(super) replay: replay::Played,
    pub(super) side: remote::Side, // a linked game's last poll and picture (host/remote.rs)
}

/// A hosted game's process. Requests go through a writer thread and
/// answers come back through a reader thread, so the engine never blocks
/// on a pipe.
pub(super) struct Proc {
    pub(super) child: Option<Child>,
    pub(super) tx: Option<mpsc::Sender<String>>,
    /// Answer lines; None when its stdout closed.
    pub(super) rx: mpsc::Receiver<Option<String>>,
}

impl Proc {
    pub(super) fn new(mut child: Child) -> Result<Proc> {
        let mut stdin = child.stdin.take().context("no stdin")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let (tx, requests) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in requests {
                if writeln!(stdin, "{line}").and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let (answers, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut out = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match out.read_line(&mut line) {
                    Ok(n) if n > 0 => {
                        if answers.send(Some(line)).is_err() {
                            break;
                        }
                    }
                    _ => {
                        let _ = answers.send(None);
                        break;
                    }
                }
            }
        });
        Ok(Proc { child: Some(child), tx: Some(tx), rx })
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        // Close, then end the writer (and so its stdin).
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(json!({"op": "close"}).to_string());
        }
        // It exits on close; one that is stuck is killed. Off the engine's
        // thread, so closing a stuck game doesn't stall the window.
        if let Some(mut child) = self.child.take() {
            std::thread::spawn(move || {
                for _ in 0..50 {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}

enum Answer {
    Line(String),
    Dead,
    None,
}

impl Host {
    pub(super) fn new(dir: PathBuf, wait: bool, opened: Value) -> Host {
        Host {
            dir,
            proc: None,
            playing: false,
            tick: 0,
            history: None,
            config: json!({}),
            error: None,
            state: None,
            debug: None,
            debug_value: None,
            eval: None,
            profile: None,
            profile_report: None,
            memory: None,
            frames: None,
            profiling: false,
            view: Arc::new(HostedView::default()),
            shaders: Value::Null,
            particles: Value::Null,
            meshes: BTreeMap::new(),
            leaving: BTreeMap::new(),
            new: true,
            acc: 0.0,
            picks: Vec::new(),
            scene_edit: None,
            inbox: Vec::new(),
            messages: Vec::new(),
            logs: Vec::new(),
            answers: Value::Null,
            deliver: Value::Null,
            reloaded: false,
            rate: None,
            sent: VecDeque::new(),
            wait,
            opened,
            held: None,
            wake_in: None,
            slow: 0,
            news: false,
            movie: None,
            movie_asked: None,
            remote: None,
            replay: Default::default(),
            side: Default::default(),
        }
    }

    pub(super) fn rate(&self) -> u64 {
        self.rate.unwrap_or_else(|| self.config.get("tick-rate").and_then(Value::as_u64).unwrap_or(60))
    }

    /// Waiting for an answer.
    pub(super) fn busy(&self) -> bool {
        !self.sent.is_empty()
    }

    /// How long the oldest unanswered request has waited.
    pub(super) fn waited(&self) -> Duration {
        self.sent.front().map_or(Duration::ZERO, |(_, t)| t.elapsed())
    }

    /// How long before its viewport says it is not answering: opening a
    /// game (loading its YS and assets) can take seconds by itself.
    pub(super) fn patience(&self) -> Duration {
        match self.sent.front() {
            Some((op, _)) if op == "open" => SLOW_OPEN,
            _ => SLOW,
        }
    }

    /// Send a request; its answer is taken by `receive` (at once when
    /// waiting).
    pub(super) fn send(&mut self, req: Value) {
        let op = req.get("op").and_then(Value::as_str).unwrap_or("").to_string();
        self.send_as(op, req);
    }

    /// `send`, with the label its answer is known by ("update" only for the
    /// updates `advance` makes; a `step` is labelled "step").
    pub(super) fn send_as(&mut self, op: String, req: Value) {
        let Some(p) = &self.proc else { return };
        if !p.tx.as_ref().is_some_and(|tx| tx.send(req.to_string()).is_ok()) {
            self.died();
            return;
        }
        self.sent.push_back((op, Instant::now()));
        if self.wait {
            self.receive(true);
        }
    }

    /// Take the answers that came (with `block`, all of them). Whether any
    /// did.
    fn receive(&mut self, block: bool) -> bool {
        let mut got = false;
        while self.busy() {
            let Some(p) = &self.proc else { break };
            let answer = if block {
                p.rx.recv().ok().flatten().map_or(Answer::Dead, Answer::Line)
            } else {
                match p.rx.try_recv() {
                    Ok(Some(l)) => Answer::Line(l),
                    Ok(None) | Err(mpsc::TryRecvError::Disconnected) => Answer::Dead,
                    Err(mpsc::TryRecvError::Empty) => Answer::None,
                }
            };
            match answer {
                Answer::None => break,
                Answer::Dead => {
                    got = true;
                    self.died();
                    break;
                }
                Answer::Line(line) => {
                    got = true;
                    let op = self.sent.pop_front().map(|(op, _)| op).unwrap_or_default();
                    self.news |= op != "update";
                    // A remote game is on another machine: outside input.
                    let parsed = match self.remote {
                        Some(_) => gay_formats::load::load::<gay_formats::load::RemoteMessage>(&line).map(|m| Value::Object(m.0)).map_err(|e| e.to_string()),
                        None => gay_formats::load::trusted_json(&line).map_err(|e| e.to_string()),
                    };
                    match parsed {
                        Ok(v) => {
                            self.take(&v);
                            if op == "state" {
                                self.state = Some(v.get("state").cloned().unwrap_or(Value::Null));
                            }
                            if let Some(d) = v.get("debug-value") {
                                self.debug_value = Some(d.clone());
                            }
                            if let Some(a) = v.get("eval") {
                                self.eval = Some(a.clone());
                            }
                            if let Some(p) = v.get("profile") {
                                self.profile = Some(p.clone());
                            }
                            if let Some(p) = v.get("profile-report") {
                                self.profile_report = Some(p.clone());
                            }
                            if let Some(m) = v.get("memory") {
                                self.memory = Some(m.clone());
                            }
                            if let Some(f) = v.get("frames") {
                                self.frames = Some(f.clone());
                            }
                        }
                        Err(e) => self.error = Some(format!("hosted game: bad reply: {e}")),
                    }
                }
            }
        }
        got
    }

    /// Its process ended: an error status, shown in its viewport.
    fn died(&mut self) {
        if self.remote.is_some() {
            return self.unlinked();
        }
        self.error = Some("the hosted game's process stopped (see its messages above)".into());
        self.proc = None;
        self.playing = false;
        self.sent.clear();
        self.held = None;
        self.news = true;
        self.note(self.error.clone());
    }

    /// Show `msg` (or nothing) on its viewport's error bar.
    pub(super) fn note(&mut self, msg: Option<String>) {
        if self.view.error != msg {
            let mut v = (*self.view).clone();
            v.error = msg;
            self.view = Arc::new(v);
        }
    }

    /// Take what a reply says about the game.
    pub(super) fn take(&mut self, r: &Value) {
        if let Some(t) = r.get("tick").and_then(Value::as_u64) {
            self.tick = t;
        }
        if let Some(arr) = r.get("history").and_then(Value::as_array)
            && arr.len() == 2
            && let (Some(a), Some(b)) = (arr[0].as_u64(), arr[1].as_u64())
        {
            self.history = Some([a, b]);
        }
        if let Some(c) = r.get("config").filter(|c| c.is_object()) {
            self.config = c.clone();
        }
        self.error = r.get("error").and_then(Value::as_str).map(str::to_string);
        self.debug = r.get("debug").cloned();
        // A remote game says whether it plays (host/remote.rs).
        if let Some(p) = r.get("playing").and_then(Value::as_bool) {
            self.playing = p;
        }
        if let Some(r) = r.get("rate").and_then(Value::as_u64) {
            self.rate = Some(r);
        }
        if r.get("reloaded") == Some(&Value::Bool(true)) {
            self.reloaded = true;
        }
        if let Some(p) = r.get("problem").and_then(Value::as_str) {
            gay_formats::note!("[host] {p}");
        }
        if let Some(s) = r.get("shaders") {
            self.shaders = s.clone();
        }
        if let Some(p) = r.get("particles") {
            self.particles = p.clone();
        }
        if r.get("before").is_some() {
            self.let_meshes_go();
        }
        if let Some(Value::Array(m)) = r.get("meshes") {
            self.take_meshes(m);
        }
        if let Some(m) = r.get("movie") {
            self.movie = Some(m.clone());
        }
        self.slow = 0;
        if let Some(Value::Array(l)) = r.get("logs") {
            self.logs.extend(l.iter().cloned());
            if self.logs.len() > MAX_LOGS {
                self.logs.drain(..self.logs.len() - MAX_LOGS);
            }
        }
        if let Some(Value::Array(m)) = r.get("messages")
            && !m.is_empty()
        {
            self.messages.extend(m.iter().cloned());
            // A turn-based hosting game updates to read them.
            self.news = true;
        }
        self.take_replay(r);
        self.wake_from(r);
        if let Some(a) = r.get("answers") {
            crate::host_answers::merge(&mut self.answers, a);
            self.news = true;
        }
        self.picks = r.get("picks").and_then(Value::as_array).cloned().unwrap_or_default();
        if self.remote.is_some() { self.take_shot(r) } else if let Some(Value::Array(view)) = r.get("view") {
            let num = |k: &str, d: u64| self.config.get(k).and_then(Value::as_u64).unwrap_or(d) as u32;
            let background = self.config.get("background").cloned().unwrap_or(json!([0.2478, 0.2478, 0.3133, 1]));
            self.view = Arc::new(HostedView {
                before: self.before(r),
                view: Arc::new(view.clone()),
                size: (num("width", 800), num("height", 600)),
                scale: self.config.get("scale").and_then(Value::as_str).unwrap_or("fit").to_string(),
                background,
                error: self.error.clone(),
                linear: self.config["graphics"]["filter"] == "linear",
            });
        } else {
            self.note(self.error.clone());
        }
    }

    /// Take the answers that came, notice a process that ended between
    /// requests (a crash while paused) and reap it, and say on the viewport
    /// when it has not answered for a while. Whether its view changed.
    pub(super) fn poll(&mut self) -> bool {
        let mut changed = self.receive(false);
        let Some(p) = &mut self.proc else { return changed };
        // A remote game has no process here: its link's end comes as an answer.
        let ended = p.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(Some(_)) | Err(_)));
        if ended {
            // Its last answers may still be in the pipe.
            self.receive(false);
            if self.proc.is_some() {
                self.died();
            }
            return true;
        }
        if self.busy() && self.waited() >= self.patience() {
            let secs = self.waited().as_secs();
            if secs != self.slow {
                self.slow = secs;
                self.note(Some(format!("not answering for {secs} s")));
                changed = true;
            }
        }
        changed
    }

    pub(super) fn status(&mut self, gpu_ms: Option<Option<f64>>) -> Value {
        let status = if self.error.is_some() {
            "error"
        } else if self.playing {
            "playing"
        } else {
            "paused"
        };
        let mut s = json!({"status": status, "tick": self.tick, "config": self.config});
        if let Some([lo, hi]) = self.history {
            s["history"] = json!([lo, hi]);
        }
        if let Some(e) = &self.error {
            s["error"] = json!(e);
        }
        if self.busy() {
            s["busy"] = json!(true);
        }
        if let Some(st) = self.state.take() {
            s["state"] = st;
        }
        if let Some(d) = &self.debug {
            s["debug"] = d.clone();
        }
        if let Some(v) = self.debug_value.take() {
            s["debug-value"] = v;
        }
        if let Some(v) = self.eval.take() {
            s["eval"] = v;
        }
        if let Some(p) = self.profile.take() {
            s["profile"] = p;
        }
        if let Some(p) = self.profile_report.take() {
            s["profile-report"] = p;
        }
        if let Some(m) = self.memory.take() {
            s["memory"] = m;
        }
        if let Some(f) = self.frames.take() {
            s["frames"] = f;
        }
        if let Some(m) = &self.movie {
            s["movie"] = m.clone();
        }
        if !self.logs.is_empty() {
            s["logs"] = Value::Array(std::mem::take(&mut self.logs));
        }
        if !self.messages.is_empty() {
            s["messages"] = Value::Array(std::mem::take(&mut self.messages));
        }
        if !crate::host_answers::none(&self.answers) {
            s["answers"] = std::mem::take(&mut self.answers);
        }
        if self.profiling
            && let Some(ms) = gpu_ms
        {
            s["gpu-ms"] = json!(ms);
        }
        self.replay_status(&mut s);
        self.remote_status(&mut s);
        s
    }
}
