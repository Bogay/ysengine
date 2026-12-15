//! The prelude for crates/gay/src/game/, as the engine's build.rs makes it (without
//! the `gay doc` guides, which the core never shows), and the
//! notices crates/gay/src/data/fs_check.rs embeds: notices.yaml as checked in (this crate
//! only checks that the core builds for wasm32).

#[path = "../../build/prelude.rs"]
mod prelude;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    prelude::write(&root, false);
    let notices = root.join("notices.yaml");
    println!("cargo:rerun-if-changed={}", notices.display());
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // No prelude compiled ahead of time (build/precompile.rs): crates/gay/src/game/
    // registers nothing for empty files.
    for f in ["prelude_load.pre", "prelude_lint.pre"] {
        std::fs::write(out.join(f), []).unwrap();
    }
    std::fs::copy(&notices, out.join("notices.yaml")).unwrap();
}
