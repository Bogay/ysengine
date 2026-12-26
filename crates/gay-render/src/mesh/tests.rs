use super::*;
use serde_json::json;

/// A ribbon's strip: two vertices per point, the side across the
/// direction and the view, u along the length, v across.
#[test]
fn ribbon_strip_faces_the_camera() {
    let cam = Camera { pos: [0.0, 0.0, 10.0], target: [0.0; 3], ..Default::default() };
    let r = Ribbon { points: vec![[0.0; 3], [1.0, 0.0, 0.0], [3.0, 0.0, 0.0]], widths: vec![0.2, 0.4, 0.0], colors: vec![[1.0; 4]; 3], facing: None, uv_length: None };
    let (v, ix) = ribbon_strip(&cam, &r);
    assert_eq!((v.len(), ix.len()), (6, 12));
    assert_eq!(ix[..6], [0, 1, 2, 1, 3, 2]);
    // Along +x, seen from +z: sides are +-y, half the width each.
    let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5);
    assert!(close(v[2].pos, [1.0, 0.2, 0.0]) && close(v[3].pos, [1.0, -0.2, 0.0]), "{:?} {:?}", v[2].pos, v[3].pos);
    assert_eq!(v.iter().map(|x| x.uv).collect::<Vec<_>>(), [[0.0, 0.0], [0.0, 1.0], [1.0 / 3.0, 0.0], [1.0 / 3.0, 1.0], [1.0, 0.0], [1.0, 1.0]]);
    // A ribbon lying on the ground (facing up) spreads along z, and
    // uv-length tiles: u is the distance over it.
    let flat = Ribbon { facing: Some([0.0, 1.0, 0.0]), uv_length: Some(0.5), ..r.clone() };
    let (v, _) = ribbon_strip(&cam, &flat);
    assert!(close(v[2].pos, [1.0, 0.0, -0.2]) || close(v[2].pos, [1.0, 0.0, 0.2]));
    assert_eq!(v[4].uv[0], 6.0);
    // Fewer than two points: nothing.
    assert!(ribbon_strip(&cam, &Ribbon { points: vec![[0.0; 3]], widths: vec![1.0], colors: vec![[1.0; 4]], ..r }).0.is_empty());
}


fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
}

fn no_files(f: &str) -> Result<Option<Vec<u8>>, String> {
    Err(format!("{f}: not found"))
}

#[test]
fn camera_projects_target_to_centre() {
    let cam = Camera { pos: [3.0, 4.0, 5.0], target: [1.0, 0.0, -1.0], ..Default::default() };
    let vp = cam.view_proj(16.0 / 9.0);
    let c = transform_point(&vp, cam.target);
    assert!(c[0].abs() < 1e-5 && c[1].abs() < 1e-5 && c[2] > 0.0 && c[2] < 1.0, "{c:?}");
    // Near plane maps to depth 0, far to 1.
    let cam = Camera { pos: [0.0; 3], target: [0.0, 0.0, -1.0], near: 1.0, far: 10.0, ..Default::default() };
    let vp = cam.view_proj(1.0);
    assert!((transform_point(&vp, [0.0, 0.0, -1.0])[2]).abs() < 1e-5);
    assert!((transform_point(&vp, [0.0, 0.0, -10.0])[2] - 1.0).abs() < 1e-5);
    // +Y is up on screen, +X right.
    assert!(transform_point(&vp, [0.0, 1.0, -5.0])[1] > 0.0);
    assert!(transform_point(&vp, [1.0, 0.0, -5.0])[0] > 0.0);
}

#[test]
fn rotations_agree() {
    // A yaw of 90 degrees turns +X into -Z, as a quaternion about +Y does.
    let a = std::f32::consts::FRAC_PI_2;
    let e = euler_matrix([0.0, a, 0.0]);
    let q = quat_matrix([0.0, (a / 2.0).sin(), 0.0, (a / 2.0).cos()]);
    assert!(close(transform_point(&e, [1.0, 0.0, 0.0]), [0.0, 0.0, -1.0]));
    assert!(close(transform_point(&q, [1.0, 0.0, 0.0]), [0.0, 0.0, -1.0]));
    // A pitch of 90 degrees turns +Y into +Z.
    assert!(close(transform_point(&euler_matrix([a, 0.0, 0.0]), [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]));
    let m = model_matrix(&json!({"mesh": "cube", "pos": [1, 2, 3], "rot": a, "scale": 2})).unwrap();
    assert!(close(transform_point(&m, [1.0, 0.0, 0.0]), [1.0, 2.0, 1.0]));
    assert!(model_matrix(&json!({"mesh": "cube", "rot": [1, 2]})).is_err());
}

#[test]
fn normal_matrix_handles_scale_and_mirror() {
    let m = compose([0.0; 3], &IDENTITY, [2.0, 1.0, -1.0]);
    let n = normal_matrix(&m);
    // A +X normal stays +X (direction only), a +Z normal flips with the mirror.
    assert!(n[0][0] > 0.0 && n[2][2] < 0.0);
}

#[test]
fn builtins_face_outwards() {
    for name in BUILTIN {
        let m = builtin(name).unwrap();
        assert!(!m.indices.is_empty() && m.indices.len() % 3 == 0, "{name}");
        for t in m.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|k| m.verts[t[k] as usize]);
            let face = cross(sub(b.pos, a.pos), sub(c.pos, a.pos));
            if dot(face, face) < 1e-10 {
                continue; // sphere poles
            }
            assert!(dot(face, a.normal) > 0.0, "{name}: triangle {t:?} winds clockwise");
        }
        let (lo, hi) = m.bounds();
        assert!(close(lo, [-0.5, if name == "plane" { 0.0 } else { -0.5 }, -0.5]), "{name} {lo:?}");
        assert!(close(hi, [0.5, if name == "plane" { 0.0 } else { 0.5 }, 0.5]), "{name} {hi:?}");
    }
}

#[test]
fn obj_texture_coordinates_run_down() {
    let obj = "v 0 0 0\nv 1 0 0\nv 1 1 0\nvt 0 0\nvt 1 0\nvt 1 0.25\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\nf 1/1 2/2 3/3\n";
    let m = parse_obj(obj, "", &mut no_files).unwrap();
    assert_eq!(m.verts.len(), 6);
    assert_eq!(m.verts[2].uv, [1.0, 0.75]);
    assert_eq!(m.verts[0].uv, [0.0, 1.0]);
    // Without normals too.
    assert_eq!(m.verts[5].uv, [1.0, 0.75]);
    // A made mesh without uvs has 0 0.
    let v = crate::load::MeshVerts { name: "m".into(), positions: vec![0.0; 9], normals: vec![], uvs: vec![], colors: vec![], indices: vec![0, 1, 2] };
    assert_eq!(MeshData::from_verts(&v).verts[1].uv, [0.0, 0.0]);
}

#[test]
fn obj_with_materials_and_flat_normals() {
    let obj = "mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvn 0 0 1\nusemtl red\nf 1//1 2//1 3//1\nf -4 -2 -1\n";
    let mut read = |f: &str| -> Result<Option<Vec<u8>>, String> {
        assert_eq!(f, "models/m.mtl");
        Ok(Some(b"newmtl red\nKd 1 0 0\nd 0.5\n".to_vec()))
    };
    let m = parse_obj(obj, "models/", &mut read).unwrap();
    assert_eq!(m.indices.len(), 6);
    assert_eq!(m.verts[0].color, [1.0, 0.0, 0.0, 0.5]);
    // The second face had no normals: it gets its face normal.
    assert!(close(m.verts[3].normal, [0.0, 0.0, 1.0]));
    // A quad is fanned into two triangles.
    let m = parse_obj("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n", "", &mut no_files).unwrap();
    assert_eq!(m.indices.len(), 6);
    assert!(parse_obj("f 1 2 3\n", "", &mut no_files).is_err());
    // A .mtl still loading means the mesh is too.
    let mut later = |_: &str| -> Result<Option<Vec<u8>>, String> { Ok(None) };
    assert_eq!(parse_obj("mtllib a.mtl\n", "", &mut later), Err(LoadError::Pending("a.mtl".into())));
}

/// A glTF triangle: positions as floats, u16 indices, in a data URI or a .glb.
fn triangle_gltf() -> (Value, Vec<u8>) {
    let mut bin = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend(f.to_le_bytes());
    }
    for i in [0u16, 1, 2, 0] {
        bin.extend(i.to_le_bytes());
    }
    let json = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"children": [1], "translation": [10, 0, 0]}, {"mesh": 0, "scale": [2, 2, 2]}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1, "material": 0}]}],
        "materials": [{"pbrMetallicRoughness": {"baseColorFactor": [0, 1, 0, 1]}}],
            "buffers": [{"byteLength": bin.len()}],
        "bufferViews": [{"buffer": 0, "byteLength": 36}, {"buffer": 0, "byteOffset": 36, "byteLength": 6}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR"}
        ]
    });
    (json, bin)
}

fn check_triangle(m: &MeshData) {
    assert_eq!(m.indices.len(), 3);
    assert!(close(m.verts[1].pos, [12.0, 0.0, 0.0]));
    assert!(close(m.verts[0].normal, [0.0, 0.0, 1.0]));
    assert_eq!(m.verts[0].color, [0.0, 1.0, 0.0, 1.0]);
}

#[test]
fn gltf_embedded_external_and_glb() {
    let (mut json, bin) = triangle_gltf();
    // External .bin, relative to the .gltf.
    json["buffers"][0]["uri"] = json!("tri.bin");
    let bytes = serde_json::to_vec(&json).unwrap();
    let mut read = |f: &str| -> Result<Option<Vec<u8>>, String> {
        match f {
            "m/tri.gltf" => Ok(Some(bytes.clone())),
            "m/tri.bin" => Ok(Some(bin.clone())),
            _ => Err(format!("{f}: not found")),
        }
    };
    check_triangle(&load("m/tri.gltf", &mut read).unwrap());
    // Data URI.
    const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut enc = String::new();
    for c in bin.chunks(3) {
        let n = c.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for k in 0..=c.len() {
            enc.push(B64[(n >> (18 - 6 * k) & 63) as usize] as char);
        }
        enc.push_str(&"=".repeat(3 - c.len()));
    }
    json["buffers"][0]["uri"] = json!(format!("data:application/octet-stream;base64,{enc}"));
    check_triangle(&parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut no_files).unwrap());
    // Binary .glb.
    json["buffers"][0].as_object_mut().unwrap().remove("uri");
    let mut j = serde_json::to_vec(&json).unwrap();
    while j.len() % 4 != 0 {
        j.push(b' ');
    }
    let mut b = bin.clone();
    while b.len() % 4 != 0 {
        b.push(0);
    }
    let mut glb = b"glTF".to_vec();
    glb.extend(2u32.to_le_bytes());
    glb.extend(((12 + 8 + j.len() + 8 + b.len()) as u32).to_le_bytes());
    glb.extend((j.len() as u32).to_le_bytes());
    glb.extend(0x4E4F534Au32.to_le_bytes());
    glb.extend(&j);
    glb.extend((b.len() as u32).to_le_bytes());
    glb.extend(0x004E4942u32.to_le_bytes());
    glb.extend(&b);
    check_triangle(&parse_gltf(&glb, "", &mut no_files).unwrap());
    assert!(matches!(load("x.fbx", &mut |_: &str| Ok(Some(vec![]))), Err(LoadError::Bad(_))));
}

#[test]
fn gltf_bad_accessors_are_errors_not_panics() {
    let (mut json, bin) = triangle_gltf();
    json["buffers"][0]["uri"] = json!("tri.bin");
    let mut read = |_: &str| -> Result<Option<Vec<u8>>, String> { Ok(Some(bin.clone())) };
    // NORMAL pointing at a SCALAR accessor: rows too narrow.
    json["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = json!(1);
    assert!(matches!(parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read), Err(LoadError::Bad(_))));
    // POSITION as SCALAR.
    json["meshes"][0]["primitives"][0]["attributes"] = json!({"POSITION": 1});
    assert!(matches!(parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read), Err(LoadError::Bad(_))));
    // More rows than the buffer holds, or than memory does; offsets that overflow.
    let (json, _) = triangle_gltf();
    let mut refused = |at: &str, key: &str, v: u64, view: bool| {
        let mut j = json.clone();
        j["buffers"][0]["uri"] = json!("tri.bin");
        if !view {
            j["accessors"][0].as_object_mut().unwrap().remove("bufferView");
        }
        j[at][0][key] = json!(v);
        matches!(parse_gltf(&serde_json::to_vec(&j).unwrap(), "", &mut read), Err(LoadError::Bad(_)))
    };
    for n in [4, u64::from(u32::MAX), u64::MAX / 2, u64::MAX] {
        assert!(refused("accessors", "count", n, true), "count {n}");
    }
    for n in [u64::from(u32::MAX), u64::MAX] {
        assert!(refused("accessors", "count", n, false), "count {n} without a bufferView");
    }
    for (at, key) in [("bufferViews", "byteOffset"), ("bufferViews", "byteStride"), ("accessors", "byteOffset")] {
        assert!(refused(at, key, u64::MAX, true), "{at} {key}");
    }
}

/// Primitives that share one list of vertices each keep only their own.
#[test]
fn used_vertices_are_kept_in_order() {
    let mut indices = [7, 2, 5, 5, 2, 0];
    assert_eq!(used_vertices(&mut indices, 9), [0, 2, 5, 7]);
    assert_eq!(indices, [3, 1, 2, 2, 1, 0]);
}

/// A material's base colour texture comes along with the mesh: one
/// image as it is, or several (or one beside untextured parts) in an
/// atlas whose slots the uvs are moved into.
#[test]
fn gltf_base_colour_textures_come_along() {
    let (mut json, bin) = triangle_gltf();
    json["buffers"][0]["uri"] = json!("tri.bin");
    json["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": 0});
    json["textures"] = json!([{"source": 0}]);
    json["images"] = json!([{"uri": "skin%20a.png"}]);
    let mut read = |f: &str| -> Result<Option<Vec<u8>>, String> {
        match f {
            "tri.bin" => Ok(Some(bin.clone())),
            "skin a.png" => Ok(Some(b"PNG!".to_vec())),
            _ => Err(format!("{f}: not found")),
        }
    };
    let m = parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read).unwrap();
    assert_eq!(m.texture, Some(MeshImages { images: vec![b"PNG!".to_vec()], grid: 0, slot: 0, alpha: vec![ImageAlpha::Opaque] }));
    assert_eq!(m.verts[0].uv, [0.0, 0.0]);
    // A second, untextured part: the image and a white slot share a 2 x 2 atlas.
    let prim = json["meshes"][0]["primitives"][0].clone();
    json["meshes"][0]["primitives"] = json!([prim, {"attributes": {"POSITION": 0}, "indices": 1, "material": 1}]);
    json["materials"] = json!([json["materials"][0], {}]);
    let m = parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read).unwrap();
    let t = m.texture.as_ref().unwrap();
    assert_eq!((t.grid, t.slot, t.images.len()), (2, 1024, 1));
    let inset = 0.5 / 1024.0;
    assert_eq!(m.verts[0].uv, [inset / 2.0, inset / 2.0]);
    assert_eq!(m.verts[3].uv, [0.75, 0.25]);
    // An image in a buffer view (as a .glb holds it).
    json["images"] = json!([{"bufferView": 2, "mimeType": "image/png"}]);
    json["bufferViews"] = json!([json["bufferViews"][0], json["bufferViews"][1], {"buffer": 0, "byteOffset": 4, "byteLength": 4}]);
    let m = parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read).unwrap();
    assert_eq!(m.texture.unwrap().images, vec![bin[4..8].to_vec()]);
    // An image file still loading means the mesh is too.
    json["images"] = json!([{"uri": "late.png"}]);
    let mut later = |f: &str| -> Result<Option<Vec<u8>>, String> { Ok((f == "tri.bin").then(|| bin.clone())) };
    assert_eq!(parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut later), Err(LoadError::Pending("late.png".into())));
}
