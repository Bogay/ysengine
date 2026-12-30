//! ysc: GAY Engine's runtime for YS.
//!
//! It reads the Clojure that YS compiles to, compiles each form into a tree
//! of slot-resolved expressions and runs it. The same code builds natively
//! (the desktop engine) and as wasm (the browser), so both run games bit for
//! bit alike. See `crates/gay-ys/README.md`.
//!
//! - [`Runtime`] is one instance: its own namespace, vars and log. The
//!   editor and every game it hosts each get one.
//! - Errors ([`Error`]) carry the message and the call sites the error
//!   passed, with file, line and column.
//!
//! The YAML -> Clojure step is not here: the Rust front end
//! (`crates/gay-ys-front`) does it.

/// The crate version: `ysc <VERSION>` names the runtime in the engine
/// (compiled-code keys, the online version gate).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// imbl, the persistent trees behind big vectors and maps.
pub use imbl;
pub use vector::Vector;
pub mod core;
pub mod census;
mod chars;
pub mod debug;
pub mod eval;
pub mod kernel;
pub mod limits;
pub mod macros;
pub mod map;
pub mod mem;
mod nested;
pub mod private;
pub mod profile;
pub mod reader;
mod unicode_names;
pub mod value;
mod var_refs;
pub mod vector;
pub mod vm;

use eval::{Compiler, Env, Flow, Thrown, call, enter, env, find_var, flow_msg};
use std::fmt;
use std::rc::Rc;
use value::{Value, canon};

/// Write a line to the current runtime's log (`say`, `out`, `println`).
pub fn log(s: &str) {
    env().log.borrow_mut().push(s.to_string());
}

/// One runtime instance. Values (and functions) can be passed between
/// instances; a function keeps working in the instance that made it.
pub struct Runtime {
    env: Rc<Env>,
    compiler: Compiler,
    /// Top-level forms loaded so far.
    pub forms: usize,
}

/// Where an error was: one call site it passed through.
#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    pub file: String,
    /// 1-based; 0 when unknown.
    pub line: u32,
    /// 1-based; 0 when unknown (or when a line map gave the line).
    pub col: u32,
    /// The function the call is in ("" at top level).
    pub func: String,
    /// What was called there ("" for a compile error).
    pub callee: String,
}

/// What kind of error a load or call ended with, for callers that act on it
/// (an editor that only shows compile errors as problems, a host that tells
/// an endless loop from a crash) without reading the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// The code could not be read or compiled (a syntax error, an unknown
    /// symbol, a malformed special form, host interop); nothing of the form
    /// ran.
    Compile,
    /// The code ran and threw (including `throw` and a failed call).
    Runtime,
    /// The code ran past its time limit (`eval::with_time_limit`).
    Timeout,
    /// Calls nested deeper than `eval::STACK_BUDGET`.
    StackOverflow,
    /// The program's memory went past its limit while the code ran
    /// (`mem::set_limit`).
    OutOfMemory,
}

/// A load or call error: its kind, the message and the call sites it passed
/// on the way out, innermost first.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{}", self.render())]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    pub at: Vec<Location>,
    /// Call sites left out of `at` (deep recursion).
    pub more: usize,
}

/// Maps a Clojure byte offset to a source `(file, line, col)` (1-based).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpanEntry {
    pub clj_offset: u32,
    pub file: String,
    pub line: u32,
    pub col: u32,
}

impl Error {
    fn new(kind: ErrorKind, message: impl Into<String>) -> Error {
        Error {
            kind,
            message: message.into(),
            at: Vec::new(),
            more: 0,
        }
    }

    /// The message, then one `at file:line:col (in f, calling g)` line per
    /// call site.
    fn render(&self) -> String {
        use fmt::Write;
        let mut f = self.message.clone();
        for l in &self.at {
            let _ = write!(f, "\n  at {}", l.file);
            if l.line > 0 {
                let _ = write!(f, ":{}", l.line);
                if l.col > 0 {
                    let _ = write!(f, ":{}", l.col);
                }
            }
            let _ = match (l.func.is_empty(), l.callee.is_empty()) {
                (false, false) => write!(f, " (in {}, calling {})", l.func, l.callee),
                (false, true) => write!(f, " (in {})", l.func),
                (true, false) => write!(f, " (calling {})", l.callee),
                (true, true) => Ok(()),
            };
        }
        if self.more > 0 {
            let _ = write!(f, "\n  ... and {} more", self.more);
        }
        f
    }
}

/// Maps the lines of a Clojure text to the lines of the files it was made
/// from: entry `i` is (file, line) for Clojure line `i + 1`. A front end
/// that knows where each line came from passes one to
/// [`Runtime::load_mapped`], so errors name the YS file and line.
pub type LineMap = [(String, u32)];

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _g = enter(&self.env);
        self.env.clear();
    }
}

/// Milliseconds on a monotonic clock, for the time limit
/// (`eval::with_time_limit`).
#[cfg(not(target_arch = "wasm32"))]
fn native_ms() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1000.0
}

impl Runtime {
    pub fn new() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        eval::set_clock(native_ms);
        let env = Rc::new(Env::default());
        {
            let _g = enter(&env);
            core::install();
            // YS reads `ys.v0.json/load` as a chain of dots, so `json/load`
            // and `json/dump` are the names YS code can write.
            env.aliases.borrow_mut().insert("json".into(), "ys.v0.json".into());
            // yaml/load and yaml/dump: the engine defines them (crates/gay-core/src/yaml_fns.rs),
            // since they use its own YAML parser and writer.
            env.aliases.borrow_mut().insert("yaml".into(), "ys.v0.yaml".into());
        }
        Runtime {
            env,
            compiler: Compiler::new(),
            forms: 0,
        }
    }

    /// Read, compile and run every top-level form of a Clojure program, in
    /// order. Returns the last form's value. Errors name "input" as the file.
    pub fn load(&mut self, clj: &str) -> Result<Value, Error> {
        self.load_named("input", clj)
    }

    /// [`Runtime::load`], naming the file in error positions.
    pub fn load_named(&mut self, name: &str, clj: &str) -> Result<Value, Error> {
        self.load_inner(name, clj, None)
    }

    /// [`Runtime::load`], with error positions in the files `lines` names.
    pub fn load_mapped(&mut self, name: &str, clj: &str, lines: &LineMap) -> Result<Value, Error> {
        self.load_inner(name, clj, Some(lines))
    }

    /// [`Runtime::load`], mapping Clojure byte offsets to YS `(file, line, col)` via `spans`.
    pub fn load_spanned(&mut self, name: &str, clj: &str, spans: &[SpanEntry]) -> Result<Value, Error> {
        self.load_owned(name, clj, spans, &[])
    }

    /// [`Runtime::load_spanned`], where `owners` says which YS lines belong
    /// to which plugin: a plugin's `defn-` names are its own ([`private`]).
    pub fn load_owned(&mut self, name: &str, clj: &str, spans: &[SpanEntry], owners: &private::Owners) -> Result<Value, Error> {
        let _g = enter(&self.env);
        if spans.is_empty() {
            let file = self.file_id(name);
            let (forms, positions) = reader::read_all_with_positions(clj, file)
                .map_err(|e| Error::new(ErrorKind::Compile, format!("{name}:{e}")))?;
            return self.eval_forms(&forms, positions, owners);
        }
        let (forms, lists) =
            reader::read_all_with_offsets(clj).map_err(|e| Error::new(ErrorKind::Compile, format!("{name}:{e}")))?;
        let mut positions = reader::Positions::with_capacity(lists.len());
        for (id, at) in lists {
            let entry = match spans.binary_search_by_key(&(at as u32), |s| s.clj_offset) {
                Ok(i) => &spans[i],
                Err(i) => &spans[i.saturating_sub(1)],
            };
            let fid = self.file_id(&entry.file);
            positions.insert(id, (fid, entry.line, entry.col));
        }
        self.eval_forms(&forms, positions, owners)
    }

    fn load_inner(
        &mut self,
        name: &str,
        clj: &str,
        lines: Option<&LineMap>,
    ) -> Result<Value, Error> {
        let _g = enter(&self.env);
        let file = self.file_id(name);
        let (forms, mut positions) = reader::read_all_with_positions(clj, file)
            .map_err(|e| Error::new(ErrorKind::Compile, format!("{name}:{e}")))?;
        if let Some(map) = lines {
            for p in positions.values_mut() {
                if let Some((f, l)) = map.get(p.1 as usize - 1) {
                    *p = (self.file_id(f), *l, 0);
                }
            }
        }
        self.eval_forms(&forms, positions, &[])
    }

    fn eval_forms(&mut self, forms: &[Value], positions: reader::Positions, owners: &private::Owners) -> Result<Value, Error> {
        // Note the call lines this load compiles (a load inside it, by a
        // macro, keeps its own), then they replace the files' old ones.
        let outer = self.env.call_lines_load.replace(Some(std::collections::HashMap::new()));
        let owner = self.compiler.owner.take();
        let r = self.eval_forms_inner(forms, positions, owners);
        self.compiler.owner = owner;
        let load = self.env.call_lines_load.replace(outer).unwrap_or_default();
        self.env.call_lines.borrow_mut().extend(load);
        r
    }

    /// The lines of `file` (as loaded) that have a call expression: where
    /// the debugger can stop. Empty for a file never loaded.
    pub fn call_lines(&self, file: &str) -> Vec<u32> {
        let files = self.env.files.borrow();
        let Some(id) = files.iter().position(|f| &**f == file) else { return Vec::new() };
        self.env.call_lines.borrow().get(&(id as u32)).map_or(Vec::new(), |s| s.iter().copied().collect())
    }

    fn eval_forms_inner(&mut self, forms: &[Value], positions: reader::Positions, owners: &private::Owners) -> Result<Value, Error> {
        let declared = private::note(owners, &positions, forms);
        // Each form's plugin, read before the compiler takes the positions.
        let owned: Vec<Option<Rc<str>>> = if owners.is_empty() {
            Vec::new()
        } else {
            forms.iter().map(|f| private::owner_of(owners, &positions, f).map(Rc::from)).collect()
        };
        self.compiler.set_positions(positions);
        let mut last = Value::Nil;
        for (i, f) in forms.iter().enumerate() {
            self.forms += 1;
            self.compiler.owner = owned.get(i).cloned().flatten();
            let Some(f) = private::undeclare(f, &declared) else { continue };
            match self.compiler.eval_top(&f) {
                Err(e) => {
                    let at = match self.compiler.err_pos.take() {
                        Some(p) => vec![self.location(&p, "")],
                        None => Vec::new(),
                    };
                    self.compiler.set_positions(Default::default());
                    return Err(Error {
                        kind: ErrorKind::Compile,
                        message: e,
                        at,
                        more: 0,
                    });
                }
                Ok(Err(e)) => {
                    self.compiler.set_positions(Default::default());
                    return Err(self.error(e));
                }
                Ok(Ok(v)) => last = v,
            }
        }
        self.compiler.set_positions(Default::default());
        Ok(last)
    }

    fn file_id(&self, name: &str) -> u32 {
        let mut files = self.env.files.borrow_mut();
        match files.iter().position(|f| &**f == name) {
            Some(i) => i as u32,
            None => {
                files.push(Rc::from(name));
                files.len() as u32 - 1
            }
        }
    }

    fn location(&self, p: &eval::Pos, callee: &str) -> Location {
        let files = self.env.files.borrow();
        Location {
            file: files
                .get(p.file as usize)
                .map_or("?".to_string(), |f| f.to_string()),
            line: p.line,
            col: p.col,
            func: p.func.to_string(),
            callee: callee.to_string(),
        }
    }

    /// Approximate heap bytes retained by a global var (or its dereferenced atom).
    pub fn global_retained_bytes(&self, name: &str) -> usize {
        let globals = self.env.globals.borrow();
        let Some(var) = globals.get(name) else {
            return 0;
        };
        let mut seen = std::collections::HashSet::new();
        var.value.borrow().retained_bytes(&mut seen)
    }

    /// What a global var (or its atom) holds: counts of each kind of value
    /// and its `top` largest parts, at most `depth` levels down (see
    /// [`census::census`]). None when the var is missing.
    pub fn global_census(&self, name: &str, top: usize, depth: usize) -> Option<census::Census> {
        let globals = self.env.globals.borrow();
        let var = globals.get(name)?;
        let held = var.value.borrow();
        let v = match &*held {
            Value::Atom(a) => a.borrow().clone(),
            v => v.clone(),
        };
        Some(census::census(&v, top, depth))
    }

    /// Approximate heap bytes of the value under `key` in the map held by a
    /// global var (or its atom): on its own, or with `prev` given, only what
    /// it retains on top of the value under `prev` (an earlier version kept
    /// in the same map). 0 when the var, the map or the key is missing.
    pub fn global_entry_bytes(&self, name: &str, key: &Value, prev: Option<&Value>) -> usize {
        let globals = self.env.globals.borrow();
        let Some(var) = globals.get(name) else {
            return 0;
        };
        let held = var.value.borrow();
        let map = match &*held {
            Value::Atom(a) => a.borrow().clone(),
            v => v.clone(),
        };
        let Value::Map(map) = &map else { return 0 };
        let Some(new) = map.get(key) else { return 0 };
        let mut seen = std::collections::HashSet::new();
        match prev.and_then(|p| map.get(p)) {
            Some(old) => new.retained_bytes_over(old, &mut seen),
            None => new.retained_bytes(&mut seen),
        }
    }

    fn error(&self, e: Flow) -> Error {
        match e {
            Flow::Recur => Error::new(ErrorKind::Runtime, "recur outside a loop"),
            Flow::Throw(t) => {
                let Thrown {
                    value,
                    trace,
                    dropped,
                } = *t;
                let message = flow_msg(&Flow::throw(value));
                let positions = self.env.positions.borrow();
                let mut at = Vec::new();
                for fr in &trace {
                    match positions.get(fr.pos as usize).filter(|_| fr.pos > 0) {
                        Some(p) => at.push(self.location(p, &fr.callee)),
                        None => at.push(Location {
                            file: "?".into(),
                            line: 0,
                            col: 0,
                            func: String::new(),
                            callee: fr.callee.to_string(),
                        }),
                    }
                }
                let kind = if let Some(why) = eval::stop_reason() {
                    match why {
                        eval::Stop::Time => ErrorKind::Timeout,
                        eval::Stop::Memory => ErrorKind::OutOfMemory,
                    }
                } else if message.starts_with(eval::STACK_OVERFLOW) {
                    ErrorKind::StackOverflow
                } else {
                    ErrorKind::Runtime
                };
                Error {
                    kind,
                    message,
                    at,
                    more: dropped,
                }
            }
        }
    }

    /// Call a global function by name.
    pub fn call(&mut self, name: &str, args: &[Value]) -> Result<Value, Error> {
        let _g = enter(&self.env);
        let v = find_var(name).ok_or_else(|| Error::new(ErrorKind::Runtime, format!("no function {name}")))?;
        let f = v.value.borrow().clone();
        call(&f, args).map_err(|e| self.error(e))
    }

    /// Compile every `defkernel` of the program: the error of the first that can't be one.
    pub fn check_kernels(&mut self) -> Result<(), Error> {
        let _g = enter(&self.env);
        kernel::check_all().map_err(|e| self.error(e))
    }

    /// What each `defkernel` of the program did so far.
    pub fn kernel_reports(&self) -> Vec<kernel::Report> {
        let _g = enter(&self.env);
        kernel::reports()
    }

    /// A global's value, if it is defined.
    pub fn get(&self, name: &str) -> Option<Value> {
        let _g = enter(&self.env);
        find_var(name).map(|v| v.value.borrow().clone())
    }

    /// Run `f` with this runtime's names in scope, for code that works on
    /// forms outside a load: the editor's code analysis (gay-ys-host's
    /// `code` module) expands the built-in macros and looks names up here.
    pub fn with_env<T>(&self, f: impl FnOnce() -> T) -> T {
        let _g = enter(&self.env);
        f()
    }

    /// The names clojure.core (and ys::std) define here, sorted: the
    /// natives and the macros a game defines nothing for.
    pub fn core_names(&self) -> Vec<String> {
        let _g = enter(&self.env);
        eval::core_names()
    }

    /// Names code referred to that are not defined.
    pub fn unbound(&self) -> Vec<String> {
        let _g = enter(&self.env);
        eval::unbound_names()
    }

    /// Bound globals in `main` (outside `names`) that reference any var in `names`.
    pub fn find_var_references(&self, names: &[&str]) -> Vec<(String, String)> {
        let _g = enter(&self.env);
        var_refs::find_var_references(names)
    }

    /// Note that `plugin` defines `names` with `defn-`, before its files load one
    /// by one: a file may call a private function of a later one.
    pub fn note_private(&mut self, plugin: &str, names: &[String]) {
        let mut privates = self.env.privates.borrow_mut();
        names.iter().for_each(|n| privates.add(plugin, &Rc::from(n.as_str())));
    }

    /// Forget which names plugins keep private, before the whole program
    /// loads again ([`Runtime::load_owned`] notes them anew).
    pub fn retire_private(&mut self) {
        self.env.privates.borrow_mut().retire();
    }

    /// Unbind the named vars in `main`.
    pub fn unbind_vars(&mut self, names: &[&str]) {
        let _g = enter(&self.env);
        eval::unbind_vars(names);
    }

    /// Define (or redefine) a global, as `(def name v)` would.
    pub fn define(&mut self, name: &str, v: Value) {
        let _g = enter(&self.env);
        eval::def(name, v);
    }

    /// Turn the profiler on (counting from zero) or off (forgetting what it
    /// counted). See [`profile`].
    pub fn profile(&mut self, on: bool) {
        *self.env.profile.borrow_mut() = on.then(profile::Profiler::default);
        eval::rehook();
    }

    /// Is the profiler on?
    pub fn profiling(&self) -> bool {
        self.env.profile.borrow().is_some()
    }

    /// What the profiler counted since it was turned on or last taken, most
    /// self time first; it counts on from zero. Empty when it is off.
    pub fn profile_take(&mut self) -> Vec<profile::ProfileRow> {
        self.profile_take_all().rows
    }

    /// Everything the profiler counted since it was turned on or last
    /// taken: the rows, the call tree and (while tracing) the timeline.
    pub fn profile_take_all(&mut self) -> profile::Profile {
        let positions = self.env.positions.borrow();
        let files = self.env.files.borrow();
        match self.env.profile.borrow_mut().as_mut() {
            Some(p) => p.take(&positions, &files),
            None => profile::Profile::default(),
        }
    }

    /// While the profiler is on, also record each call on a timeline,
    /// keeping the last `cap` calls (0 stops). False when the profiler is
    /// off.
    pub fn profile_trace(&mut self, cap: usize) -> bool {
        match self.env.profile.borrow_mut().as_mut() {
            Some(p) => {
                p.trace(cap);
                true
            }
            None => false,
        }
    }

    /// Is the profiler recording a timeline?
    pub fn profile_tracing(&self) -> bool {
        self.env
            .profile
            .borrow()
            .as_ref()
            .is_some_and(|p| p.tracing())
    }

    /// The profiler's clock, in ms (what timeline spans are measured in).
    pub fn profile_now(&self) -> f64 {
        eval::profile_now()
    }

    /// Mark a span on the profiler's timeline (a tick), from `start` (a
    /// [`Runtime::profile_now`] reading) to now. Nothing unless tracing.
    pub fn profile_span(&mut self, name: impl Into<String>, start: f64) {
        let end = eval::profile_now();
        if let Some(p) = self.env.profile.borrow_mut().as_mut() {
            p.span(name.into(), start, end);
        }
    }

    /// Turn the debugger on with what to watch for, or off (None). See
    /// [`debug`]. Turning it on again keeps no recording.
    pub fn debug(&mut self, watch: Option<debug::Watch>) {
        *self.env.debug.borrow_mut() = watch.map(debug::Debugger::new);
        eval::rehook();
    }

    /// Change what the debugger watches for (nothing when it is off).
    pub fn debug_watch(&mut self, watch: debug::Watch) {
        if let Some(d) = self.env.debug.borrow_mut().as_mut() {
            d.set_watch(watch);
        }
    }

    /// What the debugger watches for, if it is on (`break_next` goes back to
    /// false once a recording starts).
    pub fn debug_watching(&self) -> Option<debug::Watch> {
        self.env.debug.borrow().as_ref().map(|d| d.watch().clone())
    }

    /// The recording the last call made, if a stop started one.
    pub fn debug_take(&mut self) -> Option<debug::Recording> {
        self.env.debug.borrow_mut().as_mut().and_then(|d| d.take())
    }

    /// Where a runtime position is (the debugger's stops and frames).
    pub fn place(&self, pos: u32) -> Location {
        let positions = self.env.positions.borrow();
        match positions.get(pos as usize).filter(|_| pos > 0) {
            Some(p) => self.location(p, ""),
            None => Location { file: String::new(), line: 0, col: 0, func: String::new(), callee: String::new() },
        }
    }

    /// What `say`, `out` and `println` wrote since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut *self.env.log.borrow_mut())
    }

    /// The driver's engine-start / engine-tick, with JSON in and out.
    /// `start` defines `engine-env` first, as the engine does (test helpers
    /// read it).
    pub fn start(&mut self, env: &serde_json::Value) -> Result<serde_json::Value, Error> {
        let env = value::from_json(env);
        self.define("engine-env", env.clone());
        let out = self.call("engine-start", &[env])?;
        Ok(value::to_json(&out))
    }
    pub fn tick(&mut self, input: &serde_json::Value) -> Result<serde_json::Value, Error> {
        let out = self.call("engine-tick", &[value::from_json(input)])?;
        Ok(value::to_json(&out))
    }
    /// engine-tick, returning the canonical text of {fx view} too.
    pub fn tick_canon(
        &mut self,
        input: &serde_json::Value,
    ) -> Result<(serde_json::Value, String), Error> {
        let out = self.call("engine-tick", &[value::from_json(input)])?;
        let mut c = String::new();
        canon(&out, &mut c);
        Ok((value::to_json(&out), c))
    }
    /// The state as canonical text (see value::canon).
    pub fn state_canon(&mut self) -> Result<String, Error> {
        let s = self.call("engine-get-state", &[])?;
        let mut out = String::new();
        canon(&s, &mut out);
        Ok(out)
    }
}

/// The first 16 hex digits of a SHA-256: the per-tick hashes `gay-ys run`
/// writes.
pub fn sha(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(s.as_bytes());
    h.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every class name ysc lets through is one `regex` knows, so a newer
    /// `regex` that renames a script fails here, not in a game.
    #[test]
    fn every_unicode_class_name_compiles() {
        let names = unicode_names::GENERAL_CATEGORIES.iter().chain(unicode_names::SCRIPTS);
        for n in names.chain(&["Any"]) {
            for p in [format!("\\p{{{n}}}"), format!("[^\\P{{{n}}}]")] {
                core::compile_regex(&p).unwrap_or_else(|e| panic!("{e}"));
            }
        }
    }

    /// Loads `clj`, one form per line, whose lines belong to the plugins `owners` gives.
    fn load_as(rt: &mut Runtime, clj: &str, owners: &[(u32, &str)]) -> Result<Value, Error> {
        let mut spans = Vec::new();
        for (i, l) in clj.lines().enumerate() {
            let at = spans.last().map_or(0, |s: &SpanEntry| s.clj_offset + clj.lines().nth(i - 1).unwrap().len() as u32 + 1);
            assert!(l.starts_with('('));
            spans.push(SpanEntry { clj_offset: at, file: "ys".into(), line: i as u32 + 1, col: 1 });
        }
        let owners: Vec<(u32, String)> = owners.iter().map(|(l, o)| (*l, o.to_string())).collect();
        rt.load_owned("ys", clj, &spans, &owners)
    }

    #[test]
    fn a_plugins_private_functions_are_its_own() {
        let mut rt = Runtime::new();
        let text = |v: Value| { let mut s = String::new(); canon(&v, &mut s); s };
        // Two plugins and the game, each with its own `hid`; `a` calls its own
        // before it is defined, and one is named like a core function.
        let src = "(defn a [x] (hid x))\n(defn- hid [x] (str \"a\" x))\n(defn- count [x] \"mine\")\n(defn a2 [xs] (count xs))\n\
                   (defn- hid [x] (str \"b\" x))\n(defn b [x] (hid x))\n(defn b2 [xs] (map hid xs))\n\
                   (defn hid [x] (str \"game\" x))\n(defn g [x] (vector (a x) (b x) (hid x) (a2 x) (count x) (b2 x)))";
        load_as(&mut rt, src, &[(1, "a"), (5, "b"), (8, "")]).unwrap();
        let v = rt.call("g", &[Value::str("12")]).unwrap();
        assert_eq!(text(v), r#"["a12","b12","game12","mine",2,["b1","b2",],]"#);
        // Without an owner `defn-` is `defn`.
        load_as(&mut rt, "(defn- open [] 1)\n(defn o [] (open))", &[]).unwrap();
        assert!(rt.get("open").is_some());
    }

    #[test]
    fn another_plugins_private_function_is_unknown_and_the_error_says_whose_it_is() {
        let mut rt = Runtime::new();
        load_as(&mut rt, "(declare hid)\n(defn a [] (hid))\n(defn- hid [] 1)\n(defn g [] (hid))", &[(1, "a"), (4, "")]).unwrap();
        assert!(rt.get("hid").is_none());
        let e = rt.call("g", &[]).unwrap_err();
        assert_eq!(e.message, "unknown symbol: hid (hid is private to plugin a, which defines it with defn-)");
        // Made public, and the whole program loaded again: the game sees it.
        rt.retire_private();
        load_as(&mut rt, "(declare hid)\n(defn a [] (hid))\n(defn hid [] 1)\n(defn g [] (hid))", &[(1, "a"), (4, "")]).unwrap();
        assert!(rt.call("g", &[]).is_ok());
    }

    #[test]
    fn a_removed_name_a_private_function_uses_is_still_in_use() {
        let mut rt = Runtime::new();
        load_as(&mut rt, "(defn target [] 1)\n(defn- hid [] (target))", &[(1, "a")]).unwrap();
        assert_eq!(rt.find_var_references(&["target"]), [("hid".to_string(), "target".to_string())]);
    }

    /// The engine loads small programs again and again (one per call on
    /// libys's model); their call positions are reused, not added each time
    /// (that grew a game's memory by about 30 MB an hour).
    #[test]
    fn loading_the_same_code_again_keeps_memory_flat() {
        let mut rt = Runtime::new();
        rt.load("(defn f [x] (inc x))").unwrap();
        rt.load("(f (f 1))").unwrap();
        let n = rt.env.positions.borrow().len();
        for _ in 0..1000 {
            rt.load("(f (f 1))").unwrap();
        }
        assert_eq!(rt.env.positions.borrow().len(), n);
    }

    #[test]
    fn find_var_references_and_unbind_vars() {
        let mut rt = Runtime::new();
        rt.load(
            "(defn target [x] (+ x 1))
             (defn direct [x] (target x))
             (defn higher-order [xs] (map target xs))
             (def closure-holder (fn [x] (target x)))
             (defn unrelated [x] (* x 2))",
        )
        .unwrap();

        let refs = rt.find_var_references(&["target"]);
        assert_eq!(
            refs,
            vec![
                ("closure-holder".to_string(), "target".to_string()),
                ("direct".to_string(), "target".to_string()),
                ("higher-order".to_string(), "target".to_string()),
            ]
        );

        // Redefining callers without `target` clears their references.
        rt.load(
            "(defn direct [x] (+ x 2))
             (defn higher-order [xs] (map inc xs))
             (def closure-holder (fn [x] x))",
        )
        .unwrap();
        assert!(rt.find_var_references(&["target"]).is_empty());

        assert!(rt.get("target").is_some());
        rt.unbind_vars(&["target"]);
        assert!(rt.get("target").is_none());
    }
}
