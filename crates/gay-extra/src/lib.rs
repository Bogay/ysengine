//! Native plugins from outside this repository (#489, docs/plugins.md
//! "A plugin of your own").
//!
//! `gay-ys-host` adds [`PLUGINS`] to the plugins compiled into the engine. Here
//! the list is empty. An app with plugins of its own makes a crate also named
//! `gay-extra` that depends on them (by path) and lists them, and
//! builds the engine with cargo's `[patch]` pointing this crate at its own
//! (scripts/plugins.sh prints the flag):
//!
//! ```text
//! GAY_PLUGINS=../my-plugins scripts/build.sh
//! cargo install --path . $(GAY_PLUGINS=../my-plugins scripts/plugins.sh)
//! ```
//!
//! so `cargo install --path`, `scripts/build-web.sh` and `bundle --web` take
//! them without a change to the engine's files.

pub use gay_plugin;
use gay_plugin::NativePlugin;

/// The plugins this crate adds: none.
pub static PLUGINS: &[&dyn NativePlugin] = &[];
