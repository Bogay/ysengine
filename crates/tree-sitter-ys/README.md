# tree-sitter-ys

A [tree-sitter](https://tree-sitter.github.io/) grammar for YS as GAY Engine reads it. The engine
doesn't use it (`crates/gay-ys-front` compiles games). It is for tools that work on `.ys` files:
[ast-grep](https://ast-grep.github.io/) for searches and mechanical rewrites, and syntax
highlighting in editors.

It lives here and not in its own repo so that a change to the front end and to the grammar can be
one pull request: `tests/repo.rs` parses every `.ys` file in the repo and compares the result
with `gay-ys-front` (the same entries in the same places, each read as code or as text alike).
Editors that build a grammar from a git repo can be pointed at a folder in it.

## ast-grep

Needs ast-grep 0.51 or later (`npm i -g @ast-grep/cli`) and a C compiler. From the repo root:

```bash
scripts/ast-grep.sh run -l ys -p 'get($M "hp")'                             # search
scripts/ast-grep.sh run -l ys -p 'old-name($$$A)' -r 'new-name($$$A)' -U    # rewrite every file
scripts/ast-grep.sh scan                                                    # the rules in rules/
scripts/ast-grep.sh scan -U                                                 # and apply their fixes
```

The script builds the grammar into `out/` and passes `--custom-languages allow`, without which
ast-grep ignores the custom language in [`sgconfig.yml`](../../sgconfig.yml).

- `$X` is one form (a name, a call, a string, `(a + b)`), `$$$X` any number of them:
  `defn $NAME($$$ARGS): $BODY` finds every function.
- A call is the same node wherever it is, so `f($$$A)` also finds the `f(x)` in `s.f(x)`. The
  `f: a b` spelling is a `pair`: search for it as `f: $$$A`.
- `ast-grep run -l ys -p PATTERN --debug-query=ast` prints how a pattern parses.
- A rewrite only sees syntax. Run the tests of what it touched.

## Editors

All of them need the parser built as a shared library and the files in `queries/`. `just
tree-sitter-ys` makes `out/tree-sitter-ys.so`. [docs/lsp.md](../../docs/lsp.md) has the rest of
the setup for each editor.

**Neovim** (tested with 0.11.5):

```bash
site=~/.local/share/nvim/site
mkdir -p $site/parser $site/queries/ys
cp out/tree-sitter-ys.so $site/parser/ys.so
cp crates/tree-sitter-ys/queries/*.scm $site/queries/ys/
```

and `vim.treesitter.start()` in a `FileType` autocommand for `ys`.

**Helix** (tested with 25.07.1), with `name = "ys"` and no `grammar` line in `languages.toml`:

```bash
runtime=~/.config/helix/runtime
mkdir -p $runtime/grammars $runtime/queries/ys
cp out/tree-sitter-ys.so $runtime/grammars/ys.so
cp crates/tree-sitter-ys/queries/injections.scm $runtime/queries/ys/
sed -e 's/@property/@variable.other.member/; s/@number/@constant.numeric/; s/@boolean/@constant.builtin.boolean/' \
    -e 's/@string\.escape/@constant.character.escape/; s/@character/@constant.character/' \
    -e 's/@none/@variable/' crates/tree-sitter-ys/queries/highlights.scm > $runtime/queries/ys/highlights.scm
```

**Zed** takes a grammar only through an extension. In a dev extension's `extension.toml`:

```toml
[grammars.ys]
repository = "https://github.com/Bogay/ysengine"
rev = "<a commit>"
path = "crates/tree-sitter-ys"
```

with `languages/ys/config.toml` and `queries/highlights.scm` copied beside it. Not tested.

## Changing the grammar

`grammar.js` and `src/scanner.c` are written by hand. Everything else in `src/` is generated:

```bash
cd crates/tree-sitter-ys
npx tree-sitter-cli@0.27.3 generate --abi 14    # ABI 14 loads in older editors too
npx tree-sitter-cli@0.27.3 test                 # test/corpus
cargo test -p tree-sitter-ys                    # every .ys file in the repo
```

YS is YAML whose plain scalars are expressions, or text in data mode, and `key::` switches. So
the mode is part of the grammar (`_code_*` and `_data_*` rules) and the scanner does what needs
lookahead: indentation, whether a line holds a key, and where a key ends.

Differences from the front end, all chosen:

- A file with no header (the prelude, plugins) is code, not bare YAML.
- Mixed operators, `(a + b * c)`, are one `infix`. YS refuses to group them; `gay lint` says so.
- `? key` lines and the `:'text'` escape are not read, and a `:::` value is read as plain data (its
  scalars are code). Nothing in the repo uses the three.
- Mistakes the front end reports may parse.
