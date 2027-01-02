//! `fs` effects: list, read and write files inside one root folder.
//!
//! A game returns `{"fs" "read" "id" "lvl" "path" "scenes/level1.yaml" "as"
//! "yaml"}` from `update` (or `init`), and the next update's input answers it
//! in `input.fs` = `{"lvl": {"data" ...}}`. The operations:
//!
//! - `list` path → `{"entries" [{"name" n "dir" bool "size" n} ...]}`
//! - `read` path `as` text|yaml|json → `{"text" s}` or `{"data" d}`; `as`
//!   image reads a PNG's size: `{"data" {"size" [w h]}}`; `as` alpha its
//!   alpha, a hex digit per pixel: `{"data" {"size" [w h] "alpha" ["0f" ...]}}`;
//!   with `age` true also `"age"`, the seconds since the file was written
//! - `write` path with `text` s, `yaml` data or `json` data → `{"ok" true}`
//! - `rename` path `to` q, `delete` path, `mkdir` path → `{"ok" true}`
//! - `code` `op` lint|complete|def-of|refs|prelude|scripts (`files` {path text}: unsaved
//!   edits) → what crates/gay-ys-host/src/code.rs answers: the game's YS
//!   checked, completed and searched without running it (the editor's Code
//!   tool)
//! - `watch` `paths` [p ...] → `{"ok" true}`; from then on, when a file in
//!   those paths (a file, or the files directly in a folder) is added,
//!   changed or removed by something else, an input brings
//!   `{"changed" [path ...]}` under the watch's id (see `poll_watches`).
//!   The game's own writes are not reported. A new watch with the same id
//!   replaces it; `paths` [] stops it.
//! - `save-as` `name` with `text`, `yaml` or `json`, `offer` path, and
//!   `open-file` `accept` `as`: ask the player for a file of their own
//!   (crates/gay-core/src/dialogs.rs, which `Game::answer_fs` hands them to); answered in a
//!   later input
//! - any failure → `{"error" "message"}`
//!
//! Paths are relative and `/`-separated, with no `..`, inside the root: the
//! game's folder under `run`, the folder given to `gay edit <dir>`.
//! Paths that start with `user://` are in the player's own folder for the
//! game instead (`Files::user`): `<game>/user/` under `run`, the player's
//! data folder (next to the saves) in a bundle, whose own folder takes no
//! writes.
//! Writes go to a temp file that is then renamed over the target. YAML is
//! written by crates/gay-formats/src/yaml_out.rs, the same bytes as in the browser.
//!
//! The answers are part of the input, so `--record` writes them and `replay`
//! and `shot` play them back. Those never write: a request a recording does
//! not answer is answered read-only (writes fail).

pub use crate::fs_check::{is_effect, request_id, written_paths};
use crate::fs_check::{self, Op, Rules, Target};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A picture only the renderer has, for a `write` or `save-as` of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture<'a> {
    /// The canvas of this name (`"canvas" name`), as last drawn.
    Canvas(&'a str),
    /// The whole picture (`"screen" true`).
    Screen,
}

/// Reads a [`Picture`] back as a PNG, or says why not (crates/gay/src/app/effects.rs
/// `answer_fs`).
pub type Pictures<'a> = dyn FnMut(Picture<'_>) -> Result<Vec<u8>, String> + 'a;

/// Where there is no renderer (`gay test`, the editor's `--cmd`
/// without a GPU), nothing is drawn.
pub fn no_pictures(p: Picture<'_>) -> Result<Vec<u8>, String> {
    Err(match p {
        Picture::Canvas(name) => format!("canvas {name:?}: no renderer here, so no canvas is drawn"),
        Picture::Screen => "the screen: no renderer here, so nothing is drawn".into(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Reads and writes (`run`, `edit`).
    Write,
    /// Reads only; writes fail (`replay`, `shot`, `test`).
    Read,
}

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
    /// This is the editor game's folder (`gay edit`), and these are the
    /// requests only it answers, which the shell brings (crates/gay-devtools/src/editor_fs.rs):
    /// `{"fs" "pkg"}`, which fetches with git and HTTP and writes code into
    /// plugins/, and `code` on a gay-server app. A game under `run` can't
    /// send `pkg`, and its `code` checks every folder as a game's.
    pub editor: Option<&'static dyn EditorFs>,
    /// The `watch` requests in force (see `poll_watches`): each watched
    /// file's modification time and size.
    watches: fs_check::Watches<(Option<SystemTime>, u64)>,
    /// Where the files the player picked are (`copy` of an `open-file` `"as"
    /// "file"` handle): the platform's, crates/gay-http `HttpHooks::picked`.
    pub picked: Option<crate::http::Picked>,
    /// Gives a file under `user://` a handle for an upload (`handle`): the
    /// platform's, `HttpHooks::pick`.
    pub pick: Option<crate::http::Pick>,
    /// The text of `engine://performance.json` for the requests answered
    /// next (`Game::performance_record`).
    pub performance: Option<String>,
}

type Stamp = fs_check::Stamp<(Option<SystemTime>, u64)>;

/// What only the editor's folder answers ([`Files::editor`]): the shell's,
/// since it needs the package manager and gay-server-core.
pub trait EditorFs: Sync + std::fmt::Debug {
    /// Answer a `pkg` request about the game in `root`.
    fn pkg(&self, root: &Path, r: &Value) -> Result<Value, String>;
    /// When `dir` is a gay-server app (app.yaml there): the program it
    /// names (`/` path under dir).
    fn server_main(&self, dir: &Path) -> Option<String>;
    /// Answer a `code` request about the gay-server app in `dir`, whose
    /// program reads as `main` (None: it doesn't read).
    fn server_code(&self, dir: &Path, r: &Value, main: Option<&str>) -> Result<Value, String>;
    /// `env.edit.offers`: the editor plugins the user could install, with
    /// the files of the project in `root` they are for. `editor` is the
    /// editor's own folder. Null for none.
    fn offers(&self, _editor: &Path, _root: &Path) -> Value {
        Value::Null
    }
    /// `env.edit.allow`: the files the user lets an editor plugin touch, in
    /// place of what its plugin.yaml wants. Null for none; one that doesn't
    /// read stops the editor, as going on would give those files back.
    fn allow(&self) -> Result<Value, String> {
        Ok(Value::Null)
    }
}

impl Files {
    pub fn new(root: &Path, access: Access) -> Files {
        Files { root: root.to_path_buf(), access, user: None, root_read_only: false, editor: None, watches: Default::default(), picked: None, pick: None, performance: None }
    }

    /// The same, with `user://` paths in `user`.
    pub fn with_user(mut self, user: PathBuf) -> Files {
        self.user = Some(user);
        self
    }

    /// What this place allows (crates/gay-core/src/fs_check.rs checks requests with it).
    fn rules(&self) -> Rules {
        Rules { user: self.user.is_some(), read_only: self.access == Access::Read, root_read_only: self.root_read_only, no_capture: crate::sandbox::denies("capture") }
    }

    /// Answer requests, as the value of input.fs: `{id: answer}`. A later
    /// request with the same id wins, as they run in order. With no
    /// renderer, a write of a canvas or the screen fails (see `answer_with`).
    pub fn answer(&mut self, requests: &[Value]) -> Value {
        self.answer_with(requests, &mut no_pictures)
    }

    /// `answer`, reading canvases and the screen for `write`s of them with
    /// `pictures`.
    pub fn answer_with(&mut self, requests: &[Value], pictures: &mut Pictures<'_>) -> Value {
        let mut out = Map::new();
        let mut wrote = Vec::new();
        for r in requests {
            let a = self.run(r, pictures);
            if a.is_ok() {
                wrote.extend(written_paths(r));
            }
            let a = a.unwrap_or_else(|e| json!({ "error": e }));
            out.insert(request_id(r), a);
        }
        if !wrote.is_empty() {
            let fresh = self.fresh_stamps();
            self.watches.restamp(fresh, &wrote);
        }
        Value::Object(out)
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
                    out.insert(fs_check::stamp_key(p, &name), (m.modified().ok(), m.len()));
                }
            }
        }
        out
    }

    /// Every watch's files as they are now, in the watches' order.
    fn fresh_stamps(&self) -> Vec<Stamp> {
        self.watches.paths().into_iter().map(|p| self.stamp(p)).collect()
    }

    /// Look at the watched files again: `{id: {"changed" [path ...]}}` for
    /// each watch whose files changed since the last look, else None.
    /// Read-only files (replay, shot, test) never report: their inputs
    /// already hold what happened.
    pub fn poll_watches(&mut self) -> Option<Map<String, Value>> {
        if self.access == Access::Read || self.watches.is_empty() {
            return None;
        }
        let fresh = self.fresh_stamps();
        self.watches.poll(fresh)
    }

    /// Forget every watch (the game started again).
    pub fn clear_watches(&mut self) {
        self.watches.clear();
    }

    /// Where a checked path is on disk. Refuses paths that leave its
    /// folder through a symlink.
    fn place(&self, p: &str, at: &Target) -> Result<PathBuf, String> {
        let base: &Path = if at.user {
            self.user.as_deref().ok_or_else(|| format!("{p:?}: there is no user:// folder here"))?
        } else {
            &self.root
        };
        let full = at.parts.iter().fold(base.to_path_buf(), |acc, s| acc.join(s));
        // A dangling symlink at the base: a write would create its target.
        if std::fs::symlink_metadata(base).is_ok_and(|m| m.file_type().is_symlink()) && !base.exists() {
            return Err(format!("{p:?} leaves the folder"));
        }
        // The user folder appears with the first write; until then nothing
        // in it exists, so nothing can lead out of it.
        if at.user && !base.exists() {
            return Ok(full);
        }
        // Check every existing component along the path so a dangling symlink
        // cannot fall back to its in-root parent and write outside the folder.
        let root = base.canonicalize().map_err(|e| format!("the folder {}: {e}", base.display()))?;
        let mut cur = base.to_path_buf();
        for part in &at.parts {
            cur.push(part);
            match std::fs::symlink_metadata(&cur) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    let real = cur.canonicalize().map_err(|_| format!("{p:?} leaves the folder"))?;
                    if !real.starts_with(&root) {
                        return Err(format!("{p:?} leaves the folder"));
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        // Confirm the deepest existing ancestor stays inside the folder too.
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

    /// What a `save-as`, `offer` or `open-file` asks the player for, with
    /// an offered file's bytes read now. The game opens the dialog
    /// (src/dialogs.rs); only a live run may (`Access::Write`).
    pub fn dialog_job(&self, r: &Value, pictures: &mut Pictures<'_>) -> Result<crate::dialogs::Job, String> {
        let req = fs_check::check(r, &self.rules())?;
        if self.access == Access::Read {
            return Err(format!("{}: no dialogs here (replay, shot or test)", req_op(r)));
        }
        Ok(match req.op.clone() {
            Op::SaveAs { name, text } => crate::dialogs::Job::Save { name, bytes: text.into_bytes() },
            Op::SaveCanvas { name, canvas } => crate::dialogs::Job::Save { name, bytes: pictures(Picture::Canvas(&canvas)).map_err(|e| format!("save-as: {e}"))? },
            Op::Offer { name } => {
                let at = self.place(&req.path, &req.at)?;
                let bytes = std::fs::read(&at).map_err(|e| req.io_error("offer", e.kind() == std::io::ErrorKind::NotFound, &e.to_string()))?;
                crate::dialogs::Job::Save { name, bytes }
            }
            Op::OpenFile { accept, as_, side } => crate::dialogs::Job::Open { accept, as_, side },
            _ => return Err(format!("{}: not a dialog", req_op(r))),
        })
    }

    /// Where a file the engine makes for the game (a `take`) goes: a path under `user://`.
    pub fn user_path(&self, path: &str) -> Result<PathBuf, String> {
        let req = fs_check::check(&json!({"fs": "write", "path": path, "text": ""}), &self.rules())?;
        if !req.at.user {
            return Err(format!("{path:?}: only a path under user://"));
        }
        self.place(path, &req.at)
    }

    /// Check a request against what may be done here (fs_check.rs `check`).
    pub fn check(&self, r: &Value) -> Result<fs_check::Request, String> {
        fs_check::check(r, &self.rules())
    }

    /// Write a file the engine made for the game, a recorded sound, where its `write` asked.
    pub fn write_made(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let req = self.check(&json!({"fs": "write", "path": path, "text": ""}))?;
        let at = self.place(path, &req.at)?;
        write_atomic(&at, bytes).map_err(|e| req.io_error("write", e.kind() == std::io::ErrorKind::NotFound, &e.to_string()))
    }

    /// Is this a `write` of the whole picture that goes ahead?
    pub fn writes_screen(&self, r: &Value) -> bool {
        r.get("screen") == Some(&Value::Bool(true)) && fs_check::check(r, &self.rules()).is_ok_and(|q| q.op == Op::WriteScreen)
    }

    /// Where a path is on disk (see `place`).
    fn resolve(&self, p: &str) -> Result<PathBuf, String> {
        self.place(p, &fs_check::target(p, &self.rules())?)
    }

    fn run(&mut self, r: &Value, pictures: &mut Pictures<'_>) -> Result<Value, String> {
        let req = fs_check::check(r, &self.rules())?;
        let path = req.path.as_str();
        let at = match &req.op {
            Op::Code => return self.code(r),
            Op::Engine { as_ } => {
                let text = crate::system::engine_file(&req.shown).or_else(|| self.performance.clone());
                return fs_check::engine_answer(as_.as_deref(), &req.shown, text.as_deref());
            }
            // pkg fetches with git and HTTP: the desktop editor's (the
            // browser's game core has neither).
            #[cfg(not(target_arch = "wasm32"))]
            Op::Pkg => {
                return match self.editor {
                    Some(e) => e.pkg(&self.root, r),
                    None => Err("pkg: packages change only in the editor (gay edit) or with gay pkg".into()),
                };
            }
            #[cfg(target_arch = "wasm32")]
            Op::Pkg => return Err("pkg: packages change in the desktop editor".into()),
            Op::Watch { paths } => {
                for p in paths {
                    self.resolve(p)?;
                }
                let stamp = self.stamp(paths);
                self.watches.set(request_id(r), paths.clone(), stamp);
                return Ok(json!({ "ok": true }));
            }
            _ => self.place(path, &req.at)?,
        };
        let io = |what: &str, e: std::io::Error| req.io_error(what, e.kind() == std::io::ErrorKind::NotFound, &e.to_string());
        match &req.op {
            Op::List => {
                if req.empty_if_missing() && !at.exists() {
                    return Ok(json!({ "entries": [] }));
                }
                let mut entries = Vec::new();
                for e in std::fs::read_dir(&at).map_err(|e| io("list", e))? {
                    let e = e.map_err(|e| io("list", e))?;
                    let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
                    // Metadata follows symlinks, so a link to a folder lists as one.
                    let meta = std::fs::metadata(e.path()).ok();
                    let dir = meta.as_ref().is_some_and(|m| m.is_dir());
                    let size = meta.filter(|m| m.is_file()).map(|m| m.len()).unwrap_or(0);
                    entries.push((name, dir, size));
                }
                Ok(fs_check::list_answer(entries))
            }
            Op::Read { as_, ordered, side } => {
                let bytes = std::fs::read(&at).map_err(|e| io("read", e))?;
                let mut answer = fs_check::read_answer(bytes, as_.as_deref(), &req.shown, *ordered, *side)?;
                if r.get("age") == Some(&Value::Bool(true)) {
                    let written = std::fs::metadata(&at).and_then(|m| m.modified()).map_err(|e| io("read", e))?;
                    answer["age"] = json!(SystemTime::now().duration_since(written).map_or(0, |d| d.as_secs()));
                }
                Ok(answer)
            }
            Op::Write { text } => {
                // Over a YAML file that is there, keep its key order.
                let kept = std::fs::read_to_string(&at).ok().and_then(|old| fs_check::rewrite_over(r, &old));
                let text = kept.as_ref().unwrap_or(text);
                write_atomic(&at, text.as_bytes()).map_err(|e| io("write", e))?;
                Ok(json!({ "ok": true }))
            }
            Op::WriteBytes { bytes } => {
                write_atomic(&at, bytes).map_err(|e| io("write", e))?;
                Ok(json!({ "ok": true }))
            }
            #[cfg_attr(target_arch = "wasm32", allow(unreachable_code, reason = "the page copies picked files itself, so the wasm build returns above"))]
            Op::Import { file, clash } => {
                if at.exists() {
                    return Err(clash.clone());
                }
                #[cfg(not(target_arch = "wasm32"))]
                let bytes = crate::http::picked_bytes(self.picked, file).map_err(|e| format!("copy: {e}"))?.0;
                #[cfg(target_arch = "wasm32")]
                let bytes: Vec<u8> = return Err(format!("copy: the page copies picked files (web/fs.js), not {file}"));
                if let Some(up) = at.parent() {
                    std::fs::create_dir_all(up).map_err(|e| io("copy", e))?;
                }
                write_atomic(&at, &bytes).map_err(|e| io("copy", e))?;
                Ok(json!({ "ok": true }))
            }
            Op::WriteCanvas { canvas } => {
                let png = pictures(Picture::Canvas(canvas)).map_err(|e| format!("write {}: {e}", req.shown))?;
                write_atomic(&at, &png).map_err(|e| io("write", e))?;
                Ok(json!({ "ok": true }))
            }
            Op::WriteScreen => {
                let png = pictures(Picture::Screen).map_err(|e| format!("write {}: {e}", req.shown))?;
                write_atomic(&at, &png).map_err(|e| io("write", e))?;
                Ok(json!({ "ok": true }))
            }
            // The shell takes these out first (Game::start_sounds).
            Op::WriteSound { .. } => Err(format!("write {}: no sound here to record", req.shown)),
            Op::StopSound => Err("stop-sound: no sound here to record".into()),
            Op::Handle => {
                let meta = std::fs::metadata(&at).map_err(|e| io("handle", e))?;
                if !meta.is_file() {
                    return Err(req.io_error("handle", false, "not a file"));
                }
                let pick = self.pick.ok_or("handle: no uploads here")?;
                let name = req.at.parts.last().map_or("", String::as_str);
                Ok(fs_check::picked_answer(name, &pick(&at), meta.len()))
            }
            Op::Rename { to, clash } => {
                let to_path = r.get("to").and_then(Value::as_str).unwrap_or_default();
                let dest = self.place(to_path, to)?;
                if dest.exists() {
                    return Err(clash.clone());
                }
                if !at.exists() {
                    return Err(req.io_error("rename", true, ""));
                }
                if let Some(up) = dest.parent() {
                    std::fs::create_dir_all(up).map_err(|e| io("rename", e))?;
                }
                std::fs::rename(&at, &dest).map_err(|e| io("rename", e))?;
                Ok(json!({ "ok": true }))
            }
            Op::Copy { to, clash } => {
                let to_path = r.get("to").and_then(Value::as_str).unwrap_or_default();
                let dest = self.place(to_path, to)?;
                if dest.exists() {
                    return Err(clash.clone());
                }
                if !at.is_file() {
                    return Err(req.io_error("copy", !at.exists(), "not a file"));
                }
                let bytes = std::fs::read(&at).map_err(|e| io("copy", e))?;
                if let Some(up) = dest.parent() {
                    std::fs::create_dir_all(up).map_err(|e| io("copy", e))?;
                }
                write_atomic(&dest, &bytes).map_err(|e| io("copy", e))?;
                Ok(json!({ "ok": true }))
            }
            Op::Delete => {
                let meta = std::fs::symlink_metadata(&at).map_err(|e| io("delete", e))?;
                if meta.is_dir() {
                    // Only empty folders: a slip in an editor shouldn't wipe a tree.
                    std::fs::remove_dir(&at).map_err(|e| match e.kind() {
                        std::io::ErrorKind::NotFound => io("delete", e),
                        _ => req.io_error("delete", false, "the folder is not empty"),
                    })?;
                } else {
                    std::fs::remove_file(&at).map_err(|e| io("delete", e))?;
                }
                Ok(json!({ "ok": true }))
            }
            Op::Mkdir => {
                std::fs::create_dir_all(&at).map_err(|e| io("mkdir", e))?;
                Ok(json!({ "ok": true }))
            }
            Op::Code | Op::Pkg | Op::Watch { .. } | Op::Engine { .. } => unreachable!("answered above"),
            Op::SaveAs { .. } | Op::SaveCanvas { .. } | Op::Offer { .. } | Op::OpenFile { .. } => {
                Err(format!("{}: the game opens dialogs (Game::answer_fs), not the folder", req_op(r)))
            }
        }
    }
}

impl Files {
    /// A `code` request (the editor's Code tool): the game's YS files here,
    /// with the request's `files` ({path text}: unsaved edits) over them,
    /// analyzed with the prelude (crates/gay-ys-host/src/code.rs).
    fn code(&self, r: &Value) -> Result<Value, String> {
        let req = fs_check::check(r, &self.rules())?;
        // req.at is the folder to check: the game's own, or "root" (checked
        // by fs_check). Every file goes through `place`, so a symlink out of
        // the game's (or the user) folder is refused, as for any other read.
        let dir = self.place(&req.shown, &req.at).map_err(|e| format!("code: root {e}"))?;
        if !dir.is_dir() {
            return Err(format!("code: root {:?} is not a folder", req.shown));
        }
        // A gay-server app (app.yaml here), in the editor: its one program,
        // with the server prelude and the packages app.yaml requires
        // (gay-server-core code.rs, through the shell's EditorFs).
        if let Some(editor) = self.editor
            && let Some(main_path) = editor.server_main(&dir)
        {
            let at = Target { user: req.at.user, parts: req.at.parts.iter().cloned().chain(main_path.split('/').map(str::to_string)).collect() };
            let main = self.place(&main_path, &at).ok().and_then(|p| std::fs::read_to_string(p).ok());
            let r = with_lint_config(r, &dir);
            return crate::ysc_backend::on_big_stack(|| editor.server_code(&dir, &r, main.as_deref()));
        }
        let mut disk: Vec<(String, String)> = code_paths(&dir)
            .into_iter()
            .filter_map(|p| {
                let at = Target { user: req.at.user, parts: req.at.parts.iter().cloned().chain(p.split('/').map(str::to_string)).collect() };
                let t = self.place(&p, &at).ok().and_then(|at| std::fs::read_to_string(at).ok())?;
                Some((p, t))
            })
            .collect();
        crate::game::add_builtin_texts(&dir, &mut disk);
        let r = with_lint_config(r, &self.root);
        let r = with_addresses(&r, &dir, &disk);
        crate::ysc_backend::on_big_stack(|| gay_ys_host::code::answer(&r, &disk, crate::game::PRELUDE)).map_err(|e| e.to_string())
    }
}

/// A lint request with the game's lint.yaml in it (`config`), when root has
/// one and the request doesn't bring its own (crates/gay-ys-host/src/rules.rs).
pub fn with_lint_config(r: &Value, root: &Path) -> Value {
    let mut r = r.clone();
    let lint = r.get("op").and_then(Value::as_str).unwrap_or("lint") == "lint";
    if lint
        && r.get("config").is_none()
        && let Ok(text) = std::fs::read_to_string(root.join(gay_ys_host::code::LINT_FILE))
    {
        r["config"] = crate::load::lint_config(&text);
    }
    // The game's rule functions (lint/*.ys), and its packages' lint.yaml and
    // rule files (crates/gay-ys-host/src/rulefns.rs, rules.rs `add_package`).
    if lint && r.get("lint-files").is_none() {
        r["lint-files"] = rule_files(&root.join("lint"), "lint");
    }
    // The browser's game core reads no disk: web/engine/src/runtime.rs
    // passes the plugins' lint files itself.
    #[cfg(not(target_arch = "wasm32"))]
    if lint && r.get("packages").is_none() {
        let mut pk = serde_json::Map::new();
        for (name, dir) in crate::packs::all(&crate::platform::Native, root) {
            let config = std::fs::read_to_string(dir.join(gay_ys_host::code::LINT_FILE)).ok().map(|t| crate::load::lint_config(&t));
            let files = rule_files(&dir.join("lint"), &format!("{name}/lint"));
            if config.is_some() || files.as_array().is_some_and(|a| !a.is_empty()) {
                pk.insert(name, serde_json::json!({"config": config, "files": files}));
            }
        }
        r["packages"] = Value::Object(pk);
    }
    // The plugin folders config requires: doesn't turn on (unused-plugin).
    #[cfg(not(target_arch = "wasm32"))]
    if lint && r.get("unused-plugins").is_none() && root.join("main.ys").is_file() {
        r["unused-plugins"] = crate::game::unused_plugins(&crate::platform::Native, root).into();
    }
    // The scenes and prefabs, for the scene-* rules (gay-ys-host code/scenes.rs).
    #[cfg(not(target_arch = "wasm32"))]
    if lint && r.get("scenes").is_none() && root.join("main.ys").is_file() {
        let (scenes, prefabs) = lint_scenes(root);
        r["scenes"] = scenes;
        r["prefabs"] = prefabs;
    }
    // The test files, for the names they replace (test-shadow).
    #[cfg(not(target_arch = "wasm32"))]
    if lint && r.get("tests").is_none() && root.join("main.ys").is_file() {
        r["tests"] = rule_files(&root.join("tests"), "tests");
    }
    // The order the game loads its plugins in (src/game/ `sources`).
    #[cfg(not(target_arch = "wasm32"))]
    if r.get("plugin-order").is_none()
        && root.join("main.ys").is_file()
        && let Some(order) = crate::game::plugin_load_order(&crate::platform::Native, root)
    {
        r["plugin-order"] = order.into();
    }
    // What the game's own plugins' public names start with (plugin-prefix).
    #[cfg(not(target_arch = "wasm32"))]
    if lint && r.get("plugin-prefixes").is_none() && root.join("main.ys").is_file() {
        r["plugin-prefixes"] = Value::Object(crate::game::plugin_prefixes(&crate::platform::Native, root));
    }
    // The keys config() may return, for the unknown-config-key rule.
    if lint && r.get("config-keys").is_none() {
        use crate::config_keys::{GROUPS, KEYS};
        r["config-keys"] = GROUPS.iter().chain(KEYS).map(|k| k.path()).collect();
        // The names from before the groups, and where each went.
        r["config-moved"] = Value::Object(KEYS.iter().filter(|k| k.place.is_some()).map(|k| (k.name.to_string(), k.path().into())).collect());
    }
    r
}

/// The `.ys` files in dir as `[[shown/name, text] ...]`, by name.
fn rule_files(dir: &Path, shown: &str) -> Value {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| d.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).filter(|n| n.ends_with(".ys")).collect())
        .unwrap_or_default();
    names.sort();
    names.into_iter().filter_map(|n| Some(serde_json::json!([format!("{shown}/{n}"), std::fs::read_to_string(dir.join(&n)).ok()?]))).collect()
}

/// Answer a `code` request (crates/gay-ys-host/src/code.rs) about the game in
/// root from its files on disk, for `gay lint` (with `editor`, a gay-server
/// app's too).
pub fn code_answer(root: &Path, r: &Value, editor: Option<&'static dyn EditorFs>) -> Result<Value, String> {
    Files { editor, ..Files::new(root, Access::Read) }.code(r)
}

/// What the lint finds at load for `run`, `test` and `shot` to print, one
/// line each (`warning: main.ys:12: cell-center replaces the prelude's
/// cell-center [shadow-prelude]`): the `correctness` rules and the
/// `shadow` ones, at the levels lint.yaml gives them. A `# shadow-ok`
/// comment right above a definition, or `# lint: allow(rule)`, silences one.
/// Test files are not read for it: `gay test` prints the names that one that fails replaces.
pub fn load_findings(root: &Path) -> Vec<String> {
    let only = code_paths(root);
    if only.is_empty() {
        return vec![];
    }
    let Ok(a) = Files::new(root, Access::Read).code(&json!({"fs": "code", "op": "lint", "only": only, "tests": []})) else { return vec![] };
    gay_ys_host::rules::load_lines(&a)
}

/// The game's YS files under root, relative to it: main.ys, src/*.ys and
/// `plugins/<name>/*.ys` (the files `code` requests read; `gay lsp`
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

/// A `complete` request for a package address (`pack://...`) with the
/// game's addresses in it (`addresses`, crates/gay-core/src/fs_check.rs `pack_completions`):
/// its plugins' files under `root` and the built-in plugins `texts` (its
/// sources) require.
pub fn with_addresses(r: &Value, root: &Path, texts: &[(String, String)]) -> Value {
    let wants = r.get("op").and_then(Value::as_str) == Some("complete")
        && r.get("prefix").and_then(Value::as_str).is_some_and(|p| p.starts_with("pack:"))
        && r.get("addresses").is_none();
    if !wants {
        return r.clone();
    }
    let mut r = r.clone();
    let texts: Vec<&str> = texts.iter().map(|(_, t)| t.as_str()).collect();
    r["addresses"] = Value::Array(fs_check::pack_completions(pack_files(root), &texts));
    r
}

/// Each plugin of the game in `root`: its name, plugin.yaml's text, and its
/// files (`/` paths under its folder) in `assets/` (any depth) and at the top
/// of the data folders. Links aren't followed.
pub fn pack_files(root: &Path) -> Vec<(String, Option<String>, Vec<String>)> {
    fn walk(dir: &Path, rel: &str, depth: usize, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut es: Vec<_> = rd.flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let (Some(name), Ok(t)) = (e.file_name().to_str().map(str::to_string), e.file_type()) else { continue };
            let r = format!("{rel}/{name}");
            if t.is_dir() && depth > 0 {
                walk(&e.path(), &r, depth - 1, out);
            } else if t.is_file() {
                out.push(r);
            }
        }
    }
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root.join("plugins")) else { return out };
    let mut ps: Vec<_> = rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).filter_map(|e| e.file_name().to_str().map(str::to_string)).collect();
    ps.sort();
    for p in ps {
        let dir = root.join("plugins").join(&p);
        let mut files = Vec::new();
        walk(&dir.join("assets"), "assets", 8, &mut files);
        for k in ["scenes", "prefabs", "animations", "tilesets", "particles", "vfx"] {
            walk(&dir.join(k), k, 0, &mut files);
        }
        out.push((p, std::fs::read_to_string(dir.join("plugin.yaml")).ok(), files));
    }
    out
}

/// The operation a request names, for messages.
fn req_op(r: &Value) -> &str {
    r.get("fs").and_then(Value::as_str).unwrap_or("fs")
}

/// Write to a temp file beside `p`, then rename it over `p`, so a crash
/// never leaves half a file. Missing parent folders are made.
pub fn write_atomic(p: &Path, bytes: &[u8]) -> std::io::Result<()> {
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
    use crate::fs_check::parse_path;

    fn tmp(name: &str) -> PathBuf {
        let d = gay_test_tmp::dir().join(format!("gay-engine-files-{name}-{}", std::process::id()));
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

    #[test]
    fn code_root_checks_another_folder_and_refuses_unchecked_files() {
        let d = tmp("coderoot");
        std::fs::create_dir_all(d.join("machine/src")).unwrap();
        std::fs::write(d.join("main.ys"), "!ys-0\ndefn init(env): 1\n").unwrap();
        std::fs::write(d.join("machine/main.ys"), "!ys-0\ndefn init(env): helper(1)\n").unwrap();
        std::fs::write(d.join("machine/src/h.ys"), "!ys-0\ndefn helper(x): x\n").unwrap();
        let mut f = Files::new(&d, Access::Read);
        let a = ask(&mut f, json!([
            {"fs": "code", "id": "own", "op": "lint"},
            {"fs": "code", "id": "sub", "op": "lint", "root": "machine", "files": {"main.ys": "!ys-0\ndefn init(env): helper(1 2)\n"}},
            {"fs": "code", "id": "def", "op": "def-of", "name": "helper", "root": "machine"},
            {"fs": "code", "id": "ignored", "op": "lint", "files": {"machine/src/bot.ys": "!ys-0\n"}},
            {"fs": "code", "id": "nodir", "op": "lint", "root": "nope"},
        ]));
        assert_eq!(a["own"]["problems"], json!([]));
        assert_eq!(a["sub"]["problems"][0]["kind"], "arity", "{a}");
        assert_eq!(a["def"]["file"], "src/h.ys");
        assert!(a["ignored"].to_string().contains("machine/src/bot.ys"), "{a}");
        assert!(a["nodir"].to_string().contains("not a folder"), "{a}");
    }

    /// A code root, or a source file in it, that leads out of the game's
    /// folder (`..`, an absolute path, a symlink) is refused or skipped:
    /// its text never reaches the analysis.
    #[cfg(unix)]
    #[test]
    fn code_root_stays_inside_the_folder() {
        let d = tmp("coderootesc");
        let outside = tmp("coderootesc-out");
        std::fs::create_dir_all(outside.join("src")).unwrap();
        std::fs::write(outside.join("main.ys"), "!ys-0\ndefn init(env): 1\n").unwrap();
        std::fs::write(outside.join("src/secret.ys"), "!ys-0\ndefn secret(x): x\n").unwrap();
        std::fs::create_dir_all(d.join("machine/src")).unwrap();
        std::fs::write(d.join("machine/main.ys"), "!ys-0\ndefn init(env): 1\n").unwrap();
        std::os::unix::fs::symlink(outside.join("src/secret.ys"), d.join("machine/src/leak.ys")).unwrap();
        std::os::unix::fs::symlink(&outside, d.join("out")).unwrap();
        std::os::unix::fs::symlink(outside.join("src/secret.ys"), d.join("main.ys")).unwrap();
        let mut f = Files::new(&d, Access::Read);
        let a = ask(&mut f, json!([
            {"fs": "code", "id": "leak", "op": "def-of", "name": "secret", "root": "machine"},
            {"fs": "code", "id": "own", "op": "def-of", "name": "secret"},
            {"fs": "code", "id": "link", "op": "lint", "root": "out"},
            {"fs": "code", "id": "up", "op": "lint", "root": "../coderootesc-out"},
            {"fs": "code", "id": "abs", "op": "lint", "root": outside.to_str().unwrap()},
            {"fs": "code", "id": "user", "op": "lint", "root": "user://"},
            {"fs": "code", "id": "num", "op": "lint", "root": 3},
        ]));
        assert_eq!(a["leak"], json!({"error": "no definition of secret"}), "{a}");
        assert_eq!(a["own"], json!({"error": "no definition of secret"}), "{a}");
        assert!(a["link"]["error"].as_str().unwrap().contains("leaves the folder"), "{a}");
        assert!(a["up"]["error"].is_string(), "{a}");
        assert!(a["abs"]["error"].is_string(), "{a}");
        assert!(a["user"]["error"].as_str().unwrap().contains("no user:// folder"), "{a}");
        assert!(a["num"]["error"].as_str().unwrap().contains("must be a string"), "{a}");
        std::fs::remove_dir_all(&d).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    /// The analysis knows every name the prelude, the games and the editor
    /// use: none of them has an unknown name, a wrong arity or a syntax
    /// error (the problems a false alarm would show up as).
    #[test]
    fn code_finds_no_errors_in_the_prelude_games_or_editor() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let pre = gay_ys_host::code::request(&json!({"op": "lint", "only": ["prelude.ys"]}), &[], crate::game::PRELUDE).unwrap();
        let errors = |a: &Value| -> Vec<String> {
            a["problems"].as_array().unwrap().iter().filter(|p| p["severity"] == "error").map(|p| p.to_string()).collect()
        };
        assert_eq!(errors(&pre), Vec::<String>::new());
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.join("examples/games")).unwrap().flatten().map(|e| e.path()).filter(|p| p.join("main.ys").is_file()).collect();
        dirs.push(root.join("editor"));
        for d in dirs {
            let f = Files::new(&d, Access::Read);
            let a = crate::ysc_backend::on_big_stack(|| f.code(&json!({"fs": "code", "op": "lint"}))).unwrap();
            assert_eq!(errors(&a), Vec::<String>::new(), "{}", d.display());
        }
    }

    #[test]
    fn load_findings_name_file_and_line_and_honor_shadow_ok_and_lint_yaml() {
        let d = tmp("shadow");
        std::fs::write(
            d.join("main.ys"),
            "!ys-0\ndefn init(env): 1\ndefn flash(x): x\ndefn take(a b): a\n# shadow-ok: mine\ndefn nearest(a): a\ndefn mine(a): a\ndefn f(a): nosuch(a)\ndefn g(a):\n  b =: 1\n  =>: a\n",
        )
        .unwrap();
        let w = load_findings(&d);
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(w[0].starts_with("warning: main.ys:3: flash replaces the prelude's") && w[0].ends_with("[shadow-prelude]"), "{w:?}");
        assert!(w[1].starts_with("warning: main.ys:4: take replaces clojure.core's"), "{w:?}");
        assert_eq!(w[2], "error: main.ys:8: unknown name nosuch [unknown-name]", "correctness, not the unused local");
        std::fs::write(d.join("lint.yaml"), "rules: {unknown-name: off}\ngroups: {suspicious: off}\n").unwrap();
        assert_eq!(load_findings(&d), Vec::<String>::new());
        std::fs::write(d.join("lint.yaml"), "rules: [oops\n").unwrap();
        let w = load_findings(&d);
        assert!(w[0].starts_with("warning: lint.yaml:1: lint.yaml doesn't parse"), "{w:?}");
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
    fn read_a_png_alpha() {
        let root = tmp("alpha");
        let mut f = Files::new(&root, Access::Read);
        let mut img = image::RgbaImage::new(3, 2);
        img.put_pixel(1, 0, image::Rgba([9, 9, 9, 255]));
        img.put_pixel(2, 1, image::Rgba([9, 9, 9, 0x7f]));
        img.save(root.join("ship.png")).unwrap();
        image::RgbaImage::new(2048, 1024).save(root.join("huge.png")).unwrap();
        let a = ask(&mut f, json!([
            {"fs": "read", "id": "ok", "path": "ship.png", "as": "alpha"},
            {"fs": "read", "id": "huge", "path": "huge.png", "as": "alpha"},
        ]));
        assert_eq!(a["ok"], json!({"data": {"size": [3, 2], "alpha": ["0f0", "007"]}}));
        assert_eq!(a["huge"], json!({"error": "read huge.png: 2048x1024 is too big to read as alpha (at most 1048576 pixels)"}));
    }

    #[test]
    fn a_picture_is_read_as_a_clean_png() {
        let root = tmp("picture");
        let mut f = Files::new(&root, Access::Read);
        image::RgbImage::from_pixel(40, 20, image::Rgb([9, 8, 7])).save(root.join("cat.png")).unwrap();
        std::fs::write(root.join("no.png"), b"GIF89a").unwrap();
        let a = ask(&mut f, json!([
            {"fs": "read", "id": "ok", "path": "cat.png", "as": "picture", "side": 10},
            {"fs": "read", "id": "whole", "path": "cat.png", "as": "picture"},
            {"fs": "read", "id": "no", "path": "no.png", "as": "picture"},
            {"fs": "read", "id": "side", "path": "cat.png", "as": "bytes", "side": 10},
            {"fs": "read", "id": "large", "path": "cat.png", "as": "picture", "side": 4000},
        ]));
        assert_eq!((&a["ok"]["size"], &a["whole"]["size"]), (&json!([10, 5]), &json!([40, 20])));
        let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, a["ok"]["bytes"].as_str().unwrap()).unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().into_rgb8().get_pixel(9, 4).0, [9, 8, 7]);
        assert_eq!(a["no"]["error"], "read no.png: not a PNG or JPEG image");
        assert!(a["side"]["error"].as_str().unwrap().contains("goes with"), "{a}");
        assert!(a["large"]["error"].as_str().unwrap().contains("1 to 2048"), "{a}");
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
    fn bytes_are_written_and_read_as_they_are() {
        let root = tmp("bytes");
        let user = tmp("bytes-user");
        let mut f = Files::new(&root, Access::Write).with_user(user.clone());
        let all: Vec<u8> = (0..=255).collect();
        let a = ask(&mut f, json!([
            {"fs": "write", "id": "list", "path": "user://ghosts/run.bin", "bytes": all},
            {"fs": "write", "id": "b64", "path": "data/level.bin", "bytes": "AP+A++8="},
            {"fs": "write", "id": "nopad", "path": "data/two.bin", "bytes": "TWE"},
            {"fs": "write", "id": "big", "path": "a.bin", "bytes": [256]},
            {"fs": "write", "id": "bad", "path": "a.bin", "bytes": "not base64!"},
            {"fs": "write", "id": "both", "path": "a.bin", "bytes": [1], "text": "x"},
        ]));
        assert_eq!(a["list"], json!({"ok": true}));
        assert_eq!(a["b64"], json!({"ok": true}));
        assert_eq!(a["nopad"], json!({"ok": true}));
        assert_eq!(a["big"], json!({"error": "write: bytes are integers 0 to 255, not 256"}));
        assert!(a["bad"]["error"].as_str().unwrap().starts_with("write: bytes is not base64"), "{a}");
        assert_eq!(a["both"], json!({"error": "write: bytes or text, yaml, json, not both"}));
        assert!(!root.join("a.bin").exists());
        assert_eq!(std::fs::read(user.join("ghosts/run.bin")).unwrap(), all);
        assert_eq!(std::fs::read(root.join("data/level.bin")).unwrap(), [0, 255, 128, 251, 239]);
        assert_eq!(std::fs::read(root.join("data/two.bin")).unwrap(), b"Ma");
        let a = ask(&mut f, json!([
            {"fs": "read", "id": "b", "path": "data/level.bin", "as": "bytes"},
            {"fs": "read", "id": "two", "path": "data/two.bin", "as": "bytes"},
            {"fs": "read", "id": "text", "path": "data/level.bin"},
        ]));
        assert_eq!(a["b"], json!({"bytes": "AP+A++8=", "size": 5}));
        assert_eq!(a["two"], json!({"bytes": "TWE=", "size": 2}));
        assert_eq!(a["text"], json!({"error": "read data/level.bin: not UTF-8 text"}));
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
        // copy: the bytes as they are, into a new folder; never over a file.
        std::fs::write(root.join("pic.png"), [0u8, 159, 146, 150, 255]).unwrap();
        let a = ask(&mut f, json!([
            {"fs": "copy", "id": "c", "path": "pic.png", "to": "assets/ui/pic.png"},
            {"fs": "copy", "id": "again", "path": "pic.png", "to": "assets/ui/pic.png"},
            {"fs": "copy", "id": "none", "path": "nope.png", "to": "x.png"},
            {"fs": "copy", "id": "dir", "path": "scenes", "to": "x"},
        ]));
        assert_eq!(a["c"], json!({"ok": true}));
        assert_eq!(std::fs::read(root.join("assets/ui/pic.png")).unwrap(), vec![0u8, 159, 146, 150, 255]);
        assert!(root.join("pic.png").exists());
        assert_eq!(a["again"], json!({"error": "copy: assets/ui/pic.png already exists"}));
        assert_eq!(a["none"], json!({"error": "copy nope.png: not found"}));
        assert!(a["dir"]["error"].as_str().is_some_and(|e| e.contains("not a file")), "{}", a["dir"]);
        // copy of a picked file (open-file "as" "file"): its bytes, by its handle.
        // The player's pick, as the desktop's file dialogs keep it.
        fn picked(handle: &str) -> Option<PathBuf> {
            (handle == "file-1-beep").then(|| gay_test_tmp::dir().join(format!("gay-files-picked-{}.wav", std::process::id())))
        }
        f.picked = Some(picked);
        let handle = "file-1-beep";
        let outside = picked(handle).unwrap();
        std::fs::write(&outside, [82u8, 73, 70, 70, 1]).unwrap();
        let a = ask(&mut f, json!([
            {"fs": "copy", "id": "p", "file": handle, "to": "assets/beep.wav"},
            {"fs": "copy", "id": "p2", "file": handle, "to": "assets/beep.wav"},
            {"fs": "copy", "id": "gone", "file": "file-0-00000000", "to": "assets/x.wav"},
        ]));
        assert_eq!(a["p"], json!({"ok": true}));
        assert_eq!(std::fs::read(root.join("assets/beep.wav")).unwrap(), vec![82u8, 73, 70, 70, 1]);
        assert_eq!(a["p2"], json!({"error": "copy: assets/beep.wav already exists"}));
        assert!(a["gone"]["error"].as_str().is_some_and(|e| e.contains("no picked file")), "{}", a["gone"]);
        assert!(!root.join("assets/x.wav").exists());
        std::fs::remove_file(&outside).unwrap();
        // No temp files left behind.
        let left: Vec<_> = std::fs::read_dir(root.join("scenes")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, vec!["one.yaml"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The whole picture as a PNG, and a file under user:// as a handle for
    /// an http upload.
    #[test]
    fn the_screen_and_handles() {
        let root = tmp("screen");
        let mut f = Files::new(&root, Access::Write).with_user(root.join("user"));
        let shot = json!({"fs": "write", "id": "s", "path": "user://bug.png", "screen": true});
        assert!(f.writes_screen(&shot) && !f.writes_screen(&json!({"fs": "write", "path": "a", "text": "x"})));
        let a = f.answer(&[shot.clone()]);
        assert!(a["s"]["error"].as_str().unwrap().contains("no renderer here"), "{a}");
        let mut asked = 0;
        let a = f.answer_with(&[shot.clone()], &mut |p| {
            asked += usize::from(p == Picture::Screen);
            Ok(b"png".to_vec())
        });
        assert_eq!((a, asked), (json!({"s": {"ok": true}}), 1));
        assert_eq!(std::fs::read(root.join("user/bug.png")).unwrap(), b"png");
        let ask_handle = json!([
            {"fs": "handle", "id": "h", "path": "user://bug.png"},
            {"fs": "handle", "id": "gone", "path": "user://no.png"},
        ]);
        assert!(ask(&mut f, ask_handle.clone())["h"]["error"].as_str().unwrap().contains("no uploads here"));
        f.pick = Some(|p| format!("file-1-{}", p.file_name().unwrap().len()));
        let a = ask(&mut f, ask_handle);
        assert_eq!(a["h"], json!({"name": "bug.png", "file": "file-1-7", "size": 3}));
        assert_eq!(a["gone"], json!({"error": "handle user://no.png: not found"}));
        // A replay's or a test's files are only read.
        f.access = Access::Read;
        assert!(!f.writes_screen(&shot));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_the_editor_answers_pkg_requests() {
        let root = tmp("pkg");
        std::fs::write(root.join("main.ys"), "!ys-0\n").unwrap();
        // A game under `run` writes its folder, but can't fetch packages.
        let mut game = Files::new(&root, Access::Write);
        let a = ask(&mut game, json!([{"fs": "pkg", "id": "p", "op": "add", "source": "path:/"}]));
        assert!(a["p"]["error"].as_str().unwrap().contains("only in the editor"), "{a}");
        #[derive(Debug)]
        struct Packages;
        impl EditorFs for Packages {
            fn pkg(&self, _: &Path, r: &Value) -> Result<Value, String> {
                Ok(json!({ "op": r["op"] }))
            }
            fn server_main(&self, _: &Path) -> Option<String> {
                None
            }
            fn server_code(&self, _: &Path, _: &Value, _: Option<&str>) -> Result<Value, String> {
                Err("no server app".into())
            }
        }
        let mut ed = Files::new(&root, Access::Write);
        ed.editor = Some(&Packages);
        let a = ask(&mut ed, json!([{"fs": "pkg", "id": "p", "op": "list"}]));
        assert_eq!(a["p"], json!({"op": "list"}));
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

    /// A game can't read the clock, so how old a file is comes only when it asks.
    #[test]
    fn a_read_says_how_old_the_file_is() {
        let root = tmp("age");
        std::fs::write(root.join("a.json"), "{}").unwrap();
        let hour_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options().write(true).open(root.join("a.json")).unwrap().set_modified(hour_ago).unwrap();
        let mut f = Files::new(&root, Access::Read);
        let a = ask(&mut f, json!([
            {"fs": "read", "id": "asked", "path": "a.json", "as": "json", "age": true},
            {"fs": "read", "id": "not", "path": "a.json", "as": "json"},
        ]));
        assert!((3600..3660).contains(&a["asked"]["age"].as_u64().unwrap()), "{a}");
        assert_eq!(a["not"], json!({"data": {}}));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// user:// paths are in the user folder, which appears with the first
    /// write; a bundle's own folder takes no writes, user:// still does.
    #[test]
    fn engine_notices_are_readable_everywhere_and_never_writable() {
        let root = tmp("engine");
        std::fs::write(root.join("main.ys"), "!ys-0\n").unwrap();
        // Read-only places (replay, shot, test) and bundles read it too, with no user:// folder.
        for access in [Access::Write, Access::Read] {
            let mut f = Files::new(&root, access);
            let a = ask(&mut f, json!([
                {"fs": "read", "id": "yaml", "path": "engine://notices.yaml", "as": "yaml"},
                {"fs": "read", "id": "text", "path": "engine://notices.yaml"},
                {"fs": "write", "id": "w", "path": "engine://notices.yaml", "text": "x"},
                {"fs": "list", "id": "l", "path": "engine://"},
            ]));
            assert!(a["yaml"]["data"]["native"]["crates"][0]["name"].is_string(), "{}", &a["yaml"].to_string()[..80]);
            assert!(a["yaml"]["data"]["web"]["crates"].as_array().unwrap().len() > 10);
            assert!(a["text"]["text"].as_str().unwrap().starts_with("# Third-party notices"));
            assert!(a["w"]["error"].as_str().unwrap().contains("read-only"), "{a}");
            assert!(a["l"]["error"].is_string(), "{a}");
        }
    }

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

    #[cfg(unix)]
    #[test]
    fn dangling_symlinks_cannot_escape() {
        let root = gay_test_tmp::dir().join(format!("gay-files-dangling-{}", std::process::id()));
        let outside = gay_test_tmp::dir().join(format!("gay-files-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&root).unwrap();
        let link = root.join("dangling.json");
        std::os::unix::fs::symlink(outside.join("target.json"), &link).unwrap();
        let mut f = Files::new(&root, Access::Write);
        let a = ask(&mut f, json!([{"fs": "write", "id": "w", "path": "dangling.json", "json": {"ok": true}}]));
        assert!(a["w"]["error"].as_str().unwrap().contains("leaves the folder"), "{a}");

        // A dangling symlink as the user:// base folder itself is also refused.
        let user_link = root.join("user_link");
        std::os::unix::fs::symlink(outside.join("missing_user"), &user_link).unwrap();
        let mut fu = Files::new(&root, Access::Write).with_user(user_link);
        let a = ask(&mut fu, json!([{"fs": "write", "id": "u", "path": "user://x.json", "json": 1}]));
        assert!(a["u"]["error"].as_str().unwrap().contains("leaves the folder"), "{a}");

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}

/// scenes/*.yaml as {path {"text" "data"}} and prefabs/*.yaml as {name
/// data}, for a lint request. A file that doesn't parse is left out (the
/// game says why when it loads it).
#[cfg(not(target_arch = "wasm32"))]
fn lint_scenes(root: &std::path::Path) -> (Value, Value) {
    let read = |dir: &str| -> Vec<(String, String, Value)> {
        let mut out: Vec<(String, String, Value)> = std::fs::read_dir(root.join(dir))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|f| {
                let name = f.file_name().to_string_lossy().into_owned();
                let stem = name.strip_suffix(".yaml")?.to_string();
                let text = std::fs::read_to_string(f.path()).ok()?;
                let data = crate::load::load::<crate::load::Yaml>(&text).ok()?.0;
                Some((stem, text, data))
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    let scenes = read("scenes").into_iter().map(|(stem, text, data)| (format!("scenes/{stem}.yaml"), serde_json::json!({"text": text, "data": data}))).collect();
    let prefabs = read("prefabs").into_iter().map(|(stem, _, data)| (stem, data)).collect();
    (Value::Object(scenes), Value::Object(prefabs))
}
