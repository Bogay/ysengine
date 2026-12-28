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
//!   {"game" "step" "id" id "ticks" n "input" {...} "watch" {name path}}
//!   {"game" "keep"|"recall" "id" id "as" k}
//!   {"game" "state" "id" id}, {"game" "set-state" "id" id "state" s}
//!   {"game" "eval" "id" id "code" ys "set" b "n" k}
//!   {"game" "scene-edit" "id" id "edit" {...}}
//!   {"game" "movie" "id" id "out" "movies/take.mp4" "fps" n "scale" n "mute" b}
//!
//! (an open with "replay" plays a recording: host/replay.rs)
//!
//! and tells it about them in the next input, as `input.games` = `{id:
//! {"status" "paused"|"playing"|"error" "tick" n "config" {...} "error" msg
//! "state" s "movie" {...} "eval" {"n" k "value" v | "error" msg} "logs"
//! [{"tick" t "text" s} ...]}}` (logs: its `log` effects since the last input).
//! The hosted game's draw commands never reach the hosting game's YS: the
//! renderer gets them directly (`Hosts::sync`).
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

use gay_render::draw::{self, Placement};
use gay_render::host_input::{gather, has_edge, routed, step_inputs, without_edges};
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Kept states of a hosted game live in YS under ids from here up, apart
/// from the time-travel history's.
const KEEP_IDS: u64 = 1 << 40;

/// The most updates a hosted game runs in one update of its host (it is
/// falling behind; the rest of the time is dropped, like a window's).
const MAX_STEPS: usize = 5;

/// The most log lines kept for the hosting game between its inputs.
const MAX_LOGS: usize = 1000;

/// The longest take a movie renders: an hour at 60 updates a second.
const MAX_TAKE: usize = 60 * 60 * 60;

/// How long a hosted game's update (or a restart's init) may run unless its
/// open effect gives a `"time-limit"` (ms): a runaway loop of a player's
/// program stops with an error the host can see, in a game that updates
/// 60 times a second. At most ysc's own limit for one step (5 s).
pub const TIME_LIMIT_MS: f64 = 1000.0;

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
const CARRIED: [&str; 4] = ["files", "time-limit", gay_core::scenes::INPUT, "edit"];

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
    /// A hosted game sent something to show since the last frame was drawn
    /// or asked for (`take_fresh`).
    fresh: bool,
    /// What `sync` last gave the renderer.
    views: draw::Hosted,
    /// A hosted game reloaded its assets: the renderer should too.
    reload_assets: bool,
    /// The meshes each hosted game made, by their scoped names: freed once
    /// the game is closed or another opens under its id (src/host/shown.rs).
    made_meshes: BTreeMap<String, BTreeSet<String>>,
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
            fresh: false,
            views: draw::Hosted::new(),
            reload_assets: false,
            mounted: BTreeMap::new(),
            made_meshes: BTreeMap::new(),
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
            let changed = h.poll() | h.remote_advance();
            self.dirty |= changed;
            self.fresh |= changed;
        }
    }

    /// Whether a hosted game sent a new picture (or a note to show in its
    /// place) since the last frame, once for each: the window draws a frame
    /// for it. Without news an idle host draws nothing.
    pub fn take_fresh(&mut self) -> bool {
        self.poll();
        std::mem::take(&mut self.fresh)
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

    /// Each hosted game's id and folder.
    pub fn dirs(&self) -> impl Iterator<Item = (&String, &PathBuf)> { self.games.iter().map(|(id, h)| (id, &h.dir)) }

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
        if what == "listen" {
            self.windows.effect(None, &id, &json!({"game": "close"}), true);
            return self.listen(&id, e);
        }
        if what == "open" {
            self.windows.effect(None, &id, &json!({"game": "close"}), true);
            self.open(&id, e, None);
            return;
        }
        let Some(h) = self.games.get_mut(&id) else {
            gay_formats::note!("[host] no hosted game {id:?} (open it first)");
            return;
        };
        self.dirty = true;
        if h.remote.is_some() && h.remote_effect(what, e) {
            return;
        }
        match what {
            "restart" if h.proc.is_none() || (h.busy() && h.waited() >= h.patience()) => {
                // Stuck (or its process ended): a new process, opened the
                // way it was, with this restart's scenes. Its kept states
                // go with the old one.
                let mut again = h.opened.clone();
                for k in gay_core::scenes::KINDS.iter().chain(&CARRIED) {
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
                for k in gay_core::scenes::KINDS.iter().chain(&CARRIED) {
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
                let mut inputs = step_inputs(n, dt, e.get("input"));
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
                    let mut req = json!({"op": "update", "inputs": inputs});
                    if let Some(w) = e.get("watch") {
                        req["watch"] = w.clone();
                    }
                    h.send_as("step".into(), req);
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
            "debug" | "profile" | "eval" => {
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
                    Some(old) => gay_core::scenes::merge_edits(old, edit),
                    None => h.scene_edit = Some(edit),
                }
            }
            "confirm" => {
                if let Some(req) = self.pack_saves.confirm(&id, self.live) {
                    h.send(req);
                }
            }
            "close" => {
                self.games.remove(&id);
            }
            other => gay_formats::note!("[host] unknown game effect {other:?}"),
        }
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
            Ok(_) => self.resolve("dir", rel, !given),
            Err(e) => Err(e),
        };
        // The recording it plays is found as the folder is.
        let replay = e.get("replay").and_then(Value::as_str).map(|p| self.resolve("replay", p, false));
        if let Some(Err(e)) = &replay {
            dir = Err(e.clone());
        }
        let Some(saves) = self.pack_saves.on_open(id, e, &mut dir, self.live, slots) else { return };
        let mut h = Host::new(dir.clone().unwrap_or_else(|_| self.root.join("-")), self.wait, e.clone());
        if id == "pack" {
            h.error = Some("game open: the id \"pack\" is kept for pack:// addresses; pick another".into());
        } else if let Err(problem) = dir {
            h.error = Some(problem);
        } else {
            let seed = e.get("seed").and_then(Value::as_u64).unwrap_or(self.seed);
            let in_memory = e.get("files").and_then(|f| f.get("main.ys")).is_some_and(Value::is_string);
            let mute = self.mute || e.get("mute") == Some(&Value::Bool(true));
            match spawn(&h.dir, seed, mute, in_memory, sandbox.as_ref()) {
                Ok(p) => {
                    h.proc = Some(p);
                    let mut req = json!({"op": "open", "live": self.live});
                    req["saves"] = saves;
                    if let Some(Ok(p)) = &replay {
                        // Whole: the game's process reads it.
                        req["replay"] = json!(std::path::absolute(p).unwrap_or_else(|_| p.clone()));
                    }
                    for k in gay_core::scenes::KINDS.iter().chain(&CARRIED) {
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
            // A remote game updates itself (`poll` asks it how it is).
            if h.remote.is_some() {
                continue;
            }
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
                if h.wake_due(dt) || edge {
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

/// Start `gay host <dir>` (this same executable).
fn spawn(dir: &Path, seed: u64, mute: bool, in_memory: bool, sandbox: Option<&gay_core::sandbox::Allow>) -> Result<Proc> {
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

mod child;
mod link;
pub(crate) mod ops;
mod meshes;
mod pair;
mod place;
mod remote;
mod replay;
mod shown;
mod wake;
pub use child::serve_child;
pub(crate) use child::{die_with_parent, protocol_out};
use link::{Host, Proc};
#[cfg(test)]
mod tests;
