**A web export no longer asks the server for mesh files the game doesn't have.** A mesh named without an
ending made the page ask for its `.glb` and `.gltf` before its `.obj`, two requests answered 404 for each OBJ
mesh. The page now looks in the export's list of files first.
