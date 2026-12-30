//! Which plugins and packages a game loads, in what order, and its files.

use super::*;
use gay_ys_host::code::{plugin_clash, plugin_of};

/// The names the prelude defines, read off its lines when a game has plugins:
/// each starts a line (`defn clamp(...)`, `shaken =: ...`). Compiling the
/// whole prelude a second time for them took a fifth of a small game's opening.
pub(super) fn prelude_defs() -> &'static std::collections::HashSet<String> {
    static DEFS: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    DEFS.get_or_init(|| PRELUDE.lines().filter_map(top_name).map(String::from).collect())
}

/// The name a line at the left edge defines.
fn top_name(line: &str) -> Option<&str> {
    let (first, rest) = line.split_once(' ')?;
    match first {
        "defn" | "defn-" | "defasks" | "defasks-" | "defkernel" | "defkernel-" | "def" | "defmacro" | "defscript" | "defshader" => rest.trim_start().split(['(', ':', ' ']).next(),
        name => (!name.is_empty() && rest.trim_start().starts_with("=:")).then_some(name),
    }
    .filter(|n| !n.is_empty())
}

/// The game's own hooks: a plugin that defines one replaces the game's.
pub(super) const HOOKS: &[&str] = &["init", "update", "view", "config", "scene-edited"];

/// What a source file defines. `defn-` is private in a plugin's file alone.
pub(super) fn file_defs(name: &str, text: &str) -> Result<gay_ys_host::FileDefs, gay_ys_host::Error> {
    let mut defs = gay_ys_host::inspect_defs(text)?;
    if plugin_of(name).is_none() {
        defs.private.clear();
    }
    Ok(defs)
}

/// Which plugin owns which lines of the joined source (`gay_ys::private`):
/// from each file's first line on, its plugin, or "" for the game's own
/// files and for the driver after them.
pub(super) fn owners(map: &SourceMap) -> Vec<(u32, String)> {
    let end = map.0.last().map(|(_, start, len, _)| ((start + len) as u32, String::new()));
    let files = map.0.iter().map(|(name, start, ..)| (*start as u32, plugin_of(name).unwrap_or("").to_string()));
    files.chain(end).collect()
}

/// Plugin files (`plugins/<name>/...`, the game's own or built-in, the
/// keys of `defs`) that define a name the prelude, another plugin or the
/// game's hooks already use: they share one namespace, so the later
/// definition would silently win (docs/plugins.md, "Names"). Returns the
/// warnings (the prelude's names and the hooks) and the error: two plugins
/// defining one name stop the game. A `defn-` name is its plugin's own and
/// clashes with nothing. A game's own files may replace prelude
/// names on purpose, so only plugins are checked.
pub fn plugin_clashes(prelude: &std::collections::HashSet<String>, defs: &HashMap<String, gay_ys_host::FileDefs>) -> (Vec<String>, Option<String>) {
    let mut files: Vec<(&String, String)> = defs.keys().filter_map(|f| plugin_of(f).map(|p| (f, p.to_string()))).collect();
    files.sort();
    let mut names = Vec::new();
    let mut out = Vec::new();
    for (file, plugin) in &files {
        let mut public: Vec<&String> = defs[*file].defs.difference(&defs[*file].private).collect();
        public.sort();
        for name in public {
            if HOOKS.contains(&name.as_str()) {
                out.push(format!("{file} defines {name}, the game's own hook: rename it (prefix it with {plugin}-)"));
            } else if prelude.contains(name) {
                out.push(format!("{file} defines {name}, which the prelude has too: it replaces the prelude's for the whole game; prefix it with {plugin}-"));
            } else {
                names.push((plugin.as_str(), file.as_str(), name.as_str()));
            }
        }
    }
    (out, plugin_clash(names))
}

/// Shift "L<n>" positions in errors back to a test file's line numbers.
#[cfg(test)]
pub fn fix_lines(msg: &str, offset: i64) -> String {
    let mut out = String::new();
    let mut rest = msg;
    while let Some(i) = rest.find('L') {
        out.push_str(&rest[..i + 1]);
        rest = &rest[i + 1..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() && out.len() >= 1 {
            let n: i64 = digits.parse().unwrap_or(0);
            out.push_str(&(n - offset + 1).max(1).to_string());
            rest = &rest[digits.len()..];
        }
    }
    out.push_str(rest);
    format!("main.ys: {out}")
}

/// The game's plugin folders (`plugins/<name>/`), sorted, with their
/// plugin.yaml text when they have one.
pub(super) fn own_plugins(disk: &dyn Disk, dir: &Path) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = disk
        .list(&dir.join("plugins"))
        .unwrap_or_default()
        .into_iter()
        .filter(|p| disk.is_dir(p))
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some((name, disk.read_to_string(&p.join(crate::plugin_manifest::FILE)).ok()))
        })
        .collect();
    out.sort();
    out
}

/// The plugins the game in `dir` loads, (its own `plugins/<name>/` folders,
/// built-in plugins): what config `requires:` in its main.ys names, and
/// what those require (crates/gay-formats/src/plugin_manifest.rs `wanted`). A folder nothing
/// requires isn't loaded.
pub fn wanted_plugins(disk: &dyn Disk, dir: &Path) -> (Vec<String>, Vec<String>) {
    wanted_with(disk, dir, PACKAGES)
}

/// [`wanted_plugins`], with who asked for each (crates/gay-formats/src/plugin_manifest.rs
/// `resolve`): `pkg list` and the tools show it.
pub fn resolved_plugins(disk: &dyn Disk, dir: &Path) -> crate::plugin_manifest::Resolved {
    let main = disk.read_to_string(&dir.join("main.ys")).unwrap_or_default();
    crate::plugin_manifest::resolve(&main, &own_plugins(disk, dir), PACKAGES)
}

pub(super) fn wanted_with(disk: &dyn Disk, dir: &Path, all: &[(&str, &str, &str)]) -> (Vec<String>, Vec<String>) {
    let main = disk.read_to_string(&dir.join("main.ys")).unwrap_or_default();
    crate::plugin_manifest::wanted(&main, &own_plugins(disk, dir), all)
}

/// What stops the game in `dir` before its plugins load, if anything
/// (docs/plugins.md, "Turning plugins on"): a plugins/ folder named like a
/// capability or a native plugin, so `requires:` would mean two things; a
/// `kind: source` or `kind: wasm` plugin, or a native plugin, that only
/// another plugin requires, since a dependency can't start a program or
/// load native code the game didn't ask for; and a plugin `pkg` fetched
/// that has a built-in plugin's name, unless its plugin.yaml says
/// `override: true`. Cycles and versions are `plugin_setup`'s.
pub fn plugin_problem(disk: &dyn Disk, dir: &Path) -> Option<String> {
    use crate::plugin_manifest as pm;
    let main = disk.read_to_string(&dir.join("main.ys")).unwrap_or_default();
    let own = own_plugins(disk, dir);
    let natives = gay_ys_host::plugins::names();
    for (n, _) in &own {
        let what = if crate::capabilities::ALL.contains(&n.as_str()) {
            "capability"
        } else if natives.contains(&n.as_str()) {
            "native plugin"
        } else {
            continue;
        };
        return Some(format!("plugins/{n}/ has the name of the {what} {n}, so requires: [{n}] would mean two things: rename the folder"));
    }
    let r = pm::resolve(&main, &own, PACKAGES);
    let named = pm::requires_in_source(&main);
    let all_local = named.iter().any(|n| n == pm::ALL_LOCAL);
    let askers = |n: &str| r.by.iter().find(|(p, _)| p == n).map(|(_, b)| b.join(", ")).unwrap_or_default();
    let manifest = |n: &str| -> Option<serde_json::Value> {
        let text = match own.iter().find(|(o, _)| o == n) {
            Some((_, t)) => t.clone()?,
            None => PACKAGES.iter().find(|(p, f, _)| *p == n && *f == pm::FILE).map(|(_, _, t)| t.to_string())?,
        };
        pm::parse(n, &text).ok()
    };
    for n in r.local.iter().chain(&r.builtin) {
        let m = manifest(n);
        let kind = m.as_ref().and_then(|m| m.get("kind")).and_then(serde_json::Value::as_str).unwrap_or("ys");
        if (kind == pm::SOURCE || kind == pm::WASM) && !named.contains(n) && !(all_local && r.local.contains(n)) {
            return Some(format!(
                "plugins/{n}/ is kind: {kind}, which loads only when the game asks for it, but only {} requires it: add {n} to config's requires: in main.ys",
                askers(n)
            ));
        }
        let reqs = m.as_ref().and_then(|m| pm::requires_of(n, m.get("requires")).ok()).unwrap_or_default();
        for (d, _) in reqs {
            if natives.contains(&d.as_str()) && !named.contains(&d) && !PACKAGES.iter().any(|(p, _, _)| *p == d) {
                return Some(format!("plugin {n} requires the native plugin {d}, which loads only when the game asks for it: add {d} to config's requires: in main.ys"));
            }
        }
    }
    // A plugin asked for by its full id (bogay.dev/trail) is the one with
    // that id: a folder of that name with another id is someone else's.
    let mut by_id: Vec<(String, String)> = pm::requires_named_in_source(&main).into_iter().filter(|i| pm::parse_id(i).is_ok()).map(|i| (i, pm::BY_GAME.to_string())).collect();
    for n in r.local.iter().chain(&r.builtin) {
        let ids = manifest(n).and_then(|m| pm::requires_with_ids(n, m.get("requires")).ok()).unwrap_or_default();
        by_id.extend(ids.into_iter().filter_map(|(_, _, id)| Some((id?, n.clone()))));
    }
    for (id, asker) in by_id {
        let short = pm::short_name(&id);
        if !r.local.iter().any(|l| l == short) {
            continue;
        }
        let have = manifest(short).and_then(|m| m.get("id").and_then(serde_json::Value::as_str).map(str::to_string));
        if have.as_deref().is_some_and(|h| h != id) {
            return Some(format!(
                "{asker} requires {id}, but plugins/{short}/ is {}: two plugins named {short} can't both be in a game",
                have.unwrap_or_default()
            ));
        }
    }
    let lock = disk.read_to_string(&dir.join("plugins.lock")).ok().and_then(|t| crate::load::load::<crate::load::Yaml>(&t).ok()).map(|y| y.0);
    for n in &r.local {
        let fetched = lock.as_ref().is_some_and(|l| l["packages"].get(n).is_some());
        let overrides = manifest(n).is_some_and(|m| m.get("override") == Some(&serde_json::Value::Bool(true)));
        if fetched && !overrides && PACKAGES.iter().any(|(p, _, _)| p == n) {
            return Some(format!(
                "plugins/{n}/ came from `gay pkg` and has the name of the built-in plugin {n}: a fetched plugin replaces a built-in one only when its plugin.yaml says override: true"
            ));
        }
    }
    None
}

/// The game's plugin folders that config `requires:` doesn't turn on.
pub fn unused_plugins(disk: &dyn Disk, dir: &Path) -> Vec<String> {
    let (local, _) = wanted_plugins(disk, dir);
    own_plugins(disk, dir).into_iter().map(|(n, _)| n).filter(|n| !local.contains(n)).collect()
}

/// The plugins the game in `dir` loads (its own and the built-in ones in
/// `all`) in load order (crates/gay-formats/src/plugin_manifest.rs `plugin_order`; by name
/// when they require each other, which `plugin_setup` reports), and
/// whether its sources load by file name instead (the editor).
pub(super) fn load_order(disk: &dyn Disk, dir: &Path, all: &[(&str, &str, &str)]) -> (Vec<String>, bool) {
    let main = disk.read_to_string(&dir.join("main.ys")).unwrap_or_default();
    let own = own_plugins(disk, dir);
    let (local, builtin) = crate::plugin_manifest::wanted(&main, &own, all);
    let mut manifests: Vec<(String, String)> = own.into_iter().filter(|(n, _)| local.contains(n)).filter_map(|(n, t)| Some((n, t?))).collect();
    manifests.extend(
        all.iter().filter(|(p, f, _)| *f == crate::plugin_manifest::FILE && builtin.iter().any(|b| b == p) && !local.iter().any(|l| l == p)).map(|(p, _, t)| (p.to_string(), t.to_string())),
    );
    let names: Vec<String> = local.into_iter().chain(builtin).collect();
    let deps = crate::plugin_manifest::deps_of(&manifests);
    let order = crate::plugin_manifest::plugin_order(&names, &deps).unwrap_or_else(|_| {
        let mut n = names.clone();
        n.sort();
        n
    });
    (order, crate::plugin_manifest::by_file_name(&main))
}

/// The plugins the game in `dir` loads, in load order, for the code
/// analysis (`plugin-order` in a `code` request, crates/gay-ys-host/src/code.rs
/// `load_order_in`); None for the editor, which loads by file name.
pub fn plugin_load_order(disk: &dyn Disk, dir: &Path) -> Option<Vec<String>> {
    let (order, by_name) = load_order(disk, dir, PACKAGES);
    (!by_name).then_some(order)
}

/// The prefixes the game in `dir`'s own plugins' public names take, for
/// the lint (`plugin-prefixes` in a `code` request,
/// crates/gay-formats/src/plugin_manifest.rs `prefixes`): its plugins/ folders that it loads.
pub fn plugin_prefixes(disk: &dyn Disk, dir: &Path) -> serde_json::Map<String, serde_json::Value> {
    let (local, _) = wanted_plugins(disk, dir);
    let manifests: Vec<(String, String)> = own_plugins(disk, dir).into_iter().filter_map(|(n, t)| Some((n, t?))).collect();
    crate::plugin_manifest::prefixes(&local, &manifests)
}

/// The game's source files in load order, then main.ys: the
/// `plugins/<name>/*.ys` of the plugins it requires, each plugin after the
/// ones it requires and its files by file name, then `src/*.ys` by file
/// name (docs/plugins.md, "Load order"). The editor, whose `requires:`
/// names `plugins/*`, loads them all by file name instead, src/ first on a
/// tie, so a tool (`60-ruler.ys`) loads after the helpers it uses
/// (`src/40-view.ys`). The prelude comes before them all and the driver
/// after.
pub fn sources(disk: &dyn Disk, dir: &Path) -> Vec<PathBuf> {
    let ys_in = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = disk.list(d).unwrap_or_default();
        v.retain(|p| disk.is_file(p) && p.extension().is_some_and(|x| x == "ys"));
        v
    };
    let mut files = ys_in(&dir.join("src"));
    let (plugins, _) = wanted_plugins(disk, dir);
    for p in &plugins {
        files.extend(ys_in(&dir.join("plugins").join(p)));
    }
    let (order, by_name) = load_order(disk, dir, PACKAGES);
    let rel = |p: &Path| p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
    files.sort_by_key(|p| crate::plugin_manifest::source_key(&rel(p), &order, by_name));
    files.push(dir.join("main.ys"));
    files
}

/// Each manifest, `plugins/<name>/plugin.yaml`, of the plugins the game
/// requires that have one, sorted (crates/gay-formats/src/plugin_manifest.rs).
pub fn plugin_manifests(disk: &dyn Disk, dir: &Path) -> Vec<PathBuf> {
    let (plugins, _) = wanted_plugins(disk, dir);
    plugins.iter().map(|p| dir.join("plugins").join(p).join(crate::plugin_manifest::FILE)).filter(|p| disk.is_file(p)).collect()
}

pub use crate::plugin_manifest::Setup as PluginSetup;

/// Add the code of the built-in plugins that `files` (a game's YS files,
/// by path relative to the game folder) ask for, as `plugins/<name>/<file>`,
/// and the functions of the game's `kind: wasm` plugins (in `dir`) as
/// stand-in YS files, for code analysis (the Code tool,
/// `gay lsp`, `gay lint`).
#[cfg(not(target_arch = "wasm32"))]
pub fn add_builtin_texts(dir: &Path, files: &mut Vec<(String, String)>) {
    let own: Vec<(String, String)> = own_plugins(&crate::platform::Native, dir).into_iter().filter_map(|(n, t)| Some((n, t?))).collect();
    crate::plugin_manifest::add_builtin_texts(files, &own, PACKAGES);
    let (local, _) = wanted_plugins(&crate::platform::Native, dir);
    let manifests: Vec<(String, String)> = own.into_iter().filter(|(n, _)| local.contains(n)).collect();
    files.extend(crate::plugin_manifest::wasm_stubs(&manifests));
}

/// In the browser the Code tool has no game folder on disk to read the
/// game's own plugins from: only the built-in ones are added.
#[cfg(target_arch = "wasm32")]
pub fn add_builtin_texts(_dir: &Path, files: &mut Vec<(String, String)>) {
    crate::plugin_manifest::add_builtin_texts(files, &[], PACKAGES);
}

/// The fonts of the game in `dir` by name: those in its assets/, and its
/// packages' (the top of each one's assets/) as `pack://<pack>/<stem>`.
pub fn game_fonts(disk: &dyn Disk, dir: &Path) -> Vec<(String, PathBuf)> {
    let mut fonts = crate::fonts::font_files(disk.list(&dir.join("assets")).unwrap_or_default());
    for (pack, d) in crate::packs::all(disk, dir) {
        let files = crate::fonts::font_files(disk.list(&d.join("assets")).unwrap_or_default());
        fonts.extend(files.into_iter().map(|(n, p)| (format!("{}{pack}/{n}", crate::packs::SCHEME), p)));
    }
    // A package font the game's config replaces measures as the replacement.
    let o = crate::packs::overrides(dir);
    let found: Vec<(String, PathBuf)> = fonts.clone();
    for (name, path) in &mut fonts {
        if let Some(to) = o.get(name)
            && let Some((_, p)) = found.iter().find(|(n, _)| n == to)
        {
            *path = p.clone();
        }
    }
    fonts
}

/// The built-in plugins' names.
pub fn builtin_names() -> Vec<&'static str> {
    let mut v: Vec<&str> = PACKAGES.iter().map(|(p, _, _)| *p).collect();
    v.dedup();
    v
}

/// The game's source files with their text, in load order (see [`sources`]),
/// with the built-in plugins it asks for ([`PACKAGES`], as
/// `plugins/<name>/<file>.ys`) in their place like a plugin of its own,
/// and those plugins' names. main.ys stays last.
pub fn game_texts(disk: &dyn Disk, dir: &Path) -> Result<(Vec<(String, String)>, Vec<String>)> {
    game_texts_with(disk, dir, PACKAGES)
}

pub(super) fn game_texts_with(disk: &dyn Disk, dir: &Path, all: &[(&str, &str, &str)]) -> Result<(Vec<(String, String)>, Vec<String>)> {
    let mut texts = Vec::new();
    for p in sources(disk, dir) {
        let text = disk.read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
        let name = p.strip_prefix(dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        texts.push((name, text));
    }
    let (_, packages) = wanted_with(disk, dir, all);
    if packages.is_empty() {
        return Ok((texts, packages));
    }
    let main = texts.pop();
    for (p, f, t) in all {
        if f.ends_with(".ys") && packages.iter().any(|w| w == p) {
            texts.push((format!("plugins/{p}/{f}"), t.to_string()));
        }
    }
    let (order, by_name) = load_order(disk, dir, all);
    texts.sort_by_key(|(n, _)| crate::plugin_manifest::source_key(n, &order, by_name));
    texts.extend(main);
    Ok((texts, packages))
}

/// Read and check the game's plugin manifests. `sources` are its source
/// files relative to the game folder (`plugins/<name>/<file>.ys`); a plugin
/// is a folder with .ys files or a manifest. A bad manifest is the error.
pub fn plugin_setup<'a>(disk: &dyn Disk, dir: &Path, sources: impl IntoIterator<Item = &'a str>, packages: &[String]) -> Result<PluginSetup, String> {
    let sources: Vec<String> = sources.into_iter().map(str::to_string).collect();
    let natives = gay_ys_host::plugins::names();
    let others: Vec<&str> = crate::capabilities::ALL.iter().copied().chain(natives.iter().copied()).collect();
    crate::plugin_manifest::setup(&sources, &package_manifests(disk, dir, packages)?, &others)
}

/// The `exports:` of each package that has one, from its manifest text
/// ((name, text), as [`package_manifests`] gives them), plus the old paths
/// of its `renamed:`, which aren't internal files but moved public ones.
pub fn package_exports(manifests: &[(String, String)]) -> Vec<(String, Vec<String>)> {
    manifests
        .iter()
        .filter_map(|(n, t)| {
            let v = crate::plugin_manifest::parse(n, t).ok()?;
            let mut ex = crate::pack_exports::exports_of(n, v.get("exports")).ok()??;
            // An old address in `renamed:` already warns when it's read
            // (crates/gay-core/src/pack_override.rs), with the new address to use instead.
            ex.extend(crate::plugin_manifest::renamed_of(n, v.get("renamed")).unwrap_or_default().into_iter().map(|(old, _)| old));
            Some((n.clone(), ex))
        })
        .collect()
}

/// The manifests of the game's packages, (name, text): the built-in
/// packages it loads (`packages`), then its plugins that have one.
pub fn package_manifests(disk: &dyn Disk, dir: &Path, packages: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut manifests: Vec<(String, String)> = PACKAGES
        .iter()
        .filter(|(p, f, _)| *f == crate::plugin_manifest::FILE && packages.iter().any(|w| w == p))
        .map(|(p, _, t)| (p.to_string(), t.to_string()))
        .collect();
    for p in plugin_manifests(disk, dir) {
        let Some(name) = p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()) else { continue };
        let text = disk.read_to_string(&p).map_err(|e| format!("reading plugins/{name}/{}: {e}", crate::plugin_manifest::FILE))?;
        manifests.push((name, text));
    }
    Ok(manifests)
}

/// The files a hot reload watches: the sources (`sources`), then the
/// plugins' manifests, then the modules of the `kind: wasm` plugins.
pub(super) fn watched(disk: &dyn Disk, dir: &Path) -> Vec<PathBuf> {
    let mut files = sources(disk, dir);
    let manifests = plugin_manifests(disk, dir);
    let texts: Vec<(String, String)> = manifests
        .iter()
        .filter_map(|p| Some((p.parent()?.file_name()?.to_string_lossy().into_owned(), disk.read_to_string(p).ok()?)))
        .collect();
    files.extend(manifests);
    for (name, spec) in crate::plugin_manifest::wasm_plugins(&texts) {
        files.push(dir.join("plugins").join(name).join(spec.module));
    }
    files
}

/// A `kind: wasm` plugin's functions as the runtime takes them.
pub fn wasm_functions(spec: &crate::plugin_manifest::WasmSpec) -> Vec<gay_ys_host::WasmFunction> {
    spec.functions
        .iter()
        .map(|f| gay_ys_host::WasmFunction { export: f.export.clone(), name: f.name.clone(), args: f.args.clone(), doc: f.doc.clone() })
        .collect()
}
