//! A mesh's triangles for the game: the `geometry` of a mesh pick
//! (`{"pick" "mesh" "mesh" name "geometry" true}`), in the shape the
//! `mesh-make` effect takes, so a game can cut it (the slice plugin), build
//! physics shapes from it, or change it and make a new mesh. Also where a
//! mesh's name finds its data ([`load_named`]), shared by the GPU renderer
//! and [`super::MeshFiles`].
//!
//! A child module of `draw`, so the crates that include crates/gay-render/src/draw/ by
//! path need no change.

use crate::mesh::rig::Rig;
use crate::mesh::{load_rigged, LoadError, MeshData, Read};
use serde_json::{json, Value};

/// Most vertices a `geometry` answer may have: past this the answer is
/// tens of megabytes of JSON. `mesh-make` takes more (`load::MESH_MAX_VERTS`).
pub const MAX_VERTS: usize = 1 << 16;

/// The mesh named `name`: built in, else `assets/<name>` when the name has
/// an extension, else the first of `<name>.glb`, `.gltf` and `.obj` there is.
/// `Pending` while a file it needs is still loading (the browser).
pub fn load_named(name: &str, read: Read) -> Result<(MeshData, Option<Rig>), LoadError> {
    if let Some(m) = crate::mesh::builtin(name) {
        return Ok((m, None));
    }
    let has_ext = ["glb", "gltf", "obj"].iter().any(|e| name.to_ascii_lowercase().ends_with(&format!(".{e}")));
    let files: Vec<String> = if has_ext { vec![name.to_string()] } else { ["glb", "gltf", "obj"].map(|e| format!("{name}.{e}")).to_vec() };
    for f in &files {
        match read(f) {
            Ok(None) => return Err(LoadError::Pending(f.clone())),
            Err(e) if has_ext => return Err(LoadError::Bad(e)),
            Err(_) => continue,
            Ok(Some(_)) => return load_rigged(f, read),
        }
    }
    Err(LoadError::Bad(format!("no mesh {name:?}: not built in, and no assets/{}", files.join(" or assets/"))))
}

/// The glTF JSON of the mesh file named `name`, found as `load_named`
/// finds it (`mesh::gltf_json`): a mesh pick's `gltf`.
pub fn gltf_named(name: &str, read: Read) -> Result<Value, LoadError> {
    if crate::mesh::builtin(name).is_some() {
        return Err(LoadError::Bad(format!("pick mesh gltf: {name:?} is a built-in mesh, not a glTF file")));
    }
    let lower = name.to_ascii_lowercase();
    let files: Vec<String> = match ["glb", "gltf", "obj"].iter().any(|e| lower.ends_with(&format!(".{e}"))) {
        true => vec![name.to_string()],
        false => ["glb", "gltf", "obj"].map(|e| format!("{name}.{e}")).to_vec(),
    };
    for f in &files {
        match read(f) {
            Ok(None) => return Err(LoadError::Pending(f.clone())),
            Err(_) => continue,
            Ok(Some(_)) if f.to_ascii_lowercase().ends_with(".obj") => break,
            Ok(Some(bytes)) => return crate::mesh::gltf_json(&bytes),
        }
    }
    Err(LoadError::Bad(format!("pick mesh gltf: mesh {name:?} is not a glTF file (.glb or .gltf)")))
}

/// Add `gltf` to mesh pick answer `out` when `ask` has `"gltf" true`: the
/// file's glTF JSON, from `file`.
pub fn add_gltf(out: &mut Value, ask: &Value, file: impl FnOnce() -> Result<Value, String>) -> Result<(), String> {
    match ask.get("gltf") {
        None | Some(Value::Bool(false)) => Ok(()),
        Some(Value::Bool(true)) => {
            out["gltf"] = file()?;
            Ok(())
        }
        Some(_) => Err("pick mesh gltf must be true or false".into()),
    }
}

/// A `LoadError` as the message a draw or pick reports.
pub fn load_message(e: LoadError) -> String {
    match e {
        LoadError::Pending(p) => format!("assets/{p} is still loading"),
        LoadError::Bad(e) => e,
    }
}

/// Add `geometry` to mesh pick answer `out` when `ask` wants it: the
/// triangles at rest (`rest`, the mesh as it is drawn without `anim`), or,
/// with `anim`/`time`/`loop`/`morph` as on a draw, posed by `rig`.
/// `retargeted`: the pose a `retarget` comes to (`super::asked_pose`).
pub fn add(out: &mut Value, ask: &Value, rig: Option<&Rig>, retargeted: Option<&[super::BonePose]>, rest: impl FnOnce() -> Result<MeshData, String>) -> Result<(), String> {
    match ask.get("geometry") {
        None | Some(Value::Bool(false)) => return Ok(()),
        Some(Value::Bool(true)) => {}
        Some(_) => return Err("pick mesh geometry must be true or false".into()),
    }
    let (layers, pose) = super::asked_pose(ask, retargeted)?;
    let morph_named = super::mesh_morph(ask)?;
    let morph: Vec<(&str, f32)> = morph_named.iter().map(|(k, w)| (k.as_ref(), *w)).collect();
    let m = if layers.is_none() && morph.is_empty() && pose.is_empty() {
        rest()?
    } else {
        let layers = layers.unwrap_or_default();
        let rig = rig.ok_or_else(|| super::no_rig(&layers, &morph, &pose))?;
        let resolved = super::rig_layers(rig, &layers, super::mesh_looping(ask)?)?;
        let weights = rig.morph_weights(&resolved, &morph)?;
        rig.pose_morphed(&resolved, &weights, &super::rig_pose(rig, &pose)?)
    };
    out["geometry"] = geometry(&m)?;
    Ok(())
}

/// `m` as a `mesh-make` map without its name: `positions`, `indices`,
/// `normals` and `uvs`, flat; `colors` (sRGB r g b a, as draw commands
/// take them) only when a vertex isn't white. Numbers to 6 decimals.
pub fn geometry(m: &MeshData) -> Result<Value, String> {
    if m.verts.len() > MAX_VERTS {
        return Err(format!("pick mesh geometry: the mesh has {} vertices, at most {MAX_VERTS}", m.verts.len()));
    }
    let round = |x: f32| (x as f64 * 1e6).round() / 1e6;
    let flat = |f: &dyn Fn(&crate::mesh::Vertex3) -> Vec<f32>| -> Vec<f64> { m.verts.iter().flat_map(f).map(round).collect() };
    let mut out = json!({
        "positions": flat(&|v| v.pos.to_vec()),
        "indices": m.indices,
        "normals": flat(&|v| v.normal.to_vec()),
        "uvs": flat(&|v| v.uv.to_vec()),
    });
    if m.verts.iter().any(|v| v.color != [1.0; 4]) {
        out["colors"] = json!(flat(&|v| vec![linear_to_srgb(v.color[0]), linear_to_srgb(v.color[1]), linear_to_srgb(v.color[2]), v.color[3]]));
    }
    Ok(out)
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_files(_: &str) -> Result<Option<Vec<u8>>, String> {
        Err("no file".into())
    }

    #[test]
    fn builtin_cube_round_trips_as_mesh_make() {
        let (m, rig) = load_named("cube", &mut no_files).unwrap();
        assert!(rig.is_none());
        let mut out = json!({});
        add(&mut out, &json!({"mesh": "cube", "geometry": true}), None, None, || Ok(m.clone())).unwrap();
        let g = &out["geometry"];
        let n = g["positions"].as_array().unwrap().len();
        assert_eq!(n, m.verts.len() * 3);
        assert_eq!(g["normals"].as_array().unwrap().len(), n);
        assert_eq!(g["uvs"].as_array().unwrap().len(), m.verts.len() * 2);
        assert_eq!(g["indices"].as_array().unwrap().len(), m.indices.len());
        // A mesh-make effect takes it back as it is.
        let mut make = g.clone();
        make["mesh-make"] = json!("copy");
        let verts = crate::load::load::<crate::load::MeshVerts>(&make).unwrap();
        assert_eq!(MeshData::from_verts(&verts).indices.len(), m.indices.len());
    }

    #[test]
    fn geometry_is_asked_for() {
        let mut out = json!({});
        add(&mut out, &json!({"mesh": "cube"}), None, None, || panic!("not loaded")).unwrap();
        assert_eq!(out, json!({}));
        let e = add(&mut out, &json!({"geometry": "yes"}), None, None, || panic!()).unwrap_err();
        assert!(e.contains("true or false"), "{e}");
        // A pose needs a rig.
        let e = add(&mut out, &json!({"geometry": true, "anim": "Walk"}), None, None, || panic!()).unwrap_err();
        assert!(e.contains("no animations"), "{e}");
    }

    #[test]
    fn too_many_vertices_is_an_error() {
        let v = crate::mesh::Vertex3 { pos: [0.0; 3], normal: [0.0, 1.0, 0.0], color: [1.0; 4], uv: [0.0; 2] };
        let m = MeshData { verts: vec![v; MAX_VERTS + 1], indices: Vec::new(), texture: None, parts: Vec::new() };
        assert!(geometry(&m).unwrap_err().contains("at most"));
    }

    #[test]
    fn a_rig_poses_the_answer() {
        let glb = crate::mesh::rig::rigged();
        let mut read = |_: &str| Ok(Some(glb.clone()));
        let (m, rig) = load_named("arm.glb", &mut read).unwrap();
        let rig = rig.unwrap();
        let at = |ask: Value| {
            let mut out = json!({});
            add(&mut out, &ask, Some(&rig), None, || Ok(m.clone())).unwrap();
            out["geometry"]["positions"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect::<Vec<_>>()
        };
        // The "lift" clip moves it up by 2 (a step at 2 s).
        assert_eq!(at(json!({"geometry": true})).len(), 9);
        let rest = at(json!({"geometry": true, "anim": "lift", "time": 0}));
        let lifted = at(json!({"geometry": true, "anim": "lift", "time": 2, "loop": false}));
        assert_eq!(rest.len(), 9);
        for (r, l) in rest.chunks(3).zip(lifted.chunks(3)) {
            assert_eq!((l[0], l[1], l[2]), (r[0], r[1] + 2.0, r[2]));
        }
        let mut out = json!({});
        let e = add(&mut out, &json!({"geometry": true, "anim": "nope"}), Some(&rig), None, || Ok(m.clone())).unwrap_err();
        assert!(e.contains("no clip"), "{e}");
    }

    #[test]
    fn mesh_files_answer_geometry_without_a_gpu() {
        use super::super::Textures;
        let glb = crate::mesh::rig::rigged();
        let mut files = super::super::MeshFiles::new(move |f: &str| if f == "arm.glb" { Ok(Some(glb.clone())) } else { Err("no file".into()) });
        let a = files.mesh_info(&json!({"mesh": "arm", "geometry": true, "anim": "bend", "time": 0.5})).unwrap();
        assert_eq!(a["geometry"]["positions"].as_array().unwrap().len(), 9);
        assert!(a["anims"]["bend"].is_number(), "the rest of the answer stays: {a}");
        let plain = files.mesh_info(&json!({"mesh": "arm"})).unwrap();
        assert!(plain.get("geometry").is_none());
    }

    /// `"gltf" true` adds the file's JSON; built-in and OBJ meshes say
    /// they have none, and a file still loading is pending.
    #[test]
    fn mesh_files_answer_gltf() {
        use super::super::Textures;
        let glb = crate::mesh::rig::rigged();
        let mut files = super::super::MeshFiles::new(move |f: &str| match f {
            "arm.glb" => Ok(Some(glb.clone())),
            "rock.obj" => Ok(Some(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n".to_vec())),
            _ => Err("no file".into()),
        });
        let a = files.mesh_info(&json!({"mesh": "arm", "gltf": true})).unwrap();
        assert_eq!(a["gltf"]["asset"]["version"], "2.0");
        assert!(a["anims"]["bend"].is_number(), "the rest of the answer stays: {a}");
        assert!(files.mesh_info(&json!({"mesh": "arm"})).unwrap().get("gltf").is_none());
        assert!(files.mesh_info(&json!({"mesh": "arm", "gltf": 1})).unwrap_err().contains("true or false"));
        assert!(files.mesh_info(&json!({"mesh": "cube", "gltf": true})).unwrap_err().contains("built-in"));
        assert!(files.mesh_info(&json!({"mesh": "rock", "gltf": true})).unwrap_err().contains("not a glTF file"));
        let e = gltf_named("arm.glb", &mut |_: &str| Ok(None)).err().unwrap();
        assert_eq!(load_message(e), "assets/arm.glb is still loading");
    }

    /// `pose` in a pick: joints and geometry follow it, as on a draw; it
    /// works without `anim`; bad poses and unknown nodes are errors.
    #[test]
    fn picks_follow_a_pose() {
        use super::super::Textures;
        let glb = crate::mesh::rig::rigged();
        let mut files = super::super::MeshFiles::new(move |f: &str| if f == "arm.glb" { Ok(Some(glb.clone())) } else { Err("no file".into()) });
        let joint = |a: &Value| -> Vec<f64> { a["joints"]["node-1"].as_array().unwrap()[12..15].iter().map(|x| x.as_f64().unwrap()).collect() };
        let rest = files.mesh_info(&json!({"mesh": "arm", "joints": ["node-1"]})).unwrap();
        assert_eq!(joint(&rest), [0.0, 1.0, 0.0]);
        let moved = files.mesh_info(&json!({"mesh": "arm", "joints": ["node-1"], "pose": {"node-0": {"pos": [2, 0, 0]}}})).unwrap();
        assert_eq!(joint(&moved), [2.0, 1.0, 0.0]);
        let g = files.mesh_info(&json!({"mesh": "arm", "geometry": true, "pose": {"node-0": {"pos": [2, 0, 0]}}})).unwrap();
        let g0 = files.mesh_info(&json!({"mesh": "arm", "geometry": true})).unwrap();
        let x = |a: &Value| a["geometry"]["positions"][0].as_f64().unwrap();
        assert_eq!(x(&g) - x(&g0), 2.0, "the triangle moves with its joints");
        let e = files.mesh_info(&json!({"mesh": "arm", "joints": ["node-1"], "pose": {"hand": {"turn": 1}}})).unwrap_err();
        assert!(e.contains("pose: no node \"hand\" (nodes: node-0, node-1, node-2)"), "{e}");
        for (bad, says) in [(json!([1]), "map of node name"), (json!({"node-1": 3}), "give {rot turn pos scale}"), (json!({"node-1": {"spin": 1}}), "no key \"spin\""), (json!({"node-1": {"turn": [1, 2]}}), "turn needs a yaw"), (json!({"node-1": {"pos": 1}}), "pos needs [x y z]")] {
            let e = files.mesh_info(&json!({"mesh": "arm", "joints": ["node-1"], "pose": bad})).unwrap_err();
            assert!(e.contains(says), "{e}");
        }
        let cube = files.mesh("cube").unwrap();
        let ask = json!({"pose": {"a": {"turn": 1}}});
        let pose = super::super::mesh_pose(&ask).unwrap();
        assert!(files.posed_mesh(cube, &[], true, &[], &pose, true).unwrap_err().contains("pose: this mesh has no nodes"));
    }

    /// `retarget` in a pick: the joints follow the other file's clip, as on
    /// a draw; errors name what is missing.
    #[test]
    fn picks_follow_a_retarget() {
        use super::super::Textures;
        let glb = crate::mesh::rig::rigged();
        let mut files = super::super::MeshFiles::new(move |f: &str| if f == "arm.glb" || f == "copy.glb" { Ok(Some(glb.clone())) } else { Err("no file".into()) });
        let joint = |a: &Value| -> Vec<f64> { a["joints"]["node-1"].as_array().unwrap()[12..15].iter().map(|x| x.as_f64().unwrap()).collect() };
        let own = files.mesh_info(&json!({"mesh": "arm", "joints": ["node-1"], "anim": "lift", "time": 2, "loop": false})).unwrap();
        let other = files.mesh_info(&json!({"mesh": "copy", "joints": ["node-1"], "anim": "lift", "time": 2, "loop": false, "retarget": {"mesh": "arm"}})).unwrap();
        assert_eq!(joint(&other), joint(&own));
        assert_eq!(joint(&own), [0.0, 3.0, 0.0]);
        let mapped = files.mesh_info(&json!({"mesh": "copy", "joints": ["node-1"], "anim": "lift", "time": 2, "loop": false, "retarget": {"mesh": "arm", "bones": {"node-0": "node-0"}}})).unwrap();
        assert_eq!(joint(&mapped), [0.0, 3.0, 0.0], "the root's move carries its child");
        for (bad, says) in [
            (json!({"mesh": "arm", "bones": {"hand": "node-0"}}), "arm has no node \"hand\""),
            (json!({"mesh": "arm", "bones": {"node-0": "hip"}}), "no node \"hip\""),
            (json!({"mesh": "arm", "rest": "tpose"}), "retarget rest: anim: no clip \"tpose\""),
            (json!({"mesh": "arm", "spin": 1}), "no key \"spin\""),
            (json!({"mesh": "cube"}), "cube has no clips"),
            (json!({"bones": {}}), "mesh retarget wants"),
        ] {
            let e = files.mesh_info(&json!({"mesh": "copy", "joints": ["node-1"], "anim": "lift", "retarget": bad})).unwrap_err();
            assert!(e.contains(says), "{e}");
        }
    }

    #[test]
    fn missing_and_pending_files() {
        let e = load_named("rock", &mut no_files).err().unwrap();
        assert!(load_message(e).contains("no assets/rock.glb or assets/rock.gltf or assets/rock.obj"));
        let e = load_named("rock.glb", &mut |_: &str| Ok(None)).err().unwrap();
        assert_eq!(load_message(e), "assets/rock.glb is still loading");
    }
}
