//! `gay-engine licenses`: GAY Engine's own license and the third-party
//! notices (notices.yaml at the repo root, rendered to text by build.rs, see
//! build/notices.rs). `gay-engine bundle` puts the same files in every bundle.

use anyhow::{bail, Result};

/// GAY Engine's own license (LICENSE at the repo root).
pub const LICENSE: &str = include_str!("../LICENSE");
/// Everything this binary is built from: Rust crates, libys, the editor fonts.
pub const NOTICES: &str = include_str!(concat!(env!("OUT_DIR"), "/notices.txt"));
/// Everything a web export ships: the wasm crates, ys.wasm, js-yaml.
pub const WEB_NOTICES: &str = include_str!(concat!(env!("OUT_DIR"), "/notices-web.txt"));
/// The same as data (notices.yaml): the native build and the web export.
/// Games read it as `engine://notices.yaml` (src/fs_check.rs).
pub const NOTICES_YAML: &str = include_str!("../notices.yaml");
/// The web export's part of notices.yaml, as a document of its own.
pub const WEB_NOTICES_YAML: &str = include_str!(concat!(env!("OUT_DIR"), "/notices-web.yaml"));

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
        (true, ..) => LICENSE,
        (_, true, true) => WEB_NOTICES_YAML,
        (_, true, false) => NOTICES_YAML,
        (_, false, true) => WEB_NOTICES,
        _ => NOTICES,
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
        let d: Value = serde_yaml_ng::from_str(NOTICES_YAML).unwrap();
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
    fn yaml_flag_prints_the_data() {
        let all: Value = serde_yaml_ng::from_str(NOTICES_YAML).unwrap();
        let web: Value = serde_yaml_ng::from_str(WEB_NOTICES_YAML).unwrap();
        assert_eq!(web["web"], all["web"]);
        assert!(web.get("native").is_none());
        assert!(run(["--yaml".to_string(), "--self".to_string()].into_iter()).is_err());
    }
}
