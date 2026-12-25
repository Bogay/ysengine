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
//! crates/gay-formats/src/load_media.rs (images, fonts, sounds) are the only places allowed to
//! call them, so `cargo xtask check --full` fails on a parser called anywhere
//! else. JSON the engine wrote itself (the physics report, the
//! editor's own child process) goes through [`trusted_json`], which says so
//! and is not fuzzed.
//!
//! This file depends only on serde_json and serde_yaml_ng, so gay-server
//! uses it without the media and archive features.
#![allow(clippy::disallowed_methods)]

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
    /// Clojure (crates/gay-ys-front).
    Ys = "front",
    /// The Clojure that gay-ys-front gives ysc, through ysc's reader.
    Clojure = "reader",
    /// YS compiled and run on ysc, as the REPL and the Code tool run it.
    Eval = "eval",
    /// The Code tool's and the LSP's questions about any text.
    Code = "code",
    /// LSP messages from the editor: Content-Length framing and the body.
    Lsp = "lsp",
    /// `lint.yaml`: the lint's rule levels for a game
    /// (crates/gay-ys-host/src/rules.rs checks it).
    LintConfig = "lint-config",

    // ---- Game files (crates/gay-core/src/scenes.rs, crates/gay-core/src/save.rs and the assets)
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
    /// `dialogue/<name>.yarn`: Yarn scripts, parsed and type-checked by the
    /// yarn native plugin (crates/gay-yarn, `yarn-compile`), and their lines
    /// filled in by `yarn-line` and `yarn-command`.
    Yarn = "yarn",
    /// `story/<name>.ir.json`: AVG stories built and verified by avgc,
    /// read by the avg native plugin (crates/gay-avg, `avg-story`) and
    /// played by avgc's VM (`avg-start`, `avg-step`).
    Story = "story",
    /// CSV (and TSV) text a game reads with `fs` and hands to the table
    /// native plugin (crates/gay-table, `table-csv`), then queries.
    Csv = "csv",
    /// `data/<name>.json`, `.yaml` and `.yml`.
    GameData = "game-data",
    /// `assets/<sheet>.atlas.json`: sprite regions.
    Atlas = "atlas",
    /// `.obj` (with `.mtl`), `.gltf` and `.glb` meshes.
    Mesh = "mesh",
    /// The vertex data of a `mesh-make` effect: flat number vectors.
    MeshVerts = "mesh-verts",
    /// PNG images: sprites, textures, the window icon and cursors.
    Image = "image",
    /// A picture that a game hands the qr native plugin (crates/gay-qr,
    /// `qr-read`), and the QR codes in it.
    Qr = "qr",
    /// TTF and OTF fonts.
    Font = "font",
    /// WAV, OGG and MP3 sounds.
    Sound = "sound",
    /// AV1 video in WebM, demuxed and decoded (the video native plugin,
    /// crates/gay-video, #908).
    Video = "video",
    /// An LDtk project through the editor's ldtk-import plugin.
    Ldtk = "ldtk",
    /// An Aseprite (or TexturePacker) sprite-sheet export through the
    /// editor's aseprite-import plugin.
    Aseprite = "aseprite",
    /// `plugins/<name>/plugin.yaml`: a plugin's manifest
    /// (crates/gay-formats/src/plugin_manifest.rs).
    PluginManifest = "plugin-manifest",
    /// `plugins.lock`: the packages `gay pkg` installed
    /// (crates/gay-formats/src/package.rs).
    PackageLock = "package-lock",
    /// A package's `.zip` or `.tgz` as `gay pkg` downloads it
    /// (crates/gay-formats/src/load_archive.rs).
    PackageArchive = "package-archive",
    /// A package registry's answers to `gay pkg` (`index/<name>.json`,
    /// search, publish) and a game's `plugins.yaml` naming its registry
    /// (crates/gay-formats/src/package.rs `reg_index_from`, crates/gay-packages/src/registry.rs).
    Registry = "registry",

    // ---- What the player and the world hand a running game
    /// Save slots, `saves/<slot>.json` and the player's data folder, and
    /// the `secret` effect's store there (crates/gay-desktop/src/secrets.rs).
    Save = "save",
    /// The `fs` effect's reads: text, YAML, JSON and PNG sizes.
    Fs = "fs",
    /// An `http` effect's answer: status and body.
    Http = "http",
    /// A line a process source (`plugins/<name>/`, `kind: source`, run by
    /// crates/gay-desktop/src/process_source.rs) writes on its stdout: one JSON object.
    SourceLine = "source-line",
    /// Rich text markup (`rich-parse`, `rich-layout`, `rich-plain`):
    /// player names and chat put into markup reach it.
    RichText = "rich-text",
    /// Markdown text, such as a player's notes, through the markdown native
    /// plugin (crates/gay-markdown: `md-parse`, `md-search`, `md-html`, `md-page`).
    Markdown = "markdown",
    /// The arguments a game hands a native plugin's functions (crates/gay-*:
    /// `nav-path`, `table-query`, `synth-tone`...), in a chain where one
    /// call's answer goes into the next.
    PluginCall = "plugin-call",
    /// A `kind: wasm` plugin's module (crates/gay-wasm on wasmi), loaded and
    /// its functions called.
    WasmModule = "wasm-module",
    /// The bytes a `kind: wasm` plugin's `gay_call` and `gay_exports` hand
    /// back (crates/gay-guest-abi).
    WasmAnswer = "wasm-answer",
    /// `--input` recordings: a header line and one input per line.
    Recording = "recording",
    /// The same as a file: plain, or gzip'd (`.jsonl.gz`, what a `take` saves).
    RecordingFile = "recording-file",
    /// A message on a remote-debugging link, both ways (crates/gay/src/remote/).
    RemoteMessage = "remote-message",

    // ---- Online
    /// Relay messages, both on the relay and on each client.
    NetMessage = "net-message",
    /// Login tokens (JWTs) the relay checks.
    Token = "token",
    /// The rejoin secrets file a client keeps for a room.
    RejoinSeats = "rejoin-seats",

    // ---- gay-server (crates/gay-server): YS apps that answer HTTP
    /// An app's `app.yaml`: port, limits, allowed hosts, env names.
    ServerConfig = "server-config",
    /// An app's `test/<name>.yaml`: requests, scripted answers, replies.
    ServerTest = "server-test",
    /// An HTTP request's target (path and query) and body, as the app sees
    /// them.
    ServerRequest = "server-request",
    /// A request's `Cookie` header, as `req.cookies`.
    ServerCookies = "server-cookies",
    /// A `multipart/form-data` request body: its text fields and files.
    ServerMultipart = "server-multipart",
    /// A request's `Range` header, for a stored file's reply (`blob-reply`).
    ServerRange = "server-range",
    /// A stored password hash (a PHC string, `$argon2id$..` or
    /// `$pbkdf2-sha256$..`) that `password-check` reads.
    PasswordHash = "password-hash",
    /// An OpenID Connect provider's signing keys (a JWK Set, from its
    /// `jwks_uri`), that `id-token` checks ID tokens against.
    Jwks = "jwks",
    /// A schema written as data (`schema-check`, gay-server's actor
    /// `messages:`; crates/gay-schema), read, then a value checked and
    /// filled against it. YAML: `{schema: .., value: ..}`, or a schema
    /// alone, which is then checked against itself.
    Schema = "schema",
    /// The certificate and key files of `gay-server --tls` (PEM).
    TlsPem = "tls-pem",
    /// An app appended to a gay-server binary (`gay-server build`): its files.
    ServerBundle = "server-bundle",
    /// An app's `.dev.vars`: its settings and secrets while it is developed (crates/gay-formats/src/dev_vars.rs).
    DevVars = "dev-vars",

    // ---- gay script (docs/scripts.md)
    /// A script's `<name>.test.yaml`: command lines, scripted answers, how
    /// each run ends.
    ScriptTest = "script-test",
}

/// The data-file folders, in the order they appear in env and in edits
/// (crates/gay-core/src/scenes.rs `KINDS`).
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

/// JSON this engine wrote itself (the physics report, the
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
        InputKind::GameData,
        InputKind::PluginManifest,
        InputKind::LintConfig,
        InputKind::PackageLock,
        InputKind::Registry,
        InputKind::Fs,
        InputKind::ServerConfig,
        InputKind::ServerTest,
        InputKind::ScriptTest,
    ];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<Yaml, LoadError> {
        let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(bad)?;
        yaml_to_json(v, false).map(Yaml)
    }
}

/// A game's `lint.yaml` as the lint takes it (`config` in a lint request,
/// crates/gay-ys-host/src/rules.rs): the map, or `{"error" why}` when it
/// doesn't parse, so the lint reports it and goes on.
pub fn lint_config(text: &str) -> Value {
    match load::<Yaml>(text) {
        Ok(Yaml(v)) => v,
        Err(e) => json!({ "error": e.0 }),
    }
}

/// The key order of an existing document, which a save keeps (see
/// `to_yaml_ordered`). Built from the file's text by [`yaml_order`].
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Order {
    /// A scalar, or nothing known: the writer's own order.
    #[default]
    Leaf,
    /// A sequence: each item with its `id`, when it has one (an item is
    /// matched by id, else by position).
    List(Vec<(Option<String>, Order)>),
    /// A map: its keys in the file's order.
    Map(Vec<(String, Order)>),
}

/// The key order of a YAML text, for a save to keep ([`Order`]);
/// None when it does not parse. Parsed like any scene file, so it is as
/// strict about it as the loader.
pub fn yaml_order(text: &str) -> Option<Order> {
    use serde_yaml_ng::Value as Y;
    fn of(v: &Y) -> Order {
        match v {
            Y::Mapping(m) => Order::Map(
                m.iter()
                    .filter_map(|(k, v)| {
                        let key = match k {
                            Y::String(s) => s.clone(),
                            Y::Number(n) => n.to_string(),
                            Y::Bool(b) => b.to_string(),
                            Y::Null => "null".to_string(),
                            _ => return None,
                        };
                        Some((key, of(v)))
                    })
                    .collect(),
            ),
            Y::Sequence(items) => Order::List(
                items
                    .iter()
                    .map(|i| (i.get("id").and_then(Y::as_str).map(str::to_string), of(i)))
                    .collect(),
            ),
            Y::Tagged(t) => of(&t.value),
            _ => Order::Leaf,
        }
    }
    let v: Y = serde_yaml_ng::from_str(text).ok()?;
    Some(of(&v))
}

/// YAML as JSON. `ordered`: each map as `{ORDERED [k v ...]}`, in the
/// file's order (see [`ordered_map`]).
fn yaml_to_json(v: serde_yaml_ng::Value, ordered: bool) -> Result<Value, LoadError> {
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
        Y::Sequence(items) => Value::Array(items.into_iter().map(|i| yaml_to_json(i, ordered)).collect::<Result<_, _>>()?),
        Y::Mapping(m) if ordered => {
            let mut pairs = Vec::with_capacity(m.len() * 2);
            for (k, v) in m {
                pairs.push(Value::String(yaml_key(k)?));
                pairs.push(yaml_to_json(v, true)?);
            }
            ordered_map(pairs)
        }
        Y::Mapping(m) => {
            let mut out = Map::new();
            for (k, v) in m {
                out.insert(yaml_key(k)?, yaml_to_json(v, false)?);
            }
            Value::Object(out)
        }
        Y::Tagged(t) => yaml_to_json(t.value, ordered)?,
    })
}

fn yaml_key(k: serde_yaml_ng::Value) -> Result<String, LoadError> {
    use serde_yaml_ng::Value as Y;
    Ok(match k {
        Y::String(s) => s,
        Y::Number(n) => n.to_string(),
        Y::Bool(b) => b.to_string(),
        Y::Null => "null".to_string(),
        other => return Err(LoadError(format!("map keys must be plain values, got {other:?}"))),
    })
}

/// `gay_ys::value::ORDERED` (crates/gay-ys), the key of an [`ordered_map`].
pub const ORDERED: &str = "\u{0}ordered";

/// A map that keeps its keys' order through the engine's JSON, which sorts
/// them: `{ORDERED [k1 v1 k2 v2 ...]}`, which ysc turns back into a map in
/// that order (`gay_ys::value::from_json`). A key written twice keeps its
/// first place and its last value, as YS's own maps do.
fn ordered_map(pairs: Vec<Value>) -> Value {
    json!({ ORDERED: pairs })
}

/// JSON with every object as an [`ordered_map`], in the text's order.
struct OrderedJson(Value);

impl<'de> serde::Deserialize<'de> for OrderedJson {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<OrderedJson, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = OrderedJson;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("JSON")
            }
            fn visit_unit<E>(self) -> Result<OrderedJson, E> {
                Ok(OrderedJson(Value::Null))
            }
            fn visit_bool<E>(self, b: bool) -> Result<OrderedJson, E> {
                Ok(OrderedJson(Value::Bool(b)))
            }
            fn visit_i64<E>(self, n: i64) -> Result<OrderedJson, E> {
                Ok(OrderedJson(json!(n)))
            }
            fn visit_u64<E>(self, n: u64) -> Result<OrderedJson, E> {
                Ok(OrderedJson(json!(n)))
            }
            fn visit_f64<E>(self, n: f64) -> Result<OrderedJson, E> {
                Ok(OrderedJson(json!(n)))
            }
            fn visit_str<E>(self, s: &str) -> Result<OrderedJson, E> {
                Ok(OrderedJson(Value::String(s.to_string())))
            }
            fn visit_string<E>(self, s: String) -> Result<OrderedJson, E> {
                Ok(OrderedJson(Value::String(s)))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<OrderedJson, A::Error> {
                let mut items = Vec::new();
                while let Some(OrderedJson(v)) = a.next_element()? {
                    items.push(v);
                }
                Ok(OrderedJson(Value::Array(items)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> Result<OrderedJson, A::Error> {
                let mut pairs = Vec::new();
                while let Some((k, OrderedJson(v))) = a.next_entry::<String, OrderedJson>()? {
                    pairs.push(Value::String(k));
                    pairs.push(v);
                }
                Ok(OrderedJson(ordered_map(pairs)))
            }
        }
        d.deserialize_any(V)
    }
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
        InputKind::Registry,
    ];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<Json, LoadError> {
        serde_json::from_slice(bytes).map(Json).map_err(bad)
    }
}

/// Most vertices and indices one `mesh-make` takes (a 64 x 64 x 64 voxel
/// chunk is far under both).
pub const MESH_MAX_VERTS: usize = 1 << 20;
pub const MESH_MAX_INDICES: usize = 3 << 20;
const MESH_NAME_MAX: usize = 128;

/// A `mesh-make` effect: `{"mesh-make" name "positions" [x y z ...]
/// "normals" [...] "uvs" [u v ...] "colors" [r g b a ...] "indices" [...]}`.
/// Checked here, since a game builds it from whatever it likes: sizes
/// agree, numbers are finite, indices are in range, and everything is under
/// the caps. `normals`, `uvs`, `colors` and `indices` are optional (no
/// indices: every three vertices are a triangle).
#[derive(Debug, Clone, PartialEq)]
pub struct MeshVerts {
    pub name: String,
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub uvs: Vec<f32>,
    pub colors: Vec<f32>,
    pub indices: Vec<u32>,
}

impl Fuzzable for MeshVerts {
    const KINDS: &'static [InputKind] = &[InputKind::MeshVerts];
    type Input<'a> = &'a Value;
    fn parse(e: &Value) -> Result<MeshVerts, LoadError> {
        let name = match e.get("mesh-make") {
            Some(Value::String(s)) if !s.is_empty() && s.len() <= MESH_NAME_MAX => s.clone(),
            other => {
                let got = other.map_or("nothing".to_string(), |v| v.to_string());
                return Err(bad(format!("mesh-make wants a name of 1 to {MESH_NAME_MAX} bytes, not {got}")));
            }
        };
        let floats = |key: &str, per: usize| -> Result<Vec<f32>, LoadError> {
            let a = match e.get(key) {
                None | Some(Value::Null) => return Ok(Vec::new()),
                Some(Value::Array(a)) => a,
                Some(_) => return Err(bad(format!("mesh-make {key} wants a flat list of numbers"))),
            };
            if a.len() % per != 0 || a.len() / per > MESH_MAX_VERTS {
                return Err(bad(format!("mesh-make {key}: {} numbers, want a multiple of {per}, at most {}", a.len(), per * MESH_MAX_VERTS)));
            }
            a.iter()
                .map(|v| match v.as_f64() {
                    Some(f) if f.is_finite() && f.abs() <= f32::MAX as f64 => Ok(f as f32),
                    _ => Err(bad(format!("mesh-make {key} wants finite numbers, got {v}"))),
                })
                .collect()
        };
        let positions = floats("positions", 3)?;
        let (normals, uvs, colors) = (floats("normals", 3)?, floats("uvs", 2)?, floats("colors", 4)?);
        let n = positions.len() / 3;
        if n == 0 {
            return Err(bad("mesh-make needs positions"));
        }
        for (key, got, per) in [("normals", normals.len(), 3), ("uvs", uvs.len(), 2), ("colors", colors.len(), 4)] {
            if got != 0 && got / per != n {
                return Err(bad(format!("mesh-make {key} has {} vertices, positions {n}", got / per)));
            }
        }
        let indices = match e.get("indices") {
            None | Some(Value::Null) => (0..n as u32).collect(),
            Some(Value::Array(a)) => {
                if a.len() > MESH_MAX_INDICES {
                    return Err(bad(format!("mesh-make indices: {} is over the limit of {MESH_MAX_INDICES}", a.len())));
                }
                a.iter()
                    .map(|v| match v.as_u64() {
                        Some(i) if (i as usize) < n => Ok(i as u32),
                        _ => Err(bad(format!("mesh-make index {v} is not a whole number below the {n} vertices"))),
                    })
                    .collect::<Result<Vec<u32>, _>>()?
            }
            Some(_) => return Err(bad("mesh-make indices wants a flat list of whole numbers")),
        };
        if indices.len() % 3 != 0 {
            return Err(bad(format!("mesh-make: {} indices are not whole triangles", indices.len())));
        }
        Ok(MeshVerts { name, positions, normals, uvs, colors, indices })
    }
}

#[cfg(test)]
mod mesh_verts_tests {
    use super::*;

    fn parse(v: Value) -> Result<MeshVerts, LoadError> {
        load::<MeshVerts>(&v)
    }

    #[test]
    fn a_quad_reads_with_defaults() {
        let q = parse(json!({"mesh-make": "q", "positions": [0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0], "indices": [0, 1, 2, 0, 2, 3]})).unwrap();
        assert_eq!((q.name.as_str(), q.indices.len(), q.normals.len()), ("q", 6, 0));
        // No indices: every three vertices are a triangle.
        let t = parse(json!({"mesh-make": "t", "positions": [0, 0, 0, 1, 0, 0, 0, 1, 0]})).unwrap();
        assert_eq!(t.indices, vec![0, 1, 2]);
    }

    #[test]
    fn ordered_reads_keep_the_file_order() {
        let read = |text: &str, as_: &str| load::<FsRead>(FsInput { bytes: text.as_bytes().to_vec(), as_: Some(as_), shown: "f", ordered: true }).map(|r| r.0["data"].clone());
        let o = |pairs: Value| json!({ ORDERED: pairs });
        assert_eq!(read(r#"{"z": 1, "a": [{"y": 2, "b": null}], "a2": 1.5}"#, "json").unwrap(), o(json!(["z", 1, "a", [o(json!(["y", 2, "b", null]))], "a2", 1.5])));
        assert_eq!(read("z: 1\na:\n  y: true\n  b: x\n", "yaml").unwrap(), o(json!(["z", 1, "a", o(json!(["y", true, "b", "x"]))])));
        assert_eq!(read("[1, \"a\"]", "json").unwrap(), json!([1, "a"]));
        assert!(read("{\"a\": ", "json").unwrap_err().0.starts_with("read f: "));
        assert!(read("a: [", "yaml").is_err());
        // Without it, the maps come sorted as before.
        let plain = load::<FsRead>(FsInput { bytes: br#"{"z": 1, "a": 2}"#.to_vec(), as_: Some("json"), shown: "f", ordered: false }).unwrap();
        assert_eq!(plain.0["data"], json!({"a": 2, "z": 1}));
        assert_eq!(ORDERED, gay_ys_host::gay_ys::value::ORDERED);
    }

    #[test]
    fn bad_data_is_refused() {
        let p = json!([0, 0, 0, 1, 0, 0, 0, 1, 0]);
        let bad = |v: Value| parse(v).unwrap_err().0;
        assert!(bad(json!({"mesh-make": "", "positions": p})).contains("name"));
        assert!(bad(json!({"mesh-make": 5, "positions": p})).contains("name"));
        assert!(bad(json!({"mesh-make": "m"})).contains("positions"));
        assert!(bad(json!({"mesh-make": "m", "positions": [0, 0]})).contains("multiple of 3"));
        assert!(bad(json!({"mesh-make": "m", "positions": [0, 0, "x"]})).contains("finite"));
        assert!(bad(json!({"mesh-make": "m", "positions": [0, 0, 1e300]})).contains("finite"));
        assert!(bad(json!({"mesh-make": "m", "positions": p, "normals": [0, 1, 0]})).contains("normals has 1 vertices"));
        assert!(bad(json!({"mesh-make": "m", "positions": p, "uvs": [0, 0]})).contains("uvs"));
        assert!(bad(json!({"mesh-make": "m", "positions": p, "colors": [1, 1, 1]})).contains("multiple of 4"));
        assert!(bad(json!({"mesh-make": "m", "positions": p, "indices": [0, 1, 3]})).contains("below the 3 vertices"));
        assert!(bad(json!({"mesh-make": "m", "positions": p, "indices": [0, 1, -1]})).contains("index"));
        assert!(bad(json!({"mesh-make": "m", "positions": p, "indices": [0, 1]})).contains("whole triangles"));
        assert!(bad(json!({"mesh-make": "m", "positions": p, "indices": "no"})).contains("indices"));
    }

    #[test]
    fn caps_hold() {
        let many = vec![0; MESH_MAX_INDICES + 3];
        let p = json!([0, 0, 0, 1, 0, 0, 0, 1, 0]);
        assert!(parse(json!({"mesh-make": "m", "positions": p, "indices": many})).unwrap_err().0.contains("limit"));
        let big = vec![0; 3 * (MESH_MAX_VERTS + 1)];
        assert!(parse(json!({"mesh-make": "m", "positions": big})).unwrap_err().0.contains("at most"));
        let name = "n".repeat(MESH_NAME_MAX + 1);
        assert!(parse(json!({"mesh-make": name, "positions": p})).is_err());
    }
}

/// A relay message: one KYAML map (crates/gay-formats/src/kyaml.rs: strict
/// flow-style YAML, so JSON works too). Whole-number floats become integers,
/// as they are in JavaScript, so every machine hands YS exactly the same input
/// (crates/gay-formats/src/wire.rs `canon`).
#[derive(Debug, Clone, PartialEq)]
pub struct NetMessage(pub Value);

/// Why a relay message could not be read.
#[derive(Debug)]
pub enum NetMessageError {
    Kyaml(crate::kyaml::Error),
    NotAMap,
}

impl NetMessage {
    pub fn decode(text: &str) -> Result<NetMessage, NetMessageError> {
        let v = crate::kyaml::read(text).map_err(NetMessageError::Kyaml)?;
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
            NetMessageError::Kyaml(e) => LoadError(format!("bad message: {e}")),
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
        let ok = (200..300).contains(&status);
        let a = match serde_json::from_str::<Value>(text) {
            Ok(v) => json!({"ok": ok, "status": status, "body": v}),
            Err(_) => json!({"ok": ok, "status": status, "body": null, "text": text}),
        };
        Ok(HttpAnswer(a))
    }
}

/// The most bytes of one line a process source writes.
pub const MAX_SOURCE_LINE: usize = 1 << 20;

/// A line from a process source: a JSON object (an answer `{"n" 1 "ok" true
/// "value" v}`, or a stream's `{"id" i "event" e}` or `{"id" i "error" e}`).
/// Anything else, or a line over [`MAX_SOURCE_LINE`] bytes, is an error.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceLine(pub Map<String, Value>);

impl Fuzzable for SourceLine {
    const KINDS: &'static [InputKind] = &[InputKind::SourceLine];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<SourceLine, LoadError> {
        json_object(text, MAX_SOURCE_LINE, "a line").map(SourceLine)
    }
}

/// A message from the other end of a remote-debugging link (crates/gay/src/remote/):
/// a JSON object of at most 64 MB (tungstenite's own limit).
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteMessage(pub Map<String, Value>);

impl Fuzzable for RemoteMessage {
    const KINDS: &'static [InputKind] = &[InputKind::RemoteMessage];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<RemoteMessage, LoadError> {
        json_object(text, 64 << 20, "a message").map(RemoteMessage)
    }
}

/// One JSON object of at most `max` bytes; `what` names the text in errors.
fn json_object(text: &str, max: usize, what: &str) -> Result<Map<String, Value>, LoadError> {
    if text.len() > max {
        return Err(LoadError(format!("{what} longer than {} KB", max >> 10)));
    }
    match serde_json::from_str::<Value>(text.trim()) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(LoadError(format!("{what} that isn't a JSON object"))),
        Err(e) => Err(LoadError(format!("{what} that isn't JSON: {e}"))),
    }
}

/// A game's secrets file on the desktop (crates/gay-desktop/src/secrets.rs): `{name: value}`
/// as #493 wrote it (a value that isn't a string is dropped), or the sealed
/// envelope `{"v" 1 "nonce" <base64 of 12 bytes> "data" <base64>}`, AES-256-GCM
/// under a key in the OS keychain. A plain map can't be taken for an
/// envelope: its values are all strings, and `v` is a number.
#[derive(Debug, Clone, PartialEq)]
pub enum SecretsFile {
    Plain(std::collections::BTreeMap<String, String>),
    Sealed { nonce: [u8; 12], data: Vec<u8> },
}

/// The largest secrets file read: 64 secrets of 8 KB, sealed and in base64.
pub const MAX_SECRETS_FILE: usize = 1 << 20;

impl Fuzzable for SecretsFile {
    const KINDS: &'static [InputKind] = &[InputKind::Save];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<SecretsFile, LoadError> {
        if bytes.len() > MAX_SECRETS_FILE {
            return Err(LoadError(format!("larger than {} KB", MAX_SECRETS_FILE >> 10)));
        }
        let v: Value = serde_json::from_slice(bytes).map_err(bad)?;
        let m = v.as_object().ok_or_else(|| LoadError("not a map of secrets".into()))?;
        match m.get("v") {
            Some(Value::Number(n)) => {
                if n.as_u64() != Some(1) {
                    return Err(LoadError(format!("a sealed secrets file of version {n}, which this engine doesn't know")));
                }
                let b64 = |k: &str| m.get(k).and_then(Value::as_str).and_then(pem_base64).ok_or_else(|| LoadError(format!("a sealed secrets file without its {k:?}")));
                let nonce = b64("nonce")?.try_into().map_err(|_| LoadError("a sealed secrets file's nonce is not 12 bytes".into()))?;
                let data = b64("data")?;
                if data.len() < 16 {
                    return Err(LoadError("a sealed secrets file's data is too short".into()));
                }
                Ok(SecretsFile::Sealed { nonce, data })
            }
            _ => Ok(SecretsFile::Plain(m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())),
        }
    }
}

/// The most query keys (or form fields) a request may have; more are a 400.
pub const MAX_QUERY_KEYS: usize = 256;

/// A request as gay-server hands it to an app: `path` (as sent, still
/// percent-encoded; the router decodes each part), `query` (decoded; a key
/// given more than once is a list), and the body: `body` is the JSON or
/// form fields when the content type says so, `text` the body as text
/// otherwise (or when the JSON is bad, with `body-error` saying why).
///
/// A body that isn't text (by [`body_is_text`]), or any body on a route
/// marked `upload: true`, is an upload: `body` is nil and the host hands
/// the app a handle for it (`req.upload`). A `multipart/form-data` body's
/// text fields are `body`, as a form's are; its files are [`FilePart`]s the
/// host hands out as `req.files`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerRequest {
    pub req: Value,
    pub kind: BodyKind,
}

/// What kind of body a request had.
#[derive(Debug, Clone, PartialEq)]
pub enum BodyKind {
    /// None, or JSON, form fields or text: all in `req`.
    Data,
    /// Bytes the app gets as a handle (`req.upload`): the whole body.
    Upload,
    /// `multipart/form-data`: its files, by where they are in the body.
    Files(Vec<FilePart>),
}

/// What [`ServerRequest`] is read from.
pub struct RequestInput<'a> {
    /// The request target: `/path?query`.
    pub target: &'a str,
    pub content_type: Option<&'a str>,
    pub body: &'a [u8],
    /// The route is marked `upload: true`: any body but multipart is an upload.
    pub upload: bool,
}

/// A content type's media type, lowercased, without its parameters.
pub fn media_type(content_type: Option<&str>) -> String {
    content_type.unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// Is a body of this content type text the app reads itself (JSON, form
/// fields, `text/*`, XML, YAML, ...; also a body that names no type)? Any
/// other body is an upload.
pub fn body_is_text(content_type: Option<&str>) -> bool {
    let ct = media_type(content_type);
    ct.is_empty()
        || ct.starts_with("text/")
        || ct.ends_with("+json")
        || ct.ends_with("+xml")
        || matches!(
            ct.as_str(),
            "application/json"
                | "application/x-www-form-urlencoded"
                | "application/xml"
                | "application/yaml"
                | "application/x-yaml"
                | "application/javascript"
                | "application/graphql"
                | "application/x-ndjson"
        )
}

impl Fuzzable for ServerRequest {
    const KINDS: &'static [InputKind] = &[InputKind::ServerRequest];
    type Input<'a> = RequestInput<'a>;
    fn parse(RequestInput { target, content_type, body, upload }: RequestInput<'_>) -> Result<ServerRequest, LoadError> {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if !path.starts_with('/') {
            return Err(LoadError(format!("a request path starts with /, not {path:?}")));
        }
        let mut out = Map::new();
        out.insert("path".into(), Value::String(path.to_string()));
        out.insert("query".into(), form_fields(query)?);
        let ct = media_type(content_type);
        out.insert("body".into(), Value::Null);
        let mut kind = BodyKind::Data;
        if body.is_empty() {
            // No body: nothing to read, whatever its type says.
        } else if ct == "multipart/form-data" {
            let boundary = multipart_boundary(content_type.unwrap_or(""))
                .ok_or_else(|| LoadError("a multipart/form-data body needs a boundary in its content type".into()))?;
            let ServerMultipart { fields, files } = ServerMultipart::parse(MultipartInput { boundary: &boundary, body })?;
            let mut m = Map::new();
            for (k, v) in fields {
                add_field(&mut m, k, Value::String(v));
            }
            out.insert("body".into(), Value::Object(m));
            kind = BodyKind::Files(files);
        } else if upload || !body_is_text(content_type) {
            kind = BodyKind::Upload;
        } else if ct == "application/json" || ct.ends_with("+json") {
            match serde_json::from_slice::<Value>(body) {
                Ok(v) => {
                    out.insert("body".into(), v);
                }
                Err(e) => {
                    out.insert("body-error".into(), Value::String(format!("the body is not JSON: {e}")));
                }
            }
        } else if ct == "application/x-www-form-urlencoded" {
            let fields = std::str::from_utf8(body).map_err(|_| LoadError("form fields must be UTF-8".into()))?;
            out.insert("body".into(), form_fields(fields)?);
        }
        if kind == BodyKind::Data && !body.is_empty() {
            // As sent, beside what it means: a webhook's signature is over these bytes.
            out.insert("text".into(), Value::String(String::from_utf8_lossy(body).into_owned()));
        }
        Ok(ServerRequest { req: Value::Object(out), kind })
    }
}

/// The most parts a `multipart/form-data` body may have; more are a 400.
pub const MAX_PARTS: usize = MAX_QUERY_KEYS;
/// The most bytes of one part's headers.
pub const MAX_PART_HEAD: usize = 8 << 10;

/// A `multipart/form-data` body (RFC 7578): its text fields, in order, and
/// where each file is in the body. A field's text that isn't UTF-8 gets
/// U+FFFD; a file input left empty (no file name, no bytes) is left out.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerMultipart {
    pub fields: Vec<(String, String)>,
    pub files: Vec<FilePart>,
}

/// One file of a multipart body: its form field's name, the file name the
/// client gave (its last path part only), its content type
/// (`application/octet-stream` when it gives none) and its bytes,
/// `body[start..end]`.
#[derive(Debug, Clone, PartialEq)]
pub struct FilePart {
    pub name: String,
    pub filename: String,
    pub content_type: String,
    pub start: usize,
    pub end: usize,
}

/// What [`ServerMultipart`] is read from: the boundary (from the content
/// type, [`multipart_boundary`]) and the body.
pub struct MultipartInput<'a> {
    pub boundary: &'a str,
    pub body: &'a [u8],
}

/// The `boundary` parameter of a `multipart/form-data` content type: 1 to
/// 70 characters (RFC 2046), maybe quoted.
pub fn multipart_boundary(content_type: &str) -> Option<String> {
    let (_, params) = content_type.split_once(';')?;
    let b = header_params(params).into_iter().find(|(k, _)| k == "boundary")?.1;
    (!b.is_empty() && b.len() <= 70 && b.bytes().all(|c| c.is_ascii_graphic() || c == b' ')).then_some(b)
}

/// A header's parameters, `; a=1; b="two; x"`, as [("a", "1"), ("b", "two; x")]:
/// names lowercased, quoted values unquoted (a backslash escapes `"` and `\`).
fn header_params(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches(|c: char| c == ';' || c.is_ascii_whitespace());
        if rest.is_empty() {
            return out;
        }
        let (name, after) = rest.split_at(rest.find(['=', ';']).unwrap_or(rest.len()));
        let name = name.trim().to_ascii_lowercase();
        let mut value = String::new();
        rest = match after.strip_prefix('=').map(|v| v.trim_start_matches(' ')) {
            None => after,
            Some(v) => match v.strip_prefix('"') {
                Some(quoted) => {
                    let mut chars = quoted.chars();
                    while let Some(c) = chars.next().filter(|c| *c != '"') {
                        // \" and \\ only: a Windows path's other backslashes stay.
                        let escaped = chars.clone().next().filter(|n| c == '\\' && matches!(n, '"' | '\\'));
                        if escaped.is_some() {
                            chars.next();
                        }
                        value.push(escaped.unwrap_or(c));
                    }
                    let after = chars.as_str();
                    after.find(';').map_or("", |i| after.split_at(i).1)
                }
                None => {
                    let (v, after) = v.split_at(v.find(';').unwrap_or(v.len()));
                    value.push_str(v.trim());
                    after
                }
            },
        };
        if !name.is_empty() {
            out.push((name, value));
        }
    }
}

/// Where `needle` first is in `hay` from `from`.
fn find_bytes(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let first = needle.first()?;
    let mut i = from;
    loop {
        i += hay.get(i..)?.iter().position(|c| c == first)?;
        if hay.get(i..)?.starts_with(needle) {
            return Some(i);
        }
        i += 1;
    }
}

/// Add a form field: a name given twice becomes a list, in order.
fn add_field(m: &mut Map<String, Value>, k: String, v: Value) {
    match m.get_mut(&k) {
        None => {
            m.insert(k, v);
        }
        Some(Value::Array(a)) => a.push(v),
        Some(old) => *old = Value::Array(vec![old.take(), v]),
    }
}

impl Fuzzable for ServerMultipart {
    const KINDS: &'static [InputKind] = &[InputKind::ServerMultipart];
    type Input<'a> = MultipartInput<'a>;
    fn parse(MultipartInput { boundary, body }: MultipartInput<'_>) -> Result<ServerMultipart, LoadError> {
        let bad = |why: &str| Err(LoadError(format!("a multipart/form-data body: {why}")));
        if boundary.is_empty() || boundary.len() > 70 {
            return bad("its boundary is 1 to 70 characters");
        }
        let delim = format!("--{boundary}").into_bytes();
        let next_delim = format!("\r\n--{boundary}").into_bytes();
        // The first boundary: at the start, or after a preamble.
        let mut at = if body.starts_with(&delim) {
            0
        } else {
            match find_bytes(body, &next_delim, 0) {
                Some(i) => i + 2,
                None => return bad("no boundary in it"),
            }
        };
        let mut out = ServerMultipart { fields: Vec::new(), files: Vec::new() };
        let mut parts = 0;
        // The body from byte `i` on: nothing past its end.
        let from = |i: usize| body.get(i..).unwrap_or_default();
        loop {
            let mut p = at + delim.len();
            if from(p).starts_with(b"--") {
                return Ok(out);
            }
            // Transport padding, then the line break.
            p += from(p).iter().take_while(|c| matches!(c, b' ' | b'\t')).count();
            if !from(p).starts_with(b"\r\n") {
                return bad("a boundary is followed by neither a line break nor --");
            }
            p += 2;
            parts += 1;
            if parts > MAX_PARTS {
                return bad(&format!("more than {MAX_PARTS} parts"));
            }
            let (head, start) = if from(p).starts_with(b"\r\n") {
                (&[][..], p + 2)
            } else {
                let window = from(p);
                let window = window.get(..MAX_PART_HEAD + 4).unwrap_or(window);
                match find_bytes(window, b"\r\n\r\n", 0) {
                    Some(i) => (window.get(..i).unwrap_or_default(), p + i + 4),
                    None => return bad(&format!("a part's headers don't end within {MAX_PART_HEAD} bytes")),
                }
            };
            let Some(end) = find_bytes(body, &next_delim, start) else {
                return bad("it ends inside a part (no closing boundary)");
            };
            let head = String::from_utf8_lossy(head);
            let (mut disposition, mut ctype) = (None, None);
            for line in head.split("\r\n") {
                let Some((k, v)) = line.split_once(':') else { return bad("a part's header line has no colon") };
                match k.trim().to_ascii_lowercase().as_str() {
                    "content-disposition" => disposition = Some(v.trim().to_string()),
                    "content-type" => ctype = Some(v.trim().to_string()),
                    _ => {}
                }
            }
            let Some(disposition) = disposition else { return bad("a part has no Content-Disposition") };
            let (kind, params) = disposition.split_once(';').unwrap_or((&disposition, ""));
            if !kind.trim().eq_ignore_ascii_case("form-data") {
                return bad("a part's Content-Disposition is not form-data");
            }
            let params = header_params(params);
            let param = |n: &str| params.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
            let Some(name) = param("name").filter(|n| !n.is_empty()) else { return bad("a part has no name") };
            // filename*=UTF-8''%e6%97%a5.txt wins over filename (RFC 5987).
            let filename = param("filename*")
                .and_then(|v| {
                    let (charset, rest) = v.split_once('\'')?;
                    let (_, enc) = rest.split_once('\'')?;
                    charset.eq_ignore_ascii_case("utf-8").then(|| percent_decode(enc, false))
                })
                .or_else(|| param("filename"));
            // Only the name's last path part (old browsers sent the whole path).
            match filename.map(|f| f.rsplit(['/', '\\']).next().unwrap_or("").to_string()) {
                None => out.fields.push((name, String::from_utf8_lossy(body.get(start..end).unwrap_or_default()).into_owned())),
                Some(f) if f.is_empty() && start == end => {}
                Some(filename) => {
                    let content_type = ctype.filter(|t| !t.is_empty()).unwrap_or_else(|| "application/octet-stream".into());
                    out.files.push(FilePart { name, filename, content_type, start, end });
                }
            }
            at = end + 2;
        }
    }
}

/// A request's `Range` header against a file of `size` bytes, for
/// `blob-reply`: one range of bytes (RFC 9110 section 14.1.2), `start..end`
/// (end exclusive). `Whole` when there is no header, or one this doesn't
/// serve in part (another unit, several ranges, a bad one): the file is
/// sent whole. `Unsatisfiable` when the range starts past the end (a 416).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ServerRange {
    Whole,
    Part { start: u64, end: u64 },
    Unsatisfiable,
}

/// What [`ServerRange`] is read from.
pub struct RangeInput<'a> {
    pub header: Option<&'a str>,
    pub size: u64,
}

impl Fuzzable for ServerRange {
    const KINDS: &'static [InputKind] = &[InputKind::ServerRange];
    type Input<'a> = RangeInput<'a>;
    fn parse(RangeInput { header, size }: RangeInput<'_>) -> Result<ServerRange, LoadError> {
        let Some(h) = header else { return Ok(ServerRange::Whole) };
        let Some(spec) = h.trim().strip_prefix("bytes=") else { return Ok(ServerRange::Whole) };
        if spec.contains(',') {
            return Ok(ServerRange::Whole);
        }
        let Some((a, b)) = spec.trim().split_once('-') else { return Ok(ServerRange::Whole) };
        let num = |s: &str| -> Option<u64> {
            let s = s.trim();
            if s.is_empty() || s.len() > 19 || !s.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()
        };
        Ok(match (a.trim().is_empty(), num(a), num(b)) {
            // bytes=-n: the last n bytes.
            (true, _, Some(n)) => {
                if n == 0 || size == 0 {
                    ServerRange::Unsatisfiable
                } else {
                    ServerRange::Part { start: size.saturating_sub(n), end: size }
                }
            }
            (false, Some(start), last) => {
                if !b.trim().is_empty() && last.is_none() {
                    return Ok(ServerRange::Whole);
                }
                if last.is_some_and(|l| l < start) {
                    return Ok(ServerRange::Whole);
                }
                if start >= size {
                    ServerRange::Unsatisfiable
                } else {
                    ServerRange::Part { start, end: last.map_or(size, |l| l.saturating_add(1).min(size)) }
                }
            }
            _ => ServerRange::Whole,
        })
    }
}

/// The most cookies a request may carry; the rest are left out.
pub const MAX_COOKIES: usize = 64;

/// A request's `Cookie` header (`a=1; b="two"`) as gay-server hands it to
/// an app in `req.cookies`: name to value. Values stay as sent (no percent
/// decoding), without the quotes RFC 6265 allows around them. A pair with
/// no `=`, an empty or bad name, or a bad value is left out; a name sent
/// twice keeps its first value (browsers send the most specific first).
#[derive(Debug, Clone, PartialEq)]
pub struct ServerCookies(pub Map<String, Value>);

/// A cookie name: an HTTP token (RFC 6265 section 4.1.1).
pub fn cookie_name_ok(n: &str) -> bool {
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// A cookie value's characters (RFC 6265 cookie-octet): no controls,
/// spaces, quotes, commas, semicolons or backslashes.
pub fn cookie_value_ok(v: &str) -> bool {
    v.bytes().all(|b| matches!(b, 0x21 | 0x23..=0x2b | 0x2d..=0x3a | 0x3c..=0x5b | 0x5d..=0x7e))
}

impl Fuzzable for ServerCookies {
    const KINDS: &'static [InputKind] = &[InputKind::ServerCookies];
    type Input<'a> = &'a str;
    fn parse(header: &str) -> Result<ServerCookies, LoadError> {
        let mut out = Map::new();
        for pair in header.split(';') {
            if out.len() >= MAX_COOKIES {
                break;
            }
            let Some((name, value)) = pair.split_once('=') else { continue };
            let (name, mut value) = (name.trim(), value.trim());
            if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                value = inner;
            }
            if !cookie_name_ok(name) || !cookie_value_ok(value) || out.contains_key(name) {
                continue;
            }
            out.insert(name.to_string(), Value::String(value.to_string()));
        }
        Ok(ServerCookies(out))
    }
}

/// A password hash as gay-server stores it, a PHC string:
/// `$argon2id$v=19$m=19456,t=2,p=1$<salt>$<hash>` or
/// `$pbkdf2-sha256$i=100000$<salt>$<hash>`, salt and hash in unpadded
/// standard base64. Read from the app's own database, which a leak or a
/// bug can fill with anything.
#[derive(Debug, Clone, PartialEq)]
pub struct PasswordHash {
    pub alg: PasswordAlg,
    pub salt: Vec<u8>,
    pub hash: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PasswordAlg {
    /// Memory in KiB, iterations, lanes.
    Argon2id { m: u32, t: u32, p: u32 },
    /// Iterations.
    Pbkdf2Sha256 { i: u32 },
}

/// The most argon2id memory (KiB) and iterations, and PBKDF2 iterations, a
/// stored hash may ask for: past these it is refused, not run. 256 MiB
/// keeps `limits.hashes` checks at once from taking the machine's memory.
pub const MAX_ARGON2_M: u32 = 1 << 18;
pub const MAX_ARGON2_T: u32 = 16;
pub const MAX_PBKDF2_I: u32 = 10_000_000;

impl PasswordHash {
    /// As a PHC string.
    pub fn to_phc(&self) -> String {
        let (salt, hash) = (phc_b64(&self.salt), phc_b64(&self.hash));
        match self.alg {
            PasswordAlg::Argon2id { m, t, p } => format!("$argon2id$v=19$m={m},t={t},p={p}${salt}${hash}"),
            PasswordAlg::Pbkdf2Sha256 { i } => format!("$pbkdf2-sha256$i={i}${salt}${hash}"),
        }
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Unpadded standard base64, as PHC strings have it.
pub fn phc_b64(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let byte = |i: usize| c.get(i).map_or(0, |b| u32::from(*b));
        let n = byte(0) << 16 | byte(1) << 8 | byte(2);
        out.extend((0..=c.len()).filter_map(|i| B64.get((n >> (18 - 6 * i) & 63) as usize)).map(|b| char::from(*b)));
    }
    out
}

fn phc_unb64(t: &str) -> Option<Vec<u8>> {
    if t.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(t.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in t.bytes() {
        acc = acc << 6 | B64.iter().position(|x| *x == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // Leftover bits must be zero, so each text has one reading.
    (acc == 0).then_some(out)
}

impl Fuzzable for PasswordHash {
    const KINDS: &'static [InputKind] = &[InputKind::PasswordHash];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<PasswordHash, LoadError> {
        let bad = |why: &str| LoadError(format!("not a password hash gay-server makes: {why}"));
        let parts: Vec<&str> = text.split('$').collect();
        let num = |v: Option<&str>, what: &str, lo: u32, hi: u32| -> Result<u32, LoadError> {
            let v = v.ok_or_else(|| bad(&format!("no {what}")))?;
            if v.is_empty() || v.len() > 10 || !v.bytes().all(|b| b.is_ascii_digit()) || (v.len() > 1 && v.starts_with('0')) {
                return Err(bad(&format!("{what} is not a number")));
            }
            let n: u64 = v.bytes().fold(0, |a, b| a * 10 + (b - b'0') as u64);
            if n < lo as u64 || n > hi as u64 {
                return Err(bad(&format!("{what} {n} is outside {lo} to {hi}")));
            }
            Ok(n as u32)
        };
        let (alg, salt, hash) = match parts.as_slice() {
            ["", "argon2id", "v=19", params, salt, hash] => {
                let mut kv = params.split(',').map(|p| p.split_once('='));
                let (Some(Some(("m", m))), Some(Some(("t", t))), Some(Some(("p", p))), None) = (kv.next(), kv.next(), kv.next(), kv.next()) else {
                    return Err(bad("argon2id wants m=..,t=..,p=.."));
                };
                let p = num(Some(p), "p", 1, 16)?;
                let m = num(Some(m), "m", 8 * p, MAX_ARGON2_M)?;
                let t = num(Some(t), "t", 1, MAX_ARGON2_T)?;
                (PasswordAlg::Argon2id { m, t, p }, salt, hash)
            }
            ["", "pbkdf2-sha256", i, salt, hash] => {
                let i = num(i.strip_prefix("i="), "i", 1, MAX_PBKDF2_I)?;
                (PasswordAlg::Pbkdf2Sha256 { i }, salt, hash)
            }
            _ => return Err(bad("an unknown format")),
        };
        let salt = phc_unb64(salt).filter(|s| (8..=64).contains(&s.len())).ok_or_else(|| bad("a bad salt"))?;
        let hash = phc_unb64(hash).filter(|h| (16..=64).contains(&h.len())).ok_or_else(|| bad("a bad hash"))?;
        Ok(PasswordHash { alg, salt, hash })
    }
}

/// Most keys read from one JWK Set, and the RSA modulus sizes taken (2048
/// to 4096 bits: smaller is weak, larger only makes checks slow).
pub const MAX_JWKS: usize = 64;
pub const RSA_MIN_BYTES: usize = 256;
pub const RSA_MAX_BYTES: usize = 512;

/// A provider's signing keys (a JWK Set, RFC 7517): the ones gay-server can
/// check ID tokens with. A key for another use (`"use"` other than `sig`),
/// of another type or curve, or malformed, is left out, not an error: a
/// provider's set may hold keys for others.
#[derive(Debug, Clone, PartialEq)]
pub struct Jwks(pub Vec<Jwk>);

#[derive(Debug, Clone, PartialEq)]
pub struct Jwk {
    pub kid: Option<String>,
    /// The `alg` the key says it is for, if it says.
    pub alg: Option<String>,
    pub key: JwkKey,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JwkKey {
    /// RS256: the modulus and exponent, big-endian, no leading zeros.
    Rsa { n: Vec<u8>, e: Vec<u8> },
    /// ES256: the P-256 point.
    P256 { x: [u8; 32], y: [u8; 32] },
    /// EdDSA with Ed25519.
    Ed25519 { x: [u8; 32] },
}

/// Unpadded base64url (JOSE's encoding), strict: one reading per text.
pub fn b64url_decode(t: &str) -> Option<Vec<u8>> {
    if t.bytes().any(|b| b == b'+' || b == b'/' || b == b'=') {
        return None;
    }
    phc_unb64(&t.replace('-', "+").replace('_', "/"))
}

impl Jwk {
    fn read(v: &Value) -> Option<Jwk> {
        let s = |k: &str| v.get(k).and_then(Value::as_str);
        if s("use").is_some_and(|u| u != "sig") {
            return None;
        }
        let bytes = |k: &str| s(k).and_then(b64url_decode);
        let arr32 = |k: &str| bytes(k).and_then(|b| <[u8; 32]>::try_from(b).ok());
        let key = match (s("kty")?, s("crv")) {
            ("RSA", _) => {
                let n = bytes("n")?;
                let e = bytes("e")?;
                let lead = |b: &[u8]| b.first() == Some(&0);
                if !(RSA_MIN_BYTES..=RSA_MAX_BYTES).contains(&n.len()) || lead(&n) || e.is_empty() || e.len() > 8 || lead(&e) {
                    return None;
                }
                JwkKey::Rsa { n, e }
            }
            ("EC", Some("P-256")) => JwkKey::P256 { x: arr32("x")?, y: arr32("y")? },
            ("OKP", Some("Ed25519")) => JwkKey::Ed25519 { x: arr32("x")? },
            _ => return None,
        };
        let short = |t: &str| (t.len() <= 256 && !t.chars().any(char::is_control)).then(|| t.to_string());
        Some(Jwk { kid: s("kid").and_then(short), alg: s("alg").and_then(short), key })
    }
}

impl Fuzzable for Jwks {
    const KINDS: &'static [InputKind] = &[InputKind::Jwks];
    type Input<'a> = &'a str;
    fn parse(text: &str) -> Result<Jwks, LoadError> {
        let v: Value = serde_json::from_str(text).map_err(bad)?;
        let Some(keys) = v.get("keys").and_then(Value::as_array) else {
            return Err(LoadError("a JWK Set is {\"keys\": [..]}".into()));
        };
        Ok(Jwks(keys.iter().take(MAX_JWKS).filter_map(Jwk::read).collect()))
    }
}

/// PEM text (a TLS certificate chain or key, `gay-server --tls`): each
/// `-----BEGIN LABEL-----` .. `-----END LABEL-----` block's label and DER
/// bytes, in order. Text outside blocks is skipped, as OpenSSL does.
#[derive(Debug, Clone, PartialEq)]
pub struct Pem(pub Vec<(String, Vec<u8>)>);

/// Standard base64 with padding, as PEM bodies are. Written here rather than
/// taken from the base64 crate to keep load.rs on serde alone.
fn pem_base64(text: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    }
    let b = text.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for (i, q) in b.chunks(4).enumerate() {
        let last = i + 1 == b.len() / 4;
        let pad = q.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for &c in q.iter().take(4 - pad) {
            n = n << 6 | val(c)?;
        }
        n <<= 6 * pad as u32;
        // Bits past the data must be zero, as a strict decoder requires.
        if pad == 1 && n & 0xff != 0 || pad == 2 && n & 0xffff != 0 {
            return None;
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend(bytes.iter().take(3 - pad));
    }
    Some(out)
}

/// The most blocks one PEM file may hold (a long chain is a handful).
const MAX_PEM_BLOCKS: usize = 64;

impl Fuzzable for Pem {
    const KINDS: &'static [InputKind] = &[InputKind::TlsPem];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<Pem, LoadError> {
        let text = std::str::from_utf8(bytes).map_err(|_| LoadError("a PEM file is text".into()))?;
        let mut out = Vec::new();
        let mut open: Option<(String, String)> = None;
        for line in text.lines() {
            let line = line.trim();
            match &mut open {
                None => {
                    if let Some(label) = line.strip_prefix("-----BEGIN ").and_then(|l| l.strip_suffix("-----")) {
                        open = Some((label.to_string(), String::new()));
                    }
                }
                Some((label, body)) => {
                    if let Some(end) = line.strip_prefix("-----END ").and_then(|l| l.strip_suffix("-----")) {
                        if end != label {
                            return Err(LoadError(format!("PEM: BEGIN {label} ends with END {end}")));
                        }
                        let der = pem_base64(body).ok_or_else(|| LoadError(format!("PEM {label}: bad base64")))?;
                        if out.len() >= MAX_PEM_BLOCKS {
                            return Err(LoadError(format!("PEM: more than {MAX_PEM_BLOCKS} blocks")));
                        }
                        out.push((std::mem::take(label), der));
                        open = None;
                    } else if !line.contains(':') {
                        // Headers such as Proc-Type: are old-style encryption, which isn't read.
                        body.push_str(line);
                    } else {
                        return Err(LoadError(format!("PEM {label}: encrypted keys aren't read (decrypt it first)")));
                    }
                }
            }
        }
        if let Some((label, _)) = open {
            return Err(LoadError(format!("PEM: BEGIN {label} has no END")));
        }
        if out.is_empty() {
            return Err(LoadError("no PEM blocks (-----BEGIN ...-----)".into()));
        }
        Ok(Pem(out))
    }
}

/// The app `gay-server build` appends to a copy of the binary: its files
/// (path relative to the app folder, and bytes). The end of the binary is
///
/// ```text
/// "GAYAPP1\n" { u32 path length, path, u32 data length, data } ...  u64 payload length  "GAYSRVB1"
/// ```
///
/// with lengths little-endian; the payload length counts from the first
/// magic to the end of the last file. The input is the file's tail: at
/// least the payload and the 16 trailer bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerBundle(pub Vec<(String, Vec<u8>)>);

pub const BUNDLE_MAGIC: &[u8; 8] = b"GAYAPP1\n";
pub const BUNDLE_TRAILER: &[u8; 8] = b"GAYSRVB1";
/// The most files and bytes a bundled app may have.
const MAX_BUNDLE_FILES: usize = 10_000;
pub const MAX_BUNDLE_BYTES: u64 = 256 << 20;

impl Fuzzable for ServerBundle {
    const KINDS: &'static [InputKind] = &[InputKind::ServerBundle];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<ServerBundle, LoadError> {
        let bad = |why: &str| LoadError(format!("the app inside this binary: {why}"));
        let Some((before, len)) = bytes.strip_suffix(BUNDLE_TRAILER).and_then(|b| b.split_last_chunk::<8>()) else {
            return Err(bad("there is none"));
        };
        let len = Some(u64::from_le_bytes(*len)).filter(|len| *len <= MAX_BUNDLE_BYTES);
        let Some(body) = len.and_then(|len| before.get(before.len().checked_sub(len as usize)?..)) else {
            return Err(bad("its length is wrong"));
        };
        if !body.starts_with(BUNDLE_MAGIC) {
            return Err(bad("it doesn't start where its length says"));
        }
        let mut at = BUNDLE_MAGIC.len();
        let take = |at: &mut usize, k: usize| -> Result<&[u8], LoadError> {
            let part = body.get(*at..).and_then(|b| b.get(..k)).ok_or_else(|| bad("it is cut short"))?;
            *at += k;
            Ok(part)
        };
        let number = |at: &mut usize| -> Result<usize, LoadError> {
            let four = take(at, 4)?.first_chunk::<4>().ok_or_else(|| bad("it is cut short"))?;
            Ok(u32::from_le_bytes(*four) as usize)
        };
        let mut files = Vec::new();
        while at < body.len() {
            let name_len = number(&mut at)?;
            let name = std::str::from_utf8(take(&mut at, name_len)?).map_err(|_| bad("a file name isn't UTF-8"))?.to_string();
            let data_len = number(&mut at)?;
            let data = take(&mut at, data_len)?.to_vec();
            let ok_name = !name.is_empty()
                && name.len() <= 1024
                && !name.starts_with('/')
                && !name.contains('\\')
                && !name.contains('\0')
                && name.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
            if !ok_name {
                return Err(bad(&format!("a file name like {name:?} isn't a path inside the app")));
            }
            if files.len() >= MAX_BUNDLE_FILES {
                return Err(bad(&format!("more than {MAX_BUNDLE_FILES} files")));
            }
            files.push((name, data));
        }
        Ok(ServerBundle(files))
    }
}

/// `a=1&b=x+y&a=2` as `{"a": ["1", "2"], "b": "x y"}`.
fn form_fields(s: &str) -> Result<Value, LoadError> {
    let mut out = Map::new();
    for pair in s.split('&').filter(|p| !p.is_empty()) {
        if out.len() >= MAX_QUERY_KEYS {
            return Err(LoadError(format!("more than {MAX_QUERY_KEYS} query keys")));
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let (k, v) = (percent_decode(k, true), Value::String(percent_decode(v, true)));
        match out.get_mut(&k) {
            None => {
                out.insert(k, v);
            }
            Some(Value::Array(a)) => a.push(v),
            Some(old) => *old = Value::Array(vec![old.take(), v]),
        }
    }
    Ok(Value::Object(out))
}

/// `%41` as `A` (bad escapes stay as they are; bytes that aren't UTF-8 become
/// U+FFFD), and `+` as a space when `plus` (query strings and forms).
pub fn percent_decode(s: &str, plus: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let hex = |i: usize| b.get(i).and_then(|c| char::from(*c).to_digit(16));
    while let Some(&c) = b.get(i) {
        match (c, hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 2;
            }
            (b'+', ..) if plus => out.push(b' '),
            _ => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What an `fs` read hands the game: `{"text": ...}`, `{"data": ...}` for
/// `as: yaml` or `as: json`, `{"data": {"size": [w h]}}` for `as: image` (a PNG's
/// size from its header), `{"bytes": base64, "size": n}` for `as: bytes`, or its alpha for `as: alpha` (load_media). `shown` names the file in errors.
#[derive(Debug, Clone, PartialEq)]
pub struct FsRead(pub Value);

/// A file's bytes and how an `fs` read asks for them.
pub struct FsInput<'a> {
    pub bytes: Vec<u8>,
    pub as_: Option<&'a str>,
    pub shown: &'a str,
    /// `"ordered" true`: yaml and json maps keep the file's key order, as
    /// [`ordered_map`]s.
    pub ordered: bool,
}

impl Fuzzable for FsRead {
    const KINDS: &'static [InputKind] = &[InputKind::Fs];
    type Input<'a> = FsInput<'a>;
    fn parse(FsInput { bytes, as_, shown, ordered }: FsInput<'_>) -> Result<FsRead, LoadError> {
        if as_ == Some("image") {
            let (w, h) = png_size(&bytes).ok_or_else(|| LoadError(format!("read {shown}: not a PNG image")))?;
            return Ok(FsRead(json!({ "data": { "size": [w, h] } })));
        }
        if as_ == Some("bytes") {
            use base64::Engine;
            let size = bytes.len();
            return Ok(FsRead(json!({ "bytes": base64::engine::general_purpose::STANDARD.encode(&bytes), "size": size })));
        }
        #[cfg(feature = "media")]
        if as_ == Some("alpha") {
            return crate::load_media::alpha_rows(&bytes, shown).map(FsRead);
        }
        let text = String::from_utf8(bytes).map_err(|_| LoadError(format!("read {shown}: not UTF-8 text")))?;
        match as_.unwrap_or("text") {
            "text" => Ok(FsRead(json!({ "text": text }))),
            "yaml" if ordered => serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&text)
                .map_err(bad)
                .and_then(|v| yaml_to_json(v, true))
                .map(|d| FsRead(json!({ "data": d })))
                .map_err(|e| LoadError(format!("read {shown}: {e}"))),
            "json" if ordered => serde_json::from_str::<OrderedJson>(&text)
                .map(|d| FsRead(json!({ "data": d.0 })))
                .map_err(|e| LoadError(format!("read {shown}: {e}"))),
            "yaml" => match load::<Yaml>(&text) {
                Ok(Yaml(d)) => Ok(FsRead(json!({ "data": d }))),
                Err(e) => Err(LoadError(format!("read {shown}: {e}"))),
            },
            "json" => match load::<Json>(text.as_bytes()) {
                Ok(Json(d)) => Ok(FsRead(json!({ "data": d }))),
                Err(e) => Err(LoadError(format!("read {shown}: {e}"))),
            },
            other => Err(LoadError(format!("read: unknown \"as\" {other:?} (use text, yaml, json, bytes, image or alpha)"))),
        }
    }
}

/// A PNG's width and height from its header, without decoding it.
pub fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    // The signature, the first chunk's length, its name, then the two sizes.
    let (_, rest) = b.strip_prefix(b"\x89PNG\r\n\x1a\n")?.split_first_chunk::<4>()?;
    let (w, rest) = rest.strip_prefix(b"IHDR")?.split_first_chunk::<4>()?;
    Some((u32::from_be_bytes(*w), u32::from_be_bytes(*rest.first_chunk::<4>()?)))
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
    fn pem_base64_matches_the_base64_crate() {
        use base64::Engine;
        let std = base64::engine::general_purpose::STANDARD;
        for n in 0..70u8 {
            let data: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37).wrapping_add(n)).collect();
            assert_eq!(pem_base64(&std.encode(&data)).as_deref(), Some(&data[..]), "{n} bytes");
        }
        for bad in ["A", "AB=C", "A===", "AB==AB==", "AB*=", "AR==", "ABD="] {
            assert_eq!(pem_base64(bad), None, "{bad}");
            assert!(std.decode(bad).is_err(), "{bad}");
        }
    }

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
