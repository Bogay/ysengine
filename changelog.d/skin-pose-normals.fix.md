**Cheaper animated characters.** A posed glTF mesh works out its smooth normals only when a
shader that reads `smooth-normal` (an outline) draws it, so a 7,000-vertex character costs about
0.15 ms a pose instead of 0.7 ms; pictures stay the same ([docs/3d.md](docs/3d.md)).
