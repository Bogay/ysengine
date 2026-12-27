# sound: sound, voice and music effects

Builders for the `sound`, `sound-stop` and `music` effects. The code is in
[`crates/gay-core/prelude/82-sound.ys`](../../crates/gay-core/prelude/82-sound.ys). Return them from
`update` with `fx`, like any other effect:

```yaml
defn update(s in):
  if in.pressed.space:
    fx: s play-sound("jump" "pitch" 1.2) play-music("theme" 0.5)
    =>: s
```

Sounds and music are files in the game's `assets/` folder: `<name>.wav`,
`.ogg` or `.mp3`, tried in that order (or give the extension in the name).

## Functions

| Function | What it does |
| --- | --- |
| `play-sound(name & options)` | The effect that plays a sound once; [its options](#play-sound-options) are key-value pairs. `play-sound("hit" "volume" 0.5 "pan" -0.3)` is `{"sound" "hit" "volume" 0.5 "pan" -0.3}`. |
| `stop-sound([id] [fade])` | The effect that stops a voice, fading out over `fade` seconds; with no id it stops every voice. `stop-sound("car" 0.3)` is `{"sound-stop" "car" "fade" 0.3}`. |
| `play-sound-at(s name pos & options)` | `play-sound` for a world position `[x y]`, heard through the scene camera `s["camera"]`: see [Sounds on screen](#sounds-on-screen). |
| `sound-listener(cam)` | The `listener` effect for a `camera3d` command map (`{"camera3d" [x y z] "target" [x y z]}`): sounds with `"pos"` are heard from the camera. See [Sounds in the world](#sounds-in-the-world). |
| `make-sound(name samples [rate])` | The effect that makes a sound from samples for `play-sound` to play: see [Sounds from samples](#sounds-from-samples). |
| `play-music(name [volume] [fade])` | The effect that loops a track (a sound made with `make-sound`, or a file). There is one music track at a time: a new one replaces the old, crossfading over `fade` seconds when given. |
| `stop-music([fade])` | The effect that stops the music, fading out over `fade` seconds. |
| `set-bus(name & opts)` | The effect that changes an audio bus live (see [Buses](#buses)): `set-bus("world" "lowpass" 600 "fade" 0.4)` is `{"bus" "world" "lowpass" 600 "fade" 0.4}`. |
| `set-volume(& levels)` | The effect that sets the player's volume settings (see below): `set-volume("music" 0.5)` is `{"volume" {"music" 0.5}}`; a map works too. |
| `sound-pan(x width)` | A pan for a screen position: -1 at x = 0, 0 in the middle, 1 at x = width. |
| `sound-falloff(dist range)` | A volume for a distance: 1 at 0, fading to 0 at `range` and beyond. |
| `roll-pitch(state spread)` | `[pitch new-state]` with the pitch in `[1 - spread, 1 + spread)`, using the state's seed like the [rng](rng.md) helpers. |

The same music track again only changes the volume (ramped over `fade`), so it is fine to return
`play-music` from every update (delve does).

### play-sound options

| Key | Default | Meaning |
| --- | --- | --- |
| `"volume"` | 1 | 1 plays it as recorded, 0.5 at half, up to 4. |
| `"pitch"` | 1 | 1 as recorded, 2 an octave up (and twice as fast), 0.5 an octave down. |
| `"pan"` | 0 | -1 is the left speaker only, 0 the middle, 1 the right. |
| `"id"`, `"loop"`, `"fade"` | | Make it a voice: see [Voices](#voices). |
| `"at"` | 0 | Starts it that many seconds after its tick's time: see [Timing a sound within its tick](#timing-a-sound-within-its-tick). |

Give a list of names to play one of them: `play-sound(["step1" "step2" "step3"])`. `fx` picks one
with the state's `seed`, as `roll` does (a state without a seed gets one, starting at 0), so a
replay plays the same steps.

### Sounds on screen

`play-sound-at(s name pos & options)` gives a sound its pan from where `pos` lands on screen
(`sound-pan`) and its volume from the distance to the camera's centre (`sound-falloff`), silent at
`"range"`, by default the screen's width in world pixels (see [camera](camera.md)). Other options
are `play-sound`'s, and its `"volume"` scales the falloff. Without a camera it is `play-sound`.
Send it again each update for a voice that moves (an `"id"`, see [Voices](#voices)), and its pan
and volume follow.

A little pitch variety keeps repeated sounds from getting tiresome:

```yaml
defn on-hit(s enemy):
  p s =: roll-pitch(s 0.08)
  fx: s play-sound("hit" "pitch" p "pan" sound-pan(enemy.x 800) "volume" sound-falloff(abs(enemy.x - s.x) 600))
```

## Voices

A plain `sound` plays once and nothing can change or stop it. Give it an
`"id"` and it is a voice, which the game can steer while it plays:

- The same id again, with the same sound, changes its `volume`, `pitch` and
  `pan` live (a volume change is ramped over `"fade"` seconds, else over 10 ms
  so it doesn't click). It does not restart, so a game may return it from every
  update, following a car's speed with the pitch, say.
- The same id with another sound stops the old one and starts the new one
  (with `"at"`, the old one stops when the new one starts).
- `"loop" true` loops it until it is stopped. A loop without an id uses its
  name as its id, so `play-sound("rain" "loop" true)` and `stop-sound("rain")`
  pair up.
- `"fade"` on the first effect fades the voice in from silence.
- `"from"` starts a sound (a voice or a one-shot) that many seconds into its
  file; a loop then goes round to its start. It counts when a voice starts:
  a voice already playing under that id, with that sound, is only steered,
  so stop it first to start it somewhere else. A video's sound starts again
  this way after a pause or a seek ([video](video.md)).
- `stop-sound(id fade at)` (the `sound-stop` effect) stops it, fading out.
- A voice that has ended (it was not looping) is forgotten, so its id plays
  it again.
- A restart (`init` runs again) stops every voice. Hot reloads keep them. The
  music is not a voice and plays on.

```yaml
defn update(s in):
  speed =: abs(s.car.vx)
  hum =: play-sound("engine" "id" "car" "loop" true "pitch" (0.8 + (speed / 400)) "volume" 0.6)
  cond:
    in.pressed.escape: fx(s stop-sound("car" 0.5))
    else: fx(s hum)
```

Voices follow the volume settings below at once, like the music.

## Sounds in the world

Give a sound `"pos"`, a point in the world (`[x y z]`, or `[x y]` for z 0), and the
engine places it for the **listener**: it plays at full volume within `"near"` (1 unit)
of the listener, then at `near / distance` (twice as far, half as loud), and fades to
silence over the last fifth of `"range"` (50); a one-shot out of range doesn't play. It
is panned by the side it is on: hard right when it is straight to the listener's right,
centred when it is ahead, behind, above or below. Its own `"volume"` and `"pan"` still
apply on top.

The listener is set by a `listener` effect, `{"listener" [x y z] "target" [x y z] "up"
[x y z]}`, with `target` and `up` as on `camera3d`. Until a game sends one it stands at
the origin facing -z with +y up, so in a 2D game +x is to the right. A 3D game usually
sends its camera each update:

```yaml
defn update(s in):
  cam =: camera(s)                      # {"camera3d" [...] "target" [...]}
  fx: s sound-listener(cam) play-sound("fire" "id" "fire" "loop" true "pos" s.fire)
```

A voice with `"pos"` (an `"id"` or a loop) follows the listener as it moves, ramping
over 50 ms so a change every tick doesn't click, and sending the voice again with a new
`"pos"` moves the sound (give it `"fade" 0.05` for the same smoothness). There is no
Doppler shift, and walls don't muffle anything. For a 2D game seen through the scene
camera, `play-sound-at` above works out pan and volume from the screen instead.

## Volume settings

The `volume` effect holds the levels an options menu changes, each from 0 to 1
and 1 at start:

- `"master"` scales everything,
- `"music"` the music,
- `"sound"` every sound,
- and a game's own bus from `buses:` (below) by its name, such as `"voice"`.

Each level is its [bus](#buses)'s: a sound plays at its own `volume`, then
through its bus at that bus's level (and the levels of the buses above it), so
the sound and master levels scale every sound and the music and master levels
the music. A change applies at once to everything playing, one-shots too. A
level left out keeps its value, so `set-volume("music" 0)` mutes only the music.

The levels are the player's settings, so save them like any setting (see
[save](save.md)) and set them again from `init`, which may return the effect:

```yaml
SETTINGS =:: {"master": 1, "music": 1, "sound": 1}

defn init(env):
  settings =: load-save(env SETTINGS "settings")
  fx: hash-map("settings" settings "score" 0) set-volume(settings)

defn update(s in):
  st =: s.settings
  st2 =: if(in.pressed.m assoc(st "music" if((st.music > 0) 0 1)) st)
  if st2 == st:
    then: s
    else: fx(assoc(s "settings" st2) set-volume(st2) save-effect(st2 "settings"))
```

`examples/games/delve` does this with M (music on or off) and V (volume); a settings
page can use `ui-slider` from the [ui](ui.md) module instead. Muted runs, `shot`
and `replay` print `[volume] master 1 music 0 sound 1` when the levels change.

## Buses

A bus is a path sound takes to the speakers, with its own volume and effects. There are
always three: `master`, and `music` and `sound` under it; the music plays on `music` and
every sound on `sound`. A game adds its own in `config()`:

```yaml
defn config()::
  buses:
    voice: {parent: sound}                     # lines of dialogue
    world: {parent: sound, effects: {lowpass: 20000}}
    cave: {parent: sound, effects: {delay: {time: 0.3, feedback: 0.4, mix: 0.3}, reverb: 0.8}}
    fights: {parent: sound, effects: {compressor: -20}}
    music: {duck: {by: voice, to: 0.35, attack: 0.1, release: 0.8}}
```

- `parent`: the bus it plays into (`master` when left out); the built-in ones keep theirs.
- `volume`: the bus's own level (1), times the player's level for it from `set-volume`.
- `effects`, run in this order whatever order they are written in:
  - `highpass` and `lowpass`: a cutoff in Hz, or `{freq: 800, q: 2}` for a resonant one (`q`
    0.707 by default: no bump at the cutoff);
  - `compressor`: turns loud moments down so many sounds at once don't swamp the rest, a
    threshold in dB, or `{threshold: -24, knee: 30, ratio: 12, attack: 0.003, release: 0.25}`
    (above `threshold` the level rises 1 dB for every `ratio` dB, bending over `knee` dB;
    `attack` and `release` are how fast it turns down and back up, in seconds; under 1 ms
    counts as 1 ms). As Web Audio's compressor does, it then turns the bus up by 0.6 of what it takes
    off a sound at full level (in dB), so quiet sounds come out louder;
  - `delay`: an echo, seconds, or `{time: 0.3, feedback: 0.4, mix: 0.3}` (`feedback` up to 0.95
    feeds the echo round again; `mix` 0 is dry, 1 only the echo; `time` from 0.003 to 2 s);
  - `reverb`: a room's sound, its size from 0 (small) to 1 (a hall), or
    `{room: 0.5, damp: 0.5, mix: 0.25}` (`damp` 0 bright to 1 dull; `mix` as the echo's). It
    rings for up to 5 s. Set a room and leave it: in the browser each new `room` or `damp`
    builds a new reverb (its tail starts again), so ramp `mix` rather than the room.
- `duck`: the bus gets quieter, to `to` of its level over `attack` seconds, while anything
  plays on the bus `by` names (or on one under it), and comes back over `release` once nothing
  does. `duck: voice` is `{by: voice, to: 0.35, attack: 0.1, release: 0.6}`. A bus can't
  duck by a bus it plays through, or by one that plays through it.
- `meter`: true puts a level meter on the bus: see [How loud a bus is](#how-loud-a-bus-is).
- `sends`: other buses it also plays into, each at an amount from 0 to 4: see
  [Sharing a reverb](#sharing-a-reverb).

A `sound` or `music` effect picks its bus with `"bus"`: `play-sound("line-07" "bus" "voice")`,
`{"music" "theme" "bus" "score"}`. A voice sent again with another bus starts again there. A
bus that isn't there is noted once and the sound plays on its default.

`set-bus` (the `bus` effect) changes a bus while the game runs, ramping over `"fade"`
seconds: its `"volume"`, its `"sends"`, and its effects by name, `nil` taking one out:

```yaml
# Under water: muffle the world in half a second, and clear it again on the way out.
fx: s if(s.under set-bus("world" "lowpass" 500 "fade" 0.5) set-bus("world" "lowpass" nil "fade" 0.5))
```

An effect the bus didn't have starts from where it does nothing (a lowpass wide open, an
echo at `mix` 0) and ramps to the new setting, and one taken out ramps back there. `"at"` times
the change within its tick as a sound's does. Returning the same settings again every update
changes nothing. A hot reload that changes `buses:` sets them again from it (the player's levels
stay, `set-bus` changes go); a bus moved to another parent, and the buses under it, start empty
there: what played on them stops, and its voices end (an id plays again).

The game's `volume` for a bus and the player's level are two gains, and a change names only what
it changes, so a `set-bus` timed with `"at"` and a level change before it both hold.

The effects are the same maths on the desktop and in the browser (Web Audio's biquad,
compressor, delay and convolver nodes; the compressor's curve is Chromium's, and the reverb is
one piece of code, played in the browser as its impulse): a bus sounds the same in both. The
differences are small: in the browser a bus with a compressor is 6 ms later (it looks ahead),
its attack and release follow the level a little differently, and a reverb whose room changes
fades to a new, empty room over `"fade"`, where the desktop's room changes size and keeps
ringing. Muted runs, `shot` and `replay`
print `[bus] world lowpass=500 fade=0.5` for a change and `[sound] line-07 bus=voice` for a
sound on a bus other than its default.

### Sharing a reverb

A bus with `sends` plays into its parent as always, and also into each bus it names, at that
send's amount. Many buses then share one reverb or echo, each with its own part in it, where an
effect on every bus would run as many reverbs:

```yaml
defn config()::
  buses:
    room: {parent: sound, effects: {reverb: {room: 0.7, mix: 1}}}   # only the reverb: the dry sound is on the tracks
    drums: {parent: sound, sends: {room: 0.1}}
    keys: {parent: sound, sends: {room: 0.4}}
```

- A send is taken at the end of the bus, after its effects, volume, level and ducking, so a bus
  turned down takes its part in the reverb down with it.
- `set-bus("keys" "sends" {"room" 0.6} "fade" 0.1)` ramps the sends it names and leaves the others;
  0 or `nil` turns one off. A send that config didn't have starts from 0.
- A bus can't send to itself, or to one that plays into it through parents and other sends: the
  sound would go round in a loop. Such a send is noted and left out. A send turned off with
  `set-bus` still counts here until config is read again, since it may be fading.
- What plays on a bus doesn't count as playing on the ones it sends to, for `duck`.

### How loud a bus is

A bus with `meter: true` tells the game how loud it comes out, for a mixer's meters, a needle, or a
picture that moves with the music:

```yaml
defn config()::
  buses:
    drums: {parent: sound, meter: true}
    master: {meter: true}

defn update(s in):
  level =: get-in(in ["audio" "levels" "drums" "peak"] 0)
  # Up at once, down slowly, as a meter does.
  assoc: s "drums" max(level ((s.drums || 0) * 0.92))
```

`in.audio.levels` holds `{"peak" 0.71 "rms" 0.32}` for each metered bus, and `in.audio` is absent
without one. Both are taken at the end of the bus, after its effects, volume, level and ducking,
over the left and right channels and the time since the update before: `peak` is the highest sample,
`rms` the average loudness (a sine wave at `peak` 1 has an `rms` of 0.707). A quiet bus reads 0, and
a `master` over 1 is louder than the speakers take, so it clips.

- The levels are recorded in the input like a key press, so replays see the same
  values. Online games leave them out, as they do `in.music`.
- With no audio (`--mute`, `replay`, `shot`, no output device) every level is 0. `gay movie` mixes
  the sound, so there they are what the film sounds like.
- A device takes sound in lots that may be longer than an update. An update with no new sound since
  the one before gets the same levels again.
- In the browser a meter holds the last 85 ms (at 48 kHz), so after a longer gap between two updates it reads only
  the end of it.

### Saving what a bus plays

`fs-write-sound("bounce" "user://song.wav" 16)` records 16 seconds of `master`, or of the bus named
after the seconds, as a WAV file, on the desktop and in the browser: see
[Recording a bus](fs.md#recording-a-bus).

## Where the music is

`in.music` is `{"name" "waltz" "pos" 3.42 "playing" true}` while a track is set (`play-music`), and
absent otherwise. `pos` is seconds into the track, after its loop, so a game can time things to the
beat (the seconds to the next beat of a `bpm` track are `60/bpm - mod(pos, 60/bpm)`).

`playing` is false while the track has not started: the browser waits for the first click or key
press, and a file may still be loading. The field is recorded in the input like a key press, so
replays and rollback see the same values (online games leave it out; see below). With no audio
(`--mute`, `replay`, `shot`, no output device, or a build without the `audio` feature) `pos` counts
the updates' `dt` since the music was set and does not wrap at the loop (the track is not read; a
made sound's length is known, so there it wraps, see [Sounds from samples](#sounds-from-samples)).
On the desktop with a device `pos` is read from the track as the audio thread plays it, which is
slightly ahead of what comes out of the speakers (the device's buffer). The web build uses the
AudioContext's clock. A track that crossfades in reports its own `pos`, from 0 at the start of the
fade. Online games leave it out of the shared input, so there `in.music` is absent: each machine
hears its own music.

## Sounds from samples

`make-sound(name samples [rate])` is `{"sound-make" name "rate" rate "samples" samples}`: it makes a
sound from a list of samples from -1 to 1 (louder ones are clipped), `rate` a second (44100 by
default, 1000 to 192000). After it, `play-sound(name)` plays that sound, as a one-shot or a voice
with its pitch, pan, volume, fade and loop, instead of a file of that name. A game can render its
instruments in `init` instead of shipping files:

```yaml
defn init(env):
  # 0.1 s of A (440 Hz): 2π × 440 / 44100 radians a sample.
  fx: hash-map("n" 0) make-sound("beep" mapv(\(clojure::math/sin(_ * 0.0626)) range(4410)))
```

`"channels" 2` in the effect makes a stereo sound from interleaved samples (left, right, left, ...).
A sound holds up to 8,388,608 samples (about three minutes of mono at 44.1 kHz). Making a sound
again replaces it for later plays; voices already playing it keep the old samples. Make a sound
once, when it changes, rather than every update: each `sound-make` copies all its samples. A bad one
(no samples, a sample that is not a number, an odd number of samples for stereo) is reported once
and changes nothing. The [synth plugin](../synth.md) (`requires: [synth]`) renders effects and notes
for it from a few numbers: `make-sound("coin" synth-sfx(synth-preset("coin" 3)))`. Muted runs,
`shot` and `replay` print `[sound-make] beep (4410 samples at 44100 Hz)` the first time a name is
made.

### A made sound as music

`play-music(name)` plays a sound made with `make-sound` of that name, in place of a file (as for
`play-sound`), looped, with volume, fade, crossfade and stop as for a file. Its length is known from
the samples, so `in.music.pos` is exact from the first tick and wraps at the loop, with or without
an audio device. Render the song once, in `init` (which honours `sound-make` but not `music`), and
start it from `update`; returning the same track every update only keeps its volume:

```yaml
defn init(env):
  # 2 s of A (440 Hz) at 22050 Hz; a real song would mix notes into the list.
  fx: hash-map("t" 0) make-sound("song" mapv(\(clojure::math/sin(_ * 0.1253)) range(44100)) 22050)

defn update(s in):
  fx: s play-music("song" 0.6)
```

A track keeps the samples it started with: making `"song"` again does not change the music playing,
and the new samples are used the next time the music starts (after `stop-music`, or another track).

## Timing a sound within its tick

A sound starts when the engine carries out its tick's effects, so on its own it is timed to the
tick: at 60 ticks a second up to 16.7 ms late, and the ticks of one frame start theirs together.
`"at"` (seconds, 0 to 10) times a one-shot, or a new voice, within its tick: `{"sound" "kick" "at"
0.0042}` starts 4.2 ms after the time the tick stands for (its nominal time, ticks times `dt` since
the game started), whenever the frame happened to run it. A sequencer works out each step's exact
time and passes what is left after its tick:

```yaml
defn update(s in):
  t =: in.tick * in.dt
  if (s.next < (t + in.dt)):
    fx: assoc(s "next" (s.next + STEP)) play-sound("hat" "at" (s.next - t))
    =>: s
```

Sounds with `"at"` play a fixed 50 ms late, so a tick that runs a little late, or in a burst with
others, still sounds on time (sounds without it start at once, as before). A tick that runs later
than that (a stall, a slow frame) plays what is already due at once and leaves the rest on time, so
once the game has caught up its sounds are back in step with its own clock. Only if ticks stay late
for a quarter of a second (the game loop dropped time) or the game pauses or restarts is the next
one placed 50 ms from then, and the steps after it keep their spacing from there. A turn-based game
(`tick-rate` 0) has no nominal time, so there `"at"` counts from the effect.

`"at"` times what changes a playing voice the same way, so a note can end, glide or swell on the clock it
started on:

- a steer (the same id again) with `"at"` changes the volume, pitch and pan then, and its `"fade"` ramp
  starts then;
- `stop-sound(id fade at)` (`{"sound-stop" id "fade" f "at" t}`) begins its fade then;
- another sound under the id with `"at"` stops the old one when the new one starts, so a release is not cut
  short a step early.

```yaml
# The note playing under "lead" ends with a 40 ms release right on the next step.
fx: s stop-sound("lead" 0.04 (s.next - t))
```

Without `"at"` they act at once, as do `volume` changes, which go ahead of a steer still to come.
With 60 ticks a second and steps 125 ms apart, the desktop measured steps exactly 125 ms apart with
`"at"`, against 114 and 142 ms without.

## Where sound plays

| | Sound |
|---|---|
| `gay run` | the default audio device, through rodio |
| `run --mute`, `replay`, `shot` | silent; each effect prints `[sound] name` or `[music] name`; a voice prints `[sound] name id=car loop` when it starts and `[sound-stop] car` when stopped |
| no audio device, or built with `--no-default-features` | the same as muted, with one note at start |
| browser | WebAudio, after the first click or key press on the page; `:mute` in the REPL toggles it |

Sound is output only, so it never changes what `update` sees, and record and
replay stay deterministic. A game catching up after rejoining an online game
skips the one-shot sounds of the ticks it replays, but its voices still start,
change and stop, so a loop that should be playing is. A missing or broken file is reported once per name.
