# gay-ys-front

GAY Engine's YS front end: YS source to Clojure text. It is a Rust port of
the YAMLScript 0.3.7 compiler, the version that libys ships, and it gives the
same Clojure text as libys for every YS file in the repo and every input of
upstream's own test suite. It is PR 2 (YAML to YS AST) and PR 3 (YS AST to
Clojure) of the YS compiler plan (`ys-compiler/design.md`, section 8).

```text
source ─parse─▶ events ─documents─▶ one group per document
       ─compose─▶ node tree + mode ─resolve─▶ YS AST (ast::Node)
       ─build─▶ forms ─transform─▶ ─references─▶ ─construct─▶ ─print─▶ Clojure text
```

| Module | Upstream |
|---|---|
| `yaml` | `internal/goyamlparser`: go-yaml v4's scanner and parser (its libyaml port) |
| `events` | `core/src-glojure/yamlscript/parser.clj`: `*` masking, aliases, shebang |
| `compose` | `yamlscript/composer.clj` and the mode handling in `compiler.clj` |
| `resolve` | `yamlscript/resolver.clj` |
| `ast` | the resolved node maps (`{:xmap ...}`, `{:expr ...}`, ...) |
| `canon` | a text form of each stage up to the AST, the one the old parity tool compared with upstream |
| `reader` | `yamlscript/ysreader.clj` and the token regexes of `yamlscript/re.clj` |
| `build` | `yamlscript/builder.clj` |
| `transform` | `yamlscript/transformer.clj` and `transformers.clj` |
| `refs` | `yamlscript/references.clj` (`*name`, `*.a.b`, `*^`, ... in data) |
| `construct` | `yamlscript/constructor.clj` |
| `form` | the Clojure AST (`yamlscript/ast.clj`) and `yamlscript/printer.clj` |
| `compile` | `yamlscript/compiler.clj`: the stages, one document at a time |

One extension over upstream: a `defn` key's name may be namespaced,
`defn trail/push(t p): ...` (`re::DFNK` takes `fsym` as well as `ysym`),
which GAY Engine plugins use for their names (docs/plugins.md, "Names").
Upstream refuses it as an invalid defn key, so no upstream test case
changes.

Another: `defasks f(x): BODY` (and `defasks-`) is `defn f(x):` with BODY in an
`asks:` block (`build::in_asks`; docs/server.md, "Asks blocks"). Upstream reads
it as a call of `defasks`.

And `defkernel f(x): BODY` (and `defkernel-`) is `defn f(x): BODY` with `{:kernel true}` as the
function's attributes, which gay-ys compiles to a kernel (`construct::mark_kernel`; docs/kernels.md).

- `gay_ys_front::read(src)` runs the stages up to the YS AST and returns one
  `Document` per YAML document, or the first error.
- `gay_ys_front::compile(src)` returns the Clojure text, exactly as
  `yamlscript.compiler/compile` does in libys (`(+++ ...)` around each
  document's last form, `declare` and `(apply main ARGS)` added).
- `gay_ys_front::compile_blocks(src)` returns the same text as one `Block` per
  YAML document, with the 0-based source line of the document's first event
  (what upstream's compile observer reports). The ysc runtime can use it for
  a line map.

Error messages are upstream's, including go-yaml's `LoadError` text for YAML
syntax errors, and `Error::stage` says which stage failed.

## Upstream's quirks

The port copies what libys does, including where its Glojure build does
something odd:

- Glojure's `str/replace` doubles every `$` in the expression tokenizer's
  regex, so `$name` is never one token (`csym` takes it). (The same bug turned
  `*$` into `*$$` or `*$$$` when masking stars; that one is fixed here.)
- A shebang file that contains only comments fails to compose.
- go-yaml's `isBOM` checks the start of its read buffer, not the current
  character, so a BOM later in the input is not skipped and is an error.
- More than 8 functions in `declare` come out in Glojure's hash-map order
  (`form::glojure_key_order`), not source order.
- Numbers print as Glojure prints them: `0o17` in code is `17` (the `$10`
  replacement drops the `0o`), BigDecimal keeps its text (`+1.50M` is
  `+1.5M`), out of range floats in data print as nothing.
- The transformer rebuilds `xmap` and `dmap` nodes as hash maps, so an anchor
  becomes their first key: an anchored code mapping is left unconstructed (an
  error when printed), and a second transform of it fails or loses the
  mapping. `Node::anchor_first` tracks this.
- A `dmap` body is a seq after the transformer, so stripping used anchors
  from a data document does not reach into it.
- A document, or a value inside a let body, that is several forms (a vector)
  fails with Glojure's `*lang.Vector is not lang.IPersistentMap` error.
- `gensym` names (`value__1234`) count up globally upstream; the parity check
  numbers them by first use on both sides.

What it does not copy:

- go-yaml decodes and checks its input 512 bytes at a time, so for input with
  a forbidden character (a control character, U+FFFE) upstream can report a
  YAML syntax error that comes earlier in the text, while this crate always
  reports the character. Both fail.
- Very deep nesting (thousands of levels; `[[[...]]]` near go-yaml's limit of
  10,000) overflows the stack here, natively at about 5,000 levels and earlier
  in wasm.
- More than 8 anchors in one stream are kept in insertion order, not
  Glojure's hash order. No input in the repo or upstream's tests shows a
  difference.
- About 1 in 1,000 random mutants of the test inputs still differ, all broken
  input. In all but one, both fail with different messages (upstream fails
  deep inside Glojure, for example a deferred-reference cycle that hits
  `*lang.Vector is not lang.IPersistentMap`, or prints its internal AST with
  other quoting). The one that compiles on both sides is `b:: .c * 3` among
  deferred `*.` references, where upstream drops a later value. See below.

When upstream changes, port the change and check it against upstream (see
"Parity with upstream" below).

## Speed

The upstream transformer transforms each code mapping's children twice, which
is exponential in nesting depth; nodes are marked once transformed so the
second pass is skipped where it would change nothing. Forms are
reference-counted so the stages share subtrees. The whole prelude (35 files,
337 KB) compiles in about 50 ms and the whole repo (1.1 MB) in about 400 ms on
a cloud container; libys spends about 1.9 s compiling the prelude.
`cargo run --release --example bench -- FILE...` times it. (By 2026-12 the prelude
was about 730 KB and took about 0.3 s, so the engine now compiles it at build time
and registers the result with [`precompiled`](src/precompiled.rs).)

The crate builds natively and for `wasm32-unknown-unknown`, and needs only the
`regex` crate. It is a member of the root Cargo workspace (with ysc and
gay-ys-host), so it shares the engine's Cargo.lock and target/. `cargo xtask check`
runs its tests.

## License

The crate is MIT like the engine, but `src/yaml.rs` and `src/yaml/` are a port of go-yaml
(Apache-2.0 and MIT) and the other stages port YAMLScript (MIT): see `NOTICE`.
`build/notices.rs` has those notices for the lists that builds ship.

## Parity with upstream

Until shortly after 0.3.0, `crates/gay-ys-front/parity/parity.py` got the same text from
libys (via ctypes and `oracle.clj`) and compared it with this crate's text for
each input: every `.ys` file in the repo, the YS inputs from YAMLScript
0.3.7's `core/test/*.yaml` and `.ys` files (`--upstream`), and random mutants
of them (`--fuzz N`). It and `scripts/get-libys.sh` are removed; restore them
from git history (commit d8922b0 has the last version) to port a new upstream
release and regenerate the golden files below.

When last run:

- stages: the repo's 160 files, 545 upstream inputs, and 10,000 mutants under
  each of two seeds all match exactly;
- Clojure text: the repo's 160 files and 545 upstream inputs match exactly;
  of 10,000 mutants under each of two seeds, all but 9 and 11 match. Those
  are the broken inputs described above. Where Glojure's `symbol` rejects a
  name (`a::b`, `a:`, a missing argument name) this crate gives the same
  error instead of compiling it.

`tests/upstream.json` (stages) and `tests/compile.json` (Clojure text) store
the upstream inputs and 400 mutants (945 cases) together with libys's answers,
so `cargo test` still checks parity with upstream 0.3.7.
