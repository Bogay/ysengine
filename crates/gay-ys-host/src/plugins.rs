//! The native plugins compiled into this build (#101): each one a crate
//! behind a feature of this crate, put into every [`crate::Instance`] when
//! it is made. A game asks for one by name in config `requires:`, which
//! checks this build (and runtime) has it. See `gay-plugin` for the trait.

pub use gay_plugin::{LintCtx, LintHit, NativeFunction, NativePlugin, NativeRule, picture, source};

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
        #[cfg(feature = "explore")]
        &gay_explore::Explore,
        #[cfg(feature = "slice")]
        &gay_slice::Slice,
        #[cfg(feature = "csg")]
        &gay_csg::Csg,
        #[cfg(feature = "shape")]
        &gay_shape::Shape,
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
        #[cfg(feature = "blender")]
        &gay_blender::Blender,
        #[cfg(feature = "synth")]
        &gay_synth::Synth,
        #[cfg(feature = "schema")]
        &gay_schema::Schema,
        #[cfg(feature = "qr")]
        &gay_qr::Qr,
        #[cfg(feature = "creation")]
        &gay_creation::CreationPlugin,
        #[cfg(feature = "video")]
        &gay_video::Video,
        #[cfg(feature = "echo")]
        &gay_plugin::source::echo::Echo,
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

/// Put every plugin's functions into `rt`, and what they are
/// ([`info`]) as `engine-native-plugins`, which the prelude's
/// `plugin-info` and `native-plugins` read.
pub fn install(rt: &mut gay_ys::Runtime) {
    for p in all() {
        p.install(rt);
    }
    static INFO: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    let info = INFO.get_or_init(|| serde_json::Value::Object(all().iter().map(|p| (p.name().to_string(), info(*p))).collect()));
    rt.define("clojure.core/engine-native-plugins", gay_ys::value::from_json(info));
}

/// What a plugin is, as a game's `plugin-info` gives it: `{"name", "kind":
/// "native", "description", "functions"}` and, when the plugin gives them,
/// `"version"`, `"license"` (SPDX) and `"notice"` (text to ship with it);
/// `"sources"` for one with a source, and `"pictures": true` for one that
/// draws (the video plugin).
pub fn info(p: &dyn NativePlugin) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    m.insert("name".into(), p.name().into());
    m.insert("kind".into(), "native".into());
    m.insert("description".into(), p.description().into());
    for (k, v) in [("version", p.version()), ("license", p.license()), ("notice", p.notice())] {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            m.insert(k.into(), v.into());
        }
    }
    m.insert("functions".into(), p.functions().iter().map(|f| serde_json::Value::from(f.name)).collect());
    let ops = p.source_ops();
    if !ops.is_empty() {
        let ops = ops.iter().map(|o| (o.name.to_string(), serde_json::json!({"kind": o.kind.name(), "args": o.args, "doc": o.doc}))).collect();
        m.insert("sources".into(), serde_json::Value::Object(ops));
    }
    if p.pictures().is_some() {
        m.insert("pictures".into(), true.into());
    }
    serde_json::Value::Object(m)
}

/// A new backend for the source of the plugin called `name` (#490), if this
/// build has that plugin and it has a source.
pub fn source_backend(name: &str) -> Option<Box<dyn source::SourceBackend>> {
    all().iter().find(|p| p.name() == name)?.source()
}

/// The same for a game whose folder is `dir` ([`NativePlugin::source_in`]):
/// the engine's, which gives a source the folder it may work in.
pub fn source_backend_in(name: &str, dir: &std::path::Path) -> Option<Box<dyn source::SourceBackend>> {
    all().iter().find(|p| p.name() == name)?.source_in(dir)
}

/// A new maker of pictures (#908) from the first of `names` (a game's
/// `requires:`) that this build has and that draws: the video plugin's decoder.
pub fn picture_backend(names: &[String]) -> Option<Box<dyn picture::PictureBackend>> {
    names.iter().find_map(|n| all().iter().find(|p| p.name() == n.as_str())?.pictures())
}

/// The operations of the plugin called `name`'s source: None when this build
/// has no such plugin, empty when it has no source.
pub fn source_ops(name: &str) -> Option<&'static [source::SourceOp]> {
    all().iter().find(|p| p.name() == name).map(|p| p.source_ops())
}

/// The plugin function of this name, if one is in this build: the editor
/// shows its arguments and doc.
pub fn function(name: &str) -> Option<&'static NativeFunction> {
    all().iter().flat_map(|p| p.functions()).find(|f| f.name == name)
}

/// A plugin function's signature as the editor shows one: `spatial/near(g x y r)`.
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

    #[test]
    fn info_gives_what_a_plugin_says_and_leaves_out_what_it_doesnt() {
        static N: Named = Named("bare");
        let v = info(&N);
        assert_eq!(v, serde_json::json!({"name": "bare", "kind": "native", "description": "", "functions": []}));
        for p in all() {
            let v = info(*p);
            assert_eq!(v["version"], env!("CARGO_PKG_VERSION"), "{}", p.name());
            assert_eq!(v["license"], "MIT", "{}", p.name());
            assert!(!v["functions"].as_array().unwrap().is_empty() || v.get("sources").is_some() || v.get("pictures").is_some(), "{}", p.name());
        }
    }
}
