//! `fs` effects: list, read and write files inside one root folder.
//!
//! A game returns `{"fs" "read" "id" "lvl" "path" "scenes/level1.yaml" "as"
//! "yaml"}` from `update` (or `init`), and the next update's input answers it
//! in `input.fs` = `{"lvl": {"data" ...}}`. The operations:
//!
//! - `list` path → `{"entries" [{"name" n "dir" bool "size" n} ...]}`
//! - `read` path `as` text|yaml|json → `{"text" s}` or `{"data" d}`; `as`
//!   image reads a PNG's size: `{"data" {"size" [w h]}}`
//! - `write` path with `text` s, `yaml` data or `json` data → `{"ok" true}`
//! - `rename` path `to` q, `delete` path, `mkdir` path → `{"ok" true}`
//! - `code` `op` lint|complete|def-of|prelude (`files` {path text}: unsaved
//!   edits) → what crates/ysc-host/src/code.rs answers: the game's YS
//!   checked, completed and searched without running it (the editor's Code
//!   tool)
//! - `watch` `paths` [p ...] → `{"ok" true}`; from then on, when a file in
//!   those paths (a file, or the files directly in a folder) is added,
//!   changed or removed by something else, an input brings
//!   `{"changed" [path ...]}` under the watch's id (see `poll_watches`).
//!   The game's own writes are not reported. A new watch with the same id
//!   replaces it; `paths` [] stops it.
//! - any failure → `{"error" "message"}`
//!
//! Paths are relative and `/`-separated, with no `..`, inside the root: the
//! game's folder under `run`, the folder given to `gay-engine edit <dir>`.
//! Paths that start with `user://` are in the player's own folder for the
//! game instead (`Files::user`): `<game>/user/` under `run`, the player's
//! data folder (next to the saves) in a bundle, whose own folder takes no
//! writes.
//! Writes go to a temp file that is then renamed over the target. YAML is
//! written by src/yaml_out.rs, the same bytes as in the browser.
//!
//! The answers are part of the input, so `--record` writes them and `replay`
//! and `shot` play them back. Those never write: a request a recording does
//! not answer is answered read-only (writes fail).

use crate::yaml_out;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Reads and writes (`run`, `edit`).
    Write,
    /// Reads only; writes fail (`replay`, `shot`, `test`).
    Read,
}

/// The prefix of paths in the player's own folder (see `Files::user`).
pub const USER: &str = "user://";

#[derive(Debug, Clone)]
pub struct Files {
    pub root: PathBuf,
    pub access: Access,
    /// Where `user://` paths are: the player's own folder for this game,
    /// which keeps what the game writes for the player (`<game>/user/`
    /// under `run`, the player's data folder in a bundle). None where
    /// there is none (the editor game itself).
    pub user: Option<PathBuf>,
    /// The root itself takes no writes (a bundle's game folder, which may be
    /// read-only or replaced by an update); `user://` paths still do.
    pub root_read_only: bool,
    /// The `watch` requests in force (see `poll_watches`).
    watches: Vec<Watch>,
}

/// One `watch` request: its paths and what their files looked like.
#[derive(Debug, Clone)]
struct Watch {
    id: String,
    paths: Vec<String>,
    stamp: Stamp,
}

/// Each watched file's modification time and size, by its path.
type Stamp = BTreeMap<String, (Option<SystemTime>, u64)>;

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
        !matches!((c.next(), c.next()), (Some(std::path::Component::Normal(n)), None) if n == *s)
    }) {
        return Err(format!("{p:?}: paths are relative and use /"));
    }
    Ok(parts)
}

impl Files {
    pub fn new(root: &Path, access: Access) -> Files {
        Files { root: root.to_path_buf(), access, user: None, root_read_only: false, watches: Vec::new() }
    }

    /// The same, with `user://` paths in `user`.
    pub fn with_user(mut self, user: PathBuf) -> Files {
        self.user = Some(user);
        self
    }

    /// Answer requests, as the value of input.fs: `{id: answer}`. A later
    /// request with the same id wins, as they run in order.
    pub fn answer(&mut self, requests: &[Value]) -> Value {
        let mut out = Map::new();
        let mut wrote = Vec::new();
        for r in requests {
            let a = match r.get("fs").and_then(Value::as_str) {
                Some("watch") => self.watch(r),
                _ => self.run(r),
            };
            if a.is_ok() {
                wrote.extend(written_paths(r));
            }
            let a = a.unwrap_or_else(|e| json!({ "error": e }));
            out.insert(request_id(r), a);
        }
        if !wrote.is_empty() {
            self.restamp(&wrote);
        }
        Value::Object(out)
    }

    /// Start (or replace, or with no paths stop) a watch.
    fn watch(&mut self, r: &Value) -> Result<Value, String> {
        let id = request_id(r);
        let paths: Vec<String> = match r.get("paths") {
            Some(Value::Array(a)) => a.iter().map(|p| p.as_str().map(str::to_string).ok_or("watch: paths are strings")).collect::<Result<_, _>>()?,
            None | Some(Value::Null) => r.get("path").and_then(Value::as_str).map(|p| vec![p.to_string()]).unwrap_or_default(),
            Some(other) => return Err(format!("watch: paths must be a list, got {other}")),
        };
        for p in &paths {
            self.resolve(p)?;
        }
        self.watches.retain(|w| w.id != id);
        if !paths.is_empty() {
            let stamp = self.stamp(&paths);
            self.watches.push(Watch { id, paths, stamp });
        }
        Ok(json!({ "ok": true }))
    }

    /// The files under these paths: a path that is a file, or the files
    /// directly in a path that is a folder. Missing paths have none.
    fn stamp(&self, paths: &[String]) -> Stamp {
        let mut out = Stamp::new();
        for p in paths {
            let Ok(at) = self.resolve(p) else { continue };
            let Ok(meta) = std::fs::metadata(&at) else { continue };
            if meta.is_file() {
                out.insert(p.clone(), (meta.modified().ok(), meta.len()));
                continue;
            }
            let Ok(dir) = std::fs::read_dir(&at) else { continue };
            for e in dir.flatten() {
                let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
                // Our own temp files (write_atomic) come and go.
                if name.starts_with('.') && name.ends_with(".tmp") {
                    continue;
                }
                let Ok(m) = std::fs::metadata(e.path()) else { continue };
                if m.is_file() {
                    let key = if p.is_empty() || p == "." {
                        name
                    } else if p == USER {
                        format!("{USER}{name}")
                    } else {
                        format!("{}/{name}", p.trim_end_matches('/'))
                    };
                    out.insert(key, (m.modified().ok(), m.len()));
                }
            }
        }
        out
    }

    /// The game wrote these paths: take their new state as seen, so the
    /// watches don't report the game's own writes.
    fn restamp(&mut self, wrote: &[String]) {
        let fresh: Vec<Stamp> = self.watches.iter().map(|w| self.stamp(&w.paths)).collect();
        for (w, now) in self.watches.iter_mut().zip(fresh) {
            for p in wrote {
                match now.get(p) {
                    Some(v) => {
                        w.stamp.insert(p.clone(), *v);
                    }
                    None => {
                        w.stamp.remove(p);
                    }
                }
            }
        }
    }

    /// Look at the watched files again: `{id: {"changed" [path ...]}}` for
    /// each watch whose files changed since the last look, else None.
    /// Read-only files (replay, shot, test) never report: their inputs
    /// already hold what happened.
    pub fn poll_watches(&mut self) -> Option<Map<String, Value>> {
        if self.access == Access::Read || self.watches.is_empty() {
            return None;
        }
        let mut out = Map::new();
        let fresh: Vec<Stamp> = self.watches.iter().map(|w| self.stamp(&w.paths)).collect();
        for (w, now) in self.watches.iter_mut().zip(fresh) {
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

    /// Forget every watch (the game started again).
    pub fn clear_watches(&mut self) {
        self.watches.clear();
    }

    /// The folder a path is in and the path inside it: `user://` paths are
    /// in the user folder, the rest in the root.
    fn split<'a>(&'a self, p: &'a str) -> Result<(&'a Path, &'a str), String> {
        match p.strip_prefix(USER) {
            Some(rest) => {
                let user = self.user.as_deref().ok_or_else(|| format!("{p:?}: there is no user:// folder here"))?;
                Ok((user, rest))
            }
            None => Ok((&self.root, p)),
        }
    }

    /// Where a path is on disk. Refuses paths that leave its folder, also
    /// through a symlink.
    fn resolve(&self, p: &str) -> Result<PathBuf, String> {
        let (base, rest) = self.split(p)?;
        let parts = parse_path(rest)?;
        let full = parts.iter().fold(base.to_path_buf(), |acc, s| acc.join(s));
        // The user folder appears with the first write; until then nothing
        // in it exists, so nothing can lead out of it.
        if p.starts_with(USER) && !base.exists() {
            return Ok(full);
        }
        // The deepest part that exists must be inside the folder.
        let root = base.canonicalize().map_err(|e| format!("the folder {}: {e}", base.display()))?;
        let mut probe = full.as_path();
        loop {
            if let Ok(real) = probe.canonicalize() {
                if !real.starts_with(&root) {
                    return Err(format!("{p:?} leaves the folder"));
                }
                break;
            }
            match probe.parent() {
                Some(up) => probe = up,
                None => break,
            }
        }
        Ok(full)
    }

    /// May this path be changed? Not in replay, shot or test, and not in a
    /// bundle's own folder (only under user://).
    fn writable(&self, p: &str) -> Result<(), String> {
        match self.access {
            Access::Read => Err("files are read-only here (replay, shot or test)".into()),
            Access::Write if self.root_read_only && !p.starts_with(USER) => {
                Err(format!("{p:?}: the game's own folder is read-only in a bundle; write under user:// instead"))
            }
            Access::Write => Ok(()),
        }
    }

    fn run(&self, r: &Value) -> Result<Value, String> {
        let op = r.get("fs").and_then(Value::as_str).unwrap_or("");
        let path = match r.get("path") {
            None | Some(Value::Null) => "",
            Some(Value::String(s)) => s.as_str(),
            Some(other) => return Err(format!("path must be a string, got {other}")),
        };
        if op == "code" {
            return self.code(r);
        }
        let at = self.resolve(path)?;
        let shown = if path.is_empty() { "." } else { path };
        let is_root = parse_path(self.split(path)?.1)?.is_empty();
        let io = |what: &str, e: std::io::Error| match e.kind() {
            std::io::ErrorKind::NotFound => format!("{what} {shown}: not found"),
            _ => format!("{what} {shown}: {e}"),
        };
        match op {
            "list" => {
                let mut entries = Vec::new();
                // A user folder nothing was written to yet is empty.
                if path == USER && !at.exists() {
                    return Ok(json!({ "entries": [] }));
                }
                for e in std::fs::read_dir(&at).map_err(|e| io("list", e))? {
                    let e = e.map_err(|e| io("list", e))?;
                    let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
                    // Metadata follows symlinks, so a link to a folder lists as one.
                    let meta = std::fs::metadata(e.path()).ok();
                    let dir = meta.as_ref().is_some_and(|m| m.is_dir());
                    let size = meta.filter(|m| m.is_file()).map(|m| m.len()).unwrap_or(0);
                    entries.push((name, dir, size));
                }
                entries.sort();
                let entries: Vec<Value> =
                    entries.into_iter().map(|(name, dir, size)| json!({"name": name, "dir": dir, "size": size})).collect();
                Ok(json!({ "entries": entries }))
            }
            "read" => {
                let bytes = std::fs::read(&at).map_err(|e| io("read", e))?;
                if r.get("as").and_then(Value::as_str) == Some("image") {
                    let (w, h) = png_size(&bytes).ok_or_else(|| format!("read {shown}: not a PNG image"))?;
                    return Ok(json!({ "data": { "size": [w, h] } }));
                }
                let text = String::from_utf8(bytes).map_err(|_| format!("read {shown}: not UTF-8 text"))?;
                match r.get("as").and_then(Value::as_str).unwrap_or("text") {
                    "text" => Ok(json!({ "text": text })),
                    "yaml" => match crate::scenes::parse_yaml(&text) {
                        Ok(d) => Ok(json!({ "data": d })),
                        Err(e) => Err(format!("read {shown}: {e:#}")),
                    },
                    "json" => match serde_json::from_str::<Value>(&text) {
                        Ok(d) => Ok(json!({ "data": d })),
                        Err(e) => Err(format!("read {shown}: {e}")),
                    },
                    other => Err(format!("read: unknown \"as\" {other:?} (use text, yaml, json or image)")),
                }
            }
            "write" => {
                self.writable(path)?;
                let text = if let Some(t) = r.get("text") {
                    t.as_str().ok_or("write: text must be a string")?.to_string()
                } else if let Some(d) = r.get("yaml") {
                    yaml_header(r.get("header"))? + &yaml_out::to_yaml(d)
                } else if let Some(d) = r.get("json") {
                    yaml_out::to_json(d)
                } else {
                    return Err("write needs text, yaml or json".into());
                };
                if is_root {
                    return Err("write needs a path".into());
                }
                write_atomic(&at, text.as_bytes()).map_err(|e| io("write", e))?;
                Ok(json!({ "ok": true }))
            }
            "rename" => {
                self.writable(path)?;
                let to = r.get("to").and_then(Value::as_str).ok_or("rename needs \"to\"")?;
                self.writable(to)?;
                if path.starts_with(USER) != to.starts_with(USER) {
                    return Err("rename: both paths must be under user://, or neither".into());
                }
                let dest = self.resolve(to)?;
                if is_root || parse_path(self.split(to)?.1)?.is_empty() {
                    return Err("rename can't move the folder itself".into());
                }
                if dest.exists() {
                    return Err(format!("rename: {to} already exists"));
                }
                if !at.exists() {
                    return Err(format!("rename {shown}: not found"));
                }
                if let Some(up) = dest.parent() {
                    std::fs::create_dir_all(up).map_err(|e| io("rename", e))?;
                }
                std::fs::rename(&at, &dest).map_err(|e| io("rename", e))?;
                Ok(json!({ "ok": true }))
            }
            "delete" => {
                self.writable(path)?;
                if is_root {
                    return Err("delete can't remove the folder itself".into());
                }
                let meta = std::fs::symlink_metadata(&at).map_err(|e| io("delete", e))?;
                if meta.is_dir() {
                    // Only empty folders: a slip in an editor shouldn't wipe a tree.
                    std::fs::remove_dir(&at).map_err(|e| match e.kind() {
                        std::io::ErrorKind::NotFound => io("delete", e),
                        _ => format!("delete {shown}: the folder is not empty"),
                    })?;
                } else {
                    std::fs::remove_file(&at).map_err(|e| io("delete", e))?;
                }
                Ok(json!({ "ok": true }))
            }
            "mkdir" => {
                self.writable(path)?;
                std::fs::create_dir_all(&at).map_err(|e| io("mkdir", e))?;
                Ok(json!({ "ok": true }))
            }
            other => Err(format!("unknown fs operation {other:?} (list, read, write, rename, delete, mkdir, watch)")),
        }
    }
}

impl Files {
    /// A `code` request (the editor's Code tool): the game's YS files here,
    /// with the request's `files` ({path text}: unsaved edits) over them,
    /// analyzed with the prelude (crates/ysc-host/src/code.rs).
    fn code(&self, r: &Value) -> Result<Value, String> {
        let disk: Vec<(String, String)> = code_paths(&self.root)
            .into_iter()
            .filter_map(|p| {
                let t = self.resolve(&p).ok().and_then(|at| std::fs::read_to_string(at).ok())?;
                Some((p, t))
            })
            .collect();
        crate::ysc_backend::on_big_stack(|| ysc_host::code::answer(r, &disk, crate::game::PRELUDE)).map_err(|e| e.to_string())
    }
}

/// The game's YS files under root, relative to it: main.ys, src/*.ys and
/// plugins/<name>/*.ys (the files `code` requests read; `gay-engine lsp`
/// reads the same).
pub fn code_paths(root: &Path) -> Vec<String> {
    let mut paths = Vec::new();
    if root.join("main.ys").is_file() {
        paths.push("main.ys".to_string());
    }
    let names = |dir: &Path| -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .map(|d| d.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect())
            .unwrap_or_default();
        v.sort();
        v
    };
    paths.extend(names(&root.join("src")).into_iter().map(|n| format!("src/{n}")));
    for p in names(&root.join("plugins")) {
        paths.extend(names(&root.join("plugins").join(&p)).into_iter().map(|n| format!("plugins/{p}/{n}")));
    }
    paths.retain(|p| p.ends_with(".ys"));
    paths
}

/// The paths a successful request changed: a write's, a rename's two, a
/// delete's.
/// The paths a write, rename or delete request changes.
pub fn written_paths(r: &Value) -> Vec<String> {
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    match r.get("fs").and_then(Value::as_str) {
        Some("write" | "delete") => s("path").into_iter().collect(),
        Some("rename") => s("path").into_iter().chain(s("to")).collect(),
        _ => Vec::new(),
    }
}

/// The width and height in a PNG's header, or None when it is not a PNG.
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[12..16] != b"IHDR" {
        return None;
    }
    let n = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Some((n(16), n(20)))
}

/// The comment lines a yaml write starts with: each line of `header`
/// (a string) behind `# `. Nothing without one.
fn yaml_header(h: Option<&Value>) -> Result<String, String> {
    match h {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.lines().map(|l| if l.is_empty() { "#\n".to_string() } else { format!("# {l}\n") }).collect()),
        Some(_) => Err("write: header must be a string".into()),
    }
}

/// Write to a temp file beside `p`, then rename it over `p`, so a crash
/// never leaves half a file. Missing parent folders are made.
fn write_atomic(p: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = p.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, p).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Does the path start outside (an absolute path or a `..`)? For tests of
/// parse_path against std's own idea.
#[cfg(test)]
fn escapes(p: &str) -> bool {
    use std::path::Component;
    Path::new(p).components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gay-engine-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn ask(f: &mut Files, reqs: Value) -> Value {
        f.answer(reqs.as_array().unwrap())
    }

    #[test]
    fn code_reads_the_games_ys_files_with_unsaved_text_over_them() {
        let d = tmp("code");
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("main.ys"), "!ys-0\ndefn init(env): helper(1)\n").unwrap();
        std::fs::write(d.join("src/10-a.ys"), "!ys-0\ndefn helper(x): x\n").unwrap();
        std::fs::write(d.join("src/notes.txt"), "not code").unwrap();
        let mut f = Files::new(&d, Access::Read);
        let a = ask(&mut f, json!([
            {"fs": "code", "id": "clean", "op": "lint"},
            {"fs": "code", "id": "edited", "op": "lint", "files": {"main.ys": "!ys-0\ndefn init(env): helper(1 2)\n"}},
            {"fs": "code", "id": "def", "op": "def-of", "name": "helper"},
        ]));
        assert_eq!(a["clean"]["problems"], json!([]));
        assert_eq!(a["edited"]["problems"][0]["kind"], "arity", "{a}");
        assert_eq!((a["def"]["file"].as_str(), a["def"]["line"].as_u64()), (Some("src/10-a.ys"), Some(2)));
    }

    /// The analysis knows every name the prelude, the games and the editor
    /// use: none of them has an unknown name, a wrong arity or a syntax
    /// error (the problems a false alarm would show up as).
    #[test]
    fn code_finds_no_errors_in_the_prelude_games_or_editor() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let pre = ysc_host::code::request(&json!({"op": "lint", "only": ["prelude.ys"]}), &[], crate::game::PRELUDE).unwrap();
        let errors = |a: &Value| -> Vec<String> {
            a["problems"].as_array().unwrap().iter().filter(|p| p["severity"] == "error").map(|p| p.to_string()).collect()
        };
        assert_eq!(errors(&pre), Vec::<String>::new());
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.join("games")).unwrap().flatten().map(|e| e.path()).filter(|p| p.join("main.ys").is_file()).collect();
        dirs.push(root.join("editor"));
        for d in dirs {
            let f = Files::new(&d, Access::Read);
            let a = crate::ysc_backend::on_big_stack(|| f.code(&json!({"fs": "code", "op": "lint"}))).unwrap();
            assert_eq!(errors(&a), Vec::<String>::new(), "{}", d.display());
        }
    }

    #[test]
    fn paths_stay_inside_the_root() {
        for bad in ["/etc/passwd", "../x", "a/../../x", "a//b", "./a", "a\\b", "C:/x", "a/./b"] {
            assert!(parse_path(bad).is_err(), "{bad}");
        }
        for good in ["", ".", "a", "a/b.yaml", "scenes/", "über/ß.txt", "..a", "a..b"] {
            assert!(parse_path(good).is_ok(), "{good}");
            assert!(!escapes(good), "{good}");
        }
    }

    #[test]
    fn read_a_png_size() {
        let root = tmp("png");
        let mut f = Files::new(&root, Access::Read);
        image::RgbaImage::new(48, 20).save(root.join("sheet.png")).unwrap();
        std::fs::write(root.join("bad.png"), "not a png").unwrap();
        let a = ask(&mut f, json!([
            {"fs": "read", "id": "ok", "path": "sheet.png", "as": "image"},
            {"fs": "read", "id": "bad", "path": "bad.png", "as": "image"},
        ]));
        assert_eq!(a["ok"], json!({"data": {"size": [48, 20]}}));
        assert_eq!(a["bad"], json!({"error": "read bad.png: not a PNG image"}));
    }

    #[test]
    fn a_yaml_write_can_start_with_comment_lines() {
        let root = tmp("header");
        let mut f = Files::new(&root, Access::Write);
        let a = ask(&mut f, json!([
            {"fs": "write", "id": "h", "path": "scenes/gen.yaml", "yaml": {"size": [8, 8]}, "header": "Generated by a tool\n\nedit the source\n"},
            {"fs": "write", "id": "bad", "path": "x.yaml", "yaml": {}, "header": 3},
        ]));
        assert_eq!(a["h"], json!({"ok": true}));
        assert_eq!(a["bad"], json!({"error": "write: header must be a string"}));
        let text = std::fs::read_to_string(root.join("scenes/gen.yaml")).unwrap();
        assert_eq!(text, "# Generated by a tool\n#\n# edit the source\nsize: [8, 8]\n");
        assert_eq!(crate::scenes::parse_yaml(&text).unwrap(), json!({"size": [8, 8]}));
    }

    #[test]
    fn list_read_write_rename_delete() {
        let root = tmp("ops");
        let mut f = Files::new(&root, Access::Write);
        let a = ask(&mut f, json!([
            {"fs": "write", "id": "w", "path": "scenes/one.yaml", "yaml": {"id": "x", "pos": [1.0, 2.5]}},
            {"fs": "write", "id": "t", "path": "notes.txt", "text": "hi"},
            {"fs": "write", "id": "j", "path": "d.json", "json": {"b": 1, "a": [true]}},
            {"fs": "mkdir", "id": "m", "path": "empty/inner"},
        ]));
        assert_eq!(a, json!({"w": {"ok": true}, "t": {"ok": true}, "j": {"ok": true}, "m": {"ok": true}}));
        assert_eq!(std::fs::read_to_string(root.join("scenes/one.yaml")).unwrap(), "id: x\npos: [1, 2.5]\n");
        assert_eq!(std::fs::read_to_string(root.join("d.json")).unwrap(), "{\n  \"a\": [\n    true\n  ],\n  \"b\": 1\n}\n");
        let a = ask(&mut f, json!([
            {"fs": "list", "id": "root"},
            {"fs": "read", "id": "y", "path": "scenes/one.yaml", "as": "yaml"},
            {"fs": "read", "id": "t", "path": "notes.txt"},
            {"fs": "read", "id": "j", "path": "d.json", "as": "json"},
            {"fs": "read", "id": "gone", "path": "nope.txt"},
        ]));
        assert_eq!(a["root"]["entries"], json!([
            {"name": "d.json", "dir": false, "size": 36},
            {"name": "empty", "dir": true, "size": 0},
            {"name": "notes.txt", "dir": false, "size": 2},
            {"name": "scenes", "dir": true, "size": 0},
        ]));
        assert_eq!(a["y"], json!({"data": {"id": "x", "pos": [1, 2.5]}}));
        assert_eq!(a["t"], json!({"text": "hi"}));
        assert_eq!(a["j"], json!({"data": {"a": [true], "b": 1}}));
        assert_eq!(a["gone"], json!({"error": "read nope.txt: not found"}));
        let a = ask(&mut f, json!([
            {"fs": "rename", "id": "r", "path": "notes.txt", "to": "old/notes.txt"},
            {"fs": "rename", "id": "clash", "path": "d.json", "to": "scenes/one.yaml"},
            {"fs": "delete", "id": "full", "path": "empty"},
            {"fs": "delete", "id": "inner", "path": "empty/inner"},
            {"fs": "delete", "id": "d", "path": "d.json"},
            {"fs": "delete", "id": "root", "path": ""},
        ]));
        assert_eq!(a["r"], json!({"ok": true}));
        assert!(root.join("old/notes.txt").exists() && !root.join("notes.txt").exists());
        assert_eq!(a["clash"], json!({"error": "rename: scenes/one.yaml already exists"}));
        assert_eq!(a["full"], json!({"error": "delete empty: the folder is not empty"}));
        assert_eq!(a["inner"], json!({"ok": true}));
        assert_eq!(a["d"], json!({"ok": true}));
        assert!(a["root"]["error"].is_string());
        // No temp files left behind.
        let left: Vec<_> = std::fs::read_dir(root.join("scenes")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, vec!["one.yaml"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn bad_requests_and_read_only_say_why() {
        let root = tmp("bad");
        std::fs::write(root.join("bad.yaml"), "a: [1").unwrap();
        let mut f = Files::new(&root, Access::Read);
        let a = ask(&mut f, json!([
            {"fs": "write", "id": "w", "path": "x.txt", "text": "no"},
            {"fs": "read", "id": "esc", "path": "../x"},
            {"fs": "read", "id": "yaml", "path": "bad.yaml", "as": "yaml"},
            {"fs": "read", "id": "as", "path": "bad.yaml", "as": "toml"},
            {"fs": "frobnicate", "id": "op"},
            {"fs": "list", "path": "bad.yaml"},
        ]));
        for id in ["w", "esc", "yaml", "as", "op", "fs"] {
            assert!(a[id]["error"].is_string(), "{id}: {a}");
        }
        assert!(!root.join("x.txt").exists());
        assert!(a["w"]["error"].as_str().unwrap().contains("read-only"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_out_of_the_root_are_refused() {
        let root = tmp("link");
        let outside = tmp("outside");
        std::fs::write(outside.join("secret.txt"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("out")).unwrap();
        let mut f = Files::new(&root, Access::Write);
        let a = ask(&mut f, json!([
            {"fs": "read", "id": "r", "path": "out/secret.txt"},
            {"fs": "write", "id": "w", "path": "out/new.txt", "text": "x"},
        ]));
        assert!(a["r"]["error"].as_str().unwrap().contains("leaves the folder"), "{a}");
        assert!(a["w"]["error"].is_string());
        assert!(!outside.join("new.txt").exists());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn watches_report_outside_changes_only() {
        let root = tmp("watch");
        std::fs::create_dir_all(root.join("scenes")).unwrap();
        std::fs::write(root.join("scenes/a.yaml"), "n: 1\n").unwrap();
        std::fs::write(root.join("main.ys"), "!ys-0\n").unwrap();
        let mut f = Files::new(&root, Access::Write);
        let a = ask(&mut f, json!([{"fs": "watch", "id": "disk", "paths": ["scenes", "main.ys", "prefabs"]}]));
        assert_eq!(a, json!({"disk": {"ok": true}}));
        assert_eq!(f.poll_watches(), None, "nothing changed yet");
        // Someone else edits a scene, adds one, and writes a folder that
        // didn't exist when the watch started.
        std::fs::write(root.join("scenes/a.yaml"), "n: 22\n").unwrap();
        std::fs::write(root.join("scenes/b.yaml"), "n: 3\n").unwrap();
        std::fs::create_dir_all(root.join("prefabs")).unwrap();
        std::fs::write(root.join("prefabs/coin.yaml"), "id: coin\n").unwrap();
        let got = f.poll_watches().unwrap();
        assert_eq!(Value::Object(got), json!({"disk": {"changed": ["prefabs/coin.yaml", "scenes/a.yaml", "scenes/b.yaml"]}}));
        assert_eq!(f.poll_watches(), None, "reported once");
        // The game's own writes, renames and deletes are not reported.
        ask(&mut f, json!([
            {"fs": "write", "id": "w", "path": "scenes/a.yaml", "yaml": {"n": 333}},
            {"fs": "rename", "id": "r", "path": "scenes/b.yaml", "to": "scenes/c.yaml"},
            {"fs": "delete", "id": "d", "path": "prefabs/coin.yaml"},
        ]));
        assert_eq!(f.poll_watches(), None, "own writes");
        std::fs::remove_file(root.join("main.ys")).unwrap();
        assert_eq!(Value::Object(f.poll_watches().unwrap()), json!({"disk": {"changed": ["main.ys"]}}));
        // No paths: the watch stops.
        ask(&mut f, json!([{"fs": "watch", "id": "disk", "paths": []}]));
        std::fs::write(root.join("main.ys"), "!ys-0\n").unwrap();
        assert_eq!(f.poll_watches(), None);
        // Read-only files (replays) never poll.
        let mut ro = Files::new(&root, Access::Read);
        ask(&mut ro, json!([{"fs": "watch", "id": "disk", "paths": ["scenes"]}]));
        std::fs::write(root.join("scenes/a.yaml"), "n: 4444\n").unwrap();
        assert_eq!(ro.poll_watches(), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// user:// paths are in the user folder, which appears with the first
    /// write; a bundle's own folder takes no writes, user:// still does.
    #[test]
    fn user_paths_go_to_the_user_folder() {
        let root = tmp("user");
        let user = root.join("player");
        std::fs::write(root.join("main.ys"), "!ys-0\n").unwrap();
        let mut f = Files::new(&root, Access::Write).with_user(user.clone());
        let a = ask(&mut f, json!([
            {"fs": "list", "id": "empty", "path": "user://"},
            {"fs": "read", "id": "missing", "path": "user://a.json", "as": "json"},
            {"fs": "write", "id": "w", "path": "user://levels/a.json", "json": {"n": 1}},
            {"fs": "read", "id": "r", "path": "user://levels/a.json", "as": "json"},
            {"fs": "list", "id": "list", "path": "user://"},
            {"fs": "rename", "id": "across", "path": "user://levels/a.json", "to": "a.json"},
            {"fs": "rename", "id": "mv", "path": "user://levels/a.json", "to": "user://b.json"},
            {"fs": "write", "id": "up", "path": "user://../main.ys", "text": "x"},
            {"fs": "write", "id": "root", "path": "user://", "text": "x"},
            {"fs": "delete", "id": "rmroot", "path": "user://"},
        ]));
        assert_eq!(a["empty"], json!({"entries": []}));
        assert_eq!(a["missing"], json!({"error": "read user://a.json: not found"}));
        assert_eq!(a["w"], json!({"ok": true}));
        assert_eq!(a["r"], json!({"data": {"n": 1}}));
        assert_eq!(a["list"], json!({"entries": [{"name": "levels", "dir": true, "size": 0}]}));
        assert!(a["across"]["error"].as_str().unwrap().contains("both paths"), "{a}");
        assert_eq!(a["mv"], json!({"ok": true}));
        assert!(user.join("b.json").is_file() && !root.join("b.json").exists());
        assert!(a["up"]["error"].is_string() && a["root"]["error"].is_string() && a["rmroot"]["error"].is_string(), "{a}");
        assert_eq!(std::fs::read_to_string(root.join("main.ys")).unwrap(), "!ys-0\n");

        // A bundle: the game's folder is read-only, user:// is not.
        f.root_read_only = true;
        let a = ask(&mut f, json!([
            {"fs": "write", "id": "game", "path": "scenes/a.yaml", "yaml": {}},
            {"fs": "read", "id": "main", "path": "main.ys"},
            {"fs": "write", "id": "user", "path": "user://c.json", "json": 2},
        ]));
        assert!(a["game"]["error"].as_str().unwrap().contains("write under user://"), "{a}");
        assert_eq!(a["main"], json!({"text": "!ys-0\n"}));
        assert_eq!(a["user"], json!({"ok": true}));

        // Watches see user:// files, under their user:// names.
        ask(&mut f, json!([{"fs": "watch", "id": "u", "paths": ["user://"]}]));
        std::fs::write(user.join("d.json"), "3").unwrap();
        assert_eq!(Value::Object(f.poll_watches().unwrap()), json!({"u": {"changed": ["user://d.json"]}}));

        // No user folder (the editor game): user:// paths fail.
        let mut ed = Files::new(&root, Access::Write);
        let a = ask(&mut ed, json!([{"fs": "list", "id": "l", "path": "user://"}]));
        assert!(a["l"]["error"].as_str().unwrap().contains("no user:// folder"), "{a}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
