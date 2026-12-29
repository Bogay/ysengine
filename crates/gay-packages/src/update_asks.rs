//! What a new version of a package asks for that the installed one didn't
//! (`gay pkg update`, docs/plugins.md "Updates that ask for more"): another kind,
//! more `requires` (capabilities and packages it will fetch), `override` of
//! a built-in plugin. A `kind: source` package is a program that runs on the
//! player's machine, so every update of one asks. The update waits for a
//! yes before it writes anything.
//!
//! The old side is the installed `plugin.yaml`, which `pkg update` already
//! refuses to replace when it was changed (without `--force`); the new side
//! is the fetched files' own, inside their hash and signature, never a
//! registry's index.

use anyhow::{bail, Result};
use gay_formats::{plugin_manifest, plugin_wants};
use serde_json::Value;
use std::path::Path;

/// Whether an update that asks for more may go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    /// Ask on the terminal; refuse when there is none.
    Ask,
    /// `--accept`: go on, saying what it asks for.
    Yes,
    /// Refuse (the editor's request without `"accept" true`).
    No,
}

/// The installed `plugins/<name>/plugin.yaml`, read; `None` when it has none
/// or isn't installed.
pub fn installed(game: &Path, name: &str) -> Option<Value> {
    let text = std::fs::read_to_string(game.join("plugins").join(name).join(plugin_manifest::FILE)).ok()?;
    plugin_manifest::parse("(installed)", &text).ok()
}

fn kind(m: Option<&Value>) -> String {
    m.and_then(|m| m.get("kind")).and_then(Value::as_str).unwrap_or("ys").to_string()
}

fn requires(m: Option<&Value>) -> Vec<String> {
    plugin_manifest::requires_with_ids(plugin_manifest::FILE, m.and_then(|m| m.get("requires"))).unwrap_or_default().into_iter().map(|r| r.0).collect()
}

fn overrides(m: Option<&Value>) -> bool {
    m.and_then(|m| m.get("override")).and_then(Value::as_bool).unwrap_or(false)
}

/// The files an editor plugin may read and write; None is the whole folder.
fn files(m: Option<&Value>) -> Option<plugin_wants::Files> {
    plugin_wants::files_of(plugin_manifest::FILE, m.and_then(|m| m.get("wants"))).unwrap_or_default()
}

/// The files `new` wants that `old` (the installed manifest) didn't. A
/// plugin without `wants:` had the whole folder, so it can't ask for more.
fn more_files(old: Option<&Value>, new: Option<&Value>) -> Vec<String> {
    let Some(had) = files(old) else { return Vec::new() };
    let Some(wants) = files(new) else {
        return vec!["as an editor plugin it now reads and writes any file you edit (it has no wants: any more)".to_string()];
    };
    [("read", &wants.read, &had.read), ("write", &wants.write, &had.write)]
        .into_iter()
        .filter_map(|(verb, now, before)| {
            let more: Vec<&str> = now.iter().filter(|g| !before.contains(g)).map(String::as_str).collect();
            (!more.is_empty()).then(|| format!("as an editor plugin it may now {verb} {}", more.join(", ")))
        })
        .collect()
}

/// What `new` asks for beyond `old`, one line each; empty when nothing.
pub fn asks(name: &str, old: Option<&Value>, new: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    let (was, is) = (kind(old), kind(new));
    if was != is {
        out.push(format!("its kind changes from {was} to {is}"));
    }
    if is == plugin_manifest::SOURCE {
        out.push("it is kind: source, a program that runs on this machine: every update of one asks".to_string());
    }
    let had = requires(old);
    let more: Vec<String> = requires(new).into_iter().filter(|r| !had.contains(r)).collect();
    if !more.is_empty() {
        out.push(format!("it now requires {} (capabilities it may use, or packages that come with it)", more.join(", ")));
    }
    if overrides(new) && !overrides(old) {
        out.push(format!("it now stands in for the built-in plugin {name} (override: true)"));
    }
    out.extend(more_files(old, new));
    out
}

/// `pkg add`: say what a package asks for (beyond the copy it replaces, if
/// any), without asking; adding it is the yes.
pub fn tell(name: &str, asks: &[String]) {
    if !asks.is_empty() {
        println!("{name} asks for:");
        for a in asks {
            println!("  - {a}");
        }
    }
}

/// Say what the update of `name` to `version` asks for and go on only with a
/// yes. Nothing asked: go on.
pub fn confirm(name: &str, version: &str, asks: &[String], accept: Accept) -> Result<()> {
    if asks.is_empty() {
        return Ok(());
    }
    eprintln!("{name} {version} asks for more than the version installed:");
    for a in asks {
        eprintln!("  - {a}");
    }
    match accept {
        Accept::Yes => Ok(()),
        Accept::No => bail!("{name} {version} was not updated: it asks for more than before ({}); accept it to update", asks.join("; ")),
        Accept::Ask => {
            use std::io::{IsTerminal as _, Write as _};
            if !std::io::stdin().is_terminal() {
                bail!("{name} was not updated: it asks for more than before; give --accept to take it");
            }
            eprint!("update {name} anyway? [y/N] ");
            let _ = std::io::stderr().flush();
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            if matches!(line.trim(), "y" | "Y" | "yes") {
                Ok(())
            } else {
                bail!("{name} was not updated");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_a_new_version_asks_for() {
        let old = json!({"name": "trail", "requires": ["math"]});
        assert!(asks("trail", Some(&old), Some(&json!({"name": "trail", "kind": "ys", "requires": ["math"]}))).is_empty());
        assert!(asks("trail", Some(&old), Some(&json!({"name": "trail", "requires": []}))).is_empty(), "less is fine");
        let a = asks("trail", Some(&old), Some(&json!({"name": "trail", "kind": "source", "requires": ["math", "http", {"name": "glow", "version": "1.0"}], "override": true})));
        assert_eq!(a.len(), 4, "{a:?}");
        assert!(a[0].contains("from ys to source") && a[1].contains("kind: source") && a[2].contains("http, glow") && a[3].contains("override"), "{a:?}");
        // A source package asks every time; one with no plugin.yaml before is ys.
        let src = json!({"name": "tool", "kind": "source"});
        assert_eq!(asks("tool", Some(&src), Some(&src)).len(), 1);
        assert_eq!(asks("tool", None, Some(&json!({"name": "tool", "requires": ["net"]}))).len(), 1);
        assert!(confirm("trail", "2.0", &[], Accept::No).is_ok());
        assert!(confirm("trail", "2.0", &a, Accept::Yes).is_ok());
        assert!(confirm("trail", "2.0", &a, Accept::No).unwrap_err().to_string().contains("not updated"));
    }

    #[test]
    fn more_files_ask() {
        let m = |w: Value| json!({"name": "art", "wants": {"files": w}});
        let (none, some) = (json!({"name": "art"}), m(json!({"read": ["data/**"], "write": ["assets/**"]})));
        let ask = |a: &Value, b: &Value| asks("art", Some(a), Some(b));
        assert!(ask(&some, &some).is_empty() && ask(&none, &some).is_empty() && ask(&none, &none).is_empty());
        assert!(ask(&some, &m(json!({"write": ["assets/**"]}))).is_empty(), "less is fine");
        assert!(ask(&some, &none)[0].contains("any file"));
        let a = ask(&some, &m(json!({"read": ["data/**", "main.ys"], "write": ["assets/**", "scenes/**"]})));
        assert_eq!(a, ["as an editor plugin it may now read main.ys", "as an editor plugin it may now write scenes/**"]);
    }

    /// `pkg update` stops before it writes a version that asks for more,
    /// until it is accepted (the editor's `"accept" true`, `--accept`).
    #[test]
    fn an_update_that_asks_for_more_waits_for_a_yes() {
        let root = gay_test_tmp::dir().join(format!("gay-update-asks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (g, d, wisp) = (root.join("game"), root.join("src/trail"), root.join("src/wisp"));
        for f in [&g, &d, &wisp] {
            std::fs::create_dir_all(f).unwrap();
        }
        let wisp_at = |v: &str| std::fs::write(wisp.join("plugin.yaml"), format!("name: wisp\nversion: \"{v}\"\n")).unwrap();
        std::fs::write(g.join("main.ys"), "!ys-0\n").unwrap();
        let version = |v: &str, more: &str| {
            std::fs::write(d.join("plugin.yaml"), format!("name: trail\nversion: \"{v}\"\n{more}")).unwrap();
            std::fs::write(d.join("05-trail.ys"), format!("!ys-0\ndefn trail-v(): \"{v}\"\n")).unwrap();
        };
        let pkg = |r: Value| crate::pkg::answer(&g, &r);
        let installed = || installed(&g, "trail").and_then(|m| m.get("version").cloned());
        version("1.0", "requires: [http]\n");
        pkg(json!({"fs": "pkg", "op": "add", "source": d.to_str().unwrap()})).unwrap();
        version("1.1", "requires: [http]\n");
        pkg(json!({"fs": "pkg", "op": "update", "name": "trail"})).unwrap();
        assert_eq!(installed(), Some(json!("1.1")), "nothing more: no question");
        wisp_at("1.0");
        pkg(json!({"fs": "pkg", "op": "add", "source": wisp.to_str().unwrap()})).unwrap();
        version("1.2", "requires: [http, net]\n");
        wisp_at("1.1");
        let e = pkg(json!({"fs": "pkg", "op": "update"})).unwrap_err();
        assert!(e.contains("asks for more") && e.contains("net"), "{e}");
        assert_eq!(installed(), Some(json!("1.1")), "left as it was");
        assert_eq!(super::installed(&g, "wisp").and_then(|m| m.get("version").cloned()), Some(json!("1.1")), "wisp, after trail, still updates");
        let e = crate::pkg::tests::run(["update", g.to_str().unwrap()].map(String::from).into_iter()).unwrap_err().to_string();
        assert!(e.contains("--accept"), "no terminal under cargo test: {e}");
        pkg(json!({"fs": "pkg", "op": "update", "name": "trail", "accept": true})).unwrap();
        assert_eq!(installed(), Some(json!("1.2")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
