# Scripts: command-line tools in YS

`gay script FILE.ys [ARGS..]` runs a YS file as a command-line tool: it reads its
arguments, files and the standard input, prints, fetches, and exits with a status. It is
the place for a repo's small tools (level generators, input recordings, data converters)
in the same YS as its games, without Python.

```yaml
#!/usr/bin/env -S gay script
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
- `ask-all([fetch(a) fetch(b)])`: several at once (32 at most), answers in order (like
  Promise.all).

An ask must be a line's whole value: `str('x' ask(..))` is an error when the block
compiles. A function that asks (with its own `asks:` block) is called like any other:
`data =: load-level(p)` waits for its asks. `defasks load-level(p):` is `defn` with its whole body in
an `asks:` block ([server.md](server.md#asks-blocks-steps-in-order)).

## Using built-in plugins

A script loads the [built-in plugins](server.md) a server app can `requires:` when it names
them in a `requires` of its own, on one line:

```yaml
#!/usr/bin/env -S gay script
!ys-0

requires =:: [html]

defn main(name):
  say: html-string(hash-map('p' str('Hello, ' name)))
```

- The plugins load before any of the script's code, each after the ones it requires (`html`
  brings `template`). The native plugins (`md-page`, `md-parse`, `table`, ...) are always
  there and need no line.
- The line starts with `requires =::` at the left edge, with the whole list in brackets after
  it. A name gay-server doesn't have stops the script with an error that lists the names it has.
- `gay lint` and `gay lsp` read the same line, so they know the plugins' functions.
- [webdriver](plugins/webdriver.md) is for scripts alone: it drives a real browser.
- Plugins that keep data (`auth`, `session`, `rate-limit`, `registry`, `shelf`) ask for the
  database, which scripts don't have: use them in a server app.

## Sharing code between scripts

A name that ends in `.ys` in the same `requires` line is a file: its path from the script's own
folder. Its functions are there before the script's code runs.

```yaml
#!/usr/bin/env -S gay script
!ys-0

requires =:: [html, ./report.ys, ../lib/names.ys]
```

- A file can have a `requires` line too, with paths from its own folder. Each file loads once,
  after the ones it requires.
- A file that isn't there stops the script before it starts, as one with an error does.
- `gay lint` and `gay lsp` know the files' functions.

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
| `write-bytes(path base64)` | nil, once the bytes the base64 text stands for are written (a picture's `"png"`) |
| `file-exists?(path)` | true or false |
| `list-dir(path)` | the names in the folder, sorted |
| `list-files(path)` | every file in the folder and the folders in it, `[{"path" "size"} ..]`, sorted by path; each path is from the folder, with `/` between names |
| `hash-file(path)` | `{"sha256" hex "size" n}` of the file's bytes |
| `make-dir(path)` | nil (makes the folders above it too) |
| `copy-file(from to)`, `move-file(from to)` | nil |
| `remove-file(path)` | nil (a file, or an empty folder) |
| `remove-tree(path)` | nil (the folder and everything in it; nothing if it isn't there) |
| `temp-dir()` | the path of a new folder in the system's temp folder |
| `upload-file(path url opts)` | a fetch's answer, once the file is sent ("Sending files") |
| `read-stdin()` | all of the standard input, as text |
| `run(argv opts)`, `sh(line opts)` | `{"ok" "status"}`, with `"out"` and `"err"` when `capture` |
| `spawn(argv opts)` | `{"id" "pid"}`, for `wait-for` and `kill` |
| `wait-for(proc)` | `{"ok" "status"}` when it ends |
| `kill(proc)` | nil, once it has stopped |
| `now-ms()` | the time, in milliseconds since 1970 |
| `at-exit(ask)` | nil. The ask is done when the script ends, however it ends (an error and `exit` too), the last one left first, before the programs still running are stopped. Nobody gets its answer. |
| `remote-listen(opts)`, `remote-ask(req)`, .. | a game on a remote link ("Playing a game from a script") |
| `fetch(url ..)`, `sleep(ms)`, `random-hex(n)`, `sha256(text)`, `hmac-sha256(..)`, .. | as in a server (docs/server.md); `fetch` may reach any host and does more ("Fetching") |

## Fetching

`fetch(url opts)` is a server app's `fetch` (its `"method"`, `"body"`, `"form"`, `"query"`,
`"headers"` and `"timeout"`; [server.md](server.md#asks-io-without-async)), and every answer that
came also has its `"headers"`. The server's own rules stay: redirects are not followed, and the
engine sets `host`, `content-type` and `content-length`.

```yaml
defn main(base):
  asks:
    r =: ask(fetch("$base/sign-in" {"method" "post" "form" {"name" "ann" "password" ENV.PASSWORD}}))
    when r.status != 303:
      exit: 1 "not signed in ($(r.error || r.status))"
    sid =: first(clojure::string/split(get(r.headers "set-cookie") /;/))
    page =: ask(fetch("$base$(r.headers.location)" {"headers" {"cookie" sid} "as" "file" "to" "page.html"}))
    say: "$(page.size) bytes, $(get(page.headers "content-type"))"
```

| Key | Meaning |
|---|---|
| `"headers"` in the answer | A map by lower-case name. A header that came more than once is a list. |
| `"method" "head"`, `"method" "options"` | A request for the headers alone, and a CORS preflight. |
| `"text" t` | The body, sent as it is: JSON with its own spaces for a signature, or no JSON at all. `"type"` is its content type (`text/plain; charset=utf-8` without it). |
| `"file" path` | The body is the file's bytes, with the type its name says unless `"type"` gives one. A file that can't be read stops the script. |
| `"as" "file" "to" path` | A 2xx answer's bytes go to that file (512 MB at most), and the answer has `"size"` in place of `"body"`. Any other status answers its body as usual, and the file is empty. |
| `"headers" {"cookie" c}` | A script may send a cookie, which a server app's `fetch` refuses. |

## Sockets and streams

`open-socket(url)` opens a WebSocket, and `open-stream(url)` fetches an answer that keeps coming
(server-sent events, a log). Both answer a connection, and `conn-next` gives what came on it, one
message or piece at a time. A script that plays a server's client is written this way.

```yaml
defn main(base):
  asks:
    room =: ask(open-socket("$base/room/tea"))
    when not(room.ok):
      exit: 1 "no room ($(room.status) $(room.error))"
    ask: conn-send(room json/dump({"type" "say" "text" "hello"}))
    m =: ask(conn-next(room 2000))
    say: if(m str(m.text || m.reason) "nobody answered")
    ask: conn-close(room)
```

| Ask | Answer |
|---|---|
| `open-socket(url)` | `{"ok" true "status" 101 "id"}` for a `ws://` or `wss://` address, or `{"ok" false "status" "error"}` from a server that refuses (status 0 when it can't be reached). |
| `open-stream(url opts)` | `{"ok" "status" "headers" "id"}` as soon as the headers are there. `opts` are `fetch`'s, without `"as"`; the `"timeout"` is for the headers, and the rest may take any time. |
| `conn-next(conn)`, `conn-next(conn ms)` | `{"text" t}`: a socket's next message, or the text a stream sent since the last one. nil when nothing came in `ms` (5000). `{"closed" true "code" c "reason" r}` once the connection is over; a stream has no code. |
| `conn-send(conn text)` | nil. Sends text on a socket; on one that is over, it goes nowhere. |
| `conn-close(conn)` | nil, once the server knows. |

- A piece of a stream ends anywhere, in the middle of an event too, so join the pieces before you
  read them.
- A socket's pings are answered while `conn-next` waits. Bytes arrive as text.
- The connections still open close when the script ends.

## Sending files

`read-file` is for text. `list-files`, `hash-file` and `upload-file` work on files of any kind and
size, and read them in pieces. `upload-file` sends a `PUT` whose body is the file, to an app's
upload route or to a signed bucket URL.

```yaml
defn main(folder url):
  asks:
    files =: ask(list-files(folder))
    for-asks [f files]:
      h =: ask(hash-file("$folder/$(f.path)"))
      r =: ask(upload-file("$folder/$(f.path)" "$url/$(h.sha256)" {"headers" {"authorization" "Bearer $(ENV.TOKEN)"}}))
      when not(r.ok):
        exit: 1 "$(f.path) failed ($(r.error || r.status))"
      say: "sent $(f.path), $(f.size) bytes"
```

- `"headers"` is a map. Its `"content-type"` is the file's, or the type its name says without
  it (`text/html; charset=utf-8` for `index.html`). The engine sets `host` and `content-length`
  itself and refuses them here.
- `"timeout"` is the seconds the upload may take: 600 without it, 3600 at most.
- A file that can't be read stops the script. A server that refuses or can't be reached answers
  `{"ok" false ..}`, as for `fetch`.
- A server that reads part of a file and then refuses it closes the connection, and its reason is
  lost: the answer's `"error"` says that the connection closed.
- `list-files` gives a link to a file as that file, and leaves out links to folders. A link to
  nothing stops the script.
- `hash-file` and `upload-file` take plain files, not pipes or devices.
- A list of uploads goes out together with `ask-all`, 32 at a time.

## Other programs

`run(argv)` runs a program to its end: `argv` is a list, the program and then its arguments
(no shell, so nothing in them needs quoting). `sh(line)` is `run(["sh" "-c" line])`, for
pipes and globs. The program's output goes to the script's as it runs.

```yaml
asks:
  ask: run(["cargo" "build" "--release"] {"cwd" engine})
  r =: ask(sh("git rev-parse HEAD" {"capture" true}))
  say: "built $(trim(r.out))"
```

Options, a map with text keys:

- `"cwd"`: the folder it runs in. `"env"`: names added to the environment.
- `"stdin"`: text it reads (else it reads the script's own stdin).
- `"capture" true`: the answer has `"out"` and `"err"`, the text it printed, and nothing is
  shown.
- `"check" false`: a failing status is answered (`{"ok" false "status" 3}`), and a program
  that can't start answers `{"ok" false "status" -1 "error" ..}`. Without it, either stops
  the script with status 1, as a failed file ask does, with the program's stderr when it
  was captured.

A YS string interpolates `$name`, so write a line for the shell that uses its own
variables in single quotes: `sh('echo $HOME')`.

`spawn(argv opts)` starts a program and goes on; its answer `{"id" "pid"}` goes to
`wait-for` (its `{"ok" "status"}`) and `kill`. Besides `cwd`, `env` and `stdin`, `"out"`
and `"err"` name files its output goes to (made new). A spawned program still running when
the script ends is stopped.

```yaml
asks:
  game =: ask(spawn([ge "run" "examples/games/ledge"] {"out" "out/ledge.log"}))
  ask: sleep(60000)
  rss =: ask(read-file("/proc/$(game.pid)/status"))
  ask: kill(game)
```

Text in and out: `json/load`, `json/dump`, `yaml/load` and `yaml/dump` turn it into data
and back. The server's storage, blob, channel and password asks are for apps, not
scripts.

## Playing a game from a script

A script can be the controlling end of a [remote link](commands.md#remote-debugging): it listens,
a game on this or another machine links to it, and the script pauses it, steps it on the input it
sends, reads its state and asks for its picture. A test of a game on a Steam Deck or in a browser
is written this way.

```yaml
#!/usr/bin/env -S gay script
!ys-0

# serve.ys GAME: press space in the game and check that the ball moved.
defn main(game):
  asks:
    link =: ask(remote-listen())
    g =: ask(spawn(['gay' 'run' game '--remote' last(link.urls)]))
    ask: remote-pause()
    before =: ask(remote-state())
    ask: remote-step(30 {'keys' {'space' true} 'pressed' {'space' true}})
    after =: ask(remote-state())
    ask: kill(g)
    when before.state.ball == after.state.ball:
      exit: 1 'the ball did not move'
```

| Ask | Answer |
|---|---|
| `remote-listen()`, `remote-listen(opts)` | Starts listening and answers `{"port" "token" "urls" "linked"}`. The last of `urls` is this machine's own address, the first another device's. `opts`: `"port"` (any free one without it), `"dir"` (the game's folder: its changed text files go to the linked game), and `"web" true` with a `dir`, which serves the game's browser build on the same port and adds `"play"`, the page's address. |
| `remote-ask(req)`, `remote-ask(req opts)` | Sends the game a request and answers its reply. It waits for a game to link first. `opts`: `"timeout"`, the seconds it may take (30). |
| `remote-pause()`, `remote-play()` | Stops the game's own updates, and lets them go on. |
| `remote-step(n)`, `remote-step(n input)` | Runs `n` updates on `input` in place of the device's own: the first update gets it, the rest hold its keys and mouse buttons down. Without one, nothing is pressed. |
| `remote-inputs(inputs)` | Runs one update on each input of a list, as the lines of a recording. |
| `remote-restart()`, `remote-restart(seed)` | Starts the game again (its `init`), from `seed` when one is given. Not in an online game. |
| `remote-state()`, `remote-set-state(state)` | The reply's `"state"` is the game's state; `remote-set-state` replaces it. |
| `remote-shot()`, `remote-shot(width)` | The reply's `"shot"` is `{"png" base64 "size" [w h] "tick"}`, 640 pixels wide unless `width` says. |
| `remote-status()` | The listener as it is now, as `remote-listen` answered it. |
| `remote-close()` | Stops listening; the game plays on. |

Every reply has the game's `tick`, `title`, `config` and `playing`, its `error` when it stopped
with one, and a `problem` when it could not do the request. The requests are the link's own
([host](prelude/host.md#games-on-another-device) lists them), so `remote-ask({"op" "eval" "code"
"=>: S.score"})` works too.

- An ask that gets no game or no reply in time stops the script, as a failed file ask does; so
  does a link that ended.
- One listener at a time: `remote-listen` again closes the first. Only machines on the local
  network link, with the token in the address.
- With `"web" true` the first request waits while the game's browser build is made, so give it a
  longer `"timeout"`. The page needs the browser's wasm packages (`scripts/build-web.sh`, or a
  release's).
- A game the script spawned stops when the script ends. The
  [webdriver](plugins/webdriver.md) plugin opens the page in a real browser and closes it again.

## Tests

`gay script --test FILE.ys` runs the tests in `FILE.test.yaml` beside it (`--test
FILE.ys NAME` runs those whose name has NAME). A test gives the command line and the
answers its asks get, in order, and nothing runs for real: no file is read, no program
started. It passes when the script makes those asks and ends as the test says.

```yaml
- name: two levels
  args: [sprout]                       # ARGV; env: {..} and cwd: .. too (empty and "." if left out)
  answers:
  - ask: {file: {op: list, path: sprout/maps}}   # optional: what the ask must have
    answer: [a.txt, b.txt]
  - answer: "#..#"                     # read-file of a.txt
  - answer: null                       # write-file
  - fail: "read sprout/maps/b.txt: No such file or directory (os error 2)"
  exit: 1                              # the status (0 if left out)
  out: |                               # stdout, all of it (optional)
    wrote a.txt
  err: |                               # stderr (optional)
    read sprout/maps/b.txt: No such file or directory (os error 2)
```

- An `ask` checks the keys it lists, as a server test's does (docs/server.md, "Tests"); an
  `ask-all` is one entry whose answer is the list.
- `fail: why` makes that ask fail, as a missing file or a program's failing status does:
  the script stops with status 1 and `why` on stderr.
- A test fails when an ask has no answer left, an ask doesn't match, answers are left over,
  or the status or output differ.

`gay script --record FILE.ys ARGS..` runs the script for real and adds the run to
`FILE.test.yaml` as a test: the arguments, every ask with the answer it got, the status and
the output. Edit it from there: trim long answers to what matters, drop `ask`s you don't
care to check. The environment is not recorded (it may hold secrets), so a recorded
script that reads `ENV` needs the test's `env:`. The asks are recorded whole, so take tokens out
of their headers and URLs before you commit the file.

## Checking a script

`gay lint FILE.ys` checks a script against the preludes it runs with, names inside
`asks:` blocks too. `gay lsp` does the same for a file whose first line is a
`gay script` line, and `gay fmt` lays it out.
