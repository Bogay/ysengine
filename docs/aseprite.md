# Aseprite sprites

[Aseprite](https://www.aseprite.org) is the pixel-art editor most sprite
artists use. The official editor plugin `aseprite-import`
turns Aseprite's sprite-sheet export into
the files the engine already reads: an atlas of named regions, a clip file per
animation tag, and nine-slice regions. It is one way: Aseprite stays the place
where the sprite is drawn, and each import replaces what the last one wrote.
The game only knows atlases and clips, so it runs everywhere they do (`run`,
`shot`, `test`, bundles, the browser, the editor's Assets tool).

TexturePacker's "JSON (Hash)" and "JSON (Array)" exports have the same shape
and import too (without tags or slices, which TexturePacker doesn't write; its
per-frame pivot points aren't read either).

## Installing the importer

The plugin doesn't come with the engine. The editor offers to install it when a project has an `.aseprite` or `.ase` file
(an export alone is a plain `.json`, which could be anything),
or run this once and open the editor again:

```bash
gay pkg add --editor aseprite-import
```

It lives in [gay-plugins](https://github.com/Bogay/gay-plugins/tree/main/plugins/aseprite-import), and is installed for every
project ([Plugins for a file format](editor.md#plugins-for-a-file-format)).

## The workflow

1. Draw the sprite in Aseprite. Make a **tag** per animation (idle, run,
   attack), with its direction and, for a one-shot, a repeat count. Set each
   frame's duration.
2. Optionally add **slices**: one with a pivot (the feet) gives every frame its
   pivot; one with a 9-patch centre becomes a nine-slice region (a panel, a
   button).
3. Export the sheet into the game folder: the PNG in `assets/`, the JSON
   anywhere in the game (say `aseprite/hero.json`).
4. Import from the editor's **aseprite-import** tool, and turn on **Watch**:
   from then on, exporting again imports again, and the editor (and the game,
   in Play or `gay run`) shows the new frames and clips.
5. Commit the generated atlas and clips with the export, so the game runs
   without the importer (bundles, the browser, CI).

`examples/games/aseprite-demo` does all of this; see [the demo](#the-demo).

## Exporting from Aseprite

**File > Export Sprite Sheet**:

- **Layout**: any sheet type; **Trim** and padding are fine. Leave rotation off
  (Aseprite doesn't rotate; TexturePacker can, and the import refuses that).
- **Output**: **Output File** `assets/hero.png`; **JSON Data** on, `aseprite/hero.json`,
  **Array** (Hash works too), **Tags** and **Slices** on, item filename as it is.

Or from a script, which is what to keep in a build:

```bash
aseprite -b art/hero.aseprite --sheet assets/hero.png --data aseprite/hero.json \
  --format json-array --list-tags --list-slices --sheet-type packed --trim
```

The JSON's `meta.image` names the sheet. Relative to the JSON, it must be a PNG
in the game's `assets/` folder; if it isn't (Aseprite writes whatever path it
was given), the importer looks for `assets/<its file name>` instead. Folders
under `assets/` work: `assets/chars/hero.png` is the sprite `chars/hero`.

## The editor panel

Pick **aseprite-import** (the picture icon) in the editor's toolbar. The panel finds the
sprite-sheet exports (`.json` files with `frames` and `meta`) in the game's
folder and in its folders (one level down), picks the first, and checks it: it
lists what an import would write (`+` new files, `~` changed ones, how many are
unchanged), the sheet and its clips, the generated files that were edited by
hand since the last import, and the warnings. **Refresh** looks for exports
again, and the list at the top picks another one.

- **Import** writes the files, as `aseprite-import` does. A game in Play
  reloads them.
- **Check** runs the dry run again.
- **Watch** imports again each time the JSON or the sheet image is saved, so
  exporting from Aseprite shows the sprite in the editor a moment later.
  Turning it on imports once, so the files start in step. It keeps going while
  another tool is picked; the status bar says what each import wrote, or why it
  failed.

## Commands

From an agent, a script or a terminal (`gay edit <dir> --cmd`, see
[the editor](editor.md#commands-for-agents-and-scripts)):

| Command | Does |
|---|---|
| `{cmd: aseprite-info, file: aseprite/hero.json}` | What the export holds: `format`, `image`, `sheet`, `size`, `frames`, `trimmed`, `tags` (each with its `frames`, `direction`, `repeat`, `clip` and `seconds`), `slices` (each with `nine-slice` and `pivot`), the files an import `writes`, `warnings` and `errors` |
| `{cmd: aseprite-import, file: aseprite/hero.json}` | Write the atlas and the clips. Replies `sheet`, `clips`, `new`, `changed` and `unchanged` files, `written`, `hand-edited` (generated files changed since the last import; they are replaced), `warnings` and `sources` (the JSON and the sheet image) |
| `{cmd: aseprite-import, file: ..., dry-run: true}` | The same reply, writing nothing |

```bash
gay edit examples/games/mygame --cmd '[{cmd: aseprite-import, file: aseprite/hero.json},
  {cmd: aseprite-import, file: aseprite/ui.json}]'
```

An unchanged file is not written again, so a running game only reloads what
changed. `.aseprite-import.yaml` in the game folder keeps a hash of each file
an import wrote, which is how the next one tells a hand edit; commit it too.

## What becomes what

| Aseprite | GAY Engine |
|---|---|
| The sheet (`meta.image`, `assets/hero.png`) | `assets/hero.atlas.json` beside it, the sprite `hero` |
| A frame in a tag | The region `<tag>-<n>`, `n` from 0 within the tag (`run-0`, `run-1`...). A frame in two tags is two regions with the same rect |
| A frame in no tag | The region `frame-<i>`, `i` from 0 in the sheet |
| A tag | `animations/<sheet>-<tag>.yaml` (`hero-run`), a frame clip with `sheet` set |
| Frame durations | `fps` when every frame of the clip lasts the same whole fraction of a second (100 ms is `fps: 10`), else `durations` in seconds |
| Forward / Reverse / Ping-pong / Ping-pong Reverse | The clip's frame order: `run-0 run-1 run-2`, `run-2 run-1 run-0`, `run-0 run-1 run-2 run-1`, `run-2 run-1 run-0 run-1` |
| A tag's repeat count | The order that many times, then the last frame held (`loop: false`): a one-shot such as an attack. As in Aseprite, each pass of a ping-pong is one repeat: 1 plays `run-0 run-1 run-2`, 2 adds the way back (`run-1 run-0`). No count loops |
| A slice with a pivot | Each frame's `pivot`, from the slice key that holds at that frame. The first such slice counts |
| A slice with a 9-patch centre | A region named after the slice with `rect` and `slice: [left top right bottom]` (and its `pivot`), from its first key's frame. If a frame region has that name, it is `<name>-slice` |
| Other slices (hitboxes) | Left out; `aseprite-info` lists them |
| No tags | One clip `animations/<sheet>.yaml` with every frame (none when the sheet has one frame) |

Tag and slice names keep letters, digits, `-` and `_`; anything else becomes
`-` (`Hit Me` is `Hit-Me`), and a second tag with a name gets `-2`. Both are
warnings.

**Trimmed frames.** With Trim, each frame's region is only its drawn pixels, so
frames are different sizes. A pivot slice handles that: each frame's pivot is
the same point of the canvas, and the sprite stays put as it animates, turns
(`rot`) and flips (`flip-x`). Without one, the importer gives trimmed frames
the pivot that keeps the canvas's top-left at `x y`, so they still don't jump,
but `rot` and `flip-x` turn around that corner; add a pivot slice for a
character.

## Playing the animations

```yaml
defn init(env)::
  animations:: env.animations          # hero-idle, hero-run, ...
  anim: {name: hero-idle, t: 0}

defn update(s in):
  name =: if(in.keys.right "hero-run" "hero-idle")
  =>: assoc(s "anim" anim-step(anim-play(s.anim name) in.dt))

defn view(s)::
- sprite: hero
  region:: anim-region(s.animations s.anim)
  x: 100
  y: 90                                 # the feet, with a pivot slice
- sprite: ui
  region: panel                         # a 9-patch slice
  x: 8
  y: 6
  w: 180
  h: 34
```

Scene entities play them by name too: `look: {sprite: hero, anim: hero-run}`
(see [animation](animation.md)). `anim-done?` tells a one-shot that has played.

## Problems

The import stops, writing nothing, when the JSON is not a sprite-sheet export,
when its sheet image is missing from `assets/` or isn't a PNG, when the image's
size isn't the one the JSON says (export the two together), when a frame is
rotated or has no rect, or when a tag names frames the sheet doesn't have. The
reply (or the panel) says which.

Warnings don't stop it: a direction it doesn't know (played forward), names it
changed, more than one pivot slice, a 9-patch slice trimmed away in its frame
(export without Trim, or keep the slice inside the drawn pixels), a slice that
changes over the frames (only its first key counts), and a hash export whose
frame names have no numbers (their order is a guess; use Array).

The `.aseprite` file itself isn't read: the export step is what makes the
JSON, and Aseprite's `-b` batch mode can run it from a build script.

## The demo

`examples/games/aseprite-demo` is a hero with four tags and a UI sheet:

- `aseprite/hero.json`: nine trimmed frames, tags `idle` (ping-pong, 300 and
  200 ms), `run` (100 ms each), `moonwalk` (the same frames as run, reversed)
  and `attack` (repeat 1), and a `feet` slice with a pivot.
- `aseprite/ui.json`: one frame holding a panel and a button, each a slice with
  a 9-patch centre.

The game reads only what the importer wrote: arrows run, shift moonwalks,
space attacks once, and the panel and button stretch around the text. Its
`examples/games/aseprite-demo/tests/demo.ys` plays the clips; the importer's own tests, in gay-plugins, import these
exports and check that the files match the ones here.
The sprites were made for the demo, with their JSON in the shape Aseprite 1.3's export writes.

```bash
gay edit examples/games/aseprite-demo --cmd '{cmd: aseprite-info, file: aseprite/hero.json}'
gay run examples/games/aseprite-demo
```
