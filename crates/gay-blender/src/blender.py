# GAY Engine's Blender helper (crates/gay-blender): run by
#   blender --background --factory-startup --disable-autoexec FILE.blend
#           --python-exit-code 1 --python-expr <this> -- REQUEST
# where REQUEST is JSON: {"op": "inspect"} or {"op": "export", "out":
# ABS.glb, "options": {...}}. It prints one line starting with
# GAY-BLENDER-RESULT and the answer as JSON; anything else Blender prints is
# its log. A failure prints GAY-BLENDER-ERROR and the reason (one line of
# text), and exits 1.
import json
import sys

import bpy

MARK = "GAY-BLENDER-RESULT "
FAIL = "GAY-BLENDER-ERROR "


def request():
    argv = sys.argv
    return json.loads(argv[argv.index("--") + 1]) if "--" in argv else {}


def scene_info():
    objs = sorted(bpy.data.objects, key=lambda o: o.name)
    actions = sorted(bpy.data.actions, key=lambda a: a.name)
    tris = 0
    for o in objs:
        if o.type == "MESH" and o.data is not None:
            tris += sum(max(len(p.vertices) - 2, 0) for p in o.data.polygons)
    scene = bpy.context.scene
    return {
        "blender": bpy.app.version_string,
        "objects": [{"name": o.name, "type": o.type.lower()} for o in objs],
        "meshes": sum(1 for o in objs if o.type == "MESH"),
        "armatures": sum(1 for o in objs if o.type == "ARMATURE"),
        "triangles": tris,
        "actions": [{"name": a.name, "frames": [round(a.frame_range[0], 3), round(a.frame_range[1], 3)]} for a in actions],
        "fps": scene.render.fps / (scene.render.fps_base or 1.0),
        "materials": sorted(m.name for m in bpy.data.materials if m.users > 0),
    }


# What the engine wants from an export: one binary .glb, modifiers applied,
# each action its own animation (the engine plays clips by name), skins,
# no cameras or lights (scenes place those). Only options this Blender's
# exporter has are passed, so older and newer versions both work.
DEFAULTS = {
    "export_format": "GLB",
    "export_apply": True,
    "export_animations": True,
    "export_animation_mode": "ACTIONS",
    "export_skins": True,
    "export_yup": True,
    "export_cameras": False,
    "export_lights": False,
    "export_extras": False,
    "use_selection": False,
    "use_visible": False,
}


def export(req):
    have = set(bpy.ops.export_scene.gltf.get_rna_type().properties.keys())
    opts = dict(DEFAULTS)
    opts.update(req.get("options") or {})
    unknown = sorted(k for k in opts if k not in have)
    kw = {k: v for k, v in opts.items() if k in have}
    # Edit mode would leave the mesh as it was last left in object mode.
    if bpy.context.object is not None and bpy.context.object.mode != "OBJECT":
        bpy.ops.object.mode_set(mode="OBJECT")
    result = bpy.ops.export_scene.gltf(filepath=req["out"], **kw)
    if "FINISHED" not in result:
        raise RuntimeError("the glTF exporter answered " + ", ".join(sorted(result)))
    info = scene_info()
    info["ignored-options"] = [k for k in unknown if k not in DEFAULTS]
    info["animations"] = glb_animations(req["out"])
    return info


def glb_animations(path):
    """The animation names in the .glb just written: the clips a game
    plays, which the exporter may name apart from Blender's actions (it
    joins an armature's and its shape keys' actions of one name)."""
    with open(path, "rb") as f:
        head = f.read(20)
        if len(head) < 20 or head[:4] != b"glTF":
            raise RuntimeError("the exporter did not write a .glb")
        n = int.from_bytes(head[12:16], "little")
        doc = json.loads(f.read(n).decode("utf-8"))
    return [a.get("name", "animation %d" % i) for i, a in enumerate(doc.get("animations", []))]


def main():
    req = request()
    op = req.get("op")
    if op == "inspect":
        answer = scene_info()
    elif op == "export":
        answer = export(req)
    else:
        raise RuntimeError("unknown op %r" % op)
    print(MARK + json.dumps(answer, sort_keys=True), flush=True)


try:
    main()
except Exception as e:  # noqa: BLE001 -- every failure is the answer
    print(FAIL + " ".join(("%s: %s" % (type(e).__name__, e)).split()), flush=True)
    sys.exit(1)
