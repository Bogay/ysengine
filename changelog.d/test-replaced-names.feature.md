**The lint reads `tests/` for names that replace the game's.** A test's `clamp =: 3` replaces
`clamp` for the game's code too, and after `ge =: 3` every `>=` in the file is wrong. The new
`test-shadow` warning finds these, and `gay test` names them under a file that fails
([docs/testing.md](docs/testing.md)).
