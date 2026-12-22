//! The game core in the browser: `gay_core`'s `Game`, the one the desktop
//! runs, on a platform whose files the page has fetched (web/ENGINE.md).
//!
//! The page hands over the game's folder as bytes ([`WebFiles`]), opens the
//! game on it and then calls [`WebGame::update`] once per update with the
//! input as JSON text, as a recording line has it. The effects the page has
//! to carry out come back as JSON text. Nothing here touches a browser API:
//! the page does the IO, so the same code runs in Node and in a Rust test.
//!
//! An `http` request is the core's from the effect to the answer (its
//! checks, how many are out, which input answers it). Only the
//! sending is the page's: [`WebGame::take_http`] hands it the checked
//! requests, it sends each with fetch (web/http.js `send`) and gives the
//! answer back with [`WebGame::http_done`].
//!
//! A game's `fs` requests are the page's to carry out: its folders are the
//! browser's storage, which answers later than a call returns. The core
//! queues them as it does on the desktop, [`WebGame::take_fs`] hands them to
//! the page, and the page puts the answers in a later input's `fs` (web/fs.js,
//! whose checks are the core's own, web/engine/src/fs.rs). The core passes
//! an input's `fs` on as it is, as it does a recording's.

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

/// The page as the core's platform: the fetched files, and the clock the
/// page sets before each call (a wasm module has none of its own).
struct Page {
    files: BTreeMap<String, Vec<u8>>,
    now: Rc<Cell<Duration>>,
    saved: Saved,
    http: Outbox,
}

/// The `http` requests the core sent and the page has not answered: what
/// the page has still to take ([`WebGame::take_http`]), and where each
/// answer goes, by the number the request left under.
#[derive(Default)]
struct Requests {
    next: u32,
    to_send: Vec<(u32, Value)>,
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
        out.replies.insert(n, reply);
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
        self.rel(path).and_then(|rel| self.files.get(&rel).cloned()).ok_or_else(|| not_found(path))
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        let rel = self.rel(dir).ok_or_else(|| not_found(dir))?;
        let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
        let mut out: Vec<PathBuf> = Vec::new();
        for name in self.files.keys() {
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
        if let Some(bytes) = self.files.get(&rel) {
            return Some(Meta { dir: false, modified: None, len: bytes.len() as u64 });
        }
        let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
        self.files.keys().any(|k| k.starts_with(&prefix)).then_some(Meta { dir: true, modified: None, len: 0 })
    }
}

impl Platform for Page {
    fn now(&self) -> Duration {
        self.now.get()
    }

    fn http_transport(&self) -> Option<Box<dyn gay_http::Transport>> {
        Some(Box::new(Fetch(self.http.clone())))
    }

    /// The page keeps the slots (its storage): [`WebGame::take_saved`] hands them over.
    fn saved(&self, slot: &str, data: Option<&Value>) {
        self.saved.borrow_mut().push((slot.to_string(), data.cloned()));
    }
}

/// A game running on the core.
#[wasm_bindgen]
pub struct WebGame {
    game: Game,
    now: Rc<Cell<Duration>>,
    saved: Saved,
    http: Outbox,
}

fn parse(what: &str, json: &str) -> Result<Value, JsError> {
    serde_json::from_str(json).map_err(|e| JsError::new(&format!("{what}: {e}")))
}

#[wasm_bindgen]
impl WebGame {
    /// Open the game in `files` and run its init. `saves` is the save slots
    /// it starts with, as JSON text (`{"slot": data}`; "" for none).
    /// A game whose code fails to load still opens: [`WebGame::error`] says why.
    pub fn open(files: WebFiles, seed: f64, saves: &str) -> Result<WebGame, JsError> {
        let slots = match saves {
            "" => Map::new(),
            s => match parse("saves", s)? {
                Value::Object(o) => o,
                _ => return Err(JsError::new("saves must be a map of slot to data")),
            },
        };
        let now = Rc::new(Cell::new(Duration::ZERO));
        let saved = Saved::default();
        let http = Outbox::default();
        let page = Page { files: files.files, now: now.clone(), saved: saved.clone(), http: http.clone() };
        let game = Game::open_on(Box::new(page), Path::new(ROOT), seed as u64, Saves::memory(slots), Value::Null, Value::Null)
            .map_err(|e| JsError::new(&format!("{e:#}")))?;
        Ok(WebGame { game, now, saved, http })
    }

    /// The page's clock, in milliseconds (`performance.now()`), for what the
    /// core times. Set it before a call that should see the time moved on.
    #[wasm_bindgen(js_name = setNow)]
    pub fn set_now(&mut self, ms: f64) {
        self.now.set(Duration::from_secs_f64(ms.max(0.0) / 1000.0));
    }

    /// One update on `input` (JSON text, as a recording's line). Answers the
    /// effects the page has to carry out, as JSON text (a list).
    pub fn update(&mut self, input: &str) -> Result<String, JsError> {
        let mut input = parse("input", input)?;
        self.game.answer_load(&mut input);
        self.game.answer_http(&mut input);
        self.game.answer_sources(&mut input);
        self.game.answer_notify(&mut input);
        let fx = self.game.update(&input);
        Ok(Value::Array(fx).to_string())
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

    /// Start the game again from init, with `seed`.
    pub fn restart(&mut self, seed: f64) {
        self.game.seed = seed as u64;
        self.game.start();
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

    /// The `fs` requests the last update (or init) made, as JSON text (a
    /// list of the effects), for the page to answer in a later input's `fs`.
    #[wasm_bindgen(js_name = takeFs)]
    pub fn take_fs(&mut self) -> String {
        Value::Array(std::mem::take(&mut self.game.fs_requests)).to_string()
    }

    /// Whether the game's `http` requests go out (a page someone plays). Off,
    /// as a game opens, they are checked and dropped and the inputs bring
    /// their answers: a replay or a test (`gay shot --input`).
    #[wasm_bindgen(js_name = setLive)]
    pub fn set_live(&mut self, live: bool) {
        self.game.http.live = live;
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
        let reply = self.http.borrow_mut().replies.remove(&n);
        if let Some(reply) = reply {
            reply(answer.into());
        }
        Ok(())
    }

    /// Whether an `http` answer waits for the next update (a game that
    /// sleeps is woken for it).
    #[wasm_bindgen(js_name = httpWaiting)]
    pub fn http_waiting(&mut self) -> bool {
        self.game.http_waiting()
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
}
