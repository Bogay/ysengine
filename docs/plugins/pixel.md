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
  hash-map: "ui" ui-new() "art" pixel/new(16 16)

defn update(s in):
  ui =: ui-begin(s.ui in)
  ui =: pixel/editor(ui "art" [20 20 600 420] s.art)
  ui =: ui-end(ui)
  =>: merge(s hash-map("ui" ui "art" ui-value(ui "art" s.art)))

defn view(s): ui-view(s.ui)
```

## The picture

A picture (a "doc") is a map kept in the state: `"size"` `[w h]`, a
`"palette"` of up to 16 colours (index 0 is clear), `"frames"` (each a list of
palette indexes, row by row), the `"frame"` shown, the `"ink"`, the `"tool"`
and its undo steps. The default palette is `pixel/PALETTE`.

`pixel/new(w h)` makes a clear picture, and `pixel/data` and `pixel/from-data` turn one into what a
file keeps and back. The
[API reference](https://gay-engine-website.bogay.workers.dev/doc/pixel/)
lists every function, from the comments in the plugin's source.

## The widget

`pixel/editor(ui id r doc [opts])` draws the tools (Pen, Erase, Fill, Pick),
Undo and Redo, the frames (`<` `>` to move, `+` adds a copy of the current
frame after it, `-` removes it), the palette and an animated preview in rect
`r`, and paints with the mouse (a stroke is one undo step). Its value,
`ui-value(ui id doc)`, is the changed picture, and it emits `"change"` when
the picture, frame, ink or tool changed. While the mouse is over it and no
text field has the keys, `p` `e` `f` `i` pick a tool and ctrl+z, ctrl+shift+z
or ctrl+y undo and redo; `{"keys" false}` leaves those keys to the game (the
editor's own undo calls `pixel/undo`).

## Images and files

While the widget is drawn, its frames are canvas images
([canvases](../drawing.md#canvases)): `pixel/frame-image(id k)` is frame `k`
alone and `pixel/sheet(id)` the frames side by side, so a sprite can show them
before anything is saved.

`pixel/files` returns the fs effects that write a picture's files, and `pixel/save` the one for the
sheet alone ([API reference](https://gay-engine-website.bogay.workers.dev/doc/pixel/)).

A game's own `assets/` files are drawn again as soon as it writes them, and
so are a hosted game's when its host writes them (the sketch's `play/assets/`).
