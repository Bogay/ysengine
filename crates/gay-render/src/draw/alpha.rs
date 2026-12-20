//! A group's `alpha`: its opacity as one layer (`Builder::layer`), or, where
//! a view has no layers, multiplied into the colours of what it drew.

use super::*;

/// A group's `alpha`: a number, clamped to 0..1 (default 1). Not a number
/// (or NaN, infinite) is an error.
pub fn group_alpha<'v, N: Node<'v>>(cmd: N) -> Result<f32, String> {
    match cmd.get("alpha").filter(|a| !a.is_null()) {
        None => Ok(1.0),
        Some(a) => match a.as_f64().filter(|x| x.is_finite()) {
            Some(x) => Ok((x as f32).clamp(0.0, 1.0)),
            None => Err(format!("group alpha should be a number from 0 to 1, not {}", a.to_json())),
        },
    }
}

/// How much a builder held when a group began: what its `alpha` reaches
/// when it is drawn in place.
pub struct FadeMark {
    batches: usize,
    /// The last batch's length: what is drawn next may join that batch.
    verts: usize,
    draws: usize,
    clipped: Vec<usize>,
}

impl Builder<'_> {
    pub(super) fn fade_mark(&self) -> FadeMark {
        FadeMark { batches: self.batches.len(), verts: self.batches.last().map_or(0, |b| b.verts.len()), draws: self.scene.draws.len(), clipped: self.clipped.iter().map(|s| s.draws.len()).collect() }
    }

    /// Multiplies `alpha` into the colour of everything drawn since `mark`:
    /// 2D vertices (a layer's frame too) and 3D tints. Overlaps inside show
    /// through each other, as no frame holds them (GPU particles keep theirs).
    pub(super) fn fade_since(&mut self, mark: &FadeMark, alpha: f32) {
        let (before, after) = self.batches.split_at_mut(mark.batches);
        let joined = before.last_mut().map(|b| &mut b.verts[mark.verts..]);
        for v in joined.into_iter().flatten().chain(after.iter_mut().flat_map(|b| b.verts.iter_mut())) {
            v.color[3] *= alpha;
        }
        let fade = |ds: &mut [Draw3d]| ds.iter_mut().for_each(|d| d.tint[3] *= alpha);
        fade(&mut self.scene.draws[mark.draws..]);
        for (k, s) in self.clipped.iter_mut().enumerate() {
            fade(&mut s.draws[mark.clipped.get(k).copied().unwrap_or(0)..]);
        }
    }
}
