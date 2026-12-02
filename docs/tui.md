# Terminal UIs (`tui`)

`tui` is a [native plugin](plugins.md#native-plugins) that draws terminal-style UIs (panels,
lists, text, borders) with [ratatui](https://ratatui.rs)'s widgets and layouts, on the desktop
and in the browser. There is no terminal: ratatui draws into a grid of cells through the
engine's own ratatui backend, and the game gets the grid back.

```yaml
defn config():
  requires: [tui]

defn ui(s)::
  rows: [1, fill]
  children:
  - paragraph:: "Items: $(count(s.items))"
  - list:: s.items
    selected:: s.sel
    symbol: '> '
    highlight: {fg: black, bg: yellow}
    block: {borders: all, border-type: rounded, title: Bag}

# In the REPL, or a test:
tui-text(tui-buffer(ui(S) {"cols" 14 "rows" 6}))
```

```
Items: 3
╭Bag─────────╮
│  sword     │
│  shield    │
│> potion    │
╰────────────╯
```

> **Work in progress.** This first part builds the grid. Drawing it with draw commands,
> the rest of ratatui's widgets, and mouse and widget state come next.

| Function | Gives |
| --- | --- |
| `tui-buffer(ui opts)` | the ui drawn into a grid of `opts`' size (below) |
| `tui-text(g)` | a grid as text: its lines, without trailing spaces, joined by newlines |

## Describing a ui

A ui is plain data: a tree of maps. Like a draw command, each map has one key that says what
it is (`rows:`, `paragraph:`, ...) and some fields. Keys a node doesn't know are an error,
so a typo doesn't go unnoticed. A field set to nil counts as left out, and a nil node is
empty, so `if` can drop either.

**Layouts** split their area among their `children`:

| Node | Fields |
| --- | --- |
| `rows: [size ...]` | top to bottom: `children` (one node per size; fewer leaves the rest empty), `margin` (cells, or `[horizontal vertical]`), `spacing` (cells between), `flex` (`start end center space-between space-around space-evenly legacy`) |
| `cols: [size ...]` | the same, left to right |

A size is a number of cells (`3`), a percentage (`'40%'`), a ratio (`'1/3'`), `fill` or
`'fill 2'` (what's left, shared by weight), `'min 5'` or `'max 10'`. ratatui's
[layout docs](https://docs.rs/ratatui-core/latest/ratatui_core/layout/struct.Layout.html)
explain how they share space.

**Widgets:**

| Node | Fields |
| --- | --- |
| `paragraph: text` | `style`, `wrap` (`true`, or `trim` to drop leading spaces), `scroll` (rows, or `[rows cols]`), `align` (`left center right`) |
| `list: [text ...]` | `style`, `selected` (an index, or nil), `offset` (the first item shown), `highlight` (the selected item's style), `symbol` (put before the selected item, `'> '`), `direction` (`top-to-bottom` or `bottom-to-top`) |
| `block: {...}` | a block alone: a border and titles |
| `clear: true` | blanks its area, under popups |

**Every node** also takes:

- `block: {...}`: a border, titles and padding around it. `true` is a plain border all round.
  Fields: `borders` (`all`, `none`, `top`, `bottom`, `left`, `right` or a vector of them),
  `border-type` (`plain rounded double thick`, `light-double-dashed`, `heavy-double-dashed`,
  `light-triple-dashed`, `heavy-triple-dashed`, `light-quadruple-dashed`,
  `heavy-quadruple-dashed`, `quadrant-inside`, `quadrant-outside`), `border-style`, `title`,
  `title-bottom`, `title-align`, `title-style`, `padding` (cells, `[horizontal vertical]` or
  `[left right top bottom]`), `style`.
- `area: [col row w h]`: put it there instead of in its layout slot, after everything else, so
  it covers what's under it (a popup: `clear: true` first, or a widget with a `block`). An area
  past the grid is cut to it.
- `id`: names it, for the mouse and widget state (next part).

**Text** is a string (a newline starts a new line), a styled span `[string style]`, or a
vector of lines. A **line** is a string, `[string style]`, or a vector of spans; a span is a
string or `[string style]`:

```yaml
paragraph:
- 'plain line'
- [['HP ', {bold: true}], ['42', {fg: green}]]
```

A **style** is a map of `fg`, `bg`, and `bold`, `italic`, `dim`, `underline`, `reversed`,
`crossed`, `blink`, `hidden` (true or false). A **colour** is one of the 16 terminal names
(`black red green yellow blue magenta cyan gray dark-gray light-red light-green light-yellow
light-blue light-magenta light-cyan white`), `reset` (the default), `#rgb` or `#rrggbb`,
`[r g b]` in 0..1, or `{ansi: 208}` (one of the 256 terminal colours). Terminal colours are
opaque, so `#rrggbbaa` is an error.

## Options

| Key | Is |
| --- | --- |
| `cols`, `rows` | the grid's size in cells |
| `w`, `h` | or its size in pixels: `cols` is `w` over the cell width, rounded down |
| `cell` | a cell's size in pixels, `[w h]`. The default is the bitmap font's glyph, 8 x 8 times `size`. With a TTF `font`, give it: `[text-width("M" font size) text-line-height(font size)]` |
| `font`, `size` | the font to draw with (a monospace TTF in `assets/`; default the bitmap font) and its size (multiples of 8 px for the bitmap font, default 2; pixels for a TTF, default 16) |
| `fg`, `bg` | the colours `reset` means; default the palette's `gray` and `black` |
| `palette` | the 16 named colours, as 16 `#rrggbb` (default: Windows Terminal's Campbell) |

A grid has at least 1 and at most 1000 cells each way, and at most 250,000 in all.

## The grid

`tui-buffer` gives a flat map, so it is cheap to keep and to read in YS:

| Key | Holds |
| --- | --- |
| `"cols"`, `"rows"`, `"cell"` | the size, and a cell's size in pixels |
| `"lines"` | each row's characters as a string. A wide character (most CJK) covers two cells and is written once |
| `"fg"`, `"bg"` | each cell's colours, row by row, as `0xRRGGBB` numbers, with names and `reset` worked out |
| `"mods"` | each cell's style bits: bold 1, dim 2, italic 4, underline 8, blink 16, reversed 64, hidden 128, crossed 256 |
| `"cursor"` | `[col row]` where the text cursor is, or nil |

## Notes

- The plugin keeps nothing between calls. A list's `selected` and `offset` live in the
  game's state and go into the ui each time.
- The same ui gives the same grid on every machine and in the browser.
- On `--runtime libys` a game that asks for `tui` stops and says so. There is no YS
  version: ratatui's layout solver and widgets are too big to copy into YS.
