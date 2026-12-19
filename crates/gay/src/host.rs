//! Hosted games: a game (an editor, a launcher) runs another game beside
//! itself and shows it with the `viewport` draw command.
//!
//! A hosted game runs in its own process (so a crash or an endless loop in
//! it leaves its host running): `gay host <dir>` holds a `Game` and answers JSON lines
//! on stdin/stdout, one reply per request (`serve_child`). The engine that
//! hosts it (`Hosts`) drives it from the `game` effects of its own game:
//!
//!   {"game" "open" "id" id "dir" "examples/games/tumble" "scenes" {...} "prefabs" {...}}
//!   {"game" "restart" "id" id "scenes" ... "prefabs" ...}
//!   {"game" "play"|"pause"|"close" "id" id}
//!   {"game" "step" "id" id "ticks" n}
//!   {"game" "keep"|"recall" "id" id "as" k}
//!   {"game" "state" "id" id}, {"game" "set-state" "id" id "state" s}
//!   {"game" "scene-edit" "id" id "edit" {...}}
//!   {"game" "movie" "id" id "out" "movies/take.mp4" "fps" n "scale" n "mute" b}
//!
//! and tells it about them in the next input, as `input.games` = `{id:
//! {"status" "paused"|"playing"|"error" "tick" n "config" {...} "error" msg
//! "state" s "movie" {...}}}`. The hosted game's draw commands never reach the hosting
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
//!
//! `movie` renders the take: every update the hosted game ran since it was
//! opened or restarted (back to the tick a scrub left it at), replayed from
//! the start in a fresh copy of the game, with the same files in memory and
//! scene overrides, by `gay movie`'s code (src/tools/movie.rs) on a thread
//! of the hosted game's process, so the game plays on meanwhile. `out` is
//! relative to the game's folder; a video without ffmpeg on the PATH becomes
//! a folder of PNG frames. Its progress comes back as `movie`: `{"status"
//! "rendering"|"done"|"error" "frames" k "of" n "out" path "error" msg}`.
//! A recall or a hot reload of main.ys ends the take (it could not be
//! replayed from the start); the next restart begins a new one.

use crate::draw::{self, HostedView, Placement};
use crate::host_input::{gather, has_edge, routed, without_edges};
use crate::game::Game;
use crate::platform::Overlay;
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

/// `gay host <dir> [--seed N] [--mute]`: run a hosted game, reading
/// requests (one JSON object per line) on stdin and answering each with one
/// line on stdout. Anything the game prints goes to stderr.
pub fn serve_child(mut args: impl Iterator<Item = String>) -> Result<()> {
    let usage = "usage: gay host <game-dir> [--seed N] [--mute] [--sandboxed [--allow LIST]]";
    let dir = PathBuf::from(args.next().context(usage)?);
    let (mut seed, mut mute, mut sandboxed) = (1u64, false, None::<crate::sandbox::Allow>);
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
        crate::sandbox::set(a);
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
    /// Why there is no game (main.ys missing, a load error).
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
    /// Each update's times since the profiler was turned on (crates/gay-ys-host/src/frames.rs).
    frames: crate::frames::FrameHistory,
    /// The in-memory files an open or restart gave, laid over the folder.
    files: Overlay<crate::platform::Native>,
    /// How long one update may run (ms), as the open effect said.
    time_limit: f64,
    /// The files in memory, as the last open or restart gave them.
    files_given: Value,
    /// The take: the inputs of the updates since the game started (None
    /// when it can't be replayed from the start), and the tick it started at.
    take: Option<Vec<Value>>,
    take_from: u64,
    /// The last movie's progress (see `movie`).
    movie: Option<Arc<std::sync::Mutex<Value>>>,
    /// Its `to-host` messages since the last reply.
    outbox: Vec<Value>,
    /// Its requests go out (src/host_answers.rs).
    live: bool,
}

/// The longest take a movie renders: an hour at 60 updates a second.
const MAX_TAKE: usize = 60 * 60 * 60;

/// How long a hosted game's update (or a restart's init) may run unless its
/// open effect gives a `"time-limit"` (ms): a runaway loop of a player's
/// program stops with an error the host can see, in a game that updates
/// 60 times a second. At most ysc's own limit for one step (5 s).
pub const TIME_LIMIT_MS: f64 = 1000.0;

/// The `"time-limit"` an effect or request gives, in ms (a positive number).
fn time_limit_of(e: &Value) -> Option<f64> {
    e.get("time-limit").and_then(Value::as_f64).filter(|ms| *ms > 0.0)
}

impl Child_ {
    fn new(dir: PathBuf, seed: u64, mute: bool) -> Child_ {
        let audio = if mute { crate::audio::Audio::silent() } else { crate::audio::Audio::open(dir.join("assets")) };
        let files = Overlay::new(crate::platform::Native, &dir);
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
            live: false,
        }
    }

    /// A new take starts from the game as it is now (just started).
    fn new_take(&mut self) {
        self.take = Some(Vec::new());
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
        let take = self.take.clone().filter(|t| !t.is_empty()).ok_or("nothing to render yet: play the game first (a recall or a reload of main.ys starts the take over)")?;
        let rel = Path::new(out);
        if out.is_empty() || rel.is_absolute() || out.contains(':') || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err(format!("movie: out must be a relative path inside the game's folder, not {out:?}"));
        }
        let mut path = self.dir.join(rel);
        let mut shown = out.to_string();
        let video = path.extension().and_then(|e| e.to_str()).is_some_and(|e| !e.eq_ignore_ascii_case("gif"));
        if video && !crate::movie::has_ffmpeg() {
            // No ffmpeg: PNG frames (and audio.wav) in a folder of that name.
            path = path.with_extension("");
            shown = Path::new(out).with_extension("").to_string_lossy().into_owned();
        }
        // Never over a movie already there (the editor numbers its movies
        // from 1 again each session): name-2.mp4, name-3.mp4, ...
        if path.exists() {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            let free = (2u32..).map(|n| path.with_file_name(format!("{stem}-{n}{ext}"))).find(|p| !p.exists()).expect("a free name");
            shown = Path::new(&shown).with_file_name(free.file_name().unwrap_or_default()).to_string_lossy().into_owned();
            path = free;
        }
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
                let files_os = Overlay::new(crate::platform::Native, &dir);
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
                crate::movie::run(&mut h, &path, &opts, true, mute, &mut |k| {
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
            let saves = crate::host_saves::child(req, self.game.as_ref().map(|g| &g.saves));
            Game::open_on(Box::new(self.files.clone()), &self.dir, self.seed, saves, Value::Null, overrides)
        });
        match opened {
            Ok(mut g) => {
                crate::host_answers::set_live(&mut g, self.live);
                g.set_time_limit(self.time_limit);
                g.history = crate::devtools::HISTORY;
                g.history_bytes = crate::devtools::HISTORY_BYTES;
                self.timeline.clear();
                self.scrubbed_kept = None;
                // Code that failed to load has no state to keep (and no engine-keep).
                if g.error.is_none()
                    && !g.load_failed()
                    && let Some(id) = g.keep()
                {
                    self.timeline.push_back((g.tick, id));
                }
                self.game = Some(g);
                self.failed = None;
                self.new_take();
            }
            Err(e) => self.failed = Some(format!("{e:#}")),
        }
    }

    fn handle(&mut self, req: &Value) -> Value {
        let op = req.get("op").and_then(Value::as_str).unwrap_or("");
        let mut extra = Map::new();
        match op {
            "open" => {
                self.live = req.get("live") == Some(&Value::Bool(true));
                self.open_game(req, overrides(req, &Value::Null))
            }
            _ if self.game.is_none() => {}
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
                    g.start();
                    g.clear_history();
                    self.timeline.clear();
                    self.scrubbed_kept = None;
                    if let Some(id) = g.keep() {
                        self.timeline.push_back((g.tick, id));
                    }
                    self.new_take();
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
                    if let Some(t) = &mut self.take {
                        if t.len() < MAX_TAKE {
                            t.push(input.clone());
                        } else {
                            self.take = None;
                        }
                    }
                    let started = std::time::Instant::now();
                    let fx = g.update(&input);
                    self.frames.set_rate(g.config.tick_rate);
                    self.frames.tick(g.tick, started.elapsed().as_secs_f64() * 1000.0, g.ys_time.as_secs_f64() * 1000.0);
                    // Its messages for the hosting game go back with the reply.
                    let (to_host, fx): (Vec<Value>, Vec<Value>) = fx
                        .into_iter()
                        .filter(|e| e.get("game").is_none())
                        .partition(|e| e.get("to-host").is_some());
                    self.outbox.extend(to_host.into_iter().map(|mut e| e["to-host"].take()));
                    // Sounds and logs here; a hosted game can't quit its host.
                    self.audio.game_started(g.starts);
                    let rate = g.config.tick_rate;
                    self.audio.set_tick((rate > 0).then(|| g.tick as f64 / f64::from(rate)));
                    crate::apply_effects(None, &fx, None, &mut self.audio, None, None, None, false);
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
                        // A kept state can't be replayed from the start.
                        self.take = None;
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
                    let p = g.profile_take_all();
                    let rows: Vec<Value> =
                        p.rows.iter().map(crate::profiler::Row::to_json).collect();
                    extra.insert("profile".into(), Value::Array(rows));
                    let memory = crate::memprof::section(g);
                    extra.insert("memory".into(), memory.clone());
                    extra.insert("frames".into(), self.frames.report());
                    // The whole report (call tree too) when asked for.
                    if req.get("report").and_then(Value::as_bool) == Some(true) {
                        let mut r = crate::profiler::report(crate::profiler::ReportBase {
                            runtime: g.runtime_version(),
                            profile: &p,
                            gpu: None,
                        });
                        r.insert("frames".into(), self.frames.report());
                        r.insert("memory".into(), memory);
                        extra.insert("profile-report".into(), Value::Object(r));
                    }
                }
                if req.get("on").and_then(Value::as_bool) == Some(true) {
                    self.frames.clear();
                }
                if let Some(on) = req.get("on").and_then(Value::as_bool) {
                    g.profile(on);
                }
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
        if !self.outbox.is_empty() {
            extra.insert("messages".into(), Value::Array(std::mem::take(&mut self.outbox)));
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

/// The scene overrides a request gives (`scenes`, `prefabs`, `animations`, `tilesets`, `particles`, `input`, and `edit`), each kind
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
    // env.edit ({"scene" path}: the scene file an editor has open), kept the same way.
    match req.get("edit") {
        Some(v @ Value::Object(_)) => out["edit"] = v.clone(),
        Some(Value::Null) | None => {
            if let Some(v) = old.get("edit").filter(|v| v.is_object()) {
                out["edit"] = v.clone();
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

/// What an open or restart effect carries to the hosted game's process
/// besides the scene kinds: its files in memory, its update time limit, an
/// editor's unsaved input.yaml (`input`) and the scene it has open (`edit`,
/// env.edit). `overrides` keeps the last two across restarts.
const CARRIED: [&str; 4] = ["files", "time-limit", crate::scenes::INPUT, "edit"];

/// The games a game hosts, by the id its effects gave them.
pub struct Hosts {
    games: BTreeMap<String, Host>,
    /// Where `dir` in an open effect starts from: the folder being edited
    /// under `gay edit <dir>` (game.files.root), else the current
    /// directory (`run`, `replay`, `shot`).
    pub root: PathBuf,
    /// The hosting game's own folder, which `dir` in an open effect starts
    /// from first (`resolve`). None where `root` is all there is (the editor).
    pub game_dir: Option<PathBuf>,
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
    /// An interactive run: hosted games' requests go out (src/host_answers.rs).
    pub live: bool,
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
    /// Games in windows of their own (`"display" "window"`, src/launch.rs).
    pub windows: crate::launch::Launches,
    /// Saves of game packages in viewports (src/host_saves.rs).
    pub(crate) pack_saves: crate::host_saves::PackSaves,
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
    profile_report: Option<Value>,
    /// The memory section that came with the profile rows (src/tools/memprof.rs).
    memory: Option<Value>,
    /// The per-tick times that came with the profile take (crates/gay-ys-host/src/frames.rs).
    frames: Option<Value>,
    /// Its profiler is on: its status carries the GPU's frame time.
    profiling: bool,
    view: Arc<HostedView>,
    shaders: Value,
    /// Its particle systems (src/game/ `particles`).
    particles: Value,
    /// Unspent time (seconds) toward the next update.
    acc: f64,
    /// The game's own pick effects, answered in its next input.
    picks: Vec<Value>,
    /// A scene edit for its next update.
    scene_edit: Option<Value>,
    /// Messages from the hosting game (`host-send`), for its next update's
    /// `from-host`.
    inbox: Vec<Value>,
    /// Its `to-host` messages, for the hosting game's next input.
    messages: Vec<Value>,
    /// Answers to its requests: for the hosting game's next input, and
    /// (from that input) for its own next update (src/host_answers.rs).
    answers: Value,
    deliver: Value,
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
    /// Its movie's progress as the last reply gave it, and when that
    /// progress was last asked for while the game doesn't update.
    movie: Option<Value>,
    movie_asked: Option<Instant>,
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
            profile_report: None,
            memory: None,
            frames: None,
            profiling: false,
            view: Arc::new(HostedView::default()),
            shaders: Value::Null,
            particles: Value::Null,
            acc: 0.0,
            picks: Vec::new(),
            scene_edit: None,
            inbox: Vec::new(),
            messages: Vec::new(),
            answers: Value::Null,
            deliver: Value::Null,
            reloaded: false,
            rate: None,
            sent: VecDeque::new(),
            wait,
            opened,
            held: None,
            slow: 0,
            news: false,
            movie: None,
            movie_asked: None,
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
    /// game (loading its YS and assets) can take seconds by itself.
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
        if let Some(m) = r.get("movie") {
            self.movie = Some(m.clone());
        }
        self.slow = 0;
        if let Some(Value::Array(m)) = r.get("messages")
            && !m.is_empty()
        {
            self.messages.extend(m.iter().cloned());
            // A turn-based hosting game updates to read them.
            self.news = true;
        }
        if let Some(a) = r.get("answers") {
            crate::host_answers::merge(&mut self.answers, a);
            self.news = true;
        }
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
        s
    }
}

impl Hosts {
    pub fn new(seed: u64) -> Hosts {
        Hosts {
            games: BTreeMap::new(),
            root: PathBuf::from("."),
            game_dir: None,
            seed,
            mute: false,
            wait: false,
            used: false,
            live: false,
            dirty: false,
            views: draw::Hosted::new(),
            reload_assets: false,
            mounted: BTreeMap::new(),
            merged: None,
            gpu_ms: None,
            windows: Default::default(),
            pack_saves: Default::default(),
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
        self.games.values().any(|h| h.news) || self.windows.poll()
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
        let mut all = self.windows.status();
        all.extend(self.games.iter_mut().map(|(id, h)| (id.clone(), h.status(gpu_ms))));
        self.pack_saves.report(&mut all);
        Value::Object(all)
    }

    /// Does a hosted game run from this folder (a kept game package,
    /// which `pack-forget` keeps till it closes)?
    pub fn runs_from(&mut self, dir: &Path) -> bool {
        self.games.values().any(|h| h.proc.is_some() && h.dir == dir) || self.windows.runs_from(dir)
    }

    /// Carry out one `game` effect.
    pub fn effect(&mut self, e: &Value) {
        self.used = true;
        let what = e.get("game").and_then(Value::as_str).unwrap_or("");
        let Some(id) = e.get("id").and_then(Value::as_str).map(str::to_string) else {
            eprintln!("[host] a game effect needs an id: {e}");
            return;
        };
        if self.pack_saves.waits(&id, e, self.windows.takes(&id, e)) {
            return;
        }
        if self.windows.takes(&id, e) {
            self.games.remove(&id);
            return self.windows.effect(self.game_dir.as_deref(), &id, e, self.live);
        }
        if what == "open" {
            self.windows.effect(None, &id, &json!({"game": "close"}), true);
            self.open(&id, e, None);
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
                for k in crate::scenes::KINDS.iter().chain(&CARRIED) {
                    if let Some(v) = e.get(*k) {
                        again[*k] = v.clone();
                    }
                }
                let playing = h.playing;
                self.open(&id, &again, None);
                if let Some(h) = self.games.get_mut(&id) {
                    h.playing = playing && h.proc.is_some();
                }
            }
            "restart" => {
                let mut req = json!({"op": "restart"});
                for k in crate::scenes::KINDS.iter().chain(&CARRIED) {
                    if let Some(v) = e.get(*k) {
                        req[*k] = v.clone();
                        // The files a restart gives are the ones a stuck
                        // restart opens again with.
                        h.opened[*k] = v.clone();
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
                if let Some(first) = inputs.first_mut() {
                    if let Some(edit) = h.scene_edit.take() {
                        first["scene-edit"] = edit;
                    }
                    if !h.inbox.is_empty() {
                        first["from-host"] = Value::Array(std::mem::take(&mut h.inbox));
                    }
                    crate::host_answers::merge(first, &std::mem::take(&mut h.deliver));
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
            "movie" => {
                let mut req = e.clone();
                if let Value::Object(m) = &mut req {
                    m.remove("game");
                    m.remove("id");
                    m.insert("op".into(), json!("movie"));
                }
                // Only a request with `out` starts one (without: the progress).
                if e.get("out").is_some_and(Value::is_string) {
                    h.movie = Some(json!({"status": "rendering", "frames": 0}));
                }
                h.send(req);
            }
            "send" => h.inbox.push(e.get("message").cloned().unwrap_or(Value::Null)),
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

    /// Where an open effect's `dir` is: relative to the hosting game's own
    /// folder (as its `fs` paths are; under `gay edit`, the edited
    /// folder's root). It may go up with `..` (examples/games/studio opens
    /// `../tumble`) but must stay inside the root folder (the current
    /// directory under `run`) or the game's own folder. Until 0.3 a `dir`
    /// not found in the game's folder but found in the root folder (what
    /// `dir` was always relative to) is taken from there, with a warning.
    /// `check`: whether the folder has to exist for that fallback (not for
    /// a game whose files come in memory).
    fn resolve(&self, rel: &str, check: bool) -> Result<PathBuf, String> {
        let bad = || format!("game open: dir must be a relative path inside the root, not {rel:?}");
        if rel.is_empty() || Path::new(rel).is_absolute() || rel.contains(':') {
            return Err(bad());
        }
        let Some(own) = &self.game_dir else {
            // The editor: relative to the root, with no way out of it.
            return if Path::new(rel).components().any(|c| c.as_os_str() == "..") { Err(bad()) } else { Ok(self.root.join(rel)) };
        };
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let (root, own_real) = (real(&self.root), real(own));
        let here = lexical(&own_real.join(rel)).filter(|p| p.starts_with(&root) || p.starts_with(&own_real)).ok_or_else(|| {
            format!(
                "game open: {rel:?} leads out of the current directory ({}) and the game's folder; run from a folder that holds both",
                root.display()
            )
        })?;
        if !check || here.is_dir() || Path::new(rel).components().any(|c| c.as_os_str() == "..") {
            return Ok(here);
        }
        let there = self.root.join(rel);
        if there.is_dir() {
            // The same folder named from the game's: up to the root, then down.
            let up = own_real.strip_prefix(&root).map_or(0, |p| p.components().count());
            eprintln!(
                "warning: host-open {rel:?}: no folder {} in the game's folder; using {} from the current directory instead. \
                 That fallback goes away in 0.3: name it from the game's folder: {:?}",
                here.display(),
                there.display(),
                format!("{}{rel}", "../".repeat(up))
            );
            return Ok(there);
        }
        Ok(here)
    }

    /// `slots`: the ones a package's open waited for (src/host_saves.rs).
    pub(crate) fn open(&mut self, id: &str, e: &Value, slots: Option<Value>) {
        self.dirty = true;
        // Opening an open id again replaces that game.
        self.games.remove(id);
        let rel = e.get("dir").and_then(Value::as_str).unwrap_or("");
        let given = e.get("files").is_some_and(|f| !f.is_null());
        let from = crate::host_pack::opened(e, self.game_dir.as_deref());
        let sandbox = from.as_ref().ok().and_then(|o| o.sandbox.clone());
        let mut dir = match from {
            Ok(crate::host_pack::Opened { pack: Some(d), .. }) => Ok(d),
            Ok(_) => self.resolve(rel, !given),
            Err(e) => Err(e),
        };
        let Some(saves) = self.pack_saves.on_open(id, e, &mut dir, self.live, slots) else { return };
        let mut h = Host::new(dir.clone().unwrap_or_else(|_| self.root.join("-")), self.wait, e.clone());
        if id == "pack" {
            h.error = Some("game open: the id \"pack\" is kept for pack:// addresses; pick another".into());
        } else if let Err(problem) = dir {
            h.error = Some(problem);
        } else {
            let seed = e.get("seed").and_then(Value::as_u64).unwrap_or(self.seed);
            let in_memory = e.get("files").and_then(|f| f.get("main.ys")).is_some_and(Value::is_string);
            match spawn(&h.dir, seed, self.mute, in_memory, sandbox.as_ref()) {
                Ok(p) => {
                    h.proc = Some(p);
                    let mut req = json!({"op": "open", "live": self.live});
                    req["saves"] = saves;
                    for k in crate::scenes::KINDS.iter().chain(&CARRIED) {
                        if let Some(v) = e.get(*k) {
                            req[*k] = v.clone();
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
            // Its answers, as the hosting game's input (a replay's: recorded) has them.
            if let Some(a) = input.get("games").and_then(|g| g.get(id)).and_then(|g| g.get("answers")) {
                crate::host_answers::merge(&mut h.deliver, a);
            }
            // A movie renders on while the game is paused: ask how far it got
            // (a playing game's updates bring that anyway).
            if !h.playing
                && h.proc.is_some()
                && !h.busy()
                && h.movie.as_ref().is_some_and(|m| m["status"] == "rendering")
                && h.movie_asked.is_none_or(|t| t.elapsed() >= Duration::from_millis(250))
            {
                h.movie_asked = Some(Instant::now());
                h.send(json!({"op": "movie"}));
            }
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
                let edge = has_edge(&first) || h.scene_edit.is_some() || !h.picks.is_empty() || !h.inbox.is_empty() || !crate::host_answers::none(&h.deliver);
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
            if !h.inbox.is_empty() {
                inputs[0]["from-host"] = Value::Array(std::mem::take(&mut h.inbox));
            }
            if !crate::host_answers::none(&h.deliver) {
                crate::host_answers::merge(&mut inputs[0], &std::mem::take(&mut h.deliver));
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
                gpu.mount(id, crate::packs::GameAssets::of(&h.dir));
                self.mounted.insert(id.clone(), h.dir.clone());
            }
        }
        if std::mem::take(&mut self.reload_assets) {
            gpu.reload_assets();
        }
        gpu.hosted = self.views().clone();
    }

    /// The hosted games' folders by id, for answering mesh questions
    /// without a GPU (`draw::MeshFiles::of_dir_with_mounts`): a question
    /// about `host-asset(id name)` reads that game's `assets/`.
    pub fn mesh_mounts(&self) -> Vec<(String, PathBuf)> {
        self.games.iter().map(|(id, h)| (id.clone(), h.dir.clone())).collect()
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

/// `path` with its `.` and `..` parts worked out by name (it need not
/// exist); None if a `..` would climb above its start.
fn lexical(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    return None;
                }
                out.pop();
            }
            other => out.push(other),
        }
    }
    Some(out)
}

/// Start `gay host <dir>` (this same executable).
fn spawn(dir: &Path, seed: u64, mute: bool, in_memory: bool, sandbox: Option<&crate::sandbox::Allow>) -> Result<Proc> {
    if !in_memory && !dir.join("main.ys").is_file() {
        bail!("no game at {} (no main.ys)", dir.display());
    }
    let exe = std::env::current_exe().context("finding the engine's executable")?;
    let mut cmd = Command::new(exe);
    cmd.arg("host").arg(dir).arg("--seed").arg(seed.to_string());
    if mute {
        cmd.arg("--mute");
    }
    cmd.args(crate::host_pack::args(sandbox));
    Proc::new(cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A movie of the take renders the updates played, from the files in
    /// memory (not the folder's), and a scrub back or a recall cuts or ends it.
    #[test]
    fn a_movie_renders_the_take() {
        let dir = std::env::temp_dir().join(format!("gay-host-movie-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // On disk: a game that only draws black. In memory: one that goes white each 30th update.
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn config():: {width: 32, height: 18, tick-rate: 60}\ndefn init(env):: {t: 0}\ndefn update(s in): s\ndefn view(s): []\n").unwrap();
        let code = "!ys-0\ndefn config():: {width: 32, height: 18, tick-rate: 60, background: '#000000'}\ndefn init(env):: {t: 0}\ndefn update(s in): assoc(s \"t\" (s.t + 1))\ndefn view(s)::\n- rect:: vector(0 0 if(((s.t % 30) == 0) 32 1) 18)\n  color: '#ffffff'\n";
        let mut c = Child_::new(dir.clone(), 1, true);
        c.handle(&json!({"op": "open", "files": {"main.ys": code}}));
        let r = c.handle(&json!({"op": "movie", "out": "movies/none"}));
        assert!(r["problem"].as_str().unwrap().contains("nothing to render"), "{r}");
        let inputs: Vec<Value> = (0..30).map(|_| json!({"dt": 1.0 / 60.0})).collect();
        c.handle(&json!({"op": "update", "inputs": inputs}));
        assert_eq!(c.take.as_ref().map(Vec::len), Some(30));
        let r = c.handle(&json!({"op": "movie", "out": "../out"}));
        assert!(r["problem"].as_str().unwrap().contains("inside the game's folder"), "{r}");
        let r = c.handle(&json!({"op": "movie", "out": "movies/take"}));
        assert_eq!(r["movie"]["status"], "rendering", "{r}");
        // A second one waits for the first, which keeps its progress.
        let r = c.handle(&json!({"op": "movie", "out": "movies/again"}));
        assert!(r["problem"].as_str().unwrap().contains("still rendering"), "{r}");
        let t = Instant::now();
        let done = loop {
            let r = c.handle(&json!({"op": "movie"}));
            if r["movie"]["status"] != "rendering" || t.elapsed() > Duration::from_secs(120) {
                break r["movie"].clone();
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(done["status"], "done", "{done}");
        assert_eq!(done["frames"], 31);
        let px = |k: u32| *image::open(dir.join(format!("movies/take/frame-{k:05}.png"))).unwrap().to_rgba8().get_pixel(20, 9);
        assert_eq!(px(30), image::Rgba([255, 255, 255, 255]), "update 30 goes white, as in memory");
        assert_eq!(px(29), image::Rgba([0, 0, 0, 255]));
        // A second movie to the same name keeps the first.
        c.handle(&json!({"op": "movie", "out": "movies/take"}));
        let t = Instant::now();
        let again = loop {
            let r = c.handle(&json!({"op": "movie"}));
            if r["movie"]["status"] != "rendering" || t.elapsed() > Duration::from_secs(120) {
                break r["movie"].clone();
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(again["status"], "done", "{again}");
        assert_eq!(again["out"], "movies/take-2");
        assert!(dir.join("movies/take/frame-00030.png").exists() && dir.join("movies/take-2/frame-00030.png").exists());
        // A recall can't be replayed from the start.
        c.handle(&json!({"op": "keep", "as": "k"}));
        c.handle(&json!({"op": "recall", "as": "k"}));
        assert!(c.take.is_none());
        let _ = std::fs::remove_dir_all(&dir);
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

    /// env.edit (the scene file the editor has open) is kept like input.yaml.
    #[test]
    fn edit_override_is_kept_until_replaced() {
        let with = overrides(&json!({"edit": {"scene": "scenes/level2.yaml"}}), &Value::Null);
        assert_eq!(with["edit"], json!({"scene": "scenes/level2.yaml"}));
        assert_eq!(overrides(&json!({"scenes": {}}), &with)["edit"], with["edit"]);
        assert_eq!(overrides(&json!({"edit": {"scene": "scenes/b.yaml"}}), &with)["edit"], json!({"scene": "scenes/b.yaml"}));
        assert!(overrides(&json!({}), &Value::Null).get("edit").is_none());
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
