//! Hosted games: a game (an editor, a launcher) runs another game beside
//! itself and shows it with the `viewport` draw command.
//!
//! libys keeps one YS namespace per process, so a hosted game runs in its
//! own process: `gay-engine host <dir>` holds a `Game` and answers JSON lines
//! on stdin/stdout, one reply per request (`serve_child`). The engine that
//! hosts it (`Hosts`) drives it from the `game` effects of its own game:
//!
//!   {"game" "open" "id" id "dir" "games/tumble" "scenes" {...} "prefabs" {...}}
//!   {"game" "restart" "id" id "scenes" ... "prefabs" ...}
//!   {"game" "play"|"pause"|"close" "id" id}
//!   {"game" "step" "id" id "ticks" n}
//!   {"game" "keep"|"recall" "id" id "as" k}
//!   {"game" "state" "id" id}, {"game" "set-state" "id" id "state" s}
//!   {"game" "scene-edit" "id" id "edit" {...}}
//!
//! and tells it about them in the next input, as `input.games` = `{id:
//! {"status" "paused"|"playing"|"error" "tick" n "config" {...} "error" msg
//! "state" s}}`. The hosted game's draw commands never reach the hosting
//! game's YS: the renderer gets them directly (`Hosts::sync`).
//!
//! Hosted games advance inside the hosting game's updates, by its `dt`, so
//! a recording of the hosting game replays them too: every update that
//! happens, and every input a hosted game gets, follows from the recorded
//! inputs. (A turn-based host gets `dt` 0, so its hosted games only move by
//! `step`.) That holds when the engine waits for every answer
//! (`Hosts::wait`: replays, shots, recordings). A plain run doesn't wait: a
//! request goes out and its answer is taken when it comes, so a game that
//! is loading, slow or stuck never stalls its host's window.

use crate::draw::{self, HostedView, Placement};
use crate::game::Game;
use crate::save::Saves;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Kept states of a hosted game live in YS under ids from here up, apart
/// from the time-travel history's.
const KEEP_IDS: u64 = 1 << 40;

/// The most updates a hosted game runs in one update of its host (it is
/// falling behind; the rest of the time is dropped, like a window's).
const MAX_STEPS: usize = 5;

//------------------------------------------------------------------- child

/// `gay-engine host <dir> [--seed N] [--mute]`: run a hosted game, reading
/// requests (one JSON object per line) on stdin and answering each with one
/// line on stdout. Anything the game prints goes to stderr.
pub fn serve_child(mut args: impl Iterator<Item = String>) -> Result<()> {
    let usage = "usage: gay-engine host <game-dir> [--seed N] [--mute]";
    let dir = PathBuf::from(args.next().context(usage)?);
    let (mut seed, mut mute) = (1u64, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seed" => seed = args.next().context(usage)?.parse()?,
            "--mute" => mute = true,
            other => bail!("unknown argument {other}\n{usage}"),
        }
    }
    die_with_parent();
    let mut out = protocol_out();
    let mut child = Child_::new(dir, seed, mute);
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        // The editor's requests: GAY Engine itself on the other end.
        let req: Value = match crate::load::trusted_json(&line) {
            Ok(v) => v,
            Err(e) => {
                writeln!(out, "{}", json!({"error": format!("bad request: {e}")}))?;
                out.flush()?;
                continue;
            }
        };
        if req.get("op").and_then(Value::as_str) == Some("close") {
            break;
        }
        let reply = child.handle(&req);
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}

/// On Linux, end this process when the engine that started it ends, even
/// if the hosted game is stuck in a long update and never reads its closed
/// stdin. (Elsewhere, and in the usual case, the closed stdin ends it.)
fn die_with_parent() {
    #[cfg(target_os = "linux")]
    unsafe {
        unsafe extern "C" {
            fn prctl(option: i32, ...) -> i32;
        }
        const PR_SET_PDEATHSIG: i32 = 1;
        const SIGKILL: i32 = 9;
        prctl(PR_SET_PDEATHSIG, SIGKILL);
    }
}

/// The replies' channel: the real stdout. Fd 1 itself is pointed at stderr,
/// so whatever the game or the engine prints can't break a reply.
fn protocol_out() -> Box<dyn Write> {
    #[cfg(unix)]
    {
        use std::os::fd::FromRawFd;
        unsafe extern "C" {
            fn dup(fd: i32) -> i32;
            fn dup2(from: i32, to: i32) -> i32;
        }
        let _ = std::io::stdout().flush();
        unsafe {
            let fd = dup(1);
            if fd >= 0 && dup2(2, 1) >= 0 {
                return Box::new(std::io::LineWriter::new(std::fs::File::from_raw_fd(fd)));
            }
        }
    }
    Box::new(std::io::stdout())
}

/// The hosted game inside its own process.
struct Child_ {
    dir: PathBuf,
    seed: u64,
    game: Option<Game>,
    /// Why there is no game (main.ys missing, libys missing).
    failed: Option<String>,
    audio: crate::audio::Audio,
    /// Kept states: name -> (id in YS, tick, physics).
    kept: BTreeMap<String, (u64, u64, crate::physics::Physics)>,
    /// Time-travel timeline: (tick, kept_id) in chronological order.
    timeline: VecDeque<(u64, u64)>,
    /// When scrubbed back, the kept_id currently restored; future entries are
    /// forgotten on the next update or play.
    scrubbed_kept: Option<u64>,
    next_keep: u64,
    last_reload_check: std::time::Instant,
}

impl Child_ {
    fn new(dir: PathBuf, seed: u64, mute: bool) -> Child_ {
        let audio = if mute { crate::audio::Audio::silent() } else { crate::audio::Audio::open(dir.join("assets")) };
        Child_ {
            dir,
            seed,
            game: None,
            failed: None,
            audio,
            kept: BTreeMap::new(),
            timeline: VecDeque::new(),
            scrubbed_kept: None,
            next_keep: KEEP_IDS,
            last_reload_check: std::time::Instant::now(),
        }
    }

    fn handle(&mut self, req: &Value) -> Value {
        let op = req.get("op").and_then(Value::as_str).unwrap_or("");
        let mut extra = Map::new();
        match op {
            "open" => {
                let overrides = overrides(req, &Value::Null);
                match Game::open_with(&self.dir, self.seed, Saves::default(), Value::Null, overrides) {
                    Ok(mut g) => {
                        g.history = crate::devtools::HISTORY;
                        g.history_bytes = crate::devtools::HISTORY_BYTES;
                        self.timeline.clear();
                        self.scrubbed_kept = None;
                        if let Some(id) = g.keep() {
                            self.timeline.push_back((g.tick, id));
                        }
                        self.game = Some(g);
                        self.failed = None;
                    }
                    Err(e) => self.failed = Some(format!("{e:#}")),
                }
            }
            _ if self.game.is_none() => {}
            "restart" => {
                // A restart runs the code as it is now (an editor saved it),
                // and a load error stays until the code is fixed.
                let now = std::time::Instant::now();
                self.last_reload_check = now.checked_sub(std::time::Duration::from_secs(1)).unwrap_or(now);
                self.poll_reload(&mut extra);
                let g = self.game.as_mut().unwrap();
                g.scene_overrides = overrides(req, &g.scene_overrides);
                if !g.load_failed() {
                    g.error = None;
                    g.start();
                    g.clear_history();
                    self.timeline.clear();
                    self.scrubbed_kept = None;
                    if let Some(id) = g.keep() {
                        self.timeline.push_back((g.tick, id));
                    }
                }
            }
            "update" => {
                self.poll_reload(&mut extra);
                let inputs = req.get("inputs").and_then(Value::as_array).cloned().unwrap_or_default();
                let g = self.game.as_mut().unwrap();
                if let Some(kept_id) = self.scrubbed_kept.take() {
                    g.forget_after(kept_id);
                    if let Some(pos) = self.timeline.iter().position(|(_, id)| *id == kept_id) {
                        self.timeline.truncate(pos + 1);
                    }
                }
                for mut input in inputs {
                    if g.error.is_some() {
                        break;
                    }
                    // A tick-rate effect may change the rate between updates.
                    let dt = if g.config.tick_rate == 0 { 0.0 } else { 1.0 / g.config.tick_rate as f64 };
                    crate::fill_input(&mut input, dt, g.tick);
                    let fx = g.update(&input);
                    let fx: Vec<Value> = fx.into_iter().filter(|e| e.get("game").is_none()).collect();
                    // Sounds and logs here; a hosted game can't quit its host.
                    self.audio.game_started(g.starts);
                    crate::apply_effects(&fx, None, &mut self.audio, None, None, None);
                    if let Some(id) = g.last_kept
                        && self.timeline.back().map(|(t, _)| *t) != Some(g.tick)
                    {
                        self.timeline.push_back((g.tick, id));
                    }
                }
                if let Some(oldest) = g.oldest_kept() {
                    while self.timeline.front().is_some_and(|(_, id)| *id < oldest) {
                        self.timeline.pop_front();
                    }
                }
                while self.timeline.len() > crate::devtools::HISTORY {
                    self.timeline.pop_front();
                }
            }
            "scrub" => {
                let target = req.get("tick").and_then(Value::as_u64).unwrap_or(0);
                let g = self.game.as_mut().unwrap();
                if let Some(&(snap_tick, kept_id)) = self
                    .timeline
                    .iter()
                    .min_by_key(|(t, _)| t.abs_diff(target))
                {
                    g.restore(kept_id, snap_tick);
                    self.scrubbed_kept = Some(kept_id);
                }
            }
            "keep" => {
                let name = key(req);
                let g = self.game.as_mut().unwrap();
                let id = match self.kept.get(&name) {
                    Some(k) => k.0,
                    None => {
                        self.next_keep += 1;
                        self.next_keep
                    }
                };
                match g.keep_as(id) {
                    Ok(()) => {
                        self.kept.insert(name, (id, g.tick, g.physics.clone()));
                    }
                    Err(e) => {
                        extra.insert("problem".into(), json!(format!("keep: {e}")));
                    }
                }
            }
            "recall" => {
                let name = key(req);
                let g = self.game.as_mut().unwrap();
                match self.kept.get(&name) {
                    Some((id, tick, physics)) => {
                        g.recall(*id, *tick, physics.clone());
                        g.clear_history();
                        self.timeline.clear();
                        self.scrubbed_kept = None;
                        if let Some(kid) = g.keep() {
                            self.timeline.push_back((g.tick, kid));
                        }
                    }
                    None => {
                        extra.insert("problem".into(), json!(format!("recall: nothing kept as {name:?}")));
                    }
                }
            }
            "state" => {
                let g = self.game.as_mut().unwrap();
                let st = match req.get("paths") {
                    Some(p) if p.is_object() => g.state_paths(p),
                    _ => g.state().clone(),
                };
                extra.insert("state".into(), st);
            }
            "set-state" => {
                let g = self.game.as_mut().unwrap();
                let s = req.get("state").cloned().unwrap_or(Value::Null);
                if let Err(e) = g.set_state(&s) {
                    g.error = Some(e.0);
                }
            }
            "debug" => {
                // Settings first, then a step, then a value (the reply has
                // the debugger's state: see `reply`).
                let g = self.game.as_mut().unwrap();
                let mut cfg = Map::new();
                for k in ["on", "breakpoints", "break-next"] {
                    if let Some(v) = req.get(k) {
                        cfg.insert(k.into(), v.clone());
                    }
                }
                if !cfg.is_empty() || !g.debug_state()["on"].as_bool().unwrap_or(false) {
                    let st = g.debug(&Value::Object(cfg));
                    if let Some(p) = st.get("problem") {
                        extra.insert("problem".into(), p.clone());
                    }
                }
                if let Some(how) = req.get("step").and_then(Value::as_str) {
                    g.debug_step(how);
                }
                if let Some(v) = req.get("value") {
                    let name = v.get("name").and_then(Value::as_str).unwrap_or("");
                    let path = v.get("path").cloned().unwrap_or(json!([]));
                    extra.insert("debug-value".into(), json!({
                        "name": name, "path": path,
                        "value": g.debug_value(name, &path),
                    }));
                }
            }
            "profile" => {
                let g = self.game.as_mut().unwrap();
                if req.get("take").and_then(Value::as_bool) == Some(true) {
                    let rows: Vec<Value> = g.profile_take().iter().map(crate::profiler::Row::to_json).collect();
                    extra.insert("profile".into(), Value::Array(rows));
                }
                if let Some(on) = req.get("on").and_then(Value::as_bool)
                    && !g.profile(on)
                {
                    extra.insert("problem".into(), json!("the profiler needs the ysc runtime"));
                }
            }
            other => {
                extra.insert("problem".into(), json!(format!("unknown request {other:?}")));
            }
        }
        self.reply(extra)
    }

    /// Hot reload of main.ys, at most every 300 ms. Scene file changes are
    /// left to the editor, which sends its own edits.
    fn poll_reload(&mut self, extra: &mut Map<String, Value>) {
        if self.last_reload_check.elapsed() < std::time::Duration::from_millis(300) {
            return;
        }
        self.last_reload_check = std::time::Instant::now();
        let Some(g) = &mut self.game else { return };
        if g.poll_reload() {
            g.take_scene_edit();
            self.audio.reload();
            extra.insert("reloaded".into(), json!(true));
        }
    }

    fn reply(&mut self, mut extra: Map<String, Value>) -> Value {
        let Some(g) = &mut self.game else {
            extra.insert("error".into(), json!(self.failed.clone().unwrap_or_else(|| "not open".into())));
            extra.insert("tick".into(), json!(0));
            return Value::Object(extra);
        };
        extra.insert("tick".into(), json!(g.tick));
        extra.insert("config".into(), g.raw_config.clone());
        // Its tick rate now, which a tick-rate effect may have changed.
        extra.insert("rate".into(), json!(g.config.tick_rate));
        extra.insert("view".into(), Value::Array(g.view.to_json()));
        extra.insert("shaders".into(), g.shaders.clone());
        extra.insert("particles".into(), g.particles.clone());
        extra.insert("picks".into(), Value::Array(g.picks.clone()));
        if let (Some(&(first, _)), Some(&(last, _))) = (self.timeline.front(), self.timeline.back()) {
            extra.insert("history".into(), json!([first, last]));
        }
        if let Some(e) = &g.error {
            extra.insert("error".into(), json!(e));
        }
        let debug = g.debug_state();
        if debug["on"] == true {
            extra.insert("debug".into(), debug);
        }
        Value::Object(extra)
    }
}

/// The scene overrides a request gives (`scenes`, `prefabs`, `animations`, `tilesets`, `particles`, `input`), each kind
/// left as in `old` when the request doesn't name it.
fn overrides(req: &Value, old: &Value) -> Value {
    let mut out = json!({"scenes": {}, "prefabs": {}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}});
    for kind in crate::scenes::KINDS {
        match req.get(kind) {
            Some(v @ Value::Object(_)) => out[kind] = v.clone(),
            Some(Value::Null) | None => {
                if let Some(v) = old.get(kind).filter(|v| v.is_object()) {
                    out[kind] = v.clone();
                }
            }
            Some(_) => {}
        }
    }
    // input.yaml's data, from an editor's unsaved input actions: kept like a kind.
    match req.get(crate::scenes::INPUT) {
        Some(v @ Value::Object(_)) => out[crate::scenes::INPUT] = v.clone(),
        Some(Value::Null) | None => {
            if let Some(v) = old.get(crate::scenes::INPUT).filter(|v| v.is_object()) {
                out[crate::scenes::INPUT] = v.clone();
            }
        }
        Some(_) => {}
    }
    out
}

/// The name a keep or recall effect uses (`as`), as a string.
fn key(e: &Value) -> String {
    match e.get("as") {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) => "kept".into(),
        Some(v) => v.to_string(),
    }
}

//------------------------------------------------------------------ parent

/// How long a hosted game may take to answer before its viewport says it
/// is not answering (and `restart` starts a new process instead of
/// waiting behind the stuck one).
const SLOW: Duration = Duration::from_secs(2);
const SLOW_OPEN: Duration = Duration::from_secs(30);

/// The games a game hosts, by the id its effects gave them.
pub struct Hosts {
    games: BTreeMap<String, Host>,
    /// Where `dir` in an open effect starts from: the folder being edited
    /// under `gay-engine edit <dir>` (game.files.root), else the current
    /// directory (`run`, `replay`, `shot`).
    pub root: PathBuf,
    /// The hosted games' seed (an open effect may give its own): the
    /// hosting game's, so replays start them the same way.
    pub seed: u64,
    /// No sound from hosted games (replays, shots, a muted run).
    pub mute: bool,
    /// Wait for every answer, so hosted games advance the same way each
    /// time (replays, shots and recordings). Otherwise requests go out and
    /// answers are taken when they come, so a slow or stuck hosted game
    /// never stalls the hosting game's window.
    pub wait: bool,
    /// A game effect was seen: inputs carry `games` from then on.
    pub used: bool,
    /// Something the renderer shows changed (views, mounts, shaders).
    dirty: bool,
    /// What `sync` last gave the renderer.
    views: draw::Hosted,
    /// A hosted game reloaded its assets: the renderer should too.
    reload_assets: bool,
    /// Hosted games' mounts the renderer has (id -> dir).
    mounted: BTreeMap<String, PathBuf>,
    /// The `defshader` tables, merged with scoped names (see `shaders`).
    merged: Option<(Value, Value)>,
    /// The renderer's GPU ms per frame as `sync` last saw it: None before
    /// a frame, Some(None) when the GPU can't time frames.
    gpu_ms: Option<Option<f64>>,
}

struct Host {
    dir: PathBuf,
    proc: Option<Proc>,
    playing: bool,
    tick: u64,
    history: Option<[u64; 2]>,
    config: Value,
    error: Option<String>,
    /// The answer to a `state` request, for the next input.
    state: Option<Value>,
    /// The debugger's state as the last reply gave it (while it is on).
    debug: Option<Value>,
    /// Answers to a `debug` value request and a `profile` take, for the
    /// next input.
    debug_value: Option<Value>,
    profile: Option<Value>,
    /// Its profiler is on: its status carries the GPU's frame time.
    profiling: bool,
    view: Arc<HostedView>,
    shaders: Value,
    /// Its particle systems (src/game.rs `particles`).
    particles: Value,
    /// Unspent time (seconds) toward the next update.
    acc: f64,
    /// The game's own pick effects, answered in its next input.
    picks: Vec<Value>,
    /// A scene edit for its next update.
    scene_edit: Option<Value>,
    /// It hot-reloaded: the renderer should reload its assets.
    reloaded: bool,
    /// Its tick rate as it last said (a `tick-rate` effect changes it).
    rate: Option<u64>,
    /// Requests sent and not answered yet: their ops, and when they went.
    sent: VecDeque<(String, Instant)>,
    /// Wait for each answer (`Hosts::wait`).
    wait: bool,
    /// The open effect, for starting it again when it is stuck.
    opened: Value,
    /// Input that came while it was busy, gathered for its next update.
    held: Option<Value>,
    /// Whole seconds it has not answered for, as its viewport says.
    slow: u64,
    /// An effect of the hosting game was answered (or the game died) since
    /// the hosting game's last input: a turn-based host updates to see it.
    news: bool,
}

/// A hosted game's process. Requests go through a writer thread and
/// answers come back through a reader thread, so the engine never blocks
/// on a pipe.
struct Proc {
    child: Option<Child>,
    tx: Option<mpsc::Sender<String>>,
    /// Answer lines; None when its stdout closed.
    rx: mpsc::Receiver<Option<String>>,
}

impl Proc {
    fn new(mut child: Child) -> Result<Proc> {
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
    fn new(dir: PathBuf, wait: bool, opened: Value) -> Host {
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
            profile: None,
            profiling: false,
            view: Arc::new(HostedView::default()),
            shaders: Value::Null,
            particles: Value::Null,
            acc: 0.0,
            picks: Vec::new(),
            scene_edit: None,
            reloaded: false,
            rate: None,
            sent: VecDeque::new(),
            wait,
            opened,
            held: None,
            slow: 0,
            news: false,
        }
    }

    fn rate(&self) -> u64 {
        self.rate.unwrap_or_else(|| self.config.get("tick-rate").and_then(Value::as_u64).unwrap_or(60))
    }

    /// Waiting for an answer.
    fn busy(&self) -> bool {
        !self.sent.is_empty()
    }

    /// How long the oldest unanswered request has waited.
    fn waited(&self) -> Duration {
        self.sent.front().map_or(Duration::ZERO, |(_, t)| t.elapsed())
    }

    /// How long before its viewport says it is not answering: opening a
    /// game (starting libys, loading its YS) can take seconds by itself.
    fn patience(&self) -> Duration {
        match self.sent.front() {
            Some((op, _)) if op == "open" => SLOW_OPEN,
            _ => SLOW,
        }
    }

    /// Send a request; its answer is taken by `receive` (at once when
    /// waiting).
    fn send(&mut self, req: Value) {
        let op = req.get("op").and_then(Value::as_str).unwrap_or("").to_string();
        self.send_as(op, req);
    }

    /// `send`, with the label its answer is known by ("update" only for the
    /// updates `advance` makes; a `step` is labelled "step").
    fn send_as(&mut self, op: String, req: Value) {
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
                    match crate::load::trusted_json(&line) {
                        Ok(v) => {
                            self.take(&v);
                            if op == "state" {
                                self.state = Some(v.get("state").cloned().unwrap_or(Value::Null));
                            }
                            if let Some(d) = v.get("debug-value") {
                                self.debug_value = Some(d.clone());
                            }
                            if let Some(p) = v.get("profile") {
                                self.profile = Some(p.clone());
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
        self.error = Some("the hosted game's process stopped (see its messages above)".into());
        self.proc = None;
        self.playing = false;
        self.sent.clear();
        self.held = None;
        self.news = true;
        self.note(self.error.clone());
    }

    /// Show `msg` (or nothing) on its viewport's error bar.
    fn note(&mut self, msg: Option<String>) {
        if self.view.error != msg {
            let mut v = (*self.view).clone();
            v.error = msg;
            self.view = Arc::new(v);
        }
    }

    /// Take what a reply says about the game.
    fn take(&mut self, r: &Value) {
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
        if let Some(r) = r.get("rate").and_then(Value::as_u64) {
            self.rate = Some(r);
        }
        if r.get("reloaded") == Some(&Value::Bool(true)) {
            self.reloaded = true;
        }
        if let Some(p) = r.get("problem").and_then(Value::as_str) {
            eprintln!("[host] {p}");
        }
        if let Some(s) = r.get("shaders") {
            self.shaders = s.clone();
        }
        if let Some(p) = r.get("particles") {
            self.particles = p.clone();
        }
        self.slow = 0;
        self.picks = r.get("picks").and_then(Value::as_array).cloned().unwrap_or_default();
        if let Some(Value::Array(view)) = r.get("view") {
            let num = |k: &str, d: u64| self.config.get(k).and_then(Value::as_u64).unwrap_or(d) as u32;
            let background = self.config.get("background").cloned().unwrap_or(json!([0.2478, 0.2478, 0.3133, 1]));
            self.view = Arc::new(HostedView {
                view: view.clone(),
                size: (num("width", 800), num("height", 600)),
                scale: self.config.get("scale").and_then(Value::as_str).unwrap_or("fit").to_string(),
                background,
                error: self.error.clone(),
                linear: self.config.get("filter").and_then(Value::as_str) == Some("linear"),
            });
        } else {
            self.note(self.error.clone());
        }
    }

    /// Take the answers that came, notice a process that ended between
    /// requests (a crash while paused) and reap it, and say on the viewport
    /// when it has not answered for a while. Whether its view changed.
    fn poll(&mut self) -> bool {
        let mut changed = self.receive(false);
        let Some(p) = &mut self.proc else { return changed };
        let ended = p.child.as_mut().map_or(true, |c| matches!(c.try_wait(), Ok(Some(_)) | Err(_)));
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

    fn status(&mut self, gpu_ms: Option<Option<f64>>) -> Value {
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
        if let Some(p) = self.profile.take() {
            s["profile"] = p;
        }
        if self.profiling
            && let Some(ms) = gpu_ms
        {
            s["gpu-ms"] = json!(ms);
        }
        s
    }
}

impl Hosts {
    pub fn new(seed: u64) -> Hosts {
        Hosts {
            games: BTreeMap::new(),
            root: PathBuf::from("."),
            seed,
            mute: false,
            wait: false,
            used: false,
            dirty: false,
            views: draw::Hosted::new(),
            reload_assets: false,
            mounted: BTreeMap::new(),
            merged: None,
            gpu_ms: None,
        }
    }

    pub fn is_effect(e: &Value) -> bool {
        e.get("game").is_some()
    }

    /// Take the hosted games' answers that came since the last look.
    fn poll(&mut self) {
        for h in self.games.values_mut() {
            self.dirty |= h.poll();
        }
    }

    /// A hosted game answered one of the hosting game's effects (or ended)
    /// since its last input: a turn-based host takes an update to see it.
    pub fn answered(&mut self) -> bool {
        self.poll();
        self.games.values().any(|h| h.news)
    }

    /// Whether a hosted game has a request not answered yet. Unlike
    /// `status`, it leaves an answered `state` for the next status.
    pub fn any_busy(&mut self) -> bool {
        self.poll();
        self.games.values().any(Host::busy)
    }

    /// `input.games`, for the next input of the hosting game.
    pub fn status(&mut self) -> Value {
        self.poll();
        for h in self.games.values_mut() {
            h.news = false;
        }
        let gpu_ms = self.gpu_ms;
        Value::Object(self.games.iter_mut().map(|(id, h)| (id.clone(), h.status(gpu_ms))).collect())
    }

    /// Carry out one `game` effect.
    pub fn effect(&mut self, e: &Value) {
        self.used = true;
        let what = e.get("game").and_then(Value::as_str).unwrap_or("");
        let Some(id) = e.get("id").and_then(Value::as_str).map(str::to_string) else {
            eprintln!("[host] a game effect needs an id: {e}");
            return;
        };
        if what == "open" {
            self.open(&id, e);
            return;
        }
        let Some(h) = self.games.get_mut(&id) else {
            eprintln!("[host] no hosted game {id:?} (open it first)");
            return;
        };
        self.dirty = true;
        match what {
            "restart" if h.proc.is_none() || (h.busy() && h.waited() >= h.patience()) => {
                // Stuck (or its process ended): a new process, opened the
                // way it was, with this restart's scenes. Its kept states
                // go with the old one.
                let mut again = h.opened.clone();
                for k in crate::scenes::KINDS {
                    if let Some(v) = e.get(k) {
                        again[k] = v.clone();
                    }
                }
                let playing = h.playing;
                self.open(&id, &again);
                if let Some(h) = self.games.get_mut(&id) {
                    h.playing = playing && h.proc.is_some();
                }
            }
            "restart" => {
                let mut req = json!({"op": "restart"});
                for k in crate::scenes::KINDS {
                    if let Some(v) = e.get(k) {
                        req[k] = v.clone();
                    }
                }
                h.acc = 0.0;
                h.scene_edit = None;
                h.held = None;
                h.send(req);
            }
            "play" => h.playing = h.proc.is_some(),
            "pause" => {
                h.playing = false;
                h.acc = 0.0;
                h.held = None;
            }
            "step" => {
                let n = e.get("ticks").and_then(Value::as_u64).unwrap_or(1).min(10_000) as usize;
                let dt = match h.rate() {
                    0 => 0.0,
                    r => 1.0 / r as f64,
                };
                let mut inputs = vec![json!({"dt": dt}); n];
                if let Some(first) = inputs.first_mut()
                    && let Some(edit) = h.scene_edit.take() {
                    first["scene-edit"] = edit;
                }
                if n > 0 {
                    h.send_as("step".into(), json!({"op": "update", "inputs": inputs}));
                }
            }
            "scrub" => {
                h.playing = false;
                h.acc = 0.0;
                h.held = None;
                let tick = e.get("tick").and_then(Value::as_u64).unwrap_or(0);
                h.send(json!({"op": "scrub", "tick": tick}));
            }
            "keep" => {
                h.send(json!({"op": "keep", "as": e.get("as").cloned().unwrap_or(Value::Null)}));
            }
            "recall" => {
                h.acc = 0.0;
                h.held = None;
                h.send(json!({"op": "recall", "as": e.get("as").cloned().unwrap_or(Value::Null)}));
            }
            "state" => match e.get("paths") {
                Some(p) => h.send(json!({"op": "state", "paths": p})),
                None => h.send(json!({"op": "state"})),
            },
            "set-state" => {
                h.send(json!({"op": "set-state", "state": e.get("state").cloned().unwrap_or(Value::Null)}));
            }
            "debug" | "profile" => {
                if what == "profile"
                    && let Some(on) = e.get("on").and_then(Value::as_bool)
                {
                    h.profiling = on;
                }
                let mut req = e.clone();
                if let Value::Object(m) = &mut req {
                    m.remove("game");
                    m.remove("id");
                    m.insert("op".into(), json!(what));
                }
                h.send(req);
            }
            "scene-edit" => {
                let edit = e.get("edit").cloned().unwrap_or(Value::Null);
                match &mut h.scene_edit {
                    Some(old) => crate::scenes::merge_edits(old, edit),
                    None => h.scene_edit = Some(edit),
                }
            }
            "close" => {
                self.games.remove(&id);
            }
            other => eprintln!("[host] unknown game effect {other:?}"),
        }
    }

    fn open(&mut self, id: &str, e: &Value) {
        self.dirty = true;
        // Opening an open id again replaces that game.
        self.games.remove(id);
        let rel = e.get("dir").and_then(Value::as_str).unwrap_or("");
        let mut h = Host::new(self.root.join(rel), self.wait, e.clone());
        if rel.is_empty() || Path::new(rel).is_absolute() || Path::new(rel).components().any(|c| c.as_os_str() == "..") {
            h.error = Some(format!("game open: dir must be a relative path inside the root, not {rel:?}"));
        } else {
            let seed = e.get("seed").and_then(Value::as_u64).unwrap_or(self.seed);
            match spawn(&h.dir, seed, self.mute) {
                Ok(p) => {
                    h.proc = Some(p);
                    let mut req = json!({"op": "open"});
                    for k in crate::scenes::KINDS {
                        if let Some(v) = e.get(k) {
                            req[k] = v.clone();
                        }
                    }
                    // Not waited for (unless `wait`): its view comes when
                    // it has loaded, and input.games says busy till then.
                    h.send(req);
                }
                Err(err) => h.error = Some(format!("starting the hosted game: {err:#}")),
            }
        }
        self.games.insert(id.to_string(), h);
    }

    /// Advance the playing games by one update of the hosting game: `input`
    /// is its input and `dt` its time step, `places` where its last view
    /// showed each game. A game shown with `input: true` gets the keys and
    /// text, and the mouse in its own canvas (the buttons and the wheel
    /// only while the mouse is inside the rect). `pick` answers the games'
    /// own picks: (id, picks) -> input.picks. A game still busy with its
    /// last request keeps the input (`gather`) and time (up to MAX_STEPS
    /// updates' worth) for when it answers.
    pub fn advance(&mut self, input: &Value, dt: f64, places: &[Placement], pick: &mut dyn FnMut(&str, &[Value]) -> Value) {
        self.poll();
        for (id, h) in self.games.iter_mut() {
            if !h.playing || h.proc.is_none() || h.error.is_some() {
                continue;
            }
            let rate = h.rate();
            let place = places.iter().rev().find(|p| &p.id == id && p.input);
            let mut first = routed(input, place);
            if let Some(old) = h.held.take() {
                first = gather(old, first);
            }
            if h.busy() {
                h.held = Some(first);
                if rate > 0 {
                    h.acc = (h.acc + dt).min(MAX_STEPS as f64 / rate as f64);
                }
                continue;
            }
            let mut inputs = Vec::new();
            if rate == 0 {
                // Turn-based: one update when something happened.
                let edge = has_edge(&first) || h.scene_edit.is_some() || !h.picks.is_empty();
                if edge {
                    inputs.push(first);
                }
            } else {
                let hdt = 1.0 / rate as f64;
                h.acc += dt;
                while h.acc + 1e-9 >= hdt && inputs.len() < MAX_STEPS {
                    h.acc -= hdt;
                    let mut i = if inputs.is_empty() { first.clone() } else { without_edges(&first) };
                    i["dt"] = json!(hdt);
                    inputs.push(i);
                }
                if inputs.len() == MAX_STEPS {
                    h.acc = 0.0;
                }
                if inputs.is_empty() && has_edge(&first) {
                    // Too soon for an update: keep the presses for the next.
                    h.held = Some(first);
                }
            }
            if inputs.is_empty() {
                continue;
            }
            if let Some(edit) = h.scene_edit.take() {
                inputs[0]["scene-edit"] = edit;
            }
            if !h.picks.is_empty() {
                inputs[0]["picks"] = pick(id, &h.picks);
            }
            self.dirty = true;
            h.send(json!({"op": "update", "inputs": inputs}));
        }
    }

    /// Hand the renderer the hosted games' views and asset folders.
    pub fn sync(&mut self, gpu: &mut crate::gpu::Gpu) {
        self.poll();
        self.gpu_ms = if gpu.gpu_timing() { gpu.gpu_ms().map(Some) } else { Some(None) };
        for h in self.games.values_mut() {
            self.reload_assets |= std::mem::take(&mut h.reloaded);
        }
        for (id, h) in &self.games {
            if self.mounted.get(id) != Some(&h.dir) {
                gpu.mount(id, h.dir.join("assets"));
                self.mounted.insert(id.clone(), h.dir.clone());
            }
        }
        if std::mem::take(&mut self.reload_assets) {
            gpu.reload_assets();
        }
        gpu.hosted = self.views().clone();
    }

    /// The hosted games' views, by id.
    pub fn views(&mut self) -> &draw::Hosted {
        if std::mem::take(&mut self.dirty) {
            self.views = self.games.iter().map(|(id, h)| (id.clone(), h.view.clone())).collect();
        }
        &self.views
    }

    /// The hosting game's `defshader` table with every hosted game's added,
    /// under scoped names (`draw::scope_prefix`).
    pub fn shaders(&mut self, own: &Value) -> Value {
        if self.games.is_empty() {
            return own.clone();
        }
        let mut theirs = Map::new();
        for (id, h) in &self.games {
            if let Some(m) = h.shaders.as_object() {
                let p = draw::scope_prefix(id);
                theirs.extend(m.iter().map(|(k, v)| (format!("{p}{k}"), v.clone())));
            }
        }
        let theirs = Value::Object(theirs);
        if let Some((o, t)) = &self.merged
            && o == own && *t == theirs {
            return self.merged_value(own, &theirs);
        }
        self.merged = Some((own.clone(), theirs.clone()));
        self.merged_value(own, &theirs)
    }

    /// The hosting game's particle systems with every hosted game's added,
    /// under scoped names, as for shaders.
    pub fn particles(&self, own: &Value) -> Value {
        if self.games.is_empty() {
            return own.clone();
        }
        let mut theirs = Map::new();
        for (id, h) in &self.games {
            if let Some(m) = h.particles.as_object() {
                let p = draw::scope_prefix(id);
                theirs.extend(m.iter().map(|(k, v)| (format!("{p}{k}"), v.clone())));
            }
        }
        self.merged_value(own, &Value::Object(theirs))
    }

    fn merged_value(&self, own: &Value, theirs: &Value) -> Value {
        let mut m = own.as_object().cloned().unwrap_or_default();
        if let Some(t) = theirs.as_object() {
            m.extend(t.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        Value::Object(m)
    }
}

/// Start `gay-engine host <dir>` (this same executable).
fn spawn(dir: &Path, seed: u64, mute: bool) -> Result<Proc> {
    if !dir.join("main.ys").is_file() {
        bail!("no game at {} (no main.ys)", dir.display());
    }
    let exe = std::env::current_exe().context("finding the engine's executable")?;
    let mut cmd = Command::new(exe);
    cmd.arg("host").arg(dir).arg("--seed").arg(seed.to_string());
    if mute {
        cmd.arg("--mute");
    }
    Proc::new(cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?)
}

/// Input that came while a hosted game was busy, and the input after it,
/// as one: what is held now, with every press, release, typed text and
/// wheel turn in between.
fn gather(old: Value, new: Value) -> Value {
    let mut out = new;
    for k in ["pressed", "released", "repeated"] {
        if let Some(Value::Object(was)) = old.get(k) {
            let m = out[k].as_object().cloned().unwrap_or_default();
            let mut m2 = was.clone();
            m2.extend(m);
            out[k] = Value::Object(m2);
        }
    }
    for k in ["text", "paste"] {
        let a = old.get(k).and_then(Value::as_str).unwrap_or("");
        let b = out.get(k).and_then(Value::as_str).unwrap_or("");
        if !a.is_empty() {
            out[k] = json!(format!("{a}{b}"));
        }
    }
    if let (Some(om), Some(m)) = (old.get("mouse").and_then(Value::as_object), out.get_mut("mouse").and_then(Value::as_object_mut)) {
        for k in ["pressed", "released"] {
            if om.get(k) == Some(&Value::Bool(true)) {
                m.insert(k.into(), json!(true));
            }
        }
        for k in ["wheel", "wheel-x", "dx", "dy"] {
            let a = om.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            if a != 0.0 {
                let b = m.get(k).and_then(Value::as_f64).unwrap_or(0.0);
                m.insert(k.into(), json!(a + b));
            }
        }
        let c = om.get("clicks").and_then(Value::as_u64).unwrap_or(0);
        if c > m.get("clicks").and_then(Value::as_u64).unwrap_or(0) {
            m.insert("clicks".into(), json!(c));
        }
    }
    // Touches keep their presses and releases; one that ended in between
    // shows once, released.
    if let Some(Value::Array(was)) = old.get("touches") {
        let mut now = out.get("touches").and_then(Value::as_array).cloned().unwrap_or_default();
        for t in was {
            let id = t.get("id");
            match now.iter_mut().find(|n| n.get("id") == id) {
                Some(n) => {
                    for k in ["pressed", "released"] {
                        if t.get(k) == Some(&Value::Bool(true)) {
                            n[k] = json!(true);
                        }
                    }
                }
                None => {
                    let mut t = t.clone();
                    t["released"] = json!(true);
                    now.push(t);
                }
            }
        }
        now.sort_by_key(|t| t.get("id").and_then(Value::as_u64));
        out["touches"] = json!(now);
    }
    out
}

/// What a hosted game gets of its host's input: the keys and text, and
/// the mouse in its own canvas, when it is shown with `input: true`;
/// otherwise nothing pressed and the mouse at 0, 0.
fn routed(input: &Value, place: Option<&Placement>) -> Value {
    let Some(p) = place else { return json!({}) };
    let mut out = Map::new();
    for k in ["keys", "pressed", "released", "repeated", "text", "paste", "pads"] {
        if let Some(v) = input.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    let m = input.get("mouse").cloned().unwrap_or(json!({}));
    let at = [
        m.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        m.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32,
    ];
    let [gx, gy] = p.to_game(at);
    let mut mouse = json!({"x": gx, "y": gy});
    if p.contains(at) {
        for k in ["down", "pressed", "released", "wheel", "wheel-x", "clicks"] {
            if let Some(v) = m.get(k) {
                mouse[k] = v.clone();
            }
        }
        // The motion in its own canvas pixels (a hosted game can't lock the pointer).
        let d = |k: &str| m.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let (dx, dy) = (d("dx"), d("dy"));
        if dx != 0.0 || dy != 0.0 {
            let [px, py] = p.to_game([at[0] - dx, at[1] - dy]);
            mouse["dx"] = json!(gx - px);
            mouse["dy"] = json!(gy - py);
        }
    } else {
        // Mouse buttons are keys too ("mouse-left"); outside, they are up.
        for k in ["keys", "pressed", "released", "repeated"] {
            if let Some(Value::Object(set)) = out.get_mut(k) {
                set.retain(|name, _| !name.starts_with("mouse-"));
            }
        }
    }
    out.insert("mouse".into(), mouse);
    // Fingers on its canvas, in its coordinates (one that slides off is gone).
    let touches: Vec<Value> = input
        .get("touches")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let at = [t.get("x")?.as_f64()? as f32, t.get("y")?.as_f64()? as f32];
            p.contains(at).then(|| {
                let [gx, gy] = p.to_game(at);
                let mut t = t.clone();
                t["x"] = json!(gx);
                t["y"] = json!(gy);
                t
            })
        })
        .collect();
    out.insert("touches".into(), json!(touches));
    Value::Object(out)
}

/// The same input with nothing just pressed, released or typed (the second
/// and later updates in one step of the host).
fn without_edges(input: &Value) -> Value {
    let mut i = input.clone();
    for k in ["pressed", "released", "repeated"] {
        i[k] = json!({});
    }
    i["text"] = json!("");
    if let Some(m) = i.as_object_mut() {
        m.remove("paste");
    }
    if let Some(Value::Array(ts)) = i.get_mut("touches") {
        ts.retain(|t| t.get("released") != Some(&Value::Bool(true)));
        for t in ts.iter_mut() {
            t["pressed"] = json!(false);
        }
    }
    if let Some(m) = i.get_mut("mouse").and_then(Value::as_object_mut) {
        for k in ["pressed", "released"] {
            if m.contains_key(k) {
                m.insert(k.into(), json!(false));
            }
        }
        for k in ["wheel", "wheel-x", "clicks", "dx", "dy"] {
            if m.contains_key(k) {
                m.insert(k.into(), json!(0));
            }
        }
    }
    i
}

/// Something a turn-based game updates on.
fn has_edge(input: &Value) -> bool {
    let nonempty = |k: &str| input.get(k).and_then(Value::as_object).is_some_and(|m| !m.is_empty());
    nonempty("pressed")
        || nonempty("repeated")
        || input.get("text").and_then(Value::as_str).is_some_and(|t| !t.is_empty())
        || crate::net::touch_edge(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> Placement {
        let m = draw::viewport_transform::<&Value>([100.0, 50.0, 200.0, 100.0], (400, 200), "fit", None);
        Placement { id: "g".into(), rect: [100.0, 50.0, 200.0, 100.0], outer: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], game: m, input: true, camera3d: None }
    }

    #[test]
    fn routing_the_mouse() {
        let input = json!({
            "keys": {"a": true, "mouse-left": true}, "pressed": {"mouse-left": true}, "released": {}, "repeated": {},
            "text": "a", "pads": [],
            "mouse": {"x": 150, "y": 75, "down": true, "pressed": true, "released": false, "wheel": 1, "wheel-x": 0},
        });
        let r = routed(&input, Some(&place()));
        // 200x100 shows the 400x200 canvas at half size.
        assert_eq!(r["mouse"]["x"], json!(100.0));
        assert_eq!(r["mouse"]["y"], json!(50.0));
        assert_eq!(r["mouse"]["down"], true);
        assert_eq!(r["keys"]["mouse-left"], true);
        assert_eq!(r["text"], "a");
        let mut outside = input.clone();
        outside["mouse"]["x"] = json!(20);
        let r = routed(&outside, Some(&place()));
        assert_eq!(r["mouse"]["x"], json!(-160.0));
        assert!(r["mouse"].get("down").is_none());
        assert_eq!(r["keys"], json!({"a": true}));
        assert_eq!(r["pressed"], json!({}));
        assert_eq!(routed(&input, None), json!({}));
        let later = without_edges(&routed(&input, Some(&place())));
        assert_eq!(later["text"], "");
        assert_eq!(later["mouse"]["pressed"], false);
        assert_eq!(later["mouse"]["down"], true);
        assert!(!has_edge(&later));
        assert!(has_edge(&routed(&input, Some(&place()))));
    }

    #[test]
    fn routing_mouse_motion() {
        // 200x100 shows the 400x200 canvas at half size, so motion doubles.
        let input = json!({"mouse": {"x": 150, "y": 75, "dx": 20, "dy": -5}});
        let r = routed(&input, Some(&place()));
        assert_eq!((r["mouse"]["dx"].as_f64(), r["mouse"]["dy"].as_f64()), (Some(40.0), Some(-10.0)));
        // Only once per step, and summed while the hosted game was busy.
        assert_eq!(without_edges(&r)["mouse"]["dx"], 0);
        let g = gather(json!({"mouse": {"dx": 3, "dy": 1}}), json!({"mouse": {"dx": 4}}));
        assert_eq!((g["mouse"]["dx"].as_f64(), g["mouse"]["dy"].as_f64()), (Some(7.0), Some(1.0)));
        // Outside its canvas it sees no motion.
        let outside = json!({"mouse": {"x": 20, "y": 75, "dx": 20, "dy": -5}});
        assert!(routed(&outside, Some(&place()))["mouse"].get("dx").is_none());
    }

    #[test]
    fn routing_touches() {
        let t = |id: u64, x: f64, pressed: bool, released: bool| json!({"id": id, "x": x, "y": 75, "pressed": pressed, "released": released});
        let input = json!({"touches": [t(0, 150.0, true, false), t(1, 20.0, true, false)]});
        let r = routed(&input, Some(&place()));
        // Only the finger on the hosted canvas, in its coordinates.
        assert_eq!(r["touches"], json!([{"id": 0, "x": 100.0, "y": 50.0, "pressed": true, "released": false}]));
        assert!(has_edge(&r));
        let later = without_edges(&r);
        assert_eq!(later["touches"][0]["pressed"], false);
        assert!(!has_edge(&later));
        // Gathered while busy: the press is kept, and a finger that went
        // away in between shows released.
        let g = gather(json!({"touches": [t(0, 1.0, true, false), t(2, 3.0, false, false)]}), json!({"touches": [t(0, 2.0, false, false)]}));
        assert_eq!(g["touches"], json!([t(0, 2.0, true, false), t(2, 3.0, false, true)]));
        assert_eq!(without_edges(&g)["touches"], json!([t(0, 2.0, false, false)]));
    }

    #[cfg(unix)]
    #[test]
    fn a_process_that_ends_while_paused_is_reaped() {
        let child = Command::new("true").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut hosts = Hosts::new(1);
        let mut h = Host::new(PathBuf::from("."), false, json!({}));
        h.proc = Some(Proc::new(child).unwrap());
        for _ in 0..200 {
            if let Some(Some(c)) = h.proc.as_mut().map(|p| p.child.as_mut())
                && c.try_wait().ok().flatten().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        hosts.games.insert("g".into(), h);
        let st = hosts.status();
        assert_eq!(st["g"]["status"], "error");
        assert!(hosts.games["g"].proc.is_none());
        assert!(hosts.views()["g"].error.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn a_stuck_game_never_blocks_and_says_so() {
        // `sleep` reads nothing and answers nothing: a game stuck in a loop.
        let child = Command::new("sleep").arg("30").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut hosts = Hosts::new(1);
        let mut h = Host::new(PathBuf::from("."), false, json!({}));
        h.proc = Some(Proc::new(child).unwrap());
        h.playing = true;
        hosts.games.insert("g".into(), h);
        let t = Instant::now();
        hosts.effect(&json!({"game": "step", "id": "g", "ticks": 3}));
        hosts.advance(&json!({"pressed": {"a": true}}), 1.0 / 60.0, &[], &mut |_, _| json!([]));
        assert!(t.elapsed() < Duration::from_millis(500));
        assert_eq!(hosts.status()["g"]["busy"], true);
        // Its update waits, holding the input, until the step is answered.
        assert!(hosts.games["g"].held.is_some());
        hosts.games.get_mut("g").unwrap().sent[0].1 -= SLOW;
        hosts.status();
        let note = hosts.views()["g"].error.clone().unwrap_or_default();
        assert!(note.contains("not answering"), "{note}");
        let t = Instant::now();
        hosts.effect(&json!({"game": "close", "id": "g"}));
        assert!(t.elapsed() < Duration::from_millis(100));
    }

    #[cfg(unix)]
    #[test]
    fn an_answer_is_taken_while_another_is_pending() {
        // Answers the first request (by echoing it) and then nothing.
        let child = Command::new("sh")
            .args(["-c", "read l; echo \"$l\"; sleep 30"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut hosts = Hosts::new(1);
        let mut h = Host::new(PathBuf::from("."), false, json!({}));
        h.proc = Some(Proc::new(child).unwrap());
        hosts.games.insert("g".into(), h);
        hosts.effect(&json!({"game": "state", "id": "g"}));
        hosts.effect(&json!({"game": "step", "id": "g"}));
        hosts.status();
        hosts.views();
        let t = Instant::now();
        while !hosts.answered() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // The state's answer came: a turn-based host updates to see it, and
        // the view is handed on even though the step is still pending.
        assert!(hosts.dirty);
        let st = hosts.status();
        assert_eq!(st["g"]["busy"], true);
        assert!(st["g"].get("state").is_some());
        assert!(!hosts.answered());
    }

    #[test]
    fn input_gathered_while_busy() {
        let a = json!({"keys": {"a": true}, "pressed": {"a": true}, "text": "a",
            "mouse": {"x": 1, "y": 1, "pressed": true, "wheel": 1, "clicks": 2}});
        let b = json!({"keys": {"b": true}, "pressed": {"b": true}, "text": "b",
            "mouse": {"x": 5, "y": 6, "pressed": false, "wheel": 1, "clicks": 0}});
        let g = gather(a, b);
        assert_eq!(g["keys"], json!({"b": true}));
        assert_eq!(g["pressed"], json!({"a": true, "b": true}));
        assert_eq!(g["text"], "ab");
        assert_eq!(g["mouse"], json!({"x": 5, "y": 6, "pressed": true, "wheel": 2.0, "clicks": 2}));
    }

    #[test]
    fn scene_overrides() {
        let old = json!({"scenes": {"a": 1}, "prefabs": {"p": 2}});
        assert_eq!(overrides(&json!({"scenes": {"b": 3}}), &old), json!({"scenes": {"b": 3}, "prefabs": {"p": 2}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}));
        assert_eq!(overrides(&json!({}), &Value::Null), json!({"scenes": {}, "prefabs": {}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}));
        let with_input = overrides(&json!({"input": {"actions": {"jump": ["k"]}}}), &old);
        assert_eq!(with_input["input"]["actions"]["jump"], json!(["k"]));
        assert_eq!(overrides(&json!({"scenes": {}}), &with_input)["input"], with_input["input"]);
    }
}
