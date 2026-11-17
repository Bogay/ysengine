//! Minimal binding to the stock `libys` shared library.
//!
//! libys exposes one function: `load_ys_to_json(thread, source) -> json`.
//! The returned string is `malloc`ed by libys and freed here with libc `free`.
//! Definitions made by one call stay visible to later calls in the same
//! process, which lets the engine load a game once and then only send small
//! "call update" snippets each tick.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;

type CreateIsolate = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut *mut c_void) -> c_int;
type LoadYsToJson = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char;

extern "C" {
    fn free(ptr: *mut c_void);
}

pub struct Ys {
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
const FORGET_STREAM_EVERY: u32 = 16;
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
pub const NO_CHUNKS: &str = "!ys-0\n=>: !clj |\n  (do (alter-var-root (var clojure.core/chunked-seq?) (constantly (fn [s] false))) nil)\n";

/// libys keeps one global YS namespace for the whole process, even across
/// isolates, so tests that load games or the prelude would overwrite each
/// other's definitions when cargo runs them in parallel. They hold this lock.
#[cfg(test)]
pub static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// An error raised by YS code (compile or runtime), as reported by libys.
#[derive(Debug, Clone)]
pub struct YsError(pub String);

impl std::fmt::Display for YsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Ys {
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
            let ys = Ys { _lib: lib, thread, load, path, calls: std::cell::Cell::new(0), version: Default::default() };
            ys.eval_raw(NO_CHUNKS).map_err(|e| anyhow!("libys: {e}"))?;
            Ok(ys)
        }
    }

    /// The YS version this libys runs, e.g. "0.3.7" (part of the key of
    /// compiled code, src/codecache.rs).
    pub fn version(&self) -> String {
        self.version
            .get_or_init(|| match self.eval_raw("!ys-0\n=>: !clj |\n  ys.v0.global/VERSION\n") {
                Ok(Value::String(v)) => v,
                _ => format!("unknown {}", self.path.display()),
            })
            .clone()
    }

    /// Compile and evaluate a YS program, returning its value as JSON.
    pub fn eval(&self, source: &str) -> Result<Value, YsError> {
        let calls = self.calls.get() + 1;
        self.calls.set(calls % FORGET_STREAM_EVERY);
        if calls == FORGET_STREAM_EVERY {
            if let Err(e) = self.eval_raw(FORGET_STREAM) {
                eprintln!("libys: could not empty the YS stream: {e}");
            }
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
        let mut resp: Value =
            serde_json::from_str(&text).map_err(|e| YsError(format!("bad JSON from libys: {e}")))?;
        if let Some(err) = resp.get("error") {
            let cause = err.get("cause").and_then(Value::as_str).unwrap_or("unknown error");
            return Err(YsError(cause.trim().to_string()));
        }
        Ok(resp.get_mut("data").map(Value::take).unwrap_or(Value::Null))
    }
}

pub fn find_libys() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("YS_LIBYS") {
        return Some(PathBuf::from(p));
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            dirs.push(d.to_path_buf());
            dirs.push(d.join("lib"));
            // target/debug/gay-engine -> project root lib/
            for up in d.ancestors().skip(1).take(3) {
                dirs.push(up.join("lib"));
            }
        }
    }
    dirs.push(PathBuf::from("lib"));
    dirs.push(PathBuf::from("."));
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".local/lib"));
    }
    dirs.push(PathBuf::from("/usr/local/lib"));
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("libys.so") || n == "libys.dylib" || n == "ys.dll")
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
        let Ok(ys) = Ys::open() else {
            eprintln!("libys not found; skipping");
            return;
        };
        let held = || ys.eval_raw("!ys-0\n=>: count(deref(ys::v0::global/stream-values))\n").unwrap().as_u64().unwrap();
        for _ in 0..100 {
            ys.eval("!ys-0\n=>: vec(range(100))\n").unwrap();
        }
        assert!(held() <= FORGET_STREAM_EVERY as u64 + 1, "the stream holds {} values", held());
    }
}
