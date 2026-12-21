# tree-sitter-ys

A [tree-sitter](https://tree-sitter.github.io) grammar for YS, the YAMLScript that GAY Engine
runs: syntax highlighting in Neovim, Helix and Zed, and [ast-grep](https://ast-grep.github.io)
rewrites over `.ys` files. Setup for each: [docs/lsp.md](../docs/lsp.md), "Syntax highlighting
(tree-sitter)" and "Rewriting code with ast-grep".

- `grammar.js`: the grammar. `src/scanner.c`: the YAML layout it can't say in rules
  (indentation as zero-width NEWLINE, INDENT and DEDENT tokens, the `:` `::` `=:` `=::`
  separators, `- ` items, block scalars). `src/parser.c` and the rest of `src/` are generated
  (`just ys-grammar generate`, tree-sitter-cli 0.25, ABI 14 so Helix and Neovim 0.10 load it).
- `queries/highlights.scm` (Neovim and Zed capture names), `queries/helix/highlights.scm`,
  `zed/`: a Zed extension.
- `rules/`: ast-grep rules (`just ys-grammar fix`), with `../sgconfig.yml`.
- `test/corpus/`: tree-sitter's tests. `just ys-grammar test` runs them and parses every
  tracked `.ys` file, which must give no error.

It lives in this repository, not one of its own, because it follows this engine's YS (its own
front end, `crates/gay-ys-front`, not upstream YAMLScript's), and the test that matters is that
every `.ys` file here parses: a change to the syntax and to the grammar can be one pull
request. Editors take a grammar from a subfolder (Helix `subpath`, Zed `path`, a local path for
Neovim), so nothing needs a repository of its own until the grammar is published.
