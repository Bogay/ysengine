//! `gay licenses`: GAY Engine's own license and the third-party
//! notices (notices.yaml at the repo root, rendered to text by build.rs, see
//! build/notices.rs). `gay bundle` puts the same files in every bundle.

use anyhow::{bail, Result};

/// GAY Engine's own license (LICENSE at the repo root).
pub const LICENSE: &str = include_str!("../../../../LICENSE");
/// Everything this binary is built from: Rust crates and the editor fonts.
const NOTICES_TEXT: &str = include_str!(concat!(env!("OUT_DIR"), "/notices.txt"));
/// Everything a web export ships: the wasm crates and js-yaml.
const WEB_NOTICES_TEXT: &str = include_str!(concat!(env!("OUT_DIR"), "/notices-web.txt"));
/// The web export's part of notices.yaml, as a document of its own.
const WEB_NOTICES_BASE: &str = include_str!(concat!(env!("OUT_DIR"), "/notices-web.yaml"));

/// The other release targets' native notices, for `gay bundle --engine`: for each
/// target (build/notices.rs `RELEASE_TARGETS`) its text and its `native:` YAML, both
/// empty for this binary's own (it has [`NOTICES_TEXT`] and the YAML of fs_check).
macro_rules! target_files {
    ($($t:literal),*) => {
        &[$(($t,
            include_str!(concat!(env!("OUT_DIR"), "/notices-", $t, ".txt")),
            include_str!(concat!(env!("OUT_DIR"), "/notices-native-", $t, ".yaml")))),*]
    };
}
const TARGET_FILES: &[(&str, &str, &str)] = target_files!("x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-pc-windows-msvc");

/// The release target whose notices a binary for `os` ships: "linux", "macos" or "windows".
pub fn target_of(os: &str) -> &'static str {
    TARGET_FILES[match os {
        "macos" => 1,
        "windows" => 2,
        _ => 0,
    }]
    .0
}

/// This binary's notices as text, with the native plugins compiled in.
pub fn notices() -> String {
    format!("{NOTICES_TEXT}{}", plugins_text())
}

/// The notices as text of the binary for a release `target` (see [`target_of`]),
/// as [`notices`] when that is this binary's own.
pub fn notices_for(target: &str) -> String {
    match TARGET_FILES.iter().find(|f| f.0 == target && !f.1.is_empty()) {
        Some((_, text, _)) => format!("{text}{}", plugins_text()),
        None => notices(),
    }
}

/// A web export's notices as text, with the same plugins (the web module is
/// built with the engine's plugins, and an app's from the same GAY_PLUGINS).
pub fn web_notices() -> String {
    format!("{WEB_NOTICES_TEXT}{}", plugins_text())
}

/// The notices as data (notices.yaml): the native build and the web export,
/// and `plugins:`. Games read it as `engine://notices.yaml` (crates/gay-core/src/fs_check.rs).
pub fn notices_yaml() -> String {
    gay_core::fs_check::engine_notices().to_string()
}

/// [`notices_yaml`] for the binary for a release `target`: its own list,
/// the web export's, and the same `plugins:`.
pub fn notices_yaml_for(target: &str) -> String {
    match TARGET_FILES.iter().find(|f| f.0 == target && !f.2.is_empty()) {
        Some((_, _, native)) => {
            let web: String = WEB_NOTICES_BASE.lines().filter(|l| !l.starts_with('#')).map(|l| format!("{l}\n")).collect();
            gay_core::fs_check::with_plugins(&format!("{native}{web}"), &gay_core::fs_check::plugin_notices())
        }
        None => notices_yaml(),
    }
}

/// The web export's part of notices.yaml, with `plugins:`.
pub fn web_notices_yaml() -> String {
    gay_core::fs_check::with_plugins(WEB_NOTICES_BASE, &gay_core::fs_check::plugin_notices())
}

/// The native plugins as the text notices end: a table, then each notice.
fn plugins_text() -> String {
    let plugins = gay_core::fs_check::plugin_notices();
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

/// This binary's license and notices, for `gay bundle` (crates/gay-packages).
pub struct Notices;

impl gay_packages::Notices for Notices {
    fn license(&self) -> &str {
        LICENSE
    }
    fn desktop(&self, os: Option<&str>) -> (String, String) {
        match os {
            None => (notices(), notices_yaml()),
            Some(os) => (notices_for(target_of(os)), notices_yaml_for(target_of(os))),
        }
    }
    fn web(&self) -> (String, String) {
        (web_notices(), web_notices_yaml())
    }
}

const USAGE: &str = "usage: gay licenses [--self | --web] [--yaml]\n  \
    (no flag) third-party notices for this binary\n  \
    --self    GAY Engine's own license\n  \
    --web     third-party notices for a web export (gay bundle --web)\n  \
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

// The build script's code, to test it: it is not a crate of its own.
#[cfg(test)]
#[allow(dead_code, reason = "the test uses only a part of the build script")]
#[path = "../../../../build/notices.rs"]
mod build_notices;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_get_this_binarys_notices() {
        use gay_packages::Notices as _;
        assert_eq!(Notices.license(), LICENSE);
        assert_eq!(Notices.desktop(None), (notices(), notices_yaml()));
        assert_eq!(Notices.desktop(Some("windows")), (notices_for("x86_64-pc-windows-msvc"), notices_yaml_for("x86_64-pc-windows-msvc")));
        assert_eq!(Notices.desktop(Some("macos")).0, notices_for("aarch64-apple-darwin"));
        assert_eq!(Notices.web(), (web_notices(), web_notices_yaml()));
    }
    use serde_yaml_ng::Value;

    /// The crates.io names in the `[dependencies]` of the engine's, gay-packages' and gay-devtools'
    /// manifests.
    fn direct_dependencies() -> Vec<String> {
        let mut in_deps = false;
        let mut names = Vec::new();
        for l in include_str!("../../Cargo.toml").lines().chain(include_str!("../../../gay-packages/Cargo.toml").lines())
            .chain(include_str!("../../../gay-devtools/Cargo.toml").lines())
        {
            if l.starts_with('[') {
                in_deps = l == "[dependencies]";
            } else if in_deps && !l.starts_with('#')
                && let Some((n, rest)) = l.split_once(" = ")
            {
                // Path crates are the workspace's own: not listed.
                if !rest.contains("path =") {
                    names.push(n.trim().to_string());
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
            assert!(listed.contains(&dep.as_str()), "{dep} is not in notices.yaml (run just notices)");
        }
        for k in ["name", "version", "license", "repository", "files"] {
            assert!(!crates[0][k].is_null(), "crate entries have {k}");
        }
        assert!(!d["native"]["texts"][0]["text"].as_str().unwrap().is_empty());
        assert!(d["web"]["crates"].as_sequence().unwrap().len() > 10);
    }

    /// Code of ours that is a port of others' code: no crate list has it (path crates are left out).
    #[test]
    fn the_notices_have_what_the_ys_front_end_is_ported_from() {
        let mut lists = vec![("web", web_notices())];
        lists.extend(TARGET_FILES.iter().map(|f| (f.0, notices_for(f.0))));
        for (list, text) in lists {
            for line in ["Copyright (c) 2006-2010 Kirill Simonov", "Copyright 2011-2019 Canonical Ltd", "Ingy döt Net", "Version 2.0, January 2004"] {
                assert!(text.contains(line), "{list}: no {line:?}");
            }
        }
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

    /// A notices.yaml `native` section with a list for each of two targets.
    fn two_targets() -> serde_json::Value {
        let c = |name: &str, texts: &[u64]| {
            serde_json::json!({"name": name, "version": "1.0.0", "license": "MIT", "repository": "",
                "files": texts.iter().map(|t| serde_json::json!({"file": "LICENSE", "text": t})).collect::<Vec<_>>()})
        };
        serde_json::json!({
            "targets": {
                "x86_64-unknown-linux-gnu": {"features": ["audio"], "crates": [c("zbus", &[0]), c("shared", &[2])]},
                "x86_64-pc-windows-msvc": {"features": ["audio"], "crates": [c("windows-sys", &[1]), c("shared", &[2])]},
            },
            "texts": [{"id": 0, "text": "zbus text"}, {"id": 1, "text": "win text"}, {"id": 2, "text": "shared text"}],
            "other": [{"name": "font", "about": "", "text": "ofl"}],
        })
    }

    #[test]
    fn narrowing_keeps_one_targets_crates_and_the_texts_they_use() {
        use build_notices::narrow;
        let (win, warning) = narrow(&two_targets(), "x86_64-pc-windows-msvc");
        assert!(warning.is_none());
        assert_eq!(win["target"], "x86_64-pc-windows-msvc");
        assert!(win.get("list-for").is_none());
        let names: Vec<&str> = win["crates"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["windows-sys", "shared"]);
        // Texts 1 and 2 are now 0 and 1.
        assert_eq!(win["texts"], serde_json::json!([{"id": 0, "text": "win text"}, {"id": 1, "text": "shared text"}]));
        assert_eq!(win["crates"][0]["files"][0]["text"], 0);
        assert_eq!(win["crates"][1]["files"][0]["text"], 1);
        assert_eq!(win["other"], two_targets()["other"]);
        assert!(win.get("targets").is_none());
    }

    #[test]
    fn narrowing_an_unlisted_target_falls_back_by_os_then_to_linux() {
        use build_notices::narrow;
        let (v, w) = narrow(&two_targets(), "aarch64-unknown-linux-gnu");
        assert_eq!(v["target"], "aarch64-unknown-linux-gnu");
        assert_eq!(v["list-for"], "x86_64-unknown-linux-gnu");
        assert!(w.unwrap().contains("aarch64-unknown-linux-gnu"));
        let (v, w) = narrow(&two_targets(), "aarch64-pc-windows-msvc");
        assert_eq!(v["target"], "aarch64-pc-windows-msvc");
        assert_eq!(v["list-for"], "x86_64-pc-windows-msvc");
        assert!(w.is_some());
        // No listed target for macOS or wasm: the Linux one.
        for t in ["aarch64-apple-darwin", "wasm32-unknown-unknown"] {
            let v = narrow(&two_targets(), t).0;
            assert_eq!((v["target"].as_str(), v["list-for"].as_str()), (Some(t), Some("x86_64-unknown-linux-gnu")));
        }
    }

    #[test]
    fn narrowing_the_older_shape_keeps_it_for_every_target() {
        let old = serde_json::json!({"target": "x86_64-unknown-linux-gnu", "features": [], "crates": [], "texts": [], "other": []});
        let (v, w) = build_notices::narrow(&old, "x86_64-pc-windows-msvc");
        assert_eq!(v, old);
        assert!(w.unwrap().contains("just notices"));
    }

    #[test]
    fn each_release_target_has_its_notices() {
        for t in build_notices::RELEASE_TARGETS {
            let yaml: Value = serde_yaml_ng::from_str(&notices_yaml_for(t)).unwrap();
            assert!(!yaml["native"]["crates"].as_sequence().unwrap().is_empty(), "{t}");
            assert!(yaml["web"]["crates"].as_sequence().is_some() && yaml["plugins"].as_sequence().is_some(), "{t}");
            assert!(notices_for(t).contains("######## Native plugins compiled in"), "{t}");
        }
        // The same crates as the data says, for a target that is not this binary's too.
        let win = build_notices::RELEASE_TARGETS[2];
        let yaml: Value = serde_yaml_ng::from_str(&notices_yaml_for(win)).unwrap();
        let listed: Vec<&str> = yaml["native"]["crates"].as_sequence().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
        let text = notices_for(win);
        if include_str!("../../../../notices.yaml").contains("\n  targets:\n") {
            assert!(listed.contains(&"windows-sys") && !listed.contains(&"zbus"), "Windows lists its own crates");
            assert_eq!(yaml["native"]["target"], win);
            assert!(yaml["native"].get("list-for").is_none());
            assert!(text.contains("windows-sys") && !text.contains("zbus "));
            let mac: Value = serde_yaml_ng::from_str(&notices_yaml_for(build_notices::RELEASE_TARGETS[1])).unwrap();
            let mac: Vec<&str> = mac["native"]["crates"].as_sequence().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
            assert!(mac.contains(&"objc2") && !mac.contains(&"windows-sys"));
        }
        assert_eq!(target_of("windows"), win);
        assert_eq!(target_of("macos"), build_notices::RELEASE_TARGETS[1]);
        assert_eq!(target_of("linux"), build_notices::RELEASE_TARGETS[0]);
    }
}
