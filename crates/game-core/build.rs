//! The prelude for src/game.rs, as the engine's build.rs makes it (without
//! the `gay-engine doc` guides, which the core never shows).

#[path = "../../build/prelude.rs"]
mod prelude;

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    prelude::write(&root, false);
}
