//! A mesh's index runs by glTF material (`MeshData::parts`), which a `mesh`
//! command's `parts` names (docs/3d.md, "Parts by material").

use super::Gltf;
use serde_json::Value;

/// A run of a mesh's indices drawn with one material (`MeshData::parts`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshPart {
    /// The material's name, `material-<index>` when it has none, empty
    /// for triangles with no material.
    pub name: String,
    pub first: u32,
    pub count: u32,
    /// The material's `alphaMode` is `BLEND`: its image's alpha blends.
    /// Other parts' images are opaque, or clear and opaque texels only
    /// (`MASK`), so they draw with the opaque meshes (`Draw3d::solid`).
    pub blend: bool,
}

/// Note that `indices[first..]` were just added for material `name`: a
/// new run, or the last one made longer when it is the same material.
pub(crate) fn note_part(parts: &mut Vec<MeshPart>, (name, blend): (String, bool), first: usize, end: usize) {
    let (first, count) = (first as u32, (end - first) as u32);
    if count == 0 {
        return;
    }
    match parts.last_mut() {
        Some(p) if p.name == name && p.first + p.count == first => p.count += count,
        _ => parts.push(MeshPart { name, first, count, blend }),
    }
}

impl Gltf {
    /// The name of the material primitive `p` is drawn with (see
    /// `MeshPart::name`), and whether its `alphaMode` is `BLEND`.
    pub(crate) fn material_part(&self, p: &Value) -> (String, bool) {
        match p.get("material").and_then(Value::as_u64) {
            None => (String::new(), false),
            Some(m) => {
                let mat = self.arr("materials").get(m as usize);
                let name = match mat.and_then(|v| v.get("name")).and_then(Value::as_str) {
                    Some(n) if !n.is_empty() => n.to_string(),
                    _ => format!("material-{m}"),
                };
                (name, mat.is_some_and(|m| alpha_mode(m) == ImageAlpha::Blend))
            }
        }
    }
}

/// What a glTF material's `alphaMode` makes of its base colour image's
/// alpha (`MeshImages::alpha`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageAlpha {
    /// `OPAQUE`, the default: alpha is ignored (made 1).
    Opaque,
    /// `MASK`: texels under `alphaCutoff` (default 0.5) are clear, the
    /// rest opaque.
    Mask(f32),
    /// `BLEND`: alpha blends, as it is.
    Blend,
}

impl ImageAlpha {
    /// The alpha of an image shown by materials of modes `self` and `b`:
    /// `BLEND` if either blends, else the lower `MASK` cutoff, else opaque.
    pub(crate) fn shared(self, b: ImageAlpha) -> ImageAlpha {
        match (self, b) {
            (ImageAlpha::Blend, _) | (_, ImageAlpha::Blend) => ImageAlpha::Blend,
            (ImageAlpha::Mask(x), ImageAlpha::Mask(y)) => ImageAlpha::Mask(x.min(y)),
            (ImageAlpha::Mask(x), _) | (_, ImageAlpha::Mask(x)) => ImageAlpha::Mask(x),
            _ => ImageAlpha::Opaque,
        }
    }
}

/// Material `m`'s `alphaMode`.
pub(crate) fn alpha_mode(m: &Value) -> ImageAlpha {
    match m.get("alphaMode").and_then(Value::as_str) {
        Some("BLEND") => ImageAlpha::Blend,
        Some("MASK") => {
            let cut = m.get("alphaCutoff").and_then(Value::as_f64).filter(|c| c.is_finite()).unwrap_or(0.5);
            ImageAlpha::Mask(cut.clamp(0.0, 1.0) as f32)
        }
        _ => ImageAlpha::Opaque,
    }
}

/// What image `alpha` (straight RGBA8) becomes as `mode` says.
pub fn apply_alpha(rgba: &mut [u8], mode: ImageAlpha) {
    match mode {
        ImageAlpha::Blend => {}
        ImageAlpha::Opaque => rgba.chunks_exact_mut(4).for_each(|p| p[3] = 255),
        ImageAlpha::Mask(cut) => {
            // A cutoff of 0 keeps every texel; else alpha/255 >= cut stays.
            let at = (cut * 255.0).ceil() as u8;
            rgba.chunks_exact_mut(4).for_each(|p| p[3] = if p[3] >= at { 255 } else { 0 });
        }
    }
}
