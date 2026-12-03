# Editing YS in your own editor (`gay-engine lsp`)

`gay-engine lsp` is a [Language Server Protocol](https://microsoft.github.io/language-server-protocol/)
server for YS games. It gives any editor with an LSP client the same checks as the scene editor's
[Code tool](editor.md#code):

- **Problems as you type**: syntax errors, unknown names, calls with the wrong number of arguments,
  unused locals (shown faded), names that replace a clojure.core or prelude name, and duplicate
  definitions.
- **Completion**: locals in scope, then the game's definitions, the prelude's and clojure.core's, each
  with its signature and doc comment.
- **Signature help** for the call the cursor is in, with the current argument marked.
- **Hover**: a name's signature, its doc comment and where it is defined.
- **Go to definition**: across the game's files and into the prelude.
- **Find references**: every use of what the name under the cursor means: a local only in its
  scope, a game definition in all the game's files, a prelude definition in the prelude too. Uses in
  strings, comments and `.key`s don't count (a `.name()` call does).
- **Format document**: the [`gay-engine fmt`](#gay-engine-fmt) layout, as one edit (a file that
  doesn't compile is refused with the reason).

It speaks LSP over stdin and stdout (`--stdio` is accepted and ignored).

## What it reads

A file's game is the nearest folder above it with a `main.ys`. The server reads the game's YS
files from disk (`main.ys`, `src/*.ys`, `plugins/<name>/*.ys`, in the order the engine loads them)
and puts the unsaved text of the files open in your editor over them. Problems are reported for
the open files. A `.ys` file in no game is checked on its own, as if it were a `main.ys`.

The prelude is built into the engine. To go to a prelude definition the server writes a read-only
copy of it to the cache folder (`prelude-<hash>/prelude.ys` under `GAY_ENGINE_CACHE`,
`$XDG_CACHE_HOME/gay-engine` or `~/.cache/gay-engine`, as for the [compiled prelude](performance.md)).
Hover, go to definition and find references work inside that copy too.

## VS Code

`editors/vscode` is a small extension that starts `gay-engine lsp` for `.ys` files and colours them
with VS Code's YAML grammar. It is not on the marketplace; install it from the folder:

```bash
cd editors/vscode
npm install
npx @vscode/vsce package          # makes gay-engine-ys-0.1.0.vsix
code --install-extension gay-engine-ys-0.1.0.vsix
```

Or open `editors/vscode` in VS Code and press F5 to try it in a development window.

Set `gayEngine.path` when `gay-engine` is not on your `PATH`; the server restarts when it changes. The command *GAY Engine: Restart the
YS language server* restarts it, for example after rebuilding the engine. If another extension
also claims `.ys` files (such as the YAMLScript extension), pick the language "YS (GAY Engine)" in
the status bar.

## Neovim (0.9 or later)

```lua
vim.filetype.add({ extension = { ys = 'ys' } })
vim.api.nvim_create_autocmd('FileType', {
  pattern = 'ys',
  callback = function(args)
    local main = vim.fs.find('main.ys', { upward = true, path = vim.api.nvim_buf_get_name(args.buf) })[1]
    vim.lsp.start({ name = 'gay-engine', cmd = { 'gay-engine', 'lsp' }, root_dir = main and vim.fs.dirname(main) })
  end,
})
```

## Helix

In `languages.toml`:

```toml
[language-server.gay-engine]
command = "gay-engine"
args = ["lsp"]

[[language]]
name = "ys"
scope = "source.ys"
file-types = ["ys"]
roots = ["main.ys"]
comment-token = "#"
grammar = "yaml"
language-servers = ["gay-engine"]
```

## Zed and others

Any client that starts a command and talks to it over stdio works: run `gay-engine lsp` for files
ending in `.ys`, with the game folder (the one with `main.ys`) as the root.

## `gay-engine lint`

The same checks from the command line, for CI and scripts, without an editor:

```bash
gay-engine lint games/pong games/delve      # one line per problem; exit 1 on an error
gay-engine lint games/pong --strict         # warnings fail too
gay-engine lint games/pong --max-line 120   # also flag lines longer than 120 characters
gay-engine lint games/pong --json           # {"dir": ..., "problems": [...]} per game
```

Each line reads `games/pong/main.ys:12:5: error unknown-name: unknown name foo`: the file, line and
column, the severity, the rule and the message. The rules:

| Rule | Kind | Severity | What |
|---|---|---|---|
| `syntax` | `syntax` | error | the file doesn't compile, or a built-in macro refuses a form |
| `infix-run-in-args` | `syntax` | error | an operator right after a parenthesised group in a call's arguments, `vector((a * b) + c d)`, which passes the operator as an argument; wrap the whole expression in parentheses |
| `unknown-name` | `unknown` | error | a name nothing defines |
| `wrong-arity` | `arity` | error | a call with a number of arguments the function doesn't take |
| `unused-local` | `unused` | warning | a local (`x =: ...`) nothing reads; `_x` is never flagged |
| `shadow-core` | `shadow` | warning | a definition that replaces a clojure.core name, for all code |
| `shadow-prelude` | `shadow` | warning | a game definition that replaces a prelude one (`# shadow-ok` above it silences both) |
| `duplicate-def` | `duplicate` | warning | two of the game's files define the same name |
| `trailing-whitespace` | `layout` | warning | spaces or tabs at the end of a line (not inside a `\|` or `>` block scalar, where they are text) |
| `crlf` | `layout` | warning | CRLF (`\r\n`) line ends |
| `final-newline` | `layout` | warning | no newline at the end of the file |
| `trailing-blank-lines` | `layout` | warning | blank lines at the end of the file |
| `long-line` | `layout` | warning | a line longer than `--max-line N` (only with it) |

The `layout` rules are the command's own: the editor and the language server leave them out, so
they don't flag a space while you type. `--no-layout` leaves them out here too. It checks a game's
`main.ys`, `src/*.ys` and `plugins/<name>/*.ys`; the editor's `{cmd: lint}` takes `layout: true` and
`max-line` for the same. Each problem's `kind` groups rules; `rule` names the one that found it.

## `gay-engine fmt`

Lays out YS files without changing what they mean:

```bash
gay-engine fmt games/pong            # main.ys, src/*.ys, plugins/<name>/*.ys and tests/*.ys
gay-engine fmt games/pong/main.ys    # one file
gay-engine fmt --check games/*       # change nothing; exit 1 when a file would change (for CI)
```

It fixes what the `layout` rules above find, except long lines: trailing spaces and tabs (kept inside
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
