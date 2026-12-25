# rich: rich text with BBCode-style tags

Coloured, bold and italic words, inline icons, the key bound to an action and wavy or shaking
letters, all in one string, for dialogue, tutorials and HUD text. `examples/games/dialogue` shows
everything on this page. The code is in
[`crates/gay-core/prelude/77-rich.ys`](../../crates/gay-core/prelude/77-rich.ys).

```yaml
defn view(s):
  =>: vector(
    rich-text("Press [key jump] to [color=gold]jump[/color]!"
      {"x" 20 "y" 300 "w" 400 "font" "outfit" "size" 20 "binds" binds "t" s.t}))
```

The markup is plain text, so it goes in [`lang/` string tables](lang.md) as it
is, and translators can move the tags around their words. `tr` fills `{name}`
placeholders first, then `rich-text` reads the tags:

```yaml
# lang/en.yaml
found: 'You found {n} [icon coin]! [wave]Lucky you.[/wave]'
```

```yaml
rich-text(tr("found" "n" s.coins) opts)
```

In YAML, quote a string that starts with `[` (YAML would read a list), and in
YS code put markup with `: ` or ` #` in it in double quotes on its own (see
[Gotchas](#gotchas)).

## Tags

| Tag | What it does |
|---|---|
| `[b]...[/b]` | bold |
| `[i]...[/i]` | italic |
| `[color=c]...[/color]` | text colour: any colour the engine draws (`#rgb`, `#rrggbb`, `#rrggbbaa`, `white` `black` `red` `green` `blue` `yellow` `gray`) and CSS names: `gold` `orange` `purple` `violet` `pink` `cyan` `aqua` `magenta` `lime` `silver` `brown` `teal` `navy` `maroon` `olive` `coral` `salmon` `crimson` `turquoise` `indigo` `orchid` `skyblue` |
| `[wave]...[/wave]` | letters bob up and down. `amp` (pixels, default 0.15 em), `freq` (waves per second, default 2), `len` (letters per wave, default 10): `[wave amp=4 freq=1]` |
| `[shake]...[/shake]` | letters jitter. `amp` (pixels, default 0.08 em), `rate` (new places per second, default 20) |
| `[icon name]` | an inline image, as tall as the font's em, centred on the line (see `"icons"` below) |
| `[key action]` | the first key bound to `action` in `"binds"`, as a key cap: `[key jump]` draws <kbd>Space</kbd>. An action with no key shows its own name |
| `[lb]` `[rb]` | a literal `[` or `]` |
| `[nomarkup]...[/nomarkup]` | everything inside is plain text, tags and all |

`[b]` and `[i]` use the fonts in `"bold-font"`, `"italic-font"` and
`"bold-italic-font"` when the call names them (put `outfit-bold.ttf` in
`assets/` for real bold). Without them, and in the bitmap font, the engine fakes
them: `bold: true` on a text command draws each glyph twice, a little apart, and
`italic: true` slants it about 11 degrees (see [Text and fonts](../drawing.md#text-and-fonts)).
Faking doesn't change any widths.

## Parsing rules

BBCode has no standard, so these are the rules GAY Engine follows:

- A tag is `[` + name + arguments + `]`, on one line. Names start with a letter
  or `_` and hold letters, digits, `_`, `-` and `.`; they are case sensitive.
- Arguments come after `=` or a space: `[color=red]`, `[color red]`,
  `[wave amp=4 freq="1.5"]`. A bare word (or `"quoted words"`) is the tag's
  `value`; several are joined with spaces: `[npc Ana Lee]` has the value
  `Ana Lee`. Values are strings; `[wave amp=4]` reads `4` as a number.
- `[/name]` closes the innermost open tag with that name, even if tags opened
  after it are still open (`[b]a[i]b[/b]c[/i]` is fine). `[/]` closes all of them.
- A tag still open at the end of the text closes there.
- **Anything that isn't a tag stays as text**: an unknown name (`[sparkle]`), a
  close with nothing to close (`[/b]` alone), a bracket that never closes, and
  ordinary brackets like `[Press X]` or `[1]`. A typo shows on screen; it never
  stops the game.
- `[lb]` and `[rb]` are `[` and `]`, and so are `\[` and `\]` (in a YS or
  double-quoted YAML string, write `\\[`). `rich-escape(s)` puts a `\` before every
  `[` and `]` in `s`, so it shows exactly as written (backslashes included):
  use it on text from the player, such as their name, before putting it into
  markup.
- A self-closing tag, `[icon coin/]`, is the same as `[icon coin]`; a
  self-closing style tag (`[b/]`) does nothing.
- Line breaks (`\n`) stay. With `"w"`, lines also break at spaces and between
  Chinese and Japanese characters, by the same rules as
  [`text-wrap`](text.md); a wrapped line drops the spaces it broke at. Icons
  and keys stay with the word next to them.

## Functions

| Function | What it does |
| --- | --- |
| `rich-text(text opts)` | A `group` draw command that draws the text. `text` is markup, or a list of spans from `rich-parse` (or built by code); `opts` are [below](#rich-text-options). |
| `rich-layout(text opts)`, `rich-draw(layout opts)` | `rich-text` in two steps. The layout (parsed, measured and wrapped) is plain data, so a game may keep it in the state while the text stays the same and only redraw it each frame; `"x"`, `"y"`, `"align"`, `"t"`, `"chars"`, `"color"`, `"outline"`, `"shadow"` and `"id"` may change between the two. |
| `rich-parse(text opts?)` | The spans, plain data: `{"text" "..."}`, `{"icon" name}` or `{"key" action}`, each with its style: `"color"`, `"b"`, `"i"`, `"font"` and `"fx"`, a list of `{"tag" name "args" {...}}`. |
| `rich-size(text opts)` | `[w h]` of the text as drawn, after wrapping. |
| `rich-length(text opts)` | How many characters `"chars"` counts, so a typewriter knows when it is done (pass the same `"w"`). `text` may be a layout from `rich-layout` instead, which costs nothing. |
| `rich-plain(text opts?)` | The text without tags, keys as their labels and icons left out: for a log, a screen reader or a search. |
| `rich-hit(layout x y opts?)`, `rich-rects(layout match opts?)`, `rich-pieces(layout opts?)` | The piece of a layout under a point, the boxes of the pieces whose span matches, and every piece with its place, for [clickable links](#links-and-hit-tests). |
| `rich-escape(s)` | `s` with every `[` as `[lb]`. |
| `rich-rainbow(glyph)` | A ready-made effect for a custom tag that colours each letter in its own hue, cycling with time. |

```yaml
rich-parse("a [b]bold[/b] word")
# [{"text" "a "} {"text" "bold" "b" true} {"text" " word"}]
```

### rich-text options

| Key | Meaning |
| --- | --- |
| `"x"` `"y"` | top left of the first line; with `"w"` and `"align"`, of the box |
| `"font"` `"size"` `"color"` | as for a `text` command (default the bitmap font, white) |
| `"outline"` `"shadow"` | as for a `text` command, over the whole text: every shadow, then every outline, then the letters |
| `"w"` | wrap lines to this width in pixels |
| `"align"` | `"left"`, `"center"` or `"right"`: each line on its own, around `x`, or inside `x`..`x + w` when `"w"` is given |
| `"t"` | time in seconds for `[wave]`, `[shake]` and custom effects. Keep it in the state (`s.t + in.dt` each update), so replays and online games draw the same |
| `"chars"` | draw only the first n characters, for a typewriter. Icons and keys count as one; line breaks and the spaces where lines wrap don't |
| `"binds"` | the input binding map `[key action]` reads |
| `"icons"` | `{name sprite-fields}` for `[icon name]`: `{"coin" {"sprite" "items" "region" "coin"}}`, or a sprite name. A name not in it draws the sprite `name` (`assets/name.png`) |
| `"icon-size"` | icon size in pixels (default the font's em) |
| `"tags"` | more [custom tags](#custom-tags) for this call |
| `"bold-font"` `"italic-font"` `"bold-italic-font"` | real fonts for `[b]` and `[i]` |
| `"id"` | an id for the group, for [`pick`](pick.md) |

A typewriter that finishes the line on a key press, then moves on. The layout
is made once per line and kept in the state (`examples/games/dialogue` does the same,
and redoes it when the language changes):

```yaml
OPTS =:: {"x": 48, "y": 236, "w": 544, "font": "outfit", "size": 22}

defn say(s text):
  =>: assoc(s "layout" rich-layout(text OPTS) "shown" 0)

defn update(s in):
  total =: rich-length(s.layout)
  shown =: min(total (s.shown + (40 * in.dt)))
  if in.pressed.space:
    then: if((shown < total) assoc(s "shown" total) say(s next-line(s)))
    else: assoc(s "shown" shown)

# in view:  rich-draw(s.layout assoc(OPTS "t" s.t "chars" int(s.shown)))
```

Laying text out (parsing, measuring, wrapping) is most of the cost: about a
millisecond for a few lines of dialogue on ysc, against a tenth of that to draw
a kept layout. `rich-layout` (and so `rich-text`) remembers the last 256 layouts
it made, by the text and the options that change a layout (`"font"`, `"size"`,
`"w"`, `"icon-size"`, `"binds"`, `"tags"`, the bold and italic fonts) and
`rich-tags`: the same text drawn every frame is laid out once. Tags whose
function returns different markup for the same arguments would be remembered
too, so keep them pure.

## Links and hit tests

A span may carry keys rich text doesn't know, such as `"link"` (the spans
[`md-parse`](../markdown.md) makes have it). They stay on each piece of the
layout, and neighbouring spans with different keys stay separate pieces even
in the same colour. So a game can find what is under the mouse:

```yaml
OPTS =:: {"x": 20, "y": 40, "w": 400, "font": "outfit", "size": 18}
TEXT =:: [{"text": "Read the "}, {"text": "manual", "link": "manual", "color": "#8cf"}, {"text": "."}]

defn update(s in):
  layout =: rich-layout(TEXT OPTS)
  p =: rich-hit(layout in.mouse.x in.mouse.y OPTS)
  link =: p && get(p "link")
  s2 =: assoc(s "hover" link)
  if (link && in.mouse.pressed): assoc(s2 "page" link) s2

defn view(s):
  layout =: rich-layout(TEXT OPTS)
  under =: if(s.hover rich-rects(layout {"link" s.hover} OPTS) [])
  lines =: mapv(fn([[x y w h]] hash-map("rect" vector(x ((y + h) - 2) w 1) "color" "#8cf")) under)
  =>: vec(concat([rich-draw(layout OPTS)] lines))
```

| Function | What it does |
| --- | --- |
| `rich-hit(layout x y opts?)` | The piece under the point, or nil. A piece is a run of letters from one span (or an icon or a key) with every key of its span, `"text"` (or `"icon"`, or `"key"` and its `"label"`), its box on screen `"x"` `"y"` `"w"` `"h"` (the line's height), `"line"` (from 0) and `"n"` (its first character's index, as `"chars"` counts). |
| `rich-rects(layout match opts?)` | `[x y w h]` of each piece whose span matches, in reading order, for underlines and hover highlights. `match` is a key (`"link"`: pieces that have it), a map (`{"link" "manual"}`: pieces with those values) or a function of a piece. A link that wraps, or that has a bold word inside, gives a box per piece. |
| `rich-pieces(layout opts?)` | Every piece with its place, in reading order. Line breaks and the spaces where a line wraps aren't pieces. |

`opts` are the ones `rich-draw` gets: `"x"`, `"y"`, `"w"` and `"align"` place
the text (without them it sits at 0, 0). Effects (`[wave]`, `[shake]`) and
`"chars"` don't move or hide pieces here.

## Custom tags

A game adds its own tags by defining `rich-tags` in `main.ys` (every call sees
it) or passing `"tags"` to one call. Each tag is one of:

- **A string**: markup that takes the tag's place. `{value}` and other
  `{arg}` placeholders are filled from its arguments.
- **A map**: a style for the text inside: `"color"`, `"b"`, `"i"`, `"font"`.
  It may also hold `"glyph"`, an effect (below), and `"text"`, a function of the
  arguments map that returns markup to put in the tag's place.
- **A function**: a per-letter effect, like Godot's custom `RichTextEffect`.

```yaml
# [pulse]...[/pulse]: letters fade in and out, one after the other.
defn pulse(g):
  a =: 0.6 + (0.4 * clojure::math/sin((g.t * 6) - (g.n * 0.5)))
  assoc g "color": rgba(255 255 255 a)

# After the functions it names.
rich-tags =: hash-map("hero" "[color=gold][b]Ana[/b][/color]" "npc" "[color=#8cf][i]{value}[/i][/color]" "warn" {"color" "red" "b" true} "rainbow" rich-rainbow "pulse" pulse)
```

An effect gets one map per letter and returns it changed, or nil to hide the
letter. The map holds `"char"` (the letter, a string), `"x"` and `"y"` (its top
left on screen), `"w"` (its width), `"color"`, `"n"` (its index in the text),
`"word"` (the number of its word, from 0; a space has that of the word before),
`"t"` (opts' time) and `"args"` (the tag's arguments). Change `"x"`, `"y"`,
`"color"` or `"char"`, or give it a `"scale"` (a number or `[x y]`) or a `"rot"`
(radians), which turn the letter with its outline and shadow about its own
middle. An icon or a key takes them too.

```yaml
# [pop]...[/pop]: letters jump in one after the other, a little past their size.
defn pop(g):
  k =: (g.t - (g.n * 0.05)) / 0.5
  when (k > 0):
    =>: assoc(g "scale" ease("out-back" min(1 k)))
```

`g.word` in place of `g.n` brings the text in word by word; a Chinese or Japanese character is
a word of its own, unless a line can't break beside it.

Effects nest: `[wave][rainbow]...[/rainbow][/wave]` runs both. Keep effects
pure (use `"t"` and `"n"`, not a clock or `roll`), so every player and every
replay draws the same.

A game's tag with a built-in name replaces the built-in one. An expanding tag
may use other tags, itself included, up to 64 expansions per text; after that
the tag stays as plain text.

## Other tools

The markup is close to what other tools use, so text moves between them with
little or no change:

- **Godot's RichTextLabel** uses the same style: `[b]`, `[i]`, `[color=...]`,
  `[wave]`, `[shake]`, `[lb]`/`[rb]` mean the same here. Godot's `[wave amp=50]`
  and `[shake level=5]` use other units, and tags we don't have (`[url]`,
  `[font_size]`, `[table]`) stay as text.
- **Yarn Spinner** markup is BBCode-like too. Its attributes
  (`[wave size=2]`), self-closing tags (`[icon coin/]`), close-all `[/]`,
  `[nomarkup]` and `\[` escapes parse the same way. Yarn's own `[select]`,
  `[plural]` and `[ordinal]` markers are replaced by the
  [yarn plugin](../plugins/yarn.md) before its lines reach `rich-text`; written
  straight into `rich-text` they stay as text.
- **Ink** and **LDtk** text fields pass the tags through untouched, so a line
  from either can go straight to `rich-text`.
- **Translation tools**: Weblate's BBCode check catches broken or missing tags
  in a translation, and Crowdin can lock tags so translators move but can't
  change them.

## Gotchas

- YAML reads `[b]Bold[/b] text` at the start of a value as a list: quote it,
  `'[b]Bold[/b] text'`.
- In YS code, a space followed by `#` starts a comment, and `: ` starts a
  mapping, even inside a call: `rich-text("[color #8cf]x" ...)` and
  `rich-text("Note: hi" ...)` break the line. Put such markup in a value of its
  own, `NOTE =: "Note: [color=#8cf]hi[/color]"`, or in a `lang/` file.
- Effects draw each letter as its own text command, which costs more than a
  plain run. A few hundred letters a frame is fine.
- A layout is remembered, but a text that changes every frame (a counter, a
  typewriter that grows the string) is laid out each time: keep the layout
  (`rich-layout`) in the state and draw it with `rich-draw` (`"chars"` types it out).
