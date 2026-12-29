//! What every YS runtime in the page runs under (the game core's, game.rs): the
//! allocator, the memory and time limits; and the Code tool's requests
//! ([`code_request`]) and the lint's findings at load ([`load_findings`]).
//!
//! The counting allocator below is the whole module's, as on the desktop:
//! the memory limit counts what the renderer holds too.

use gay_core::game::{PACKAGES, PACKAGES_LINT};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Date, js_name = now)]
    fn date_now() -> f64;
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn performance_now() -> f64;
}

/// The profiler's clock: Date.now counts whole milliseconds, too coarse
/// for timing one function call.
fn fine_clock() -> f64 {
    performance_now()
}

/// The clock of the runtime's time limit (gay_ys_host::EVAL_LIMIT_MS and
/// CALL_LIMIT_MS): an endless loop stops with an error instead of freezing
/// the tab.
fn clock() -> f64 {
    date_now()
}

#[global_allocator]
static GLOBAL: Called = Called(gay_ys::mem::Counting(talc::wasm::new_wasm_dynamic_allocator()));

/// The page's allocator: talc, much faster than Rust's default wasm one
/// (dlmalloc), with a count of the wasm memory in use for the memory limit
/// (`gay_ys::mem`): a runaway allocation stops the game instead of crashing
/// the tab. Called, not inlined at every allocation: this has to be the outermost
/// layer, because since LLVM 23 (Rust 1.99) `__rust_dealloc` itself is inlined
/// with all that it inlines, which made the module 3.4 MB bigger.
struct Called(gay_ys::mem::Counting<talc::wasm::WasmDynamicTalc>);

// SAFETY: every call goes to the counted talc unchanged.
unsafe impl std::alloc::GlobalAlloc for Called {
    #[inline(never)]
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        unsafe { self.0.alloc(layout) }
    }
    #[inline(never)]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        unsafe { self.0.dealloc(ptr, layout) }
    }
    #[inline(never)]
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        unsafe { self.0.alloc_zeroed(layout) }
    }
    #[inline(never)]
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
        unsafe { self.0.realloc(ptr, layout, new_size) }
    }
}

/// The memory limit for game code on this page, in MB, as on the desktop:
/// every runtime of the page (the editor and its hosted games) shares the
/// one wasm memory, so the limit is the page's.
const MEMORY_LIMIT_MB: usize = gay_ys_host::MEMORY_LIMIT_MB;

/// What every YS runtime in the page runs under, the game core's among them
/// (`WebGame::open`): the clock of the time limit, without which an endless
/// loop never stops, the profiler's clock, and the memory limit.
pub(crate) fn page_limits() {
    gay_ys::eval::set_clock(clock);
    gay_ys::eval::set_profile_clock(fine_clock);
    if gay_ys::mem::limit().is_none() {
        set_memory_limit(0);
    }
}

/// Set the page's memory limit in MB (0: the default).
#[wasm_bindgen]
pub fn set_memory_limit(mb: u32) {
    // wasm32 memory tops out at 4 GB, and 4096 MB in bytes overflows usize.
    let mb = if mb == 0 { MEMORY_LIMIT_MB } else { (mb as usize).min(4095) };
    gay_ys::mem::set_limit(Some(mb << 20));
}

/// Bytes of the page's wasm memory the runtimes hold now.
#[wasm_bindgen]
pub fn memory_used() -> f64 {
    gay_ys::mem::live() as f64
}

/// The most the page's runtimes held since the last
/// [`memory_reset_peak`] (the profile report's `heap-peak-bytes`).
#[wasm_bindgen]
pub fn memory_peak() -> f64 {
    gay_ys::mem::peak() as f64
}

/// Start the peak again from now (the profiler turned on).
#[wasm_bindgen]
pub fn memory_reset_peak() {
    gay_ys::mem::reset_peak();
}

/// The page's memory limit in bytes.
#[wasm_bindgen]
pub fn memory_limit() -> f64 {
    gay_ys::mem::limit().map_or(0.0, |b| b as f64)
}

/// `{"ok": value}`, or `{"err": message, "kind": kind}` with the error's
/// kind ("compile", "runtime", "timeout", "stack-overflow", "out-of-memory",
/// or "host" for bad arguments from JS).
fn answer(r: Result<Value, Error>) -> String {
    match r {
        Ok(v) => json!({ "ok": v }).to_string(),
        Err(Error::Host(e)) => json!({ "err": e, "kind": "host" }).to_string(),
        Err(Error::Ys(e)) => {
            let kind = match e.kind() {
                gay_ys_host::ErrorKind::Compile => "compile",
                gay_ys_host::ErrorKind::Runtime => "runtime",
                gay_ys_host::ErrorKind::Timeout => "timeout",
                gay_ys_host::ErrorKind::StackOverflow => "stack-overflow",
                gay_ys_host::ErrorKind::OutOfMemory => "out-of-memory",
            };
            json!({ "err": e.to_string(), "kind": kind }).to_string()
        }
    }
}

/// What a call from JS can fail with.
#[derive(Debug, thiserror::Error)]
enum Error {
    /// JS passed something that isn't the JSON asked for.
    #[error("{0}")]
    Host(String),
    #[error(transparent)]
    Ys(#[from] gay_ys_host::Error),
}

/// The editor's Code tool: answer an `{"fs" "code" ...}` request (JSON)
/// for a game whose files are `files` (JSON {path: text}), with the
/// engine's prelude (crates/gay-ys-host/src/code.rs).
#[wasm_bindgen]
pub fn code_request(req: &str, files: &str, prelude: &str) -> String {
    gay_core::game::register_precompiled_prelude();
    // A rule function's time limit (crates/gay-ys-host/src/rulefns.rs) needs the clock.
    gay_ys::eval::set_clock(clock);
    answer((|| {
        let req: Value = serde_json::from_str(req).map_err(|e| Error::Host(format!("code: {e}")))?;
        let files: serde_json::Map<String, Value> =
            serde_json::from_str(files).map_err(|e| Error::Host(format!("code: {e}")))?;
        let mut disk: Vec<(String, String)> =
            files.into_iter().filter_map(|(p, t)| t.as_str().map(|t| (p, t.to_string()))).collect();
        // The game's lint.yaml (web/fs.js gameSources reads it) becomes the
        // lint's config, as crates/gay-core/src/files.rs `with_lint_config` does.
        let mut req = req;
        if let Some(i) = disk.iter().position(|(p, _)| p == gay_ys_host::code::LINT_FILE) {
            let (_, text) = disk.remove(i);
            if req.get("config").is_none() {
                req["config"] = crate::load::lint_config(&text);
            }
        }
        // The rule functions (lint/*.ys) and the plugins' lint.yaml and
        // lint/*.ys aren't game code: they go to the lint as crates/gay-core/src/files.rs
        // `with_lint_config` sends them.
        let (lint, code): (Vec<(String, String)>, Vec<(String, String)>) = disk.into_iter().partition(|(p, _)| {
            p.starts_with("lint/") || (p.starts_with("plugins/") && (p.ends_with("/lint.yaml") || p.contains("/lint/")))
        });
        // The plugins' manifests aren't code either; a `kind: wasm` one's
        // functions come in as stand-in files (crates/gay-core/src/game/ add_builtin_texts).
        let (manifests, code): (Vec<(String, String)>, Vec<(String, String)>) =
            code.into_iter().partition(|(p, _)| p.starts_with("plugins/") && p.ends_with(&format!("/{}", crate::plugin_manifest::FILE)));
        disk = code;
        let manifests: Vec<(String, String)> =
            manifests.into_iter().filter_map(|(p, t)| Some((p.strip_prefix("plugins/")?.split('/').next()?.to_string(), t))).collect();
        disk.extend(crate::plugin_manifest::wasm_stubs(&manifests));
        // The built-in plugins the game requires: their code, for the
        // names they define, as crates/gay-core/src/files.rs does with crates/gay-core/src/game/'s copy.
        // The game's own plugins, before the built-in ones join them.
        let own: Vec<String> = crate::plugin_manifest::names(disk.iter().map(|(p, _)| p.as_str()));
        let wanted = crate::plugin_manifest::add_builtin_texts(&mut disk, &manifests, PACKAGES);
        if req.get("plugin-prefixes").is_none() {
            let local: Vec<String> = own.into_iter().filter(|n| disk.iter().any(|(p, _)| p.starts_with(&format!("plugins/{n}/")))).collect();
            req["plugin-prefixes"] = Value::Object(crate::plugin_manifest::prefixes(&local, &manifests));
        }
        if req.get("lint-files").is_none() {
            req["lint-files"] = lint.iter().filter(|(p, _)| p.starts_with("lint/")).map(|(p, t)| serde_json::json!([p, t])).collect();
        }
        if req.get("packages").is_none() {
            let mut pk = serde_json::Map::new();
            for (p, t) in lint.iter().filter(|(p, _)| p.starts_with("plugins/")) {
                let rest = &p["plugins/".len()..];
                let Some((name, file)) = rest.split_once('/') else { continue };
                let e = pk.entry(name.to_string()).or_insert_with(|| serde_json::json!({"config": null, "files": []}));
                if file == gay_ys_host::code::LINT_FILE {
                    e["config"] = crate::load::lint_config(t);
                } else if let Some(a) = e["files"].as_array_mut() {
                    a.push(serde_json::json!([format!("{name}/{file}"), t]));
                }
            }
            // And their lint rules, which the desktop reads from packages/.
            // A plugins/<name>/ of the game's own hides the built-in one, even
            // one with only lint files in it (crates/gay-core/src/packs.rs `all`).
            for (name, config, files) in crate::plugin_manifest::builtin_lint(&wanted, PACKAGES_LINT) {
                pk.entry(name).or_insert_with(|| serde_json::json!({"config": config.map(crate::load::lint_config), "files": files}));
            }
            req["packages"] = Value::Object(pk);
        }
        // The order the game loads its plugins in (crates/gay-core/src/game/ `sources`).
        let main = disk.iter().find(|(p, _)| p == "main.ys").map(|(_, t)| t.clone()).unwrap_or_default();
        if req.get("plugin-order").is_none() && !crate::plugin_manifest::by_file_name(&main) {
            let mut all = manifests.clone();
            all.extend(PACKAGES.iter().filter(|(p, f, _)| *f == crate::plugin_manifest::FILE && wanted.iter().any(|w| w == p)).map(|(p, _, t)| (p.to_string(), t.to_string())));
            let names = crate::plugin_manifest::names(disk.iter().map(|(p, _)| p.as_str()));
            if let Ok(order) = crate::plugin_manifest::plugin_order(&names, &crate::plugin_manifest::deps_of(&all)) {
                req["plugin-order"] = order.into();
            }
        }
        gay_ys_host::code::answer(&req, &disk, prelude).map_err(|e| Error::Host(e.to_string()))
    })())
}

/// What the lint says when the game with these `files` (as [`code_request`]'s) loads, as `gay
/// run` prints it (crates/gay-core/src/files.rs `load_findings`): a JSON list of lines.
#[wasm_bindgen(js_name = loadFindings)]
pub fn load_findings(files: &str, prelude: &str) -> String {
    let own: serde_json::Map<String, Value> = serde_json::from_str(files).unwrap_or_default();
    let code = |p: &&String| {
        let at: Vec<&str> = p.split('/').collect();
        p.ends_with(".ys") && matches!(at[..], ["main.ys"] | ["src", _] | ["plugins", _, _])
    };
    let only: Vec<&String> = own.keys().filter(code).collect();
    let said: Value = serde_json::from_str(&code_request(&json!({"op": "lint", "only": only}).to_string(), files, prelude)).unwrap_or_default();
    json!(gay_ys_host::rules::load_lines(&said["ok"])).to_string()
}

/// `ysc <version>`.
#[wasm_bindgen]
pub fn version() -> String {
    gay_ys_host::version()
}
