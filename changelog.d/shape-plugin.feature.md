**New built-in plugin `shape`: meshes from outlines, paths and solids.** `shape/lathe` turns a line
round an axis, `shape/sweep` moves an outline along a path, `shape/loft` stretches a skin over rings
and `shape/extrude` pulls up an outline with holes and bevelled edges. `shape/blend` melts balls, rods
and boxes together (roots into a trunk, stones into a boulder). `shape/move` and `shape/join` put the
parts together. The results are maps for `mesh-make`, quick enough to make anew while a game runs
([docs/shape.md](docs/shape.md), `examples/games/potter`).
