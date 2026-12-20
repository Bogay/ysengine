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
}

/// Note that `indices[first..]` were just added for material `name`: a
/// new run, or the last one made longer when it is the same material.
pub(crate) fn note_part(parts: &mut Vec<MeshPart>, name: String, first: usize, end: usize) {
    let (first, count) = (first as u32, (end - first) as u32);
    if count == 0 {
        return;
    }
    match parts.last_mut() {
        Some(p) if p.name == name && p.first + p.count == first => p.count += count,
        _ => parts.push(MeshPart { name, first, count }),
    }
}

impl Gltf {
    /// The name of the material primitive `p` is drawn with (see
    /// `MeshPart::name`).
    pub(crate) fn material_name(&self, p: &Value) -> String {
        match p.get("material").and_then(Value::as_u64) {
            None => String::new(),
            Some(m) => match self.arr("materials").get(m as usize).and_then(|v| v.get("name")).and_then(Value::as_str) {
                Some(n) if !n.is_empty() => n.to_string(),
                _ => format!("material-{m}"),
            },
        }
    }
}
