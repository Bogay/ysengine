//! Version numbers: the engine's own, and the format of each kind of file it
//! reads. docs/stability.md says what each one promises.
//!
//! - `VERSION` is the crate version. A game can ask for one with config
//!   `engine: "0.1"` and sees the running one as `env.engine`.
//! - `FILE_FORMAT` is the format of the YAML data files the engine reads with
//!   the source: `scenes/`, `prefabs/` (and later `animations/`). A file says
//!   which format it is written in with a top-level `format:` key; a file
//!   without one is format 1. A file newer than this engine reads is an error
//!   that names it, never a silent half-load.
//! - `RECORDING_FORMAT` is the format of `--record` files (the `format` key
//!   of their header line; older recordings have none and are format 1).
//!
//! The browser runs this file too: web/engine compiles it with `#[path]`
//! (`engineVersion`, `checkFormat`, `checkEngine` there), so its `VERSION`
//! is web/engine's crate version, which scripts/release.sh raises with the
//! rest. The scene prelude (`scene-format`) has its own copy of the format;
//! a test below keeps them in step.

use anyhow::{bail, Result};
use serde_json::Value;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const FILE_FORMAT: u64 = 2;
pub const RECORDING_FORMAT: u64 = 1;

/// The `format` of a data file or recording header: a missing key is 1, a
/// newer one than `newest` is an error. `what` names the file in the error.
pub fn check_format(what: &str, v: &Value, newest: u64) -> Result<u64> {
    let f = match v.get("format") {
        None | Some(Value::Null) => return Ok(1),
        Some(f) => f,
    };
    let Some(n) = f.as_u64().filter(|n| *n >= 1) else {
        bail!("{what}: format should be a whole number from 1, got {f}");
    };
    if n > newest {
        bail!(
            "{what} is format {n}, but GAY Engine {VERSION} reads up to format {newest}: \
             update the engine to open it"
        );
    }
    Ok(n)
}

/// `major.minor[.patch]`, each a whole number.
pub fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let v = v.trim();
    let mut it = v.strip_prefix('v').unwrap_or(v).split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next()?.parse().ok()?;
    let patch = match it.next() {
        Some(p) => p.parse().ok()?,
        None => 0,
    };
    it.next().is_none().then_some((major, minor, patch))
}

/// The releases that keep a game working: same major, or for 0.x, same
/// minor (Cargo's caret rule).
fn line(v: (u64, u64, u64)) -> (u64, u64) {
    if v.0 == 0 {
        (0, v.1)
    } else {
        (v.0, 0)
    }
}

/// Check config `engine:` (the version a game was made for) against this
/// engine. Newer than this one is an error; an older release line is fine
/// but may have changed, so it gives a warning to show. Ok(None) is a match.
pub fn check_engine(need: Option<&Value>) -> Result<Option<String>> {
    check_engine_against(need, VERSION)
}

/// The same check for something other than the game: `who` is what the
/// messages call it ("plugin trail"), `key` names the setting in errors
/// ("plugins/trail/plugin.yaml engine").
pub fn check_engine_for(need: Option<&Value>, who: &str, key: &str) -> Result<Option<String>> {
    check_engine_named(need, VERSION, who, key)
}

fn check_engine_against(need: Option<&Value>, have: &str) -> Result<Option<String>> {
    check_engine_named(need, have, "this game", "config engine")
}

fn check_engine_named(need: Option<&Value>, have: &str, who: &str, key: &str) -> Result<Option<String>> {
    let need = match need {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => s.as_str(),
        Some(other) => bail!("{key}: want a version string like \"{}\", got {other}", short(have)),
    };
    let Some(n) = parse(need) else {
        bail!("{key}: want a version like \"{}\", got {need:?}", short(have));
    };
    let h = parse(have).expect("the crate version parses");
    if n > h {
        bail!("{who} needs GAY Engine {need} or newer, but this is {have}: update the engine to play it");
    }
    if line(n) != line(h) {
        return Ok(Some(format!(
            "{who} was made for GAY Engine {need}; this is {have}, which may have changed what it uses (see CHANGELOG.md)"
        )));
    }
    Ok(None)
}

/// "0.1.0" -> "0.1", for examples in error messages.
fn short(v: &str) -> String {
    v.splitn(3, '.').take(2).collect::<Vec<_>>().join(".")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_default_to_1_and_newer_ones_fail() {
        assert_eq!(check_format("scenes/a.yaml", &json!({"entities": []}), 1).unwrap(), 1);
        assert_eq!(check_format("scenes/a.yaml", &json!(null), 1).unwrap(), 1);
        assert_eq!(check_format("scenes/a.yaml", &json!({"format": 1}), 1).unwrap(), 1);
        let e = check_format("scenes/a.yaml", &json!({"format": 2}), 1).unwrap_err().to_string();
        assert!(e.contains("scenes/a.yaml is format 2") && e.contains("up to format 1"), "{e}");
        let e = check_format("scenes/a.yaml", &json!({"format": "one"}), 1).unwrap_err().to_string();
        assert!(e.contains("whole number"), "{e}");
        assert!(check_format("x", &json!({"format": 0}), 1).is_err());
        assert!(check_format("x", &json!({"format": 1.5}), 1).is_err());
    }

    #[test]
    fn engine_requirements() {
        let need = |s: &str| check_engine_against(Some(&json!(s)), "0.2.3");
        assert_eq!(check_engine_against(None, "0.2.3").unwrap(), None);
        assert_eq!(need("0.2").unwrap(), None);
        assert_eq!(need("0.2.3").unwrap(), None);
        assert_eq!(need("v0.2.1").unwrap(), None);
        let e = need("0.2.4").unwrap_err().to_string();
        assert!(e.contains("needs GAY Engine 0.2.4 or newer") && e.contains("0.2.3"), "{e}");
        assert!(need("0.3").is_err());
        assert!(need("1.0").is_err());
        assert!(need("0.1").unwrap().unwrap().contains("made for GAY Engine 0.1"));
        assert!(need("0.2.x").unwrap_err().to_string().contains("like \"0.2\""));
        assert!(need("2").is_err());
        assert!(need("vv0.2").is_err());
        assert!(check_engine_against(Some(&json!(0.2)), "0.2.3").is_err());
        // From 1.0 on, the whole major is one line.
        let need1 = |s: &str| check_engine_against(Some(&json!(s)), "1.4.0");
        assert_eq!(need1("1.0").unwrap(), None);
        assert!(need1("0.9").unwrap().is_some());
        assert!(need1("1.5").is_err());
    }

    /// The built-in editor's config names this engine's release line, so
    /// `gay-engine edit` warns only about the game (#646; scripts/release.sh bumps it).
    // Reads the engine's files: not where gay-server-core includes this file.
    #[cfg(not(server_core))]
    #[test]
    fn the_editor_names_this_engine() {
        let ys = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/editor/main.ys")).unwrap();
        let need = ys.lines().find_map(|l| l.strip_prefix("  engine: ")).expect("editor/main.ys config has engine:");
        let need = need.trim_matches('"');
        assert_eq!(check_engine(Some(&Value::String(need.into()))).unwrap(), None, "editor/main.ys engine: \"{need}\"");
    }

    /// The browser's module has the same version (its VERSION is its own
    /// crate's), and the scene prelude the same format.
    // Reads the engine's files: not where gay-server-core includes this file.
    #[cfg(not(server_core))]
    #[test]
    fn web_engine_matches() {
        let toml = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/web/engine/Cargo.toml")).unwrap();
        assert!(toml.contains(&format!("\nversion = \"{VERSION}\"\n")), "web/engine/Cargo.toml version");
        let ys = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/prelude/45-scene.ys")).unwrap();
        assert!(ys.contains(&format!("\nscene-format =: {FILE_FORMAT}\n")), "45-scene.ys scene-format");
    }
}
