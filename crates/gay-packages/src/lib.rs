//! Packages and plugins: the `pkg` command, registries, game packages kept at run time
//! (`runtime_packs`, `pack_delta`), bundles, the SBOM and the engine's cache folder.
//!
//! Archives, manifests and sources are parsed in gay_formats; packs and their checks are in
//! gay_core. The binary (crates/gay) passes in what only it knows: its own third-party
//! notices ([`Notices`]) and the doc-comment check `pkg` warns with ([`Undocumented`]).

mod did;
pub mod pkg;
pub mod editor_allow;
mod update_asks;
pub mod pack_delta;
pub mod runtime_packs;
pub mod release;
pub mod release_file;
pub mod sandbox_storage;
pub mod registry;
pub mod web_pkgs;
pub mod sbom;
pub mod bundle;
pub mod cache;

#[cfg(test)]
mod test_notices;

use std::path::Path;

/// What only the binary knows: GAY Engine's license and the third-party notices of
/// an engine build (crates/gay's licenses.rs, from notices.yaml by its build.rs).
pub trait Notices {
    /// GAY Engine's license text (LICENSE.txt).
    fn license(&self) -> &str;
    /// The desktop engine's notices as text and as YAML: this binary's when `os` is
    /// None, else those of the release build for that system ("linux", "macos", "windows").
    fn desktop(&self, os: Option<&str>) -> (String, String);
    /// The browser engine's notices as text and as YAML.
    fn web(&self) -> (String, String);
}

/// The public definitions of the plugin in a folder that have no doc comment, as
/// (file, line, name): `gay doc`'s check (crates/gay-devtools/src/doc.rs), which `pack` and
/// `publish` warn with.
pub type Undocumented = fn(&Path) -> anyhow::Result<Vec<(String, usize, String)>>;
