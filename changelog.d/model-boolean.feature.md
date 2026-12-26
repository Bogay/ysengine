**Models: solids cut with solids.** `model-boolean(model solid other op)` in the model plugin makes two
solids of a model one, takes one away from the other or keeps what both have, wherever they go through
each other: a door down to the floor, a slit that leaves two walls, a round window. The scene editor's
command is `{cmd: model-boolean, solid: 0, with: 1, op: subtract}`
([docs/plugins/model.md](docs/plugins/model.md#cutting-solids-with-solids)).
