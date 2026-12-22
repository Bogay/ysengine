# markdown: Markdown as plain data

[`crates/gay-markdown`](../crates/gay-markdown/) parses Markdown with
[pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) (CommonMark,
plus GitHub's tables, task lists, strikethrough and alerts, footnotes,
`[[wiki links]]`, `{#id}` heading attributes and YAML front matter) into plain
data a game draws, and does the chores a notes app needs around it: search
across many notes, an outline, word counts and HTML export.

```yaml
defn config():
  title: Notes
  requires: [markdown]
```

| Function | Gives |
|---|---|
| `md-parse(text)` | `{"blocks" [...] "outline" [...] "links" [...]}` (below) |
| `md-outline(text)` | the headings: `[{"level" 2 "text" "Tea" "line" 5 "id" "tea"}]` |
| `md-plain(text)` | the text without markup, a line per block (for a snippet or a screen reader) |
| `md-html(text)` | the text as HTML, from pulldown-cmark's writer (for an export) |
| `md-page(text opts?)` | a web page: `{"html" "meta" "title" "summary" "outline"}`, safe by default ([below](#web-pages)) |
| `md-search(notes query opts?)` | the notes holding every word of `query`, best first (below) |
| `md-words(text)` | `{"words" "chars" "cjk" "lines"}`: each Chinese, Japanese or Korean character counts as a word, and `chars` leaves out whitespace |

All of them are pure functions of their arguments, as every native plugin's
are: keep what they give in the state (a note's blocks, say) and make it again
when the text changes. On the desktop, `md-parse` takes about 6 ms on a
1,000-line note and `md-search` under 1 ms. Quirewell, in
[gay-engine-examples](https://github.com/Bogay/gay-engine-examples), is a notes
app built on it.

## Blocks

A document is a flat list of blocks in reading order, so a game draws it top
to bottom without walking a tree. Every block has `"kind"`, the 1-based
`"line"` it starts on and its `"end"` line in the source (so a click in a
preview can put the editor's cursor there), and nesting as numbers:

| Key | |
|---|---|
| `"indent"` | how many lists it is inside |
| `"quote"` | how many block quotes it is inside; `"alert"` names a GitHub alert (`"note"`, `"tip"`, `"important"`, `"warning"`, `"caution"`) |
| `"bullet"` | on the first block of a list item: `"-"`, or `"3."` in a numbered list |
| `"task"` | on a task item's first block: `true` (`- [x]`) or `false` (`- [ ]`) |
| `"footnote"` | on a footnote's first block: its label |

| `"kind"` | Other keys |
|---|---|
| `"heading"` | `"level"` 1 to 6, `"spans"`, `"text"` (its plain text), `"id"` (`{#id}` or a GitHub-style slug) |
| `"para"` | `"spans"`: a paragraph, or the text of a list item |
| `"code"` | `"text"`, and `"lang"` for a fenced block that names one |
| `"html"` | `"text"`: an HTML block, as written |
| `"meta"` | `"text"` and `"format"` (`"yaml"`): front matter between `---` lines at the top |
| `"rule"` | |
| `"table"` | `"align"` (`"left"`, `"center"`, `"right"` or `"none"` per column), `"head"` (a row) and `"rows"`; a row is a list of cells, a cell a list of spans |

A span is `{"text" s}` with its style: `"b"`, `"i"`, `"s"` (struck through),
`"code"`, `"sup"`, `"sub"`, `"link"` (the address) and `"wiki"` (true for a
`[[wiki link]]`, whose `"link"` is the page name). An image is
`{"image" src "text" alt}`, and a footnote reference `{"text" "[1]" "note" "1"
"sup" true}`. Neighbouring text in the same style is one span; a soft line
break is a space and a hard one `"\n"`.

```yaml
md-parse("# Tea\n\n- [ ] buy **綠茶**\n").blocks
# [{"kind" "heading" "level" 1 "line" 1 "end" 1 "text" "Tea" "id" "tea" "spans" [{"text" "Tea"}]}
#  {"kind" "para" "line" 3 "end" 3 "indent" 1 "bullet" "-" "task" false
#   "spans" [{"text" "buy "} {"text" "綠茶" "b" true}]}]
```

The spans are the shape the [rich text](prelude/rich.md) module takes: pass them
(after picking colours for links and code) to `rich-layout`, which wraps them,
between CJK characters too. The keys rich text doesn't know (`"link"`,
`"code"`) stay on each piece of the layout: `rich-hit` finds the link under the
mouse and `rich-rects` its boxes, for an underline (see
[links and hit tests](prelude/rich.md#links-and-hit-tests)).

`"links"` lists every link and image: `{"href" "text" "line"}`, with `"wiki"`
or `"image"` true for those; `"outline"` is `md-outline`'s list.

Heading ids are unique in a document, as GitHub makes them: the second
`## Setup` is `setup-1`. An id written as `{#id}` is kept as written.

## Search

`md-search(notes query opts?)` takes the notes as a map, `{name text}`, and a
query of words (a `"quoted phrase"` is one word). A note matches when every
word is in its name or its text; matching ignores case and full-width forms
(`ＴＥＡ` finds `tea`) and needs no spaces between words, so it works the same
for Chinese and Japanese.

```yaml
md-search(s.notes "綠茶 garden")
# [{"name" "茶庭" "score" 103 "title" true "count" 3
#   "hits" [{"line" 4 "col" 6 "len" 2 "snippet" "春天的茶庭裡，綠茶的新芽…" "at" 7}]}]
```

Results come best first: a word in the note's name counts 100, each match 1,
then names in order. Each hit gives the 1-based `"line"`, the `"col"` and
`"len"` of the match in characters (as `subs` and `count` count them), and the
line cut to `"context"` characters on each side as `"snippet"`, with the match
at `"at"` in it. `opts`: `"max-hits"` per note (5), `"limit"` notes (50),
`"context"` (24).

## Web pages

`md-page(text opts?)` is Markdown for a web site, in [gay-server](server.md)
(`requires: [markdown]` in app.yaml) or a game's export:

```yaml
page =: md-page(text {"md-links" ".html"})
# {"html" "<h1 id=\"setup\">Setup</h1>\n<p>First…"
#  "meta" "title: Setup\ntags: [a, b]\n"     the front matter's text, or nil
#  "title" "Setup"                          the first level-1 heading, or nil
#  "summary" "First steps, then more."      the first paragraph outside lists and quotes
#  "outline" [{"level" 1 "text" "Setup" "id" "setup" "line" 5}]}
meta =: yaml/load(page.meta)
```

Every heading in the HTML has the id its `outline` entry has, so a table of
contents links to `#id`. The front matter is left out of the HTML; read it with
`yaml/load`.

`opts`:

| Key | |
|---|---|
| `"raw-html"` | `false` (the default): HTML written in the text shows as text (`<b>` is `&lt;b&gt;`), a heading's `{...}` keeps only its `#id` and `.classes` (`{onclick=x}` is dropped), and a link or image whose address has a scheme other than `http`, `https` or `mailto` (`javascript:`, `data:`) gets an empty one, so text from anyone is safe to put in a page. `true`: kept as written, for text the site's own authors wrote |
| `"md-links"` | text to put in place of `.md` at the end of a relative link's path: with `".html"`, `[setup](guide.md#install)` links to `guide.html#install`; with `""` to `guide#install`. Links with a scheme or `//host`, and wiki links, stay as they are |

`md-html` is unchanged: pulldown-cmark's HTML of the whole text, raw HTML
included, with ids only on `{#id}` headings.
