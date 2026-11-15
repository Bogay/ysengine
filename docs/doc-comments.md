# Doc comments and `gay-engine doc`

`gay-engine doc` writes an HTML reference, in the spirit of rustdoc, for the
prelude and for any games you name:

```bash
gay-engine doc                                # the prelude only
gay-engine doc games/snake editor --out out/doc
open out/doc/index.html                       # or xdg-open
```

The site has a page per module with a contents table, each definition's
signature, its doc and a link to the line in a source view; the prelude
modules also get their guide from `docs/prelude/<name>.md`. Search with the
box at the top (press `/`), or list everything on "All items". The pages are
plain files with relative links, so they open straight from disk.

| Flag | What it does |
|---|---|
| `--out DIR` | Where to write the site (default `out/doc`). |
| `--private` | Include internal definitions (names with `-impl-`, and `defn-`). |
| `--no-prelude` | Only the games you name. |
| `--missing` | Also list the public definitions that have no doc comment. |

## Writing doc comments

YAMLScript drops comments when it parses, so `gay-engine doc` reads the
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
  prelude's.
- **Internal names.** Definitions named with `-impl-` (the prelude's
  convention) and `defn-` functions are left out unless you pass `--private`.
