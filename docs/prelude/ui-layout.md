# ui-layout: panes, panels, tabs and scroll views

Layout for the [ui](ui.md) widgets: helpers that cut a rect into rows and
columns, split panes with draggable dividers, panels with title bars, tabs,
scroll views, zoomed canvases (transforms) and a status bar. They use the same
`ui` map as the widgets, with `ui-begin` / `ui-end` around them, and are as
pure: the scene editor is built from them, and so can a game's inventory or
options screen. The Layout page of `examples/games/widgets` uses all of them but
transforms.
The code is in
[`crates/gay-core/prelude/79-ui-layout.ys`](../../crates/gay-core/prelude/79-ui-layout.ys).

```yaml
defn update(s in):
  ui =: ui-begin(s.ui in)
  rows =: ui-rows([0 0 640 400] [30 "*" 24])         # tabs, panes, status bar
  ui =: ui-tabs(ui "tabs" rows.0 ["Scene" "Assets"] s.tab)
  ui =: ui-split(ui "side" rows.1 s.side)             # sidebar | main
  panes =: ui-panes(ui "side")
  ui =: ui-panel(ui "tree" panes.0 "Hierarchy")
  ui =: ui-scroll-begin(ui "list" ui-body(ui "tree") s.scroll {"content" 900})
  ui =: ui-button(ui "e0" [4 0 160 24] "Entity 0")    # content coordinates
  ui =: ui-scroll-end(ui)
  ui =: ui-status-bar(ui "status" rows.2 ["Ready"])
  ui =: ui-end(ui)
  s =: merge(s {"ui" ui "tab" ui-value(ui "tabs" s.tab) "side" ui-value(ui "side" s.side)
                "scroll" ui-value(ui "list" s.scroll)})
  apply: fx s ui-effects(ui)                          # the resize cursor
```

Like the widgets, each layout piece gets its value from your state and reports
the new one (`ui-value`, `ui-changed?`); you store it.

## Cutting rects

These are plain functions of rects `[x y w h]`; they don't need the ui.

| Call | Returns |
|---|---|
| `ui-rows(r sizes gap?)` | rects from top to bottom, one per size |
| `ui-cols(r sizes gap?)` | rects from left to right |
| `ui-grid(r cols rows gap?)` | cells row by row; `cols` and `rows` are counts or size lists |
| `ui-cut(r side n gap?)` | `[piece rest]`: `n` px cut off `"top"`, `"bottom"`, `"left"` or `"right"` |
| `ui-inset(r pad)` | `r` shrunk by `pad`: a number, `[x y]` or `[left top right bottom]` |
| `ui-center(r w h)` | a `w` x `h` rect centred in `r` |

A size is px (`24`), a percent of the space (`"25%"`), or a share of what is
left over (`"*"` is one share, `"2*"` two). `nil` is one share. `gap` is the
px between pieces (a number, or `{"gap" n}`). Sizes that don't fit leave the
shares at 0; nothing is ever negative. When sizes depend on what is inside, such as a text
that wraps, or have a least and a greatest, use `ui-layout` ([ui-measure](ui-measure.md)).

```yaml
ui-rows([0 0 640 400] [30 "*" 20])     # [[0 0 640 30] [0 30 640 350] [0 380 640 20]]
ui-cols([0 0 120 10] ["25%" "*" "2*"]) # [[0 0 30 10] [30 0 30 10] [60 0 60 10]]
```

## Split panes

`ui-split(ui id r value opts?)` splits `r` into two panes with a divider the
mouse drags. `value` is the first pane's size in px, or the second's with
`"from" "end"`, so a sidebar on the right keeps its width when the window
grows. Dragging emits `"change"` with the new size. Read the two pane rects of
this frame with `ui-panes(ui id)` (or compute them with the pure
`ui-split-rects(r value opts?)`), then lay out each pane.

| opt | default | |
|---|---|---|
| `"axis"` | `"x"` | `"x"`: side by side, the divider moves along x. `"y"`: stacked |
| `"from"` | `"start"` | `"end"`: `value` is the second pane's size |
| `"bar"` | 6 | divider thickness |
| `"min"` / `"min-end"` | 32 / `"min"` | smallest first / second pane |
| `"disabled"` | | a fixed divider |
| `"color"` | | the divider's colour |

Splits nest: split a pane again for a dock under the main view. Over a
divider (or while dragging it) the ui asks for an `ew-resize` / `ns-resize`
cursor with `ui-cursor` (see [Cursors and effects](#cursors-and-effects)).
Dividers aren't in the keyboard focus order.

## Panels

`ui-panel(ui id r title opts?)` draws a title bar along the top of `r` over a
body. Read the body's rect with `ui-body(ui id)` and draw the contents after
the panel, so they are on top of it.

| Key | Default | Meaning |
| --- | --- | --- |
| `"open"` | true | A closed panel is only its title bar, and its body has height 0. |
| `"collapsible"` | false | The title bar shows a triangle; clicking it, or confirm, left or right while it has the focus, opens or closes the panel and emits `"change"` with the new open value. Store it and pass it back as `"open"`. |
| `"closable"` | false | An x button at the right that emits `"close"`. |
| `"bar"` | the text height plus 12 | The title bar's height. |
| `"color"` | | The body's colour. |
| `"font"`, `"size"` | | The title's font and size. |

## Tabs

`ui-tabs(ui id r labels value opts?)` draws a row of tabs in `r`; `value` is
the selected index. Clicking a tab, or left / right while the strip has the
focus, selects it and emits `"change"` with the index. Draw the selected
page's contents under the strip yourself.

| Key | Default | Meaning |
| --- | --- | --- |
| `"width"` | each fits its label | Every tab's width. |
| `"pad"` | 12 | Space on each side of a label when tabs fit their labels. |
| `"closable"` | false | An x on each tab that emits `"close"` with that tab's index (and doesn't select it). |

## Scroll views

```yaml
ui =: ui-scroll-begin(ui "list" r s.scroll {"content" [400 1200]})
ui =: ui-button(ui "a" [0 0 100 24] "A")       # [0 0] is the content's top left
...
ui =: ui-scroll-end(ui)
```

Everything between `ui-scroll-begin(ui id r value opts?)` and `ui-scroll-end(ui)`
is laid out in **content coordinates**, and the mouse is mapped the same way,
so widgets inside work unchanged. `value` is the scroll offset `[x y]`; the
view emits `"change"` with the new one.

- `"content"`: the size `[w h]` of what you draw inside, or a height alone
  (then the content is as wide as the view). It decides how far the view
  scrolls; `r`'s size when left out.
- The wheel over the view scrolls it (shift-wheel or a sideways wheel scrolls
  across). The view takes the wheel only when it can scroll that way, so a
  slider inside doesn't also move.
- Scroll bars appear along the right and bottom when the content is bigger
  than `r` (`"bar"`, 10 px wide). Drag the thumb, or press the track to jump
  there.
- The content's draw commands become one `group` moved by the offset with
  `clip` set to the view, so nothing outside the view draws. Clipping lands
  with the engine's `group` `clip` support; until then the content draws
  past the view's edges.
- The mouse doesn't reach the content outside the view, except while
  something inside is being dragged, or over a popup (`ui-overlay` /
  `ui-block`) opened from inside. Popups opened inside scroll with the content
  but aren't clipped.
- `ui-body(ui id)` is the visible part `[x y w h]` in content coordinates
  (after `ui-scroll-begin`), to skip drawing rows that can't be seen.
- `ui-scroll-into(ui id rect)` is the offset that brings a content rect into
  view, moving as little as possible: set it as the new offset to follow a
  selection or the keyboard focus.
- `"color"` draws a background; `"step"` is the px per wheel line (32).

Scroll views nest; each `ui-scroll-begin` needs its `ui-scroll-end`.

## Transforms: widgets on a zoomed canvas

```yaml
ui =: ui-transform-begin(ui "canvas" {"x" s.pan.0 "y" s.pan.1 "scale" s.zoom "clip" [0 40 640 360]})
ui =: ui-number(ui "gain" [n.x (n.y + 24) 80 24] n.gain)   # canvas coordinates
ui =: ui-dropdown(ui "wave" [n.x (n.y + 52) 80 24] waves n.wave)
ui =: ui-transform-end(ui)
```

For a node editor, a map with labels, or anything else the player pans and
zooms: between `ui-transform-begin(ui id t)` and `ui-transform-end(ui)`,
widgets are laid out in **canvas coordinates**, which show on screen at
`[x y] + canvas * scale`. `t` is `{"x" "y" "scale" "clip"}` (`[0 0]` and 1 by
default). Pair it with [camera-pan-zoom](camera.md) or your own pan and zoom.

- The widgets' draw commands become one `group` with that `x`, `y` and
  `scale`, so they draw (and their text grows) with the zoom.
- The mouse is mapped back the same way, so hit rects, drags, wheel targets, a
  text field's cursor and selection, and the IME's place all follow the zoom.
  A number field dragged at zoom 2 moves half as fast in canvas units, as it
  does on screen.
- `"clip"` (a screen rect) clips the group and keeps a new press outside it
  from reaching the canvas (a drag that started inside keeps the mouse).
- Popups opened inside (a dropdown's list, a colour picker, a menu: anything
  that calls `ui-block`) are drawn at **screen size**, starting where their
  canvas top left lands (under the scaled field), so they stay readable at any
  zoom, and the mouse over them is mapped unscaled. Other overlay drawing
  (tooltips) follows the transform while no popup is open inside it; with one
  open, the overlay is drawn at the popup's offset.
- `id` names the transform's memory (where its popups were last frame).
  Transforms nest, and nest with scroll views either way round.

## Status bar

`ui-status-bar(ui id r items opts?)` draws a strip with `items` (strings, or one
string) from the left, the first in the text colour and the rest dim, and
`opts` `"right"` strings against the right edge. `"gap"` (24) is the space
between items; `"color"`, `"font"`, `"size"` as for the widgets.

## Cursors and effects

Dividers ask for a resize cursor with `ui-cursor` from [ui](ui.md); `ui-end` turns
a change of cursor into a `{"cursor" name}` effect in `ui-effects(ui)`. Return
them from `update` with `fx`, as in the example at the top. (The engine's
cursor effect is part of the tools input work; until it lands, the effect is
logged as unknown and does nothing.)

## Theme

The pieces use the [ui](ui.md) theme: title bars and the selected tab in `bg`,
hovered parts in `hover`, bodies, the tab strip and the status bar in `panel`,
dividers in `divider`, the dragged divider, scroll thumb and selected tab's
underline in `accent`. `panel` and `divider` aren't in `ui-theme`; they fall back
to `press` and `bg`, and you can set them with
`ui-new({"theme" {"panel" "#181b26" "divider" "#2a2f45"}})`.
