# synth: sound made from numbers

`synth` is a [native plugin](plugins.md#native-plugins): sound made from numbers, in Rust and
built into the engine. It renders sfxr-style one-shot effects (a coin, a laser, an explosion
from a few parameters), notes for instruments (oscillators, unison, FM, an ADSR envelope, a
resonant filter, glide, vibrato), and mixes and echoes them. Each function gives back samples
from -1 to 1, which [`make-sound`](prelude/sound.md#sounds-from-samples) turns into a sound that
`play-sound` plays like a file, as a one-shot or a voice, on the desktop and in the browser.
`examples/games/sfxlab` uses it: effects on number keys, mutations, and a little tune, with no sound files.
The [sfx plugin](plugins/sfx.md) keeps effects in `data/sfx.yaml` and has an editor for them
(the sketch's Sound, the editor's Sound effects tool).
The code is in [`crates/gay-synth/`](../crates/gay-synth/).

```yaml
ZAP =:: {wave: saw, freq: 1200, slide: -6, sustain: 0.05, decay: 0.15}
BASS =:: {wave: saw, note: A2, secs: 0.3, cutoff: 300, filter-env: 2000}

defn config()::
  requires: [synth]

defn init(env):
  fx: hash-map()
    make-sound("coin" synth-sfx(synth-preset("coin" 3)))
    make-sound("zap" synth-sfx(ZAP))
    make-sound("bass" synth-tone(BASS))

defn update(s in):
  if in.pressed.space:
    fx: s play-sound("coin")
    =>: s
```

Rendering happens when the game calls a function, not in the mixer: make a sound once (in `init`,
or when a player changes it) and play it as often as you like. Changing pitch, volume and pan
while it plays, fades and loops are `play-sound`'s, as for a file ([voices](prelude/sound.md#voices)).
Nothing is kept between calls, and the same parameters give the same samples on every machine and
in the browser (noise comes from a seed). Samples don't belong in the state: keep the parameters
there, and the sound under its name.

| Function | Gives |
| --- | --- |
| `synth-sfx(params)` | the samples of an effect, from the parameters below |
| `synth-preset(kind seed)` | parameters for `synth-sfx` that sound like `kind`: `coin`, `laser`, `explosion`, `powerup`, `hit`, `jump`, `blip`, `kick`, `snare`, `hat` or `random` (also `pickup`, `shoot`, `hurt`, `select`). Each is picked at random within that kind's range from `seed` (0 by default): the same seed gives the same sound, a new one a new sound of that kind. It is a map with every parameter, to keep, show or change |
| `synth-mutate(params amount seed)` | the parameters with each number moved by up to `amount` (0.1 by default, a tenth) of itself, picked from `seed`: a cousin of the sound |
| `synth-tone(opts)` | the samples of a note, held for `"secs"` and then released: see [Playing notes](#playing-notes) |
| `synth-mix(parts opts)` | the samples of parts added up, clipped to -1..1. A part is samples, or a map `{"samples" s "at" seconds "gain" g}`; `"rate"` in `opts` (44100) is what `"at"` counts in |
| `synth-echo(samples opts)` | the samples with echoes: `"delay"` seconds between them (0.25), `"feedback"` how loud each is from the one before (0.4, at most 0.95), `"wet"` how loud they are (0.5), `"tail"` the most seconds added after the sound so the echoes can die away (2), `"rate"` (44100) |
| `synth-freq(note)` | the frequency of a note in Hz: a name such as `"A4"`, `"C#3"` or `"Eb5"`, or a MIDI number (69 is A4, 440 Hz) |

Every function checks its options: an unknown key or a number out of range is an error that
names it. A nil value counts as left out. `"rate"` is the sample rate of what they give, a whole
number from 1000 to 192000, 44100 by default; pass the same to `make-sound`.

## Effects

`synth-sfx` follows [sfxr](https://www.drpetter.se/project_sfxr.html)'s design, with its
parameters in seconds, Hz and octaves instead of 0-to-1 sliders. An effect lasts
`attack + sustain + decay` seconds (at most 10), or less when a falling slide takes the pitch
under `freq-min`.

| Parameter | Default | |
| --- | --- | --- |
| `wave` | `square` | `square`, `saw`, `sine`, `triangle` or `noise` (noise has a pitch too: higher is hissier) |
| `freq` | 440 | the starting pitch, Hz |
| `freq-min` | 0 | stop the sound when a falling slide takes the pitch under this, Hz (0: never) |
| `slide` | 0 | pitch change, octaves a second: -4 falls two octaves in half a second |
| `slide-accel` | 0 | change of `slide`, octaves a second per second |
| `vibrato` | 0 | depth, semitones |
| `vibrato-rate` | 6 | Hz |
| `arp` | 1 | multiply the pitch by this once, `arp-at` seconds in: the jump of a coin |
| `arp-at` | 0.1 | seconds |
| `duty` | 0.5 | a square's pulse width, 0 to 1: thinner is buzzier |
| `duty-slide` | 0 | change of `duty` a second |
| `attack` | 0 | seconds rising to full volume |
| `sustain` | 0.15 | seconds held |
| `decay` | 0.2 | seconds falling to silence |
| `punch` | 0 | extra volume at the start of the sustain, fading over it: 0.5 is half again as loud |
| `lowpass` | off | a resonant low-pass filter's cutoff, Hz |
| `lowpass-slide` | 0 | its change, octaves a second |
| `resonance` | 0 | the low-pass filter's resonance, 0 to 1 |
| `highpass` | off | a high-pass filter's cutoff, Hz |
| `highpass-slide` | 0 | its change, octaves a second |
| `phaser` | 0 | add a copy this many seconds late (at most 0.05): a flanging sound |
| `phaser-slide` | 0 | its change, seconds a second |
| `repeat` | 0 | start the pitch (slide, arp) over every this many seconds (0: never) |
| `volume` | 0.5 | 0 to 1 |
| `seed` | 0 | for the noise |

A game can offer its own sound designer from these: show the parameters `synth-preset` gives,
let the player change them, and call `make-sound` again with the new samples.

## Playing notes

`synth-tone` makes a note for an instrument. The note is held for `secs` and then released, so
it lasts `secs + release` seconds (at most 30).

| Option | Default | |
| --- | --- | --- |
| `wave` | `sine` | `sine`, `square`, `saw`, `triangle` or `noise` |
| `note` or `freq` | 440 Hz | the pitch: a note name (`"A4"`, `"C#3"`, `"Eb5"`) or MIDI number, or Hz |
| `secs` | 0.5 | how long the key is held |
| `attack`, `decay`, `sustain`, `release` | 0.01, 0.1, 0.7, 0.2 | the envelope: seconds rising to full, seconds falling to the `sustain` level (0 to 1), and seconds to silence after `secs` |
| `duty` | 0.5 | a square's pulse width |
| `voices`, `detune` | 1, 0 | unison: up to 16 copies spread evenly over `detune` cents, for a thick sound |
| `fm-ratio`, `fm-depth` | 1, 0 | FM: a sine at `fm-ratio` times the pitch bends the wave's phase by up to `fm-depth` radians (bells at ratio 3.5, electric pianos at 1 with depth 1 to 3) |
| `cutoff`, `resonance` | off, 0 | a resonant low-pass filter, Hz |
| `filter-env` | 0 | Hz added to `cutoff` at the envelope's peak: a filter sweep that follows the note |
| `formant` | none | a sung vowel, `"a"`, `"e"`, `"i"`, `"o"` or `"u"`, or a list of up to 16 that the note moves through evenly from start to end (`["o" "a"]` opens up): see [Vowels](#vowels) |
| `glide-from`, `glide` | none, 0.1 | start at this pitch (a note or Hz) and glide to the note over `glide` seconds |
| `vibrato`, `vibrato-rate` | 0, 5 | semitones, Hz |
| `volume` | 0.5 | 0 to 1 |
| `seed` | 0 | for noise and the unison voices' phases |

### Vowels

`formant` passes the wave through three band-pass filters at the formants of a sung vowel (an
alto's), so a saw or a square sounds like a voice singing it: choir pads, chants and "aah"
hits. A bright wave with plenty of harmonics (`saw`, `square`) works best, and a few detuned
`voices` make a choir of one note. A list of vowels moves through them, so `["o" "a" "o"]`
opens and closes. The formants stay where they are whatever the pitch, as in a real voice.

```yaml
CHOIR =:: {wave: saw, note: A3, secs: 1.5, attack: 0.3, release: 0.8, voices: 5, detune: 18, vibrato: 0.15, formant: [o, a]}

defn init(env):
  # A chord of three choir notes, mixed down to one sound.
  notes =: map(\(synth-tone(assoc(CHOIR "note" _))) ["A3" "C#4" "E4"])
  fx: hash-map()
    make-sound("choir" synth-mix(notes))
```

A sequencer can make one note per instrument and play it at other pitches with `play-sound`'s
`"pitch"` (`2^(semitones/12)`), or make each note it needs: a few hundred milliseconds of
samples take well under a millisecond to render. For a whole loop, render the notes and drums
and add them up with `synth-mix`, then play the result with `"loop" true`, as `examples/games/sfxlab` does:

```yaml
defn tune():
  notes =: for([i range(8)]
    hash-map("at" (i * 0.25)
             "samples" synth-tone(hash-map("wave" "square" "note" get(MELODY i) "secs" 0.2))))
  =>: synth-echo(synth-mix(notes) hash-map("delay" 0.375 "feedback" 0.3))
```
