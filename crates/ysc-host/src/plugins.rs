//! The native plugins compiled into this build (#101): each one a crate
//! behind a feature of this crate, put into every [`crate::Instance`] when
//! it is made. A game asks for one by name in config `requires:`, which
//! checks this build (and runtime) has it. See `gay-plugin` for the trait.

pub use gay_plugin::{LintCtx, LintHit, NativeFunction, NativePlugin, NativeRule};

/// Every native plugin in this build, by name: the ones in this repository,
/// then an app's own (`gay_extra::PLUGINS`, #489) whose names differ from
/// theirs.
pub fn all() -> &'static [&'static dyn NativePlugin] {
    static ALL: std::sync::OnceLock<Vec<&'static dyn NativePlugin>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| with_extra(built_in(), gay_extra::PLUGINS))
}

/// The plugins compiled in from this repository's crates.
fn built_in() -> &'static [&'static dyn NativePlugin] {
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

/// `own` and then each of `extra` whose name is not taken yet: a name is one
/// plugin, so an app's plugin can't replace one of the engine's.
fn with_extra(
    own: &[&'static dyn NativePlugin],
    extra: &[&'static dyn NativePlugin],
) -> Vec<&'static dyn NativePlugin> {
    let mut all = own.to_vec();
    for p in extra {
        if !all.iter().any(|q| q.name() == p.name()) {
            all.push(*p);
        }
    }
    all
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Named(&'static str);

    impl NativePlugin for Named {
        fn name(&self) -> &'static str {
            self.0
        }
        fn description(&self) -> &'static str {
            ""
        }
        fn functions(&self) -> &'static [NativeFunction] {
            &[]
        }
    }

    #[test]
    fn extra_plugins_come_after_and_never_replace() {
        static A: Named = Named("spatial");
        static B: Named = Named("sysstat");
        static C: Named = Named("spatial");
        let got = with_extra(&[&A], &[&B, &C]);
        let names: Vec<_> = got.iter().map(|p| p.name()).collect();
        assert_eq!(names, ["spatial", "sysstat"]);
        assert!(std::ptr::eq(got[0] as *const dyn NativePlugin as *const u8, &A as *const Named as *const u8));
        // This repository's own gay-extra adds nothing.
        assert_eq!(all().len(), built_in().len());
    }
}
