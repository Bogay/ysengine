//! ysc as a plain wasm module for a Cloudflare Worker (or anything else that
//! can call wasm): no wasm-bindgen and no imports, just JSON text in and out
//! through the module's memory. src/ys.js is the JavaScript side.
//!
//!   ys_alloc(len) -> ptr          a buffer for the caller to write into
//!   ys_load(name, src) -> 0 | 1   run a program (YS with `front`, else Clojure)
//!   ys_call(name, args) -> 0 | 1  call a function with a JSON array of arguments
//!   ys_out_ptr(), ys_out_len()    the last answer: JSON, or the error's text on 1
//!
//! Every string goes in as (ptr, len) of a buffer from ys_alloc, which the
//! call frees.

use std::cell::RefCell;
use gay_ys::{Runtime, value};

thread_local! {
    static RT: RefCell<Option<Runtime>> = const { RefCell::new(None) };
    static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn ys_alloc(len: usize) -> *mut u8 {
    let mut b = Vec::<u8>::with_capacity(len.max(1));
    let p = b.as_mut_ptr();
    std::mem::forget(b);
    p
}

/// Take back a buffer ys_alloc made and the caller filled with `len` bytes.
fn take(ptr: *mut u8, len: usize) -> String {
    // SAFETY: ptr came from ys_alloc(len) (capacity max(len, 1)) and the
    // caller wrote len bytes into it; it is freed when the Vec drops.
    let v = unsafe { Vec::from_raw_parts(ptr, len, len.max(1)) };
    String::from_utf8(v).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn answer(r: Result<String, String>) -> u32 {
    let (code, text) = match r {
        Ok(t) => (0, t),
        Err(e) => (1, e),
    };
    OUT.with(|o| *o.borrow_mut() = text.into_bytes());
    code
}

#[unsafe(no_mangle)]
pub extern "C" fn ys_out_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn ys_out_len() -> usize {
    OUT.with(|o| o.borrow().len())
}

#[unsafe(no_mangle)]
pub extern "C" fn ys_load(name: *mut u8, name_len: usize, src: *mut u8, src_len: usize) -> u32 {
    let name = take(name, name_len);
    let src = take(src, src_len);
    answer(RT.with(|rt| {
        let mut rt = rt.borrow_mut();
        let rt = rt.get_or_insert_with(Runtime::new);
        #[cfg(feature = "front")]
        let clj = if name.ends_with(".ys") {
            gay_ys_front::compile(&src).map_err(|e| format!("{name}: {e}"))?
        } else {
            src
        };
        #[cfg(not(feature = "front"))]
        let clj = src;
        rt.load_named(&name, &clj).map_err(|e| e.to_string())?;
        Ok(rt.forms.to_string())
    }))
}

// JSON from the Worker's own shim (src/ys.js), which built it with JSON.stringify.
#[allow(clippy::disallowed_methods)]
fn parse(s: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(s).map_err(|e| format!("arguments: {e}"))
}

#[unsafe(no_mangle)]
pub extern "C" fn ys_call(name: *mut u8, name_len: usize, args: *mut u8, args_len: usize) -> u32 {
    let name = take(name, name_len);
    let args = take(args, args_len);
    answer(RT.with(|rt| {
        let mut rt = rt.borrow_mut();
        let rt = rt.as_mut().ok_or("nothing loaded")?;
        let args = match parse(&args)? {
            serde_json::Value::Array(a) => a.iter().map(value::from_json).collect::<Vec<_>>(),
            _ => return Err("arguments: not a JSON array".into()),
        };
        let out = rt.call(&name, &args).map_err(|e| e.to_string())?;
        Ok(value::to_json(&out).to_string())
    }))
}
