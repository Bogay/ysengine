//! YS source in, JSON out, on ysc: what the engine asks of a YS runtime.
//!
//! The Rust YS front end (`ys-front`) compiles the YS to Clojure and ysc
//! runs it. The desktop engine (src/ysc_backend.rs) and the browser
//! (web/ysc) both go through [`Instance`], so they compile, run and report
//! errors alike.

use serde_json::Value as Json;
use std::collections::HashMap;
pub use ysc;
use ysc::value::{from_json, to_json};

/// One runtime instance: its own names, kept between calls (as libys keeps
/// definitions between calls).
pub struct Instance {
    rt: ysc::Runtime,
    /// Where the functions of the last program that defined any are
    /// (name -> 1-based line in that program). The engine loads a game once
    /// and then runs small programs or calls each tick, so an error raised
    /// in `update` during a tick still names the line of `update`.
    defs: HashMap<String, usize>,
    game_src: Option<String>,
    tick_src: Option<String>,
}

impl Default for Instance {
    fn default() -> Self {
        Self::new()
    }
}

/// How long one eval (a load, a hot reload, the Code tool) may run, and one
/// call (a tick), before the runtime stops it as an endless loop. Without
/// this a loop would freeze the engine, or in the browser the whole tab.
pub const EVAL_LIMIT_MS: f64 = 20_000.0;
pub const CALL_LIMIT_MS: f64 = 5_000.0;

impl Instance {
    pub fn new() -> Instance {
        Instance {
            rt: ysc::Runtime::new(),
            defs: HashMap::new(),
            game_src: None,
            tick_src: None,
        }
    }

    /// Compile a YS program and run it; its value as JSON.
    pub fn eval(&mut self, src: &str) -> Result<Json, String> {
        self.eval_within(src, EVAL_LIMIT_MS)
    }

    /// `eval` with a time limit of `ms` (the desktop runs ticks as evals:
    /// they get `CALL_LIMIT_MS`, as `call` does in the browser).
    pub fn eval_within(&mut self, src: &str, ms: f64) -> Result<Json, String> {
        let defs = defn_lines(src);
        let has_fns = defs.values().any(|d| d.function) || self.game_src.is_none();
        let file_key = if has_fns { "ys" } else { "ys-eval" };
        let (clj, spans) = compile_spanned(src, file_key)?;
        if has_fns {
            self.defs = defs.into_iter().map(|(k, d)| (k, d.line)).collect();
            self.game_src = Some(src.to_string());
        } else {
            self.tick_src = Some(src.to_string());
        }
        let r = ysc::eval::with_time_limit(ms, || self.rt.load_spanned(file_key, &clj, &spans));
        match r {
            Ok(v) => Ok(to_json(&v)),
            Err(e) => Err(self.format_ysc_error(&e)),
        }
    }

    /// Call a global function with ysc values directly, without JSON conversion.
    pub fn call_values(&mut self, name: &str, args: &[ysc::value::Value]) -> Result<ysc::value::Value, String> {
        match ysc::eval::with_time_limit(CALL_LIMIT_MS, || self.rt.call(name, args)) {
            Ok(v) => Ok(v),
            Err(e) => Err(self.format_ysc_error(&e)),
        }
    }

    /// Call a global function with JSON arguments, without compiling any YS.
    pub fn call(&mut self, name: &str, args: &[Json]) -> Result<Json, String> {
        let args: Vec<_> = args.iter().map(from_json).collect();
        self.call_values(name, &args).map(|v| to_json(&v))
    }

    /// What `say`, `out` and `println` wrote since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        self.rt.take_log()
    }

    fn format_ysc_error(&self, e: &ysc::Error) -> String {
        if let Some(loc) = e.at.first().filter(|l| l.line > 0) {
            let src = match loc.file.as_str() {
                "ys" => self.game_src.as_deref(),
                "ys-eval" => self.tick_src.as_deref(),
                _ => None,
            };
            format_error(&loc.file, loc.line, loc.col, &e.message, src, &e.at, e.more)
        } else {
            format_error("", 0, 0, &e.message, None, &e.at, e.more)
        }
    }
}

/// The runtime's name and version: `ysc <crate version>` (compiled-code
/// keys, the online version gate).
pub fn version() -> String {
    format!("ysc {}", ysc::VERSION)
}

/// YS to Clojure, one line of Clojure per line of each document's code, with
/// the line map ysc wants: each Clojure line points at the YS line its
/// document starts on.
pub fn compile(src: &str) -> Result<(String, Vec<(String, u32)>), String> {
    let blocks = ys_front::compile_blocks(src).map_err(|e| match e.mark {
        // "L<line>.C<column>", as the engine's errors name places (the
        // editor's Code tool goes to it; the engines map it to the file).
        // go-yaml's messages already name the place.
        Some(_) if e.message.contains(" at L") => e.message,
        Some(m) => format!("{} at L{}.C{}", e.message, m.line + 1, m.column + 1),
        None => e.message,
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
pub fn compile_spanned(src: &str, file: &str) -> Result<(String, Vec<ysc::SpanEntry>), String> {
    let blocks = ys_front::compile_blocks_mapped(src).map_err(|e| {
        if let Some(m) = e.mark {
            format_error(file, m.line + 1, m.column + 1, &e.message, Some(src), &[], 0)
        } else {
            e.message
        }
    })?;
    let mut clj = String::new();
    let mut spans = Vec::new();
    for b in &blocks {
        let base = clj.len() as u32;
        for &(off, sp) in &b.spans {
            spans.push(ysc::SpanEntry {
                clj_offset: base + off,
                file: file.to_string(),
                line: sp.start.line + 1,
                col: sp.start.column + 1,
            });
        }
        clj.push_str(&b.code);
        clj.push('\n');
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
    stack: &[ysc::Location],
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

/// A ysc error as text: the message, then each call site it passed, as
/// "in update, calling add+ (L12)". The front end's line map knows only the
/// line a document starts on, so a site names the line of the `defn` of the
/// function it is in (`defs`, from [`defn_lines`] of the program that
/// defined it).
pub fn describe(e: &ysc::Error, defs: &HashMap<String, usize>) -> String {
    let mut out = e.message.clone();
    for l in &e.at {
        out.push_str("\n  ");
        match (l.func.as_str(), l.callee.as_str()) {
            ("", "") => out.push_str("at top level"),
            ("", c) => out.push_str(&format!("calling {c}")),
            (f, "") => out.push_str(&format!("in {f}")),
            (f, c) => out.push_str(&format!("in {f}, calling {c}")),
        }
        if let Some(n) = defs.get(&l.func) {
            out.push_str(&format!(" (L{n})"));
        }
    }
    if e.more > 0 {
        out.push_str(&format!("\n  ... {} more", e.more));
    }
    out
}

/// Where a top-level definition is: its 1-based line, and whether it is a
/// function (`defn`, `defn-`, `defmacro`) or a value (`name =:`).
struct Def {
    line: usize,
    function: bool,
}

/// The names defined at the top of `src` (`defn name`, `defn- name`,
/// `defmacro name`, `name =:`), the first place of each.
fn defn_lines(src: &str) -> HashMap<String, Def> {
    let mut out = HashMap::new();
    for (i, line) in src.lines().enumerate() {
        let def = ["defn ", "defn- ", "defmacro "]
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
        assert!(ys.call("nope", &[]).unwrap_err().contains("nope"));
        let v = ys
            .eval("!ys-0\n=>: !clj |\n  (ys.v0.json/load \"{\\\"a\\\": [1, 2.5, null]}\")\n")
            .unwrap();
        assert_eq!(v, json!({"a": [1, 2.5, null]}));
    }

    #[test]
    fn errors_name_the_function_and_its_line() {
        let mut ys = Instance::new();
        let src = "!ys-0\ndefn init(env): hash-map()\n\ndefn step(x):\n  x + nil\n=>: step(1)\n";
        let e = ys.eval(src).unwrap_err();
        assert!(e.starts_with("ys:5:3:"), "{e}");
        assert!(e.contains("5 |   x + nil"), "{e}");
        assert!(e.contains("  |   ^"), "{e}");
        assert!(e.contains("in step, calling add+ (ys:5:3)"), "{e}");
        let e = ys.eval("!ys-0\na: b: c\n").unwrap_err();
        assert!(e.starts_with("ys-eval:2:5:"), "{e}");
        assert!(e.contains("2 | a: b: c"), "{e}");
        // One position, not go-yaml's plus ours.
        let e = ys.eval("!ys-0\ndefn init(env): {\"t\" 0}\n").unwrap_err();
        assert_eq!(e.matches(" at L").count(), 1, "{e}");
    }

    /// The engine loads a game once, then runs it a tick at a time with
    /// small programs and calls: an error then still names the line of the
    /// function it happened in, in the game's source.
    #[test]
    fn errors_during_a_tick_name_the_line_in_the_loaded_game() {
        let mut ys = Instance::new();
        let game = "!ys-0\nlimit =: 3\n\ndefn update(s):\n  s + nil\n";
        ys.eval(game).unwrap();
        let e = ys.eval("!ys-0\n=>: update(1)\n").unwrap_err();
        assert!(e.starts_with("ys:5:3:"), "{e}");
        assert!(e.contains("5 |   s + nil"), "{e}");
        assert!(e.contains("in update, calling add+ (ys:5:3)"), "{e}");
        let e = ys.call("update", &[json!(1)]).unwrap_err();
        assert!(e.starts_with("ys:5:3:"), "{e}");
        assert!(e.contains("in update, calling add+ (ys:5:3)"), "{e}");
        // A program that defines only values keeps the game's lines.
        ys.eval("!ys-0\nfonts =:: {}\n").unwrap();
        let e = ys.call("update", &[json!(1)]).unwrap_err();
        assert!(e.starts_with("ys:5:3:"), "{e}");
        assert!(e.contains("(ys:5:3)"), "{e}");
    }

    #[test]
    fn compile_error_formats_snippet_and_caret() {
        let mut ys = Instance::new();
        let e = ys.eval("!ys-0\na: b: c\n").unwrap_err();
        assert!(e.starts_with("ys:2:5:"), "{e}");
        assert!(e.contains("2 | a: b: c"), "{e}");
        assert!(e.contains("  |     ^"), "{e}");

        let mut ys2 = Instance::new();
        let e = ys2.eval("!ys-0\nh::pick =: 1\n").unwrap_err();
        assert!(e.starts_with("ys:2:"), "{e}");
        assert!(e.contains("2 | h::pick =: 1"), "{e}");
    }
}
