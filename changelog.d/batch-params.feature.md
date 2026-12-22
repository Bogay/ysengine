**Each item of a batch can have its own shader params**: a param declared `param(float each)` (or
  `vec2` to `vec4`) takes a list with a value for every item of a `meshes` or `billboards` command,
  so each blade of grass sways and withers its own way, still in one draw call
  ([docs/drawing.md](docs/drawing.md#a-value-for-each-item-of-a-batch)).
