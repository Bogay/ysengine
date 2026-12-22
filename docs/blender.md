# Blender models

[Blender](https://www.blender.org) is where most 3D models are made. The
engine draws glTF (`.glb`), so a model needs exporting before a game can use
it. The editor's `blender-import` plugin (`editor/plugins/blender-import/`)
does that for you: keep the `.blend` in the game's folder, and the editor runs
Blender in the background to export it to `assets/<name>.glb`, again each time
you save it in Blender. It is one way, like the [Aseprite import](aseprite.md):
Blender stays the place where the model is made, and each export replaces the
last one. The game only knows the `.glb`, so it runs everywhere meshes do
(`run`, `shot`, `test`, bundles, the browser).

## The workflow

1. Model in Blender. Each **action** becomes an animation the game plays by
   name (`anim: Walk`); an armature's skin and objects parented to bones come
   along.
2. Save the `.blend` in the game's folder, outside `assets/` (say
   `blender/robot.blend`), so bundles don't ship it.
3. In the editor, pick **blender-import** (the cube icon after the built-in tools) in the toolbar.
   It finds the `.blend` files and Blender, and checks the first: what it holds and where it will
   export.
4. **Import**, and turn on **Watch**: from then on, saving in Blender exports
   again, and the editor's view (and the game in Play) draws the new model.
5. Use it in a scene or a view: `mesh: robot`, with `anim:` and `time:` for
   its animations ([Animated meshes](3d.md#animated-meshes)).
6. Commit the `.glb` with the `.blend`, so the game runs without Blender
   (bundles, the browser, CI, other people's machines).

## Where it exports

| `.blend` | `.glb` | `mesh:` |
| --- | --- | --- |
| `robot.blend`, `blender/robot.blend` | `assets/robot.glb` | `robot` |
| `blender/chars/hero.blend` | `assets/chars/hero.glb` | `chars/hero` |
| `assets/models/crate.blend` | `assets/models/crate.glb` (beside it) | `models/crate` |

The panel looks in the game's folder and two levels of folders below it
(hidden ones left out). Blender's backup files (`.blend1`) are not listed.

## What the export does

Blender runs with `--background --factory-startup --disable-autoexec`: no
window, none of your add-ons or preferences (so every machine exports the
same), and a `.blend`'s own scripts never run. It exports with Blender's own
glTF exporter, with:

- one binary `.glb`, Y up (as the engine's 3D is);
- modifiers applied (`export_apply`);
- each action its own animation (`export_animation_mode: ACTIONS`), and skins;
- no cameras or lights (scenes place those).

An action of an armature and one of its mesh's shape keys with the same name
become one animation; the reply's `animations` are the names in the `.glb`,
which is what `anim:` takes. Morph targets (shape keys) are exported, but the
engine draws the base shape.

Agents can pass other options of the exporter with the command's `options`
(`{export_apply: false}`, `{export_materials: NONE}`): its own names,
`export_*` or `use_*`. One this Blender's exporter doesn't have is left out,
with a warning.

The export goes to a hidden file beside the `.glb`
(`assets/.robot.glb.export.glb`) and the editor moves it into place, so the
game never reads half a file. An export may take up to 5 minutes before it is
stopped.

## Characters that came from a glTF file

A skinned character that was made elsewhere, imported into Blender as glTF
and exported again, can come out sunk under the floor or lying down, at rest
and in every clip. The engine draws it where the file says: three.js puts the
re-exported file in the same place.

It comes from Blender's glTF importer. With **Guess Original Bind Pose** on
(its default), the importer makes the skin's bind pose (the pose the mesh was skinned
in) the armature's rest pose, and when that is not the rest pose of the
original file, the export moves the root bone. Three.js's RobotExpressive, for
one, ends up 2.4 units down.

Turn that option off when you import the glTF (File > Import > glTF 2.0; it
is in the dialog's options, under Bones & Skin in newer Blenders), then save
the `.blend`. From a script:
`bpy.ops.import_scene.gltf(filepath=..., guess_original_bind_pose=False)`.
Characters made in Blender aren't affected.

## Finding Blender

Blender 4.0 or newer. The editor looks for it in this order:

1. `$BLENDER`, the program's path (on macOS
   `/Applications/Blender.app/Contents/MacOS/Blender`);
2. `blender` on `PATH`;
3. where the installers put it: `/Applications/Blender.app` (and in your home
   folder) on macOS, `C:\Program Files\Blender Foundation\Blender *\` on
   Windows (the newest), the snap and Flatpak exports on Linux.

Without one, the panel says so and how to get it; Check and Import fail with
the same message, and nothing else in the editor changes. Set `BLENDER` or
`PATH` before starting the editor.

A Linux distribution's own Blender package (`apt install blender`) uses the
system's Python, which may lack `numpy`; its glTF exporter then fails with
"No module named 'numpy'". Install `python3-numpy`, or use the build from
blender.org, which brings its own.

The browser's editor can't run Blender: its panel says the export needs the
desktop editor.

## Commands

The editor's `--cmd` mode has the same steps for agents and scripts:

| Command | Does |
| --- | --- |
| `{cmd: blender-find}` | the Blender it would run: `path`, `version` |
| `{cmd: blender-info, file: blender/robot.blend}` | what it holds: `objects` (name, type), `meshes`, `armatures`, `triangles`, `actions`, `materials`; `out`, the `.glb` it exports to, and whether that is there (`exists`); `mesh`, the name a scene uses; `warnings` |
| `{cmd: blender-import, file: ..., dry-run: true}` | the same, as what an import would write (`new` or `changed`) |
| `{cmd: blender-import, file: ..., out: assets/x.glb, options: {...}}` | export it: also `animations` (the clips in the `.glb`), `bytes`, `seconds`, `written` |

Each command may say `blender: /path/to/blender` to use that program.

```bash
gay edit examples/games/mygame --cmd '{cmd: blender-import, file: blender/robot.blend}'
```

Warnings say what the engine won't show: no mesh objects; an armature with no
actions (it exports in its rest pose); curves, text and metaballs, which the
exporter leaves out (convert them to meshes in Blender, Object > Convert >
Mesh).

## How it works

The export runs in the `blender` native plugin's **source**
(`crates/gay-blender`, [Sources](plugins.md#sources)): the editor asks it with
a `source` effect, the plugin runs Blender on a thread of its own with a small
Python script (`crates/gay-blender/src/blender.py`), and the answer comes in a
later input, so the editor never waits for Blender. The plugin works only
inside the folder being edited: paths are relative, without `..`, and may not
lead out through a symlink. A game can require `blender` too, but only the
editor needs it.

`cargo test -p gay-blender` with `GAY_BLENDER_TESTS=1` runs a real Blender
(make a model, inspect it, export it); the editor's side is
`editor/tests/blender-import.ys` (`gay test editor blender-import`).
