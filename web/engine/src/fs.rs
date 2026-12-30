//! `fs` effects in the browser: crates/gay-core/src/fs_check.rs, compiled unchanged, decides
//! everything (path checks, user:// routing, the text a write puts down,
//! request ids, answers, error texts, what a watch reports), and web/fs.js's
//! folders only store the files. Everything crosses as JSON text.

use crate::fs_check::{self, Op, Rules, Stamp, Target};
use crate::yaml_out;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

fn parse(json: &str) -> Result<Value, JsError> {
    serde_json::from_str(json).map_err(|e| JsError::new(&e.to_string()))
}

fn target(t: &Target) -> Value {
    json!({ "user": t.user, "parts": t.parts })
}

/// Check one request (`has_user`: the page has a user:// folder;
/// `no_capture`: a sandboxed game without `capture` allowed) before any IO.
/// Answers `{"id", "error"}`, or what to do:
/// `{"id", "op", "user", "parts", "shown"}` plus `as` (read), `text`
/// (write), nothing more (write-screen, stop-sound, handle), `bus` and `secs` (write-sound), `bytes` (write-bytes, base64), `canvas` (write-canvas, and save-as of a canvas), `to` {user parts} and `clash` (rename), `paths` (watch),
/// `emptyIfMissing` (list), `name` and `text` (save-as), `name` (offer) and
/// `accept` and `as` (open-file).
#[wasm_bindgen(js_name = fsCheck)]
pub fn fs_check(request: &str, has_user: bool, no_capture: Option<bool>) -> Result<String, JsError> {
    let r = parse(request)?;
    let id = fs_check::request_id(&r);
    let rules = Rules { user: has_user, no_capture: no_capture.unwrap_or(false), ..Rules::default() };
    let req = match fs_check::check(&r, &rules) {
        Ok(req) => req,
        Err(e) => return Ok(json!({ "id": id, "error": e }).to_string()),
    };
    let mut out = json!({ "id": id, "user": req.at.user, "parts": req.at.parts, "shown": req.shown, "emptyIfMissing": req.empty_if_missing() });
    let (op, extra) = match &req.op {
        Op::List => ("list", json!({})),
        Op::Read { as_, ordered, side } => ("read", json!({ "as": as_, "ordered": ordered, "side": side })),
        Op::Engine { as_ } => ("engine", json!({ "as": as_ })),
        Op::Write { text } => ("write", json!({ "text": text })),
        Op::WriteBytes { bytes } => ("write-bytes", json!({ "bytes": fs_check::base64(bytes) })),
        Op::WriteCanvas { canvas } => ("write-canvas", json!({ "canvas": canvas })),
        Op::WriteScreen => ("write-screen", json!({})),
        Op::WriteSound { bus, secs } => ("write-sound", json!({ "bus": bus, "secs": secs })),
        Op::StopSound => ("stop-sound", json!({})),
        Op::Handle => ("handle", json!({})),
        Op::Rename { to, clash } => ("rename", json!({ "to": target(to), "clash": clash })),
        Op::Copy { to, clash } => ("copy", json!({ "to": target(to), "clash": clash })),
        Op::Import { file, clash } => ("import", json!({ "file": file, "clash": clash })),
        Op::Delete => ("delete", json!({})),
        Op::Mkdir => ("mkdir", json!({})),
        Op::Watch { paths } => ("watch", json!({ "paths": paths })),
        Op::Code => ("code", json!({})),
        Op::Pkg => ("pkg", json!({})),
        Op::SaveAs { name, text } => ("save-as", json!({ "name": name, "text": text })),
        Op::SaveCanvas { name, canvas } => ("save-as", json!({ "name": name, "canvas": canvas })),
        Op::Offer { name } => ("offer", json!({ "name": name })),
        Op::OpenFile { accept, as_, side } => ("open-file", json!({ "accept": accept, "as": as_, "side": side })),
    };
    out["op"] = op.into();
    if let (Value::Object(o), Value::Object(e)) = (&mut out, extra) {
        o.extend(e);
    }
    Ok(out.to_string())
}

/// The id a request is answered under.
#[wasm_bindgen(js_name = fsId)]
pub fn fs_id(request: &str) -> Result<String, JsError> {
    Ok(fs_check::request_id(&parse(request)?))
}

/// The paths a successful request changed, as a JSON list.
#[wasm_bindgen(js_name = fsWritten)]
pub fn fs_written(request: &str) -> Result<String, JsError> {
    Ok(Value::from(fs_check::written_paths(&parse(request)?)).to_string())
}

/// A read's answer from the file's bytes: `{"text"}`, `{"data"}` or
/// `{"error"}`.
#[wasm_bindgen(js_name = fsRead)]
pub fn fs_read(as_: Option<String>, shown: &str, bytes: Vec<u8>, ordered: bool, side: Option<u32>) -> String {
    match fs_check::read_answer(bytes, as_.as_deref(), shown, ordered, side) {
        Ok(v) => v.to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

/// An `open-file`'s answer from the picked file's name and bytes: `{"name"}`
/// with what a read answers, or `{"error"}`.
#[wasm_bindgen(js_name = fsOpened)]
pub fn fs_opened(as_: Option<String>, name: &str, bytes: Vec<u8>, side: Option<u32>) -> String {
    match fs_check::opened_answer(name, bytes, as_.as_deref(), side) {
        Ok(v) => v.to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

/// A read of an engine file: `{"text"}`, `{"data"}` or `{"error"}`, from the
/// module's own copy (notices.yaml, packages.yaml) or from `text`, what the
/// page knows (web/perf.js: performance.json; web/report.js: log.txt, and
/// system.yaml as JSON, which gets the engine's version here).
#[wasm_bindgen(js_name = fsEngine)]
pub fn fs_engine(as_: Option<String>, shown: &str, text: Option<String>) -> String {
    let text = match text {
        Some(t) if shown == fs_check::SYSTEM_FILE => serde_json::from_str::<Value>(&t).ok().map(|mut v| {
            v["engine"] = gay_formats::version::VERSION.into();
            yaml_out::to_yaml(&v)
        }),
        t => t,
    };
    match fs_check::engine_answer(as_.as_deref(), shown, text.as_deref()) {
        Ok(v) => v.to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

/// The `pack://` addresses for a `complete` request (crates/gay-core/src/fs_check.rs
/// `pack_completions`): `plugins` is `[[name, plugin.yaml text or null,
/// [file ...]] ...]`, `texts` the game's sources.
#[wasm_bindgen(js_name = packCompletions)]
pub fn pack_completions(plugins: &str, texts: &str) -> Result<String, JsError> {
    let plugins: Vec<(String, Option<String>, Vec<String>)> = serde_json::from_value(parse(plugins)?).map_err(|e| JsError::new(&e.to_string()))?;
    let texts: Vec<String> = serde_json::from_value(parse(texts)?).map_err(|e| JsError::new(&e.to_string()))?;
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    Ok(Value::Array(fs_check::pack_completions(plugins, &texts)).to_string())
}

/// A list's answer from `[[name, dir, size] ...]`, by name.
#[wasm_bindgen(js_name = fsList)]
pub fn fs_list(entries: &str) -> Result<String, JsError> {
    let entries: Vec<(String, bool, u64)> = serde_json::from_str(entries).map_err(|e| JsError::new(&e.to_string()))?;
    Ok(fs_check::list_answer(entries).to_string())
}

/// The error text of a failed storage call.
#[wasm_bindgen(js_name = fsIoError)]
pub fn fs_io_error(what: &str, shown: &str, not_found: bool, message: &str) -> String {
    fs_check::io_error(what, shown, not_found, message)
}

/// What to look at for a watch's paths: `[{"path", "user", "parts",
/// "prefix"}]`, where a file directly in a watched folder is reported as
/// prefix + its name. Paths that don't check out have nothing to look at.
#[wasm_bindgen(js_name = fsTargets)]
pub fn fs_targets(paths: &str, has_user: bool) -> Result<String, JsError> {
    let paths: Vec<String> = serde_json::from_str(paths).map_err(|e| JsError::new(&e.to_string()))?;
    let rules = Rules { user: has_user, ..Rules::default() };
    let out: Vec<Value> = paths
        .iter()
        .filter_map(|p| {
            let t = fs_check::target(p, &rules).ok()?;
            Some(json!({ "path": p, "user": t.user, "parts": t.parts, "prefix": fs_check::stamp_key(p, "") }))
        })
        .collect();
    Ok(Value::from(out).to_string())
}

/// The `watch` requests in force, with each file's text as last seen (a
/// page can't ask for modification times everywhere). The page reads the
/// files (`paths`, then `fsTargets`), this decides what changed.
#[wasm_bindgen]
#[derive(Default)]
pub struct FsWatches(fs_check::Watches<String>);

fn stamps(json: &str) -> Result<Vec<Stamp<String>>, JsError> {
    serde_json::from_str(json).map_err(|e| JsError::new(&e.to_string()))
}

#[wasm_bindgen]
impl FsWatches {
    #[wasm_bindgen(constructor)]
    pub fn new() -> FsWatches {
        FsWatches::default()
    }

    #[wasm_bindgen(getter)]
    pub fn size(&self) -> usize {
        self.0.paths().len()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Start, replace or (no paths) stop a watch; `stamp` is {path: text}.
    pub fn set(&mut self, id: String, paths: &str, stamp: &str) -> Result<(), JsError> {
        let paths: Vec<String> = serde_json::from_str(paths).map_err(|e| JsError::new(&e.to_string()))?;
        let stamp: Stamp<String> = serde_json::from_str(stamp).map_err(|e| JsError::new(&e.to_string()))?;
        self.0.set(id, paths, stamp);
        Ok(())
    }

    /// Each watch's paths, as a JSON list of lists.
    pub fn paths(&self) -> String {
        Value::from(self.0.paths().into_iter().map(|p| p.to_vec()).collect::<Vec<_>>()).to_string()
    }

    /// The game wrote `wrote` (a JSON list); `fresh` is one stamp per watch.
    pub fn restamp(&mut self, fresh: &str, wrote: &str) -> Result<(), JsError> {
        let wrote: Vec<String> = serde_json::from_str(wrote).map_err(|e| JsError::new(&e.to_string()))?;
        self.0.restamp(stamps(fresh)?, &wrote);
        Ok(())
    }

    /// `{id: {"changed": [...]}}` as JSON when something changed, else
    /// undefined; `fresh` is one stamp per watch.
    pub fn poll(&mut self, fresh: &str) -> Result<Option<String>, JsError> {
        Ok(self.0.poll(stamps(fresh)?).map(|m| Value::Object(m).to_string()))
    }
}

/// The engine's YAML writer (crates/gay-formats/src/yaml_out.rs): the same bytes as the
/// desktop. Takes and gives text.
#[wasm_bindgen(js_name = yamlDump)]
pub fn yaml_dump(json: &str) -> Result<String, JsError> {
    Ok(yaml_out::to_yaml(&parse(json)?))
}

/// What a `write` request of `yaml` puts down over a file that has `old`
/// text: only what changed is written again (crates/gay-core/src/fs_check.rs `rewrite_over`);
/// undefined when the request's own text stands.
#[wasm_bindgen(js_name = fsRewrite)]
pub fn fs_rewrite(request: &str, old: &str) -> Result<Option<String>, JsError> {
    Ok(fs_check::rewrite_over(&parse(request)?, old))
}

/// The same for JSON (crates/gay-formats/src/yaml_out.rs's indented JSON).
#[wasm_bindgen(js_name = jsonDump)]
pub fn json_dump(json: &str) -> Result<String, JsError> {
    Ok(yaml_out::to_json(&parse(json)?))
}
