//! What the renderer gets of the hosted games: their views, their asset
//! folders and the meshes they make (src/host.rs).

use super::{Host, Hosts};
use gay_render::draw;
use serde_json::{json, Value};
use std::path::PathBuf;

/// The mesh name in a `mesh-make` or `mesh-free` effect, and which of the two
/// keys has it. None when the effect names no mesh.
fn mesh_name(e: &Value) -> Option<(&'static str, &str)> {
    let key = if e.get("mesh-make").is_some() { "mesh-make" } else { "mesh-free" };
    Some((key, e.get(key)?.as_str()?))
}

impl Host {
    /// Keep the mesh effects of a reply for the renderer. Only the last one
    /// for each name counts, so a host that draws nothing (a test, `gay fuzz`)
    /// doesn't gather every version of a mesh its game makes again and again.
    /// A `mesh-free` waits for `let_meshes_go`.
    pub(super) fn take_meshes(&mut self, effects: &[Value]) {
        for e in effects {
            match mesh_name(e) {
                Some(("mesh-make", name)) => {
                    self.leaving.remove(name);
                    self.meshes.insert(name.to_string(), e.clone());
                }
                Some((_, name)) => {
                    self.leaving.insert(name.to_string(), e.clone());
                }
                None => {}
            }
        }
    }

    /// Another update's view came: no view shown from now on has the meshes
    /// freed before it.
    pub(super) fn let_meshes_go(&mut self) {
        self.meshes.append(&mut self.leaving);
    }
}

impl Hosts {
    /// Hand the renderer the hosted games' views and asset folders.
    pub fn sync(&mut self, gpu: &mut gay_render::gpu::Gpu) {
        self.poll();
        // This frame shows what has come in.
        self.fresh = false;
        self.gpu_ms = if gpu.gpu_timing() { gpu.gpu_ms().map(Some) } else { Some(None) };
        for h in self.games.values_mut() {
            self.reload_assets |= std::mem::take(&mut h.reloaded);
        }
        for (id, h) in &self.games {
            let key = h.mount_key();
            if self.mounted.get(id) != Some(&key) {
                h.mount(gpu, id);
                self.mounted.insert(id.clone(), key);
            }
        }
        if std::mem::take(&mut self.reload_assets) {
            gpu.reload_assets();
        }
        for e in self.mesh_effects() {
            gpu.mesh_effect(&e);
        }
        gpu.hosted = self.views().clone();
    }

    /// The mesh effects the renderer has not had yet: the ones that free what
    /// a closed or replaced game made, then the games' own, each mesh's name
    /// scoped as the game's view names it (`draw::scope_prefix`).
    pub(super) fn mesh_effects(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        self.made_meshes.retain(|id, names| {
            let same = self.games.get(id).is_some_and(|h| !h.new);
            if !same {
                out.extend(names.iter().map(|n| json!({"mesh-free": n})));
            }
            same
        });
        for (id, h) in &mut self.games {
            h.new = false;
            for mut e in std::mem::take(&mut h.meshes).into_values() {
                let Some((key, name)) = mesh_name(&e) else { continue };
                let name = format!("{}{name}", draw::scope_prefix(id));
                e[key] = json!(name);
                out.push(e);
                let made = self.made_meshes.entry(id.clone()).or_default();
                if key == "mesh-make" { made.insert(name) } else { made.remove(&name) };
            }
        }
        out
    }

    /// The hosted games' folders by id, for answering mesh questions
    /// without a GPU (`draw::MeshFiles::of_dir_with_mounts`): a question
    /// about `host-asset(id name)` reads that game's `assets/`.
    pub fn mesh_mounts(&self) -> Vec<(String, PathBuf)> {
        self.games.iter().map(|(id, h)| (id.clone(), h.dir.clone())).collect()
    }

    /// The hosted games' views, by id.
    pub fn views(&mut self) -> &draw::Hosted {
        if std::mem::take(&mut self.dirty) {
            self.views = self.games.iter().map(|(id, h)| (id.clone(), h.view.clone())).collect();
        }
        &self.views
    }
}
