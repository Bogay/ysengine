# Lint: checking YS without running it

`gay lint` checks a game's YS the way the scene editor's Code tool and
[`gay lsp`](lsp.md) do, from the command line, for CI and scripts:

```bash
gay lint examples/games/pong examples/games/delve      # one line per problem; exit 1 on an error
gay lint examples/games/pong --strict         # warnings fail too
gay lint examples/games/pong -D suspicious    # this run: the suspicious group is an error
gay lint examples/games/pong -A unused-local  # ...and this rule is off
gay lint examples/games/pong --max-line 120   # also flag lines longer than 120 characters
gay lint examples/games/pong --json           # {"dir": ..., "problems": [...]} per game
gay lint --rules                     # every rule and group, with its default level
gay lint --explain unused-local      # what a rule checks and why
```

Each line reads `examples/games/pong/main.ys:12:5: error unknown-name: unknown name foo`: the file, line and
column, the level, the rule and the message. It checks a game's `main.ys`, `src/*.ys` and
`plugins/<name>/*.ys` (of `tests/*.ys`, only the names they replace: `test-shadow`). A gay-server app (a folder with `app.yaml`) is checked as
`gay-server lint` checks it ([server.md](server.md#lint)): its program, against the server
prelude and the plugins `app.yaml` requires.

`run`, `test` and `shot` print what the `correctness` rules find (and the `shadow` warnings) when
they load a game. The check runs on its own thread beside the load, so the game starts
without waiting for it and its lines can come just after the game's first output (`shot`
and `test` wait for it before they finish). A game opened in the browser with `web/play.html`
(`just serve`) says the same lines in the page's console. A web export (`gay bundle --web`) is for
players and says none.

## Rules and groups

Every rule has an id and belongs to a group. A group sets its rules' default level: `off`, `info`,
`warning` or `error`. Only errors make `gay lint` fail.

| Group | Default | What |
|---|---|---|
| `correctness` | error | code that is wrong or fails when it runs |
| `suspicious` | warning | code that is most likely a mistake |
| `style` | warning | a simpler or more usual way to write the same thing |
| `complexity` | warning | code that does something simple in a roundabout way |
| `perf` | warning | code that is slow, mostly in the browser |
| `engine` | warning | misuse of the engine's effects, config and prelude |
| `layout` | warning | whitespace and line length (`gay lint` only; `gay fmt` fixes most) |
| `pedantic` | off | stricter rules, off unless turned on |

| Rule | Group | What |
|---|---|---|
| `syntax` | correctness | the file doesn't compile, or a built-in macro refuses a form |
| `infix-run-in-args` | correctness | an operator right after a parenthesised group in a call's arguments, `vector((a * b) + c d)`, which passes the operator as an argument |
| `mixed-operators` | correctness | two different infix operators without parentheses: `x =: 1 + 2 * 3` silently becomes the vector `[1 + 2 * 3]`; write `1 + (2 * 3)` |
| `operator-in-body` | correctness | an operator standing alone among a body's forms: `fn([c] a && b)` returns `b`; write `fn([c] (a && b))`. `fn([m] m.kind == "x")` always returns `"x"` |
| `nested-fn-literal` | correctness | a `\(...)` inside another whose `_` names are used only in the inner one, where they are the inner one's own |
| `fn-literal-many-forms` | correctness | `\(if(a b c) d)`: two forms, so the first one's value is called (`((if a b c) d)`), failing when it runs |
| `call-of-value` | correctness | a second pair of parentheses around a value, `((x - 10))`: it calls the number, failing when it runs; also around an `if`, a text or a collection |
| `percent-in-fn-literal` | correctness | `%` as the argument of `\(...)`: it is the remainder in YS (`\(+ % 2)` is `rem(+ 2)`); write `_` |
| `namespace-slash` | correctness | `clojure.string/join(...)` is read as `string/join(clojure ...)`; write `clojure::string/join(...)` |
| `math-interop` | correctness | `Math/sin`, `Math/PI` and other `Math/` host calls: ysc stops the game on them (host interop); write `clojure::math/sin` (not checked in `defshader`) |
| `unbounded-iterate` | correctness | `count`, `vec`, `reduce` and the like on `iterate(...)`, which never ends; `take` first |
| `core-update` | correctness | `update(m :k f)` in a game whose own `update` replaces clojure.core's; write `update-in(m [:k] f)` |
| `unknown-source-op` | correctness | a `source` effect asking a native plugin's source for an operation it doesn't have, or a stream with `source-call` (a call with `source-open`); see [Sources](plugins.md#sources) |
| `unknown-name` | correctness | a name nothing defines |
| `unknown-shader-fn` | correctness | a call in a `defshader` body that is not a WGSL built-in, a form defshader compiles or a `defshader-fn`: the shader fails to load and its draws fall back to the built-in shader |
| `shader-branch-read` | correctness | `image`, `sample` or `fwidth` in a branch of a `defshader` that depends on the pixel, also through a `defshader-fn`: a browser with WebGPU may refuse the shader and draw nothing (see [Loops in shaders](drawing.md#helper-functions-and-loops)) |
| `wrong-arity` | correctness | a call with a number of arguments the function doesn't take |
| `unused-local` | suspicious | a local (`x =: ...`) nothing reads; `_x` is never flagged |
| `one-arg-call-as-fn` | suspicious | `update-in(s ["log"] conj(a))`: YS has no partial application, so `conj(a)` is just `a`, passed as the function; write `update-in(s ["log"] conj a)` |
| `extra-parens` | suspicious | a second pair of parentheses around a call, `max(1 (f(x)))`: it calls what `f(x)` gives, with no arguments; take the outer pair away |
| `float-index` | suspicious | `get(rows quot(in.mouse.y 44))`: mouse positions are floats, so the index is `2.0` and finds nothing; write `int(floor(y / 44))` |
| `float-zero` | suspicious | `in.mouse.dx != 0`, `pad.axes.lx == 0`: in a window these are floats and `0.0 == 0` is false, so the first is always true; write `zero?(...)` or `not(zero?(...))` |
| `shadow-core` | suspicious | a definition that replaces a clojure.core name, for all code |
| `shadow-prelude` | suspicious | a game definition that replaces a prelude one |
| `duplicate-def` | suspicious | two of the game's files define the same name |
| `duplicate-ui-id` | suspicious | two ui widgets given the same literal id where one frame calls both (`ui-button(ui "ok" ...)` twice, or once in the fn a `reduce` calls per item), so they share focus and events |
| `test-shadow` | suspicious | a name in `tests/*.ys` that replaces one of the game's or the prelude's for the game's code too, or a clojure.core one the file still calls (`ge =: 3`, then `>=`); [`gay test`](testing.md) names them under a file that fails |
| `nth-on-seq` | perf | `nth(map(f xs) i)`: `nth` walks a lazy sequence from the start; index a vector instead |
| `last-on-vector` | perf | `last(mapv(f xs))`: `peek` gives a vector's last item in one step |
| `concat-in-reduce` | perf | `concat` onto the accumulator in `reduce`: slow, and can overflow the stack; use `into` or `mapcat` |
| `json-in-update` | perf | `json/load` or `json/dump` in `update`, every tick |
| `unused-plugin` | engine | a folder in `plugins/` that config `requires:` doesn't name, so it never loads |
| `scene-script` | correctness | a scene entity's `script:` that no defscript in the game defines (scenes and prefabs are read from the game's folder: `gay lint`, the LSP and the desktop editor) |
| `scene-prop` | suspicious | a scene entity's prop that doesn't fit its script's `props::` type or options, or an entity prop naming an id not in the scene |
| `scene-listens` | suspicious | a scene entity's `listens` with a sender not in the scene, no `on-` hook for it, or an event the sender's `emits::` doesn't list |
| `plugin-prefix` | engine | a public name in one of the game's plugins that doesn't start with the plugin's prefix (`trail/push`, `trail-push`; `prefix:` in plugin.yaml) |
| `plugin-seed` | engine | a plugin that rolls with the game's own seed, `roll-int(s 1 6)` on the state the game passes it: every later roll of the game changes with it; write `roll-on(s "trail" roll-int 1 6)` ([streams](prelude/rng.md#streams)) |
| `app-id-domain` | engine | config's `package: app-id` doesn't start with the `id`'s domain backwards (`id: alice.dev/farm` with `app-id: dev.bogay.farm`): a fork that kept the old `app-id` |
| `unknown-config-key` | engine | a key in a literal `config()` map the engine doesn't read, with the nearest one it does (`widht` → `width`); a key that moved into a group (`zoom`, now `window: {zoom: ..}`) is an error, because the game doesn't start with it |
| `webhook-address` | engine | a Discord webhook's address written in the code, where anyone with the game's files can post with it; give it with `--server` ([share](plugins/share.md)) |
| `secret-compare` | engine | a gay-server app's secret (`req.secrets.NAME`) compared with `==` or read with `includes?`, `count` and the like: that reads the handle, so compare with `same-secret` ([server](server.md#secrets-keys-the-app-never-reads)); an error |
| `secret-in-env` | engine | a name under a gay-server app's `env:` that reads like a secret (SECRET, TOKEN or PASSWORD in it, or KEY at its end), which belongs under `secrets:`; `gay-server lint` only |
| `unknown-effect` | engine | a map handed to `fx` with no effect key, with the nearest one (`fx(s {"soudn" "hit"})` → `sound`); only maps written out in the call |
| `bool-if` | style | `if(c true false)` → `boolean(c)`, `if(c false true)` → `not(c)` (fix) |
| `when-for-if-nil` | style | `if(c x nil)` → `when(c x)` (fix); off by default, since an explicit `nil` often reads better in a value |
| `vec-of-map` | style | `vec(map(...))` → `mapv(...)`, `vec(filter(...))` → `filterv(...)` (fix) |
| `get-in` | style | `get(get(m a) b)` → `get-in(m [a b])` (fix) |
| `seq-for-not-empty` | style | `not(empty?(x))` → `seq(x)` as a test |
| `empty-for-count-zero` | style | `count(x) == 0` → `empty?(x)`, which doesn't walk a lazy sequence to its end |
| `defn-of-asks` | style | a `defn` whose whole body is one `asks:` block → `defasks` ([server](server.md#asks-blocks-steps-in-order)); servers and scripts only |
| `single-do` | complexity | a `do` around one form (fix) |
| `redundant-str` | complexity | `str("text")` → `"text"` (fix) |
| `reduce-conj` | complexity | `reduce(conj acc xs)` → `into(acc xs)` (fix) |
| `nested-when` | complexity | `when(a when(b x))` → one `when` with `a && b` |
| `trailing-whitespace` | layout | spaces or tabs at the end of a line |
| `crlf` | layout | CRLF (`\r\n`) line ends |
| `final-newline` | layout | no newline at the end of the file |
| `trailing-blank-lines` | layout | blank lines at the end of the file |
| `long-line` | layout | a line longer than the limit (`--max-line N`, or `max` in lint.yaml) |
| `lint-config` | correctness (warning) | lint.yaml names a rule, group or level that doesn't exist |

The `layout` rules are the command's own: the editor and the language server leave them out, so
they don't flag a space while you type (`--no-layout` leaves them out here too). More groups fill
in as rules are added; `gay lint --rules` is always the full list.

## Fixes

Rules marked (fix) above come with a rewrite of the call as written, offered when the call is on
one line. `gay lint --fix` makes them and then reports what is left; the LSP offers each as
a quick fix (code action) on its problem, and the editor's Code tool as a Fix button (and Fix all)
([docs/editor.md](editor.md)). A fix is offered and made only when the file compiles
to the same code once that rewrite is allowed for, so a fix never changes what the game does.
Spellings the fix can't find (a chained `xs.map(f).vec()`, an `if` written as a block) are still
reported. In the lint's JSON a fixable problem has `fix: {line, col, end, text}`: the columns
`col` to `end` (1-based, `end` not included) of `line` become `text`.

## lint.yaml

A game sets its levels in `lint.yaml` next to `main.ys`. The command, the language server and the
editor (desktop and browser) all read it.

```yaml
groups:
  suspicious: error          # a group's level for all its rules
  pedantic: warning
rules:
  unused-local: off          # a rule's level beats its group's
  long-line: {level: warning, max: 120}   # with the rule's options
paths:                       # for some files only; the last matching pattern wins
  "tests/*.ys":
    rules: {unused-local: off}
```

A rule's level is, first match wins: `-D`/`-W`/`-A` on the command line (a rule, then its group),
the `paths` entry for the file, `rules`, `groups`, and the rule's default. `*` in a path pattern
matches any characters, `/` too. Names lint.yaml gets wrong are reported as `lint-config` problems
on `lint.yaml`, and the rest of the file still applies. A name with a `/` in it
(`my-game/no-debug-draw`, `some-plugin/rule`) is taken as a custom rule's (see below) and not
checked, so a game can also set levels for rules its plugins define. Options (`max`) go under the
top-level `rules` only.

## Custom rules

A game, or a project built on the engine, can write its own rules in `lint.yaml`, in the shape
of [ast-grep](https://ast-grep.github.io/) and Semgrep rules. They run wherever the lint runs:
`gay lint`, the LSP, the editor (desktop and browser), and at load for `correctness` ones.

```yaml
custom:
  - id: my-game/no-raw-draw          # namespaced: game-or-plugin/rule
    group: engine                    # sets its default level (suspicious when left out)
    level: error                     # optional: its own default level
    message: draw $IMG with sprite-at so it sorts by layer
    pattern: draw-image($IMG $$$)
    not-inside: defn sprite-at       # or inside:
    fix: sprite-at($IMG $$$)
```

- **`pattern`** is YS. It is compiled like the game's code and matched against what each file
  compiles to, so it matches however the call is written: `draw-image(a b)`, `a.draw-image(b)`
  or `draw-image: a b`. `$X` (any name after `$`) matches one form, and the same form wherever it
  appears again (`max($X $X)`); `$_` matches any one form; `$$$` matches any number of forms.
- **`inside` / `not-inside`** limit where it matches: a pattern an enclosing form must match, or
  `defn NAME` for the body of that function.
- **`message`** may name the one-form metavariables (`$IMG`); they show as the code they matched.
  `$$$` is left as written.
- **`fix`** is a YS template with the same metavariables, filled from the source when the call is
  written on one line as `name(...)`. The LSP offers it as a quick fix. `gay lint --fix`
  doesn't make custom fixes, since nothing proves they keep the meaning.

A custom rule's level is set like any other's: `rules: {my-game/no-raw-draw: off}`, its group,
`paths`, `-D my-game/no-raw-draw`, and `# lint: allow(my-game/no-raw-draw)`. A rule lint.yaml
can't read (no id, an id without `/`, a pattern that doesn't compile, an unknown group or level) is
reported as a `lint-config` problem and skipped; the others still run. A problem is reported where
the pattern's call name is written, so `pattern: draw-image($$$)` points at `draw-image`.

### Rule functions

When a pattern can't say it, a YS function can. Put it in the game's `lint/*.ys` and name it with
`function:` (with or without a `pattern`, which then picks the forms it is asked about; without
one it is asked about every call):

```yaml
custom:
  - id: my-game/long-literal
    pattern: vector($$$)
    function: lint-long-literal
    message: a long literal vector; load it from a data file
```

```yaml
# lint/rules.ys
defn lint-long-literal(form ctx):
  count(form) > 50
```

The function gets the form (the code as it compiles, as data: lists, symbols and vectors, so
`first(form)` is the called name) and `ctx`, a map with `file`, `defn` (the top-level function the
form is in) and `binds` (the pattern's metavariables). It returns `false` or `nil` for no problem,
`true` for the rule's message, or a string for a message of its own. Rule files run in a runtime of
their own, with YS's core only (no engine, files or network; `say` and `println` go nowhere). Each
call has a time limit (a quarter of a second) and may keep up to 256 MB, and one rule's calls have
two seconds in all per run, since the editor and the LSP lint as you type. A rule that fails or
runs too long is turned off for that run and
reported as a `lint-config` problem, as is a rule file that doesn't load. `lint/` is not game code:
the game never loads it.

### Macros: lint-as

The lint doesn't know what a game's own macro does, so names inside its calls aren't checked.
`lint-as` tells it which built-in form a macro works like, and the lint reads its calls as that
form (the clj-kondo idea):

```yaml
lint-as:
  defsystem: defn        # defsystem tick(s dt): ... is checked like defn tick(s dt): ...
```

The forms it can name: `defn`, `defn-`, `def`, `fn`, `let`, `when`, `do`, `loop`, `for` and
`doseq`. Those forms themselves can't be renamed (`let: do` is refused).

### Rules that come with a plugin

A plugin (a game's `plugins/<name>/`, a built-in plugin the game requires, or one from
`gay pkg`) can carry its own `lint.yaml`, with `custom` and `lint-as`, and `lint/*.ys` rule
functions. They apply to every game that uses the plugin. Its rules are named after it
(`id: no-burst` in the `fx` plugin is `fx/no-burst`, and an id of another plugin's prefix is
refused), its rule functions run in a runtime of their own, and the game's own `lint.yaml` wins:
the game sets their levels like any rule's (`rules: {fx/no-burst: off}`, `groups`, `paths`, `-D`), a
game rule of the same id replaces the plugin's, and the game's `lint-as` comes before the
plugin's. The browser's editor reads them too: a game's own plugins' from its folder, the built-in
plugins' from the engine's module.

### Rules that come with a native plugin

A native plugin (a Rust crate compiled into the engine, such as `tui`, `table` or `yarn`; see
[plugins.md](plugins.md#native-plugins)) can ship rules written in Rust, for mistakes in calls to
its own functions that a pattern can't see. They are named after the plugin, run wherever the lint
runs (CLI, LSP, editor, browser) for a game that calls the plugin's functions (not names the game
defines itself), and a game sets their levels like any rule's; `--rules` lists
them and `--explain` explains them. Today's:

| Rule | Group | Finds |
|---|---|---|
| `tui/duplicate-id` | correctness | two nodes of one ui written with the same `id` (drawing it stops with an error) |
| `table/unknown-option` | correctness | an options map written in a `table/query`, `table/csv`, `table/group`, `table/hist` or `table/xy` call with a key the function doesn't take |
| `yarn/bad-script` | correctness | a Yarn script in a string passed to `yarn/compile` that doesn't compile, with the Yarn error |

A plugin's rule implements `gay_plugin::NativeRule`: a pattern in YS (as `custom:` writes one, or
empty for every form) picks the forms, and a Rust function looks at each one, as the Clojure it
compiles to (a YS mapping is `(% k v ...)`; `gay_plugin::lint_map` reads either kind of map). It
returns the problem's message and, if the call's name isn't the place to point at, the text to
point at.

## Silencing one place

`# lint: allow(rule-or-group, ...)` at the end of a line allows those on that line. On a line of its
own it allows them on the next line and the lines indented under it, such as a whole `defn`:

```yaml
x =: debug-value()   # lint: allow(unused-local)

# lint: allow(suspicious)
defn update(s in):
  ...
```

`# shadow-ok` in the comment above a definition still silences its `shadow-core` and
`shadow-prelude` warnings. If the replacement does break a prelude function (it is called with
other arguments, or fails inside), the runtime error gets one more line, such as `` `cell-center`
here is the game's (src/20-grid.ys:12), not the prelude's ``, with or without `# shadow-ok`.

## For the editor and agents

The editor's `{cmd: lint}` ([editor commands](editor.md#commands-for-agents-and-scripts)) gives the
same problems as JSON, each with `file`, `line`, `col`, `end`, `severity` (the level), `kind`,
`rule`, `group` and `msg`; `layout: true` and `max-line` add the layout rules. The Code tool's
`{"fs" "code" "op" "rules"}` request lists the rules (crates/gay-ys-host/src/rules.rs).
