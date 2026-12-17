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
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::game::{PACKAGES, PRELUDE_DOCS};
use crate::plugin_manifest as pm;
use gay_ys_host::plugins::NativePlugin;

/// Each built-in plugin's README.md and guide (`docs/plugins/<name>.md`),
/// from build/prelude.rs `plugin_docs`.
const PLUGIN_DOCS: &[(&str, Option<&str>, Option<&str>)] = include!(concat!(env!("OUT_DIR"), "/plugin_docs.rs"));

const USAGE: &str = "usage: gay doc [<dir>|<plugin>...] [--out DIR] [--private] [--no-prelude] [--no-builtin] [--missing]
  Writes an HTML reference (default: out/doc) for the prelude, the built-in and
  native plugins, and the given game folders, plugin folders (a plugin.yaml or
  .ys files, no main.ys) and built-in or native plugins by name.
  --private      include internal definitions (-impl- names, defn-)
  --no-prelude   only what is named (no prelude, no built-in plugins)
  --no-builtin   leave out the built-in and native plugins not named
  --missing      list the public definitions that have no doc comment";

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let mut dirs = vec![];
    let mut out = PathBuf::from("out/doc");
    let mut private = false;
    let mut prelude = true;
    let mut builtins = true;
    let mut missing = false;
    let mut it = args;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = it.next().context(USAGE)?.into(),
            "--private" => private = true,
            "--no-prelude" => prelude = false,
            "--no-builtin" => builtins = false,
            "--missing" => missing = true,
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
    let files = site.render();
    for (path, text) in &files {
        let p = out.join(path);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(&p, text).with_context(|| format!("writing {}", p.display()))?;
    }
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
    /// Path to show: "src/prelude/70-sprite.ys", "examples/games/snake/main.ys".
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
            let mut m = parse_module(module_key(file), &format!("crates/gay/src/prelude/{file}"), src);
            m.guide = guide.map(str::to_string);
            m
        })
        .collect();
    Package { name: "prelude".into(), kind: Kind::Prelude, modules, ..Default::default() }
}

/// The built-in plugins' and the native plugins' names, sorted.
fn engine_plugin_names() -> Vec<String> {
    let mut v: Vec<String> = crate::game::builtin_names().into_iter().map(str::to_string).collect();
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
    for f in crate::game::sources(&crate::platform::Native, dir).into_iter().filter(|f| *f != main) {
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

/// The text from `open` (an opening bracket at s[0]) to its match, inclusive.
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
    for (kw, kind) in [("defn- ", "fn"), ("defn ", "fn"), ("defmacro ", "macro"), ("defshader ", "shader"), ("defshader-fn ", "shader"), ("defshader-vertex ", "shader"), ("defshader-glsl ", "shader"), ("def ", "value")] {
        let Some(rest) = line.strip_prefix(kw) else { continue };
        let rest = rest.trim_start();
        let end = rest.find(|c: char| !is_symbol_char(c) || c == ':').unwrap_or(rest.len());
        let name = &rest[..end];
        if name.is_empty() {
            return None;
        }
        let after = rest[end..].trim_start();
        let private = kw == "defn- " || name.contains("-impl-");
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
    Some((item(name, "value", vec![sig], name.contains("-impl-")), false))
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

pub struct Site {
    pub pkgs: Vec<Package>,
    private: bool,
    /// name -> (package, module) for each package: its own names first,
    /// then the prelude's, then the built-in and native plugins'.
    names: Vec<HashMap<String, (usize, usize)>>,
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// An HTML id for a name: `hit?` -> `hit_3F`.
fn anchor(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            s.push(c);
        } else {
            let _ = write!(s, "_{:02X}", c as u32);
        }
    }
    s
}

impl Site {
    pub fn new(pkgs: Vec<Package>, private: bool) -> Site {
        let prelude = pkgs.iter().position(|p| p.kind == Kind::Prelude);
        let own = |pi: usize| {
            let mut h = HashMap::new();
            for (mi, m) in pkgs[pi].modules.iter().enumerate() {
                for s in &m.sections {
                    for g in &s.groups {
                        for it in &g.items {
                            if (private || !it.private) && it.kind != "source" {
                                h.entry(it.name.clone()).or_insert((pi, mi));
                            }
                        }
                    }
                }
            }
            h
        };
        let engine: Vec<usize> = (0..pkgs.len()).filter(|&p| matches!(pkgs[p].kind, Kind::BuiltIn | Kind::Native)).collect();
        let mut names = vec![];
        for pi in 0..pkgs.len() {
            let mut h = own(pi);
            for p in prelude.into_iter().chain(engine.iter().copied()).filter(|&p| p != pi) {
                for (k, v) in own(p) {
                    h.entry(k).or_insert(v);
                }
            }
            names.push(h);
        }
        Site { pkgs, private, names }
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

    fn url(&self, pi: usize, mi: usize) -> String {
        format!("{}/{}.html", self.pkgs[pi].name, self.pkgs[pi].modules[mi].key)
    }

    /// Link target (relative to the site root) for a name used in package pi.
    fn resolve(&self, pi: usize, name: &str) -> Option<String> {
        let (p, m) = *self.names[pi].get(name)?;
        Some(format!("{}#{}", self.url(p, m), anchor(name)))
    }

    /// Escape text and turn names of definitions into links: names that look
    /// like code (with a `-`, `?` or `!`, or called with `(`), and, when
    /// `code` is true, a text that is just one name (`` `fx` ``).
    fn linkify(&self, pi: usize, root: &str, text: &str, code: bool) -> String {
        let mut out = String::new();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut i = 0;
        while i < chars.len() {
            let (start, c) = chars[i];
            if !is_symbol_char(c) || "'&$%.".contains(c) {
                out.push_str(&esc(&c.to_string()));
                i += 1;
                continue;
            }
            let mut j = i;
            while j < chars.len() && is_symbol_char(chars[j].1) {
                j += 1;
            }
            let end = if j < chars.len() { chars[j].0 } else { text.len() };
            let mut word = &text[start..end];
            // Trailing punctuation is not part of the name.
            let trimmed = word.trim_end_matches(['.', ',', ';', '\'']);
            let tail = &word[trimmed.len()..];
            word = trimmed;
            let called = text[end..].starts_with('(') && tail.is_empty();
            let looks = (code && word == text.trim()) || called || word.contains(['-', '?', '!']);
            let prev_dot = start > 0 && text[..start].ends_with('.');
            match self.resolve(pi, word).filter(|_| looks && !prev_dot && !word.is_empty()) {
                Some(url) => {
                    let _ = write!(out, "<a class=\"n\" href=\"{root}{url}\">{}</a>", esc(word));
                }
                None => out.push_str(&esc(word)),
            }
            out.push_str(&esc(tail));
            i = j;
        }
        out
    }

    /// Inline text: `code` spans and links.
    fn inline(&self, pi: usize, root: &str, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(a) = rest.find('`') {
            let Some(b) = rest[a + 1..].find('`') else { break };
            out.push_str(&self.linkify(pi, root, &rest[..a], false));
            let _ = write!(out, "<code>{}</code>", self.linkify(pi, root, &rest[a + 1..a + 1 + b], true));
            rest = &rest[a + 2 + b..];
        }
        out.push_str(&self.linkify(pi, root, rest, false));
        out
    }

    /// Doc comment lines to HTML: paragraphs, and code for lines indented
    /// by two or more spaces.
    fn doc_html(&self, pi: usize, root: &str, doc: &[String]) -> String {
        let mut out = String::new();
        let mut para: Vec<&str> = vec![];
        let mut code: Vec<&str> = vec![];
        let flush_para = |out: &mut String, para: &mut Vec<&str>| {
            if !para.is_empty() {
                let _ = write!(out, "<p>{}</p>", self.inline(pi, root, &para.join(" ")));
                para.clear();
            }
        };
        let flush_code = |out: &mut String, code: &mut Vec<&str>| {
            if !code.is_empty() {
                let indent = code.iter().map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
                let body: Vec<String> = code.iter().map(|l| self.linkify(pi, root, &l[indent..], true)).collect();
                let _ = write!(out, "<pre class=\"ex\"><code>{}</code></pre>", body.join("\n"));
                code.clear();
            }
        };
        for l in doc {
            if l.starts_with("  ") {
                flush_para(&mut out, &mut para);
                code.push(l);
            } else if l.trim().is_empty() {
                flush_para(&mut out, &mut para);
                flush_code(&mut out, &mut code);
            } else {
                flush_code(&mut out, &mut code);
                para.push(l.trim());
            }
        }
        flush_para(&mut out, &mut para);
        flush_code(&mut out, &mut code);
        out
    }

    fn page(&self, root: &str, title: &str, sidebar: &str, body: &str) -> String {
        format!(
            r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title><link rel="stylesheet" href="{root}style.css"></head>
<body data-root="{root}">
<header><a class="brand" href="{root}index.html">GAY Engine docs</a>
<input id="search" type="search" placeholder="Search (press / )" autocomplete="off" spellcheck="false">
<a class="all" href="{root}all.html">All items</a></header>
<div class="wrap"><nav class="side">{sidebar}</nav>
<main id="main">{body}</main><main id="results" hidden></main></div>
<script src="{root}search-index.js"></script><script src="{root}search.js"></script>
</body></html>
"#,
            title = esc(title)
        )
    }

    fn package_sidebar(&self, pi: usize, root: &str, current: Option<usize>) -> String {
        let p = &self.pkgs[pi];
        let mut s = format!("<h3><a href=\"{root}{}/index.html\">{}</a></h3><ul>", p.name, esc(&p.name));
        if p.guide.is_some() {
            let _ = write!(s, "<li><a href=\"{root}{}/guide.html\">Guide</a></li>", p.name);
        }
        for (mi, m) in p.modules.iter().enumerate() {
            let cls = if current == Some(mi) { " class=\"cur\"" } else { "" };
            let _ = write!(s, "<li{cls}><a href=\"{root}{}\">{}</a></li>", self.url(pi, mi), esc(&m.key));
        }
        s.push_str("</ul>");
        s
    }

    fn render_module(&self, pi: usize, mi: usize) -> String {
        let root = "../";
        let p = &self.pkgs[pi];
        let m = &p.modules[mi];
        let src = format!("src/{}.html", m.key);
        let has_src = !m.source.is_empty();
        let file = if has_src { format!("<a href=\"{src}\">{}</a>", esc(&m.file)) } else { esc(&m.file) };
        let mut b = format!(
            "<div class=\"crumbs\"><a href=\"index.html\">{pkg}</a> :: </div><h1>Module <span class=\"mod\">{key}</span></h1>\
             <div class=\"meta\">{file}",
            pkg = esc(&p.name),
            key = esc(&m.key),
        );
        if m.guide.is_some() {
            let _ = write!(b, " · <a href=\"{}-guide.html\">Guide</a>", m.key);
        }
        b.push_str("</div>");
        if !m.summary.is_empty() && m.summary != first_sentence(&m.doc) {
            let _ = write!(b, "<p class=\"summary\">{}</p>", self.inline(pi, root, &m.summary));
        }
        b.push_str(&self.doc_html(pi, root, &m.doc));

        // Contents: a summary table per section.
        let mut side = String::new();
        let mut table = String::new();
        for s in &m.sections {
            let rows: Vec<String> = s
                .groups
                .iter()
                .flat_map(|g| {
                    let sum = first_sentence(&g.doc);
                    g.items.iter().filter(|it| self.shown(it)).map(move |it| (it, sum.clone()))
                })
                .map(|(it, sum)| {
                    format!(
                        "<tr><td><a class=\"{k}\" href=\"#{a}\">{n}</a></td><td>{s}</td></tr>",
                        k = it.kind,
                        a = anchor(&it.name),
                        n = esc(&it.name),
                        s = self.inline(pi, root, &sum)
                    )
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            if let Some(t) = &s.title {
                let _ = write!(table, "<tr class=\"sec\"><th colspan=\"2\">{}</th></tr>", esc(t));
            }
            table.push_str(&rows.concat());
        }
        if !table.is_empty() {
            let _ = write!(b, "<h2 id=\"contents\">Contents</h2><table class=\"items\">{table}</table>");
        }

        // Details.
        for (si, s) in m.sections.iter().enumerate() {
            let groups: Vec<&Group> = s.groups.iter().filter(|g| g.items.iter().any(|it| self.shown(it))).collect();
            if groups.is_empty() {
                continue;
            }
            if let Some(t) = &s.title {
                let _ = write!(b, "<h2 class=\"section\" id=\"s{si}\">{}</h2>", esc(t));
                b.push_str(&self.doc_html(pi, root, &s.doc));
                let _ = write!(side, "<h4>{}</h4>", esc(t));
            } else if si == 0 && m.sections.len() > 1 {
                let _ = write!(b, "<h2 class=\"section\" id=\"s{si}\">Definitions</h2>");
            }
            side.push_str("<ul>");
            for g in groups {
                b.push_str("<div class=\"item\">");
                for it in g.items.iter().filter(|it| self.shown(it)) {
                    let _ = write!(side, "<li><a href=\"#{}\">{}</a></li>", anchor(&it.name), esc(&it.name));
                    let mut sigs = it.sigs.clone();
                    if sigs.is_empty() {
                        sigs.push(format!("defn {}", it.name));
                    }
                    for (k, sig) in sigs.iter().enumerate() {
                        let id = if k == 0 { format!(" id=\"{}\"", anchor(&it.name)) } else { String::new() };
                        let src_link = if k == 0 && has_src && it.line > 0 {
                            format!("<a class=\"src\" href=\"{src}#L{}\">source</a>", it.line)
                        } else {
                            String::new()
                        };
                        let priv_tag = if it.private { "<span class=\"tag\">internal</span>" } else { "" };
                        let _ = write!(
                            b,
                            "<div class=\"sig\"{id}>{src_link}<code>{}</code>{priv_tag}</div>",
                            self.sig_html(&it.name, sig, it.kind)
                        );
                    }
                }
                if g.doc.is_empty() {
                    b.push_str("<div class=\"doc none\">No doc comment.</div>");
                } else {
                    let _ = write!(b, "<div class=\"doc\">{}</div>", self.doc_html(pi, root, &g.doc));
                }
                b.push_str("</div>");
            }
            side.push_str("</ul>");
        }
        let sidebar = format!("{}<h3>In {}</h3>{side}", self.package_sidebar(pi, root, Some(mi)), esc(&m.key));
        self.page(root, &format!("{} - {}", m.key, p.name), &sidebar, &b)
    }

    /// A signature with its keyword and name marked up.
    fn sig_html(&self, name: &str, sig: &str, kind: &str) -> String {
        let (kw, rest) = match sig.split_once(' ') {
            Some((kw, rest)) if kw.starts_with("def") && rest.starts_with(name) => (Some(kw), rest),
            _ => (None, sig),
        };
        let mut s = String::new();
        if let Some(kw) = kw {
            let _ = write!(s, "<span class=\"kw\">{kw}</span> ");
        }
        match rest.strip_prefix(name) {
            Some(tail) => {
                let _ = write!(s, "<span class=\"{kind}\">{}</span>{}", esc(name), esc(tail));
            }
            None => s.push_str(&esc(rest)),
        }
        s
    }

    fn render_source(&self, pi: usize, mi: usize) -> String {
        let root = "../../";
        let m = &self.pkgs[pi].modules[mi];
        let mut b = format!(
            "<div class=\"crumbs\"><a href=\"../index.html\">{}</a> :: <a href=\"../{}.html\">{}</a> :: </div><h1>{}</h1><pre class=\"source\">",
            esc(&self.pkgs[pi].name),
            m.key,
            esc(&m.key),
            esc(&m.file)
        );
        for (i, l) in m.source.lines().enumerate() {
            let n = i + 1;
            let cls = if l.trim_start().starts_with('#') { " class=\"c\"" } else { "" };
            let _ = write!(b, "<span id=\"L{n}\"{cls}><a class=\"ln\" href=\"#L{n}\">{n}</a>{}</span>", esc(l));
        }
        b.push_str("</pre>");
        self.page(root, &m.file, &self.package_sidebar(pi, root, Some(mi)), &b)
    }

    fn render_guide(&self, pi: usize, mi: usize, md: &str) -> String {
        let root = "../";
        let m = &self.pkgs[pi].modules[mi];
        let body = format!(
            "<div class=\"crumbs\"><a href=\"index.html\">{p}</a> :: <a href=\"{k}.html\">{k}</a> :: </div><div class=\"guide\">{}</div>",
            self.markdown(pi, root, "docs/prelude", md),
            p = esc(&self.pkgs[pi].name),
            k = m.key
        );
        self.page(root, &format!("{} guide", m.key), &self.package_sidebar(pi, root, Some(mi)), &body)
    }

    /// Enough Markdown for docs/prelude/*.md: headings, fenced code, lists,
    /// tables, paragraphs, `code`, **bold** and links. `base` is the
    /// Markdown file's folder in the repository (`docs/prelude`), which its
    /// relative links start from.
    fn markdown(&self, pi: usize, root: &str, base: &str, md: &str) -> String {
        let mut out = String::new();
        let lines: Vec<&str> = md.lines().collect();
        let mut i = 0;
        let span = |t: &str| self.md_inline(pi, root, base, t);
        while i < lines.len() {
            let l = lines[i];
            let t = l.trim();
            if t.is_empty() {
                i += 1;
            } else if t.starts_with("```") {
                let mut code = vec![];
                i += 1;
                while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                    code.push(self.linkify(pi, root, lines[i], true));
                    i += 1;
                }
                i += 1;
                let _ = write!(out, "<pre class=\"ex\"><code>{}</code></pre>", code.join("\n"));
            } else if let Some(h) = (1..=6).find(|&n| t.starts_with(&"#".repeat(n)) && t[n..].starts_with(' ')) {
                let text = t[h..].trim();
                let id = heading_slug(text);
                let _ = write!(out, "<h{h} id=\"{id}\">{}</h{h}>", span(text));
                i += 1;
            } else if t.starts_with('|') {
                out.push_str("<table class=\"md\">");
                let mut first = true;
                while i < lines.len() && lines[i].trim().starts_with('|') {
                    let row = lines[i].trim().trim_matches('|');
                    i += 1;
                    if row.chars().all(|c| "-:| ".contains(c)) {
                        continue;
                    }
                    let tag = if first { "th" } else { "td" };
                    out.push_str("<tr>");
                    for cell in split_cells(row) {
                        let _ = write!(out, "<{tag}>{}</{tag}>", span(cell.trim()));
                    }
                    out.push_str("</tr>");
                    first = false;
                }
                out.push_str("</table>");
            } else if list_marker(t).is_some() {
                let ordered = !(t.starts_with("- ") || t.starts_with("* "));
                let tag = if ordered { "ol" } else { "ul" };
                let _ = write!(out, "<{tag}>");
                while i < lines.len() {
                    let Some(n) = list_marker(lines[i].trim()) else { break };
                    let mut item = lines[i].trim()[n..].to_string();
                    i += 1;
                    while i < lines.len() && lines[i].starts_with("  ") && list_marker(lines[i].trim()).is_none() {
                        item.push(' ');
                        item.push_str(lines[i].trim());
                        i += 1;
                    }
                    let _ = write!(out, "<li>{}</li>", span(&item));
                }
                let _ = write!(out, "</{tag}>");
            } else {
                let mut para = vec![];
                while i < lines.len() {
                    let t = lines[i].trim();
                    if t.is_empty() || t.starts_with("```") || t.starts_with('#') || t.starts_with('|') || list_marker(t).is_some() {
                        break;
                    }
                    para.push(t);
                    i += 1;
                }
                let tag = if para[0].starts_with("> ") { "blockquote" } else { "p" };
                let text = para.iter().map(|p| p.trim_start_matches("> ")).collect::<Vec<_>>().join(" ");
                let _ = write!(out, "<{tag}>{}</{tag}>", span(&text));
            }
        }
        out
    }

    /// Markdown inline: `code`, **bold**, [text](link). Links to another
    /// guide (`ui.md`, `../plugins/hex.md`) go to its page here; other
    /// links keep only their text.
    fn md_inline(&self, pi: usize, root: &str, base: &str, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        loop {
            let next = rest.find(['`', '[', '*']);
            let Some(a) = next else { break };
            let c = rest.as_bytes()[a];
            if c == b'`' {
                if let Some(b) = rest[a + 1..].find('`') {
                    out.push_str(&self.inline(pi, root, &rest[..a]));
                    let _ = write!(out, "<code>{}</code>", self.linkify(pi, root, &rest[a + 1..a + 1 + b], true));
                    rest = &rest[a + 2 + b..];
                    continue;
                }
            } else if c == b'*' && rest[a..].starts_with("**") {
                if let Some(b) = rest[a + 2..].find("**") {
                    out.push_str(&self.inline(pi, root, &rest[..a]));
                    let _ = write!(out, "<strong>{}</strong>", self.md_inline(pi, root, base, &rest[a + 2..a + 2 + b]));
                    rest = &rest[a + 4 + b..];
                    continue;
                }
            } else if c == b'['
                && let Some(close) = rest[a..].find("](") {
                let label = &rest[a + 1..a + close];
                if let Some(end) = rest[a + close..].find(')') {
                    let target = &rest[a + close + 2..a + close + end];
                    out.push_str(&self.inline(pi, root, &rest[..a]));
                    let label_html = self.md_inline(pi, root, base, label);
                    match self.guide_link(base, target) {
                        Some(href) => {
                            let _ = write!(out, "<a href=\"{root}{href}\">{label_html}</a>");
                        }
                        None if target.starts_with("http") => {
                            let _ = write!(out, "<a href=\"{}\">{label_html}</a>", esc(target));
                        }
                        None => out.push_str(&label_html),
                    }
                    rest = &rest[a + close + end + 1..];
                    continue;
                }
            }
            // Not markup: emit up to and including this character.
            out.push_str(&self.inline(pi, root, &rest[..=a]));
            rest = &rest[a + 1..];
        }
        out.push_str(&self.inline(pi, root, rest));
        out
    }

    /// A link from a Markdown file in folder `base` to a guide shown here:
    /// `ui.md#ids` in docs/prelude -> "prelude/ui-guide.html#ids", and
    /// `../plugins/hex.md` -> "hex/guide.html", when those pages are in the site.
    fn guide_link(&self, base: &str, target: &str) -> Option<String> {
        let (file, frag) = target.split_once('#').map_or((target, None), |(f, h)| (f, Some(h)));
        if file.contains(':') || !file.ends_with(".md") {
            return None;
        }
        let mut parts: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
        for seg in file.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                s => parts.push(s),
            }
        }
        let path = parts.join("/");
        let frag = frag.map(|f| format!("#{}", anchor(f))).unwrap_or_default();
        if let Some(key) = path.strip_prefix("docs/prelude/").and_then(|k| k.strip_suffix(".md")) {
            let pkg = self.pkgs.iter().find(|p| p.kind == Kind::Prelude)?;
            pkg.modules.iter().find(|m| m.key == key && m.guide.is_some())?;
            return Some(format!("{}/{key}-guide.html{frag}", pkg.name));
        }
        let name = path.strip_prefix("docs/plugins/").and_then(|k| k.strip_suffix(".md"))?;
        let pkg = self.pkgs.iter().find(|p| p.kind == Kind::BuiltIn && p.name == name && p.guide.is_some())?;
        Some(format!("{}/guide.html{frag}", pkg.name))
    }

    /// What kind of package this is, as its page's heading says.
    fn kind_word(&self, pi: usize) -> &'static str {
        match self.pkgs[pi].kind {
            Kind::Prelude => "Prelude",
            Kind::Game => "Game",
            Kind::Plugin => "Plugin",
            Kind::BuiltIn => "Built-in plugin",
            Kind::Native => "Native plugin",
        }
    }

    /// A plugin's description: its manifest's, else its first module's summary.
    fn description(&self, pi: usize) -> String {
        let p = &self.pkgs[pi];
        let d = p.manifest.as_ref().and_then(|m| m.get("description")).and_then(Value::as_str).unwrap_or("");
        if !d.is_empty() {
            return d.to_string();
        }
        p.modules.first().map(|m| m.summary.clone()).unwrap_or_default()
    }

    /// The manifest's facts as a table: id, version, kind, engine, requires,
    /// license, repository and a native half's version and license.
    fn manifest_html(&self, pi: usize, root: &str) -> String {
        let Some(m) = self.pkgs[pi].manifest.as_ref().and_then(Value::as_object) else { return String::new() };
        let text = |v: &Value| match v {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let mut rows = String::new();
        let mut row = |k: &str, html: String| {
            if !html.is_empty() {
                let _ = write!(rows, "<tr><th>{k}</th><td>{html}</td></tr>");
            }
        };
        for k in ["id", "version", "kind", "engine", "license"] {
            row(k, m.get(k).map(|v| format!("<code>{}</code>", esc(&text(v)))).filter(|h| h != "<code></code>").unwrap_or_default());
        }
        if let Some(Value::Array(reqs)) = m.get("requires") {
            let links: Vec<String> = reqs
                .iter()
                .map(|r| {
                    let n = text(r);
                    match self.pkgs.iter().find(|p| p.name == n) {
                        Some(_) => format!("<a class=\"mod\" href=\"{root}{n}/index.html\">{}</a>", esc(&n)),
                        None => format!("<code>{}</code>", esc(&n)),
                    }
                })
                .collect();
            row("requires", links.join(", "));
        }
        if let Some(r) = m.get("repository").map(text).filter(|r| !r.is_empty()) {
            let html = if r.starts_with("https://") || r.starts_with("http://") { format!("<a href=\"{0}\">{0}</a>", esc(&r)) } else { esc(&r) };
            row("repository", html);
        }
        if let Some(n) = m.get("native") {
            let mut parts = vec!["Rust functions built into the engine".to_string()];
            for k in ["version", "license"] {
                if let Some(v) = n.get(k).and_then(Value::as_str) {
                    parts.push(format!("{k} <code>{}</code>", esc(v)));
                }
            }
            row("native", parts.join(", "));
        }
        if rows.is_empty() {
            return rows;
        }
        format!("<table class=\"meta\">{rows}</table>")
    }

    fn render_package(&self, pi: usize) -> String {
        let root = "../";
        let p = &self.pkgs[pi];
        let mut b = match p.kind {
            Kind::Prelude => "<h1>Prelude</h1><p>Helpers every game gets. Each module is one file in <code>crates/gay/src/prelude/</code>; \
                 they share one namespace with the game.</p>"
                .to_string(),
            _ => format!("<h1>{} <span class=\"mod\">{}</span></h1>", self.kind_word(pi), esc(&p.name)),
        };
        if p.kind != Kind::Prelude && p.kind != Kind::Game {
            let d = self.description(pi);
            if !d.is_empty() {
                let _ = write!(b, "<p class=\"summary\">{}</p>", self.inline(pi, root, &d));
            }
            let mut links = vec![];
            if p.guide.is_some() {
                links.push("<a href=\"guide.html\">Guide</a>".to_string());
            }
            match p.kind {
                Kind::BuiltIn => links.push(format!("load it with <code>requires: [{}]</code> in config", esc(&p.name))),
                Kind::Native => links.push(format!("built into the engine: name it in config <code>requires: [{}]</code>", esc(&p.name))),
                _ => {}
            }
            if !links.is_empty() {
                let _ = write!(b, "<div class=\"meta\">{}</div>", links.join(" · "));
            }
            b.push_str(&self.manifest_html(pi, root));
        }
        if !p.modules.is_empty() {
            b.push_str("<h2>Modules</h2><table class=\"items\">");
            for m in &p.modules {
                let _ = write!(
                    b,
                    "<tr><td><a class=\"mod\" href=\"{}.html\">{}</a></td><td>{}</td></tr>",
                    m.key,
                    esc(&m.key),
                    self.inline(pi, root, &m.summary)
                );
            }
            b.push_str("</table>");
        }
        if let Some(readme) = &p.readme {
            let _ = write!(b, "<h2>README</h2><div class=\"guide readme\">{}</div>", self.markdown(pi, root, &p.readme_base, readme));
        }
        self.page(root, &p.name, &self.package_sidebar(pi, root, None), &b)
    }

    fn render_package_guide(&self, pi: usize, md: &str) -> String {
        let root = "../";
        let p = &self.pkgs[pi];
        let body = format!(
            "<div class=\"crumbs\"><a href=\"index.html\">{}</a> :: </div><div class=\"guide\">{}</div>",
            esc(&p.name),
            self.markdown(pi, root, "docs/plugins", md)
        );
        self.page(root, &format!("{} guide", p.name), &self.package_sidebar(pi, root, None), &body)
    }

    fn render_index(&self) -> String {
        let root = "";
        let mut b = String::from("<h1>GAY Engine docs</h1>");
        let mut side = String::new();
        // The prelude, games and plugin folders list their modules; the
        // engine's own plugins, one line each.
        for (title, kinds) in [
            ("Prelude", &[Kind::Prelude][..]),
            ("Games and plugins", &[Kind::Game, Kind::Plugin][..]),
            ("Built-in plugins", &[Kind::BuiltIn][..]),
            ("Native plugins", &[Kind::Native][..]),
        ] {
            let list: Vec<usize> = (0..self.pkgs.len()).filter(|&pi| kinds.contains(&self.pkgs[pi].kind)).collect();
            if list.is_empty() {
                continue;
            }
            let _ = write!(side, "<h3>{title}</h3><ul>");
            let engine = matches!(kinds[0], Kind::BuiltIn | Kind::Native);
            if engine {
                let _ = write!(b, "<h2>{title}</h2><table class=\"items\">");
            }
            for pi in list {
                let p = &self.pkgs[pi];
                let _ = write!(side, "<li><a href=\"{}/index.html\">{}</a></li>", p.name, esc(&p.name));
                if engine {
                    let _ = write!(
                        b,
                        "<tr><td><a class=\"mod\" href=\"{}/index.html\">{}</a></td><td>{}</td></tr>",
                        p.name,
                        esc(&p.name),
                        self.inline(pi, root, &first_sentence(&[self.description(pi)]))
                    );
                    continue;
                }
                let _ = write!(b, "<h2><a href=\"{}/index.html\">{}</a></h2><table class=\"items\">", p.name, esc(&p.name));
                for (mi, m) in p.modules.iter().enumerate() {
                    let _ = write!(
                        b,
                        "<tr><td><a class=\"mod\" href=\"{}\">{}</a></td><td>{}</td></tr>",
                        self.url(pi, mi),
                        esc(&m.key),
                        self.inline(pi, root, &m.summary)
                    );
                }
                b.push_str("</table>");
            }
            if engine {
                b.push_str("</table>");
            }
            side.push_str("</ul>");
        }
        self.page(root, "GAY Engine docs", &side, &b)
    }

    fn render_all(&self) -> String {
        let root = "";
        let mut all: BTreeMap<(String, String), String> = BTreeMap::new();
        for (pi, p) in self.pkgs.iter().enumerate() {
            for (mi, m) in p.modules.iter().enumerate() {
                for s in &m.sections {
                    for g in &s.groups {
                        for it in g.items.iter().filter(|it| self.shown(it)) {
                            all.insert(
                                (it.name.clone(), p.name.clone()),
                                format!(
                                    "<li><a class=\"{}\" href=\"{}#{}\">{}</a> <span class=\"where\">{}::{}</span></li>",
                                    it.kind,
                                    self.url(pi, mi),
                                    anchor(&it.name),
                                    esc(&it.name),
                                    esc(&p.name),
                                    esc(&m.key)
                                ),
                            );
                        }
                    }
                }
            }
        }
        let b = format!("<h1>All items</h1><ul class=\"all\">{}</ul>", all.into_values().collect::<String>());
        self.page(root, "All items", "", &b)
    }

    fn search_index(&self) -> String {
        let mut rows = vec![];
        for (pi, p) in self.pkgs.iter().enumerate() {
            if !matches!(p.kind, Kind::Prelude | Kind::Game) {
                rows.push(serde_json::json!([p.name, "mod", p.name, "", format!("{}/index.html", p.name), first_sentence(&[self.description(pi)])]));
            }
            for (mi, m) in p.modules.iter().enumerate() {
                rows.push(serde_json::json!([m.key, "mod", p.name, "", self.url(pi, mi), m.summary]));
                for s in &m.sections {
                    for g in &s.groups {
                        let sum = first_sentence(&g.doc);
                        for it in g.items.iter().filter(|it| self.shown(it)) {
                            let url = format!("{}#{}", self.url(pi, mi), anchor(&it.name));
                            rows.push(serde_json::json!([it.name, it.kind, p.name, m.key, url, sum]));
                        }
                    }
                }
            }
        }
        format!("window.SEARCH_INDEX = {};\n", serde_json::Value::Array(rows))
    }

    /// Every file of the site: (path relative to the output folder, contents).
    pub fn render(&self) -> Vec<(String, String)> {
        let mut files = vec![
            ("index.html".to_string(), self.render_index()),
            ("all.html".to_string(), self.render_all()),
            ("search-index.js".to_string(), self.search_index()),
            ("search.js".to_string(), SEARCH_JS.to_string()),
            ("style.css".to_string(), STYLE_CSS.to_string()),
        ];
        for (pi, p) in self.pkgs.iter().enumerate() {
            files.push((format!("{}/index.html", p.name), self.render_package(pi)));
            if let Some(g) = &p.guide {
                files.push((format!("{}/guide.html", p.name), self.render_package_guide(pi, g)));
            }
            for (mi, m) in p.modules.iter().enumerate() {
                files.push((self.url(pi, mi), self.render_module(pi, mi)));
                if !m.source.is_empty() {
                    files.push((format!("{}/src/{}.html", p.name, m.key), self.render_source(pi, mi)));
                }
                if let Some(g) = &m.guide {
                    files.push((format!("{}/{}-guide.html", p.name, m.key), self.render_guide(pi, mi, g)));
                }
            }
        }
        files
    }
}

/// A heading's id as GitHub makes it, so `ui.md#popups-effects-and-the-cursor`
/// links work: lowercase, punctuation dropped, spaces to `-`.
fn heading_slug(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// The length of a list marker (`- `, `* `, `1. `) at the start of t.
fn list_marker(t: &str) -> Option<usize> {
    if t.starts_with("- ") || t.starts_with("* ") {
        return Some(2);
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    (digits > 0 && t[digits..].starts_with(". ")).then_some(digits + 2)
}

/// Table cells, keeping `|` inside backticks.
fn split_cells(row: &str) -> Vec<&str> {
    let mut cells = vec![];
    let mut start = 0;
    let mut in_code = false;
    for (i, c) in row.char_indices() {
        match c {
            '`' => in_code = !in_code,
            '|' if !in_code => {
                cells.push(&row[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    cells.push(&row[start..]);
    cells
}

const SEARCH_JS: &str = r#"// Search over window.SEARCH_INDEX: [name, kind, package, module, url, summary].
(function () {
  const root = document.body.dataset.root || "";
  const input = document.getElementById("search");
  const main = document.getElementById("main");
  const results = document.getElementById("results");
  const index = window.SEARCH_INDEX || [];
  const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  function score(row, q) {
    const n = row[0].toLowerCase();
    if (n === q) return 0;
    if (n.startsWith(q)) return 1;
    if (n.split("-").some((p) => p.startsWith(q))) return 2;
    if (n.includes(q)) return 3;
    if ((row[5] || "").toLowerCase().includes(q)) return 5;
    return -1;
  }
  function run() {
    const q = input.value.trim().toLowerCase();
    const url = new URL(location.href);
    if (q) url.searchParams.set("search", q); else url.searchParams.delete("search");
    history.replaceState(null, "", url);
    if (!q) { results.hidden = true; main.hidden = false; return; }
    const hits = [];
    for (const row of index) {
      const s = score(row, q);
      if (s >= 0) hits.push([s, row]);
    }
    hits.sort((a, b) => a[0] - b[0] || a[1][0].length - b[1][0].length || a[1][0].localeCompare(b[1][0]));
    const rows = hits.slice(0, 200).map(([, r]) => {
      const where = r[3] ? r[2] + "::" + r[3] : r[2];
      return '<tr><td><a class="' + r[1] + '" href="' + root + r[4] + '">' + esc(r[0]) +
        '</a> <span class="where">' + esc(where) + "</span></td><td>" + esc(r[5] || "") + "</td></tr>";
    });
    results.innerHTML = "<h1>Results for " + esc(q) + "</h1>" +
      (rows.length ? '<table class="items">' + rows.join("") + "</table>" : "<p>No results.</p>");
    results.hidden = false; main.hidden = true;
  }
  input.addEventListener("input", run);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { input.value = ""; run(); input.blur(); }
    if (e.key === "Enter") { const a = results.querySelector("a"); if (a) location.href = a.href; }
  });
  document.addEventListener("keydown", (e) => {
    if ((e.key === "/" || e.key === "s") && document.activeElement !== input) { e.preventDefault(); input.focus(); }
  });
  const q = new URL(location.href).searchParams.get("search");
  if (q) { input.value = q; run(); }
})();
"#;

const STYLE_CSS: &str = r#":root {
  --bg: #ffffff; --fg: #1f2328; --muted: #656d76; --line: #d8dee4; --side: #f6f8fa;
  --code: #f3f4f6; --link: #0b62c4; --fn: #8a3ffc; --value: #b45309; --macro: #0f766e; --mod: #0b62c4;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #15171c; --fg: #e3e6ea; --muted: #9aa3ad; --line: #2c313a; --side: #1b1e24;
    --code: #22262e; --link: #6cb3ff; --fn: #c4a7ff; --value: #f5b971; --macro: #5fd4c4; --mod: #6cb3ff;
  }
}
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--fg); font: 16px/1.55 system-ui, -apple-system, "Segoe UI", sans-serif; }
a { color: var(--link); text-decoration: none; }
a:hover { text-decoration: underline; }
code, pre { font: 14px/1.5 ui-monospace, "SF Mono", Menlo, Consolas, monospace; }
header { position: sticky; top: 0; z-index: 2; display: flex; gap: 16px; align-items: center; padding: 10px 16px;
  background: var(--side); border-bottom: 1px solid var(--line); }
.brand { font-weight: 700; color: var(--fg); white-space: nowrap; }
#search { flex: 1; min-width: 0; max-width: 640px; padding: 7px 10px; border: 1px solid var(--line); border-radius: 6px;
  background: var(--bg); color: var(--fg); font-size: 15px; }
.all { white-space: nowrap; }
.wrap { display: flex; align-items: flex-start; }
.side { position: sticky; top: 53px; width: 240px; flex: none; height: calc(100vh - 53px); overflow: auto;
  padding: 12px 16px 40px; border-right: 1px solid var(--line); background: var(--side); font-size: 14px; }
.side:empty { display: none; }
.side h3 { margin: 12px 0 4px; font-size: 15px; }
.side h4 { margin: 12px 0 2px; font-size: 13px; color: var(--muted); font-weight: 600; }
.side ul { list-style: none; margin: 0; padding: 0; }
.side li { padding: 1px 0; overflow-wrap: anywhere; }
.side li.cur > a { font-weight: 700; color: var(--fg); }
main { flex: 1; min-width: 0; max-width: 960px; padding: 16px 32px 80px; }
h1 { font-size: 28px; margin: 4px 0 4px; }
h1 .mod { color: var(--mod); }
h2 { font-size: 21px; margin: 32px 0 8px; padding-bottom: 4px; border-bottom: 1px solid var(--line); }
.crumbs, .meta, .where { color: var(--muted); font-size: 14px; }
.summary { font-size: 17px; }
p code, li code, td code { background: var(--code); padding: 1px 4px; border-radius: 4px; }
pre.ex { background: var(--code); padding: 10px 12px; border-radius: 6px; overflow-x: auto; }
table.items { border-collapse: collapse; width: 100%; }
table.items td { padding: 4px 12px 4px 0; vertical-align: top; border-bottom: 1px solid var(--line); }
table.items td:first-child { white-space: nowrap; font-family: ui-monospace, Menlo, Consolas, monospace; font-size: 14px; }
table.items tr.sec th { text-align: left; padding: 14px 0 4px; font-size: 14px; color: var(--muted); }
a.fn, span.fn { color: var(--fn); }
a.value, span.value { color: var(--value); }
a.macro, span.macro, a.shader, span.shader { color: var(--macro); }
a.mod { color: var(--mod); }
.item { margin: 18px 0 26px; }
.sig { padding: 6px 10px; background: var(--code); border-left: 3px solid var(--fn); border-radius: 0 4px 4px 0; margin: 2px 0;
  overflow-x: auto; scroll-margin-top: 60px; }
.sig:target { outline: 2px solid var(--link); }
.sig .kw { color: var(--muted); }
.sig .src { float: right; font-size: 13px; margin-left: 12px; }
table.meta { border-collapse: collapse; margin: 10px 0 4px; font-size: 14px; }
table.meta th { text-align: left; padding: 2px 16px 2px 0; color: var(--muted); font-weight: 600; vertical-align: top; }
table.meta td { padding: 2px 0; }
a.source, span.source { color: var(--value); }
.tag { margin-left: 10px; font-size: 12px; color: var(--muted); border: 1px solid var(--line); padding: 0 5px; border-radius: 8px; }
.doc { margin: 6px 0 0 14px; }
.doc p { margin: 6px 0; }
.doc.none { color: var(--muted); font-style: italic; font-size: 14px; }
pre.source { background: var(--code); padding: 10px 0; border-radius: 6px; overflow-x: auto; }
pre.source span { display: block; padding-right: 12px; scroll-margin-top: 60px; }
pre.source span:target { background: color-mix(in srgb, var(--link) 22%, transparent); }
pre.source .c { color: var(--muted); }
pre.source .ln { display: inline-block; width: 4.5em; padding-right: 1em; text-align: right; color: var(--muted); user-select: none; }
ul.all { columns: 3 260px; padding-left: 18px; font-family: ui-monospace, Menlo, Consolas, monospace; font-size: 14px; }
.guide table.md { border-collapse: collapse; }
.guide table.md td, .guide table.md th { border: 1px solid var(--line); padding: 4px 8px; text-align: left; vertical-align: top; }
blockquote { margin: 8px 0; padding: 2px 14px; border-left: 3px solid var(--line); color: var(--muted); }
a.n { color: inherit; text-decoration: underline; text-decoration-color: color-mix(in srgb, var(--link) 55%, transparent); text-underline-offset: 2px; }
a.n:hover { color: var(--link); }
@media (max-width: 760px) {
  .side { display: none; }
  main { padding: 12px 16px 60px; }
  header { gap: 10px; padding: 8px 16px; }
  .all { display: none; }
}
"#;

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

    #[test]
    fn links_names_and_hides_internals() {
        let pkg = Package { name: "prelude".into(), kind: Kind::Prelude, modules: vec![parse_module("demo", "demo.ys", SRC)], ..Default::default() };
        let site = Site::new(vec![pkg], false);
        let html = site.render_module(0, 0);
        assert!(html.contains("id=\"demo-a\""));
        assert!(!html.contains("demo-impl-x"), "internal names are hidden");
        assert!(html.contains("<code><a class=\"n\" href=\"../prelude/demo.html#demo-a\">demo-a</a></code>"));
        assert!(html.contains("<a class=\"n\" href=\"../prelude/demo.html#demo-c\">demo-c</a>(1)"));
        // A word that merely matches a short name is not linked in prose.
        assert_eq!(site.linkify(0, "", "LIMIT is ten", false), "LIMIT is ten");
        assert_eq!(anchor("hit?"), "hit_3F");
        let (n, undoc) = site.counts();
        assert_eq!(n, 5);
        assert_eq!(undoc.iter().map(|u| u.3.as_str()).collect::<Vec<_>>(), ["demo-d"]);
        let private = Site::new(vec![Package { name: "prelude".into(), kind: Kind::Prelude, modules: vec![parse_module("demo", "demo.ys", SRC)], ..Default::default() }], true);
        assert!(private.render_module(0, 0).contains("demo-impl-x"));
    }

    #[test]
    fn whole_prelude_renders() {
        let site = Site::new(vec![prelude_package()], false);
        let files = site.render();
        let sprite = &files.iter().find(|(p, _)| p == "prelude/sprite.html").unwrap().1;
        assert!(sprite.contains("id=\"anim-frame\""));
        assert!(sprite.contains("Name of the frame (atlas region) showing at time t."));
        assert!(files.iter().any(|(p, _)| p == "prelude/sprite-guide.html"));
        // Every prelude module has a summary.
        for m in &site.pkgs[0].modules {
            assert!(!m.summary.is_empty(), "{} has no summary", m.file);
        }
    }

    #[test]
    fn markdown_guides() {
        let site = Site::new(vec![prelude_package()], false);
        let html = site.markdown(0, "../", "docs/prelude", "# t\n\nSee [ui](ui.md) and `hit?(a b)`.\n\n| a | b |\n|---|---|\n| `x\\|y` | 2 |\n\n- one\n  two\n- three\n");
        assert!(html.contains("<h1 id=\"t\">t</h1>"));
        assert!(html.contains("<a href=\"../prelude/ui-guide.html\">ui</a>"));
        assert!(html.contains("<code><a class=\"n\" href=\"../prelude/core.html#hit_3F\">hit?</a>(a b)</code>"));
        assert!(html.contains("<li>one two</li>"));
        assert_eq!(heading_slug("Popups, effects and the `cursor`"), "popups-effects-and-the-cursor");
        assert!(html.contains("<th>a</th>"));
    }

    /// A folder under the system's temp folder, removed at the end.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let d = std::env::temp_dir().join(format!("gay-doc-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

    fn page<'a>(files: &'a [(String, String)], path: &str) -> &'a str {
        &files.iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("no page {path}")).1
    }

    #[test]
    fn built_in_plugins_have_a_page_with_their_manifest_readme_and_guide() {
        let site = Site::new(vec![prelude_package(), engine_plugin("hex"), engine_plugin("procgen")], false);
        let files = site.render();
        let index = page(&files, "hex/index.html");
        assert!(index.contains("Built-in plugin <span class=\"mod\">hex</span>"));
        assert!(index.contains("<th>version</th><td><code>1.0</code></td>"), "the manifest's facts");
        assert!(index.contains("requires: [hex]"));
        assert!(index.contains("<h2>README</h2>"));
        // The README's link to docs/plugins/hex.md goes to the guide page here.
        assert!(index.contains("<a href=\"../hex/guide.html\">"), "{index}");
        assert!(page(&files, "hex/guide.html").contains("<h1"));
        let module = page(&files, "hex/hex.html");
        assert!(module.contains("id=\"hex-distance\""));
        assert!(files.iter().any(|(p, _)| p == "hex/src/hex.html"));
        // The site's front page lists it with its description.
        assert!(page(&files, "index.html").contains("<h2>Built-in plugins</h2>"));
        // A game's or another plugin's text links to it.
        assert!(site.linkify(2, "", "hex-distance(a b)", false).contains("href=\"hex/hex.html#hex-distance\""));
    }

    #[test]
    fn native_plugins_list_their_functions_and_join_their_ys_half() {
        let site = Site::new(vec![engine_plugin("spatial"), engine_plugin("yarn")], false);
        let files = site.render();
        let spatial = page(&files, "spatial/spatial.html");
        assert!(spatial.contains("id=\"grid-near\""), "{spatial}");
        assert!(spatial.contains("grid-near</span>(g x y r)"));
        assert!(!spatial.contains("No doc comment."), "every native function has its line of docs");
        assert!(!files.iter().any(|(p, _)| p.starts_with("spatial/src/")), "no source page for Rust functions");
        assert!(page(&files, "spatial/index.html").contains("Native plugin <span class=\"mod\">spatial</span>"));
        // yarn is a built-in plugin with a native half: one package, both halves.
        assert_eq!(site.pkgs[1].kind, Kind::BuiltIn);
        let keys: Vec<&str> = site.pkgs[1].modules.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, ["yarn", "native"]);
        assert!(page(&files, "yarn/native.html").contains("id=\"yarn-compile\""));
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
        t.write("trail/10-trail.ys", "!ys-0\n\n# ---- trail: points behind a thing ----\n\n# Add point p.\ndefn trail-add(t p): conj(t p)\n\ndefn trail-len(t): count(t)\n\ndefn- trail-impl(t): t\n");
        t.write("trail/tests/trail.ys", "!ys-0\ndefn not-loaded(): 1\n");
        let p = folder_package(&d).unwrap();
        assert_eq!((p.name.as_str(), p.kind), ("trail", Kind::Plugin));
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        assert_eq!(p.modules.len(), 1, "tests/ doesn't load");
        let site = Site::new(vec![prelude_package(), engine_plugin("hex"), p], false);
        let files = site.render();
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
        assert_eq!(names, ["trail-len"], "defn- is internal");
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
        assert_eq!(g[0].items[0].name, "noise-fbm");
        assert_eq!(g[0].doc, ["Fractal noise at x, y."]);
        assert_eq!(g[1].items[0].name, "noise-raw");
        assert!(g[1].doc.is_empty());
        assert!(w.source.is_empty());
        t.write(
            "tail/plugin.yaml",
            "name: tail\nkind: source\nrun: [python3, tail.py]\nops:\n  lines: {kind: stream, args: \"{path}\", doc: \"New lines of a file.\"}\n  size: {kind: call, doc: \"Its size.\"}\n",
        );
        let p = folder_package(&t.0.join("tail")).unwrap();
        let site = Site::new(vec![p], false);
        let html = site.render_module(0, 0);
        assert!(html.contains("source-open(&quot;tail&quot; &quot;lines&quot; id {path})"), "{html}");
        assert!(html.contains("source-call(&quot;tail&quot; &quot;size&quot; id)"));
        assert!(html.contains("New lines of a file."));
        // An operation's name is no link target.
        assert!(site.resolve(0, "size").is_none());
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
        let files = site.render();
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
        let site = Site::new(vec![prelude_package(), engine_plugin("hex")], false);
        assert_eq!(site.guide_link("docs/prelude", "ui.md#ids").as_deref(), Some("prelude/ui-guide.html#ids"));
        assert_eq!(site.guide_link("docs/plugins", "../prelude/ui.md").as_deref(), Some("prelude/ui-guide.html"));
        assert_eq!(site.guide_link("docs/prelude", "../plugins/hex.md").as_deref(), Some("hex/guide.html"));
        assert_eq!(site.guide_link("plugins/hex", "../../docs/plugins/hex.md").as_deref(), Some("hex/guide.html"));
        // Guides of plugins that aren't in the site, and other files, keep only their text.
        assert_eq!(site.guide_link("docs/prelude", "../plugins/sdf.md"), None);
        assert_eq!(site.guide_link("docs/prelude", "../commands.md"), None);
        assert_eq!(site.guide_link("docs", "../../../x.md"), None);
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

    #[test]
    fn every_engine_plugin_renders() {
        let mut pkgs = vec![prelude_package()];
        pkgs.extend(engine_plugin_names().iter().map(|n| engine_plugin(n)));
        for p in &pkgs {
            assert!(p.warnings.is_empty(), "{}: {:?}", p.name, p.warnings);
        }
        let site = Site::new(pkgs, false);
        let files = site.render();
        for p in &site.pkgs[1..] {
            assert!(files.iter().any(|(f, _)| *f == format!("{}/index.html", p.name)));
            assert!(!site.description(site.pkgs.iter().position(|q| q.name == p.name).unwrap()).is_empty(), "{} has no description", p.name);
        }
    }
}
