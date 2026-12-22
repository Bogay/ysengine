# Video

Games can play video files: an intro logo, a cutscene, a visual novel scene,
a picture on an in-world TV. A video plays on the game's tick clock, so a
replay, `shot`, `movie` and rollback show the same frames as the run they
came from, and a paused game pauses its videos.

```yaml
defn config()::
  title: Intro
  requires: [video]

defn init(env):
  fx({"scene" "intro"} play-video("intro" "file" "videos/intro.webm"))

defn update(s in):
  cond:
    video-ended?(in "intro"): fx(assoc(s "scene" "menu") stop-video("intro"))
    in.pressed.space: fx(s seek-video("intro" 0))
    else: s

defn view(s):
  vector: video-fit("intro" 640 360)
```

## Files

Videos are **AV1 in WebM**, in the game's `assets/` folder. AV1 is free of
royalties, its files are small, and every browser plays it. To make one from
any video with ffmpeg:

```bash
ffmpeg -i cutscene.mp4 -c:v libsvtav1 -crf 35 -preset 6 -c:a libopus -b:a 96k assets/videos/cutscene.webm
```

The sound goes in the WebM as Opus (mono or stereo), and plays with the
picture. It can also be a file beside the video (`.ogg`, `.wav` or `.mp3` of
the same name), which is played instead of the video's own track:

```bash
ffmpeg -i cutscene.mp4 -c:v libsvtav1 -crf 35 -preset 6 -an assets/videos/cutscene.webm
ffmpeg -i cutscene.mp4 -vn -c:a libvorbis assets/videos/cutscene.ogg
```

A lower `-crf` gives a better picture and a bigger file;
`-g 60` puts a keyframe every 60 frames, which makes seeking faster.

The whole file is read into memory when it starts (up to 1 GB), and each
video decodes on a thread of its own, a few frames ahead.

## Playing

The `video` effect (see [game-api.md](game-api.md)) plays, pauses, seeks and
stops a video under an id; the [video prelude module](prelude/video.md) builds
it:

| Effect | Helper | What it does |
| --- | --- | --- |
| `{"video" "intro" "file" "videos/intro.webm"}` | `play-video("intro" "file" "videos/intro.webm")` | play from the start (`"loop" true` starts over at the end; `"volume"` and `"bus"` for its sound; `"sound" false` leaves the sound file out; `"pause" true` starts paused) |
| `{"video" "intro" "pause" true}` | `pause-video("intro")` | pause; `false` plays on (with no video of that id playing, this starts one, paused) |
| `{"video" "intro" "seek" 4.5}` | `seek-video("intro" 4.5)` | jump to 4.5 s |
| `{"video" "intro" "stop" true}` | `stop-video("intro")` | stop it and forget it, picture and all |

Without `"file"` the file is the id and `.webm` (`assets/intro.webm`).

Each update's input has the state of every video playing, paused or ended:

```json
"videos": {"intro": {"time": 1.5, "length": 12.0, "playing": true, "paused": false,
                     "ended": false, "loop": false, "size": [1920, 1080]}}
```

`time` moves by each update's `dt`, so a turn-based game (tick rate 0) sees
its videos stand still. A video that doesn't loop stops at its end with
`ended` true; seek it, or play it again, to go on.

## Drawing

The id names the video's picture, like an image file's name: `sprite: intro`
draws the frame for its time, and so do a tilemap's `sheet`, a mesh's
`texture`, a `billboard` or a canvas. `video-fit("intro" w h)` draws it as
large as fits in a `w` x `h` box, keeping its shape, over black bars.

A window shows the newest frame ready at the video's time, so a machine that
can't keep up drops frames instead of slowing the game. `shot` and `movie`
wait for the exact frame of each tick.

## Sound

A video's sound, the file beside it or else its own Opus track, plays as
the voice `video:ID` when the video starts, on the audio bus the effect's `"bus"` names (the `sound` bus by
default; see [buses](prelude/sound.md#buses)). A pause stops it, and a
resume, a seek or a loop starts it again at the video's time, with the
sound effect's `"from"`. Rollback and time travel bring back a video's time
and picture, not its sound.

The video's own track (the first sound track, Opus, mono or stereo) is
decoded with [opus-pure](https://github.com/stephenberry/opus-pure)
(BSD-3-Clause, pure Rust), a few packets at a time, and keeps the file's own
clock, so a track that starts late starts late. A desktop build plays it with
`--features video`; the first play reads the whole file again to find its
packets, which takes a moment for a long video. The browser tries the file
beside the video first, then the `.webm`, which it fetches again and decodes
whole with its audio decoder: about 23 MB of memory a minute of stereo, so a
long video plays lighter with an `.ogg` beside it. Older Safari decodes no
Opus in WebM, and plays a video with only its own track silent. A sound file
beside the video can be Ogg, WAV or MP3; seeking in an Ogg Vorbis file lands
within about 25 ms of the time asked for.

A sound effect can also name a WebM file itself, as
`{"sound" "intro.webm"}`, to play only its Opus track.

## Builds

The pictures come from the `video` native plugin (crates/gay-video), which
decodes AV1 with [rav1d](https://github.com/memorysafety/rav1d), the Rust port
of dav1d. It is off by default, as it adds about 3 MB to the engine:

```bash
cargo build --release --features video
```

On x86 rav1d's assembly needs [nasm](https://www.nasm.us/) to build
(`apt install nasm`, `brew install nasm`, `winget install nasm`); without it
decoding would be several times slower. A game names the plugin in
`requires: [video]`, so an engine without it says so before the game
starts. In a build without a plugin that draws, the play state still runs,
with no length and no picture.

## In the browser

The browser plays videos with its own `<video>` element (web/video.js), so
the page's wasm module carries no decoder: the `video` plugin there only
answers `requires: [video]`. The play state is the same code as the
desktop's, on the same tick clock, and each element is kept at its video's
time (a playing one may drift a quarter of a second before it is moved).
Its frames are copied straight into a texture on the GPU and drawn by the
video's id. Every current browser plays AV1 in WebM.

A few things differ from the desktop. The page reads the file itself, so `length` and `size` in
`input.videos` stay nil until the element has read the file's header, a moment after the video
starts (they come in at the start of the next tick), and a video can't end before then. In an online
game each player's browser reads the file in its own time (the desktop at once), so `length`,
`size`, `ended` and a looping video's `time` can change on different ticks for different players:
let the game's own timer, not them, decide anything all players must agree on. The frame on screen
is the element's, so it can be a frame off the desktop's for the same tick, and the element plays
only while the tick clock moves (a turn-based game shows the frame at its time between updates). A
hosted game's videos show in the browser; on the desktop a hosted game's videos play and end but
draw no picture yet. Replays and movies are made on the desktop.
