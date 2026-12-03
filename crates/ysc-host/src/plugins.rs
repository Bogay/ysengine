//! The native plugins compiled into this build (#101): each one a crate
//! behind a feature of this crate, put into every [`crate::Instance`] when
//! it is made. A game asks for one by name in config `requires:`, which
//! checks this build (and runtime) has it. See `gay-plugin` for the trait.

pub use gay_plugin::{LintCtx, LintHit, NativeFunction, NativePlugin, NativeRule};

/// Every native plugin in this build, by name.
pub fn all() -> &'static [&'static dyn NativePlugin] {
    &[
        #[cfg(feature = "spatial")]
        &gay_spatial::Spatial,
        #[cfg(feature = "nav")]
        &gay_nav::Nav,
        #[cfg(feature = "tui")]
        &gay_tui::Tui,
        #[cfg(feature = "yarn")]
        &gay_yarn::Yarn,
        #[cfg(feature = "table")]
        &gay_table::Table,
        #[cfg(feature = "markdown")]
        &gay_markdown::Markdown,
        #[cfg(feature = "avg")]
        &gay_avg::Avg,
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

/// The plugin function of this name, if one is in this build: the editor
/// shows its arguments and doc.
pub fn function(name: &str) -> Option<&'static NativeFunction> {
    all().iter().flat_map(|p| p.functions()).find(|f| f.name == name)
}

/// A plugin function's signature as the editor shows one: `grid-near(g x y r)`.
pub fn signature(f: &NativeFunction) -> String {
    format!("{}({})", f.name, f.args)
}

/// Every plugin's lint rules, with their full ids (`yarn/bad-script`).
pub fn rules() -> Vec<(String, &'static NativeRule)> {
    all().iter().flat_map(|p| p.rules().iter().map(move |r| (format!("{}/{}", p.name(), r.id), r))).collect()
}

/// The plugin rule with this full id.
pub fn rule(id: &str) -> Option<&'static NativeRule> {
    rules().into_iter().find(|(i, _)| i == id).map(|(_, r)| r)
}
