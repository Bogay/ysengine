//! Packages and plugins: archives, manifests, sources, the registry and bundles.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before, also those that now live in other crates.

pub(crate) mod pkg;
pub(crate) use gay_core::packs;
pub(crate) use gay_core::pack_check;
pub(crate) mod runtime_packs;
pub(crate) mod registry;
pub(crate) use gay_core::plugin_sources;
pub(crate) mod web_pkgs;
pub(crate) mod sbom;
pub(crate) mod licenses;
pub(crate) mod bundle;
