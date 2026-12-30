//! Reading one file: its front end's Clojure walked for what it defines,
//! refers to and binds, and the problems seen on the way (cached by text).

use super::{Def, FileInfo, Local, MACROS, Problem, Ref, SPECIALS, config, plugin_of};
use gay_ys::value::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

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
    /// clojure.core's names and the native plugins' (`nav/path`) for completion, sorted.
    pub(super) static CORE_SORTED: Vec<String> = {
        let mut v: Vec<String> = CORE.with(|c| c.iter().filter(|n| !n.contains('/') && !n.contains("__") && *n != "&").cloned().collect());
        v.extend(crate::plugins::all().iter().flat_map(|p| p.functions()).map(|f| f.name).filter(|n| n.contains('/')).map(str::to_string));
        v.sort();
        v
    };
    static CACHE: RefCell<HashMap<(String, u64), Rc<FileInfo>>> = RefCell::new(HashMap::new());
    /// lint.yaml's `lint-as` for the lint running now (rules.rs): a macro
    /// the walk reads as the built-in form it names.
    pub(super) static LINT_AS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

fn text_hash(t: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

/// A file's analysis, from the cache when its text was seen before.
pub(super) fn file_info(path: &str, text: &str) -> Rc<FileInfo> {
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
pub(super) fn code_end(line: &[char]) -> usize {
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
pub(super) fn name_char(c: char) -> bool {
    c.is_alphanumeric() || "-_?!*+<>'$%&".contains(c)
}

pub(super) struct Walker<'a> {
    file: &'a str,
    lines: Vec<Vec<char>>,
    /// Lines of `lines` above the file's own (a `!ys-0` the prelude lacks).
    shift: u32,
    /// List (by its items' address) -> YS line and column.
    pub(super) at: HashMap<usize, (u32, u32)>,
    pub(super) pos: (u32, u32),
    /// Where the next local's name is looked for: the start of the fn it
    /// is in, then after the last one found (lets come in source order,
    /// and the same name is often bound again: `st =: ...` lines).
    cursor: (u32, u32),
    /// Lines (0-based) before this were taken by definitions found.
    def_cursor: u32,
    pub(super) max_line: u32,
    scope: Vec<usize>,
    /// Inside a fn or a let (top-level defs are only seen outside).
    pub(super) depth: usize,
    within: Rc<[Rc<str>]>,
    pub(super) info: FileInfo,
}

impl Walker<'_> {
    /// Where name is written, at or after the current position (else the
    /// current position): line and first and last column, 1-based.
    pub(super) fn find(&self, name: &str) -> (u32, u32, u32) {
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

    pub(super) fn here(&self, line: u32) -> u32 {
        line.saturating_sub(self.shift).max(1)
    }

    pub(super) fn problem(&mut self, line: u32, col: u32, end: u32, severity: &'static str, kind: &'static str, msg: String) {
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

    pub(super) fn sym(&mut self, name: &str, argc: Option<usize>) {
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

    pub(super) fn walk(&mut self, v: &Value) {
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

    pub(super) fn list(&mut self, f: &[Value]) {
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
            let x = f.get(2).map(|x| expand_head(kernel_fn(x))).unwrap_or(Value::Nil);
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
            for p in ["defn ", "defn- ", "defasks ", "defasks- ", "defkernel ", "defkernel- ", "defmacro ", "defonce ", ""] {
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
        let private = super::private::private_def(&text).is_some() && plugin_of(self.file).is_some();
        let sig = signature(name, &text, kind, &params);
        let doc = doc_above(&self.lines, line as usize - 1);
        let line = self.here(line);
        self.info.defs.push(Def { name: name.to_string(), file: self.file.to_string(), line, col, kind, arities, sig, doc, private });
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
            self.walk_all(c.get(1..).unwrap_or_default());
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
/// The function in a `defkernel`'s `(gay.kernel/of (fn ...))`.
fn kernel_fn(x: &Value) -> &Value {
    match x {
        Value::List(l) => match l.as_slice() {
            [of, f] if of.as_sym() == Some("gay.kernel/of") => f,
            _ => x,
        },
        _ => x,
    }
}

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
                (ps, c.get(1..).unwrap_or_default().to_vec())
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
    // Only a plugin's: the game's own code rolls on the game's seed.
    let seeds = if super::plugin_of(path).is_some() { crate::plugin_seed::find(&clj) } else { Vec::new() };
    for t in seeds {
        let (line, col) = at_line(t.off);
        let severity = crate::rules::rule(t.rule).map_or("warning", |r| crate::rules::default_level(r).name());
        info.problems.push(Problem { file: path.to_string(), line, col, end: col, severity, kind: "engine", msg: t.msg, rule: t.rule });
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
    info.config = config::place(&clj, &lines, shift, at_line);
    info.problems.extend(config::app_id_domain(path, &info.config));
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
