# html: HTML as YAML data

An optional package, not part of the prelude: write HTML as YAML (or YS) data, in the
style of [Pug](https://pugjs.org). Keys are elements, values are their content, and text
and attribute values are escaped. It builds on the [template](template.md) package, so a
tree can also be a template with `if`, `each`, `include`, layouts and blocks. It is plain
YS in [`plugins/html/`](../../plugins/html/) and runs the same in games and in
[gay-server](../server.md) apps.

```yaml
page =::
- doctype: html
- html(lang=en):
  - head:
    - title: Library
  - body:
    - h1.title#top: Books
    - ul:
      - each b in books:
        - li:
          - a(href="/books/{{b.id}}"): '{{b.title}}'
      - else:
        - li.empty: Nothing yet

html-render(page {"books" books})
```

## Using it

In a game, name it in `config()`'s `requires:` (it loads `template` too):

```yaml
defn config()::
  title: My game
  requires: [html]
```

In a gay-server app, name it in `app.yaml`: `requires: [html]`.

Every name starts with `html-`. (gay-server's own `html(text)` is its reply helper; the
package doesn't change it.)

## Two ways to render

| Call | Gives |
|---|---|
| `html-string(tree)` | the tree as HTML. Every string is text, never a template, so this is the one for trees built in code from data you didn't write |
| `html-render(t data [opts])` | the tree as a template, rendered with data: strings and attribute values may hold `{{ }}` tags, and keys may be `if`, `each`, `include` and so on |
| `html-render-block(t name data [opts])` | only the `block name` of a tree or of a layout it extends (an htmx fragment) |
| `html-parse(tree [name])` | the tree parsed once, as a template, to render often |
| `html-parse-all(map)` | every tree in a name → tree map parsed (text values are template text) |
| `html-template(tree)` | the tree as template text, to see what it becomes |
| `html-escape(text)` | `&`, `<`, `>`, `"` and `'` as entities |

`html-render` takes the same `opts` as `template-render`, except that `"escape"` is
`html-escape` unless you give one, and `"partials"` may hold trees as well as template
text.

## Elements

A key is an element: a tag, then `.class`es and an `#id`, then attributes in
parentheses. A key without a tag is a `div`:

```yaml
p: Hello                       # <p>Hello</p>
p.lead.big#intro: Hello        # <p id="intro" class="lead big">Hello</p>
.card: Hi                      # <div class="card">Hi</div>
a(href=/books target=_blank): Books
input(type=checkbox checked):  # a bare attribute; no value
button(hx-post=/like hx-target="#count"): Like
```

Attribute values are written bare (up to a space, comma or `)`), or in `"` or `'` quotes
for spaces. In a template they may hold `{{ }}` tags, spaces and all:
`a(href="/books/{{b.id}}")`. In a template, `name?=expr` gives the bare attribute only
when `expr` is true: `input(type=checkbox checked?=t.done)`,
`option(selected?="kind | eq 'b'")`.

`hx-*` attributes for [htmx](https://htmx.org) are attributes like any other:
`button(hx-delete="/todos/{{t.id}}" hx-target="#todo-{{t.id}}" hx-swap=outerHTML)`. See
docs/server.md, "htmx", and `examples/server/htmx-todo`.

YAML reads a key starting with `#` as a comment, so quote it (`"#main": ..`) or write
`div#main`.

The value is the content:

- text or a number: text, escaped
- a list: children, in order. Each item is text or a one-key map
- a map: its entries in order. For several children, a list is clearer and keeps the
  order for sure
- nothing (`p:`): an empty element

Void elements (`br`, `img`, `input`, `meta`, `link`, `hr` and the rest) have no closing
tag, and content in one is an error.

### Attributes from data

The first item of an element's list can be an `&` map of attributes (as Pug's
`&attributes`), which is how code passes values that can't go in the key:

```yaml
html-string({"a.btn" [{"&" {"href" url "class" "big" "hidden" false}} "Open"]})
# <a class="btn big" href="...">Open</a>
```

`true` gives a bare attribute, `false` and `nil` leave it out, a list is joined with
spaces, and classes from the key and from `&` add up. YAML needs the key quoted: `"&":`.

### Other keys

| Key | Makes |
|---|---|
| `doctype: html` | `<!DOCTYPE html>` (`html` when empty) |
| `raw: <b>hi</b>` | the text as it is, not escaped |
| `comment: text` | `<!-- text -->` |

## Templates

With `html-render`, strings are template text (`'{{b.title}}'`; quote them in YAML,
since `{` starts a YAML map), and these keys are the template package's tags:

| Key | Template |
|---|---|
| `if x:` / `else if y:` / `else:` | `{{#if x}}` .. `{{else if y}}` .. `{{else}}` .. `{{/if}}`. The `else` items follow the `if` in the same list |
| `unless x:` | `{{#unless x}}` |
| `each x in xs:` / `each x, i in xs:` / `each xs:` | `{{#each xs as x, i}}`; an `else:` after it is for an empty list |
| `with x:` / `with x as y:` | `{{#with x}}` |
| `include card:` / `include card title="New" post=p:` | `{{> card ...}}`, a partial with locals |
| `extends layout:` | `{{#extends layout}}`, with `block` keys inside |
| `block name:` | `{{#block name}}`: a layout's slot with default content, or a page's content for it |

Conditions and values are the template package's expressions, filters included:
`if kind | eq "post":`.

```yaml
layout =::
- doctype:
- title:
  - block title: Library
- main:
  - block content:

books =::
  extends layout:
  - block title: Books
  - block content:
    - ul#books:
      - block items:
        - each b in books:
          - li: '{{b.title}}'

opts =: {"partials" {"layout" layout}}
html-render(books data opts)                     # the whole page
html-render-block(books "items" data opts)       # only the <li>s
```

## Escaping

- Text and attribute values are escaped (`&`, `<`, `>`, `"`, `'`), and attributes are always
  written in `"` quotes. In `html-render`, every `{{ value }}` goes through `html-escape`.
- `{{{ value }}}` (or `{{& value }}`) puts a value in unescaped, for HTML you made yourself.
- `raw:` is markup you wrote, put in as it is. In a template it is still template text, so a
  `{{ value }}` inside it is escaped: `raw: '<i>{{name}}</i>'`.
- Attribute names can't hold spaces, quotes, `<`, `>`, `/`, `=`, `&` or braces; a name that
  does (say, an `&` map key from data) is an error. `hx-on:click`, `@click` and `:class` are fine.
- Escaping doesn't check what a URL does: `a(href="{{url}}")` with a `javascript:` URL that a
  player typed still runs it. Check the scheme (or start it with `/` or `https://`) before
  putting a typed URL in `href`, `src` or `action`.
- `html-render` treats every string in the tree as a template, so build trees from typed data
  with `html-string`, or pass the data in `data` rather than in the tree.

HTML comes out on one line, without added spaces, so put spaces between inline
elements yourself (`[Hello, " ", {b: you}]`).

Not built yet: pretty-printed output, Pug's `+mixin`s and inline text after a key
(`p Hello`).
