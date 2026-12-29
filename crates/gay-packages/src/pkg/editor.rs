//! What the scene editor asks of the package manager: its `{"fs": "pkg"}`
//! requests ([`answer`]), and the official editor plugins it offers for the
//! files a project has ([`offers`]).

use super::pack::{pack_assets, pack_game, upload_file};
use super::*;
use crate::registry::Reg;
use gay_formats::load::load;
use gay_formats::package::Listed;
use serde_json::json;

/// The registry of the official plugins, a GitHub repository served as plain
/// files (docs/plugins.md, "Editor tools").
const OFFICIAL_URL: &str = "https://raw.githubusercontent.com/Bogay/gay-plugins/main";

/// That registry's index.json when this engine was built. An editor plugin
/// is offered from here, so nothing is fetched before the user says yes, and
/// what is installed has the hash this engine was built with.
const OFFICIAL: &str = include_str!("../../official.json");

/// How far [`offers`] looks into a project.
const MAX_SEEN: usize = 20_000;
const MAX_DEPTH: usize = 8;

/// The official plugins and where they come from.
pub(super) struct Official {
    reg: String,
    list: Vec<Listed>,
}

/// One of them.
pub(super) struct One<'a> {
    reg: &'a str,
    listed: &'a Listed,
}

impl Official {
    /// The built-in list, or a folder registry's in `GAY_EDITOR_PLUGINS`
    /// (for trying a plugin before it is published).
    pub(super) fn get() -> Result<Official> {
        match std::env::var("GAY_EDITOR_PLUGINS") {
            Ok(dir) if !dir.trim().is_empty() => {
                let p = Path::new(dir.trim()).join("index.json");
                let text = fs::read_to_string(&p).with_context(|| format!("GAY_EDITOR_PLUGINS: reading {}", p.display()))?;
                Official::from_text(dir.trim(), &text)
            }
            _ => Official::from_text(OFFICIAL_URL, OFFICIAL),
        }
    }

    fn from_text(reg: &str, text: &str) -> Result<Official> {
        let gay_formats::load::Json(v) = load(text.as_bytes()).map_err(|e| anyhow!("{reg}: index.json: {e}"))?;
        let list = package::reg_list_from(&v).map_err(|e| anyhow!("{reg}: {e}"))?;
        Ok(Official { reg: reg.to_string(), list })
    }

    /// Bring the installed official plugins (only `names`, when given) that
    /// are older than this engine's list up to it: the lock names one exact
    /// version, so `pkg update` alone would keep that.
    pub(super) fn update(&self, root: &Path, names: &[String], force: bool) -> Result<()> {
        let lock = read_lock(root)?;
        for l in &self.list {
            let name = package::short_name(&l.name);
            let Some(e) = lock.packages.get(name) else { continue };
            let ours = matches!(parse_source(&e.source), Ok(Source::Registry { name, .. }) if name == l.name);
            let older = e.version.as_deref().and_then(package::Version::parse_full).is_none_or(|v| v < l.version);
            if ours && older && (names.is_empty() || names.iter().any(|n| n == name)) {
                One { reg: &self.reg, listed: l }.install(root, force)?;
            }
        }
        Ok(())
    }

    /// The one with this short name.
    pub(super) fn named(&self, name: &str) -> Option<One<'_>> {
        self.list.iter().find(|l| package::short_name(&l.name) == name).map(|listed| One { reg: &self.reg, listed })
    }
}

impl One<'_> {
    /// Install exactly the listed version, with the listed hash, into `root`
    /// ([`editor_root`]). `force` replaces files changed since.
    pub(super) fn install(&self, root: &Path, force: bool) -> Result<()> {
        fs::create_dir_all(root.join("plugins")).with_context(|| format!("making {}", root.join("plugins").display()))?;
        let mut seen = std::collections::BTreeSet::new();
        let l = self.listed;
        add_reg(root, &l.name, &l.version.to_string(), &Reg::parse(self.reg)?, force, Some(&l.hash), None, &mut seen)
    }
}

/// The official editor plugins that aren't installed, for `env.edit.offers`:
/// `{"project": <its full path>, "plugins": [{"name", "id", "version",
/// "description", "files"}]}`, with the project's files that each one opens
/// (at most three; empty when there is none). `editor` is the editor's own
/// folder, with the plugins it loads. Null when every one is there.
pub fn offers(editor: &Path, project: &Path) -> Value {
    let official = match Official::get() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("edit: {e:#}");
            return Value::Null;
        }
    };
    offers_of(&official, &[Some(editor.to_path_buf()), editor_root()], project)
}

fn offers_of(official: &Official, have: &[Option<PathBuf>], project: &Path) -> Value {
    let missing: Vec<&Listed> = official
        .list
        .iter()
        .filter(|l| !have.iter().flatten().any(|d| d.join("plugins").join(package::short_name(&l.name)).is_dir()))
        .collect();
    if missing.is_empty() {
        return Value::Null;
    }
    let mut files = vec![Vec::new(); missing.len()];
    for rel in project_files(project) {
        let lower = rel.to_lowercase();
        for (l, found) in missing.iter().zip(&mut files) {
            if found.len() < 3 && l.opens.iter().any(|end| lower.ends_with(end)) {
                found.push(rel.clone());
            }
        }
    }
    let plugins: Vec<Value> = missing
        .iter()
        .zip(files)
        .map(|(l, files)| json!({"name": package::short_name(&l.name), "id": l.name, "version": l.version.to_string(), "description": l.description, "files": files}))
        .collect();
    let project = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    json!({"project": project.to_string_lossy(), "plugins": plugins})
}

/// The project's files by `/` path, those nearest the top first, leaving out
/// hidden and output folders, plugins and links. It stops after [`MAX_SEEN`].
fn project_files(project: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut level = vec![String::new()];
    let mut seen = 0;
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for dir in &level {
            let Ok(rd) = fs::read_dir(project.join(dir)) else { continue };
            let mut entries: Vec<_> = rd.flatten().filter_map(|e| Some((e.file_name().into_string().ok()?, e.file_type().ok()?))).collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, ty) in entries {
                seen += 1;
                if seen > MAX_SEEN {
                    return out;
                }
                let rel = if dir.is_empty() { name.clone() } else { format!("{dir}/{name}") };
                if ty.is_file() {
                    out.push(rel);
                } else if ty.is_dir() && !name.starts_with('.') && !matches!(name.as_str(), "out" | "saves" | "plugins" | "target" | "node_modules") {
                    next.push(rel);
                }
            }
        }
        level = next;
    }
    out
}

/// An editor request `{"fs": "pkg", "op": ..}` on the folder being edited
/// (crates/gay-core/src/files.rs): "list" answers `{"packages": [...]}` (packages_json);
/// "add" (`source`, and `subdir` / `name` optionally), "update" (`name`, or
/// every package), "install" and "remove" (`name`) do what `gay pkg`
/// does and answer with the new list. They run while the editor waits, so a
/// fetch holds its frame. Nothing is replaced that was edited since it was
/// installed unless `force` is true. "offer" (`name`) installs an official
/// plugin ([`offers`]) for the editor itself, not the game, and answers
/// `{"installed": name}`. "allow" (`name`, `files`: `{"read" [...] "write"
/// [...]}`, or none for what its plugin.yaml wants) sets the files an editor
/// plugin may touch (editor_allow.rs) and answers `{"allow": {...}}`. "pack" packs files of the game as an
/// asset pack (`pack_assets`) and "game" the whole game as a game package
/// (`pack_game`); both answer with it, not the list.
pub fn answer(game: &Path, r: &Value) -> Result<Value, String> {
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    let force = r.get("force").and_then(Value::as_bool).unwrap_or(false);
    let done = match s("op").as_deref().unwrap_or("list") {
        "list" => Ok(()),
        "add" => {
            let src = s("source").ok_or("pkg add: give a source")?;
            add(game, &src, Opts { name: s("name"), subdir: s("subdir"), hash: s("hash"), force, registry: s("registry") })
        }
        "update" => {
            let accept = if r.get("accept") == Some(&Value::Bool(true)) { crate::update_asks::Accept::Yes } else { crate::update_asks::Accept::No };
            update(game, &s("name").into_iter().collect::<Vec<_>>(), force, accept)
        }
        "install" => install(game),
        "remove" => remove(game, &s("name").ok_or("pkg remove: which package?")?),
        "offer" => {
            let name = s("name").ok_or("pkg offer: which editor plugin?")?;
            let root = editor_root().ok_or("pkg offer: no user data folder (HOME is not set)")?;
            let official = Official::get().map_err(|e| format!("{e:#}"))?;
            let one = official.named(&name).ok_or_else(|| format!("pkg offer: {name} is not an official editor plugin"))?;
            one.install(&root, r.get("force").and_then(Value::as_bool).unwrap_or(false)).map_err(|e| format!("{e:#}"))?;
            return Ok(json!({"installed": name}));
        }
        "allow" => {
            let name = s("name").ok_or("pkg allow: which editor plugin?")?;
            let root = editor_root().ok_or("pkg allow: no user data folder (HOME is not set)")?;
            let files = gay_formats::plugin_wants::files_of("pkg allow", Some(r).filter(|r| r.get("files").is_some_and(|f| !f.is_null())))?;
            let allow = crate::editor_allow::set(&root, &name, files.as_ref()).map_err(|e| format!("{e:#}"))?;
            return Ok(json!({"allow": allow}));
        }
        "pack" => return pack_assets(game, r).map_err(|e| format!("{e:#}")),
        "game" => return pack_game(game, r).map_err(|e| format!("{e:#}")),
        "upload" => return upload_file(game, r).map_err(|e| format!("{e:#}")),
        other => return Err(format!("pkg: unknown op {other:?} (list, add, update, install, remove, offer, allow, pack, game or upload)")),
    };
    done.map_err(|e| format!("{e:#}"))?;
    Ok(serde_json::json!({"packages": packages_json(game).map_err(|e| format!("{e:#}"))?}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = gay_test_tmp::dir().join(format!("gay-offers-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_built_in_list_reads() {
        let o = Official::from_text(OFFICIAL_URL, OFFICIAL).unwrap();
        for l in &o.list {
            assert!(!l.opens.is_empty() && !l.description.is_empty(), "{l:?}");
        }
        assert!(o.named("ldtk-import").is_some() && o.named("aseprite-import").is_some());
        assert!(matches!(Reg::parse(&o.reg).unwrap(), Reg::Http(_)));
    }

    #[test]
    fn a_project_is_offered_what_opens_its_files() {
        let d = tmp("scan");
        for f in ["game/ldtk/World.LDTK", "game/out/x.aseprite", "game/plugins/p/y.aseprite", "game/main.ys", "root/plugins/other/a.ys"] {
            fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            fs::write(d.join(f), "").unwrap();
        }
        let o = Official::from_text("https://example.org/r", OFFICIAL).unwrap();
        let have = |p: &str| [Some(d.join(p)), None];
        let v = offers_of(&o, &have("root"), &d.join("game"));
        let files = |v: &Value, n: &str| v["plugins"].as_array().unwrap().iter().find(|p| p["name"] == n).map(|p| p["files"].clone());
        assert_eq!(files(&v, "ldtk-import"), Some(json!(["ldtk/World.LDTK"])));
        assert_eq!(files(&v, "aseprite-import"), Some(json!([])), "output and plugin folders are not the project's");
        assert!(Path::new(v["project"].as_str().unwrap()).is_absolute());
        // Installed ones are not offered again.
        for l in &o.list {
            fs::create_dir_all(d.join("root/plugins").join(package::short_name(&l.name))).unwrap();
        }
        assert_eq!(offers_of(&o, &have("root"), &d.join("game")), Value::Null);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_official_plugin_installs_as_listed_and_updates_with_the_list() {
        use crate::pkg::tests::{pkg_with, publish, signing};
        signing();
        let d = tmp("update");
        let (reg, root) = (d.join("reg"), d.join("root"));
        fs::create_dir_all(&reg).unwrap();
        let list = || Official::from_text(reg.to_str().unwrap(), &fs::read_to_string(reg.join("index.json")).unwrap()).unwrap();
        let version = || read_lock(&root).unwrap().packages["maps"].version.clone().unwrap();
        publish(&reg, &pkg_with(&d, "maps", "1.0.0", "")).unwrap();
        let old = list();
        publish(&reg, &pkg_with(&d, "maps", "1.1.0", "")).unwrap();
        old.named("maps").unwrap().install(&root, false).unwrap();
        assert_eq!(version(), "1.0.0", "the listed version, not the newest");
        old.update(&root, &[], false).unwrap();
        assert_eq!(version(), "1.0.0");
        // A newer engine's list, and a file changed by hand.
        let file = root.join("plugins/maps/05-maps.ys");
        fs::write(&file, "!ys-0\n").unwrap();
        assert!(list().update(&root, &["maps".into()], false).is_err(), "a changed plugin needs force");
        list().update(&root, &["other".into()], true).unwrap();
        assert_eq!(version(), "1.0.0", "only the named ones");
        list().update(&root, &["maps".into()], true).unwrap();
        assert_eq!(version(), "1.1.0");
        assert!(fs::read_to_string(&file).unwrap().contains("maps-v"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn only_a_listed_plugin_can_be_asked_for() {
        let e = answer(Path::new("."), &json!({"op": "offer", "name": "evil"}));
        assert!(e.unwrap_err().contains("not an official editor plugin"));
    }
}
