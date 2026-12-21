//! Packages and plugins: the package command, the registry, runtime packs, bundles, SBOM and licences.
//!
//! The crate root re-exports the modules defined here, so the rest of the engine names them
//! `crate::<module>`. Archives, manifests and
//! sources are in gay_core and gay_formats.

pub(crate) mod pkg;
pub(crate) mod pack_delta;
pub(crate) mod runtime_packs;
pub(crate) mod registry;
pub(crate) mod web_pkgs;
pub(crate) mod sbom;
pub(crate) mod licenses;
pub(crate) mod bundle;
