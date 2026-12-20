//! Packages and plugins: archives, manifests, sources, the registry and bundles.
//!
//! The crate root re-exports the modules defined here or in other crates (not gay_core's, which are named
//! `gay_core::<module>`), so the rest of the engine names them `crate::<module>`.

pub(crate) mod pkg;
pub(crate) mod runtime_packs;
pub(crate) mod registry;
pub(crate) mod web_pkgs;
pub(crate) mod sbom;
pub(crate) mod licenses;
pub(crate) mod bundle;
