# ys-front

GAY Engine's YS front end, part 1: YS source to the YS AST. It is a Rust port
of the first stages of the YAMLScript 0.3.7 compiler, the version that libys
ships. This is PR 2 of the YS compiler plan (`ys-compiler/design.md`, section 8).

```text
source ─parse─▶ events ─documents─▶ one group per document
       ─compose─▶ node tree + mode ─resolve─▶ YS AST (ast::Node)
```

| Module | Upstream |
|---|---|
| `yaml` | `internal/goyamlparser`: go-yaml v4's scanner and parser (its libyaml port) |
| `events` | `core/src-glojure/yamlscript/parser.clj`: `*` masking, aliases, shebang |
| `compose` | `yamlscript/composer.clj` and the mode handling in `compiler.clj` |
| `resolve` | `yamlscript/resolver.clj` |
| `ast` | the resolved node maps (`{:xmap ...}`, `{:expr ...}`, ...) |
| `canon` | a text form of each stage, the same one `scripts/ys-front/oracle.clj` prints |

`ys_front::read(src)` runs every stage and returns one `Document` per YAML
document, or the first error. The error messages are upstream's, including
go-yaml's `LoadError` text for YAML syntax errors.

The port copies upstream's behavior closely, including its quirks:

- `*$` is masked as `*$$` (or `*$$$`), because Glojure's `str/replace` changes `$` in a replacement function's result.
- A shebang file that contains only comments fails to compose.
- go-yaml's `isBOM` checks the start of its read buffer, not the current
  character, so a BOM later in the input is not skipped and is an error.

What it does not copy: go-yaml decodes and checks its input 512 bytes at a
time, so for input with a forbidden character (a control character, U+FFFE)
upstream can report a YAML syntax error that comes earlier in the text,
while this crate always reports the character. Both fail. Very deep nesting
(thousands of levels; `[[[...]]]` near go-yaml's limit of 10,000) overflows
the stack here, natively at about 5,000 levels and earlier in wasm.

When upstream changes, port the change and check it against libys.

The crate builds natively and for `wasm32-unknown-unknown`, and needs only the
`regex` crate. It has its own workspace, so the engine's build does not include
it yet. `scripts/check.sh` runs its tests.

## License

The crate is MIT like the engine, but `src/yaml.rs` is a port of go-yaml
(Apache-2.0 and MIT) and the other stages port YAMLScript (MIT): see `NOTICE`.
`build/notices.rs` skips path crates, so when the engine starts depending on
this crate, add `NOTICE` to the third-party notices there.

## Parity with upstream

`scripts/ys-front/parity.py` gets the same text from libys (via ctypes and
`oracle.clj`) and compares it with this crate's text for each input. It needs
`./lib/libys.so.0.3.7`.

```bash
scripts/ys-front/parity.py                                  # every .ys file in the repo
scripts/ys-front/parity.py --upstream ~/yamlscript --fuzz 3000
```

`--upstream` adds the YS inputs from YAMLScript 0.3.7's `core/test/*.yaml` and
its `.ys` files. `--fuzz N` adds N random mutants of all the cases (YAML and YS
tokens inserted, deleted or overwritten), which mostly test the YAML parser and
its errors.

At the time of writing, these all match exactly:

- the repo's 160 files;
- 545 upstream inputs;
- 10,000 mutants under each of two seeds.

`tests/upstream.json` stores the upstream inputs and 400 mutants (945 cases) together with
libys's answers, so `cargo test` checks parity without libys.
