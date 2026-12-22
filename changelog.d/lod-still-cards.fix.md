**A `lod` card draws under `anim`.** A band's mesh with no clips, nodes or morph targets (a far
card) now draws as it is when the command has `anim`, `morph`, `pose` or `retarget`, instead of
being an error that left its band empty, so an animated character can turn into a card far away
([docs/3d.md](docs/3d.md#simpler-meshes-far-away)).
