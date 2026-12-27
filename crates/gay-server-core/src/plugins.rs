//! An app's own plugins: `plugins/<name>/` with a plugin.yaml of `kind:
//! wasm`, in the format games have (docs/plugins.md, "WebAssembly
//! plugins"), for a name app.yaml `requires:` lists.
//!
//! Which runtime runs a module is the host's to choose: it puts a
//! [`Runtime`] in each [`Plugin`], and one without runs on wasmi, as in a game.

use crate::config::AppConfig;
use crate::plugin_manifest::{self, WasmSpec};
use gay_ys_host::{Guest, Instance, WasmFunction};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// A compiled module, which every isolate makes an instance of its own from.
pub trait Runtime: Send + Sync {
    /// An instance whose export number i is `functions[i]`.
    fn instance(&self, functions: &[&str]) -> Result<Rc<dyn Guest>, String>;
}

/// One plugin of the app, read.
#[derive(Clone)]
pub struct Plugin {
    pub name: String,
    pub spec: WasmSpec,
    /// The module.
    pub wasm: Arc<[u8]>,
    /// What runs it; None: wasmi.
    pub runtime: Option<Arc<dyn Runtime>>,
}

impl std::fmt::Debug for Plugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "plugin {} ({} bytes)", self.name, self.wasm.len())
    }
}

/// The plugin.yaml of each plugin in the app folder `dir` that `requires`
/// names, as (name, text).
pub fn manifests(dir: &Path, requires: &[String]) -> Vec<(String, String)> {
    let text = |n: &String| std::fs::read_to_string(dir.join("plugins").join(n).join(plugin_manifest::FILE)).ok();
    requires.iter().filter(|n| crate::package::valid_name(n)).filter_map(|n| Some((n.clone(), text(n)?))).collect()
}

/// Read the app's own plugins and take their names out of `config.requires`,
/// which is left with the built-in ones.
pub fn read(dir: &Path, config: &mut AppConfig) -> Result<Vec<Plugin>, String> {
    let mut out = Vec::new();
    for (name, text) in manifests(dir, &config.requires) {
        let file = format!("plugins/{name}/{}", plugin_manifest::FILE);
        if crate::packages::PACKAGES.iter().any(|p| p.name == name) || gay_ys_host::plugins::names().contains(&name.as_str()) {
            return Err(format!("{file}: gay-server has a built-in plugin {name}: rename the app's folder"));
        }
        let (m, warnings) = plugin_manifest::check(&name, &plugin_manifest::parse(&name, &text)?)?;
        if let Some(w) = warnings.first() {
            return Err(w.clone());
        }
        let m = m.as_object().ok_or(format!("{file} wants a map"))?;
        let kind = m.get("kind").and_then(serde_json::Value::as_str).unwrap_or("ys");
        if kind != plugin_manifest::WASM {
            return Err(format!("{file}: an app's own plugin is kind: wasm; gay-server doesn't load kind: {kind} from an app's folder"));
        }
        let spec = plugin_manifest::wasm_of(&name, &file, m)?;
        let path = dir.join("plugins").join(&name).join(&spec.module);
        let wasm = std::fs::read(&path).map_err(|e| format!("{}: {e} (plugin {name}'s module)", path.display()))?;
        out.push(Plugin { name, spec, wasm: wasm.into(), runtime: None });
    }
    config.requires.retain(|n| !out.iter().any(|p| p.name == *n));
    if let Some(n) = config.same_as_game.iter().find(|n| !out.iter().any(|p| p.name == **n)) {
        return Err(format!("app.yaml: same-as-game names {n:?}, which isn't a kind: wasm plugin of this app (in plugins/, and in requires)"));
    }
    Ok(out)
}

/// Define the plugin's functions in `inst`.
pub(crate) fn load(inst: &mut Instance, p: &Plugin) -> Result<(), String> {
    let fns: Vec<WasmFunction> =
        p.spec.functions.iter().map(|f| WasmFunction { export: f.export.clone(), name: f.name.clone(), args: f.args.clone(), doc: f.doc.clone() }).collect();
    match &p.runtime {
        None => inst.load_wasm(&p.name, &p.wasm, &fns),
        Some(r) => {
            let exports: Vec<&str> = fns.iter().map(|f| f.export.as_str()).collect();
            inst.load_guest(&p.name, &fns, || r.instance(&exports))
        }
    }
    .map_err(|e| format!("plugin {}: {e}", p.name))
}
