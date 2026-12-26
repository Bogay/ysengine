# Takes: a player's run as a recording or a clip

A game with `run: {take: true}` in `config()` keeps every input since it started. At any moment the `take`
effect saves them as a recording, for a bug report that you
[replay](testing.md#input-recordings-run---record-shot---input) up to the key press, or renders the
last seconds as a video, for a clip to share. Nothing has to be planned: `gay run --record` is for a
run you know beforehand that you want. The [share](plugins/share.md) plugin has the keys, the report
window and the sending to Discord ready.

```yaml
defn config():: {title: Ledge, run: {take: true}}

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
game's code and data files, its scenes and its plugins, and the game's `version`, and the commands
warn when they differ from the folder's.

## The last seconds as a video

```yaml
defn update(s in):
  clip =: get-in(in ["take" "clip"])
  cond:
    in.pressed.f8: fx(s {"take" "movie" "id" "clip" "out" "user://clips/run.mp4" "last" 20})
    clip: assoc(s "clip" clip)
    else: s
```

The engine opens the game a second time in the background and plays the take from its start, then
draws the last seconds. The player's game goes on meanwhile. The clip ends at the update that
asked, so a message about the clip isn't in it. A video needs [ffmpeg](https://ffmpeg.org) on the
player's machine; without it `user://clips/run` becomes a folder of PNG frames and `audio.wav`, and
the answer's `out` says so. A file already there is kept, and the new one is called `run-2.mp4`.

## When the game stops with an error

A game that stops with an error, or an engine that crashes, runs no more updates. With `take: true`
the engine then leaves a report in `user://reports/pending/`, which the game can look for when it
starts next (`fs` `list`) and offer to send: `error.txt`, `log.txt` and `system.yaml` (as
[`engine://`](prelude/fs.md#the-engines-own-files-engine) gives them) and the take as `run.jsonl.gz`,
whose last update is the one that failed. A newer error replaces the report. Only an error in
`update` or `view` while the game runs leaves one, not code that doesn't load. A run whose take
ended (see [Limits](#limits)) leaves its report without `run.jsonl.gz`.

## What is in the file

Tell the player before you send a take anywhere, because it holds more than key presses:

- every key and all text they typed, a password or token typed into the game too;
- every save slot as it was when the game started;
- what the game read with `fs` and `load`, and every `http` answer.

## Keys

| Key | Meaning |
|---|---|
| `"take" "save"` | save the inputs so far, up to the update that asked, to `"out"`, which ends in `.jsonl.gz`; a file already there is replaced |
| `"take" "movie"` | render the last seconds to `"out"`, which ends in `.mp4`, `.webm` or `.gif` (no sound) |
| `"out"` | where: a path under `user://` |
| `"id"` | the answer's key in `input.take` (`"take"` when left out) |
| `"last"` | movie: how many seconds, 1 to 120 (30) |
| `"fps"` | movie: frames a second, 1 to 60 (30) |
| `"scale"` | movie: its size against the game's, 0.1 to 4 (1); 2 draws the game at twice the size |
| `"mute"` | movie: `true` leaves the sound out |

An update may save and `quit` at once: the file is written before the game closes. Otherwise the
next update's `input.take` has the answer to a save under its id: `{"status" "done" "out" path
"updates" n "size" bytes}`, or `{"status" "error" "error" text}`. A movie answers now and whenever
it got further: `{"status" "rendering" "updates" n "updates-of" n "frames" k "of" n "out" path}`,
where `updates` counts what is played again and `frames` what is drawn, then the same with `"status"
"done"`, `"size"` (nil for a folder) and `"exact"`, which is false when the second game did not end in
the player's state and the clip may differ from what they saw.

The answers are part of the input, so a replay gets the recorded ones and does nothing itself.

## In the browser

The browser keeps no take: `take: true` does nothing there and the effect gets no answer.

## Cost

Each update's input is kept as JSON and packed in memory. A game with `take: true` hands its input
over as JSON, which `--record` does too, not in the faster form.
In Ledge neither shows: an update took the same 0.7 ms with and without, and 500 updates packed to
4 KB.

A movie plays the whole run again, so the wait grows with the time played: a small game replays an
hour in seconds, a heavy one in minutes. It takes a second game's memory, one busy thread and part
of the GPU while it renders. A game that already uses more than half its `memory-limit` gets an
error as the answer instead, because both games count towards that limit.

## Limits

- A take holds at most 216,000 updates (an hour at 60 a second), 256 MB packed and 512 MB unpacked.
  After that `save` answers an error.
- Changing the game's code, data or scene files while it runs ends the take until the game starts
  again, because a replay starts from the files as they are.
- Online games, games with a relay's lobby, games that host other games, hosted games and games
  linked to an editor with `--remote` keep none.
- After F2 steps back and goes on, the take goes on from that state too.
- Pictures come from the asset files as they are at the replay. A picture fetched over `http` is a
  plain stand-in in a movie, as in `shot`.
- One movie renders at a time, and closing the game stops it.
- A turn-based game (`tick-rate: 0`) can save its take but makes no movie.
- A [sandboxed game](sharing.md#sandboxed-runs) makes movies only with `--allow capture`, and its
  error reports have no log or system file without it.
