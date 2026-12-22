**Sprites that move along paths without the game moving them**: a `riders` command gives paths and, for
  each sprite on them, when it set off and where it stops; the engine works out where they are at
  `now`. The game's lists change only when something happens to a sprite, so belts, roads and streets
  can carry tens of thousands ([docs/drawing.md](docs/drawing.md#moving-many-sprites-along-paths)).
