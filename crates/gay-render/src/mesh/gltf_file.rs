//! A glTF file's parts as bytes and JSON, before any mesh is read from it.

use super::LoadError;
use serde_json::Value;

/// A glTF file's JSON text and, for a binary .glb, its BIN chunk.
pub(crate) fn gltf_chunks(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), LoadError> {
    let bad = LoadError::Bad;
    if !bytes.starts_with(b"glTF") {
        return Ok((bytes, None));
    }
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let mut at = 12;
    let (mut json, mut bin) = (None, None);
    while let (Some(len), Some(kind)) = (u32_at(at), u32_at(at + 4)) {
        let chunk = bytes.get(at + 8..at + 8 + len).ok_or(bad("truncated .glb chunk".into()))?;
        match kind {
            0x4E4F534A => json = Some(chunk),
            0x004E4942 => bin = Some(chunk),
            _ => {}
        }
        at += 8 + len;
    }
    Ok((json.ok_or(bad("no JSON chunk in .glb".into()))?, bin))
}

/// A glTF file's JSON (a mesh pick's `gltf`): its nodes, meshes,
/// materials and extensions (a VRM file's humanoid bones, expressions and
/// spring bones) for a package to read. Data URIs are left out (`uri`
/// becomes `"data:"`): they are the file's binary data, not its description.
pub fn gltf_json(bytes: &[u8]) -> Result<Value, LoadError> {
    let (json, _) = gltf_chunks(bytes)?;
    let mut json: Value = crate::load::load::<crate::load::Json>(json).map_err(|e| LoadError::Bad(format!("bad glTF JSON: {e}")))?.0;
    for list in ["buffers", "images"] {
        for item in json.get_mut(list).and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(uri) = item.get_mut("uri").filter(|u| u.as_str().is_some_and(|u| u.starts_with("data:"))) {
                *uri = Value::from("data:");
            }
        }
    }
    Ok(json)
}
