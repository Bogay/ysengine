//! Packages and plugins: archives, manifests, sources, the registry and bundles.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before; other crates include some of these files with `#[path]`.

pub(crate) mod package;
pub(crate) mod pkg;
pub(crate) mod packs;
pub(crate) mod pack_check;
pub(crate) mod pack_exports;
pub(crate) mod pack_override;
pub(crate) mod runtime_packs;
pub(crate) mod registry;
pub(crate) mod plugin_manifest;
pub(crate) mod plugin_sources;
pub(crate) mod process_source;
pub(crate) mod web_pkgs;
pub(crate) mod sbom;
pub(crate) mod licenses;
pub(crate) mod bundle;
