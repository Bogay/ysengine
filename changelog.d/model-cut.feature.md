**Cutting and filling in the Model tool.** **Cut** cuts a face in two between two clicks on its
outline, and the faces across those edges get the new points, so the solid stays closed; **Fill**
puts a face on every opening of a solid. `gay edit --cmd` has `model-cut` and `model-fill`. The
model plugin gains `model-split-edge`, `model-cut-face`, `model-open-loops` and `model-fill`, and
`model-check` now reports a face whose outline crosses itself.
