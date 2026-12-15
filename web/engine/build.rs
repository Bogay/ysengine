//! The third-party notices crates/gay/src/data/fs_check.rs embeds (`engine://notices.yaml`):
//! notices.yaml at the repo root, or, when this module is built with an
//! app's own native plugins (scripts/plugins.sh sets `GAY_PLUGINS_DIR`),
//! that file with the web section made again from this crate's lockfile,
//! the app's plugin crates included (build/notices.rs). And the built-in
//! packages' code, lint files, manifests and asset files (build/prelude.rs `packages`),
//! and the prelude modules' names and line counts (`modules`), and the
//! prelude compiled ahead of time (build/precompile.rs).

#[allow(dead_code)]
#[path = "../../build/notices.rs"]
mod notices;

// Only packages: the built-in plugins' code and lint files for the Code
// tool (src/runtime.rs code_request), and their manifests and asset files
// for crates/gay/src/data/fs_check.rs (engine://packages.yaml).
#[allow(dead_code)]
#[path = "../../build/prelude.rs"]
mod prelude;

#[allow(dead_code)]
#[path = "../../build/precompile.rs"]
mod precompile;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    notices::write_yaml(&root, notices::Section::Web);
    prelude::packages(&root);
    prelude::modules(&root);
    // web/engine.js loads the prelude web/serve.py (or the bundle) joins the same way.
    precompile::write(&prelude::joined(&root).0, true);
}
