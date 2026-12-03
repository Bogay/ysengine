//! The YS runtimes: ysc (the engine's own, crates/ysc, the default) and a
//! minimal binding to the stock `libys` shared library (`--runtime libys`,
//! kept for one release).
//!
//! libys exposes one function: `load_ys_to_json(thread, source) -> json`.
//! The returned string is `malloc`ed by libys and freed here with libc `free`.
//! Definitions made by one call stay visible to later calls in the same
//! process, which lets the engine load a game once and then only send small
//! "call update" snippets each tick.
//!
//! libys is native only: in the browser it runs in a worker (web/ys.js),
//! and the game core hands it its steps (src/game.rs, `Step`).

use anyhow::Result;
#[cfg(not(target_arch = "wasm32"))]
use anyhow::{Context, anyhow, bail};
use serde_json::Value;
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::PathBuf;

#[cfg(not(target_arch = "wasm32"))]
type CreateIsolate = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut *mut c_void) -> c_int;
#[cfg(not(target_arch = "wasm32"))]
type LoadYsToJson = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char;

#[cfg(not(target_arch = "wasm32"))]
unsafe extern "C" {
    fn free(ptr: *mut c_void);
}

/// Which YS runtime runs games: libys (upstream YS, a GraalVM native
/// library) or ysc (the engine's own, crates/ysc). `--runtime ysc|libys`
/// on the command line, or `GAY_ENGINE_RUNTIME`, picks it; ysc is the
/// default. libys is deprecated: it stays in 0.2.0 and is removed in 0.3.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runtime {
    Libys,
    Ysc,
}

impl Runtime {
    pub fn parse(s: &str) -> Option<Runtime> {
        match s {
            "libys" => Some(Runtime::Libys),
            "ysc" => Some(Runtime::Ysc),
            _ => None,
        }
    }
}

/// The runtime `GAY_ENGINE_RUNTIME` names (main sets it from `--runtime`,
/// so hosted games, which run as child processes, use the same one).
pub fn runtime() -> Runtime {
    #[cfg(test)]
    if let Some(r) = TEST_RUNTIME.with(|c| c.get()) {
        return r;
    }
    std::env::var("GAY_ENGINE_RUNTIME")
        .ok()
        .and_then(|v| Runtime::parse(&v))
        .unwrap_or(Runtime::Ysc)
}

#[cfg(test)]
thread_local! {
    static TEST_RUNTIME: std::cell::Cell<Option<Runtime>> = const { std::cell::Cell::new(None) };
}

/// Run `f` with [`runtime`] answering `r` on this thread (tests run the
/// same games on both runtimes).
#[cfg(test)]
pub fn with_runtime<T>(r: Runtime, f: impl FnOnce() -> T) -> T {
    let old = TEST_RUNTIME.with(|c| c.replace(Some(r)));
    let out = f();
    TEST_RUNTIME.with(|c| c.set(old));
    out
}

/// What the relay's runtime gate compares (src/relay.rs `Hello::runtime`):
/// "libys" (libys and the browser's ys.wasm agree, both Glojure) or
/// "ysc <version>".
pub fn runtime_id() -> String {
    match runtime() {
        Runtime::Libys => "libys".to_string(),
        Runtime::Ysc => crate::ysc_backend::Ysc::version(),
    }
}

/// A YS runtime instance: libys, or ysc (see [`Runtime`]).
pub struct Ys {
    backend: Backend,
    /// The libys file, or "ysc" for the built-in runtime.
    pub path: PathBuf,
}

enum Backend {
    #[cfg(not(target_arch = "wasm32"))]
    Libys(Libys),
    Ysc(crate::ysc_backend::Ysc),
}

impl Ys {
    /// An instance of the runtime chosen by [`runtime`].
    pub fn open() -> Result<Self> {
        Ys::open_runtime(runtime())
    }

    pub fn open_runtime(r: Runtime) -> Result<Self> {
        Ok(match r {
            #[cfg(not(target_arch = "wasm32"))]
            Runtime::Libys => {
                warn_libys_deprecated();
                let l = Libys::open()?;
                Ys {
                    path: l.path.clone(),
                    backend: Backend::Libys(l),
                }
            }
            #[cfg(target_arch = "wasm32")]
            Runtime::Libys => {
                anyhow::bail!("libys runs in a worker in the browser, not in the module")
            }
            Runtime::Ysc => Ys {
                path: PathBuf::from("ysc"),
                backend: Backend::Ysc(crate::ysc_backend::Ysc::new()),
            },
        })
    }

    pub fn runtime(&self) -> Runtime {
        match self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Libys(_) => Runtime::Libys,
            Backend::Ysc(_) => Runtime::Ysc,
        }
    }

    pub fn as_ysc(&self) -> Option<&crate::ysc_backend::Ysc> {
        match &self.backend {
            Backend::Ysc(y) => Some(y),
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Libys(_) => None,
        }
    }

    /// The runtime and its version, e.g. "0.3.7" (libys's YS version) or
    /// "ysc 0.1.0" (part of the key of compiled code, src/codecache.rs).
    pub fn version(&self) -> String {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Libys(l) => l.version(),
            Backend::Ysc(_) => crate::ysc_backend::Ysc::version(),
        }
    }

    /// Compile and evaluate a YS program, returning its value as JSON.
    pub fn eval(&self, source: &str) -> Result<Value, YsError> {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Libys(l) => l.eval(source),
            Backend::Ysc(y) => y.eval(source),
        }
    }

    /// `eval` of a whole program under its own file name, so ysc's error
    /// places name it (the prelude: "prelude:86:3", not a line of the
    /// game's own source). libys has no such names: a plain `eval`.
    pub fn eval_named(&self, name: &str, source: &str) -> Result<Value, YsError> {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Libys(l) => l.eval(source),
            Backend::Ysc(y) => y.eval_file(name, source),
        }
    }

    /// `eval` for a game step (init, a tick, a redraw). On ysc it stops
    /// sooner than a load: an endless loop in update ends after 5 s.
    pub fn eval_step(&self, source: &str) -> Result<Value, YsError> {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Libys(l) => l.eval(source),
            Backend::Ysc(y) => y.eval_step(source),
        }
    }

    /// Call a global function with JSON arguments; its value as JSON. On
    /// ysc that skips the compiler and JSON text altogether (and stops after
    /// 5 s, as a step does). On libys it is one small program, as the engine
    /// has always sent: the arguments go in as a JSON string for `json/load`
    /// (see `game::tick_source`).
    pub fn call(&self, name: &str, args: &[Value]) -> Result<Value, YsError> {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Libys(l) => {
                let text = Value::Array(args.to_vec()).to_string();
                l.eval(&crate::game::tick_source(
                    &text,
                    &format!("(apply {name} engine-input)"),
                ))
            }
            Backend::Ysc(y) => y.call(name, args),
        }
    }

    #[cfg(test)]
    fn eval_raw(&self, source: &str) -> Result<Value, YsError> {
        match &self.backend {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Libys(l) => l.eval_raw(source),
            Backend::Ysc(y) => y.eval(source),
        }
    }
}

/// What the engine says (once per process) when a game runs on libys.
pub const LIBYS_DEPRECATED: &str = "warning: libys (--runtime libys) is deprecated and will be removed in gay-engine 0.3.0; \
     games run on ysc, the default. See README.md, \"libys (deprecated)\".";

#[cfg(not(target_arch = "wasm32"))]
static LIBYS_WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Print [`LIBYS_DEPRECATED`] to stderr, once per process.
#[cfg(not(target_arch = "wasm32"))]
pub fn warn_libys_deprecated() {
    if !LIBYS_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("{LIBYS_DEPRECATED}");
    }
}

/// Leave the warning out: a bundle made for libys runs on it without saying
/// so, since its players can't act on it (`bundle` warned whoever made it).
#[cfg(not(target_arch = "wasm32"))]
pub fn quiet_libys_deprecated() {
    LIBYS_WARNED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The libys shared library, loaded, with one isolate.
#[cfg(not(target_arch = "wasm32"))]
pub struct Libys {
    _lib: libloading::Library,
    thread: *mut c_void,
    load: LoadYsToJson,
    pub path: PathBuf,
    /// Calls since the stream was last emptied (see `FORGET_STREAM`).
    calls: std::cell::Cell<u32>,
    /// The YS version (`ys.v0.global/VERSION`), asked for once.
    version: std::cell::OnceCell<String>,
}

/// libys appends the value of every YS document it evaluates to the YS
/// stream (`stream()`, the atom `ys::v0::global/stream-values`) and never
/// lets go of them, across calls. For a game that is every tick's view and
/// effects: hundreds of MB an hour (found by scripts/soak.py). Every this
/// many calls, `eval` empties it. Nothing in the engine reads the stream
/// across calls; a document can still refer to the earlier documents of
/// its own call.
#[cfg(not(target_arch = "wasm32"))]
const FORGET_STREAM_EVERY: u32 = 16;
#[cfg(not(target_arch = "wasm32"))]
const FORGET_STREAM: &str = "!ys-0\nreset! ys::v0::global/stream-values:: []\n=>: nil\n";

/// Glojure (the Clojure inside libys and ys.wasm) caches every `.method`
/// lookup by the address of the object it was made on, and never forgets
/// one (`fomCache` in its pkg/lang/struct.go). `for`, `doseq` and the other
/// sequence code walk a vector a chunk at a time with `(.nth chunk i)`, on a
/// new chunk every time, so each loop over a vector kept a few hundred bytes
/// for good. Saying no seq is chunked sends them down their plain path,
/// which never calls a method. Core functions compiled into libys (`keep`,
/// `map-indexed`, `group-by`...) still take the chunked path; see
/// docs/performance.md.
#[cfg(not(target_arch = "wasm32"))]
pub const NO_CHUNKS: &str = "!ys-0\n=>: !clj |\n  (do (alter-var-root (var clojure.core/chunked-seq?) (constantly (fn [s] false))) nil)\n";

/// libys keeps one global YS namespace for the whole process, even across
/// isolates, so tests that load games or the prelude would overwrite each
/// other's definitions when cargo runs them in parallel. They hold this lock.
#[cfg(test)]
pub static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// An error raised by YS code (compile or runtime), as either runtime
/// reports it: the engine's message text, which both runtimes write alike.
/// On ysc, `ysc_host::Error` has the kind and place behind it.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct YsError(pub String);

impl From<ysc_host::Error> for YsError {
    fn from(e: ysc_host::Error) -> YsError {
        YsError(e.to_string())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Libys {
    pub fn open() -> Result<Self> {
        let path = find_libys().ok_or_else(|| {
            anyhow!(
                "could not find libys (libys.so). Put it next to the gay-engine binary, \
                 in ./lib, or point YS_LIBYS at it."
            )
        })?;
        unsafe {
            let lib = libloading::Library::new(&path)
                .with_context(|| format!("loading {}", path.display()))?;
            let create: CreateIsolate = *lib.get::<CreateIsolate>(b"graal_create_isolate\0")?;
            let load: LoadYsToJson = *lib.get::<LoadYsToJson>(b"load_ys_to_json\0")?;
            let mut isolate = std::ptr::null_mut();
            let mut thread = std::ptr::null_mut();
            if create(std::ptr::null_mut(), &mut isolate, &mut thread) != 0 {
                bail!("libys: failed to create isolate");
            }
            let ys = Libys {
                _lib: lib,
                thread,
                load,
                path,
                calls: std::cell::Cell::new(0),
                version: Default::default(),
            };
            ys.eval_raw(NO_CHUNKS).map_err(|e| anyhow!("libys: {e}"))?;
            Ok(ys)
        }
    }

    /// The YS version this libys runs, e.g. "0.3.7" (part of the key of
    /// compiled code, src/codecache.rs).
    pub fn version(&self) -> String {
        self.version
            .get_or_init(
                || match self.eval_raw("!ys-0\n=>: !clj |\n  ys.v0.global/VERSION\n") {
                    Ok(Value::String(v)) => v,
                    _ => format!("unknown {}", self.path.display()),
                },
            )
            .clone()
    }

    /// Compile and evaluate a YS program, returning its value as JSON.
    pub fn eval(&self, source: &str) -> Result<Value, YsError> {
        let calls = self.calls.get() + 1;
        self.calls.set(calls % FORGET_STREAM_EVERY);
        if calls == FORGET_STREAM_EVERY
            && let Err(e) = self.eval_raw(FORGET_STREAM)
        {
            eprintln!("libys: could not empty the YS stream: {e}");
        }
        self.eval_raw(source)
    }

    fn eval_raw(&self, source: &str) -> Result<Value, YsError> {
        let src = CString::new(source).map_err(|_| YsError("source contains NUL byte".into()))?;
        let text = unsafe {
            let ptr = (self.load)(self.thread, src.as_ptr());
            if ptr.is_null() {
                return Err(YsError("libys returned null".into()));
            }
            let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            free(ptr as *mut c_void);
            s
        };
        let mut resp: Value = crate::load::trusted_json(&text)
            .map_err(|e| YsError(format!("bad JSON from libys: {e}")))?;
        if let Some(err) = resp.get("error") {
            let cause = err
                .get("cause")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(YsError(cause.trim().to_string()));
        }
        Ok(resp.get_mut("data").map(Value::take).unwrap_or(Value::Null))
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn find_libys() -> Option<PathBuf> {
    // scripts/check.sh sets this outside --full, so the libys tests skip
    // even where ./lib has libys (libys is deprecated).
    if std::env::var_os("GAY_ENGINE_SKIP_LIBYS").is_some_and(|v| !v.is_empty()) {
        return None;
    }
    if let Ok(p) = std::env::var("YS_LIBYS") {
        return Some(PathBuf::from(p));
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(d) = exe.parent()
    {
        dirs.push(d.to_path_buf());
        dirs.push(d.join("lib"));
        // target/debug/gay-engine -> project root lib/
        for up in d.ancestors().skip(1).take(3) {
            dirs.push(up.join("lib"));
        }
    }
    dirs.push(PathBuf::from("lib"));
    dirs.push(PathBuf::from("."));
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".local/lib"));
    }
    dirs.push(PathBuf::from("/usr/local/lib"));
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with("libys.so") || n == "libys.dylib" || n == "ys.dll"
                })
            })
            .collect();
        found.sort();
        if let Some(p) = found.pop() {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// libys keeps every document's value in the YS stream; `eval` empties
    /// it every FORGET_STREAM_EVERY calls, so it stays small (scripts/soak.py
    /// found games growing by hundreds of MB an hour without this).
    #[test]
    fn the_stream_does_not_keep_every_result() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(ys) = Ys::open_runtime(Runtime::Libys) else {
            eprintln!("libys not found; skipping");
            return;
        };
        let held = || {
            ys.eval_raw("!ys-0\n=>: count(deref(ys::v0::global/stream-values))\n")
                .unwrap()
                .as_u64()
                .unwrap()
        };
        for _ in 0..100 {
            ys.eval("!ys-0\n=>: vec(range(100))\n").unwrap();
        }
        assert!(
            held() <= FORGET_STREAM_EVERY as u64 + 1,
            "the stream holds {} values",
            held()
        );
    }

    /// A sorted set stays sorted as it grows: conj and disj on ysc as on
    /// libys. ysc used to sort only when the set was made, then keep
    /// insertion order, so a game using a sorted set as a priority queue
    /// worked on libys and not on ysc. Checked on both runtimes (libys's part
    /// is skipped when it isn't there).
    #[test]
    fn sorted_sets_stay_sorted_on_both_runtimes() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let src = "!ys-0\n\
            a =: sorted-set(5 1 3)\n\
            b =: conj(a 4 0 9 3)\n\
            c =: reduce(conj b [7 2 -1])\n\
            d =: disj(c 4)\n\
            f =: reduce(conj sorted-set() [[2 1] [1 9] [1 2]])\n\
            g =: conj(sorted-set(\"b\") \"c\" \"a\")\n\
            =>: vector(vec(b) vec(c) first(c) vec(d) first(disj(d -1)) vec(f) vec(g) (b == hash-set(0 1 3 4 5 9)))\n";
        let want = serde_json::json!([
            [0, 1, 3, 4, 5, 9],
            [-1, 0, 1, 2, 3, 4, 5, 7, 9],
            -1,
            [-1, 0, 1, 2, 3, 5, 7, 9],
            0,
            [[1, 2], [1, 9], [2, 1]],
            ["a", "b", "c"],
            true
        ]);
        let ysc = Ys::open_runtime(Runtime::Ysc).unwrap().eval(src).unwrap();
        assert_eq!(ysc, want, "ysc");
        if let Ok(libys) = Ys::open_runtime(Runtime::Libys) {
            assert_eq!(libys.eval(src).unwrap(), want, "libys");
        } else {
            eprintln!("libys not found; checked ysc only");
        }
        // Where libys (Glojure) differs from Clojure, ysc follows Clojure:
        // into and empty keep a sorted set sorted (libys gives a hash set),
        // and 1 and 1.0 compare equal, so they are one item (libys keeps both).
        let clj = "!ys-0\n\
            b =: sorted-set(5 1 3)\n\
            =>: vector(vec(into(b [4 0])) vec(conj(empty(b) 8 6)) vec(conj(sorted-set(2 1) 1.0)))\n";
        let ysc = Ys::open_runtime(Runtime::Ysc).unwrap().eval(clj).unwrap();
        assert_eq!(ysc, serde_json::json!([[0, 1, 3, 4, 5], [6, 8], [1, 2]]));
    }
}
