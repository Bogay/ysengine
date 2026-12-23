**Painting on models.** The Model tool's **Paint** mode paints on a model with a ball brush that
runs round corners, with an eraser and undo a stroke at a time, and saves the paint as
`assets/<name>.paint.png`. The model plugin gives every face its patch of that image
(`model-paint-layout`, `model-paint-mesh`), and `model-make`, `model-bake` and `model-draw` take the
paint mesh along for a model with a `paint` key. `gay edit --cmd` has `model-paint`.
