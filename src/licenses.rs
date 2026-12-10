//! `gay-engine licenses`: GAY Engine's own license and the third-party
//! notices (notices.yaml at the repo root, rendered to text by build.rs, see
//! build/notices.rs). `gay-engine bundle` puts the same files in every bundle.

use anyhow::{bail, Result};

/// GAY Engine's own license (LICENSE at the repo root).
pub const LICENSE: &str = include_str!("../LICENSE");
/// Everything this binary is built from: Rust crates and the editor fonts.
const NOTICES_TEXT: &str = include_str!(concat!(env!("OUT_DIR"), "/notices.txt"));
/// Everything a web export ships: the wasm crates and js-yaml.
const WEB_NOTICES_TEXT: &str = include_str!(concat!(env!("OUT_DIR"), "/notices-web.txt"));
/// The web export's part of notices.yaml, as a document of its own.
const WEB_NOTICES_BASE: &str = include_str!(concat!(env!("OUT_DIR"), "/notices-web.yaml"));

/// This binary's notices as text, with the native plugins compiled in.
pub fn notices() -> String {
    format!("{NOTICES_TEXT}{}", plugins_text())
}

/// A web export's notices as text, with the same plugins (the web module is
/// built with the engine's plugins, and an app's from the same GAY_PLUGINS).
pub fn web_notices() -> String {
    format!("{WEB_NOTICES_TEXT}{}", plugins_text())
}

/// The notices as data (notices.yaml): the native build and the web export,
/// and `plugins:`. Games read it as `engine://notices.yaml` (src/fs_check.rs).
pub fn notices_yaml() -> String {
    crate::fs_check::engine_notices().to_string()
}

/// The web export's part of notices.yaml, with `plugins:`.
pub fn web_notices_yaml() -> String {
    crate::fs_check::with_plugins(WEB_NOTICES_BASE, &crate::fs_check::plugin_notices())
}

/// The native plugins as the text notices end: a table, then each notice.
fn plugins_text() -> String {
    let plugins = crate::fs_check::plugin_notices();
    let s = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    let mut out = format!("\n\n######## Native plugins compiled in\n\n{} plugins:\n\n", plugins.len());
    let w = plugins.iter().map(|p| s(p, "name").len() + s(p, "version").len() + 1).max().unwrap_or(0);
    for p in &plugins {
        let license = Some(s(p, "license")).filter(|l| !l.is_empty()).unwrap_or_else(|| "licence not given".into());
        out.push_str(&format!("  {:w$}  {license}\n", format!("{} {}", s(p, "name"), s(p, "version")).trim_end()));
    }
    for p in plugins.iter().filter(|p| !s(p, "notice").is_empty()) {
        out.push_str(&format!("\n\n======== {} {} (plugin)\n\n{}\n", s(p, "name"), s(p, "version"), s(p, "notice").trim_end()));
    }
    out
}

const USAGE: &str = "usage: gay-engine licenses [--self | --web] [--yaml]\n  \
    (no flag) third-party notices for this binary\n  \
    --self    GAY Engine's own license\n  \
    --web     third-party notices for a web export (gay-engine bundle --web)\n  \
    --yaml    the notices as YAML data (notices.yaml): both lists, or with --web only the web export's";

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let (mut yaml, mut web, mut own) = (false, false, false);
    for a in args {
        match a.as_str() {
            "--yaml" => yaml = true,
            "--web" => web = true,
            "--self" => own = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            a => bail!("unknown argument {a}\n{USAGE}"),
        }
    }
    if own && (yaml || web) {
        bail!("--self is GAY Engine's own license, not notices\n{USAGE}");
    }
    let text = match (own, yaml, web) {
        (true, ..) => LICENSE.to_string(),
        (_, true, true) => web_notices_yaml(),
        (_, true, false) => notices_yaml(),
        (_, false, true) => web_notices(),
        _ => notices(),
    };
    // A closed pipe (`| head`) is not an error worth a panic.
    let _ = std::io::Write::write_all(&mut std::io::stdout().lock(), text.as_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_yaml_ng::Value;

    /// The crates.io names in the root manifest's `[dependencies]`.
    fn direct_dependencies() -> Vec<String> {
        let mut in_deps = false;
        let mut names = Vec::new();
        for l in include_str!("../Cargo.toml").lines() {
            if l.starts_with('[') {
                in_deps = l == "[dependencies]";
            } else if in_deps && !l.starts_with('#') {
                if let Some((n, rest)) = l.split_once(" = ") {
                    // Path crates are the workspace's own: not listed.
                    if !rest.contains("path =") {
                        names.push(n.trim().to_string());
                    }
                }
            }
        }
        names
    }

    #[test]
    fn shipped_notices_parse_and_list_the_direct_dependencies() {
        let d: Value = serde_yaml_ng::from_str(&notices_yaml()).unwrap();
        let crates = d["native"]["crates"].as_sequence().unwrap();
        let listed: Vec<&str> = crates.iter().filter_map(|c| c["name"].as_str()).collect();
        let deps = direct_dependencies();
        assert!(deps.len() > 20, "found {} dependencies", deps.len());
        for dep in deps {
            assert!(listed.contains(&dep.as_str()), "{dep} is not in notices.yaml (run scripts/notices.sh)");
        }
        for k in ["name", "version", "license", "repository", "files"] {
            assert!(!crates[0][k].is_null(), "crate entries have {k}");
        }
        assert!(!d["native"]["texts"][0]["text"].as_str().unwrap().is_empty());
        assert!(d["web"]["crates"].as_sequence().unwrap().len() > 10);
    }

    #[test]
    fn the_notices_list_the_native_plugins() {
        let d: Value = serde_yaml_ng::from_str(&notices_yaml()).unwrap();
        let names: Vec<&str> = d["plugins"].as_sequence().unwrap().iter().filter_map(|p| p["name"].as_str()).collect();
        assert_eq!(names.len(), gay_ys_host::plugins::all().len());
        assert!(names.contains(&"spatial"), "{names:?}");
        let spatial = d["plugins"].as_sequence().unwrap().iter().find(|p| p["name"].as_str() == Some("spatial")).unwrap();
        assert!(spatial["purl"].as_str().unwrap().starts_with("pkg:gay/spatial@"), "{spatial:?}");
        let text = notices();
        assert!(text.contains("######## Native plugins compiled in"));
        assert!(text.contains("======== avg ") && text.contains("avgc"), "avg's notice is in the text");
        assert!(web_notices().ends_with(&plugins_text()));
    }

    #[test]
    fn yaml_flag_prints_the_data() {
        let all: Value = serde_yaml_ng::from_str(&notices_yaml()).unwrap();
        let web: Value = serde_yaml_ng::from_str(&web_notices_yaml()).unwrap();
        assert_eq!(web["web"], all["web"]);
        assert_eq!(web["plugins"], all["plugins"]);
        assert!(web.get("native").is_none());
        assert!(run(["--yaml".to_string(), "--self".to_string()].into_iter()).is_err());
    }
}
