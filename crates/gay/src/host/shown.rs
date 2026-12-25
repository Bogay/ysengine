//! What the renderer gets of the hosted games: their views, their asset
//! folders and the meshes they make (src/host.rs).

use super::Hosts;
use gay_render::draw;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Hosted game `id`'s mesh effect as the renderer takes it: the mesh's name
/// scoped as the game's view names it (`draw::scope_prefix`). Also the
/// scoped name, and whether it makes the mesh (else it frees it). None when
/// the effect names no mesh.
pub(super) fn scoped_mesh_effect(id: &str, mut e: Value) -> Option<(Value, String, bool)> {
    let made = e.get("mesh-make").is_some();
    let key = if made { "mesh-make" } else { "mesh-free" };
    let name = format!("{}{}", draw::scope_prefix(id), e.get(key)?.as_str()?);
    e[key] = json!(name);
    Some((e, name, made))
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
        // The meshes hosted games made, under their `host-asset` names, and
        // out again once their game is closed.
        for (id, h) in &mut self.games {
            for e in std::mem::take(&mut h.meshes) {
                if let Some((e, name, made)) = scoped_mesh_effect(id, e) {
                    gpu.mesh_effect(&e);
                    let names = self.made_meshes.entry(id.clone()).or_default();
                    if made { names.insert(name) } else { names.remove(&name) };
                }
            }
        }
        let closed: Vec<String> = self.made_meshes.keys().filter(|id| !self.games.contains_key(*id)).cloned().collect();
        for id in closed {
            for name in self.made_meshes.remove(&id).unwrap_or_default() {
                gpu.free_mesh(&name);
            }
        }
        gpu.hosted = self.views().clone();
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
