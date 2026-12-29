//! Native plugins (#101): Rust code that YS calls like any function.
//!
//! A native plugin is a crate that implements [`NativePlugin`]. It is
//! compiled into the engine (one in this workspace behind a cargo feature
//! of `gay-ys-host`, which keeps the list in `gay_ys_host::plugins`; an app's own
//! through the `gay-extra` crate, #489), so the
//! desktop engine and the browser's module (web/engine) both have it,
//! with no JavaScript adapter and no hop out of the page's Web Worker.
//!
//! Its functions are plain ysc natives: YS calls them in the middle of
//! `update` and gets the answer back in the same tick, so they suit pure
//! work such as a spatial query or parsing a file into data. They keep no
//! state of their own between calls: everything a game needs to keep
//! goes back into its YS state, so saves, replays, rollback and hot reload
//! work as they do for YS code. Effects (an answer in the next tick's
//! input) stay the engine's own, in `crates/gay/src/app/` and `web/engine.js`,
//! except a plugin's **source** ([`NativePlugin::source`], [`source`]):
//! reads of the outside world that a game asks for with a `source` effect
//! and gets back in a later input, recorded like `http` answers; and its
//! **pictures** ([`NativePlugin::pictures`], [`picture`]): a video's frames,
//! at the times the engine's `video` effect plays it on the game's clock.
//!
//! Compiled-in crates are the only kind today. [`NativePlugin::install`]
//! is the one place a plugin meets the runtime, so a second loader (a
//! WebAssembly component, `kind: component` in a plugin.yaml) can be
//! another implementation of this trait that installs functions calling
//! into its component, without the engine's side changing.

pub mod mesh;
pub mod picture;
pub mod source;

use std::collections::HashMap;
use std::rc::Rc;
pub use gay_ys;
use gay_ys::eval::{Function, NativeFn};
use gay_ys::value::Value;

/// One function a native plugin gives YS.
pub struct NativeFunction {
    /// The name YS calls it by, prefixed with the plugin's name or its
    /// subject (`spatial/near`), as for a YS plugin's names.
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
    /// names of capabilities and built-in plugins, so it must differ from
    /// them, except for a built-in plugin that is its own YS half
    /// (`yarn`), which `requires:` then loads along with it.
    fn name(&self) -> &'static str;

    /// One line on what it is.
    fn description(&self) -> &'static str;

    /// Its functions.
    fn functions(&self) -> &'static [NativeFunction];

    /// Its own version, as text: its crate's is
    /// `Some(env!("CARGO_PKG_VERSION"))`, which [`crate_info!`] writes along
    /// with the licence. None: not given.
    fn version(&self) -> Option<&'static str> {
        None
    }

    /// Its licence as an SPDX expression (`MIT`, `MIT OR Apache-2.0`): its
    /// crate's is `Some(env!("CARGO_PKG_LICENSE"))`, which [`crate_info!`]
    /// writes along with the version. None: not given.
    fn license(&self) -> Option<&'static str> {
        None
    }

    /// Notice text it must ship with: its copyright and licence text, or
    /// those of code it includes that the build's third-party notices don't
    /// list (a vendored copy of another project), usually
    /// `Some(include_str!("../LICENSE"))`. Credits screens show it under its
    /// name. None: nothing beyond its licence id.
    fn notice(&self) -> Option<&'static str> {
        None
    }

    /// Its lint rules: checks of the code that calls its functions, which
    /// `gay lint`, the LSP and the editor run with the built-in ones.
    fn rules(&self) -> &'static [NativeRule] {
        &[]
    }

    /// Its source, if it reads the outside world (#490): a new backend for
    /// each game that uses it. None: it has no source.
    fn source(&self) -> Option<Box<dyn source::SourceBackend>> {
        None
    }

    /// Its source for a game whose folder is `dir` (in the editor, the
    /// folder being edited), for a source that works on the game's files.
    /// The engine asks this one; by default it is [`NativePlugin::source`].
    fn source_in(&self, dir: &std::path::Path) -> Option<Box<dyn source::SourceBackend>> {
        let _ = dir;
        self.source()
    }

    /// The operations its source answers, for the docs, `plugin-info` and
    /// the lint (an op it doesn't list is an error there).
    fn source_ops(&self) -> &'static [source::SourceOp] {
        &[]
    }

    /// Its maker of pictures, if it draws (#908): the video plugin's
    /// decoder, a new one for each game that requires it. The engine's
    /// `video` effect opens files with it and asks it for the picture to
    /// draw at each video's time. None: it draws nothing.
    fn pictures(&self) -> Option<Box<dyn picture::PictureBackend>> {
        None
    }

    /// Put its functions into a runtime. They go in with the runtime's
    /// own natives (clojure.core), not the game's names: a game that
    /// defines a function of the same name replaces it for itself, and a
    /// hot reload, which forgets the game's names, keeps them.
    fn install(&self, rt: &mut gay_ys::Runtime) {
        for f in self.functions() {
            define(rt, f);
        }
    }
}

/// Write [`NativePlugin::version`] and [`NativePlugin::license`] as those of
/// the crate that uses this, inside its `impl NativePlugin`. `env!` here is
/// read where the macro is used, so each plugin gives its own crate's.
#[macro_export]
macro_rules! crate_info {
    () => {
        fn version(&self) -> Option<&'static str> {
            Some(env!("CARGO_PKG_VERSION"))
        }

        fn license(&self) -> Option<&'static str> {
            Some(env!("CARGO_PKG_LICENSE"))
        }
    };
}

/// Define one native function in `rt`'s core names.
pub fn define(rt: &mut gay_ys::Runtime, f: &NativeFunction) {
    let v = Value::Fn(Rc::new(Function::Native(f.name, f.f, f.min_args)));
    rt.define(&format!("clojure.core/{}", f.name), v);
}

/// A lint rule a native plugin ships, for mistakes in calls to its own
/// functions that a YS pattern rule (a game's lint.yaml `custom:`) can't
/// see, such as a Yarn script in a string that doesn't compile. Its id is
/// the plugin's name, a slash and `id` (`yarn/bad-script`); a game sets its
/// level in lint.yaml and silences it with `# lint: allow(...)` like any
/// rule.
pub struct NativeRule {
    /// Kebab-case, without the plugin's name: `bad-script`.
    pub id: &'static str,
    /// One of the lint's groups: `correctness` (a mistake that fails when
    /// it runs), `suspicious`, `style`, `complexity`, `perf`, `engine` or
    /// `pedantic`. Its default level is the group's.
    pub group: &'static str,
    /// Which forms to check, in YS, as a lint.yaml pattern: `yarn/compile($$$)`,
    /// with `$X`, `$_` and `$$$`. Empty: every form (lists, vectors, maps,
    /// strings and so on), for a check that finds its own.
    pub pattern: &'static str,
    /// One line on what it finds (`--rules`).
    pub summary: &'static str,
    /// Why it matters and what to write instead (`--explain`).
    pub explain: &'static str,
    /// Look at one match: the form as the Clojure the code compiles to
    /// reads (a call is a list headed by its name's symbol; a YS mapping
    /// is a map with string keys). A problem, or None.
    pub check: fn(&Value, &LintCtx) -> Option<LintHit>,
}

/// Where a match is, for [`NativeRule::check`].
pub struct LintCtx<'a> {
    /// The game file (`main.ys`, `src/ui.ys`).
    pub file: &'a str,
    /// The top-level function the form is in, or "".
    pub defn: &'a str,
    /// The pattern's metavariables (`$X`), as forms.
    pub binds: &'a HashMap<String, Value>,
}

/// A problem a native rule found.
pub struct LintHit {
    pub message: String,
    /// Text to point at, when the call's name isn't the place: the first
    /// time it is written at or after the start of the form, skipping this
    /// many. None: the call's name (or the form's start).
    pub near: Option<(String, usize)>,
}

impl LintHit {
    pub fn new(message: impl Into<String>) -> LintHit {
        LintHit {
            message: message.into(),
            near: None,
        }
    }
}

/// A map as the code writes it, for a lint check: a literal map, or a YS
/// mapping in code, which compiles to `(% k v ...)` (or `(hash-map ...)`).
/// Its (key, value) pairs; None for anything else.
pub fn lint_map(v: &Value) -> Option<Vec<(Value, Value)>> {
    match v {
        Value::Map(m) => Some(m.iter().map(|(k, x)| (k.clone(), x.clone())).collect()),
        Value::List(l) => {
            let xs = l.as_slice();
            if !matches!(xs.first().and_then(Value::as_sym), Some("%" | "hash-map"))
                || xs.len() % 2 == 0
            {
                return None;
            }
            Some(
                xs[1..]
                    .chunks(2)
                    .map(|c| (c[0].clone(), c[1].clone()))
                    .collect(),
            )
        }
        _ => None,
    }
}

/// The value of key (a string or keyword) in a [`lint_map`].
pub fn lint_get<'a>(pairs: &'a [(Value, Value)], key: &str) -> Option<&'a Value> {
    pairs
        .iter()
        .find(|(k, _)| matches!(k, Value::Str(s) | Value::Kw(s) if &**s == key))
        .map(|(_, v)| v)
}

/// A finite number argument as f64, or an error naming it: `what()` says
/// which (`"nav/path: from"`), and is only called when the value is wrong.
pub fn finite(what: impl Fn() -> String, v: &Value) -> gay_ys::eval::R<f64> {
    let f = match v {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        other => return gay_ys::eval::err(format!("{}: want a number, got {} ({})", what(), other.type_name(), gay_ys::value::pr_str(other))),
    };
    if !f.is_finite() {
        return gay_ys::eval::err(format!("{}: want a finite number, got {f}", what()));
    }
    Ok(f)
}
