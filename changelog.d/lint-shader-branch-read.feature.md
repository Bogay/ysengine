**`gay lint` finds image reads that browsers refuse.** The new rule `shader-branch-read` reports
`image`, `sample` or `fwidth` in a branch of a `defshader` that depends on the pixel, also inside a
`defshader-fn` called there: Chrome with WebGPU can refuse such a shader and draw nothing, while the
desktop draws it ([docs/drawing.md](docs/drawing.md#helper-functions-and-loops)).
