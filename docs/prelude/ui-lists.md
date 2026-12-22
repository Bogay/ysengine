# ui-lists: lists, popups, drag and drop and undo

Collections, popups and editing helpers for the [ui](ui.md) module: lists with
multi-select, trees, thumbnail grids, context menus, modal dialogs, tooltips,
toasts, drag and drop between widgets, an undo history and keyboard shortcut
tables. Everything works like the widgets in `78-ui.ys`: immediate mode, pure,
the `ui` map carries the state, and every widget is
`(ui id rect value opts) -> ui`. `examples/games/outliner` uses all of it.
The code is in
[`crates/gay-core/prelude/79-ui-lists.ys`](../../crates/gay-core/prelude/79-ui-lists.ys).

## Lists, trees and grids

| Call | Items | Value | Events |
|---|---|---|---|
| `ui-list(ui id r items sel opts?)` | strings, or `{"id" "label"}` | selected ids | `"change"`, `"activate"`, `"context"`, `"drop"` |
| `ui-tree(ui id r nodes sel opts?)` | `{"id" "label" "children" [...]}` | selected ids | the same, plus `"toggle"` |
| `ui-thumbs(ui id r items sel opts?)` | `{"id" "label"}` with `"image"`, `"color"` or `"draw"` | selected ids | the same as a list |

The value of all three is the **selection**, a vector of item ids, which you
keep in your state like any other value:

```yaml
ui =: ui-list(ui "files" [20 40 200 300] s.files s.picked {"multi" true})
s =: assoc(s "picked" ui-value(ui "files" s.picked))
```

- **Mouse.** A click selects one item. With `"multi" true`, ctrl-click (or
  cmd-click) adds or removes one and shift-click selects the range from the
  last clicked item. A double click emits `"activate"` with the item's id. A
  right click selects the item (unless it is already selected) and emits
  `"context"` with its id, so you can open a context menu for it. The wheel
  scrolls.
- **Keys** (while it has the focus). Up / down move the cursor and select the
  item under it; shift extends the selection, ctrl moves the cursor alone, home
  and end jump to the ends. Enter (confirm) emits `"activate"` for the cursor's
  item, and ctrl+a selects all. The view scrolls to keep the cursor in sight.
  Lists keep up / down for themselves, so tab leaves them.
- **Tree.** Nodes start open (`"closed" true` starts them closed). Click a
  node's arrow, or press right / left, to open or close it; right on an open
  node steps into its first child and left on a closed node or a leaf goes to
  its parent. Each opening or closing emits `"toggle"` with `{"id" "open"}`.
  `ui-tree-open?(ui id node-id)` and `ui-tree-set-open(ui id node-id open)`
  read and set it.
- **Thumbnails.** A grid of square cells `"cell"` px wide (80), the picture
  above the label. An item's picture is `"image"` (a sprite name, with
  `"region"` for one of its atlas regions, fitted into the cell keeping its
  shape), `"color"` (a swatch) or `"draw"` (draw commands in the picture's own
  coordinates; give `"size"` to scale them from that size to the cell). The
  arrows move in both directions.

`opts`: `"multi"`, `"row"` (row height; text height + 8), `"drag"` and `"drop"`
(below), `"indent"` (tree, 16), `"cell"` (thumbs), and the usual `"disabled"`,
`"font"`, `"size"`, `"color"` (the panel). The rows are drawn in a `group` with
`clip` set to the rect, so with clipping (`group` `clip`) rows that are scrolled
half out of view are cut at the edge.

## Drag and drop

With `"drag" true`, holding the mouse on a selected item and moving it starts a
drag that carries the selection. While it is in flight a label follows the
mouse. Releasing it over a widget that takes drops emits `"drop"` there; cancel
(escape or `pad-b`) drops it.

- A list, tree or grid with `"drop" true` emits `"drop"` with
  `{"from" "items" "onto" "where" "index"}`: the source widget's id, the dragged
  items, the item it landed on, `"before"` or `"after"` it (a tree also says
  `"into"` for the middle of a row; `"drop-into" false` turns that off) and the
  index it lands at. A list that both drags and drops reorders itself:
  move the items in your state when the event comes.

| Function | What it does |
| --- | --- |
| `ui-drop-zone(ui id r opts?)` | Takes a drop anywhere (a trash can, a viewport) and emits `"drop"` with `{"from" "items" "x" "y"}`. `opts` `"accept"` is a function of the drag that returns false to refuse it. |
| `ui-dropped(ui id)` | The drop on `id` this frame, or nil. |
| `ui-drag-start(ui from items label)` | Starts a drag from your own widget, and `ui-dragging(ui)` is the drag in progress (`{"from" "items" "label"}`) or nil. |

## Popups

Popups draw over every widget (with `ui-overlay` from `78-ui.ys`) and keep the
mouse from the widgets under them (`ui-block`): a click on a menu never also
clicks the button below it.

- **Context menu.** `ui-context-menu(ui id r items opts?)` opens at the mouse on
  a right click inside `r` (pass `nil` to open it only yourself), or with
  `ui-open-menu(ui id)` / `ui-open-menu(ui id x y)`. Items are strings, `"-"`
  for a separator, or `{"label" "hint" "disabled"}` where `hint` is dim text on
  the right, such as a shortcut. A click or confirm on an item emits `"choose"`
  with its index (read it with `ui-chosen`) and closes the menu; cancel (escape or
  `pad-b`) or a click outside closes it. While open it has the keyboard focus (up / down skip
  separators and disabled items) and gives it back when it closes.
  `ui-menu-open?(ui id)` and `ui-close-menu(ui id)` do what they say. `opts`:
  `"width"`, `"row"`, `"screen"` (`[w h]`, to keep it on screen; otherwise
  `input.screen` when the game is resizable).
- **Modal dialog.** `ui-modal(ui id r opts?)` shows a dialog in `r` over a dimmed
  screen for as long as you call it, so keep "the dialog is open" in your
  state. Only the dialog's own widgets (ids that start with `id/`) take the
  mouse, and the focus stays inside it. `opts`: `"title"`, `"text"` (wrapped),
  `"buttons"` (`["OK"]`), `"field"` (a string: shows a text field, for rename
  dialogs; enter there chooses the first button), `"max"` (the field's
  length), `"screen"`. It emits `"choose"` with the button's index
  (`ui-modal-choice(ui id)`) or `"cancel"` on escape or `pad-b` (the `cancel` bind)
  (`ui-cancelled?(ui id)`).
  Its value is the field's text: keep it in your state and pass it back as
  `"field"` next frame, as with `ui-text-field`. Call it after the other
  widgets of the frame.
- **Your own widgets on top.** `ui-on-top(ui f)` runs `f(ui)` and moves what it
  draws into the overlay. Give those widgets ids that start with the modal's
  id and a `/` to put them inside a modal.
- **Tooltip.** `ui-tooltip(ui id r text opts?)`, called after the widget it
  explains with the same rect, shows `text` next to the mouse once it has rested
  there for `"delay"` seconds (0.5) without pressing. `"width"` wraps it (240).
  The delay counts update time; a turn-based game (dt 0, update on input)
  gets a `wake-in` after the delay and the tip shows on that timer update
  if the mouse is still there.
- **Toasts.** `ui-toast(ui text opts?)` queues a message for `"time"` seconds
  (2.5), in `"color"`; call it whenever something happens, even after `ui-end`.
  `ui-toasts(ui x y opts?)` draws the live ones stacked up from `x, y` (their
  bottom edge), `"align"` `"right"` (default), `"center"` or `"left"`.

## Shortcuts

A shortcut table maps an action to key combos, like a binding map does for
[input actions](input.md). A combo is modifiers then one key name, joined by
`+`: `ctrl`, `shift`, `alt`, `meta`, or `mod` for "ctrl or meta" (so the same
table works on a Mac keyboard once the engine reports `meta`). Modifiers must
match exactly, so `ctrl+z` doesn't fire for `ctrl+shift+z`.

```yaml
keys =: merge(ui-shortcut-defaults {"rename" ["f"] "add" ["mod+n"]})
act =: ui-shortcuts(ui in keys)        # {"undo" true} when ctrl+z was pressed
```

- `ui-shortcut-defaults`: `undo` (mod+z), `redo` (mod+shift+z, mod+y), `cut`,
  `copy`, `paste`, `duplicate` (mod+d), `select-all`, `save` (mod+s), `delete`
  (delete) and `cancel` (escape).
- `ui-shortcuts(ui in table)` returns the actions whose combos were pressed (or
  auto-repeated) in this input. While a text field or area has the focus
  (`ui-typing?`), combos
  without ctrl, alt, meta or mod are left to it, so delete and plain letters
  still type. `ui` may be nil.
- `ui-shortcut-text(table action)` is the first combo as menu text, such as
  `"Ctrl+Shift+Z"`.

## Undo history

An undo history holds a document (a scene, a level, any data) and the steps
that changed it. Each step stores only the differences, so a long history of a
big document stays small in the state:

```yaml
h =: undo-new(scene)
h =: undo-do(h move(undo-doc(h) "box" 10 0) "Move box")
h =: undo-undo(h)       # undo-doc(h) is the scene before the move
h =: undo-redo(h)
```

| Function | What it does |
| --- | --- |
| `undo-new(doc opts?)` | A new history with `doc` as its current document; `opts` `"limit"` is the most steps kept (100). |
| `undo-doc(h)` | The current document. |
| `undo-do(h doc label opts?)` | Makes `doc` the current document as one step. Nothing is recorded when it is unchanged, and a new step clears the redo list. With `"merge" key`, a following `undo-do` with the same key joins this step (a drag, or typing in a field, becomes one step); `undo-seal(h)` ends that, for example when the mouse is released. |
| `undo-undo(h)`, `undo-redo(h)` | Do nothing when there is nothing to do; `undo-can-undo?` / `undo-can-redo?` say so, and `undo-label` / `undo-redo-label` give the step's label for an "Undo Move box" menu item. |
| `undo-mark-saved(h)` | Remembers the current document as saved, and `undo-dirty?(h)` is true when it differs by any step. |

Differences go key by key through maps and item by item through vectors of the
same length; anything else (a vector that grew) is stored whole.
