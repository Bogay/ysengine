//! What `fs` effects decide, without touching a file: path checks, `user://`
//! routing, the text a write puts down, request ids, answers and error
//! texts, and what `watch` reports. crates/gay-core/src/files.rs does the desktop's IO with
//! it, and the browser compiles this file unchanged into web/engine
//! (web/engine/src/fs.rs), whose folders (web/fs.js) only store files. So the
//! two answer alike, and the property tests on `parse_path` and the checks
//! (crates/gay/src/sandbox_tests.rs, the tests below) cover both.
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

/// The third-party notices this build embeds: notices.yaml at the repo
/// root, or, in a build with an app's own native plugins, that file made
/// again with their crates (build/notices.rs `write_yaml`). They are packed (build.rs), and
/// unpacked at each call.
pub fn notices_base() -> String {
    static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/notices.yaml.gz"));
    String::from_utf8(gay_formats::load_archive::gunzip_own(PACKED)).unwrap_or_default()
}

/// `engine://notices.yaml`: [`notices_base`] and the native plugins
/// compiled in ([`plugin_notices`]) as `plugins:`.
pub fn engine_notices() -> &'static str {
    static S: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    S.get_or_init(|| with_plugins(&notices_base(), &plugin_notices()))
}

/// The native plugins compiled into this build, as the notices list them:
/// `{name, version, license, description, notice, purl}`, each key there
/// when the plugin gives it (`gay_ys_host::plugins::info`). The purl is a
/// built-in plugin's, `pkg:gay/<name>@<version>?engine=<engine version>`
/// (docs/plugins.md, "Package URLs").
pub fn plugin_notices() -> Vec<Value> {
    gay_ys_host::plugins::all()
        .iter()
        .map(|p| {
            let mut v = gay_ys_host::plugins::info(*p);
            if let Some(m) = v.as_object_mut() {
                m.remove("kind");
                m.remove("functions");
                let version = m.get("version").and_then(Value::as_str).map(str::to_string);
                m.insert("purl".into(), builtin_purl(p.name(), version.as_deref()).into());
            }
            v
        })
        .collect()
}

/// The package URL of a plugin that comes with this engine: a built-in or
/// native plugin, `pkg:gay/<name>@<version>?engine=<engine version>`.
pub fn builtin_purl(name: &str, version: Option<&str>) -> String {
    let at = version.filter(|v| !v.is_empty()).map(|v| format!("@{v}")).unwrap_or_default();
    format!("pkg:gay/{name}{at}?engine={}", crate::version::VERSION)
}

/// Notices (`base`, YAML) with GAY Engine itself (`engine:`, its version,
/// licence and LICENSE text, for a credits screen) and the `plugins:` list
/// added at the end.
pub fn with_plugins(base: &str, plugins: &[Value]) -> String {
    let engine = json!({
        "name": "GAY Engine",
        "version": crate::version::VERSION,
        "license": "MIT",
        "repository": "https://github.com/Bogay/ysengine",
        "text": include_str!("../../../LICENSE").trim_end(),
    });
    format!("{}\n{}", base.trim_end(), crate::yaml_out::to_yaml(&json!({ "engine": engine, "plugins": plugins })))
}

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
    /// No pictures of the screen, no handles to its files, and no
    /// `engine://system.yaml` or `engine://log.txt` (a sandboxed game without
    /// `--allow capture`).
    pub no_capture: bool,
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
/// text: the old text with only what changed written again (yaml_patch.rs).
/// With a `header`, or over text that can't be followed so, the engine's YAML
/// with the keys in the file's order (new keys after them). None when the request is not a YAML write or `old` is not
/// YAML, and the checked request's own text stands.
pub fn rewrite_over(r: &Value, old: &str) -> Option<String> {
    let d = r.get("yaml")?;
    if r.get("text").is_some() {
        return None;
    }
    if r.get("header").is_none()
        && let Some(text) = crate::yaml_patch::patch_yaml(old, d)
    {
        return Some(text);
    }
    let order = crate::load::yaml_order(old)?;
    Some(yaml_header(r.get("header")).ok()? + &yaml_out::to_yaml_ordered(d, &order))
}

/// What a checked request does.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    List,
    /// `as`: text (also when missing), yaml, json, image, alpha or picture; checked when
    /// the bytes are there (`read_answer`). `ordered`: yaml and json maps
    /// keep the file's key order (#494). `side`: the longest of `as: picture`.
    Read { as_: Option<String>, ordered: bool, side: Option<u32> },
    /// A read of an engine file (`engine://notices.yaml`): the caller
    /// answers it from `engine_answer`, with no folder.
    Engine { as_: Option<String> },
    /// The text to write, header and all.
    Write { text: String },
    /// A `write` of bytes (`"bytes"`: base64, or a list of 0..255), put
    /// down as they are.
    WriteBytes { bytes: Vec<u8> },
    /// A `write` of a canvas's pixels as a PNG (`"canvas" name`): the
    /// caller reads the canvas back from the renderer.
    WriteCanvas { canvas: String },
    /// A `write` of the whole picture as a PNG (`"screen" true`), as the
    /// last update's view draws it at the game's own size.
    WriteScreen,
    /// A `write` of what a bus plays, as a WAV file (`"sound" {"bus" "secs"}`):
    /// the shell records it, and the answers come in later inputs.
    WriteSound { bus: String, secs: f64 },
    /// `stop-sound`: end the recording of the request's id now.
    StopSound,
    /// `handle`: a file under `user://` as a handle that an `http` upload
    /// sends it by (`picked_answer`).
    Handle,
    /// Fails with `clash` when `to` exists (the caller looks).
    Rename { to: Target, clash: String },
    /// Copy a file's bytes to `to`, in the same folder (both under
    /// `user://` or neither). Fails with `clash` when `to` exists.
    Copy { to: Target, clash: String },
    /// A `copy` of a file the player picked (`"file"`, open-file's
    /// handle) to the request's path: its bytes go in as they are, without
    /// passing through the game. Fails with `clash` when the path exists.
    Import { file: String, clash: String },
    Delete,
    Mkdir,
    /// The watched paths, each checked.
    Watch { paths: Vec<String> },
    /// The editor's Code tool: the caller answers it.
    Code,
    /// The editor's Packages tool (crates/gay-packages/src/pkg/editor.rs `answer`): the caller answers it.
    Pkg,
    /// `save-as`: ask the player where to save `text`, offering `name`.
    /// The answer comes in a later input.
    SaveAs { name: String, text: String },
    /// `save-as` of a canvas's pixels as a PNG (`"canvas" name`).
    SaveCanvas { name: String, canvas: String },
    /// `offer`: hand the player the file at the request's path (save it
    /// where they choose), offering `name`.
    Offer { name: String },
    /// `open-file`: ask the player for a file, read `as` a `read` would;
    /// `accept` lists the extensions offered (".yaml"), or is empty for any.
    OpenFile { accept: Vec<String>, as_: Option<String>, side: Option<u32> },
}

/// The fs operations that ask the player through a dialog (desktop) or the
/// page (download, file picker): answered in a later input, and only in a
/// live run.
pub const DIALOG_OPS: [&str; 3] = ["save-as", "open-file", "offer"];

/// Does this request ask the player for a file (`DIALOG_OPS`)?
pub fn is_dialog(r: &Value) -> bool {
    r.get("fs").and_then(Value::as_str).is_some_and(|op| DIALOG_OPS.contains(&op))
}

/// A file name to offer in a save dialog: one name, no folders.
fn file_name(v: &Value, what: &str) -> Result<String, String> {
    let n = v.as_str().ok_or_else(|| format!("{what}: name must be a string, got {v}"))?;
    if n.is_empty() || n == "." || n == ".." || n.chars().count() > 255 || n.chars().any(|c| c == '/' || c == '\\' || c.is_control()) {
        return Err(format!("{what}: name {n:?} must be a file name (no folders), 1 to 255 characters"));
    }
    Ok(n.to_string())
}

/// The extensions an `open-file` offers: `[".yaml" ".yml"]`.
fn accept_list(v: Option<&Value>) -> Result<Vec<String>, String> {
    let list = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(other) => return Err(format!("open-file: accept must be a list like [\".yaml\"], got {other}")),
    };
    if list.len() > 32 {
        return Err("open-file: accept lists at most 32 extensions".into());
    }
    list.iter()
        .map(|x| match x.as_str() {
            Some(e) if e.len() >= 2 && e.len() <= 16 && e.starts_with('.') && e[1..].chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') => {
                Ok(e.to_ascii_lowercase())
            }
            _ => Err(format!("open-file: accept takes extensions like \".yaml\", not {x}")),
        })
        .collect()
}

/// The canvas a `write` or `save-as` saves as a PNG (`"canvas" name`), or
/// None when it writes text.
fn canvas_of(r: &Value, what: &str) -> Result<Option<String>, String> {
    let Some(c) = r.get("canvas") else { return Ok(None) };
    if ["text", "yaml", "json", "bytes"].iter().any(|k| r.get(*k).is_some()) {
        return Err(format!("{what}: canvas or text, yaml, json, bytes, not both"));
    }
    match c.as_str() {
        Some(n) if !n.is_empty() => Ok(Some(n.to_string())),
        _ => Err(format!("{what}: canvas wants a canvas's name, not {c}")),
    }
}

/// Does this `write` save the whole picture (`"screen" true`)?
fn screen_of(r: &Value) -> Result<bool, String> {
    match r.get("screen") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(false),
        Some(Value::Bool(true)) if ["text", "yaml", "json", "bytes", "canvas"].iter().any(|k| r.get(*k).is_some()) => {
            Err("write: screen or text, yaml, json, bytes, canvas, not both".into())
        }
        Some(Value::Bool(true)) => Ok(true),
        Some(other) => Err(format!("write: screen wants true, not {other}")),
    }
}

/// The longest recording of a bus, in seconds: 58 MB at 48 kHz.
pub const MAX_SOUND: f64 = 300.0;

/// Is this a request to record a bus, or to stop?
pub fn is_sound(r: &Value) -> bool {
    match r.get("fs").and_then(Value::as_str) {
        Some("write") => r.get("sound").is_some_and(|s| !s.is_null()),
        Some("stop-sound") => true,
        _ => false,
    }
}

/// The bus a `write` records (`"sound" {"bus" "master" "secs" 16}`) and for
/// how long, or None when it writes something else.
fn sound_of(r: &Value) -> Result<Option<(String, f64)>, String> {
    let m = match r.get("sound") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(m)) => m,
        Some(other) => return Err(format!("write: sound wants a map like {{\"bus\" \"master\" \"secs\" 16}}, not {other}")),
    };
    if ["text", "yaml", "json", "bytes", "canvas", "screen"].iter().any(|k| r.get(*k).is_some()) {
        return Err("write: sound or text, yaml, json, bytes, canvas, screen, not both".into());
    }
    if let Some(k) = m.keys().find(|k| !["bus", "secs"].contains(&k.as_str())) {
        return Err(format!("write: sound: unknown {k:?} (use bus and secs)"));
    }
    let bus = match m.get("bus") {
        None | Some(Value::Null) => "master".to_string(),
        Some(Value::String(b)) => b.clone(),
        Some(other) => return Err(format!("write: sound: bus wants a bus's name, not {other}")),
    };
    match m.get("secs").and_then(Value::as_f64) {
        Some(secs) if secs > 0.0 && secs <= MAX_SOUND => Ok(Some((bus, secs))),
        _ => Err(format!("write: sound: secs wants a number over 0, up to {MAX_SOUND}, not {}", m.get("secs").unwrap_or(&Value::Null))),
    }
}

/// May the game save its picture, hand out its files and read about the
/// machine here?
fn capture(op: &str, rules: &Rules) -> Result<(), String> {
    if rules.no_capture {
        return Err(format!("{op}: a sandboxed game can't, without \"capture\" allowed (--allow capture)"));
    }
    Ok(())
}

/// The most bytes one `write` of `"bytes"` puts down (64 MiB, as a picked file's copy).
pub const MAX_WRITE_BYTES: usize = 64 << 20;

/// The bytes a `write` of `"bytes"` puts down, or None when it writes
/// something else. `"bytes"` is a base64 string (standard alphabet, the
/// `=` padding optional; what a read `"as" "bytes"` answers) or a list of
/// integers 0 to 255.
pub fn bytes_of(r: &Value, what: &str) -> Result<Option<Vec<u8>>, String> {
    use base64::Engine;
    let Some(b) = r.get("bytes") else { return Ok(None) };
    if ["text", "yaml", "json"].iter().any(|k| r.get(*k).is_some()) {
        return Err(format!("{what}: bytes or text, yaml, json, not both"));
    }
    let bytes = match b {
        Value::String(s) => {
            let s = s.trim_end_matches('=');
            // Before decoding, so a huge string costs no memory.
            if s.len() / 4 * 3 + (s.len() % 4).saturating_sub(1) > MAX_WRITE_BYTES {
                return Err(format!("{what}: bytes is over {MAX_WRITE_BYTES} bytes"));
            }
            base64::engine::general_purpose::STANDARD_NO_PAD.decode(s).map_err(|e| format!("{what}: bytes is not base64 ({e})"))?
        }
        Value::Array(a) => {
            if a.len() > MAX_WRITE_BYTES {
                return Err(format!("{what}: bytes is over {MAX_WRITE_BYTES} bytes"));
            }
            a.iter()
                .map(|x| x.as_u64().filter(|n| *n <= 255).map(|n| n as u8).ok_or_else(|| format!("{what}: bytes are integers 0 to 255, not {x}")))
                .collect::<Result<_, _>>()?
        }
        other => return Err(format!("{what}: bytes wants a base64 string or a list of 0 to 255, not {other}")),
    };
    Ok(Some(bytes))
}

/// Bytes as standard base64 with padding, as a read `"as" "bytes"` answers
/// them (web/engine hands a write's bytes to the page this way).
pub fn base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The text a `write` or `save-as` puts down: `text`, or `yaml` (after its
/// `header`) or `json` data written out.
fn content(r: &Value, what: &str) -> Result<String, String> {
    if let Some(t) = r.get("text") {
        Ok(t.as_str().ok_or_else(|| format!("{what}: text must be a string"))?.to_string())
    } else if let Some(d) = r.get("yaml") {
        Ok(yaml_header(r.get("header"))? + &yaml_out::to_yaml(d))
    } else if let Some(d) = r.get("json") {
        Ok(yaml_out::to_json(d))
    } else {
        Err(format!("{what} needs text, yaml{}", if what == "write" { ", json, bytes, canvas, screen or sound" } else { " or json" }))
    }
}

/// The answer to a dialog the player closed without choosing.
pub fn cancelled_answer() -> Value {
    json!({ "cancelled": true })
}

/// The answer to a `save-as` or `offer` saved as the file `name` (the
/// file's name only: where the player put it stays theirs).
pub fn saved_answer(name: &str) -> Value {
    json!({ "ok": true, "name": name })
}

/// The answer to an `open-file`: the file's name and what a `read` would
/// answer for its bytes.
pub fn opened_answer(name: &str, bytes: Vec<u8>, as_: Option<&str>, side: Option<u32>) -> Result<Value, String> {
    let mut a = read_answer(bytes, as_, name, false, side)?;
    if let Value::Object(m) = &mut a {
        m.insert("name".into(), name.into());
    }
    Ok(a)
}

/// The answer to an `open-file` `"as" "file"` or a `handle`: the file's name, the handle
/// an `http` upload sends it by, and its size. Its bytes stay out of the game.
pub fn picked_answer(name: &str, handle: &str, size: u64) -> Value {
    json!({ "name": name, "file": handle, "size": size })
}

/// A `copy` from a picked file: `"file"` (open-file `"as" "file"`'s handle) to `"to"`,
/// which becomes the request's path.
fn import(r: &Value, rules: &Rules) -> Result<Request, String> {
    let file = r.get("file").and_then(Value::as_str).ok_or("copy: \"file\" is a handle from open-file \"as\" \"file\"")?;
    if r.get("path").is_some_and(|p| !p.is_null()) {
        return Err("copy: a \"path\" or a picked \"file\", not both".into());
    }
    let to = r.get("to").and_then(Value::as_str).ok_or("copy needs \"to\"")?;
    writable(to, rules)?;
    let at = target(to, rules)?;
    if at.is_root() {
        return Err("copy needs a file to copy to".into());
    }
    Ok(Request { op: Op::Import { file: file.into(), clash: format!("copy: {to} already exists") }, path: to.into(), at, shown: to.into() })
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
/// in the way) and the symlink check of a real disk. A request with a
/// `"scope"` must stay in it too (fs_scope.rs).
pub fn check(r: &Value, rules: &Rules) -> Result<Request, String> {
    let req = check_in_folder(r, rules)?;
    crate::fs_scope::check(r, &req)?;
    Ok(req)
}

/// [`check`], but for the scope.
fn check_in_folder(r: &Value, rules: &Rules) -> Result<Request, String> {
    let op = r.get("fs").and_then(Value::as_str).unwrap_or("");
    let path = match r.get("path") {
        None | Some(Value::Null) => "",
        Some(Value::String(s)) => s.as_str(),
        Some(other) => return Err(format!("path must be a string, got {other}")),
    };
    let root = || Target { user: false, parts: Vec::new() };
    if op == "code" {
        let bad = gay_ys_host::code::unchecked_files(r);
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
    if DIALOG_OPS.contains(&op) {
        return dialog(op, path, r, rules);
    }
    if op == "copy" && r.get("file").is_some() {
        return import(r, rules);
    }
    if path.starts_with(ENGINE) {
        if op != "read" {
            return Err(format!("{path:?}: engine:// files are read-only; only read works"));
        }
        if !ENGINE_FILES.contains(&path) {
            return Err(format!("{path:?}: no such engine file ({} are the ones)", ENGINE_FILES.join(", ")));
        }
        if [SYSTEM_FILE, LOG_FILE].contains(&path) {
            capture("read", rules)?;
        }
        let as_ = r.get("as").and_then(Value::as_str).map(str::to_string);
        return Ok(Request { op: Op::Engine { as_ }, path: path.into(), at: root(), shown: path.into() });
    }
    let at = target(path, rules)?;
    let shown = if path.is_empty() { ".".to_string() } else { path.to_string() };
    let op = match op {
        "list" => Op::List,
        "read" => {
            let ordered = match r.get("ordered") {
                None | Some(Value::Null) | Some(Value::Bool(false)) => false,
                Some(Value::Bool(true)) => true,
                Some(other) => return Err(format!("read: \"ordered\" wants true or false, not {other}")),
            };
            {
                let as_ = r.get("as").and_then(Value::as_str).map(str::to_string);
                Op::Read { side: side_of(r, as_.as_deref(), "read")?, as_, ordered }
            }
        }
        "write" => {
            writable(path, rules)?;
            let screen = screen_of(r)?;
            if screen {
                capture("write", rules)?;
            }
            let sound = sound_of(r)?;
            let canvas = canvas_of(r, "write")?;
            let bytes = if canvas.is_some() { None } else { bytes_of(r, "write")? };
            let text = if screen || sound.is_some() || canvas.is_some() || bytes.is_some() { String::new() } else { content(r, "write")? };
            if at.is_root() {
                return Err("write needs a path".into());
            }
            match (canvas, bytes) {
                _ if sound.is_some() => {
                    let (bus, secs) = sound.unwrap_or_default();
                    Op::WriteSound { bus, secs }
                }
                (Some(canvas), _) => Op::WriteCanvas { canvas },
                (None, Some(bytes)) => Op::WriteBytes { bytes },
                (None, None) if screen => Op::WriteScreen,
                (None, None) => Op::Write { text },
            }
        }
        "stop-sound" => Op::StopSound,
        "handle" => {
            if !at.user || at.is_root() {
                return Err(format!("handle: {path:?}: only a file under user:// has a handle"));
            }
            if rules.read_only {
                return Err("handle: only a live run sends files (not replay, shot or test)".into());
            }
            capture("handle", rules)?;
            Op::Handle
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
        "copy" => {
            let to = r.get("to").and_then(Value::as_str).ok_or("copy needs \"to\"")?;
            writable(to, rules)?;
            if path.starts_with(USER) != to.starts_with(USER) {
                return Err("copy: both paths must be under user://, or neither".into());
            }
            let dest = target(to, rules)?;
            if at.is_root() || dest.is_root() {
                return Err("copy copies a file, not the folder itself".into());
            }
            Op::Copy { to: dest, clash: format!("copy: {to} already exists") }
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
        other => return Err(format!(
            "unknown fs operation {other:?} (list, read, write, rename, copy, handle, delete, mkdir, watch, stop-sound, code, pkg, save-as, open-file, offer)"
        )),
    };
    Ok(Request { op, path: path.into(), at, shown })
}

/// Check a `save-as`, `offer` or `open-file` request.
fn dialog(op: &str, path: &str, r: &Value, rules: &Rules) -> Result<Request, String> {
    let root = Target { user: false, parts: Vec::new() };
    match op {
        "save-as" => {
            let name = file_name(r.get("name").ok_or("save-as needs a name to offer, like \"level.yaml\"")?, "save-as")?;
            let op = match canvas_of(r, "save-as")? {
                Some(canvas) => Op::SaveCanvas { name, canvas },
                None => Op::SaveAs { name, text: content(r, "save-as")? },
            };
            Ok(Request { op, path: String::new(), at: root, shown: ".".into() })
        }
        "offer" => {
            if path.starts_with(ENGINE) {
                return Err(format!("offer: {path:?} is the engine's file, not the game's"));
            }
            let at = target(path, rules)?;
            if at.is_root() {
                return Err("offer needs the path of a file".into());
            }
            let name = match r.get("name") {
                None | Some(Value::Null) => at.parts.last().cloned().unwrap_or_default(),
                Some(n) => file_name(n, "offer")?,
            };
            Ok(Request { op: Op::Offer { name }, path: path.into(), at, shown: path.into() })
        }
        _ => {
            let accept = accept_list(r.get("accept"))?;
            let as_ = match r.get("as") {
                None | Some(Value::Null) => None,
                Some(Value::String(a)) if matches!(a.as_str(), "text" | "yaml" | "json" | "bytes" | "image" | "picture" | "file") => Some(a.clone()),
                Some(other) => return Err(format!("open-file: as is text, yaml, json, bytes, image, picture or file, not {other}")),
            };
            let side = side_of(r, as_.as_deref(), "open-file")?;
            Ok(Request { op: Op::OpenFile { accept, as_, side }, path: String::new(), at: root, shown: ".".into() })
        }
    }
}

/// The `"side"` of an `"as" "picture"`: the most pixels its longest side may have.
fn side_of(r: &Value, as_: Option<&str>, what: &str) -> Result<Option<u32>, String> {
    match r.get("side") {
        None | Some(Value::Null) => Ok(None),
        Some(_) if as_ != Some("picture") => Err(format!("{what}: \"side\" goes with \"as\" \"picture\"")),
        Some(v) => match v.as_u64() {
            Some(n @ 1..=2048) => Ok(Some(n as u32)),
            _ => Err(format!("{what}: \"side\" is a whole number from 1 to 2048, not {v}")),
        },
    }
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
/// (crates/gay-formats/src/load.rs `FsRead`, the fuzzed parser). `ordered`: maps keep the
/// file's key order, as `gay_ys::value::ORDERED` maps. `side`: the longest of `as: picture`.
pub fn read_answer(bytes: Vec<u8>, as_: Option<&str>, shown: &str, ordered: bool, side: Option<u32>) -> Result<Value, String> {
    crate::load::load::<crate::load::FsRead>(crate::load::FsInput { bytes, as_, shown, ordered, side }).map(|d| d.0).map_err(|e| e.0)
}

/// The answer to a read of an engine file (`Op::Engine`; `shown` is its
/// path). `text` is one that says how things are now, from what runs the
/// game: [`PERFORMANCE`] (`Game::performance_record`, None where nothing
/// times it), [`SYSTEM_FILE`] and [`LOG_FILE`] (system.rs `engine_file`,
/// web/report.js).
pub fn engine_answer(as_: Option<&str>, shown: &str, text: Option<&str>) -> Result<Value, String> {
    let text = match shown {
        "engine://packages.yaml" => engine_packages(),
        PERFORMANCE => text
            .ok_or_else(|| format!("{PERFORMANCE}: wants run: {{performance-record: true}} in config(), and a game someone plays (not shot, test or replay)"))?,
        SYSTEM_FILE | LOG_FILE => text.ok_or_else(|| format!("read {shown}: not known here"))?,
        _ => engine_notices(),
    };
    read_answer(text.as_bytes().to_vec(), as_, shown, false, None)
}

/// The engine's own files a game can read.
pub const ENGINE_FILES: &[&str] = &["engine://notices.yaml", "engine://packages.yaml", PERFORMANCE, SYSTEM_FILE, LOG_FILE];

/// How the game ran on this machine (crates/gay-ys-host/src/record.rs), for
/// a game whose config has `performance-record: true`.
pub const PERFORMANCE: &str = "engine://performance.json";

/// The machine and the run's log, for a bug report.
pub const SYSTEM_FILE: &str = "engine://system.yaml";
pub const LOG_FILE: &str = "engine://log.txt";

/// The built-in plugins and their asset files (build/prelude.rs
/// `packs_index`): `(name, plugin.yaml, [(path under assets/, size, atlas
/// text)])`.
#[allow(clippy::type_complexity, reason = "the shape of the table build/prelude.rs writes, read in one place")]
pub const BUILTIN_PACKS: &[(&str, &str, &[(&str, u64, Option<&str>)])] = include!(concat!(env!("OUT_DIR"), "/builtin_packs.rs"));

/// `engine://packages.yaml`: the built-in plugins a game can `requires:`,
/// for the editor's Assets tool. `packages:` lists each one's manifest
/// (name, version, description, license, exports ...) with its `purl`,
/// `files:` (its
/// assets/, as `{name, size}` with `/` paths) and `atlases:` (each
/// `.atlas.json`'s data by its path without `.atlas.json`).
pub fn engine_packages() -> &'static str {
    static S: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    S.get_or_init(|| crate::yaml_out::to_yaml(&json!({ "packages": builtin_packs() })))
}

/// The `pack://` addresses a game can use (crates/gay-formats/src/pack_exports.rs
/// `completions`): its plugins (name, plugin.yaml text, files under the
/// plugin's folder), then the built-in plugins its sources (`texts`)
/// `requires:` and it has no plugin of, from [`BUILTIN_PACKS`].
pub fn pack_completions(mut plugins: Vec<(String, Option<String>, Vec<String>)>, texts: &[&str]) -> Vec<Value> {
    let wanted: Vec<String> = texts.iter().flat_map(|t| crate::plugin_manifest::requires_in_source(t)).collect();
    for (name, manifest, files) in BUILTIN_PACKS {
        if wanted.iter().any(|w| w == name) && !plugins.iter().any(|(p, _, _)| p == name) {
            plugins.push(((*name).to_string(), Some((*manifest).to_string()), files.iter().map(|(f, _, _)| format!("assets/{f}")).collect()));
        }
    }
    crate::pack_exports::completions(&plugins)
}

fn builtin_packs() -> Vec<Value> {
    BUILTIN_PACKS
        .iter()
        .map(|(name, manifest, files)| {
            let mut m = match crate::plugin_manifest::parse(name, manifest) {
                Ok(Value::Object(m)) => m,
                _ => serde_json::Map::new(),
            };
            m.insert("name".into(), (*name).into());
            let version = m.get("version").and_then(Value::as_str).map(str::to_string);
            m.insert("purl".into(), builtin_purl(name, version.as_deref()).into());
            m.insert("files".into(), files.iter().map(|(f, size, _)| json!({ "name": f, "size": size })).collect());
            let atlases: serde_json::Map<String, Value> = files
                .iter()
                .filter_map(|(f, _, t)| Some((f.strip_suffix(".atlas.json")?.to_string(), crate::load::trusted_json((*t)?).ok()?)))
                .collect();
            m.insert("atlases".into(), Value::Object(atlases));
            Value::Object(m)
        })
        .collect()
}

/// The paths a write, rename, copy or delete request changes.
pub fn written_paths(r: &Value) -> Vec<String> {
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    match r.get("fs").and_then(Value::as_str) {
        Some("write" | "delete") => s("path").into_iter().collect(),
        Some("rename") => s("path").into_iter().chain(s("to")).collect(),
        Some("copy") => s("to").into_iter().collect(),   // from a path or a picked file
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

    const ALL: Rules = Rules { user: true, read_only: false, root_read_only: false, no_capture: false };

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
    fn dialog_requests() {
        let save = check(&json!({"fs": "save-as", "id": 1, "name": "tartan.yaml", "yaml": {"a": 1}}), &ALL).unwrap();
        assert_eq!(save.op, Op::SaveAs { name: "tartan.yaml".into(), text: yaml_out::to_yaml(&json!({"a": 1})) });
        let offer = check(&json!({"fs": "offer", "path": "user://exports/a.svg"}), &ALL).unwrap();
        assert_eq!((offer.op, offer.at.user), (Op::Offer { name: "a.svg".into() }, true));
        let renamed = check(&json!({"fs": "offer", "path": "out/a.svg", "name": "board.svg"}), &ALL).unwrap();
        assert_eq!(renamed.op, Op::Offer { name: "board.svg".into() });
        let open = check(&json!({"fs": "open-file", "accept": [".YAML", ".yml"], "as": "yaml"}), &ALL).unwrap();
        assert_eq!(open.op, Op::OpenFile { accept: vec![".yaml".into(), ".yml".into()], as_: Some("yaml".into()), side: None });
        assert!(is_dialog(&json!({"fs": "offer"})) && !is_dialog(&json!({"fs": "read"})));
        for (r, why) in [
            (json!({"fs": "save-as", "text": "x"}), "needs a name"),
            (json!({"fs": "save-as", "name": "a/b.txt", "text": "x"}), "no folders"),
            (json!({"fs": "save-as", "name": "..", "text": "x"}), "no folders"),
            (json!({"fs": "save-as", "name": "a.txt"}), "needs text, yaml or json"),
            (json!({"fs": "offer"}), "path of a file"),
            (json!({"fs": "offer", "path": "../x"}), ".."),
            (json!({"fs": "offer", "path": "engine://notices.yaml"}), "engine's file"),
            (json!({"fs": "open-file", "accept": "yaml"}), "must be a list"),
            (json!({"fs": "open-file", "accept": ["yaml"]}), "extensions like"),
            (json!({"fs": "open-file", "as": "blob"}), "text, yaml, json, bytes, image, picture or file"),
        ] {
            let e = err(r.clone(), &ALL);
            assert!(e.contains(why), "{r}: {e}");
        }
        let opened = opened_answer("a.yaml", b"n: 1".to_vec(), Some("yaml"), None).unwrap();
        assert_eq!(opened, json!({"data": {"n": 1}, "name": "a.yaml"}));
        assert!(opened_answer("a.yaml", b"n: [".to_vec(), Some("yaml"), None).is_err());
        // Any file as it is, as a read "as" "bytes" answers.
        let open = check(&json!({"fs": "open-file", "accept": [".bin"], "as": "bytes"}), &ALL).unwrap();
        assert_eq!(open.op, Op::OpenFile { accept: vec![".bin".into()], as_: Some("bytes".into()), side: None });
        let opened = opened_answer("run.bin", vec![71, 72, 1, 0], Some("bytes"), None).unwrap();
        assert_eq!(opened, json!({"bytes": "R0gBAA==", "size": 4, "name": "run.bin"}));
    }

    #[test]
    fn engine_files_are_read_only_and_fixed() {
        let ok = check(&json!({"fs": "read", "path": "engine://notices.yaml", "as": "yaml"}), &Rules { read_only: true, ..ALL }).unwrap();
        assert_eq!(ok.op, Op::Engine { as_: Some("yaml".into()) });
        assert!(err(json!({"fs": "write", "path": "engine://notices.yaml", "text": "x"}), &ALL).contains("read-only"));
        assert!(err(json!({"fs": "delete", "path": "engine://notices.yaml"}), &ALL).contains("read-only"));
        assert!(err(json!({"fs": "read", "path": "engine://other.yaml"}), &ALL).contains("no such engine file"));
        let d = engine_answer(Some("yaml"), "engine://notices.yaml", None).unwrap();
        assert!(d["data"]["native"]["crates"].as_array().is_some_and(|c| c.len() > 10), "{}", &d.to_string()[..100]);
        let spatial = d["data"]["plugins"].as_array().unwrap().iter().find(|p| p["name"] == "spatial").cloned();
        assert_eq!(spatial.map(|p| (p["license"].clone(), p.get("functions").is_none())), Some((json!("MIT"), true)));
        assert_eq!((d["data"]["engine"]["license"].as_str(), d["data"]["engine"]["version"].as_str()), (Some("MIT"), Some(crate::version::VERSION)));
        assert!(d["data"]["engine"]["text"].as_str().is_some_and(|t| t.starts_with("MIT License")));
        assert_eq!(engine_answer(Some("json"), PERFORMANCE, Some("{\"n\":1}")), Ok(json!({"data": {"n": 1}})));
        assert!(engine_answer(Some("json"), PERFORMANCE, None).unwrap_err().contains("performance-record: true"));
    }

    #[test]
    fn engine_packages_lists_the_built_in_packages() {
        let d = engine_answer(Some("yaml"), "engine://packages.yaml", None).unwrap();
        let packs = d["data"]["packages"].as_array().unwrap();
        let names: Vec<&str> = packs.iter().filter_map(|p| p["name"].as_str()).collect();
        assert_eq!(names, crate::game::builtin_names());
        let hex = packs.iter().find(|p| p["name"] == "hex").unwrap();
        assert!(hex["version"].is_string() && hex["files"].is_array() && hex["atlases"].is_object(), "{hex}");
        assert_eq!(hex["purl"], format!("pkg:gay/hex@{}?engine={}", hex["version"].as_str().unwrap(), crate::version::VERSION));
        // Every listed file is there, under the package's assets/.
        for (name, _, files) in BUILTIN_PACKS {
            for (f, size, atlas) in *files {
                let p = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("plugins").join(name).join("assets").join(f);
                assert_eq!(std::fs::metadata(&p).map(|m| m.len()).ok(), Some(*size), "{}", p.display());
                assert_eq!(atlas.is_some(), f.ends_with(".atlas.json"));
            }
        }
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

    /// Saving over a hand-written scene keeps its comments, its key order (top
    /// level, nested maps, entities by id, flow maps) and what is on one line;
    /// new keys follow in the usual order. A header takes the comments' place.
    #[test]
    fn a_save_keeps_the_files_text() {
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
            "# my level\nentities:\n- id: a\n  look:\n    rect: [4, 4]\n    color: red\n  name: A\n  pos: [0, 0]\n- {pos: [1, 2], id: b}\n- id: c\n  pos: [3, 3]\nformat: 1\nsize: [320, 180]\ntitle: t\n"
        );
        let mut headed = r.clone();
        headed["header"] = json!("new top");
        assert_eq!(
            rewrite_over(&headed, old).unwrap(),
            "# new top\nentities:\n- id: a\n  look:\n    rect: [4, 4]\n    color: red\n  name: A\n  pos: [0, 0]\n- pos: [1, 2]\n  id: b\n- id: c\n  pos: [3, 3]\nformat: 1\nsize: [320, 180]\ntitle: t\n"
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
        assert_eq!(err(json!({"fs": "write", "path": "a"}), &ALL), "write needs text, yaml, json, bytes, canvas, screen or sound");
        // A canvas's pixels, as a PNG (#688): the renderer reads it back.
        assert_eq!(check(&json!({"fs": "write", "path": "user://b.png", "canvas": "board"}), &ALL).unwrap().op, Op::WriteCanvas { canvas: "board".into() });
        assert_eq!(err(json!({"fs": "write", "path": "b.png", "canvas": "board", "text": "x"}), &ALL), "write: canvas or text, yaml, json, bytes, not both");
        assert_eq!(err(json!({"fs": "write", "path": "b.png", "canvas": "board", "bytes": [1]}), &ALL), "write: canvas or text, yaml, json, bytes, not both");
        assert_eq!(check(&json!({"fs": "write", "path": "user://a.bin", "bytes": [1, 2]}), &ALL).unwrap().op, Op::WriteBytes { bytes: vec![1, 2] });
        assert_eq!(check(&json!({"fs": "write", "path": "a.bin", "bytes": ""}), &ALL).unwrap().op, Op::WriteBytes { bytes: vec![] });
        assert_eq!(err(json!({"fs": "write", "path": "a.bin", "bytes": {"a": 1}}), &ALL), "write: bytes wants a base64 string or a list of 0 to 255, not {\"a\":1}");
        // The limit is on the decoded bytes, exactly.
        let b64 = |n: usize| json!({"fs": "write", "path": "a.bin", "bytes": base64(&vec![0; n])});
        assert!(check(&b64(MAX_WRITE_BYTES), &ALL).is_ok());
        assert_eq!(err(b64(MAX_WRITE_BYTES + 1), &ALL), "write: bytes is over 67108864 bytes");
        assert_eq!(err(json!({"fs": "write", "path": "a.bin", "bytes": [-1]}), &ALL), "write: bytes are integers 0 to 255, not -1");
        assert!(err(json!({"fs": "write", "path": "a.bin", "bytes": [1]}), &Rules { read_only: true, ..ALL }).contains("read-only"));
        assert_eq!(err(json!({"fs": "write", "path": "b.png", "canvas": 3}), &ALL), "write: canvas wants a canvas's name, not 3");
        assert!(err(json!({"fs": "write", "path": "b.png", "canvas": "board"}), &Rules { read_only: true, ..ALL }).contains("read-only"));
        let save = check(&json!({"fs": "save-as", "name": "board.png", "canvas": "board"}), &ALL).unwrap();
        assert_eq!(save.op, Op::SaveCanvas { name: "board.png".into(), canvas: "board".into() });
    }

    #[test]
    fn a_bus_as_a_sound_file() {
        let w = |sound: Value| json!({"fs": "write", "path": "user://a.wav", "sound": sound});
        let op = |sound: Value| check(&w(sound), &ALL).unwrap().op;
        assert_eq!(op(json!({"secs": 16})), Op::WriteSound { bus: "master".into(), secs: 16.0 });
        assert_eq!(op(json!({"bus": "drums", "secs": 0.5})), Op::WriteSound { bus: "drums".into(), secs: 0.5 });
        for (sound, want) in [
            (json!(3), "sound wants a map"),
            (json!({"bus": "a"}), "secs wants a number over 0, up to 300, not null"),
            (json!({"secs": 0}), "secs wants"),
            (json!({"secs": 301}), "secs wants"),
            (json!({"secs": 1, "bus": 2}), "bus wants"),
            (json!({"secs": 1, "rate": 2}), "unknown \"rate\""),
        ] {
            assert!(err(w(sound.clone()), &ALL).contains(want), "{sound}");
        }
        assert!(err(json!({"fs": "write", "path": "a.wav", "sound": {"secs": 1}, "text": "x"}), &ALL).contains("not both"));
        assert!(err(w(json!({"secs": 1})), &Rules { read_only: true, ..ALL }).contains("read-only"));
        let stop = json!({"fs": "stop-sound", "id": "a"});
        assert_eq!(check(&stop, &ALL).unwrap().op, Op::StopSound);
        assert!(is_sound(&stop) && is_sound(&w(json!({"secs": 1}))) && !is_sound(&json!({"fs": "write", "path": "a", "text": "b"})));
    }

    #[test]
    fn the_screen_and_handles() {
        let shot = json!({"fs": "write", "path": "user://bug.png", "screen": true});
        assert_eq!(check(&shot, &ALL).unwrap().op, Op::WriteScreen);
        assert_eq!(written_paths(&shot), ["user://bug.png"]);
        assert_eq!(err(json!({"fs": "write", "path": "a.png", "screen": true, "canvas": "b"}), &ALL), "write: screen or text, yaml, json, bytes, canvas, not both");
        assert_eq!(err(json!({"fs": "write", "path": "a.png", "screen": "all"}), &ALL), "write: screen wants true, not \"all\"");
        assert!(err(json!({"fs": "write", "path": "a.png", "screen": false}), &ALL).starts_with("write needs"));
        assert!(err(shot.clone(), &Rules { read_only: true, ..ALL }).contains("read-only"));
        let clip = json!({"fs": "handle", "path": "user://clips/a.mp4"});
        let req = check(&clip, &ALL).unwrap();
        assert_eq!((req.op, req.at.user), (Op::Handle, true));
        assert!(written_paths(&clip).is_empty());
        for p in ["main.ys", "user://", "", "engine://notices.yaml", "user://../a"] {
            assert!(check(&json!({"fs": "handle", "path": p}), &ALL).is_err(), "{p}");
        }
        assert!(err(clip.clone(), &Rules { read_only: true, ..ALL }).contains("live run"));
        // A sandboxed game gets neither, unless it is allowed; its canvases stay its own.
        let boxed = Rules { no_capture: true, ..ALL };
        for r in [shot, clip, json!({"fs": "read", "path": SYSTEM_FILE}), json!({"fs": "read", "path": LOG_FILE})] {
            assert!(check(&r, &ALL).is_ok());
            assert!(err(r, &boxed).contains("--allow capture"));
        }
        assert!(check(&json!({"fs": "write", "path": "user://b.png", "canvas": "board"}), &boxed).is_ok());
    }

    #[test]
    fn bad_requests_say_why() {
        assert!(err(json!({"fs": "rename", "path": "user://a", "to": "a"}), &ALL).contains("both paths"));
        assert!(err(json!({"fs": "rename", "path": "a", "to": "user://a"}), &ALL).contains("both paths"));
        assert_eq!(err(json!({"fs": "rename", "path": "a"}), &ALL), "rename needs \"to\"");
        assert_eq!(err(json!({"fs": "rename", "path": "a", "to": "."}), &ALL), "rename can't move the folder itself");
        assert!(err(json!({"fs": "copy", "path": "user://a", "to": "a"}), &ALL).contains("both paths"));
        assert_eq!(err(json!({"fs": "copy", "path": "a"}), &ALL), "copy needs \"to\"");
        assert!(err(json!({"fs": "copy", "path": "a", "to": "b"}), &Rules { read_only: true, ..ALL }).contains("read-only"));
        assert_eq!(check(&json!({"fs": "copy", "path": "plugins/ui/assets/b.png", "to": "assets/ui/b.png"}), &ALL).unwrap().op, Op::Copy { to: target("assets/ui/b.png", &ALL).unwrap(), clash: "copy: assets/ui/b.png already exists".into() });
        // From a picked file: "to" is where it goes, and the rules hold for it.
        let imp = check(&json!({"fs": "copy", "file": "file-1-ab", "to": "assets/a.png"}), &ALL).unwrap();
        assert_eq!((imp.op, imp.path, imp.at), (Op::Import { file: "file-1-ab".into(), clash: "copy: assets/a.png already exists".into() }, "assets/a.png".to_string(), target("assets/a.png", &ALL).unwrap()));
        assert!(err(json!({"fs": "copy", "file": "file-1-ab", "path": "a.png", "to": "b.png"}), &ALL).contains("not both"));
        assert!(err(json!({"fs": "copy", "file": "file-1-ab", "to": "../a.png"}), &ALL).contains(".."));
        assert!(err(json!({"fs": "copy", "file": 3, "to": "a.png"}), &ALL).contains("handle"));
        assert!(check(&json!({"fs": "copy", "file": "file-1-ab", "to": "a.png"}), &Rules { root_read_only: true, ..ALL }).is_err());
        assert_eq!(written_paths(&json!({"fs": "copy", "path": "a", "to": "b"})), vec!["b".to_string()]);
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
        assert_eq!(read_answer(b"a: [1".to_vec(), Some("toml"), "x", false, None).unwrap_err(), "read: unknown \"as\" \"toml\" (use text, yaml, json, bytes, image, alpha or picture)");
        assert_eq!(read_answer(b"nope".to_vec(), Some("image"), "a.png", false, None).unwrap_err(), "read a.png: not a PNG image");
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
        fn a_checked_request_stays_in_its_folder(op in 0..8usize, p in path(), to in path(), user in any::<bool>(), ro in any::<bool>(), bundle in any::<bool>()) {
            let op = ["list", "read", "write", "rename", "delete", "mkdir", "watch", "copy"][op];
            let rules = Rules { user, read_only: ro, root_read_only: bundle, no_capture: false };
            let r = json!({"fs": op, "path": p, "to": to, "text": "x", "paths": [p, to]});
            let Ok(req) = check(&r, &rules) else { return Ok(()) };
            let plain = |t: &Target| t.parts.iter().all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0']));
            prop_assert!(plain(&req.at));
            prop_assert_eq!(req.at.user, p.starts_with(USER) && !matches!(req.op, Op::Watch { .. }));
            prop_assert!(user || !req.at.user);
            let writes = matches!(req.op, Op::Write { .. } | Op::WriteBytes { .. } | Op::WriteCanvas { .. } | Op::Rename { .. } | Op::Copy { .. } | Op::Import { .. } | Op::Delete | Op::Mkdir);
            prop_assert!(!(writes && ro));
            prop_assert!(!(writes && bundle && !req.at.user));
            if let Op::Rename { to: dest, .. } | Op::Copy { to: dest, .. } = &req.op {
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
