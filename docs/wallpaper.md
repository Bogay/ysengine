# A game as the desktop's wallpaper

`gay run --wallpaper` draws a game where the desktop's wallpaper is, below every window. It suits a
scene that moves by itself: a landscape, an aquarium, the town a player built. It works on Linux
desktops that run on Wayland and have a layer for wallpapers: Hyprland, Sway, COSMIC, KDE Plasma and
others, but not GNOME.

```bash
gay run examples/games/meadow --wallpaper
gay run examples/games/meadow --wallpaper --screen DP-1 --fps 20 --scale 0.5
```

The game covers the wallpaper that is there and doesn't change it: stop the command and the old one
shows again. To have it at every start, put the command in the desktop's own list of programs to
start. Each screen takes a command of its own.

## Making a game ready for it

A title, a menu or a line of help looks wrong on a desktop, and nobody can press a key to close it.
The game finds the [start parameter](game-api.md#start-parameters) `wallpaper` and can leave them out:

```yaml
defn init(env)::
  quiet:: some?(get-in(env ["params" "wallpaper"]))
  t: 0

defn update(s in): update-in(s ["t"] \(_ + in.dt))

defn view(s)::
- circle:: vector((160 + (60 * det-cos(s.t))) 90 20)
  color: '#ffd54a'
- text:: if(s.quiet "" "Press Enter")
  x: 120
  y: 160
```

- The parameter is `"1"`. The player can choose another text with `--param wallpaper=night`, for a
  game with more than one scene.
- A game with `resizable: true` gets the screen's shape. Any other keeps its own: it covers the
  screen, and what doesn't fit is cut at the edges, so keep the scene in the middle.

## Telling it something

A wallpaper gets no keys, but a command, a timer or a shortcut of the desktop can send it something:
`gay send <dir> light=night`. The [inbox](plugins/inbox.md) plugin reads it. To show what was saved in
a window meanwhile, the game answers such a message with the [`load`](prelude/save.md#loading-while-the-game-runs)
effect.

## Saving power

- The game draws at most 30 frames a second. `--fps` sets another limit.
- `--scale 0.5` draws half the width and half the height and stretches the picture, which is a
  quarter of the pixels. It costs a 3D game much less, and looks coarser.
- The game stands still, with its last picture on the screen, while nothing of it shows: below a
  fullscreen window, on a screen that is off or behind the lock screen.
- On Hyprland and COSMIC it stands still too while a window is on its workspace, also when parts of
  the wallpaper show around it. Other desktops decide for themselves whether a wallpaper below
  ordinary windows is shown.
- On battery it stands still as well.
- `--always` turns the last two off. Hyprland asks for pictures below a fullscreen window as well, so
  with `--always` the game plays on there.
- A new wallpaper plays for its first three seconds in any case, so that there is a picture to stand
  still on.
- Without its screen (the cable is out) the game waits, and goes on when a screen is back.

## Options

| Option | Default | Meaning |
|---|---|---|
| `--screen NAME` | the desktop chooses | The screen to draw on, such as `DP-1`. A name that isn't there is an error that lists the ones that are. |
| `--fps N` | `30` | The most frames a second, 1 to 1000. The game's ticks keep their own rate. |
| `--scale N` | `1` | The picture's width and height over the screen's, 0.1 to 2. |
| `--mouse` | off | The mouse over the empty desktop goes to the game. The desktop's own clicks there no longer work. |
| `--always` | off | Play on below windows and on battery. |
| `--sound` | off | Play the game's sound and music. |

`--param`, `--seed`, `--sandboxed`, `--record` and the profiling options work as they do in a window.
`--net`, `--relay`, `--remote` and `--replay` don't go with a wallpaper.

## Cost

Halcyard, a 3D game, on a GeForce GTX 1060 at 1920×1080, in a separate Sway desktop without a screen.
The power is the graphics card's alone, and 100% of the processor is one core.

| Wallpaper | Graphics card | Game's processor time |
|---|---|---|
| A still picture | 10.5 W | 0% |
| `--fps 30 --scale 0.5` | 13.3 W | 32% |
| `--fps 30` | 32.8 W | 32% |
| `--fps 60` | 57.5 W | 57% |

## Limits

- It works on Linux with Wayland only. A browser page can't be a wallpaper by itself.
- The game gets no keys and no gamepads, so nothing typed or played elsewhere reaches it. The dev tools
  (F1, F2) can't be opened.
- Only the main window shows: a game's [extra windows](game-api.md#windows) don't open.
- Two commands with the same game share its save slots.
- The engine's own error screen shows on the desktop when the game's YS fails. When the engine itself
  crashes, the command ends and the old wallpaper shows.
