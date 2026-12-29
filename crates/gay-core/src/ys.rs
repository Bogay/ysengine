//! The YS runtime: ysc, the engine's own (crates/gay-ys, through
//! crates/gay-core/src/ysc_backend.rs). Until 0.3.0 the engine could also run games on the
//! stock `libys` shared library (`--runtime libys`); that is gone, and
//! `--runtime` takes only `ysc`.

use anyhow::Result;
use serde_json::Value;

/// What the relay's runtime gate compares (`runtime-of` in examples/server/relay/main.ys):
/// `ysc <version>`. (0.1 and 0.2 clients may still say "libys"; the relay
/// turns them away from ysc rooms.)
pub fn runtime_id() -> String {
    crate::ysc_backend::Ysc::version()
}

/// What `--runtime` and `GAY_ENGINE_RUNTIME` say about libys, gone in 0.3.0.
pub const LIBYS_REMOVED: &str =
    "libys was removed in gay-engine 0.3.0; games run on ysc (leave out --runtime, or say --runtime ysc). \
     See CHANGELOG.md, 0.3.0.";

/// A YS runtime instance (ysc). Each has its own names, so games (and the
/// games an editor hosts) never see each other's definitions.
pub struct Ys {
    ysc: crate::ysc_backend::Ysc,
}

impl Ys {
    pub fn open() -> Result<Self> {
        Ok(Ys { ysc: crate::ysc_backend::Ysc::new() })
    }

    pub fn ysc(&self) -> &crate::ysc_backend::Ysc {
        &self.ysc
    }

    /// The runtime and its version, e.g. "ysc 0.1.0".
    pub fn version(&self) -> String {
        crate::ysc_backend::Ysc::version()
    }

    /// Compile and evaluate a YS program, returning its value as JSON.
    pub fn eval(&self, source: &str) -> Result<Value, YsError> {
        self.ysc.eval(source)
    }

    /// `eval` of a game's code (`whole`: all of it), with the lines each plugin owns.
    pub fn eval_owned(&self, source: &str, owners: &[(u32, String)], whole: bool) -> Result<Value, YsError> {
        self.ysc.eval_owned(source, owners, whole)
    }

    /// `eval` of a whole program under its own file name, so error places
    /// name it (the prelude: "prelude:86:3", not a line of the game's own
    /// source).
    pub fn eval_named(&self, name: &str, source: &str) -> Result<Value, YsError> {
        self.ysc.eval_file(name, source)
    }

    /// `eval_named` with a time limit of `ms` instead of a load's 20 s.
    pub fn eval_named_within(&self, name: &str, source: &str, ms: f64) -> Result<Value, YsError> {
        self.ysc.eval_file_within(name, source, ms)
    }

    /// `eval` for a game step (init, a tick, a redraw). It stops sooner
    /// than a load: an endless loop in update ends after 5 s.
    pub fn eval_step(&self, source: &str) -> Result<Value, YsError> {
        self.ysc.eval_step(source)
    }

    /// Lower the time a step (init, an update) may run, in ms, below the
    /// default 5 s.
    pub fn set_step_limit(&self, ms: f64) {
        self.ysc.set_step_limit(ms);
    }

    /// Call a global function with JSON arguments; its value as JSON. That
    /// skips the compiler and JSON text altogether (and stops after 5 s, as
    /// a step does).
    pub fn call(&self, name: &str, args: &[Value]) -> Result<Value, YsError> {
        self.ysc.call(name, args)
    }
}

/// Tests that load games or the prelude, or set process-wide things such
/// as environment variables, hold this lock so cargo's parallel tests don't
/// trip over each other.
#[doc(hidden)]
pub static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// An error raised by YS code (compile or runtime): the engine's message
/// text. `gay_ys_host::Error` has the kind and place behind it.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct YsError(pub String);

impl From<gay_ys_host::Error> for YsError {
    fn from(e: gay_ys_host::Error) -> YsError {
        YsError(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sorted set stays sorted as it grows: conj and disj keep it sorted
    /// (ysc used to sort only when the set was made, then keep insertion
    /// order, so a sorted set used as a priority queue went wrong).
    #[test]
    fn sorted_sets_stay_sorted() {
        let src = "!ys-0\n\
            a =: sorted-set(5 1 3)\n\
            b =: conj(a 4 0 9 3)\n\
            c =: reduce(conj b [7 2 -1])\n\
            d =: disj(c 4)\n\
            f =: reduce(conj sorted-set() [[2 1] [1 9] [1 2]])\n\
            g =: conj(sorted-set(\"b\") \"c\" \"a\")\n\
            =>: vector(vec(b) vec(c) first(c) vec(d) first(disj(d -1)) vec(f) vec(g) (b == hash-set(0 1 3 4 5 9)))\n";
        let want = serde_json::json!([
            [0, 1, 3, 4, 5, 9],
            [-1, 0, 1, 2, 3, 4, 5, 7, 9],
            -1,
            [-1, 0, 1, 2, 3, 5, 7, 9],
            0,
            [[1, 2], [1, 9], [2, 1]],
            ["a", "b", "c"],
            true
        ]);
        let ysc = Ys::open().unwrap().eval(src).unwrap();
        assert_eq!(ysc, want);
        // ysc follows Clojure here, where Glojure (upstream YS) differs: into
        // and empty keep a sorted set sorted, and 1 and 1.0 compare equal, so
        // they are one item.
        let clj = "!ys-0\n\
            b =: sorted-set(5 1 3)\n\
            =>: vector(vec(into(b [4 0])) vec(conj(empty(b) 8 6)) vec(conj(sorted-set(2 1) 1.0)))\n";
        let ysc = Ys::open().unwrap().eval(clj).unwrap();
        assert_eq!(ysc, serde_json::json!([[0, 1, 3, 4, 5], [6, 8], [1, 2]]));
    }
}
