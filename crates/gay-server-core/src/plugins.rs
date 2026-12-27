//! An app's own plugins: `plugins/<name>/` with a plugin.yaml of `kind:
//! wasm`, in the format games have (docs/plugins.md, "WebAssembly
//! plugins"), for a name app.yaml `requires:` lists.
//!
//! Which runtime runs a module is the host's to choose: it puts a
//! [`Runtime`] in each [`Plugin`], and one without runs on wasmi, as in a game.

use crate::config::AppConfig;
use crate::plugin_manifest::{self, WasmSpec};
use gay_ys::eval::{err, R};
use gay_ys::value::Value;
use gay_ys_host::{Guest, Instance, WasmFunction};
use std::cell::RefCell;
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
    let folder = dir.join("plugins");
    let mut out = Vec::new();
    for (name, text) in manifests(dir, &config.requires) {
        out.push(one(&name, &text, |spec| {
            let path = folder.join(&name).join(&spec.module);
            std::fs::read(&path).map_err(|e| format!("{}: {e} (plugin {name}'s module)", path.display()))
        })?);
    }
    own(config, &out)?;
    Ok(out)
}

/// Plugin `name` from the text of its plugin.yaml; `module` gives the bytes
/// of its module.
pub fn one(name: &str, text: &str, module: impl FnOnce(&WasmSpec) -> Result<Vec<u8>, String>) -> Result<Plugin, String> {
    let file = format!("plugins/{name}/{}", plugin_manifest::FILE);
    if crate::packages::PACKAGES.iter().any(|p| p.name == name) || gay_ys_host::plugins::names().contains(&name) {
        return Err(format!("{file}: gay-server has a built-in plugin {name}: rename the app's folder"));
    }
    let (m, warnings) = plugin_manifest::check(name, &plugin_manifest::parse(name, text)?)?;
    if let Some(w) = warnings.first() {
        return Err(w.clone());
    }
    let m = m.as_object().ok_or(format!("{file} wants a map"))?;
    let kind = m.get("kind").and_then(serde_json::Value::as_str).unwrap_or("ys");
    if kind != plugin_manifest::WASM {
        return Err(format!("{file}: an app's own plugin is kind: wasm; gay-server doesn't load kind: {kind} from an app's folder"));
    }
    let spec = plugin_manifest::wasm_of(name, &file, m)?;
    let wasm = module(&spec)?;
    Ok(Plugin { name: name.to_string(), spec, wasm: wasm.into(), runtime: None })
}

/// Take the names of the app's own `plugins` out of `config.requires`, and
/// check the ones `same-as-game:` lists.
pub fn own(config: &mut AppConfig, plugins: &[Plugin]) -> Result<(), String> {
    config.requires.retain(|n| !plugins.iter().any(|p| p.name == *n));
    if let Some(n) = config.same_as_game.iter().find(|n| !plugins.iter().any(|p| p.name == **n)) {
        return Err(format!("app.yaml: same-as-game names {n:?}, which isn't a kind: wasm plugin of this app (in plugins/, and in requires)"));
    }
    Ok(())
}

/// A plugin's instance, made anew after a call that failed: a module stopped
/// halfway (a trap, the time limit) is left as it was at that point, its
/// stack too, and a server goes on where a game would stop.
struct Fresh {
    plugin: Plugin,
    now: RefCell<Option<Rc<dyn Guest>>>,
}

impl Fresh {
    fn make(&self) -> Result<Rc<dyn Guest>, String> {
        let p = &self.plugin;
        let exports: Vec<&str> = p.spec.functions.iter().map(|f| f.export.as_str()).collect();
        match &p.runtime {
            None => gay_ys_host::wasmi_guest(&p.name, &p.wasm, &exports),
            Some(r) => r.instance(&exports),
        }
    }
}

impl Guest for Fresh {
    fn call(&self, index: usize, args: &[Value]) -> R<Value> {
        let now = self.now.borrow().clone();
        let guest = match now {
            Some(g) => g,
            None => match self.make() {
                Ok(g) => self.now.borrow_mut().insert(g).clone(),
                Err(e) => return err(format!("plugin {}: {e}", self.plugin.name)),
            },
        };
        let r = guest.call(index, args);
        if r.is_err() {
            *self.now.borrow_mut() = None;
        }
        r
    }
}

/// Define the plugin's functions in `inst`.
pub(crate) fn load(inst: &mut Instance, p: &Plugin) -> Result<(), String> {
    let fns: Vec<WasmFunction> =
        p.spec.functions.iter().map(|f| WasmFunction { export: f.export.clone(), name: f.name.clone(), args: f.args.clone(), doc: f.doc.clone() }).collect();
    inst.load_guest(&p.name, &fns, || {
        let f = Fresh { plugin: p.clone(), now: RefCell::new(None) };
        let first = f.make()?;
        *f.now.borrow_mut() = Some(first);
        Ok(Rc::new(f))
    })
    .map_err(|e| format!("plugin {}: {e}", p.name))
}
