//! The game core in the browser: `gay_core`'s `Game`, the one the desktop
//! runs, on a platform whose files the page has fetched (web/README.md).
//!
//! The page hands over the game's folder as bytes ([`WebFiles`]), opens the
//! game on it and then calls [`WebGame::update`] once per update with the
//! input as JSON text, as a recording line has it. The effects the page has
//! to carry out come back as JSON text. Nothing here touches a browser API:
//! the page does the IO, so the same code runs in Node and in a Rust test.
//!
//! An `http` request is the core's from the effect to the answer (its
//! checks, its secrets, how many are out, which input answers it). Only the
//! sending is the page's: [`WebGame::take_http`] hands it the checked
//! requests, it sends each with fetch (web/http.js `send`) and gives the
//! answer back with [`WebGame::http_done`].
//! The secrets are kept by the page (web/secrets.js): the core asks for
//! them the first time a request names one ([`WebGame::secrets_wanted`],
//! [`WebGame::secrets_opened`]) and hands over each one a `secret` effect
//! sets ([`WebGame::take_secrets`]).
//!
//! A game's `fs` requests are the page's to carry out: its folders are the
//! browser's storage, which answers later than a call returns. The core
//! queues them as it does on the desktop, [`WebGame::take_fs`] hands them to
//! the page, and the page puts the answers in a later input's `fs` (web/fs.js,
//! whose checks are the core's own, web/engine/src/fs.rs). The core passes
//! an input's `fs` on as it is, as it does a recording's.
//! The games a game hosts (`game` effects) are the shell's on the desktop
//! and the page's here: the effects come back from [`WebGame::update`] (init's
//! from [`WebGame::init_games`]) and the page's answers go in as `input.games`.
//! A `pick` effect is answered by the renderer, which the page holds: it
//! takes them with [`WebGame::take_picks`] and answers in the next input's `picks`.

use gay_core::game::Game;
use gay_core::platform::{Disk, Meta, Platform};
use gay_core::save::Saves;
use gay_core::view::View;
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use wasm_bindgen::prelude::*;

use crate::shell::page_effects;

/// Where the game's folder is, as the core sees it. The files are in memory;
/// the name only has to be a path no file's name leaves.
const ROOT: &str = "/game";

/// A game's folder in memory: path relative to the folder (with `/`) -> bytes.
#[wasm_bindgen]
#[derive(Default)]
pub struct WebFiles {
    files: BTreeMap<String, Vec<u8>>,
}

#[wasm_bindgen]
impl WebFiles {
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebFiles {
        WebFiles::default()
    }

    /// Add (or replace) one file. `path` is relative to the game's folder,
    /// with no `..`, as `Overlay`'s files are (crates/gay-core/src/platform.rs).
    pub fn add(&mut self, path: &str, bytes: &[u8]) -> Result<(), JsError> {
        let key = file_key(path).ok_or_else(|| JsError::new(&format!("{path:?} must be a relative path inside the game's folder, with no ..")))?;
        self.files.insert(key, bytes.to_vec());
        Ok(())
    }
}

/// `path` with one `/` between its parts, or None when it could leave the folder.
fn file_key(path: &str) -> Option<String> {
    let p = Path::new(path);
    let ok = !path.is_empty() && !path.contains('\\') && p.components().all(|c| matches!(c, std::path::Component::Normal(_)));
    ok.then(|| p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
}

/// The game's folder as the core reads it: each file's bytes and the count
/// of the load that last changed them, which stands in for the time a disk
/// keeps (the core's hot reload compares those: `Game::poll_reload`).
type Disked = Rc<RefCell<BTreeMap<String, (Vec<u8>, u64)>>>;

/// The page as the core's platform: the fetched files, and the clock the
/// page sets before each call (a wasm module has none of its own).
struct Page {
    files: Disked,
    now: Rc<Cell<Duration>>,
    saved: Saved,
    http: Outbox,
    env: Map<String, Value>,
}

/// The `http` requests the core sent and the page has not answered: what
/// the page has still to take ([`WebGame::take_http`]), and where each
/// answer goes, by the number the request left under.
#[derive(Default)]
struct Requests {
    next: u32,
    to_send: Vec<(u32, Value)>,
    /// Where a coming game package's bytes are counted ([`WebGame::http_progress`]).
    progress: BTreeMap<u32, gay_http::Progress>,
    replies: BTreeMap<u32, Box<dyn FnOnce(gay_http::Answer) + Send>>,
}

type Outbox = Rc<RefCell<Requests>>;

/// The page's fetch as the core's transport: a request waits in the outbox
/// until the page takes it.
struct Fetch(Outbox);

impl gay_http::Transport for Fetch {
    fn send(&self, req: gay_http::Request, reply: Box<dyn FnOnce(gay_http::Answer) + Send>) {
        let mut out = self.0.borrow_mut();
        let n = out.next;
        out.next = out.next.wrapping_add(1);
        out.to_send.push((n, crate::http::request_json(&req)));
        if let Some(pack) = &req.pack {
            out.progress.insert(n, pack.progress.clone());
        }
        out.replies.insert(n, reply);
    }
}

/// The game's secrets as the core sees them (`gay_http::SecretStore`). The
/// page keeps them, sealed, and opening them can ask the player (a passkey),
/// so they are read only once a request names one: until the page has
/// answered, a lookup says the store is still opening and the request waits.
#[derive(Default)]
struct Vault {
    /// What the page read: the secrets, or why they can't be read.
    opened: Option<Result<BTreeMap<String, gay_http::Secret>, String>>,
    /// Set (or forgotten) before the page's were read; these win over them.
    early: BTreeMap<String, Option<gay_http::Secret>>,
    /// A lookup is waiting for the page to read its secrets.
    wanted: bool,
    /// How many times the page was asked for its secrets and hasn't answered.
    asked: u32,
    /// Changed since the page last took them, for it to keep.
    to_keep: Vec<(String, gay_http::Change)>,
}

#[derive(Clone, Default)]
struct Secrets(std::sync::Arc<std::sync::Mutex<Vault>>);

impl Secrets {
    fn vault(&self) -> std::sync::MutexGuard<'_, Vault> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl gay_http::SecretStore for Secrets {
    fn get(&mut self, name: &str) -> gay_http::Lookup {
        use gay_http::Lookup;
        let mut v = self.vault();
        if let Some(early) = v.early.get(name) {
            return early.clone().map_or(Lookup::Missing, Lookup::Found);
        }
        match &v.opened {
            Some(Ok(all)) => all.get(name).cloned().map_or(Lookup::Missing, Lookup::Found),
            Some(Err(why)) => {
                // This request fails with why; the next one asks the page again.
                let why = why.clone();
                v.opened = None;
                Lookup::Locked(why)
            }
            None => {
                // Asked already: the answer on its way has every secret.
                v.wanted |= v.asked == 0;
                Lookup::Opening
            }
        }
    }

    fn change(&mut self, name: String, change: gay_http::Change) -> Result<(), String> {
        use gay_http::Change;
        let mut v = self.vault();
        if let Change::Make(hosts) = &change {
            let v = &mut *v;
            let kept = match (v.early.get_mut(&name), &mut v.opened) {
                (Some(early), _) => early.as_mut(),
                (None, Some(Ok(all))) => all.get_mut(&name),
                _ => None,
            };
            if let Some(s) = kept {
                // Kept without hosts: bound to these now, and in the page too.
                if s.hosts.is_empty() && !hosts.is_empty() {
                    gay_http::bind_secret(s, hosts.clone());
                    v.to_keep.push((name, change));
                }
                return Ok(());
            }
            // Only the page can say whether it keeps one, and has the random
            // numbers: it makes the secret, and the core reads them all again.
            v.early.remove(&name);
            v.opened = None;
            v.wanted = true;
        } else if let Some(Ok(all)) = &mut v.opened {
            gay_http::change_secret(all, name.clone(), change.clone())?;
        } else {
            let value = if let Change::Keep(value) = &change { Some(value.clone()) } else { None };
            v.early.insert(name.clone(), value);
        }
        v.to_keep.push((name, change));
        Ok(())
    }
}

/// The save slots the game wrote since the page last took them: slot and
/// data (None: the slot is deleted), in the order written.
type Saved = Rc<RefCell<Vec<(String, Option<Value>)>>>;

impl Page {
    fn rel(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(ROOT).ok()?;
        Some(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
    }
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("{}: no such file", path.display()))
}

impl Disk for Page {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.rel(path).and_then(|rel| self.files.borrow().get(&rel).map(|f| f.0.clone())).ok_or_else(|| not_found(path))
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        let rel = self.rel(dir).ok_or_else(|| not_found(dir))?;
        let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
        let mut out: Vec<PathBuf> = Vec::new();
        for name in self.files.borrow().keys() {
            if let Some(rest) = name.strip_prefix(&prefix) {
                let p = dir.join(rest.split('/').next().unwrap_or(rest));
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        if out.is_empty() { Err(not_found(dir)) } else { Ok(out) }
    }

    fn meta(&self, path: &Path) -> Option<Meta> {
        let rel = self.rel(path)?;
        let files = self.files.borrow();
        if let Some((bytes, load)) = files.get(&rel) {
            let modified = Some(std::time::UNIX_EPOCH + Duration::from_secs(*load));
            return Some(Meta { dir: false, modified, len: bytes.len() as u64 });
        }
        let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
        files.keys().any(|k| k.starts_with(&prefix)).then_some(Meta { dir: true, modified: None, len: 0 })
    }
}

impl Platform for Page {
    fn now(&self) -> Duration {
        self.now.get()
    }

    fn name(&self) -> &'static str {
        "web"
    }

    fn page(&self) -> bool {
        true
    }

    fn env(&self) -> Map<String, Value> {
        self.env.clone()
    }

    fn missing(&self, name: &str) -> Option<String> {
        MISSING.with_borrow(|m| m.get(name).cloned())
    }

    fn http_transport(&self) -> Option<Box<dyn gay_http::Transport>> {
        Some(Box::new(Fetch(self.http.clone())))
    }

    /// The page keeps the slots (its storage): [`WebGame::take_saved`] hands them over.
    fn saved(&self, slot: &str, data: Option<&Value>) {
        self.saved.borrow_mut().push((slot.to_string(), data.cloned()));
    }
}

thread_local! {
    /// What this page lacks, capability -> why ([`WebGame::set_missing`]).
    static MISSING: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
}

/// A game running on the core.
#[wasm_bindgen]
pub struct WebGame {
    game: Game,
    now: Rc<Cell<Duration>>,
    saved: Saved,
    http: Outbox,
    secrets: Secrets,
    live: bool,
    /// Another game hosts it.
    hosted: bool,
    files: Disked,
    /// How many times the files were given: [`WebGame::reload`] counts.
    loads: u64,
    /// The last update's input, with the answers it got, once the page wants them.
    last: Option<String>,
    /// States a host asked to keep (`game` `keep`): name -> (id in YS, tick,
    /// physics), as the desktop's hosted game keeps them (crates/gay/src/host/child.rs).
    kept: BTreeMap<String, (u64, u64, gay_physics::Physics)>,
}

/// Kept states live in YS under ids from here up, apart from the
/// time-travel history's (crates/gay/src/host.rs KEEP_IDS).
const KEEP_IDS: u64 = 1 << 40;

fn parse(what: &str, json: &str) -> Result<Value, JsError> {
    serde_json::from_str(json).map_err(|e| JsError::new(&format!("{what}: {e}")))
}

/// What every machine of an online game must see alike, with its keys sorted again as `wire::canon`
/// sorts them: on the way through the page, its objects put number-like keys first ("1" before "-").
fn shared(mut v: Value) -> Value {
    v.sort_all_objects();
    v
}

/// A list of effects the page gives back.
fn effects(json: &str) -> Result<Vec<Value>, JsError> {
    match parse("effects", json)? {
        Value::Array(fx) => Ok(fx),
        _ => Err(JsError::new("effects must be a list")),
    }
}

#[wasm_bindgen]
impl WebGame {
    /// Open the game in `files` and run its init. `saves` is the save slots
    /// it starts with, as JSON text (`{"slot": data}`; "" for none).
    /// A game whose code fails to load still opens: [`WebGame::error`] says why.
    /// `overrides` (JSON text, or none) is what a host gave in place of the
    /// game's scene files: `{"scenes": {...}, "prefabs": {...}}`. `params` (JSON text, or none) is
    /// `env.params`, as [`start_params`](crate::rules::start_params) gives it. `env` (JSON text, or none) is a
    /// map of more env keys from the page (`edit`, `sketch`).
    pub fn open(files: WebFiles, seed: f64, saves: &str, overrides: Option<String>, params: Option<String>, env: Option<String>) -> Result<WebGame, JsError> {
        let overrides = match overrides.as_deref() {
            None | Some("") => Value::Null,
            Some(o) => parse("overrides", o)?,
        };
        let slots = match saves {
            "" => Map::new(),
            s => match parse("saves", s)? {
                Value::Object(o) => o,
                _ => return Err(JsError::new("saves must be a map of slot to data")),
            },
        };
        let env = match env.as_deref() {
            None | Some("") => Map::new(),
            Some(e) => match parse("env", e)? {
                Value::Object(o) => o,
                _ => return Err(JsError::new("env must be a map")),
            },
        };
        // The core's runtime stops an endless loop and a runaway allocation,
        // as the page's own runtimes do.
        crate::runtime::page_limits();
        // A module has no stderr: the core keeps its messages for `take_notes`.
        gay_core::notes::keep();
        let now = Rc::new(Cell::new(Duration::ZERO));
        let saved = Saved::default();
        let http = Outbox::default();
        let files: Disked = Rc::new(RefCell::new(files.files.into_iter().map(|(k, v)| (k, (v, 0))).collect()));
        let page = Page { files: files.clone(), now: now.clone(), saved: saved.clone(), http: http.clone(), env };
        gay_core::game::set_start_params(gay_core::game::params::from_head(&serde_json::json!({ "params": parse("params", params.as_deref().unwrap_or("null"))? })));
        let game = Game::open_on(Box::new(page), Path::new(ROOT), seed as u64, Saves::memory(slots), Value::Null, overrides)
            .map_err(|e| JsError::new(&format!("{e:#}")))?;
        Ok(WebGame { game, now, saved, http, secrets: Secrets::default(), live: false, hosted: false, files, loads: 0, last: None, kept: BTreeMap::new() })
    }

    /// The page's `?server.NAME=URL` (JSON text, `[[name, url], ...]`): config
    /// `servers` pointed elsewhere, as the desktop's `--server NAME=URL`. For
    /// the games opened after it; the first call's stay for the page's life,
    /// as its address does.
    #[wasm_bindgen(js_name = setServers)]
    pub fn set_servers(overrides: &str) -> Result<(), JsError> {
        let list: Vec<(String, String)> = serde_json::from_str(overrides).map_err(|e| JsError::new(&format!("servers: {e}")))?;
        gay_core::game::set_server_overrides(list);
        Ok(())
    }

    /// What the page lacks of what a config's `requires:` can name (JSON
    /// text, `{capability: why}`): a game opened after that needs one stops and says why.
    #[wasm_bindgen(js_name = setMissing)]
    pub fn set_missing(missing: &str) -> Result<(), JsError> {
        let all = serde_json::from_str(missing).map_err(|e| JsError::new(&format!("missing: {e}")))?;
        MISSING.set(all);
        Ok(())
    }

    /// Keep every game of this module to what `allow` lists (JSON text, as an
    /// `"allow"`: words, `"all"` or null), as `gay run --sandboxed --allow` does.
    /// Call it once, before the first game opens (web/frame.js). A list that
    /// names something else allows nothing; the answer says what is wrong with it.
    #[wasm_bindgen(js_name = sandbox)]
    pub fn sandbox(allow: &str) -> Result<Option<String>, JsError> {
        let (allow, wrong) = match gay_core::sandbox::Allow::from_effect(Some(&parse("allow", allow)?)) {
            Ok(a) => (a, None),
            Err(e) => (gay_core::sandbox::Allow::default(), Some(e)),
        };
        gay_core::sandbox::set(allow);
        Ok(wrong)
    }

    /// The page's clock, in milliseconds (`performance.now()`), for what the
    /// core times. Set it before a call that should see the time moved on.
    #[wasm_bindgen(js_name = setNow)]
    pub fn set_now(&mut self, ms: f64) {
        // Not a number or without end: the clock stays where it was.
        if ms.is_finite() {
            self.now.set(Duration::from_secs_f64(ms.max(0.0) / 1000.0));
        }
    }

    /// One update on `input` (JSON text, as a recording's line). Answers what
    /// the page has to do for its effects, as [`WebGame::page_effects`]. With `shown`
    /// false no frame will show the tick, and view waits for [`WebGame::render`].
    pub fn update(&mut self, input: &str, shown: Option<bool>) -> Result<String, JsError> {
        let mut input = parse("input", input)?;
        if !self.game.net.is_null() {
            input = shared(input);
        }
        self.game.answer_load(&mut input);
        self.game.answer_http(&mut input);
        self.game.answer_sources(&mut input);
        self.game.answer_notify(&mut input);
        if let Some(last) = &mut self.last {
            *last = input.to_string();
        }
        let fx = self.game.update_shown(&input, shown.unwrap_or(true));
        Ok(page_effects(fx, self.hosted).to_string())
    }

    /// The game is played over a remote link that keeps its inputs (web/remote.js): from now on
    /// [`WebGame::last_input`] has them. Its requests go out only when `live`.
    #[wasm_bindgen(js_name = keepInputs)]
    pub fn keep_inputs(&mut self, live: bool) {
        self.last.get_or_insert_default();
        self.game.http.live = live;
    }

    /// The input of the last update with the answers it got, as JSON text.
    #[wasm_bindgen(js_name = lastInput)]
    pub fn last_input(&self) -> String {
        self.last.clone().unwrap_or_else(|| "{}".into())
    }

    /// The game's state, as JSON text.
    pub fn state(&mut self) -> String {
        self.game.state().to_string()
    }

    /// How many updates the game has run.
    pub fn tick(&self) -> f64 {
        self.game.tick as f64
    }

    /// Why the game stopped, when it has.
    pub fn error(&self) -> Option<String> {
        self.game.error.clone()
    }

    /// The player's languages, best first, as JSON text (a list of locale
    /// codes), for every game opened after: the first call wins.
    #[wasm_bindgen(js_name = setLocales)]
    pub fn set_locales(locales: &str) -> Result<(), JsError> {
        let list = parse("locales", locales)?;
        let list = list.as_array().ok_or_else(|| JsError::new("locales must be a list"))?;
        gay_core::game::set_player_locales(list.iter().filter_map(Value::as_str).map(str::to_string).collect());
        Ok(())
    }

    /// Hot reload: `files` is the game's folder as it is now. Code that
    /// changed is compiled again and the state is kept (`Game::poll_reload`),
    /// and changed scene files reach the game as its next input's
    /// `scene-edit`. True when something was loaded again; [`WebGame::error`]
    /// says what is wrong with it.
    pub fn reload(&mut self, files: WebFiles) -> bool {
        self.loads += 1;
        {
            let mut old = self.files.borrow_mut();
            let mut new = BTreeMap::new();
            for (path, bytes) in files.files {
                let load = match old.get(&path) {
                    Some((was, load)) if *was == bytes => *load,
                    _ => self.loads,
                };
                new.insert(path, (bytes, load));
            }
            *old = new;
        }
        let code = self.game.poll_reload();
        self.game.poll_scenes() || code
    }

    /// Whether the game's code failed to load: its error stays until the
    /// code is fixed, and a restart doesn't run it.
    #[wasm_bindgen(js_name = loadFailed)]
    pub fn load_failed(&self) -> bool {
        self.game.load_failed()
    }

    /// The debugger (`Game::debug`), as a host's `debug` request or the
    /// page's dev tools ask: `req` (JSON text) has its settings ("on",
    /// "breakpoints", "break-next"), a "step" ("into", "over", "out",
    /// "back", "continue", "pause") and a "value" to read (`{name, path}`),
    /// carried out in that order as the desktop's hosted game does
    /// (crates/gay/src/host/ops.rs). Answers `{"state": ..., "value": ...}`.
    pub fn debug(&mut self, req: &str) -> Result<String, JsError> {
        let req = parse("debug", req)?;
        let mut cfg = Map::new();
        for k in ["on", "breakpoints", "break-next"] {
            if let Some(v) = req.get(k) {
                cfg.insert(k.into(), v.clone());
            }
        }
        let mut state = None;
        if !cfg.is_empty() || self.game.debug_state()["on"] != true {
            state = Some(self.game.debug(&Value::Object(cfg)));
        }
        if let Some(how) = req.get("step").and_then(Value::as_str) {
            state = Some(self.game.debug_step(how));
        }
        let mut out = Map::new();
        // A problem turning it on (a breakpoint on no line) is in what that answered.
        out.insert("state".into(), state.unwrap_or_else(|| self.game.debug_state()));
        if let Some(v) = req.get("value") {
            let name = v.get("name").and_then(Value::as_str).unwrap_or("");
            let path = v.get("path").cloned().unwrap_or(Value::Array(Vec::new()));
            let value = self.game.debug_value(name, &path);
            out.insert("value".into(), serde_json::json!({ "name": name, "path": path, "value": value }));
        }
        Ok(Value::Object(out).to_string())
    }

    /// The debugger's state as JSON text (`{"on": false}` while it is off).
    #[wasm_bindgen(js_name = debugState)]
    pub fn debug_state(&self) -> String {
        self.game.debug_state().to_string()
    }

    /// Whether the game is stopped in the debugger: an update does nothing
    /// until a step or a continue.
    #[wasm_bindgen(js_name = debugPaused)]
    pub fn debug_paused(&self) -> bool {
        self.game.debug_paused()
    }

    /// The state's bytes and the heap's now, for the performance record.
    #[wasm_bindgen(js_name = memoryNow)]
    pub fn memory_now(&self) -> Vec<f64> {
        vec![self.game.state_bytes() as f64, gay_ys::mem::live() as f64]
    }

    /// The F1 overlay's memory lines; the core samples its memory while the
    /// overlay is `shown` or the profiler is on, as on the desktop.
    #[wasm_bindgen(js_name = memoryLines)]
    pub fn memory_lines(&mut self, shown: bool) -> Vec<String> {
        let on = shown || self.game.profiling();
        gay_core::memprof::set(&mut self.game.mem, on);
        gay_ys_host::memory::overlay(&self.game.mem)
    }

    /// The profiler (`Game::profile`): `req` (JSON text) may "take" what it
    /// counted since it was turned on or last taken (with "report", the
    /// whole report too: the call tree, the collapsed stacks and a Chrome
    /// trace named `title`), turn it "on" or off, and turn its "trace"
    /// (a timeline of calls and ticks) on or off. `gpu_ms` is the GPU's time
    /// a frame, when the page timed it. Answers `{"rows", "memory",
    /// "report", "folded", "trace", "tracing"}`, each only when asked for;
    /// the page adds the frame times it keeps.
    pub fn profile(&mut self, req: &str, gpu_ms: Option<f64>, title: &str) -> Result<String, JsError> {
        let req = parse("profile", req)?;
        let flag = |k: &str| req.get(k).and_then(Value::as_bool);
        let mut out = Map::new();
        if flag("take") == Some(true) {
            let p = self.game.profile_take_all();
            out.insert("rows".into(), serde_json::json!(p.rows));
            out.insert("memory".into(), gay_core::memprof::section(&mut self.game));
            if flag("report") == Some(true) {
                let base = gay_core::profiler::ReportBase { runtime: format!("{} (browser)", self.game.runtime_version()), profile: &p, gpu: None };
                let mut r = gay_core::profiler::report(base);
                r.insert("gpu".into(), gpu_ms.map_or(Value::Null, |ms| serde_json::json!({"timed": true, "ms-per-frame": ms})));
                out.insert("report".into(), Value::Object(r));
                out.insert("folded".into(), serde_json::json!(p.folded()));
                out.insert("trace".into(), p.trace_json(title));
            }
        }
        if let Some(on) = flag("on") {
            self.game.profile(on);
        }
        if let Some(on) = flag("trace") {
            out.insert("tracing".into(), Value::Bool(self.game.profile_trace(on)));
        }
        Ok(Value::Object(out).to_string())
    }

    /// Start the game again from init, with `seed`.
    pub fn restart(&mut self, seed: f64) {
        self.game.seed = seed as u64;
        self.game.start();
    }

    /// What a host gives in place of the game's scene files from now on
    /// (JSON text, as [`WebGame::open`]'s `overrides`): the next
    /// [`WebGame::restart`] starts from them.
    #[wasm_bindgen(js_name = setOverrides)]
    pub fn set_overrides(&mut self, overrides: &str) -> Result<(), JsError> {
        self.game.scene_overrides = parse("overrides", overrides)?;
        Ok(())
    }

    /// How long one update (or a restart's init) may run, in ms: a hosted
    /// game's `time-limit`.
    #[wasm_bindgen(js_name = setTimeLimit)]
    pub fn set_time_limit(&mut self, ms: f64) {
        self.game.set_time_limit(ms);
    }

    /// The parts of the state at `paths` (JSON text, `{name: path}`), as JSON text.
    #[wasm_bindgen(js_name = statePaths)]
    pub fn state_paths(&mut self, paths: &str) -> Result<String, JsError> {
        Ok(self.game.state_paths(&parse("paths", paths)?).to_string())
    }

    /// Replace the game's state (JSON text) and draw it. An error stops the game.
    #[wasm_bindgen(js_name = setState)]
    pub fn set_state(&mut self, state: &str) -> Result<(), JsError> {
        let state = parse("state", state)?;
        if let Err(e) = self.game.set_state(&state) {
            self.game.error = Some(e.0);
        }
        Ok(())
    }

    /// The Console: run `code` in the game's runtime with `S` bound to its
    /// state, or with `set` make its value the state. As JSON text:
    /// `{"value": v}` or `{"error": msg}`.
    pub fn console(&mut self, code: &str, set: bool) -> String {
        match self.game.console(code, set) {
            Ok(v) => serde_json::json!({ "value": v }),
            Err(e) => serde_json::json!({ "error": e }),
        }
        .to_string()
    }

    /// Keep the state as `name` (again: in its place), with the tick and the
    /// physics world. Why not, when it can't be kept.
    pub fn keep(&mut self, name: &str) -> Option<String> {
        let id = self.kept.get(name).map_or(KEEP_IDS + self.kept.len() as u64 + 1, |k| k.0);
        match self.game.keep_as(id) {
            Ok(()) => {
                self.kept.insert(name.to_string(), (id, self.game.tick, self.game.physics.clone()));
                None
            }
            Err(e) => Some(e.0),
        }
    }

    /// Go back to the state kept as `name`; false when nothing is.
    pub fn recall(&mut self, name: &str) -> bool {
        match self.kept.get(name) {
            Some((id, tick, physics)) => {
                self.game.recall(*id, *tick, physics.clone());
                self.game.clear_history();
                true
            }
            None => false,
        }
    }

    //------------------------------------------------------------ online play
    // The page keeps the connection and the bookkeeping (web/net.js); these
    // are what it asks of the game, as the desktop's online loop does
    // (crates/gay/src/app/online.rs).

    /// What the next [`WebGame::restart`] starts with: `net` is init's
    /// env.net (JSON text; none offline), `lobby` its env.lobby (none without
    /// a relay), and `saves` the slots it sees, which are none online, so
    /// every machine's init sees the same env.
    #[wasm_bindgen(js_name = setOnline)]
    pub fn set_online(&mut self, net: Option<String>, lobby: Option<String>, saves: &str) -> Result<(), JsError> {
        let value = |what: &str, v: Option<String>| match v.as_deref() {
            None | Some("") => Ok(Value::Null),
            Some(v) => parse(what, v),
        };
        let slots = match parse("saves", saves)? {
            Value::Object(o) => o,
            _ => return Err(JsError::new("saves must be a map of slot to data")),
        };
        self.game.net = shared(value("net", net)?);
        self.game.lobby = value("lobby", lobby)?;
        self.game.saves = Saves::memory(slots);
        self.game.catching_up = false;
        Ok(())
    }

    /// The log of ticks from before this page rejoined is replaying: what
    /// reaches outside the game (`http`) does not go out again.
    #[wasm_bindgen(js_name = setCatchingUp)]
    pub fn set_catching_up(&mut self, on: bool) {
        self.game.catching_up = on;
    }

    /// The desync check: the state's hash, kept as `tick`; the one kept as
    /// `old` is forgotten. None when the game has no state or the hash fails.
    #[wasm_bindgen(js_name = stateHash)]
    pub fn state_hash(&mut self, tick: f64, old: Option<f64>) -> Option<f64> {
        self.game.state_hash(tick as u64, old.map(|t| t as u64)).map(|h| h as f64)
    }

    /// [`WebGame::state_hash`] of the state kept as rollback frame `id`.
    #[wasm_bindgen(js_name = frameHash)]
    pub fn frame_hash(&mut self, id: f64, tick: f64, old: Option<f64>) -> Option<f64> {
        self.game.frame_hash(id as u64, tick as u64, old.map(|t| t as u64)).map(|h| h as f64)
    }

    /// The state hashed at `tick`, as JSON text (null once forgotten).
    #[wasm_bindgen(js_name = hashedState)]
    pub fn hashed_state(&self, tick: f64) -> String {
        self.game.hashed_state(tick as u64).to_string()
    }

    /// Rollback: keep the current tick as frame `id`. Answers why not.
    pub fn snap(&mut self, id: f64) -> Option<String> {
        self.game.snap(id as u64).err().map(|e| e.0)
    }

    /// Rollback: make frame `id` current again, without drawing it. Answers why not.
    pub fn load(&mut self, id: f64) -> Option<String> {
        self.game.load(id as u64).err().map(|e| e.0)
    }

    /// Rollback: forget frames.
    #[wasm_bindgen(js_name = dropFrames)]
    pub fn drop_frames(&mut self, ids: Vec<f64>) {
        let ids: Vec<u64> = ids.into_iter().map(|id| id as u64).collect();
        self.game.drop_frames(&ids);
    }

    /// Rollback: one update on `input` without view. Answers as JSON text
    /// `now`, what the page does at once ([`WebGame::page_effects`]; one-shot
    /// sounds only when `one_shots`), and `later`, the effects that wait for
    /// [`WebGame::commit`], once every machine has confirmed the tick
    /// (gay_shell::effects::fx_class).
    pub fn advance(&mut self, input: &str, one_shots: bool) -> Result<String, JsError> {
        let input = shared(parse("input", input)?);
        // Part of the frame, but the page plays them.
        let (videos, fx) = self.game.advance(&input).into_iter().partition(gay_core::videos::is_effect);
        let (now, later) = gay_shell::effects::sort(fx, one_shots);
        let now = [videos, now].concat();
        Ok(serde_json::json!({ "now": page_effects(now, self.hosted), "later": later }).to_string())
    }

    /// Carry out the effects a settled tick left (`advance`'s `later`): the
    /// core its `save` and online `http` ones, and the page what this answers.
    pub fn commit(&mut self, later: &str) -> Result<String, JsError> {
        let later = self.game.commit_saves(effects(later)?);
        Ok(page_effects(later, self.hosted).to_string())
    }

    /// What the page does for these effects (JSON text, a list), as JSON
    /// text: `[function, effect]` each, by web/effects.js's names.
    #[wasm_bindgen(js_name = pageEffects)]
    pub fn page_effects(&self, fx: &str) -> Result<String, JsError> {
        Ok(page_effects(effects(fx)?, self.hosted).to_string())
    }

    /// Another game hosts this one: it can do less to the page.
    #[wasm_bindgen(js_name = setHosted)]
    pub fn set_hosted(&mut self, hosted: bool) {
        self.hosted = hosted;
    }

    /// Run view on the current state (after [`WebGame::load`] and
    /// [`WebGame::advance`], which leave the view as it was).
    pub fn render(&mut self) {
        self.game.render();
    }

    /// The view's draw commands, packed for the renderer
    /// (crates/gay-render/src/packed.rs), as the YS runtime's `takeView` hands them over.
    #[wasm_bindgen(js_name = viewPacked)]
    pub fn view_packed(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match &self.game.view {
            View::Ysc(v) => gay_ys_host::pack::pack(v, &mut out),
            View::Json(v) => gay_ys_host::pack::pack(&gay_ys::value::from_json(&Value::Array(v.clone())), &mut out),
        }
        out
    }

    /// The view's draw commands as JSON text: what a host's viewport draws of
    /// a hosted game (the renderer's `setHosted`).
    pub fn view(&self) -> String {
        Value::Array(self.game.view.to_json()).to_string()
    }

    /// The game's shaders, as JSON text, for the renderer's `setShaders`.
    pub fn shaders(&self) -> String {
        self.game.shaders.to_string()
    }

    /// The game's particle systems, as JSON text, for the renderer's `setParticles`.
    pub fn particles(&self) -> String {
        self.game.particles.to_string()
    }

    /// The save slots written since the last call, as JSON text:
    /// `[[slot, data], ...]` in the order written; data null deletes the slot.
    #[wasm_bindgen(js_name = takeSaved)]
    pub fn take_saved(&mut self) -> String {
        let saved: Vec<Value> = self.saved.borrow_mut().drain(..).map(|(slot, data)| serde_json::json!([slot, data])).collect();
        Value::Array(saved).to_string()
    }

    /// What the core had to say since the last call (a refused request, a
    /// save that failed: what the desktop prints to stderr), as JSON text (a
    /// list of lines), for the page's log. The games of one module share it.
    #[wasm_bindgen(js_name = takeNotes)]
    pub fn take_notes() -> String {
        serde_json::json!(gay_core::notes::take()).to_string()
    }

    /// The `fs` requests the last update (or init) made, as JSON text (a
    /// list of the effects), for the page to answer in a later input's `fs`.
    #[wasm_bindgen(js_name = takeFs)]
    pub fn take_fs(&mut self) -> String {
        Value::Array(std::mem::take(&mut self.game.fs_requests)).to_string()
    }

    /// The folder the page is in (`https://games.example.org/fair/`): an
    /// `http` request whose `url` is a path reads a file there.
    #[wasm_bindgen(js_name = setPage)]
    pub fn set_page(&mut self, page: Option<String>) {
        self.game.http.page = page;
    }

    /// Whether the game's `http` requests go out (a page someone plays). Off,
    /// as a game opens, they are checked and dropped and the inputs bring
    /// their answers: a replay or a test (`gay shot --input`).
    #[wasm_bindgen(js_name = setLive)]
    pub fn set_live(&mut self, live: bool) {
        self.game.http.live = live;
        if live && !std::mem::replace(&mut self.live, true) {
            // The secrets init set are kept now, as on the desktop.
            self.game.use_secrets(Some(Box::new(self.secrets.clone())));
        }
    }

    /// Whether a request waits for the page to read the game's secrets:
    /// true once per ask. The page answers with [`WebGame::secrets_opened`].
    #[wasm_bindgen(js_name = secretsWanted)]
    pub fn secrets_wanted(&mut self) -> bool {
        let mut v = self.secrets.vault();
        let wanted = std::mem::take(&mut v.wanted);
        v.asked += u32::from(wanted);
        wanted
    }

    /// The game's stored secrets, as JSON text (`{name: value}`, a
    /// value as [`WebGame::take_secrets`] gives it), or with
    /// `locked` why they can't be read: the requests that waited for them go
    /// out (or fail with why) at the next [`WebGame::take_http`].
    #[wasm_bindgen(js_name = secretsOpened)]
    pub fn secrets_opened(&mut self, secrets: &str, locked: Option<String>) -> Result<(), JsError> {
        {
            // A secret was made after the page read these: the next answer has it.
            let mut v = self.secrets.vault();
            v.asked = v.asked.saturating_sub(1);
            if v.wanted || v.asked > 0 {
                return Ok(());
            }
        }
        let opened = match locked {
            Some(why) => Err(why),
            None => {
                let mut all = parse("secrets", secrets)?.as_object().map(gay_formats::secret::read_all).ok_or_else(|| JsError::new("secrets: not a map"))?;
                for (name, value) in std::mem::take(&mut self.secrets.vault().early) {
                    match value {
                        Some(v) => all.insert(name, v),
                        None => all.remove(&name),
                    };
                }
                Ok(all)
            }
        };
        self.secrets.vault().opened = Some(opened);
        Ok(())
    }

    /// The secrets changed since the last call, for the page to keep, as JSON
    /// text: `[[name, value, most, make, hosts], ...]` in the order changed; value
    /// is text, or `{"value" .. "hosts" ..}` for a secret bound to hosts, and
    /// null forgets the secret, unless `make` is true: then the page keeps a
    /// random one for `hosts` if it has none. `most` is how many a game may keep.
    #[wasm_bindgen(js_name = takeSecrets)]
    pub fn take_secrets(&mut self) -> String {
        let row = |(name, change)| match change {
            gay_http::Change::Keep(s) => serde_json::json!([name, s.json(), gay_http::MAX_SECRETS, false]),
            gay_http::Change::Forget => serde_json::json!([name, null, gay_http::MAX_SECRETS, false]),
            gay_http::Change::Make(hosts) => serde_json::json!([name, null, gay_http::MAX_SECRETS, true, hosts]),
        };
        let changes: Vec<Value> = self.secrets.vault().to_keep.drain(..).map(row).collect();
        Value::Array(changes).to_string()
    }

    /// The `pick` effects the last update (or init) made, as JSON text, for
    /// the page's renderer to answer in the next input's `picks`.
    #[wasm_bindgen(js_name = takePicks)]
    pub fn take_picks(&mut self) -> String {
        Value::Array(std::mem::take(&mut self.game.picks)).to_string()
    }

    /// The `http` requests to send now, as JSON text: `[[n, request], ...]`,
    /// each request as web/http.js `send` takes it. The page answers each
    /// with [`WebGame::http_done`] under its `n`.
    #[wasm_bindgen(js_name = takeHttp)]
    pub fn take_http(&mut self) -> String {
        // The core sends what an update queued when it is next asked.
        self.game.http_waiting();
        let reqs: Vec<Value> = self.http.borrow_mut().to_send.drain(..).map(|(n, r)| serde_json::json!([n, r])).collect();
        Value::Array(reqs).to_string()
    }

    /// The answer to request `n` (JSON text, as `send` gives it). The next
    /// update's input carries it in `input.http`, unless the game started
    /// again since. An `n` answered already does nothing.
    #[wasm_bindgen(js_name = httpDone)]
    pub fn http_done(&mut self, n: u32, answer: &str) -> Result<(), JsError> {
        let answer = parse("http answer", answer)?;
        let reply = {
            let mut out = self.http.borrow_mut();
            out.progress.remove(&n);
            out.replies.remove(&n)
        };
        if let Some(reply) = reply {
            reply(answer.into());
        }
        Ok(())
    }

    /// How much of the game package that request `n` asked for has come: `got`
    /// bytes of `size` (0: not known). The game sees it in a later input's `http-progress`.
    #[wasm_bindgen(js_name = httpProgress)]
    pub fn http_progress(&mut self, n: u32, got: f64, size: f64) {
        use std::sync::atomic::Ordering::Relaxed;
        if let Some(p) = self.http.borrow().progress.get(&n) {
            p.0.0.store(got as u64, Relaxed);
            p.0.1.store(size as u64, Relaxed);
        }
    }

    /// Whether an `http` answer waits for the next update (a game that
    /// sleeps is woken for it).
    #[wasm_bindgen(js_name = httpWaiting)]
    pub fn http_waiting(&mut self) -> bool {
        self.game.http_waiting()
    }

    /// The `game` effects init made (hosted games to open), as JSON text:
    /// the page carries them out before the first update, as the desktop's shell does.
    #[wasm_bindgen(js_name = initGames)]
    pub fn init_games(&self) -> String {
        Value::Array(self.game.init_games.clone()).to_string()
    }

    /// Init's `source`, `video` and `notify` effects, as JSON text: the page
    /// carries these out (an update's come back with its others).
    #[wasm_bindgen(js_name = initPage)]
    pub fn init_page(&self) -> String {
        Value::Array(self.game.init_page.clone()).to_string()
    }

    /// Updates a second now: config's `tick-rate`, or what a `tick-rate`
    /// effect last set (0 is turn-based). The page's loop follows it.
    #[wasm_bindgen(js_name = tickRate)]
    pub fn tick_rate(&self) -> u32 {
        self.game.config.tick_rate
    }

    /// Whether `load` requests wait for the next update's input: a
    /// turn-based game's page updates for them.
    #[wasm_bindgen(js_name = loadWaiting)]
    pub fn load_waiting(&self) -> bool {
        self.game.has_load_requests()
    }

    /// Init's `mesh-make`, `mesh-free` and `image-make` effects, as JSON text, taken out
    /// of the ones the first update returns: the page's renderer applies
    /// them before the first frame.
    #[wasm_bindgen(js_name = takeInitMeshes)]
    pub fn take_init_meshes(&mut self) -> String {
        Value::Array(self.game.take_init_meshes()).to_string()
    }

    /// The effects init left for the shell (`update-again`, `wake-in`), as JSON text.
    #[wasm_bindgen(js_name = initWake)]
    pub fn init_wake(&self) -> String {
        Value::Array(self.game.init_wake.clone()).to_string()
    }

    /// The game's config, as `config()` returned it, as JSON text.
    pub fn config(&self) -> String {
        self.game.raw_config.to_string()
    }

    /// The same with the keys of its groups in one flat map (`zoom`, not
    /// `window: zoom`), as JSON text.
    #[wasm_bindgen(js_name = flatConfig)]
    pub fn flat_config(&self) -> String {
        crate::config_keys::flat(&self.game.raw_config).to_string()
    }
}
