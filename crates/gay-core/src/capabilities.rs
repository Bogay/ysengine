//! Config `requires:`: the capabilities a game can't run without, such as
//! `requires: [webgpu, physics]`, the built-in plugins it loads
//! (`requires: [hex]`, docs/plugins.md) and the native plugins it calls
//! (`requires: [spatial]`, docs/plugins.md "Native plugins"). The engine checks them before the game
//! starts and refuses with a message that names what is missing, instead of
//! the game running without it. An unknown name is an error too: it means
//! the game was made for a newer engine.
//!
//! The browser runs this file too: web/engine uses it from gay-core
//! (`checkRequires` there) and passes what the page lacks. docs/game-api.md's
//! config section and docs/stability.md list the names.

use anyhow::{bail, Result};
use crate::platform::Platform;
use serde_json::Value;

/// Every capability a game can ask for, in the order the docs list them.
pub const ALL: &[&str] = &["webgpu", "shaders", "3d", "physics", "net", "http", "audio", "gamepad", "clipboard"];

/// Why this desktop engine lacks `name`, or None when it has it. The
/// renderer, physics, online play and HTTP are always built in; sound,
/// gamepads and the clipboard are cargo features (on by default).
pub fn native_missing(name: &str) -> Option<String> {
    let why = match name {
        "audio" if !cfg!(feature = "audio") => "this engine was built without the audio feature",
        "gamepad" if !cfg!(feature = "gamepad") => "this engine was built without the gamepad feature",
        "clipboard" if !cfg!(feature = "clipboard") => "this engine was built without the clipboard feature",
        _ => return None,
    };
    Some(why.to_string())
}

/// Check config `requires:` against `platform`. `loaded` are the
/// plugins the game loaded (built-in plugins and its own `plugins/<name>/`,
/// which stands in for the built-in of that name), `builtin` all the
/// built-in plugins this engine has, `native` its native plugins.
pub fn check_requires(need: Option<&Value>, platform: &dyn Platform, loaded: &[String], builtin: &[&str], native: &[&str]) -> Result<()> {
    let missing = |name: &str| if native.contains(&name) { None } else { platform.missing(name) };
    check_requires_with(need, missing, host(platform), loaded, builtin, native)
}

/// What a message calls the program that runs the game.
fn host(platform: &dyn Platform) -> &'static str {
    if platform.page() { "browser" } else { "engine" }
}

/// `missing(name)` says why a known capability or native plugin is missing,
/// or None. `host` names what runs the game in the message: "engine" or
/// "browser".
pub fn check_requires_with(
    need: Option<&Value>,
    missing: impl Fn(&str) -> Option<String>,
    host: &str,
    loaded: &[String],
    builtin: &[&str],
    native: &[&str],
) -> Result<()> {
    let names = match need {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Array(a)) => a,
        Some(other) => bail!("config requires: want a list of capabilities like [physics], got {other}"),
    };
    let mut lacks = Vec::new();
    for n in names {
        let Some(name) = n.as_str() else {
            bail!("config requires: want capability names like physics, got {n}");
        };
        // A plugin's full id (bogay.dev/trail) is its short name here.
        let name = crate::plugin_manifest::short_name(name);
        // Every folder in plugins/ (crates/gay-formats/src/plugin_manifest.rs ALL_LOCAL).
        if name == "plugins/*" {
            continue;
        }
        // A native plugin's YS half can be a built-in plugin of the same
        // name (yarn): loaded, it still needs the natives.
        let is_loaded = loaded.iter().any(|l| l == name);
        if is_loaded && !native.contains(&name) {
            continue;
        }
        if !is_loaded && builtin.contains(&name) {
            bail!(
                "config requires the built-in plugin {name}, but it wasn't loaded: write the list on one line \
                 in config(), like requires: [{name}], so the engine sees it before running the game"
            );
        }
        if !ALL.contains(&name) && !native.contains(&name) {
            bail!(
                "config requires: unknown capability or plugin {name:?}; a newer GAY Engine may have it (this one knows {}{})",
                ALL.join(", "),
                builtin.iter().chain(native).map(|b| format!(", {b}")).collect::<String>()
            );
        }
        if let Some(why) = missing(name) {
            lacks.push(format!("{name} ({why})"));
        }
    }
    if !lacks.is_empty() {
        bail!("this game needs {}, which this {host} doesn't have", lacks.join(", "));
    }
    Ok(())
}

/// Check the capabilities that a game's plugins require (`needs`,
/// `(capability, plugin)` from crates/gay-formats/src/plugin_manifest.rs `capabilities_of`)
/// against `platform`.
pub fn check_plugin_needs(needs: &[(String, String)], platform: &dyn Platform) -> Result<()> {
    check_plugin_needs_with(needs, |name| platform.missing(name), host(platform))
}

/// [`check_plugin_needs`] with `missing` and `host` as in
/// [`check_requires_with`]: the error names the plugin that asked.
pub fn check_plugin_needs_with(needs: &[(String, String)], missing: impl Fn(&str) -> Option<String>, host: &str) -> Result<()> {
    let lacks: Vec<String> = needs.iter().filter_map(|(c, by)| missing(c).map(|why| format!("{c} ({why}; the plugin {by} requires it)"))).collect();
    if !lacks.is_empty() {
        bail!("this game needs {}, which this {host} doesn't have", lacks.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn without_audio(name: &str) -> Option<String> {
        (name == "audio").then(|| "built without it".to_string())
    }

    #[test]
    fn requires() {
        let check = |v: Value| check_requires_with(Some(&v), without_audio, "engine", &[], &[], &[]);
        assert!(check_requires_with(None, without_audio, "engine", &[], &[], &[]).is_ok());
        assert!(check(json!(null)).is_ok());
        assert!(check(json!([])).is_ok());
        assert!(check(json!(["webgpu", "physics", "3d"])).is_ok());
        let e = check(json!(["physics", "audio"])).unwrap_err().to_string();
        assert_eq!(e, "this game needs audio (built without it), which this engine doesn't have");
        let e = check_requires_with(Some(&json!(["audio"])), without_audio, "browser", &[], &[], &[]).unwrap_err().to_string();
        assert_eq!(e, "this game needs audio (built without it), which this browser doesn't have");
        let e = check(json!(["teleport"])).unwrap_err().to_string();
        assert!(e.contains("unknown capability or plugin \"teleport\"") && e.contains("newer GAY Engine") && e.contains("webgpu"), "{e}");
        assert!(check(json!("physics")).unwrap_err().to_string().contains("want a list"));
        assert!(check(json!([1])).unwrap_err().to_string().contains("want capability names"));
        // What a plugin's manifest requires, checked the same way.
        let needs = vec![("physics".to_string(), "geom".to_string()), ("audio".to_string(), "chime".to_string())];
        let e = check_plugin_needs_with(&needs, without_audio, "browser").unwrap_err().to_string();
        assert_eq!(e, "this game needs audio (built without it; the plugin chime requires it), which this browser doesn't have");
        assert!(check_plugin_needs_with(&needs[..1], without_audio, "engine").is_ok());
        // The desktop engine built with its default features has them all.
        if cfg!(all(feature = "audio", feature = "gamepad", feature = "clipboard")) {
            assert!(check_requires(Some(&json!(ALL)), &crate::platform::Native, &[], &[], &[]).is_ok());
        }
    }

    #[test]
    fn requires_names_built_in_packages() {
        let loaded = ["hex".to_string()];
        let check = |v: Value| check_requires_with(Some(&v), without_audio, "engine", &loaded, &["hex", "procgen"], &[]);
        assert!(check(json!(["physics", "hex"])).is_ok());
        let e = check(json!(["procgen"])).unwrap_err().to_string();
        assert!(e.contains("built-in plugin procgen") && e.contains("requires: [procgen]"), "{e}");
        let e = check(json!(["teleport"])).unwrap_err().to_string();
        assert!(e.contains("procgen"), "{e}");
    }

    #[test]
    fn requires_names_native_plugins() {
        let check = |v: Value| check_requires(Some(&v), &crate::platform::Native, &[], &[], &["spatial"]);
        assert!(check(json!(["physics", "spatial"])).is_ok());
        let e = check(json!(["teleport"])).unwrap_err().to_string();
        assert!(e.contains(", spatial"), "{e}");
    }

    #[test]
    fn docs_list_every_capability() {
        for (file, text) in [("docs/game-api.md", include_str!("../../../docs/game-api.md")), ("docs/stability.md", include_str!("../../../docs/stability.md"))] {
            for name in ALL {
                assert!(text.contains(&format!("`{name}`")), "{file} doesn't list the capability `{name}`");
            }
        }
    }
}
