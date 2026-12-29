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
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

mod asks;
mod config;
mod defscript;
mod private;
mod project;
mod read;
mod scenes;
mod shader;
mod shader_flow;

pub use private::{plugin_clash, plugin_of, private_names, public_names};
use project::{Meaning, Project, core_json, def_json, internal, layout_problems, occurrences};
pub(crate) use read::is_core;
use read::{CORE_SORTED, LINT_AS, file_info};

/// The path the prelude goes by in answers (its text is `prelude`'s answer).
pub const PRELUDE_FILE: &str = "prelude.ys";

/// The game's lint configuration (crate::rules), where its problems go.
pub const LINT_FILE: &str = "lint.yaml";

/// Names the engine defines for a game outside the prelude: the plugins
/// line (`engine-plugins`), the fonts it measured, the shaping natives (text_fns.rs), JSON and YAML.
const ENGINE_NAMES: &[&str] =
    &["engine-plugins", "engine-fonts", "text-impl-advs", "text-impl-width", "text-impl-xs", "json/load", "json/dump", "yaml/load", "yaml/dump"];

/// clojure.core names a game defines on purpose: the engine calls them.
const ENTRY_POINTS: &[&str] = &["update"];

/// The special forms ysc's compiler knows (eval/compiler.rs `compile_list`).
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
    /// A `defn-` in a plugin's file: only that plugin sees it (code/private.rs).
    private: bool,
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
    config: Vec<config::Placed>,
    /// The Clojure the file compiles to and where its lists start in the
    /// file (offset to line and column), for lint.yaml's custom rules.
    clj: String,
    places: HashMap<usize, (u32, u32)>,
    /// Its `defscript`s, for the `scripts` op (code/defscript.rs).
    scripts: Vec<Json>,
    /// The calls in its defshader bodies: name, line, first and last column.
    shader_calls: Vec<(String, u32, u32, u32)>,
    /// Its shaders and shader fns, for the reads browsers refuse.
    shaders: Vec<shader::Shader>,
    /// The calls a shader may make (the prelude's `sh-known-names`).
    shader_known: Vec<String>,
}

/// `[[path, text] ...]` from a request.
fn pairs(v: Option<&Json>) -> Vec<(String, String)> {
    v.and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_str()?.to_string())))
        .collect()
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
///   `layout` true: the `layout_problems` too, with `max-line`; `config`:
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
            // What the host passes in about the game's folder: unused
            // plugin folders, the scenes and prefabs (code/scenes.rs).
            if only.as_ref().is_none_or(|o| o.contains(&"main.ys")) {
                problems.extend(scenes::problems(&p, req, &config, sources));
            }
            // The game's own plugins' public names, against the prefixes
            // the host passes in (crates/gay-formats/src/plugin_manifest.rs `prefixes`).
            if let Some(Json::Object(pre)) = req.get("plugin-prefixes") {
                for (path, text) in sources {
                    let Some(plugin) = plugin_of(path) else { continue };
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
                asks::add(&mut ps, path, text, &config);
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
                if let Some(known) = config::Known::of(req) {
                    let level = config.level(path, "unknown-config-key");
                    let r = crate::rules::rule("unknown-config-key").expect("a rule");
                    for at in &info.config {
                        if level == crate::rules::Level::Off || allows.allows(at.line, r) {
                            continue;
                        }
                        let Some((msg, stops)) = known.problem(&at.key) else { continue };
                        let name = at.key.path.rsplit('.').next().unwrap_or_default();
                        let end = at.col + name.chars().count() as u32 - 1;
                        // A key that stops the game is an error at any level.
                        let severity = if stops { "error" } else { level.name() };
                        let p = Problem { file: path.clone(), line: at.line, col: at.col, end, severity, kind: "engine", msg, rule: "unknown-config-key" };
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
            let mut game: Vec<&Def> = p.files.iter().flat_map(|(_, i)| i.defs.iter()).filter(|d| d.seen_from(s("file").unwrap_or(""))).collect();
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
            if let Some(d) = p.global(s("file").unwrap_or(""), name) {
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

/// The game's source files among paths (relative to the game folder):
/// src/*.ys and `plugins/<name>/*.ys` (and the built-in `plugins/<name>/*.ys`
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

#[cfg(test)]
mod tests;
