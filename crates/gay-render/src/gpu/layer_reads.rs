//! Which layers a frame reads: a group drawn `into` an image is drawn only
//! when something that is drawn samples that image. A mesh the camera
//! doesn't see (a portal behind the player) doesn't count, so neither does
//! the view drawn for it, nor the views drawn for that view's own portals.

use super::Gpu;
use crate::draw::{self, Batch, LAYER_TEXTURE};

impl Gpu {
    /// For each of `layers` (inner ones first, as a builder makes them:
    /// a layer reads only those before it), whether what is drawn reads
    /// it: a 2D batch's image or the images its shader reads, a post's
    /// images, or a 3D draw that shows (`Scene3d::shown`, as `draw_3d`
    /// culls). A layer's own reads count only when it is read.
    pub(super) fn layers_read(&self, layers: &[draw::Layer], batches: &[Batch], scenes3d: &[draw::Scene3d], posts: &[draw::PostPass], logical: (u32, u32)) -> Vec<bool> {
        let mut read = vec![false; layers.len()];
        self.mark_reads(&mut read, batches, scenes3d, posts, logical);
        for k in (0..layers.len()).rev() {
            let l = &layers[k];
            // A layer whose posts draw an image that is read runs for that image.
            if l.posts.iter().any(|p| p.3.is_some_and(|i| read[i.slot as usize])) {
                read[k] = true;
            }
            if read[k] {
                self.mark_reads(&mut read, &l.batches, &l.scenes3d, &l.posts, logical);
            }
        }
        read
    }

    fn mark_reads(&self, read: &mut [bool], batches: &[Batch], scenes3d: &[draw::Scene3d], posts: &[draw::PostPass], logical: (u32, u32)) {
        let mut mark = |t: u32| {
            if t >= LAYER_TEXTURE
                && let Some(r) = read.get_mut((t - LAYER_TEXTURE) as usize)
            {
                *r = true;
            }
        };
        for b in batches {
            mark(b.texture);
            b.images.iter().for_each(|&t| mark(t));
        }
        posts.iter().flat_map(|p| p.2).for_each(&mut mark);
        let layered = |d: &draw::Draw3d| d.texture >= LAYER_TEXTURE || d.shader.as_ref().is_some_and(|s| s.2.iter().any(|&t| t >= LAYER_TEXTURE));
        for scene in scenes3d.iter().filter(|s| s.draws.iter().any(layered)) {
            let Some(volume) = scene.volume(logical) else { continue };
            for d in scene.draws.iter().filter(|d| layered(d) && scene.shown(&volume, d, self.cull_bounds(d)).is_some()) {
                mark(d.texture);
                if let Some(s) = &d.shader {
                    s.2.iter().for_each(|&t| mark(t));
                }
            }
        }
    }

    /// The model-space box `Scene3d::plan` culls a draw by: its mesh's,
    /// None (never culled) for a mesh not loaded yet or a shader that
    /// moves its vertices.
    pub(super) fn cull_bounds(&self, d: &draw::Draw3d) -> Option<([f32; 3], [f32; 3])> {
        let warps = d.shader.as_ref().is_some_and(|s| self.warping.contains(&s.0));
        self.meshes.get(d.mesh as usize).filter(|m| m.buffers.is_some() && !warps).map(|m| m.bounds)
    }
}
