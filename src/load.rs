//! The loader: the one place that parses what comes from outside the engine.
//!
//! Every file, message and answer the engine reads from outside goes through
//! a type here that implements [`Fuzzable`], and every such input is one
//! variant of [`InputKind`]. `crates/fuzz-cases` turns each kind into a fuzz
//! case with an exhaustive `match` (no `_` arm), so a new kind without a fuzz
//! case does not compile, and `fuzz/` runs each case under cargo-fuzz
//! (fuzz/README.md lists them).
//!
//! The raw parsers (`serde_json::from_*`, `serde_yaml_ng::from_*`, image and
//! font decoding) are `disallowed_methods` in clippy.toml: this file and
//! src/load_media.rs (images, fonts, sounds) are the only places allowed to
//! call them, so `scripts/check.sh --full` fails on a parser called anywhere
//! else. JSON the engine wrote itself (the physics report, libys answers, the
//! editor's own child process) goes through [`trusted_json`], which says so
//! and is not fuzzed.
//!
//! This file depends only on serde_json and serde_yaml_ng: relay/cloudflare
//! and web/engine include it with `#[path]`, as they do src/relay.rs.
#![allow(clippy::disallowed_methods)]
// Not every includer (relay/cloudflare, web/engine, crates/fuzz-cases) uses
// every loader.
#![allow(dead_code)]

use serde_json::{json, Map, Value};
use std::fmt;
use std::io::BufRead;

macro_rules! input_kinds {
    ($($(#[doc = $doc:literal])* $kind:ident = $name:literal,)*) => {
        /// Every input from outside the engine. Adding one here makes
        /// crates/fuzz-cases fail to compile until it has a fuzz case, and
        /// fuzz/Cargo.toml needs a target of the same name (a test checks).
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum InputKind {
            $($(#[doc = $doc])* $kind,)*
        }

        impl InputKind {
            /// Every kind, in this order.
            pub const ALL: &'static [InputKind] = &[$(InputKind::$kind,)*];

            /// The kind's fuzz target name (fuzz/fuzz_targets/<name>.rs).
            pub const fn name(self) -> &'static str {
                match self {
                    $(InputKind::$kind => $name,)*
                }
            }
        }
    };
}

input_kinds! {
    // ---- YS source and the tools that read it
    /// YS source: the YAML scanner, parser and composer, and the compile to
    /// Clojure (crates/ys-front).
    Ys = "front",
    /// The Clojure that ys-front gives ysc, through ysc's reader.
    Clojure = "reader",
    /// YS compiled and run on ysc, as the REPL and the Code tool run it.
    Eval = "eval",
    /// The Code tool's and the LSP's questions about any text.
    Code = "code",
    /// LSP messages from the editor: Content-Length framing and the body.
    Lsp = "lsp",

    // ---- Game files (src/scenes.rs, src/save.rs and the assets)
    /// `scenes/<name>.yaml`, read and spawned by the scene prelude.
    Scene = "scene",
    /// `prefabs/<name>.yaml`, merged under a scene's entities.
    Prefab = "prefab",
    /// `animations/<name>.yaml`: sprite clips and timeline clips.
    Animation = "animation",
    /// `tilesets/<name>.yaml`, used by scene tilemap layers and terrain.
    Tileset = "tileset",
    /// `particles/<name>.yaml`: checked, turned into stages and run.
    Particles = "particles",
    /// `vfx/<name>.yaml`: effect files, checked and played.
    Vfx = "vfx",
    /// `input.yaml`: the game's input actions.
    InputMap = "input-map",
    /// `lang/<locale>.yaml`: string tables, loaded and looked up by `tr`.
    Lang = "lang",
    /// `data/<name>.json`.
    GameData = "game-data",
    /// `assets/<sheet>.atlas.json`: sprite regions.
    Atlas = "atlas",
    /// `.obj` (with `.mtl`), `.gltf` and `.glb` meshes.
    Mesh = "mesh",
    /// PNG images: sprites, textures, the window icon and cursors.
    Image = "image",
    /// TTF and OTF fonts.
    Font = "font",
    /// WAV, OGG and MP3 sounds.
    Sound = "sound",
    /// An LDtk project through the editor's ldtk-import plugin.
    Ldtk = "ldtk",
    /// An Aseprite (or TexturePacker) sprite-sheet export through the
    /// editor's aseprite-import plugin.
    Aseprite = "aseprite",
    /// `plugins/<name>/plugin.yaml`: a plugin's manifest
    /// (src/plugin_manifest.rs).
    PluginManifest = "plugin-manifest",
    /// `plugins.lock`: the packages `gay-engine pkg` installed
    /// (src/package.rs).
    PackageLock = "package-lock",
    /// A package's `.zip` or `.tgz` as `gay-engine pkg` downloads it
    /// (src/load_archive.rs).
    PackageArchive = "package-archive",

    // ---- What the player and the world hand a running game
    /// Save slots, `saves/<slot>.json` and the player's data folder.
    Save = "save",
    /// The `fs` effect's reads: text, YAML, JSON and PNG sizes.
    Fs = "fs",
    /// An `http` effect's answer: status and body.
    Http = "http",
    /// Rich text markup (`rich-parse`, `rich-layout`, `rich-plain`):
    /// player names and chat put into markup reach it.
    RichText = "rich-text",
    /// `--input` recordings: a header line and one input per line.
    Recording = "recording",

    // ---- Online
    /// Relay messages, both on the relay and on each client.
    NetMessage = "net-message",
    /// Login tokens (JWTs) the relay checks.
    Token = "token",
    /// The rejoin secrets file a client keeps for a room.
    RejoinSeats = "rejoin-seats",
}

/// The data-file folders, in the order they appear in env and in edits
/// (src/scenes.rs `KINDS`).
pub const DATA_FOLDERS: [(InputKind, &str); 6] = [
    (InputKind::Scene, "scenes"),
    (InputKind::Prefab, "prefabs"),
    (InputKind::Animation, "animations"),
    (InputKind::Tileset, "tilesets"),
    (InputKind::Particles, "particles"),
    (InputKind::Vfx, "vfx"),
];

/// A type the engine parses from outside input. The engine reads such input
/// only with [`load`], so whatever it reads has a fuzz case.
pub trait Fuzzable: Sized {
    /// The inputs this type is parsed from; each has a fuzz case.
    const KINDS: &'static [InputKind];
    /// What it is parsed from.
    type Input<'a>;
    fn parse(input: Self::Input<'_>) -> Result<Self, LoadError>;
}

/// Parse outside input as `T`.
pub fn load<T: Fuzzable>(input: T::Input<'_>) -> Result<T, LoadError> {
    T::parse(input)
}

/// Why an input could not be read, as the error the game or the tool shows.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadError(pub String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

std::thread_local! {
    static CATCHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run a third-party decoder that can panic on a malformed file (symphonia
/// does, on a WAV header with a zero sample rate), turning the panic into an
/// error. Panic hooks call [`is_catching`] and stay quiet for it, so it
/// writes no crash.log.
pub fn catching<T>(what: &str, f: impl FnOnce() -> Result<T, LoadError>) -> Result<T, LoadError> {
    let was = CATCHING.replace(true);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    CATCHING.set(was);
    r.unwrap_or_else(|p| {
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        Err(LoadError(format!("bad {what}: {msg}")))
    })
}

/// True inside [`catching`]: a panic hook should let the panic pass quietly.
pub fn is_catching() -> bool {
    CATCHING.get()
}

fn bad(e: impl fmt::Display) -> LoadError {
    LoadError(e.to_string())
}

/// JSON this engine wrote itself (the physics report, libys's answers, the
/// lines between the editor and its own child engine, a bench baseline):
/// not outside input, so not fuzzed.
pub fn trusted_json(text: &str) -> serde_json::Result<Value> {
    serde_json::from_str(text)
}

//------------------------------------------------------------------- formats

/// A YAML data file as JSON data. Map keys become strings (`1: wall` has the
/// key "1"), the same as js-yaml gives in the browser. An empty file is null,
/// and numbers must be finite.
#[derive(Debug, Clone, PartialEq)]
pub struct Yaml(pub Value);

impl Fuzzable for Yaml {
    const KINDS: &'static [InputKind] = &[
        InputKind::Scene,
        InputKind::Prefab,
        InputKind::Animation,
        InputKind::Tileset,
        InputKind::Particles,
        InputKind::Vfx,
        InputKind::InputMap,
        InputKind::Lang,
        InputKind::PluginManifest,
        InputKind::PackageLock,
        InputKind::Fs,
    ];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<Yaml, LoadError> {
        let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(bad)?;
        yaml_to_json(v).map(Yaml)
    }
}

fn yaml_to_json(v: serde_yaml_ng::Value) -> Result<Value, LoadError> {
    use serde_yaml_ng::Value as Y;
    Ok(match v {
        Y::Null => Value::Null,
        Y::Bool(b) => Value::Bool(b),
        Y::Number(n) => {
            if let Some(i) = n.as_i64() {
                json!(i)
            } else if let Some(u) = n.as_u64() {
                json!(u)
            } else {
                let f = n.as_f64().unwrap_or(f64::NAN);
                if !f.is_finite() {
                    return Err(LoadError(format!("numbers must be finite (got {f})")));
                }
                json!(f)
            }
        }
        Y::String(s) => Value::String(s),
        Y::Sequence(items) => Value::Array(items.into_iter().map(yaml_to_json).collect::<Result<_, _>>()?),
        Y::Mapping(m) => {
            let mut out = Map::new();
            for (k, v) in m {
                let key = match k {
                    Y::String(s) => s,
                    Y::Number(n) => n.to_string(),
                    Y::Bool(b) => b.to_string(),
                    Y::Null => "null".to_string(),
                    other => return Err(LoadError(format!("map keys must be plain values, got {other:?}"))),
                };
                out.insert(key, yaml_to_json(v)?);
            }
            Value::Object(out)
        }
        Y::Tagged(t) => yaml_to_json(t.value)?,
    })
}

/// A JSON document from outside: a save slot, a data file, an atlas, a glTF
/// file's JSON, a token's parts, the rejoin secrets.
#[derive(Debug, Clone, PartialEq)]
pub struct Json(pub Value);

impl Fuzzable for Json {
    const KINDS: &'static [InputKind] = &[
        InputKind::GameData,
        InputKind::Save,
        InputKind::Fs,
        InputKind::Atlas,
        InputKind::Mesh,
        InputKind::Token,
        InputKind::RejoinSeats,
        InputKind::Ldtk,
        InputKind::Aseprite,
    ];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<Json, LoadError> {
        serde_json::from_slice(bytes).map(Json).map_err(bad)
    }
}

/// A relay message: one YAML document (so JSON works too) holding a map.
/// Whole-number floats become integers, as they are in JavaScript, so every
/// machine hands YS exactly the same input (src/relay.rs `canon`).
#[derive(Debug, Clone, PartialEq)]
pub struct NetMessage(pub Value);

/// Why a relay message could not be read.
#[derive(Debug)]
pub enum NetMessageError {
    Yaml(serde_yaml_ng::Error),
    NotAMap,
}

impl NetMessage {
    pub fn decode(text: &str) -> Result<NetMessage, NetMessageError> {
        let v: Value = serde_yaml_ng::from_str(text).map_err(NetMessageError::Yaml)?;
        if !v.is_object() {
            return Err(NetMessageError::NotAMap);
        }
        Ok(NetMessage(canon(v)))
    }
}

impl Fuzzable for NetMessage {
    const KINDS: &'static [InputKind] = &[InputKind::NetMessage];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<NetMessage, LoadError> {
        NetMessage::decode(text).map_err(|e| match e {
            NetMessageError::Yaml(e) => LoadError(format!("bad YAML message: {e}")),
            NetMessageError::NotAMap => LoadError("a message must be a map".into()),
        })
    }
}

/// The canonical form of a value on the wire: whole-number floats become
/// integers.
pub fn canon(v: Value) -> Value {
    match v {
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 9.0e15 => json!(f as i64),
            _ => Value::Number(n),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(canon).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, canon(v))).collect()),
        other => other,
    }
}

/// An `http` effect's answer as the game sees it: `ok`, `status`, and the
/// body as JSON, or as `text` (body null) when it isn't JSON.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpAnswer(pub Value);

impl Fuzzable for HttpAnswer {
    const KINDS: &'static [InputKind] = &[InputKind::Http];
    type Input<'a> = (u16, &'a str);
    fn parse((status, text): (u16, &str)) -> Result<HttpAnswer, LoadError> {
        let mut a = json!({"ok": (200..300).contains(&status), "status": status});
        match serde_json::from_str::<Value>(text) {
            Ok(v) => a["body"] = v,
            Err(_) => {
                a["body"] = Value::Null;
                a["text"] = Value::String(text.to_string());
            }
        }
        Ok(HttpAnswer(a))
    }
}

/// What an `fs` read hands the game: `{"text": ...}`, `{"data": ...}` for
/// `as: yaml` or `as: json`, or `{"data": {"size": [w h]}}` for `as: image`
/// (a PNG's size from its header). `shown` names the file in errors.
#[derive(Debug, Clone, PartialEq)]
pub struct FsRead(pub Value);

/// A file's bytes and how an `fs` read asks for them.
pub struct FsInput<'a> {
    pub bytes: Vec<u8>,
    pub as_: Option<&'a str>,
    pub shown: &'a str,
}

impl Fuzzable for FsRead {
    const KINDS: &'static [InputKind] = &[InputKind::Fs];
    type Input<'a> = FsInput<'a>;
    fn parse(FsInput { bytes, as_, shown }: FsInput<'_>) -> Result<FsRead, LoadError> {
        if as_ == Some("image") {
            let (w, h) = png_size(&bytes).ok_or_else(|| LoadError(format!("read {shown}: not a PNG image")))?;
            return Ok(FsRead(json!({ "data": { "size": [w, h] } })));
        }
        let text = String::from_utf8(bytes).map_err(|_| LoadError(format!("read {shown}: not UTF-8 text")))?;
        match as_.unwrap_or("text") {
            "text" => Ok(FsRead(json!({ "text": text }))),
            "yaml" => match load::<Yaml>(&text) {
                Ok(Yaml(d)) => Ok(FsRead(json!({ "data": d }))),
                Err(e) => Err(LoadError(format!("read {shown}: {e}"))),
            },
            "json" => match load::<Json>(text.as_bytes()) {
                Ok(Json(d)) => Ok(FsRead(json!({ "data": d }))),
                Err(e) => Err(LoadError(format!("read {shown}: {e}"))),
            },
            other => Err(LoadError(format!("read: unknown \"as\" {other:?} (use text, yaml, json or image)"))),
        }
    }
}

/// A PNG's width and height from its header, without decoding it.
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 24 || &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[12..16] != b"IHDR" {
        return None;
    }
    let n = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Some((n(16), n(20)))
}

/// A `--input` recording: its header line and one input per line (blank
/// lines skipped). The caller checks the header's format.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    pub head: Value,
    pub inputs: Vec<Value>,
}

impl Fuzzable for Recording {
    const KINDS: &'static [InputKind] = &[InputKind::Recording];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<Recording, LoadError> {
        let mut lines = text.lines();
        let first = lines.next().ok_or_else(|| LoadError("empty recording".into()))?;
        let head = serde_json::from_str(first).map_err(bad)?;
        let mut inputs = Vec::new();
        for l in lines {
            if !l.trim().is_empty() {
                inputs.push(serde_json::from_str(l).map_err(|e| LoadError(format!("bad input line: {l}: {e}")))?);
            }
        }
        Ok(Recording { head, inputs })
    }
}

/// The largest LSP message body read (a bigger Content-Length is an error,
/// not an allocation of that size).
pub const MAX_LSP_BODY: usize = 64 << 20;

/// One LSP message: None at the end of input, `Some(Err(..))` for a body
/// that is not JSON (the server answers it with a parse error). A broken
/// header or a short body is an I/O error.
pub struct LspMessage(pub Option<Result<Value, String>>);

impl Fuzzable for LspMessage {
    const KINDS: &'static [InputKind] = &[InputKind::Lsp];
    type Input<'a> = &'a mut dyn BufRead;
    fn parse(r: &mut dyn BufRead) -> Result<LspMessage, LoadError> {
        let mut len = None;
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).map_err(bad)? == 0 {
                return Ok(LspMessage(None));
            }
            let line = line.trim_end();
            if line.is_empty() {
                if len.is_some() {
                    break;
                }
                continue;
            }
            if let Some((k, v)) = line.split_once(':')
                && k.trim().eq_ignore_ascii_case("content-length")
            {
                let n = v.trim().parse::<usize>().map_err(|_| LoadError("lsp: bad Content-Length".into()))?;
                if n > MAX_LSP_BODY {
                    return Err(LoadError(format!("lsp: Content-Length {n} is more than {MAX_LSP_BODY}")));
                }
                len = Some(n);
            }
        }
        let mut body = vec![0; len.unwrap_or(0)];
        r.read_exact(&mut body).map_err(bad)?;
        Ok(LspMessage(Some(serde_json::from_slice(&body).map_err(|e| format!("parse error: {e}")))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_lsp_length_too_big_to_hold_is_an_error() {
        let mut r = std::io::Cursor::new(b"Content-Length: 18446744073709551615\r\n\r\n{}".to_vec());
        let e = load::<LspMessage>(&mut r).err().expect("refused");
        assert!(e.0.contains("is more than"), "{e}");
        let mut r = std::io::Cursor::new(b"Content-Length: 2\r\n\r\n{}".to_vec());
        assert_eq!(load::<LspMessage>(&mut r).unwrap().0, Some(Ok(json!({}))));
    }

    #[test]
    fn yaml_numbers_are_finite_and_keys_strings() {
        assert_eq!(load::<Yaml>("{1: a, true: b, ~: c}").unwrap().0, json!({"1": "a", "true": "b", "null": "c"}));
        assert!(load::<Yaml>("x: .inf").is_err());
    }

    #[test]
    fn every_kind_has_its_own_name() {
        let mut names: Vec<_> = InputKind::ALL.iter().map(|k| k.name()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), InputKind::ALL.len());
    }
}
