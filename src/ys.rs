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
}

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
            Ok(Ys { _lib: lib, thread, load, path })
        }
    }

    /// Compile and evaluate a YS program, returning its value as JSON.
    pub fn eval(&self, source: &str) -> Result<Value, YsError> {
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
