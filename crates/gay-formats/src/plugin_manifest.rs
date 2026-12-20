//! Plugin manifests: the optional `plugins/<name>/plugin.yaml` beside a
//! plugin's files (docs/plugins.md).
//!
//! A manifest says what the plugin is: its `name` (the folder's), a
//! `version`, the GAY Engine it needs (`engine`, the rule config `engine:`
//! follows), its `kind`, the other plugins it `requires` and a
//! `description`. `kind: ys` (plain YAMLScript, the default) runs, and
//! `kind: assets` is a package with no code at all (docs/plugins.md: an
//! asset pack; [`setup`] refuses one that has .ys files). `kind: component`
//! is kept for WebAssembly component plugins (#101) and is refused by name,
//! as is a kind this engine doesn't know.
//! Other keys are kept and handed to the game as they are, so a newer
//! manifest still loads here (docs/stability.md rule 4); a component's
//! `interface` and `capabilities` will be such keys.
//!
//! The keys are serde structs ([`Manifest`], [`SourceKeys`], [`WasmKeys`]).
//! None has `deny_unknown_fields`, because this format keeps keys it doesn't
//! know. A key of the wrong type doesn't fail serde: [`Typed`] holds the
//! value, and the checks name the key, what it wants and what it got.
//!
//! [`check`] reads one manifest, [`check_all`] a game's and checks that
//! the plugins each one requires are there, and [`line`] is what the game
//! sees: `plugins()` and `plugin-info(name)` (crates/gay-core/prelude/00-core.ys).
//! [`setup`] puts them together; the browser calls it through
//! web/engine/src/rules.rs.
//!
//! This file depends on load.rs, pack_exports.rs and version.rs only
//! (crates/fuzz-cases fuzzes it).

use crate::load::{load, Yaml};
use serde::de::{DeserializeOwned, Deserializer, Visitor};
use serde::Deserialize;
use serde_json::{json, Map, Value};

/// The manifest's file name in a plugin's folder.
pub const FILE: &str = "plugin.yaml";

/// The kinds of plugin this engine runs. `assets` has no code: images,
/// sounds, fonts and data files only.
pub const KINDS: &[&str] = &["ys", "assets", "source", "wasm"];

/// The kind of plugin that is a program answering a source's calls (#490):
/// `run:` names it, `ops:` its operations (crates/gay-desktop/src/process_source.rs).
pub const SOURCE: &str = "source";

/// The kind of plugin that is a WebAssembly module (#489): `module:` names
/// its file, `functions:` what it gives YS ([`wasm_of`]).
pub const WASM: &str = "wasm";

/// The kind of plugin that may not have code.
pub const ASSETS: &str = "assets";

/// The manifest file as the errors name it.
fn shown(name: &str) -> String {
    format!("plugins/{name}/{FILE}")
}

/// A plugin's manifest, `plugins/<name>/plugin.yaml`: the keys [`check`]
/// reads itself. The structured keys (`requires`, `renamed`, `prefix`,
/// `license_file`, `exports`, `run`, `ops`, `module`, `functions`) are read
/// by their own `_of` functions. The format keeps keys it doesn't know, so
/// a newer manifest still loads (docs/stability.md rule 4): there is no
/// `deny_unknown_fields`. `engine` is read by [`crate::version`].
// `version` and the other text keys are read only to check their type.
#[derive(Deserialize)]
#[allow(dead_code)]
struct Manifest {
    name: Option<String>,
    id: Option<String>,
    #[serde(default, deserialize_with = "quoted")]
    version: Option<String>,
    description: Option<String>,
    license: Option<String>,
    repository: Option<String>,
    kind: Option<String>,
}

/// One entry of `requires:`.
#[derive(Deserialize)]
#[serde(untagged, expecting = "expected a plugin name like trail, or a map like {name: trail, version: \"1.2\"} (the version in quotes)")]
enum Requirement {
    Name(String),
    Detailed(Detailed),
}

/// A `requires:` entry that is a map.
#[derive(Deserialize)]
struct Detailed {
    name: Option<String>,
    #[serde(default, deserialize_with = "quoted")]
    version: Option<String>,
    /// Makes serde read a map only; a list would fill the fields in order.
    #[serde(flatten)]
    _other: Map<String, Value>,
}

/// `prefix:`.
#[derive(Deserialize)]
#[serde(untagged, expecting = "expected a name like trail, or a list of names")]
enum Prefix {
    One(String),
    Many(Vec<String>),
}

/// `run:`: by platform, or for all of them.
#[derive(Deserialize)]
#[serde(untagged, expecting = "expected text, a list of text, or a map from platform (linux, macos, windows) to either")]
enum Run {
    ByPlatform(Map<String, Value>),
    All(Command),
}

/// A program and its arguments.
#[derive(Deserialize)]
#[serde(untagged, expecting = "expected text, or a list of text, like [python3, tail.py]")]
enum Command {
    Program(String),
    Words(Vec<String>),
}

/// An operation's keys.
#[derive(Deserialize)]
struct OpSpec {
    kind: Option<String>,
    #[serde(default, deserialize_with = "lenient_text")]
    args: String,
    #[serde(default, deserialize_with = "lenient_text")]
    doc: String,
    #[serde(flatten)]
    _other: Map<String, Value>,
}

/// `functions:`.
#[derive(Deserialize)]
#[serde(untagged, expecting = "expected a list of names, like [fbm], or a map from name to {args, doc}")]
enum Functions {
    Names(Vec<String>),
    Described(Map<String, Value>),
}

/// A function's keys.
#[derive(Deserialize)]
struct FnSpec {
    #[serde(default, deserialize_with = "lenient_text")]
    args: String,
    #[serde(default, deserialize_with = "lenient_text")]
    doc: String,
    #[serde(flatten)]
    _other: Map<String, Value>,
}

/// Text, or "" for anything else: an op's or function's `args` and `doc`
/// have always read leniently.
fn lenient_text<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Value::deserialize(d)?.as_str().unwrap_or("").to_string())
}

/// Optional text whose error says to quote it: `version: 1.2` is a number
/// to YAML, and "expected a string" doesn't say what to do about that.
fn quoted<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    struct V;
    impl<'de> Visitor<'de> for V {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("text in quotes, like \"1.0\"")
        }
        fn visit_str<E>(self, s: &str) -> Result<Self::Value, E> {
            Ok(Some(s.to_string()))
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_str(V)
        }
    }
    d.deserialize_option(V)
}

/// Read `v` as a `T`. An error names `file`, the key (`at`) and where in
/// it: `plugins/trail/plugin.yaml: requires[1].version: invalid type: ...`.
fn read<T: DeserializeOwned>(file: &str, at: &str, v: &Value) -> Result<T, String> {
    serde_path_to_error::deserialize(v).map_err(|e| {
        let path = e.path().to_string();
        let sep = if at.is_empty() || path == "." || path.starts_with('[') { "" } else { "." };
        let path = if path == "." { "" } else { path.as_str() };
        let place = format!("{at}{sep}{path}");
        let place = if place.is_empty() { String::new() } else { format!("{place}: ") };
        format!("{file}: {place}{}", serde_words(&e.into_inner().to_string()))
    })
}

/// serde's words for YAML's shapes in the words the docs use: a sequence
/// is a list (with an example), a string is text.
fn serde_words(msg: &str) -> String {
    msg.replace("expected a sequence", "expected a list, like [a, b]")
        .replace("invalid type: sequence", "invalid type: a list")
        .replace("expected a string", "expected text")
        .replace("invalid type: string ", "invalid type: text ")
        .replace("invalid type: map", "invalid type: a map")
}

/// The key `at` of a manifest as a `T`; None when it is absent or `null`.
pub(crate) fn key<T: DeserializeOwned>(file: &str, at: &str, v: Option<&Value>) -> Result<Option<T>, String> {
    v.filter(|v| !v.is_null()).map(|v| read(file, at, v)).transpose()
}

/// Parse a manifest's text (an empty file is an empty manifest).
pub fn parse(name: &str, text: &str) -> Result<Value, String> {
    load::<Yaml>(text).map(|y| y.0).map_err(|e| format!("{}: {e}", shown(name)))
}

/// Check the manifest of the plugin in `plugins/<name>/`. Gives the manifest
/// as the game sees it, with `name`, `kind` and `requires` filled in, and the
/// warnings to show; an error stops the game, the way a bad scene file does.
pub fn check(name: &str, v: &Value) -> Result<(Value, Vec<String>), String> {
    let file = shown(name);
    let mut m = match v {
        Value::Null => Map::new(),
        Value::Object(m) => m.clone(),
        _ => return Err(format!("{file}: a plugin manifest must be a map (name, version, engine, kind, requires, description)")),
    };
    let mut warnings = Vec::new();
    crate::version::check_format(&file, v, crate::version::FILE_FORMAT).map_err(|e| e.to_string())?;
    let man: Manifest = read(&file, "", &Value::Object(m.clone()))?;
    if let Some(n) = man.name.filter(|n| n != name) {
        return Err(format!("{file}: name is {n:?}, but the plugin's folder is plugins/{name}: the two must match"));
    }
    m.insert("name".into(), json!(name));
    if let Some(id) = &man.id {
        let (_, short) = parse_id(id).map_err(|e| format!("{file}: id: {e}"))?;
        if short != name {
            return Err(format!("{file}: id is {id}, but the plugin's folder is plugins/{name}: the part after / is the folder's name"));
        }
    }
    let who = format!("plugin {name}");
    match crate::version::check_engine_for(m.get("engine"), &who, "engine") {
        Ok(None) => {}
        Ok(Some(w)) => warnings.push(w),
        Err(e) => return Err(format!("{file}: {e}")),
    }
    let kind = man.kind.unwrap_or_else(|| "ys".to_string());
    if kind == "component" {
        return Err(format!(
            "{file}: plugin {name} is a WebAssembly component (kind: component), which GAY Engine {} can't run yet: \
             only kind: ys, kind: assets, kind: source and kind: wasm (a plain WebAssembly module) plugins run \
             (see https://github.com/Bogay/ysengine/issues/489)",
            crate::version::VERSION
        ));
    }
    if !KINDS.contains(&kind.as_str()) {
        return Err(format!(
            "{file}: plugin {name} is kind {kind:?}, which GAY Engine {} doesn't know (it runs kind: ys, kind: assets, kind: source and kind: wasm): \
             a newer engine may run it",
            crate::version::VERSION
        ));
    }
    if kind == SOURCE {
        source_of(&file, &m)?;
    } else if m.get("run").is_some() {
        warnings.push(format!("{file}: run: is for kind: source plugins (a program that answers source effects); add kind: source"));
    }
    if kind == WASM {
        wasm_of(name, &file, &m)?;
    } else if m.get("functions").is_some() || m.get("module").is_some() {
        warnings.push(format!("{file}: functions: and module: are for kind: wasm plugins (a WebAssembly module); add kind: wasm"));
    }
    m.insert("kind".into(), json!(kind));
    let requires: Vec<Value> = requires_of(&file, m.get("requires"))?.into_iter().map(|(n, _)| json!(n)).collect();
    if requires.iter().any(|r| r == name) {
        return Err(format!("{file}: a plugin can't require itself: take {name} out of requires:"));
    }
    m.insert("requires".into(), Value::Array(requires));
    renamed_of(&file, m.get("renamed"))?;
    prefix_of(&file, name, m.get("prefix"))?;
    license_file_of(&file, m.get("license_file"))?;
    crate::pack_exports::exports_of(&file, m.get("exports"))?;
    Ok((Value::Object(m), warnings))
}

/// A `kind: source` plugin's program and operations, from its manifest.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SourceSpec {
    /// The program and its arguments on this platform (`run:`); None when
    /// the manifest has none for it.
    pub run: Option<Vec<String>>,
    /// Its operations: name, `call` or `stream`, args and doc as the docs
    /// show them.
    pub ops: Vec<(String, String, String, String)>,
}

/// `run:` and `ops:` of a `kind: source` manifest (`file` names it in
/// errors). `run:` is a list (`[python3, tail.py]`), one program's name, or
/// a map from platform (`linux`, `macos`, `windows`) to either. Its program
/// is a bare name (found in the plugin's folder, else on PATH) or a path
/// inside the plugin's folder (`bin/tail`): never outside it.
pub fn source_of(file: &str, m: &Map<String, Value>) -> Result<SourceSpec, String> {
    let one = |c: Command, at: &str| -> Result<Vec<String>, String> {
        let words = match c {
            Command::Program(s) => vec![s],
            Command::Words(w) => w,
        };
        let Some(prog) = words.first().filter(|p| !p.trim().is_empty()) else {
            return Err(format!("{file}: {at} names no program"));
        };
        if prog.contains(['/', '\\']) && !plain(prog) {
            return Err(format!(
                "{file}: {at} runs {prog:?}, outside the plugin's folder: name a program on PATH (python3) or one in the folder (bin/tail)"
            ));
        }
        Ok(words)
    };
    let run = match key::<Run>(file, "run", m.get("run"))? {
        None => return Err(format!("{file}: a kind: source plugin needs run:, the program that answers it, like run: [python3, tail.py]")),
        Some(Run::ByPlatform(by)) => {
            let mut mine = None;
            for (os, v) in &by {
                if !["linux", "macos", "windows"].contains(&os.as_str()) {
                    return Err(format!("{file}: run: has {os:?}; its platforms are linux, macos and windows"));
                }
                let words = one(read(file, &format!("run.{os}"), v)?, &format!("run: {os}"))?;
                if os == std::env::consts::OS {
                    mine = Some(words);
                }
            }
            mine
        }
        Some(Run::All(c)) => Some(one(c, "run:")?),
    };
    let mut ops = Vec::new();
    for (name, op) in key::<Map<String, Value>>(file, "ops", m.get("ops"))?.unwrap_or_default() {
        let spec = match &op {
            Value::Null => None,
            Value::Object(_) => Some(read::<OpSpec>(file, &format!("ops.{name}"), &op)?),
            _ => return Err(format!("{file}: ops: {name} wants a map like {{kind: call, args: \"repo\", doc: \"...\"}}")),
        };
        let kind = match spec.as_ref().and_then(|s| s.kind.as_deref()) {
            None => "call",
            Some(k @ ("call" | "stream")) => k,
            Some(k) => return Err(format!("{file}: ops: {name}: kind is call or stream, not {}", json!(k))),
        };
        let (args, doc) = spec.as_ref().map(|s| (s.args.clone(), s.doc.clone())).unwrap_or_default();
        ops.push((name, kind.to_string(), args, doc));
    }
    Ok(SourceSpec { run, ops })
}

/// A `kind: wasm` plugin's module and functions, from its manifest.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WasmSpec {
    /// The module's file in the plugin's folder (`module:`, by default
    /// `<name>.wasm`).
    pub module: String,
    /// Its functions: (name in the module, name YS calls, args, doc).
    pub functions: Vec<WasmFn>,
}

/// One function of a `kind: wasm` plugin.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WasmFn {
    /// Its name in the module (`grid_near`).
    pub export: String,
    /// The name YS calls it by: the plugin's name, `-` and the export's,
    /// with `_` as `-` (`noise-grid-near`).
    pub name: String,
    /// Its arguments as the editor shows them (`x y octaves`).
    pub args: String,
    pub doc: String,
}

/// `module:` and `functions:` of plugin `name`'s `kind: wasm` manifest
/// (`file` names it in errors). `functions:` is a list of the module's
/// function names, or a map from name to `{args, doc}`.
pub fn wasm_of(name: &str, file: &str, m: &Map<String, Value>) -> Result<WasmSpec, String> {
    let module = match key::<String>(file, "module", m.get("module"))? {
        None => format!("{name}.wasm"),
        Some(p) if plain(&p) && p.ends_with(".wasm") => p,
        Some(p) => return Err(format!("{file}: module: should be the .wasm file in the plugin's folder, like {name}.wasm, got {}", json!(p))),
    };
    let ok = |f: &str| !f.is_empty() && f.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && !f.starts_with("gay_");
    let one = |f: &str, spec: Option<FnSpec>| -> Result<WasmFn, String> {
        if !ok(f) {
            return Err(format!("{file}: functions: {f:?} should be a function's name in the module (letters, digits, _ and -; not gay_...)"));
        }
        let (args, doc) = spec.map(|s| (s.args, s.doc)).unwrap_or_default();
        Ok(WasmFn { export: f.to_string(), name: format!("{name}-{}", f.replace('_', "-")), args, doc })
    };
    let functions = match key::<Functions>(file, "functions", m.get("functions"))? {
        None => return Err(format!("{file}: a kind: wasm plugin needs functions:, the module's functions YS calls, like functions: [fbm]")),
        Some(Functions::Names(a)) => a.iter().map(|f| one(f, None)).collect::<Result<Vec<_>, _>>()?,
        Some(Functions::Described(o)) => o
            .iter()
            .map(|(f, d)| match d {
                Value::Null => one(f, None),
                Value::Object(_) => one(f, Some(read(file, &format!("functions.{f}"), d)?)),
                _ => {
                    // The name is checked first, as it always was.
                    one(f, None)?;
                    Err(format!("{file}: functions: {f} wants a map like {{args: \"x y\", doc: \"...\"}}, got {d}"))
                }
            })
            .collect::<Result<Vec<_>, _>>()?,
    };
    for (i, f) in functions.iter().enumerate() {
        if functions[..i].iter().any(|g| g.name == f.name) {
            return Err(format!("{file}: functions: two functions are both called {} in YS", f.name));
        }
    }
    Ok(WasmSpec { module, functions })
}

/// The `kind: wasm` plugins among a game's manifests ((name, text), as
/// [`setup`] takes them), in order. A manifest that doesn't read is left
/// out here; [`setup`] reports it.
pub fn wasm_plugins(manifests: &[(String, String)]) -> Vec<(String, WasmSpec)> {
    manifests
        .iter()
        .filter_map(|(name, text)| {
            let v = parse(name, text).ok()?;
            let m = v.as_object()?;
            (m.get("kind").and_then(Value::as_str) == Some(WASM)).then_some(())?;
            Some((name.clone(), wasm_of(name, &shown(name), m).ok()?))
        })
        .collect()
}

/// For code analysis (lint, completion, signatures): each `kind: wasm`
/// plugin's functions as a YS file of empty `defn`s with their docs,
/// `plugins/<name>/<module>.ys` (a file that isn't on disk). `manifests`
/// are (name, text).
pub fn wasm_stubs(manifests: &[(String, String)]) -> Vec<(String, String)> {
    // Arguments that aren't plain names (or none given) take any number.
    let plain = |a: &str| a.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && a.chars().all(|c| c.is_ascii_alphanumeric() || "-_?".contains(c));
    let mut out = Vec::new();
    for (name, spec) in wasm_plugins(manifests) {
        let mut stub = String::from("!ys-0\n");
        for f in &spec.functions {
            for d in f.doc.lines() {
                stub.push_str(&format!("# {}\n", d.trim_end()));
            }
            let args: Vec<&str> = f.args.split_whitespace().collect();
            let params = if !args.is_empty() && args.iter().all(|a| plain(a)) { args.join(" ") } else { "& args".into() };
            stub.push_str(&format!("defn {}({params}): nil\n", f.name));
        }
        out.push((format!("plugins/{name}/{}.ys", spec.module), stub));
    }
    out
}

/// A path inside the package, as its manifest names one: `/`-separated,
/// with no empty, `.` or `..` part, no `\\` and no `:`.
fn plain(p: &str) -> bool {
    !p.is_empty() && !p.contains(['\\', ':', '\0']) && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

/// A manifest's `license_file:`, the file in the package with its licence
/// and notice text (`LICENSE`, `legal/NOTICE.txt`), which credits screens
/// show and `pkg pack` checks is there. None when it has none.
pub fn license_file_of(file: &str, v: Option<&Value>) -> Result<Option<String>, String> {
    match key::<String>(file, "license_file", v)? {
        Some(p) if !plain(&p) => Err(format!("{file}: license_file should be a file in the plugin's folder, like LICENSE, got {}", json!(p))),
        p => Ok(p),
    }
}

/// A manifest's `renamed:`, the files a package moved: `{old path: new
/// path}`, each a path under the package as its addresses give it
/// (`buttons/blue`, for `pack://<name>/buttons/blue`). Games that still use
/// the old address get the new file and a warning (crates/gay-core/src/pack_override.rs).
pub fn renamed_of(file: &str, v: Option<&Value>) -> Result<Vec<(String, String)>, String> {
    let m = key::<Map<String, Value>>(file, "renamed", v)?.unwrap_or_default();
    let mut out = Vec::new();
    for (old, new) in &m {
        match new {
            Value::String(new) if plain(old) && plain(new) && old != new => out.push((old.clone(), new.clone())),
            _ => {
                return Err(format!(
                    "{file}: renamed: {old}: {new} should map an old path to a new one, both inside the package (like buttons/blue: ui/blue)"
                ));
            }
        }
    }
    // A file moved twice (a: b, then b: c in a later release) goes straight
    // to where it is now; a loop has no answer.
    let next = |p: &str| out.iter().find(|(o, _)| o == p).map(|(_, n)| n.clone());
    let mut flat = Vec::with_capacity(out.len());
    for (old, first) in &out {
        let mut path = vec![old.clone(), first.clone()];
        while let Some(n) = next(path.last().unwrap()) {
            if path.contains(&n) {
                path.push(n);
                return Err(format!("{file}: renamed: {} goes in a circle; list each file's latest move once", path.join(" -> ")));
            }
            path.push(n);
        }
        flat.push((old.clone(), path.pop().unwrap()));
    }
    Ok(flat)
}

/// Every rename in a game's package manifests ((package, text) pairs, as
/// [`setup`] takes them): (package, old path, new path). A manifest that
/// doesn't read is left out here; [`setup`] reports it.
pub fn renames(manifests: &[(String, String)]) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (name, text) in manifests {
        let Ok(v) = parse(name, text) else { continue };
        let Ok(r) = renamed_of(&shown(name), v.get("renamed")) else { continue };
        out.extend(r.into_iter().map(|(o, n)| (name.clone(), o, n)));
    }
    out
}

/// What a plugin's public names start with (docs/plugins.md, "Names"):
/// `prefix:` in its manifest, one name or a list (`prefix: [ase,
/// ed-aseprite]`), else the plugin's own name. A name is fine when it is
/// `<prefix>/...` or `<prefix>-...` for one of them.
pub fn prefix_of(file: &str, name: &str, v: Option<&Value>) -> Result<Vec<String>, String> {
    let ok = |p: &str| !p.is_empty() && p.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let bad = |got: &str| format!("{file}: prefix should be a name or a list of names, like prefix: trail, got {}", json!(got));
    let list = match key::<Prefix>(file, "prefix", v)? {
        None => return Ok(vec![name.to_string()]),
        Some(Prefix::One(p)) => vec![p],
        Some(Prefix::Many(a)) if a.is_empty() => return Err(format!("{file}: prefix should be a name or a list of names, like prefix: trail, got []")),
        Some(Prefix::Many(a)) => a,
    };
    match list.iter().find(|p| !ok(p)) {
        Some(p) => Err(bad(p)),
        None => Ok(list),
    }
}

/// The prefixes of the plugins in `manifests` ((name, text)) and of those
/// in `names` without one: {name: [prefix...]}, for the lint's
/// `plugin-prefix` rule (`plugin-prefixes` in a `code` request).
pub fn prefixes(names: &[String], manifests: &[(String, String)]) -> Map<String, Value> {
    let mut out = Map::new();
    for n in names {
        let v = manifests.iter().find(|(m, _)| m == n).and_then(|(_, t)| parse(n, t).ok());
        let p = prefix_of(&shown(n), n, v.as_ref().and_then(|v| v.get("prefix"))).unwrap_or_else(|_| vec![n.clone()]);
        out.insert(n.clone(), json!(p));
    }
    out
}

/// A package's full id, `<domain>/<name>` (plugin.yaml `id:`): the domain
/// that owns it, as a `did:web` DID, and its short name, which is its
/// folder, code prefix and `pack://` name.
pub fn parse_id(id: &str) -> Result<(String, String), String> {
    let bad = || format!("{id:?} is not a plugin id: write <domain>/<name>, such as bogay.dev/trail");
    let (domain, name) = id.split_once('/').ok_or_else(bad)?;
    let label_ok = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    // The name as a package's folder may have it (crates/gay-formats/src/package.rs valid_name).
    let name_ok = name.len() <= 64 && name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if domain.len() > 253 || !domain.contains('.') || !domain.split('.').all(label_ok) || !name_ok {
        return Err(bad());
    }
    Ok((domain.to_string(), name.to_string()))
}

/// The short name in a name or full id (`bogay.dev/trail`: `trail`).
pub fn short_name(name: &str) -> &str {
    match name.split_once('/') {
        Some((d, n)) if d.contains('.') => n,
        _ => name,
    }
}

/// The plugins a manifest's `requires` lists, each with the oldest version
/// it needs: `requires: [trail, {name: geom, version: "1.2"}]`.
pub fn requires_of(file: &str, v: Option<&Value>) -> Result<Vec<(String, Option<String>)>, String> {
    Ok(requires_with_ids(file, v)?.into_iter().map(|(n, v, _)| (n, v)).collect())
}

/// One `requires` entry: short name, oldest version, the full id it was named by.
pub type Required = (String, Option<String>, Option<String>);

/// [`requires_of`] with the full id each one was named by, if any:
/// `requires: [bogay.dev/trail]` gives `("trail", None, Some("bogay.dev/trail"))`.
pub fn requires_with_ids(file: &str, v: Option<&Value>) -> Result<Vec<Required>, String> {
    let ok_name = |s: &str| !s.is_empty() && (!s.contains(['/', '\\']) || parse_id(s).is_ok());
    let named = |s: &str, v: Option<String>| (short_name(s).to_string(), v, s.contains('/').then(|| s.to_string()));
    let mut out = Vec::new();
    for r in key::<Vec<Requirement>>(file, "requires", v)?.unwrap_or_default() {
        match r {
            Requirement::Name(s) if ok_name(&s) => out.push(named(&s, None)),
            Requirement::Name(s) => return Err(format!("{file}: requires should list plugin names, like [trail], got {}", json!(s))),
            Requirement::Detailed(d) => {
                if let Some(v) = d.version.as_deref().filter(|v| crate::version::parse(v).is_none()) {
                    return Err(format!("{file}: requires: version should be text like \"1.2\", got {}", json!(v)));
                }
                match d.name.filter(|n| ok_name(n)) {
                    Some(n) => out.push(named(&n, d.version)),
                    None => return Err(format!("{file}: requires: each map needs a name, like {{name: trail, version: \"1.2\"}}")),
                }
            }
        }
    }
    Ok(out)
}

/// The capabilities (`caps`, crates/gay-core/src/capabilities.rs `ALL`) that the manifests
/// of the plugins a game loads (`loaded`) require, each with the first
/// plugin that asks, in plugin order: `[(capability, plugin)]`. The game's
/// own `requires:` is checked apart; a dependency that needs `physics`
/// gets the same startup check as a game that does (docs/plugins.md,
/// "Dependencies"). A manifest that doesn't read is left to [`setup`].
pub fn capabilities_of(manifests: &[(String, String)], loaded: &[String], caps: &[&str]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (name, text) in manifests.iter().filter(|(n, _)| loaded.contains(n)) {
        let Ok(v) = parse(name, text) else { continue };
        for (r, _) in requires_of(name, v.get("requires")).unwrap_or_default() {
            if caps.contains(&r.as_str()) && !out.iter().any(|(c, _)| *c == r) {
                out.push((r, name.clone()));
            }
        }
    }
    out
}

/// Check a game's manifests, each `(folder, parsed manifest)`, against the
/// plugins it has (`plugins`, the folder names). Gives `{name: manifest}`
/// for [`line`] and the warnings; the first problem is the error.
#[cfg(test)]
pub fn check_all(manifests: &[(String, Value)], plugins: &[String]) -> Result<(Value, Vec<String>), String> {
    check_all_with(manifests, plugins, &[])
}

/// [`check_all`], where a manifest's `requires:` may also name `others`:
/// capabilities and native plugins, which need no folder.
pub fn check_all_with(manifests: &[(String, Value)], plugins: &[String], others: &[&str]) -> Result<(Value, Vec<String>), String> {
    let mut info = Map::new();
    let mut warnings = Vec::new();
    for (name, v) in manifests {
        let (m, w) = check(name, v)?;
        warnings.extend(w);
        for r in m["requires"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !plugins.iter().any(|p| p == r) && !others.contains(&r) {
                return Err(format!(
                    "{}: plugin {name} needs the plugin {r}, which this game doesn't have: add its folder as plugins/{r}",
                    shown(name)
                ));
            }
        }
        info.insert(name.clone(), m);
    }
    // The versions they need, now that every manifest is read: the one
    // copy must be as new as the newest any of them asks for.
    let mut asks: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (name, v) in manifests {
        for (r, want) in requires_of(&shown(name), v.get("requires"))? {
            let Some(want) = want else { continue };
            match asks.iter_mut().find(|(n, _)| *n == r) {
                Some((_, a)) => a.push((name.clone(), want)),
                None => asks.push((r, vec![(name.clone(), want)])),
            }
        }
    }
    for (r, wants) in &asks {
        let have = info.get(r).and_then(|m| m.get("version")).and_then(Value::as_str);
        let short: Vec<&(String, String)> =
            wants.iter().filter(|(_, want)| !have.and_then(crate::version::parse).is_some_and(|h| Some(h) >= crate::version::parse(want))).collect();
        if short.is_empty() {
            continue;
        }
        let who: Vec<String> = wants.iter().map(|(n, want)| format!("{n} needs {want} or newer")).collect();
        return Err(format!(
            "{}: plugins/{r} is {}, but {}: a game has one copy of each plugin, so update it to the newest they need (`gay pkg update {r}`)",
            shown(&short[0].0),
            have.map(|h| format!("version {h}")).unwrap_or_else(|| "without a version".into()),
            who.join(", ")
        ));
    }
    // A load order exists: no plugins that require each other.
    let deps: Vec<(String, Vec<String>)> =
        info.iter().map(|(n, m)| (n.clone(), m["requires"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect())).collect();
    plugin_order(plugins, &deps)?;
    Ok((Value::Object(info), warnings))
}

/// What a game's plugins add before its files: the lines that tell the
/// prelude's `plugins()` and `plugin-info` about them ([`line`]), the
/// plugins' names and the warnings their manifests gave.
pub struct Setup {
    pub line: String,
    pub names: Vec<String>,
    pub warnings: Vec<String>,
}

/// A game's plugins from its source files (`sources`, relative to the game
/// folder: `plugins/<name>/<file>.ys`) and the manifests of the plugins
/// that have one (`manifests`, (folder name, text)). A plugin is a folder
/// with .ys files or a manifest. A bad manifest is the error. crates/gay-core/src/game/
/// `plugin_setup` and the browser (web/engine/src/rules.rs) both use it.
/// `others` are the names a manifest's `requires:` may give that aren't
/// plugin folders: capabilities and native plugins.
pub fn setup(sources: &[String], manifests: &[(String, String)], others: &[&str]) -> Result<Setup, String> {
    let mut files = sources.to_vec();
    let mut parsed = Vec::new();
    for (name, text) in manifests {
        parsed.push((name.clone(), parse(name, text)?));
        files.push(format!("plugins/{name}/{FILE}"));
    }
    let names = names(files.iter().map(String::as_str));
    let (info, warnings) = check_all_with(&parsed, &names, others)?;
    no_code_in_assets(sources, &info)?;
    Ok(Setup { line: line(&names, &info), names, warnings })
}

/// A `kind: assets` plugin has no code, so installing or loading one can't
/// run anything: a .ys file in one is an error naming the file. `sources`
/// are paths relative to the game folder; `info` is [`check_all`]'s.
pub fn no_code_in_assets(sources: &[String], info: &Value) -> Result<(), String> {
    for f in sources {
        let mut parts = f.split('/');
        if parts.next() != Some("plugins") {
            continue;
        }
        let Some(name) = parts.next() else { continue };
        if f.ends_with(".ys") && info.get(name).and_then(|m| m.get("kind")).and_then(Value::as_str) == Some(ASSETS) {
            return Err(format!(
                "{f}: plugin {name} is kind: assets, which can't have code: \
                 move the .ys files to another plugin, or say kind: ys in {}",
                shown(name)
            ));
        }
    }
    Ok(())
}

/// The plugin folders among a game's files (paths relative to the game
/// folder: `plugins/<name>/<file>`, the game's own or a built-in one),
/// sorted, each once.
pub fn names<'a>(files: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = files
        .into_iter()
        .filter_map(|n| {
            let mut parts = n.split('/');
            matches!(parts.next(), Some("plugins" | "packages")).then(|| parts.next()).flatten().map(str::to_string)
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The names a game's source lists in a `requires:` list written on one
/// line (`requires: [physics, hex]`, or `"requires" ["hex"]`), which is how
/// the engine sees which built-in plugins to load before running any of
/// the game's code. Names are as written; the caller keeps the packages.
pub fn requires_in_source(text: &str) -> Vec<String> {
    requires_named_in_source(text).into_iter().map(|n| short_name(&n).to_string()).collect()
}

/// [`requires_in_source`] as written, full ids (`bogay.dev/trail`) kept.
pub fn requires_named_in_source(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    // Not in a comment, such as "# (requires: [hex], docs/...)".
    for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
        let mut rest = line;
        while let Some(i) = rest.find("requires") {
            let after = rest[i + "requires".len()..].trim_start_matches(['"', '\'']).trim_start();
            let after = after.trim_start_matches(':').trim_start();
            rest = &rest[i + "requires".len()..];
            let Some(list) = after.strip_prefix('[') else { continue };
            let Some(end) = list.find(']') else { continue };
            for item in list[..end].split([',', ' ', '\t']) {
                let item = item.trim().trim_matches(['"', '\'']);
                if !item.is_empty() {
                    out.push(item.to_string());
                }
            }
        }
    }
    out
}

/// In config `requires:`, every folder in the game's plugins/: the editor
/// lists it, so its tools and the user's editor plugins load without being
/// named one by one.
pub const ALL_LOCAL: &str = "plugins/*";

/// The plugins a game loads (docs/plugins.md, "Turning plugins on"): the
/// ones config `requires:` in its main.ys (`main`) names, and what those
/// require in their plugin.yaml, in turn. `own` are the game's
/// plugins/<name>/ folders with their plugin.yaml text, if any;
/// `packages` the built-in plugins ((name, file, text), as build.rs embeds
/// them). A folder of the game's own stands in for the built-in plugin of
/// that name. Other names (capabilities, native plugins) are left to
/// crates/gay-core/src/capabilities.rs. Returns (the game's own, built-in), each sorted.
pub fn wanted(main: &str, own: &[(String, Option<String>)], packages: &[(&str, &str, &str)]) -> (Vec<String>, Vec<String>) {
    let r = resolve(main, own, packages);
    (r.local, r.builtin)
}

/// What a game's `requires:` turns on ([`resolve`]).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Resolved {
    /// The game's own plugins/<name>/ folders it loads, sorted.
    pub local: Vec<String>,
    /// The built-in plugins it loads, sorted.
    pub builtin: Vec<String>,
    /// Who asked for each plugin it loads: [`BY_GAME`] for config
    /// `requires:`, else the plugins that require it; sorted by plugin.
    pub by: Vec<(String, Vec<String>)>,
}

/// In [`Resolved::by`], the game's own config `requires:`.
pub const BY_GAME: &str = "main.ys";

/// [`wanted`], with who asked for each plugin.
pub fn resolve(main: &str, own: &[(String, Option<String>)], packages: &[(&str, &str, &str)]) -> Resolved {
    let mut todo: Vec<(String, String)> = requires_in_source(main).into_iter().map(|n| (n, BY_GAME.to_string())).collect();
    if todo.iter().any(|(n, _)| n == ALL_LOCAL) {
        todo.extend(own.iter().map(|(n, _)| (n.clone(), BY_GAME.to_string())));
    }
    let mut r = Resolved::default();
    let mut by: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    // Breadth first, so `by` lists the game before the plugins.
    todo.reverse();
    while let Some((n, asker)) = todo.pop() {
        let seen = r.local.contains(&n) || r.builtin.contains(&n);
        let manifest = if seen {
            None
        } else if let Some((_, text)) = own.iter().find(|(o, _)| *o == n) {
            r.local.push(n.clone());
            text.clone()
        } else if packages.iter().any(|(p, _, _)| *p == n) {
            r.builtin.push(n.clone());
            packages.iter().find(|(p, f, _)| *p == n && *f == FILE).map(|(_, _, t)| t.to_string())
        } else {
            continue;
        };
        let askers = by.entry(n.clone()).or_default();
        if !askers.contains(&asker) {
            askers.push(asker);
        }
        if let Some(text) = manifest
            && let Ok(v) = parse(&n, &text)
            && let Ok(reqs) = requires_of(&shown(&n), v.get("requires"))
        {
            let mut more: Vec<(String, String)> = reqs.into_iter().map(|(d, _)| (d, n.clone())).collect();
            more.reverse();
            todo.splice(0..0, more);
        }
    }
    r.local.sort();
    r.builtin.sort();
    r.by = by.into_iter().collect();
    r
}

/// Each plugin's name and the plugins it requires, from `manifests`
/// ((name, text); one that doesn't read requires nothing here: [`setup`]
/// reports it).
pub fn deps_of(manifests: &[(String, String)]) -> Vec<(String, Vec<String>)> {
    manifests
        .iter()
        .map(|(n, t)| {
            let reqs = parse(n, t).ok().and_then(|v| requires_of(&shown(n), v.get("requires")).ok()).unwrap_or_default();
            (n.clone(), reqs.into_iter().map(|(r, _)| r).collect())
        })
        .collect()
}

/// The plugins `names` in load order (docs/plugins.md, "Load order"): each
/// after the ones it requires (`deps`, as [`deps_of`] gives them; a name
/// not among `names` is left out), ties by name. Two or more plugins that
/// require each other are the error, which names the cycle.
pub fn plugin_order(names: &[String], deps: &[(String, Vec<String>)]) -> Result<Vec<String>, String> {
    let mut sorted = names.to_vec();
    sorted.sort();
    sorted.dedup();
    let needs = |n: &str| -> Vec<String> {
        let mut d: Vec<String> = deps.iter().filter(|(m, _)| m == n).flat_map(|(_, d)| d.iter().cloned()).filter(|d| sorted.contains(d)).collect();
        d.sort();
        d.dedup();
        d
    };
    // Depth first: a plugin goes in once everything it requires is in.
    // `path` holds the plugins being visited, so meeting one again is a cycle.
    fn visit(n: &str, needs: &dyn Fn(&str) -> Vec<String>, path: &mut Vec<String>, out: &mut Vec<String>) -> Result<(), String> {
        if out.iter().any(|o| o == n) {
            return Ok(());
        }
        if let Some(at) = path.iter().position(|p| p == n) {
            let mut cycle = path[at..].to_vec();
            cycle.push(n.to_string());
            return Err(format!(
                "plugins {} require each other, so none can load first: take one out of the other's requires: in its {FILE}",
                cycle.join(" -> ")
            ));
        }
        path.push(n.to_string());
        for d in needs(n) {
            visit(&d, needs, path, out)?;
        }
        path.pop();
        out.push(n.to_string());
        Ok(())
    }
    let mut out = Vec::new();
    for n in &sorted {
        visit(n, &needs, &mut Vec::new(), &mut out)?;
    }
    Ok(out)
}

/// Where a game's source file (`path`, relative to the game folder) loads
/// among the others: sort by this. By default the plugins load first, in
/// `order` ([`plugin_order`]), each one's files by file name, then the
/// game's src/ by file name. With `by_file_name` (the editor, whose
/// `requires:` names [`ALL_LOCAL`]) every file loads by file name, src/
/// first on a tie, so an editor tool (`60-ruler.ys`) loads after the
/// editor's helpers (`src/40-view.ys`).
pub fn source_key(path: &str, order: &[String], by_file_name: bool) -> (usize, String, bool, String) {
    let file = path.rsplit('/').next().unwrap_or(path).to_string();
    let plugin = path.strip_prefix("plugins/").and_then(|r| r.split_once('/')).map(|(p, _)| p);
    if by_file_name {
        return (0, file, plugin.is_some(), path.to_string());
    }
    let rank = match plugin {
        Some(p) => order.iter().position(|o| o == p).unwrap_or(order.len()),
        None => order.len() + 1,
    };
    (rank, file, false, path.to_string())
}

/// `files` (a game's source files, relative to its folder) in load order
/// ([`source_key`]), given its plugins' manifests ((name, text)) and its
/// main.ys text. The browser sorts what sources.json lists with it.
pub fn in_load_order(files: &[String], manifests: &[(String, String)], main: &str) -> Vec<String> {
    let names = names(files.iter().map(String::as_str));
    let order = plugin_order(&names, &deps_of(manifests)).unwrap_or_else(|_| names.clone());
    let by_name = by_file_name(main);
    let mut out = files.to_vec();
    out.sort_by_key(|f| source_key(f, &order, by_name));
    out
}

/// Whether the game's sources load by file name ([`source_key`]): its
/// main.ys `requires:` names [`ALL_LOCAL`], as the editor's does.
pub fn by_file_name(main: &str) -> bool {
    requires_in_source(main).iter().any(|n| n == ALL_LOCAL)
}

/// The game's own plugin folders among `files` (paths relative to the game
/// folder), with their plugin.yaml text when `files` has it.
fn own_in(files: &[(String, String)]) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for (n, t) in files {
        let Some(rest) = n.strip_prefix("plugins/") else { continue };
        let Some((name, file)) = rest.split_once('/') else { continue };
        if !out.iter().any(|(o, _)| o == name) {
            out.push((name.to_string(), None));
        }
        if file == FILE
            && let Some(e) = out.iter_mut().find(|(o, _)| o == name)
        {
            e.1 = Some(t.clone());
        }
    }
    out
}

/// Add the code of the built-in plugins (`packages`: (name, file, text),
/// as crates/gay-core/src/game/ `PACKAGES`) that `files` (a game's files, by path
/// relative to the game folder) ask for, as plugins/<name>/<file>, for code
/// analysis (the Code tool, `gay lsp`), and drop the files of its
/// own plugins that config `requires:` doesn't turn on. Returns the
/// built-in plugins' names. A plugins/<name>/ folder of the game's own
/// replaces a built-in one.
pub fn add_builtin_texts(files: &mut Vec<(String, String)>, manifests: &[(String, String)], packages: &[(&str, &str, &str)]) -> Vec<String> {
    let main = files.iter().find(|(n, _)| n == "main.ys").map(|(_, t)| t.clone()).unwrap_or_default();
    let mut own = own_in(files);
    for (n, t) in manifests {
        match own.iter_mut().find(|(o, _)| o == n) {
            Some(e) => e.1 = Some(t.clone()),
            None => own.push((n.clone(), Some(t.clone()))),
        }
    }
    let (local, wanted) = wanted(&main, &own, packages);
    files.retain(|(n, _)| n.strip_prefix("plugins/").and_then(|r| r.split_once('/')).is_none_or(|(p, _)| local.iter().any(|l| l == p)));
    for (p, f, t) in packages {
        if f.ends_with(".ys") && wanted.iter().any(|w| w == p) {
            files.push((format!("plugins/{p}/{f}"), t.to_string()));
        }
    }
    wanted
}

/// A package's lint.yaml text and rule files (shown path, text).
pub type PackageLint<'a> = (String, Option<&'a str>, Vec<(String, &'a str)>);

/// The lint files of the built-in plugins named in `wanted`, from `lint`
/// ((name, file, text) with file `lint.yaml` or `lint/<rule>.ys`, as
/// build/prelude.rs writes `packages_lint.rs`): for each package that has
/// any, its lint.yaml text and its rule files as (`<name>/lint/<rule>.ys`,
/// text), the shape crates/gay-ys-host/src/code.rs reads as `packages`.
/// Only the browser's Code tool (web/engine/src/runtime.rs) uses it: the
/// desktop reads plugins/<name>/ from disk (crates/gay-core/src/files.rs `with_lint_config`).
pub fn builtin_lint<'a>(wanted: &[String], lint: &[(&'a str, &'a str, &'a str)]) -> Vec<PackageLint<'a>> {
    let mut out: Vec<PackageLint> = Vec::new();
    for (p, f, t) in lint {
        if !wanted.iter().any(|w| w == p) {
            continue;
        }
        let at = match out.iter().position(|(n, _, _)| n == p) {
            Some(i) => i,
            None => {
                out.push((p.to_string(), None, Vec::new()));
                out.len() - 1
            }
        };
        if *f == "lint.yaml" {
            out[at].1 = Some(t);
        } else {
            out[at].2.push((format!("{p}/{f}"), t));
        }
    }
    out
}

/// The lines right after the prelude that tell `plugins()` which plugins
/// the game has and `plugin-info` their manifests.
pub fn line(names: &[String], info: &Value) -> String {
    let info = if info.is_object() { info.clone() } else { json!({}) };
    format!(
        "engine-plugins =:: {}\nengine-plugin-info =:: {}\n",
        yaml_safe(serde_json::to_string(names).unwrap_or_else(|_| "[]".into())),
        yaml_safe(serde_json::to_string(&info).unwrap_or_else(|_| "{}".into()))
    )
}

/// JSON text that reads back the same as YAML in a YS file: the characters
/// JSON leaves raw but YAML treats as line breaks or drops (DEL, the C1
/// controls such as NEL, U+2028, U+2029 and the BOM) as `\u` escapes,
/// which both read. Found by fuzzing plugin.yaml.
fn yaml_safe(json: String) -> String {
    let odd = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}');
    if !json.chars().any(odd) {
        return json;
    }
    let mut out = String::with_capacity(json.len() + 16);
    for c in json.chars() {
        if odd(c) {
            out.push_str(&format!("\\u{:04x}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// The warnings for config `plugins:`: settings for a plugin the game
/// doesn't have. A `plugins:` that isn't a map is crates/gay-formats/src/config_keys.rs's
/// type warning.
pub fn config_warnings(config: &Value, plugins: &[String]) -> Vec<String> {
    let Some(Value::Object(m)) = config.get("plugins") else { return vec![] };
    m.keys()
        .filter(|k| !plugins.contains(k))
        .map(|k| format!("config plugins: {k:?} has settings, but this game has no plugin {k} (no plugins/{k} folder)"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(s: &str) -> Value {
        parse("t", s).unwrap()
    }

    #[test]
    fn the_capabilities_plugins_require_name_who_asked() {
        let ms = vec![
            ("geom".to_string(), "requires: [physics, trail]\n".to_string()),
            ("trail".to_string(), "requires: [audio, {name: physics}]\n".to_string()),
            ("off".to_string(), "requires: [gamepad]\n".to_string()),
            ("bad".to_string(), "requires: 3\n".to_string()),
        ];
        let loaded = vec!["geom".to_string(), "trail".to_string(), "bad".to_string()];
        let caps = &["physics", "audio", "gamepad"];
        assert_eq!(
            capabilities_of(&ms, &loaded, caps),
            vec![("physics".to_string(), "geom".to_string()), ("audio".to_string(), "trail".to_string())]
        );
    }

    #[test]
    fn a_manifest_gets_its_defaults() {
        let (m, w) = check("trail", &Value::Null).unwrap();
        assert_eq!(m, json!({"name": "trail", "kind": "ys", "requires": []}));
        assert!(w.is_empty());
        let (m, _) = check("trail", &yaml("name: trail\nversion: \"1.2\"\ndescription: Fading trails\nrequires: [math]\nextra: {a: 1}\n")).unwrap();
        assert_eq!(m["version"], "1.2");
        assert_eq!(m["requires"], json!(["math"]));
        // A key this engine doesn't know is kept (stability rule 4).
        assert_eq!(m["extra"], json!({"a": 1}));
        let (m, _) = check("trail", &yaml("license: MIT OR Apache-2.0\nlicense_file: legal/LICENSE.txt\n")).unwrap();
        assert_eq!((m["license"].as_str(), m["license_file"].as_str()), (Some("MIT OR Apache-2.0"), Some("legal/LICENSE.txt")));
    }

    /// The plugins that ship with the engine are kept at its release line:
    /// an `engine:` behind it makes every game that uses one print a warning.
    #[test]
    fn built_in_plugins_name_this_engine() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let mut seen = 0;
        for dir in ["plugins", "editor/plugins"] {
            for entry in std::fs::read_dir(format!("{root}/{dir}")).unwrap() {
                let path = entry.unwrap().path();
                let Ok(text) = std::fs::read_to_string(path.join(FILE)) else { continue };
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                let (_, warnings) = check(&name, &parse(&name, &text).unwrap()).unwrap();
                assert!(
                    warnings.is_empty(),
                    "{dir}/{name}/{FILE}: {warnings:?}; bump its `engine:` to the engine's major.minor (cargo xtask release does this)"
                );
                seen += 1;
            }
        }
        assert!(seen >= 6, "found only {seen} built-in plugins");
    }

    #[test]
    fn bad_manifests_say_what_is_wrong() {
        let e = |s: &str| check("trail", &yaml(s)).unwrap_err();
        assert!(e("[1, 2]").contains("must be a map"), "{}", e("[1, 2]"));
        assert!(e("name: other").contains("plugins/trail"));
        assert!(e("version: 1.2").contains("in quotes"));
        assert!(e("license: 3").contains("license: invalid type: integer `3`, expected text"));
        for bad in ["license_file: ../LICENSE", "license_file: /etc/passwd", "license_file: a//b", "license_file: \"C:x\""] {
            assert!(e(bad).contains("license_file should be a file in the plugin's folder"), "{bad}: {}", e(bad));
        }
        assert!(e("license_file: [LICENSE]").contains("license_file: invalid type: a list, expected text"));
        assert!(e("requires: trail").contains("requires: invalid type: text \"trail\", expected a list, like [a, b]"));
        assert!(e("requires: [\"a/b\"]").contains("plugin names"));
        assert!(e("format: 99").contains("format 99"));
        assert!(e("engine: \"99.0\"").contains("plugin trail needs GAY Engine 99.0"));
        assert!(e("engine: 0.1").contains("plugins/trail/plugin.yaml: engine: want"));
        let c = e("kind: component");
        assert!(c.contains("WebAssembly component") && c.contains("kind: wasm") && c.contains("/489"), "{c}");
        assert_eq!(check("trail", &yaml("kind: assets")).unwrap().0["kind"], "assets");
        let u = e("kind: native");
        assert!(u.contains("\"native\"") && u.contains("newer engine"), "{u}");
        assert!(e("kind: 3").contains("kind: invalid type: integer `3`, expected text"));
    }

    #[test]
    fn source_plugins_name_their_program_and_ops() {
        let src = |t: &str| {
            let Value::Object(m) = yaml(t) else { panic!() };
            source_of("plugins/tail/plugin.yaml", &m)
        };
        let ok = src("kind: source\nrun: [python3, tail.py]\nops: {follow: {kind: stream}, lines: {args: \"{file n}\", doc: last lines}}").unwrap();
        assert_eq!(ok.run, Some(vec!["python3".to_string(), "tail.py".to_string()]));
        assert_eq!(ok.ops, [("follow".into(), "stream".into(), "".into(), "".into()), ("lines".into(), "call".into(), "{file n}".into(), "last lines".into())]);
        assert_eq!(src("run: bin/tail").unwrap().run, Some(vec!["bin/tail".to_string()]));
        // A map by platform: only this one's is used, but each is checked.
        let by = src("run: {linux: bin/tail, macos: bin/tail-mac, windows: bin/tail.exe}").unwrap();
        assert!(by.run.unwrap()[0].starts_with("bin/tail"));
        assert_eq!(src("run: {plan9: x}").unwrap_err(), "plugins/tail/plugin.yaml: run: has \"plan9\"; its platforms are linux, macos and windows");
        assert!(src("run: {linux: ../x}").unwrap_err().contains("outside the plugin's folder"));
        for bad in ["run: /usr/bin/python3", "run: ../tail", "run: [\"a/../../b\"]", "run: \"C:\\\\x.exe\""] {
            assert!(src(bad).unwrap_err().contains("outside the plugin's folder"), "{bad}");
        }
        assert!(src("ops: {}").unwrap_err().contains("needs run:"));
        assert!(src("run: []").unwrap_err().contains("names no program"));
        assert!(src("run: 3").unwrap_err().contains("run: expected text, a list of text, or a map from platform"));
        assert!(src("run: x\nops: {a: {kind: poll}}").unwrap_err().contains("call or stream"));
        assert!(src("run: x\nops: [a]").unwrap_err().contains("ops: invalid type: a list, expected a map"));
        // check() takes kind: source and checks run:; other kinds warn about one.
        assert_eq!(check("tail", &yaml("kind: source\nrun: x")).unwrap().0["kind"], "source");
        assert!(check("tail", &yaml("kind: source")).unwrap_err().contains("needs run:"));
        assert!(check("tail", &yaml("run: x")).unwrap().1[0].contains("add kind: source"));
    }

    #[test]
    fn wasm_plugins_name_their_module_and_functions() {
        let (m, w) = check("noise", &yaml("kind: wasm\nfunctions: [fbm, grid_near]\n")).unwrap();
        assert_eq!(m["kind"], "wasm");
        assert!(w.is_empty(), "{w:?}");
        let got = wasm_plugins(&[
            ("noise".into(), "kind: wasm\nfunctions: [fbm, grid_near]\n".into()),
            ("geo".into(), "kind: wasm\nmodule: bin/geo.wasm\nfunctions:\n  hull: {args: points, doc: Convex hull}\n".into()),
            ("trail".into(), "kind: ys\n".into()),
            ("bad".into(), "kind: wasm\n".into()),
        ]);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].1.module, "noise.wasm");
        let names: Vec<_> = got[0].1.functions.iter().map(|f| (f.export.as_str(), f.name.as_str())).collect();
        assert_eq!(names, [("fbm", "noise-fbm"), ("grid_near", "noise-grid-near")]);
        assert_eq!(got[1].1.module, "bin/geo.wasm");
        assert_eq!((got[1].1.functions[0].args.as_str(), got[1].1.functions[0].doc.as_str()), ("points", "Convex hull"));
        for (bad, says) in [
            ("kind: wasm\n", "needs functions:"),
            ("kind: wasm\nfunctions: [gay_call]\n", "not gay_"),
            ("kind: wasm\nfunctions: [\"a b\"]\n", "function's name"),
            ("kind: wasm\nfunctions: [a_b, a-b]\n", "both called noise-a-b"),
            ("kind: wasm\nfunctions: [f]\nmodule: ../x.wasm\n", "module:"),
            ("kind: wasm\nfunctions: {f: 3}\n", "wants a map"),
        ] {
            let e = check("noise", &yaml(bad)).unwrap_err();
            assert!(e.contains(says), "{bad}: {e}");
        }
        let (_, w) = check("trail", &yaml("functions: [f]\n")).unwrap();
        assert!(w[0].contains("add kind: wasm"), "{w:?}");
    }

    #[test]
    fn wasm_functions_have_stubs_for_code_analysis() {
        let m = "kind: wasm\nfunctions:\n  fbm:\n    args: x y octaves\n    doc: Fractal noise\n  hull: {args: \"points...\"}\n";
        let got = wasm_stubs(&[("noise".into(), m.into()), ("trail".into(), "kind: ys\n".into())]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "plugins/noise/noise.wasm.ys");
        assert_eq!(got[0].1, "!ys-0\n# Fractal noise\ndefn noise-fbm(x y octaves): nil\ndefn noise-hull(& args): nil\n");
    }

    #[test]
    fn required_plugins_must_be_there() {
        let have = ["math".to_string(), "trail".to_string()];
        let ms = [("trail".to_string(), yaml("requires: [math]"))];
        let (info, _) = check_all(&ms, &have).unwrap();
        assert_eq!(info["trail"]["requires"], json!(["math"]));
        let ms = [("trail".to_string(), yaml("requires: [math, noise]"))];
        let e = check_all(&ms, &have).unwrap_err();
        assert!(e.contains("needs the plugin noise") && e.contains("plugins/noise"), "{e}");
    }

    /// A plugin that names itself in `requires:` is refused by `check`, not
    /// later as a loop by `check_all` (the plugin-manifest fuzz case's seed).
    #[test]
    fn a_plugin_cant_require_itself() {
        let e = check("trail", &yaml("requires: [trail]")).unwrap_err();
        assert!(e.contains("can't require itself"), "{e}");
    }

    #[test]
    fn requires_lists_are_found_in_source() {
        assert_eq!(requires_in_source("  requires: [physics, hex]\n"), ["physics", "hex"]);
        assert_eq!(requires_in_source("=>:: {title: X, requires: [\"hex\" 'grid']}"), ["hex", "grid"]);
        assert_eq!(requires_in_source("hash-map(\"requires\" [\"hex\"])"), ["hex"]);
        assert!(requires_in_source("requires:\n  - hex\n").is_empty());
        assert!(requires_in_source("# requires something").is_empty());
        let pk: &[(&str, &str, &str)] = &[("hex", "05-hex.ys", ""), ("hex", "plugin.yaml", "requires: [grid]"), ("grid", "a.ys", "")];
        let none: Vec<String> = Vec::new();
        assert_eq!(wanted("requires: [hex, physics]", &[], pk), (none.clone(), vec!["grid".to_string(), "hex".to_string()]));
        // The game's own grid stands in for the built-in one.
        let own = [("grid".to_string(), None)];
        assert_eq!(wanted("requires: [hex]", &own, pk), (vec!["grid".to_string()], vec!["hex".to_string()]));
        assert_eq!(wanted("requires: [physics]", &own, pk), (none.clone(), none.clone()));
        // A folder nothing requires doesn't load; its own requires bring theirs.
        let own = [("trail".to_string(), Some("requires: [math, hex]".to_string())), ("math".to_string(), None), ("idle".to_string(), None)];
        assert_eq!(wanted("requires: [trail]", &own, pk), (vec!["math".to_string(), "trail".to_string()], vec!["grid".to_string(), "hex".to_string()]));
        // plugins/* turns on every folder (the editor).
        assert_eq!(wanted("requires: [plugins/*]", &own, &[]).0, ["idle", "math", "trail"]);
    }

    #[test]
    fn builtin_code_and_lint_files() {
        let pk: &[(&str, &str, &str)] = &[("hex", "05-hex.ys", "defn hex-a(): 1"), ("hex", FILE, "name: hex"), ("yarn", "10-yarn.ys", "y")];
        let mut files = vec![("main.ys".to_string(), "defn config():: {requires: [hex]}".to_string())];
        assert_eq!(add_builtin_texts(&mut files, &[], pk), ["hex"]);
        assert_eq!(files[1], ("plugins/hex/05-hex.ys".to_string(), "defn hex-a(): 1".to_string()));
        assert_eq!(files.len(), 2);
        // The game's own plugins/hex wins.
        let mut own = vec![("main.ys".to_string(), "requires: [hex]".to_string()), ("plugins/hex/a.ys".to_string(), String::new())];
        assert!(add_builtin_texts(&mut own, &[], pk).is_empty());
        assert_eq!(own.len(), 2);
        // A plugin folder config doesn't require is left out.
        let mut idle = vec![("main.ys".to_string(), "requires: []".to_string()), ("plugins/idle/a.ys".to_string(), String::new())];
        add_builtin_texts(&mut idle, &[], pk);
        assert_eq!(idle.len(), 1);
        // One a required plugin requires, from its manifest, is kept.
        let mut dep = vec![("main.ys".to_string(), "requires: [trail]".to_string()), ("plugins/trail/a.ys".to_string(), String::new()), ("plugins/geom/b.ys".to_string(), String::new())];
        add_builtin_texts(&mut dep, &[("trail".to_string(), "requires: [geom]".to_string())], pk);
        assert_eq!(dep.len(), 3);
        let lint: &[(&str, &str, &str)] = &[("hex", "lint.yaml", "rules: {}"), ("hex", "lint/odd.ys", "defn odd(m): nil"), ("yarn", "lint.yaml", "x")];
        let got = builtin_lint(&["hex".to_string()], lint);
        assert_eq!(got, [("hex".to_string(), Some("rules: {}"), vec![("hex/lint/odd.ys".to_string(), "defn odd(m): nil")])]);
        assert_eq!(names(["plugins/hex/a.ys", "plugins/b/x.ys"]), ["b", "hex"]);
    }

    #[test]
    fn plugins_load_after_what_they_require() {
        let names: Vec<String> = ["auth", "html", "rate-limit", "session", "template"].map(String::from).to_vec();
        let deps = deps_of(&[
            ("auth".into(), "requires: [session, rate-limit]".into()),
            ("html".into(), "requires: [template]".into()),
            ("session".into(), "".into()),
        ]);
        assert_eq!(plugin_order(&names, &deps).unwrap(), ["rate-limit", "session", "auth", "template", "html"]);
        // A name not among them is left out; a cycle is the error.
        assert_eq!(plugin_order(&["html".to_string()], &deps).unwrap(), ["html"]);
        let cyc = deps_of(&[("a".into(), "requires: [b]".into()), ("b".into(), "requires: [c]".into()), ("c".into(), "requires: [a]".into())]);
        let e = plugin_order(&["a".into(), "b".into(), "c".into()], &cyc).unwrap_err();
        assert!(e.contains("a -> b -> c -> a"), "{e}");
        // Sources: plugins in that order, each by file name, then src/; the
        // editor (plugins/* in requires) keeps file-name order.
        let files: Vec<String> = ["src/00-game.ys", "plugins/html/01-html.ys", "plugins/template/90-t.ys", "plugins/template/10-t.ys"].map(String::from).to_vec();
        let ms = [("html".to_string(), "requires: [template]".to_string())];
        let want = ["plugins/template/10-t.ys", "plugins/template/90-t.ys", "plugins/html/01-html.ys", "src/00-game.ys"];
        assert_eq!(in_load_order(&files, &ms, "requires: [html]"), want);
        let want = ["src/00-game.ys", "plugins/html/01-html.ys", "plugins/template/10-t.ys", "plugins/template/90-t.ys"];
        assert_eq!(in_load_order(&files, &ms, "requires: [plugins/*]"), want);
    }

    #[test]
    fn resolve_says_who_asked_for_each_plugin() {
        let own = [("trail".to_string(), Some("requires: [geom]".to_string())), ("geom".to_string(), None), ("idle".to_string(), None)];
        let packages: &[(&str, &str, &str)] = &[("hex", FILE, "requires: [geom]")];
        let r = resolve("defn config():: {requires: [trail, hex]}", &own, packages);
        assert_eq!((r.local.clone(), r.builtin.clone()), (vec!["geom".to_string(), "trail".to_string()], vec!["hex".to_string()]));
        let by = |n: &str| r.by.iter().find(|(p, _)| p == n).map(|(_, b)| b.clone()).unwrap_or_default();
        assert_eq!(by("trail"), [BY_GAME]);
        assert_eq!(by("geom"), ["trail", "hex"]);
    }

    #[test]
    fn a_required_plugin_can_need_a_version() {
        let have = ["math".to_string(), "trail".to_string()];
        let needs = |v: &str| ("trail".to_string(), yaml(&format!("requires: [{{name: math, version: \"{v}\"}}]")));
        let math = |v: &str| ("math".to_string(), yaml(&format!("version: \"{v}\"")));
        let (info, _) = check_all(&[needs("1.2"), math("1.3.0")], &have).unwrap();
        assert_eq!(info["trail"]["requires"], json!(["math"]));
        let e = check_all(&[needs("1.4"), math("1.3")], &have).unwrap_err();
        assert!(e.contains("trail needs 1.4 or newer") && e.contains("plugins/math is version 1.3"), "{e}");
        let e = check_all(&[needs("1.0")], &have).unwrap_err();
        assert!(e.contains("without a version"), "{e}");
        assert!(check("trail", &yaml("requires: [{version: \"1.0\"}]")).unwrap_err().contains("needs a name"));
        assert!(check("trail", &yaml("requires: [{name: m, version: \"x\"}]")).unwrap_err().contains("version should be"));
    }

    #[test]
    fn exports_must_be_paths() {
        assert!(check("ui", &yaml("exports: [buttons/**, click]\n")).is_ok());
        assert!(check("ui", &yaml("exports: buttons\n")).unwrap_err().contains("exports: invalid type: text \"buttons\", expected a list, like [a, b]"));
    }

    #[test]
    fn renamed_maps_old_paths_to_new_ones() {
        let (m, _) = check("ui", &yaml("renamed: {buttons/blue: ui/blue}\n")).unwrap();
        assert_eq!(m["renamed"], json!({"buttons/blue": "ui/blue"}));
        let e = |s: &str| check("ui", &yaml(s)).unwrap_err();
        assert!(e("renamed: [a]").contains("renamed: invalid type: a list, expected a map"), "{}", e("renamed: [a]"));
        assert!(e("renamed: {a: ../b}").contains("inside the package"));
        assert!(e("renamed: {a: 3}").contains("inside the package"));
        assert!(e("renamed: {a: a}").contains("inside the package"));
        // Chains go to the latest path; loops are an error.
        assert_eq!(renamed_of("f", Some(&yaml("{a: b, b: c, c: d}"))).unwrap(), [("a".into(), "d".into()), ("b".into(), "d".into()), ("c".into(), "d".into())]);
        assert!(e("renamed: {a: b, b: a}").contains("a -> b -> a goes in a circle"), "{}", e("renamed: {a: b, b: a}"));
        assert!(e("renamed: {x: a, a: b, b: c, c: a}").contains("goes in a circle"));
        let r = renames(&[("ui".into(), "renamed: {a: b}\n".into()), ("bad".into(), "renamed: 3\n".into())]);
        assert_eq!(r, [("ui".to_string(), "a".to_string(), "b".to_string())]);
    }

    #[test]
    fn an_assets_plugin_has_no_code() {
        let ui = ("ui".to_string(), "kind: assets\nversion: \"1.0\"\n".to_string());
        // Only a manifest (and the pack's files, which aren't sources): fine.
        let s = setup(&["main.ys".into()], std::slice::from_ref(&ui), &[]).unwrap();
        assert_eq!(s.names, ["ui"]);
        // A .ys file in it is refused, naming the file.
        let e = setup(&["plugins/ui/skin.ys".into()], std::slice::from_ref(&ui), &[]).err().unwrap();
        assert!(e.contains("plugins/ui/skin.ys") && e.contains("kind: assets") && e.contains("plugins/ui/plugin.yaml"), "{e}");
        // Another plugin's code is fine, and a kind: ys plugin may carry assets.
        let trail = ("trail".to_string(), "kind: ys\n".to_string());
        assert!(setup(&["plugins/trail/t.ys".into(), "plugins/uix/a.ys".into()], &[ui, trail], &[]).is_ok());
    }

    #[test]
    fn the_line_names_plugins_and_manifests() {
        let names = names(["src/a.ys", "plugins/b/x.ys", "plugins/a/plugin.yaml", "plugins/b/y.ys"]);
        assert_eq!(names, ["a", "b"]);
        let l = line(&names, &json!({"a": {"name": "a"}}));
        assert_eq!(l, "engine-plugins =:: [\"a\",\"b\"]\nengine-plugin-info =:: {\"a\":{\"name\":\"a\"}}\n");
        let l = line(&["a\u{85}b\u{7f}\u{2028}[*$".into()], &json!({}));
        assert_eq!(l, "engine-plugins =:: [\"a\\u0085b\\u007f\\u2028[*$\"]\nengine-plugin-info =:: {}\n");
    }

    #[test]
    fn config_settings_for_a_missing_plugin_warn() {
        let have = ["trail".to_string()];
        assert!(config_warnings(&json!({"width": 3}), &have).is_empty());
        assert!(config_warnings(&json!({"plugins": {"trail": {"len": 3}}}), &have).is_empty());
        let w = config_warnings(&json!({"plugins": {"trail": {}, "trial": {}}}), &have);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("no plugin trial"), "{w:?}");
        assert!(config_warnings(&json!({"plugins": [1]}), &have).is_empty());
    }

    #[test]
    fn unknown_keys_are_kept_not_refused() {
        // Stability rule 4: a newer manifest still loads, and the game sees its keys.
        let (m, w) = check("trail", &yaml("interface: {a: 1}\ncapabilities: [x]\nfuture: 3\n")).unwrap();
        assert!(w.is_empty(), "{w:?}");
        assert_eq!((m["interface"]["a"].clone(), m["future"].clone()), (json!(1), json!(3)));
        // Also inside a source plugin's ops and a wasm plugin's functions.
        assert_eq!(source_of("f", yaml("run: x\nops: {a: {kind: call, later: 1}}").as_object().unwrap()).unwrap().ops.len(), 1);
        assert!(wasm_of("n", "f", yaml("functions: {fbm: {args: x, later: 1}}").as_object().unwrap()).is_ok());
    }

    #[test]
    fn wrong_types_say_the_key_what_it_wants_and_what_it_got() {
        let e = |s: &str| check("trail", &yaml(s)).unwrap_err();
        let f = "plugins/trail/plugin.yaml";
        let req = "expected a plugin name like trail, or a map like {name: trail, version: \"1.2\"} (the version in quotes)";
        let prefix = "expected a name like trail, or a list of names";
        assert_eq!(e("name: 5"), format!("{f}: name: invalid type: integer `5`, expected text"));
        assert_eq!(e("name: other"), format!("{f}: name is \"other\", but the plugin's folder is plugins/trail: the two must match"));
        assert_eq!(e("id: [a]"), format!("{f}: id: invalid type: a list, expected text"));
        assert_eq!(e("id: bogay.dev/other"), format!("{f}: id is bogay.dev/other, but the plugin's folder is plugins/trail: the part after / is the folder's name"));
        assert_eq!(e("version: 1.2"), format!("{f}: version: invalid type: floating point `1.2`, expected text in quotes, like \"1.0\""));
        assert_eq!(e("description: {a: 1}"), format!("{f}: description: invalid type: a map, expected text"));
        assert_eq!(e("kind: [ys]"), format!("{f}: kind: invalid type: a list, expected text"));
        assert_eq!(e("requires: {a: 1}"), format!("{f}: requires: invalid type: a map, expected a list, like [a, b]"));
        assert_eq!(e("requires: [[a]]"), format!("{f}: requires[0]: {req}"));
        assert_eq!(e("requires: [3]"), format!("{f}: requires[0]: {req}"));
        assert_eq!(e("requires: [{name: a, version: 1.2}]"), format!("{f}: requires[0]: {req}"));
        assert_eq!(e("requires: [{name: 3}]"), format!("{f}: requires[0]: {req}"));
        assert_eq!(e("requires: [{version: \"1.2\"}]"), format!("{f}: requires: each map needs a name, like {{name: trail, version: \"1.2\"}}"));
        assert_eq!(e("renamed: 3"), format!("{f}: renamed: invalid type: integer `3`, expected a map"));
        assert_eq!(e("prefix: 3"), format!("{f}: prefix: {prefix}"));
        assert_eq!(e("prefix: [a, 3]"), format!("{f}: prefix: {prefix}"));
        assert_eq!(e("prefix: []"), format!("{f}: prefix should be a name or a list of names, like prefix: trail, got []"));
        assert_eq!(e("license_file: [x]"), format!("{f}: license_file: invalid type: a list, expected text"));
        assert_eq!(e("exports: [3]"), format!("{f}: exports[0]: invalid type: integer `3`, expected text"));
        // A list is not a map, though serde reads a struct from either.
        assert_eq!(e("requires: [[a, \"1.0\"]]"), format!("{f}: requires[0]: {req}"));
        assert_eq!(e("kind: source\nrun: x\nops: {a: [call]}"), format!("{f}: ops: a wants a map like {{kind: call, args: \"repo\", doc: \"...\"}}"));
        assert_eq!(e("kind: source\nrun: x\nops: {a: [call]}"), e("kind: source\nrun: x\nops: {a: x}"));
        assert_eq!(e("kind: source\nrun: x\nops: {a: {kind: 3}}"), format!("{f}: ops.a.kind: invalid type: integer `3`, expected text"));
        assert_eq!(e("kind: source\nrun: x\nops: {a: {kind: poll}}"), format!("{f}: ops: a: kind is call or stream, not \"poll\""));
        assert_eq!(e("kind: source\nrun: {linux: [x, 3]}"), format!("{f}: run.linux: expected text, or a list of text, like [python3, tail.py]"));
        assert_eq!(e("kind: wasm\nmodule: 3\nfunctions: [a]"), format!("{f}: module: invalid type: integer `3`, expected text"));
        assert_eq!(e("kind: wasm\nfunctions: 3"), format!("{f}: functions: expected a list of names, like [fbm], or a map from name to {{args, doc}}"));
        assert_eq!(e("kind: wasm\nfunctions: [3]"), format!("{f}: functions: expected a list of names, like [fbm], or a map from name to {{args, doc}}"));
        assert_eq!(e("kind: wasm\nfunctions: {a: 3}"), format!("{f}: functions: a wants a map like {{args: \"x y\", doc: \"...\"}}, got 3"));
        assert_eq!(e("kind: wasm\nfunctions: {a: [x]}"), e("kind: wasm\nfunctions: {a: 3}").replace("got 3", "got [\"x\"]"));
    }

    #[test]
    fn keys_with_two_shapes_take_both() {
        let ok = |s: &str| check("trail", &yaml(s)).unwrap().0;
        // requires: names, full ids and maps in one list.
        let m = ok("requires: [a, bogay.dev/b, {name: c, version: \"1.2\"}, {name: d}]");
        assert_eq!(m["requires"], json!(["a", "b", "c", "d"]));
        let r = requires_with_ids("f", Some(&yaml("[a, bogay.dev/b, {name: c, version: \"1.2\"}]"))).unwrap();
        assert_eq!(r, [("a".into(), None, None), ("b".into(), None, Some("bogay.dev/b".into())), ("c".into(), Some("1.2".into()), None)]);
        // prefix: one name or a list.
        assert_eq!(prefix_of("f", "trail", Some(&json!("t"))).unwrap(), ["t"]);
        assert_eq!(prefix_of("f", "trail", Some(&json!(["t", "tr"]))).unwrap(), ["t", "tr"]);
        assert_eq!(prefix_of("f", "trail", None).unwrap(), ["trail"]);
        // run: a name, a list, or a map by platform to either.
        let run = |s: &str| source_of("f", yaml(s).as_object().unwrap()).unwrap().run;
        assert_eq!(run("run: tail"), Some(vec!["tail".into()]));
        assert_eq!(run("run: [python3, tail.py]"), Some(vec!["python3".into(), "tail.py".into()]));
        let here = std::env::consts::OS;
        assert_eq!(run(&format!("run: {{{here}: [a, b]}}")), Some(vec!["a".into(), "b".into()]));
        assert_eq!(run(&format!("run: {{{here}: tail}}")), Some(vec!["tail".into()]));
        // functions: names, or a map where an entry may be empty.
        let w = |s: &str| wasm_of("n", "f", yaml(s).as_object().unwrap()).unwrap().functions;
        assert_eq!(w("functions: [a_b, c]").iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["n-a-b", "n-c"]);
        let f = w("functions: {a: {args: x y, doc: d}, b: , c: {}}");
        assert_eq!((f[0].args.as_str(), f[0].doc.as_str(), f[1].args.as_str(), f[2].name.as_str()), ("x y", "d", "", "n-c"));
        // ops: an entry may be empty, and args/doc that aren't text read as "".
        let o = source_of("f", yaml("run: x\nops: {a: , b: {kind: stream, args: 3, doc: hi}}").as_object().unwrap()).unwrap().ops;
        assert_eq!(o, [("a".into(), "call".into(), "".into(), "".into()), ("b".into(), "stream".into(), "".into(), "hi".into())]);
    }
}
