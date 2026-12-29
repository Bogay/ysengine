**The sun and the fog in post shaders.** A post over 3D can ask `sunlit-at(p)`, whether the sun
reaches a point in the air, and `fog-at(p)`, how much fog covers it, and read `sun-dir`,
`sun-color` and `sun-range` (how far the shadow maps reach). Light shafts and mist need them; they
work in mesh shaders too ([docs/drawing.md](docs/drawing.md#the-sun-and-the-fog-in-post-shaders)).
