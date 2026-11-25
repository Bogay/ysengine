//! Config `requires:`: the capabilities a game can't run without, such as
//! `requires: [webgpu, physics]`. The engine checks them before the game
//! starts and refuses with a message that names what is missing, instead of
//! the game running without it. An unknown name is an error too: it means
//! the game was made for a newer engine.
//!
//! The browser runs this file too: web/engine compiles it with `#[path]`
//! (`checkRequires` there) and passes what the page lacks. README's config
//! section and docs/stability.md list the names.

use anyhow::{bail, Result};
use serde_json::Value;

/// Every capability a game can ask for, in the order the docs list them.
pub const ALL: &[&str] = &["webgpu", "shaders", "3d", "physics", "net", "http", "audio", "gamepad", "clipboard"];

/// Why this desktop engine lacks `name`, or None when it has it. The
/// renderer, physics, online play and HTTP are always built in; sound,
/// gamepads and the clipboard are cargo features (on by default).
fn native_missing(name: &str) -> Option<String> {
    let why = match name {
        "audio" if !cfg!(feature = "audio") => "this engine was built without the audio feature",
        "gamepad" if !cfg!(feature = "gamepad") => "this engine was built without the gamepad feature",
        "clipboard" if !cfg!(feature = "clipboard") => "this engine was built without the clipboard feature",
        _ => return None,
    };
    Some(why.to_string())
}

/// Check config `requires:` against this desktop engine.
pub fn check_requires(need: Option<&Value>) -> Result<()> {
    check_requires_with(need, native_missing, "engine")
}

/// `missing(name)` says why a known capability is missing, or None. `host`
/// names what runs the game in the message: "engine" or "browser".
pub fn check_requires_with(need: Option<&Value>, missing: impl Fn(&str) -> Option<String>, host: &str) -> Result<()> {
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
        if !ALL.contains(&name) {
            bail!(
                "config requires: unknown capability {name:?}; a newer GAY Engine may have it (this one knows {})",
                ALL.join(", ")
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn without_audio(name: &str) -> Option<String> {
        (name == "audio").then(|| "built without it".to_string())
    }

    #[test]
    fn requires() {
        let check = |v: Value| check_requires_with(Some(&v), without_audio, "engine");
        assert!(check_requires_with(None, without_audio, "engine").is_ok());
        assert!(check(json!(null)).is_ok());
        assert!(check(json!([])).is_ok());
        assert!(check(json!(["webgpu", "physics", "3d"])).is_ok());
        let e = check(json!(["physics", "audio"])).unwrap_err().to_string();
        assert_eq!(e, "this game needs audio (built without it), which this engine doesn't have");
        let e = check_requires_with(Some(&json!(["audio"])), without_audio, "browser").unwrap_err().to_string();
        assert_eq!(e, "this game needs audio (built without it), which this browser doesn't have");
        let e = check(json!(["teleport"])).unwrap_err().to_string();
        assert!(e.contains("unknown capability \"teleport\"") && e.contains("newer GAY Engine") && e.contains("webgpu"), "{e}");
        assert!(check(json!("physics")).unwrap_err().to_string().contains("want a list"));
        assert!(check(json!([1])).unwrap_err().to_string().contains("want capability names"));
        // The desktop engine built with its default features has them all.
        if cfg!(all(feature = "audio", feature = "gamepad", feature = "clipboard")) {
            assert!(check_requires(Some(&json!(ALL))).is_ok());
        }
    }

    #[test]
    fn docs_list_every_capability() {
        for (file, text) in [("README.md", include_str!("../README.md")), ("docs/stability.md", include_str!("../docs/stability.md"))] {
            for name in ALL {
                assert!(text.contains(&format!("`{name}`")), "{file} doesn't list the capability `{name}`");
            }
        }
    }
}
