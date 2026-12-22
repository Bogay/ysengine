# pixel: a pixel art editor widget

A built-in plugin: a small pixel art editor as a [ui](../prelude/ui.md) widget,
for pictures of up to 64 x 64 pixels with up to 16 frames. The
[sketch](../commands.md)'s **Draw** and the [editor](../editor.md#pixel-art)'s
**Pixel art** tool are this widget; a game can use it too (a level editor's tile
painter, a player's avatar). It is plain YS in [`plugins/pixel/`](../../plugins/pixel/).

```yaml
defn config()::
  title: My painter
  requires: [pixel]

defn init(env):
  hash-map: "ui" ui-new() "art" pixel-new(16 16)

defn update(s in):
  ui =: ui-begin(s.ui in)
  ui =: pixel-editor(ui "art" [20 20 600 420] s.art)
  ui =: ui-end(ui)
  =>: merge(s hash-map("ui" ui "art" ui-value(ui "art" s.art)))

defn view(s): ui-view(s.ui)
```

## The picture

A picture (a "doc") is a map kept in the state: `"size"` `[w h]`, a
`"palette"` of up to 16 colours (index 0 is clear), `"frames"` (each a list of
palette indexes, row by row), the `"frame"` shown, the `"ink"`, the `"tool"`
and its undo steps. The default palette is `PIXEL-PALETTE`.

| Function | What it does |
| --- | --- |
| `pixel-new(w h [opts])` | A clear picture, each side 1 to 64; `opts` may give a `"palette"` and `"fps"` (the preview's speed, 8). |
| `pixel-data(doc)` | The picture as a file keeps it: `{"size" "fps" "palette" "frames"}`, each frame a list of rows with one hex digit per pixel. |
| `pixel-from-data(data)` | A picture read back from that (odd digits are clear). |
| `pixel-undo(doc)`, `pixel-redo(doc)`, `pixel-can-undo?(doc)`, `pixel-can-redo?(doc)` | Undo and redo, and whether there is a step to undo or redo. |
| `pixel-fill(doc k)` | The picture with the cells joined to cell `k` filled. |
| `pixel-add-frame(doc)`, `pixel-remove-frame(doc)`, `pixel-go-frame(doc k)` | Add a frame, remove one, and go to frame `k`. |
| `pixel-cells(doc)`, `pixel-w(doc)`, `pixel-h(doc)` | The current frame's cells, and the picture's width and height. |

## The widget

`pixel-editor(ui id r doc [opts])` draws the tools (Pen, Erase, Fill, Pick),
Undo and Redo, the frames (`<` `>` to move, `+` adds a copy of the current
frame after it, `-` removes it), the palette and an animated preview in rect
`r`, and paints with the mouse (a stroke is one undo step). Its value,
`ui-value(ui id doc)`, is the changed picture, and it emits `"change"` when
the picture, frame, ink or tool changed. While the mouse is over it and no
text field has the keys, `p` `e` `f` `i` pick a tool and ctrl+z, ctrl+shift+z
or ctrl+y undo and redo; `{"keys" false}` leaves those keys to the game (the
editor's own undo calls `pixel-undo`).

## Images and files

While the widget is drawn, its frames are canvas images
([canvases](../drawing.md#canvases)): `pixel-frame-image(id k)` is frame `k`
alone and `pixel-sheet(id)` the frames side by side, so a sprite can show them
before anything is saved.

| Function | What it does |
| --- | --- |
| `pixel-save(fx-id path id)` | The fs effect that writes the sheet as a PNG (`fs-write-canvas`). |
| `pixel-files(fx-id dir name id doc)` | Every file of a picture as fs effects with ids `<fx-id>-png`, `-yaml` and `-atlas`: `<dir>/<name>.png`, `<dir>/<name>.pixel.yaml` (`pixel-data`, to open again) and, with more than one frame, `<dir>/<name>.atlas.json` naming the frames `<name>-1`, `<name>-2` ... for a sprite's `region` ([sprite sheets](../drawing.md#sprite-sheets)). |
| `pixel-atlas(doc name)` | That atlas, `{"regions" {"<name>-1" [x y w h] ...}}`: the frames in the PNG. |
| `pixel-pictures(names)` | The pictures among file names, by name. |
| `pixel-clean-name(name)` | The name with only letters, digits, `-` and `_`. |

A game's own `assets/` files are drawn again as soon as it writes them, and
so are a hosted game's when its host writes them (the sketch's `play/assets/`).
