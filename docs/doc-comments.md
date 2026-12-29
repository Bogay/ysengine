# Doc comments and `gay doc`

`gay doc` writes an HTML reference, in the spirit of rustdoc, for the
prelude, the engine's built-in and native plugins, and any games or plugin
folders you name:

```bash
gay doc                                # the prelude and the engine's plugins
gay doc examples/games/snake editor --out out/doc
gay doc path/to/my-plugin --no-prelude # one plugin folder alone
gay doc hex spatial --no-prelude       # built-in or native plugins by name
open out/doc/index.html                       # or xdg-open
```

The site has a page per module with a contents table, each definition's
signature, its doc and a link to the line in a source view; the prelude
modules also get their guide from `docs/prelude/<name>.md`. Search with the
box at the top (press `/`), or list everything on "All items". The pages are
plain files with relative links, so they open straight from disk.

## Plugins

Each plugin gets a page of its own with what its `plugin.yaml` says (its
description, id, version, kind, engine, the plugins it requires, linked when
they are in the site, licence and repository), its README.md and a table of
its modules, one per top-level `.ys` file:

- **A plugin folder** is one with a `plugin.yaml` or `.ys` files and no
  `main.ys` (a folder with `main.ys` is a game). Its name is the manifest's
  `name`, else the folder's, so an unpacked `trail-1.2.0/` is still `trail`.
  A manifest that doesn't check is a warning, and the page is made anyway.
- **Built-in plugins** (`requires: [hex]`) also get their guide,
  `docs/plugins/<name>.md`, as a Guide page.
- **Native plugins**, Rust functions in the engine, list each function with
  its arguments and its line of docs. One that is the native half of a
  built-in plugin (`yarn`, `avg`, `slice`) is that plugin's `native` module.
- **`kind: wasm` plugins** list the functions from `functions:` with their
  `args` and `doc`, and **`kind: source` plugins** (and native plugins with a
  source) list their operations with the `source-call` or `source-open` that
  asks for each.

Names in a game's or plugin's docs link to its own definitions first, then
to the prelude's, then to the built-in and native plugins'.

`gay pkg pack` and `gay pkg publish` warn (and go on) when public
definitions of the plugin have no docs (a doc comment, or `doc:` for a
`kind: wasm` function or a source's operation), naming the first few:
`gay doc <folder> --no-prelude --missing` lists them all.

| Flag | What it does |
|---|---|
| `--out DIR` | Where to write the site (default `out/doc`). |
| `--private` | Include internal definitions (names with `-impl-`, and `defn-`). |
| `--no-prelude` | Only what you name: no prelude and no built-in or native plugins but those named. |
| `--no-builtin` | Leave out the built-in and native plugins you don't name (the prelude stays). |
| `--missing` | Also list the public definitions that have no doc comment. |
| `--json` | Print what was read as JSON instead of writing pages (see below). |

## Writing doc comments

YAMLScript drops comments when it parses, so `gay doc` reads the
source text. Plain `#` comments are the doc comments; nothing special is
needed:

```yaml
# ---- sprite: frame animation over named atlas regions ----
# Notes about the whole module. A blank line ends the module doc.
#   {"frames" ["run-1" "run-2"] "fps" 10}

# Name of the frame (atlas region) showing at time t.
defn anim-frame(anim t):
  ...

# ---- players
# Text after a heading line is the section's introduction.

# Switch a player to the named animation. Calling this every update with
# the same name doesn't restart it:
#   anim-play(s.anim "run")
defn anim-play(player name):
  ...
```

- **A definition's doc** is the block of `#` lines directly above a top-level
  `defn`, `defn-`, `defmacro`, `def`, `defshader` or `name =:`, with no
  blank line between. The first sentence is its summary in lists and search.
- **Groups.** Undocumented one-line definitions right below another one-liner
  join its entry (`ease-in-sine`, `ease-out-sine`, `ease-in-out-sine`).
- **The module doc** is the file's first comment block when a blank line
  follows it (or when it starts with a `# ----` heading). In a heading
  `# ---- name: summary ----`, the part after the colon is the module's
  one-line summary; otherwise the doc's first sentence is.
- **Sections.** A comment block on its own (a blank line after it) that starts
  with `# ---` opens a section: its title is the heading up to a colon, the
  rest is the section's introduction, and the definitions after it are
  listed under it. Other loose comments are left out.
- **Text.** Lines indented by two or more spaces after the `#` are code
  examples. `` `backticks` `` mark inline code. Names of definitions link to
  their docs when they look like code: with a `-`, `?` or `!` in them
  (`anim-frame`, `hit?`), called with `(` (`fx(...)`), or alone in backticks
  (`` `fx` ``). A game's names link to its own definitions first, then to the
  prelude's, then to the built-in and native plugins'.
- **Internal names.** Definitions named with `-impl-` (the prelude's
  convention) and `defn-` functions (which only their own plugin sees) are left out unless you pass `--private`.

Every public name of the prelude and the engine's plugins has a doc comment (a test in
`crates/gay-devtools/src/doc.rs` checks it). YS has no types, so say in words what each argument is
when its name doesn't, what the function returns, and when that is nil.

## On the website

The project's website shows the same reference under
[API](https://gay-engine-website.bogay.workers.dev/doc/), in its own look and with its own search,
which finds functions and docs together. The guides stay under Docs, and the two link to each
other: a plugin's page in `docs/plugins/` has no table of functions, but a link to its reference. A
plugin of one module is one page there. `scripts/website-api.sh` makes the pages:

```bash
cargo build --release
scripts/website-api.sh                 # writes website/content/api/
target/release/gay-server dev website  # /doc/ shows it
```

## Making the pages another way

`gay doc` reads in Rust and writes in YS. The Rust half
(`crates/gay-devtools/src/doc.rs`) reads the `.ys` files, the manifests, the
READMEs and guides into one map; `gay doc --json` prints that map. The pages
come from `crates/gay-devtools/src/doc/site.ys`, a [script](scripts.md) built
into the binary that renders the Markdown with `md/page`, links the names
and writes each page. To make pages of your own, such as a site with
another look, read the JSON in a script of yours:

```yaml
!ys-0
defn main(json-file):
  asks:
    site =: ask(read-file(json-file))
    doc =: json/load(site)
    say: str(count(doc.packages) ' packages')
```

```bash
gay doc --json > out/doc.json
gay script count.ys out/doc.json
```

## Cost

Reading is quick; rendering the engine's whole site (about 290 pages) takes
about 1.5 seconds, most of it in site.ys linking the names in every page.

