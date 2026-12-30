//! The ysc runtime (crates/gay-ys) behind the engine's `eval(YS) -> JSON` call,
//! through crates/gay-ys-host (shared with the browser, web/engine). Each `Ys`
//! gets its own instance, so games (and the games an editor hosts) never see
//! each other's names.
//!
//! See the project's `ys-compiler/design.md`, and docs/yamlscript.md.

use crate::ys::YsError;
use serde_json::Value;
use std::cell::RefCell;

/// ysc's evaluator recurses on the native stack. Its depth budget
/// (`gay_ys::eval::STACK_BUDGET`) is sized for at least 8 MB, which the main
/// thread has but test and helper threads don't, so every call runs on a
/// stack of its own this big (only touched pages cost memory).
#[cfg(not(target_arch = "wasm32"))]
const STACK: usize = 32 << 20;

/// After a run of game code: say what its `say`, `out` and `println` wrote
/// (crates/gay-formats/src/notes.rs: stderr on the desktop, the page's log in
/// the browser), which also empties the runtime's list of them. Gives `r` back.
fn said<T>(rt: &mut gay_ys_host::Instance, r: T) -> T {
    for line in rt.take_log() {
        crate::note!("{line}");
    }
    r
}

pub struct Ysc {
    rt: RefCell<gay_ys_host::Instance>,
}

impl Default for Ysc {
    fn default() -> Self {
        Self::new()
    }
}

impl Ysc {
    pub fn new() -> Ysc {
        crate::game::register_precompiled_prelude();
        let mut ys = on_big_stack(gay_ys_host::Instance::new);
        crate::yaml_fns::install(&mut ys);
        crate::text_fns::install(&mut ys);
        Ysc { rt: RefCell::new(ys) }
    }

    /// Define a native function under its full name, for a host that adds
    /// its own (`gay test`'s `engine-test-picks`).
    pub fn define_native(&self, name: &'static str, f: gay_ys_host::gay_ys::eval::NativeFn, min_args: u8) {
        self.rt.borrow_mut().define_native(name, f, min_args);
    }

    /// `ysc <crate version>`: part of compiled-code keys and the online
    /// version gate.
    pub fn version() -> String {
        gay_ys_host::version()
    }

    /// Compile a YS program and run it; its value as JSON.
    pub fn eval(&self, src: &str) -> Result<Value, YsError> {
        let mut rt = self.rt.borrow_mut();
        let r = on_big_stack(|| rt.eval(src));
        said(&mut rt, r).map_err(YsError::from)
    }

    /// `eval` of a game's code (`whole`: all of it), with the lines each plugin owns
    /// (`gay_ys_host::Instance::eval_owned`).
    pub fn eval_owned(&self, src: &str, owners: &[(u32, String)], whole: bool) -> Result<Value, YsError> {
        let mut rt = self.rt.borrow_mut();
        let r = on_big_stack(|| rt.eval_owned(src, owners, whole));
        said(&mut rt, r).map_err(YsError::from)
    }

    /// Compile every `defkernel` (`gay_ys_host::Instance::check_kernels`), after files were
    /// loaded one by one.
    pub fn check_kernels(&self) -> Result<(), YsError> {
        let mut rt = self.rt.borrow_mut();
        let r = on_big_stack(|| rt.check_kernels());
        said(&mut rt, r).map_err(YsError::from)
    }

    /// `eval` for a game step (init, a tick, a redraw): it stops after
    /// `gay_ys_host::CALL_LIMIT_MS` instead of the longer limit for loading code.
    pub fn eval_step(&self, src: &str) -> Result<Value, YsError> {
        let mut rt = self.rt.borrow_mut();
        let ms = rt.call_limit();
        let r = on_big_stack(|| rt.eval_within(src, ms));
        said(&mut rt, r).map_err(YsError::from)
    }

    /// Lower the time a step may run (a hosted game's `time-limit`).
    pub fn set_step_limit(&self, ms: f64) {
        self.rt.borrow_mut().set_call_limit(ms);
    }

    /// `eval_step` giving the ysc value itself, without JSON.
    #[cfg(test)]
    pub fn eval_value(&self, src: &str) -> Result<gay_ys_host::gay_ys::value::Value, YsError> {
        let mut rt = self.rt.borrow_mut();
        let ms = rt.call_limit();
        let r = on_big_stack(|| rt.eval_value_within(src, ms));
        said(&mut rt, r).map_err(YsError::from)
    }

    /// Compile and run a single named YS file in the existing runtime. A
    /// file under `plugins/<name>/` is that plugin's: it sees its `defn-` names.
    pub fn eval_file(&self, file: &str, src: &str) -> Result<Value, YsError> {
        self.eval_file_within(file, src, gay_ys_host::EVAL_LIMIT_MS)
    }

    /// `eval_file` with a time limit of `ms` instead of a load's 20 s.
    pub fn eval_file_within(&self, file: &str, src: &str, ms: f64) -> Result<Value, YsError> {
        let mut rt = self.rt.borrow_mut();
        let r = on_big_stack(|| rt.eval_plugin_file(gay_ys_host::code::plugin_of(file).unwrap_or(""), file, src, ms));
        said(&mut rt, r).map_err(YsError::from)
    }

    /// Find bound globals in `main` (outside `names`) that reference any var in `names`.
    pub fn find_var_references(&self, names: &[&str]) -> Vec<(String, String)> {
        let rt = self.rt.borrow();
        rt.find_var_references(names)
    }

    /// Unbind the named vars in `main`.
    pub fn unbind_vars(&self, names: &[&str]) {
        let mut rt = self.rt.borrow_mut();
        rt.unbind_vars(names);
    }
}

impl Ysc {
    /// Load a `kind: wasm` plugin's module (see `gay_ys_host::Instance::load_wasm`).
    pub fn load_wasm(&self, plugin: &str, wasm: &[u8], functions: &[gay_ys_host::WasmFunction]) -> Result<(), String> {
        self.rt.borrow_mut().load_wasm(plugin, wasm, functions)
    }

    /// Drop the `kind: wasm` plugins not in `keep`.
    pub fn keep_wasm(&self, keep: &[String]) {
        self.rt.borrow_mut().keep_wasm(keep);
    }

    /// Call a global function with JSON arguments, without compiling.
    pub fn call(&self, name: &str, args: &[Value]) -> Result<Value, YsError> {
        let mut rt = self.rt.borrow_mut();
        let r = on_big_stack(|| rt.call(name, args));
        said(&mut rt, r).map_err(YsError::from)
    }

    /// Call a global function with ysc values directly, without JSON conversion.
    pub fn call_values(
        &self,
        name: &str,
        args: &[gay_ys_host::gay_ys::value::Value],
    ) -> Result<gay_ys_host::gay_ys::value::Value, YsError> {
        let mut rt = self.rt.borrow_mut();
        let r = on_big_stack(|| rt.call_values(name, args));
        said(&mut rt, r).map_err(YsError::from)
    }

    /// Approximate heap bytes retained by a global var (or its dereferenced atom).
    pub fn global_retained_bytes(&self, name: &str) -> usize {
        self.rt.borrow().global_retained_bytes(name)
    }

    /// Counts and largest parts of what a global var holds
    /// (`gay_ys::Runtime::global_census`).
    pub fn global_census(&self, name: &str, top: usize, depth: usize) -> Option<gay_ys_host::gay_ys::census::Census> {
        self.rt.borrow().global_census(name, top, depth)
    }

    /// Turn the profiler on (from zero) or off (gay_ys_host::Instance::profile).
    pub fn profile(&self, on: bool) {
        self.rt.borrow_mut().profile(on);
    }

    /// The rows, the call tree and the timeline (gay_ys_host::Instance::profile_take_all).
    pub fn profile_take_all(&self) -> Value {
        self.rt.borrow_mut().profile_take_all()
    }

    /// Record a timeline too, the last `cap` calls (0 stops).
    pub fn profile_trace(&self, cap: usize) -> bool {
        self.rt.borrow_mut().profile_trace(cap)
    }

    pub fn profile_tracing(&self) -> bool {
        self.rt.borrow().profile_tracing()
    }

    pub fn profile_now(&self) -> f64 {
        self.rt.borrow().profile_now()
    }

    pub fn profile_span(&self, name: impl Into<String>, start: f64) {
        self.rt.borrow_mut().profile_span(name, start);
    }

    /// Approximate heap bytes of one entry of a global map, alone or on top of
    /// an earlier entry (see `gay_ys::Runtime::global_entry_bytes`).
    pub fn global_entry_bytes(
        &self,
        name: &str,
        key: &gay_ys_host::gay_ys::value::Value,
        prev: Option<&gay_ys_host::gay_ys::value::Value>,
    ) -> usize {
        self.rt.borrow().global_entry_bytes(name, key, prev)
    }

    /// Turn the debugger on, change it or turn it off (gay_ys_host::Instance::debug).
    pub fn debug(&self, cfg: &Value) -> Value {
        self.rt.borrow_mut().debug(cfg)
    }

    /// Is the game paused in the debugger?
    pub fn debug_paused(&self) -> bool {
        self.rt.borrow().debug_paused()
    }

    pub fn debug_state(&self) -> Value {
        self.rt.borrow().debug_state()
    }

    pub fn debug_step(&self, how: &str) -> Value {
        self.rt.borrow_mut().debug_step(how)
    }

    pub fn debug_value(&self, name: &str, path: &Value) -> Option<Value> {
        self.rt.borrow().debug_value(name, path)
    }
}

/// Run `f` on a stack of `STACK` bytes. In the browser it runs where it is:
/// the module's own stack is big enough for YS (scripts/build-web.sh), and a
/// second one would stay in the page's memory for good.
pub fn on_big_stack<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(target_arch = "wasm32")]
    return f();
    #[cfg(not(target_arch = "wasm32"))]
    stacker::grow(STACK, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_ys_to_json() {
        let ys = Ysc::new();
        assert_eq!(ys.eval("!ys-0\ndefn add(a b): a + b\n=>: add(40 2)\n").unwrap(), serde_json::json!(42));
        // Definitions stay for later calls.
        assert_eq!(ys.eval("!ys-0\n=>: add(1 2)\n").unwrap(), serde_json::json!(3));
    }

    #[test]
    fn instances_are_isolated() {
        let a = Ysc::new();
        let b = Ysc::new();
        a.eval("!ys-0\ndefn only-here(): 1\n").unwrap();
        assert!(b.eval("!ys-0\n=>: only-here()\n").is_err());
    }

    #[test]
    fn deep_recursion_throws_instead_of_crashing() {
        let ys = Ysc::new();
        let e = ys.eval("!ys-0\ndefn down(n): if(zero?(n) 0 inc(down(dec(n))))\n=>: down(100000)\n").unwrap_err().0;
        assert!(e.contains("stack overflow"), "{e}");
        assert_eq!(ys.eval("!ys-0\n=>: down(500)\n").unwrap(), serde_json::json!(500));
    }
}

#[cfg(test)]
mod said_tests {
    /// What game code prints is said after the call that printed it, and the
    /// runtime's own list of it is empty again (it grew for the whole run once).
    #[test]
    fn what_game_code_prints_is_said_and_not_kept() {
        // A thread of its own: the messages it keeps are only its own.
        std::thread::spawn(|| {
            crate::notes::keep();
            let ys = super::Ysc::new();
            crate::notes::take();
            ys.eval("!ys-0\ndefn shout(x):\n  say: str(\"said \" x)\n  println: str(\"printed \" x)\n  =>: x\n").unwrap();
            assert!(crate::notes::take().is_empty());
            assert_eq!(ys.call("shout", &[serde_json::json!(7)]).unwrap(), serde_json::json!(7));
            assert_eq!(crate::notes::take(), ["said 7", "printed 7"]);
            assert!(ys.rt.borrow_mut().take_log().is_empty());
        })
        .join()
        .unwrap();
    }
}
