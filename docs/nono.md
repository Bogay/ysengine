# Running in a nono sandbox

[nono](https://github.com/nolabs-ai/nono) starts a program with only the files, network and
devices a profile names, and the operating system enforces it for the program and everything it
starts. [`nono/`](../nono) has two profiles for it:

| Profile | For | Can write | Network |
|---|---|---|---|
| `nono/gay-play.jsonc` | Playing a game someone else made | the game's `saves/` | none |
| `nono/gay-dev.jsonc` | Working on a game or the engine, yourself or with an agent | the project's folder | crates.io and GitHub |

`gay run --sandboxed` ([Sandboxed runs](sharing.md#sandboxed-runs)) is the engine's own sandbox: it
limits what a game asks the engine for. nono also holds a game's own programs
([process sources](plugins.md)) and a fault in the engine itself. They work together.

They were tried with nono 0.84.0 on Arch Linux with Wayland, PipeWire and an NVIDIA card. nono
also runs on macOS and in WSL2, where these profiles are untried; it has no version for Windows itself.

## Playing a game

```bash
cd path/to/the-game && [ ! -L saves ] && mkdir -p saves &&
nono run --profile path/to/ysengine/nono/gay-play.jsonc --allow-gpu \
  --allow-unix-socket "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" -- gay run .
```

- Make `saves/` first: the rest of the game's folder is read-only, so the game can't make it.
  The player's data and the shader caches go in it too, so no other game's saves are in reach.
  There is no OS keychain, so a game's `secret`s are kept in a file there.
- `[ ! -L saves ]` stops when the game came with a `saves` that is a link: nono opens the folder a
  link leads to, so the game could write there, in your home folder for one.
- `--allow-gpu` is needed beside the profile's own `allow_gpu`: nono wants both.
- `gay` is found in `~/.cargo/bin`, `~/.local/bin` and `/usr`. For one elsewhere, such as
  `target/release/gay`, add `--read-file` with its full path.
- Gamepads work, also ones plugged in later.
- X11 is not opened: the window needs Wayland.
- At the end nono lists what it refused. `/dev/udmabuf` and a few files in `/proc` are what a
  graphics driver looks for and does without.

What the sandbox does not stop:

- **The window's socket reaches the desktop.** On a compositor with a virtual keyboard protocol
  (sway, for one) a program that has it can type into your other windows, a terminal too. For a
  game you don't trust at all, start a second compositor inside yours, such as
  [cage](https://github.com/cage-kiosk/cage), and run the command in there: `WAYLAND_DISPLAY`
  then names the inner one, and the sandbox can't see the outer one.
- **The sound socket can record** from a microphone as well as play. Take the `unix_socket` line
  out of a copy of the profile to play without sound.
- **`/dev/input`** holds keyboards too. Normally only gamepads are yours to read, but
  a user in the `input` group can read every key, and so could the game.

## Working on a project

```bash
cd path/to/ysengine
VK_LOADER_DRIVERS_SELECT='*lvp*' nono run --profile nono/gay-dev.jsonc -- cargo xtask check
```

- Only the project's folder is writable. Cargo's downloads go in `target/cargo-home`, not
  `~/.cargo`: a changed crate in there would be built into your other projects. The first build
  downloads them again. The Rust toolchains are read from `~/.rustup`, so install or update them
  outside, the one `scripts/wasm-plugins.sh` pins too.
- Without `--allow-gpu` pictures come from Mesa's software Vulkan driver, as in a cloud container. Add it to
  use the graphics card, but not for `cargo xtask check`: with it nono hides every other process,
  the sandbox's own too, and the server tests take a server they can't see for one that ended.
  `VK_LOADER_DRIVERS_SELECT` picks the software driver: NVIDIA's, with its card hidden, crashes
  tests that start several at once.
- Use a clone, not a linked `git worktree`: a worktree's git data is in the main clone's `.git`,
  which the sandbox can't see.
- Tests can listen and connect on `localhost`, which is the sandbox's own: servers you run outside
  are out of reach, and you can't open one from inside in your browser.
- To open a window, as `gay edit .` does, add `--allow-gpu` and
  `--allow-unix-socket "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"`, and the same with `pipewire-0` for
  sound. The commands that need no window (`gay shot`, `gay edit . --cmd`, `gay test`) work without,
  so leave it out for an agent: see above for what it reaches.
- An agent also needs its own service and its settings: `--allow-domain` with the host,
  and `--allow` with the folder. It starts with your environment variables, so
  unset the tokens it shouldn't have: it can send what it reads to GitHub.

**What it writes is still code.** `build.rs`, tests, `.git/hooks` and `.git/config` run with all your
rights when you build, test or use git in that folder outside the sandbox. Run those inside too, or
read the changes first.

gay-server with a credential that stays outside the sandbox is in
[server.md](server.md#behind-a-proxy-that-adds-the-credential).
