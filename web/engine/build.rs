//! The third-party notices src/fs_check.rs embeds (`engine://notices.yaml`):
//! notices.yaml at the repo root, or, when this module is built with an
//! app's own native plugins (scripts/plugins.sh sets `GAY_PLUGINS_DIR`),
//! that file with the web section made again from this crate's lockfile,
//! the app's plugin crates included (build/notices.rs).

#[allow(dead_code)]
#[path = "../../build/notices.rs"]
mod notices;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    notices::write_yaml(&root, notices::Section::Web);
}
