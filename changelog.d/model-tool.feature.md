**The Model tool.** The scene editor has a modelling tool (the pyramid icon) for the model
package's files: it shows a model in a 3D view of its own, picks faces and points, pushes and pulls
a face along its normal, deletes and flips faces, makes them single or double sided, and saves
`models/<name>.yaml` with its meshes baked to `assets/`. `gay edit --cmd` has `model-get`,
`model-new`, `model-set`, `model-select`, `model-move`, `model-face` and `model-save`, and its
`undo` and `redo` now take back a tool's own edits as ctrl+z does. The model package gains
`model-pick-face`, `model-pick-point`, `model-move-points`, `model-remove-face`, `model-flip-face`,
`model-set-face` and `model-data-problem`. This is the first step: drawing new shapes and materials come next.
