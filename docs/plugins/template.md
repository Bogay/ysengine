# template: text templates

An optional package, not part of the prelude: fill text with data using `{{ }}` tags.
It works for any text, such as HTML pages, emails, config files, save names or a
dialogue line. It is plain YS in [`plugins/template/`](../../plugins/template/) and
runs the same in games and in [gay-server](../server.md) apps. That makes it the base
for server-rendered pages: layouts, partials, escaping, and one block rendered on its
own for a partial update.

```yaml
template-render("Hi {{name}}!" {"name" "Ann"})     # "Hi Ann!"
```

## Using it

In a game, name it in `config()`'s `requires:`, on one line:

```yaml
defn config()::
  title: My game
  requires: [template]
```

In a gay-server app, name it in `app.yaml`:

```yaml
requires: [template]
```

To change the package, copy `plugins/template/` into your game's `plugins/template/`;
the game's own copy wins. Every name starts with `template-`.

## Rendering

| Call | Gives |
|---|---|
| `template-render(t data [opts])` | the text `t` makes with `data` |
| `template-render-block(t name data [opts])` | only the `{{#block name}}` of `t` or of a layout it extends |
| `template-parse(text [name])` | `text` parsed once, to render many times. `name` goes in error messages |
| `template-parse-all(map)` | every value of a name → text map parsed (for `partials`) |
| `template?(x)` | true for what `template-parse` gives |
| `template-blocks(t)` | the names of `t`'s own blocks, sorted |

`t` is either text or what `template-parse` returns. Text is parsed on every call, so
parse templates you use often once, for example in a constant or in `init`. A parsed
template is a plain map, so it can go in a game's state.

`opts`:

| Key | What it does |
|---|---|
| `"escape"` | `fn(text)` that every `{{ value }}` goes through. By default nothing is escaped, since a template can make any kind of text. For HTML, pass an HTML escaper, such as the [html](html.md) package's `html-escape` (its `html-render` passes it for you) |
| `"partials"` | `{name template}` for `{{> name}}` and `{{#extends name}}` |
| `"filters"` | `{name fn(value & args)}`, added to the built-in filters |
| `"functions"` | `{name fn(args body)}` for [`{{#call name}}`](#calling-a-function) |
| `"strict"` | `true`: a value that isn't there is an error instead of `""` |

## Tags

```text
{{ path }}                   a value, through "escape"
{{ path | filter arg }}      a value through filters, left to right
{{{ path }}}   {{& path }}   a value that is not escaped
{{! a comment }}
{{#if x}} .. {{else if y}} .. {{else}} .. {{/if}}
{{#unless x}} .. {{/unless}}
{{#each xs}} .. {{else}} .. {{/each}}
{{#each xs as x, i}} .. {{/each}}
{{#with x}} .. {{/with}}     {{#with x as y}} .. {{/with}}
{{> name}}  {{> name ctx}}  {{> name k=v k2="text"}}
{{#extends name}} {{#block b}} .. {{/block}} {{/extends}}
{{#block b}} default {{/block}}
{{#call name k=v}} body {{/call}}
{{#arg k}} text {{/arg}}     {{#arg k expr}}{{/arg}}     inside {{#call}}
```

### Values

A path is names joined by dots: `user.name`, `items.0.title` (a number picks from a
list). `.` or `this` is the current value. A value can also be a literal: `"text"`,
`'text'`, `12`, `1.5`, `true`, `false` or `nil`.

The first name is looked up from the innermost scope outwards, so inside
`{{#each items}}` a name is first looked for in the item, then in the data around it.
Nothing found gives `""` (or an error with `"strict"`).

`nil` prints as nothing, text as itself, numbers and booleans as written, and lists and
maps as JSON.

### Truth

`{{#if}}`, `{{#unless}}`, `{{#with}}` and `{{#each}}`'s `{{else}}` treat `nil`, `false`,
`""` and empty lists and maps as false. Everything else is true, **0 included**.

### Filters

`upper`, `lower`, `trim`, `count`, `json`, `default x` (x when the value is false),
`eq x` (true when the value is x), `not`, `join sep` (", " by default), `first`, `last`,
`get key`. Arguments are values, so they can be literals or paths. Filters work in
blocks too: `{{#if kind | eq "post"}}`.

Add your own with `"filters"`:

```yaml
opts =: hash-map("filters" hash-map("money" \(str("$" fmt-fixed(_ 2)))))
template-render("{{price | money}}" {"price" 3.5} opts)      # "$3.50"
```

A filter's result is escaped like any value.

### Loops

`{{#each xs}}` runs its body for each item of a list, or each `[key value]` of a map.
Without `as`, the item is the current value (`{{.}}`, `{{name}}`). With `as x, i`, the
item is `x`, the index (or a map's key) is `i`, and the current value stays what it was.
Inside, `@index`, `@first`, `@last` and `@key` are set. `{{else}}` is what an empty list
makes.

### Partials and locals

`{{> card}}` renders the partial `card` (from `"partials"`) with the current data.
`{{> card post}}` renders it with `post` as the current value, and
`{{> card title="New" post=item}}` gives it locals, which it sees first; the data around
the tag stays visible. A partial can include others, up to 64 deep.

### Layouts and blocks

A layout names the blocks a page may fill, with default content:

```html
<!-- partial "layout" -->
<title>{{#block title}}My site{{/block}}</title>
<main>
{{#block content}}{{/block}}</main>
```

A page extends it and fills blocks. Anything else inside `{{#extends}}` is ignored:

```html
{{#extends layout}}
{{#block title}}Books{{/block}}
{{#block content}}
<ul>{{#each books}}<li>{{title}}</li>{{/each}}</ul>
{{/block}}
{{/extends}}
```

Layouts can extend other layouts. The page closest to the call wins when two fill the
same block. Blocks are rendered with the page's data.

### One block alone

`template-render-block(t "content" data opts)` renders only that block. It looks in the
page first, then in its layouts. This is how a server answers a request that wants
only part of a page, such as an htmx request (see `examples/server/pages`):

```yaml
if header(req "hx-request"):
  html: template-render-block(views.books "list" data opts)
  html: template-render(views.books data opts)
```

### Calling a function

`{{#call name}}` puts in the text that a function from `"functions"` returns. The function gets a map
of arguments and the text its body makes:

```yaml
defn shout(args body): str(body clojure::string/join(repeat(args.n "!")))
opts =: hash-map("functions" hash-map("shout" shout))
template-render("{{#call shout n=3}}Hi {{name}}{{/call}}" {"name" "Ann"} opts)     # "Hi Ann!!!"
```

Arguments are `k=v` values, as for a partial. `{{#arg k}}Hi {{name}}{{/arg}}` directly inside the call
gives one as text, and `{{#arg k name | upper}}{{/arg}}` one as an expression with filters. The body's
values are escaped as usual, but the arguments and the text the function returns are not, so a
function that makes HTML escapes its arguments itself. The [html](html.md) package's
components do that.

### Lines and blank space

A line holding only a block tag (`{{#..}}`, `{{/..}}`, `{{else}}`, `{{> ..}}` or
`{{! ..}}`) and blanks is removed with its line break, so block tags can sit on their own
lines without leaving blank lines. The partial's text keeps its own indentation. Tags in
the middle of a line leave the line as it is.

### Errors

Mistakes stop with the template's name and line, such as `page line 4: {{#if}} has no
{{/if}}`, an unknown filter (with the known ones), or a missing partial (with the known
ones).

## In a gay-server app

[`examples/server/pages`](../../examples/server/pages/) is a small app with a layout, a page per route,
a partial per row, values escaped for HTML, and the list block alone for `HX-Request`.
It parses its templates once when the app loads:

```yaml
views =:
  template-parse-all::
    layout: |
      <title>{{#block title}}Library{{/block}}</title>
      ...
defn view(name data): template-render(get(views name) data {"escape" esc "partials" views})
defn home(req): html(view("home" {"who" get(req.query "who" "reader")}))
```

The [html](html.md) package writes the same pages as YAML data, Pug-style, and escapes
values by default, and gay-server has htmx helpers (docs/server.md, "htmx"). Not built
yet, for later server-rendered UI work: forms (reading and refilling
fields, errors per field), CSRF tokens, and a views convention (a `views/` folder
loaded as partials). gay-server can't read files yet, so an app's templates live in
its YS for now.
