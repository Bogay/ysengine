//! What the game core (src/game.rs) needs from the machine it runs on.
//!
//! The core decides; a platform only does IO. Natively that is [`Native`]:
//! `std::fs`, `std::time::Instant`, the compiled-code cache and a thread per
//! `http` request. In the browser (web-unify G2) it is the page: files the
//! page fetched, `performance.now()`, `fetch`, its own storage for saves.
//! The core reads its game and the clock only through here and starts no
//! threads, so it builds for `wasm32-unknown-unknown` (crates/game-core
//! checks that it does) and runs there without hitting what panics there
//! (`Instant::now`, `thread::spawn`).
//!
//! Not here yet: a game's `fs` effects (src/files.rs) still use `std::fs`,
//! which on wasm32 answers each request with an error rather than
//! panicking; web-unify L1 splits their checks from their storage, and the
//! storage then joins this trait. A desktop `Saves` with a folder writes it
//! itself; the browser's has none and gets [`Platform::saved`].
//!
//! What stays outside the core: the window, audio, online play and hosted
//! games. The core hands those out as effects, and the shell (main.rs,
//! host.rs; in the browser, the page) carries them out.

use crate::ys::{Ys, YsError};
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// What the core knows about a file without reading it: enough to notice an
/// edit (hot reload) and to tell files from folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    pub dir: bool,
    pub modified: Option<SystemTime>,
    pub len: u64,
}

/// The game's own folder, read-only: sources, data/, scenes and the other
/// data folders, lang/ and the fonts in assets/. (A game's `fs` effects
/// and save slots are written elsewhere: src/files.rs, src/save.rs.)
pub trait Disk {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        String::from_utf8(self.read(path)?).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "stream did not contain valid UTF-8",
            )
        })
    }

    /// The entries of `dir` (full paths), in no particular order.
    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>>;

    /// None when `path` doesn't exist.
    fn meta(&self, path: &Path) -> Option<Meta>;

    fn is_file(&self, path: &Path) -> bool {
        self.meta(path).is_some_and(|m| !m.dir)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.meta(path).is_some_and(|m| m.dir)
    }
}

/// Everything else the core asks of its machine.
pub trait Platform: Disk {
    /// A monotonic clock: time since some fixed moment (how long a runtime
    /// call took; the input model's double clicks).
    fn now(&self) -> Duration;

    /// Evaluate a whole load (the prelude under `label` "prelude", the
    /// game's code under the editor's label). Natively libys goes through
    /// the compiled-code cache (src/codecache.rs); anywhere else it is a
    /// plain eval (the prelude under its own name, so its errors name it).
    fn eval_load(&self, ys: &Ys, label: &str, src: &str) -> Result<(), YsError> {
        if label == "prelude" {
            ys.eval_named(label, src)
        } else {
            ys.eval(src)
        }
        .map(drop)
    }

    /// How `http` requests go out (src/http.rs). None: requests that would
    /// go out fail with an answer that says so.
    fn http_transport(&self) -> Option<Box<dyn crate::http::Transport>>;

    /// A `save` effect changed `slot` (None: deleted). Natively `Saves`
    /// writes its own folder; a platform that keeps slots elsewhere (the
    /// browser's storage) writes them here.
    fn saved(&self, _slot: &str, _data: Option<&Value>) {}
}

/// The desktop: files, the clock and threads of the machine the engine runs on.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Native;

/// [`Native`]'s clock, for the shell's own timestamps (input events) on the
/// same scale as [`Platform::now`].
#[cfg(not(target_arch = "wasm32"))]
pub fn native_now() -> Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}

#[cfg(not(target_arch = "wasm32"))]
impl Disk for Native {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        std::fs::read_to_string(path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(std::fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect())
    }

    fn meta(&self, path: &Path) -> Option<Meta> {
        // Follows links, as Path::is_file and fs::metadata do.
        let m = std::fs::metadata(path).ok()?;
        Some(Meta {
            dir: m.is_dir(),
            modified: m.modified().ok(),
            len: m.len(),
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Platform for Native {
    fn now(&self) -> Duration {
        native_now()
    }

    fn eval_load(&self, ys: &Ys, label: &str, src: &str) -> Result<(), YsError> {
        crate::codecache::eval(ys, label, src, crate::codecache::dir().as_deref())
    }

    fn http_transport(&self) -> Option<Box<dyn crate::http::Transport>> {
        Some(Box::new(crate::http::Threads))
    }
}
