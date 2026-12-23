# Takes: a player's run as a recording

A game with `take: true` in `config()` keeps every input since it started, and the `take` effect
saves them as a recording at any moment. Use it for bug reports: the player presses a key after
something goes wrong, and you [replay](testing.md#input-recordings-run---record-shot---input) the
whole run up to that key press. `gay run --record` does the same for a run you planned to record.

```yaml
defn config():: {title: Ledge, take: true}

defn init(env):: {saved: null}

defn update(s in):
  answer =: get-in(in ["take" "bug"])
  cond:
    in.pressed.f8: fx(s {"take" "save" "id" "bug" "out" "user://bug.jsonl.gz"})
    answer: assoc(s "saved" (answer.error || answer.out))
    else: s

defn view(s)::
- text:: s.saved || "F8 saves this run"
  x: 8
  y: 8
```

## Replaying a saved take

The file is an ordinary recording, packed with gzip. `gay replay`, `shot`, `movie` and `bench` read
it as they read a `.jsonl`:

```bash
gay replay examples/games/ledge bug.jsonl.gz
```

The replay needs the game's files as the player had them. A recording's header has a hash of the
game's code and data files, its scenes and its packages, and the game's `version`, and the commands
warn when they differ from the folder's.

## What is in the file

Tell the player before you send a take anywhere, because it holds more than key presses:

- every key and all text they typed, a password or token typed into the game too;
- every save slot as it was when the game started;
- what the game read with `fs` and `load`, and every `http` answer.

## Keys

| Key | Meaning |
|---|---|
| `"take" "save"` | save the inputs so far, up to the update that asked |
| `"out"` | where: a path under `user://` that ends in `.jsonl.gz`; a file already there is replaced |
| `"id"` | the answer's key in `input.take` (`"take"` when left out) |

An update may save and `quit` at once: the file is written before the game closes. Otherwise the
next update's `input.take` has the answer under its id: `{"status" "done" "out" path "updates" n
"size" bytes}`, or `{"status" "error" "error" text}`. The answer is part of the input, so a replay
gets the recorded one and saves nothing.

## In the browser

The browser keeps no take: `take: true` does nothing there and the effect gets no answer.

## Cost

Each update's input is kept as JSON and packed in memory. A game with `take: true` hands its input
over as JSON, which `--record` does too, not in the faster form.
In Ledge neither shows: an update took the same 0.7 ms with and without, and 500 updates packed to
4 KB.

## Limits

- A take holds at most 216,000 updates (an hour at 60 a second), 256 MB packed and 512 MB unpacked.
  After that `save` answers an error.
- Changing the game's code, data or scene files while it runs ends the take until the game starts
  again, because a replay starts from the files as they are.
- Online games, games with a relay's lobby, games that host other games, hosted games and games
  linked to an editor with `--remote` keep none.
- After F2 steps back and goes on, the take goes on from that state too.
- A game stopped by an error runs no more updates, so it can't ask for a save.
- Pictures come from the asset files as they are at the replay.
