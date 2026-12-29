//! `gay lsp`: a Language Server Protocol server for YS games, over
//! stdin and stdout, so editors such as Neovim, Helix, Zed and VS Code get
//! the Code tool's analysis (gay_ys_host::code): problems as you type,
//! completion, signature help, hover and go to definition.
//!
//! A file's game is the nearest folder above it with a main.ys; the server
//! reads the game's other files from disk and lays the editor's open,
//! unsaved text over them. Definitions in the prelude point at a read-only
//! copy of it in the cache folder (`prelude-<hash>/prelude.ys`). A .ys file
//! outside any game is checked alone, as if it were a main.ys.
//!
//! A folder with an app.yaml is a gay-server app (docs/server.md): its
//! program (app.yaml `main`, main.ys by default) is checked against the
//! server prelude and the packages app.yaml requires, as `gay-server lint`
//! does (gay-server-core code.rs), and its definitions point at a copy of
//! that prelude (`server-prelude-<hash>/prelude.ys`).
//!
//! Positions: the analysis counts lines and columns from 1 in characters;
//! LSP counts from 0 in UTF-16 units. `to_lsp` and `from_lsp` convert.

use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use gay_ys_host::code;

const USAGE: &str = "usage: gay lsp [--stdio]

Runs a Language Server Protocol server for YS games on stdin and stdout.
Point your editor's LSP client at `gay lsp` for *.ys files (see docs/lsp.md).";

/// How many completions one request returns; the list is marked incomplete,
/// so the editor asks again as the name grows.
const COMPLETIONS: u64 = 100;

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    for a in args {
        match a.as_str() {
            "--stdio" => {}
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => bail!("lsp: unknown argument {other}\n{USAGE}"),
        }
    }
    let mut server = Server::new(prelude_copy("prelude", gay_core::game::PRELUDE));
    server.server_prelude = prelude_copy("server-prelude", gay_server_core::code::prelude());
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    loop {
        let msg = match read_message(&mut input)? {
            None => return Ok(()),
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                write_message(&mut out, &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e}}))?;
                continue;
            }
        };
        let mut replies = Vec::new();
        let exit = gay_core::ysc_backend::on_big_stack(|| server.handle(&msg, &mut replies));
        for r in &replies {
            write_message(&mut out, r)?;
        }
        if let Some(code) = exit {
            out.flush()?;
            std::process::exit(code);
        }
    }
}

/// Write a prelude (the game's, or gay-server's) to the cache folder (once
/// per prelude, in `<name>-<hash>/`) so editors can open it; None when there
/// is nowhere to write.
fn prelude_copy(name: &str, text: &str) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let base = gay_packages::cache::dir().filter(|_| !gay_packages::cache::disabled()).unwrap_or_else(std::env::temp_dir);
    let dir = base.join(format!("{name}-{:016x}", h.finish()));
    let file = dir.join(code::PRELUDE_FILE);
    if std::fs::read_to_string(&file).ok().as_deref() != Some(text) {
        std::fs::create_dir_all(&dir).ok()?;
        let _ = std::fs::remove_file(&file);
        std::fs::write(&file, text).ok()?;
        if let Ok(m) = std::fs::metadata(&file) {
            let mut p = m.permissions();
            p.set_readonly(true);
            let _ = std::fs::set_permissions(&file, p);
        }
    }
    Some(file)
}

// ---- messages: `Content-Length: N\r\n\r\n` and N bytes of JSON

/// The next message: None at the end of input, Some(Err) for a body that is
/// not JSON.
pub fn read_message(r: &mut impl BufRead) -> Result<Option<Result<Value, String>>> {
    Ok(gay_formats::load::load::<gay_formats::load::LspMessage>(r)?.0)
}

pub fn write_message(w: &mut impl Write, msg: &Value) -> Result<()> {
    let body = serde_json::to_string(msg)?;
    write!(w, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    w.flush()?;
    Ok(())
}

// ---- the server

/// Where a file is in a game.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    /// The game's folder; None for the prelude and for a file in no game.
    root: Option<PathBuf>,
    /// The file's path in the game ("main.ys", "src/a.ys", or "prelude.ys").
    rel: String,
    /// A gay-server app's program, or the server prelude.
    app: bool,
}

struct Doc {
    uri: String,
    text: String,
}

pub struct Server {
    /// Open files by path.
    docs: HashMap<PathBuf, Doc>,
    prelude: Option<PathBuf>,
    /// gay-server's prelude, as `prelude_copy` wrote it.
    pub server_prelude: Option<PathBuf>,
    shut_down: bool,
}

/// Does the text start with a `gay script` line (`#!...gay script`, or the
/// older `gay-engine script`)?
pub fn is_script(text: &str) -> bool {
    let first = text.trim_start_matches('\u{feff}').lines().next().unwrap_or("");
    first.starts_with("#!") && (first.contains("gay script") || first.contains("gay-engine script"))
}

impl Server {
    pub fn new(prelude: Option<PathBuf>) -> Server {
        Server { docs: HashMap::new(), prelude, server_prelude: None, shut_down: false }
    }

    /// Handle one message from the client, pushing what to send back to out.
    /// Some(code) when the server should exit with that code.
    pub fn handle(&mut self, msg: &Value, out: &mut Vec<Value>) -> Option<i32> {
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            return None; // a response to something we never ask
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let Some(id) = msg.get("id").cloned() else {
            return self.notification(method, &params, out);
        };
        let reply = if self.shut_down && method != "shutdown" {
            Err((-32600, "the server is shut down".to_string()))
        } else {
            self.request(method, &params)
        };
        out.push(match reply {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        });
        None
    }

    fn request(&mut self, method: &str, p: &Value) -> Result<Value, (i64, String)> {
        Ok(match method {
            "initialize" => json!({
                "capabilities": {
                    "textDocumentSync": {"openClose": true, "change": 1, "save": {"includeText": true}},
                    "completionProvider": {"triggerCharacters": ["/"]},
                    "signatureHelpProvider": {"triggerCharacters": ["(", " "], "retriggerCharacters": [")"]},
                    "definitionProvider": true,
                    "referencesProvider": true,
                    "hoverProvider": true,
                    "documentFormattingProvider": true,
                    "codeActionProvider": {"codeActionKinds": ["quickfix"]},
                },
                "serverInfo": {"name": "gay-engine", "version": gay_formats::version::VERSION},
            }),
            "shutdown" => {
                self.shut_down = true;
                Value::Null
            }
            "textDocument/completion" => self.completion(p).unwrap_or(Value::Null),
            "textDocument/definition" => self.definition(p).unwrap_or(Value::Null),
            "textDocument/references" => self.references(p).unwrap_or(Value::Null),
            "textDocument/hover" => self.hover(p).unwrap_or(Value::Null),
            "textDocument/signatureHelp" => self.signature_help(p).unwrap_or(Value::Null),
            "textDocument/formatting" => self.formatting(p)?,
            "textDocument/codeAction" => code_actions(p),
            other => return Err((-32601, format!("unknown method {other}"))),
        })
    }

    fn notification(&mut self, method: &str, p: &Value, out: &mut Vec<Value>) -> Option<i32> {
        let uri = p.pointer("/textDocument/uri").and_then(Value::as_str);
        match method {
            "exit" => return Some(if self.shut_down { 0 } else { 1 }),
            "textDocument/didOpen" => {
                let (Some(uri), Some(text)) = (uri, p.pointer("/textDocument/text").and_then(Value::as_str)) else {
                    return None;
                };
                self.docs.insert(uri_to_path(uri), Doc { uri: uri.to_string(), text: text.to_string() });
                self.publish(uri, out);
            }
            "textDocument/didChange" => {
                let uri = uri?;
                // Full sync: the last change holds the whole text.
                if let Some(text) = p.get("contentChanges").and_then(Value::as_array).and_then(|c| c.last()).and_then(|c| c.get("text")).and_then(Value::as_str)
                    && let Some(d) = self.docs.get_mut(&uri_to_path(uri))
                {
                    d.text = text.to_string();
                }
                self.publish(uri, out);
            }
            "textDocument/didSave" => {
                let uri = uri?;
                if let Some(text) = p.get("text").and_then(Value::as_str)
                    && let Some(d) = self.docs.get_mut(&uri_to_path(uri))
                {
                    d.text = text.to_string();
                }
                self.publish(uri, out);
            }
            "textDocument/didClose" => {
                let uri = uri?;
                let path = uri_to_path(uri);
                let place = self.place(&path);
                self.docs.remove(&path);
                out.push(diagnostics(uri, Vec::new()));
                // The other open files of its game see its saved text again.
                if let Some(other) = self.docs.iter().find(|(p, _)| self.place(p).root == place.root && place.root.is_some()).map(|(_, d)| d.uri.clone()) {
                    self.publish(&other, out);
                }
            }
            _ => {}
        }
        None
    }

    // ---- files

    fn place(&self, path: &Path) -> Place {
        if self.prelude.as_deref() == Some(path) {
            return Place { root: None, rel: code::PRELUDE_FILE.to_string(), app: false };
        }
        if self.server_prelude.as_deref() == Some(path) {
            return Place { root: None, rel: code::PRELUDE_FILE.to_string(), app: true };
        }
        for dir in path.ancestors().skip(1) {
            // A server app's folder: its program is the app's; any other
            // .ys there is in no game (an app loads only its program).
            if let Some(config) = crate::editor_fs::server_app(dir) {
                if let Ok(rel) = path.strip_prefix(dir) {
                    let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                    if rel == config.main {
                        return Place { root: Some(dir.to_path_buf()), rel, app: true };
                    }
                }
                break;
            }
            if dir.join("main.ys").is_file()
                && let Ok(rel) = path.strip_prefix(dir)
            {
                let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                if code::load_order(std::slice::from_ref(&rel)).len() == 1 {
                    return Place { root: Some(dir.to_path_buf()), rel, app: false };
                }
            }
        }
        Place { root: None, rel: "main.ys".to_string(), app: false }
    }

    /// The file a place's `rel` names, seen from the file at path.
    fn path_of(&self, from: &Path, place: &Place, rel: &str) -> Option<PathBuf> {
        if rel == code::PRELUDE_FILE {
            return if place.app { self.server_prelude.clone() } else { self.prelude.clone() };
        }
        match &place.root {
            Some(root) => Some(root.join(rel)),
            None if place.rel == code::PRELUDE_FILE => None,
            None => Some(from.to_path_buf()),
        }
    }

    /// A file's text: open in the editor, else on disk (the prelude from
    /// the engine).
    fn text_of(&self, path: &Path) -> Option<String> {
        if let Some(d) = self.docs.get(path) {
            return Some(d.text.clone());
        }
        if self.prelude.as_deref() == Some(path) {
            return Some(gay_core::game::PRELUDE.to_string());
        }
        if self.server_prelude.as_deref() == Some(path) {
            return Some(gay_server_core::code::prelude().to_string());
        }
        std::fs::read_to_string(path).ok()
    }

    /// Ask the analysis about the game (or server app) the file at path is in.
    fn ask(&self, path: &Path, mut req: Value) -> Result<Value, String> {
        // A script (`#!/usr/bin/env -S gay script`): the file alone,
        // with the server and script preludes (docs/scripts.md).
        if let Some(text) = self.text_of(path).filter(|t| is_script(t)) {
            // Named as its place names it (main.ys, when it is in no game).
            let name = self.place(path).rel;
            if let Some(dir) = path.parent() {
                req = gay_core::files::with_lint_config(&req, dir);
            }
            req["files"] = json!({name.clone(): text});
            return gay_server_core::code::script_answer(&req, &name, Some(&text), &crate::script::required(&path.to_string_lossy(), &text).unwrap_or_default());
        }
        let place = self.place(path);
        if place.app {
            let config = place.root.as_deref().and_then(crate::editor_fs::server_app).unwrap_or_default();
            let main = place.root.as_ref().and_then(|r| std::fs::read_to_string(r.join(&config.main)).ok());
            if let Some(root) = &place.root {
                if let Some(d) = self.docs.get(path) {
                    req["files"] = json!({place.rel.clone(): d.text});
                }
                req = gay_core::files::with_lint_config(&req, root);
            }
            let own = place.root.as_ref().map(|r| gay_server_core::plugins::manifests(r, &config.requires)).unwrap_or_default();
            return gay_server_core::code::answer(&req, &config, main.as_deref(), &own);
        }
        let mut disk = Vec::new();
        let mut files = serde_json::Map::new();
        match &place.root {
            Some(root) => {
                for rel in gay_core::files::code_paths(root) {
                    if let Ok(t) = std::fs::read_to_string(root.join(&rel)) {
                        disk.push((rel, t));
                    }
                }
                gay_core::game::add_builtin_texts(root, &mut disk);
                for (p, d) in &self.docs {
                    if let Ok(rel) = p.strip_prefix(root) {
                        let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                        files.insert(rel, json!(d.text));
                    }
                }
            }
            None if place.rel == code::PRELUDE_FILE => {}
            None => {
                files.insert(place.rel.clone(), json!(self.text_of(path).unwrap_or_default()));
            }
        }
        req["files"] = Value::Object(files);
        if let Some(root) = &place.root {
            req = gay_core::files::with_lint_config(&req, root);
            req = gay_core::files::with_addresses(&req, root, &disk);
        }
        code::answer(&req, &disk, gay_core::game::PRELUDE).map_err(|e| e.to_string())
    }

    // ---- problems

    /// Send the problems of every open file in the game uri is in.
    fn publish(&self, uri: &str, out: &mut Vec<Value>) {
        let path = uri_to_path(uri);
        let place = self.place(&path);
        if place.rel == code::PRELUDE_FILE {
            out.push(diagnostics(uri, Vec::new()));
            return;
        }
        // The open files of this game (just this one when it is in none).
        let open: Vec<(&PathBuf, &Doc, String)> = match &place.root {
            Some(root) => self.docs.iter().filter_map(|(p, d)| {
                let pl = self.place(p);
                (pl.root.as_ref() == Some(root)).then_some((p, d, pl.rel))
            }).collect(),
            None => self.docs.get_key_value(&path).map(|(p, d)| (p, d, place.rel.clone())).into_iter().collect(),
        };
        let only: Vec<&str> = open.iter().map(|(_, _, r)| r.as_str()).collect();
        let problems = self.ask(&path, json!({"op": "lint", "only": only}))
            .ok()
            .and_then(|a| a.get("problems").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        for (_, d, rel) in &open {
            let ds = problems.iter().filter(|p| p.get("file").and_then(Value::as_str) == Some(rel)).map(|p| diagnostic(&d.text, p)).collect();
            out.push(diagnostics(&d.uri, ds));
        }
    }

    // ---- requests at a position

    /// The file, its text, and the position as (0-based line, char index).
    fn at(&self, p: &Value) -> Option<(PathBuf, String, usize, usize)> {
        let path = uri_to_path(p.pointer("/textDocument/uri")?.as_str()?);
        let text = self.text_of(&path)?;
        let line = p.pointer("/position/line")?.as_u64()? as usize;
        let ch = p.pointer("/position/character")?.as_u64()? as u32;
        let col = from_lsp(line_of(&text, line), ch);
        Some((path, text, line, col))
    }

    fn completion(&self, p: &Value) -> Option<Value> {
        let (path, text, line, col) = self.at(p)?;
        let l = line_of(&text, line);
        let chars: Vec<char> = l.chars().collect();
        let start = address_start(&chars, col).unwrap_or_else(|| word_start(&chars, col));
        let prefix: String = chars[start..col].iter().collect();
        let place = self.place(&path);
        let a = self.ask(&path, json!({"op": "complete", "prefix": prefix, "file": place.rel, "line": line + 1, "limit": COMPLETIONS})).ok()?;
        let range = json!({"start": {"line": line, "character": to_lsp(l, start)}, "end": {"line": line, "character": to_lsp(l, col)}});
        let items: Vec<Value> = a.get("items")?.as_array()?.iter().enumerate().map(|(i, it)| {
            let s = |k: &str| it.get(k).and_then(Value::as_str).unwrap_or("");
            let name = s("name");
            let mut item = json!({
                "label": name,
                "kind": completion_kind(s("kind")),
                "detail": s("sig"),
                "sortText": format!("{i:04}"),
                "filterText": name,
                "textEdit": {"range": range, "newText": name},
            });
            if !s("doc").is_empty() {
                item["documentation"] = json!({"kind": "markdown", "value": s("doc")});
            }
            item
        }).collect();
        Some(json!({"isIncomplete": true, "items": items}))
    }

    /// The definition of the name at the position: (name, its range on the
    /// line, the analysis's answer).
    fn def_at(&self, p: &Value) -> Option<(PathBuf, usize, (usize, usize), Value)> {
        let (path, text, line, col) = self.at(p)?;
        let chars: Vec<char> = line_of(&text, line).chars().collect();
        let (s, e) = word_around(&chars, col)?;
        let name: String = chars[s..e].iter().collect();
        let place = self.place(&path);
        let d = self.ask(&path, json!({"op": "def-of", "name": name, "file": place.rel, "line": line + 1})).ok()?;
        Some((path, line, (s, e), d))
    }

    fn definition(&self, p: &Value) -> Option<Value> {
        let (path, _, _, d) = self.def_at(p)?;
        let file = d.get("file")?.as_str()?;
        let target = self.path_of(&path, &self.place(&path), file)?;
        let text = self.text_of(&target)?;
        let line = d.get("line")?.as_u64()?.saturating_sub(1) as usize;
        let col = d.get("col").and_then(Value::as_u64).unwrap_or(1).saturating_sub(1) as usize;
        let name_len = d.get("name").and_then(Value::as_str).map_or(0, |n| n.chars().count());
        let l = line_of(&text, line);
        Some(json!({
            "uri": path_to_uri(&target),
            "range": {"start": {"line": line, "character": to_lsp(l, col)}, "end": {"line": line, "character": to_lsp(l, col + name_len)}},
        }))
    }

    fn references(&self, p: &Value) -> Option<Value> {
        let (path, text, line, col) = self.at(p)?;
        let chars: Vec<char> = line_of(&text, line).chars().collect();
        let (s, e) = word_around(&chars, col)?;
        let name: String = chars[s..e].iter().collect();
        let place = self.place(&path);
        let decl = p.pointer("/context/includeDeclaration").and_then(Value::as_bool).unwrap_or(true);
        let a = self.ask(&path, json!({"op": "refs", "name": name, "file": place.rel, "line": line + 1, "col": s + 1, "decl": decl})).ok()?;
        let mut texts: HashMap<PathBuf, String> = HashMap::new();
        let locs: Vec<Value> = a.get("refs")?.as_array()?.iter().filter_map(|r| {
            let target = self.path_of(&path, &place, r.get("file")?.as_str()?)?;
            if !texts.contains_key(&target) {
                texts.insert(target.clone(), self.text_of(&target)?);
            }
            let l = r.get("line")?.as_u64()?.saturating_sub(1) as usize;
            let c = r.get("col")?.as_u64()?.saturating_sub(1) as usize;
            let e = r.get("end")?.as_u64()? as usize;
            let lt = line_of(&texts[&target], l);
            Some(json!({
                "uri": path_to_uri(&target),
                "range": {"start": {"line": l, "character": to_lsp(lt, c)}, "end": {"line": l, "character": to_lsp(lt, e)}},
            }))
        }).collect();
        Some(Value::Array(locs))
    }

    /// `gay fmt` on the document: one edit over the whole text, none
    /// when it is formatted already (or is the read-only prelude). A text
    /// that can't be formatted safely is a failed request with the reason.
    fn formatting(&self, p: &Value) -> Result<Value, (i64, String)> {
        let Some(path) = p.pointer("/textDocument/uri").and_then(Value::as_str).map(uri_to_path) else { return Ok(Value::Null) };
        if self.prelude.as_deref() == Some(path.as_path()) || self.server_prelude.as_deref() == Some(path.as_path()) {
            return Ok(json!([]));
        }
        let Some(text) = self.text_of(&path) else { return Ok(Value::Null) };
        let out = gay_ys_host::format::format(&text).map_err(|e| (-32803, format!("not formatted: {e}")))?;
        if out == text {
            return Ok(json!([]));
        }
        let last = text.split('\n').count() - 1;
        let end = json!({"line": last, "character": to_lsp(line_of(&text, last), usize::MAX)});
        Ok(json!([{"range": {"start": {"line": 0, "character": 0}, "end": end}, "newText": out}]))
    }

    fn hover(&self, p: &Value) -> Option<Value> {
        let (path, line, (s, e), d) = self.def_at(p)?;
        let g = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("");
        let mut md = format!("```ys\n{}\n```", g("sig"));
        let doc = g("doc");
        if !doc.is_empty() {
            md.push_str("\n\n");
            md.push_str(doc);
        }
        let from = match (g("kind"), g("file")) {
            ("core", _) => "clojure.core".to_string(),
            ("local", _) => "local".to_string(),
            (k, f) => format!("{k} in `{f}`"),
        };
        md.push_str(&format!("\n\n*{from}*"));
        let text = self.text_of(&path)?;
        let l = line_of(&text, line);
        Some(json!({
            "contents": {"kind": "markdown", "value": md},
            "range": {"start": {"line": line, "character": to_lsp(l, s)}, "end": {"line": line, "character": to_lsp(l, e)}},
        }))
    }

    fn signature_help(&self, p: &Value) -> Option<Value> {
        let (path, text, line, col) = self.at(p)?;
        let chars: Vec<char> = line_of(&text, line).chars().collect();
        let (name, active) = call_at(&chars[..col])?;
        let place = self.place(&path);
        let d = self.ask(&path, json!({"op": "def-of", "name": name, "file": place.rel, "line": line + 1})).ok()?;
        let sig = d.get("sig")?.as_str()?;
        if !sig.contains('(') {
            return None;
        }
        let doc = d.get("doc").and_then(Value::as_str).unwrap_or("");
        let sigs: Vec<(Value, usize, Option<usize>)> = sig.split(" | ").map(|label| {
            let params = params_of(label);
            // Where `&` is: arguments from there on fill the rest parameter after it.
            let amp = params.iter().position(|(_, _, n)| n == "&");
            let shown: Vec<Value> = params.iter().map(|(s, e, _)| json!({"label": [s, e]})).collect();
            let mut si = json!({"label": label, "parameters": shown});
            if !doc.is_empty() {
                si["documentation"] = json!({"kind": "markdown", "value": doc});
            }
            (si, params.len(), amp)
        }).collect();
        // The first one that takes this many arguments.
        let pick = sigs.iter().position(|(_, n, amp)| active < *n || amp.is_some()).unwrap_or(sigs.len() - 1);
        let param = match sigs[pick].2 {
            Some(amp) if active >= amp => (amp + 1).min(sigs[pick].1 - 1), // the rest parameter
            _ => active,
        };
        Some(json!({
            "signatures": sigs.iter().map(|(s, _, _)| s.clone()).collect::<Vec<_>>(),
            "activeSignature": pick,
            "activeParameter": param,
        }))
    }
}

fn diagnostics(uri: &str, ds: Vec<Value>) -> Value {
    json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "diagnostics": ds}})
}

/// One analysis problem ({line col end severity kind rule msg}, 1-based, end
/// inclusive) as an LSP diagnostic in text.
fn diagnostic(text: &str, p: &Value) -> Value {
    let n = |k: &str| p.get(k).and_then(Value::as_u64).unwrap_or(1) as usize;
    let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
    let line = n("line").saturating_sub(1);
    let l = line_of(text, line);
    let col = n("col").saturating_sub(1);
    let end = n("end").max(col + 1);
    let mut d = json!({
        "range": {"start": {"line": line, "character": to_lsp(l, col)}, "end": {"line": line, "character": to_lsp(l, end)}},
        "severity": match s("severity") { "error" => 1, "info" => 3, _ => 2 },
        "code": if s("rule").is_empty() { s("kind") } else { s("rule") },
        "source": "gay-engine",
        "message": s("msg"),
    });
    if s("kind") == "unused" {
        d["tags"] = json!([1]); // Unnecessary: editors fade it
    }
    // A fix the lint offers (style.rs): kept on the diagnostic as an edit, so
    // a code action can hand it back without asking again.
    let f = &p["fix"];
    if let (Some(fl), Some(fc), Some(fe), Some(t)) = (f["line"].as_u64(), f["col"].as_u64(), f["end"].as_u64(), f["text"].as_str()) {
        let fl = (fl as usize).saturating_sub(1);
        let lt = line_of(text, fl);
        let range = json!({"start": {"line": fl, "character": to_lsp(lt, (fc as usize).saturating_sub(1))}, "end": {"line": fl, "character": to_lsp(lt, (fe as usize).saturating_sub(1))}});
        d["data"] = json!({"fix": {"range": range, "newText": t}});
    }
    d
}

/// `textDocument/codeAction`: a quick fix for each diagnostic in the
/// request that carries one (see [`diagnostic`]).
fn code_actions(p: &Value) -> Value {
    let Some(uri) = p.pointer("/textDocument/uri").and_then(Value::as_str) else { return json!([]) };
    let ds = p.pointer("/context/diagnostics").and_then(Value::as_array).cloned().unwrap_or_default();
    let actions: Vec<Value> = ds
        .iter()
        .filter_map(|d| {
            let edit = d.pointer("/data/fix")?.clone();
            let code = d.get("code").and_then(Value::as_str).unwrap_or("lint");
            Some(json!({
                "title": format!("Fix: {} ({code})", edit["newText"].as_str().unwrap_or("")),
                "kind": "quickfix",
                "diagnostics": [d],
                "isPreferred": true,
                "edit": {"changes": {uri: [edit]}},
            }))
        })
        .collect();
    Value::Array(actions)
}

fn completion_kind(kind: &str) -> u32 {
    match kind {
        "local" => 6,  // Variable
        "def" => 21,   // Constant
        "macro" => 14, // Keyword
        "address" => 17, // File
        _ => 3,        // Function
    }
}

// ---- text

/// Line n (0-based) of text, without its line break.
fn line_of(text: &str, n: usize) -> &str {
    text.split('\n').nth(n).map_or("", |l| l.strip_suffix('\r').unwrap_or(l))
}

/// The UTF-16 offset of char index col in line.
fn to_lsp(line: &str, col: usize) -> usize {
    line.chars().take(col).map(char::len_utf16).sum()
}

/// The char index of UTF-16 offset u in line (past the end: the end).
fn from_lsp(line: &str, u: u32) -> usize {
    let mut at = 0;
    for (i, c) in line.chars().enumerate() {
        if at >= u as usize {
            return i;
        }
        at += c.len_utf16();
    }
    line.chars().count()
}

/// The characters of a YS name, as the Code tool counts them.
fn name_char(c: char) -> bool {
    c.is_alphanumeric() || "_?!*+<>'$%&-/".contains(c)
}

/// Where a package address the cursor is in or just after starts
/// (`"pack://ui/b|"`), so completion offers addresses.
fn address_start(chars: &[char], col: usize) -> Option<usize> {
    let mut s = col.min(chars.len());
    while s > 0 && (name_char(chars[s - 1]) || ":.".contains(chars[s - 1])) {
        s -= 1;
    }
    let run: String = chars[s..col.min(chars.len())].iter().collect();
    let i = run.rfind("pack:")?;
    // `unpack:` is a name, not an address.
    if run[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || "_-".contains(c)) {
        return None;
    }
    Some(s + run[..i].chars().count())
}

fn word_start(chars: &[char], col: usize) -> usize {
    let mut s = col.min(chars.len());
    while s > 0 && name_char(chars[s - 1]) {
        s -= 1;
    }
    s
}

/// The name the cursor is on or just after: its start and end.
fn word_around(chars: &[char], col: usize) -> Option<(usize, usize)> {
    let s = word_start(chars, col);
    let mut e = col.min(chars.len());
    while e < chars.len() && name_char(chars[e]) {
        e += 1;
    }
    (s < e).then_some((s, e))
}

/// The call the end of before is in, as `name(`: its name and which
/// argument (0-based) the cursor is on. Strings and a `#` comment don't
/// count.
fn call_at(before: &[char]) -> Option<(String, usize)> {
    // Blank out strings so their brackets don't count.
    let mut code: Vec<char> = Vec::with_capacity(before.len());
    let mut in_str = false;
    let mut esc = false;
    for (i, &c) in before.iter().enumerate() {
        if in_str {
            code.push(if c == '"' && !esc { in_str = false; '"' } else { 'x' });
            esc = c == '\\' && !esc;
        } else if c == '"' {
            in_str = true;
            code.push(c);
        } else if c == '#' && (i == 0 || before[i - 1].is_whitespace()) {
            return None; // in a comment
        } else {
            code.push(c);
        }
    }
    let mut depth = 0;
    let open = (0..code.len()).rev().find(|&i| match code[i] {
        ')' | ']' | '}' => {
            depth += 1;
            false
        }
        '(' if depth == 0 => true,
        '(' | '[' | '{' => {
            depth = (depth - 1).max(0);
            false
        }
        _ => false,
    })?;
    let s = word_start(&code, open);
    if s == open {
        return None;
    }
    let name: String = code[s..open].iter().collect();
    // Count the arguments typed so far: space-separated at this depth.
    let (mut n, mut in_arg, mut d) = (0, false, 0);
    for &c in &code[open + 1..] {
        if d == 0 && (c.is_whitespace() || c == ',') {
            in_arg = false;
            continue;
        }
        if d == 0 && !in_arg {
            n += 1;
            in_arg = true;
        }
        match c {
            '(' | '[' | '{' => d += 1,
            ')' | ']' | '}' => d -= 1,
            _ => {}
        }
    }
    Some((name, if in_arg { n - 1 } else { n }))
}

/// The parameters in a signature label like `clamp(x lo hi)`: their UTF-16
/// start and end in the label, and their text.
fn params_of(label: &str) -> Vec<(usize, usize, String)> {
    let Some(open) = label.find('(') else { return Vec::new() };
    let mut out = Vec::new();
    let mut cur: Option<(usize, String)> = None;
    let mut u = label[..open + 1].encode_utf16().count();
    for c in label[open + 1..].chars() {
        if c.is_whitespace() || c == ')' {
            if let Some((s, t)) = cur.take() {
                out.push((s, u, t));
            }
        } else {
            cur.get_or_insert_with(|| (u, String::new())).1.push(c);
        }
        u += c.len_utf16();
        if c == ')' {
            break;
        }
    }
    out
}

// ---- URIs

pub fn uri_to_path(uri: &str) -> PathBuf {
    let rest = uri.strip_prefix("file://").unwrap_or(uri);
    // file://host/path: only the local host is ours.
    let rest = if rest.starts_with('/') { rest } else { rest.find('/').map_or(rest, |i| &rest[i..]) };
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&rest[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let s = String::from_utf8_lossy(&out).into_owned();
    // file:///C:/x on Windows.
    let s = if cfg!(windows) && s.len() > 2 && s.as_bytes()[2] == b':' { s[1..].to_string() } else { s };
    PathBuf::from(s)
}

pub fn path_to_uri(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let s = if s.starts_with('/') { s } else { format!("/{s}") };
    let mut out = String::from("file://");
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) || (b == b':' && cfg!(windows)) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = gay_test_tmp::dir().join(format!("gay-engine-lsp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        d
    }

    /// Run messages through a server, on a big stack as `run` does.
    fn send(s: &mut Server, msgs: &[Value]) -> Vec<Value> {
        let mut out = Vec::new();
        for m in msgs {
            gay_core::ysc_backend::on_big_stack(|| s.handle(m, &mut out));
        }
        out
    }

    fn open(uri: &str, text: &str) -> Value {
        json!({"jsonrpc": "2.0", "method": "textDocument/didOpen", "params": {"textDocument": {"uri": uri, "languageId": "ys", "version": 1, "text": text}}})
    }

    fn at(id: u32, method: &str, uri: &str, line: u32, ch: u32) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": {"textDocument": {"uri": uri}, "position": {"line": line, "character": ch}}})
    }

    fn result(out: &[Value], id: u32) -> Value {
        out.iter().find(|m| m["id"] == id).map(|m| m["result"].clone()).unwrap_or(Value::Null)
    }

    #[test]
    fn frames_messages() {
        let mut buf = Vec::new();
        write_message(&mut buf, &json!({"a": "é"})).unwrap();
        write_message(&mut buf, &json!([1])).unwrap();
        let mut r = std::io::BufReader::new(&buf[..]);
        assert_eq!(read_message(&mut r).unwrap().unwrap().unwrap(), json!({"a": "é"}));
        assert_eq!(read_message(&mut r).unwrap().unwrap().unwrap(), json!([1]));
        assert!(read_message(&mut r).unwrap().is_none());
        let mut bad = std::io::BufReader::new(&b"Content-Length: 3\r\nContent-Type: x\r\n\r\n{x}"[..]);
        assert!(read_message(&mut bad).unwrap().unwrap().is_err());
    }

    #[test]
    fn a_fixable_problem_has_a_quick_fix() {
        let text = "defn view(s): vec(map(inc s))\n";
        let p = json!({"file": "main.ys", "line": 1, "col": 15, "end": 15, "severity": "warning", "kind": "style", "rule": "vec-of-map", "msg": "m",
                       "fix": {"line": 1, "col": 15, "end": 30, "text": "mapv(inc s)"}});
        let d = diagnostic(text, &p);
        assert_eq!(d["data"]["fix"]["range"], json!({"start": {"line": 0, "character": 14}, "end": {"line": 0, "character": 29}}));
        let a = code_actions(&json!({"textDocument": {"uri": "file:///g/main.ys"}, "context": {"diagnostics": [d, diagnostic(text, &json!({"line": 1, "msg": "x"}))]}}));
        let a = a.as_array().unwrap();
        assert_eq!(a.len(), 1, "{a:?}");
        assert_eq!(a[0]["kind"], "quickfix");
        assert_eq!(a[0]["edit"]["changes"]["file:///g/main.ys"][0]["newText"], "mapv(inc s)");
    }

    #[test]
    fn converts_positions_and_uris() {
        let l = "a😀b";
        assert_eq!((to_lsp(l, 1), to_lsp(l, 2), to_lsp(l, 3)), (1, 3, 4));
        assert_eq!((from_lsp(l, 1), from_lsp(l, 3), from_lsp(l, 9)), (1, 2, 3));
        let p = PathBuf::from("/tmp/my game/main.ys");
        assert_eq!(path_to_uri(&p), "file:///tmp/my%20game/main.ys");
        assert_eq!(uri_to_path(&path_to_uri(&p)), p);
    }

    #[test]
    fn finds_calls_and_arguments() {
        let c = |s: &str| call_at(&s.chars().collect::<Vec<_>>());
        assert_eq!(c("  n =: clamp("), Some(("clamp".into(), 0)));
        assert_eq!(c("  n =: clamp(s.n "), Some(("clamp".into(), 1)));
        assert_eq!(c("  n =: clamp(abs(x) 0"), Some(("clamp".into(), 1)));
        assert_eq!(c("  n =: clamp(\"(\" "), Some(("clamp".into(), 1)));
        assert_eq!(c("  n =: 3"), None);
        assert_eq!(c("  # clamp("), None);
        assert_eq!(params_of("clamp(x lo hi)"), vec![(6, 7, "x".into()), (8, 10, "lo".into()), (11, 13, "hi".into())]);
    }

    /// A folder with an app.yaml is a gay-server app: its program sees the
    /// server prelude and required packages, not the game's, and goes to
    /// definitions in a copy of the server prelude.
    #[test]
    fn answers_an_editor_about_a_server_app() {
        let d = tmp("app");
        std::fs::write(d.join("app.yaml"), "main: app.ys\nrequires: [html]\n").unwrap();
        let text = "!ys-0\ndefn home(req): redirect(\"/\")\ndefn page(req): html(html/string([\"p\" \"hi\"]))\ndefn bad(req): draw-rect(0 0 1 1)\nroutes =:: [[GET, /, home]]\n";
        std::fs::write(d.join("app.ys"), text).unwrap();
        let sp = d.join("cache/server-prelude.ys");
        std::fs::create_dir_all(sp.parent().unwrap()).unwrap();
        std::fs::write(&sp, gay_server_core::code::prelude()).unwrap();
        let mut s = Server::new(None);
        s.server_prelude = Some(sp.clone());
        let app = path_to_uri(&d.join("app.ys"));
        let out = send(&mut s, &[open(&app, text), at(2, "textDocument/definition", &app, 1, 18), at(3, "textDocument/completion", &app, 1, 21)]);
        let diags = out.iter().find(|m| m["method"] == "textDocument/publishDiagnostics").unwrap();
        let ds = diags["params"]["diagnostics"].as_array().unwrap();
        assert_eq!(ds.iter().map(|d| (d["code"].as_str().unwrap(), d["range"]["start"]["line"].as_u64().unwrap())).collect::<Vec<_>>(), vec![("unknown-name", 3)], "{ds:?}");
        let def = result(&out, 2);
        assert_eq!(def["uri"], path_to_uri(&sp), "{def}");
        let line = def["range"]["start"]["line"].as_u64().unwrap() as usize;
        assert!(line_of(gay_server_core::code::prelude(), line).contains("redirect"), "{def}");
        assert!(result(&out, 3).to_string().contains("\"redirect\""));
        // Another .ys in the app folder belongs to no game or app.
        assert_eq!(s.place(&d.join("other.ys")), Place { root: None, rel: "main.ys".into(), app: false });
    }

    #[test]
    fn checks_a_script_with_the_script_prelude() {
        let d = tmp("script");
        let text = "#!/usr/bin/env -S gay script\n!ys-0\ndefn main(p):\n  asks:\n    t =: ask(read-file(p))\n    say: yaml/dump(t) ARGV\n    warn: draw-rect(1)\n";
        std::fs::write(d.join("tool.ys"), text).unwrap();
        let mut s = Server::new(None);
        let uri = path_to_uri(&d.join("tool.ys"));
        let out = send(&mut s, &[open(&uri, text)]);
        let diags = out.iter().find(|m| m["method"] == "textDocument/publishDiagnostics").unwrap();
        let ds = diags["params"]["diagnostics"].as_array().unwrap();
        // Only the game prelude's draw-rect is unknown (inside the asks block too), and main could be `defasks`.
        assert_eq!(ds.iter().map(|d| (d["code"].as_str().unwrap(), d["range"]["start"]["line"].as_u64().unwrap())).collect::<Vec<_>>(), vec![("defn-of-asks", 2), ("unknown-name", 6)], "{ds:?}");
    }

    #[test]
    fn a_script_knows_the_files_it_requires() {
        let d = tmp("script-files");
        std::fs::write(d.join("lib.ys"), "!ys-0\nrequires =:: [html]\n# Doubles x.\ndefn twice(x): x * 2\n").unwrap();
        let text = "#!/usr/bin/env -S gay script\n!ys-0\nrequires =:: [./lib.ys]\ndefn main():\n  say: twice(2) html/escape('<')\n  say: thrice(2)\n";
        std::fs::write(d.join("tool.ys"), text).unwrap();
        let mut s = Server::new(None);
        let out = send(&mut s, &[open(&path_to_uri(&d.join("tool.ys")), text)]);
        let diags = out.iter().find(|m| m["method"] == "textDocument/publishDiagnostics").unwrap();
        let ds = diags["params"]["diagnostics"].as_array().unwrap();
        assert_eq!(ds.iter().map(|d| (d["code"].as_str().unwrap(), d["range"]["start"]["line"].as_u64().unwrap())).collect::<Vec<_>>(), vec![("unknown-name", 5)], "{ds:?}");
    }

    #[test]
    fn answers_an_editor_about_a_game() {
        let d = tmp("game");
        std::fs::write(d.join("main.ys"), "!ys-0\ndefn init(env): helper(1)\n").unwrap();
        std::fs::write(d.join("src/10-a.ys"), "!ys-0\n# Doubles x.\ndefn helper(x): x * 2\n").unwrap();
        let prelude = d.join("cache/prelude.ys");
        std::fs::create_dir_all(prelude.parent().unwrap()).unwrap();
        std::fs::write(&prelude, gay_core::game::PRELUDE).unwrap();
        let mut s = Server::new(Some(prelude.clone()));
        let main = path_to_uri(&d.join("main.ys"));
        let edited = "!ys-0\ndefn init(env):\n  x =: helper(1 2)\n  =>: clamp(x 2 3)\n";
        let out = send(&mut s, &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}),
            open(&main, edited),
            at(2, "textDocument/completion", &main, 2, 10),
            at(3, "textDocument/definition", &main, 2, 9),
            at(4, "textDocument/hover", &main, 2, 9),
            at(5, "textDocument/signatureHelp", &main, 3, 14),
            at(6, "textDocument/definition", &main, 3, 9),
            at(7, "textDocument/definition", &main, 2, 1),
            json!({"jsonrpc": "2.0", "id": 8, "method": "nope"}),
        ]);
        assert_eq!(result(&out, 1)["capabilities"]["definitionProvider"], true);
        let diags = out.iter().find(|m| m["method"] == "textDocument/publishDiagnostics").unwrap();
        assert_eq!(diags["params"]["uri"], main);
        let arity = diags["params"]["diagnostics"].as_array().unwrap().iter().find(|d| d["code"] == "wrong-arity").unwrap_or_else(|| panic!("{diags}"));
        assert_eq!(arity["range"]["start"], json!({"line": 2, "character": 7}), "{arity}");
        let items = result(&out, 2)["items"].as_array().unwrap().clone();
        assert_eq!(items[0]["label"], "helper", "{items:?}");
        assert_eq!(items[0]["textEdit"]["range"]["start"]["character"], 7);
        let def = result(&out, 3);
        assert_eq!(def["uri"], path_to_uri(&d.join("src/10-a.ys")));
        assert_eq!(def["range"]["start"], json!({"line": 2, "character": 5}));
        let hover = result(&out, 4)["contents"]["value"].as_str().unwrap().to_string();
        assert!(hover.contains("helper(x)") && hover.contains("Doubles x."), "{hover}");
        let sig = result(&out, 5);
        assert_eq!(sig["signatures"][0]["label"], "clamp(x lo hi)", "{sig}");
        assert_eq!(sig["activeParameter"], 1);
        let pre = result(&out, 6);
        assert_eq!(pre["uri"], path_to_uri(&prelude), "{pre}");
        assert_eq!(result(&out, 7), Value::Null, "nothing under the cursor");
        assert_eq!(out.iter().find(|m| m["id"] == 8).unwrap()["error"]["code"], -32601);

        // Going into the prelude and asking there works too, with no problems.
        let pre_uri = path_to_uri(&prelude);
        let line = pre["range"]["start"]["line"].as_u64().unwrap() as u32;
        let out = send(&mut s, &[
            open(&pre_uri, gay_core::game::PRELUDE),
            at(9, "textDocument/hover", &pre_uri, line, pre["range"]["start"]["character"].as_u64().unwrap() as u32),
        ]);
        assert_eq!(out[0]["params"]["diagnostics"], json!([]));
        assert!(result(&out, 9)["contents"]["value"].as_str().unwrap().contains("clamp("));

        // Closing the file clears its problems; shutdown, then exit.
        let mut out = Vec::new();
        s.handle(&json!({"jsonrpc": "2.0", "method": "textDocument/didClose", "params": {"textDocument": {"uri": main}}}), &mut out);
        assert_eq!(out[0]["params"]["diagnostics"], json!([]));
        assert_eq!(s.handle(&json!({"jsonrpc": "2.0", "id": 10, "method": "shutdown"}), &mut out), None);
        assert_eq!(s.handle(&json!({"jsonrpc": "2.0", "method": "exit"}), &mut out), Some(0));
    }

    #[test]
    fn completes_package_addresses_in_strings() {
        let d = tmp("packs");
        std::fs::write(d.join("main.ys"), "!ys-0\ndefn config()::\n  requires: [hex]\n").unwrap();
        std::fs::create_dir_all(d.join("plugins/ui/assets/buttons")).unwrap();
        std::fs::create_dir_all(d.join("plugins/ui/prefabs")).unwrap();
        std::fs::write(d.join("plugins/ui/plugin.yaml"), "name: ui\n").unwrap();
        std::fs::write(d.join("plugins/ui/assets/buttons/blue.png"), "x").unwrap();
        std::fs::write(d.join("plugins/ui/prefabs/button.yaml"), "look: {}\n").unwrap();
        let mut s = Server::new(None);
        let main = path_to_uri(&d.join("main.ys"));
        let text = "!ys-0\ndefn view(s):: [{sprite: 'pack://ui/b'}]\n";
        let out = send(&mut s, &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}),
            open(&main, text),
            at(2, "textDocument/completion", &main, 1, 37),
        ]);
        let items = result(&out, 2)["items"].as_array().unwrap().clone();
        let labels: Vec<&str> = items.iter().map(|i| i["label"].as_str().unwrap()).collect();
        assert_eq!(labels, ["pack://ui/button", "pack://ui/buttons/blue"], "{items:?}");
        assert_eq!(items[0]["kind"], 17);
        assert_eq!(items[0]["textEdit"]["range"]["start"]["character"], 26, "the address is replaced whole");
        assert_eq!(address_start(&"x 'pack://ui/".chars().collect::<Vec<_>>(), 13), Some(3));
        assert_eq!(address_start(&"x clamp".chars().collect::<Vec<_>>(), 7), None);
        assert_eq!(address_start(&"{unpack:".chars().collect::<Vec<_>>(), 8), None);
    }

    #[test]
    fn signature_help_marks_the_rest_parameter() {
        let d = tmp("rest");
        let uri = path_to_uri(&d.join("scratch.ys"));
        let text = "!ys-0\ndefn f(a & more): a\n=>: f(1 2 3)\n";
        let mut s = Server::new(None);
        // After `f(`, `f(1 `, `f(1 2 `: a, then `more` (not the `&`) twice.
        let out = send(&mut s, &[
            open(&uri, text),
            at(1, "textDocument/signatureHelp", &uri, 2, 6),
            at(2, "textDocument/signatureHelp", &uri, 2, 8),
            at(3, "textDocument/signatureHelp", &uri, 2, 10),
        ]);
        assert_eq!(result(&out, 1)["signatures"][0]["label"], "f(a & more)");
        let active: Vec<Value> = (1..=3).map(|i| result(&out, i)["activeParameter"].clone()).collect();
        assert_eq!(active, vec![json!(0), json!(2), json!(2)]);
    }

    #[test]
    fn finds_references_across_files() {
        let d = tmp("refs");
        std::fs::write(d.join("main.ys"), "!ys-0\ndefn init(env): helper(1)\n").unwrap();
        std::fs::write(d.join("src/10-a.ys"), "!ys-0\ndefn helper(x): x * 2\ndefn twice(x): helper(helper(x))\n").unwrap();
        let mut s = Server::new(None);
        let main = path_to_uri(&d.join("main.ys"));
        let other = path_to_uri(&d.join("src/10-a.ys"));
        // Unsaved text counts: the open main.ys calls helper on another line,
        // after an emoji (2 UTF-16 units).
        let refs = |id: u32, decl: bool| json!({"jsonrpc": "2.0", "id": id, "method": "textDocument/references",
            "params": {"textDocument": {"uri": main}, "position": {"line": 3, "character": 20}, "context": {"includeDeclaration": decl}}});
        let out = send(&mut s, &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}),
            open(&main, "!ys-0\ndefn init(env):\n  x =: 1\n  =>: vector(\"😀\" helper(x))\n"),
            refs(2, true),
            refs(3, false),
        ]);
        assert_eq!(result(&out, 1)["capabilities"]["referencesProvider"], true);
        let at = |v: &Value| v.as_array().unwrap().iter().map(|l| (l["uri"].as_str().unwrap().to_string(), l["range"]["start"]["line"].as_u64().unwrap(), l["range"]["start"]["character"].as_u64().unwrap())).collect::<Vec<_>>();
        assert_eq!(at(&result(&out, 2)), vec![(other.clone(), 1, 5), (other.clone(), 2, 15), (other.clone(), 2, 22), (main.clone(), 3, 18)]);
        assert_eq!(at(&result(&out, 3)).len(), 3, "without the definition");
    }

    #[test]
    fn checks_a_file_in_no_game_alone() {
        let d = tmp("alone");
        let f = d.join("scratch.ys");
        let mut s = Server::new(None);
        let uri = path_to_uri(&f);
        let out = send(&mut s, &[open(&uri, "!ys-0\ndefn f(x): x\n=>: f(1 2)\n"), at(1, "textDocument/definition", &uri, 2, 5)]);
        let ds = out[0]["params"]["diagnostics"].as_array().unwrap();
        assert!(ds.iter().any(|d| d["code"] == "wrong-arity"), "{ds:?}");
        assert_eq!(result(&out, 1)["uri"], uri);
    }

    #[test]
    fn formats_the_document() {
        let d = tmp("fmt");
        let f = d.join("scratch.ys");
        let mut s = Server::new(None);
        let uri = path_to_uri(&f);
        let fmt = |id: u32| json!({"jsonrpc": "2.0", "id": id, "method": "textDocument/formatting",
            "params": {"textDocument": {"uri": uri}, "options": {"tabSize": 2, "insertSpaces": true}}});
        let out = send(&mut s, &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}),
            open(&uri, "!ys-0\ndefn f(x): x  \r\n=>: f(\"😀\")\n\n"),
            fmt(2),
        ]);
        assert_eq!(result(&out, 1)["capabilities"]["documentFormattingProvider"], true);
        let edits = result(&out, 2);
        assert_eq!(edits, json!([{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 4, "character": 0}},
            "newText": "!ys-0\ndefn f(x): x\n=>: f(\"😀\")\n"}]));
        // Formatted already: no edits. A syntax error: the request fails.
        let out = send(&mut s, &[open(&uri, "!ys-0\nx =: 1\n"), fmt(3)]);
        assert_eq!(result(&out, 3), json!([]));
        let out = send(&mut s, &[open(&uri, "!ys-0\nx =: \"a: b\" c  \n"), fmt(4)]);
        let err = out.iter().find(|m| m["id"] == 4).unwrap();
        assert_eq!(err["error"]["code"], -32803, "{err}");
    }
}
