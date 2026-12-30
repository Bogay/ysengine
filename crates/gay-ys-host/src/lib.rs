//! YS source in, JSON out, on ysc: what the engine asks of a YS runtime.
//!
//! The Rust YS front end (`gay-ys-front`) compiles the YS to Clojure and ysc
//! runs it. The desktop engine (crates/gay-core/src/ysc_backend.rs) and the browser
//! (web/engine) both go through [`Instance`], so they compile, run and report
//! errors alike.

pub mod code;
pub mod custom;
pub mod debug;
pub mod effects;
pub mod format;
pub mod frames;
pub mod memory;
pub mod overlay;
pub mod pack;
pub mod perf;
pub mod plugin_seed;
pub mod plugins;
#[cfg(not(target_arch = "wasm32"))]
pub mod probe;
pub mod profile;
pub mod record;
pub mod rulefns;
pub mod rules;
pub mod style;
pub mod traps;
pub mod ui_ids;

use serde_json::Value as Json;
use std::collections::{BTreeSet, HashMap, HashSet};
pub use gay_ys;
/// The front end, for a host that registers sources compiled ahead of time
/// (`gay_ys_front::precompiled`).
pub use gay_ys_front;
use gay_ys::value::{from_json, to_json};

/// One runtime instance: its own names, kept between calls (as libys keeps
/// definitions between calls).
pub struct Instance {
    rt: gay_ys::Runtime,
    /// Where the functions of the last program that defined any are
    /// (name -> 1-based line in that program). The engine loads a game once
    /// and then runs small programs or calls each tick, so an error raised
    /// in `update` during a tick still names the line of `update`.
    defs: HashMap<String, usize>,
    game_src: Option<String>,
    tick_src: Option<String>,
    file_srcs: HashMap<String, String>,
    /// The debugger's session, while it is on (see [`debug`]).
    debug: Option<debug::Session>,
    /// How long one call (a tick) may run: [`CALL_LIMIT_MS`] unless the
    /// engine lowered it (a hosted game's `time-limit`).
    call_limit_ms: f64,
    /// The `kind: wasm` plugins loaded here, by name: their slots in
    /// gay-guest's table, which a hot reload loads the new module into.
    wasm: HashMap<String, usize>,
}

/// Check calls on this thread, as `gay test` does: every `kind: wasm` plugin call runs twice,
/// and a different second answer is an error (a plugin function that keeps state between calls
/// fails the game's tests instead of desyncing rollback later); every `defkernel` call runs as
/// its plain function too, and must give the same. Gives what it was.
pub fn check_calls(on: bool) -> bool {
    #[cfg(feature = "wasm")]
    gay_guest::check_twice(on);
    gay_ys::kernel::check_calls(on)
}

/// What runs a `kind: wasm` plugin's functions, for [`Instance::load_guest`].
#[cfg(feature = "wasm")]
pub use gay_guest::Guest;

/// The module `wasm` of plugin `plugin` on wasmi, its exports in the order of `functions`.
#[cfg(feature = "wasm")]
pub fn wasmi_guest(plugin: &str, wasm: &[u8], functions: &[&str]) -> Result<std::rc::Rc<dyn Guest>, String> {
    thread_local! {
        static ENGINE: gay_wasm::Engine = gay_wasm::engine();
    }
    ENGINE.with(|e| gay_wasm::load(e, plugin, wasm, functions)).map(|g| std::rc::Rc::new(g) as std::rc::Rc<dyn Guest>)
}

/// One function of a `kind: wasm` plugin, for [`Instance::load_wasm`].
#[derive(Clone, Debug, Default)]
pub struct WasmFunction {
    /// Its name in the module (`grid_near`).
    pub export: String,
    /// The name YS calls it by (`noise/grid-near`).
    pub name: String,
    /// Its arguments as the editor shows them, and what it does.
    pub args: String,
    pub doc: String,
}

impl Default for Instance {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.keep_wasm(&[]);
    }
}

/// How long one eval (a load, a hot reload, the Code tool) may run, and one
/// call (a tick), before the runtime stops it as an endless loop. Without
/// this a loop would freeze the engine, or in the browser the whole tab.
pub const EVAL_LIMIT_MS: f64 = 20_000.0;
pub const CALL_LIMIT_MS: f64 = 5_000.0;

/// The default memory limit for game code, in MB (a game's `config` can set
/// its own as `memory-limit`): past it a load or call stops with an
/// `OutOfMemory` error instead of the operating system killing the process
/// (or the browser the tab). See `gay_ys::mem`. The engine sets it; without a
/// counting allocator (`gay_ys::mem::Counting`) there is none.
pub const MEMORY_LIMIT_MB: usize = 1024;

pub use gay_ys::ErrorKind;

/// Why YS source didn't compile or run. Its text (`Display`) is the
/// engine's error message: `file:line:col: message`, the source line with a
/// caret, and the call stack. The variants keep the structured error behind
/// it, for callers that act on the kind or place rather than the text.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The front end (gay-ys-front) rejected the YS: YAML that is not well
    /// formed, or YAML that is not valid YS. Nothing ran.
    #[error("{text}")]
    Front {
        error: gay_ys_front::Error,
        /// The file the error names ("ys" for a game's main program).
        file: String,
        text: String,
    },
    /// ysc rejected or stopped the code (see [`ErrorKind`]).
    #[error("{text}")]
    Ysc { error: gay_ys::Error, text: String },
}

impl Error {
    /// What kind of error it is; a front-end error is a compile error.
    pub fn kind(&self) -> ErrorKind {
        match self {
            Error::Front { .. } => ErrorKind::Compile,
            Error::Ysc { error, .. } => error.kind,
        }
    }

    /// Where it is, as 1-based `(file, line, column)` (column 0 when only the
    /// line is known), if known: the innermost call site of a ysc error. The
    /// column counts characters (not bytes or UTF-16 units), as go-yaml does.
    pub fn place(&self) -> Option<(&str, u32, u32)> {
        match self {
            Error::Front { error, file, .. } => error.mark.map(|m| (file.as_str(), m.line + 1, m.column + 1)),
            Error::Ysc { error, .. } => error.at.first().filter(|l| l.line > 0).map(|l| (l.file.as_str(), l.line, l.col)),
        }
    }

    /// The message alone, without place, source line or call stack.
    pub fn message(&self) -> &str {
        match self {
            Error::Front { error, .. } => &error.message,
            Error::Ysc { error, .. } => &error.message,
        }
    }
}

impl Instance {
    pub fn new() -> Instance {
        let mut rt = gay_ys::Runtime::new();
        plugins::install(&mut rt);
        Instance {
            rt,
            defs: HashMap::new(),
            game_src: None,
            tick_src: None,
            file_srcs: HashMap::new(),
            debug: None,
            call_limit_ms: CALL_LIMIT_MS,
            wasm: HashMap::new(),
        }
    }

    /// Load the WebAssembly module `wasm` of plugin `plugin` (`kind: wasm`,
    /// #489) and define its `functions` here. Loading the same plugin again
    /// (a hot reload) puts the new module in the old one's place, so the
    /// functions a game holds call the new code.
    #[cfg(feature = "wasm")]
    pub fn load_wasm(&mut self, plugin: &str, wasm: &[u8], functions: &[WasmFunction]) -> Result<(), String> {
        let exports: Vec<&str> = functions.iter().map(|f| f.export.as_str()).collect();
        self.load_guest(plugin, functions, || wasmi_guest(plugin, wasm, &exports))
    }

    /// [`Instance::load_wasm`] with a module some other runtime runs:
    /// `make` gives it, its exports in the order of `functions`.
    #[cfg(feature = "wasm")]
    pub fn load_guest(&mut self, plugin: &str, functions: &[WasmFunction], make: impl FnOnce() -> Result<std::rc::Rc<dyn Guest>, String>) -> Result<(), String> {
        let old = self.wasm.get(plugin).copied();
        // A name the prelude, a native plugin or another plugin has: the
        // other one would be called, or this one would hide it.
        if old.is_none()
            && let Some(f) = functions.iter().find(|f| self.rt.get(&f.name).is_some())
        {
            return Err(format!(
                "its function {} has the name of a function the game already has (from the prelude or another plugin): \
                 rename the plugin's folder",
                f.name
            ));
        }
        let guest = make()?;
        let names: Vec<gay_guest::Export> =
            functions.iter().map(|f| gay_guest::Export { name: f.name.clone(), args: f.args.clone(), doc: f.doc.clone() }).collect();
        let slot = gay_guest::install(&mut self.rt, &names, guest, old);
        self.wasm.insert(plugin.to_string(), slot);
        Ok(())
    }

    /// Without the `wasm` feature: an error saying so.
    #[cfg(not(feature = "wasm"))]
    pub fn load_wasm(&mut self, plugin: &str, _wasm: &[u8], _functions: &[WasmFunction]) -> Result<(), String> {
        Err(format!("plugin {plugin} is kind: wasm, but this build of GAY Engine has no WebAssembly plugins (feature `wasm`)"))
    }

    /// Unload the `kind: wasm` plugins loaded here that aren't in `keep`
    /// (the game no longer has them): their functions answer an error.
    pub fn keep_wasm(&mut self, keep: &[String]) {
        self.wasm.retain(|name, _slot| {
            let kept = keep.contains(name);
            #[cfg(feature = "wasm")]
            if !kept {
                gay_guest::unload(*_slot);
            }
            kept
        });
    }

    /// Define a native function under its full name (`ys.v0.yaml/load`),
    /// for the host's own functions that need code this crate doesn't have.
    pub fn define_native(&mut self, name: &'static str, f: gay_ys::eval::NativeFn, min_args: u8) {
        let v = gay_ys::value::Value::Fn(std::rc::Rc::new(gay_ys::eval::Function::Native(name, f, min_args)));
        self.rt.define(name, v);
    }

    /// Define a value under its full name (`clojure.core/app-content`), for
    /// data the host gives the program before it loads.
    pub fn define(&mut self, name: &str, v: gay_ys::value::Value) {
        self.rt.define(name, v);
    }


    /// The time one call (a tick, an init) may run before it stops as an
    /// endless loop; at most [`CALL_LIMIT_MS`].
    pub fn set_call_limit(&mut self, ms: f64) {
        self.call_limit_ms = ms.clamp(1.0, CALL_LIMIT_MS);
    }

    pub fn call_limit(&self) -> f64 {
        self.call_limit_ms
    }

    /// Compile a YS program and run it; its value as JSON.
    pub fn eval(&mut self, src: &str) -> Result<Json, Error> {
        self.eval_within(src, EVAL_LIMIT_MS)
    }

    /// `eval` with a time limit of `ms` (the desktop runs ticks as evals:
    /// they get `CALL_LIMIT_MS`, as `call` does in the browser).
    pub fn eval_within(&mut self, src: &str, ms: f64) -> Result<Json, Error> {
        self.eval_value_within(src, ms).map(|v| to_json(&v))
    }

    /// `eval_within` giving the ysc value itself, without JSON.
    pub fn eval_value_within(&mut self, src: &str, ms: f64) -> Result<gay_ys::value::Value, Error> {
        self.eval_value_owned(src, &[], false, ms)
    }

    /// `eval` of a game's code, its plugins' files and its own in one
    /// program: `owners` says from which line on the code is which plugin's
    /// (`gay_ys::private`), so each plugin's `defn-` names are its own.
    /// With `whole` this is all of the game: once it compiles, what was
    /// private before is forgotten.
    pub fn eval_owned(&mut self, src: &str, owners: &gay_ys::private::Owners, whole: bool) -> Result<Json, Error> {
        self.eval_value_owned(src, owners, whole, EVAL_LIMIT_MS).map(|v| to_json(&v))
    }

    fn eval_value_owned(&mut self, src: &str, owners: &gay_ys::private::Owners, whole: bool, ms: f64) -> Result<gay_ys::value::Value, Error> {
        let defs = defn_lines(src);
        let has_fns = defs.values().any(|d| d.function) || self.game_src.is_none();
        let file_key = if has_fns { "ys" } else { "ys-eval" };
        #[allow(unused_mut, reason = "the browser's wasm has no probes, so changes neither")]
        let (mut clj, mut spans) = compile_spanned(src, file_key)?;
        #[cfg(not(target_arch = "wasm32"))]
        if has_fns && probe::apply(&mut clj, &mut spans) {
            self.define_native(probe::REACHED_FN.0, probe::REACHED_FN.1, 1);
        }
        if has_fns {
            self.defs = defs.into_iter().map(|(k, d)| (k, d.line)).collect();
            self.game_src = Some(src.to_string());
        } else {
            self.tick_src = Some(src.to_string());
        }
        if whole {
            self.rt.retire_private();
        }
        let r = gay_ys::eval::with_time_limit(ms, || {
            let v = self.rt.load_owned(file_key, &clj, &spans, owners)?;
            if whole {
                self.rt.check_kernels()?;
            }
            Ok(v)
        });
        self.debug_after_call();
        if has_fns {
            self.debug_reloaded();
        }
        r.map_err(|e| self.ysc_error(e))
    }

    /// Compile every `defkernel` of the program, so that one that can't be a kernel is a mistake
    /// of the load, not of its first call. [`Instance::eval_owned`] does it for a whole game.
    pub fn check_kernels(&mut self) -> Result<(), Error> {
        gay_ys::eval::with_time_limit(EVAL_LIMIT_MS, || self.rt.check_kernels()).map_err(|e| self.ysc_error(e))
    }

    /// Call a global function with ysc values directly, without JSON conversion.
    pub fn call_values(&mut self, name: &str, args: &[gay_ys::value::Value]) -> Result<gay_ys::value::Value, Error> {
        let r = gay_ys::eval::with_time_limit(self.call_limit_ms, || self.rt.call(name, args));
        self.debug_after_call();
        match r {
            Ok(v) => Ok(v),
            Err(e) => Err(self.ysc_error(e)),
        }
    }

    /// A global's value, if it is defined (nil for a name declared but
    /// never given a value).
    pub fn get(&self, name: &str) -> Option<gay_ys::value::Value> {
        self.rt.get(name)
    }

    /// Call a global function with JSON arguments, without compiling any YS.
    pub fn call(&mut self, name: &str, args: &[Json]) -> Result<Json, Error> {
        let args: Vec<_> = args.iter().map(from_json).collect();
        self.call_values(name, &args).map(|v| to_json(&v))
    }

    /// Compile and run a single named YS file in the existing runtime, keeping
    /// its source for per-file error snippets.
    pub fn eval_file(&mut self, file: &str, src: &str) -> Result<Json, Error> {
        self.eval_file_within(file, src, EVAL_LIMIT_MS)
    }

    /// `eval_file` with a time limit of `ms`.
    pub fn eval_file_within(&mut self, file: &str, src: &str, ms: f64) -> Result<Json, Error> {
        self.eval_file_value_within(file, src, ms).map(|v| to_json(&v))
    }

    /// `eval_file` with a time limit of `ms`, giving the file's last value
    /// as a ysc value (a closure in it stays callable).
    pub fn eval_file_value_within(&mut self, file: &str, src: &str, ms: f64) -> Result<gay_ys::value::Value, Error> {
        self.eval_file_value_owned(file, src, "", ms)
    }

    /// Before `plugin`'s `files` load one by one ([`Instance::eval_plugin_file`]): note
    /// the names they define with `defn-`, so a file sees those of a later one too.
    pub fn note_private(&mut self, plugin: &str, files: &[&str]) {
        self.rt.note_private(plugin, &code::private_names(files));
    }

    /// `eval_file` of a file of `plugin`, which sees that plugin's `defn-`
    /// names and adds its own to them.
    pub fn eval_plugin_file(&mut self, plugin: &str, file: &str, src: &str, ms: f64) -> Result<Json, Error> {
        self.eval_file_value_owned(file, src, plugin, ms).map(|v| to_json(&v))
    }

    fn eval_file_value_owned(&mut self, file: &str, src: &str, plugin: &str, ms: f64) -> Result<gay_ys::value::Value, Error> {
        let (clj, spans) = compile_spanned(src, file)?;
        let owners = if plugin.is_empty() { vec![] } else { vec![(0, plugin.to_string())] };
        self.file_srcs.insert(file.to_string(), src.to_string());
        let r = gay_ys::eval::with_time_limit(ms, || self.rt.load_owned(file, &clj, &spans, &owners));
        self.debug_after_call();
        self.debug_reloaded();
        r.map_err(|e| self.ysc_error(e))
    }

    /// Find bound globals in `main` (outside `names`) that reference any var in `names`.
    pub fn find_var_references(&self, names: &[&str]) -> Vec<(String, String)> {
        self.rt.find_var_references(names)
    }

    /// Unbind the named vars in `main`.
    pub fn unbind_vars(&mut self, names: &[&str]) {
        self.rt.unbind_vars(names);
    }

    /// What `say`, `out` and `println` wrote since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        self.rt.take_log()
    }

    /// Turn the profiler on (from zero) or off. See [`gay_ys::profile`].
    pub fn profile(&mut self, on: bool) {
        self.rt.profile(on);
    }

    /// What the profiler counted since it was turned on or last taken, most
    /// self time first, as JSON rows: `{"name", "file", "line", "calls",
    /// "total-ms", "self-ms"}`. Empty when it is off.
    ///
    /// A named function's line is the line of its `defn` (the compiled
    /// form's own position is the first line of its body).
    pub fn profile_take(&mut self) -> Json {
        let mut all = self.profile_take_all();
        all["functions"].take()
    }

    /// Everything the profiler counted since it was turned on or last
    /// taken (see [`gay_ys::Runtime::profile_take_all`]), as JSON:
    /// `{"functions": rows as profile_take, "stacks": [{"parent", "name",
    /// "file", "line", "calls", "total-ms", "self-ms"}], "calls": [[node,
    /// start-ms, dur-ms]], "spans": [[name, start-ms, dur-ms]], "dropped"}`.
    /// `parent` and `node` are indexes into `stacks` (parents first).
    pub fn profile_take_all(&mut self) -> Json {
        use serde_json::json;
        let p = self.rt.profile_take_all();
        let mut lines: HashMap<String, HashMap<String, Def>> = HashMap::new();
        let mut line_of = |name: &str, file: &str, line: u32| -> u32 {
            let src = match file {
                "ys" => self.game_src.as_deref(),
                "ys-eval" => self.tick_src.as_deref(),
                other => self.file_srcs.get(other).map(String::as_str),
            };
            let defs = lines
                .entry(file.to_string())
                .or_insert_with(|| src.map(defn_lines).unwrap_or_default());
            match defs.get(name) {
                Some(d) if d.function => d.line as u32,
                _ => line,
            }
        };
        let kernels: HashMap<String, f64> =
            self.rt.kernel_reports().into_iter().map(|k| (k.name, k.fell_back as f64 / k.calls.max(1) as f64)).collect();
        let functions: Vec<Json> = p
            .rows
            .iter()
            .map(|r| {
                let mut row = json!({
                    "name": r.name, "file": r.file, "line": line_of(&r.name, &r.file, r.line), "calls": r.calls,
                    "total-ms": r.total_ms, "self-ms": r.self_ms,
                });
                if let Some(plain) = kernels.get(&*r.name) {
                    row["kernel-plain"] = json!(plain);
                }
                row
            })
            .collect();
        let stacks: Vec<Json> = p
            .stacks
            .iter()
            .map(|n| {
                json!({
                    "parent": n.parent, "name": n.name, "file": n.file, "line": line_of(&n.name, &n.file, n.line),
                    "calls": n.calls, "total-ms": n.total_ms, "self-ms": n.self_ms,
                })
            })
            .collect();
        let calls: Vec<Json> = p
            .calls
            .iter()
            .map(|c| json!([c.node, c.start_ms, c.dur_ms]))
            .collect();
        let spans: Vec<Json> = p
            .spans
            .iter()
            .map(|s| json!([s.name, s.start_ms, s.dur_ms]))
            .collect();
        json!({"functions": functions, "stacks": stacks, "calls": calls, "spans": spans, "dropped": p.dropped})
    }

    /// While the profiler is on, record each call on a timeline too,
    /// keeping the last `cap` (0 stops). False when the profiler is off.
    pub fn profile_trace(&mut self, cap: usize) -> bool {
        self.rt.profile_trace(cap)
    }

    pub fn profile_tracing(&self) -> bool {
        self.rt.profile_tracing()
    }

    /// The profiler's clock in ms, for [`Instance::profile_span`].
    pub fn profile_now(&self) -> f64 {
        self.rt.profile_now()
    }

    /// Mark a span (a tick) on the timeline, from `start` to now.
    pub fn profile_span(&mut self, name: impl Into<String>, start: f64) {
        self.rt.profile_span(name, start);
    }

    /// Approximate heap bytes retained by a global var (or its dereferenced atom).
    pub fn global_retained_bytes(&self, name: &str) -> usize {
        self.rt.global_retained_bytes(name)
    }

    /// Counts and largest parts of what a global var holds (see
    /// `gay_ys::Runtime::global_census`).
    pub fn global_census(&self, name: &str, top: usize, depth: usize) -> Option<gay_ys::census::Census> {
        self.rt.global_census(name, top, depth)
    }

    /// The state (`engine-current`) for the profile report's `memory`
    /// section: `{"state-bytes", "state-values", "largest"}` with the `top`
    /// largest parts at most `depth` levels down ([`memory::census_json`]).
    pub fn state_memory(&self, top: usize, depth: usize) -> Json {
        let c = self.rt.global_census("engine-current", top, depth).unwrap_or_default();
        let (counts, largest) = memory::census_json(&c, c.bytes);
        serde_json::json!({"state-bytes": c.bytes, "state-values": counts, "largest": largest})
    }

    /// Approximate heap bytes of one entry of a global map, alone or on top of
    /// an earlier entry (see `gay_ys::Runtime::global_entry_bytes`).
    pub fn global_entry_bytes(&self, name: &str, key: &gay_ys::value::Value, prev: Option<&gay_ys::value::Value>) -> usize {
        self.rt.global_entry_bytes(name, key, prev)
    }

    fn ysc_error(&self, e: gay_ys::Error) -> Error {
        let text = if let Some(loc) = e.at.first().filter(|l| l.line > 0) {
            let src = match loc.file.as_str() {
                "ys" => self.game_src.as_deref(),
                "ys-eval" => self.tick_src.as_deref(),
                other => self.file_srcs.get(other).map(String::as_str),
            };
            format_error(&loc.file, loc.line, loc.col, &e.message, src, &e.at, e.more)
        } else {
            format_error("", 0, 0, &e.message, None, &e.at, e.more)
        };
        Error::Ysc { error: e, text }
    }
}

/// The runtime's name and version: `ysc <crate version>` (compiled-code
/// keys, the online version gate).
pub fn version() -> String {
    format!("ysc {}", gay_ys::VERSION)
}

/// What a front-end error says to a game author: the scanner's `": "` error
/// and Glojure's AssocEx error (several bare expressions at the top level) get
/// their likely cause, and with `own_place` the place go-yaml writes into
/// its message (a line of the joined source) is dropped, since the error
/// carries the author's own file and line.
pub fn front_message(message: &str, own_place: bool) -> String {
    let mut m = message.to_string();
    if own_place
        && let Some(i) = m.find(" at L")
    {
        let tail = &m[i + 5..];
        let end = tail.find(": ").unwrap_or(tail.len());
        let place = &tail[..end];
        let digits_dots = |c: char| c.is_ascii_digit() || matches!(c, 'L' | 'C' | '.' | '-');
        if !place.is_empty() && place.chars().all(digits_dots) {
            m.replace_range(i..i + 5 + end, "");
        }
    }
    if m.contains("missing method AssocEx") {
        m.push_str(
            " (hint: likely a plain value with several expressions where YS wants one, such as two `expect(...)` \
             lines at the top level of a file; give each its own key, like `=>: expect(1 1)`)",
        );
    }
    if m.contains("mapping values are not allowed in this context") {
        m.push_str(
            " (hint: likely a ': ' inside a plain scalar, such as a string in a call on a code line; \
             quote the whole expression, or avoid ': ' in the string)",
        );
    }
    m
}

/// Operators that YS reads as infix only between two operands.
const INFIX_OPS: &[&str] = &["+", "-", "*", "/", "%", "**", "<", ">", "<=", ">=", "==", "!=", "&&", "||"];

/// A call whose arguments have an operator right after a parenthesised group,
/// `vector((a * b) + (c / 2) d)`: YS reads infix only when a whole argument
/// is `x op y`, so this is a call with the operator as an argument (four
/// elements here), almost never meant. Returns the call's byte offset in
/// `clj` and the message. An operator first among the arguments
/// (`reduce(+ 0 xs)`) or after a plain name is a function argument and is left
/// alone.
pub(crate) fn mixed_infix(clj: &str) -> Option<(usize, String)> {
    use gay_ys::value::Value;
    fn walk(v: &Value, at: &std::collections::HashMap<usize, usize>) -> Option<(usize, String)> {
        match v {
            Value::List(l) => {
                let items = l.as_slice();
                for w in items.windows(2).skip(1) {
                    if let (Value::List(_), Value::Sym(op)) = (&w[0], &w[1])
                        && INFIX_OPS.contains(&&*op.to_string())
                    {
                        let off = at.get(&(std::rc::Rc::as_ptr(&l.items) as usize)).copied()?;
                        return Some((
                            off,
                            format!(
                                "`{op}` follows a parenthesised group in a call's arguments, so it is passed as an argument \
                                 (infix works only for a whole argument `x {op} y`); wrap the whole expression in parentheses, \
                                 like `((a * b) {op} c)`"
                            ),
                        ));
                    }
                }
                items.iter().find_map(|x| walk(x, at))
            }
            Value::Vec(xs) => xs.iter().find_map(|x| walk(x, at)),
            Value::Map(m) => m.iter().find_map(|(k, x)| walk(k, at).or_else(|| walk(x, at))),
            _ => None,
        }
    }
    let (forms, lists) = gay_ys::reader::read_all_with_offsets(clj).ok()?;
    let at: std::collections::HashMap<usize, usize> = lists.into_iter().collect();
    forms.iter().find_map(|f| walk(f, &at))
}

/// YS to Clojure, one line of Clojure per line of each document's code, with
/// the line map ysc wants: each Clojure line points at the YS line its
/// document starts on.
pub fn compile(src: &str) -> Result<(String, Vec<(String, u32)>), Error> {
    let blocks = gay_ys_front::compile_blocks(src).map_err(|e| {
        let text = match e.mark {
            // "L<line>.C<column>", as the engine's errors name places (the
            // editor's Code tool goes to it; the engines map it to the file).
            // go-yaml's messages already name the place.
            Some(_) if e.message.contains(" at L") => front_message(&e.message, false),
            Some(m) => format!("{} at L{}.C{}", front_message(&e.message, false), m.line + 1, m.column + 1),
            None => front_message(&e.message, false),
        };
        Error::Front { error: e, file: "ys".to_string(), text }
    })?;
    let mut clj = String::new();
    let mut lines = Vec::new();
    for b in &blocks {
        for _ in b.code.split('\n') {
            lines.push(("ys".to_string(), b.line + 1));
        }
        clj.push_str(&b.code);
        clj.push('\n');
    }
    Ok((clj, lines))
}

/// YS to Clojure with a byte-offset span table mapping Clojure `(` offsets
/// to 1-based `(file, line, col)` in `src`.
pub fn compile_spanned(src: &str, file: &str) -> Result<(String, Vec<gay_ys::SpanEntry>), Error> {
    let blocks = gay_ys_front::compile_blocks_mapped(src).map_err(|e| {
        let text = match e.mark {
            Some(m) => format_error(file, m.line + 1, m.column + 1, &front_message(&e.message, true), Some(src), &[], 0),
            None => format!("{file}: {}", front_message(&e.message, true)),
        };
        Error::Front { error: e, file: file.to_string(), text }
    })?;
    let mut clj = String::new();
    let mut spans = Vec::new();
    for b in &blocks {
        let base = clj.len() as u32;
        for &(off, sp) in &b.spans {
            spans.push(gay_ys::SpanEntry {
                clj_offset: base + off,
                file: file.to_string(),
                line: sp.start.line + 1,
                col: sp.start.column + 1,
            });
        }
        clj.push_str(&b.code);
        clj.push('\n');
    }
    if let Some((off, message)) = mixed_infix(&clj) {
        let at = spans.iter().find(|s| s.clj_offset as usize == off);
        let mark = at.map(|s| gay_ys_front::Mark { line: s.line - 1, column: s.col - 1, index: 0 });
        let text = match at {
            Some(s) => format_error(file, s.line, s.col, &message, Some(src), &[], 0),
            None => message.clone(),
        };
        let error = gay_ys_front::Error { stage: gay_ys_front::Stage::Construct, message, mark };
        return Err(Error::Front { error, file: file.to_string(), text });
    }
    Ok((clj, spans))
}

/// Format an error with `file:line:col: message`, an optional source snippet
/// with caret, and the call stack.
pub fn format_error(
    file: &str,
    line: u32,
    col: u32,
    message: &str,
    src: Option<&str>,
    stack: &[gay_ys::Location],
    more: usize,
) -> String {
    let mut out = if line > 0 {
        if col > 0 {
            format!("{file}:{line}:{col}: {message}")
        } else {
            format!("{file}:{line}: {message}")
        }
    } else {
        message.to_string()
    };
    if line > 0
        && let Some(src_line) = src.and_then(|s| s.lines().nth(line as usize - 1))
    {
        let line_str = line.to_string();
        let pad = " ".repeat(line_str.len());
        out.push_str(&format!("\n  {line_str} | {src_line}"));
        if col > 0 {
            let caret_pad = " ".repeat((col as usize).saturating_sub(1));
            out.push_str(&format!("\n  {pad} | {caret_pad}^"));
        }
    }
    for l in stack {
        out.push_str("\n  ");
        match (l.func.as_str(), l.callee.as_str()) {
            ("", "") => out.push_str("at top level"),
            ("", c) => out.push_str(&format!("calling {c}")),
            (f, "") => out.push_str(&format!("in {f}")),
            (f, c) => out.push_str(&format!("in {f}, calling {c}")),
        }
        if l.line > 0 {
            if l.col > 0 {
                out.push_str(&format!(" ({}:{}:{})", l.file, l.line, l.col));
            } else {
                out.push_str(&format!(" ({}:{})", l.file, l.line));
            }
        }
    }
    if more > 0 {
        out.push_str(&format!("\n  ... {more} more"));
    }
    out
}

/// Where a top-level definition is: its 1-based line, and whether it is a
/// function (`defn`, `defn-`, `defmacro`) or a value (`name =:`).
struct Def {
    line: usize,
    function: bool,
}

/// The names defined at the top of `src` (`defn name`, `defn- name`, `defasks name`,
/// `defmacro name`, `name =:`), the first place of each.
fn defn_lines(src: &str) -> HashMap<String, Def> {
    let mut out = HashMap::new();
    for (i, line) in src.lines().enumerate() {
        let def = ["defn ", "defn- ", "defasks ", "defasks- ", "defkernel ", "defkernel- ", "defmacro "]
            .iter()
            .find_map(|p| line.strip_prefix(p))
            .map(|r| (r, true))
            .or_else(|| line.split_once(" =:").filter(|(n, _)| !n.contains(' ')).map(|(n, _)| (n, false)));
        let Some((rest, function)) = def else { continue };
        let name = rest.split(['(', ' ', ':']).next().unwrap_or("");
        if !name.is_empty() {
            out.entry(name.to_string()).or_insert(Def { line: i + 1, function });
        }
    }
    out
}

/// Top-level shape of `init`, used to detect incompatible state-shape changes
/// during hot reload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InitShape {
    MapKeys(BTreeSet<String>),
    Body(String),
}

/// Top-level definitions extracted from a single YS file.
#[derive(Debug, Clone, Default)]
pub struct FileDefs {
    pub defs: HashSet<String>,
    /// Those of `defs` it defines with `defn-` alone: in a plugin's file,
    /// names only that plugin sees.
    pub private: HashSet<String>,
    pub macros: HashMap<String, String>,
    pub init_shape: Option<InitShape>,
    /// The line (in the file's own text) each top-level name is defined on;
    /// the last one when a file defines a name twice.
    pub lines: HashMap<String, u32>,
}

/// The line each top-level name is defined on: `defn name`, `defn- name`, `defasks name`,
/// `defmacro name`, `defonce name`, `def name` and `name =:`.
fn def_lines(src: &str) -> HashMap<String, u32> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || "-/?!+*<>_.".contains(c);
    let mut out = HashMap::new();
    for (i, line) in src.lines().enumerate() {
        let head = ["defn- ", "defn ", "defasks- ", "defasks ", "defkernel- ", "defkernel ", "defmacro ", "defonce ", "def "].iter().find_map(|p| line.strip_prefix(p));
        let rest = head.map_or(line, str::trim_start);
        let name: String = rest.chars().take_while(|&c| is_name(c)).collect();
        if name.is_empty() || (head.is_none() && !rest[name.len()..].trim_start().starts_with("=:")) {
            continue;
        }
        out.insert(name, i as u32 + 1);
    }
    out
}

fn canon_form(v: &gay_ys::value::Value) -> String {
    let mut s = String::new();
    gay_ys::value::canon(v, &mut s);
    s
}

fn is_static_map_key(v: &gay_ys::value::Value) -> bool {
    use gay_ys::value::Value;
    matches!(
        v,
        Value::Str(_)
            | Value::Kw(_)
            | Value::Sym(_)
            | Value::Int(_)
            | Value::Bool(_)
            | Value::Nil
    )
}

fn unwrap_body_expr(mut expr: &gay_ys::value::Value) -> &gay_ys::value::Value {
    use gay_ys::value::Value;
    loop {
        if let Value::List(l) = expr {
            let items = l.as_slice();
            if let Some(Value::Sym(head)) = items.first()
                && matches!(&**head, "do" | "let" | "let*")
                && let Some(last) = items.last()
                && items.len() > 1
            {
                expr = last;
                continue;
            }
        }
        return expr;
    }
}

fn extract_init_shape(form: &gay_ys::value::Value, head: &str) -> InitShape {
    use gay_ys::value::Value;
    let body_last = match head {
        "def" => {
            if let Value::List(l) = form {
                l.as_slice().get(2)
            } else {
                None
            }
        }
        "defn" | "defn-" => {
            if let Value::List(l) = form {
                let items = l.as_slice();
                let mut idx = 2;
                if matches!(items.get(idx), Some(Value::Str(_))) {
                    idx += 1;
                }
                if matches!(items.get(idx), Some(Value::Map(_))) {
                    idx += 1;
                }
                match items.get(idx) {
                    Some(Value::Vec(_)) => items.last().filter(|_| items.len() > idx + 1),
                    Some(Value::List(arity)) => arity.as_slice().last(),
                    _ => None,
                }
            } else {
                None
            }
        }
        _ => None,
    };

    if let Some(ret) = body_last.map(unwrap_body_expr) {
        match ret {
            Value::Map(m) => {
                let keys = m.iter().map(|(k, _)| canon_form(k)).collect();
                return InitShape::MapKeys(keys);
            }
            Value::List(l) => {
                let items = l.as_slice();
                if let Some(Value::Sym(op)) = items.first()
                    && (matches!(
                        &**op,
                        "%" | "hash-map" | "array-map" | "sorted-map" | "ordered-map"
                    ) || op.ends_with("/hash-map")
                        || op.ends_with("/%"))
                {
                    let args = &items[1..];
                    if args.len().is_multiple_of(2)
                        && args.as_chunks::<2>().0.iter().all(|kv| is_static_map_key(&kv[0]))
                    {
                        let keys = args
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|kv| canon_form(&kv[0]))
                            .collect();
                        return InitShape::MapKeys(keys);
                    }
                }
            }
            _ => {}
        }
    }

    InitShape::Body(canon_form(form))
}

fn inspect_form(form: &gay_ys::value::Value, out: &mut FileDefs) {
    use gay_ys::value::Value;
    let Value::List(l) = form else { return };
    let items = l.as_slice();
    let Some(Value::Sym(head)) = items.first() else {
        return;
    };
    match &**head {
        "do" | "+++" => {
            for item in &items[1..] {
                inspect_form(item, out);
            }
        }
        "def" | "defonce" | "defn" | "defn-" | "defmacro" => {
            if let Some(Value::Sym(name)) = items.get(1) {
                let name_str = name.to_string();
                if &**head != "defn-" {
                    out.private.remove(&name_str);
                } else if !out.defs.contains(&name_str) {
                    out.private.insert(name_str.clone());
                }
                out.defs.insert(name_str.clone());
                if &**head == "defmacro" {
                    out.macros.insert(name_str, canon_form(form));
                } else if name_str == "init" && matches!(&**head, "def" | "defn" | "defn-") {
                    out.init_shape = Some(extract_init_shape(form, head));
                }
            }
        }
        _ => {}
    }
}

/// Inspect top-level definitions, macros, and `init` shape in a single YS file.
pub fn inspect_defs(src: &str) -> Result<FileDefs, Error> {
    let (clj, _) = compile_spanned(src, "inspect")?;
    let forms = gay_ys::reader::read_all(&clj).map_err(|e| {
        let text = format!("inspect: {e}");
        Error::Ysc {
            error: gay_ys::Error { kind: ErrorKind::Compile, message: text.clone(), at: Vec::new(), more: 0 },
            text,
        }
    })?;
    let mut out = FileDefs::default();
    for f in &forms {
        inspect_form(f, &mut out);
    }
    out.lines = def_lines(src);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn evaluates_and_calls() {
        let mut ys = Instance::new();
        assert_eq!(
            ys.eval("!ys-0\ndefn add(a b): a + b\n=>: add(40 2)\n")
                .unwrap(),
            json!(42)
        );
        assert_eq!(ys.eval("!ys-0\n=>: add(1 2)\n").unwrap(), json!(3));
        assert_eq!(ys.call("add", &[json!(1), json!(2.5)]).unwrap(), json!(3.5));
        assert!(ys.call("nope", &[]).unwrap_err().to_string().contains("nope"));
        let v = ys
            .eval("!ys-0\n=>: !clj |\n  (ys.v0.json/load \"{\\\"a\\\": [1, 2.5, null]}\")\n")
            .unwrap();
        assert_eq!(v, json!({"a": [1, 2.5, null]}));
    }

    /// `_ =: expr` binds `_` to ignore a value, also before `=>:` and with a
    /// block under `=>:` after a binding (both were Glojure's "AssocEx" error
    /// with no line).
    #[test]
    fn underscore_and_block_bindings_compile() {
        let (c, _) = compile("!ys-0\ndefn view(s):\n  _ =: println(1)\n  =>: vector()\n").unwrap();
        assert!(c.contains("(let [_ (println 1)] (vector))"), "{c}");
        let src = "!ys-0\ndefn view(s):\n  when s:\n    p =: 1\n    =>:\n      concat:\n        vector()\n        vector(p)\n";
        let (c, _) = compile(src).unwrap();
        assert!(c.contains("(let [p 1] (concat (vector) (vector p)))"), "{c}");
        let (c, _) = compile_spanned("!ys-0\n_ =: 5\n", "main.ys").unwrap();
        assert!(c.contains("(def _ 5)"), "{c}");
    }

    #[test]
    fn colon_in_a_string_names_its_line_and_the_likely_cause() {
        let src = "!ys-0\ndefn view(s):\n  x =: str(\"Tools: \" 1)\n  =>: x\n";
        let e = compile_spanned(src, "src/a.ys").err().unwrap().to_string();
        assert!(e.starts_with("src/a.ys:3:18: go-yaml load error in scanner: mapping values are not allowed"), "{e}");
        assert!(e.contains("hint: likely a ': ' inside a plain scalar"), "{e}");
        assert!(e.contains("3 |   x =: str(\"Tools: \" 1)"), "{e}");
        assert_eq!(e.matches(" at L").count(), 0, "{e}");
        // The joined program keeps go-yaml's place, which the engine maps.
        let e = compile(src).err().unwrap().to_string();
        assert!(e.contains(" at L3.C18") && e.contains("hint:"), "{e}");
    }

    #[test]
    fn bare_expressions_at_the_top_level_get_a_hint() {
        let src = "!ys-0\nexpect(1 1)\nexpect(2 2)\n";
        let e = compile_spanned(src, "test.ys").err().unwrap().to_string();
        assert!(e.starts_with("test.ys: interface conversion"), "{e}");
        assert!(e.contains("hint: likely a plain value with several expressions") && e.contains("`=>: expect(1 1)`"), "{e}");
        let e = compile(src).err().unwrap().to_string();
        assert!(e.contains("missing method AssocEx (hint:"), "{e}");
        // The suggested spelling compiles.
        assert!(compile("!ys-0\n=>: expect(1 1)\n=>: expect(2 2)\n").is_ok());
    }

    #[test]
    fn mixed_infix_in_call_arguments_is_an_error_at_the_call() {
        let src = "!ys-0\ndefn f(x w):\n  =>: vector((x * 2) + (w / 2) 5)\n";
        let e = compile_spanned(src, "main.ys").err().unwrap().to_string();
        assert!(e.starts_with("main.ys:3:7: `+` follows a parenthesised group"), "{e}");
        // Whole-argument infix, function arguments and grouped expressions are fine.
        for ok in [
            "vector(((x * 2) + (w / 2)) 5)",
            "vector(x + w 5)",
            "reduce(+ 0 xs)",
            "map(- xs)",
            "reduce(max 0 map((f) xs))",
        ] {
            let src = format!("!ys-0\ndefn f(x w xs):\n  =>: {ok}\n");
            compile_spanned(&src, "main.ys").unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
    }

    #[test]
    fn errors_name_the_function_and_its_line() {
        let mut ys = Instance::new();
        let src = "!ys-0\ndefn init(env): hash-map()\n\ndefn step(x):\n  x + nil\n=>: step(1)\n";
        let e = ys.eval(src).unwrap_err().to_string();
        assert!(e.starts_with("ys:5:3:"), "{e}");
        assert!(e.contains("5 |   x + nil"), "{e}");
        assert!(e.contains("  |   ^"), "{e}");
        assert!(e.contains("in step, calling add+ (ys:5:3)"), "{e}");
        let e = ys.eval("!ys-0\na: b: c\n").unwrap_err().to_string();
        assert!(e.starts_with("ys-eval:2:5:"), "{e}");
        assert!(e.contains("2 | a: b: c"), "{e}");
        // One position, not go-yaml's (a line of the joined source) plus ours.
        let e = ys.eval("!ys-0\ndefn init(env): {\"t\" 0}\n").unwrap_err().to_string();
        assert!(e.starts_with("ys:2:22:"), "{e}");
        assert_eq!(e.matches(" at L").count(), 0, "{e}");
    }

    /// The engine loads a game once, then runs it a tick at a time with
    /// small programs and calls: an error then still names the line of the
    /// function it happened in, in the game's source.
    #[test]
    fn errors_during_a_tick_name_the_line_in_the_loaded_game() {
        let mut ys = Instance::new();
        let game = "!ys-0\nlimit =: 3\n\ndefn update(s):\n  s + nil\n";
        ys.eval(game).unwrap();
        let e = ys.eval("!ys-0\n=>: update(1)\n").unwrap_err().to_string();
        assert!(e.starts_with("ys:5:3:"), "{e}");
        assert!(e.contains("5 |   s + nil"), "{e}");
        assert!(e.contains("in update, calling add+ (ys:5:3)"), "{e}");
        let e = ys.call("update", &[json!(1)]).unwrap_err().to_string();
        assert!(e.starts_with("ys:5:3:"), "{e}");
        assert!(e.contains("in update, calling add+ (ys:5:3)"), "{e}");
        // A program that defines only values keeps the game's lines.
        ys.eval("!ys-0\nfonts =:: {}\n").unwrap();
        let e = ys.call("update", &[json!(1)]).unwrap_err().to_string();
        assert!(e.starts_with("ys:5:3:"), "{e}");
        assert!(e.contains("(ys:5:3)"), "{e}");
    }

    #[test]
    fn errors_say_their_kind_and_place() {
        let mut ys = Instance::new();
        let e = ys.eval("!ys-0\na: b: c\n").unwrap_err();
        assert!(matches!(e, Error::Front { .. }), "{e:?}");
        assert_eq!(e.kind(), ErrorKind::Compile);
        assert_eq!(e.place(), Some(("ys", 2, 5)));
        // Columns count characters, so an LSP server converts them itself.
        let e = Instance::new().eval("!ys-0\né: b: c\n").unwrap_err();
        assert_eq!(e.place(), Some(("ys", 2, 5)));
        let e = ys.eval("!ys-0\ndefn step(x):\n  x + nil\n=>: step(1)\n").unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Runtime);
        assert_eq!(e.place(), Some(("ys", 3, 3)));
        assert!(!e.message().contains('\n'), "{e}");
        let e = ys.eval_within("!ys-0\ndefn spin(n): recur(inc(n))\n=>: spin(0)\n", 100.0).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Timeout, "{e}");
        // The stack budget wants the desktop main thread's 8 MB.
        std::thread::Builder::new()
            .stack_size(32 << 20)
            .spawn(|| {
                let mut ys = Instance::new();
                let e = ys.eval("!ys-0\ndefn down(n): inc(down(n))\n=>: down(1)\n").unwrap_err();
                assert_eq!(e.kind(), ErrorKind::StackOverflow, "{e}");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn compile_error_formats_snippet_and_caret() {
        let mut ys = Instance::new();
        let e = ys.eval("!ys-0\na: b: c\n").unwrap_err().to_string();
        assert!(e.starts_with("ys:2:5:"), "{e}");
        assert!(e.contains("2 | a: b: c"), "{e}");
        assert!(e.contains("  |     ^"), "{e}");

        let mut ys2 = Instance::new();
        let e = ys2.eval("!ys-0\nh::pick =: 1\n").unwrap_err().to_string();
        assert!(e.starts_with("ys:2:"), "{e}");
        assert!(e.contains("2 | h::pick =: 1"), "{e}");
    }

    #[test]
    fn eval_file_keeps_defonce_updates_defn_and_formats_file_errors() {
        let mut ys = Instance::new();
        ys.eval_file(
            "a.ys",
            "!ys-0\ndefonce counter: atom(0)\ndefn bump(): swap!(counter inc)\n",
        )
        .unwrap();
        ys.eval_file(
            "b.ys",
            "!ys-0\ndefn step():\n  bump()\n  10\n",
        )
        .unwrap();
        assert_eq!(ys.call("step", &[]).unwrap(), json!(10));
        assert_eq!(ys.eval("!ys-0\n=>: deref(counter)\n").unwrap(), json!(1));

        // Reload only b.ys: defonce counter stays at 1, step is updated.
        ys.eval_file(
            "b.ys",
            "!ys-0\ndefn step():\n  bump()\n  20\n",
        )
        .unwrap();
        assert_eq!(ys.call("step", &[]).unwrap(), json!(20));
        assert_eq!(ys.eval("!ys-0\n=>: deref(counter)\n").unwrap(), json!(2));

        // Runtime error in b.ys names b.ys:<line>:<col> with snippet and caret.
        ys.eval_file(
            "b.ys",
            "!ys-0\ndefn step():\n  1 + nil\n",
        )
        .unwrap();
        let e = ys.call("step", &[]).unwrap_err().to_string();
        assert!(e.starts_with("b.ys:3:3:"), "{e}");
        assert!(e.contains("3 |   1 + nil"), "{e}");
        assert!(e.contains("  |   ^"), "{e}");
    }

    #[test]
    fn inspect_defs_gives_each_definitions_line() {
        let src = "!ys-0\n# c\ndefn- a(x): x\n\ndefn b:\n  (x): x\nk =: 1\ndefn a(y):\n  z =: 2\n  =>: z\ndefasks w(x):\n  z =: g(x)\n  =>: z\n";
        let d = inspect_defs(src).unwrap();
        let line = |n: &str| d.lines.get(n).copied();
        assert_eq!((line("a"), line("b"), line("k"), line("z"), line("w")), (Some(8), Some(5), Some(7), None, Some(11)));
    }

    #[test]
    fn inspect_defs_detects_init_shape_changes_vs_same_shape_edits() {
        let a = inspect_defs("!ys-0\ndefn init(env):: {x: 1, y: 2}\ndefn helper(): 1\n").unwrap();
        let b = inspect_defs("!ys-0\ndefn init(env):: {x: 100, y: 2 + 3}\ndefn helper(): 2\n").unwrap();
        let c = inspect_defs("!ys-0\ndefn init(env):: {x: 1, y: 2, z: 3}\ndefn helper(): 1\n").unwrap();

        assert!(a.defs.contains("init"));
        assert!(a.defs.contains("helper"));
        assert!(matches!(a.init_shape, Some(InitShape::MapKeys(_))));
        assert_eq!(a.init_shape, b.init_shape);
        assert_ne!(a.init_shape, c.init_shape);
    }
}
