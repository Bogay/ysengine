//! What `fs` effects decide, without touching a file: path checks, `user://`
//! routing, the text a write puts down, request ids, answers and error
//! texts, and what `watch` reports. src/files.rs does the desktop's IO with
//! it, and the browser compiles this file unchanged into web/engine
//! (web/engine/src/fs.rs), whose folders (web/fs.js) only store files. So the
//! two answer alike, and the property tests on `parse_path` and the checks
//! (src/sandbox_tests.rs, the tests below) cover both.
//!
//! Every function here is pure: no `std::fs`, no clock, nothing from the
//! rest of the engine but the YAML and JSON writer.

use crate::yaml_out;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Component, Path};

/// The prefix of paths in the player's own folder (`Files::user`).
pub const USER: &str = "user://";

/// The prefix of the engine's own files, which games can only read.
pub const ENGINE: &str = "engine://";

/// `engine://notices.yaml`: the third-party notices (notices.yaml at the
/// repo root, build/notices.rs), embedded in the binary and the web module.
pub const ENGINE_NOTICES: &str = include_str!("../notices.yaml");

/// Is this effect an `fs` request?
pub fn is_effect(e: &Value) -> bool {
    e.get("fs").is_some_and(Value::is_string)
}

/// The id a request is answered under: a string as it is, anything else as
/// JSON text, "fs" when there is none.
pub fn request_id(e: &Value) -> String {
    match e.get("id") {
        None | Some(Value::Null) => "fs".into(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// A checked relative path: its parts, none of them empty, `.` or `..`.
/// `""` and `"."` are the root itself.
pub fn parse_path(p: &str) -> Result<Vec<&str>, String> {
    if p.is_empty() || p == "." {
        return Ok(Vec::new());
    }
    if p.starts_with('/') || p.contains('\\') || p.contains('\0') || (p.len() > 1 && p.as_bytes()[1] == b':') {
        return Err(format!("{p:?}: paths are relative and use /"));
    }
    let parts: Vec<&str> = p.trim_end_matches('/').split('/').collect();
    if parts.iter().any(|s| s.is_empty() || *s == "." || *s == "..") {
        return Err(format!("{p:?}: no empty, . or .. parts in a path"));
    }
    // Each part must stay one plain name to the OS too: on Windows a part
    // like "C:x" is a drive, and joining it would leave the root.
    if parts.iter().any(|s| {
        let mut c = Path::new(s).components();
        !matches!((c.next(), c.next()), (Some(Component::Normal(n)), None) if n == *s)
    }) {
        return Err(format!("{p:?}: paths are relative and use /"));
    }
    Ok(parts)
}

/// Where a path is: in the player's folder (`user://`) or the game's, and
/// its checked parts there (none for the folder itself).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub user: bool,
    pub parts: Vec<String>,
}

impl Target {
    pub fn is_root(&self) -> bool {
        self.parts.is_empty()
    }
}

/// What a place allows: whether it has a `user://` folder, and which
/// writes it refuses.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rules {
    /// There is a `user://` folder (not in the editor game itself).
    pub user: bool,
    /// Nothing may be written (replay, shot, test).
    pub read_only: bool,
    /// The game's own folder takes no writes, `user://` still does (a bundle).
    pub root_read_only: bool,
}

/// The folder a path is in and its parts there.
pub fn target(p: &str, rules: &Rules) -> Result<Target, String> {
    let (user, rest) = match p.strip_prefix(USER) {
        Some(_) if !rules.user => return Err(format!("{p:?}: there is no user:// folder here")),
        Some(rest) => (true, rest),
        None => (false, p),
    };
    Ok(Target { user, parts: parse_path(rest)?.into_iter().map(str::to_string).collect() })
}

/// May this path be changed here?
fn writable(p: &str, rules: &Rules) -> Result<(), String> {
    if rules.read_only {
        return Err("files are read-only here (replay, shot or test)".into());
    }
    if rules.root_read_only && !p.starts_with(USER) {
        return Err(format!("{p:?}: the game's own folder is read-only in a bundle; write under user:// instead"));
    }
    Ok(())
}

/// The text a `write` of `yaml` data puts down over a file that has `old`
/// text: the engine's YAML, but with the keys in the file's order (new keys
/// after them). None when the request is not a YAML write or `old` is not
/// YAML, and the checked request's own text stands.
pub fn rewrite_over(r: &Value, old: &str) -> Option<String> {
    let d = r.get("yaml")?;
    if r.get("text").is_some() {
        return None;
    }
    let order = crate::load::yaml_order(old)?;
    Some(yaml_header(r.get("header")).ok()? + &yaml_out::to_yaml_ordered(d, &order))
}

/// What a checked request does.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    List,
    /// `as`: text (also when missing), yaml, json or image; checked when
    /// the bytes are there (`read_answer`).
    Read { as_: Option<String> },
    /// A read of an engine file (`engine://notices.yaml`): the caller
    /// answers it from `engine_answer`, with no folder.
    Engine { as_: Option<String> },
    /// The text to write, header and all.
    Write { text: String },
    /// Fails with `clash` when `to` exists (the caller looks).
    Rename { to: Target, clash: String },
    Delete,
    Mkdir,
    /// The watched paths, each checked.
    Watch { paths: Vec<String> },
    /// The editor's Code tool: the caller answers it.
    Code,
    /// The editor's Packages tool (src/pkg.rs `answer`): the caller answers it.
    Pkg,
}

/// A checked request: what to do, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub op: Op,
    /// The path as the game wrote it ("" when it gave none).
    pub path: String,
    pub at: Target,
    /// How answers name the path: as written, or "." for the folder.
    pub shown: String,
}

/// Check a request before any IO: its path, where it goes, whether it may
/// write there, and what a write puts down. What's left to the caller is
/// what only the files can tell (missing files, a clash on rename, a folder
/// in the way) and the symlink check of a real disk.
pub fn check(r: &Value, rules: &Rules) -> Result<Request, String> {
    let op = r.get("fs").and_then(Value::as_str).unwrap_or("");
    let path = match r.get("path") {
        None | Some(Value::Null) => "",
        Some(Value::String(s)) => s.as_str(),
        Some(other) => return Err(format!("path must be a string, got {other}")),
    };
    let root = || Target { user: false, parts: Vec::new() };
    if op == "code" {
        let bad = ysc_host::code::unchecked_files(r);
        if !bad.is_empty() {
            return Err(format!("code: files {bad:?} are not checked; only main.ys, src/*.ys and plugins/<name>/*.ys (under \"root\") are"));
        }
        // "root": a folder (of the game, or user://) to check instead of the game's own.
        return match r.get("root") {
            None | Some(Value::Null) => Ok(Request { op: Op::Code, path: path.into(), at: root(), shown: ".".into() }),
            Some(Value::String(p)) => {
                let at = target(p, rules).map_err(|e| format!("code: root {e}"))?;
                Ok(Request { op: Op::Code, path: path.into(), at, shown: p.clone() })
            }
            Some(other) => Err(format!("code: root must be a string, got {other}")),
        };
    }
    if op == "pkg" {
        if rules.read_only || rules.root_read_only {
            return Err("pkg: packages can only change in a folder being edited".into());
        }
        return Ok(Request { op: Op::Pkg, path: path.into(), at: root(), shown: ".".into() });
    }
    if op == "watch" {
        let paths: Vec<String> = match r.get("paths") {
            Some(Value::Array(a)) => a.iter().map(|p| p.as_str().map(str::to_string).ok_or("watch: paths are strings")).collect::<Result<_, _>>()?,
            None | Some(Value::Null) => if path.is_empty() { Vec::new() } else { vec![path.to_string()] },
            Some(other) => return Err(format!("watch: paths must be a list, got {other}")),
        };
        for p in &paths {
            target(p, rules)?;
        }
        return Ok(Request { op: Op::Watch { paths }, path: path.into(), at: root(), shown: ".".into() });
    }
    if path.starts_with(ENGINE) {
        if op != "read" {
            return Err(format!("{path:?}: engine:// files are read-only; only read works"));
        }
        if path != "engine://notices.yaml" {
            return Err(format!("{path:?}: no such engine file (engine://notices.yaml is the one)"));
        }
        let as_ = r.get("as").and_then(Value::as_str).map(str::to_string);
        return Ok(Request { op: Op::Engine { as_ }, path: path.into(), at: root(), shown: path.into() });
    }
    let at = target(path, rules)?;
    let shown = if path.is_empty() { ".".to_string() } else { path.to_string() };
    let op = match op {
        "list" => Op::List,
        "read" => Op::Read { as_: r.get("as").and_then(Value::as_str).map(str::to_string) },
        "write" => {
            writable(path, rules)?;
            let text = if let Some(t) = r.get("text") {
                t.as_str().ok_or("write: text must be a string")?.to_string()
            } else if let Some(d) = r.get("yaml") {
                yaml_header(r.get("header"))? + &yaml_out::to_yaml(d)
            } else if let Some(d) = r.get("json") {
                yaml_out::to_json(d)
            } else {
                return Err("write needs text, yaml or json".into());
            };
            if at.is_root() {
                return Err("write needs a path".into());
            }
            Op::Write { text }
        }
        "rename" => {
            writable(path, rules)?;
            let to = r.get("to").and_then(Value::as_str).ok_or("rename needs \"to\"")?;
            writable(to, rules)?;
            if path.starts_with(USER) != to.starts_with(USER) {
                return Err("rename: both paths must be under user://, or neither".into());
            }
            let dest = target(to, rules)?;
            if at.is_root() || dest.is_root() {
                return Err("rename can't move the folder itself".into());
            }
            Op::Rename { to: dest, clash: format!("rename: {to} already exists") }
        }
        "delete" => {
            writable(path, rules)?;
            if at.is_root() {
                return Err("delete can't remove the folder itself".into());
            }
            Op::Delete
        }
        "mkdir" => {
            writable(path, rules)?;
            Op::Mkdir
        }
        other => return Err(format!("unknown fs operation {other:?} (list, read, write, rename, delete, mkdir, watch, code, pkg)")),
    };
    Ok(Request { op, path: path.into(), at, shown })
}

impl Request {
    /// A user folder nothing was written to yet is empty: listing it when
    /// it doesn't exist answers no entries.
    pub fn empty_if_missing(&self) -> bool {
        self.op == Op::List && self.at.user && self.at.is_root()
    }

    /// The error text of a failed storage call (`what` names the
    /// operation): "not found", or the storage's own message.
    pub fn io_error(&self, what: &str, not_found: bool, message: &str) -> String {
        io_error(what, &self.shown, not_found, message)
    }
}

/// "read a.json: not found", "write b.yaml: <the storage's message>".
pub fn io_error(what: &str, shown: &str, not_found: bool, message: &str) -> String {
    if not_found { format!("{what} {shown}: not found") } else { format!("{what} {shown}: {message}") }
}

/// A `list` answer: the entries (name, folder?, size) by name.
pub fn list_answer(mut entries: Vec<(String, bool, u64)>) -> Value {
    entries.sort();
    let entries: Vec<Value> = entries.into_iter().map(|(name, dir, size)| json!({"name": name, "dir": dir, "size": size})).collect();
    json!({ "entries": entries })
}

/// A `read` answer from the file's bytes: text, data or a PNG's size
/// (src/load.rs `FsRead`, the fuzzed parser).
pub fn read_answer(bytes: Vec<u8>, as_: Option<&str>, shown: &str) -> Result<Value, String> {
    crate::load::load::<crate::load::FsRead>(crate::load::FsInput { bytes, as_, shown }).map(|d| d.0).map_err(|e| e.0)
}

/// The answer to a read of an engine file (`Op::Engine`).
pub fn engine_answer(as_: Option<&str>, shown: &str) -> Result<Value, String> {
    read_answer(ENGINE_NOTICES.as_bytes().to_vec(), as_, shown)
}

/// The paths a write, rename or delete request changes.
pub fn written_paths(r: &Value) -> Vec<String> {
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    match r.get("fs").and_then(Value::as_str) {
        Some("write" | "delete") => s("path").into_iter().collect(),
        Some("rename") => s("path").into_iter().chain(s("to")).collect(),
        _ => Vec::new(),
    }
}

/// The comment lines a yaml write starts with: each line of `header`
/// (a string) behind `# `. Nothing without one.
pub fn yaml_header(h: Option<&Value>) -> Result<String, String> {
    match h {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.lines().map(|l| if l.is_empty() { "#\n".to_string() } else { format!("# {l}\n") }).collect()),
        Some(_) => Err("write: header must be a string".into()),
    }
}

/// The name a watch reports a file directly in the watched folder `p` by.
pub fn stamp_key(p: &str, name: &str) -> String {
    if p.is_empty() || p == "." {
        name.to_string()
    } else if p == USER {
        format!("{USER}{name}")
    } else {
        format!("{}/{name}", p.trim_end_matches('/'))
    }
}

/// What a watch saw of each file under its paths, by path: the desktop
/// keeps modification times and sizes, the browser the text.
pub type Stamp<S> = BTreeMap<String, S>;

/// One `watch` request: its paths and what their files looked like.
#[derive(Debug, Clone)]
struct Watch<S> {
    id: String,
    paths: Vec<String>,
    stamp: Stamp<S>,
}

/// The `watch` requests in force. The caller looks at the files (`paths`
/// in order, one stamp each); this decides what changed.
#[derive(Debug, Clone)]
pub struct Watches<S> {
    list: Vec<Watch<S>>,
}

impl<S> Default for Watches<S> {
    fn default() -> Self {
        Watches { list: Vec::new() }
    }
}

impl<S: Clone + PartialEq> Watches<S> {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Forget every watch (the game started again).
    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// Start, replace, or with no paths stop the watch `id`.
    pub fn set(&mut self, id: String, paths: Vec<String>, stamp: Stamp<S>) {
        self.list.retain(|w| w.id != id);
        if !paths.is_empty() {
            self.list.push(Watch { id, paths, stamp });
        }
    }

    /// Each watch's paths, in the order `restamp` and `poll` take stamps.
    pub fn paths(&self) -> Vec<&[String]> {
        self.list.iter().map(|w| w.paths.as_slice()).collect()
    }

    /// The game wrote these paths: take their new state (`fresh`, one stamp
    /// per watch) as seen, so the game's own writes aren't reported.
    pub fn restamp(&mut self, fresh: Vec<Stamp<S>>, wrote: &[String]) {
        for (w, now) in self.list.iter_mut().zip(fresh) {
            for p in wrote {
                match now.get(p) {
                    Some(v) => {
                        w.stamp.insert(p.clone(), v.clone());
                    }
                    None => {
                        w.stamp.remove(p);
                    }
                }
            }
        }
    }

    /// `{id: {"changed" [path ...]}}` for each watch whose files differ
    /// from the last look (`fresh`, one stamp per watch), else None.
    pub fn poll(&mut self, fresh: Vec<Stamp<S>>) -> Option<Map<String, Value>> {
        let mut out = Map::new();
        for (w, now) in self.list.iter_mut().zip(fresh) {
            if now == w.stamp {
                continue;
            }
            let mut changed: Vec<String> = now.iter().filter(|(k, v)| w.stamp.get(*k) != Some(v)).map(|(k, _)| k.clone()).collect();
            changed.extend(w.stamp.keys().filter(|k| !now.contains_key(*k)).cloned());
            changed.sort();
            w.stamp = now;
            out.insert(w.id.clone(), json!({ "changed": changed }));
        }
        (!out.is_empty()).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const ALL: Rules = Rules { user: true, read_only: false, root_read_only: false };

    fn err(r: Value, rules: &Rules) -> String {
        check(&r, rules).unwrap_err()
    }

    #[test]
    fn pkg_requests_need_a_folder_being_edited() {
        assert_eq!(check(&json!({"fs": "pkg", "op": "list"}), &ALL).unwrap().op, Op::Pkg);
        for rules in [Rules { read_only: true, ..ALL }, Rules { root_read_only: true, ..ALL }] {
            assert!(check(&json!({"fs": "pkg"}), &rules).unwrap_err().contains("being edited"));
        }
    }

    #[test]
    fn engine_files_are_read_only_and_fixed() {
        let ok = check(&json!({"fs": "read", "path": "engine://notices.yaml", "as": "yaml"}), &Rules { read_only: true, ..ALL }).unwrap();
        assert_eq!(ok.op, Op::Engine { as_: Some("yaml".into()) });
        assert!(err(json!({"fs": "write", "path": "engine://notices.yaml", "text": "x"}), &ALL).contains("read-only"));
        assert!(err(json!({"fs": "delete", "path": "engine://notices.yaml"}), &ALL).contains("read-only"));
        assert!(err(json!({"fs": "read", "path": "engine://other.yaml"}), &ALL).contains("no such engine file"));
        let d = engine_answer(Some("yaml"), "engine://notices.yaml").unwrap();
        assert!(d["data"]["native"]["crates"].as_array().is_some_and(|c| c.len() > 10), "{}", &d.to_string()[..100]);
    }

    #[test]
    fn user_paths_route_to_the_user_folder() {
        assert_eq!(target("user://levels/a.json", &ALL), Ok(Target { user: true, parts: vec!["levels".into(), "a.json".into()] }));
        assert_eq!(target("scenes/", &ALL), Ok(Target { user: false, parts: vec!["scenes".into()] }));
        assert_eq!(target("user://", &ALL).map(|t| t.is_root()), Ok(true));
        assert!(target("user://../main.ys", &ALL).is_err());
        let none = Rules::default();
        assert_eq!(target("user://", &none), Err("\"user://\": there is no user:// folder here".into()));
        assert!(check(&json!({"fs": "list", "path": "user://"}), &ALL).unwrap().empty_if_missing());
        assert!(!check(&json!({"fs": "list", "path": "user://a"}), &ALL).unwrap().empty_if_missing());
    }

    /// Saving over a hand-written scene keeps its key order (top level, nested
    /// maps, entities by id, flow maps); new keys follow in the usual order.
    #[test]
    fn a_save_keeps_the_files_key_order() {
        let old = "# my level\nentities:\n- {pos: [1, 2], id: b}\n- id: a\n  look:\n    rect: [4, 4]\n    color: red\n  name: A\n  pos: [0, 0]\nformat: 1\nsize: [320, 180]\n";
        // The data as the engine has it (sorted by serde_json), and one new entity and key.
        let data = json!({
            "format": 1, "size": [320, 180], "title": "t",
            "entities": [
                {"id": "a", "look": {"color": "red", "rect": [4, 4]}, "name": "A", "pos": [0, 0]},
                {"id": "b", "pos": [1, 2]},
                {"id": "c", "pos": [3, 3]}
            ]
        });
        let r = json!({"fs": "write", "path": "scenes/x.yaml", "yaml": data});
        let kept = rewrite_over(&r, old).unwrap();
        assert_eq!(
            kept,
            "entities:\n- id: a\n  look:\n    rect: [4, 4]\n    color: red\n  name: A\n  pos: [0, 0]\n- pos: [1, 2]\n  id: b\n- id: c\n  pos: [3, 3]\nformat: 1\nsize: [320, 180]\ntitle: t\n"
        );
        // Without a file to follow, or with text or json, the checked request's own text stands.
        assert_eq!(rewrite_over(&r, "a: [").map(|_| ()), None);
        assert_eq!(rewrite_over(&json!({"fs": "write", "path": "a", "json": {"b": 1}}), old), None);
        // A second save is the same bytes.
        assert_eq!(rewrite_over(&r, &kept).unwrap(), kept);
    }

    #[test]
    fn writes_put_down_the_engines_yaml_and_json() {
        let w = |r: Value| match check(&r, &ALL).unwrap().op {
            Op::Write { text } => text,
            other => panic!("{other:?}"),
        };
        assert_eq!(w(json!({"fs": "write", "path": "a", "yaml": {"id": "x", "pos": [1.0, 2.5]}})), "id: x\npos: [1, 2.5]\n");
        assert_eq!(w(json!({"fs": "write", "path": "a", "json": {"b": 1, "a": [true]}})), "{\n  \"a\": [\n    true\n  ],\n  \"b\": 1\n}\n");
        assert_eq!(
            w(json!({"fs": "write", "path": "a", "yaml": {"size": [8, 8]}, "header": "Generated by a tool\n\nedit the source\n"})),
            "# Generated by a tool\n#\n# edit the source\nsize: [8, 8]\n"
        );
        assert_eq!(err(json!({"fs": "write", "path": "a", "yaml": {}, "header": 3}), &ALL), "write: header must be a string");
        assert_eq!(err(json!({"fs": "write", "path": "", "text": "x"}), &ALL), "write needs a path");
        assert_eq!(err(json!({"fs": "write", "path": "a"}), &ALL), "write needs text, yaml or json");
    }

    #[test]
    fn bad_requests_say_why() {
        assert!(err(json!({"fs": "rename", "path": "user://a", "to": "a"}), &ALL).contains("both paths"));
        assert!(err(json!({"fs": "rename", "path": "a", "to": "user://a"}), &ALL).contains("both paths"));
        assert_eq!(err(json!({"fs": "rename", "path": "a"}), &ALL), "rename needs \"to\"");
        assert_eq!(err(json!({"fs": "rename", "path": "a", "to": "."}), &ALL), "rename can't move the folder itself");
        assert_eq!(err(json!({"fs": "delete", "path": "user://"}), &ALL), "delete can't remove the folder itself");
        assert_eq!(err(json!({"fs": "list", "path": 3}), &ALL), "path must be a string, got 3");
        assert!(err(json!({"fs": "frobnicate"}), &ALL).starts_with("unknown fs operation \"frobnicate\""));
        assert_eq!(err(json!({"fs": "watch", "paths": "a"}), &ALL), "watch: paths must be a list, got \"a\"");
        assert_eq!(err(json!({"fs": "watch", "paths": [1]}), &ALL), "watch: paths are strings");
        assert!(err(json!({"fs": "watch", "paths": ["../x"]}), &ALL).contains("no empty, . or .."));
        let ro = Rules { read_only: true, ..ALL };
        assert!(err(json!({"fs": "mkdir", "path": "a"}), &ro).contains("read-only"));
        let bundle = Rules { root_read_only: true, ..ALL };
        assert!(err(json!({"fs": "write", "path": "a", "text": ""}), &bundle).contains("write under user://"));
        assert!(check(&json!({"fs": "write", "path": "user://a", "text": ""}), &bundle).is_ok());
        assert_eq!(read_answer(b"a: [1".to_vec(), Some("toml"), "x").unwrap_err(), "read: unknown \"as\" \"toml\" (use text, yaml, json or image)");
        assert_eq!(read_answer(b"nope".to_vec(), Some("image"), "a.png").unwrap_err(), "read a.png: not a PNG image");
        assert_eq!(io_error("read", "user://a.json", true, ""), "read user://a.json: not found");
    }

    #[test]
    fn lists_come_by_name_in_code_point_order() {
        let a = list_answer(vec![("b".into(), false, 1), ("ä".into(), true, 0), ("B".into(), false, 2)]);
        let names: Vec<&str> = a["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["B", "b", "ä"]);
    }

    #[test]
    fn watches_report_changes_but_not_own_writes() {
        let st = |kv: &[(&str, &str)]| kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Stamp<String>>();
        let mut w = Watches::default();
        w.set("disk".into(), vec!["scenes".into(), "main.ys".into()], st(&[("scenes/a.yaml", "1"), ("main.ys", "m")]));
        assert_eq!(w.poll(vec![st(&[("scenes/a.yaml", "1"), ("main.ys", "m")])]), None);
        let got = w.poll(vec![st(&[("scenes/a.yaml", "2"), ("scenes/b.yaml", "3")])]).unwrap();
        assert_eq!(Value::Object(got), json!({"disk": {"changed": ["main.ys", "scenes/a.yaml", "scenes/b.yaml"]}}));
        // The game wrote a.yaml and deleted b.yaml: nothing to report.
        w.restamp(vec![st(&[("scenes/a.yaml", "9")])], &["scenes/a.yaml".into(), "scenes/b.yaml".into()]);
        assert_eq!(w.poll(vec![st(&[("scenes/a.yaml", "9")])]), None);
        w.set("disk".into(), vec![], Stamp::new());
        assert!(w.is_empty());
        assert_eq!(stamp_key("", "a"), "a");
        assert_eq!(stamp_key(USER, "a"), "user://a");
        assert_eq!(stamp_key("user://lv/", "a"), "user://lv/a");
        assert_eq!(stamp_key("scenes/", "a"), "scenes/a");
    }

    fn piece() -> impl Strategy<Value = String> {
        prop_oneof![
            Just(String::new()),
            Just(".".to_string()),
            Just("..".to_string()),
            Just("user:".to_string()),
            Just("C:".to_string()),
            Just("\\".to_string()),
            "[a-z.]{1,4}",
        ]
    }

    fn path() -> impl Strategy<Value = String> {
        (prop::option::of(Just(USER)), prop::collection::vec(piece(), 0..4), prop::bool::ANY)
            .prop_map(|(u, parts, slash)| format!("{}{}{}", u.unwrap_or(""), parts.join("/"), if slash { "/" } else { "" }))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(3000))]

        /// Whatever a request asks, a checked one names only plain parts,
        /// in the folder its path says (user:// or not), and changes
        /// nothing in a read-only place or the game's folder of a bundle.
        #[test]
        fn a_checked_request_stays_in_its_folder(op in 0..7usize, p in path(), to in path(), user in any::<bool>(), ro in any::<bool>(), bundle in any::<bool>()) {
            let op = ["list", "read", "write", "rename", "delete", "mkdir", "watch"][op];
            let rules = Rules { user, read_only: ro, root_read_only: bundle };
            let r = json!({"fs": op, "path": p, "to": to, "text": "x", "paths": [p, to]});
            let Ok(req) = check(&r, &rules) else { return Ok(()) };
            let plain = |t: &Target| t.parts.iter().all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0']));
            prop_assert!(plain(&req.at));
            prop_assert_eq!(req.at.user, p.starts_with(USER) && !matches!(req.op, Op::Watch { .. }));
            prop_assert!(user || !req.at.user);
            let writes = matches!(req.op, Op::Write { .. } | Op::Rename { .. } | Op::Delete | Op::Mkdir);
            prop_assert!(!(writes && ro));
            prop_assert!(!(writes && bundle && !req.at.user));
            if let Op::Rename { to: dest, .. } = &req.op {
                prop_assert_eq!(dest.user, req.at.user);
                prop_assert!(plain(dest) && !dest.is_root() && !req.at.is_root());
            }
            if let Op::Watch { paths } = &req.op {
                for w in paths {
                    prop_assert!(target(w, &rules).is_ok());
                }
            }
        }
    }
}
