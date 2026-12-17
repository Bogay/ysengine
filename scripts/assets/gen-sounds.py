#!/usr/bin/env python3
"""Synthesize the sample games' sound effects (short mono WAV files).

    python3 scripts/assets/gen-sounds.py      # writes examples/games/{pong,snake,delve}/assets/*.wav

Needs only the standard library. The sounds are simple tones and noise with
an envelope, so they can be regenerated or tweaked here instead of edited.
"""
import math, os, random, struct, wave

RATE = 22050
ROOT = os.path.join(os.path.dirname(__file__), '..', '..', 'examples', 'games')


def tone(freqs, dur, wave_='sine', decay=8.0, vol=0.5, noise=0.0, seed=1):
    """freqs: one frequency, or (start, end) for a slide."""
    f0, f1 = (freqs, freqs) if isinstance(freqs, (int, float)) else freqs
    rnd = random.Random(seed)
    n = int(RATE * dur)
    out, phase = [], 0.0
    for i in range(n):
        t = i / n
        f = f0 + (f1 - f0) * t
        phase += 2 * math.pi * f / RATE
        if wave_ == 'sine':
            v = math.sin(phase)
        elif wave_ == 'square':
            v = 0.6 if math.sin(phase) >= 0 else -0.6
        else:  # triangle
            v = 2 / math.pi * math.asin(math.sin(phase))
        v = v * (1 - noise) + (rnd.random() * 2 - 1) * noise
        attack = min(1.0, i / (RATE * 0.004))
        out.append(v * attack * math.exp(-decay * t) * vol)
    return out


def seq(*parts):
    return [s for p in parts for s in p]


def write(game, name, samples):
    d = os.path.join(ROOT, game, 'assets')
    os.makedirs(d, exist_ok=True)
    with wave.open(os.path.join(d, name + '.wav'), 'wb') as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(b''.join(struct.pack('<h', int(max(-1, min(1, s)) * 32767)) for s in samples))
    print(f'examples/games/{game}/assets/{name}.wav')


write('pong', 'hit', tone(660, 0.08, 'square', decay=6))
write('pong', 'wall', tone(440, 0.06, 'square', decay=8, vol=0.35))
write('pong', 'serve', seq(tone(523, 0.07, 'triangle'), tone(784, 0.1, 'triangle')))
write('pong', 'score', tone((880, 220), 0.35, 'triangle', decay=3))

write('snake', 'eat', tone((600, 1200), 0.09, 'sine', decay=4))
write('snake', 'crash', tone((300, 60), 0.4, 'square', decay=4, noise=0.5))

write('delve', 'hit', tone((220, 110), 0.1, 'square', decay=6, noise=0.4))
write('delve', 'kill', tone((330, 80), 0.25, 'square', decay=4, noise=0.5))
write('delve', 'hurt', tone((180, 90), 0.15, 'square', decay=5, noise=0.6, vol=0.4))
write('delve', 'die', seq(*(tone(f, 0.18, 'triangle', decay=2) for f in (392, 330, 262, 196))))
write('delve', 'coin', seq(tone(988, 0.06, 'square', vol=0.3), tone(1319, 0.18, 'square', decay=5, vol=0.3)))
write('delve', 'potion', tone((300, 900), 0.3, 'sine', decay=3))
write('delve', 'stairs', seq(*(tone(f, 0.09, 'triangle', decay=3) for f in (523, 440, 349, 262))))
write('delve', 'win', seq(*(tone(f, 0.12, 'triangle', decay=2) for f in (523, 659, 784, 1047))))


def pad(chords, beat=2.0):
    """A soft looping pad: each chord swells in and out, so the loop is seamless."""
    out = []
    for ci, chord in enumerate(chords):
        n = int(RATE * beat)
        for i in range(n):
            t = i / RATE
            env = math.sin(math.pi * i / n) ** 2
            v = sum(math.sin(2 * math.pi * f * t) + 0.3 * math.sin(4 * math.pi * f * t) for f in chord)
            out.append(v / len(chord) * env * 0.22)
    return out


# Music is Ogg Vorbis (much smaller than WAV); it needs ffmpeg with libvorbis.
music = 'delve/assets/ambient'
write('delve', 'ambient', pad([(110, 165, 262), (87, 131, 220), (98, 147, 247), (82, 123, 196)]))
wav = os.path.join(ROOT, music + '.wav')
if os.system(f'ffmpeg -loglevel error -y -i "{wav}" -c:a libvorbis -q:a 1 "{wav[:-4]}.ogg"') == 0:
    os.remove(wav)
    print(f'examples/games/{music}.ogg')
