# Troubleshooting

Problems getting a game to build, open, draw, play sound or run in a browser, with the
message you see and what to do. For errors in a game's own code, see
[Game errors](#game-errors) at the end.

## Building

**`The system library `alsa` required by crate `alsa-sys` was not found`**

The `audio` feature (rodio) needs the ALSA development files.

| Distribution | Install |
|---|---|
| Debian, Ubuntu | `sudo apt-get install -y libasound2-dev` |
| Fedora | `sudo dnf install alsa-lib-devel` |
| Arch | `sudo pacman -S alsa-lib` |

Or build without sound: `cargo build --release --no-default-features`.

**`The system library `libudev` required by crate `libudev-sys` was not found`**

The `gamepad` feature (gilrs) needs libudev: `libudev-dev` on Debian and Ubuntu,
`systemd-devel` on Fedora, `systemd-libs` on Arch. Or build without gamepads but with
sound: `cargo build --release --no-default-features --features audio`.

**`pkg-config` not found** while building either of those: install `pkg-config`
(`pkgconf` on Fedora and Arch).

**Errors about `let` chains, edition 2024 or an unknown feature**

The engine needs Rust 1.88 or later. `rustup update stable` updates it.

**The web build fails**

`scripts/build-web.sh` installs the `wasm32-unknown-unknown` target and the
`wasm-bindgen-cli` version that matches `web/*/Cargo.lock` when they are missing or
different, so it needs `rustup` and network access the first time. With `--no-install` it
stops instead and prints the `cargo install` command to run.

## A release download doesn't start on Linux

**``/lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.43' not found``**: the release's Linux programs
are built on the current Ubuntu (26.04) and need its glibc 2.43 or a newer one. On an older system,
build from source, which works with the glibc that is there: see [Building](#building) and
README.md's [Quick start](../README.md#quick-start).

## The window doesn't open

**`could not open a window (on Linux: is a desktop running, with DISPLAY or WAYLAND_DISPLAY set?)`**

The engine found no display to open a window on: an SSH session, a container or a CI job.
Either run with a virtual display:

```bash
xvfb-run -a -s "-screen 0 1280x720x24" gay run examples/games/pong
```

or skip the window: `gay shot` renders frames to PNG files and `gay test`
runs a game's tests, neither needing a display or a GPU.

**`no graphics adapter the engine can use ...`** (or `no GPU adapter found` from `shot`)

The engine draws with wgpu, which needs Vulkan, Metal, DirectX 12 or OpenGL. On Linux:

- Install your GPU's Vulkan driver. For Intel and AMD on Debian or Ubuntu that is
  `mesa-vulkan-drivers`; for NVIDIA, the proprietary driver. `vulkaninfo --summary`
  (from `vulkan-tools`) shows what Vulkan sees.
- With no GPU at all (a VM, a container, a server), `mesa-vulkan-drivers` also brings
  lavapipe, a software Vulkan driver. It is slow for big windows but fine for `shot`, tests
  and small games.

**`the graphics adapter can't draw to this window`**

The driver can't present to this kind of window. Updating the graphics driver usually
fixes it. On Wayland, trying X11 (below) is the quickest check.

**Problems that only happen on Wayland** (no window decorations, a window that won't
resize, a blank window)

The engine uses Wayland when `WAYLAND_DISPLAY` is set, and X11 otherwise. To run under
X11 (XWayland) instead:

```bash
WAYLAND_DISPLAY= gay run examples/games/pong
```

If that fixes it, please open an issue with your desktop (GNOME, KDE, sway, ...) and
GPU.

**The window is tiny, huge or blurry**

The window opens at the game's `width` and `height` times `window: zoom` from `config()`, in
logical pixels, so the OS's display scaling applies. `scale` in `config()` picks how the
canvas fills the window (`fit`, `integer` or `stretch`); see [`config()`](game-api.md#config-optional).

## No sound

**`[audio] ...; sounds are only logged`**, then `[sound] name` lines

The engine found no audio output, so it prints each sound instead of playing it. On Linux
the engine plays through ALSA: check that other programs make sound, and on a PipeWire or
PulseAudio system that the ALSA plugin for it is installed (`pipewire-alsa` or the
PulseAudio ALSA plugin). `run --mute`, `shot` and `replay` always print instead of playing.

**`[audio] sound "hit": no assets/hit.(wav|ogg|mp3)`**

The `sound` effect names a file that isn't in the game's `assets/` folder. Names have no
extension: `{"sound" "hit"}` plays `assets/hit.wav`, `.ogg` or `.mp3`.

**In the browser, the first sounds are missing**

Browsers only allow sound after the player clicks or presses a key on the page, so
sounds before that are dropped, and music starts on the first press.

## In the browser

**The page is blank, or says `loading .../gay_engine_web_bg.wasm: HTTP 404 (run scripts/build-web.sh)`**

The browser engine hasn't been built. Run `scripts/build-web.sh` (both packages) or
`scripts/build-web.sh engine` (the engine's module only). The first build takes a few minutes.

**Nothing loads when the page is opened as a file**

Open the pages through a web server, not as `file://...`: `python3 web/serve.py`, then
<http://localhost:8000/web/play.html#pong>. Any static server works for `play.html` and web
bundles; `serve.py` also lets the editor write files under `examples/games/`.

**`web/physics is not built (scripts/build-web.sh physics)`**

The game uses physics (`phys-` calls, or scene entities with a `body`), which runs as a
separate wasm package in the browser. Build it with `scripts/build-web.sh physics`.

**"This browser can't draw GAY Engine games"**

The page draws only with the engine's own renderer, which needs WebGPU or WebGL2, and
this browser offers neither (or has them turned off: check that hardware acceleration is
on). The line under the message is the browser's own reason. Every current Chrome, Edge,
Firefox and Safari has WebGL2. The browser console says which renderer is in use (`drawing with ...`);
`?renderer=webgpu` or `?renderer=webgl` in the URL picks one.

**"This browser is too old for GAY Engine games"**

The engine's module uses WebAssembly SIMD, which came with Safari and iOS 16.4, Chrome and
Edge 91 and Firefox 89. Update the browser, or the system on an iPhone or iPad; an iPhone 7 and
older can't be updated that far.

**"The engine's module (web/engine/pkg) is not built"**

Run `scripts/build-web.sh`: every page needs the engine's module to draw.

**The log says "wgpu on WebGL2 (WebGPU: ...)"**

The page tried WebGPU and fell back; the text after `WebGPU:` says why. After "the GPU
stopped drawing" in a game, reloading the page uses WebGL2 for the rest of the tab's
life; open the page in a new tab to try WebGPU again.

**The game runs slowly or looks blurry**

Without a GPU (or with a blocked one), the browser draws on the CPU, so the page draws at
the game's own size and lets the browser scale it up. `?res=native` draws at screen
resolution instead (sharper, slower); `?res=game` forces the cheap mode.

**`bundle --web` refuses a game**

A game that uses shaders or physics isn't exported without the package it needs. Run
`scripts/build-web.sh` first, or pass `--allow-missing` to export it anyway (shaders then
don't draw, and physics games stop with an error).

## Online play

**Players can't connect to the relay**

`gay-server run examples/server/relay` listens on 127.0.0.1 unless `--host 0.0.0.0` says
otherwise. It takes TCP port 7878 (WebSocket) and, for WebTransport, UDP port 7878. Check the
firewall, and use the relay machine's LAN address in `--net ws://HOST:7878/ROOM`, not
`localhost`. A browser page served over `https://` can only connect to `wss://` relays; see
[multiplayer.md](multiplayer.md) and [cloudflare.md](cloudflare.md).

**A desync message** (`[net] ... hash ... here, ... there`, and the states saved as
`desync-tick<N>-player*.json`)

Every machine runs the same game on the same inputs, and the engines compare a hash of the
state. A desync means the game computed something differently on two machines, usually
floats across platforms. Comparing the saved state files shows where they part. See
[multiplayer.md](multiplayer.md) and the [det](prelude/det.md) helpers. Players on
different runtimes (ysc versions, or a 0.2 client on libys) can't share a room.

## Game errors

A YS error pauses the game and shows it in the window, with the file and line. Fix the
code and save: the game carries on from where it stopped.

**`stopped after 5 s: this kept running (an endless loop?)`**

A tick (or a load or hot reload, after 20 s) ran too long. Look for a `loop` or recursion
that never reaches its end. `try` can't catch this.

**`stopped: the game's memory went over its limit of 1024 MB (a runaway allocation?)`**

The game's memory grew past its limit, usually a list that never stops growing: a `range`
or `repeat` with a huge count, or state that gains items every tick and never drops them.
`try` can't catch this either. A game that really needs more sets `memory-limit` (in MB)
in its `config`. On the desktop the limit counts the whole engine process (an editor's
hosted games run in their own); in the browser the page and the games it hosts share it.
To see which part of the state grows, run it with `--profile` (or press F1): it lists the
state's largest parts and warns when the state keeps growing
([what takes the memory](performance.md#what-takes-the-memory)).

**`stack overflow: ...`**

The code nested calls more than about 1,000 deep, usually recursion over a long list.
Use `reduce`, `loop`/`recur` or a sequence function instead.

**`Invalid symbol`, `unknown symbol` or an odd error on a correct-looking line**

YS has a few traps; the [YAMLScript tips](yamlscript.md#yamlscript-tips-things-that-bit-me-while-writing-the-samples)
list them. The usual ones: no operator precedence (write `(a * 2) + 1`), `_` instead of
`%` in `\(...)`, `!=`/`not(...)` instead of `!x`, and a function body that ends with a
bare expression (use `=>: expr`).

**`Can't add+ to a nil value`** (or another operation on `nil`)

A key the code reads isn't in the map: a typo, a key `init` doesn't set, or a value that
isn't the map you expected. The F1 overlay shows the current state; `shot --state
out/s.json` writes it to a file.

**A game made on 0.2's libys behaves differently**

0.3.0 removed libys (`--runtime libys` stops with a message). ysc keeps maps in insertion order at
every size, so code that relied on libys's order for big maps (say, drawing many scene entities) can
draw in another order. Sort explicitly where the order matters. The other differences are in
[crates/gay-ys/README.md](../crates/gay-ys/README.md).

**`shot` exited with an error but still wrote a picture**

When the game fails (to load, or during the ticks), `shot` prints the error, saves the
picture with the error drawn on it, and exits non-zero, so scripts and checks see the
failure. Look at the picture or the printed error to see what went wrong.

**The engine itself crashed**

A Rust panic shows a crash screen and writes `crash.log` (for a bundle, next to its saves in the
player's data folder, such as `~/.local/share/<game>/crash.log`; else in the game's folder).
Please open an issue at <https://github.com/Bogay/ysengine/issues> with that file.
