# video: playing videos

Builders for the `video` effect, readers of `input.videos`, and a helper that
draws a video. Videos need the video plugin (`requires: [video]`); see
[video.md](../video.md) for the files, the clock and the builds.
The code is in [`crates/gay-core/prelude/83-video.ys`](../../crates/gay-core/prelude/83-video.ys).

```yaml
defn update(s in):
  cond:
    in.pressed.enter: fx(s play-video("intro"))
    video-ended?(in "intro"): fx(s stop-video("intro"))
    else: s

defn view(s):
  vector: video-fit("intro" 640 360)
```

## Effects

| Function | What it does |
| --- | --- |
| `play-video(id & options)` | The effect that plays `assets/<id>.webm` from its start under `id`, with [the options below](#play-video-options). `play-video("tv" "file" "videos/news.webm" "loop" true)` is `{"video" "tv" "file" "videos/news.webm" "loop" true}`. |
| `pause-video(id [paused])` | The effect that pauses a video; `pause-video(id false)` plays it on. |
| `seek-video(id secs)` | The effect that jumps to `secs` into it. |
| `stop-video(id)` | The effect that stops it and forgets it, picture and all. |

### play-video options

| Key | Default | Meaning |
| --- | --- | --- |
| `"file"` | `<id>.webm` | The file under `assets/`, such as `"videos/intro.webm"`. |
| `"loop"` | false | True starts over at the end. |
| `"volume"` | 1 | The volume of the video's sound, the file beside it or its own Opus track (1 as recorded, up to 4). |
| `"bus"` | | The audio bus that sound plays on (see [buses](sound.md#buses)). |
| `"sound"` | true | False leaves the sound out. |
| `"pause"` | false | True starts it paused. |

## Reading the input

| Function | What it does |
| --- | --- |
| `video-state(in id)` | The video's `{"time" "length" "playing" "paused" "ended" "loop" "size"}`, or nil when none of that id is playing. `length` and `size` are nil until the plugin has read the file (or in a build without one). |
| `video-time(in id)` | The seconds into it, 0 when none of that id is playing. |
| `video-ended?(in id)` | True once a video that doesn't loop reached its end. |

## Drawing

| Function | What it does |
| --- | --- |
| `video-fit(id w h & options)` | The video drawn as large as fits in a `w` x `h` box, keeping its shape and centred, over black bars: a `group` of a `rect` and a `sprite` with `fit`. Options: `"x"` and `"y"`, the box's top left (0 0), and `"bars"`, the bars' colour (nil for none). |

Any other drawing of an image works too: `sprite: intro` with your own size,
a mesh's `texture: intro` for a screen in a 3D room.
