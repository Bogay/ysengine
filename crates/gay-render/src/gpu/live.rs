//! Live images (#908): pictures drawn by name that change every frame, such
//! as a video's in the browser (web/video.js), copied straight into a
//! texture of their own on the GPU instead of uploaded from memory. Drawn
//! like an http image (`add_image`): a sprite, a tilemap sheet, a mesh
//! texture, a canvas; `drop_image` forgets one.

#[allow(unused_imports)]
use super::*;

/// One live image's texture, in the renderer's slot `id`.
pub(super) struct Live {
    id: u32,
    size: (u32, u32),
    texture: wgpu::Texture,
    /// The last picture written from memory (`write_live`), to put back
    /// after a reload of the assets forgets the texture. None for one
    /// copied on the GPU (the page copies it again).
    kept: Option<Vec<u8>>,
}

impl Gpu {
    /// The texture to copy the live image `name` into, `w` x `h` pixels:
    /// the one it had at that size, else a new one (opaque black until
    /// written). Each call counts as a new picture, so a canvas drawn from it
    /// is drawn again. None when the GPU allows no texture that big.
    pub fn live_texture(&mut self, name: &str, w: u32, h: u32) -> Option<wgpu::Texture> {
        let max = self.device.limits().max_texture_dimension_2d;
        if w == 0 || h == 0 || w > max || h > max {
            return None;
        }
        self.image_version += 1;
        let version = self.image_version;
        let current = self.live.get(name).filter(|l| l.size == (w, h) && self.by_name.get(name) == Some(&Some(l.id)));
        if let Some(l) = current {
            let t = l.texture.clone();
            self.live_versions.insert(name.to_string(), version);
            return Some(t);
        }
        self.drop_image(name);
        if let Some(Some(id)) = self.by_name.remove(name) {
            self.free_slot(id);
        }
        let black: Vec<u8> = [0, 0, 0, 255].repeat((w * h) as usize);
        let usage = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let (mut id, texture) = self.make_texture(w, h, &black, usage);
        if let Some(slot) = self.spare_slots.pop() {
            self.textures.swap(slot as usize, id as usize);
            self.textures.pop();
            id = slot;
        }
        // Drawn smoothly (`filter: linear`) through the texture itself, with
        // no mip chain: a copy made once (`ensure_smooth`) would keep the first
        // picture, or a PNG of the same name. Opaque for 3D sorting (a
        // video's usual case; the page's copies stay so) until a picture
        // written from memory says otherwise.
        let t = &mut self.textures[id as usize];
        t.name = Some(name.to_string());
        t.alpha = Alpha::Opaque;
        if let Some(view) = t.view.clone() {
            let smooth = self.bind_texture_with(&view, &self.linear_sampler);
            self.textures[id as usize].smooth = Some(Some((smooth, view)));
        }
        self.by_name.insert(name.to_string(), Some(id));
        self.live.insert(name.to_string(), Live { id, size: (w, h), texture: texture.clone(), kept: None });
        self.live_versions.insert(name.to_string(), version);
        Some(texture)
    }

    /// Write `rgba` (`w` x `h` pixels, 4 bytes each) over the live image
    /// `name`: a video's frame decoded on the desktop. False when the GPU
    /// allows no texture that big or the bytes are the wrong length.
    pub fn write_live(&mut self, name: &str, w: u32, h: u32, rgba: Vec<u8>) -> bool {
        if rgba.len() as u64 != u64::from(w) * u64::from(h) * 4 {
            return false;
        }
        let Some(texture) = self.live_texture(name, w, h) else { return false };
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        if let Some(l) = self.live.get_mut(name) {
            // Its alpha from its first picture (not every frame's pixels).
            if l.kept.is_none() {
                self.textures[l.id as usize].alpha = Alpha::of(&rgba);
            }
            l.kept = Some(rgba);
        }
        true
    }

    /// A live image written from memory whose texture a reload of the
    /// assets forgot: made again from the picture kept, for `sprite`.
    pub(super) fn restore_live(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        let l = self.live.get_mut(name)?;
        let (w, h) = l.size;
        let kept = l.kept.take()?;
        if !self.write_live(name, w, h, kept) {
            return None;
        }
        Some((self.live[name].id, w as f32, h as f32))
    }

    /// Has the live image `name` a texture now? (A reload of the assets
    /// forgets them: the page copies the picture again.)
    pub fn has_live(&self, name: &str) -> bool {
        self.live.get(name).is_some_and(|l| self.by_name.get(name) == Some(&Some(l.id)))
    }

    /// Forget the live image `name`, if there is one (drop_image does).
    pub(super) fn drop_live(&mut self, name: &str) {
        self.live_versions.remove(name);
        if let Some(l) = self.live.remove(name)
            && self.by_name.get(name) == Some(&Some(l.id))
        {
            self.by_name.remove(name);
            self.free_slot(l.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gpu::{Gpu, instance};
    use crate::gpu::gpu_test_lock;

    /// A live image draws like any image, takes new pictures in place, and
    /// goes with drop_image.
    #[test]
    fn a_live_image_draws_by_name_and_changes_in_place() {
        let dir = std::env::temp_dir().join(format!("gay-live-{}", std::process::id()));
        let _one_at_a_time = gpu_test_lock();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance(), None, None, dir)) else {
            gay_test_skip::skip("gpu", "no GPU adapter");
            return;
        };
        let view = serde_json::json!([{"sprite": "tv", "w": 4, "h": 4}]);
        let pixel = |gpu: &mut Gpu| gpu.render_to_image((4, 4), [0.0, 0.0, 1.0, 1.0], view.as_array().unwrap(), None).unwrap().get_pixel(1, 1).0;
        assert!(gpu.write_live("tv", 2, 2, [255, 0, 0, 255].repeat(4)));
        assert_eq!(pixel(&mut gpu), [255, 0, 0, 255]);
        let first = gpu.live["tv"].id;
        assert!(gpu.write_live("tv", 2, 2, [0, 255, 0, 255].repeat(4)));
        assert_eq!(pixel(&mut gpu), [0, 255, 0, 255]);
        assert_eq!(gpu.live["tv"].id, first, "the same texture");
        assert!(!gpu.write_live("tv", 2, 2, vec![0; 3]), "wrong length");
        // A reload of the assets forgets textures: the picture comes back.
        gpu.reload_assets();
        assert_eq!(pixel(&mut gpu), [0, 255, 0, 255], "after a reload");
        gpu.drop_image("tv");
        assert!(!gpu.has_live("tv"));
        assert_eq!(pixel(&mut gpu), [0, 0, 255, 255], "gone");
    }

    /// `filter: linear` draws the live picture as it is now, smoothed: not
    /// the first one, and not a PNG of the same name.
    #[test]
    fn a_live_image_draws_smoothly_as_it_is_now() {
        let dir = std::env::temp_dir().join(format!("gay-live-smooth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::from_pixel(2, 1, image::Rgba([255, 0, 0, 255])).save(dir.join("bw.png")).unwrap();
        let _one_at_a_time = gpu_test_lock();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance(), None, None, dir.clone())) else {
            gay_test_skip::skip("gpu", "no GPU adapter");
            return;
        };
        let row = |gpu: &mut Gpu| {
            let view = serde_json::json!([{"sprite": "bw", "x": 0, "y": 0, "w": 32, "h": 4, "filter": "linear"}]);
            let img = gpu.render_to_image((32, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            (0..32).map(|x| img.get_pixel(x, 2).0).collect::<Vec<[u8; 4]>>()
        };
        assert!(gpu.write_live("bw", 2, 1, [[0, 0, 0, 255], [255, 255, 255, 255]].concat()));
        let up = row(&mut gpu);
        assert!(up.iter().all(|p| p[0] == p[1]), "grey, not the PNG's red {up:?}");
        assert!(up.windows(2).all(|w| w[0][0] <= w[1][0]) && up.iter().any(|p| p[0] > 20 && p[0] < 235), "a ramp up {up:?}");
        assert!(gpu.write_live("bw", 2, 1, [[255, 255, 255, 255], [0, 0, 0, 255]].concat()));
        let down = row(&mut gpu);
        assert!(down.windows(2).all(|w| w[0][0] >= w[1][0]) && down[0][0] > down[31][0], "the new picture: a ramp down {down:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
