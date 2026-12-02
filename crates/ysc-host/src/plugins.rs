//! The native plugins compiled into this build (#101): each one a crate
//! behind a feature of this crate, put into every [`crate::Instance`] when
//! it is made. A game asks for one by name in config `requires:`, which
//! checks this build (and runtime) has it. See `gay-plugin` for the trait.

pub use gay_plugin::{NativeFunction, NativePlugin};

/// Every native plugin in this build, by name.
pub fn all() -> &'static [&'static dyn NativePlugin] {
    &[
        #[cfg(feature = "spatial")]
        &gay_spatial::Spatial,
    ]
}

/// Their names, for config `requires:`.
pub fn names() -> Vec<&'static str> {
    all().iter().map(|p| p.name()).collect()
}

/// Put every plugin's functions into `rt`.
pub fn install(rt: &mut ysc::Runtime) {
    for p in all() {
        p.install(rt);
    }
}
