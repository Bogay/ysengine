//! The hosted game inside its own process (`gay host`): it reads requests on stdin and answers
//! each with one line on stdout.

use super::ops::{self, key, overrides};
use super::{meshes, pair, replay, wake, KEEP_IDS, MAX_LOGS, MAX_TAKE, TIME_LIMIT_MS};
use anyhow::{bail, Context, Result};
use gay_core::game::Game;
use gay_core::platform::Overlay;
use gay_core::save::Saves;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `gay host <dir> [--seed N] [--mute]`: run a hosted game, reading
/// requests (one JSON object per line) on stdin and answering each with one
/// line on stdout. Anything the game prints goes to stderr.
pub fn serve_child(mut args: impl Iterator<Item = String>) -> Result<()> {
    let usage = "usage: gay host <game-dir> [--seed N] [--mute] [--sandboxed [--allow LIST]]";
    let dir = PathBuf::from(args.next().context(usage)?);
    let (mut seed, mut mute, mut sandboxed) = (1u64, false, None::<gay_core::sandbox::Allow>);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--seed" => seed = args.next().context(usage)?.parse()?,
            "--mute" => mute = true,
            // A game package, or a game a sandboxed game hosts (src/host_pack.rs).
            "--sandboxed" => sandboxed = Some(sandboxed.unwrap_or_default()),
            "--allow" => sandboxed.get_or_insert_default().add(&args.next().context(usage)?)?,
            other => bail!("unknown argument {other}\n{usage}"),
        }
    }
    if let Some(a) = sandboxed {
        gay_core::sandbox::set(a);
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
        let req: Value = match gay_formats::load::trusted_json(&line) {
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
pub(crate) fn die_with_parent() {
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
pub(crate) fn protocol_out() -> Box<dyn Write> {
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
pub(super) struct Child_ {
    dir: PathBuf,
    pub(super) seed: u64,
    pub(super) game: Option<Game>,
    /// Why there is no game (main.ys missing, a load error).
    failed: Option<String>,
    audio: gay_desktop::audio::Audio,
    /// Kept states: name -> (id in YS, tick, physics, meshes).
    kept: BTreeMap<String, (u64, u64, gay_physics::Physics, meshes::Made)>,
    /// Time-travel timeline: (tick, kept_id) in chronological order.
    pub(super) timeline: VecDeque<(u64, u64)>,
    /// When scrubbed back, the kept_id currently restored; future entries are
    /// forgotten on the next update or play.
    scrubbed_kept: Option<u64>,
    next_keep: u64,
    last_reload_check: std::time::Instant,
    /// Each update's times since the profiler was turned on (crates/gay-ys-host/src/frames.rs).
    frames: gay_ys_host::frames::FrameHistory,
    /// The in-memory files an open or restart gave, laid over the folder.
    files: Overlay<gay_desktop::os::Desktop>,
    /// How long one update may run (ms), as the open effect said.
    time_limit: f64,
    /// The files in memory, as the last open or restart gave them.
    files_given: Value,
    /// The take: the inputs of the updates since the game started (None
    /// when it can't be replayed from the start), and the tick it started at.
    pub(super) take: Option<Vec<Value>>,
    take_from: u64,
    /// The last movie's progress (see `movie`).
    movie: Option<Arc<std::sync::Mutex<Value>>>,
    /// Its `to-host` messages since the last reply.
    outbox: Vec<Value>,
    /// Its `log` effects since the last reply: `{"tick" "text"}`.
    logs: Vec<Value>,
    meshes: meshes::Meshes,
    before: pair::Before,
    /// The recording it plays (host/replay.rs), and its header until the game has opened.
    pub(super) replay: Option<replay::Replay>,
    pub(super) recording: Option<crate::Recording>,
    pub(super) wake: Option<Option<f64>>,
    /// Its requests go out (src/host_answers.rs).
    pub(super) live: bool,
}

/// The `"time-limit"` an effect or request gives, in ms (a positive number).
fn time_limit_of(e: &Value) -> Option<f64> {
    e.get("time-limit").and_then(Value::as_f64).filter(|ms| *ms > 0.0)
}

impl Child_ {
    pub(super) fn new(dir: PathBuf, seed: u64, mute: bool) -> Child_ {
        let audio = if mute { gay_desktop::audio::Audio::silent() } else { gay_desktop::audio::Audio::open(dir.join("assets")) };
        let files = Overlay::new(gay_desktop::os::Desktop::PLAYER.with_hooks(crate::runtime_packs::http_hooks()), &dir);
        Child_ {
            files,
            time_limit: TIME_LIMIT_MS,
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
            frames: Default::default(),
            files_given: Value::Null,
            take: None,
            take_from: 0,
            movie: None,
            outbox: Vec::new(),
            logs: Vec::new(),
            meshes: Default::default(),
            before: Default::default(),
            replay: None,
            recording: None,
            wake: None,
            live: false,
        }
    }

    /// The time-travel history starts over from the state as it is now (a
    /// replay has none).
    fn new_history(&mut self) {
        self.timeline.clear();
        self.scrubbed_kept = None;
        if self.replay.is_none()
            && let Some(g) = &mut self.game
            && let Some(id) = g.keep()
        {
            self.timeline.push_back((g.tick, id));
        }
    }

    /// A new take starts from the game as it is now (just started).
    fn new_take(&mut self) {
        self.take = self.replay.is_none().then(Vec::new);
        self.take_from = self.game.as_ref().map_or(0, |g| g.tick);
    }

    fn movie_rendering(&self) -> bool {
        self.movie.as_ref().is_some_and(|m| m.lock().map(|v| v["status"] == "rendering").unwrap_or(false))
    }

    /// `movie`: render the take into `out` on a thread (see the module's doc).
    fn start_movie(&mut self, out: &str, req: &Value) -> Result<(), String> {
        if self.movie_rendering() {
            return Err("a movie is still rendering".into());
        }
        if self.replay.is_some() {
            return Err("this game plays a recording already: `gay movie` renders it".into());
        }
        let take = self.take.clone().filter(|t| !t.is_empty()).ok_or("nothing to render yet: play the game first (a recall or a reload of main.ys starts the take over)")?;
        let rel = Path::new(out);
        if out.is_empty() || rel.is_absolute() || out.contains(':') || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(format!("movie: out must be a relative path inside the game's folder, not {out:?}"));
        }
        let (path, shown) = crate::movie::free_place(self.dir.join(rel), out);
        let num = |k: &str| req.get(k).and_then(Value::as_f64);
        let opts = crate::movie::Opts { from: num("from"), to: num("to"), fps: num("fps"), scale: num("scale") };
        let mute = req.get("mute").and_then(Value::as_bool).unwrap_or(false);
        let g = self.game.as_ref().ok_or("no game")?;
        let (dir, seed, overrides, files, limit) = (self.dir.clone(), self.seed, g.scene_overrides.clone(), self.files_given.clone(), self.time_limit);
        let rate = g.config.tick_rate;
        let of = match (rate, opts.fps) {
            (0, _) => take.len() as f64 + 1.0,
            (r, fps) => (take.len() as f64 / r as f64) * fps.unwrap_or(r as f64) + 1.0,
        };
        let status = Arc::new(std::sync::Mutex::new(json!({"status": "rendering", "frames": 0, "of": of.round(), "out": shown})));
        self.movie = Some(status.clone());
        std::thread::spawn(move || {
            let made = (|| -> Result<()> {
                let files_os = Overlay::new(gay_core::platform::Native, &dir);
                if !files.is_null() {
                    files_os.set(&files).map_err(anyhow::Error::msg)?;
                }
                let mut game = Game::open_on(Box::new(files_os), &dir, seed, Saves::default(), Value::Null, overrides)?;
                game.set_time_limit(limit);
                if let Some(e) = &game.error {
                    bail!("{e}");
                }
                let mut h = crate::Headless::with_game(game, take.into(), 1.0)?;
                let st = status.clone();
                crate::movie::run(&mut h, &path, &opts, true, mute, &mut |k, _| {
                    if let Ok(mut v) = st.lock() {
                        v["frames"] = json!(k);
                    }
                })
            })();
            if let Ok(mut v) = status.lock() {
                match made {
                    Ok(()) => v["status"] = json!("done"),
                    Err(e) => {
                        v["status"] = json!("error");
                        v["error"] = json!(format!("{e:#}"));
                    }
                }
            }
        });
        Ok(())
    }

    /// Open the game (its files in memory laid over its folder) with the
    /// scene `overrides`, replacing the one that runs.
    fn open_game(&mut self, req: &Value, overrides: Value) {
        let given = match req.get("files") {
            Some(f) if !f.is_null() => {
                self.files_given = f.clone();
                self.files.set(f).map(drop)
            }
            _ => Ok(()),
        };
        if let Some(ms) = time_limit_of(req) {
            self.time_limit = ms;
        }
        let opened = given.map_err(anyhow::Error::msg).and_then(|()| {
            let saves = self.replay_saves().unwrap_or_else(|| crate::host_saves::child(req, self.game.as_ref().map(|g| &g.saves)));
            Game::open_on(Box::new(self.files.clone()), &self.dir, self.seed, saves, Value::Null, overrides)
        });
        match opened {
            Ok(mut g) => {
                crate::host_answers::set_live(&mut g, self.live);
                g.set_time_limit(self.time_limit);
                g.history = crate::devtools::HISTORY;
                g.history_bytes = crate::devtools::HISTORY_BYTES;
                self.replaying(&mut g);
                // Code that failed to load has no state to keep (and no engine-keep).
                let runs = g.error.is_none() && !g.load_failed();
                self.game = Some(g);
                self.timeline.clear();
                self.scrubbed_kept = None;
                if runs {
                    self.new_history();
                }
                self.failed = None;
                self.new_take();
            }
            Err(e) => self.failed = Some(format!("{e:#}")),
        }
    }

    pub(super) fn handle(&mut self, req: &Value) -> Value {
        let op = req.get("op").and_then(Value::as_str).unwrap_or("");
        let mut extra = Map::new();
        if matches!(op, "open" | "restart" | "scrub" | "recall" | "set-state" | "eval") {
            self.before = pair::Before::Cut;
        }
        match op {
            "open" => {
                self.live = req.get("live") == Some(&Value::Bool(true));
                match self.open_replay(req) {
                    Ok(()) => self.open_game(req, overrides(req, &Value::Null)),
                    Err(e) => self.failed = Some(format!("{e:#}")),
                }
            }
            _ if self.game.is_none() => {}
            "saves-dir" => crate::host_saves::saves_dir(self.game.as_mut(), req),
            "restart" => {
                // A restart runs the code as it is now (an editor saved it),
                // and a load error stays until the code is fixed.
                let mut reopen = false;
                if let Some(f) = req.get("files").filter(|f| !f.is_null()) {
                    match self.files.set(f) {
                        Ok(true) => {
                            self.files_given = f.clone();
                            reopen = true
                        }
                        Ok(false) => {}
                        Err(e) => {
                            extra.insert("problem".into(), json!(e));
                        }
                    }
                }
                if reopen {
                    // New files are a new program: open it afresh (a hot
                    // reload would keep the old definitions of code that ran
                    // into its time limit); its kept states go with the old
                    // runtime. Its init runs, as a restart's does.
                    let old = self.game.as_ref().map_or(Value::Null, |g| g.scene_overrides.clone());
                    self.kept.clear();
                    self.open_game(req, overrides(req, &old));
                    return self.reply(extra);
                }
                let now = std::time::Instant::now();
                self.last_reload_check = now.checked_sub(std::time::Duration::from_secs(1)).unwrap_or(now);
                self.poll_reload(&mut extra);
                let g = self.game.as_mut().unwrap();
                if let Some(ms) = time_limit_of(req) {
                    self.time_limit = ms;
                    g.set_time_limit(ms);
                }
                g.scene_overrides = overrides(req, &g.scene_overrides);
                if !g.load_failed() {
                    g.error = None;
                    if let Some(r) = &self.replay {
                        g.saves = r.saves.clone();
                    }
                    g.start();
                    g.clear_history();
                    self.new_history();
                    self.new_take();
                }
            }
            "update" => {
                self.poll_reload(&mut extra);
                let inputs = req.get("inputs").and_then(Value::as_array).cloned().unwrap_or_default();
                let inputs = self.recorded(inputs, self.game.as_ref().map_or(0, |g| g.tick));
                let g = self.game.as_mut().unwrap();
                let mut watch = replay::Watch::new(req, g);
                if let Some(kept_id) = self.scrubbed_kept.take() {
                    g.forget_after(kept_id);
                    if let Some(pos) = self.timeline.iter().position(|(_, id)| *id == kept_id) {
                        self.timeline.truncate(pos + 1);
                    }
                }
                let n = inputs.len();
                for (i, mut input) in inputs.into_iter().enumerate() {
                    if g.error.is_some() {
                        break;
                    }
                    // A tick-rate effect may change the rate between updates.
                    let dt = if g.config.tick_rate == 0 { 0.0 } else { 1.0 / g.config.tick_rate as f64 };
                    gay_render::host_input::fill_input(&mut input, dt, g.tick);
                    if let Some(t) = &mut self.take {
                        if t.len() < MAX_TAKE {
                            t.push(input.clone());
                        } else {
                            self.take = None;
                        }
                    }
                    self.before.update(i, n, g);
                    if self.replay.is_some() {
                        replay::answer(g, &mut input);
                    }
                    let started = std::time::Instant::now();
                    // Only the last two views leave this process (a history keeps each).
                    let fx = g.update_shown(&input, i + 2 >= n);
                    if let Some(w) = &mut watch {
                        w.see(g);
                    }
                    self.frames.set_rate(g.config.tick_rate);
                    self.frames.tick(g.tick, started.elapsed().as_secs_f64() * 1000.0, g.ys_time.as_secs_f64() * 1000.0);
                    // Its messages for the hosting game go back with the reply.
                    let (to_host, fx): (Vec<Value>, Vec<Value>) = fx
                        .into_iter()
                        .filter(|e| e.get("game").is_none())
                        .partition(|e| e.get("to-host").is_some());
                    self.outbox.extend(to_host.into_iter().map(|mut e| e["to-host"].take()));
                    for m in fx.iter().filter_map(|e| e.get("log")) {
                        self.logs.push(json!({"tick": g.tick, "text": ops::log_text(m)}));
                    }
                    if self.logs.len() > MAX_LOGS {
                        self.logs.drain(..self.logs.len() - MAX_LOGS);
                    }
                    self.meshes.take(&fx);
                    self.wake = wake::of_effects(&fx).or(self.wake);
                    // Sounds and logs here; a hosted game can't quit its host.
                    self.audio.game_started(g.starts, &g.config.buses);
                    let rate = g.config.tick_rate;
                    self.audio.set_tick((rate > 0).then(|| g.tick as f64 / f64::from(rate)));
                    crate::apply_effects(None, &fx, None, &mut self.audio, None, None, None, false);
                    if let Some(id) = g.last_kept
                        && self.timeline.back().map(|(t, _)| *t) != Some(g.tick)
                    {
                        self.timeline.push_back((g.tick, id));
                    }
                }
                if let Some(w) = watch {
                    w.reply(&mut extra);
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
                    // The take goes on from here, as the history does.
                    if let Some(t) = &mut self.take {
                        match snap_tick.checked_sub(self.take_from) {
                            Some(n) => t.truncate(n as usize),
                            None => self.take = None,
                        }
                    }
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
                        self.kept.insert(name, (id, g.tick, g.physics.clone(), self.meshes.now()));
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
                    Some((id, tick, physics, made)) => {
                        g.recall(*id, *tick, physics.clone());
                        self.meshes.back_to(made);
                        // A kept state can't be replayed from the start.
                        self.take = None;
                        g.clear_history();
                        self.new_history();
                    }
                    None => {
                        extra.insert("problem".into(), json!(format!("recall: nothing kept as {name:?}")));
                    }
                }
            }
            "state" | "set-state" | "eval" | "debug" | "profile" => {
                let g = self.game.as_mut().unwrap();
                ops::side_op(g, &mut self.frames, op, req, &mut extra);
            }
            "movie" => {
                // Without `out`: only the progress, which every reply carries.
                if let Some(out) = req.get("out").and_then(Value::as_str)
                    && let Err(e) = self.start_movie(out, req)
                {
                    extra.insert("problem".into(), json!(e.clone()));
                    // A movie still rendering keeps its progress; else this is the news.
                    if !self.movie_rendering() {
                        self.movie = Some(Arc::new(std::sync::Mutex::new(json!({"status": "error", "error": e}))));
                    }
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
            // New code: the take can't be replayed from the start any more.
            self.take = None;
            self.audio.reload();
            extra.insert("reloaded".into(), json!(true));
        }
    }

    fn reply(&mut self, mut extra: Map<String, Value>) -> Value {
        self.wake_reply(&mut extra);
        self.replay_reply(&mut extra);
        std::mem::take(&mut self.before).reply(&mut extra);
        if !self.outbox.is_empty() {
            extra.insert("messages".into(), Value::Array(std::mem::take(&mut self.outbox)));
        }
        if !self.logs.is_empty() {
            extra.insert("logs".into(), Value::Array(std::mem::take(&mut self.logs)));
        }
        if let Some(m) = self.movie.as_ref().and_then(|m| m.lock().ok().map(|v| v.clone())) {
            extra.insert("movie".into(), m);
        }
        let Some(g) = &mut self.game else {
            extra.insert("error".into(), json!(self.failed.clone().unwrap_or_else(|| "not open".into())));
            extra.insert("tick".into(), json!(0));
            return Value::Object(extra);
        };
        if let Some(a) = crate::host_answers::take(g) {
            extra.insert("answers".into(), a);
        }
        // Init's meshes go with the first reply, before any update: a game
        // opened paused shows them too.
        self.meshes.take(&g.take_init_meshes());
        let made = self.meshes.send();
        if !made.is_empty() {
            extra.insert("meshes".into(), Value::Array(made));
        }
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
        ops::debug_reply(g, &mut extra);
        Value::Object(extra)
    }
}
