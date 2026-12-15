# LDtk sample projects

Fixtures for `crates/gay/tests/ldtk.rs` and the `ldtk-import` editor plugin
(docs/ldtk.md). They come from LDtk's sample projects
(https://github.com/deepnight/ldtk, `app/extraFiles/samples/`, MIT licence,
Copyright Sebastien Benard), trimmed: auto-rule definitions, cached pixel data
and editor-only values were dropped, tileset images point at
`../assets/<name>.png`, and the images themselves are left out (the test makes
placeholders of the right size).

- `topdown.ldtk`: Typical_TopDown_example (GridVania, auto-layers with flips,
  stacked and offset tiles, entity references).
- `api.ldtk`: Test_file_for_API_showing_all_features, the "Everything" level
  only (every field type, an 8 px IntGrid).
- `separate.ldtk` and `separate/`: SeparateLevelFiles (levels in `.ldtkl`
  files).
- `worlds.ldtk`: the same levels inline, split into two worlds (Multi-Worlds).
