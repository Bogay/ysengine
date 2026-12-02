//! Native plugins (#101): Rust code that YS calls like any function.
//!
//! A native plugin is a crate in this workspace that implements
//! [`NativePlugin`]. It is compiled into the engine (behind a cargo feature
//! of `ysc-host`, which keeps the list in `ysc_host::plugins`), so the
//! desktop engine and the browser's module (web/engine) both have it,
//! with no JavaScript adapter and no hop out of the page's Web Worker.
//!
//! Its functions are plain ysc natives: YS calls them in the middle of
//! `update` and gets the answer back in the same tick, so they suit pure
//! work such as a spatial query or parsing a file into data. They keep no
//! state of their own between calls: everything a game needs to keep
//! goes back into its YS state, so saves, replays, rollback and hot reload
//! work as they do for YS code. Effects (an answer in the next tick's
//! input) stay the engine's own, in `src/main.rs` and `web/engine.js`.
//!
//! Natives run only on ysc. A game on `--runtime libys` that asks for a
//! native plugin in `requires:` stops with an error that says so.
//!
//! Compiled-in crates are the only kind today. [`NativePlugin::install`]
//! is the one place a plugin meets the runtime, so a second loader (a
//! WebAssembly component, `kind: component` in a plugin.yaml) can be
//! another implementation of this trait that installs functions calling
//! into its component, without the engine's side changing.

use std::rc::Rc;
pub use ysc;
use ysc::eval::{Function, NativeFn};
use ysc::value::Value;

/// One function a native plugin gives YS.
pub struct NativeFunction {
    /// The name YS calls it by, prefixed with the plugin's name or its
    /// subject (`grid-near`), as for a YS plugin's names.
    pub name: &'static str,
    /// Its arguments as the docs and the editor show them: `g x y r`,
    /// with a `?` after an optional one (`g r?`).
    pub args: &'static str,
    /// The fewest arguments it takes: fewer is an error before it runs.
    pub min_args: u8,
    /// One line on what it gives back.
    pub doc: &'static str,
    pub f: NativeFn,
}

/// A native plugin: a name a game asks for in config `requires:`, and the
/// functions it installs into each YS runtime.
pub trait NativePlugin: Sync {
    /// The name `requires:` uses (`requires: [spatial]`). It shares the
    /// names of capabilities and built-in packages, so it must differ from
    /// them, except for a built-in package that is its own YS half
    /// (`yarn`), which `requires:` then loads along with it.
    fn name(&self) -> &'static str;

    /// One line on what it is.
    fn description(&self) -> &'static str;

    /// Its functions.
    fn functions(&self) -> &'static [NativeFunction];

    /// Put its functions into a runtime. They go in with the runtime's
    /// own natives (clojure.core), not the game's names: a game that
    /// defines a function of the same name replaces it for itself, and a
    /// hot reload, which forgets the game's names, keeps them.
    fn install(&self, rt: &mut ysc::Runtime) {
        for f in self.functions() {
            define(rt, f);
        }
    }
}

/// Define one native function in `rt`'s core names.
pub fn define(rt: &mut ysc::Runtime, f: &NativeFunction) {
    let v = Value::Fn(Rc::new(Function::Native(f.name, f.f, f.min_args)));
    rt.define(&format!("clojure.core/{}", f.name), v);
}
