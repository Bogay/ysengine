//! `gay doc`: a static HTML reference, in the spirit of rustdoc, built
//! from the comments in YAMLScript source.
//!
//! YS drops comments when it parses, so this reads the text itself. The
//! convention is the one the prelude already follows:
//!
//! - The `#` lines directly above a top-level `defn`, `defn-`, `defmacro`,
//!   `def`, `defshader`, `defshader-fn`, `defshader-vertex`, `defshader-glsl` or `name =:` (no blank line between) document it.
//!   Undocumented one-liners that directly follow another definition share
//!   its entry (`ease-in-sine`, `ease-out-sine`, ...).
//! - The first comment block in a file, when a blank line follows it, is the
//!   module's doc. A first line like `# ---- sprite: what it does ----` gives
//!   the module's one-line summary.
//! - A standalone block that starts with `# ---` (three or more dashes) opens
//!   a section; the definitions after it are listed under it.
//! - In doc text, lines indented by two or more spaces are code examples,
//!   `backticks` mark inline code, and names of documented definitions
//!   (`anim-frame`, `hit?`, `fx(...)`) become links.
//! - Names with `-impl-` in them and `defn-` functions are internal: left out
//!   unless `--private` is given.
//!
//! The prelude modules (and their guides in `docs/prelude/`) and the
//! built-in plugins (their `plugin.yaml`, README.md and guide in
//! `docs/plugins/`) are built into the binary, and so are the native
//! plugins' function lists; games and plugin folders are read from disk (a
//! game's `main.ys`, `src/*.ys` and plugins; a plugin's top-level `.ys`
//! files, `plugin.yaml` and README.md). A `kind: wasm` plugin's functions
//! and a `kind: source` plugin's operations come from its manifest.

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};


use std::path::{Path, PathBuf};

use gay_core::game::{PACKAGES, PRELUDE_DOCS};
use gay_formats::plugin_manifest as pm;
use gay_ys_host::plugins::NativePlugin;

/// Each built-in plugin's README.md and guide (`docs/plugins/<name>.md`),
/// from build/prelude.rs `plugin_docs`.
use gay_core::PLUGIN_DOCS;

const USAGE: &str = "usage: gay doc [<dir>|<plugin>...] [--out DIR] [--private] [--no-prelude] [--no-builtin] [--missing] [--json]
  Writes an HTML reference (default: out/doc) for the prelude, the built-in and
  native plugins, and the given game folders, plugin folders (a plugin.yaml or
  .ys files, no main.ys) and built-in or native plugins by name.
  --private      include internal definitions (-impl- names, defn-)
  --no-prelude   only what is named (no prelude, no built-in plugins)
  --no-builtin   leave out the built-in and native plugins not named
  --missing      list the public definitions that have no doc comment
  --json         print what the pages are made from (packages, modules,
                 definitions, guides) as JSON instead of writing them";

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let mut dirs = vec![];
    let mut out = PathBuf::from("out/doc");
    let mut private = false;
    let mut prelude = true;
    let mut builtins = true;
    let mut missing = false;
    let mut json_out = false;
    let mut it = args;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = it.next().context(USAGE)?.into(),
            "--private" => private = true,
            "--no-prelude" => prelude = false,
            "--no-builtin" => builtins = false,
            "--missing" => missing = true,
            "--json" => json_out = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            s if s.starts_with('-') => bail!("unknown argument {s}\n{USAGE}"),
            _ => dirs.push(a),
        }
    }
    // A name that isn't a folder here but is a built-in or native plugin's
    // documents that plugin.
    let engine_names = engine_plugin_names();
    let (named, folders): (Vec<String>, Vec<String>) = dirs.into_iter().partition(|d| !Path::new(d).exists() && engine_names.contains(d));
    let mut pkgs = vec![];
    if prelude {
        pkgs.push(prelude_package());
    }
    for n in &engine_names {
        if (prelude && builtins) || named.contains(n) {
            pkgs.push(engine_plugin(n));
        }
    }
    for d in &folders {
        let mut p = folder_package(Path::new(d))?;
        // Two folders with the same name (or one named like the prelude or a
        // built-in plugin) would write over each other's pages.
        let base = p.name.clone();
        let mut n = 2;
        while pkgs.iter().any(|q: &Package| q.name == p.name) {
            p.name = format!("{base}-{n}");
            n += 1;
        }
        pkgs.push(p);
    }
    if pkgs.is_empty() {
        bail!("nothing to document\n{USAGE}");
    }
    for p in &pkgs {
        for w in &p.warnings {
            eprintln!("warning: {w}");
        }
    }
    let site = Site::new(pkgs, private);
    if json_out {
        println!("{}", site.to_json());
        return Ok(());
    }
    site.write(&out)?;
    let (items, undoc) = site.counts();
    println!(
        "doc: {} packages, {} definitions ({} without docs) -> {}",
        site.pkgs.len(),
        items,
        undoc.len(),
        out.join("index.html").display()
    );
    if missing {
        for (pkg, file, line, name) in &undoc {
            if *line > 0 {
                println!("  {pkg}: {file}:{line}: {name}");
            } else {
                println!("  {pkg}: {file}: {name}");
            }
        }
    }
    Ok(())
}

/// The public definitions of the plugin in `dir` that have no doc comment,
/// as (file, line, name), for `gay pkg pack` and `publish` to warn about.
pub fn undocumented_in_plugin(dir: &Path) -> Result<Vec<(String, usize, String)>> {
    let site = Site::new(vec![plugin_folder_package(dir)?], false);
    Ok(site.counts().1.into_iter().map(|(_, f, l, n)| (f, l, n)).collect())
}

// ---------------------------------------------------------------- model

/// What a package is, which decides its page and what its names link to.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Kind {
    /// The prelude every game gets.
    Prelude,
    /// A game folder (main.ys).
    #[default]
    Game,
    /// A plugin folder on disk.
    Plugin,
    /// A built-in plugin (`plugins/<name>/` in the engine).
    BuiltIn,
    /// A native plugin with no YS half: Rust functions in the engine.
    Native,
}

#[derive(Debug, Default)]
pub struct Package {
    /// Url slug and display name: "prelude", the plugin's or the folder's name.
    pub name: String,
    pub kind: Kind,
    /// A plugin's manifest as `plugin-info` gives it (name, version, kind,
    /// requires, ...); a native plugin's says what the plugin says about
    /// itself, and a built-in plugin with a native half has that under
    /// `"native"`.
    pub manifest: Option<Value>,
    /// A plugin's README.md, shown on its page.
    pub readme: Option<String>,
    /// The README's folder (`plugins/hex`), which its relative links start from.
    pub readme_base: String,
    /// A built-in plugin's guide (`docs/plugins/<name>.md`), its own page.
    pub guide: Option<String>,
    pub modules: Vec<Module>,
    /// What reading it found wrong (a manifest that doesn't check), to print.
    pub warnings: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Module {
    /// Url slug: "sprite" for 70-sprite.ys, "main", "10-doc" for src/10-doc.ys.
    pub key: String,
    /// Path to show: "crates/gay-core/prelude/70-sprite.ys", "examples/games/snake/main.ys".
    pub file: String,
    /// One line: from the `# ---- name: summary ----` header, or the doc's first sentence.
    pub summary: String,
    pub doc: Vec<String>,
    pub sections: Vec<Section>,
    /// The file's text; empty for a module made from a manifest or a native
    /// plugin, which then has no source page.
    pub source: String,
    pub guide: Option<String>,
}

#[derive(Debug, Default)]
pub struct Section {
    pub title: Option<String>,
    pub doc: Vec<String>,
    pub groups: Vec<Group>,
}

/// One entry: a doc comment and the definitions it covers.
#[derive(Debug, Default)]
pub struct Group {
    pub doc: Vec<String>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    /// "fn", "macro", "value", "shader", or "source" for a source's
    /// operation (which is not a name to link to).
    pub kind: &'static str,
    /// What to show as the signature(s): one per arity.
    pub sigs: Vec<String>,
    /// 1-based line of the definition; 0 when it has no source line.
    pub line: usize,
    pub private: bool,
}

/// "sprite" for "70-sprite.ys": a file's stem without its number.
fn module_key(file: &str) -> &str {
    let stem = file.trim_end_matches(".ys");
    match stem.split_once('-') {
        Some((n, rest)) if n.chars().all(|c| c.is_ascii_digit()) => rest,
        _ => stem,
    }
}

/// Give each module a key of its own that no package page uses (`index`,
/// `guide`), so no page writes over another: a clash gets `-2`, `-3`, ...
fn unique_keys(modules: &mut [Module]) {
    let mut taken: Vec<String> = vec!["index".into(), "guide".into()];
    for m in modules.iter_mut() {
        let base = m.key.clone();
        let mut n = 2;
        while taken.contains(&m.key) {
            m.key = format!("{base}-{n}");
            n += 1;
        }
        taken.push(m.key.clone());
    }
}

fn prelude_package() -> Package {
    let modules = PRELUDE_DOCS
        .iter()
        .map(|(file, src, guide)| {
            let mut m = parse_module(module_key(file), &format!("crates/gay-core/prelude/{file}"), src);
            m.guide = guide.map(str::to_string);
            m
        })
        .collect();
    Package { name: "prelude".into(), kind: Kind::Prelude, modules, ..Default::default() }
}

/// The built-in plugins' and the native plugins' names, sorted.
fn engine_plugin_names() -> Vec<String> {
    let mut v: Vec<String> = gay_core::game::builtin_names().into_iter().map(str::to_string).collect();
    v.extend(gay_ys_host::plugins::names().into_iter().map(str::to_string));
    v.sort();
    v.dedup();
    v
}

fn native_plugin(name: &str) -> Option<&'static dyn NativePlugin> {
    gay_ys_host::plugins::all().iter().copied().find(|p| p.name() == name)
}

/// The built-in or native plugin `name` (one of [`engine_plugin_names`]): a
/// built-in plugin with a native half gets that as its `native` module.
fn engine_plugin(name: &str) -> Package {
    let native = native_plugin(name);
    if !PACKAGES.iter().any(|(p, _, _)| *p == name) {
        let n = native.expect("an engine plugin is built-in or native");
        return Package {
            name: name.into(),
            kind: Kind::Native,
            manifest: Some(gay_ys_host::plugins::info(n)),
            modules: vec![native_module(n, name)],
            ..Default::default()
        };
    }
    let files = PACKAGES
        .iter()
        .filter(|(p, f, _)| *p == name && f.ends_with(".ys"))
        .map(|(_, f, t)| (format!("plugins/{name}/{f}"), t.to_string()))
        .collect();
    let manifest = PACKAGES.iter().find(|(p, f, _)| *p == name && *f == pm::FILE).map(|(_, _, t)| *t);
    let mut p = plugin_package(name, &format!("plugins/{name}"), manifest, files, Kind::BuiltIn);
    if let Some((_, readme, guide)) = PLUGIN_DOCS.iter().find(|(p, _, _)| *p == name) {
        p.readme = readme.map(str::to_string);
        p.guide = guide.map(str::to_string);
    }
    if let Some(n) = native {
        p.modules.push(native_module(n, "native"));
        if let Some(m) = p.manifest.as_mut().and_then(Value::as_object_mut) {
            m.insert("native".into(), gay_ys_host::plugins::info(n));
        }
        unique_keys(&mut p.modules);
    }
    p
}

/// A native plugin's functions (and its source's operations) as a module.
fn native_module(n: &dyn NativePlugin, key: &str) -> Module {
    let groups = n
        .functions()
        .iter()
        .map(|f| Group {
            doc: f.doc.lines().map(str::to_string).collect(),
            items: vec![Item { name: f.name.into(), kind: "fn", sigs: vec![gay_ys_host::plugins::signature(f)], line: 0, private: false }],
        })
        .collect();
    let mut m = Module {
        key: key.into(),
        file: format!("native plugin {}", n.name()),
        summary: n.description().into(),
        sections: vec![Section { groups, ..Default::default() }],
        ..Default::default()
    };
    let ops: Vec<(String, String, String, String)> =
        n.source_ops().iter().map(|o| (o.name.to_string(), o.kind.name().to_string(), o.args.to_string(), o.doc.to_string())).collect();
    if !ops.is_empty() {
        m.sections.push(source_section(n.name(), &ops));
    }
    m.sections.retain(|s| !s.groups.is_empty());
    m
}

/// A source's operations ((name, call or stream, args, doc)) as a section:
/// each one with the call that asks for it (docs/prelude/source.md).
fn source_section(plugin: &str, ops: &[(String, String, String, String)]) -> Section {
    let groups = ops
        .iter()
        .map(|(op, kind, args, doc)| {
            let call = if kind == "stream" { "source-open" } else { "source-call" };
            let args = if args.is_empty() { String::new() } else { format!(" {args}") };
            Group {
                doc: doc.lines().map(str::to_string).collect(),
                items: vec![Item { name: op.clone(), kind: "source", sigs: vec![format!("{call}(\"{plugin}\" \"{op}\" id{args})")], line: 0, private: false }],
            }
        })
        .collect();
    Section {
        title: Some("source".into()),
        doc: vec![format!("Operations of the `{plugin}` source: ask with `source-call` (a call) or `source-open` (a stream).")],
        groups,
    }
}

/// A plugin: its `.ys` files ((path to show, text), in load order), its
/// manifest's text, and, for `kind: wasm` and `kind: source`, the functions
/// or operations the manifest lists. `dir` is the folder as shown.
fn plugin_package(name: &str, dir: &str, manifest: Option<&str>, files: Vec<(String, String)>, kind: Kind) -> Package {
    let mut p = Package { name: name.into(), kind, readme_base: dir.into(), ..Default::default() };
    for (shown, text) in files {
        let file = shown.rsplit('/').next().unwrap_or(&shown);
        let mut key = module_key(file).to_string();
        if p.modules.iter().any(|m| m.key == key) {
            key = file.trim_end_matches(".ys").to_string();
        }
        p.modules.push(parse_module(&key, &shown, &text));
    }
    unique_keys(&mut p.modules);
    let Some(text) = manifest else { return p };
    let raw = match pm::parse(name, text) {
        Ok(v) => v,
        Err(e) => {
            p.warnings.push(e);
            return p;
        }
    };
    let file = format!("{dir}/{}", pm::FILE);
    let m = match pm::check(name, &raw) {
        Ok((m, w)) => {
            p.warnings.extend(w);
            m
        }
        Err(e) => {
            p.warnings.push(e);
            raw
        }
    };
    if let Some(map) = m.as_object() {
        match map.get("kind").and_then(Value::as_str) {
            Some(pm::WASM) => match pm::wasm_of(name, &file, map) {
                Ok(spec) => {
                    let groups = spec
                        .functions
                        .iter()
                        .map(|f| Group {
                            doc: f.doc.lines().map(|l| l.trim_end().to_string()).collect(),
                            items: vec![Item { name: f.name.clone(), kind: "fn", sigs: vec![format!("{}({})", f.name, f.args)], line: 0, private: false }],
                        })
                        .collect();
                    p.modules.push(Module {
                        key: "wasm".into(),
                        file: format!("{dir}/{}", spec.module),
                        summary: format!("The functions of the WebAssembly module {}.", spec.module),
                        sections: vec![Section { groups, ..Default::default() }],
                        ..Default::default()
                    });
                }
                Err(e) => p.warnings.push(e),
            },
            Some(pm::SOURCE) => match pm::source_of(&file, map) {
                Ok(spec) if !spec.ops.is_empty() => p.modules.push(Module {
                    key: "source".into(),
                    file: file.clone(),
                    summary: format!("The operations of the {name} source."),
                    sections: vec![source_section(name, &spec.ops)],
                    ..Default::default()
                }),
                Ok(_) => {}
                Err(e) => p.warnings.push(e),
            },
            _ => {}
        }
    }
    p.manifest = Some(m);
    unique_keys(&mut p.modules);
    p
}

/// A game folder (with main.ys) or a plugin folder.
fn folder_package(dir: &Path) -> Result<Package> {
    if !dir.is_dir() {
        bail!("{}: no such folder, and no built-in or native plugin has that name", dir.display());
    }
    if dir.join("main.ys").is_file() {
        game_package(dir)
    } else {
        plugin_folder_package(dir)
    }
}

/// A plugin's folder: its plugin.yaml, top-level `.ys` files (in the order
/// they load, by file name) and README.md.
fn plugin_folder_package(dir: &Path) -> Result<Package> {
    let shown = dir.display().to_string().trim_start_matches("./").trim_end_matches('/').to_string();
    let shown = if shown.is_empty() { ".".to_string() } else { shown };
    let manifest = std::fs::read_to_string(dir.join(pm::FILE)).ok();
    let mut ys: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "ys"))
        .collect();
    ys.sort();
    if manifest.is_none() && ys.is_empty() {
        bail!("{}: not a game folder (no main.ys) or a plugin folder (no {} or .ys files)", dir.display(), pm::FILE);
    }
    let folder = dir
        .canonicalize()
        .ok()
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| shown.clone());
    // The manifest's name, if it has one: a package unpacked as name-1.2.0/.
    let name = manifest
        .as_deref()
        .and_then(|t| pm::parse(&folder, t).ok())
        .and_then(|v| v.get("name").and_then(Value::as_str).map(str::to_string))
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(folder);
    let mut files = vec![];
    for f in ys {
        let text = std::fs::read_to_string(&f).with_context(|| format!("reading {}", f.display()))?;
        files.push((format!("{shown}/{}", f.file_name().unwrap().to_string_lossy()), text));
    }
    let mut p = plugin_package(&name, &shown, manifest.as_deref(), files, Kind::Plugin);
    p.readme = std::fs::read_to_string(dir.join("README.md")).ok();
    Ok(p)
}

fn game_package(dir: &Path) -> Result<Package> {
    let main = dir.join("main.ys");
    let text = std::fs::read_to_string(&main).with_context(|| format!("reading {}", main.display()))?;
    let name = dir
        .canonicalize()
        .ok()
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| dir.display().to_string());
    let shown = |f: &Path| f.display().to_string().trim_start_matches("./").to_string();
    let mut modules = vec![parse_module("main", &shown(&main), &text)];
    // src/*.ys and the plugins' files, in load order; a plugin's module is
    // named after the plugin too, so it can't clash with a src file's.
    let plugins = dir.join("plugins");
    for f in gay_core::game::sources(&gay_core::platform::Native, dir).into_iter().filter(|f| *f != main) {
        let text = std::fs::read_to_string(&f).with_context(|| format!("reading {}", f.display()))?;
        let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
        let key = match f.strip_prefix(&plugins).ok().and_then(|r| r.components().next()) {
            Some(p) => format!("{}-{stem}", p.as_os_str().to_string_lossy()),
            None if stem == "main" => "src-main".to_string(),
            None => stem,
        };
        modules.push(parse_module(&key, &shown(&f), &text));
    }
    unique_keys(&mut modules);
    Ok(Package { name, kind: Kind::Game, modules, ..Default::default() })
}

// ---------------------------------------------------------------- parsing

/// The text of a comment line: `# foo` -> "foo", `#` -> "".
fn comment_text(line: &str) -> String {
    let t = line.strip_prefix('#').unwrap_or(line);
    t.strip_prefix(' ').unwrap_or(t).trim_end().to_string()
}

/// `--- effects: return them ...` -> (title, rest of the line as prose).
fn section_header(text: &str) -> Option<(String, Option<String>)> {
    let t = text.strip_prefix("---")?.trim_start_matches('-').trim();
    let t = t.trim_end_matches('-').trim();
    if t.is_empty() {
        return None;
    }
    Some(match t.split_once(": ") {
        Some((a, b)) if a.len() <= 40 => (a.trim().to_string(), Some(b.trim().to_string())),
        _ => (t.to_string(), None),
    })
}

fn is_symbol_char(c: char) -> bool {
    c.is_alphanumeric() || "-_?!*+<>=/.'&$%".contains(c)
}

/// The text from `open` (an opening bracket at `s[0]`) to its match, inclusive.
fn balanced(s: &str) -> Option<&str> {
    let (open, close) = match s.chars().next()? {
        '(' => ('(', ')'),
        '[' => ('[', ']'),
        _ => return None,
    };
    let mut depth = 0;
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            c if c == open => depth += 1,
            c if c == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

/// A short one-line value worth showing next to its name.
fn short_value(v: &str) -> Option<&str> {
    let v = v.trim();
    (!v.is_empty() && v.len() <= 60).then_some(v)
}

/// Parse a top-level line that defines something. The bool is true for a
/// multi-arity `defn name:` whose signatures are on the following lines.
fn parse_head(line: &str, lineno: usize) -> Option<(Item, bool)> {
    let item = |name: &str, kind, sigs: Vec<String>, private| Item { name: name.to_string(), kind, sigs, line: lineno, private };
    for (kw, kind) in [("defn- ", "fn"), ("defn ", "fn"), ("defasks- ", "fn"), ("defasks ", "fn"), ("defkernel- ", "fn"), ("defkernel ", "fn"), ("defmacro ", "macro"), ("defshader ", "shader"), ("defshader-fn ", "shader"), ("defshader-vertex ", "shader"), ("defshader-glsl ", "shader"), ("def ", "value")] {
        let Some(rest) = line.strip_prefix(kw) else { continue };
        let rest = rest.trim_start();
        let end = rest.find(|c: char| !is_symbol_char(c) || c == ':').unwrap_or(rest.len());
        let name = &rest[..end];
        if name.is_empty() {
            return None;
        }
        let after = rest[end..].trim_start();
        let private = kw.ends_with("- ") || internal(name);
        let shown_kw = kw.trim_end();
        if let Some(args) = balanced(after) {
            let sep = if args.starts_with('[') { " " } else { "" };
            return Some((item(name, kind, vec![format!("{shown_kw} {name}{sep}{args}")], private), false));
        }
        if kind == "value" {
            let v = after.trim_start_matches(':');
            let sig = match short_value(v) {
                Some(v) if after.starts_with(": ") => format!("def {name}: {v}"),
                _ => format!("def {name}"),
            };
            return Some((item(name, kind, vec![sig], private), false));
        }
        // `defn name:` with the arities on the next lines.
        let multi = after.trim_end().trim_end_matches(':').is_empty();
        return Some((item(name, kind, if multi { vec![] } else { vec![format!("{shown_kw} {name}")] }, private), multi));
    }
    // NAME =: value / NAME =:: block
    let (name, rest) = line.split_once(" =:")?;
    if name.is_empty() || !name.chars().all(is_symbol_char) {
        return None;
    }
    let sig = match rest.strip_prefix(' ').and_then(short_value) {
        Some(v) => format!("{name} =: {v}"),
        None => name.to_string(),
    };
    Some((item(name, "value", vec![sig], internal(name)), false))
}

/// Is `name` internal: `hex-impl-pop` or `hex/impl-pop`?
fn internal(name: &str) -> bool {
    name.contains("-impl-") || name.contains("/impl-")
}

pub fn parse_module(key: &str, file: &str, src: &str) -> Module {
    let mut m = Module { key: key.into(), file: file.into(), source: src.into(), ..Default::default() };
    m.sections.push(Section::default());
    let lines: Vec<&str> = src.lines().collect();
    let mut block: Vec<String> = vec![];
    let mut seen_def = false;
    let mut seen_block = false;
    // Set while the previous line was a one-line definition (for grouping)
    // or the head of a multi-arity defn (for its signatures).
    let mut prev_head = false;
    let mut multi = false;
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with('#') {
            block.push(comment_text(line));
            prev_head = false;
            continue;
        }
        if line.trim().is_empty() {
            if !block.is_empty() {
                standalone_block(&mut m, std::mem::take(&mut block), !seen_def && !seen_block);
                seen_block = true;
            }
            prev_head = false;
            multi = false;
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            // A body line. Collect `(args):` arities of a multi-arity defn.
            let t = line.trim_start();
            if multi && line.len() - t.len() == 2 && t.starts_with('(')
                && let Some(args) = balanced(t) {
                let g = m.sections.last_mut().unwrap().groups.last_mut().unwrap();
                let it = g.items.last_mut().unwrap();
                it.sigs.push(format!("defn {}{args}", it.name));
            }
            block.clear();
            prev_head = false;
            continue;
        }
        let Some((item, is_multi)) = parse_head(line, i + 1) else {
            block.clear();
            prev_head = false;
            multi = false;
            continue;
        };
        // A doc block may start with a section header. At the top of the
        // file the whole block is the module doc.
        let headed = block.first().is_some_and(|l| section_header(l).is_some());
        if headed && !seen_def && !seen_block {
            standalone_block(&mut m, std::mem::take(&mut block), true);
        } else if headed {
            let rest = block.split_off(1);
            standalone_block(&mut m, std::mem::take(&mut block), false);
            block = rest;
        }
        seen_def = true;
        seen_block = true;
        let sec = m.sections.last_mut().unwrap();
        let join = block.is_empty() && prev_head && !sec.groups.is_empty();
        if join {
            sec.groups.last_mut().unwrap().items.push(item);
        } else {
            sec.groups.push(Group { doc: std::mem::take(&mut block), items: vec![item] });
        }
        block.clear();
        multi = is_multi;
        prev_head = !is_multi;
    }
    if !block.is_empty() {
        standalone_block(&mut m, block, !seen_def && !seen_block);
    }
    m.sections.retain(|s| s.title.is_some() || !s.groups.is_empty());
    if m.summary.is_empty() {
        m.summary = first_sentence(&m.doc);
    }
    m
}

/// A comment block with a blank line after it: the module doc (`first`), a
/// section header, or a loose note (left out).
fn standalone_block(m: &mut Module, mut block: Vec<String>, first: bool) {
    while block.first().is_some_and(|l| l.is_empty()) {
        block.remove(0);
    }
    while block.last().is_some_and(|l| l.is_empty()) {
        block.pop();
    }
    let Some(head) = block.first().cloned() else { return };
    if first {
        if let Some((title, rest)) = section_header(&head) {
            // The guide is linked from the page, so drop "(see docs/prelude/x.md)".
            let mut sum = rest.unwrap_or(title);
            if let Some(i) = sum.find(" (see docs/").or_else(|| sum.find(" (docs/"))
                && sum.ends_with(')') {
                sum.truncate(i);
            }
            m.summary = sum;
            block.remove(0);
            while block.first().is_some_and(|l| l.is_empty()) {
                block.remove(0);
            }
        }
        m.doc = block;
        return;
    }
    if let Some((title, rest)) = section_header(&head) {
        let mut doc: Vec<String> = rest.into_iter().collect();
        doc.extend(block.into_iter().skip(1));
        m.sections.push(Section { title: Some(title), doc, groups: vec![] });
    }
}

/// The first sentence of a doc (for summaries in lists).
fn first_sentence(doc: &[String]) -> String {
    let mut s = String::new();
    for l in doc {
        if l.is_empty() || l.starts_with("  ") {
            break;
        }
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(l.trim());
    }
    let bytes = s.as_bytes();
    for (i, c) in s.char_indices() {
        if c == '.' && (i + 1 == s.len() || bytes[i + 1] == b' ') && !s[..i].ends_with("e.g") && !s[..i].ends_with("i.e") {
            return s[..=i].to_string();
        }
    }
    s
}

// ---------------------------------------------------------------- site

/// The pages' renderer: YS, run as a script (crates/gay-devtools/src/doc/site.ys).
const SITE_YS: &str = include_str!("doc/site.ys");
const SEARCH_JS: &str = include_str!("doc/search.js");
const STYLE_CSS: &str = include_str!("doc/style.css");

pub struct Site {
    pub pkgs: Vec<Package>,
    private: bool,
}

impl Site {
    pub fn new(pkgs: Vec<Package>, private: bool) -> Site {
        Site { pkgs, private }
    }

    fn shown(&self, it: &Item) -> bool {
        self.private || !it.private
    }

    /// (number of definitions shown, the undocumented ones as (package, file, line, name)).
    pub fn counts(&self) -> (usize, Vec<(String, String, usize, String)>) {
        let mut n = 0;
        let mut undoc = vec![];
        for p in &self.pkgs {
            for m in &p.modules {
                for s in &m.sections {
                    for g in &s.groups {
                        for it in g.items.iter().filter(|it| self.shown(it)) {
                            n += 1;
                            if g.doc.is_empty() {
                                undoc.push((p.name.clone(), m.file.clone(), it.line, it.name.clone()));
                            }
                        }
                    }
                }
            }
        }
        (n, undoc)
    }

    /// The site as data: what site.ys renders and `--json` prints. Only the
    /// definitions shown are in it (internal ones with `--private`), and a
    /// group with none of them is left out.
    pub fn to_json(&self) -> Value {
        let pkgs: Vec<Value> = self.pkgs.iter().map(|p| self.package_json(p)).collect();
        json!({"private": self.private, "packages": pkgs})
    }

    fn package_json(&self, p: &Package) -> Value {
        let description = p
            .manifest
            .as_ref()
            .and_then(|m| m.get("description"))
            .and_then(Value::as_str)
            .filter(|d| !d.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| p.modules.first().map(|m| m.summary.clone()).unwrap_or_default());
        let modules: Vec<Value> = p
            .modules
            .iter()
            .map(|m| {
                let sections: Vec<Value> = m
                    .sections
                    .iter()
                    .map(|s| {
                        let groups: Vec<Value> = s
                            .groups
                            .iter()
                            .filter_map(|g| {
                                let items: Vec<Value> = g
                                    .items
                                    .iter()
                                    .filter(|it| self.shown(it))
                                    .map(|it| {
                                        let sigs = if it.sigs.is_empty() { vec![format!("defn {}", it.name)] } else { it.sigs.clone() };
                                        json!({"name": it.name, "kind": it.kind, "sigs": sigs, "line": it.line, "private": it.private})
                                    })
                                    .collect();
                                (!items.is_empty()).then(|| json!({"doc": g.doc, "sum": first_sentence(&g.doc), "items": items}))
                            })
                            .collect();
                        json!({"title": s.title, "doc": s.doc, "groups": groups})
                    })
                    .collect();
                json!({
                    "key": m.key, "file": m.file, "summary": m.summary, "doc": m.doc, "doc-first": first_sentence(&m.doc),
                    "has-source": !m.source.is_empty(), "source": m.source, "guide": m.guide, "sections": sections,
                })
            })
            .collect();
        json!({
            "name": p.name, "kind": kind_name(p.kind), "manifest": p.manifest, "readme": p.readme,
            "readme-base": p.readme_base, "guide": p.guide, "description-first": first_sentence(std::slice::from_ref(&description)),
            "description": description, "modules": modules,
        })
    }

    /// Write the site into `out`: the style sheet and the search script, then
    /// every page, from site.ys.
    pub fn write(&self, out: &Path) -> Result<()> {
        std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
        for (name, text) in [("style.css", STYLE_CSS), ("search.js", SEARCH_JS)] {
            std::fs::write(out.join(name), text).with_context(|| format!("writing {}", out.join(name).display()))?;
        }
        let args = [out.display().to_string(), self.to_json().to_string()];
        match crate::script::run_embedded("doc/site.ys", SITE_YS, &args).context("doc: the page renderer")? {
            0 => Ok(()),
            code => bail!("doc: the page renderer stopped with status {code}"),
        }
    }
}

/// A package's kind as site.ys names it.
fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Prelude => "prelude",
        Kind::Game => "game",
        Kind::Plugin => "plugin",
        Kind::BuiltIn => "builtin",
        Kind::Native => "native",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "!ys-0

# ---- demo: a module for tests ----
# More about the module.
#   demo-a(1)

# Add one.
#   demo-a(1)   # 2
defn demo-a(x): x + 1
defn demo-b(x): x + 2

# ---- section two: with prose
# And more prose.

# Two arities.
defn demo-c:
  (a): demo-c(a 1)
  (a b): a + b

demo-impl-x =: 3

# A value; see `demo-a` and demo-c(1).
LIMIT =: 10

# Loose note, not attached.

def demo-d: vector(1 2)
";

    #[test]
    fn parses_modules_items_and_sections() {
        let m = parse_module("demo", "demo.ys", SRC);
        assert_eq!(m.summary, "a module for tests");
        assert_eq!(m.doc, vec!["More about the module.", "  demo-a(1)"]);
        assert_eq!(m.sections.len(), 2);
        let s0 = &m.sections[0];
        assert_eq!(s0.groups.len(), 1);
        let names: Vec<_> = s0.groups[0].items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["demo-a", "demo-b"]);
        assert_eq!(s0.groups[0].items[0].sigs, ["defn demo-a(x)"]);
        assert_eq!(s0.groups[0].items[0].line, 9);
        let s1 = &m.sections[1];
        assert_eq!(s1.title.as_deref(), Some("section two"));
        assert_eq!(s1.doc, ["with prose", "And more prose."]);
        let c = &s1.groups[0];
        assert_eq!(c.doc, ["Two arities."]);
        assert_eq!(c.items[0].sigs, ["defn demo-c(a)", "defn demo-c(a b)"]);
        let x = &s1.groups[1].items[0];
        assert!(x.private && x.name == "demo-impl-x" && s1.groups[1].doc.is_empty());
        assert_eq!(s1.groups[2].items[0].sigs, ["LIMIT =: 10"]);
        assert_eq!(s1.groups[3].items[0].sigs, ["def demo-d: vector(1 2)"]);
        assert!(s1.groups[3].doc.is_empty(), "a note with a blank line after it is not a doc");
    }

    /// A folder under the system's temp folder, removed at the end.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let d = gay_test_tmp::dir().join(format!("gay-doc-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
        fn write(&self, path: &str, text: &str) {
            let p = self.0.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Every page site.ys writes for `site`, as (path from the top, text).
    fn render(site: &Site) -> Vec<(String, String)> {
        fn walk(top: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(top, &p, out);
                } else {
                    let rel = p.strip_prefix(top).unwrap().to_string_lossy().replace('\\', "/");
                    out.push((rel, std::fs::read_to_string(&p).unwrap()));
                }
            }
        }
        let t = Tmp::new("site");
        site.write(&t.0).unwrap();
        let mut files = vec![];
        walk(&t.0, &t.0, &mut files);
        files.sort();
        files
    }

    fn page<'a>(files: &'a [(String, String)], path: &str) -> &'a str {
        &files.iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("no page {path}")).1
    }

    #[test]
    fn links_names_and_hides_internals() {
        let demo = || Package { name: "prelude".into(), kind: Kind::Prelude, modules: vec![parse_module("demo", "demo.ys", SRC)], ..Default::default() };
        let site = Site::new(vec![demo()], false);
        let files = render(&site);
        let html = page(&files, "prelude/demo.html");
        assert!(html.contains("id=\"demo-a\""));
        assert!(!html.contains("demo-impl-x"), "internal names are hidden");
        assert!(html.contains("<code><a class=\"n\" href=\"../prelude/demo.html#demo-a\">demo-a</a></code>"));
        assert!(html.contains("<a class=\"n\" href=\"../prelude/demo.html#demo-c\">demo-c</a>(1)"));
        assert!(page(&files, "search-index.js").contains("demo-a"));
        let (n, undoc) = site.counts();
        assert_eq!(n, 5);
        assert_eq!(undoc.iter().map(|u| u.3.as_str()).collect::<Vec<_>>(), ["demo-d"]);
        let private = Site::new(vec![demo()], true);
        assert!(page(&render(&private), "prelude/demo.html").contains("demo-impl-x"));
    }

    #[test]
    fn names_that_need_escaping_get_safe_anchors() {
        let src = "!ys-0\n# ---- odd: names ----\n\n# True when hit; see `odd-hit?`.\ndefn odd-hit?(a b): a\n";
        let site = Site::new(vec![Package { name: "prelude".into(), kind: Kind::Prelude, modules: vec![parse_module("odd", "odd.ys", src)], ..Default::default() }], false);
        let html = render(&site).into_iter().find(|(p, _)| p == "prelude/odd.html").unwrap().1;
        assert!(html.contains("id=\"odd-hit_3F\""), "{html}");
        assert!(html.contains("href=\"../prelude/odd.html#odd-hit_3F\">odd-hit?</a>"));
    }

    /// The whole engine's site: the prelude with its guides, and every
    /// built-in and native plugin. It is rendered once, for several checks.
    #[test]
    fn the_engine_site_renders() {
        let mut pkgs = vec![prelude_package()];
        pkgs.extend(engine_plugin_names().iter().map(|n| engine_plugin(n)));
        for p in &pkgs {
            assert!(p.warnings.is_empty(), "{}: {:?}", p.name, p.warnings);
        }
        // Every prelude module has a summary.
        for m in &pkgs[0].modules {
            assert!(!m.summary.is_empty(), "{} has no summary", m.file);
        }
        let site = Site::new(pkgs, false);
        // The engine's own reference is complete: a new public name gets a doc
        // comment, and an internal one `defn-` or `-impl-` in its name.
        let undoc = site.counts().1;
        assert!(undoc.is_empty(), "no doc comment: {undoc:?}");
        let json = site.to_json();
        for p in json["packages"].as_array().unwrap() {
            assert!(!p["description"].as_str().unwrap().is_empty(), "{} has no description", p["name"]);
        }
        let files = render(&site);
        for p in &site.pkgs[1..] {
            page(&files, &format!("{}/index.html", p.name));
        }

        // The prelude's module pages and guides.
        let sprite = page(&files, "prelude/sprite.html");
        assert!(sprite.contains("id=\"anim-frame\""));
        assert!(sprite.contains("Name of the frame (atlas region) showing at time t."));
        let ui = page(&files, "prelude/ui-guide.html");
        assert!(ui.contains("<a href=\"../prelude/input-guide.html#rebinding-menus\">input</a>"), "a link to another guide's heading");
        assert!(ui.contains("<a class=\"n\" href=\"../prelude/ui.html#ui-new\">ui-new</a>(opts)"), "code links its names");
        assert!(ui.contains("<a class=\"n\" href=\"../prelude/rich.html#rich-text\">rich-text</a> group"), "so does prose");
        assert!(ui.contains("<table class=\"md\">") && ui.contains("<pre class=\"ex\">"));
        assert!(!page(&files, "prelude/tween-guide.html").contains("\"><a class=\"n\""), "no link inside a link");

        // A built-in plugin: its manifest, README and guide.
        let index = page(&files, "hex/index.html");
        assert!(index.contains("Built-in plugin <span class=\"mod\">hex</span>"));
        assert!(index.contains("<th>version</th><td><code>1.1</code></td>"), "the manifest's facts");
        assert!(index.contains("requires: [hex]"));
        assert!(index.contains("<h2>README</h2>"));
        // The README's link to docs/plugins/hex.md goes to the guide page here.
        assert!(index.contains("<a href=\"../hex/guide.html\">"), "{index}");
        assert!(page(&files, "hex/guide.html").contains("<h1"));
        assert!(page(&files, "hex/hex.html").contains("id=\"hex_2Fdistance\""));
        page(&files, "hex/src/hex.html");
        // A guide's picture isn't copied: its text stays.
        assert!(page(&files, "procgen/guide.html").contains("<p>Caves, rooms"));
        // The site's front page lists it with its description.
        assert!(page(&files, "index.html").contains("<h2>Built-in plugins</h2>"));

        // A native plugin lists its functions; yarn joins its native half.
        let spatial = page(&files, "spatial/spatial.html");
        assert!(spatial.contains("id=\"spatial_2Fnear\""), "{spatial}");
        assert!(spatial.contains("spatial/near</span>(g x y r)"));
        assert!(!spatial.contains("No doc comment."), "every native function has its line of docs");
        assert!(!files.iter().any(|(p, _)| p.starts_with("spatial/src/")), "no source page for Rust functions");
        assert!(page(&files, "spatial/index.html").contains("Native plugin <span class=\"mod\">spatial</span>"));
        let yarn = site.pkgs.iter().find(|p| p.name == "yarn").unwrap();
        assert_eq!(yarn.kind, Kind::BuiltIn);
        let keys: Vec<&str> = yarn.modules.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, ["yarn", "native"]);
        assert!(page(&files, "yarn/native.html").contains("id=\"yarn_2Fcompile\""));
        assert!(page(&files, "yarn/index.html").contains("<th>native</th>"));
    }

    #[test]
    fn a_plugin_folder_is_a_package() {
        let t = Tmp::new("plugin");
        let d = t.0.join("trail");
        t.write(
            "trail/plugin.yaml",
            "name: trail\nversion: \"1.2.0\"\nrequires: [hex]\nlicense: MIT\nrepository: https://example.com/trail\ndescription: Trails behind moving things.\n",
        );
        t.write("trail/README.md", "# trail\n\nSee `trail-add(t p)` and the [hex guide](../../docs/plugins/hex.md).\n");
        t.write("trail/10-trail.ys", "!ys-0\n\n# ---- trail: points behind a thing ----\n\n# Add point p.\ndefn trail-add(t p): conj(t p)\n\ndefn trail-len(t): count(t)\n\ndefn- trail-impl(t): t\n\ndefasks trail-load(p):\n  t =: ask(read-file(p))\n  =>: t\n\ndefasks- trail-fetch(p): ask(read-file(p))\n");
        t.write("trail/tests/trail.ys", "!ys-0\ndefn not-loaded(): 1\n");
        let p = folder_package(&d).unwrap();
        assert_eq!((p.name.as_str(), p.kind), ("trail", Kind::Plugin));
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        assert_eq!(p.modules.len(), 1, "tests/ doesn't load");
        let site = Site::new(vec![engine_plugin("hex"), p], false);
        let files = render(&site);
        let index = page(&files, "trail/index.html");
        assert!(index.contains("Plugin <span class=\"mod\">trail</span>"));
        assert!(index.contains("Trails behind moving things."));
        assert!(index.contains("<a class=\"mod\" href=\"../hex/index.html\">hex</a>"), "requires links to the plugin");
        assert!(index.contains("<a href=\"https://example.com/trail\">"));
        assert!(index.contains("href=\"../trail/trail.html#trail-add\""), "the README's code links to the docs");
        // The README's links start from its own folder: from outside the engine's tree the
        // hex guide isn't there, so the link keeps only its text and never points nowhere.
        assert!(index.contains("hex guide") && !index.contains("guide.html\">hex guide"));
        let (_, undoc) = site.counts();
        assert!(undoc.iter().any(|u| u.0 == "trail" && u.3 == "trail-len"));
        let names: Vec<String> = undocumented_in_plugin(&d).unwrap().into_iter().map(|u| u.2).collect();
        assert_eq!(names, ["trail-len", "trail-load"], "defn- and defasks- are internal");
    }

    #[test]
    fn wasm_and_source_plugins_document_what_their_manifest_lists() {
        let t = Tmp::new("kinds");
        t.write(
            "noise/plugin.yaml",
            "name: noise\nkind: wasm\nfunctions:\n  fbm: {args: \"x y octaves\", doc: \"Fractal noise at x, y.\"}\n  raw: {}\n",
        );
        let p = folder_package(&t.0.join("noise")).unwrap();
        let w = &p.modules[0];
        assert_eq!((w.key.as_str(), w.file.ends_with("noise/noise.wasm")), ("wasm", true));
        let g = &w.sections[0].groups;
        assert_eq!(g[0].items[0].name, "noise/fbm");
        assert_eq!(g[0].doc, ["Fractal noise at x, y."]);
        assert_eq!(g[1].items[0].name, "noise/raw");
        assert!(g[1].doc.is_empty());
        assert!(w.source.is_empty());
        t.write(
            "tail/plugin.yaml",
            "name: tail\nkind: source\nrun: [python3, tail.py]\nops:\n  lines: {kind: stream, args: \"{path}\", doc: \"New lines of a file.\"}\n  size: {kind: call, doc: \"Its size.\"}\n",
        );
        let p = folder_package(&t.0.join("tail")).unwrap();
        let key = p.modules[0].key.clone();
        let mut p = p;
        p.readme = Some("Call `size`.\n".into());
        let site = Site::new(vec![p], false);
        let files = render(&site);
        let html = page(&files, &format!("tail/{key}.html"));
        assert!(html.contains("source-open(&quot;tail&quot; &quot;lines&quot; id {path})"), "{html}");
        assert!(html.contains("source-call(&quot;tail&quot; &quot;size&quot; id)"));
        assert!(html.contains("New lines of a file."));
        // An operation's name is no link target.
        assert!(page(&files, "tail/index.html").contains("<code>size</code>"));
    }

    #[test]
    fn module_pages_never_write_over_another_page() {
        let t = Tmp::new("keys");
        t.write("srcp/plugin.yaml", "name: srcp\nkind: source\nrun: [x]\nops:\n  ping: {kind: call, doc: \"Pong.\"}\n");
        t.write("srcp/10-source.ys", "!ys-0\n# A.\ndefn srcp-a(): 1\n");
        t.write("srcp/20-index.ys", "!ys-0\n# B.\ndefn srcp-b(): 2\n");
        t.write("srcp/README.md", "See [hex](../../docs/plugins/hex.md).\n");
        let p = folder_package(&t.0.join("srcp")).unwrap();
        let keys: Vec<&str> = p.modules.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, ["source", "index-2", "source-2"]);
        let site = Site::new(vec![p], false);
        let files = render(&site);
        let mut paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        let n = paths.len();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), n, "two pages with one path");
        assert!(page(&files, "srcp/index.html").contains("Plugin <span class=\"mod\">srcp</span>"));
        assert!(page(&files, "srcp/source.html").contains("id=\"srcp-a\""));
    }

    #[test]
    fn a_bad_manifest_is_a_warning_not_an_error() {
        let t = Tmp::new("bad");
        t.write("odd/plugin.yaml", "name: odd\nkind: component\n");
        t.write("odd/10-odd.ys", "!ys-0\n# One.\ndefn odd-one(): 1\n");
        let p = folder_package(&t.0.join("odd")).unwrap();
        assert_eq!(p.warnings.len(), 1, "{:?}", p.warnings);
        assert_eq!(p.modules.len(), 1);
        assert!(folder_package(&t.0.join("nothing-here")).is_err());
    }

    #[test]
    fn guide_links_resolve_across_prelude_and_plugin_guides() {
        // A README read from docs/prelude: its links start there.
        let md = "[a](ui.md#ids) [b](../prelude/ui.md) [c](../plugins/hex.md) [d](../plugins/sdf.md) [e](../commands.md) [f](../../../x.md) [g](https://example.com/)\n";
        let links = Package { name: "links".into(), kind: Kind::Plugin, readme: Some(md.into()), readme_base: "docs/prelude".into(), ..Default::default() };
        let site = Site::new(vec![prelude_package(), engine_plugin("hex"), links], false);
        let files = render(&site);
        let index = page(&files, "links/index.html");
        assert!(index.contains("<a href=\"../prelude/ui-guide.html#ids\">a</a>"), "{index}");
        assert!(index.contains("<a href=\"../prelude/ui-guide.html\">b</a>"));
        assert!(index.contains("<a href=\"../hex/guide.html\">c</a>"));
        // Guides of plugins that aren't in the site, and other files, keep only their text.
        assert!(index.contains(" d ") && index.contains(" e ") && index.contains(" f "), "{index}");
        assert!(index.contains("<a href=\"https://example.com/\">g</a>"));
    }

    #[test]
    fn run_writes_a_plugin_folder_and_names_built_ins() {
        let t = Tmp::new("run");
        t.write("trail/plugin.yaml", "name: trail\nversion: \"1.0\"\n");
        t.write("trail/10-trail.ys", "!ys-0\n# Add.\ndefn trail-add(t p): conj(t p)\n");
        let out = t.0.join("out");
        let args = [t.0.join("trail").display().to_string(), "spatial".into(), "--no-prelude".into(), "--out".into(), out.display().to_string()];
        run(args.into_iter()).unwrap();
        assert!(out.join("trail/trail.html").is_file());
        assert!(out.join("spatial/index.html").is_file(), "a native plugin named on the command line");
        assert!(!out.join("prelude").exists() && !out.join("hex").exists());
        let index = std::fs::read_to_string(out.join("index.html")).unwrap();
        assert!(index.contains("<h3>Games and plugins</h3>") && index.contains("<h3>Native plugins</h3>"));
    }
}
