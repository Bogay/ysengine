# text: measure and wrap text

Measure and wrap text the way the engine draws it, for the built-in 8px font
and for TTF fonts (see [Text and fonts](../drawing.md#text-and-fonts)).
The code is in [`crates/gay-core/prelude/75-text.ys`](../../crates/gay-core/prelude/75-text.ys).

Each helper takes an optional `opts` map with the same `"font"`, `"size"` and
`"features"` as the `text` draw command, so a draw command map works too:
`text-width(cmd.text cmd)`. Without `"font"` it measures the bitmap font,
where `size` is a multiple of 8px (default 2). With `"font"`, `size` is the
font size in pixels (default 16).

| Function | What it does |
| --- | --- |
| `text-width(text opts?)` | The width in pixels of the widest line. A text command's `outline` and `shadow` don't change it: they draw around the text, not wider. |
| `text-line-height(opts?)` | The distance from one line's top to the next: `10 * size` for the bitmap font and the font's line height for a TTF font. |
| `text-height(text opts?)` | The height of the whole block. A trailing newline counts as an empty last line. |
| `text-wrap(text max-w opts?)` | The text broken at spaces into lines no wider than `max-w` pixels, joined with newlines (see below). |

TTF text is shaped, so kerning and ligatures count in `text-width`; `"features"` (a list like
`["liga" "-kern" "ss01"]`, `-` for off) changes that, as it does in the `text` command:
`text-width("AV" {"font" "outfit" "features" ["-kern"]})`.

`text-wrap` keeps existing line breaks, turns runs of spaces into one, and gives a word wider than
`max-w` a line of its own. Chinese and Japanese text, which has no spaces, also breaks between
characters (Han, kana, bopomofo, CJK punctuation and fullwidth forms), but never before closing
punctuation or small kana (`。`, `」`, `っ`, ...) or after an opening bracket or quote (`「`, `（`,
...). Korean breaks at spaces.

```yaml
defn view(s):
  opts =:: {font: outfit, size: 18}
  body =: text-wrap(s.story 300 opts)
  =>::
  - rect:: vector(20 20 320 (text-height(body opts) + 20))
    color: '#24212e'
  - text:: body
    x: 30
    y: 30
    font: outfit
    size: 18
```

Naming a font the game doesn't have is an error, so a typo shows up.
TTF widths come from shaping the text with HarfRust, the same code that draws
it, so kerning, ligatures and joined or reordered scripts count, in the
browser too. `text-wrap` shapes each line of the text once and breaks it by
adding up the characters' advances there (a ligature's width is on its first
character), so a line wrapped at its own `text-width` stays whole. Rich text
([rich](rich.md)) measures with ligatures off, since it places every character.
A font HarfRust can't read is measured by the advances of its characters.
Wrapped lines are measured again as drawn, and a line that came out too wide because
of kerning across the break gives its last word to the next line. A character the font lacks measures as
in the first of the font's fallback fonts that has it (config `fonts` entries
like `{name: mono, fallback: [huninn]}`, see
[Text and fonts](../drawing.md#text-and-fonts)), which is also what the engine
draws. Without one, it measures as the font's missing glyph, which is also what
the engine draws. A CJK character none of them has
(Han, kana, Hangul, CJK punctuation, fullwidth forms) measures one
em instead (half for halfwidth forms), whether the engine draws it as the
missing glyph or with an installed font (the `font-fallback` effect), so the
width doesn't hang on the player's fonts. The browser shapes the same font
files with the same code, so widths match native runs exactly.

The engine sets `engine-fonts` (per-em metrics of every font) after
`main.ys` loads. Don't define that name in a game.
