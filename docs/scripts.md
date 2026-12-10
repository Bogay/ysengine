# Scripts: command-line tools in YS

`gay-engine script FILE.ys [ARGS..]` runs a YS file as a command-line tool: it reads its
arguments, files and the standard input, prints, fetches, and exits with a status. It is
the place for a repo's small tools (level generators, input recordings, data converters)
in the same YS as its games, without Python.

```yaml
#!/usr/bin/env -S gay-engine script
!ys-0

# levels.ys GAME: write each level's scene file from its ASCII map.
defn main(game):
  asks:
    maps =: ask(list-dir("$game/maps"))
    for-asks [m maps]:
      text =: ask(read-file("$game/maps/$m"))
      ask: write-file("$game/scenes/$m.yaml" yaml/dump(scene-of(text)))
      say: "wrote $m"
    when empty?(maps):
      exit: 1 "no maps in $game/maps"
```

With the first line and `chmod +x levels.ys`, `./levels.ys sprout` runs it too.

## How a script runs

A script runs on the same runtime as a gay-server app (docs/server.md): the prelude's
batteries that need no engine, the server prelude, and the script prelude below. As in
upstream YS, a file that defines `main` calls it with the command line's arguments when it
loads, so `defn main(game)` gets the first argument. A file without `main` just runs.

YS has no I/O of its own: a script asks for it, as a server's handler does. An ask is
data (`read-file(path)` is `{"file" {"op" "read" "path" path}}`), and the host does it and
hands the answer to the function that comes next. `asks:` blocks write those steps as
lines (docs/server.md, "Asks blocks"):

- `x =: ask(read-file(p))`: the answer is the line's value.
- `ask: write-file(p text)`: a step whose answer isn't needed.
- `when bad: exit(1 "why")`: `exit` ends the script there.
- `for-asks [x xs]: ..`, `each-ask`, `map-asks`: one item at a time.
- `ask-all([fetch(a) fetch(b)])`: several at once, answers in order (like Promise.all).

An ask must be a line's whole value: `str('x' ask(..))` is an error when the block
compiles. A function that asks (with its own `asks:` block) is called like any other:
`data =: load-level(p)` waits for its asks.

## Arguments, environment, output

- `ARGV`: the arguments as text. `ARGS`: the same, with numbers as numbers (what `main`
  gets). `ENV`: the environment, a map. `CWD`: the working folder.
- `say(..)` prints a line to stdout, `out(..)` prints without the newline, `warn(..)`
  prints a line to stderr. They print at once.
- `exit(code)`, `exit(code message)`: stop with that status (the message goes to stderr).
  The script ending any other way is status 0; an error (`die(..)`, a failed file ask, a
  bug) prints where it happened and is status 1.

## Asks

Files take paths from the working folder. A failed file ask stops the script (status 1)
and says what failed, as an exception would in Python.

| Ask | Answer |
|---|---|
| `read-file(path)` | the file's text |
| `write-file(path text)`, `append-file(path text)` | nil |
| `file-exists?(path)` | true or false |
| `list-dir(path)` | the names in the folder, sorted |
| `make-dir(path)` | nil (makes the folders above it too) |
| `copy-file(from to)`, `move-file(from to)` | nil |
| `remove-file(path)` | nil (a file, or an empty folder) |
| `remove-tree(path)` | nil (the folder and everything in it; nothing if it isn't there) |
| `temp-dir()` | the path of a new folder in the system's temp folder |
| `read-stdin()` | all of the standard input, as text |
| `fetch(url ..)`, `sleep(ms)`, `random-hex(n)`, `sha256(text)`, `hmac-sha256(..)`, .. | as in a server (docs/server.md); `fetch` may reach any host |

Text in and out: `json/load`, `json/dump`, `yaml/load` and `yaml/dump` turn it into data
and back. The server's storage, blob, channel and password asks are for apps, not
scripts.

## Checking a script

`gay-engine lint FILE.ys` checks a script against the preludes it runs with, names inside
`asks:` blocks too. `gay-engine lsp` does the same for a file whose first line is a
`gay-engine script` line, and `gay-engine fmt` lays it out.
