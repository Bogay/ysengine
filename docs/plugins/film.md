# film: trailers from a recorded run

An optional plugin, not part of the prelude: it films a game again from a run you played once,
with other cameras, slow motion, moving type and sounds. Use it for a trailer, a short clip or a
title sequence. A film is a small game folder of its own that [hosts](../prelude/host.md) the game
it films, so the game's code does not change. It is plain YS in
[`plugins/film/`](../../plugins/film/).

## Using it

Play the game and record it, from the folder that holds both games. This one is
[`examples/games/rampart`](../../examples/games/rampart): press space after a second to hurl a
boulder at the fort, and close the window five seconds later.

```bash
cd examples/games
mkdir -p rampart-film/data
gay run rampart --record rampart-film/run.jsonl
```

The film is two small files beside the recording:

```yaml
# rampart-film/main.ys
defn config()::
  title: Rampart film
  width: 640
  height: 360
  tick-rate: 60
  engine: "0.7"
  requires: [film]

defn init(env): film-init(env "trailer")

defn update(s in): film-update(s in)

defn view(s): film-view(s)
```

```yaml
# rampart-film/data/trailer.yaml
game: ../rampart      # from the film's folder
run: run.jsonl        # in the film's folder
shots:
- name: hit
  for: 3                         # seconds of film
  run: {from: 1.5, speed: 0.25}  # seconds of the run, a quarter as fast
  hud: false
  tracks:
  - {path: eye, keys: [{t: 0, v: [-3, 2, 17]}, {t: 3, v: [1, 2.5, 15], ease: out-sine}]}
  - {path: aim, keys: [{t: 0, v: [4, 4, 5]}]}
- name: title
  for: 3
  look: {sky: {top: '#3b2a86', horizon: '#ff9a62', bottom: '#28325e'}}
  hud: false
  tracks:
  - {path: eye, keys: [{t: 0, v: [18, 3, 22]}, {t: 3, v: [22, 6, 20]}]}
  - {path: aim, keys: [{t: 0, v: [0, 6, 0]}]}
  text:
  - {text: '[pop]RAMPART[/pop]', x: 320, y: 40, size: 6, align: center, from: 0.3}
```

`gay run rampart-film` previews it, from the same folder: a game can only host one inside the
folder the command runs from.

A recording holds the keys that were pressed, so a game whose rules changed since may play it
differently. The engine prints a warning; record the run again then.

## Previewing

When a film opens it plays the run once, faster than real time, and keeps the game's state every
two seconds. After that it goes to any moment at once. A mistake in the sheet shows as text in
place of the film.

| Key | What it does |
| --- | --- |
| `space` | Pauses and plays. At the end it plays from the start. |
| `left`, `right` | One frame back or on. |
| `up`, `down` | The start of the shot, or the next shot. |
| `home`, `end` | The first or the last frame. |
| mouse | Drag along the bar at the bottom, which has a block for each shot. It hides two seconds after the last key or move. |

Saving the sheet shows the new one at the same moment. The run is played again only when a shot
needs more of it, or follows something new. A pause or a jump stops the sounds.

## Rendering

```bash
gay movie rampart-film --from 0.1 --to 6.1 --scale 3 --out rampart.mp4
```

The film starts a tenth of a second in, because it learns about the run first, so `--from` is 0.1
and `--to` is the film's length and 0.1. `--scale 3` draws a 640 x 360 film at 1920 x 1080. The
bar never shows in a movie.

## Shots

Shots run one after another. Each is `for` some seconds, so making one longer moves the rest along.

| Key | Default | Meaning |
| --- | --- | --- |
| `name` | | Shown on the preview's bar and in problems. |
| `for` | | Its length in seconds. |
| `run` | goes on from the shot before | `{from speed}`: where in the run it starts, in seconds, and how fast the run goes (1). |
| `tracks` | | What moves, as [timeline](../prelude/timeline.md) tracks over the shot's own time: see below. |
| `follow` | | `{path axes}`: `eye` and `aim` count from that place in the game's state (`[hero, pos]`), times `axes` (`[1, 1, 1]`). A state that keeps the numbers apart takes a list of paths: `[[hero, x], [hero, y]]`. |
| `look` | the game's own | `sky` and `fog` as a [`camera3d`](../3d.md) command takes them, and `sun`, a whole `light3d` command. A name takes that one of the sheet's `looks` (`looks: {dusk: {sky: ...}}`, beside `shots`). |
| `hud` | true | `false` leaves out the game's 2D overlay. |
| `text` | | Lines of type: see [Type](#type). |
| `sounds` | | `[{t sound ...}]`: a sound from the film's own `assets/` at `t` seconds, with the options of [`play-sound`](../prelude/sound.md) (`volume`, `pitch`, `pan`, `bus`). `sounds` beside `shots` counts from the film's start: its music. |
| `own` | | Anything you like, for what your `view` draws in this shot: `film-now` gives it back. |

| Track | Value |
| --- | --- |
| `eye`, `aim` | `[x y z]`: where the camera is and what it looks at. Without `eye` the game's own camera shows. |
| `fov` | Degrees from top to bottom (60). |
| `roll` | Radians the camera leans to the right. |
| `shake` | How far a hand-held shake moves the camera, in world units (or pixels in 2D). |
| `x`, `y`, `zoom` | For a 2D game: pixels to pan over its picture, and how much larger. |
| `clock` | Which moment of the run shows, in seconds, in place of `run`: a run that slows down halfway through a shot. |
| any other name | Yours: `film-value` reads it. |

## Type

A line of `text` is [rich text](../prelude/rich.md): its keys are `text`, `from` and `until` (seconds
of the shot, all of it by default) and the options of `rich-text` (`x`, `y`, `w`, `size`, `font`,
`color`, `align`, `outline: [2, black]`, `shadow: [4, 5, black]`).
These tags bring its letters in one after another:

| Tag | What it does |
| --- | --- |
| `[pop]` | Each letter grows from nothing, a little past its size. |
| `[rise far=16]` | Each fades in while it comes up from `far` pixels below. |
| `[drop far=60]` | Each falls into place from `far` pixels above, and bounces. |
| `[spin turns=0.5]` | Each grows while it turns. |

Each takes `from` (when the first letter starts, 0), `gap` (how much later the next one does, 0.05),
`dur` (how long one takes, 0.4), `by=word` (whole words) and `ease` (a [curve](../prelude/ease.md)).

## Drawing more

A film is an ordinary game, so it can draw over the picture, or put its own things in the game's 3D
scene:

```yaml
defn view(s):
  bar =: 40 * film-value(s "bars" 0)
  =>: concat(
    film-view(s [{"mesh" "cube" "pos" [6 12 38]}])
    vector(
      hash-map("rect" vector(0 0 640 bar) "color" "#000000")
      hash-map("rect" vector(0 (360 - bar) 640 bar) "color" "#000000")))
```

## Functions

| Function | What it does |
| --- | --- |
| `film-init(env name)` | The state of a film of `data/<name>.yaml`, with the effects that open its game. It keeps everything in `s.film`. |
| `film-update(s in)` | One update of the film: its keys, the game's steps and the sounds. |
| `film-view(s with=nil)` | The film's picture, as a list of commands. `with` is a list of your own commands for the game's 3D scene. |
| `film-value(s path default=nil)` | The value of a track of the shot that shows. |
| `film-now(s)` | `{"name" of the shot "t" seconds into it "at" seconds into the film "length" of the film "own" the shot's own key "place" where what it follows is}`, or nil while the run is played once. |
| `film-check(sheet)` | What is wrong with a sheet, as a list of lines. |
| `film-tags` | The tags above, for your own `rich-text`: `{"tags" film-tags}`. |

## In the browser

A hosted game plays recordings on the desktop only, so a film doesn't run in the browser.

## Cost

Playing the run once takes about 3 seconds for a minute of Skerrywind, a small 3D game. A jump then
plays at most 2 seconds of the run, and a frame costs what the game's own picture costs.

## Limits

- Shots cut. A film draws its own wipes and fades over the picture.
- The game's own sounds are not in the film: slow motion would stretch them.
- The game must play in real time (not `tick-rate: 0`) and replay the same from its recording.
- In the preview the picture may trail the camera by a frame. `gay movie` waits for the game.
- A 2D game's own camera is part of its drawing, so `x`, `y` and `zoom` only move over its picture.

## Tests

`scripts/test-packages.sh film` runs `plugins/film/tests/`.
