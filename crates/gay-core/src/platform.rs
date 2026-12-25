//! What the game core (src/game/) needs from the machine it runs on.
//!
//! The core decides; a platform only does IO. Natively that is [`Native`]:
//! `std::fs`, `std::time::Instant`, the compiled-code cache and a thread per
//! `http` request. In the browser (web-unify G2) it is the page: files the
//! page fetched, `performance.now()`, `fetch`, its own storage for saves.
//! The core reads its game and the clock only through here and starts no
//! threads, so it builds for `wasm32-unknown-unknown` (`cargo xtask check`
//! checks that it does) and runs there without hitting what panics there
//! (`Instant::now`, `thread::spawn`).
//!
//! Not here yet: a game's `fs` effects (crates/gay-core/src/files.rs) still use `std::fs`,
//! which on wasm32 answers each request with an error rather than
//! panicking; web-unify L1 splits their checks from their storage, and the
//! storage then joins this trait. A desktop `Saves` with a folder writes it
//! itself; the browser's has none and gets [`Platform::saved`].
//!
//! What stays outside the core: the window, audio, online play and hosted
//! games. The core hands those out as effects, and the shell (main.rs,
//! host.rs; in the browser, the page) carries them out. The system's
//! notifications and file dialogs, and the game's own programs, are the
//! platform's too, but [`Native`] has none: the shell's `Desktop`
//! (crates/gay-desktop/src/os.rs) adds them.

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
/// and save slots are written elsewhere: crates/gay-core/src/files.rs, crates/gay-core/src/save.rs.)
pub trait Disk {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        String::from_utf8(self.read(path)?).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "stream did not contain valid UTF-8"))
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

    /// What `env.platform` says to the game: "desktop" for every run of the
    /// binary, "web" for a page.
    fn name(&self) -> &'static str {
        "desktop"
    }

    /// Whether this is a browser page, which plays videos, shows notifications
    /// and runs sources itself (web/video.js, web/notify.js, web/engine's
    /// `SourceSet`): an update gives their effects back with the shell's, and
    /// the page puts what they answer in the input.
    fn page(&self) -> bool {
        false
    }

    /// More keys of init's env, from the page around the game: `edit` for the
    /// studio's editor (web/edit.js), `sketch` (web/sketch.js). None by default.
    fn env(&self) -> serde_json::Map<String, Value> {
        serde_json::Map::new()
    }

    /// Why this machine lacks capability `name` (config `requires:`), or None
    /// when it has it.
    fn missing(&self, name: &str) -> Option<String> {
        crate::capabilities::native_missing(name)
    }

    /// How `http` requests go out (crates/gay-http). None: requests that would
    /// go out fail with an answer that says so.
    fn http_transport(&self) -> Option<Box<dyn crate::http::Transport>>;

    /// What the program around the engine brings to http: its pack checks and
    /// its picked files (crates/gay-http `HttpHooks`). The default brings
    /// none: such requests fail with an answer that says so. A platform whose
    /// [`Platform::http_transport`] sends natively gives that transport the
    /// same hooks.
    fn http_hooks(&self) -> crate::http::HttpHooks {
        crate::http::HttpHooks::default()
    }

    /// A `save` effect changed `slot` (None: deleted). Natively `Saves`
    /// writes its own folder; a platform that keeps slots elsewhere (the
    /// browser's storage) writes them here.
    fn saved(&self, _slot: &str, _data: Option<&Value>) {}

    /// The system's notifications, for the `notify` effect (src/notify.rs).
    /// None (the default): this platform has none, and `ask` answers
    /// `allowed: false`.
    fn notifier(&self) -> Option<Box<dyn crate::notify::Notifier>> {
        None
    }

    /// Ask the player for a file of their own (`fs` `save-as`, `offer`,
    /// `open-file`; src/dialogs.rs), carry `job` out on it and hand `done`
    /// the answer once they chose. The default has no dialogs and answers
    /// at once with an error.
    fn dialog(&self, job: crate::dialogs::Job, done: crate::dialogs::Done) {
        let _ = job;
        done(serde_json::json!({ "error": "file dialogs aren't supported here" }));
    }

    /// The game's own programs: the backends of its `kind: source` plugins
    /// (plugin.yaml `run`), by plugin name, among `plugins` with these
    /// `manifests` (name, plugin.yaml text). The default runs none; a
    /// compiled-in source of that name answers instead, where there is one.
    fn process_sources(&self, game: &Path, plugins: &[String], manifests: &[(String, String)]) -> ProcessSources {
        let _ = (game, plugins, manifests);
        Box::new(|_| None)
    }
}

/// [`Platform::process_sources`]: a source's backend by plugin name, when
/// the game has a program of that name.
pub type ProcessSources = Box<dyn Fn(&str) -> Option<Box<dyn gay_ys_host::plugins::source::SourceBackend>>>;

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
        Ok(std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())).collect())
    }

    fn meta(&self, path: &Path) -> Option<Meta> {
        // Follows links, as Path::is_file and fs::metadata do.
        let m = std::fs::metadata(path).ok()?;
        Some(Meta { dir: m.is_dir(), modified: m.modified().ok(), len: m.len() })
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Platform for Native {
    fn now(&self) -> Duration {
        native_now()
    }

    fn http_transport(&self) -> Option<Box<dyn crate::http::Transport>> {
        Some(Box::new(crate::http::Threads::default()))
    }
}

/// Files held in memory, laid over a folder: a hosted game opened with
/// `"files"` (crates/gay/src/host.rs). A path under `root` that names one of them reads
/// from memory (whatever the folder holds there), the folder's own files
/// show through otherwise, and the folder need not exist at all. Cloning
/// shares the files, so the owner can swap them while the game runs (a
/// restart with new files) and the game's hot reload sees the change.
#[derive(Clone)]
pub struct Overlay<P> {
    inner: P,
    root: PathBuf,
    files: std::rc::Rc<std::cell::RefCell<MemFiles>>,
}

/// The files of an [`Overlay`]: path relative to its root -> text, and which
/// swap of them this is (the files' "modified" time, so a changed set is
/// noticed like an edited file).
#[derive(Default)]
struct MemFiles {
    texts: std::collections::BTreeMap<String, String>,
    generation: u64,
}

/// The most text a hosted game's in-memory files may hold in all.
pub const MEM_FILES_LIMIT: usize = 16 << 20;

impl<P: Platform> Overlay<P> {
    pub fn new(inner: P, root: &Path) -> Overlay<P> {
        Overlay { inner, root: root.to_path_buf(), files: Default::default() }
    }

    /// Replace the files with `files` (`{"path": "text"}`, paths relative to
    /// the folder, with no `..`). Whether they differ from the ones before;
    /// nothing changes on an error.
    pub fn set(&self, files: &Value) -> Result<bool, String> {
        let texts = parse_mem_files(files)?;
        let mut f = self.files.borrow_mut();
        let changed = f.texts != texts;
        if changed {
            f.texts = texts;
            f.generation += 1;
        }
        Ok(changed)
    }

    fn rel(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(&self.root).ok()?;
        Some(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
    }

    fn modified(&self) -> Option<SystemTime> {
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(self.files.borrow().generation))
    }
}

/// The `{"path": "text"}` map of a `files` option, checked: relative paths
/// inside the folder, text values, at most [`MEM_FILES_LIMIT`] in all.
pub fn parse_mem_files(files: &Value) -> Result<std::collections::BTreeMap<String, String>, String> {
    let Some(map) = files.as_object() else {
        return Err("files must be a map of relative path to text".into());
    };
    let mut out = std::collections::BTreeMap::new();
    let mut total = 0usize;
    for (name, text) in map {
        let p = Path::new(name);
        let ok = !name.is_empty() && !name.contains('\\') && p.components().all(|c| matches!(c, std::path::Component::Normal(_)));
        if !ok {
            return Err(format!("files: {name:?} must be a relative path inside the game's folder, with no .."));
        }
        let Some(text) = text.as_str() else {
            return Err(format!("files: {name:?} must be text"));
        };
        total += text.len();
        if total > MEM_FILES_LIMIT {
            return Err(format!("files: more than {} MB of text", MEM_FILES_LIMIT >> 20));
        }
        // "src//a.ys" and "src/a.ys" are one file.
        let key = p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        out.insert(key, text.to_string());
    }
    Ok(out)
}

impl<P: Platform> Disk for Overlay<P> {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if let Some(rel) = self.rel(path)
            && let Some(t) = self.files.borrow().texts.get(&rel)
        {
            return Ok(t.clone().into_bytes());
        }
        self.inner.read(path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        let mut out = self.inner.list(dir).unwrap_or_default();
        let mut found = !out.is_empty();
        if let Some(rel) = self.rel(dir) {
            let prefix = if rel.is_empty() { String::new() } else { format!("{rel}/") };
            for name in self.files.borrow().texts.keys() {
                if let Some(rest) = name.strip_prefix(&prefix) {
                    found = true;
                    let first = rest.split('/').next().unwrap_or(rest);
                    let p = dir.join(first);
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
        }
        if found { Ok(out) } else { self.inner.list(dir) }
    }

    fn meta(&self, path: &Path) -> Option<Meta> {
        if let Some(rel) = self.rel(path) {
            let f = self.files.borrow();
            if let Some(t) = f.texts.get(&rel) {
                return Some(Meta { dir: false, modified: self.modified(), len: t.len() as u64 });
            }
            let prefix = format!("{rel}/");
            if f.texts.keys().any(|k| k.starts_with(&prefix)) {
                return Some(Meta { dir: true, modified: None, len: 0 });
            }
        }
        self.inner.meta(path)
    }
}

impl<P: Platform> Platform for Overlay<P> {
    fn now(&self) -> Duration {
        self.inner.now()
    }

    fn http_transport(&self) -> Option<Box<dyn crate::http::Transport>> {
        self.inner.http_transport()
    }

    fn http_hooks(&self) -> crate::http::HttpHooks {
        self.inner.http_hooks()
    }

    fn saved(&self, slot: &str, data: Option<&Value>) {
        self.inner.saved(slot, data)
    }

    fn notifier(&self) -> Option<Box<dyn crate::notify::Notifier>> {
        self.inner.notifier()
    }

    fn dialog(&self, job: crate::dialogs::Job, done: crate::dialogs::Done) {
        self.inner.dialog(job, done)
    }

    fn process_sources(&self, game: &Path, plugins: &[String], manifests: &[(String, String)]) -> ProcessSources {
        self.inner.process_sources(game, plugins, manifests)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod overlay_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn memory_files_lie_over_the_folder() {
        let root = Path::new("/nowhere/game");
        let o = Overlay::new(Native, root);
        let files = json!({"main.ys": "!ys-0\n", "src/10-a.ys": "x", "src/sub/b.txt": "yy"});
        o.set(&files).unwrap();
        assert_eq!(o.read_to_string(&root.join("src/10-a.ys")).unwrap(), "x");
        assert!(o.is_file(&root.join("main.ys")));
        assert!(o.is_dir(&root.join("src")));
        assert!(!o.is_file(&root.join("src/none.ys")));
        let mut names: Vec<_> = o.list(&root.join("src")).unwrap().into_iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["10-a.ys", "sub"]);
        // The same files again are no change (hot reload ignores it); other files are.
        let before = o.meta(&root.join("main.ys")).unwrap().modified;
        o.set(&files).unwrap();
        assert_eq!(o.meta(&root.join("main.ys")).unwrap().modified, before);
        o.set(&json!({"main.ys": "!ys-0\n# 2\n"})).unwrap();
        assert_ne!(o.meta(&root.join("main.ys")).unwrap().modified, before);
        assert!(o.list(&root.join("src")).is_err());
    }

    #[test]
    fn memory_file_names_stay_inside_the_folder() {
        for bad in ["../x.ys", "/x.ys", "", "a/../b.ys", "a\\b.ys"] {
            assert!(parse_mem_files(&json!({bad: "x"})).is_err(), "{bad:?}");
        }
        assert!(parse_mem_files(&json!({"a.ys": 3})).is_err());
        assert!(parse_mem_files(&json!([1])).is_err());
        assert_eq!(parse_mem_files(&json!({"src//a.ys": "x"})).unwrap().keys().collect::<Vec<_>>(), ["src/a.ys"]);
    }
}
