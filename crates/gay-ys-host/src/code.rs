//! Code tooling for the editor's Code tool (and `gay edit --cmd`):
//! problems (lint), completions and where a name is defined, worked out from
//! a game's YS without running it.
//!
//! Each file goes through the same front end as a load (`gay-ys-front`), then
//! its Clojure is read by ysc's reader and walked with ysc's own built-in
//! macros, so names resolve as they would at run time: locals (fn params,
//! `x =:` lets, loop and catch names), the game's top-level definitions (in
//! all its files), the prelude's, and clojure.core / ys::std. Positions come
//! from the front end's span table (each Clojure `(` maps to a YS line and
//! column); a name inside a form is then found on its YS line.
//!
//! The problems:
//! - `syntax`: the file doesn't compile (the front end's message and place),
//!   or a built-in macro refuses a form (`for needs a vector`).
//! - `unknown`: a name that nothing defines.
//! - `arity`: a call to a function the game or the prelude defines with a
//!   number of arguments none of its arities takes.
//! - `unused`: a local (`x =: ...`) that nothing reads.
//! - `shadow`: a top-level definition that replaces a clojure.core name (a
//!   known trap: defining `list` breaks code that calls `list`), or, in a
//!   game, a prelude function.
//! - `duplicate`: two files of the game define the same name.
//! - `layout` (only when a `lint` request asks with `layout`): how the text is
//!   laid out, not what it means: trailing spaces or tabs, CRLF line ends, a
//!   missing final newline, blank lines at the end, and lines longer than
//!   `max-line` characters when it is given. `gay lint` asks for them.
//!
//! The desktop (crates/gay-core/src/files.rs) and the browser (web/engine) both answer the
//! editor's `{"fs" "code" ...}` requests with [`request`], so both see the
//! same results. Analyses are cached by file text.

use serde_json::{Value as Json, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use gay_ys::value::Value;

mod defscript;

/// The path the prelude goes by in answers (its text is `prelude`'s answer).
pub const PRELUDE_FILE: &str = "prelude.ys";

/// The game's lint configuration (crate::rules), where its problems go.
pub const LINT_FILE: &str = "lint.yaml";

/// Names the engine defines for a game outside the prelude: the plugins
/// line (`engine-plugins`), the fonts the engine measured, and the driver.
const ENGINE_NAMES: &[&str] = &["engine-plugins", "engine-fonts"];

/// clojure.core names a game defines on purpose: the engine calls them.
const ENTRY_POINTS: &[&str] = &["update"];

/// The special forms ysc's compiler knows (eval.rs `compile_list`).
const SPECIALS: &[&str] = &[
    "quote", "if", "do", "let*", "loop*", "fn*", "recur", "def", "defonce", "throw", "try", "catch",
    "finally", "var", "defmacro", "set!", "&",
];

/// The macros ysc expands itself (macros.rs `expand`).
const MACROS: &[&str] = &[
    "defn", "defn-", "fn", "let", "loop", "when", "when-not", "if-not", "cond", "condf", "condp",
    "case", "and", "or", "if-let", "when-let", "if-some", "when-some", "->", "->>", "for", "doseq",
    "dotimes", "declare", "comment", "+++", "ns", "require", "in-ns", "refer-clojure", "letfn",
];

#[derive(Clone, Debug)]
struct Def {
    name: String,
    file: String,
    line: u32,
    col: u32,
    kind: &'static str,
    /// (fixed parameters, takes more) per arity; empty for a non-function.
    arities: Vec<(usize, bool)>,
    sig: String,
    doc: String,
}

#[derive(Clone, Debug)]
struct Ref {
    name: String,
    line: u32,
    col: u32,
    /// The number of arguments, when the name is called.
    argc: Option<usize>,
    /// Inside a call to these (global) names: a user macro's arguments are
    /// not code.
    within: Rc<[Rc<str>]>,
}

#[derive(Clone, Debug)]
struct Local {
    name: String,
    line: u32,
    col: u32,
    /// The lines it is seen on.
    from: u32,
    to: u32,
    used: bool,
    /// Bound by a let (`x =:`), not a parameter.
    is_let: bool,
}

#[derive(Clone, Debug)]
struct Problem {
    file: String,
    line: u32,
    col: u32,
    end: u32,
    severity: &'static str,
    kind: &'static str,
    msg: String,
    /// The rule's id when the kind doesn't say it alone ("" otherwise).
    rule: &'static str,
}

impl Problem {
    /// The rule that found it: a kebab-case id, the name a lint
    /// configuration will allow or deny it by. A kind is a group of them.
    fn rule(&self) -> &'static str {
        match (self.rule, self.kind) {
            (r, _) if !r.is_empty() => r,
            (_, "unknown") => "unknown-name",
            (_, "arity") => "wrong-arity",
            (_, "unused") => "unused-local",
            (_, "duplicate") => "duplicate-def",
            (_, k) => k,
        }
    }

    fn json(&self) -> Json {
        let group = crate::rules::rule(self.rule()).map_or("", |r| r.group);
        json!({"file": self.file, "line": self.line, "col": self.col, "end": self.end,
               "severity": self.severity, "kind": self.kind, "rule": self.rule(), "group": group, "msg": self.msg})
    }
}

/// What one file defines, refers to and binds.
#[derive(Default, Debug)]
struct FileInfo {
    defs: Vec<Def>,
    refs: Vec<Ref>,
    locals: Vec<Local>,
    problems: Vec<Problem>,
    /// The keys of a `defn config()` returning a literal map, each at its
    /// line and column (the engine's `unknown-config-key`).
    config: Vec<(String, u32, u32)>,
    /// The Clojure the file compiles to and where its lists start in the
    /// file (offset to line and column), for lint.yaml's custom rules.
    clj: String,
    places: HashMap<usize, (u32, u32)>,
    /// Its `defscript`s, for the `scripts` op (code/defscript.rs).
    scripts: Vec<Json>,
    /// The calls in its defshader bodies: name, line, first and last column.
    shader_calls: Vec<(String, u32, u32, u32)>,
    /// The names its `defshader-fn`s define.
    shader_fns: Vec<String>,
    /// The calls a shader may make (the prelude's `sh-known-names`).
    shader_known: Vec<String>,
}

// ---- reading one file

thread_local! {
    /// The runtime whose built-in macros and core names the analysis uses
    /// (never runs game code).
    /// The native plugins' functions are core names too (`crate::plugins`).
    static RT: gay_ys::Runtime = {
        let mut rt = gay_ys::Runtime::new();
        crate::plugins::install(&mut rt);
        rt
    };
    static CORE: HashSet<String> = RT.with(|rt| {
        let mut s: HashSet<String> = rt.core_names().into_iter().collect();
        s.extend(SPECIALS.iter().chain(MACROS).map(|x| x.to_string()));
        s
    });
    /// The namespaces of the core names (clojure.string, ...).
    static CORE_NS: HashSet<String> = CORE.with(|c| c.iter().filter_map(|n| n.split_once('/').map(|(ns, _)| ns.to_string())).collect());
    /// clojure.core's names for completion, sorted.
    static CORE_SORTED: Vec<String> = {
        let mut v: Vec<String> = CORE.with(|c| c.iter().filter(|n| !n.contains('/') && !n.contains("__") && *n != "&").cloned().collect());
        v.sort();
        v
    };
    static CACHE: RefCell<HashMap<(String, u64), Rc<FileInfo>>> = RefCell::new(HashMap::new());
    /// lint.yaml's `lint-as` for the lint running now (rules.rs): a macro
    /// the walk reads as the built-in form it names.
    static LINT_AS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// `[[path, text] ...]` from a request.
fn pairs(v: Option<&Json>) -> Vec<(String, String)> {
    v.and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string())))
        .collect()
}

fn text_hash(t: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

/// A file's analysis, from the cache when its text was seen before.
fn file_info(path: &str, text: &str) -> Rc<FileInfo> {
    let key = (path.to_string(), text_hash(text) ^ LINT_AS.with(|m| text_hash(&format!("{:?}", m.borrow()))));
    if let Some(i) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return i;
    }
    let info = Rc::new(analyze_file(path, text));
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 256 {
            c.clear();
        }
        c.insert(key, info.clone());
    });
    info
}

pub(crate) fn is_core(name: &str) -> bool {
    CORE.with(|c| c.contains(name))
}

/// Where a line's code ends: at a `#` comment outside a string.
fn code_end(line: &[char]) -> usize {
    let mut in_str = false;
    let mut i = 0;
    while i < line.len() {
        match line[i] {
            '\\' if in_str => i += 1,
            '"' => in_str = !in_str,
            '#' if !in_str && (i == 0 || line[i - 1].is_whitespace()) => return i,
            _ => {}
        }
        i += 1;
    }
    line.len()
}

/// Characters that can be part of a YS name.
fn name_char(c: char) -> bool {
    c.is_alphanumeric() || "-_?!*+<>'$%&".contains(c)
}

struct Walker<'a> {
    file: &'a str,
    lines: Vec<Vec<char>>,
    /// Lines of `lines` above the file's own (a `!ys-0` the prelude lacks).
    shift: u32,
    /// List (by its items' address) -> YS line and column.
    at: HashMap<usize, (u32, u32)>,
    pos: (u32, u32),
    /// Where the next local's name is looked for: the start of the fn it
    /// is in, then after the last one found (lets come in source order,
    /// and the same name is often bound again: `st =: ...` lines).
    cursor: (u32, u32),
    /// Lines (0-based) before this were taken by definitions found.
    def_cursor: u32,
    max_line: u32,
    scope: Vec<usize>,
    /// Inside a fn or a let (top-level defs are only seen outside).
    depth: usize,
    within: Rc<[Rc<str>]>,
    info: FileInfo,
}

impl Walker<'_> {
    /// Where name is written, at or after the current position (else the
    /// current position): line and first and last column, 1-based.
    fn find(&self, name: &str) -> (u32, u32, u32) {
        self.find_from(name, self.pos, false).unwrap_or((self.pos.0, self.pos.1, self.pos.1))
    }

    /// Where name is first written at or after (line, col); with bound,
    /// only as `name =:` (a let in YS).
    fn find_from(&self, name: &str, (l0, c0): (u32, u32), bound: bool) -> Option<(u32, u32, u32)> {
        let word: Vec<char> = name.chars().collect();
        let n = word.len();
        for li in l0..(l0 + 40).min(self.lines.len() as u32 + 1) {
            let Some(line) = self.lines.get(li as usize - 1) else { break };
            // Not past the top-level form the search started in.
            if li > l0 && line.first().is_some_and(|c| !c.is_whitespace() && *c != '#') {
                break;
            }
            let from = if li == l0 { (c0 as usize).saturating_sub(1) } else { 0 };
            let line = &line[..code_end(line)];
            if line.len() < n || from > line.len() - n {
                continue;
            }
            for i in from..=(line.len() - n) {
                if line[i..i + n] == word[..]
                    && (i == 0 || !name_char(line[i - 1]))
                    && line.get(i + n).is_none_or(|c| !name_char(*c))
                    && (!bound || line[i + n..].starts_with(&[' ', '=', ':']))
                {
                    return Some((li, i as u32 + 1, (i + n) as u32));
                }
            }
        }
        None
    }

    fn here(&self, line: u32) -> u32 {
        line.saturating_sub(self.shift).max(1)
    }

    fn problem(&mut self, line: u32, col: u32, end: u32, severity: &'static str, kind: &'static str, msg: String) {
        let line = self.here(line);
        self.info.problems.push(Problem { file: self.file.to_string(), line, col, end, severity, kind, msg, rule: "" });
    }

    fn local(&mut self, name: &str, is_let: bool) {
        if name == "&" {
            return;
        }
        let found = if is_let { self.find_from(name, self.cursor, true) } else { None };
        // Only a let the YS writes (`x =:`) is checked for use: names in a
        // destructuring pattern ([a ks]) or a macro's own lets are not.
        let is_let = found.is_some();
        let (line, col, end) = found
            .or_else(|| self.find_from(name, self.cursor, false))
            .unwrap_or((self.cursor.0, self.cursor.1, self.cursor.1));
        if found.is_some() || !is_let {
            self.cursor = (line, end + 1);
        }
        let line = self.here(line);
        self.scope.push(self.info.locals.len());
        self.info.locals.push(Local { name: name.to_string(), line, col, from: line, to: line, used: false, is_let });
    }

    fn lookup(&mut self, name: &str) -> bool {
        for &i in self.scope.iter().rev() {
            if self.info.locals[i].name == name {
                self.info.locals[i].used = true;
                return true;
            }
        }
        false
    }

    /// Close the scope back to mark, the locals seen to the last line walked.
    fn close(&mut self, mark: usize) {
        let to = self.here(self.max_line);
        for &i in &self.scope[mark..] {
            let l = &mut self.info.locals[i];
            l.to = l.to.max(to);
        }
        self.scope.truncate(mark);
    }

    fn sym(&mut self, name: &str, argc: Option<usize>) {
        if self.lookup(name) || name == "&" {
            return;
        }
        let (line, col, _) = self.find(name);
        let line = self.here(line);
        self.info.refs.push(Ref { name: name.to_string(), line, col, argc, within: self.within.clone() });
    }

    fn walk_all(&mut self, xs: &[Value]) {
        for x in xs {
            self.walk(x);
        }
    }

    fn walk(&mut self, v: &Value) {
        match v {
            Value::Sym(s) => self.sym(s, None),
            Value::Vec(xs) => {
                for x in xs.iter() {
                    self.walk(x);
                }
            }
            Value::Map(m) => {
                for (k, x) in m.iter() {
                    self.walk(k);
                    self.walk(x);
                }
            }
            Value::Set(s) => {
                for x in s.iter() {
                    self.walk(x);
                }
            }
            Value::List(l) => {
                let saved = self.pos;
                if let Some(&p) = self.at.get(&(Rc::as_ptr(&l.items) as usize)) {
                    self.pos = p;
                    self.max_line = self.max_line.max(p.0);
                }
                self.list(l.as_slice());
                self.pos = saved;
            }
            _ => {}
        }
    }

    fn list(&mut self, f: &[Value]) {
        let Some(head) = f.first() else { return };
        let h = match head {
            Value::Sym(h) => h.to_string(),
            _ => {
                self.walk_all(f);
                return;
            }
        };
        // `lint-as: {my-defsystem: defn}`: walked as that form, so the names
        // it defines and binds are checked like a defn's.
        if !self.scope.iter().any(|&i| self.info.locals[i].name == h)
            && let Some(to) = LINT_AS.with(|m| m.borrow().iter().find(|(k, _)| *k == h).map(|(_, t)| t.clone()))
        {
            let mut g = f.to_vec();
            g[0] = Value::sym(&to);
            // `my-defsystem name(a b): body` compiles to `(my-defsystem (name a b) body)`:
            // as a defn that is `(defn name [a b] body)`.
            if matches!(to.as_str(), "defn" | "defn-")
                && let Some(Value::List(ref sig)) = g.get(1).cloned()
                && let Some(name @ Value::Sym(_)) = sig.as_slice().first()
            {
                g[1] = name.clone();
                g.insert(2, Value::vec(sig.as_slice()[1..].to_vec()));
            }
            return self.list(&g);
        }
        if self.lookup(&h) {
            self.walk_all(&f[1..]);
            return;
        }
        let name = gay_ys::eval::canonical_name(&h).to_string();
        match name.as_str() {
            "quote" | "var" | "comment" => return,
            "if" | "do" | "recur" | "throw" | "set!" => return self.walk_all(&f[1..]),
            "def" | "defonce" => return self.def(f),
            "defmacro" => {
                if self.depth == 0
                    && let Some(n) = f.get(1).and_then(Value::as_sym)
                {
                    let n = n.to_string();
                    let _ = self.add_def(&n, "macro", Vec::new(), Vec::new());
                }
                return;
            }
            "let*" | "loop*" => return self.let_form(f),
            "fn*" => return self.fn_form(f),
            "try" => return self.try_form(f),
            "defscript" => return self.defscript(f),
            _ => {}
        }
        if MACROS.contains(&name.as_str()) {
            let r = RT.with(|rt| rt.with_env(|| gay_ys::macros::expand(&name, f)));
            match r {
                Ok(Some(x)) => return self.walk(&x),
                Ok(None) => {}
                Err(e) => {
                    let (line, col, end) = self.find(&h);
                    self.problem(line, col, end, "error", "syntax", format!("{h}: {e}"));
                    return;
                }
            }
        }
        if matches!(name.as_str(), "defshader" | "defshader-vertex" | "defshader-fn") {
            self.shader_form(&name, f);
        }
        // A call of a global: its arguments are walked inside it (a macro
        // the game or the prelude defines turns out to be one later).
        self.sym(&h, Some(f.len() - 1));
        let outer = self.within.clone();
        let mut w: Vec<Rc<str>> = outer.iter().cloned().collect();
        w.push(Rc::from(h.as_str()));
        self.within = w.into();
        self.walk_all(&f[1..]);
        self.within = outer;
    }

    /// `defshader name(args): body` and the like: note the calls in the
    /// body (checked against the shader's known calls by the project) and
    /// the name a `defshader-fn` defines.
    fn shader_form(&mut self, head: &str, f: &[Value]) {
        if head == "defshader-fn"
            && let Some(Value::List(sig)) = f.get(1)
            && let Some(n) = sig.as_slice().first().and_then(Value::as_sym)
        {
            self.info.shader_fns.push(n.to_string());
        }
        let saved = self.pos;
        for x in f.iter().skip(2) {
            self.shader_calls(x);
        }
        self.pos = saved;
    }

    fn shader_calls(&mut self, v: &Value) {
        match v {
            Value::Vec(xs) => xs.iter().for_each(|x| self.shader_calls(x)),
            Value::List(l) => {
                let saved = self.pos;
                if let Some(&p) = self.at.get(&(Rc::as_ptr(&l.items) as usize)) {
                    self.pos = p;
                }
                let f = l.as_slice();
                match f.first() {
                    Some(Value::Sym(h)) if &**h == "quote" => {}
                    Some(Value::Sym(h)) => {
                        let h = h.to_string();
                        let (line, col, end) = self.find(&h);
                        let line = self.here(line);
                        // A reduce's fn: its parameters are not calls.
                        let skip = if h == "fn" { 2 } else { 1 };
                        self.info.shader_calls.push((h, line, col, end));
                        f.iter().skip(skip).for_each(|x| self.shader_calls(x));
                    }
                    _ => f.iter().for_each(|x| self.shader_calls(x)),
                }
                self.pos = saved;
            }
            _ => {}
        }
    }

    fn def(&mut self, f: &[Value]) {
        let Some(n) = f.get(1).and_then(Value::as_sym).map(str::to_string) else {
            return self.walk_all(&f[1..]);
        };
        if n == "sh-known-names"
            && let Some(Value::Str(t)) = f.get(2)
        {
            self.info.shader_known = t.split_whitespace().map(str::to_string).collect();
        }
        if self.depth == 0 {
            let x = f.get(2).map(expand_head).unwrap_or(Value::Nil);
            let (kind, ar, params) = match fn_clauses(&x) {
                Some(cl) => {
                    let ar = cl.iter().map(|(p, _)| arity(p)).collect();
                    let ps = cl.iter().map(|(p, _)| p.clone()).collect();
                    ("defn", ar, ps)
                }
                None => ("def", Vec::new(), Vec::new()),
            };
            let at = self.add_def(&n, kind, ar, params);
            // Its body is looked for from its own line (a defn's list may
            // have no span of its own).
            let saved = self.pos;
            if at.0 > self.pos.0 {
                self.pos = (at.0, 1);
            }
            if let Some(x) = f.get(2) {
                self.walk(x);
            }
            self.pos = saved;
        } else {
            self.walk_all(&f[2..]);
        }
    }

    /// Where a top-level definition of name starts: a line `defn name`,
    /// `defn- name`, `defmacro name` or `name =:`, after the last one found.
    fn find_def(&mut self, name: &str) -> (u32, u32) {
        let from = self.def_cursor as usize;
        for (i, l) in self.lines.iter().enumerate().skip(from) {
            let t: String = l.iter().collect();
            for p in ["defn ", "defn- ", "defmacro ", "defonce ", ""] {
                if let Some(r) = t.strip_prefix(p)
                    && let Some(after) = r.strip_prefix(name)
                    && after.chars().next().is_none_or(|c| !name_char(c))
                    && (!p.is_empty() || after.starts_with(" =:"))
                {
                    self.def_cursor = i as u32 + 1;
                    return (i as u32 + 1, (p.len() + 1) as u32);
                }
            }
        }
        let (line, col, _) = self.find(name);
        (line, col)
    }

    /// Note a top-level definition; its place (unshifted line, column).
    fn add_def(&mut self, name: &str, kind: &'static str, arities: Vec<(usize, bool)>, params: Vec<Vec<String>>) -> (u32, u32) {
        let (line, col) = self.find_def(name);
        let at = (line, col);
        let text: String = self.lines.get(line as usize - 1).map(|l| l.iter().collect()).unwrap_or_default();
        let sig = signature(name, &text, kind, &params);
        let doc = doc_above(&self.lines, line as usize - 1);
        let line = self.here(line);
        self.info.defs.push(Def { name: name.to_string(), file: self.file.to_string(), line, col, kind, arities, sig, doc });
        at
    }

    fn let_form(&mut self, f: &[Value]) {
        let bs: Vec<Value> = match f.get(1) {
            Some(Value::Vec(v)) => v.iter().cloned().collect(),
            _ => return self.walk_all(&f[1..]),
        };
        let mark = self.scope.len();
        self.depth += 1;
        for p in bs.chunks(2) {
            if let Some(x) = p.get(1) {
                self.walk(x);
            }
            if let Some(n) = p[0].as_sym() {
                let n = n.to_string();
                self.local(&n, true);
            }
        }
        self.walk_all(&f[2..]);
        self.depth -= 1;
        self.close(mark);
    }

    fn fn_form(&mut self, f: &[Value]) {
        let outer_cursor = self.cursor;
        self.cursor = self.pos;
        let mark = self.scope.len();
        self.depth += 1;
        let mut rest = &f[1..];
        if let Some(n) = rest.first().and_then(Value::as_sym) {
            // A named fn inside code sees its own name; a defn's (at the
            // top) is the global, so calls to it are checked.
            if self.depth > 1 {
                let n = n.to_string();
                self.local(&n, false);
                if let Some(&i) = self.scope.last() {
                    self.info.locals[i].used = true;
                }
            }
            rest = &rest[1..];
        }
        let clauses: Vec<Vec<Value>> = if matches!(rest.first(), Some(Value::Vec(_))) {
            vec![rest.to_vec()]
        } else {
            rest.iter().filter_map(|c| if let Value::List(l) = c { Some(l.as_slice().to_vec()) } else { None }).collect()
        };
        for c in clauses {
            let m = self.scope.len();
            if let Some(Value::Vec(ps)) = c.first() {
                for p in ps.iter() {
                    if let Some(n) = p.as_sym() {
                        let n = n.to_string();
                        self.local(&n, false);
                    }
                }
            }
            self.walk_all(&c[1..]);
            self.close(m);
        }
        self.depth -= 1;
        self.close(mark);
        self.cursor = outer_cursor.max(self.cursor);
    }

    fn try_form(&mut self, f: &[Value]) {
        for x in &f[1..] {
            if let Value::List(l) = x {
                let s = l.as_slice();
                match s.first().and_then(Value::as_sym) {
                    Some("catch") => {
                        let mark = self.scope.len();
                        self.depth += 1;
                        if let Some(n) = s.get(2).and_then(Value::as_sym) {
                            let n = n.to_string();
                            self.local(&n, false);
                            if let Some(&i) = self.scope.last() {
                                self.info.locals[i].used = true;
                            }
                        }
                        self.walk_all(s.get(3..).unwrap_or(&[]));
                        self.depth -= 1;
                        self.close(mark);
                        continue;
                    }
                    Some("finally") => {
                        self.walk_all(&s[1..]);
                        continue;
                    }
                    _ => {}
                }
            }
            self.walk(x);
        }
    }
}

/// `(fn ...)` expanded to `(fn* ...)`, other forms as they are.
fn expand_head(x: &Value) -> Value {
    if let Value::List(l) = x
        && let Some(Value::Sym(h)) = l.as_slice().first()
        && &**h == "fn"
        && let Ok(Some(e)) = RT.with(|rt| rt.with_env(|| gay_ys::macros::expand("fn", l.as_slice())))
    {
        return e;
    }
    x.clone()
}

/// The clauses of a `(fn* name? ...)`: parameter names and body.
fn fn_clauses(x: &Value) -> Option<Vec<(Vec<String>, Vec<Value>)>> {
    let Value::List(l) = x else { return None };
    let s = l.as_slice();
    if s.first().and_then(Value::as_sym) != Some("fn*") {
        return None;
    }
    let mut rest = &s[1..];
    if rest.first().and_then(Value::as_sym).is_some() {
        rest = &rest[1..];
    }
    let clauses: Vec<Vec<Value>> = if matches!(rest.first(), Some(Value::Vec(_))) {
        vec![rest.to_vec()]
    } else {
        rest.iter().filter_map(|c| if let Value::List(l) = c { Some(l.as_slice().to_vec()) } else { None }).collect()
    };
    Some(
        clauses
            .into_iter()
            .map(|c| {
                let ps = match c.first() {
                    Some(Value::Vec(ps)) => ps.iter().map(|p| p.as_sym().unwrap_or("_").to_string()).collect(),
                    _ => Vec::new(),
                };
                (ps, c[1..].to_vec())
            })
            .collect(),
    )
}

fn arity(params: &[String]) -> (usize, bool) {
    match params.iter().position(|p| p == "&") {
        Some(i) => (i, true),
        None => (params.len(), false),
    }
}

/// A definition's signature: as its YS line writes it (`clamp(x lo hi)`),
/// else built from its arities.
fn signature(name: &str, line: &str, kind: &str, params: &[Vec<String>]) -> String {
    if let Some(i) = line.find(name) {
        let after = &line[i + name.len()..];
        if after.starts_with('(') {
            let mut d = 0;
            for (j, c) in after.char_indices() {
                match c {
                    '(' => d += 1,
                    ')' => {
                        d -= 1;
                        if d == 0 {
                            return format!("{name}{}", &after[..=j]);
                        }
                    }
                    _ => {}
                }
            }
        }
        if kind == "macro"
            && let Some(rest) = after.strip_prefix(' ')
        {
            return format!("{name} {}", rest.trim_end_matches(':').trim());
        }
    }
    if params.is_empty() {
        return name.to_string();
    }
    let shown = |ps: &Vec<String>| {
        ps.iter().map(|p| if p.contains("__") { "_".to_string() } else { p.clone() }).collect::<Vec<_>>().join(" ")
    };
    params.iter().map(|ps| format!("{name}({})", shown(ps))).collect::<Vec<_>>().join(" | ")
}

/// The comment lines right above line i (0-based), without their `#`.
fn doc_above(lines: &[Vec<char>], i: usize) -> String {
    let mut out = Vec::new();
    let mut j = i;
    while j > 0 {
        j -= 1;
        let t: String = lines[j].iter().collect();
        let t = t.trim();
        match t.strip_prefix('#') {
            Some(r) if !r.starts_with(" ----") => out.push(r.strip_prefix(' ').unwrap_or(r).to_string()),
            _ => break,
        }
    }
    out.reverse();
    out.join("\n")
}

/// The first line from line on (1-based, up to the next top-level form)
/// whose code has ` a ` and then ` b `, and the column of a.
fn find_ops(lines: &[Vec<char>], line: u32, a: &str, b: &str) -> Option<(u32, u32)> {
    let (a, b) = (format!(" {a} "), format!(" {b} "));
    for li in line..(line + 40).min(lines.len() as u32 + 1) {
        let l = lines.get(li as usize - 1)?;
        if li > line && l.first().is_some_and(|c| !c.is_whitespace() && *c != '#') {
            break;
        }
        let code: String = l[..code_end(l)].iter().collect();
        if let Some(i) = code.find(&a)
            && code[i + a.len() - 1..].contains(&b)
        {
            return Some((li, code[..i + 1].chars().count() as u32 + 1));
        }
    }
    None
}

fn analyze_file(path: &str, text: &str) -> FileInfo {
    // A script's `#!/usr/bin/env -S gay script` line comes first.
    let t = text.trim_start_matches('\u{feff}');
    let after_shebang = if t.starts_with("#!") { t.split_once('\n').map_or("", |(_, rest)| rest) } else { t };
    let headed = after_shebang.starts_with("!ys");
    let src: std::borrow::Cow<str> = if headed { text.into() } else { format!("!ys-0\n{text}").into() };
    let shift = if headed { 0 } else { 1 };
    let mut info = FileInfo::default();
    let lines: Vec<Vec<char>> = src.split('\n').map(|l| l.trim_end_matches('\r').chars().collect()).collect();
    let blocks = match gay_ys_front::compile_blocks_mapped(&src) {
        Ok(b) => b,
        Err(e) => {
            let (line, col) = e.mark.map(|m| (m.line + 1, m.column + 1)).unwrap_or((1 + shift, 1));
            info.problems.push(Problem {
                file: path.to_string(),
                line: line.saturating_sub(shift).max(1),
                col,
                end: col,
                severity: "error",
                kind: "syntax",
                // Our line and column are the file's own; go-yaml's text names
                // a line of the text with its header added.
                msg: crate::front_message(&e.message, true),
                rule: "",
            });
            return info;
        }
    };
    let mut clj = String::new();
    let mut spans = HashMap::new();
    for b in &blocks {
        let base = clj.len();
        for &(off, sp) in &b.spans {
            spans.entry(base + off as usize).or_insert((sp.start.line + 1, sp.start.column + 1));
        }
        clj.push_str(&b.code);
        clj.push('\n');
    }
    if let Some((off, msg)) = crate::mixed_infix(&clj) {
        let (line, col) = spans.get(&off).copied().unwrap_or((1 + shift, 1));
        info.problems.push(Problem {
            file: path.to_string(),
            line: line.saturating_sub(shift).max(1),
            col,
            end: col,
            severity: "error",
            kind: "syntax",
            msg,
            rule: "infix-run-in-args",
        });
    }
    info.places = spans.iter().map(|(&off, &(line, col))| (off, (line.saturating_sub(shift).max(1), col))).collect();
    info.clj = clj.clone();
    let at_line = |off: usize| {
        let (line, col) = spans.get(&off).copied().unwrap_or((1 + shift, 1));
        (line.saturating_sub(shift).max(1), col)
    };
    for t in crate::perf::find(&clj) {
        let (line, col) = at_line(t.off);
        let r = crate::rules::rule(t.rule);
        let severity = r.map_or("warning", |r| crate::rules::default_level(r).name());
        let kind = r.map_or("perf", |r| r.kind);
        info.problems.push(Problem { file: path.to_string(), line, col, end: col, severity, kind, msg: t.msg, rule: t.rule });
    }
    for t in crate::effects::find(&clj) {
        let (line, col) = at_line(t.off);
        let r = crate::rules::rule(t.rule);
        let severity = r.map_or("warning", |r| crate::rules::default_level(r).name());
        info.problems.push(Problem { file: path.to_string(), line, col, end: col, severity, kind: "engine", msg: t.msg, rule: t.rule });
    }
    for t in crate::ui_ids::find(&clj) {
        let (line, col) = at_line(t.off);
        let r = crate::rules::rule(t.rule);
        let severity = r.map_or("warning", |r| crate::rules::default_level(r).name());
        info.problems.push(Problem { file: path.to_string(), line, col, end: col, severity, kind: "duplicate", msg: t.msg, rule: t.rule });
    }
    for t in crate::style::find(&clj) {
        let (line, col) = at_line(t.off);
        // Block forms (`cond:` branches, `then:`) make a `do` of their own:
        // only a `do` the file writes is its author's.
        if t.rule == "single-do" && !lines.iter().skip((line + shift) as usize - 1).take(4).any(|l| {
            let l: String = l[..code_end(l)].iter().collect();
            l.match_indices("do").any(|(i, _)| {
                l[i + 2..].starts_with(['(', ':']) && !l[..i].ends_with(|c: char| name_char(c) || c == '.')
            })
        }) {
            continue;
        }
        let r = crate::rules::rule(t.rule);
        let severity = r.map_or("warning", |r| crate::rules::default_level(r).name());
        let kind = r.map_or("style", |r| r.kind);
        info.problems.push(Problem { file: path.to_string(), line, col, end: col, severity, kind, msg: t.msg, rule: t.rule });
    }
    for (k, off) in crate::perf::config_keys(&clj) {
        let (line, col) = at_line(off);
        // The key's own line, when it is written as `key:` below.
        let found = lines.iter().enumerate().skip(line as usize - 1 + shift as usize).take(60).find_map(|(i, l)| {
            let t: String = l.iter().collect();
            let lead = t.len() - t.trim_start().len();
            t.trim_start().starts_with(&format!("{k}:")).then_some((i as u32 + 1 - shift, lead as u32 + 1))
        });
        let (line, col) = found.unwrap_or((line, col));
        info.config.push((k, line, col));
    }
    // app-id-domain: an app-id that doesn't start with the id's domain backwards.
    let texts = crate::perf::config_texts(&clj);
    let text_of = |k: &str| texts.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    if let (Some(id), Some(app)) = (text_of("id"), text_of("app-id"))
        && let Some(want) = id_prefix(id)
        && !app.starts_with(&want)
        && let Some((_, line, col)) = info.config.iter().find(|(k, ..)| k == "app-id")
    {
        let r = crate::rules::rule("app-id-domain");
        let severity = r.map_or("warning", |r| crate::rules::default_level(r).name());
        let msg = format!("app-id {app:?} doesn't start with {want:?}, the domain of id {id:?} backwards: a fork that kept the old app-id? (drop app-id to have it made from id)");
        info.problems.push(Problem { file: path.to_string(), line: *line, col: *col, end: *col + 5, severity, kind: "engine", msg, rule: "app-id-domain" });
    }
    for t in crate::traps::find(&clj) {
        let (mut line, mut col) = spans.get(&t.off).copied().unwrap_or((1 + shift, 1));
        if let Some((a, b)) = &t.ops
            && let Some(at) = find_ops(&lines, line, a, b)
        {
            (line, col) = at;
        }
        info.problems.push(Problem {
            file: path.to_string(),
            line: line.saturating_sub(shift).max(1),
            col,
            end: col,
            severity: "error",
            kind: "trap",
            msg: t.msg,
            rule: t.rule,
        });
    }
    let (forms, lists) = match gay_ys::reader::read_all_with_offsets(&clj) {
        Ok(r) => r,
        Err(e) => {
            info.problems.push(Problem {
                file: path.to_string(),
                line: 1,
                col: 1,
                end: 1,
                severity: "error",
                kind: "syntax",
                msg: format!("{e:?}"),
                rule: "",
            });
            return info;
        }
    };
    let at: HashMap<usize, (u32, u32)> = lists.into_iter().filter_map(|(p, off)| spans.get(&off).map(|&lc| (p, lc))).collect();
    let mut w = Walker {
        file: path,
        lines,
        shift,
        at,
        pos: (1 + shift, 1),
        cursor: (1 + shift, 1),
        def_cursor: 0,
        max_line: 1,
        scope: Vec::new(),
        depth: 0,
        within: Rc::from(Vec::new()),
        info,
    };
    // A local is seen to the end of the top-level form it is in (the next
    // one's first line): the front end's spans don't say where bodies end.
    let mut tops: Vec<(usize, u32)> = Vec::new();
    for f in &forms {
        let start = match f {
            Value::List(l) => w.at.get(&(Rc::as_ptr(&l.items) as usize)).map(|p| w.here(p.0)),
            _ => None,
        };
        let mark = w.info.locals.len();
        w.walk(f);
        // A form without a span starts where its first local is.
        let start = start.or_else(|| w.info.locals[mark..].iter().map(|l| l.line).min());
        if let Some(line) = start {
            tops.push((mark, line));
        }
    }
    let last = w.here(w.lines.len() as u32);
    let mut info = w.info;
    for (k, &(from, _)) in tops.iter().enumerate() {
        let (upto, end) = tops.get(k + 1).map(|&(i, line)| (i, line.saturating_sub(1))).unwrap_or((info.locals.len(), last));
        for l in &mut info.locals[from..upto] {
            l.to = l.to.max(end);
        }
    }
    let unused: Vec<Problem> = info
        .locals
        .iter()
        .filter(|l| l.is_let && !l.used && !l.name.starts_with('_') && !l.name.contains("__"))
        .map(|l| Problem {
            file: path.to_string(),
            line: l.line,
            col: l.col,
            end: l.col + l.name.chars().count() as u32 - 1,
            severity: "warning",
            kind: "unused",
            msg: format!("{} is never used", l.name),
            rule: "",
        })
        .collect();
    info.problems.extend(unused);
    info
}

// ---- the whole game

/// What a name refers to: references are the uses that mean the same.
#[derive(Clone, Debug, PartialEq)]
enum Meaning {
    /// A local: its file, line and column.
    Local(String, u32, u32),
    /// A definition: its file, line and column.
    Def(String, u32, u32),
    Core,
    Unknown,
}

/// Where name is written in text as code: not in a string or a comment,
/// and not a key after `.` (but a `.name(` call is), `:` or a namespace's
/// `/`. 1-based line, first and last column.
fn occurrences(text: &str, name: &str) -> Vec<(u32, u32, u32)> {
    let word: Vec<char> = name.chars().collect();
    let n = word.len();
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    for (li, line) in text.split('\n').enumerate() {
        let line: Vec<char> = line.trim_end_matches('\r').chars().collect();
        let end = code_end(&line);
        let mut quote: Option<char> = None;
        let mut i = 0;
        while i < end {
            let c = line[i];
            if let Some(q) = quote {
                if c == '\\' {
                    i += 1;
                } else if c == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            let before = (i > 0).then(|| line[i - 1]);
            if c == '"' || (c == '\'' && before.is_none_or(|b| !name_char(b)) && line[i + 1..end].contains(&'\'')) {
                quote = Some(c);
                i += 1;
                continue;
            }
            if i + n <= end
                && line[i..i + n] == word[..]
                && before.is_none_or(|b| !name_char(b) && !matches!(b, ':' | '/') && (b != '.' || line.get(i + n) == Some(&'(')))
                && line.get(i + n).is_none_or(|c| !name_char(*c) && *c != '/')
            {
                out.push((li as u32 + 1, i as u32 + 1, (i + n) as u32));
                i += n;
                continue;
            }
            i += 1;
        }
    }
    out
}

/// A game's sources (src/*.ys and plugins/*/*.ys, then main.ys: load
/// order) and the prelude, analyzed together.
struct Project {
    files: Vec<(String, Rc<FileInfo>)>,
    prelude: Rc<FileInfo>,
    /// Name -> its definition: the game's (the last file loaded wins, as it
    /// does at run time), else the prelude's.
    globals: HashMap<String, Def>,
    macros: HashSet<String>,
}

impl Project {
    fn new(sources: &[(String, String)], prelude: &str) -> Project {
        let prelude = file_info(PRELUDE_FILE, prelude);
        let files: Vec<(String, Rc<FileInfo>)> = sources.iter().map(|(p, t)| (p.clone(), file_info(p, t))).collect();
        let mut globals: HashMap<String, Def> = HashMap::new();
        for d in &prelude.defs {
            globals.entry(d.name.clone()).or_insert_with(|| d.clone());
        }
        let mut game: HashMap<String, Def> = HashMap::new();
        for (_, i) in &files {
            for d in &i.defs {
                game.insert(d.name.clone(), d.clone());
            }
        }
        globals.extend(game);
        let macros = globals.values().filter(|d| d.kind == "macro").map(|d| d.name.clone()).collect();
        Project { files, prelude, globals, macros }
    }

    /// The native plugins whose functions the game calls by their own
    /// names (not ones the game or the prelude defines).
    fn plugins_used(&self) -> HashSet<&'static str> {
        let called: HashSet<&str> = self.files.iter().flat_map(|(_, i)| i.refs.iter().map(|r| r.name.as_str())).filter(|n| !self.globals.contains_key(*n)).collect();
        crate::plugins::all().iter().filter(|pl| pl.functions().iter().any(|f| called.contains(f.name))).map(|pl| pl.name()).collect()
    }

    fn known(&self, name: &str) -> bool {
        if self.globals.contains_key(name) || is_core(name) || ENGINE_NAMES.contains(&name) {
            return true;
        }
        if let Some((ns, n)) = name.split_once('/')
            && !ns.is_empty()
            && !n.is_empty()
        {
            // clojure.core/x, main/x ...; other namespaces (an alias the
            // prelude made, a host class) are not checked.
            let c = gay_ys::eval::canonical_name(name);
            if c != name {
                return self.known(c);
            }
            return !CORE_NS.with(|s| s.contains(ns)) || is_core(name);
        }
        false
    }

    /// The problems of file i (the prelude when None).
    fn problems(&self, path: &str, info: &FileInfo, is_prelude: bool) -> Vec<Problem> {
        let mut out = info.problems.clone();
        for r in &info.refs {
            if r.within.iter().any(|w| self.macros.contains(&**w)) {
                continue;
            }
            let end = r.col + r.name.chars().count() as u32 - 1;
            if !self.known(&r.name) {
                // `clojure.string/join(...)` calls string/join on `clojure`:
                // namespace-slash says so better.
                if info.problems.iter().any(|p| p.rule == "namespace-slash" && p.line == r.line) {
                    continue;
                }
                out.push(Problem {
                    file: path.to_string(),
                    line: r.line,
                    col: r.col,
                    end,
                    severity: "error",
                    kind: "unknown",
                    msg: format!("unknown name {}", r.name),
                    rule: "",
                });
                continue;
            }
            if let (Some(n), Some(d)) = (r.argc, self.globals.get(&r.name))
                && !d.arities.is_empty()
                && !d.arities.iter().any(|&(k, more)| n == k || (more && n >= k))
            {
                out.push(Problem {
                    file: path.to_string(),
                    line: r.line,
                    col: r.col,
                    end,
                    severity: "error",
                    kind: "arity",
                    msg: if r.name == "update" && is_core("update") && d.file != PRELUDE_FILE {
                        format!(
                            "update here is the game's update ({}), which replaces clojure.core's for all code; to change a key write update-in(m [k] f), or assoc",
                            d.sig
                        )
                    } else {
                        format!("{} takes {}, not {n} ({})", r.name, takes(&d.arities), d.sig)
                    },
                    rule: if r.name == "update" && is_core("update") && d.file != PRELUDE_FILE { "core-update" } else { "" },
                });
            }
        }
        if !is_prelude {
            for d in &info.defs {
                let end = d.col + d.name.chars().count() as u32 - 1;
                let p = |kind, rule, msg| Problem { file: path.to_string(), line: d.line, col: d.col, end, severity: "warning", kind, msg, rule };
                // `# shadow-ok` in the comment above marks an intended override.
                if d.doc.contains("shadow-ok") {
                } else if is_core(&d.name) && !MACROS.contains(&d.name.as_str()) && !ENTRY_POINTS.contains(&d.name.as_str()) {
                    out.push(p("shadow", "shadow-core", format!("{} replaces clojure.core's {} for all code, the prelude's too", d.name, d.name)));
                } else if self.prelude.defs.iter().any(|x| x.name == d.name && !x.doc.contains("define its own")) {
                    out.push(p("shadow", "shadow-prelude", format!("{} replaces the prelude's {}", d.name, d.name)));
                }
                if let Some(last) = self.globals.get(&d.name)
                    && last.file != path
                    && last.file != PRELUDE_FILE
                {
                    out.push(p("duplicate", "", format!("{} is defined again in {} (line {}), which loads later and wins", d.name, last.file, last.line)));
                } else if let Some(last) = self.globals.get(&d.name)
                    && last.file == path
                    && let Some((f, e)) = self.files.iter().take_while(|(f, _)| f != path).find_map(|(f, i)| i.defs.iter().find(|x| x.name == d.name).map(|x| (f, x)))
                {
                    out.push(p("duplicate", "", format!("{} is also defined in {} (line {}), which loads earlier and loses to this one", d.name, f, e.line)));
                }
            }
        }
        out.extend(self.shader_problems(path, info));
        out.sort_by_key(|p| (p.line, p.col));
        out
    }

    /// Calls in defshader bodies that are neither a shader's known calls
    /// (the prelude's `sh-known-names`), a `Math/` name nor a defshader-fn:
    /// WGSL has no such function, so the shader fails and its draws fall back.
    fn shader_problems(&self, path: &str, info: &FileInfo) -> Vec<Problem> {
        let known = &self.prelude.shader_known;
        if known.is_empty() {
            return Vec::new();
        }
        let fns: HashSet<&str> = std::iter::once(&self.prelude).chain(self.files.iter().map(|(_, i)| i)).flat_map(|i| i.shader_fns.iter().map(String::as_str)).collect();
        info.shader_calls
            .iter()
            .filter(|(n, ..)| !n.starts_with("Math/") && !known.contains(n) && !fns.contains(n.as_str()))
            .map(|(n, line, col, end)| Problem {
                file: path.to_string(),
                line: *line,
                col: *col,
                end: *end,
                severity: "error",
                kind: "unknown",
                msg: format!("{n} in a defshader is not a WGSL built-in or a defshader-fn, so the shader fails and its draws fall back to the built-in shader"),
                rule: "unknown-shader-fn",
            })
            .collect()
    }

    fn info(&self, path: &str) -> Option<&Rc<FileInfo>> {
        if path == PRELUDE_FILE {
            return Some(&self.prelude);
        }
        self.files.iter().find(|(p, _)| p == path).map(|(_, i)| i)
    }

    /// What name means on line (1-based) of path, at col (1-based, when
    /// known): a local there, else a definition (the game's over the
    /// prelude's), else clojure.core's.
    fn meaning(&self, path: &str, line: u32, col: Option<u32>, name: &str) -> Meaning {
        if let Some(l) = self.local_at_col(path, line, col, name) {
            return Meaning::Local(path.to_string(), l.line, l.col);
        }
        if let Some(d) = self.globals.get(name) {
            return Meaning::Def(d.file.clone(), d.line, d.col);
        }
        if is_core(name) {
            return Meaning::Core;
        }
        Meaning::Unknown
    }

    /// The local named name in scope on line (1-based) of path.
    fn local_at(&self, path: &str, line: u32, name: &str) -> Option<&Local> {
        self.local_at_col(path, line, None, name)
    }

    /// local_at, and at col (1-based) when known: on a let's own line only
    /// the name it binds is that let, so `x =: x + 1` reads the outer x.
    fn local_at_col(&self, path: &str, line: u32, col: Option<u32>, name: &str) -> Option<&Local> {
        let info = self.info(path)?;
        info.locals
            .iter()
            .filter(|l| l.name == name && l.from <= line && line <= l.to)
            .filter(|l| !(l.is_let && l.line == line && col.is_some_and(|c| c != l.col)))
            .max_by_key(|l| (l.from, l.line))
    }
}

fn takes(ar: &[(usize, bool)]) -> String {
    let mut ar = ar.to_vec();
    ar.sort();
    let mut ns: Vec<String> = ar.iter().map(|&(k, more)| if more { format!("{k} or more") } else { k.to_string() }).collect();
    ns.dedup();
    let one = ar.len() == 1 && ar[0] == (1, false);
    let list = match ns.len() {
        1 => ns[0].clone(),
        _ => format!("{} or {}", ns[..ns.len() - 1].join(", "), ns[ns.len() - 1]),
    };
    format!("{list} argument{}", if one { "" } else { "s" })
}

fn def_json(d: &Def) -> Json {
    json!({"name": d.name, "kind": d.kind, "file": d.file, "line": d.line, "col": d.col, "sig": d.sig, "doc": d.doc})
}

/// A core name as completion and def-of give it; a native plugin's
/// function (`crate::plugins`) has its own signature and doc.
fn core_json(name: &str, doc: &str) -> Json {
    match crate::plugins::function(name) {
        Some(f) => json!({"name": name, "kind": "core", "sig": crate::plugins::signature(f), "doc": f.doc}),
        None => json!({"name": name, "kind": "core", "sig": name, "doc": doc}),
    }
}

/// The `layout` problems of a file's text: trailing spaces or tabs (outside
/// `|`/`>` block scalars, where they are text), CRLF line ends, a missing final
/// newline, blank lines at the end, and (with max_line) lines longer than that
/// many characters. They don't change what
/// the code means; `gay fmt` fixes all but the long lines.
fn layout_problems(path: &str, text: &str, max_line: Option<usize>) -> Vec<Problem> {
    let mut out = Vec::new();
    let p = |rule: &'static str, line: usize, col: usize, end: usize, msg: String| Problem {
        file: path.to_string(),
        line: line as u32,
        col: col as u32,
        end: end as u32,
        severity: "warning",
        kind: "layout",
        msg,
        rule,
    };
    if text.is_empty() {
        return out;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    // The text after the last newline: "" when the file ends with one.
    let n = if lines.last() == Some(&"") { lines.len() - 1 } else { lines.len() };
    let mut crlf = false;
    // Trailing whitespace in a `|`/`>` block scalar is text, which `fmt` keeps.
    let text_lines = crate::format::block_scalar_lines(text);
    for (i, raw) in lines[..n].iter().enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.len() != raw.len() && !crlf {
            crlf = true;
            out.push(p("crlf", i + 1, 1, 1, "CRLF line ends (\\r\\n); use \\n".to_string()));
        }
        let chars = line.chars().count();
        let kept = line.trim_end_matches([' ', '\t']).chars().count();
        if kept < chars && !text_lines[i] {
            out.push(p("trailing-whitespace", i + 1, kept + 1, chars, "trailing whitespace".to_string()));
        }
        if let Some(max) = max_line
            && chars > max
        {
            out.push(p("long-line", i + 1, max + 1, chars, format!("line is {chars} characters, longer than {max}")));
        }
    }
    if n == lines.len() {
        let chars = lines[n - 1].chars().count();
        out.push(p("final-newline", n, chars + 1, chars + 1, "no newline at the end of the file".to_string()));
    } else {
        let blank = lines[..n].iter().rev().take_while(|l| l.trim().is_empty()).count();
        if blank > 0 && blank < n {
            out.push(p("trailing-blank-lines", n - blank + 1, 1, 1, format!("{blank} blank line{} at the end of the file", if blank == 1 { "" } else { "s" })));
        }
    }
    out
}

/// Prelude names a game is not meant to call: the modules' internals.
fn internal(name: &str) -> bool {
    name.contains("-impl-")
}

// ---- requests

/// Why a code request has no answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CodeError {
    /// `def-of` found no local, game, prelude or core name by that name.
    #[error("no definition of {0}")]
    NoDefinition(String),
    #[error("def-of needs a name")]
    NoName,
    #[error("code: unknown op {0:?} (lint, complete, def-of, refs, rules, format, prelude)")]
    UnknownOp(String),
    /// `format` left the text as it was (crate::format).
    #[error("not formatted: {0}")]
    Format(String),
}

/// Answer one `{"fs" "code" "op" ...}` request. `sources` are the game's
/// files in load order (with the editor's unsaved text already in), and
/// `prelude` the engine's prelude. The ops:
///
/// - `lint` (`only`: these files; `defs` true: their definitions too;
///   `layout` true: the [`layout_problems`] too, with `max-line`; `config`:
///   the game's lint.yaml, parsed; `overrides`: {rule-or-group level}, see
///   [`crate::rules`]) →
///   `{"problems" [{file line col end severity kind rule group msg}] "defs" [{name
///   kind file line col sig doc}]}`
/// - `complete` `prefix` (`file` `line`: for the locals there; `limit`) →
///   `{"items" [{name kind sig doc file line}]}`: locals in scope, then the
///   game's, the prelude's and clojure.core's names that start with prefix
/// - `def-of` `name` (`file` `line`: a local there first) → `{name kind file
///   line col sig doc}`; clojure.core names have no file
/// - `refs` `name` `file` `line` (`col`: where on the line; `decl` false:
///   without the definition) →
///   `{"refs" [{file line col end decl}]}`: where the game (and, for a
///   prelude definition, the prelude) uses what name means there
/// - `rules` → `{"groups" [{id level what}] "rules" [{id group kind level
///   summary explain}]}`: every rule (`gay lint --rules`)
/// - `format` `text` → `{"text" formatted "changed" bool}`: the text laid
///   out by [`crate::format::format`] (`gay fmt`); an error when it
///   can't be checked (a syntax error) or would change the code
/// - `prelude` → `{"text" prelude}` (what `prelude.ys` lines refer to)
/// - `scripts` → `{"scripts" {name {file line props emits listens hooks}}}`:
///   the game's `defscript`s, read without running it
pub fn request(req: &Json, sources: &[(String, String)], prelude: &str) -> Result<Json, CodeError> {
    let op = req.get("op").and_then(Json::as_str).unwrap_or("lint");
    let s = |k: &str| req.get(k).and_then(Json::as_str);
    match op {
        "prelude" => Ok(json!({ "text": prelude })),
        "scripts" => Ok(defscript::scripts(sources, prelude)),
        "rules" => Ok(crate::rules::rules_json()),
        "format" => {
            let text = s("text").unwrap_or("");
            let out = crate::format::format(text).map_err(|e| CodeError::Format(e.to_string()))?;
            Ok(json!({ "changed": out != text, "text": out }))
        }
        "lint" => {
            let mut config = crate::rules::Config::from_json(req.get("config"), req.get("overrides"));
            // The packages' lint.yaml and rule files, which the host passes
            // in ({name: {config, files}}), and the game's rule files.
            let mut rule_files: Vec<(String, Vec<(String, String)>)> = vec![(String::new(), pairs(req.get("lint-files")))];
            for (name, pk) in req.get("packages").and_then(Json::as_object).into_iter().flatten() {
                if let Some(c) = pk.get("config") {
                    config.add_package(name, c);
                }
                rule_files.push((name.clone(), pairs(pk.get("files"))));
            }
            // The native plugins' rules (gay-plugin NativeRule).
            config.add_plugins();
            let mut lint_as: Vec<(String, String)> = config.lint_as.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            lint_as.sort();
            LINT_AS.with(|m| *m.borrow_mut() = lint_as);
            struct Clear;
            impl Drop for Clear {
                fn drop(&mut self) {
                    LINT_AS.with(|m| m.borrow_mut().clear());
                }
            }
            let _clear = Clear;
            let p = Project::new(sources, prelude);
            // A plugin's rules only for a game that calls the plugin's
            // functions (and doesn't define those names itself): another
            // game's tree of `id`s and `children`, or its own `table-query`,
            // is not the plugin's to check.
            let used = p.plugins_used();
            config.custom.retain(|c| c.native.is_none() || c.owner.as_deref().is_some_and(|o| used.contains(o)));
            let only: Option<Vec<&str>> = req.get("only").and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_str).collect());
            let needs_fns = config.custom.iter().any(|c| c.function.is_some());
            let mut runner = crate::rulefns::Runner::new(if needs_fns { &rule_files } else { &[] });
            let mut problems = Vec::new();
            for msg in &config.problems {
                let level = config.level(LINT_FILE, "lint-config");
                if level != crate::rules::Level::Off {
                    let p = Problem { file: LINT_FILE.to_string(), line: 1, col: 1, end: 1, severity: level.name(), kind: "config", msg: msg.clone(), rule: "lint-config" };
                    problems.push(p.json());
                }
            }
            // The game's plugin folders that config requires: doesn't turn
            // on, which the host passes in (crates/gay-core/src/game/ unused_plugins).
            let main_checked = only.as_ref().is_none_or(|o| o.contains(&"main.ys"));
            for name in req.get("unused-plugins").and_then(Json::as_array).into_iter().flatten().filter_map(Json::as_str).filter(|_| main_checked) {
                let level = config.level("main.ys", "unused-plugin");
                if level == crate::rules::Level::Off {
                    continue;
                }
                let main = sources.iter().find(|(f, _)| f == "main.ys").map_or("", |(_, t)| t.as_str());
                let line = main.lines().position(|l| l.contains("requires")).map_or(1, |i| i as u32 + 1);
                let msg = format!("plugins/{name}/ doesn't load: add {name} to config's requires: to turn it on, or remove the folder");
                let p = Problem { file: "main.ys".to_string(), line, col: 1, end: 1, severity: level.name(), kind: "engine", msg, rule: "unused-plugin" };
                problems.push(p.json());
            }
            // The game's own plugins' public names, against the prefixes
            // the host passes in (crates/gay-formats/src/plugin_manifest.rs `prefixes`).
            if let Some(Json::Object(pre)) = req.get("plugin-prefixes") {
                for (path, text) in sources {
                    let Some((plugin, _)) = path.strip_prefix("plugins/").and_then(|r| r.split_once('/')) else { continue };
                    let Some(ok) = pre.get(plugin).and_then(Json::as_array) else { continue };
                    if only.as_ref().is_some_and(|o| !o.contains(&path.as_str())) {
                        continue;
                    }
                    let level = config.level(path, "plugin-prefix");
                    let allows = crate::rules::Allows::new(text);
                    let rule = crate::rules::rule("plugin-prefix");
                    let ok: Vec<&str> = ok.iter().filter_map(Json::as_str).collect();
                    for (line, col, name) in public_names(text) {
                        // `trail-push`, `trail/push`, or a constant `TRAIL-MAX`.
                        let low = name.to_ascii_lowercase();
                        if level == crate::rules::Level::Off || ok.iter().any(|p| low.starts_with(&format!("{p}/")) || low.starts_with(&format!("{p}-"))) {
                            continue;
                        }
                        if rule.is_some_and(|r| allows.allows(line, r)) {
                            continue;
                        }
                        let msg = format!(
                            "{name} is public in plugin {plugin}, which shares one namespace with the game and every plugin: name it {}/{name}, or make it private with defn-",
                            ok.first().copied().unwrap_or(plugin)
                        );
                        let end = col + name.chars().count() as u32;
                        problems.push(Problem { file: path.clone(), line, col, end, severity: level.name(), kind: "engine", msg, rule: "plugin-prefix" }.json());
                    }
                }
            }
            let mut defs = Vec::new();
            for (path, info) in &p.files {
                if only.as_ref().is_some_and(|o| !o.contains(&path.as_str())) {
                    continue;
                }
                let mut ps = p.problems(path, info, false);
                let text = sources.iter().find(|(f, _)| f == path).map_or("", |(_, t)| t.as_str());
                if req.get("layout").and_then(Json::as_bool) == Some(true) {
                    let max = req.get("max-line").or_else(|| config.option("long-line", "max")).and_then(Json::as_u64).map(|n| n as usize);
                    ps.extend(layout_problems(path, text, max));
                    ps.sort_by_key(|p| (p.line, p.col));
                }
                // The levels lint.yaml and the command line set, and the
                // file's `# lint: allow(...)` comments.
                let allows = crate::rules::Allows::new(text);
                ps.retain_mut(|q| {
                    let Some(r) = crate::rules::rule(q.rule()) else { return true };
                    let level = config.level(path, r.id);
                    q.severity = level.name();
                    level != crate::rules::Level::Off && !allows.allows(q.line, r)
                });
                for q in &ps {
                    let mut j = q.json();
                    // A rewrite that keeps the meaning (style.rs), for
                    // `gay lint --fix` and the LSP's code actions.
                    if matches!(j["group"].as_str(), Some("style" | "complexity"))
                        && let Some(f) = crate::style::fix_for(text, q.rule(), q.line)
                    {
                        j["fix"] = json!({"line": f.line, "col": f.col, "end": f.end, "text": f.text, "safe": true});
                    }
                    problems.push(j);
                }
                // lint.yaml's own rules (custom.rs).
                let found = crate::custom::find_with(&info.clj, path, &config.custom, &mut |r, v, b, d| runner.decide(r, v, b, path, d));
                for f in found {
                    let c = &config.custom[f.rule];
                    let (line, col) = info.places.get(&f.off).copied().unwrap_or((1, 1));
                    // The list holding the match starts there; point at the call itself.
                    let spot = match &f.near {
                        Some((t, skip)) => crate::custom::locate_text(text, t, *skip, line, col),
                        None => crate::custom::locate(text, c, line, col),
                    };
                    let (line, col, end) = spot.unwrap_or((line, col, col));
                    let level = config.level(path, &c.id);
                    if level == crate::rules::Level::Off || allows.allows_id(line, &c.id, &c.group) {
                        continue;
                    }
                    let kind = if c.native.is_some() { "plugin" } else { "custom" };
                    let mut j = json!({"file": path, "line": line, "col": col, "end": end, "severity": level.name(), "kind": kind,
                                       "rule": c.id, "group": c.group, "msg": f.msg});
                    if let Some(fx) = crate::custom::fix_for(text, c, line, col) {
                        j["fix"] = json!({"line": fx.line, "col": fx.col, "end": fx.end, "text": fx.text, "safe": false});
                    }
                    problems.push(j);
                }
                // The keys the engine reads, which the host passes in
                // (crates/gay-formats/src/config_keys.rs on the desktop).
                if let Some(known) = req.get("config-keys").and_then(Json::as_array) {
                    let known: Vec<String> = known.iter().filter_map(Json::as_str).map(str::to_string).collect();
                    let level = config.level(path, "unknown-config-key");
                    for (k, line, col) in info.config.iter().filter(|(k, ..)| !known.contains(k)) {
                        let r = crate::rules::rule("unknown-config-key").expect("a rule");
                        if level == crate::rules::Level::Off || allows.allows(*line, r) {
                            continue;
                        }
                        let msg = match crate::perf::near(k, &known) {
                            Some(n) => format!("config key {k:?} is not one the engine reads: did you mean {n:?}?"),
                            None => format!("config key {k:?} is not one this engine reads, so it is ignored (a newer engine may know it)"),
                        };
                        let end = col + k.chars().count() as u32 - 1;
                        let p = Problem { file: path.clone(), line: *line, col: *col, end, severity: level.name(), kind: "engine", msg, rule: "unknown-config-key" };
                        problems.push(p.json());
                    }
                }
                if req.get("defs").and_then(Json::as_bool) == Some(true) {
                    defs.extend(info.defs.iter().map(def_json));
                }
            }
            // Rule files that don't load and rule functions that fail.
            let level = config.level(LINT_FILE, "lint-config");
            if level != crate::rules::Level::Off {
                for msg in &runner.problems {
                    let p = Problem { file: LINT_FILE.to_string(), line: 1, col: 1, end: 1, severity: level.name(), kind: "config", msg: msg.clone(), rule: "lint-config" };
                    problems.push(p.json());
                }
            }
            if only.as_ref().is_some_and(|o| o.contains(&PRELUDE_FILE)) {
                problems.extend(p.problems(PRELUDE_FILE, &p.prelude, true).iter().map(Problem::json));
            }
            let mut out = json!({ "problems": problems });
            if !defs.is_empty() {
                out["defs"] = Json::Array(defs);
            }
            Ok(out)
        }
        "complete" => {
            let prefix = s("prefix").unwrap_or("");
            let limit = req.get("limit").and_then(Json::as_u64).unwrap_or(40) as usize;
            // A package address (`pack://ui/b`): the caller lists the game's
            // addresses in "addresses" (crates/gay-core/src/fs_check.rs `pack_completions`).
            if prefix.starts_with("pack:") {
                let items: Vec<Json> = req
                    .get("addresses")
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|a| a.get("name").and_then(Json::as_str).is_some_and(|n| n.starts_with(prefix) && n != prefix))
                    .take(limit)
                    .cloned()
                    .collect();
                return Ok(json!({ "items": items }));
            }
            let p = Project::new(sources, prelude);
            let mut seen = HashSet::new();
            let mut items = Vec::new();
            let mut push = |name: &str, item: Json, items: &mut Vec<Json>| {
                if name.starts_with(prefix) && name != prefix && seen.insert(name.to_string()) {
                    items.push(item);
                }
            };
            if let (Some(file), Some(line)) = (s("file"), req.get("line").and_then(Json::as_u64))
                && let Some(info) = p.info(file)
            {
                let mut ls: Vec<&Local> = info.locals.iter().filter(|l| l.from <= line as u32 && line as u32 <= l.to && !l.name.contains("__")).collect();
                ls.sort_by_key(|l| std::cmp::Reverse(l.from));
                for l in ls {
                    push(&l.name, json!({"name": l.name, "kind": "local", "sig": l.name, "doc": "", "file": file, "line": l.line}), &mut items);
                }
            }
            let mut game: Vec<&Def> = p.files.iter().flat_map(|(_, i)| i.defs.iter()).collect();
            game.sort_by(|a, b| a.name.cmp(&b.name));
            for d in game {
                push(&d.name, def_json(d), &mut items);
            }
            let wants_impl = prefix.contains("-impl");
            let mut pre: Vec<&Def> = p.prelude.defs.iter().filter(|d| wants_impl || !internal(&d.name)).collect();
            pre.sort_by(|a, b| a.name.cmp(&b.name));
            for d in pre {
                push(&d.name, def_json(d), &mut items);
            }
            CORE_SORTED.with(|core| {
                for n in core {
                    push(n, core_json(n, ""), &mut items);
                }
            });
            items.truncate(limit);
            Ok(json!({ "items": items }))
        }
        "def-of" => {
            let p = Project::new(sources, prelude);
            let name = s("name").ok_or(CodeError::NoName)?;
            if let (Some(file), Some(line)) = (s("file"), req.get("line").and_then(Json::as_u64))
                && let Some(l) = p.local_at(file, line as u32, name)
            {
                return Ok(json!({"name": name, "kind": "local", "file": file, "line": l.line, "col": l.col, "sig": name, "doc": ""}));
            }
            if let Some(d) = p.globals.get(name) {
                return Ok(def_json(d));
            }
            if is_core(name) {
                return Ok(core_json(name, "clojure.core (no source here)"));
            }
            Err(CodeError::NoDefinition(name.to_string()))
        }
        "refs" => {
            let p = Project::new(sources, prelude);
            let name = s("name").ok_or(CodeError::NoName)?;
            let file = s("file").unwrap_or("main.ys");
            let line = req.get("line").and_then(Json::as_u64).unwrap_or(0) as u32;
            let col = req.get("col").and_then(Json::as_u64).map(|c| c as u32);
            let target = p.meaning(file, line, col, name);
            if target == Meaning::Unknown {
                return Err(CodeError::NoDefinition(name.to_string()));
            }
            let decl = req.get("decl").and_then(Json::as_bool) != Some(false);
            let text_of = |f: &str| if f == PRELUDE_FILE { Some(prelude) } else { sources.iter().find(|(p, _)| p == f).map(|(_, t)| t.as_str()) };
            // A local is used only in its file; the prelude is searched for
            // the prelude's own definitions.
            let files: Vec<&str> = match &target {
                Meaning::Local(f, ..) => vec![f.as_str()],
                Meaning::Def(f, ..) if f == PRELUDE_FILE => sources.iter().map(|(p, _)| p.as_str()).chain([PRELUDE_FILE]).collect(),
                _ => sources.iter().map(|(p, _)| p.as_str()).collect(),
            };
            let mut refs = Vec::new();
            for f in files {
                let Some(text) = text_of(f) else { continue };
                for (l, c, e) in occurrences(text, name) {
                    if p.meaning(f, l, Some(c), name) != target {
                        continue;
                    }
                    let at_decl = match &target {
                        Meaning::Local(df, dl, dc) | Meaning::Def(df, dl, dc) => df == f && *dl == l && *dc == c,
                        _ => false,
                    };
                    if decl || !at_decl {
                        refs.push(json!({"file": f, "line": l, "col": c, "end": e, "decl": at_decl}));
                    }
                }
            }
            Ok(json!({ "refs": refs }))
        }
        other => Err(CodeError::UnknownOp(other.to_string())),
    }
}

/// Answer a request from the game's folder: `disk` holds the files there
/// (paths relative to the game folder, any order; files that are not game
/// sources are left out), and the request's `files` ({path text}, the
/// editor's unsaved edits) go over them.
pub fn answer(req: &Json, disk: &[(String, String)], prelude: &str) -> Result<Json, CodeError> {
    let mut texts: HashMap<String, String> = disk.iter().cloned().collect();
    if let Some(g) = req.get("files").and_then(Json::as_object) {
        for (p, t) in g {
            if let Some(t) = t.as_str() {
                texts.insert(p.clone(), t.to_string());
            }
        }
    }
    let paths: Vec<String> = texts.keys().cloned().collect();
    // The host's plugin load order, when it gives one (crates/gay-core/src/game/ `plugin_load_order`).
    let order: Option<Vec<String>> = req.get("plugin-order").and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_str).map(str::to_string).collect());
    let sources: Vec<(String, String)> = load_order_in(&paths, order.as_deref()).into_iter().map(|p| {
        let t = texts.remove(&p).unwrap_or_default();
        (p, t)
    }).collect();
    request(req, &sources, prelude)
}

/// The paths in the request's `files` that no check would read (not
/// `main.ys`, `src/*.ys`, `plugins/<name>/*.ys`), so a caller can refuse
/// them instead of ignoring them silently.
pub fn unchecked_files(req: &Json) -> Vec<String> {
    let Some(g) = req.get("files").and_then(Json::as_object) else { return vec![] };
    let paths: Vec<String> = g.keys().cloned().collect();
    let used = load_order(&paths);
    g.keys().filter(|p| !used.contains(p)).cloned().collect()
}

/// The public names a file defines at its top level, with their line and
/// column: `defn name`, `defmacro name` and `name =:`, not `defn- name`
/// (private) or `=>:`.
pub fn public_names(text: &str) -> Vec<(u32, u32, String)> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || "-/?!+*<>_.".contains(c);
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let (rest, col) = match ["defn ", "defmacro "].iter().find_map(|p| line.strip_prefix(p).map(|r| (r, p.len()))) {
            Some((r, n)) => (r.trim_start(), n + (r.len() - r.trim_start().len()) + 1),
            None => (line, 1),
        };
        let name: String = rest.chars().take_while(|&c| is_name(c)).collect();
        let first_ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
        if !first_ok {
            continue;
        }
        let after = rest[name.len()..].trim_start();
        let defines = col > 1 || after.starts_with("=:");
        if defines {
            out.push((i as u32 + 1, col as u32, name));
        }
    }
    out
}

/// The game's source files among paths (relative to the game folder):
/// src/*.ys and plugins/<name>/*.ys (and the built-in plugins/<name>/*.ys
/// it requires) together by file name (src/ first on a tie), then main.ys,
/// the order the editor loads its files in.
pub fn load_order(paths: &[String]) -> Vec<String> {
    load_order_in(paths, None)
}

/// [`load_order`], or with the plugins' load order (`order`, names), the
/// order a game loads them in (crates/gay-core/src/game/ `sources`): each plugin's files
/// by file name, the plugins in `order` (one not in it after them), then
/// src/*.ys by file name, then main.ys.
pub fn load_order_in(paths: &[String], order: Option<&[String]>) -> Vec<String> {
    let mut main = Vec::new();
    let mut rest: Vec<(usize, String, u8, String)> = Vec::new();
    let rank = |plugin: Option<&str>| match (order, plugin) {
        (None, _) => 0,
        (Some(o), Some(p)) => o.iter().position(|n| n == p).unwrap_or(o.len()),
        (Some(o), None) => o.len() + 1,
    };
    for p in paths {
        if p == "main.ys" {
            main.push(p.clone());
            continue;
        }
        let parts: Vec<&str> = p.split('/').collect();
        match parts.as_slice() {
            ["src", f] if f.ends_with(".ys") => rest.push((rank(None), f.to_string(), 0, p.clone())),
            ["plugins" | "packages", n, f] if f.ends_with(".ys") => rest.push((rank(Some(n)), f.to_string(), 1, p.clone())),
            _ => {}
        }
    }
    rest.sort();
    rest.into_iter().map(|(_, _, _, p)| p).chain(main).collect()
}

/// The reverse-DNS start a game's `id` (`bogay.dev/farm`) gives its
/// `app-id` (`dev.bogay.`); the engine's `notify::id_prefix`, here so the
/// lint needs no engine. None for an id that isn't `<domain>/<name>`.
fn id_prefix(id: &str) -> Option<String> {
    let (domain, name) = id.split_once('/')?;
    if name.is_empty() || !domain.contains('.') || domain.split('.').any(str::is_empty) {
        return None;
    }
    Some(format!("{}.", domain.split('.').rev().collect::<Vec<_>>().join(".")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lint(files: &[(&str, &str)], prelude: &str) -> Vec<Json> {
        let src: Vec<(String, String)> = files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let r = request(&json!({"op": "lint"}), &src, prelude).unwrap();
        r["problems"].as_array().unwrap().clone()
    }

    fn kinds(ps: &[Json]) -> Vec<(String, u64, String)> {
        ps.iter().map(|p| (p["kind"].as_str().unwrap().to_string(), p["line"].as_u64().unwrap(), p["msg"].as_str().unwrap().to_string())).collect()
    }

    const PRE: &str = "# Keep x between lo and hi.\ndefn clamp(x lo hi): max(lo min(hi x))\ndefn pick(xs i=0): nth(xs i)\n";

    fn refs(files: &[(&str, &str)], req: Json) -> Vec<(String, u64, u64, bool)> {
        let src: Vec<(String, String)> = files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut req = req;
        req["op"] = json!("refs");
        let r = request(&req, &src, PRE).unwrap();
        r["refs"].as_array().unwrap().iter().map(|x| (x["file"].as_str().unwrap().to_string(), x["line"].as_u64().unwrap(), x["col"].as_u64().unwrap(), x["decl"].as_bool().unwrap())).collect()
    }

    #[test]
    fn references_mean_the_same_name() {
        let main = "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in):\n  n =: helper(s.n) # helper\n  =>: assoc(s \"helper\" n)\ndefn view(s):\n  n =: 1\n  =>: vector(helper(n) s.helper)\n";
        let other = "!ys-0\n# Doubles x.\ndefn helper(x): x * 2\ndefn twice(x): helper(helper(x))\n";
        let files = [("main.ys", main), ("src/10-a.ys", other)];
        // A game definition: its uses in every file, not strings, comments or keys.
        let all = refs(&files, json!({"name": "helper", "file": "main.ys", "line": 4}));
        assert_eq!(all, vec![
            ("main.ys".into(), 4, 8, false),
            ("main.ys".into(), 8, 14, false),
            ("src/10-a.ys".into(), 3, 6, true),
            ("src/10-a.ys".into(), 4, 16, false),
            ("src/10-a.ys".into(), 4, 23, false),
        ]);
        let uses = refs(&files, json!({"name": "helper", "file": "main.ys", "line": 4, "decl": false}));
        assert_eq!(uses.len(), 4);
        // A local: only in its own scope (update's n, not view's).
        let n = refs(&files, json!({"name": "n", "file": "main.ys", "line": 5}));
        assert_eq!(n, vec![("main.ys".into(), 4, 3, true), ("main.ys".into(), 5, 24, false)]);
        // A prelude definition: in the game and in the prelude itself.
        let clamp = refs(&[("main.ys", "!ys-0\ndefn a(x): clamp(x 0 1)\n")], json!({"name": "clamp", "file": "main.ys", "line": 2}));
        assert_eq!(clamp, vec![("main.ys".into(), 2, 12, false), (PRELUDE_FILE.into(), 2, 6, true)]);
        // A `.name(` call is a use; on a let's own line, the right side
        // reads the outer name (given the column).
        let m = "!ys-0\ndefn twice(x): x * 2\ndefn a(x):\n  x =: x.twice()\n  =>: x\n";
        let at = |line, col| refs(&[("main.ys", m)], json!({"name": "x", "file": "main.ys", "line": line, "col": col}));
        assert_eq!(at(3, 8), vec![("main.ys".into(), 3, 8, true), ("main.ys".into(), 4, 8, false)]);
        assert_eq!(at(4, 8), at(3, 8));
        assert_eq!(at(4, 3), vec![("main.ys".into(), 4, 3, true), ("main.ys".into(), 5, 7, false)]);
        let twice = refs(&[("main.ys", m)], json!({"name": "twice", "file": "main.ys", "line": 4}));
        assert_eq!(twice, vec![("main.ys".into(), 2, 6, true), ("main.ys".into(), 4, 10, false)]);
        let src: Vec<(String, String)> = vec![("main.ys".into(), main.into())];
        assert_eq!(request(&json!({"op": "refs", "name": "nope", "file": "main.ys", "line": 2}), &src, PRE), Err(CodeError::NoDefinition("nope".into())));
    }

    #[test]
    fn clean_code_has_no_problems() {
        let main = "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in):\n  n =: clamp(s.n 0 10)\n  =>: assoc(s \"n\" pick([n] 0))\n";
        assert_eq!(kinds(&lint(&[("main.ys", main)], PRE)), vec![]);
    }

    #[test]
    fn unknown_names_wrong_arity_and_unused_locals() {
        let main = "!ys-0\ndefn update(s in):\n  dead =: 3\n  n =: clamp(s.n 0)\n  =>: assoc(s \"n\" (n + nope))\n";
        let ps = lint(&[("main.ys", main)], PRE);
        let k = kinds(&ps);
        assert!(k.contains(&("unused".into(), 3, "dead is never used".into())), "{k:?}");
        assert!(k.iter().any(|(kind, line, msg)| kind == "arity" && *line == 4 && msg.contains("takes 3 arguments, not 2")), "{k:?}");
        assert!(k.contains(&("unknown".into(), 5, "unknown name nope".into())), "{k:?}");
        let unknown = ps.iter().find(|p| p["kind"] == "unknown").unwrap();
        // `  =>: assoc(s "n" (n + nope))`: nope is at column 24.
        assert_eq!((unknown["col"].as_u64(), unknown["end"].as_u64()), (Some(24), Some(27)));
    }

    #[test]
    fn shader_bodies_call_only_what_wgsl_has() {
        let pre = format!("{PRE}defmacro defshader [sig & body]: nil\ndefmacro defshader-fn [sig & body]: nil\nsh-known-names =: |\n  let get+ vec2 vec4 sin mix add+ reduce fn range if lt\n");
        let main = "!ys-0\ndefshader glow(uv color):\n  a =: reduce(fn([acc i] (acc + vec2(1 if((i < 3) 1 -1)))) vec2(0 0) range(4))\n  =>: vec4(sq(a.x) Math/cos(uv.y) mix(0 1 uv.x) det-sin(uv.x))\n";
        let other = "!ys-0\ndefshader-fn sq(x): sin(x)\n";
        let ps = lint(&[("main.ys", main), ("src/10-fns.ys", other)], &pre);
        let got: Vec<_> = ps.iter().map(|p| (p["rule"].as_str().unwrap(), p["line"].as_u64().unwrap(), p["col"].as_u64().unwrap())).collect();
        assert_eq!(got, [("unknown-shader-fn", 4, 49)], "{ps:?}");
        assert!(ps[0]["msg"].as_str().unwrap().starts_with("det-sin in a defshader"));
        // Without the prelude's list (an old prelude), shader bodies are not checked.
        assert!(lint(&[("main.ys", main), ("src/10-fns.ys", other)], &pre.replace("sh-known-names", "other-names")).is_empty());
    }

    #[test]
    fn default_arguments_make_two_arities() {
        let main = "!ys-0\ndefn a(): pick([1]) + pick([1] 0) + pick([1] 0 1)\n";
        let k = kinds(&lint(&[("main.ys", main)], PRE));
        assert_eq!(k.len(), 1, "{k:?}");
        assert!(k[0].2.contains("takes 1 or 2 arguments, not 3"), "{k:?}");
    }

    #[test]
    fn layout_only_when_asked() {
        let src = vec![("main.ys".to_string(), "defn f(x):  \r\n  x\t\n\n\n".to_string())];
        let plain = request(&json!({"op": "lint"}), &src, PRE).unwrap();
        assert!(plain["problems"].as_array().unwrap().iter().all(|p| p["kind"] != "layout"), "{plain}");
        let r = request(&json!({"op": "lint", "layout": true, "max-line": 8}), &src, PRE).unwrap();
        let layout: Vec<(u64, &str, &str)> = r["problems"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["kind"] == "layout")
            .map(|p| (p["line"].as_u64().unwrap(), p["rule"].as_str().unwrap(), p["msg"].as_str().unwrap()))
            .collect();
        assert_eq!(
            layout,
            vec![
                (1, "crlf", "CRLF line ends (\\r\\n); use \\n"),
                (1, "long-line", "line is 12 characters, longer than 8"),
                (1, "trailing-whitespace", "trailing whitespace"),
                (2, "trailing-whitespace", "trailing whitespace"),
                (3, "trailing-blank-lines", "2 blank lines at the end of the file"),
            ]
        );
        let r = request(&json!({"op": "lint", "layout": true}), &[("main.ys".to_string(), "x =: 1\nprintln: x".to_string())], PRE).unwrap();
        let ps = r["problems"].as_array().unwrap();
        assert!(ps.iter().any(|p| p["rule"] == "final-newline" && p["line"] == 2), "{r}");
        let clean = request(&json!({"op": "lint", "layout": true, "max-line": 80}), &[("main.ys".to_string(), "x =: 1\nprintln: x\n".to_string())], PRE).unwrap();
        assert!(clean["problems"].as_array().unwrap().is_empty(), "{clean}");
        // Trailing spaces in a block scalar are text, which fmt keeps: not flagged.
        let block = "defn f():\n  s =: |\n    two spaces  \n  =>: s   \n";
        let ws: Vec<usize> = layout_problems("a.ys", block, None).iter().map(|p| p.line as usize).collect();
        assert_eq!(ws, vec![4]);
    }

    #[test]
    fn lint_yaml_levels_and_allow_comments() {
        let src = vec![("main.ys".to_string(), "defn f(a):\n  b =: 1\n  c =: 2  # lint: allow(unused-local)\n  =>: nosuch(a)\n".to_string())];
        let lint = |req: Json| {
            let r = request(&req, &src, PRE).unwrap();
            r["problems"].as_array().unwrap().iter().map(|p| (p["rule"].as_str().unwrap().to_string(), p["line"].as_u64().unwrap(), p["severity"].as_str().unwrap().to_string())).collect::<Vec<_>>()
        };
        let s = |r: &str, l: u64, sev: &str| (r.to_string(), l, sev.to_string());
        assert_eq!(lint(json!({"op": "lint"})), vec![s("unused-local", 2, "warning"), s("unknown-name", 4, "error")], "c is allowed by its comment");
        let cfg = json!({"rules": {"unused-local": "error", "unknown-name": "off"}, "groups": {"nope": "off"}});
        let got = lint(json!({"op": "lint", "config": cfg}));
        assert_eq!(got, vec![s("lint-config", 1, "warning"), s("unused-local", 2, "error")]);
        let r = request(&json!({"op": "lint", "config": cfg}), &src, PRE).unwrap();
        assert_eq!(r["problems"][0]["file"], "lint.yaml");
        assert_eq!(r["problems"][1]["group"], "suspicious");
        let got = lint(json!({"op": "lint", "config": cfg, "overrides": {"correctness": "error", "suspicious": "off"}}));
        assert_eq!(got, vec![s("lint-config", 1, "error"), s("unknown-name", 4, "error")], "the command line wins");
        let rules = request(&json!({"op": "rules"}), &[], PRE).unwrap();
        assert!(rules["rules"].as_array().unwrap().iter().any(|r| r["id"] == "wrong-arity" && r["group"] == "correctness" && r["level"] == "error"));
    }

    #[test]
    fn format_op() {
        let r = request(&json!({"op": "format", "text": "x =: 1  \r\n\n"}), &[], PRE).unwrap();
        assert_eq!(r, json!({"changed": true, "text": "x =: 1\n"}));
        let r = request(&json!({"op": "format", "text": "x =: 1\n"}), &[], PRE).unwrap();
        assert_eq!(r["changed"], false);
        let e = request(&json!({"op": "format", "text": "defn f(x):  \n  x =: \"a: b\" c\n  nope\n"}), &[], PRE).unwrap_err();
        assert!(matches!(e, CodeError::Format(_)), "{e:?}");
    }

    #[test]
    fn every_problem_names_its_rule() {
        let src = vec![("main.ys".to_string(), "defn clamp(x): x\ndefn list(x): x\ndefn f(a):\n  b =: 1\n  =>: nosuch(clamp(a 2))\n".to_string())];
        let r = request(&json!({"op": "lint"}), &src, PRE).unwrap();
        let mut rules: Vec<&str> = r["problems"].as_array().unwrap().iter().map(|p| p["rule"].as_str().unwrap()).collect();
        rules.sort();
        assert_eq!(rules, vec!["shadow-core", "shadow-prelude", "unknown-name", "unused-local", "wrong-arity"], "{r}");
    }

    #[test]
    fn names_from_other_files_and_shadowing() {
        let main = "!ys-0\ndefn init(env): helper(1)\n";
        let other = "!ys-0\ndefn helper(x): x\ndefn list(x): x\ndefn clamp(x): x\n";
        let k = kinds(&lint(&[("main.ys", main), ("src/10-a.ys", other)], PRE));
        assert!(k.iter().any(|(kind, line, _)| kind == "shadow" && *line == 3), "{k:?}");
        assert!(k.iter().any(|(kind, line, msg)| kind == "shadow" && *line == 4 && msg.contains("prelude")), "{k:?}");
        // clamp is the game's now: one argument is right.
        assert!(!k.iter().any(|(kind, ..)| kind == "unknown" || kind == "arity"), "{k:?}");
    }

    #[test]
    fn syntax_errors_name_their_place() {
        let k = kinds(&lint(&[("main.ys", "!ys-0\ndefn a(:\n  b c d: e\n")], PRE));
        assert_eq!(k.len(), 1, "{k:?}");
        assert_eq!(k[0].0, "syntax");
    }

    /// A `": "` in a string: the hint, and the line of the file itself (also
    /// without a `!ys` header), with no second place from the joined source.
    #[test]
    fn colon_in_a_string_is_explained_at_the_files_own_line() {
        let body = "defn view(s):\n  x =: 1\n  y =: str(\"Tools: \" 1)\n  =>: x\n";
        for (text, line) in [(format!("!ys-0\n{body}"), 4), (body.to_string(), 3)] {
            let k = kinds(&lint(&[("main.ys", &text)], PRE));
            assert_eq!(k.len(), 1, "{k:?}");
            assert_eq!((k[0].0.as_str(), k[0].1), ("syntax", line), "{k:?}");
            assert!(k[0].2.contains("hint: likely a ': ' inside a plain scalar"), "{k:?}");
            assert!(!k[0].2.contains(" at L"), "{k:?}");
        }
    }

    #[test]
    fn mixed_infix_in_call_arguments_is_flagged_at_its_line() {
        let main = "!ys-0\ndefn view(s):\n  x =: 1\n  y =: vector((x * 2) + (x / 2) 5)\n  =>: y\n";
        let ps = lint(&[("main.ys", main)], PRE);
        let k = kinds(&ps);
        assert_eq!(k.len(), 1, "{k:?}");
        assert_eq!((k[0].0.as_str(), k[0].1), ("syntax", 4), "{k:?}");
        assert!(k[0].2.contains("`+` follows a parenthesised group"), "{k:?}");
        assert_eq!(ps[0]["rule"], "infix-run-in-args", "{ps:?}");
    }

    /// app-id-domain: an app-id from another domain than the id's warns
    /// (a fork that kept it); one that only renames the name part, or no
    /// id, doesn't; `# lint: allow` takes it back.
    #[test]
    fn app_id_from_another_domain_warns() {
        let rules = |main: &str| {
            lint(&[("main.ys", main)], PRE).iter().filter(|p| p["rule"] == "app-id-domain").map(|p| p["line"].as_u64().unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(rules("!ys-0\ndefn config()::\n  id: alice.dev/farm\n  app-id: dev.bogay.farm\n"), [4]);
        assert!(rules("!ys-0\ndefn config()::\n  id: bogay.dev/farm\n  app-id: dev.bogay.farm-days\n").is_empty());
        assert!(rules("!ys-0\ndefn config()::\n  app-id: dev.bogay.farm\n").is_empty());
        assert!(rules("!ys-0\ndefn config()::\n  id: alice.dev/farm\n  app-id: dev.bogay.farm # lint: allow(app-id-domain)\n").is_empty());
    }

    #[test]
    fn config_keys_the_host_knows_and_perf() {
        let main = "!ys-0\ndefn config()::\n  title: Pong\n  widht: 640\ndefn view(s): Math/sin(s)\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let ask = |extra: Json| {
            let mut r = json!({"op": "lint", "only": ["main.ys"]});
            for (k, v) in extra.as_object().unwrap() {
                r[k] = v.clone();
            }
            request(&r, &src, PRE).unwrap()["problems"].as_array().unwrap().clone()
        };
        let got = |ps: &[Json]| ps.iter().map(|p| format!("{}:{} {} {}", p["line"], p["col"], p["rule"].as_str().unwrap(), p["severity"].as_str().unwrap())).collect::<Vec<_>>();
        let ps = ask(json!({"config-keys": ["title", "width"]}));
        assert_eq!(got(&ps), ["5:15 math-interop error", "4:3 unknown-config-key warning"], "{ps:?}");
        assert!(ps[1]["msg"].as_str().unwrap().contains("did you mean \"width\""), "{ps:?}");
        assert_eq!(ps[1]["group"], "engine");
        // Without the host's keys (the browser today) nothing is said.
        assert_eq!(got(&ask(json!({}))), ["5:15 math-interop error"]);
        let off = ask(json!({"config-keys": ["title"], "config": {"groups": {"engine": "off", "correctness": "warning"}}}));
        assert_eq!(got(&off), ["5:15 math-interop warning"]);
    }

    #[test]
    fn lint_as_rule_functions_and_package_rules() {
        let main = "!ys-0\ndefmacro defsystem [name args & body]: nil\ndefsystem step(s dt):\n  s + dt\ndefsystem bad(s):\n  nosuch(s)\ndefn update(s in): say(s)\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let ask = |r: Json| request(&r, &src, PRE).unwrap()["problems"].as_array().unwrap().clone();
        let rules = |ps: &[Json]| ps.iter().map(|p| format!("{}:{}", p["line"], p["rule"].as_str().unwrap())).collect::<Vec<_>>();
        // Without lint-as the macro's body isn't checked.
        let plain = ask(json!({"op": "lint", "only": ["main.ys"]}));
        assert!(!rules(&plain).contains(&"6:unknown-name".to_string()), "{plain:?}");
        // With it, defsystem is a defn: its unknown name is found, and the
        // names it defines are known.
        let config = json!({"lint-as": {"defsystem": "defn"}, "custom": [{"id": "g/no-say", "function": "lint-say", "message": "no say here"}]});
        let files = json!([["lint/rules.ys", "defn lint-say(form ctx): (str(first(form)) == \"say\") && (ctx.defn == \"update\")\n"]]);
        let pkg = json!({"physics": {"config": {"custom": [{"id": "no-move", "pattern": "move($$$)", "group": "engine"}], "lint-as": {"defsystem": "fn"}},
                                     "files": []}});
        let src2 = vec![("main.ys".to_string(), format!("{main}x =: move(1 2)\n"))];
        let ps = request(&json!({"op": "lint", "only": ["main.ys"], "config": config, "lint-files": files, "packages": pkg}), &src2, PRE).unwrap()["problems"].as_array().unwrap().clone();
        let got = rules(&ps);
        assert!(got.contains(&"6:unknown-name".to_string()), "{got:?}");
        assert!(got.contains(&"7:g/no-say".to_string()), "{got:?}");
        assert!(got.contains(&"8:physics/no-move".to_string()), "the package's rule, under its name: {got:?}");
        assert!(!got.iter().any(|g| g.contains("lint-config")), "the game's lint-as wins quietly: {ps:?}");
        // The analysis cache doesn't keep lint-as for the next request.
        assert!(!rules(&ask(json!({"op": "lint", "only": ["main.ys"]}))).contains(&"6:unknown-name".to_string()));
    }

    #[test]
    fn native_plugin_rules() {
        let main = "!ys-0\n\
                    defn ui(s)::\n  rows: [1, 1]\n  children:\n  - paragraph: hi\n    id: top\n  - paragraph: there\n    id: top\n\
                    defn rows(t):\n  table-query t::\n    wher: []\n\
                    defn talk():\n  yarn-compile: |\n    title: a\n    ---\n    <<if>>\n    ===\n\
                    defn fine(t):\n  table-query t::\n    where: []\n\
                    defn show(s):\n  tui-buffer: ui(s) {}\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let ask = |r: Json| request(&r, &src, PRE).unwrap()["problems"].as_array().unwrap().clone();
        let got = |ps: &[Json]| ps.iter().map(|p| format!("{}:{}:{} {} {}", p["line"], p["col"], p["end"], p["rule"].as_str().unwrap(), p["severity"].as_str().unwrap())).collect::<Vec<_>>();
        let ps = ask(json!({"op": "lint", "only": ["main.ys"]}));
        let g = got(&ps);
        let plugins: Vec<&String> = g.iter().filter(|r| r.contains('/')).collect();
        assert_eq!(plugins, ["8:9:11 tui/duplicate-id error", "11:5:8 table/unknown-option error", "13:3:14 yarn/bad-script error"], "{ps:?}");
        let msg = |id: &str| ps.iter().find(|p| p["rule"] == id).unwrap()["msg"].as_str().unwrap().to_string();
        assert!(msg("table/unknown-option").contains("it takes where, search"), "{ps:?}");
        assert!(msg("yarn/bad-script").starts_with("this Yarn doesn't compile:"), "{ps:?}");
        assert!(msg("tui/duplicate-id").contains("\"top\""), "{ps:?}");
        assert_eq!(ps.iter().find(|p| p["rule"] == "tui/duplicate-id").unwrap()["kind"], "plugin");
        // lint.yaml sets their levels like any rule's.
        let off = ask(json!({"op": "lint", "only": ["main.ys"], "config": {"rules": {"tui/duplicate-id": "off", "yarn/bad-script": "warning"}}}));
        let g = got(&off);
        assert!(!g.iter().any(|r| r.contains("tui/")), "{g:?}");
        assert!(g.contains(&"13:3:14 yarn/bad-script warning".to_string()), "{g:?}");
        // --rules lists them.
        let all = crate::rules::rules_json();
        assert!(all["rules"].as_array().unwrap().iter().any(|r| r["id"] == "yarn/bad-script" && r["level"] == "error"));
    }

    #[test]
    fn plugin_rules_only_for_games_that_use_the_plugin() {
        // No tui call: a tree of ids and children isn't a tui ui; a game's
        // own table-query and yarn-compile aren't the plugins'.
        let main = "!ys-0\n\
                    defn tree():\n  =>::\n    id: root\n    rows: [1]\n    children:\n    - id: a\n    - id: a\n\
                    defn table-query(t o): o\n\
                    defn yarn-compile(x): x\n\
                    defn draw(s):\n  =>: vector(table-query(1 {\"wher\" 1}) yarn-compile(\"<<if>>\") tree())\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let ps = request(&json!({"op": "lint"}), &src, PRE).unwrap()["problems"].as_array().unwrap().clone();
        assert!(!ps.iter().any(|p| p["kind"] == "plugin"), "{ps:?}");
        // A tui game: an editor-style tree (no rows or cols) is still not a ui node.
        let main = "!ys-0\n\
                    defn tree():\n  =>::\n    id: root\n    children:\n    - id: a\n    - id: a\n\
                    defn draw(s):\n  =>: tui-buffer({\"paragraph\" \"hi\"} {})\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let ps = request(&json!({"op": "lint"}), &src, PRE).unwrap()["problems"].as_array().unwrap().clone();
        assert!(!ps.iter().any(|p| p["kind"] == "plugin"), "{ps:?}");
    }

    #[test]
    fn every_plugin_rule_loads() {
        let mut c = crate::rules::Config::default();
        c.add_plugins();
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        for p in crate::plugins::all() {
            for r in p.rules() {
                assert!(r.id.chars().all(|ch| ch.is_ascii_lowercase() || ch == '-'), "{}/{} is kebab-case", p.name(), r.id);
            }
        }
    }

    #[test]
    fn traps_are_flagged_at_their_line() {
        let main = "!ys-0\ndefn update(s in):\n  m =: update(s :a inc)\n  =>: m\ndefn draw(s):\n  x =: clojure.string/join(\", \" s)\n  y =: x + 1 * 2\n  =>: vector(x y)\n";
        let ps = lint(&[("main.ys", main)], PRE);
        let got: Vec<(String, u64)> = ps.iter().map(|p| (p["rule"].as_str().unwrap().to_string(), p["line"].as_u64().unwrap())).collect();
        assert_eq!(
            got,
            [("core-update".to_string(), 3), ("namespace-slash".to_string(), 6), ("mixed-operators".to_string(), 7)],
            "the namespace-slash one has no unknown-name beside it: {ps:?}"
        );
        assert!(ps.iter().all(|p| p["group"] == "correctness" && p["severity"] == "error"), "{ps:?}");
    }

    #[test]
    fn completes_locals_game_prelude_and_core_names() {
        let main = "!ys-0\ndefn update(s in):\n  claw =: 1\n  =>: s\ndefn clay(): 2\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let r = request(&json!({"op": "complete", "prefix": "cla", "file": "main.ys", "line": 4}), &src, PRE).unwrap();
        let names: Vec<&str> = r["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
        assert_eq!(names[..3.min(names.len())], ["claw", "clay", "clamp"], "{names:?}");
        let r = request(&json!({"op": "complete", "prefix": "assoc-"}), &src, PRE).unwrap();
        assert_eq!(r["items"][0]["name"], "assoc-in");
        assert_eq!(r["items"][0]["kind"], "core");
    }

    #[test]
    fn completes_package_addresses_the_caller_lists() {
        let src = vec![("main.ys".to_string(), "!ys-0\n".to_string())];
        let addresses = json!([{"name": "pack://ui/blue", "kind": "address"}, {"name": "pack://ui/click", "kind": "address"}, {"name": "pack://sfx/b", "kind": "address"}]);
        let names = |prefix: &str| -> Vec<String> {
            let r = request(&json!({"op": "complete", "prefix": prefix, "addresses": addresses}), &src, PRE).unwrap();
            r["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(names("pack://ui/"), ["pack://ui/blue", "pack://ui/click"]);
        assert_eq!(names("pack://"), ["pack://ui/blue", "pack://ui/click", "pack://sfx/b"]);
        assert_eq!(names("pack://ui/blue"), Vec::<String>::new());
        let r = request(&json!({"op": "complete", "prefix": "pack://"}), &src, PRE).unwrap();
        assert_eq!(r["items"], json!([]), "no addresses listed, none offered");
    }

    /// Native plugins' functions are core names: completed, and not unknown.
    #[cfg(feature = "spatial")]
    #[test]
    fn knows_native_plugin_functions() {
        let main = "!ys-0\ndefn update(s in):\n  =>: grid-pairs(spatial-grid(s.ents 16))\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let r = request(&json!({"op": "complete", "prefix": "grid-p"}), &src, PRE).unwrap();
        assert_eq!((r["items"][0]["name"].as_str(), r["items"][0]["kind"].as_str()), (Some("grid-pairs"), Some("core")), "{r}");
        assert_eq!(r["items"][0]["sig"], "grid-pairs(g r?)", "{r}");
        let r = request(&json!({"op": "def-of", "name": "grid-near"}), &src, PRE).unwrap();
        assert!(r["doc"].as_str().unwrap().contains("within r of [x y]"), "{r}");
        let r = request(&json!({"op": "lint"}), &src, PRE).unwrap();
        assert_eq!(r["problems"], json!([]), "{r}");
    }

    #[test]
    fn def_of_finds_locals_game_and_prelude_definitions() {
        let main = "!ys-0\ndefn update(s in):\n  claw =: 1\n  =>: clamp(claw 0 1)\n";
        let src = vec![("main.ys".to_string(), main.to_string())];
        let r = request(&json!({"op": "def-of", "name": "claw", "file": "main.ys", "line": 4}), &src, PRE).unwrap();
        assert_eq!((r["kind"].as_str(), r["line"].as_u64(), r["col"].as_u64()), (Some("local"), Some(3), Some(3)));
        let r = request(&json!({"op": "def-of", "name": "clamp"}), &src, PRE).unwrap();
        assert_eq!((r["file"].as_str(), r["line"].as_u64()), (Some(PRELUDE_FILE), Some(2)));
        assert_eq!(r["sig"], "clamp(x lo hi)");
        assert_eq!(r["doc"], "Keep x between lo and hi.");
        assert_eq!(request(&json!({"op": "def-of", "name": "nothing"}), &src, PRE).unwrap_err(), CodeError::NoDefinition("nothing".into()));
    }

    #[test]
    fn load_order_puts_files_by_name_then_main() {
        let ps: Vec<String> = ["src/20-b.ys", "plugins/p/10-a.ys", "main.ys", "src/10-a.ys", "src/notes.txt", "plugins/hex/05-hex.ys"].iter().map(|s| s.to_string()).collect();
        assert_eq!(load_order(&ps), ["plugins/hex/05-hex.ys", "src/10-a.ys", "plugins/p/10-a.ys", "src/20-b.ys", "main.ys"]);
        let order = ["p".to_string(), "hex".to_string()];
        assert_eq!(load_order_in(&ps, Some(&order)), ["plugins/p/10-a.ys", "plugins/hex/05-hex.ys", "src/10-a.ys", "src/20-b.ys", "main.ys"]);
    }

    /// A name defined twice resolves to the file that loads last (it
    /// replaces the other at run time), and the earlier one is flagged.
    #[test]
    fn a_later_file_wins_a_duplicate() {
        let src: Vec<(String, String)> = [("src/10-a.ys", "!ys-0
defn f(x): x
"), ("main.ys", "!ys-0
defn f(x y): x
defn init(env): f(1 2)
")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        let sources = load_order(&src.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>())
            .into_iter()
            .map(|p| src.iter().find(|(q, _)| *q == p).unwrap().clone())
            .collect::<Vec<_>>();
        let r = request(&json!({"op": "def-of", "name": "f"}), &sources, PRE).unwrap();
        assert_eq!(r["file"], "main.ys");
        let ps = request(&json!({"op": "lint"}), &sources, PRE).unwrap();
        let k = kinds(ps["problems"].as_array().unwrap());
        assert_eq!(k.len(), 2, "{k:?}");
        assert!(k.iter().all(|x| x.0 == "duplicate"), "{k:?}");
        // Reported on both files: the loser names the winner, the winner the loser.
        let on = |f: &str| ps["problems"].as_array().unwrap().iter().find(|p| p["file"] == f).map(|p| p["msg"].as_str().unwrap().to_string());
        assert!(on("src/10-a.ys").unwrap().contains("main.ys"), "{k:?}");
        assert!(on("main.ys").unwrap().contains("src/10-a.ys"), "{k:?}");
        let only = request(&json!({"op": "lint", "only": ["main.ys"]}), &sources, PRE).unwrap();
        assert_eq!(only["problems"].as_array().unwrap().len(), 1);
        assert_eq!(unchecked_files(&json!({"files": {"main.ys": "", "machine/src/bot.ys": "", "src/a.ys": ""}})), vec!["machine/src/bot.ys"]);
    }
}
