# Editing YS in your own editor (`gay lsp`)

`gay lsp` is a [Language Server Protocol](https://microsoft.github.io/language-server-protocol/)
server for YS games. It gives any editor with an LSP client the same checks as the scene editor's
[Code tool](editor.md#code):

- **Problems as you type**: syntax errors, unknown names, calls with the wrong number of arguments,
  unused locals (shown faded), names that replace a clojure.core or prelude name, and duplicate
  definitions.
- **Completion**: locals in scope, then the game's definitions, the prelude's and clojure.core's, each
  with its signature and doc comment. In a [package address](plugins.md#package-assets)
  (`pack://ui/b`, `/` triggers it) it offers the game's package files instead: its `plugins/` and
  the built-in plugins it `requires:`, only what each package `exports:`.
- **Signature help** for the call the cursor is in, with the current argument marked.
- **Hover**: a name's signature, its doc comment and where it is defined.
- **Go to definition**: across the game's files and into the prelude.
- **Find references**: every use of what the name under the cursor means: a local only in its
  scope, a game definition in all the game's files, a prelude definition in the prelude too. Uses in
  strings, comments and `.key`s don't count (a `.name()` call does).
- **Format document**: the [`gay fmt`](#gay-fmt) layout, as one edit (a file that
  doesn't compile is refused with the reason).

It speaks LSP over stdin and stdout (`--stdio` is accepted and ignored).

## What it reads

A file's game is the nearest folder above it with a `main.ys`. The server reads the game's YS
files from disk (`main.ys`, `src/*.ys`, `plugins/<name>/*.ys`, in the order the engine loads them)
and puts the unsaved text of the files open in your editor over them. Problems are reported for
the open files. A `.ys` file in no game is checked on its own, as if it were a `main.ys`.

A folder with an `app.yaml` is a [gay-server app](server.md): its program (`app.yaml` `main`,
`main.ys` by default) is checked against the server prelude and the built-in plugins `app.yaml`
requires, as `gay-server lint` does, so `redirect` and `html` are known and `draw-rect` is not.
Its prelude definitions go to a copy of the server prelude (`server-prelude-<hash>/prelude.ys`).

The prelude is built into the engine. To go to a prelude definition the server writes a read-only
copy of it to the cache folder (`prelude-<hash>/prelude.ys` under `GAY_ENGINE_CACHE`,
`$XDG_CACHE_HOME/gay-engine` or `~/.cache/gay-engine`, as for the [compiled prelude](performance.md)).
Hover, go to definition and find references work inside that copy too.

## VS Code

The engine has no VS Code extension. A generic LSP client extension can start `gay lsp` for
`.ys` files.

## Neovim (0.9 or later)

```lua
vim.filetype.add({ extension = { ys = 'ys' } })
vim.api.nvim_create_autocmd('FileType', {
  pattern = 'ys',
  callback = function(args)
    local main = vim.fs.find({ 'app.yaml', 'main.ys' }, { upward = true, path = vim.api.nvim_buf_get_name(args.buf) })[1]
    vim.lsp.start({ name = 'gay-engine', cmd = { 'gay', 'lsp' }, root_dir = main and vim.fs.dirname(main) })
  end,
})
```

## Helix

In `languages.toml`:

```toml
[language-server.gay-engine]
command = "gay"
args = ["lsp"]

[[language]]
name = "ys"
scope = "source.ys"
file-types = ["ys"]
roots = ["main.ys", "app.yaml"]
comment-token = "#"
grammar = "yaml"
language-servers = ["gay-engine"]
```

## Zed and others

Any client that starts a command and talks to it over stdio works: run `gay lsp` for files
ending in `.ys`, with the game folder (the one with `main.ys`, or `app.yaml` for a server app)
as the root.

## Syntax highlighting (tree-sitter)

`tree-sitter-ys/` is a [tree-sitter](https://tree-sitter.github.io) grammar for YS: the YAML
layout (indentation, `- ` items, flow collections, block scalars) and, in code mode, YS
expressions (calls, dot chains, vectors, maps, `( )` groups, `\( )` lambdas, regexes,
`:keywords`); `::` switches a value to data mode, as in YS. Every `.ys` file in the repository
parses with it, with no error (`just ys-grammar test`). Its highlight queries are
`tree-sitter-ys/queries/highlights.scm` (Neovim's capture names; later patterns win),
`queries/helix/highlights.scm` (Helix's names, first match wins) and the Zed extension in
`tree-sitter-ys/zed/`. Build the parser library once with `just ys-grammar build` (only a C
compiler: it writes `tree-sitter-ys/ys.so`).

**Neovim** (0.10 or later), with no plugin:

```lua
local grammar = vim.fn.expand('~/ysengine/tree-sitter-ys')   -- your checkout
vim.treesitter.language.add('ys', { path = grammar .. '/ys.so' })
vim.treesitter.query.set('ys', 'highlights', table.concat(vim.fn.readfile(grammar .. '/queries/highlights.scm'), '\n'))
vim.api.nvim_create_autocmd('FileType', { pattern = 'ys', callback = function(a) vim.treesitter.start(a.buf, 'ys') end })
```

**Helix**: in `languages.toml`, name the grammar in the `ys` language above (`grammar = "ys"`
in place of `"yaml"`) and add

```toml
[[grammar]]
name = "ys"
source = { path = "/home/you/ysengine/tree-sitter-ys" }
```

then run `hx --grammar build` and copy `tree-sitter-ys/queries/helix/highlights.scm` to
`~/.config/helix/runtime/queries/ys/highlights.scm`.

**Zed**: *zed: install dev extension* on `tree-sitter-ys/zed`, after pointing its
`extension.toml` at your checkout (`repository = "file:///home/you/ysengine"` and `rev` set to a
commit). Zed's precedence rules for overlapping captures have not been checked.

## Rewriting code with ast-grep

[ast-grep](https://ast-grep.github.io) finds and rewrites code by its syntax tree, and
`sgconfig.yml` at the repository root gives it the YS grammar (after `just ys-grammar build`).
ast-grep runs a grammar's library only when asked, so each command takes
`--custom-languages allow`:

```bash
ast-grep run --custom-languages allow -l ys -p 'vec(map($$$A))'                 # find
ast-grep run --custom-languages allow -l ys -p 'get(get($M $K) $J)' -r 'get-in($M [$K $J])' -U
just ys-grammar fix                  # every rule in tree-sitter-ys/rules, on every .ys file
```

`$NAME` matches one expression and `$$$NAME` any number. The rules in `tree-sitter-ys/rules`
are the lint's `vec-of-map` and `get-in` fixes for every `.ys` file (`gay lint --fix` rewrites a
game's own files; these also reach the prelude, plugins and tests). On the editor and the sample
games they give the same edits as `gay lint --fix`.

## `gay lint`

The same checks from the command line, for CI and scripts, with each rule's level set by the
game's `lint.yaml`: see [docs/lint.md](lint.md). The server reads `lint.yaml` too.

## `gay fmt`

Lays out YS files without changing what they mean:

```bash
gay fmt examples/games/pong            # main.ys, src/*.ys, plugins/<name>/*.ys and tests/*.ys
gay fmt examples/games/pong/main.ys    # one file
gay fmt --check examples/games/*       # change nothing; exit 1 when a file would change (for CI)
```

It fixes what the [`layout` rules](lint.md#rules-and-groups) find, except long lines: trailing spaces and tabs (kept inside
`|` and `>` block scalars, where they are part of the text), CRLF line ends, and the end of the file
(one newline, no blank lines after it). Each result is compiled and must give the same code as the
original, or the file is left as it was and named on stderr; a file that doesn't compile is left
alone too. It doesn't yet indent, wrap or align code.

## Limits

- A syntax error hides the file's other problems until it is fixed, because the file cannot be
  read further.
- Names made by a game's own macros (such as `defshader` bodies) are not checked.
- The first request analyses the prelude (about a quarter of a second); later ones reuse it, and
  only files whose text changed are analysed again.
- Find references matches names as written, so a name a macro builds can be missed.
- There is no rename yet.
