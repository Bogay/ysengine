//! The sun and the fog a post shader sees: `sun-dir`, `sun-color`, `sun-range`,
//! `sunlit-at` and `fog-at` of the 3D scene under it.

use super::*;

/// `U`'s sun part for `scene`, whose shadow maps are `shadows` (`shadow_floats`;
/// zeros when it has none).
pub(super) fn floats(scene: &draw::Scene3d, shadows: &[f32; U3_SHADOW]) -> [f32; POST_SUN_FLOATS] {
    let mut out = [0.0; POST_SUN_FLOATS];
    out[..3].copy_from_slice(&scene.light.dir);
    out[4..7].copy_from_slice(&scene.light.color);
    if let Some(f) = scene.camera.fog {
        out[8..11].copy_from_slice(&f.color);
        (out[11], out[12], out[13]) = (1.0, f.near, f.far);
    }
    out[16..].copy_from_slice(shadows);
    out
}

/// The shadow members of `U3` and `U` for `views`, the tiles of `maps`: `soft` texels
/// of blur, reaching `range` world units from the camera.
pub(super) fn shadow_floats(views: &[crate::mesh::SunView], maps: &SunMaps, soft: f32, range: f32) -> [f32; U3_SHADOW] {
    let mut out = [0.0; U3_SHADOW];
    let (tiles, tail) = (16 * crate::mesh::MAX_CASCADES, 20 * crate::mesh::MAX_CASCADES);
    let [cols, rows] = maps.grid.map(|n| n as f32);
    for (i, v) in views.iter().enumerate() {
        out[16 * i..16 * i + 16].copy_from_slice(&v.vp);
        // Depth bias and normal offset of a texel and a half: no acne on lit faces,
        // and shadows that still meet what casts them.
        let [x, y] = [i as u32 % maps.grid[0], i as u32 / maps.grid[0]];
        out[tiles + 4 * i..tiles + 4 * i + 4].copy_from_slice(&[x as f32 / cols, y as f32 / rows, 1.5 * v.texel / v.range, 1.5 * v.texel]);
    }
    out[tail..tail + 6].copy_from_slice(&[views.len() as f32, 1.0 / maps.size as f32, soft, range, 1.0 / cols, 1.0 / rows]);
    out
}

/// `SUN_AT` for posts, whose `U` names the camera's place `cam_pos`, with the shadow
/// map's bindings.
pub(super) fn sun_at_2d() -> String {
    let binds = "@group(0) @binding(3) var shadow_map: texture_depth_2d;\n@group(0) @binding(4) var shadow_samp: sampler_comparison;\n";
    format!("{binds}{}", SUN_AT.replace("u.eye", "u.cam_pos"))
}

/// Whether a shader's body calls what `SUN_AT` defines.
pub(super) fn calls_sun_at(body: &str) -> bool {
    ["ys_sunlit_at(", "ys_fog_at("].iter().any(|k| body.contains(k))
}

/// Whether a post with this body needs the sun or the fog of the 3D under it.
pub(super) fn reads_post_sun(body: &str) -> bool {
    calls_sun_at(body) || ["u.sun_dir", "u.sun_color", "u.shadow.w"].iter().any(|k| body.contains(k))
}

/// Group 0 of the 2D pipelines, with `sun` as the 3D sun's shadow map.
pub(super) fn uniform_bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, uniform: &wgpu::Buffer, lights: &wgpu::Buffer, shadow_map: &wgpu::Texture, sun: &wgpu::TextureView, sun_samp: &wgpu::Sampler) -> wgpu::BindGroup {
    let shadow_view = shadow_map.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: lights.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&shadow_view) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(sun) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(sun_samp) },
        ],
    })
}

impl Gpu {
    /// After the frame or layer was drawn: what its posts see of `scene`'s sun
    /// and fog. `shadows` is what `draw_3d` gave for it.
    pub(super) fn keep_post_sun(&mut self, scene: &draw::Scene3d, shadows: Option<DrawnShadows>) {
        self.post_sun = floats(scene, &shadows.as_ref().map_or([0.0; U3_SHADOW], |s| s.floats));
        if let Some(s) = shadows {
            self.uniform_bind = uniform_bind(&self.device, &self.uniform_layout, &self.uniform, &self.lights, &self.shadow_map, &s.view, &self.sun_samp);
            self.sun_bound = true;
        }
    }

    /// The posts ran: no sun, and nothing bound that the next 3D scene draws into.
    pub(super) fn drop_post_sun(&mut self) {
        self.sun_scene = None;
        self.post_sun = [0.0; POST_SUN_FLOATS];
        if std::mem::take(&mut self.sun_bound) {
            self.uniform_bind = uniform_bind(&self.device, &self.uniform_layout, &self.uniform, &self.lights, &self.shadow_map, &self.no_sun_map, &self.sun_samp);
        }
    }
}
