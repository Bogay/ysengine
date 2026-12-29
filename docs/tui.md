# tui: terminal-style UIs

`tui` is a [native plugin](plugins.md#native-plugins) that draws terminal-style UIs (panels,
lists, text, borders) with [ratatui](https://ratatui.rs)'s widgets and layouts, on the desktop
and in the browser. There is no terminal: ratatui draws into a grid of cells through the
engine's own ratatui backend, and the plugin turns the grid into ordinary draw commands.
`examples/games/terminal` is a dashboard made with it.
The code is in [`crates/gay-tui/`](../crates/gay-tui/).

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

defn view(s):
  get(tui/draw(ui(s) {"cols" 14 "rows" 6 "x" 8 "y" 8}) "view")

# In the REPL, or a test, the same as text:
tui/text(tui/buffer(ui(S) {"cols" 14 "rows" 6}))
```

```text
Items: 3
╭Bag─────────╮
│  sword     │
│  shield    │
│> potion    │
╰────────────╯
```

| Function | Gives |
| --- | --- |
| `tui/draw(ui opts)` | the ui drawn: `{"view" [cmd] "areas" {id [col row w h]} "states" {id {...}} "cursor" [col row] "cols" n "rows" n "cell" [w h] "x" n "y" n}`. `view` is the draw commands, one `group` at `opts`' `x`, `y`; `areas` and `states` are below. (It also has `hits` and `layers`, for `tui/hit`) |
| `tui/hit(r x y)` | for a result of `tui` and a point on the canvas (`in.mouse.x`, `in.mouse.y`): `{"cell" [col row] "ids" [id ...]}`, the ids of the nodes over that cell, innermost first, or nil off the grid. A node placed with `area:` covers what is under it: over a popup, only the popup's ids come back |
| `tui/row(r id x y)` | for a result of `tui`, the id of a list or table and a point on the canvas: the index of the item or row there, or nil (a border, the header, past the last item) |
| `tui/buffer(ui opts)` | the ui drawn into a grid of cells (below), without drawing it on screen |
| `tui/view(g opts)` | the draw commands for a grid from `tui/buffer`; its size and cell size come from the grid, the rest from `opts` (optional). `tui` is `tui/buffer` then `tui/view` |
| `tui/text(g)` | a grid as text: its lines, without trailing spaces, joined by newlines |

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
| `paragraph: text` | `style`, `wrap` (`true`, or `trim` to drop leading spaces), `scroll` (rows, `[rows cols]`, or `cursor`: as little as keeps the cursor in the box), `align` (`left center right`), `cursor` (puts the text cursor before character n, a newline counting as one; not with `wrap`; a node placed with `area:` over it hides it) |
| `list: [text ...]` | `style`, `selected` (an index, or nil), `offset` (the first item shown), `highlight` (the selected item's style), `symbol` (put before the selected item, `'> '`), `direction` (`top-to-bottom` or `bottom-to-top`) |
| `table: [row ...]` | a row is a vector of cells (text), or `{cells style height}`. `header` and `footer` (rows), `widths` (sizes, as a layout's; default equal), `column-spacing`, `style`, `selected`, `offset`, `highlight` (the selected row's style), `symbol`, `selected-column`, `column-highlight`, `cell-highlight` |
| `tabs: [title ...]` | `selected`, `style`, `highlight`, `divider` (default `│`), `padding` (`[left right]`, default `[' ' ' ']`) |
| `gauge: ratio` | a bar filled 0 to 1 (outside that, clamped): `label` (default the percentage), `style`, `bar` (the filled part's style; its `bg` is the empty part), `unicode` (`true` fills the last cell in eighths) |
| `line-gauge: ratio` | a one-line gauge: `label`, `filled`, `unfilled` (styles), `line` (`plain thick double`), `style` |
| `sparkline: [n ...]` | a bar per number (0 or more; nil is a gap): `max` (default the biggest), `direction` (`left-to-right` or `right-to-left`), `absent` (a gap's style), `style` |
| `bar-chart: [bar ...]` | a bar is `[label value]` or `{label value style value-style text}`; or give groups, `{group: label, bars: [...]}`. `max`, `bar-width`, `bar-gap`, `group-gap`, `bar-style`, `value-style`, `label-style`, `direction` (`vertical` or `horizontal`), `style` |
| `chart: [dataset ...]` | a dataset is `{name data marker type style}`: `data` is `[[x y] ...]`, `type` is `scatter` (default), `line` or `bar`, `marker` (below). `x-axis` and `y-axis` are `{title bounds labels style align}`, `bounds` `[low high]`; `legend` (`top-right` (default), `top-left`, `top`, `bottom-right`, `bottom-left`, `bottom`, `left`, `right`, `none`), `style` |
| `canvas: [shape ...]` | a shape is `{line: [x1 y1 x2 y2]}`, `{rect: [x y w h]}`, `{circle: [x y r]}`, `{points: [[x y] ...]}` or `{label: text, x, y}`, each with a `color`. `x-bounds` and `y-bounds` (`[low high]`, default the area's cells; y goes up), `marker`, `background` (a colour) |
| `scrollbar: position` | `length` (how many there are to scroll through), `viewport` (how many show), `orientation` (`right` (default), `left`, `bottom`, `top`), `thumb`, `track` (styles), `arrows` (`false` drops the end arrows) |
| `cells: [row ...]` | a character grid, such as a roguelike map: each row a string, one character a cell (a wide one takes two). `styles` (each row's style indices: a string of `0`-`9`, `a`-`z`, `A`-`Z` for 0 to 61, or a vector of numbers; a missing row or index is 0), `palette` (the styles the indices name), `scroll` (`[row col]`, the first row and character shown), `style` (under it all). See [Maps](#maps) |
| `block: {...}` | a block alone: a border and titles |
| `clear: true` | blanks its area |

A `marker` is how charts and canvases draw points: `braille` (the default: 2 x 4 dots a
cell), `dot`, `block`, `bar`, `half-block` (2 a cell), `quadrant` (2 x 2), `sextant` (2 x 3) or
`octant` (2 x 4, solid).

**Every node** also takes:

- `block: {...}`: a border, titles and padding around it. `true` is a plain border all round.
  Fields: `borders` (`all`, `none`, `top`, `bottom`, `left`, `right` or a vector of them),
  `border-type` (`plain rounded double thick`, `light-double-dashed`, `heavy-double-dashed`,
  `light-triple-dashed`, `heavy-triple-dashed`, `light-quadruple-dashed`,
  `heavy-quadruple-dashed`, `quadrant-inside`, `quadrant-outside`), `border-style`, `title`,
  `title-bottom`, `title-align`, `title-style`, `padding` (cells, `[horizontal vertical]` or
  `[left right top bottom]`), `style`.
- `area: [col row w h]`: put it there, after everything else, over what is under it (whose
  cells it blanks first): a popup. It takes no size in its parent's layout, so it can be one
  more child than there are sizes, and a nil child past the sizes is nothing, so
  `if(s.open popup(s) nil)` fits anywhere. An area past the grid is cut to it.
- `id`: names it, for `areas`, `states`, `tui/hit` and `tui/row`. Two nodes can't have the
  same id.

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

## Maps

A map as a `paragraph` is styled spans built in YS for every cell, joined where
neighbours look the same. A `cells` node takes the characters and a palette index
for each instead, and groups the runs itself:

```yaml
PALETTE =:: [{fg: '#6e5e44'}, {fg: '#9c8a6c'}, {fg: '#ffe08a', bold: true}]

defn map-panel(s)::
  cells:: s.map          # ['#....#', '#.@..#', ...]
  styles:: s.map-styles  # ['011110', '010210', ...]
  palette:: PALETTE
  scroll:: s.view        # [row col]: a map bigger than its panel
  block: {borders: all}
```

Keep the rows in the state and change only the cells that change. On Tallowdeep's
56 x 22 map, making every row again went from 5.3 ms as spans to 4.6 ms as
`cells`: the rest is the game's own look-up of each cell, which the node can't do
for it.

## Options

| Key | Is |
| --- | --- |
| `cols`, `rows` | the grid's size in cells |
| `w`, `h` | or its size in pixels: `cols` is `w` over the cell width, rounded down |
| `cell` | a cell's size in pixels, `[w h]`. The default is the bitmap font's glyph, 8 x 8 times `size`. With a TTF `font`, give it: `[text-width("M" {"font" font "size" size}) text-line-height({"font" font "size" size})]` |
| `font`, `size` | the font to draw with (a monospace TTF in `assets/`; default the bitmap font) and its size (multiples of 8 px for the bitmap font, default 2; pixels for a TTF, default 16) |
| `wide-font` | the font for wide characters (CJK), when `font` lacks them |
| `fg`, `bg` | the colours `reset` means; default the palette's `gray` and `black` |
| `palette` | the 16 named colours, as 16 `#rrggbb` (default: Windows Terminal's Campbell) |
| `x`, `y` | where the grid's top left goes (default 0 0) |
| `t` | the time in seconds, for blinking text and cursor: pass `s.t` or so. Without it nothing blinks |
| `cursor` | how the text cursor looks: `block` (default), `bar`, `underline` or `none` |
| `snap` | `true` draws each character centred in its own cell, for a font that isn't quite monospace |

A grid has at least 1 and at most 1000 cells each way, and at most 250,000 in all.

## How it is drawn

`tui` and `tui/view` draw the grid with a handful of commands in one `group`:

- **Backgrounds**: one `rect` for the whole grid in `bg`, then one `rects` with a rect for each
  run of cells on a row with another background.
- **Lines, blocks and braille as shapes.** Box drawing (`─ │ ┌ ╋ ═ ╔ ╭ ┄ ╱` and the rest of U+2500
  to U+257F), block elements (`▀ ▄ █ ▌ ▏ ░ ▒ ▓ ▖ ▟`, U+2580 to U+259F), braille (`⣿`, U+2800 to
  U+28FF), the canvas's sextants and octants, and the arrows, triangles and bullet that scrollbars,
  lists and charts use (`← ↑ → ↓ ▲ ▶ ▼ ◀ •`) are drawn as shapes, as kitty, WezTerm and Alacritty
  do, not as glyphs. Borders join exactly at any cell size, gauges and bars fill their cells, and
  the bitmap font, which is ASCII only, needs none of them. A line along a row or down a column is
  one rect, so a border is four. They share one `rects` command with underlines and strike-throughs;
  rounded corners are a `polyline` each, diagonals a `line`, arrowheads and triangles a `poly`.
- **Text**: one `text` command for each run of ASCII characters on a row that look the same
  (colour, bold, italic, dim). That relies on every character being one cell wide, as in a
  monospace font. Any other character gets its own command, centred on its cell, or on its
  two cells for a wide (CJK) one, which uses `wide-font` if given. The bitmap font has only
  ASCII, so it draws the others as a hollow box: use a TTF font for them.
- **Styles**: `bold` and `italic` are the text command's; `dim` is half alpha; `reversed`
  swaps the colours; `underline` and `crossed` are thin rects; `hidden` isn't drawn; `blink`
  is hidden every other half second of `t`.
- **The cursor** last: a block in the cell's colour with the character over it in the
  background's, or a bar or underline.

The bitmap font is centred in cells taller than it (`cell: [8, 12]` at size 1 leaves a line
of space between rows, as `examples/games/terminal` does). A TTF's line starts at the top of its cell.

**Speed**: `examples/games/terminal` (80 x 30 cells, a dozen widgets, before its chart and gauges)
takes about 0.3 ms to lay out and draw into the grid and 0.3 ms to turn into its ~70 commands on a
desktop release build: call `tui` once a frame, in `view`.

## The grid

`tui/buffer` gives a flat map, so it is cheap to keep and to read in YS:

| Key | Holds |
| --- | --- |
| `"cols"`, `"rows"`, `"cell"` | the size, and a cell's size in pixels |
| `"lines"` | each row's characters as a string. A wide character (most CJK) covers two cells and is written once |
| `"fg"`, `"bg"` | each cell's colours, row by row, as `0xRRGGBB` numbers, with names and `reset` worked out |
| `"mods"` | each cell's style bits: bold 1, dim 2, italic 4, underline 8, blink 16, reversed 64, hidden 128, crossed 256 |
| `"cursor"` | `[col row]` where the text cursor is, or nil |

## Input and state

The plugin keeps nothing, so whatever lasts is in the game's state. `update` can call `tui`
too, on the state it was given, to see the screen as the player does:

```yaml
defn update(s in):
  r =: tui/draw(ui(s) OPTS)
  hit =: tui/hit(r in.mouse.x in.mouse.y)     # {"cell" [col row] "ids" ["items" ...]}
  row =: tui/row(r "items" in.mouse.x in.mouse.y)
  merge s::
    sel:: if((in.mouse.pressed && row) row s.sel)
    off:: get-in(r ["states" "items" "offset"])
```

- **`areas`**: each id's area, `[col row w h]` in cells.
- **`states`**: for each list and table with an id, its state after drawing: `selected`,
  `offset` (ratatui scrolls to keep the selection in view), a table's `selected-column`, and
  `rows`, the items on screen as `[index col row w h]` (what `tui/row` reads). Write `offset`
  back into the state and give it to the ui as `offset`, or the list starts from the top
  each time and jumps when the selection moves up.
- **Keys** are the game's own, as always: `in.pressed.down` moves `s.sel`, and so on.
- **The wheel** is `in.mouse.wheel`; move the selection or the offset with it.
- **Text fields**: ratatui has none. Keep the string in the state, edit it with the prelude's
  `type-into(text in)`, show it in a paragraph and give it `cursor: count(text)`: the cursor
  is drawn there, blinking with `opts`' `t`. Give it `scroll: cursor` too: once the text is
  longer than its box, it scrolls just enough to keep the cursor in view, counting cells, so
  wide (CJK) characters count twice and are never cut in half.

`examples/games/terminal` does all of these: click, double click, the wheel, and a note field in a
popup. Calling `tui` in both `update` and `view` costs about 0.6 ms a tick for its 80 x 30
cells.

## Limits

- The plugin keeps nothing between calls. A list's or table's `selected` and `offset` live
  in the game's state and go into the ui each time. Its results are plain data, the same
  on every machine, so lockstep and rollback games can use `tui/hit` and `states` in
  `update`.
- Numbers ratatui can't take are cut to what fits (a gauge past 1, a bar wider than its
  area, a row taller than the grid), and a proptest of random uis checks no ui can crash it.
- The same ui gives the same grid on every machine and in the browser.
- There is no YS version: ratatui's layout solver and widgets are too big to copy into YS.
