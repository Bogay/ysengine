//! The whole game: its files and the prelude analysed together, what each
//! name means, and the problems that take more than one file (or the text's layout).

use super::read::{code_end, file_info, is_core, name_char, CORE_NS};
use super::{Def, ENGINE_NAMES, ENTRY_POINTS, FileInfo, Local, MACROS, PRELUDE_FILE, Problem};
use serde_json::{Value as Json, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What a name refers to: references are the uses that mean the same.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Meaning {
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
pub(super) fn occurrences(text: &str, name: &str) -> Vec<(u32, u32, u32)> {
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
pub(super) struct Project {
    pub(super) files: Vec<(String, Rc<FileInfo>)>,
    pub(super) prelude: Rc<FileInfo>,
    /// Name -> its definition: the game's (the last file loaded wins, as it
    /// does at run time), else the prelude's.
    pub(super) globals: HashMap<String, Def>,
    /// The plugins' private definitions by name, in load order.
    pub(super) privates: HashMap<String, Vec<Def>>,
    macros: HashSet<String>,
    /// The reads in its shaders that browsers refuse, once asked for.
    branch_reads: std::cell::OnceCell<Vec<Problem>>,
}

impl Project {
    pub(super) fn new(sources: &[(String, String)], prelude: &str) -> Project {
        let prelude = file_info(PRELUDE_FILE, prelude);
        let files: Vec<(String, Rc<FileInfo>)> = sources.iter().map(|(p, t)| (p.clone(), file_info(p, t))).collect();
        let mut globals: HashMap<String, Def> = HashMap::new();
        for d in &prelude.defs {
            globals.entry(d.name.clone()).or_insert_with(|| d.clone());
        }
        let mut game: HashMap<String, Def> = HashMap::new();
        let mut privates: HashMap<String, Vec<Def>> = HashMap::new();
        for d in files.iter().flat_map(|(_, i)| &i.defs) {
            if d.private {
                privates.entry(d.name.clone()).or_default().push(d.clone());
            } else {
                game.insert(d.name.clone(), d.clone());
            }
        }
        globals.extend(game);
        let macros = globals.values().filter(|d| d.kind == "macro").map(|d| d.name.clone()).collect();
        Project { files, prelude, globals, privates, macros, branch_reads: Default::default() }
    }

    /// The native plugins whose functions the game calls by their own
    /// names (not ones the game or the prelude defines).
    pub(super) fn plugins_used(&self) -> HashSet<&'static str> {
        let called: HashSet<&str> = self.files.iter().flat_map(|(f, i)| i.refs.iter().map(|r| r.name.as_str()).filter(|n| self.global(f, n).is_none())).collect();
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
    pub(super) fn problems(&self, path: &str, info: &FileInfo, is_prelude: bool) -> Vec<Problem> {
        let mut out = info.problems.clone();
        for r in &info.refs {
            if r.within.iter().any(|w| self.macros.contains(&**w)) {
                continue;
            }
            let end = r.col + r.name.chars().count() as u32 - 1;
            let global = self.global(path, &r.name);
            if global.is_none() && !self.known(&r.name) {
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
                    msg: self.unknown(&r.name),
                    rule: "",
                });
                continue;
            }
            if let (Some(n), Some(d)) = (r.argc, global)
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
                if d.private || d.doc.contains("shadow-ok") {
                } else if is_core(&d.name) && !MACROS.contains(&d.name.as_str()) && !ENTRY_POINTS.contains(&d.name.as_str()) {
                    out.push(p("shadow", "shadow-core", format!("{} replaces clojure.core's {} for all code, the prelude's too", d.name, d.name)));
                } else if self.prelude.defs.iter().any(|x| x.name == d.name && !x.doc.contains("define its own")) {
                    out.push(p("shadow", "shadow-prelude", format!("{} replaces the prelude's {}", d.name, d.name)));
                }
                if let Some(last) = self.global(path, &d.name)
                    && last.file != path
                    && last.file != PRELUDE_FILE
                {
                    out.push(p("duplicate", "", format!("{} is defined again in {} (line {}), which loads later and wins", d.name, last.file, last.line)));
                } else if let Some(last) = self.global(path, &d.name)
                    && last.file == path
                    && let Some((f, e)) = self.files.iter().take_while(|(f, _)| f != path).find_map(|(f, i)| i.defs.iter().find(|x| x.name == d.name && x.seen_from(path)).map(|x| (f, x)))
                {
                    out.push(p("duplicate", "", format!("{} is also defined in {} (line {}), which loads earlier and loses to this one", d.name, f, e.line)));
                }
            }
        }
        out.extend(self.shader_problems(path, info));
        out.extend(self.branch_reads.get_or_init(|| self.shader_branch_reads()).iter().filter(|p| p.file == path).cloned());
        out.sort_by_key(|p| (p.line, p.col));
        out
    }

    pub(super) fn info(&self, path: &str) -> Option<&Rc<FileInfo>> {
        if path == PRELUDE_FILE {
            return Some(&self.prelude);
        }
        self.files.iter().find(|(p, _)| p == path).map(|(_, i)| i)
    }

    /// What name means on line (1-based) of path, at col (1-based, when
    /// known): a local there, else a definition (the game's over the
    /// prelude's), else clojure.core's.
    pub(super) fn meaning(&self, path: &str, line: u32, col: Option<u32>, name: &str) -> Meaning {
        if let Some(l) = self.local_at_col(path, line, col, name) {
            return Meaning::Local(path.to_string(), l.line, l.col);
        }
        if let Some(d) = self.global(path, name) {
            return Meaning::Def(d.file.clone(), d.line, d.col);
        }
        if is_core(name) {
            return Meaning::Core;
        }
        Meaning::Unknown
    }

    /// The local named name in scope on line (1-based) of path.
    pub(super) fn local_at(&self, path: &str, line: u32, name: &str) -> Option<&Local> {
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

pub(super) fn def_json(d: &Def) -> Json {
    json!({"name": d.name, "kind": d.kind, "file": d.file, "line": d.line, "col": d.col, "sig": d.sig, "doc": d.doc})
}

/// A core name as completion and def-of give it; a native plugin's
/// function (`crate::plugins`) has its own signature and doc.
pub(super) fn core_json(name: &str, doc: &str) -> Json {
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
pub(super) fn layout_problems(path: &str, text: &str, max_line: Option<usize>) -> Vec<Problem> {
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
pub(super) fn internal(name: &str) -> bool {
    name.contains("-impl-") || name.contains("/impl-")
}
