//! `gay sbom`: a CycloneDX software bill of materials (SBOM) for a
//! game, or for the engine itself (docs/plugins.md, "SBOM").
//!
//! A game's SBOM lists what it is made of: GAY Engine (with the third-party
//! crates and files it is built from, from notices.yaml), and every plugin
//! the game loads (its own `plugins/<name>/` folders, the built-in plugins
//! and the native plugins it requires), each with its version, licence,
//! package URL (purl, crates/gay-formats/src/package.rs `purl`), kind and the hash of its files,
//! and the `.wasm` modules and source programs inside them with theirs.
//! `dependencies` says who requires what. `gay bundle` puts one in
//! every bundle as `sbom.cdx.json`, and the Release: publish workflow attaches the
//! engine's own (`--engine`).
//!
//! The same files give the same SBOM: there is no timestamp, and the serial
//! number comes from the content.

use gay_formats::package;
use gay_formats::plugin_manifest as pm;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Map, Value};
use std::path::Path;

/// The CycloneDX version written.
pub const SPEC_VERSION: &str = "1.6";

/// The engine's bom-ref.
const ENGINE_REF: &str = "gay-engine";

const USAGE: &str = "usage: gay sbom <game-dir> [--web] [--out FILE]\n       gay sbom --engine [--web] [--out FILE]\n  \
    a CycloneDX JSON SBOM of a game (its plugins and the engine) or of the engine alone;\n  \
    --web: the browser module's crates in place of this binary's";

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let (mut web, mut engine, mut out, mut dir) = (false, false, None, None);
    let mut args = args;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--web" => web = true,
            "--engine" => engine = true,
            "--out" => out = Some(args.next().ok_or_else(|| anyhow!("--out needs a file\n{USAGE}"))?),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            a if a.starts_with('-') => bail!("unknown option {a}\n{USAGE}"),
            a if dir.is_none() => dir = Some(a.to_string()),
            a => bail!("one game at a time, got {a} too\n{USAGE}"),
        }
    }
    let bom = match (engine, dir) {
        (true, None) => engine_sbom(web),
        (false, Some(d)) => game_sbom(Path::new(&d), web, None)?,
        (true, Some(_)) => bail!("--engine is the engine alone: no game folder\n{USAGE}"),
        (false, None) => bail!("{USAGE}"),
    };
    let text = text(&bom);
    match out {
        Some(f) => std::fs::write(&f, text).map_err(|e| anyhow!("writing {f}: {e}"))?,
        None => print!("{text}"),
    }
    Ok(())
}

/// The SBOM as the file holds it: pretty JSON and a newline.
pub fn text(bom: &Value) -> String {
    format!("{}\n", serde_json::to_string_pretty(bom).unwrap_or_default())
}

/// The engine alone: GAY Engine and what it is built from.
pub fn engine_sbom(web: bool) -> Value {
    let mut engine = engine_component(web, None);
    let crates = engine.as_object_mut().and_then(|m| m.remove("components")).unwrap_or(Value::Array(vec![]));
    let refs: Vec<Value> = crates.as_array().into_iter().flatten().filter_map(|c| c.get("bom-ref").cloned()).collect();
    finish(engine, crates.as_array().cloned().unwrap_or_default(), vec![json!({"ref": ENGINE_REF, "dependsOn": refs})])
}

/// The game in `dir`: the plugins it loads and the engine (`web`: the
/// browser module's crates). `notices` is the notices.yaml text to take the
/// engine's crates from (a bundle's, for the system its engine is for); None
/// is this binary's own.
pub fn game_sbom(dir: &Path, web: bool, notices: Option<&str>) -> Result<Value> {
    if !dir.join("main.ys").is_file() {
        bail!("{}: no main.ys, so not a game folder", dir.display());
    }
    let disk = gay_core::platform::Native;
    let main = std::fs::read_to_string(dir.join("main.ys"))?;
    let r = gay_core::game::resolved_plugins(&disk, dir);
    let lock = match std::fs::read_to_string(dir.join(package::LOCK_FILE)) {
        Ok(t) => package::parse_lock(&t).map_err(|e| anyhow!("{e}"))?,
        Err(_) => package::Lock::default(),
    };
    let name = dir.canonicalize().ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "game".into());
    let mut components = vec![engine_component(web, notices)];
    let mut deps: Vec<Value> = Vec::new();
    let mut game_deps = vec![Value::from(ENGINE_REF)];
    // Every plugin it loads, with what each requires.
    let mut plugins: Vec<(String, Option<String>, Value)> = Vec::new();
    for n in &r.local {
        let (c, m) = local_plugin(dir, n, lock.packages.get(n))?;
        plugins.push((n.clone(), m, c));
    }
    for n in &r.builtin {
        let m = gay_core::game::PACKAGES.iter().find(|(p, f, _)| p == n && *f == pm::FILE).map(|(_, _, t)| t.to_string());
        let v = m.as_deref().and_then(|t| pm::parse(n, t).ok());
        let mut c = plugin_component(n, v.as_ref(), "built-in");
        c["purl"] = gay_core::fs_check::builtin_purl(n, str_of(v.as_ref(), "version")).into();
        plugins.push((n.clone(), m, c));
    }
    let natives = gay_ys_host::plugins::all();
    for n in pm::requires_in_source(&main) {
        if let Some(p) = natives.iter().find(|p| p.name() == n) {
            let info = gay_ys_host::plugins::info(*p);
            let mut c = plugin_component(&n, Some(&info), "native");
            c["purl"] = gay_core::fs_check::builtin_purl(&n, str_of(Some(&info), "version")).into();
            if !plugins.iter().any(|(p, _, _)| *p == n) {
                plugins.push((n.clone(), None, c));
            }
        }
    }
    let loaded: Vec<&str> = plugins.iter().map(|(n, _, _)| n.as_str()).collect();
    for (n, manifest, c) in plugins.iter() {
        let reqs = manifest
            .as_deref()
            .and_then(|t| pm::parse(n, t).ok())
            .and_then(|v| pm::requires_of(n, v.get("requires")).ok())
            .unwrap_or_default();
        let on: Vec<Value> = reqs.iter().filter(|(d, _)| loaded.contains(&d.as_str())).map(|(d, _)| Value::from(plugin_ref(d))).collect();
        deps.push(json!({"ref": plugin_ref(n), "dependsOn": on}));
        if r.by.iter().any(|(p, by)| p == n && by.iter().any(|b| b == pm::BY_GAME)) || natives.iter().any(|p| p.name() == n) {
            game_deps.push(plugin_ref(n).into());
        }
        components.push(c.clone());
    }
    let game = json!({
        "type": "application",
        "bom-ref": format!("game:{name}"),
        "name": name,
        "properties": [{"name": "gay:requires", "value": pm::requires_in_source(&main).join(", ")}],
    });
    deps.insert(0, json!({"ref": format!("game:{name}"), "dependsOn": game_deps}));
    deps.insert(1, json!({"ref": ENGINE_REF, "dependsOn": []}));
    Ok(finish(game, components, deps))
}

/// A bom-ref for the plugin `name`.
fn plugin_ref(name: &str) -> String {
    format!("plugin:{name}")
}

fn str_of<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a str> {
    v.and_then(|v| v.get(k)).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// A plugin as a component, from its manifest (or a native plugin's info):
/// name, version, licence, description, and its kind and where it is from
/// (`from`: local, package, built-in, native) as properties.
fn plugin_component(name: &str, m: Option<&Value>, from: &str) -> Value {
    let mut c = Map::new();
    c.insert("type".into(), "library".into());
    c.insert("bom-ref".into(), plugin_ref(name).into());
    c.insert("name".into(), name.into());
    if let Some(v) = str_of(m, "version") {
        c.insert("version".into(), v.into());
    }
    if let Some(d) = str_of(m, "description") {
        c.insert("description".into(), d.into());
    }
    if let Some(l) = str_of(m, "license") {
        c.insert("licenses".into(), json!([{"expression": l}]));
    }
    let kind = str_of(m, "kind").unwrap_or("ys");
    c.insert("properties".into(), json!([{"name": "gay:kind", "value": kind}, {"name": "gay:from", "value": from}]));
    Value::Object(c)
}

/// The game's own `plugins/<name>/`: its files' hash, its purl (from the
/// lock when `pkg` installed it), and the `.wasm` module or source program
/// files in it as components of their own. Gives the manifest's text too.
fn local_plugin(dir: &Path, name: &str, entry: Option<&package::Entry>) -> Result<(Value, Option<String>)> {
    let folder = dir.join("plugins").join(name);
    let files = crate::pkg::read_tree(&folder)?;
    let manifest = files.iter().find(|(p, _)| p == pm::FILE).map(|(_, b)| String::from_utf8_lossy(b).into_owned());
    let v = manifest.as_deref().and_then(|t| pm::parse(name, t).ok());
    let mut c = plugin_component(name, v.as_ref(), if entry.is_some() { "package" } else { "local" });
    let hash = package::tree_hash(&files);
    c["hashes"] = json!([{"alg": "SHA-256", "content": hex_of(&hash)}]);
    let purl = match entry {
        Some(e) => e.purl.clone().unwrap_or_else(|| package::purl(name, e, None)),
        None => package::purl_text("generic", &[], name, str_of(v.as_ref(), "version"), &[], ""),
    };
    c["purl"] = purl.into();
    if let Some(e) = entry {
        let source = &e.source;
        let ty = if source.starts_with("git+") { "vcs" } else { "distribution" };
        c["externalReferences"] = json!([{"type": ty, "url": source}]);
        if let Some(p) = c["properties"].as_array_mut() {
            p.push(json!({"name": "gay:tree-hash", "value": hash}));
            p.push(json!({"name": "gay:resolved", "value": e.resolved}));
        }
    }
    // The files that run: a wasm module, a source plugin's program.
    let mut inner: Vec<String> = Vec::new();
    if let Some(Value::Object(m)) = &v {
        match str_of(v.as_ref(), "kind") {
            Some(pm::WASM) => inner.extend(pm::wasm_of(name, pm::FILE, m).ok().map(|w| w.module)),
            Some(pm::SOURCE) => inner.extend(pm::source_of(pm::FILE, m).ok().and_then(|s| s.run).unwrap_or_default()),
            _ => {}
        }
    }
    let mut parts = Vec::new();
    for f in inner {
        if let Some((_, b)) = files.iter().find(|(p, _)| *p == f) {
            parts.push(json!({
                "type": "file",
                "bom-ref": format!("{}/{f}", plugin_ref(name)),
                "name": format!("plugins/{name}/{f}"),
                "hashes": [{"alg": "SHA-256", "content": package::sha256_hex(b)}],
            }));
        }
    }
    if !parts.is_empty() {
        c["components"] = Value::Array(parts);
    }
    Ok((c, manifest))
}

/// A `sha256-<base64>` tree hash as hex, CycloneDX's form.
fn hex_of(hash: &str) -> String {
    use base64::Engine as _;
    let b = hash.strip_prefix("sha256-").and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()).unwrap_or_default();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// GAY Engine, with the third-party crates and files it is built from as
/// its components (notices.yaml: this binary's, or with `web` the browser
/// module's), or those of `notices` (a notices.yaml text) when given.
fn engine_component(web: bool, notices: Option<&str>) -> Value {
    let notices = gay_formats::load::load::<gay_formats::load::Yaml>(&notices.map_or_else(gay_core::fs_check::notices_base, str::to_string)).map(|y| y.0).unwrap_or(Value::Null);
    let section = &notices[if web { "web" } else { "native" }];
    let mut parts: Vec<Value> = Vec::new();
    for c in section["crates"].as_array().into_iter().flatten() {
        let (Some(n), Some(v)) = (c["name"].as_str(), c["version"].as_str()) else { continue };
        // One entry per crate and version (notices.yaml can list one twice).
        if parts.iter().any(|p| p["bom-ref"] == format!("crate:{n}@{v}").as_str()) {
            continue;
        }
        let mut m = Map::new();
        m.insert("type".into(), "library".into());
        m.insert("bom-ref".into(), format!("crate:{n}@{v}").into());
        m.insert("name".into(), n.into());
        m.insert("version".into(), v.into());
        m.insert("purl".into(), package::purl_text("cargo", &[], n, Some(v), &[], "").into());
        if let Some(l) = c["license"].as_str().filter(|l| !l.is_empty()) {
            m.insert("licenses".into(), json!([{"expression": l}]));
        }
        if let Some(r) = c["repository"].as_str().filter(|r| !r.is_empty()) {
            m.insert("externalReferences".into(), json!([{"type": "vcs", "url": r}]));
        }
        parts.push(Value::Object(m));
    }
    for o in section["other"].as_array().into_iter().flatten() {
        let Some(n) = o["name"].as_str() else { continue };
        parts.push(json!({"type": "file", "bom-ref": format!("file:{n}"), "name": n, "description": o["about"].as_str().unwrap_or("")}));
    }
    let target = section["target"].as_str().unwrap_or("");
    let mut props = vec![json!({"name": "gay:target", "value": target})];
    if let Some(l) = section["list-for"].as_str() {
        props.push(json!({"name": "gay:list-for", "value": l}));
    }
    json!({
        "type": "framework",
        "bom-ref": ENGINE_REF,
        "name": "GAY Engine",
        "version": gay_formats::version::VERSION,
        "licenses": [{"license": {"id": "MIT"}}],
        "purl": package::purl_text("github", &["bogay".into()], "ysengine", Some(&format!("v{}", gay_formats::version::VERSION)), &[], ""),
        "externalReferences": [{"type": "vcs", "url": "https://github.com/Bogay/ysengine"}],
        "properties": props,
        "components": parts,
    })
}

/// The whole document around `main` (what it describes), its
/// `components` and `dependencies`, with a serial number from the content.
fn finish(main: Value, components: Vec<Value>, deps: Vec<Value>) -> Value {
    let mut bom = json!({
        "bomFormat": "CycloneDX",
        "specVersion": SPEC_VERSION,
        "version": 1,
        "metadata": {
            "tools": {"components": [{"type": "application", "name": "gay-engine", "version": gay_formats::version::VERSION}]},
            "component": main,
        },
        "components": components,
        "dependencies": deps,
    });
    // A name-based UUID (version 8) from the content: the same files, the
    // same serial number.
    let h = package::sha256_hex(bom.to_string().as_bytes());
    let serial = format!("urn:uuid:{}-{}-8{}-{:x}{}-{}", &h[0..8], &h[8..12], &h[13..16], 8 | (u8::from_str_radix(&h[16..17], 16).unwrap_or(0) & 3), &h[17..20], &h[20..32]);
    bom["serialNumber"] = serial.into();
    bom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_sbom_lists_its_crates() {
        let b = engine_sbom(false);
        assert_eq!((b["bomFormat"].as_str(), b["specVersion"].as_str()), (Some("CycloneDX"), Some(SPEC_VERSION)));
        assert_eq!(b["metadata"]["component"]["version"], gay_formats::version::VERSION);
        let crates = b["components"].as_array().unwrap();
        assert!(crates.len() > 100, "{}", crates.len());
        let winit = crates.iter().find(|c| c["name"] == "winit").unwrap();
        assert!(winit["purl"].as_str().unwrap().starts_with("pkg:cargo/winit@"), "{winit}");
        assert!(winit["licenses"][0]["expression"].is_string());
        assert_eq!(b["dependencies"][0]["dependsOn"].as_array().unwrap().len(), crates.len());
        let web = engine_sbom(true);
        assert!(web["components"].as_array().unwrap().iter().any(|c| c["name"] == "wasm-bindgen"));
        // The same engine, the same document.
        assert_eq!(engine_sbom(false), b);
        let serial = b["serialNumber"].as_str().unwrap();
        assert!(serial.starts_with("urn:uuid:") && serial.len() == 45 && serial.as_bytes()[23] == b'8', "{serial}");
    }

    #[test]
    fn a_game_sbom_lists_its_plugins_and_what_requires_them() {
        let g = std::env::temp_dir().join(format!("gay-sbom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&g);
        std::fs::create_dir_all(g.join("plugins/trail")).unwrap();
        std::fs::create_dir_all(g.join("plugins/geom")).unwrap();
        std::fs::create_dir_all(g.join("plugins/spare")).unwrap();
        std::fs::write(g.join("main.ys"), "!ys-0\ndefn config()::\n  requires: [trail, spatial, physics]\n").unwrap();
        std::fs::write(g.join("plugins/trail/plugin.yaml"), "version: \"1.2\"\nlicense: MIT\nrequires: [geom, hex]\n").unwrap();
        std::fs::write(g.join("plugins/trail/05-trail.ys"), "!ys-0\n").unwrap();
        std::fs::write(g.join("plugins/geom/plugin.yaml"), "kind: wasm\nmodule: geom.wasm\nfunctions: [area]\n").unwrap();
        std::fs::write(g.join("plugins/geom/geom.wasm"), b"\0asm\x01\0\0\0").unwrap();
        std::fs::write(g.join("plugins/spare/plugin.yaml"), "version: \"1.0\"\n").unwrap();
        let b = game_sbom(&g, false, None).unwrap();
        let names: Vec<&str> = b["components"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
        assert_eq!(names, ["GAY Engine", "geom", "trail", "hex", "spatial"]);
        let c = |n: &str| b["components"].as_array().unwrap().iter().find(|c| c["name"] == n).unwrap().clone();
        let trail = c("trail");
        assert_eq!((trail["version"].as_str(), trail["purl"].as_str()), (Some("1.2"), Some("pkg:generic/trail@1.2")));
        assert_eq!(trail["licenses"][0]["expression"], "MIT");
        assert_eq!(trail["hashes"][0]["content"].as_str().unwrap().len(), 64);
        let geom = c("geom");
        assert_eq!(geom["components"][0]["name"], "plugins/geom/geom.wasm");
        assert_eq!(geom["components"][0]["hashes"][0]["content"], package::sha256_hex(b"\0asm\x01\0\0\0"));
        assert!(c("hex")["purl"].as_str().unwrap().starts_with("pkg:gay/hex@"));
        assert!(c("spatial")["properties"].to_string().contains("native"));
        let dep = |r: &str| b["dependencies"].as_array().unwrap().iter().find(|d| d["ref"] == r).unwrap()["dependsOn"].clone();
        let game = b["metadata"]["component"]["bom-ref"].as_str().unwrap().to_string();
        assert_eq!(dep(&game), json!(["gay-engine", "plugin:trail", "plugin:spatial"]));
        assert_eq!(dep("plugin:trail"), json!(["plugin:geom", "plugin:hex"]));
        assert_eq!(game_sbom(&g, false, None).unwrap(), b);
        std::fs::remove_dir_all(&g).unwrap();
    }
}
