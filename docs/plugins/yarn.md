# yarn: Yarn-compatible dialogue

Branching dialogue written in [Yarn Spinner](https://www.yarnspinner.dev/)'s
script language, played by the game. Writers keep the tools and habits they
know (nodes, `->` options, `<<if>>`, `<<set>>`, `<<jump>>`, markup), and the
game keeps every bit of the dialogue's state in its own state map, so saves,
replays, rollback netcode and hot reload work as they do for any other value.

It comes in two halves with the same name, both loaded by `requires: [yarn]`:

- the **yarn native plugin** (`crates/gay-yarn`, Rust): parses and type-checks
  `.yarn` files into plain data when the game starts and when a file changes,
  and fills in and marks up lines. It keeps nothing between calls.
- the **yarn package** (`plugins/yarn/`, YS): runs that data. `dlg-start`,
  `dlg-step`, `dlg-choose`, `dlg-line`, `dlg-options`, the variables, and a
  default dialogue box (`dlg-update`, `dlg-view`).

This is a clean-room implementation of the language, not Yarn Spinner's own
code. It runs Yarn Spinner's own test scripts (MIT, in
[`crates/gay-yarn/tests/yarn-spinner/`](../../crates/gay-yarn/tests/yarn-spinner/))
and plays their test plans line for line. `examples/games/dialogue` shows it.

## Using it

```yaml
defn config()::
  title: My game
  requires: [yarn]

defn init(env):
  s =: dlg-load(hash-map("seed" env.seed) env)   # compiles dialogue/*.yarn
  =>: dlg-start(s "Start")

defn update(s in): dlg-update(s in)               # Space, Enter, Z, click, Up/Down, digits
defn view(s): dlg-view(s)                         # a box at the bottom of the screen
```

Scripts go in the game's `dialogue/` folder, one or more `.yarn` files. Nodes
from every file share one namespace, as in Yarn Spinner. Native plugins run on
the desktop and in the browser alike.

The state needs a `"seed"` (dice, random and random saliency roll from it with
`roll-on`, so a replay rolls the same). The program is in `s["yarn"]` and the
dialogue's own state (where it is, the variables, the visits, used `<<once>>`s)
in `s["dlg"]`.

## Running dialogue yourself

The default box is optional. A game that draws its own reads these:

| Function | What it does |
| --- | --- |
| `dlg-load(s src)` | compile `src` into `s`: an `env` (its `dialogue/` files) or a map of file name to text. Variables and visits stay |
| `yarn-load(src)` | just the program, for a game that keeps it elsewhere |
| `dlg-start(s node opts?)` | start at a node (or node group) and run to the first line, options or the end |
| `dlg-step(s opts?)` | go on past the line shown (or a `<<wait>>`) |
| `dlg-choose(s i opts?)` | pick option `i` (0-based); a disabled one is ignored |
| `dlg-status(s)` | `"line"`, `"options"`, `"wait"` or `"done"` |
| `dlg-running?(s)`, `dlg-done?(s)` | |
| `dlg-line(s)` | `{"speaker" "Mae" "text" "Hi!" "full" "Mae: Hi!" "rich" ... "id" "line:hi" "tags" [...] "node" "Start"}` or nil |
| `dlg-options(s)` | `[{"index" 0 "text" "Yes" "enabled" true ...} ...]` or nil |
| `dlg-vars(s)` | every stored variable, `{"$gold" 10.0 ...}` |
| `dlg-var(s name)`, `dlg-set(s name v)` | one variable, smart variables too |
| `dlg-visits(s node)` | Yarn's `visited_count` |
| `dlg-retranslate(s)` | the shown line again in the language now in use, after `set-locale` |
| `dlg-update(s in opts?)`, `dlg-view(s opts?)` | the default box |

Name variables **without their `$`** in YS: `dlg-var(s "gold")`. YS reads
`"$gold"` inside a string as its own variable `gold`; `'$gold'` works too.

`"rich"` is the line with its markup, ready for
[`rich-text`](../prelude/rich.md): `[b]`, `[color=...]`, `[wave]`, the game's
own tags. Yarn's `[select]`, `[plural]` and `[ordinal]` are already replaced,
and `[nomarkup]` and `\[` escapes are kept as text. Write `#` inside a line as
`\#` (`[color=\#7cc4ff]`): an unescaped `#` starts a hashtag.

### Commands and functions

`opts` is an optional last argument of `dlg-start`, `dlg-step`, `dlg-choose`
and `dlg-update`:

- `"commands"`: `{name fn(s cmd)}` runs `<<name ...>>` in the same tick. `cmd`
  is `{"command" "shake" "args" [0.4] "text" "shake 0.4"}`.
- A command without a handler is queued as the event `"dlg.<name>"`, the same
  map with a `"name"`, for [`events-run`](../prelude/events.md) the next update.
  `examples/games/dialogue` shakes its box that way.
- `"functions"`: `{name fn(s args)}` for `{my_function(1)}` in the script. Its
  argument and return types are inferred from how the script uses it.
- `<<wait 2>>` is built in: the status is `"wait"`, `dlg-update` counts it down.
- `"saliency"`: how a node group or line group picks one candidate: `"best"`
  (the default: least seen, then most complex, then first), `"first"`,
  `"random"` or `"random-best"`.
- `dlg-update` and `dlg-view` also take the box's look: `"box" [x y w h]`,
  `"font"`, `"size"`, `"color"`, `"name-color"`, `"dim-color"`, `"bg"`,
  `"border"`, `"pad"`, `"w"`, `"cps"` (typing speed, 40 a second; 0 shows lines
  at once), and rich-text's `"tags"`, `"icons"` and `"binds"`.
- `dlg-update` goes on to the next line on a click, Space, Enter or Z.
  `"click"` says which clicks: `"box"` (the default) only inside the box,
  `"screen"` anywhere, `false` none (keys only; options still pick with a click).
  `"next"` is the list of keys (default `["space" "enter" "z" "pad-a"]`) that go on and
  pick the selected option. Up/Down (or W/S, the d-pad, the left stick) move between options.
  To follow the game's own input actions (and so a player's rebinds), pass
  `"actions" {"next" "use" "up" "up" "down" "down"}` with the game's binding map as
  `"binds"`; a role you leave out keeps its keys.

### Translations

A line with a `#line:<id>` tag is looked up in the game's
[string tables](../prelude/lang.md) as `dialogue.<file>.<id>`, so
`dialogue/intro.yarn`'s `#line:welcome` is `dialogue.intro.welcome` in
`lang/es.yaml`. Its `{0}`, `{1}` are the line's `{expressions}` in order. A
line without one, or a key missing from the table, shows the script's own text.
A `#line:` id must be unique across the whole game, not only in its file: two lines
with the same id are a compile error, whichever files they are in. Keep `.` out of
ids: string table keys split on it, so `#line:a.b` nests one level deeper.

Two commands do the bookkeeping:

```bash
gay yarn tag mygame              # dialogue/intro.yarn: 12 ids added
gay yarn tag mygame --check      # changes nothing; exits 1 if a line has no id (for CI)
gay yarn strings mygame > /tmp/dialogue.yaml
```

`gay yarn tag` adds ` #line:<file>_<n>` (`intro_1`, `intro_2`, ...) to every line and
option in `dialogue/*.yarn` that has neither a `#line:` nor a `#shadow:` tag, editing the
files in place. The tag goes after the line's condition and other `#tags` and before a
`//` comment; everything else in the file stays as it was, CRLF line ends included.
The number is one past the highest `<file>_<n>` any file in the game already uses (1 if none),
so the same files always get the same ids, and a second run changes nothing. Ids are never
renumbered, and a number freed by deleting a line is not reused (with `intro_1` and
`intro_3` left, a new line gets `intro_4`, not `intro_2`), so a translation under an old
key never lands on a new line. Only the highest number can come back, if you delete that
line and tag again before anything else. A line whose text ends in a lone `\` is skipped
with a note on stderr, because a tag after it would change what the `\` escapes; add the
`#line:` tag yourself or write `\\`. A `//` starts a comment only where the parser reads
one, so a tag like `#see://x` is left alone (write `\//` in the text for a URL).

`gay yarn strings` prints the `dialogue:` section of a string table: one
`dialogue.<file>.<id>` key per line, nested as in `lang/*.yaml`, with the line's text as
the script has it (`{0}` for its `{expressions}`, quoted when YAML needs it). Paste it
into `lang/<default>.yaml` as the starting point for each translation. Lines without an
id are left out, with a note on stderr that suggests `gay yarn tag`. A `#shadow:` line in
the same file as its source shares the source's key and has none of its own. The game
looks a shadow line up under its own file's name, so one whose source is in another file
gets `dialogue.<its file>.<id>` too, with the source's text.

A translated line replaces the whole line, speaker included, so repeat the
`Name: ` in it or the line has no speaker (`dlg-line` gives `"speaker" nil` and
the box shows no name). The name may end in `:` or the fullwidth `：` (in a
`.yarn` script too, where Yarn Spinner itself only splits on `:`), so
`雀兒：早安！` has the speaker `雀兒`. In YAML a `: ` after the name needs quotes:

```yaml
dialogue.intro.welcome: 'Mae: ¡Hola, {0}!'
```

### Hot reload

Saving a `.yarn` file while the game runs compiles it again and keeps the
dialogue where it was (a node that is gone ends it; a node that got shorter
goes on from its end). A file with an error keeps the old program, and
`dlg-view` shows the error with its file and line until it's fixed. The
editor's Code tool opens `dialogue/*.yarn` files.

## The language

Everything in Yarn Spinner 3's language:

- nodes with headers (`title`, `tags`, `tracking: never`, custom ones), lines
  with speakers, `//` comments, `#tags` and `#line:` ids
- options (`->`), with `<<if>>` conditions and `<<once>>`; disabled options are
  listed with `"enabled" false`
- `<<if>>`/`<<elseif>>`/`<<else>>`, `<<once>>`/`<<endonce>>`, `<<declare>>`,
  `<<set>>` with `= += -= *= /= %=`, `<<jump>>`, `<<detour>>`/`<<return>>`,
  `<<stop>>`, `<<wait>>`, `<<call f()>>`, `<<jump {expression}>>`, other commands with `{expressions}`
- expressions with `and or xor not`, `is eq neq lt gt lte gte`, string `+`
- the type checker: types of declared and undeclared variables, functions'
  argument and return types, `enum`s with `.Case` shorthand, smart variables
  (`<<declare $rich = $gold > 10>>`), with errors that name the file and line
- `visited`, `visited_count`, `dice`, `random`, `random_range`,
  `random_range_float`, `round`, `round_places`, `floor`, `ceil`, `inc`, `dec`,
  `decimal`, `int`, `min`, `max`, `string`, `number`, `bool`, `format_invariant`,
  `has_any_content`
- node groups (several nodes with one title and `when:` headers) and line
  groups (`=>`), picked by saliency
- markup: attributes, self-closing tags, `[/]`, `[nomarkup]`, `\` escapes,
  `[select]`, `[plural]` and `[ordinal]` with CLDR plural rules, the
  speaker's name split off, whitespace trimmed after a self-closing tag

Not here: `.yarnproject` files, compiled `.yarnc` programs, Yarn Spinner's
string table CSVs (use `lang/` tables).

## Limits

- Numbers are floats, as in Yarn (`dlg-var` gives `3.0`). `yarn-str(v)` prints a
  value the way a line would (`3`, `True`).
- The program is plain data in `s["yarn"]`; a save holds it too. A game that
  saves often can `dissoc` it and `dlg-load` again on load.
