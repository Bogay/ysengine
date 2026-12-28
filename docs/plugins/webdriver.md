# webdriver: a real browser from a script

A plugin for [`gay script`](../scripts.md), not for games: it starts a browser, opens a page in
it, runs code there, presses keys, clicks and takes the page's picture. A script wants it to test
a game's browser build as a player gets it, or any web page. It is plain YS in
[`plugins/webdriver/`](../../plugins/webdriver/) over the script's `spawn` and `fetch` asks: it
speaks [WebDriver](https://www.w3.org/TR/webdriver2/), the browsers' own protocol for this, to
`chromedriver`.

```yaml
#!/usr/bin/env -S gay script
!ys-0

requires =:: [webdriver]

# web.ys GAME: open GAME in Chrome, hold space with a real key, check that the ball moved.
defn main(game):
  asks:
    link =: ask(remote-listen({'dir' game 'web' true}))
    b =: wd-start()
    wd-go: b link.play
    ask: remote-ask({'op' 'pause'} {'timeout' 120})
    before =: ask(remote-state())
    ask: remote-play()
    wd-press: b 'space' 200
    after =: ask(remote-state())
    wd-shot: b 'pong.png'
    errors =: wd-errors(b)
    wd-close: b
    when before.state.ball == after.state.ball:
      exit: 1 'the ball did not move'
    when seq(errors):
      exit: 1 "the page logged $(count(errors)) errors"
```

`./web.ys examples/games/pong` serves Pong's browser build, opens it and plays it. The game's
state comes over the [remote link](../scripts.md#playing-a-game-from-a-script) the page dials;
the key and the picture go through the browser.

## Using it

Name it in the script's `requires =:: [webdriver]` line. The machine needs Chrome (or Chromium)
and the `chromedriver` of the same version: a driver for another version refuses to start a
session, and `wd-start` stops the script with the driver's message, which names both versions.

| Variable | Meaning |
|---|---|
| `CHROMEDRIVER` | the driver's program, when `chromedriver` is not on the `PATH` |
| `CHROME` | the browser's program, when the driver doesn't find one |
| `CHROME_ARGS` | more arguments for the browser, with spaces between: `--no-sandbox` for a container that runs as root, `--enable-unsafe-webgpu` for WebGPU without a window, `--enable-unsafe-swiftshader` for WebGL without a GPU (Chrome 159 needs it) |

## Waiting for the page

`wd-go` answers when the page has loaded, which is before a game on it has started. `wd-wait`
runs a piece of JavaScript until it returns something true, and answers that value:

```yaml
    wd-go: b 'http://localhost:8000/web/play.html?game=pong'
    title =: wd-wait(b 'return window.game && window.game.hasState && document.title')
```

A game that links to the script needs no such wait: the first `remote-ask` waits for the link.

## When something fails

A request the driver refuses (a page that doesn't load, JavaScript that throws, a `wd-wait` that
ran out of time) closes the browser, stops the driver and stops the script with status 1 and the
driver's message, as a failed file ask does. A script that stops for a reason of its own (`exit`,
`die`, a bug) leaves no browser behind either: `wd-start` leaves the session's end as an
[`at-exit`](../scripts.md#asks) ask.

## Functions

A browser, `b` below, is the map `wd-start` answers: `{"url" "session" "proc"}`. Every function
asks, so it is called on a line of an `asks:` block (`x =: wd-js(b code)`, `wd-go: b url`).

| Function | What it does |
|---|---|
| `wd-start()`, `wd-start(opts)` | Starts the driver and a browser, and answers the browser. |
| `wd-close(b)` | Closes the browser and stops the driver. |
| `wd-go(b url)` | Opens a page, and answers once it has loaded. |
| `wd-js(b code)`, `wd-js(b code args)` | Runs JavaScript in the page and answers what it returns. `code` is a function's body (`"return document.title"`), `args` its `arguments`. |
| `wd-wait(b code)`, `wd-wait(b code opts)` | Runs `code` every 50 ms until it returns something true, and answers that. `opts`: `"timeout"`, the seconds it may take (10). |
| `wd-press(b key)`, `wd-press(b key ms)` | Presses a key and lets it go, held for `ms` milliseconds: a name the engine uses (`"left"`, `"space"`, `"enter"`, `"escape"`, `"f1"`, ..; `WD-KEYS` lists them) or a character. |
| `wd-type(b text)` | Types text, a key a character. |
| `wd-click(b x y)` | Clicks at `x` `y`, in CSS pixels from the page's top left corner. |
| `wd-shot(b)`, `wd-shot(b path)` | The page's picture as a PNG: base64, or written to `path`. |
| `wd-logs(b)` | What the page wrote to its console since the last call: `[{"level" "message" "timestamp"} ..]`. |
| `wd-errors(b)` | Those of `wd-logs` whose level is `"SEVERE"`: errors, and files that failed to load. |
| `wd-ask(b method path)`, `wd-ask(b method path body)` | Any other request in the session: the `"value"` of the driver's answer. `wd-ask(b "get" "/title")` is the page's title; the standard lists the paths after `/session/ID`. |
| `wd-caps(opts)` | The capabilities `wd-start` asks for, as data. |

`wd-start`'s `opts`:

| Key | Default | Meaning |
|---|---|---|
| `"driver"` | `$CHROMEDRIVER`, else `chromedriver` | The driver's program. |
| `"port"` | 9515 | The port the driver listens on. Two scripts at once need two ports, and a driver already on it stops the script. |
| `"browser"` | `$CHROME`, else the driver's choice | The browser's program. |
| `"headless"` | true | False shows the browser's window. |
| `"size"` | the browser's | The window's `[width height]`. |
| `"args"` | none | More arguments for the browser, after `$CHROME_ARGS`. |
| `"caps"` | none | Capabilities merged over the ones above. |
| `"log"` | none | A file for the driver's log; without one the driver is silent. |

## Limits

- Chrome and browsers built on Chromium only. Firefox and Safari speak WebDriver too, but their
  drivers take other capabilities and nothing here was tried on them.
- It does not fetch a driver: install the one that matches the browser.
- `wd-logs` is Chrome's own addition to the protocol.
- A script stopped from outside (a signal) can leave its browser running.
- Keys and clicks go to the page as a whole, not to an element.

## Tests

`gay script --test plugins/webdriver/script/drive.ys` calls every function with the driver's
answers scripted, and a failing request and a driver of the wrong version
(`the_webdriver_package_drives_a_browser` in `crates/gay-devtools/src/script.rs` runs it). The
engine's own browser tests (`web/*.e2e.ys`, in `cargo xtask check --full`) drive Chrome with it;
`web/browser.ys` holds what they share.
