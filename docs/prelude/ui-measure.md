# ui-measure: layout sized by its content

`ui-layout` places the parts of a page, a dialog or a card when their sizes depend on what is in
them: a text that wraps, a button as wide as its label, a picture that may shrink. You describe the
parts, and it gives a rect for each name, which you hand to the [ui](ui.md) widgets or to your own
drawing. It also says when the parts don't fit. For panes and bars of known sizes, `ui-rows` and
`ui-cols` ([ui-layout](ui-layout.md)) are shorter. The code is in
[`crates/gay-core/prelude/79-ui-measure.ys`](../../crates/gay-core/prelude/79-ui-measure.ys).

```yaml
defn dialog(words)::
  id: box
  w: fit
  min-w: 260
  max-w: 460
  h: fit
  pad: 20
  gap: 16
  rows:
  - {id: words, text:: words, font: outfit, size: 18}
  - gap: 10
    cols:
    - '*'                       # empty space, so the buttons stand at the right
    - {id: cancel, w: 90, h: 34}
    - {id: ok, w: 90, h: 34}

defn dialog-ui(ui words):
  at =: ui-layout([0 0 640 400] dialog(words))
  ui =: ui-draw(ui {"rect" at.rects.box "color" "#262a3a"} merge(at.texts.words {"color" "#ffffff"}))
  ui =: ui-button(ui "cancel" at.rects.cancel "Cancel")
  =>: ui-button(ui "ok" at.rects.ok "OK")
```

A longer text makes the box wider up to 460 px, and then taller. The Play page of
`examples/games/widgets` is placed this way.

## Choosing sizes

`w` and `h` take the sizes of `ui-rows`, and `fit`:

| Size | Meaning |
| --- | --- |
| `24` | That many px. |
| `'25%'` | A percent of the parent's space, without its pad and gaps. |
| `'*'`, `'2*'` | One share, two shares of what is left over. |
| `fit` | As large as the content. |

- `min-w`, `max-w`, `min-h` and `max-h` are the bounds of any of them. `h: 274` with
  `min-h: 200` is 274 px high and may shrink to 200 when there is too little room. Without a least
  size, px and percents don't shrink.
- Along the direction (`h` in `rows`, `w` in `cols`) a node without a size is `fit`. Across it, the
  node fills its parent, or is `fit` when the parent has `align`.
- The outermost node fills the rect. With a size of its own it stands in the middle.
- With too little room, every node gives up the same part of what it has above its least size. With
  room left over, the shares get it, up to their greatest.
- Lengths are whole px when the rect and your sizes are.

## Fitting text

A node with `text` is as wide as its longest line and wraps when it gets less, with
[`text-wrap`](text.md), so Chinese and Japanese text breaks between characters. `sizes` lists font
sizes from large to small: the text takes the largest that fits the height it gets, and the height
it leaves goes to the other nodes.

```yaml
defn card(words)::
  pad: 40
  gap: 18
  rows:
  - {id: words, text:: words, font: outfit, sizes: [40, 27, 18]}
  - {id: picture, h: 240, min-h: 120}
```

`at.texts.words` is a text command with the wrapped `text`, the `size` it took, and its `x`, `y` and
`align`; add a colour and draw it. `wrap: false` keeps a text on its own lines, for the label of a
widget that doesn't wrap it. With a text scale ([ui](ui.md)), give the sizes through `ui-em`.

## Knowing what fits

`at.fits` is false when a node gets less than its least size. `at.over` is how much is missing in
px, `{"w" 0 "h" 82}`: the largest lack of any one node on each axis. Try a layout before you offer
it, for example to grey out a part that has no room:

```yaml
defn room-for?(blocks block):
  =>: ui-layout([0 0 640 400] {"rows" conj(blocks block)}).fits
```

The rects are still there when it doesn't fit: every node has its least size, and the last ones run
past the edge.

## Functions

| Function | What it does |
| --- | --- |
| `ui-layout(r tree)` | Lays out `tree` in the rect `r`. Returns `{"rects" "texts" "fits" "over"}`: `rects` is `{id [x y w h]}` and `texts` is `{id text command}`. |

The keys of a node, all optional:

| Key | Default | Meaning |
| --- | --- | --- |
| `id` | | The node's name in `rects` and `texts`. |
| `w`, `h` | see above | Its size. |
| `min-w`, `max-w`, `min-h`, `max-h` | | The size's bounds. |
| `rows`, `cols` | | Its children, from top to bottom or from left to right. A child that is only a size (`'*'`, `20`) is empty space along the direction, and `nil` is left out. |
| `gap` | 0 | The px between two children, empty space included. |
| `pad` | 0 | The space inside its edges: a number, `[x y]` or `[left top right bottom]`, as in `ui-inset`. |
| `align` | | Where the children stand across the direction: `start`, `center` or `end`. On a text, where its block of lines stands in the node, as `align` of the text command. |
| `text` | | A text in place of children. |
| `font`, `features` | the built-in font | The text's font, as in the text command. |
| `size`, `sizes` | the font's default | The text's size, or several from large to small. |
| `wrap` | true | false keeps the text's own line breaks only. |

## Cost

Nearly all the time goes to wrapping text. One call in a cloud container, on the desktop and in
Chromium:

| Tree | Desktop | Browser |
| --- | --- | --- |
| Seven nodes without text | 0.25 ms | 0.4 ms |
| A card with a message of 109 Chinese characters in one size | 0.75 ms | 1.7 ms |
| The message in six sizes, with too little room for the largest | 3.3 ms | 4.3 ms |

A small page can be laid out every frame. With long texts, keep the result in the state and lay out
again only when the words, the sizes or the window change.

## Limits

- A percent has nothing to be a percent of while its parent is measured (`fit`): it counts there by
  its content, and then takes its percent of the size the parent got.
- Nodes don't overlap, and a row of children doesn't wrap to a second line.
- The widgets draw their own labels: a text node with a button's label only measures it.
- Text is cut nowhere: a word wider than its node runs past it, and `over` says so.

## Credits

The order of work (widths, then wrapped text, then heights) and the kinds of sizes follow
[Clay](https://github.com/nicbarker/clay) by Nic Barker. The code is the engine's own.
