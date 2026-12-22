//! A stand-in for the binary's notices in bundle tests.

use crate::Notices;

/// Stands in for the binary's notices (crates/gay licenses.rs): marked texts, and YAML
/// with the real crates of each release target from the repo's notices.yaml, which the
/// SBOM reads.
pub struct TestNotices;

/// The release target a test bundle's engine is for.
fn triple(os: &str) -> &'static str {
    match os {
        "macos" => "aarch64-apple-darwin",
        "windows" => "x86_64-pc-windows-msvc",
        _ => "x86_64-unknown-linux-gnu",
    }
}

impl Notices for TestNotices {
    fn license(&self) -> &str {
        "the license"
    }
    fn desktop(&self, os: Option<&str>) -> (String, String) {
        let Some(os) = os else { return ("this binary's notices".into(), gay_core::fs_check::engine_notices().to_string()) };
        let all = gay_formats::load::load::<gay_formats::load::Yaml>(include_str!("../../../notices.yaml")).unwrap().0;
        let crates = &all["native"]["targets"][triple(os)]["crates"];
        let yaml = gay_formats::yaml_out::to_yaml(&serde_json::json!({"native": {"target": triple(os), "crates": crates}}));
        (format!("{} notices", triple(os)), yaml)
    }
    fn web(&self) -> (String, String) {
        ("the web notices".into(), "web: {}\n".into())
    }
}
