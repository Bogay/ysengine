//! The browser's YS runtime: one [`YsInstance`] per game (the editor and
//! every game it hosts get their own). It answers `{"ok": value}` or
//! `{"err": message}` (plus the error's `kind`), as JSON text, which
//! web/ysc.js turns into `{data}` or `{error}`.
//!
//! The counting allocator below is the whole module's, as on the desktop:
//! the memory limit counts what the renderer holds too.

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

/// The prelude modules (crates/gay-core/prelude/*.ys) this module was built with, in
/// load order, as JSON text: `[["00-core.ys", lines], ...]`. The page loads
/// them joined into one program; a profile place `prelude:LINE` names its
/// module with this (crate::profiling's preludePlace) when the lines add up.
#[wasm_bindgen]
pub fn prelude_modules() -> String {
    serde_json::to_string(PRELUDE_MODULES).unwrap()
}

/// The prelude modules and their lines, in load order.
pub(crate) const PRELUDE_MODULES: &[(&str, usize)] = include!(concat!(env!("OUT_DIR"), "/prelude_modules.rs"));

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

#[wasm_bindgen]
pub struct YsInstance {
    inner: gay_ys_host::Instance,
    /// The view of the last `call_view`, packed (crates/gay-render/src/packed.rs).
    view: Vec<u8>,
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

/// The prelude as build/precompile.rs compiled it: web/engine.js's prelude
/// load and the Code tool's lint skip compiling it (a prelude.ys that isn't
/// the one this module was built with compiles as before).
fn register_precompiled_prelude() {
    static LOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/prelude_load.pre"));
    static LINT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/prelude_lint.pre"));
    gay_ys_host::gay_ys_front::precompiled::register(LOAD);
    gay_ys_host::gay_ys_front::precompiled::register(LINT);
}

#[wasm_bindgen]
impl YsInstance {
    #[wasm_bindgen(constructor)]
    pub fn new() -> YsInstance {
        register_precompiled_prelude();
        page_limits();
        let mut inner = gay_ys_host::Instance::new();
        crate::yaml_fns::install(&mut inner);
        crate::text_fns::install(&mut inner);
        YsInstance {
            inner,
            view: Vec::new(),
        }
    }

    /// How long one call (a tick, an init) may run, in ms, before it stops
    /// with a "timeout" error; at most gay_ys_host::CALL_LIMIT_MS (a hosted
    /// game's `time-limit`, web/host.js).
    pub fn set_call_limit(&mut self, ms: f64) {
        self.inner.set_call_limit(ms);
    }

    /// Load plugin `plugin`'s WebAssembly module (`kind: wasm`, #489) with
    /// its functions (`[{"export", "name", "args", "doc"}]`, rules.rs
    /// `wasmPlugins`); again for a hot reload.
    pub fn load_wasm(&mut self, plugin: &str, wasm: &[u8], functions_json: &str) -> String {
        let fns: Vec<gay_ys_host::WasmFunction> = serde_json::from_str::<Vec<Value>>(functions_json)
            .unwrap_or_default()
            .iter()
            .map(|f| {
                let s = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                gay_ys_host::WasmFunction { export: s("export"), name: s("name"), args: s("args"), doc: s("doc") }
            })
            .collect();
        answer(self.inner.load_wasm(plugin, wasm, &fns).map(|()| Value::Null).map_err(Error::Host))
    }

    /// Drop the `kind: wasm` plugins not named in `names_json` (a list).
    pub fn keep_wasm(&mut self, names_json: &str) -> String {
        let names: Vec<String> = serde_json::from_str(names_json).unwrap_or_default();
        self.inner.keep_wasm(&names);
        answer(Ok(Value::Null))
    }

    /// Compile and run YS source.
    pub fn eval(&mut self, src: &str) -> String {
        answer(self.inner.eval(src).map_err(Error::from))
    }

    /// Compile and run a single named YS file.
    pub fn eval_file(&mut self, file: &str, src: &str) -> String {
        answer(self.inner.eval_file(file, src).map_err(Error::from))
    }

    /// Inspect top-level definitions, macros, and `init` shape in a YS file.
    pub fn inspect_defs(&self, src: &str) -> String {
        answer(gay_ys_host::inspect_defs(src).map_err(Error::from).map(|info| {
            let defs: Vec<String> = info.defs.into_iter().collect();
            let init_shape = info.init_shape.map(|s| match s {
                gay_ys_host::InitShape::MapKeys(keys) => {
                    json!({ "keys": keys.into_iter().collect::<Vec<_>>() })
                }
                gay_ys_host::InitShape::Body(b) => json!({ "body": b }),
            });
            json!({
                "defs": defs,
                "macros": info.macros,
                "initShape": init_shape,
            })
        }))
    }

    /// Find bound globals referencing any var in `names_json`.
    pub fn find_var_references(&self, names_json: &str) -> String {
        answer(match serde_json::from_str::<Vec<String>>(names_json) {
            Ok(names) => {
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                let found: Vec<[String; 2]> = self
                    .inner
                    .find_var_references(&refs)
                    .into_iter()
                    .map(|(caller, target)| [caller, target])
                    .collect();
                Ok(json!(found))
            }
            Err(e) => Err(Error::Host(format!("bad names: {e}"))),
        })
    }

    /// Unbind the named vars in `main`.
    pub fn unbind_vars(&mut self, names_json: &str) -> String {
        answer(match serde_json::from_str::<Vec<String>>(names_json) {
            Ok(names) => {
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                self.inner.unbind_vars(&refs);
                Ok(Value::Null)
            }
            Err(e) => Err(Error::Host(format!("bad names: {e}"))),
        })
    }

    /// Call a global function; `args` is a JSON array.
    pub fn call(&mut self, name: &str, args: &str) -> String {
        answer(match serde_json::from_str::<Vec<Value>>(args) {
            Ok(a) => self.inner.call(name, &a).map_err(Error::from),
            Err(e) => Err(Error::Host(format!("bad arguments: {e}"))),
        })
    }

    /// `call` for a driver step that answers `{view, fx, ...}`: the answer
    /// leaves out `view`, which `take_view` hands over packed
    /// (crates/gay-render/src/packed.rs), so the renderer reads it without JSON in between.
    pub fn call_view(&mut self, name: &str, args: &str) -> String {
        self.view.clear();
        let r = match serde_json::from_str::<Vec<Value>>(args) {
            Ok(a) => {
                let a: Vec<_> = a.iter().map(gay_ys::value::from_json).collect();
                self.inner.call_values(name, &a).map_err(Error::from)
            }
            Err(e) => Err(Error::Host(format!("bad arguments: {e}"))),
        };
        answer(r.map(|v| {
            let gay_ys::value::Value::Map(m) = &v else {
                gay_ys_host::pack::pack(&gay_ys::value::Value::Nil, &mut self.view);
                return gay_ys::value::to_json(&v);
            };
            let is_view = |k: &gay_ys::value::Value| matches!(k, gay_ys::value::Value::Str(s) if &**s == "view");
            let view = m.iter().find(|(k, _)| is_view(k)).map(|(_, v)| v);
            gay_ys_host::pack::pack(view.unwrap_or(&gay_ys::value::Value::Nil), &mut self.view);
            let rest: gay_ys::map::Map = m.iter().filter(|(k, _)| !is_view(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
            gay_ys::value::to_json(&gay_ys::value::Value::map(rest))
        }))
    }

    /// The view of the last `call_view`, packed.
    pub fn take_view(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.view)
    }

    /// What say/out/println wrote since the last call, one line each.
    pub fn take_log(&mut self) -> Vec<String> {
        self.inner.take_log()
    }

    /// Turn the profiler on (from zero) or off.
    pub fn profile(&mut self, on: bool) {
        self.inner.profile(on);
    }

    /// The profile rows counted since it was turned on or last taken, as
    /// JSON text (see gay_ys_host::Instance::profile_take).
    pub fn profile_take(&mut self) -> String {
        self.inner.profile_take().to_string()
    }

    /// The rows, the call tree and the timeline as JSON text (see
    /// gay_ys_host::Instance::profile_take_all).
    pub fn profile_take_all(&mut self) -> String {
        self.inner.profile_take_all().to_string()
    }

    /// While the profiler is on, record each call on a timeline too (the
    /// last `cap` calls; 0 stops). False when the profiler is off.
    pub fn profile_trace(&mut self, cap: u32) -> bool {
        self.inner.profile_trace(cap as usize)
    }

    /// Mark a span (a tick) on the profiler's timeline, from `start` (the
    /// page's performance.now(), the profiler's clock) to now. Nothing
    /// unless it records a timeline.
    pub fn profile_span(&mut self, name: &str, start: f64) {
        self.inner.profile_span(name, start);
    }

    /// Approximate bytes the game's state retains (one walk, no JSON), for
    /// the memory profiler's samples (crates/gay-core/src/memprof.rs on the desktop).
    pub fn state_bytes(&self) -> f64 {
        self.inner.global_retained_bytes("engine-current") as f64
    }

    /// The state's size, counts and `top` largest parts as JSON text
    /// (gay_ys_host::Instance::state_memory).
    /// `top` and `depth` default to the profile report's (20 parts, 8 deep).
    pub fn state_memory(&self, top: Option<u32>, depth: Option<u32>) -> String {
        let top = top.map_or(gay_ys_host::memory::LARGEST, |t| t as usize);
        let depth = depth.map_or(gay_ys_host::memory::DEPTH, |d| d as usize);
        self.inner.state_memory(top, depth).to_string()
    }

    /// Turn the debugger on, change it or turn it off; answers its state as
    /// JSON text (gay_ys_host::Instance::debug).
    pub fn debug(&mut self, cfg: &str) -> String {
        match serde_json::from_str::<Value>(cfg) {
            Ok(c) => self.inner.debug(&c).to_string(),
            Err(e) => json!({"on": false, "paused": false, "problem": format!("bad debug settings: {e}")}).to_string(),
        }
    }

    /// Is the game paused in the debugger?
    pub fn debug_paused(&self) -> bool {
        self.inner.debug_paused()
    }

    pub fn debug_state(&self) -> String {
        self.inner.debug_state().to_string()
    }

    pub fn debug_step(&mut self, how: &str) -> String {
        self.inner.debug_step(how).to_string()
    }

    /// A local at the current stop down `path` (JSON), as JSON text ("null"
    /// when there is none).
    pub fn debug_value(&self, name: &str, path: &str) -> String {
        let path = serde_json::from_str(path).unwrap_or(Value::Null);
        self.inner.debug_value(name, &path).unwrap_or(Value::Null).to_string()
    }
}

impl Default for YsInstance {
    fn default() -> Self {
        Self::new()
    }
}

/// The built-in plugins' `.ys` files and `plugin.yaml` (build/prelude.rs),
/// as crates/gay-core/src/game/ has them.
const PACKAGES: &[(&str, &str, &str)] = include!(concat!(env!("OUT_DIR"), "/packages.rs"));
/// Their lint.yaml and lint/*.ys files.
const PACKAGES_LINT: &[(&str, &str, &str)] = include!(concat!(env!("OUT_DIR"), "/packages_lint.rs"));

/// The editor's Code tool: answer an `{"fs" "code" ...}` request (JSON)
/// for a game whose files are `files` (JSON {path: text}), with the
/// engine's prelude (crates/gay-ys-host/src/code.rs).
#[wasm_bindgen]
pub fn code_request(req: &str, files: &str, prelude: &str) -> String {
    register_precompiled_prelude();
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
