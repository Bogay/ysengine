//! `Textures for Gpu`: what the draw builder asks the renderer for (sizes, glyphs, meshes, canvases), and mip chains.

use super::*;

impl Textures for Gpu {
    fn region(&mut self, sheet: &str, region: &str) -> Result<draw::Region, String> {
        if !self.atlases.contains_key(sheet) {
            let file = format!("{sheet}.atlas.json");
            let parsed = match self.assets.read(&file) {
                Ok(None) => return Err(format!("{file} is still loading")),
                Ok(Some(bytes)) => crate::load::load::<crate::load::Json>(&bytes)
                    .map_err(|e| e.to_string())
                    .and_then(|v| draw::parse_atlas(&v.0))
                    .map_err(|e| format!("assets/{file}: {e}")),
                Err(e) => Err(e),
            };
            self.atlases.insert(sheet.to_string(), parsed);
        }
        match &self.atlases[sheet] {
            Ok(a) => a.get(region).copied().ok_or_else(|| format!("no region {region:?} in {sheet}.atlas.json")),
            Err(e) => Err(e.clone()),
        }
    }

    fn font(&mut self, name: &str) -> Option<(f32, f32)> {
        self.load_font(name).map(|f| fonts::vmetrics(&f))
    }

    fn glyph(&mut self, font: &str, c: char, em_px: f32, outline_px: f32) -> Option<Glyph> {
        let f = self.load_font(font)?;
        let outline_px = outline_px.clamp(0.0, fonts::MAX_OUTLINE_PX);
        let key = (font.to_string(), (em_px * 4.0).round() as u32, c, (outline_px * 4.0).round() as u32);
        if let Some((advance, im)) = self.glyphs.cache.get(&key) {
            let image = *im;
            return Some(Glyph { advance: *advance, image });
        }
        // A character the font lacks comes from the first of its fallback
        // fonts that has it, with that font's advance, on the same baseline.
        let backup = if fonts::has(&f, c) {
            None
        } else {
            let mut found = None;
            for n in self.font_fallbacks.get(font).cloned().unwrap_or_default() {
                match self.load_font(&n) {
                    Some(g) if fonts::has(&g, c) => {
                        found = Some(g);
                        break;
                    }
                    Some(_) => {}
                    // Still loading (the browser fetches it): nothing yet,
                    // and nothing kept, as for the font itself.
                    None if !self.fonts.contains_key(&n) => return None,
                    None => {}
                }
            }
            found
        };
        // Else a CJK one takes its cell's width, drawn by the `font-fallback`
        // effect's font when there is one.
        let cell = if fonts::has(&f, c) || backup.is_some() { None } else { fonts::cell_advance(c) };
        let advance = cell.unwrap_or_else(|| fonts::advance(backup.as_ref().unwrap_or(&f), c));
        let raster = match (cell, self.fallback.as_mut()) {
            (Some(_), Some(fallback)) => fallback(c, em_px),
            _ => fonts::rasterize(backup.as_ref().unwrap_or(&f), c, em_px),
        };
        let raster = raster.map(|r| if key.3 > 0 { fonts::dilate(&r, key.3 as f32 / 4.0) } else { r });
        let image = raster.and_then(|r| self.upload_glyph(&r));
        let copy = image;
        self.glyphs.cache.insert(key, (advance, copy));
        Some(Glyph { advance, image })
    }

    fn shape(&mut self, font: &str, line: &str, features: &[harfrust::Feature]) -> Option<Arc<shaping::Shaped>> {
        let stack = self.font_stack(font)?;
        let faces: Vec<&shaping::Face> = stack.iter().map(|s| &*s.1).collect();
        shaping::shape_cached(&faces, line, features).ok()
    }

    fn shaped_glyph(&mut self, font: &str, key: GlyphKey, em_px: f32, outline_px: f32) -> Option<GlyphImage> {
        let outline_px = outline_px.clamp(0.0, fonts::MAX_OUTLINE_PX);
        let ckey = (font.to_string(), (em_px * 4.0).round() as u32, key, (outline_px * 4.0).round() as u32);
        if let Some(image) = self.glyphs.shaped.get(&ckey) {
            return *image;
        }
        let GlyphKey::Id { font: k, id } = key else { return None };
        let stack = self.font_stack(font)?;
        let raster = fonts::rasterize_glyph(&stack.get(k as usize)?.0, ab_glyph::GlyphId(id), em_px);
        let raster = raster.map(|r| if ckey.3 > 0 { fonts::dilate(&r, ckey.3 as f32 / 4.0) } else { r });
        let image = raster.and_then(|r| self.upload_glyph(&r));
        self.glyphs.shaped.insert(ckey, image);
        image
    }

    fn shader(&mut self, name: &str) -> Option<(u32, Arc<[draw::ShaderParam]>)> {
        self.shader_names.get(name).cloned()
    }

    fn shader_images(&mut self, id: u32) -> Vec<String> {
        self.shader_images.get(&id).cloned().unwrap_or_default()
    }

    fn shader_works(&mut self, id: u32, three: bool) -> Result<(), String> {
        match (self.shaders3d.get(&id), three) {
            (Some((Some(e), _)), false) if self.warping.contains(&id) => Err(format!("{e}, so it can't draw 2D")),
            (Some((Some(e), _)), false) => Err(format!("it reads inputs only meshes have (world-pos, world-normal, view-dir or the sun's), so it can't draw 2D:\n{e}")),
            (Some((_, Err(e))), true) => Err(format!("it can't draw meshes:\n{e}")),
            _ => Ok(()),
        }
    }

    fn particles(&mut self, cmd: &serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
        self.particles.expand(cmd, self.vfx_quality)
    }

    fn particle_info(&mut self, cmd: &serde_json::Value, times: &[f64]) -> Result<serde_json::Value, String> {
        let mut v = draw::particle_info_with(&self.particles, cmd, times)?;
        // Whether this renderer draws GPU particles at all (not on a software adapter).
        v["gpu-used"] = serde_json::json!(self.gpu_particles);
        Ok(v)
    }

    fn particle_plan(&mut self, cmd: &serde_json::Value) -> Option<Result<draw::ParticlePlan, String>> {
        if !self.gpu_particles {
            return None;
        }
        let sys = match self.particles.system_for(cmd) {
            Ok(s) => s,
            Err(e) => return Some(Err(e)),
        };
        let inst = match gay_particles::instance(cmd) {
            Ok(i) => i,
            Err(e) => return Some(Err(e)),
        };
        // A system the shader can't take is drawn on the CPU.
        let runs = gay_particles::gpu::plan(&sys, &inst).ok()?;
        Some(Ok(draw::ParticlePlan { sys, inst, runs, quality: self.vfx_quality }))
    }

    fn mesh_bounds(&mut self, mesh: u32) -> Option<([f32; 3], [f32; 3])> {
        self.meshes.get(mesh as usize).map(|m| m.bounds)
    }

    fn mesh_parts(&mut self, mesh: u32) -> Option<Arc<[crate::mesh::MeshPart]>> {
        self.meshes.get(mesh as usize).map(|m| m.parts.clone())
    }

    fn mesh_texture(&mut self, mesh: u32) -> Option<(String, bool)> {
        self.mesh_textures.get(&mesh).cloned()
    }

    fn mesh_rigged(&mut self, mesh: u32) -> bool {
        self.rigs.contains_key(&mesh)
    }

    fn posed_mesh(&mut self, mesh: u32, layers: &[draw::AnimLayer], looping: bool, morph: &[(&str, f32)], pose: &[draw::BonePose]) -> Result<u32, String> {
        let Some(rig) = self.rigs.get(&mesh).cloned() else {
            return Err(draw::no_rig(layers, morph, pose));
        };
        let resolved = draw::rig_layers(&rig, layers, looping)?;
        let weights = rig.morph_weights(&resolved, morph)?;
        let nodes = draw::rig_pose(&rig, pose)?;
        let mut key: Vec<(usize, u32, u32)> = resolved.iter().map(|l| (l.clip, l.time.to_bits(), l.weight.to_bits())).collect();
        // The morph weights it comes to (not the names asked), after the layers.
        key.extend(weights.iter().enumerate().flat_map(|(m, ws)| ws.iter().enumerate().map(move |(k, w)| (usize::MAX - m, k as u32, w.to_bits()))));
        // Then each node set from code: its index, and each number given
        // (rot 0..16, turn 16..32, pos 32..35, scale 35..38).
        for p in &nodes {
            let at = usize::MAX / 2 + p.node;
            let parts: [(u32, Option<&[f32]>); 4] = [(0, p.rot.as_ref().map(|m| &m[..])), (16, p.turn.as_ref().map(|m| &m[..])), (32, p.pos.as_ref().map(|v| &v[..])), (35, p.scale.as_ref().map(|v| &v[..]))];
            for (base, v) in parts {
                key.extend(v.into_iter().flatten().enumerate().map(|(k, x)| (at, base + k as u32, x.to_bits())));
            }
        }
        // The same pose drawn again (this frame or the last): nothing to do.
        if let Some(p) = self.posed.iter_mut().find(|p| p.base == Some(mesh) && p.key == key) {
            p.used = true;
            return Ok(p.id);
        }
        let m = rig.pose_morphed(&resolved, &weights, &nodes);
        let gverts = crate::mesh::gpu_verts(&m.verts);
        let bytes: &[u8] = bytemuck::cast_slice(&gverts);
        // A slot of this mesh not drawn yet this frame: write it in place.
        let reuse = self.posed.iter().position(|p| {
            !p.used && p.base == Some(mesh) && self.meshes[p.id as usize].buffers.as_ref().is_some_and(|b| b.0.size() == bytes.len() as u64)
        });
        let at = match reuse {
            Some(i) => {
                let gm = &mut self.meshes[self.posed[i].id as usize];
                self.queue.write_buffer(&gm.buffers.as_ref().unwrap().0, 0, bytes);
                gm.bounds = m.bounds();
                i
            }
            None => {
                let gm = self.upload_mesh(&m);
                match self.posed.iter().position(|p| !p.used && p.base.is_none()) {
                    Some(i) => {
                        self.meshes[self.posed[i].id as usize] = gm;
                        i
                    }
                    None => {
                        self.meshes.push(gm);
                        self.posed.push(Posed { base: None, key: Vec::new(), id: (self.meshes.len() - 1) as u32, used: false });
                        self.posed.len() - 1
                    }
                }
            }
        };
        let p = &mut self.posed[at];
        (p.base, p.key, p.used) = (Some(mesh), key, true);
        Ok(p.id)
    }

    fn retarget_pose(&mut self, dst: u32, how: &draw::RetargetAsk, layers: &[draw::AnimLayer], looping: bool) -> Result<Vec<draw::BonePose<'static>>, String> {
        let src = self.mesh(&how.mesh)?;
        match (self.rigs.get(&dst).cloned(), self.rigs.get(&src).cloned()) {
            (Some(d), Some(s)) => draw::retarget_of(&d, &s, how, layers, looping),
            (None, _) => Err("retarget: this mesh has no nodes (a glTF file with animations or skins)".into()),
            (_, None) => Err(format!("retarget: {} has no clips (a glTF file with animations)", how.mesh)),
        }
    }

    fn mesh_nodes(&mut self, mesh: u32, layers: Option<&[draw::AnimLayer]>, looping: bool, pose: &[draw::BonePose], names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
        let Some(rig) = self.rigs.get(&mesh).cloned() else {
            return Err("attach: this mesh has no nodes to attach to (a glTF file with animations or skins)".into());
        };
        draw::mesh_node_matrices(&rig, layers, looping, pose, names)
    }

    fn mesh_info(&mut self, ask: &serde_json::Value) -> Result<serde_json::Value, String> {
        let name = ask.get("mesh").and_then(serde_json::Value::as_str).ok_or("pick mesh needs mesh: name")?;
        let id = self.mesh(name)?;
        let (lo, hi) = self.meshes[id as usize].bounds;
        let rig = self.rigs.get(&id).cloned();
        let retargeted = match draw::mesh_retarget(ask)? {
            Some(how) => {
                let layers = ask.get("anim").map(|a| draw::anim_layers(ask, a)).transpose()?.unwrap_or_default();
                Some(self.retarget_pose(id, &how, &layers, draw::mesh_looping(ask)?)?)
            }
            None => None,
        };
        let mut out = draw::mesh_info_of(rig.as_deref(), (lo, hi), ask, retargeted.as_deref())?;
        let (prefix, bare) = draw::unscope(name).map_or((String::new(), name), |(g, bare)| (draw::scope_prefix(g), bare));
        let assets = &mut self.assets;
        let made = self.made_meshes.contains(name);
        crate::draw::mesh_geometry::add(&mut out, ask, rig.as_deref(), retargeted.as_deref(), || match made {
            true => Err("pick mesh geometry: a mesh-make mesh is the game's own data".into()),
            false => crate::draw::mesh_geometry::load_named(bare, &mut |f: &str| assets.read(&format!("{prefix}{f}"))).map(|m| m.0).map_err(crate::draw::mesh_geometry::load_message),
        })?;
        crate::draw::mesh_geometry::add_gltf(&mut out, ask, || match made {
            true => Err("pick mesh gltf: a mesh-make mesh is not a glTF file".into()),
            false => crate::draw::mesh_geometry::gltf_named(bare, &mut |f: &str| assets.read(&format!("{prefix}{f}"))).map_err(crate::draw::mesh_geometry::load_message),
        })?;
        Ok(out)
    }

    fn mesh(&mut self, name: &str) -> Result<u32, String> {
        use crate::mesh;
        if let Some(r) = self.mesh_names.get(name) {
            return r.clone();
        }
        let full = name;
        // A hosted game's mesh: built-in by its own name, else its files.
        let (prefix, name) = match draw::unscope(full) {
            Some((id, bare)) => (draw::scope_prefix(id), bare),
            None => (String::new(), full),
        };
        let assets = &mut self.assets;
        let loaded = match draw::mesh_geometry::load_named(name, &mut |f: &str| assets.read(&format!("{prefix}{f}"))) {
            // Not cached: the page is fetching it, so ask again next frame.
            Err(e @ mesh::LoadError::Pending(_)) => return Err(draw::mesh_geometry::load_message(e)),
            r => r.map_err(draw::mesh_geometry::load_message),
        };
        let r = loaded.map(|(m, rig)| {
            let gm = self.upload_mesh(&m);
            self.meshes.push(gm);
            let mut id = (self.meshes.len() - 1) as u32;
            if let Some(old) = self.stale_meshes.remove(full) {
                self.meshes.swap(old as usize, id as usize);
                self.meshes.pop();
                id = old;
            }
            match rig {
                Some(rig) => self.rigs.insert(id, Arc::new(rig)),
                None => self.rigs.remove(&id),
            };
            match m.texture.as_ref().and_then(|t| mesh_image(full, t)) {
                Some(img) => {
                    let name = format!("{full}#texture");
                    self.add_image(&name, img);
                    let repeat = m.texture.as_ref().is_some_and(|t| t.grid == 0);
                    self.mesh_textures.insert(id, (name, repeat));
                }
                None => {
                    self.mesh_textures.remove(&id);
                }
            }
            self.forget_poses(id);
            id
        });
        if let Err(e) = &r {
            eprintln!("mesh {e}");
        }
        self.mesh_names.insert(full.to_string(), r.clone());
        r
    }

    fn canvas_fresh(&mut self, name: &str, size: (u32, u32), key: u64) -> bool {
        match self.canvases.get_mut(name) {
            Some(c) => {
                c.seen = true;
                if c.size != size || c.key != key {
                    return false;
                }
            }
            None => return false,
        }
        // The canvases it drew from must be drawn this frame, as they were then.
        let c = &self.canvases[name];
        // So must the http images it drew (`add_image` replaces one).
        c.deps.iter().all(|(d, v)| match self.canvases.get(d) {
            Some(d) => d.seen && d.version == *v,
            None => self.net_images.get(d).map(|i| i.1).or_else(|| self.live_versions.get(d).copied()) == Some(*v),
        })
    }

    fn canvas_draw(&mut self, name: &str, size: (u32, u32), background: [f32; 4], cmds: &serde_json::Value, scope: &str, linear: bool, key: u64) -> Vec<String> {
        if self.drawing_canvases.iter().any(|d| d.0 == name) {
            return vec!["a canvas can't draw itself".into()];
        }
        let max = self.device.limits().max_texture_dimension_2d;
        if size.0 > max || size.1 > max {
            return vec![format!("{} x {} is larger than this GPU allows ({max} x {max})", size.0, size.1)];
        }
        let old = self.canvases.get(name).map(|c| (c.id, c.size));
        let id = match old {
            Some((id, s)) if s == size => id,
            _ => {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("canvas"),
                    // COPY_SRC: an fs write of the canvas reads it back (canvas_copy).
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.draw_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let view = texture.create_view(&Default::default());
                // Drawn smoothly it is sampled bilinearly (no mip levels:
                // they would have to be made again at every change).
                let smooth = (self.bind_texture_with(&view, &self.linear_sampler), view.clone());
                let tex = Tex {
                    bind: self.bind_texture(&view),
                    w: size.0 as f32,
                    h: size.1 as f32,
                    texture: Some(texture),
                    name: None,
                    smooth: Some(Some(smooth)),
                    view: Some(view),
                    wrap: Default::default(),
                    // An opaque background stays opaque under what is drawn over it.
                    alpha: if background[3] >= 1.0 { Alpha::Opaque } else { Alpha::Soft },
                };
                match old.map(|o| o.0).or_else(|| self.spare_slots.pop()) {
                    Some(id) => {
                        self.textures[id as usize] = tex;
                        id
                    }
                    None => {
                        self.textures.push(tex);
                        (self.textures.len() - 1) as u32
                    }
                }
            }
        };
        // Known (at its new size) before it is drawn, so what it draws sees it.
        self.canvas_draws += 1;
        self.canvases.insert(name.to_string(), Canvas { id, size, key: 0, seen: true, version: self.canvas_draws, deps: Vec::new() });
        self.drawing_canvases.push((name.to_string(), Vec::new()));
        let mut problems = Vec::new();
        let (mut batches, mut scenes3d, lights, mut posts, layers) = {
            let mut b = draw::Builder::new(self);
            b.linear = linear;
            b.scope = scope.to_string();
            b.logical = Some(size);
            for cmd in cmds.as_array().into_iter().flatten() {
                if let Err(e) = b.command(cmd) {
                    problems.push(e);
                }
            }
            let mut scenes3d = vec![b.scene];
            scenes3d.append(&mut b.clipped);
            (b.batches, scenes3d, b.lights, b.posts, b.layers)
        };
        if !self.in_frame && self.drawing_canvases.len() == 1 {
            // Drawn outside a frame (`render` takes the pool back otherwise).
            self.layer_next = 0;
        }
        let read = self.layers_read(&layers, &batches, &scenes3d, &posts, size);
        let ids = self.draw_layers(layers, &read, size, size);
        place_layers(&mut batches, &mut scenes3d, &ids);
        place_post_images(&mut posts, &ids);
        let view = self.textures[id as usize].view.clone().unwrap();
        // Its posts cover the canvas.
        self.draw_offscreen(&view, size, size, background, &batches, &lights, &scenes3d, &posts);
        let deps = self.drawing_canvases.pop().map(|d| d.1).unwrap_or_default();
        if let Some(c) = self.canvases.get_mut(name) {
            c.key = key;
            c.deps = deps;
        }
        problems
    }

    fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        // While a frame is drawn, only a canvas it has drawn already counts
        // (one from the last frame that this one leaves out is going away).
        if let Some(c) = self.canvases.get(name).filter(|c| c.seen || !self.in_frame) {
            // A canvas can't draw itself (a texture can't be read and drawn
            // into in one pass).
            if self.drawing_canvases.iter().any(|d| d.0 == name) {
                return None;
            }
            let found = (c.id, c.size.0 as f32, c.size.1 as f32);
            // The canvas being drawn now depends on this one.
            if let Some((_, deps)) = self.drawing_canvases.last_mut() {
                deps.push((name.to_string(), c.version));
            }
            return Some(found);
        }
        let version = self.net_images.get(name).map(|i| i.1).or_else(|| self.live_versions.get(name).copied());
        if let (Some(version), Some((_, deps))) = (version, self.drawing_canvases.last_mut()) {
            deps.push((name.to_string(), version));
        }
        if let Some(id) = self.by_name.get(name) {
            return id.map(|i| (i, self.textures[i as usize].w, self.textures[i as usize].h));
        }
        if let Some(found) = self.restore_live(name) {
            return Some(found);
        }
        if let Some((img, _)) = self.net_images.get(name).cloned() {
            // http.rs keeps them to MAX_IMAGE_SIDE; a GPU allowing less refuses them here.
            let max = self.device.limits().max_texture_dimension_2d;
            if img.width() > max || img.height() > max {
                eprintln!("http image {name}: {} x {} is larger than this GPU allows ({max} x {max})", img.width(), img.height());
                self.by_name.insert(name.to_string(), None);
                return None;
            }
            let mut id = self.add_texture(img.width(), img.height(), &img);
            if let Some(slot) = self.spare_slots.pop() {
                self.textures.swap(slot as usize, id as usize);
                self.textures.pop();
                id = slot;
            }
            self.textures[id as usize].name = Some(name.to_string());
            self.by_name.insert(name.to_string(), Some(id));
            return Some((id, img.width() as f32, img.height() as f32));
        }
        let file = format!("{name}.png");
        let id = match self.assets.read(&file) {
            Ok(None) => return None,
            Ok(Some(bytes)) => match crate::load::load::<crate::load_media::Png>(&bytes) {
                Ok(crate::load_media::Png(img)) => {
                    let mut id = self.add_texture(img.width(), img.height(), &img);
                    if let Some(old) = self.stale_sprites.remove(name) {
                        self.textures.swap(old as usize, id as usize);
                        self.textures.pop();
                        id = old;
                    }
                    self.textures[id as usize].name = Some(name.to_string());
                    Some(id)
                }
                Err(e) => {
                    eprintln!("sprite assets/{file}: {e}");
                    None
                }
            },
            Err(e) => {
                eprintln!("sprite {e}");
                None
            }
        };
        self.by_name.insert(name.to_string(), id);
        id.map(|i| (i, self.textures[i as usize].w, self.textures[i as usize].h))
    }
}

/// The mip levels of an sRGB RGBA image for smooth sampling, largest first,
/// as (width, height, pixels). Fully transparent pixels take the colour of
/// their visible neighbours first, so filtering at a sprite's edge blends
/// toward its own colour and not toward black. Each smaller level averages
/// 2x2 blocks in linear light, weighted by alpha.
pub fn mip_chain(w: u32, h: u32, mut rgba: Vec<u8>) -> Vec<(u32, u32, Vec<u8>)> {
    bleed(w, h, &mut rgba);
    let to_lin: Vec<f32> = (0..256).map(|i| srgb_to_linear(i as f32 / 255.0)).collect();
    let mut levels = vec![(w, h, rgba)];
    loop {
        let (pw, ph, prev) = levels.last().unwrap();
        let (pw, ph) = (*pw, *ph);
        if pw <= 1 && ph <= 1 {
            break;
        }
        let (nw, nh) = ((pw / 2).max(1), (ph / 2).max(1));
        let mut next = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                let (mut sum, mut a_sum, mut n) = ([0.0f32; 3], 0.0f32, 0.0f32);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((x * 2 + dx).min(pw - 1), (y * 2 + dy).min(ph - 1));
                    let i = ((sy * pw + sx) * 4) as usize;
                    let a = prev[i + 3] as f32 / 255.0;
                    for c in 0..3 {
                        sum[c] += to_lin[prev[i + c] as usize] * a;
                    }
                    a_sum += a;
                    n += 1.0;
                }
                let o = ((y * nw + x) * 4) as usize;
                for c in 0..3 {
                    let lin = if a_sum > 0.0 { sum[c] / a_sum } else { 0.0 };
                    next[o + c] = (linear_to_srgb(lin) * 255.0).round() as u8;
                }
                next[o + 3] = (a_sum / n * 255.0).round() as u8;
            }
        }
        bleed(nw, nh, &mut next);
        levels.push((nw, nh, next));
    }
    levels
}

/// Give fully transparent pixels the average colour of their visible
/// neighbours (alpha stays 0), spreading a few pixels out.
pub(super) fn bleed(w: u32, h: u32, rgba: &mut [u8]) {
    let (w, h) = (w as i64, h as i64);
    let mut known: Vec<bool> = rgba.as_chunks::<4>().0.iter().map(|p| p[3] != 0).collect();
    if known.iter().all(|&k| k) || !known.iter().any(|&k| k) {
        return;
    }
    for _ in 0..4 {
        let (src, was) = (rgba.to_vec(), known.clone());
        for y in 0..h {
            for x in 0..w {
                let k = (y * w + x) as usize;
                if was[k] {
                    continue;
                }
                let (mut sum, mut n) = ([0u32; 3], 0u32);
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w || ny >= h || !was[(ny * w + nx) as usize] {
                        continue;
                    }
                    let j = ((ny * w + nx) * 4) as usize;
                    for c in 0..3 {
                        sum[c] += src[j + c] as u32;
                    }
                    n += 1;
                }
                if n > 0 {
                    for c in 0..3 {
                        rgba[k * 4 + c] = (sum[c] + n / 2).checked_div(n).unwrap_or(0) as u8;
                    }
                    known[k] = true;
                }
            }
        }
    }
}

pub(super) fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub(super) fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

impl Gpu {
    /// A font and its fallback fonts (the ones that loaded), as drawing and
    /// shaping read them. None while one is still loading, and for a font
    /// HarfRust can't shape: text is then drawn a character at a time.
    fn font_stack(&mut self, name: &str) -> Option<Arc<FontStack>> {
        if let Some(s) = self.stacks.get(name) {
            return Some(s.clone());
        }
        let mut stack = Vec::new();
        let names = std::iter::once(name.to_string()).chain(self.font_fallbacks.get(name).cloned().unwrap_or_default());
        for (i, n) in names.enumerate() {
            let font = self.load_font(&n);
            let shaper = self.shapers.get(&n).cloned().flatten();
            match (font, shaper) {
                (Some(f), Some(s)) => stack.push((f, s)),
                // The font itself must work; a fallback that failed to load
                // is left out (and one still loading is waited for).
                _ if i == 0 => return None,
                _ if !self.fonts.contains_key(&n) => return None,
                _ => {}
            }
        }
        let stack = Arc::new(stack);
        self.stacks.insert(name.to_string(), stack.clone());
        Some(stack)
    }

    /// Put a rasterized glyph into the glyph atlas.
    fn upload_glyph(&mut self, r: &fonts::Raster) -> Option<GlyphImage> {
        let (x, y) = self.glyphs.place(r.w, r.h)?;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.glyphs.texture.as_ref()?,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &r.rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(r.w * 4), rows_per_image: None },
            wgpu::Extent3d { width: r.w, height: r.h, depth_or_array_layers: 1 },
        );
        let n = GLYPH_ATLAS as f32;
        Some(GlyphImage {
            texture: GLYPH_TEXTURE,
            uv: [x as f32 / n, y as f32 / n, (x + r.w) as f32 / n, (y + r.h) as f32 / n],
            offset: r.offset,
            size: [r.w as f32, r.h as f32],
        })
    }
}
