//! Checks on a package and the game: its manifest, what it requires, the game's `requires:` and
//! whether its files changed.

use super::fetch::{fetch, read_tree};
use super::{add_reg, put_in};
use anyhow::{anyhow, bail, Context, Result};
use gay_formats::package::{self, Entry, Files, Source};
use gay_formats::plugin_manifest;
use serde_json::Value;
use std::fs;
use std::path::Path;

/// The package's manifest, checked as the engine will, and its name.
pub(super) fn manifest(files: &Files, name_hint: Option<&str>, given: Option<&str>) -> Result<(String, Option<Value>)> {
    let raw = match files.iter().find(|(p, _)| p == plugin_manifest::FILE) {
        Some((_, b)) => {
            let text = std::str::from_utf8(b).map_err(|_| anyhow!("{}: not UTF-8 text", plugin_manifest::FILE))?;
            Some(plugin_manifest::parse("(package)", text).map_err(|e| anyhow!("{e}"))?)
        }
        None => None,
    };
    let declared = raw.as_ref().and_then(|m| m.get("name")).and_then(Value::as_str).map(str::to_string);
    let name = match (given, &declared) {
        (Some(g), Some(d)) if g != d => bail!("the package calls itself {d} in its plugin.yaml, not {g}: leave out --name"),
        (Some(g), _) => g.to_string(),
        (None, Some(d)) => d.clone(),
        (None, None) => name_hint.map(str::to_string).ok_or_else(|| anyhow!("can't tell the package's name: give --name"))?,
    };
    if !package::valid_name(&name) {
        bail!("{name:?} is not a package name (letters, digits, -, _ and ., starting with a letter or digit)");
    }
    if !files.iter().any(|(p, _)| !p.contains('/') && (p.ends_with(".ys") || p == plugin_manifest::FILE)) {
        bail!("{name}: not a plugin: no .ys files or {} at its top (use --subdir for a package in a folder)", plugin_manifest::FILE);
    }
    let checked = match &raw {
        Some(v) => {
            let (m, warnings) = plugin_manifest::check(&name, v).map_err(|e| anyhow!("{e}"))?;
            for w in warnings {
                eprintln!("warning: {w}");
            }
            Some(m)
        }
        None => None,
    };
    if let Some(f) = checked.as_ref().and_then(|m| m.get("license_file")).and_then(Value::as_str)
        && !files.iter().any(|(p, _)| p == f)
    {
        bail!("{name}: its {} names license_file: {f}, but the package has no such file", plugin_manifest::FILE);
    }
    if let Some(m) = checked.as_ref().and_then(Value::as_object)
        && m.get("kind").and_then(Value::as_str) == Some(plugin_manifest::WASM)
    {
        let module = plugin_manifest::wasm_of(&name, plugin_manifest::FILE, m).map_err(|e| anyhow!("{e}"))?.module;
        if !files.iter().any(|(p, _)| *p == module) {
            bail!("{name} is kind: wasm, but the package has no {module}, its module: build it first (or name it in module:)");
        }
    }
    if checked.as_ref().and_then(|m| m["kind"].as_str()) == Some(plugin_manifest::ASSETS)
        && let Some((p, _)) = files.iter().find(|(p, _)| p.ends_with(".ys"))
    {
        bail!("{name} is kind: assets, which can't have code, but it has {p}: an asset pack holds no .ys files");
    }
    Ok((name, checked))
}

/// Whether `r`, a name a plugin requires, needs no folder: a built-in
/// plugin, a capability or a native plugin.
pub(super) fn needs_no_folder(r: &str) -> bool {
    gay_core::game::builtin_names().contains(&r) || gay_core::capabilities::ALL.contains(&r) || gay_ys_host::plugins::names().contains(&r)
}

/// Fetch what the plugin `name`, just added from `src` (`subdir` in it),
/// requires that the game doesn't have (docs/plugins.md, "Dependencies"):
/// from the same source when it has a folder of that name beside this
/// one (`plugins/geom` next to `plugins/trail`), else from the game's
/// registry by its full id when it was named by one and the game names a
/// registry; else a warning. `seen` stops a loop.
pub(super) fn add_deps(game: &Path, name: &str, requires: &[plugin_manifest::Required], src: &Source, subdir: &str, seen: &mut std::collections::BTreeSet<String>) -> Result<()> {
    seen.insert(name.to_string());
    for (r, _, id) in requires {
        let r = r.as_str();
        if needs_no_folder(r) || game.join("plugins").join(r).is_dir() || seen.contains(r) {
            continue;
        }
        // Beside it in the same source: a sibling of its --subdir, or of
        // the folder it came from.
        let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
        let beside = match (src, Path::new(subdir).parent()) {
            (_, Some(p)) if !subdir.is_empty() => Some((src.clone(), slash(&p.join(r)))),
            (Source::Path { path }, _) if subdir.is_empty() => Path::new(path).parent().map(|p| (Source::Path { path: slash(&p.join(r)) }, String::new())),
            _ => None,
        };
        if let Some((from, sub)) = beside
            && let Ok((files, resolved, tag)) = fetch(game, &from, &sub)
            && let Ok((got, dm)) = manifest(&files, Some(r), None)
            && got == r
            && id.as_deref().is_none_or(|id| manifest_id(dm.as_ref()) == Some(id))
        {
            let hash = package::tree_hash(&files);
            let e = Entry { source: from.text(), resolved: resolved.clone(), subdir: sub.clone(), version: None, hash, purl: None, extra: Default::default() };
            let version = put_in(game, r, &files, dm.as_ref(), e, tag.as_deref(), false)?;
            println!("added {r}{} from {resolved} (required by {name})", version.map(|v| format!(" {v}")).unwrap_or_default());
            add_deps(game, r, &raw_requires(&files), &from, &sub, seen)?;
            continue;
        }
        // A registry has packages by full id only.
        if let Some(id) = id
            && let Ok(reg) = crate::registry::choose(None, Some(game))
        {
            add_reg(game, id, "", &reg, false, None, Some(name), seen)?;
            continue;
        }
        eprintln!(
            "warning: {name} needs the plugin {}, which this game doesn't have and {} has no plugins/{r} beside it: add it with `gay pkg add`",
            id.as_deref().unwrap_or(r),
            src.text()
        );
    }
    Ok(())
}

/// What a package's plugin.yaml `requires:` lists, full ids kept.
pub(super) fn raw_requires(files: &Files) -> Vec<plugin_manifest::Required> {
    files
        .iter()
        .find(|(p, _)| p == plugin_manifest::FILE)
        .and_then(|(_, b)| std::str::from_utf8(b).ok())
        .and_then(|t| plugin_manifest::parse("(package)", t).ok())
        .and_then(|m| plugin_manifest::requires_with_ids(plugin_manifest::FILE, m.get("requires")).ok())
        .unwrap_or_default()
}

/// A checked manifest's `id:`.
pub(super) fn manifest_id(m: Option<&Value>) -> Option<&str> {
    m.and_then(|m| m.get("id")).and_then(Value::as_str)
}

/// Turn the plugin `name` on in the game's config: add it to the one-line
/// `requires: [...]` in main.ys (docs/plugins.md, "Turning plugins on"),
/// or say how when there is none. A folder with no main.ys (the user's
/// editor plugins) has nothing to turn on.
pub(super) fn turn_on(game: &Path, name: &str) -> Result<()> {
    let main = game.join("main.ys");
    let Ok(text) = fs::read_to_string(&main) else { return Ok(()) };
    if gay_formats::plugin_manifest::requires_in_source(&text).iter().any(|n| n == name || n == gay_formats::plugin_manifest::ALL_LOCAL) {
        return Ok(());
    }
    match add_to_requires(&text, name) {
        Some(new) => {
            fs::write(&main, new).with_context(|| format!("writing {}", main.display()))?;
            println!("turned {name} on: added it to config's requires: in main.ys");
        }
        None => eprintln!("warning: {name} won't load until config() names it: add `requires: [{name}]` to config() in main.ys"),
    }
    Ok(())
}

/// `text` with `name` added to its first one-line `requires: [...]` list,
/// or None when it has none.
pub(super) fn add_to_requires(text: &str, name: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len() + name.len() + 2);
    let mut done = false;
    for line in text.split_inclusive('\n') {
        if !done
            && let Some(i) = line.find("requires")
            && let Some(open) = line[i..].find('[').map(|o| i + o)
            && line[i + "requires".len()..open].chars().all(|c| matches!(c, ':' | ' ' | '"' | '\''))
            && let Some(close) = line[open..].find(']').map(|c| open + c)
        {
            let inner = line[open + 1..close].trim();
            let sep = if inner.is_empty() { "" } else { ", " };
            out.push_str(&line[..open + 1]);
            out.push_str(inner);
            out.push_str(sep);
            out.push_str(name);
            out.push_str(&line[close..]);
            done = true;
        } else {
            out.push_str(line);
        }
    }
    done.then_some(out)
}

/// Did the files in `plugins/<name>/` change since the lock was written?
pub(super) fn changed(game: &Path, name: &str, e: &Entry) -> Result<Option<bool>> {
    let d = game.join("plugins").join(name);
    if !d.is_dir() {
        return Ok(None);
    }
    Ok(Some(package::tree_hash(&read_tree(&d)?) != e.hash))
}
