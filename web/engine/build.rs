//! The third-party notices src/fs_check.rs embeds (`engine://notices.yaml`):
//! notices.yaml at the repo root, or, when this module is built with an
//! app's own native plugins (scripts/plugins.sh sets `GAY_PLUGINS_DIR`),
//! that file with the web section made again from this crate's lockfile,
//! the app's plugin crates included (build/notices.rs). And the built-in
//! packages' manifests and asset files (build/prelude.rs `packs_index`).

#[allow(dead_code)]
#[path = "../../build/notices.rs"]
mod notices;

// Only packs_index: the built-in packages' files for src/fs_check.rs
// (engine://packages.yaml).
#[allow(dead_code)]
#[path = "../../build/prelude.rs"]
mod prelude;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    notices::write_yaml(&root, notices::Section::Web);
    prelude::packs_index(&root);
}
