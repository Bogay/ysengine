---
name: check-levels
description: Check that Delve's levels can be finished - walk each one to its stairs, look for unreachable loot and unfair starts. Use it after a change to the levels, the monsters or the level generator.
---

# Checking Delve's levels

A level is good when its stairs can be reached with some health left. Levels 1 to 3 are drawn by
hand; 4 to 6 come from the seed, so check those with at least three seeds.

For each seed (`restart {"seed": 1}`, then 2 and 3):

1. `state {"paths": {"map": "map", "items": "items", "enemies": "enemies"}}` shows the level. Find
   the `>` in the map: row by row from the top, columns from the left, both from 0.
2. `checkpoint {"save": "level-1"}`, then `go-to {"cell": [column, row]}` for each item and at last
   the stairs. It comes back early when a monster is beside you: press the arrow key towards it for
   one tick (`step {"keys": ["left"]}`), then an empty `step`, until it is gone.
3. "there is no way" is a bug: save a `recording` in `tests/` and note seed, level and cell.
4. When you die, load the checkpoint and take another way. Only a level that kills you three times
   in a row counts as too hard.

Report a table with the seed, the level, the turns it took, the health left and what was wrong.
To check a late level alone, `eval {"code": "load-level(S 4)", "set": true}` goes to level 5; a
recording made after that does not play back the same.
