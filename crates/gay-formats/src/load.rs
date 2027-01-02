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
//! font decoding) are `disallowed_methods` in clippy.toml: this file (with its
//! submodules in load/) and crates/gay-formats/src/load_media.rs (images, fonts, sounds) are the
//! only places allowed to call them, so `cargo xtask check --full` fails on a parser called anywhere
//! else. JSON the engine wrote itself (the physics report, the
//! editor's own child process) goes through [`trusted_json`], which says so
//! and is not fuzzed.
//!
//! This file depends only on serde_json and serde_yaml_ng, so gay-server
//! uses it without the media and archive features.
#![allow(clippy::disallowed_methods, reason = "the loader, where outside input is parsed")]

use serde_json::{json, Map, Value};
use std::fmt;
use std::io::BufRead;

#[cfg(feature = "archive")]
mod bounded;
mod keys;
mod passkey;
mod server;

#[cfg(feature = "archive")]
pub use bounded::bounded_yaml;
use keys::pem_base64;
pub use keys::{b64url_decode, phc_b64, Jwk, JwkKey, Jwks, PasswordAlg, PasswordHash, Pem, MAX_ARGON2_M, MAX_ARGON2_T, MAX_JWKS, MAX_PBKDF2_I, RSA_MAX_BYTES, RSA_MIN_BYTES};
pub use passkey::{PasskeyAuth, PasskeyClient, PasskeyKey, MAX_PASSKEY_ID, MAX_PASSKEY_PART};
pub use server::{
    body_is_text, cookie_name_ok, cookie_value_ok, media_type, multipart_boundary, percent_decode, BodyKind, FilePart, MultipartInput,
    RangeInput, RequestInput, ServerBundle, ServerCookies, ServerMultipart, ServerRange, ServerRequest, BUNDLE_MAGIC, BUNDLE_TRAILER,
    MAX_BUNDLE_BYTES, MAX_COOKIES, MAX_PARTS, MAX_PART_HEAD, MAX_QUERY_KEYS,
};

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

            /// The kind's fuzz target name (`fuzz/fuzz_targets/<name>.rs`).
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
    /// yarn native plugin (crates/gay-yarn, `yarn/compile`), and their lines
    /// filled in by `yarn/line` and `yarn/command`.
    Yarn = "yarn",
    /// `story/<name>.ir.json`: AVG stories built and verified by avgc,
    /// read by the avg native plugin (crates/gay-avg, `avg/story`) and
    /// played by avgc's VM (`avg/start`, `avg/step`).
    Story = "story",
    /// CSV (and TSV) text a game reads with `fs` and hands to the table
    /// native plugin (crates/gay-table, `table/csv`), then queries.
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
    /// `qr/read`), and the QR codes in it.
    Qr = "qr",
    /// TTF and OTF fonts.
    Font = "font",
    /// WAV, OGG and MP3 sounds.
    Sound = "sound",
    /// AV1 video in WebM, demuxed and decoded (the video native plugin,
    /// crates/gay-video, #908).
    Video = "video",
    /// `plugins/<name>/plugin.yaml`: a plugin's manifest
    /// (crates/gay-formats/src/plugin_manifest.rs).
    PluginManifest = "plugin-manifest",
    /// `plugins.lock`: the packages `gay pkg` installed
    /// (crates/gay-formats/src/package.rs).
    PackageLock = "package-lock",
    /// A package's `.zip` or `.tgz` as `gay pkg` downloads it
    /// (crates/gay-formats/src/load_archive.rs).
    PackageArchive = "package-archive",
    /// A player's creation, a `.gay` that a game opens with the creation native plugin
    /// (crates/gay-formats/src/creation.rs).
    Creation = "creation",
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
    /// plugin (crates/gay-markdown: `md/parse`, `md/search`, `md/html`, `md/page`).
    Markdown = "markdown",
    /// The arguments a game hands a native plugin's functions (crates/gay-*:
    /// `nav/path`, `table/query`, `synth/tone`...), in a chain where one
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
    /// What a browser hands over from a passkey: its client data, its
    /// authenticator data and a public key, for `passkey-made` and `passkey-check`.
    Passkey = "passkey",
    /// A schema written as data (`schema/check`, gay-server's actor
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

/// `gay_ys::value::ORDERED` (crates/gay-ys), the key of an `ordered_map`.
pub const ORDERED: &str = "\u{0}ordered";

/// A map that keeps its keys' order through any JSON, also a browser's objects,
/// which put number-like keys first: `{ORDERED [k1 v1 k2 v2 ...]}`, which ysc turns back into a map in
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
        let read = |text: &str, as_: &str| load::<FsRead>(FsInput { bytes: text.as_bytes().to_vec(), as_: Some(as_), shown: "f", ordered: true, side: None }).map(|r| r.0["data"].clone());
        let o = |pairs: Value| json!({ ORDERED: pairs });
        assert_eq!(read(r#"{"z": 1, "a": [{"y": 2, "b": null}], "a2": 1.5}"#, "json").unwrap(), o(json!(["z", 1, "a", [o(json!(["y", 2, "b", null]))], "a2", 1.5])));
        assert_eq!(read("z: 1\na:\n  y: true\n  b: x\n", "yaml").unwrap(), o(json!(["z", 1, "a", o(json!(["y", true, "b", "x"]))])));
        assert_eq!(read("[1, \"a\"]", "json").unwrap(), json!([1, "a"]));
        assert!(read("{\"a\": ", "json").unwrap_err().0.starts_with("read f: "));
        assert!(read("a: [", "yaml").is_err());
        // Without it, they are plain maps, in the text's order too.
        let plain = load::<FsRead>(FsInput { bytes: br#"{"z": 1, "a": 2}"#.to_vec(), as_: Some("json"), shown: "f", ordered: false, side: None }).unwrap();
        assert_eq!(plain.0["data"].to_string(), r#"{"z":1,"a":2}"#);
        // What goes over the wire is sorted, whatever order it was made in.
        assert_eq!(canon(plain.0).to_string(), r#"{"data":{"a":2,"z":1}}"#);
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
/// integers, and keys are sorted, since a browser's objects may list them in
/// another order than the sender's map did.
pub fn canon(v: Value) -> Value {
    let mut v = whole_floats(v);
    v.sort_all_objects();
    v
}

fn whole_floats(v: Value) -> Value {
    match v {
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 9.0e15 => json!(f as i64),
            _ => Value::Number(n),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(whole_floats).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, whole_floats(v))).collect()),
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
    Plain(std::collections::BTreeMap<String, crate::secret::Secret>),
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
            _ => Ok(SecretsFile::Plain(crate::secret::read_all(m))),
        }
    }
}

/// What an `fs` read hands the game: `{"text": ...}`, `{"data": ...}` for
/// `as: yaml` or `as: json`, `{"data": {"size": [w h]}}` for `as: image` (a PNG's
/// size from its header), `{"bytes": base64, "size": n}` for `as: bytes`, or its alpha for `as: alpha` and
/// a clean copy for `as: picture` (load_media). `shown` names the file in errors.
#[derive(Debug, Clone, PartialEq)]
pub struct FsRead(pub Value);

/// A file's bytes and how an `fs` read asks for them.
pub struct FsInput<'a> {
    pub bytes: Vec<u8>,
    pub as_: Option<&'a str>,
    pub shown: &'a str,
    /// `"ordered" true`: yaml and json maps keep the file's key order, as
    /// `ordered_map`s.
    pub ordered: bool,
    /// `"side"`: the longest side of `as: picture` (None: load_media `PICTURE_SIDE`).
    pub side: Option<u32>,
}

impl Fuzzable for FsRead {
    const KINDS: &'static [InputKind] = &[InputKind::Fs];
    type Input<'a> = FsInput<'a>;
    fn parse(FsInput { bytes, as_, shown, ordered, side }: FsInput<'_>) -> Result<FsRead, LoadError> {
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
        #[cfg(feature = "media")]
        if as_ == Some("picture") {
            return crate::load_media::picture_read(&bytes, side.unwrap_or(crate::load_media::PICTURE_SIDE), shown).map(FsRead);
        }
        #[cfg(not(feature = "media"))]
        let _ = side;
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
            other => Err(LoadError(format!("read: unknown \"as\" {other:?} (use text, yaml, json, bytes, image, alpha or picture)"))),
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
mod tests;
