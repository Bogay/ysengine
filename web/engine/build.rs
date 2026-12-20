//! The built-in packages' code, lint files, manifests and asset files (build/prelude.rs `packages`),
//! and the prelude modules' names and line counts (`modules`), and the
//! prelude compiled ahead of time (build/precompile.rs).

// Only packages: the built-in plugins' code and lint files for the Code
// tool (src/runtime.rs code_request), and their manifests and asset files
// for crates/gay-core/src/fs_check.rs (engine://packages.yaml).
#[allow(dead_code)]
#[path = "../../build/prelude.rs"]
mod prelude;

#[allow(dead_code)]
#[path = "../../build/precompile.rs"]
mod precompile;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    prelude::packages(&root);
    prelude::modules(&root);
    // web/engine.js loads the prelude web/serve.py (or the bundle) joins the same way.
    precompile::write(&prelude::joined(&root).0, true);
}

// The third-party notices crates/gay-core/src/fs_check.rs embeds
// (`engine://notices.yaml`) are gay-core's: its build.rs makes the web
// section again for an app's own native plugins when built for wasm32.
