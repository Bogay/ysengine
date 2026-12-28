# ui-fields: editor fields for the ui widgets

Editor fields for the [ui](ui.md) widgets: number fields you drag or type into,
vector fields, a colour picker, a dropdown and a multi-line text area. They work
like the other widgets: call them between `ui-begin` and `ui-end`, pass the
current value, and read the new one with `ui-value`. Everything is pure and
driven by the input, so recordings, `replay` and `shot` see the same thing.
`examples/games/inspector` puts them all on an entity inspector.
The code is in
[`crates/gay-core/prelude/79-ui-fields.ys`](../../crates/gay-core/prelude/79-ui-fields.ys).

```yaml
defn update(s in):
  e =: s.entity
  ui =: ui-begin(s.ui in)
  ui =: ui-number(ui "rot" [520 144 120 30] e.rot {"step" 5})
  ui =: ui-vector(ui "pos" [520 104 260 30] e.pos)
  ui =: ui-color(ui "color" [520 264 160 30] e.color {"alpha" true})
  ui =: ui-dropdown(ui "shape" [520 64 160 30] ["box" "ball"] e.shape)
  ui =: ui-text-area(ui "notes" [520 304 260 120] e.notes)
  ui =: ui-end(ui)
  e =:
    merge e::
      rot:: ui-value(ui "rot" e.rot)
      pos:: ui-value(ui "pos" e.pos)
      color:: ui-value(ui "color" e.color)
      shape:: ui-value(ui "shape" e.shape)
      notes:: ui-value(ui "notes" e.notes)
  # The text area asks for copy effects, and every field for cursor shapes.
  =>: apply(fx assoc(s "ui" ui "entity" e) ui-effects(ui))
```

| Call | Value | Events |
|---|---|---|
| `ui-number(ui id r value opts?)` | a number | `"change"`, `"submit"` |
| `ui-vector(ui id r value opts?)` | a vector of 2 to 4 numbers | `"change"`, `"submit"` |
| `ui-color(ui id r value opts?)` | `"#rrggbb"` or `"#rrggbbaa"` | `"change"` |
| `ui-dropdown(ui id r items value opts?)` | an index into `items` | `"change"`, `"choose"` |
| `ui-text-area(ui id r value opts?)` | a string | `"change"` |
| `ui-format-number(v decimals?)` | the text a number field shows | |

## Number field

- **Drag** it left or right: one `"step"` per `"speed"` pixels. A press that
  doesn't move 3 px is a click.
- **Click** it, or press confirm while it has the focus, to type a number. The old
  value is selected, so the first key replaces it. Typing a digit, `-` or `.`
  while it has the focus starts typing too. Enter keeps the number (and emits
  `"submit"`), cancel (escape or `pad-b`) drops it, and moving the focus away keeps it. Text that isn't
  a number leaves the value as it was.
- **Keys and wheel:** left / right step it while it has the focus; the wheel
  steps it while the mouse is over it.
- `opts`: `"min"`, `"max"`, `"step"` (1), `"speed"` (4 px), `"decimals"` (3,
  shown digits; trailing zeros are dropped), `"label"` (dim text at the left
  inside the field) and `"label-color"`. An integer value with an integer step
  stays whole; other values are rounded to 9 decimals, so steps of 0.1 give 0.3,
  not 0.30000000000000004.

`ui-format-number(v)` gives the field's text for `v` (`1.5`, `3`, `-2.3`).

## Vector field

`ui-vector` is a row of number fields, one per component, labelled `x y z w` in
red, green, blue and purple. The parts are number fields with the ids `id + "/0"`,
`id + "/1"`, ..., so `ui-focus(ui "pos/0")` focuses the first and tab walks
through them. Its own value and `"change"` event carry the whole vector. `opts`
are those of `ui-number` (applied to every part) plus `"labels"`,
`"label-colors"` and `"gap"` (4 px between parts).

## Dropdown

A button showing `items[value]`. A press or confirm opens the list below it (above
with `"above" true`); click a row, or move with up / down and press confirm.
Escape or `pad-b` (the `cancel` bind), a click outside, or moving the focus away closes it without a choice.
While the list is open it keeps up / down (tab still leaves), the wheel scrolls
it, and it draws over every other widget: widgets underneath don't get the mouse.
While it is closed and focused, left / right step through the items. `opts`:
`"rows"` (8, the most rows shown at once) and `"above"`.

## Colour picker

A swatch with the colour's hex text. A press or confirm opens a picker below it
(above with `"above" true`):

- a square of saturation (across) and lightness (down) for the current hue,
- a hue strip, and an alpha strip with `"alpha" true`,
- a hex field (`id + "/hex"`): a full `#rrggbb` or `#rrggbbaa` typed there becomes
  the value.

Drag in the square or the strips; the hue is remembered while the colour is grey.
Escape or `pad-b`, enter, a click outside, or moving the focus away closes it. The value
can be any colour the engine draws; the field reports it as the
[color](color.md) module writes colours (`"#rrggbb"`, or `"#rrggbbaa"` when it
isn't opaque). `opts`: `"width"` (200, the picker's), `"alpha"`, `"above"`.

## Text area

Several lines of text, with a cursor, a selection and scrolling.

- **Mouse:** a press places the cursor, a drag or shift-press selects, a double
  click selects a word and a triple click a line (with the engine's
  `input.mouse.clicks`). The wheel scrolls, and shift+wheel scrolls sideways.
- **Keys:** arrows (shift selects; ctrl+left / right go a word at a time),
  home / end (ctrl+home / end: the start and end of the text), backspace /
  delete, enter for a new line (in its place among the letters typed in the
  same update), ctrl+a selects all, ctrl+c and ctrl+x copy and cut with a
  `{"copy" text}` effect (see `ui-effects`), and pasted text (`input.paste`) is
  inserted. Up / down stay in the area; tab leaves it. The view follows the
  cursor.
- **Undo:** ctrl+z undoes and ctrl+shift+z (or ctrl+y) redoes. Typing joins
  one step until a new word starts (after a space or a new line), erasing joins
  erasing, and a paste, cut, Enter or a cursor moved in between starts a new
  step. A text the game changes itself (a format, a completion taken) is an
  undo step too. The history keeps 200 steps at most, fewer for big texts.
- **Lines:** tab with a selection over several lines indents them (by
  `"tab"`, two spaces without it); shift+tab with a selection outdents its
  lines. Without a selection they behave as above.
- `opts`: `"read-only"` (select and copy only), `"placeholder"`, `"pad"` (6),
  `"line-numbers"` (a gutter with each line's number, as the editor's Code
  tool has), `"tab"` (a string, `"  "` for two spaces, that Tab inserts
  instead of moving the focus; shift+tab still moves it), `"auto-indent"`
  (Enter keeps the indent of the cursor's line) and `"indent-after"` (with
  `"auto-indent"`: a string such as `":"`; when the text before the cursor
  ends with it, Enter indents one more `"tab"` step, two spaces by default).
  `"comment"` (a line-comment prefix, `"#"` for YS and YAML): ctrl+/ comments
  the selected lines (or the cursor's) out at their least indent, or takes the
  comments off when every non-blank one has one. `"brackets" true` boxes the
  bracket next to the cursor and the one that matches it (within 3000
  characters). `"syntax"` (`"ys"`, `"yaml"`, `"md"` or a function of a
  line) colours the text: see [ui-code](ui-code.md). Nothing is
  language-specific unless the game sets `"indent-after"`, `"comment"` or
  `"syntax"`.
- `ui-typing?(ui)` is true while a text field or text area has the focus: a
  game's own keys (delete, its ctrl+z) should then leave the text alone.
- `"wrap" true` soft-wraps long lines at the box's width, for prose: at spaces,
  and between Chinese and Japanese characters as `text-wrap` does (a word too
  long for a row breaks where it must). Up / down and home / end then go by row,
  `"line-numbers"` still count source lines (a number on each line's first row),
  and there is no sideways scroll. The text isn't changed: the rows are only how
  it is shown.
- **Cursor from game code** (for completions, go to line, popups):
  `ui-text-area-cursor(ui id)` is `{"cursor" i "anchor" j "top" row}` (indexes
  into the text it last drew; the selection is anchor..cursor; `top` is the
  first row shown, a line unless the area wraps);
  `ui-text-area-select(ui id a b)` selects `a..b` (anchor `a`, cursor `b`; equal
  is a plain cursor) and scrolls to it, clamped to the text the next update draws, so
  it can follow an edit the game makes in the same update; `ui-text-area-point(ui id r index)` is
  the screen `[x y]` of a text index (top left of its character cell, a line
  tall), or nil when it is scrolled out of view, with `r` the rect the area is
  drawn in. A stored cursor is clamped to the text, so a game that swaps the
  text for another can never leave it past the end.

Only the lines and characters inside the box are drawn, so it needs no clipping.

## Popups, cursors and input

- Popups draw with `ui-overlay` and keep the mouse with `ui-block` (see
  [ui](ui.md#popups-effects-and-the-cursor)).
- The fields ask for cursor shapes with `ui-cursor`: `ew-resize` over a number
  field, `text` over a field being typed into and over the text area.
- Several inputs that reach one update together (a slow browser frame) all
  apply: a press and the typing after it, for example.
