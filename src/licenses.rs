//! `gay-engine licenses`: GAY Engine's own license and the third-party
//! notices that build.rs generates (build/notices.rs). `gay-engine bundle`
//! puts the same files in every bundle.

use anyhow::{bail, Result};

/// GAY Engine's own license (LICENSE at the repo root).
pub const LICENSE: &str = include_str!("../LICENSE");
/// Everything this binary is built from: Rust crates, libys, the editor fonts.
pub const NOTICES: &str = include_str!(concat!(env!("OUT_DIR"), "/notices.txt"));
/// Everything a web export ships: the wasm crates, ys.wasm, js-yaml.
pub const WEB_NOTICES: &str = include_str!(concat!(env!("OUT_DIR"), "/notices-web.txt"));

const USAGE: &str = "usage: gay-engine licenses [--self | --web]\n  \
    (no flag) third-party notices for this binary\n  \
    --self    GAY Engine's own license\n  \
    --web     third-party notices for a web export (gay-engine bundle --web)";

pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let text = match args.next().as_deref() {
        None => NOTICES,
        Some("--self") => LICENSE,
        Some("--web") => WEB_NOTICES,
        Some("-h" | "--help") => {
            println!("{USAGE}");
            return Ok(());
        }
        Some(a) => bail!("unknown argument {a}\n{USAGE}"),
    };
    // A closed pipe (`| head`) is not an error worth a panic.
    let _ = std::io::Write::write_all(&mut std::io::stdout().lock(), text.as_bytes());
    Ok(())
}
