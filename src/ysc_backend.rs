//! The ysc runtime (crates/ysc) behind the same `eval(YS) -> JSON` call the
//! engine makes on libys: the Rust YS front end (crates/ys-front) compiles
//! the YS to Clojure and ysc runs it. Each `Ys` gets its own instance, so
//! games (and the games an editor hosts) never see each other's names,
//! which libys can't do.
//!
//! See the project's `ys-compiler/design.md`, and `--runtime` in the README.

use crate::ys::YsError;
use serde_json::Value;
use std::cell::RefCell;

/// ysc's evaluator recurses on the native stack. Its depth budget
/// (`ysc::eval::STACK_BUDGET`) is sized for at least 8 MB, which the main
/// thread has but test and helper threads don't, so every call runs on a
/// stack of its own this big (only touched pages cost memory).
const STACK: usize = 32 << 20;

pub struct Ysc {
    rt: RefCell<ysc::Runtime>,
}

impl Ysc {
    pub fn new() -> Ysc {
        Ysc { rt: RefCell::new(on_big_stack(ysc::Runtime::new)) }
    }

    /// The runtime's version, part of compiled-code keys and the online
    /// version gate: `ysc <crate version>`.
    pub fn version() -> String {
        format!("ysc {}", ysc::VERSION)
    }

    /// Compile a YS program and run it; its value as JSON.
    pub fn eval(&self, src: &str) -> Result<Value, YsError> {
        let (clj, lines) = compile(src)?;
        let mut rt = self.rt.borrow_mut();
        let r = on_big_stack(|| rt.load_mapped("ys", &clj, &lines).map(|v| ysc::value::to_json(&v)));
        r.map_err(|e| YsError(describe(&e, src)))
    }
}

/// Run `f` on a stack of [`STACK`] bytes.
pub fn on_big_stack<R>(f: impl FnOnce() -> R) -> R {
    stacker::grow(STACK, f)
}

/// YS to Clojure, one line of Clojure per line of each document's code, with
/// the line map ysc wants: each Clojure line points at the YS line its
/// document starts on.
pub fn compile(src: &str) -> Result<(String, Vec<(String, u32)>), YsError> {
    let blocks = ys_front::compile_blocks(src).map_err(|e| {
        YsError(match e.mark {
            // "L<line>.C<column>", as the engine's errors name places (the
            // editor's Code tool goes to it; game::SourceMap::fix maps it).
            // go-yaml's messages already name the place.
            Some(_) if e.message.contains(" at L") => e.message,
            Some(m) => format!("{} at L{}.C{}", e.message, m.line + 1, m.column + 1),
            None => e.message,
        })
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

/// A ysc error as text: the message, then each call site it passed, as
/// "in update, calling add+ (L12)". The front end's line map knows only the
/// line a document starts on, so a site names the line of the `defn` of the
/// function it is in, found in the source.
pub fn describe(e: &ysc::Error, src: &str) -> String {
    let mut out = e.message.clone();
    for l in &e.at {
        out.push_str("\n  ");
        match (l.func.as_str(), l.callee.as_str()) {
            ("", "") => out.push_str("at top level"),
            ("", c) => out.push_str(&format!("calling {c}")),
            (f, "") => out.push_str(&format!("in {f}")),
            (f, c) => out.push_str(&format!("in {f}, calling {c}")),
        }
        if let Some(n) = defn_line(src, &l.func) {
            out.push_str(&format!(" (L{n})"));
        }
    }
    if e.more > 0 {
        out.push_str(&format!("\n  ... {} more", e.more));
    }
    out
}

/// The 1-based line where `name` is defined at the top of `src`
/// (`defn name`, `defn- name`, `defmacro name`, `name =:`).
fn defn_line(src: &str, name: &str) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    let ends = |rest: &str| rest.is_empty() || rest.starts_with(['(', ' ', ':']);
    src.lines().position(|line| {
        ["defn ", "defn- ", "defmacro "].iter().any(|p| {
            line.strip_prefix(p).and_then(|r| r.strip_prefix(name)).is_some_and(ends)
        }) || line.strip_prefix(name).is_some_and(|r| r.starts_with(" =:"))
    })
    .map(|i| i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_ys_to_json() {
        let ys = Ysc::new();
        assert_eq!(ys.eval("!ys-0\ndefn add(a b): a + b\n=>: add(40 2)\n").unwrap(), serde_json::json!(42));
        // Definitions stay for later calls, as with libys.
        assert_eq!(ys.eval("!ys-0\n=>: add(1 2)\n").unwrap(), serde_json::json!(3));
        let v = ys.eval("!ys-0\n=>: !clj |\n  (ys.v0.json/load \"{\\\"a\\\": [1, 2.5, null]}\")\n").unwrap();
        assert_eq!(v, serde_json::json!({"a": [1, 2.5, null]}));
    }

    #[test]
    fn instances_are_isolated() {
        let a = Ysc::new();
        let b = Ysc::new();
        a.eval("!ys-0\ndefn only-here(): 1\n").unwrap();
        assert!(b.eval("!ys-0\n=>: only-here()\n").is_err());
    }

    #[test]
    fn errors_name_the_function_and_its_line() {
        let ys = Ysc::new();
        let src = "!ys-0\ndefn init(env): hash-map()\n\ndefn step(x):\n  x + nil\n=>: step(1)\n";
        let e = ys.eval(src).unwrap_err().0;
        assert!(e.contains("in step, calling add+ (L4)"), "{e}");
        let e = ys.eval("!ys-0\na: b: c\n").unwrap_err().0;
        assert!(e.contains(" at L"), "{e}");
        // One position, not go-yaml's plus ours.
        let e = ys.eval("!ys-0\ndefn init(env): {\"t\" 0}\n").unwrap_err().0;
        assert_eq!(e.matches(" at L").count(), 1, "{e}");
    }

    #[test]
    fn deep_recursion_throws_instead_of_crashing() {
        let ys = Ysc::new();
        let e = ys.eval("!ys-0\ndefn down(n): if(zero?(n) 0 inc(down(dec(n))))\n=>: down(100000)\n").unwrap_err().0;
        assert!(e.contains("stack overflow"), "{e}");
        assert_eq!(ys.eval("!ys-0\n=>: down(500)\n").unwrap(), serde_json::json!(500));
    }
}
