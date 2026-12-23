**The model package.** A game describes 3D geometry as solids of flat faces (`requires: [model]`):
boxes, prisms and cylinders, faces with holes and concave outlines, a `double` switch for sheets
seen from both sides and a `smooth` one for round surfaces. The package checks that solids are
closed, makes a mesh for each material (in memory, or baked to `assets/<model>.<material>.obj`),
draws them with images that repeat by world position, gives physics a `mesh` shape and writes a
`.glb` file for other tools ([docs/plugins/model.md](docs/plugins/model.md)).
