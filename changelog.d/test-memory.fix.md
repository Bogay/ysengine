**`gay test` needs less memory for a game with many meshes.** It kept the meshes that `init` makes
while the game loads beside those of `test-init`, and both counted against `memory-limit`.
