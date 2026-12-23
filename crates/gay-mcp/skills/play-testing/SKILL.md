---
name: play-testing
description: How to test a GAY Engine game through gay mcp - look, play, try ways from a checkpoint, and turn a bug into a recording that stays as a test. Use it when asked to test, check or find bugs in the game, or to show that a change works.
---

# Play-testing a game

The game stands still between calls, and the same steps always give the same result. So a bug you
find once can be shown again, and a fix can be proved.

## 1. Learn the game

- Read the server's instructions: the game's size, its keys, its own tools and skills. A skill of
  the game that fits the task goes before this one.
- `picture` shows the start. `state` gives the outline of what the game knows. Then ask for the few
  parts you need with `paths`, such as `{"hero": "hero.pos", "hp": "hp"}`.
- Say what should be true before you play: "the hero never goes through a wall", "the score only
  goes up". Those are what you check.

## 2. Play

- Hold keys with `step`: `{"ticks": 30, "keys": ["right"], "paths": {...}}`. Name a key again to
  keep it held, and leave it out for one step to press it anew.
- Prefer the game's own tools (such as `go-to`) to many small steps.
- Decide by `paths` and `state`, not by pictures. Look at a picture when what counts is how it looks.
- Menus and title screens take a key or a click first. When nothing moves, look at a picture.

## 3. Try many ways from one point

1. `checkpoint {"save": "before-jump"}` in front of the interesting place.
2. Do one thing and check what should be true.
3. `checkpoint {"load": "before-jump"}` and do the next.

Try the edges: the corner, the last frame, two keys at once, a key pressed and let go in one update,
nothing at all for ten seconds, the end of the level, dying with the last life, a restart. Play with
another seed (`restart {"seed": 2}`) when the game uses random numbers.

## 4. Keep what you found

1. Load the last checkpoint before the bug, or `restart`, and get to the bug in as few steps as you
   can.
2. `recording {"out": "tests/<what-goes-wrong>.jsonl"}`. `same: true` says that it shows the bug
   again. If it is false, `differs` says why: most often `eval` changed the state. Play it without.
3. Report what you did, what you expected and what happened, with the recording's name and the
   numbers from `state`.

## 5. Check a fix

Change the files while the session is open: the next call loads them and keeps the state. Then load
the checkpoint in front of the bug and do the same again. At the end `restart`, play it once from the
start, and run the game's tests with `gay test <game>`.

Say only what you saw. A thing you did not try goes in the report as not tried.
