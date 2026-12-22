# ui-code: syntax colours for text areas

Syntax colours for [ui-text-area](ui-fields.md#text-area). The code is in
[`crates/gay-core/prelude/79-ui-code.ys`](../../crates/gay-core/prelude/79-ui-code.ys). Give the
area a `"syntax"` option and it colours the lines in view, one line at a time:

```yaml
ui =: ui-text-area(ui "code" [0 0 640 360] s.code {"font" "mono" "syntax" "ys"})
```

- `"syntax"`: `"ys"` (YAMLScript), `"yaml"`, `"md"` (Markdown), or a function
  of a line that gives its spans the way `ui-syntax-spans` does.
- Colours come from the ui theme's `"syntax"` map (`{kind colour}`), else the
  area's `"syntax-colors"` option, else `ui-syntax-dark`. `ui-syntax-light` is
  the same set for light grounds (each colour at least 4.5:1 on white). Kinds:
  `comment`, `string`, `number`, `key`, `keyword`, `name` (a name being
  defined), `punct`, `heading`, `code` and `link` (the last three for
  Markdown). Text in no span, or of a kind the map lacks, uses the text colour.
- `ui-syntax-spans(lang line)` is a line's spans, `[start end kind]` with
  character indexes, in order and not overlapping:
  `ui-syntax-spans("ys" "x =: 3")` is `[[2 4 "keyword"] [5 6 "number"]]`.

Only the rows in view are coloured, and the area keeps each line's colours until its text or the
colours change, so a big file costs about what a small one does. Each line is coloured on its own: a
string or a Markdown code block that runs over several lines is only coloured on its first line.
With `"wrap"`, each row of a wrapped line is coloured on its own too.

The editor's Code tool uses it for YS files and sets the theme's `"syntax"`
map to follow its light or dark theme.
