# Getting started: a game in ten minutes

This guide builds **Catch**, a small game where coins fall from the top of the screen
and you catch them with a paddle. Along the way it shows the four functions every game
has, input, random numbers, text, sound, a test, and how to share the result. Each step
is a complete `main.ys` you can paste over the previous one.

You only need a text editor and a terminal. If something in the first step fails, see
[troubleshooting.md](troubleshooting.md).

## 1. Build the engine

```bash
git clone https://github.com/Bogay/ysengine && cd ysengine
cargo build --release              # a few minutes the first time
./target/release/gay run examples/games/hello
```

A window opens with a blue square that the arrow keys move. Close it.

On Linux the build needs `libasound2-dev` and `libudev-dev` first (see [Quick
start](../README.md#quick-start)). The rest of this guide writes `gay` for
`./target/release/gay`; `cargo install --path .` puts it on your `PATH` if you prefer.

### Checking a download

The [releases](https://github.com/Bogay/ysengine/releases) have the engine already built for
Linux, macOS and Windows. From 0.7.0 on, every file of a release has a GitHub [artifact
attestation](https://docs.github.com/en/actions/concepts/security/artifact-attestations): a signed
record that this repository's release workflow made that exact file. The [GitHub
CLI](https://cli.github.com/), signed in with `gh auth login`, checks it:

```bash
gh attestation verify gay-engine-0.7.0-linux-x86_64.tar.gz --repo Bogay/ysengine \
  --signer-workflow Bogay/ysengine/.github/workflows/release-publish.yml
```

It fails when the file was changed or came from somewhere else. The commit in the record is the
one the workflow ran for on `main`, which is not the commit the release's tag names. An attestation
says where a file was built, not that its code is safe to run. `SHA256SUMS` in the same release
checks for a broken download without the GitHub CLI.

## 2. The smallest game: a paddle

A game is a folder with a `main.ys` in it. Put it in the repo's `examples/games/` folder, so the
browser pages can find it later (the desktop engine runs a game from any folder):

```bash
mkdir examples/games/catch
```

Save this as `examples/games/catch/main.ys`:

```yaml
!ys-0

W =: 480
H =: 320
PADDLE =: 64

defn config()::
  title: Catch
  width:: W
  height:: H
  tick-rate: 60
  background: '#14161f'

defn init(env)::
  x:: (W - PADDLE) / 2

defn update(s in): s

defn view(s)::
- rect:: vector(s.x (H - 24) PADDLE 10)
  color: '#7cc4ff'
```

Then run it:

```bash
gay run examples/games/catch
```

What each part does:

- `config()` sets the window: its title, the size of the game's canvas in pixels, how many
  times a second `update` runs (`tick-rate`), and the background colour.
- `init(env)` returns the starting **state**, here a map with the paddle's `x`.
- `update(s in)` gets the state and this tick's input and returns the next state. For now it
  returns the state unchanged.
- `view(s)` returns a list of **draw commands**. `rect` takes `[x y width height]`, from the
  top-left corner.

`::` after a name switches to YAML data mode, which is the easiest way to write maps and
lists; `x:: (W - PADDLE) / 2` computes a value, while `title: Catch` is plain text. YS has no
operator precedence, so always group mixed operators with parentheses.

**Leave the window open for the rest of the guide.** Every time you save `main.ys` the
engine reloads it and keeps the current state. If you make a mistake, an error appears in
the window; fix it and save again.

## 3. Move it with the keyboard

Add a speed under `PADDLE`, and replace `update`:

```yaml
SPEED =: 300
```

```yaml
defn move-paddle(s in):
  dx =: if(in.keys.right 1 0) - if(in.keys.left 1 0)
  assoc s "x": clamp((s.x + (dx * SPEED * in.dt)) 0 (W - PADDLE))

defn update(s in):
  move-paddle: s in
```

`in.keys` holds the keys that are down right now, and `in.dt` is the time since the last
tick in seconds (1/60 here). Multiplying by `dt` makes the speed 300 pixels a second
whatever the tick rate. `assoc s "x": ...` returns a copy of the state with a new `x`:
games never change values in place, they return new ones. `clamp` keeps the paddle on
screen. `move-paddle: s in` is another way to write `move-paddle(s in)`.

Click the window and press the arrow keys.

Because `update` gets everything through `in` and the state, the same inputs always give
the same game. That is what makes recordings, replays, headless screenshots and tests work.

## 4. Falling coins

Coins appear at random places. Games don't read the clock or an outside random source:
randomness comes from a seed kept in the state. Here is the whole file so far, with coins:

```yaml
!ys-0

# CATCH: catch the falling coins with the paddle (left and right arrows).

W =: 480
H =: 320
PADDLE =: 64
SPEED =: 300
FALL =: 140

defn config()::
  title: Catch
  width:: W
  height:: H
  tick-rate: 60
  background: '#14161f'

defn init(env)::
  seed:: env.seed
  x:: (W - PADDLE) / 2
  coins: []
  timer: 0

defn move-paddle(s in):
  dx =: if(in.keys.right 1 0) - if(in.keys.left 1 0)
  assoc s "x": clamp((s.x + (dx * SPEED * in.dt)) 0 (W - PADDLE))

defn spawn-coin(s dt):
  t =: s.timer + dt
  if t < 0.8:
    then: assoc(s "timer" t)
    else:
      x s =: roll-range(s 10 (W - 10))
      merge s::
        timer: 0
        coins:: conj(s.coins hash-map("x" x "y" 0))

defn drop-coin(c dt):
  assoc c "y": c.y + (FALL * dt)

defn fall(s dt):
  assoc s "coins": mapv(\(drop-coin(_ dt)) s.coins)

defn update(s in):
  s =: move-paddle(s in)
  s =: spawn-coin(s in.dt)
  =>: fall(s in.dt)

defn coin-circle(c): vector(c.x c.y 7)

defn view(s)::
- rect:: vector(s.x (H - 24) PADDLE 10)
  color: '#7cc4ff'
- circles:: mapcat(coin-circle s.coins)
  color: '#ffd54a'
```

New things:

- `init` keeps `env.seed` in the state. `roll-range(s lo hi)` (from the
  [rng](prelude/rng.md) prelude module) returns a random number **and** the state with the
  seed moved on; `x s =: ...` takes both apart.
- `update` now runs three steps in a row. `s =: ...` names each new state, and the last
  line, `=>: ...`, is the value the function returns.
- `\(drop-coin(_ dt))` is a short function whose argument is `_`. `mapv` applies it to
  every coin.
- `circles` draws many circles in one command from a flat list `[x y radius x y radius
  ...]`, which is much cheaper than one command per coin.

The paddle stays where it was when you saved, because hot reload keeps the state, and
the new `coins` and `timer` keys get their `init` values. To start over, close the window
and run it again.

Press **F1** to see the state as it changes, and **F2** to pause: then Left and Right step
back and forward through the last ten seconds. Press F2 again to carry on.

## 5. Catch them, and keep score

Coins fall off the bottom and nothing happens yet. Add a score to `init`:

```yaml
  score: 0
```

Add these functions above `update`, and make `collect` the last step of `update`:

```yaml
defn caught?(s c):
  and (c.y > (H - 36)) (c.y < (H - 20)):
    (c.x > s.x) && (c.x < (s.x + PADDLE))

defn still-falling?(s c):
  not(caught?(s c)) && (c.y < H)

defn collect(s):
  got =: count(filter(\(caught?(s _)) s.coins))
  left =: filterv(\(still-falling?(s _)) s.coins)
  merge s::
    coins:: left
    score:: s.score + got

defn update(s in):
  s =: move-paddle(s in)
  s =: spawn-coin(s in.dt)
  s =: fall(s in.dt)
  =>: collect(s)
```

And show the score, as one more entry at the end of `view`:

```yaml
- text:: "score $(s.score)"
  x: 12
  y: 12
  size: 2
  color: '#e8ecf4'
```

`"score $(s.score)"` puts a value into a string. `text` uses the engine's built-in bitmap
font; `size` scales it. To use a TTF font, see [Text and fonts](drawing.md#text-and-fonts).

## 6. A sound

Games ask the engine to do things (play a sound, save, quit) by returning **effects**
next to the new state. Copy a sound into the game's `assets/` folder:

```bash
mkdir examples/games/catch/assets
cp examples/games/delve/assets/coin.wav examples/games/catch/assets/
```

and make `collect` return the state with a `sound` effect when it caught something:

```yaml
defn collect(s):
  got =: count(filter(\(caught?(s _)) s.coins))
  left =: filterv(\(still-falling?(s _)) s.coins)
  s =: merge(s {"coins" left "score" (s.score + got)})
  if got > 0:
    then: fx(s {"sound" "coin"})
    else: s
```

`{"sound" "coin"}` plays `assets/coin.wav` (or `.ogg`, `.mp3`). The [sound](prelude/sound.md)
module has helpers for volume, pitch and music. Other effects are listed under
[`update`](game-api.md#updatestate-input).

## 7. Check it without a window

`shot` runs the game headless and saves pictures; `--at` picks the ticks, and `--state`
writes the final state:

```bash
gay shot examples/games/catch --out out/catch.png --ticks 400 --at 100 --state out/catch.json
```

It prints `[sound] coin` for each sound instead of playing it, and saves
`out/catch-00100.png` and `out/catch.png`. With no input the paddle stays in the middle,
so with the default seed it still catches a couple of coins.

## 8. A test

Tests are YS files in the game's `tests/` folder. They can call the game's functions, and
`test-init`, `test-step` and friends run `init` and `update` for you. Save this as
`examples/games/catch/tests/catch.ys`:

```yaml
!ys-0

s0 =: test-init(1)
coin =: hash-map("x" (s0.x + 10) "y" (H - 30))

=>: check(
  expect("starts with no coins" s0.coins [])
  truthy("right moves the paddle" \(_ > s0.x) test-step(s0 {"keys" ["right"]}).x)
  expect("a coin on the paddle scores" test-step(assoc(s0 "coins" [coin]) {}).score 1)
  expect("and plays a sound" test-effects(assoc(s0 "coins" [coin]) {}) [{"sound" "coin"}]))
```

```bash
gay test examples/games/catch
```

prints `ok    tests/catch.ys`. [testing.md](testing.md) lists every helper.

## 9. In a browser

Build the browser engine once (a few minutes the first time), then serve the repo:

```bash
scripts/build-web.sh
python3 web/serve.py
```

and open <http://localhost:8000/web/play.html#catch> to play it. A game in another folder
under `examples/games/` works the same way, by its folder name after the `#`.

<http://localhost:8000/web/edit.html#catch> opens it in the [scene editor](editor.md),
whose Code tool edits `main.ys` while the game runs. Its **Games** button opens the sample
games, and the Code tool's Console runs YS inside the running game, so typing `S` shows the
state and `:set assoc(S "size" 120)` changes it.

## 10. Share it

```bash
gay bundle examples/games/catch --out catch.zip          # for desktop players
gay bundle examples/games/catch --web --out catch-web    # a static website
```

The desktop bundle holds the engine and the game: unzip it and run `gay` in it (it
plays the game next to it). The web bundle is a folder of static files that any web host
can serve. See [Sharing a game](sharing.md#sharing-a-game).

A bundle holds everything in the game's folder, including `tests/`. To leave it out, make a
`bundle.ignore` file next to `main.ys` with the line `tests/` (more lines, in `.gitignore`
syntax, for source art or demos); `bundle` then prints how many files each line removed.

### A game in its own repository

`bundle --web` works from any folder, with no engine checkout and no wasm toolchain. It looks
for `web/engine/pkg` and `web/physics/pkg` in the current folder and above the binary (an
engine checkout that ran `scripts/build-web.sh`); when they are not there, it downloads
`gay-engine-web-pkg-<version>.tar.gz` from the engine's own GitHub release, checks it against
the release's `.sha256` file, and keeps it in the cache folder (`~/.cache/gay-engine/web/<version>/`,
or under `GAY_ENGINE_CACHE`) for the next export.

```bash
cargo install --git https://github.com/Bogay/ysengine --tag v0.4.0   # or a release download
cd my-game-repo
gay bundle . --web --out dist     # downloads the browser engine once
python3 -m http.server -d dist           # or any static host
```

Browsers without WebAssembly JSPI need the page cross-origin isolated (the
`Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy` headers); the export's
`_headers` file turns that on for hosts that read one, such as Cloudflare Pages and Netlify
(see [cloudflare.md](cloudflare.md)). A plain static server serves the page without them.

Offline, with a development build (a version with a suffix), or with a release that has no such file
(releases before 0.3.0), `bundle --web` says so and names the version. An engine built from a commit
between releases carries the last release's version number, so it downloads that release's packages,
which may not match it; build the packages in that checkout instead. Then build the packages in a
checkout of that version (`scripts/build-web.sh engine physics`) and run `bundle --web` from inside
it, or unpack the release's archive into the folder you run it from. `GAY_ENGINE_WEB_URL` points the
download at a mirror folder holding the same two files.

## Where next

- [The game API](game-api.md#the-game-api) has every draw command, input field and effect.
- The [prelude](prelude/README.md) has helpers for collisions, timers, tweens, cameras,
  tilemaps, particles, UI widgets, saves and more. Its page lists them by task, so look
  there before writing a helper of your own. `gay doc` writes a searchable
  reference of all of them to `out/doc/index.html`.
- [The scene editor](editor.md) (`gay edit examples/games/catch`) places entities in scene
  files instead of code.
- [lsp.md](lsp.md) sets up completion and error checking in Neovim, Helix and other editors.
- The sample games in `examples/games/` are small and commented: `hello`, `snake` and `pong` are good
  ones to read next.
